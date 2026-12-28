//! Live chat beside a live stream: the messages kept for the panel, the polling that brings new
//! ones, and the panel's scroll position.
//!
//! The chat is polled only while its panel is open and can be seen over its video playing (see
//! [`may_poll`]). Each request is one worker job: it waits the
//! time YouTube asked for (`timeoutMs`), then makes the request; its answer, applied on the main
//! thread, starts the next job. Closing the panel moves the generation on, so a job still waiting
//! gives up without a request and an answer still on its way is dropped.
//!
//! A finished stream has its chat as a replay, with the time in the video of every message. Its
//! pages run ahead of the video: they wait in a queue, and the messages come to the panel as the
//! video reaches them ([`Chat::follow`]). A seek asks for the messages of the new place.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use crate::player::Phase;
use yt_core::live_chat::{ChatMessage, FirstChat, LiveChatPage};

/// Messages kept: older ones are dropped from the top as new ones arrive.
pub const KEEP: usize = 200;
/// Wait between requests when YouTube names none, and the bounds on what it names.
const DEFAULT_WAIT_MS: u64 = 5000;
const MIN_WAIT_MS: u64 = 1000;
const MAX_WAIT_MS: u64 = 15000;
/// After a failed request: this much longer per failure in a row, up to the cap.
const RETRY_STEP_MS: u64 = 5000;
const RETRY_MAX_MS: u64 = 30000;

/// A replay's next page is asked for when its messages last no longer than this.
const AHEAD_MS: u64 = 30_000;
/// The position moved this far back, or this far on, since the last look: a seek.
const BACK_MS: u64 = 3000;
const ON_MS: u64 = 10_000;

/// The live chat of the video playing, as the panel shows it.
#[derive(Default)]
pub struct Chat {
    pub video_id: String,
    /// Oldest first.
    pub messages: Vec<ChatMessage>,
    /// No answer yet since the panel opened on this video.
    pub loading: bool,
    /// The chat could not be loaded (shown only while there are no messages).
    pub error: Option<String>,
    /// YouTube sent no further continuation: the stream (and its chat) is over.
    pub ended: bool,
    /// The video's watch page offers no live chat (it is off for this stream).
    pub no_chat: bool,
    /// This is a finished stream's.
    pub replay: bool,
    /// Its messages the video has not come to yet.
    queue: std::collections::VecDeque<ChatMessage>,
    /// Asks for the messages around another place.
    seek: String,
    /// Where the video was at the last look.
    pos_ms: u64,
    /// A page of the replay is on its way.
    fetching: bool,
    open: bool,
    /// The continuation to ask with next (kept to retry after a failure); empty: look up the
    /// first one on the watch page.
    token: String,
    failures: u32,
    /// The current generation, shared with the waiting job so it can see it was given up.
    gen: Arc<AtomicU64>,
    /// Polling stopped while the panel cannot be seen (see [`Chat::set_active`]).
    paused: bool,
    /// Coming back asks again for what was on its way.
    replay_resumes: bool,
}

/// One request to make on a worker: wait `delay_ms`, then ask with `token`.
pub struct Poll {
    pub gen: u64,
    current: Arc<AtomicU64>,
    video_id: String,
    token: String,
    delay_ms: u64,
    /// A replay's page, for this place in the video.
    replay: bool,
    pub at_ms: u64,
}

impl Chat {
    /// The panel opened on `video_id`, with the first continuation when the player's watch page
    /// had one (else it is looked up first). The messages are kept when it is the same video (the
    /// panel was closed for a moment); polling starts again at once.
    pub fn open(&mut self, video_id: &str, token: Option<&str>, pos_ms: u64) -> Poll {
        self.pos_ms = pos_ms;
        self.queue.clear();
        // A replay starts again from where the video is now.
        if self.video_id != video_id || self.replay || self.ended || self.no_chat || self.messages.is_empty() {
            self.video_id = video_id.to_string();
            self.messages.clear();
            self.token = token.unwrap_or_default().to_string();
            self.ended = false;
            self.no_chat = false;
            self.replay = false;
        }
        self.open = true;
        self.paused = false;
        self.loading = self.messages.is_empty();
        self.error = None;
        self.failures = 0;
        self.next(0)
    }

    /// The panel closed: no more requests.
    pub fn close(&mut self) {
        self.open = false;
        self.paused = false;
        self.gen.fetch_add(1, Ordering::Relaxed);
    }

    /// Whether polling may go on now (from [`may_poll`], every frame). Going away gives up the
    /// waiting request (an answer already on its way is dropped; the same continuation is asked
    /// again later, and repeated messages are kept once); coming back gives the request to start,
    /// at once.
    pub fn set_active(&mut self, active: bool) -> Option<Poll> {
        let polling = self.open && !self.ended && !self.no_chat;
        if !active {
            if polling && !self.paused {
                self.paused = true;
                // (A replay with nothing on its way goes on by itself.)
                self.replay_resumes = !self.replay || self.fetching;
                self.gen.fetch_add(1, Ordering::Relaxed);
            }
            return None;
        }
        if std::mem::replace(&mut self.paused, false) && polling && self.replay_resumes {
            return Some(self.next(0));
        }
        None
    }

    /// Nothing more will come to the panel: the chat is over (or there is none), or the video it
    /// belongs to is no longer the one playing, or its playback ended or failed.
    pub fn over(&self, player_video: &str, phase: &Phase) -> bool {
        self.ended || self.no_chat || self.video_id != player_video || matches!(phase, Phase::Idle | Phase::Ended | Phase::Failed(_))
    }

    fn next(&mut self, delay_ms: u64) -> Poll {
        let gen = self.gen.fetch_add(1, Ordering::Relaxed) + 1;
        Poll { gen, current: self.gen.clone(), video_id: self.video_id.clone(), token: self.token.clone(), delay_ms, replay: self.replay, at_ms: self.pos_ms }
    }

    /// Every frame, with where the video is: brings a replay's messages up to there, and gives
    /// the request for more of them when they run out (or for another place, after a seek).
    pub fn follow(&mut self, pos_ms: u64) -> Option<Poll> {
        if !self.replay || !self.open || self.paused {
            return None;
        }
        let before = std::mem::replace(&mut self.pos_ms, pos_ms);
        let back = pos_ms + BACK_MS < before;
        let past = pos_ms > before + ON_MS && self.queue.back().is_none_or(|m| m.at_ms.unwrap_or(0) < pos_ms);
        if back || past {
            self.messages.clear();
            self.queue.clear();
            self.loading = true;
            self.token = self.seek.clone();
            self.fetching = true;
            return Some(self.next(0));
        }
        self.take_due();
        let low = self.queue.back().is_none_or(|m| m.at_ms.unwrap_or(0) <= pos_ms + AHEAD_MS);
        if self.fetching || !low || self.token.is_empty() {
            return None;
        }
        self.fetching = true;
        Some(self.next(0))
    }

    /// Moves the replay's messages the video has come to into the panel.
    fn take_due(&mut self) {
        while self.queue.front().is_some_and(|m| m.at_ms.unwrap_or(0) <= self.pos_ms) {
            self.messages.extend(self.queue.pop_front());
        }
        self.drop_old();
    }

    fn drop_old(&mut self) {
        if self.messages.len() > KEEP {
            self.messages.drain(..self.messages.len() - KEEP);
        }
    }

    /// A page of a replay, asked for the place `at_ms`.
    fn apply_replay(&mut self, p: LiveChatPage, at_ms: u64) {
        // (A seek made meanwhile shows as one at the next look.)
        self.pos_ms = at_ms;
        self.replay = true;
        self.fetching = false;
        self.seek = p.seek.unwrap_or_default();
        self.queue.retain(|m| !p.removed.contains(&m.id));
        let known: std::collections::HashSet<String> = self.messages.iter().chain(&self.queue).map(|m| m.id.clone()).collect();
        let fresh: Vec<ChatMessage> = p.messages.into_iter().filter(|m| m.id.is_empty() || !known.contains(&m.id)).collect();
        // A page with nothing new is the last one.
        self.token = p.continuation.filter(|_| !fresh.is_empty()).unwrap_or_default();
        self.queue.extend(fresh);
        self.take_due();
    }

    /// A worker's answer for generation `gen` (`Ok(None)`: the video has no live chat): the
    /// messages go in, and the next request comes back to be started (None: the panel closed,
    /// the answer is old, or there is no more chat).
    pub fn apply(&mut self, gen: u64, at_ms: u64, page: Result<Option<LiveChatPage>, String>) -> Option<Poll> {
        if !self.open || gen != self.gen.load(Ordering::Relaxed) {
            return None;
        }
        self.loading = false;
        match page {
            Ok(None) => {
                self.no_chat = true;
                None
            }
            Ok(Some(p)) => {
                self.failures = 0;
                self.error = None;
                self.messages.retain(|m| !p.removed.contains(&m.id));
                if p.seek.is_some() {
                    self.apply_replay(p, at_ms);
                    return None;
                }
                // A reconnect can send messages again: keep each once.
                let recent: std::collections::HashSet<String> = self.messages.iter().rev().take(KEEP).map(|m| m.id.clone()).collect();
                self.messages.extend(p.messages.into_iter().filter(|m| m.id.is_empty() || !recent.contains(&m.id)));
                self.drop_old();
                match p.continuation {
                    Some(t) => {
                        self.token = t;
                        Some(self.next(p.timeout_ms.unwrap_or(DEFAULT_WAIT_MS).clamp(MIN_WAIT_MS, MAX_WAIT_MS)))
                    }
                    None => {
                        self.ended = true;
                        None
                    }
                }
            }
            Err(e) => {
                self.failures += 1;
                if self.failures == 1 {
                    crate::log(&format!("live chat: {e}"));
                }
                self.error = Some(e.to_string());
                Some(self.next((RETRY_STEP_MS * self.failures as u64).min(RETRY_MAX_MS)))
            }
        }
    }
}

/// The chat may be polled: the app is in front with its screen not blanked, and the player is on
/// the chat's video and neither stopped, ended nor failed.
pub fn may_poll(screen_shown: bool, chat_video: &str, player_video: &str, phase: &Phase) -> bool {
    screen_shown && !chat_video.is_empty() && chat_video == player_video && matches!(phase, Phase::Resolving | Phase::Loading | Phase::Playing | Phase::Paused)
}

/// A worker's part of a [`Poll`]: wait, then ask, unless the panel closed meanwhile (the first
/// time, the chat's first continuation is looked up on the web watch page). `Ok(None)`: the
/// video has no live chat. The session is held only to borrow its connection and configuration,
/// not across the requests.
pub fn run(session: &Mutex<Option<yt_core::session::Session>>, poll: Poll) -> Result<Option<LiveChatPage>, String> {
    #[cfg(feature = "sim")]
    if crate::sim::demo::on() {
        return Ok(Some(crate::sim::demo::chat()));
    }
    let given_up = || poll.current.load(Ordering::Relaxed) != poll.gen;
    let until = std::time::Instant::now() + std::time::Duration::from_millis(poll.delay_ms);
    while std::time::Instant::now() < until {
        if given_up() {
            return Err("closed".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    if given_up() {
        return Err("closed".into());
    }
    let (http, cfg) = crate::host::with_session(session, |s| Ok((s.http.clone(), s.cfg.clone()))).map_err(|e| format!("{e:#}"))?;
    let first = match poll.token {
        t if !t.is_empty() => FirstChat { token: t, replay: poll.replay },
        _ => match yt_core::live_chat::first_continuation(&http, &poll.video_id).map_err(|e| format!("{e:#}"))? {
            Some(t) => t,
            None => return Ok(None),
        },
    };
    let page = if first.replay {
        yt_core::live_chat::fetch_replay(&http, &first.token, poll.at_ms).map(|p| LiveChatPage { seek: p.seek.or(Some(first.token)), ..p })
    } else {
        yt_core::live_chat::fetch(&http, &cfg, &first.token).map(|p| LiveChatPage { seek: None, ..p })
    };
    page.map(Some).map_err(|e| format!("{e:#}"))
}

/// Where the panel's list is scrolled. It follows the newest message until the viewer scrolls
/// back; then it stays put, measured from the bottom of the message that was newest then, so new
/// messages (and old ones dropped from the top) do not move what the viewer is reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Scroll {
    anchor: Option<String>,
    /// Distance from the anchor's bottom up to the view's bottom, in pixels.
    above: f32,
}

impl Default for Scroll {
    fn default() -> Self {
        Scroll { anchor: None, above: 0.0 }
    }
}

impl Scroll {
    /// At the newest message, following new ones.
    pub fn following(&self) -> bool {
        self.anchor.is_none()
    }

    /// How far the view's bottom is above the bottom of the list (0: at the newest message).
    /// `bottom_of` gives a message's bottom from the list's top; `total` is the list's height.
    pub fn offset(&mut self, bottom_of: impl Fn(&str) -> Option<f32>, total: f32, view: f32) -> f32 {
        let Some(a) = &self.anchor else { return 0.0 };
        match bottom_of(a) {
            Some(b) => ((total - b) + self.above).clamp(0.0, (total - view).max(0.0)),
            // The anchor was removed or dropped: back to the newest.
            None => {
                self.anchor = None;
                0.0
            }
        }
    }

    /// Moves the view by `by` pixels (positive: back to older messages) from `offset`; reaching
    /// the bottom follows new messages again.
    pub fn scroll_by(&mut self, by: f32, offset: f32, max: f32, newest: Option<&str>) {
        let to = (offset + by).clamp(0.0, max.max(0.0));
        match newest {
            Some(id) if to > 0.5 => {
                self.anchor = Some(id.to_string());
                self.above = to;
            }
            _ => *self = Scroll::default(),
        }
    }

    /// Scrolled back while newer messages arrived below the view.
    pub fn newer_below(&self, newest: Option<&str>) -> bool {
        self.anchor.as_deref().is_some_and(|a| Some(a) != newest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yt_core::live_chat::ChatMessage;

    fn msg(id: &str) -> ChatMessage {
        ChatMessage { id: id.into(), author: "a".into(), text: id.into(), ..Default::default() }
    }

    fn page(ids: &[&str], next: Option<&str>, timeout: Option<u64>) -> LiveChatPage {
        LiveChatPage { messages: ids.iter().map(|i| msg(i)).collect(), removed: vec![], continuation: next.map(str::to_string), timeout_ms: timeout, seek: None }
    }

    #[test]
    fn polls_while_open_and_waits_as_asked() {
        let mut c = Chat::default();
        let p = c.open("v", Some("T0"), 0);
        assert!(c.loading);
        assert_eq!((p.token.as_str(), p.delay_ms), ("T0", 0));
        let p = c.apply(p.gen, 0, Ok(Some(page(&["1", "2"], Some("T1"), Some(8000))))).unwrap();
        assert!(!c.loading);
        assert_eq!((p.token.as_str(), p.delay_ms), ("T1", 8000));
        // Waits out of bounds are brought in.
        let p = c.apply(p.gen, 0, Ok(Some(page(&["3"], Some("T2"), Some(10))))).unwrap();
        assert_eq!(p.delay_ms, MIN_WAIT_MS);
        let p = c.apply(p.gen, 0, Ok(Some(page(&[], Some("T3"), None)))).unwrap();
        assert_eq!(p.delay_ms, DEFAULT_WAIT_MS);
        assert_eq!(c.messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        // Closed: the waiting job sees it gave up, and its answer is dropped.
        c.close();
        assert_ne!(p.current.load(Ordering::Relaxed), p.gen);
        assert!(c.apply(p.gen, 0, Ok(Some(page(&["4"], Some("T4"), None)))).is_none());
        assert_eq!(c.messages.len(), 3);
    }

    #[test]
    fn old_answers_are_dropped_after_reopening() {
        let mut c = Chat::default();
        let first = c.open("v", Some("T0"), 0);
        c.close();
        let second = c.open("v", Some("T0"), 0);
        assert!(c.apply(first.gen, 0, Ok(Some(page(&["x"], Some("T1"), None)))).is_none());
        assert!(c.messages.is_empty());
        assert!(c.apply(second.gen, 0, Ok(Some(page(&["y"], Some("T1"), None)))).is_some());
        // Reopened on the same video: the messages stay and polling goes on from the last token.
        c.close();
        let again = c.open("v", Some("IGNORED"), 0);
        assert_eq!(again.token, "T1");
        assert_eq!(c.messages.len(), 1);
        // Another video starts over.
        c.close();
        let other = c.open("w", Some("W0"), 0);
        assert_eq!(other.token, "W0");
        assert!(c.messages.is_empty());
    }

    #[test]
    fn removed_repeated_and_old_messages() {
        let mut c = Chat::default();
        let p = c.open("v", Some("T0"), 0);
        let ids: Vec<String> = (0..KEEP + 5).map(|i| i.to_string()).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let p = c.apply(p.gen, 0, Ok(Some(page(&refs, Some("T1"), None)))).unwrap();
        assert_eq!(c.messages.len(), KEEP);
        assert_eq!(c.messages[0].id, "5");
        let mut next = page(&["204", "new"], Some("T2"), None);
        next.removed = vec!["10".into()];
        c.apply(p.gen, 0, Ok(Some(next))).unwrap();
        assert_eq!(c.messages.last().unwrap().id, "new");
        assert!(!c.messages.iter().any(|m| m.id == "10"));
        assert_eq!(c.messages.iter().filter(|m| m.id == "204").count(), 1);
    }

    #[test]
    fn failures_retry_slower_and_the_end_stops() {
        let mut c = Chat::default();
        let p = c.open("v", Some("T0"), 0);
        let p = c.apply(p.gen, 0, Err("offline".into())).unwrap();
        assert_eq!((p.token.as_str(), p.delay_ms), ("T0", RETRY_STEP_MS));
        assert!(c.error.is_some());
        let p = c.apply(p.gen, 0, Err("offline".into())).unwrap();
        assert_eq!(p.delay_ms, 2 * RETRY_STEP_MS);
        let mut p = p;
        for _ in 0..10 {
            p = c.apply(p.gen, 0, Err("offline".into())).unwrap();
        }
        assert_eq!(p.delay_ms, RETRY_MAX_MS);
        let p = c.apply(p.gen, 0, Ok(Some(page(&["1"], Some("T1"), None)))).unwrap();
        assert!(c.error.is_none());
        assert!(c.apply(p.gen, 0, Ok(Some(page(&["2"], None, None)))).is_none());
        assert!(c.ended);
        assert_eq!(c.messages.len(), 2);
    }

    #[test]
    fn first_continuation_is_looked_up_and_a_missing_chat_stops() {
        let mut c = Chat::default();
        let p = c.open("v", None, 0);
        assert_eq!((p.video_id.as_str(), p.token.as_str()), ("v", ""));
        assert!(c.apply(p.gen, 0, Ok(None)).is_none());
        assert!(c.no_chat && !c.loading);
        // Opened again: it looks again (the chat may have been turned on meanwhile).
        c.close();
        let p = c.open("v", None, 0);
        assert!(!c.no_chat && c.loading);
        assert_eq!(p.token, "");
    }

    #[test]
    fn polling_stops_while_the_panel_cannot_be_seen() {
        let mut c = Chat::default();
        let p = c.open("v", Some("T0"), 0);
        let p = c.apply(p.gen, 0, Ok(Some(page(&["1"], Some("T1"), Some(8000))))).unwrap();
        // Hidden: the waiting request gives up, its answer is dropped, nothing new starts.
        assert!(c.set_active(false).is_none());
        assert_ne!(p.current.load(Ordering::Relaxed), p.gen);
        assert!(c.apply(p.gen, 0, Ok(Some(page(&["2"], Some("T2"), None)))).is_none());
        assert!(c.set_active(false).is_none());
        // Back: one request at once, with the continuation not yet answered.
        let p = c.set_active(true).unwrap();
        assert_eq!((p.token.as_str(), p.delay_ms), ("T1", 0));
        assert!(c.set_active(true).is_none());
        assert!(c.apply(p.gen, 0, Ok(Some(page(&["2"], Some("T2"), None)))).is_some());
        assert_eq!(c.messages.len(), 2);
        // Closed, or the chat over: coming back starts nothing.
        c.close();
        c.set_active(false);
        assert!(c.set_active(true).is_none());
        let p = c.open("v", Some("T0"), 0);
        c.apply(p.gen, 0, Ok(Some(page(&[], None, None))));
        assert!(c.ended);
        c.set_active(false);
        assert!(c.set_active(true).is_none());
    }

    #[test]
    fn polls_only_over_its_video_playing_on_a_shown_screen() {
        assert!(may_poll(true, "v", "v", &Phase::Playing));
        assert!(may_poll(true, "v", "v", &Phase::Paused));
        assert!(may_poll(true, "v", "v", &Phase::Loading));
        assert!(!may_poll(false, "v", "v", &Phase::Playing));
        assert!(!may_poll(true, "v", "w", &Phase::Playing));
        assert!(!may_poll(true, "", "", &Phase::Playing));
        for ph in [Phase::Idle, Phase::Ended, Phase::Failed("x".into())] {
            assert!(!may_poll(true, "v", "v", &ph));
        }
        let mut c = Chat::default();
        let p = c.open("v", Some("T0"), 0);
        assert!(!c.over("v", &Phase::Playing));
        assert!(c.over("w", &Phase::Playing));
        assert!(c.over("v", &Phase::Ended));
        assert!(c.over("v", &Phase::Failed("x".into())));
        c.apply(p.gen, 0, Ok(None));
        assert!(c.over("v", &Phase::Playing));
    }

    #[test]
    fn scroll_follows_until_scrolled_back() {
        let mut s = Scroll::default();
        let bottoms = |ids: &'static [(&'static str, f32)]| move |id: &str| ids.iter().find(|(i, _)| *i == id).map(|(_, b)| *b);
        // Following: always at the bottom.
        assert_eq!(s.offset(bottoms(&[("a", 100.0), ("b", 200.0)]), 200.0, 50.0), 0.0);
        // Back 30 px from the newest ("b").
        s.scroll_by(30.0, 0.0, 150.0, Some("b"));
        assert!(!s.following());
        assert_eq!(s.offset(bottoms(&[("a", 100.0), ("b", 200.0)]), 200.0, 50.0), 30.0);
        // A message arrives below: the view stays on what it showed (60 px more below it).
        assert_eq!(s.offset(bottoms(&[("a", 100.0), ("b", 200.0), ("c", 260.0)]), 260.0, 50.0), 90.0);
        assert!(s.newer_below(Some("c")));
        // "a" dropped from the top: every bottom moves up, the offset from the bottom does not.
        assert_eq!(s.offset(bottoms(&[("b", 100.0), ("c", 160.0)]), 160.0, 50.0), 90.0);
        // Scrolling back down to the bottom follows again.
        s.scroll_by(-200.0, 90.0, 110.0, Some("c"));
        assert!(s.following() && !s.newer_below(Some("c")));
        // Never past the top.
        s.scroll_by(1000.0, 0.0, 110.0, Some("c"));
        assert_eq!(s.offset(bottoms(&[("b", 100.0), ("c", 160.0)]), 160.0, 50.0), 110.0);
        // The anchor removed: back to the newest.
        assert_eq!(s.offset(bottoms(&[("b", 100.0)]), 100.0, 50.0), 0.0);
        assert!(s.following());
    }

    fn at(id: &str, secs: u64) -> ChatMessage {
        ChatMessage { at_ms: Some(secs * 1000), ..msg(id) }
    }

    fn replayed(msgs: &[(&str, u64)], next: Option<&str>) -> Result<Option<LiveChatPage>, String> {
        Ok(Some(LiveChatPage { messages: msgs.iter().map(|(i, s)| at(i, *s)).collect(), continuation: next.map(str::to_string), seek: Some("SEEK".into()), ..Default::default() }))
    }

    fn shown(c: &Chat) -> Vec<&str> {
        c.messages.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn a_replay_goes_with_the_video() {
        let mut c = Chat::default();
        let p = c.open("v", None, 100_000);
        assert_eq!((p.replay, p.at_ms), (false, 100_000), "the watch page says that it is a replay");
        assert!(c.follow(101_000).is_none());
        assert!(c.apply(p.gen, p.at_ms, replayed(&[("a", 80), ("b", 101), ("c", 180)], Some("N1"))).is_none());
        assert!(!c.over("v", &Phase::Playing));
        assert_eq!(shown(&c), ["a"]);
        assert!(c.follow(102_000).is_none(), "messages for more than half a minute");
        assert_eq!(shown(&c), ["a", "b"]);
        // They run out: the next page, once.
        let p = c.follow(111_000).or_else(|| c.follow(120_000)).or_else(|| c.follow(129_000)).or_else(|| c.follow(138_000)).or_else(|| c.follow(147_000)).or_else(|| c.follow(151_000)).unwrap();
        assert_eq!((p.token.as_str(), p.replay, p.at_ms), ("N1", true, 151_000));
        assert!(c.follow(152_000).is_none());
        c.apply(p.gen, p.at_ms, replayed(&[("c", 180), ("d", 400)], Some("N2")));
        c.follow(160_000);
        assert_eq!(shown(&c), ["a", "b"]);
        // On to a place within the queue: what was said until there comes.
        assert!(c.follow(300_000).is_none());
        assert_eq!(shown(&c), ["a", "b", "c"]);
        // Back: from there again.
        let p = c.follow(20_000).unwrap();
        assert_eq!((p.token.as_str(), p.at_ms), ("SEEK", 20_000));
        assert!(c.messages.is_empty() && c.loading);
        // Far on, before the answer came: that one is dropped.
        let q = c.follow(900_000).unwrap();
        assert!(c.apply(p.gen, p.at_ms, replayed(&[("x", 10)], None)).is_none());
        assert!(c.messages.is_empty());
        c.apply(q.gen, q.at_ms, replayed(&[("y", 890), ("z", 905)], Some("N3")));
        assert_eq!(shown(&c), ["y"]);
        // A page with nothing new is the last.
        let p = c.follow(901_000).unwrap();
        c.apply(p.gen, p.at_ms, replayed(&[("z", 905)], Some("N4")));
        assert!(c.follow(906_000).is_none());
        assert_eq!(shown(&c), ["y", "z"]);
        assert!(!c.over("v", &Phase::Playing), "a seek back brings messages again");
    }

    #[test]
    fn a_hidden_replay_asks_again_only_for_what_was_on_its_way() {
        let mut c = Chat::default();
        let p = c.open("v", None, 0);
        c.apply(p.gen, 0, replayed(&[("a", 0), ("b", 500)], Some("N")));
        c.set_active(false);
        assert!(c.follow(1000).is_none());
        assert!(c.set_active(true).is_none());
        let p = c.follow(500_000).unwrap();
        assert_eq!(p.token, "N");
        c.set_active(false);
        assert_eq!(c.set_active(true).unwrap().token, "N");
    }
}
