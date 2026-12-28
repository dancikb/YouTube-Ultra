//! "Daily watch limit" (Settings > Accounts & child mode): how many minutes the TV plays videos in a
//! day. Five minutes before the end it says so; then the video closes, and no other starts until
//! midnight or until someone adds time (with the settings PIN, when there is one). In child mode and
//! on a YouTube Kids profile no time can be added.
//!
//! The limit is an account's own setting, and what was watched is counted per account (one
//! person's evening does not use up another's), in a file so that turning the TV off and on does
//! not start the day again. With a settings PIN, a limited account is not left without it
//! (`Settings::switch_locked`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The setting's choices, in minutes (0: no limit).
pub const CHOICES: &[u32] = &[0, 15, 30, 45, 60, 90, 120, 150, 180, 240, 300, 360];
/// What can be added once the time is up, in minutes (0: no limit for the rest of today).
const EXTRA: &[u32] = &[15, 30, 60, 0];
/// The notice comes this long before the end.
const NOTICE_SECS: u64 = 5 * 60;
/// Written after this much more was watched (and whenever playing stops).
const SAVE_SECS: u64 = 30;
/// Two looks further apart than this were not one stretch of playing (the app was asleep).
const GAP_MS: u32 = 5000;

const FILE_NAME: &str = "watch_limit.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Day {
    /// Days since 1970, in the TV's time zone.
    day: i64,
    watched_secs: u64,
    /// Time added today.
    extra_secs: u64,
    /// No limit for the rest of today.
    lifted: bool,
}

/// The file: the day of the account in use, and the other accounts' ones.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Days {
    #[serde(flatten)]
    today: Day,
    /// Whose `today` is (empty: a guest); `None`: a file from when the TV had one count.
    viewer: Option<String>,
    others: BTreeMap<String, Day>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The time ends in a few minutes.
    Soon,
    /// It is over: what plays stops.
    Over,
}

#[derive(Debug, Default)]
pub struct WatchLimit {
    today: Day,
    viewer: Option<String>,
    others: BTreeMap<String, Day>,
    /// Less than a second of playing, and when it was last looked at.
    ms: u32,
    seen: Option<u32>,
    saved_secs: u64,
    noticed: bool,
    path: Option<PathBuf>,
}

/// Today, as days since 1970 where the TV is.
pub fn today() -> i64 {
    (yt_core::fsutil::now_secs() as i64 + crate::screens::common::local_offset_secs()).div_euclid(86_400)
}

/// "45 minutes", "2 hours", "1 h 30 min", or "Off".
pub fn label(mins: u32) -> String {
    let tr = crate::i18n::tr;
    match (mins / 60, mins % 60) {
        (0, 0) => tr("Off").to_string(),
        (0, m) => tr("{} minutes").replace("{}", &m.to_string()),
        (1, 0) => tr("1 hour").to_string(),
        (h, 0) => tr("{} hours").replace("{}", &h.to_string()),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// The time on offer once it is up; `child`: child mode or a YouTube Kids profile.
pub fn extra(child: bool) -> &'static [u32] {
    if child { &[] } else { EXTRA }
}

impl WatchLimit {
    pub fn load() -> WatchLimit {
        let path = yt_core::paths::data_file(FILE_NAME);
        let Days { today, viewer, others } = yt_core::fsutil::load_json_or_default(&path);
        WatchLimit { saved_secs: today.watched_secs, today, viewer, others, path: Some(path), ..Default::default() }
    }

    fn save(&mut self) {
        self.saved_secs = self.today.watched_secs;
        if let Some(p) = &self.path {
            let days = Days { today: self.today.clone(), viewer: self.viewer.clone(), others: self.others.clone() };
            if let Err(e) = yt_core::fsutil::save_json(p, &days) {
                crate::log(&format!("watch limit: {e:#}"));
            }
        }
    }

    /// The account in use from now on (empty: a guest): its own count goes on.
    pub fn set_viewer(&mut self, id: &str) {
        if self.viewer.as_deref() == Some(id) {
            return;
        }
        if let Some(old) = self.viewer.replace(id.to_string()) {
            let next = self.others.remove(id).unwrap_or_default();
            self.others.insert(old, std::mem::replace(&mut self.today, next));
            self.ms = 0;
            self.seen = None;
            self.noticed = false;
        }
        self.save();
    }

    fn turn_day(&mut self, day: i64) {
        if self.today.day != day {
            self.today = Day { day, ..Default::default() };
            self.others.retain(|_, d| d.day == day);
            self.noticed = false;
            self.save();
        }
    }

    /// Seconds left today (None: no limit).
    fn left(&self, limit_mins: u32) -> Option<u64> {
        (limit_mins > 0 && !self.today.lifted).then(|| (limit_mins as u64 * 60 + self.today.extra_secs).saturating_sub(self.today.watched_secs))
    }

    pub fn watched_mins(&self) -> u32 {
        (self.today.watched_secs / 60) as u32
    }

    /// Nothing may play now.
    pub fn over(&mut self, limit_mins: u32, day: i64) -> bool {
        self.turn_day(day);
        self.left(limit_mins) == Some(0)
    }

    /// Once per frame: `now` in ms, whether a video plays.
    pub fn tick(&mut self, now: u32, playing: bool, limit_mins: u32, day: i64) -> Option<Event> {
        let before = std::mem::replace(&mut self.seen, playing.then_some(now));
        if !playing {
            if self.today.watched_secs != self.saved_secs {
                self.save();
            }
            return None;
        }
        self.turn_day(day);
        self.ms += before.map(|t| now.wrapping_sub(t)).filter(|d| *d <= GAP_MS).unwrap_or(0);
        self.today.watched_secs += (self.ms / 1000) as u64;
        self.ms %= 1000;
        if self.today.watched_secs >= self.saved_secs + SAVE_SECS {
            self.save();
        }
        match self.left(limit_mins)? {
            0 => Some(Event::Over),
            s if s <= NOTICE_SECS && !self.noticed => {
                self.noticed = true;
                Some(Event::Soon)
            }
            s => {
                // Time was added, or the limit raised: the notice comes again before the new end.
                self.noticed &= s <= NOTICE_SECS;
                None
            }
        }
    }

    /// Adds time from now on (0: no limit for the rest of today).
    pub fn grant(&mut self, mins: u32, limit_mins: u32, day: i64) {
        self.turn_day(day);
        if mins == 0 {
            self.today.lifted = true;
        } else {
            // From what was watched, not from the limit: a limit lowered under it would eat the
            // time just added.
            let used = self.today.watched_secs.max(limit_mins as u64 * 60 + self.today.extra_secs);
            self.today.extra_secs = (used + mins as u64 * 60).saturating_sub(limit_mins as u64 * 60);
        }
        self.noticed = false;
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays `secs` seconds; the events that came.
    fn play(w: &mut WatchLimit, clock: &mut u32, secs: u32, limit: u32, day: i64) -> Vec<Event> {
        let mut out = Vec::new();
        for _ in 0..secs * 2 {
            *clock = clock.wrapping_add(500);
            out.extend(w.tick(*clock, true, limit, day));
        }
        out.dedup();
        out
    }

    #[test]
    fn a_day_of_watching() {
        // (The clock wraps on the way.)
        let (mut w, mut c) = (WatchLimit::default(), u32::MAX - 60_000);
        assert!(play(&mut w, &mut c, 24 * 60, 30, 1).is_empty());
        assert_eq!(w.watched_mins(), 23, "the first look starts the count");
        assert_eq!(play(&mut w, &mut c, 120, 30, 1), [Event::Soon]);
        assert!(!w.over(30, 1));
        assert_eq!(play(&mut w, &mut c, 300, 30, 1), [Event::Over]);
        assert!(w.over(30, 1));
        // Tomorrow starts anew, and so does a day with no limit.
        assert!(!w.over(0, 1));
        assert!(!w.over(30, 2));
    }

    #[test]
    fn only_playing_counts() {
        let (mut w, mut c) = (WatchLimit::default(), 0);
        play(&mut w, &mut c, 60, 30, 1);
        let was = w.today.watched_secs;
        for _ in 0..100 {
            c += 1000;
            w.tick(c, false, 30, 1);
        }
        // A pause, or an hour asleep, is not watched.
        c += 3_600_000;
        w.tick(c, true, 30, 1);
        c += 3_600_000;
        w.tick(c, true, 30, 1);
        assert_eq!(w.today.watched_secs, was);
    }

    #[test]
    fn each_account_has_its_own_minutes() {
        let (mut w, mut c) = (WatchLimit::default(), 0);
        play(&mut w, &mut c, 10 * 60, 0, 1);
        w.set_viewer("parent");
        assert_eq!(w.watched_mins(), 9, "a count from before goes to the account in use");
        w.set_viewer("kid");
        assert_eq!(w.watched_mins(), 0);
        play(&mut w, &mut c, 31 * 60, 30, 1);
        assert!(w.over(30, 1));
        w.set_viewer("parent");
        assert!(!w.over(30, 1));
        // Coming back does not start the day again; the next day does.
        w.set_viewer("kid");
        assert!(w.over(30, 1));
        w.set_viewer("parent");
        assert!(!w.over(30, 2));
        w.set_viewer("kid");
        assert!(!w.over(30, 2));
    }

    #[test]
    fn the_file_reads_as_before() {
        let d: Days = serde_json::from_str(r#"{"day":5,"watched_secs":60,"extra_secs":0,"lifted":false}"#).unwrap();
        assert_eq!((d.today.day, d.today.watched_secs, d.viewer), (5, 60, None));
        let d = Days { today: Day { day: 6, ..Default::default() }, viewer: Some("a".into()), others: [("b".to_string(), Day::default())].into() };
        assert_eq!(serde_json::from_str::<Days>(&serde_json::to_string(&d).unwrap()).unwrap(), d);
    }

    #[test]
    fn a_child_is_offered_no_more_time() {
        assert!(extra(true).is_empty());
        assert_eq!(extra(false), [15, 30, 60, 0]);
    }

    #[test]
    fn added_time_runs_from_now() {
        let (mut w, mut c) = (WatchLimit::default(), 0);
        play(&mut w, &mut c, 61 * 60, 60, 1);
        assert!(w.over(60, 1));
        w.grant(15, 60, 1);
        assert_eq!(w.left(60).map(|s| s / 60), Some(15));
        assert_eq!(play(&mut w, &mut c, 11 * 60, 60, 1), [Event::Soon], "said again before the new end");
        // The limit was lowered meanwhile: fifteen more minutes are still fifteen.
        w.grant(15, 30, 1);
        assert!(w.left(30).unwrap() >= 15 * 60);
        w.grant(0, 30, 1);
        assert_eq!(w.left(30), None);
        assert!(!w.over(30, 1));
    }
}
