//! Full-screen playback with an auto-hiding overlay (HUD).
//!
//! Keys: OK shows the HUD, or toggles pause when it is up; Left/Right seek (HUD shows the target);
//! Up opens the player options; Play/Pause/FF/RW remote keys work directly; BACK hides the HUD
//! first, then closes the player (which stops playback).

use super::common;
use crate::host::{YtArg, YtFx, YtHost};
use crate::play_queue::PlayQueue;
use crate::player::Phase;
use crate::settings::{KeyPair, OkAction, PlaybackMode};
use crate::ui;
use plx_machine::machine::{
    Canon, Cx, Edge, Effects, EntryId, FocusKey, Fx, GroupId, Handled, InputEvent, InputKind, Key, LogicalState, Machine, NavOp, ScreenEvent,
    TimerId,
};
use plx_ui::frame::Budget;
use plx_ui::screen::{At, Dir, DrawFrame, Focusable, GroupSpec, Placed, RenderStrategy, Screen, Step};
use plx_ui::Rect;
use std::borrow::Cow;

const T_HIDE: TimerId = TimerId(1);
const T_TICK: TimerId = TimerId(2);
/// OK held this long on a suggestion opens its menu (as on a card) instead of playing it.
const T_SUGG_HOLD: TimerId = TimerId(3);
/// OK held on the subtitles button ("Hold OK on the player's Subtitles button for the languages").
const T_CC_HOLD: TimerId = TimerId(4);
const SUGG_HOLD_MS: u32 = 500;
/// OK held on a button that can be moved: it is lifted.
const T_BTN_HOLD: TimerId = TimerId(5);
/// The pointer moved this far with its button held drags the button under it.
pub(super) const DRAG_PX: f32 = 60.0;
/// A carried button goes back when no key came for this long: the controls do not stay up for good.
const CARRY_IDLE_MS: u32 = 60_000;

const WCODE_PLAY: u32 = 450;
const WCODE_PAUSE: u32 = 72;
const WCODE_PLAYPAUSE: u32 = 261;
const WCODE_FF: u32 = 451;
const WCODE_RW: u32 = 452;
pub(crate) const WCODE_STOP: [u32; 3] = [120, 260, 413];
const WCODE_CH_UP: u32 = 300;
const WCODE_CH_DOWN: u32 = 301;

struct State(String);
impl LogicalState for State {
    fn write(&self, c: &mut Canon) {
        c.str(&self.0);
    }
    fn probe(&self, out: &mut String) {
        out.push_str(&self.0);
    }
}

pub(crate) mod carry;
pub(crate) mod hud;
mod seek_line;
mod up_next;

pub struct PlayerScreen {
    entry: EntryId,
    /// The focus, gliding from button to button.
    lens: crate::motion::Lens,
    video_id: String,
    playlist: Option<String>,
    hud: bool,
    ended_handled: bool,
    /// A page is over the player (Info, comments, chapters): its timers still run, but a page
    /// operation would act on that page, not on the player (a Replace swapped the Info page out
    /// and left this player running under the next one), so the end waits until it is uncovered.
    covered: bool,
    /// BACK left the player at this time (ms) with the mini player available: an Unmount that
    /// follows within a moment hands the video to it instead of stopping. A time, not a flag:
    /// the page goes a few frames after the key, and a mark that outlived a BACK that led
    /// nowhere must not turn a later Stop into a mini player.
    minimize_at: Option<u32>,
    /// Show the storyboard preview until this time (ms, views.now_ms clock).
    preview_until: u32,
    /// "Confirm seeking with OK": where OK will jump (ms).
    seek_target: Option<u64>,
    /// Last Magic Remote pointer position (OSD button hover).
    pointer: Option<(f32, f32)>,
    /// Keyboard selection on the OSD buttons (see [`osd_button`] for the order).
    osd_sel: Option<usize>,
    /// Keyboard selection in the rows under the controls (Down from the lower row): the column,
    /// and the row by its kind ([`rows`]: the playing playlist first, then the suggestions), so
    /// a row that appears or goes (the playlist loading) does not move the selection to another.
    sugg_sel: Option<usize>,
    sugg_kind: RowKind,
    /// How far the rows have come up over the controls (0: the controls, 1: the rows), and the
    /// first row on the screen, gliding.
    rise: crate::motion::Follow<1>,
    top_row: crate::motion::Follow<1>,
    /// The controls fading in and out, their buttons while seeking, and the button that was
    /// selected as they went.
    shown: crate::motion::Follow<1>,
    full: crate::motion::Follow<1>,
    last_sel: Option<usize>,
    /// The subtitles and the details panel making room for the controls.
    sub_bottom: crate::motion::Follow<1>,
    details_top: crate::motion::Follow<1>,
    /// Where the rows' cards were drawn last frame (pointer clicks): ((row, column), rect).
    row_rects: Vec<((RowKind, usize), Rect)>,
    /// OK went down on this suggestion: it plays on release, or its menu opens when held. `true`
    /// once the menu opened (the release then does nothing).
    sugg_press: Option<(usize, bool)>,
    /// OK went down on the subtitles button, which has a hold of its own ([`Self::ok_osd`]).
    cc_press: bool,
    /// OK went down on this button: it is pressed on release, or lifted when held.
    btn_press: Option<usize>,
    /// Where the pointer pressed a button.
    press_at: Option<(f32, f32)>,
    /// The lifted button whose menu is up.
    held: Option<usize>,
    /// The button on its way through the lines.
    carry: Option<carry::Carry>,
    /// The button drawn lifted (until it is back in its line), and how far it is.
    lifted: Option<usize>,
    lift: crate::motion::Follow<1>,
    /// The buttons on the way to their places, while their order changes; the order and where they
    /// were drawn last, for the way's beginning.
    slots: std::collections::HashMap<usize, crate::motion::Follow<2>>,
    sliding: bool,
    order: Vec<usize>,
    drawn: std::collections::HashMap<usize, [f32; 2]>,
    /// Screen dimming: the picture is dimmed now, and the last key press (views.now_ms clock).
    dimmed: bool,
    /// Opened, not drawn yet ([`STAYS_DARK`] is over with its first frame).
    fresh: bool,
    last_key_ms: u32,
    /// Pointer jitter guard (see the Pointer event).
    ptr_quiet: bool,
    ptr_anchor: Option<(f32, f32)>,
    /// "Leave with a double BACK": when the first BACK was pressed (views.now_ms clock).
    back_armed: Option<u32>,
    /// The release of that first BACK is swallowed too.
    back_swallow_up: bool,
    /// The buttons as drawn last frame, for the pointer (none while they are hidden).
    cells: Vec<hud::Cell>,
    /// The seek bar's played stretch, on its way to where a resuming video goes on.
    seek_line: seek_line::SeekLine,
    /// The last focused button of the row above the seek bar: Up from the bar goes back to it.
    osd_mem: Option<usize>,
    /// The button whose menu or page is open over the player: focused again when it closes
    /// (`Uncover`), rather than the seek bar (#48).
    osd_back: Option<usize>,
    /// Seeking from the bar shows only the bar and the times (and the storyboard frame), until
    /// another key than the seek keys is pressed.
    compact: bool,
    /// A seek key held down speeds up 1.5 times every second: (direction, when the step last
    /// grew, the step in ms). `seek_repeat`: this key is a repeat.
    seek_run: Option<(i64, u32, i64)>,
    seek_repeat: bool,
    /// The card of the video that follows, counting down.
    up_next: Option<up_next::UpNext>,
    state: State,
}

impl PlayerScreen {
    pub fn new(entry: EntryId, video_id: String, playlist: Option<String>) -> Self {
        PlayerScreen {
            lens: Default::default(),
            entry,
            state: State(video_id.clone()),
            video_id,
            playlist,
            hud: true,
            ended_handled: false,
            covered: false,
            minimize_at: None,
            preview_until: 0,
            seek_target: None,
            pointer: None,
            osd_sel: None,
            sugg_sel: None,
            sugg_kind: RowKind::Suggestions,
            rise: Default::default(),
            top_row: Default::default(),
            shown: Default::default(),
            full: Default::default(),
            last_sel: None,
            sub_bottom: Default::default(),
            details_top: Default::default(),
            row_rects: Vec::new(),
            sugg_press: None,
            cc_press: false,
            btn_press: None,
            press_at: None,
            held: None,
            carry: None,
            lifted: None,
            lift: Default::default(),
            slots: Default::default(),
            sliding: false,
            order: Vec::new(),
            drawn: Default::default(),
            dimmed: false,
            fresh: false,
            last_key_ms: 0,
            ptr_quiet: false,
            ptr_anchor: None,
            back_armed: None,
            back_swallow_up: false,
            cells: Vec::new(),
            seek_line: Default::default(),
            osd_mem: None,
            osd_back: None,
            compact: false,
            seek_run: None,
            seek_repeat: false,
            up_next: None,
        }
    }

    /// The "Video details" panel is shown: switched on, and not over the audio-only black
    /// screen. It stays up while it is on; it moves a little every minute
    /// (`video_details::drift`) so it does not stay on the same OLED pixels.
    fn details_shown(&self, cx: &Cx<'_, YtHost>) -> bool {
        cx.views.store.settings.video_details && !cx.views.player.audio_only
    }

    /// Playing through a list of Shorts.
    fn in_shorts(&self, cx: &Cx<'_, YtHost>) -> bool {
        cx.views.store.play_queue.as_ref().is_some_and(|q| q.shorts && q.contains(&self.video_id))
    }

    fn show_hud(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        self.hud = true;
        // 0 = never hide.
        let secs = cx.views.store.settings.hud_timeout_secs;
        fx.push(Fx::CancelTimer(T_HIDE));
        if secs > 0 {
            fx.push(Fx::Timer { id: T_HIDE, after_ms: secs * 1000 });
        }
        // One tick chain only: timers are not deduplicated, and every key / pointer move lands here.
        fx.push(Fx::CancelTimer(T_TICK));
        fx.push(Fx::Timer { id: T_TICK, after_ms: 500 });
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// Previous / next video of the list this one was started from, in play order.
    fn step_queue(&mut self, dir: i32, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        self.drop_seek_target();
        let Some(q) = cx.views.store.play_queue.as_ref().filter(|q| q.contains(&self.video_id)) else {
            fx.push(Fx::App(YtFx::Toast("No other videos in this list".into())));
            return;
        };
        match q.step(&self.video_id, dir, false) {
            Some(v) => go_to(v.clone(), q.playlist_id.clone(), cx, fx),
            None => fx.push(Fx::App(YtFx::Toast(if dir < 0 { "This is the first video".into() } else { "This is the last video".into() }))),
        }
    }

    fn seek(&mut self, dir: i64, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let step = cx.views.store.settings.seek_step_secs.max(1) as i64 * 1000;
        let step = self.held_step(dir, step, cx.views.now_ms);
        self.compact = true;
        let st = cx.views.player;
        if cx.views.store.settings.seek_confirm && !st.live && st.duration_ms > 0 {
            // "Confirm seeking with OK": the target moves on the bar; OK jumps there.
            let from = self.seek_target.unwrap_or(st.shown_ms()) as i64;
            self.seek_target = Some((from + dir * step).clamp(0, st.duration_ms as i64) as u64);
            self.preview_until = u32::MAX;
            self.show_hud(cx, fx);
            return;
        }
        fx.push(Fx::App(YtFx::SeekBy(dir * step)));
        self.preview_until = cx.views.now_ms + 1500;
        self.show_hud(cx, fx);
    }

    /// The step of this seek: `base` for a new press; while the key is held (repeats in the same
    /// direction) it grows 1.5 times every second, as SmartTube's `calculateSeekIncrement` does.
    fn held_step(&mut self, dir: i64, base: i64, now: u32) -> i64 {
        match self.seek_run {
            Some((d, since, s)) if self.seek_repeat && d == dir => {
                if now.wrapping_sub(since) >= 1000 {
                    let s = s * 3 / 2;
                    self.seek_run = Some((dir, now, s));
                    s
                } else {
                    s
                }
            }
            _ => {
                self.seek_run = Some((dir, now, base));
                base
            }
        }
    }

    /// The seek target waiting for OK, put down (BACK, the controls hidden).
    fn drop_seek_target(&mut self) -> bool {
        self.preview_until = 0;
        self.seek_target.take().is_some()
    }

    /// CH+ / CH- or fast-forward / rewind, as the settings have them (`dir`: -1 back, 1 on).
    fn key_pair(&mut self, what: KeyPair, dir: i32, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        match what {
            KeyPair::Video => self.step_queue(dir, cx, fx),
            KeyPair::Seek => self.seek(dir as i64, cx, fx),
            KeyPair::Speed => {
                fx.push(Fx::App(YtFx::SetSpeed(super::menu::step_speed(cx.views.player.rate, dir))));
                self.show_hud(cx, fx);
            }
            KeyPair::Chapter => {
                let st = cx.views.player;
                let Some(w) = st.extras.watch.as_ref().filter(|w| !w.chapters.is_empty()) else {
                    return self.seek(dir as i64, cx, fx);
                };
                let pos = st.shown_ms();
                let at = yt_core::watch::chapter_at(&w.chapters, pos).unwrap_or(0);
                let to = if dir > 0 {
                    w.chapters.get(at + 1).map(|c| c.start_ms)
                } else if pos.saturating_sub(w.chapters[at].start_ms) > 3000 {
                    // Back within a chapter: its start first, as players do.
                    Some(w.chapters[at].start_ms)
                } else {
                    Some(w.chapters[at.saturating_sub(1)].start_ms)
                };
                if let Some(to) = to {
                    self.drop_seek_target();
                    fx.push(Fx::App(YtFx::SeekTo(to)));
                    self.preview_until = cx.views.now_ms + 1500;
                    self.show_hud(cx, fx);
                }
            }
        }
    }
}

/// What the player's buttons do ([`hud`] places and draws them).
const OSD_PLAY: usize = 0;
const OSD_PREV: usize = 1;
const OSD_NEXT: usize = 2;
const OSD_REPEAT: usize = 3;
const OSD_SPEED: usize = 4;
const OSD_DIM: usize = 5;
const OSD_CHAPTERS: usize = 6;
const OSD_COMMENTS: usize = 7;
const OSD_SEARCH: usize = 8;
const OSD_OPTIONS: usize = 9;
const OSD_CHANNEL: usize = 10;
const OSD_LIKE: usize = 11;
const OSD_DISLIKE: usize = 12;
const OSD_CC: usize = 13;
const OSD_SAVE: usize = 14;
const OSD_SUBSCRIBE: usize = 15;
const OSD_INFO: usize = 16;
const OSD_SB: usize = 17;
const OSD_QUALITY: usize = 18;
const OSD_ZOOM: usize = 19;
/// Skip back and on by the seek step.
const OSD_BACK: usize = 20;
const OSD_FWD: usize = 21;
const OSD_SLEEP: usize = 22;
const OSD_DOWNLOAD: usize = 23;
/// What comes next: the queue, the playlist, the suggestions.
const OSD_QUEUE: usize = 24;
/// A live stream's place: how far behind live it is, and back to live.
const OSD_LIVE: usize = 25;

/// What comes next peeking in at the foot of the controls: its top, and a card's width.
const PEEK_Y: f32 = 1012.0;
const PEEK_W: f32 = 320.0;
/// A card's width in the rows, once they are up.
const ROW_CARD_W: f32 = 400.0;
const ROW_CARD_H: f32 = 225.0;
/// From one of the rows to the next.
const ROW_PITCH: f32 = 458.0;

/// YouTube's "most replayed" graph, a soft curve standing on the seek bar (`bar`), at most
/// `height` tall. Over a SponsorBlock segment marked on the bar it takes the segment's colour,
/// so a peak that is only a sponsor read (or the highlight) shows as one. Fainter while the bar
/// does not have the focus (a button has it).
fn draw_most_replayed(p: plx_ui::Painter, bar: Rect, height: f32, heat: &[yt_core::watch::HeatMarker], duration_ms: u64, segments: Option<&[yt_core::ext::sponsorblock::Segment]>, settings: &crate::settings::Settings, focused: bool) {
    let k = if focused { 1.0 } else { 0.6 };
    if heat.len() < 2 || duration_ms == 0 {
        return;
    }
    // The intensity at a time: a Catmull-Rom curve through the stretches' middles (a soft curve,
    // as YouTube draws it, not a line with a corner at each of the hundred points).
    let at = |ms: f32| -> f32 {
        let mid = |m: &yt_core::watch::HeatMarker| m.start_ms as f32 + m.duration_ms as f32 / 2.0;
        let n = heat.len();
        let i = heat.partition_point(|m| mid(m) <= ms);
        if i == 0 {
            return heat[0].intensity;
        }
        if i >= n {
            return heat[n - 1].intensity;
        }
        let v = |j: usize| heat[j.min(n - 1)].intensity;
        let (p0, p1, p2, p3) = (v(i.saturating_sub(2)), v(i - 1), v(i), v(i + 1));
        let t = ((ms - mid(&heat[i - 1])) / (mid(&heat[i]) - mid(&heat[i - 1])).max(1.0)).clamp(0.0, 1.0);
        let (t2, t3) = (t * t, t * t * t);
        let y = 0.5 * (2.0 * p1 + (p2 - p0) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (3.0 * (p1 - p2) + p3 - p0) * t3);
        y.clamp(0.0, 1.0)
    };
    let ranged: Vec<_> = segments.into_iter().flatten().filter(|s| s.is_ranged()).collect();
    let base = bar.y - 3.0;
    // Everything the picture shows, for the cached texture's key.
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for m in heat {
            (m.start_ms, m.duration_ms, m.intensity.to_bits()).hash(&mut h);
        }
        for s in &ranged {
            (s.start_ms, s.end_ms, settings.sb_colour(&s.category).map(f32::to_bits)).hash(&mut h);
        }
        (duration_ms, focused, ui::dim_level().to_bits()).hash(&mut h);
        [bar.x, bar.w, base, height].map(f32::to_bits).hash(&mut h);
        h.finish()
    };
    let area = Rect::new(bar.x, base - height - 1.0, bar.w, height + 1.0);
    // One pixel wide columns; the top pixel of each is as opaque as the height reaches into it,
    // so the curve's edge is smooth. Thousands of rects: drawn once into a texture per key.
    p.cached_region(Some(key), area, |p| {
        let mut x = bar.x;
        while x < bar.x + bar.w {
            let ms = (x + 0.5 - bar.x) / bar.w * duration_ms as f32;
            let h = 2.0 + (height - 2.0) * at(ms);
            let col = match ranged.iter().find(|s| (s.start_ms as f32..s.end_ms as f32).contains(&ms)) {
                Some(seg) => {
                    let c = settings.sb_colour(&seg.category);
                    [c[0], c[1], c[2], 0.6 * k]
                }
                None => [1.0, 1.0, 1.0, 0.3 * k],
            };
            let full = h.floor();
            ui::fill(p, Rect::new(x, base - full, 1.0, full), 0.0, col);
            let frac = h - full;
            if frac > 0.02 {
                ui::fill(p, Rect::new(x, base - full - 1.0, 1.0, 1.0), 0.0, [col[0], col[1], col[2], col[3] * frac]);
            }
            x += 1.0;
        }
    });
}
/// A button a YouTube Kids profile has no use for: rating, subscribing, saving to a playlist
/// and comments (YouTube Kids has none of them).
fn kids_off(cx: &Cx<'_, YtHost>, i: usize) -> bool {
    cx.views.store.kids && matches!(i, OSD_LIKE | OSD_DISLIKE | OSD_SUBSCRIBE | OSD_SAVE | OSD_COMMENTS)
}

/// The video's suggestions, flattened into one row (videos only).
fn suggestions(cx: &Cx<'_, YtHost>) -> Vec<yt_core::model::Item> {
    let Some(w) = cx.views.player.extras.watch.as_ref() else { return Vec::new() };
    let mut out: Vec<yt_core::model::Item> = Vec::new();
    for it in w.suggestions.iter().flat_map(|s| s.items.iter()) {
        if matches!(it.endpoint, Some(yt_core::model::Endpoint::Watch { .. })) && !out.iter().any(|o| o.id == it.id) && it.id != w.video_id && !crate::ai_channels::reported(it) {
            out.push(it.clone());
        }
    }
    out
}



thread_local! {
    /// Videos played in this run, oldest first (the "previous" button walks back through it).
    static PLAYED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The next player was started by this one (end of video, next / previous), not opened.
    static MOVED_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The video that starts on a screen the dimming has dark: it stays so until a key (#82).
    static STAYS_DARK: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// The player opened last: the one it replaced goes after it and must not take back the
    /// dimming the new one published.
    static NEWEST: std::cell::Cell<Option<EntryId>> = const { std::cell::Cell::new(None) };
}

/// `video_id` follows by itself in a player of its own (the next video, or the same one started
/// again): a dim that a key lifts carries over to it. `dim`: [`ui::player_dim`]. (A partial dim
/// switched on at once has its setting for that.)
pub fn carry_dim(video_id: &str, dim: (f32, bool)) {
    let dark = dim.0 > 0.0 && dim.1;
    STAYS_DARK.with(|d| *d.borrow_mut() = dark.then(|| video_id.to_string()));
}

/// Whether the player opening for `video_id` starts dark. (Kept until that player has drawn:
/// [`dark`] covers the change of pages between the two.)
fn starts_dark(video_id: &str) -> bool {
    STAYS_DARK.with(|d| d.borrow().as_deref() == Some(video_id))
}

/// The player's screen is black, or stays so while one player gives way to the next: nothing may
/// shine through between the two.
pub fn dark() -> bool {
    ui::player_dim().0 >= 1.0 || STAYS_DARK.with(|d| d.borrow().is_some())
}

/// The player moves on to another video (replacing itself).
fn go_to(video_id: String, playlist: Option<String>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
    if let Some(thumb) = item_of(&video_id, cx).and_then(|it| it.thumbnail) {
        crate::opening::follow(&video_id, &thumb);
    }
    MOVED_ON.with(|m| m.set(true));
    carry_dim(&video_id, ui::player_dim());
    fx.push(Fx::Nav(NavOp::Replace(YtArg::Player { video_id, playlist })));
}

/// `id` starts playing: it joins the videos played in this run, unless it is the newest of them.
pub(crate) fn note_played(id: &str) {
    PLAYED.with(|h| {
        let mut h = h.borrow_mut();
        if h.last().map(String::as_str) != Some(id) {
            h.push(id.to_string());
            if h.len() > 100 {
                h.remove(0);
            }
        }
    });
}

/// What follows `current` in playback mode `mode` (`next_up`), from what the store and the
/// player know. No screen is needed to ask.
pub(crate) fn end_action(store: &crate::store::Store, player: &crate::host::PlayerView, current: &str, mode: PlaybackMode, loop_short: bool, now_ms: u32) -> crate::next_up::EndAction {
    let play_next: Vec<String> = store.play_next.iter().map(|v| v.video_id.clone()).collect();
    let w = player.extras.watch.as_ref();
    let yt_items: Option<(String, Vec<String>)> = w.and_then(|w| w.playlist.as_ref()).map(|pl| (pl.id.clone(), pl.items.iter().map(|i| i.id.clone()).collect()));
    let c = crate::next_up::EndContext {
        current,
        mode,
        loop_short,
        play_next: &play_next,
        queue: store.play_queue.as_ref(),
        yt_playlist: yt_items.as_ref().map(|(id, v)| (id.as_str(), v.as_slice())),
        autoplay: w.and_then(autoplay_pick),
    };
    crate::next_up::on_ended(&c, crate::play_queue::seed(now_ms))
}

/// `current` ended: what comes next, per the playback mode and "loop Shorts" of the settings.
pub(crate) fn end_of_video(store: &crate::store::Store, player: &crate::host::PlayerView, current: &str, now_ms: u32) -> crate::next_up::EndAction {
    let s = &store.settings;
    let loop_short = s.loop_shorts && store.play_queue.as_ref().is_some_and(|q| q.shorts && q.contains(current));
    end_action(store, player, current, s.playback_mode, loop_short, now_ms)
}

/// Next, pressed during `current` (the player's button or a phone's): "Play next" first; in a
/// playlist, its next video as the playback mode orders it (the modes that stop or repeat after a
/// video still move on); else YouTube's up-next video. `Stay`: none of them has one.
pub(crate) fn next_action(store: &crate::store::Store, player: &crate::host::PlayerView, current: &str, now_ms: u32) -> crate::next_up::EndAction {
    use crate::next_up::EndAction;
    if let Some(v) = queued_next(store, current) {
        return EndAction::Queued(v);
    }
    if in_a_list(store, current) {
        let mode = match store.settings.playback_mode {
            PlaybackMode::RepeatOne | PlaybackMode::PauseEach | PlaybackMode::CloseEach => PlaybackMode::PlayNext,
            m => m,
        };
        return end_action(store, player, current, mode, false, now_ms);
    }
    next_video(player, current).map_or(EndAction::Stay, |(v, pl)| EndAction::Go(v, pl))
}

/// Previous, pressed during `current` (the player's button or a phone's), as (video, playlist):
/// see [`PlayerScreen::prev`].
pub(crate) fn previous_video(store: &crate::store::Store, player: &crate::host::PlayerView, current: &str) -> Option<(String, Option<String>)> {
    if let Some(q) = list_of(store, current) {
        let mode = store.settings.playback_mode;
        let dir = if mode == PlaybackMode::Reverse { 1 } else { -1 };
        return q.step(current, dir, mode == PlaybackMode::ListRepeat && q.complete()).map(|v| (v.clone(), q.playlist_id.clone()));
    }
    if let Some(pl) = player.extras.watch.as_ref().and_then(|w| w.playlist.as_ref()) {
        if let Some(i) = pl.items.iter().position(|it| it.id == current).filter(|i| *i > 0) {
            PLAYED.with(|h| {
                let mut h = h.borrow_mut();
                if h.last().is_some_and(|v| v == current) {
                    h.pop();
                }
            });
            return Some((pl.items[i - 1].id.clone(), Some(pl.id.clone())));
        }
    }
    let before = PLAYED.with(|h| {
        let mut h = h.borrow_mut();
        if h.len() >= 2 && h.last().is_some_and(|v| v == current) {
            h.pop();
            h.last().cloned()
        } else {
            None
        }
    });
    if let Some(v) = before {
        return Some((v, None));
    }
    let q = store.play_queue.as_ref().filter(|q| q.contains(current))?;
    q.step(current, -1, false).map(|v| (v.clone(), q.playlist_id.clone()))
}

impl PlayerScreen {
    /// Next: in a playlist, its next video as the playback mode orders it; else YouTube's up-next
    /// video, else the next one in the opened list.
    fn next(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        match next_action(cx.views.store, cx.views.player, &self.video_id, cx.views.now_ms) {
            crate::next_up::EndAction::Stay if in_a_list(cx.views.store, &self.video_id) => fx.push(Fx::App(YtFx::Toast("This is the last video".into()))),
            crate::next_up::EndAction::Stay => self.step_queue(1, cx, fx),
            a => self.carry_out(a, cx, fx),
        }
    }

    /// Previous: in a playlist, the video before this one in play order (shuffled, the shuffled
    /// order; Reverse, the next one in the list); else the watch page's playlist's previous video,
    /// else the one played before this, else the previous one in the opened list.
    fn prev(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        match previous_video(cx.views.store, cx.views.player, &self.video_id) {
            Some((v, pl)) => go_to(v, pl, cx, fx),
            None if playing_list(cx, &self.video_id).is_some() => fx.push(Fx::App(YtFx::Toast("This is the first video".into()))),
            // Says why there is none.
            None => self.step_queue(-1, cx, fx),
        }
    }

    /// Carries out a decision of [`next_action`] or [`end_of_video`] other than staying.
    fn carry_out(&mut self, a: crate::next_up::EndAction, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        use crate::next_up::EndAction;
        match a {
            EndAction::Replay => fx.push(Fx::App(YtFx::Replay { video_id: self.video_id.clone(), playlist: self.playlist.clone() })),
            EndAction::Queued(v) => {
                // The playlist goes on from this video once the queued ones are done.
                fx.push(Fx::App(YtFx::QueueResume(self.video_id.clone())));
                go_to(v, None, cx, fx);
            }
            EndAction::Go(v, pl) => go_to(v, pl, cx, fx),
            EndAction::Shuffled(order, v, pl) => {
                fx.push(Fx::App(YtFx::SetQueueOrder(order)));
                go_to(v, pl, cx, fx);
            }
            EndAction::Close => {
                crate::opening::leave(cx.views.player);
                fx.push(Fx::Nav(NavOp::Pop))
            }
            EndAction::Stay => {}
        }
    }

    /// The video ended: what comes next, per the playback mode.
    fn on_ended(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        match end_of_video(cx.views.store, cx.views.player, &self.video_id, cx.views.now_ms) {
            crate::next_up::EndAction::Stay => self.show_hud(cx, fx),
            a if self.count_down(&a, cx, fx) => {}
            a => self.carry_out(a, cx, fx),
        }
    }

    /// OK on the card in column `col` of row `row` ([`rows`]): the playlist's Shuffle switches;
    /// one of its videos plays within it (the playlist goes on from there); a suggestion plays,
    /// a mix or playlist suggestion as that playlist.
    fn open_tile(&mut self, kind: RowKind, col: usize, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let kind = rows(cx, &self.video_id).contains(&kind).then_some(kind);
        // Its picture grows out of the card, as from the lists.
        if let Some(Tile::Video(it)) = kind.and_then(|k| tile(k, cx, &self.video_id, col)) {
            let id = video_of(&it);
            let card = self.row_rects.iter().find(|(k, _)| Some(k.0) == kind && k.1 == col);
            if let (Some((_, r)), true) = (card, id != self.video_id) {
                // (The caption belongs to the card's place too.)
                crate::opening::begin_from(id, it.thumbnail.as_deref().unwrap_or(""), Rect::new(r.x, r.y, r.w, r.w - ROW_CARD_W + ROW_CARD_H));
            }
        }
        match (kind, kind.and_then(|k| tile(k, cx, &self.video_id, col))) {
            (_, Some(Tile::Shuffle(on))) => fx.push(Fx::App(YtFx::ShuffleQueue(!on))),
            // A queued video plays now, as if the playing one had ended: a playlist goes on from
            // the playing video once the queue is done.
            (Some(RowKind::Queue), Some(Tile::Video(it))) => self.carry_out(crate::next_up::EndAction::Queued(it.id), cx, fx),
            (Some(RowKind::Playlist), Some(Tile::Video(it))) => {
                let pl = playing_list(cx, &self.video_id).and_then(|q| q.playlist_id.clone());
                if it.id != self.video_id {
                    fx.push(Fx::Nav(NavOp::Replace(YtArg::Player { video_id: it.id, playlist: pl })));
                }
            }
            (_, Some(Tile::Video(it))) => match &it.endpoint {
                Some(yt_core::model::Endpoint::Watch { video_id, playlist_id: Some(pl), .. }) if !video_id.is_empty() => {
                    let title = if matches!(it.kind, yt_core::model::ItemKind::Mix | yt_core::model::ItemKind::Playlist) { it.title.clone() } else { String::new() };
                    fx.push(Fx::App(YtFx::SetQueue(PlayQueue::playlist(Some(pl.clone()), title, vec![video_id.clone()]))));
                    fx.push(Fx::Nav(NavOp::Replace(YtArg::Player { video_id: video_id.clone(), playlist: Some(pl.clone()) })));
                }
                // A video of its own: the playlist playing ends here (a later video of it would
                // otherwise pull the viewer back into the playlist they left).
                Some(yt_core::model::Endpoint::Watch { video_id, .. }) if !video_id.is_empty() => {
                    fx.push(Fx::App(YtFx::SetQueue(PlayQueue::list(vec![video_id.clone()], false))));
                    fx.push(Fx::Nav(NavOp::Replace(YtArg::Player { video_id: video_id.clone(), playlist: None })));
                }
                _ => {
                    fx.push(Fx::App(YtFx::SetQueue(PlayQueue::list(vec![it.id.clone()], false))));
                    fx.push(Fx::Nav(NavOp::Replace(YtArg::Player { video_id: it.id, playlist: None })));
                }
            },
            _ => {}
        }
    }

    /// The column a row is entered at: the playing video in the playlist, else the first card.
    fn entry_col(&self, kind: RowKind, cx: &Cx<'_, YtHost>) -> usize {
        match kind {
            RowKind::Playlist => playing_col(cx, &self.video_id).unwrap_or(0),
            RowKind::Suggestions | RowKind::Queue => 0,
        }
    }

    /// Down from the controls: into the first row.
    fn enter_rows(&mut self, cx: &Cx<'_, YtHost>) -> bool {
        let Some(&first) = rows(cx, &self.video_id).first() else { return false };
        self.osd_sel = None;
        self.sugg_kind = first;
        self.sugg_sel = Some(self.entry_col(first, cx));
        true
    }

    /// Where the browsed row is in [`rows`] now (None: it went, the playlist ended).
    fn sugg_row(&self, cx: &Cx<'_, YtHost>) -> Option<usize> {
        rows(cx, &self.video_id).iter().position(|k| *k == self.sugg_kind)
    }

    /// OK (or the pointer's button) went down on OSD button `i`. The subtitles button waits for the
    /// release when it has a hold of its own: a short press switches, a held one opens the languages.
    /// So do the others that can be moved: held, they are lifted.
    fn ok_osd(&mut self, i: usize, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        if i == OSD_CC && cx.views.store.settings.subtitle_hold && !cx.views.player.captions.is_empty() {
            self.remember(i);
            self.cc_press = true;
            fx.push(Fx::Timer { id: T_CC_HOLD, after_ms: SUGG_HOLD_MS });
        } else if hud::key_of(i).is_some() {
            self.btn_press = Some(i);
            fx.push(Fx::Timer { id: T_BTN_HOLD, after_ms: SUGG_HOLD_MS });
        } else {
            self.press_osd(i, cx, fx);
        }
    }

    /// OK went down on a button and nothing came of it yet: nothing will.
    fn drop_press(&mut self, fx: &mut Effects<'_, YtHost>) {
        if std::mem::take(&mut self.cc_press) {
            fx.push(Fx::CancelTimer(T_CC_HOLD));
        }
        if self.btn_press.take().is_some() {
            fx.push(Fx::CancelTimer(T_BTN_HOLD));
        }
    }

    /// Button `i` was held: it comes off its line, its menu beside it.
    fn lift(&mut self, i: usize, menu: YtArg, fx: &mut Effects<'_, YtHost>) {
        self.remember(i);
        self.held = Some(i);
        carry::hold_at(self.cells.iter().find(|c| c.id == i).map(|c| c.r));
        self.pointer = None;
        // (Selected while the menu is up too: the seek bar does not light up meanwhile.)
        self.osd_sel = Some(i);
        self.osd_back = Some(i);
        fx.push(Fx::Nav(NavOp::Present(menu)));
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// Button `i` is carried from now on.
    fn take_up(&mut self, i: usize, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        self.carry = hud::key_of(i).and_then(|k| carry::Carry::lift(carry::lines(&cx.views.store.settings), k));
        if self.carry.is_some() {
            self.pointer = None;
            self.osd_sel = Some(i);
            self.last_key_ms = cx.views.now_ms;
            self.show_hud(cx, fx);
        }
    }

    /// The carried button stays where it is now, or goes back to where it was.
    fn put_down(&mut self, keep: bool, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(c) = self.carry.take() else { return };
        if keep && c.moved(&|k| hud::key_shows(cx, k)) {
            let lines = c.lines().clone();
            fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| carry::set(s, lines)))));
        }
        if let Some(i) = hud::id_of(c.key()) {
            self.osd_sel = Some(i);
            self.remember(i);
        }
        self.show_hud(cx, fx);
    }

    /// The carried button to where the pointer is, if that is in one of the lines.
    fn aim(&mut self, x: f32, y: f32, cx: &Cx<'_, YtHost>) -> bool {
        let shown = |k: &str| hud::key_shows(cx, k);
        let (Some(line), Some(c)) = (hud::line_at(y), &mut self.carry) else { return false };
        let k = hud::slot_at(cx, line, c.count(line, &shown), x);
        c.put(line, k, &shown)
    }

    /// What a button being carried does with an event; `None`: nothing of its own.
    fn carry_step(&mut self, ev: &ScreenEvent<YtHost>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Option<Handled> {
        // Another account's buttons are there now.
        if !self.carry.as_ref()?.fits(&cx.views.store.settings) {
            self.carry = None;
            return None;
        }
        let shown = |k: &str| hud::key_shows(cx, k);
        match ev {
            // Another page came over it.
            ScreenEvent::Cover => {
                self.put_down(false, cx, fx);
                None
            }
            // The controls stay.
            ScreenEvent::Timer(T_HIDE) => {
                if cx.views.now_ms.wrapping_sub(self.last_key_ms) >= CARRY_IDLE_MS {
                    self.put_down(false, cx, fx);
                } else {
                    self.show_hud(cx, fx);
                }
                Some(Handled::Yes)
            }
            ScreenEvent::Input(InputEvent { kind, .. }) => {
                let dragged = self.carry.as_ref()?.dragged;
                match kind {
                    InputKind::Key { key: Key::Ok, edge: Edge::Up, .. } if dragged => self.put_down(true, cx, fx),
                    InputKind::Key { key, edge, sym, wcode, .. } => {
                        self.last_key_ms = cx.views.now_ms;
                        self.ptr_quiet = true;
                        self.ptr_anchor = None;
                        // (The wheel sends arrows without a code.)
                        let real = *sym != 0 || *wcode != 0;
                        let c = self.carry.as_mut()?;
                        match (key, edge) {
                            (Key::Left | Key::Right, Edge::Down | Edge::Repeat) if real => {
                                c.step(if *key == Key::Left { -1 } else { 1 }, &shown);
                                self.show_hud(cx, fx);
                            }
                            (Key::Up | Key::Down, Edge::Down) if real => {
                                let dir = if *key == Key::Up { -1 } else { 1 };
                                let to = if dir < 0 { 0 } else { 1 };
                                // Straight up or down from where it is.
                                let id = hud::id_of(c.key());
                                let x = self.cells.iter().find(|b| Some(b.id) == id).map_or(0.0, |b| b.r.x + b.r.w / 2.0);
                                let k = hud::slot_at(cx, to, c.count(to, &shown), x);
                                c.cross(dir, k, &shown);
                                self.show_hud(cx, fx);
                            }
                            (Key::Ok, Edge::Down) => self.put_down(true, cx, fx),
                            (Key::Back, Edge::Down) => {
                                // Its release is not a BACK of its own.
                                self.back_swallow_up = true;
                                self.put_down(false, cx, fx);
                            }
                            (Key::Left | Key::Right | Key::Up | Key::Down | Key::Ok | Key::Back, _) => {}
                            // Play, pause and the like work as ever.
                            _ => return None,
                        }
                    }
                    InputKind::Drag { x, y, .. } if dragged => {
                        self.last_key_ms = cx.views.now_ms;
                        self.aim(*x, *y, cx);
                        self.show_hud(cx, fx);
                    }
                    // On the place of a button it goes there, anywhere else it stays where it is.
                    InputKind::Click { x, y, .. } => {
                        if self.cells.iter().any(|b| hud::key_of(b.id).is_some() && b.r.contains(*x, *y)) {
                            self.aim(*x, *y, cx);
                        }
                        self.put_down(true, cx, fx);
                    }
                    InputKind::Pointer { .. } | InputKind::Drag { .. } | InputKind::PointerHidden | InputKind::Wheel { .. } => {}
                    _ => return None,
                }
                Some(Handled::Yes)
            }
            _ => None,
        }
    }

    /// The subtitles' languages, over the player; back on the button when they close.
    fn open_subtitles(&mut self, fx: &mut Effects<'_, YtHost>) {
        self.osd_sel = None;
        self.osd_back = Some(OSD_CC);
        fx.push(Fx::Nav(NavOp::Present(YtArg::SubtitleMenu)));
    }

    /// OSD button `i` pressed (pointer or OK); see [`osd_button`] for the order.
    fn press_osd(&mut self, i: usize, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        self.remember(i);
        // Selected while it is pressed: a button that opens something clears the selection.
        let before = self.osd_sel.replace(i);
        self.press_osd_inner(i, cx, fx);
        // It opened a menu or a page (the selection went with it, the controls stay): back on
        // this button when that closes. Not for the screen dim, which hides the controls.
        self.osd_back = (self.osd_sel.is_none() && self.hud).then_some(i);
        if self.osd_sel.is_some() {
            self.osd_sel = before;
        }
    }

    /// Button `i` was the last one focused.
    fn remember(&mut self, i: usize) {
        self.osd_mem = Some(i);
    }

    fn press_osd_inner(&mut self, i: usize, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        if kids_off(cx, i) {
            return;
        }
        let st = cx.views.player;
        let pause_if_playing = |fx: &mut Effects<'_, YtHost>| {
            if st.phase == Phase::Playing {
                fx.push(Fx::App(YtFx::TogglePause));
            }
        };
        match i {
            OSD_PREV => self.prev(cx, fx),
            OSD_PLAY => fx.push(Fx::App(YtFx::TogglePause)),
            OSD_NEXT => self.next(cx, fx),
            OSD_REPEAT => {
                // Steps through every playback mode, naming the new one.
                let all = PlaybackMode::ALL;
                let cur = cx.views.store.settings.playback_mode;
                let i = all.iter().position(|r| *r == cur).unwrap_or(0);
                let next = all[(i + 1) % all.len()];
                fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.playback_mode = next))));
                fx.push(Fx::App(YtFx::Toast(next.label().into())));
            }
            OSD_BACK | OSD_FWD => {
                let step = cx.views.store.settings.seek_step_secs.max(1) as i64 * 1000;
                self.drop_seek_target();
                fx.push(Fx::App(YtFx::SeekBy(if i == OSD_BACK { -step } else { step })));
            }
            OSD_SLEEP => {
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Present(YtArg::SleepMenu)));
            }
            OSD_DOWNLOAD => {
                let v = &cx.views.player.video_id;
                let d = &cx.views.store.downloads;
                if let Some(j) = d.job_of(v) {
                    fx.push(Fx::App(YtFx::Toast(j.text())));
                } else if d.saved(v).is_some() {
                    fx.push(Fx::App(YtFx::Toast("Already downloaded".into())));
                } else if !v.is_empty() {
                    self.osd_sel = None;
                    super::menu::ask_download(crate::host::Wanted::Video(v.clone()), cx, fx);
                }
            }
            OSD_LIVE => {
                if let Some(behind) = hud::behind_live(st) {
                    // As far on as there is anything (`seek_by` stops at the live edge), playing.
                    fx.push(Fx::App(YtFx::SeekBy(behind as i64)));
                    if st.phase == Phase::Paused {
                        fx.push(Fx::App(YtFx::TogglePause));
                    }
                }
            }
            OSD_QUEUE => {
                self.enter_rows(cx);
            }
            // The list of speeds.
            OSD_SPEED => {
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Present(YtArg::SpeedMenu)));
            }
            OSD_SEARCH if !cx.views.store.settings.child_mode => {
                pause_if_playing(fx);
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Push(YtArg::Search)));
            }
            OSD_SEARCH => {}
            OSD_CHANNEL if !st.channel_id.is_empty() => {
                pause_if_playing(fx);
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Push(YtArg::Feed(crate::store::FeedKey::Browse { id: st.channel_id.clone(), params: None }))));
            }
            OSD_CHANNEL => {}
            OSD_SAVE if !st.video_id.is_empty() => {
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Present(YtArg::PlaylistPicker(playing_video(st)))));
            }
            OSD_SAVE => {}
            OSD_SUBSCRIBE if !st.channel_id.is_empty() => {
                // Subscribed: the bell's choices and Unsubscribe, as YouTube's button offers them
                // (only Unsubscribe when the page told no choices). Not subscribed: subscribe.
                if subscribed_now(cx) {
                    self.osd_sel = None;
                    fx.push(Fx::Nav(NavOp::Present(YtArg::BellMenu)));
                } else {
                    fx.push(Fx::App(YtFx::Act(crate::host::UserAction::Subscribe { channel_id: st.channel_id.clone(), subscribe: true })));
                }
            }
            OSD_SUBSCRIBE => {}
            OSD_INFO => {
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Push(YtArg::Info)));
            }
            OSD_DIM => {
                let s = &cx.views.store.settings;
                if s.screen_off_timeout_secs == 0 {
                    // At once: dim now (or lift a partial dim that is on). A partial dim stays on
                    // while the controls are used and carries over to the next video.
                    let on = !(self.dimmed || s.screen_off_armed);
                    let partial = s.screen_off_dimming < 100;
                    self.dimmed = on;
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.screen_off_armed = on && partial))));
                    if on {
                        self.hud = false;
                        self.osd_sel = None;
                        fx.push(Fx::CancelTimer(T_HIDE));
                    }
                } else {
                    // A timeout: arm or disarm it; the dimming starts after that long without a key.
                    let on = !s.screen_off_armed;
                    self.dimmed = false;
                    self.last_key_ms = cx.views.now_ms;
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.screen_off_armed = on))));
                    fx.push(Fx::App(YtFx::Toast(if on { "Screen dimming on".into() } else { "Screen dimming off".into() })));
                }
                fx.invalidate(plx_machine::present::Provenance::Input);
            }
            OSD_QUALITY if st.qualities.len() >= 2 => {
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Present(YtArg::QualityMenu)));
            }
            OSD_QUALITY => fx.push(Fx::App(YtFx::Toast(format!("{}: {}", crate::i18n::tr("Quality"), crate::i18n::tr("only one"))))),
            // Steps through the fits, naming the new one.
            OSD_ZOOM => {
                let next = st.zoom.step(1);
                fx.push(Fx::App(YtFx::Toast(next.label().into())));
                fx.push(Fx::App(YtFx::SetZoom(next)));
            }
            OSD_SB => {
                let on = !cx.views.store.settings.sponsorblock;
                fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.sponsorblock = on))));
                fx.push(Fx::App(YtFx::Toast(if on { "SponsorBlock on".into() } else { "SponsorBlock off".into() })));
            }
            OSD_LIKE | OSD_DISLIKE if !st.video_id.is_empty() => {
                use yt_core::actions::Rating;
                let cur = rating(cx);
                let liked = matches!(cur, Some(yt_core::watch::LikeStatus::Like));
                let disliked = matches!(cur, Some(yt_core::watch::LikeStatus::Dislike));
                let r = match (i, liked, disliked) {
                    (OSD_LIKE, true, _) | (OSD_DISLIKE, _, true) => Rating::None,
                    (OSD_LIKE, ..) => Rating::Like,
                    _ => Rating::Dislike,
                };
                fx.push(Fx::App(YtFx::Act(crate::host::UserAction::Rate(st.video_id.clone(), r))));
            }
            OSD_LIKE | OSD_DISLIKE => {}
            // The video's subtitle languages to pick from, as SmartTube's button opens; a video
            // without subtitles (or not loaded yet) keeps the on / off switch.
            OSD_CC if !st.captions.is_empty() => {
                let (choices, _) = super::menu::subtitle_choices(cx);
                if let [_off, (_, only)] = &choices[..] {
                    // One language only: the button switches it on and off, no menu.
                    super::menu::set_subtitles(if cx.views.store.settings.subtitles { None } else { only.clone() }, fx);
                } else {
                    self.osd_sel = None;
                    fx.push(Fx::Nav(NavOp::Present(YtArg::SubtitleMenu)));
                }
            }
            OSD_CC => fx.push(Fx::App(YtFx::EditSettings(Box::new(|s| s.subtitles = !s.subtitles)))),
            OSD_CHAPTERS => {
                if has_chapters(cx) {
                    self.osd_sel = None;
                    fx.push(Fx::Nav(NavOp::Present(YtArg::Chapters)));
                } else {
                    fx.push(Fx::App(YtFx::Toast("No chapters".into())));
                }
            }
            // A live stream with its chat offered: the comments button opens the live chat (its
            // comments stay in the Options menu).
            OSD_COMMENTS if super::live_chat::available(cx).is_some() => {
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Present(YtArg::LiveChat)));
            }
            OSD_COMMENTS => {
                if !st.video_id.is_empty() && !cx.views.store.settings.child_mode {
                    self.osd_sel = None;
                    fx.push(Fx::Nav(NavOp::Present(YtArg::Comments(st.video_id.clone()))));
                }
            }
            _ => {
                self.osd_sel = None;
                fx.push(Fx::Nav(NavOp::Present(YtArg::PlayerMenu)));
            }
        }
    }
}

impl Machine<YtHost> for PlayerScreen {
    type Ev = ScreenEvent<YtHost>;
    fn step(&mut self, ev: &Self::Ev, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Handled {
        if self.held.is_some() {
            let asked = carry::take_asked();
            // Its menu is gone, or asks for the button to be carried.
            if asked.is_some() || matches!(ev, ScreenEvent::Uncover) {
                let i = self.held.take();
                if let (Some(dir), Some(i)) = (asked, i) {
                    self.take_up(i, cx, fx);
                    if let Some(c) = &mut self.carry {
                        c.step(dir, &|k| hud::key_shows(cx, k));
                    }
                }
            }
        }
        if self.carry.is_some() {
            if let Some(h) = self.carry_step(ev, cx, fx) {
                return h;
            }
        }
        if let Some(h) = self.step_up_next(ev, cx, fx) {
            return h;
        }
        match ev {
            ScreenEvent::Mount => {
                note_played(&self.video_id);
                fx.push(Fx::App(YtFx::Play { video_id: self.video_id.clone(), playlist: self.playlist.clone() }));
                self.show_hud(cx, fx);
                self.osd_sel = Some(OSD_PLAY);
                self.last_key_ms = cx.views.now_ms;
                let s = &cx.views.store.settings;
                let dark = starts_dark(&self.video_id);
                self.fresh = true;
                NEWEST.with(|n| n.set(Some(self.entry)));
                self.dimmed = dark || (s.screen_off_armed && s.screen_off_timeout_secs == 0 && s.screen_off_dimming < 100);
                // A video that follows another starts without the controls unless asked for, and
                // always on a dark screen.
                let moved_on = MOVED_ON.with(|m| m.replace(false));
                // Shorts too: Up and Down go through them at once.
                if dark || (moved_on && !cx.views.store.settings.hud_on_next_video) || self.in_shorts(cx) {
                    self.hud = false;
                    // No button stays selected under hidden controls: the keys would go to it
                    // (OK toggling pause, Left / Right not seeking) instead of the player.
                    self.osd_sel = None;
                    fx.push(Fx::CancelTimer(T_HIDE));
                }
                Handled::Yes
            }
            ScreenEvent::Unmount => {
                // Left with BACK: the video goes on in the mini player (the host stops it
                // instead if it cannot). Left any other way: it stops.
                let minimize = crate::mini::leaves_minimized(self.minimize_at.take(), cx.views.now_ms);
                fx.push(Fx::App(if minimize { YtFx::Minimize } else { YtFx::Stop }));
                if NEWEST.with(|n| n.get()) == Some(self.entry) {
                    ui::set_player_dim(0, false);
                }
                Handled::Yes
            }
            ScreenEvent::Cover => {
                self.covered = true;
                self.minimize_at = None;
                self.drop_press(fx);
                Handled::No
            }
            ScreenEvent::Uncover => {
                self.covered = false;
                // A page opened over this player started a video that now plays in the mini
                // player. The same video: this player takes it back, full screen. Another one:
                // this page is stale and goes (BACK must not change what plays); its Stop is
                // ignored while the mini player is up.
                if cx.views.player.mini.is_some() {
                    if cx.views.player.video_id != self.video_id {
                        fx.push(Fx::Nav(NavOp::Pop));
                        return Handled::Yes;
                    }
                    fx.push(Fx::App(YtFx::Play { video_id: self.video_id.clone(), playlist: self.playlist.clone() }));
                } else if !cx.views.player.video_id.is_empty() && cx.views.player.video_id != self.video_id {
                    // Another video was played in a player on top of this one and left: this
                    // page's own video again, from where it was.
                    fx.push(Fx::App(YtFx::Play { video_id: self.video_id.clone(), playlist: self.playlist.clone() }));
                }
                // Back from a menu (keys pressed there): the video details show again, the
                // dimming timeout starts over.
                self.last_key_ms = cx.views.now_ms;
                if let Some(u) = self.up_next.as_mut().filter(|u| u.counting()) {
                    u.again(cx.views.now_ms);
                    fx.invalidate(plx_machine::present::Provenance::Nav);
                    return Handled::Yes;
                }
                // The button that opened it is focused again, not the seek bar (#48).
                if let Some(i) = self.osd_back.take().filter(|_| self.sugg_sel.is_none()) {
                    self.osd_sel = Some(i);
                }
                self.show_hud(cx, fx);
                Handled::Yes
            }
            // OK held on a suggestion: its menu (Play next, Save to playlist, ...).
            ScreenEvent::Timer(T_SUGG_HOLD) => {
                if let Some((s, false)) = self.sugg_press {
                    // Only a video has a menu: a held press on the Shuffle button still switches
                    // it on release.
                    let kind = self.sugg_row(cx).map(|_| self.sugg_kind);
                    if let Some(Tile::Video(it)) = kind.and_then(|k| tile(k, cx, &self.video_id, s)) {
                        self.sugg_press = Some((s, true));
                        fx.push(Fx::Nav(NavOp::Present(YtArg::SuggestionMenu(it.id.clone()))));
                    }
                }
                Handled::Yes
            }
            // OK held on the subtitles button: the languages, and the button comes off its line.
            ScreenEvent::Timer(T_CC_HOLD) => {
                if std::mem::take(&mut self.cc_press) && !self.covered {
                    self.lift(OSD_CC, YtArg::SubtitleMenu, fx);
                }
                Handled::Yes
            }
            // OK held on another one: its menu.
            ScreenEvent::Timer(T_BTN_HOLD) => {
                if let Some((i, key)) = self.btn_press.take().filter(|_| !self.covered).and_then(|i| Some((i, hud::key_of(i)?))) {
                    self.lift(i, YtArg::ButtonMenu(key.into()), fx);
                }
                Handled::Yes
            }
            // (A lifted button's menu hangs on the controls.)
            ScreenEvent::Timer(T_HIDE) if self.held.is_some() => Handled::Yes,
            ScreenEvent::Timer(T_HIDE) => {
                match cx.views.player.phase {
                    Phase::Playing if self.sugg_sel.is_none() && self.seek_target.is_none() => {
                        self.hud = false;
                        self.osd_sel = None;
                        self.pointer = None;
                        fx.invalidate(plx_machine::present::Provenance::Timer(T_HIDE));
                    }
                    // Still loading (after a seek, say) or paused: the controls stay for now and
                    // hide once the video plays, instead of staying up for good.
                    Phase::Idle | Phase::Resolving | Phase::Loading | Phase::Paused if self.sugg_sel.is_none() => {
                        let secs = cx.views.store.settings.hud_timeout_secs.max(1);
                        fx.push(Fx::Timer { id: T_HIDE, after_ms: secs * 1000 });
                    }
                    _ => {}
                }
                Handled::Yes
            }
            ScreenEvent::Timer(T_TICK) => {
                let p = cx.views.player;
                // Screen dimming after the timeout without a key press (while playing).
                {
                    let s = &cx.views.store.settings;
                    // A key taken by a panel over the video (the live chat) counts as a key here,
                    // and lifts a dim a key lifts (the panel let it do nothing else).
                    if let Some(t) = ui::take_panel_key() {
                        self.last_key_ms = t;
                        if self.dimmed && ui::key_lifts_dim(s.screen_off_dimming, s.screen_off_timeout_secs) {
                            self.dimmed = false;
                            fx.invalidate(plx_machine::present::Provenance::Timer(T_TICK));
                        }
                    }
                    let quiet = cx.views.now_ms.wrapping_sub(self.last_key_ms) / 1000;
                    if s.screen_off_armed && s.screen_off_timeout_secs > 0 && !self.dimmed && p.phase == Phase::Playing && !self.hud
                        && quiet >= s.screen_off_timeout_secs
                    {
                        self.dimmed = true;
                        fx.invalidate(plx_machine::present::Provenance::Timer(T_TICK));
                    }
                }
                // End of video: repeat or autoplay according to settings.
                if p.phase != Phase::Ended {
                    self.ended_handled = false; // seeking back from the end ends it again later
                    self.up_next = None;
                }
                // (Counting stands still under a page over the player, and behind another app, where
                // the next video would start unseen: back here it counts from the start.)
                let in_front = cx.views.seen.in_front;
                if let (false, Some(u)) = (in_front, &mut self.up_next) {
                    u.again(cx.views.now_ms);
                }
                let secs = cx.views.store.settings.up_next_secs;
                if !self.covered && self.up_next.as_ref().is_some_and(|u| u.due(cx.views.now_ms, secs)) {
                    self.play_up_next(cx, fx);
                }
                // Someone choosing among the suggestions is not taken away from them.
                let choosing = secs > 0 && self.sugg_sel.is_some() && cx.views.now_ms.wrapping_sub(self.last_key_ms) < up_next::BROWSING_MS;
                // (Not while a button is on its way: the next video's page would take it along.)
                if p.phase == Phase::Ended && !self.ended_handled && in_front && !self.covered && self.carry.is_none() && !choosing {
                    self.ended_handled = true;
                    self.on_ended(cx, fx);
                }
                // Always keep ticking: the end of the video must be noticed with the controls
                // hidden too (it used to wait for a key press). Redraw only when something shows.
                fx.push(Fx::Timer { id: T_TICK, after_ms: 500 });
                if self.hud || p.phase != Phase::Playing || self.details_shown(cx) {
                    fx.invalidate(plx_machine::present::Provenance::Timer(T_TICK));
                }
                Handled::Yes
            }
            // Magic Remote pointer: moving shows the controls; a click on the seek bar seeks there,
            // on "Options" opens the menu, anywhere else shows the controls or toggles pause.
            ScreenEvent::Input(InputEvent { kind: InputKind::Pointer { x, y, .. } | InputKind::Drag { x, y, .. }, .. }) => {
                // Jitter guard: after a key (BACK hiding the controls, say) the Magic Remote's
                // pointer shakes; it brings the controls back only once it really moves.
                if self.ptr_quiet {
                    match self.ptr_anchor {
                        None => {
                            self.ptr_anchor = Some((*x, *y));
                            return Handled::Yes;
                        }
                        Some((ax, ay)) if (x - ax).hypot(y - ay) < 80.0 => return Handled::Yes,
                        _ => {
                            self.ptr_quiet = false;
                            self.ptr_anchor = None;
                        }
                    }
                }
                // Dragged off its place, the pressed button is carried by the pointer.
                if let (Some((px, py)), true) = (self.press_at, matches!(ev, ScreenEvent::Input(InputEvent { kind: InputKind::Drag { .. }, .. }))) {
                    let i = self.btn_press.or(self.cc_press.then_some(OSD_CC));
                    if let Some(i) = i.filter(|_| (x - px).hypot(y - py) >= DRAG_PX) {
                        self.drop_press(fx);
                        self.take_up(i, cx, fx);
                        if let Some(c) = &mut self.carry {
                            c.dragged = true;
                        }
                        self.aim(*x, *y, cx);
                        return Handled::Yes;
                    }
                }
                self.pointer = Some((*x, *y));
                self.compact = false; // the pointer wants the buttons
                self.show_hud(cx, fx); // up, and kept up while the pointer moves
                Handled::Yes
            }
            // The Magic Remote's wheel: just bring up the controls (never the options menu).
            ScreenEvent::Input(InputEvent { kind: InputKind::Wheel { .. }, .. }) => {
                // With the buttons: the compact seek view of an earlier seek is over.
                self.compact = false;
                self.show_hud(cx, fx);
                Handled::Yes
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Click { x, y, .. }, .. }) => {
                let st = cx.views.player;
                let (x, y) = (*x, *y);
                // As a key: a dim a key lifts is lifted by the click, which does nothing else.
                self.last_key_ms = cx.views.now_ms;
                if self.dimmed {
                    let s = &cx.views.store.settings;
                    if ui::key_lifts_dim(s.screen_off_dimming, s.screen_off_timeout_secs) {
                        self.dimmed = false;
                        fx.invalidate(plx_machine::present::Provenance::Input);
                        return Handled::Yes;
                    }
                }
                // Only what is drawn is hit.
                let rows_full = self.sugg_sel.is_some();
                let hit = self.cells.iter().find(|c| c.r.contains(x, y)).map(|c| c.id).filter(|_| !rows_full);
                // A card of the rows being browsed: it plays (the playlist's Shuffle switches).
                if self.sugg_sel.is_some() {
                    if let Some(&((kind, col), _)) = self.row_rects.iter().find(|(_, r)| r.contains(x, y)) {
                        self.sugg_kind = kind;
                        self.sugg_sel = Some(col);
                        self.open_tile(kind, col, cx, fx);
                        self.show_hud(cx, fx);
                        return Handled::Yes;
                    }
                }
                let bar = hud::BAR;
                let on_bar = !rows_full && (bar.y - 22.0..=bar.y + 30.0).contains(&y) && (bar.x..=bar.x + bar.w).contains(&x);
                if let Some(i) = hit.filter(|_| self.hud) {
                    self.press_at = Some((x, y));
                    self.ok_osd(i, cx, fx);
                    // Not after the screen dim, which hid them.
                    if self.hud {
                        self.show_hud(cx, fx);
                    }
                } else if self.hud && on_bar && st.duration_ms > 0 && !st.live {
                    let to = ((x - bar.x) / bar.w).clamp(0.0, 1.0) as f64 * st.duration_ms as f64;
                    self.drop_seek_target();
                    fx.push(Fx::App(YtFx::SeekTo(to as u64)));
                    self.preview_until = cx.views.now_ms + 1500;
                    self.show_hud(cx, fx);
                } else if !self.hud {
                    self.compact = false;
                    self.show_hud(cx, fx);
                } else {
                    fx.push(Fx::App(YtFx::TogglePause));
                    self.show_hud(cx, fx);
                }
                Handled::Yes
            }
            // The pointer went away: nothing stays highlighted where it last was.
            ScreenEvent::Input(InputEvent { kind: InputKind::PointerHidden, .. }) => {
                self.pointer = None;
                fx.invalidate(plx_machine::present::Provenance::Input);
                Handled::Yes
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key, sym, wcode, edge, .. }, .. }) => {
                self.ptr_quiet = true;
                self.ptr_anchor = None;
                self.last_key_ms = cx.views.now_ms;
                self.seek_repeat = *edge == Edge::Repeat;
                // The compact seek view lasts while seeking; another key (or the controls coming
                // back) brings the whole controls back, as SmartTube's full mode.
                let seek_key = matches!(key, Key::Left | Key::Right) || [WCODE_RW, WCODE_FF].contains(wcode);
                if *edge != Edge::Up && (!seek_key || !self.hud) {
                    self.compact = false;
                }
                // A full dim (or a timed one) is lifted by any key, which does nothing else; a
                // partial dim at once stays until its button is pressed again.
                if self.dimmed && *edge == Edge::Down {
                    let s = &cx.views.store.settings;
                    if ui::key_lifts_dim(s.screen_off_dimming, s.screen_off_timeout_secs) {
                        self.dimmed = false;
                        fx.invalidate(plx_machine::present::Provenance::Input);
                        return Handled::Yes;
                    }
                }
                // Keys take over from the pointer: its last hover no longer highlights a button.
                self.pointer = None;
                // "Confirm seeking with OK": OK jumps to the target, BACK puts it down.
                if let Some(to) = self.seek_target.filter(|_| *edge == Edge::Down) {
                    match key {
                        Key::Ok => {
                            self.drop_seek_target();
                            fx.push(Fx::App(YtFx::SeekTo(to)));
                            self.preview_until = cx.views.now_ms + 1500;
                            self.show_hud(cx, fx);
                            return Handled::Yes;
                        }
                        Key::Back => {
                            self.drop_seek_target();
                            // (Up for the pending seek without a time limit: now they hide again.)
                            self.show_hud(cx, fx);
                            return Handled::Yes;
                        }
                        _ => {}
                    }
                }
                // OK let go on a suggestion: a short press plays it (a held one opened its menu).
                if *key == Key::Ok && *edge != Edge::Down {
                    if let Some((s, opened)) = self.sugg_press {
                        if *edge == Edge::Up {
                            self.sugg_press = None;
                            fx.push(Fx::CancelTimer(T_SUGG_HOLD));
                            if !opened {
                                self.open_tile(self.sugg_kind, s, cx, fx);
                            }
                        }
                        return Handled::Yes;
                    }
                }
                // OK let go on the subtitles button before it counted as held: on or off. Switched on
                // for a video that has none in the chosen language, the languages open instead.
                if *key == Key::Ok && *edge == Edge::Up && std::mem::take(&mut self.cc_press) {
                    fx.push(Fx::CancelTimer(T_CC_HOLD));
                    let on = cx.views.store.settings.subtitles;
                    match cc_switch(on, super::menu::subtitle_choices(cx).0, &cx.views.store.settings) {
                        Some(lang) => super::menu::set_subtitles(lang, fx),
                        None => self.open_subtitles(fx),
                    }
                    self.show_hud(cx, fx);
                    return Handled::Yes;
                }
                // OK let go on another button before it counted as held: pressed.
                if *key == Key::Ok && *edge == Edge::Up {
                    if let Some(i) = self.btn_press.take() {
                        fx.push(Fx::CancelTimer(T_BTN_HOLD));
                        self.press_osd(i, cx, fx);
                        // The screen dim hid the controls: they stay hidden.
                        if self.hud {
                            self.show_hud(cx, fx);
                        }
                        return Handled::Yes;
                    }
                }
                // Another key while OK is down: it no longer means the button.
                if *edge == Edge::Down {
                    self.drop_press(fx);
                }
                // Held OK is one press: its repeats would pause and play over and over.
                if *key == Key::Ok && *edge == Edge::Repeat {
                    return Handled::Yes;
                }
                if *edge == Edge::Up {
                    if *key == Key::Back && std::mem::take(&mut self.back_swallow_up) {
                        return Handled::Yes;
                    }
                    return if *key == Key::Back && !self.hud { Handled::No } else { Handled::Yes };
                }
                if *edge == Edge::Repeat && *key == Key::Back && cx.views.store.settings.double_back_exit {
                    return Handled::Yes; // a held BACK is not a second press
                }
                // OSD buttons selected with the keys: Left/Right between them, OK presses, Down again
                // opens Options, Up / BACK leave the buttons.
                let transport = [WCODE_PLAY, WCODE_PAUSE, WCODE_PLAYPAUSE, WCODE_RW, WCODE_FF, WCODE_CH_UP, WCODE_CH_DOWN].contains(wcode)
                    || WCODE_STOP.contains(wcode);
                // The rows (the playlist, the suggestions): Left / Right through one, Up / Down
                // between them, OK plays, Up from the first / BACK go back.
                if let Some(s) = self.sugg_sel.filter(|_| !transport) {
                    let all = rows(cx, &self.video_id);
                    // The browsed row went (the playlist ended): back to the controls.
                    let Some(r) = self.sugg_row(cx) else {
                        self.sugg_sel = None;
                        self.osd_sel = None;
                        self.show_hud(cx, fx);
                        return Handled::Yes;
                    };
                    let n = row_len(all[r], cx, &self.video_id);
                    let s = s.min(n.saturating_sub(1));
                    self.sugg_sel = Some(s);
                    match key {
                        Key::Left => self.sugg_sel = Some(s.saturating_sub(1)),
                        Key::Right => self.sugg_sel = Some((s + 1).min(n.saturating_sub(1))),
                        Key::Down if *edge == Edge::Down && r + 1 < all.len() => {
                            self.sugg_kind = all[r + 1];
                            self.sugg_sel = Some(self.entry_col(all[r + 1], cx));
                        }
                        Key::Up if *edge == Edge::Down && r > 0 => {
                            self.sugg_kind = all[r - 1];
                            self.sugg_sel = Some(self.entry_col(all[r - 1], cx));
                        }
                        // Plays on release; held, opens the suggestion's menu instead.
                        Key::Ok if *edge == Edge::Down => {
                            if s < n {
                                self.sugg_press = Some((s, false));
                                fx.push(Fx::Timer { id: T_SUGG_HOLD, after_ms: SUGG_HOLD_MS });
                            }
                        }
                        Key::Up | Key::Back => {
                            self.sugg_sel = None;
                            self.osd_sel = None;
                        }
                        _ => {}
                    }
                    self.show_hud(cx, fx);
                    return Handled::Yes;
                }
                if let Some(sel) = self.osd_sel.filter(|_| !transport && self.hud) {
                    let cells = hud::layout(cx);
                    // A button that went meanwhile (another video, a failure): the first there is.
                    let sel = if cells.iter().any(|c| c.id == sel) { sel } else { cells.first().map_or(OSD_PLAY, |c| c.id) };
                    let mut hide = false;
                    match key {
                        Key::Left => self.osd_sel = Some(hud::beside(&cells, sel, -1)),
                        Key::Right => self.osd_sel = Some(hud::beside(&cells, sel, 1)),
                        // Below the row of buttons is the seek bar.
                        Key::Down => self.osd_sel = hud::across(&cells, sel, 1),
                        // Above the top line the controls hide (an Up still held stops there).
                        Key::Up => match hud::across(&cells, sel, -1) {
                            Some(to) => self.osd_sel = Some(to),
                            None => hide = *edge == Edge::Down,
                        },
                        Key::Ok => {
                            self.ok_osd(sel, cx, fx);
                            // The screen dim hid the controls: they stay hidden.
                            if !self.hud {
                                return Handled::Yes;
                            }
                        }
                        Key::Back => hide = true,
                        _ => {}
                    }
                    if hide {
                        self.hud = false;
                        self.osd_sel = None;
                        fx.push(Fx::CancelTimer(T_HIDE));
                        fx.invalidate(plx_machine::present::Provenance::Input);
                        return Handled::Yes;
                    }
                    if let Some(to) = self.osd_sel.filter(|to| cells.iter().any(|c| c.id == *to && c.zone == hud::Zone::Bar)) {
                        self.remember(to);
                    }
                    self.show_hud(cx, fx);
                    return Handled::Yes;
                }
                match (key, *wcode) {
                    (Key::Back, _) => {
                        // BACK hides the controls while playing or paused (a paused video too).
                        let watching = matches!(cx.views.player.phase, Phase::Playing | Phase::Paused);
                        // With the mini player the video goes on after BACK, so nothing is lost
                        // by leaving at once: no second BACK is asked for.
                        let mini = cx.views.store.settings.mini_player && crate::mini::available();
                        if self.hud && watching {
                            self.hud = false;
                            self.osd_sel = None;
                            fx.invalidate(plx_machine::present::Provenance::Input);
                            Handled::Yes
                        } else if watching && cx.views.store.settings.double_back_exit && !mini {
                            // Leave only with a second BACK within two seconds.
                            let now = cx.views.now_ms;
                            if self.back_armed.take().is_some_and(|t| now.wrapping_sub(t) < 2000) {
                                Handled::No
                            } else {
                                self.back_armed = Some(now);
                                self.back_swallow_up = true;
                                fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("Press BACK again to leave").to_string())));
                                fx.invalidate(plx_machine::present::Provenance::Input);
                                Handled::Yes
                            }
                        } else {
                            // The press itself leaves the page; a repeat of a held BACK leads
                            // nowhere and must leave no mark.
                            if *edge == Edge::Down {
                                self.minimize_at = mini.then_some(cx.views.now_ms);
                                if !mini {
                                    crate::opening::leave(cx.views.player);
                                }
                            }
                            Handled::No
                        }
                    }
                    (_, w) if WCODE_STOP.contains(&w) => {
                        // STOP stops: the page goes without a mini player.
                        self.minimize_at = None;
                        crate::opening::leave(cx.views.player);
                        fx.push(Fx::Nav(NavOp::Pop));
                        Handled::Yes
                    }
                    (Key::Ok, _) if !self.hud => {
                        // An offered SponsorBlock segment is skipped first.
                        if cx.views.store.sb_offered {
                            fx.push(Fx::App(YtFx::OkInPlayer));
                            fx.invalidate(plx_machine::present::Provenance::Input);
                            return Handled::Yes;
                        }
                        match cx.views.store.settings.ok_action {
                            OkAction::Controls => {
                                self.show_hud(cx, fx);
                                self.osd_sel = Some(OSD_PLAY);
                            }
                            OkAction::ControlsAndPause => {
                                if cx.views.player.phase == Phase::Playing {
                                    fx.push(Fx::App(YtFx::TogglePause));
                                }
                                self.show_hud(cx, fx);
                                self.osd_sel = Some(OSD_PLAY);
                            }
                            OkAction::Pause => {
                                fx.push(Fx::App(YtFx::TogglePause));
                                fx.invalidate(plx_machine::present::Provenance::Input);
                            }
                            OkAction::ToggleSpeed => {
                                fx.push(Fx::App(YtFx::ToggleSpeed));
                                fx.invalidate(plx_machine::present::Provenance::Input);
                            }
                        }
                        Handled::Yes
                    }
                    (Key::Ok, _) => {
                        fx.push(Fx::App(YtFx::OkInPlayer));
                        self.show_hud(cx, fx);
                        Handled::Yes
                    }
                    (_, WCODE_PLAY) | (_, WCODE_PAUSE) | (_, WCODE_PLAYPAUSE) => {
                        // All three do the same: play when stopped, pause when playing; held, once.
                        if *edge == Edge::Down && cx.views.player.phase.takes_play_key() {
                            fx.push(Fx::App(YtFx::TogglePause));
                        }
                        self.show_hud(cx, fx);
                        Handled::Yes
                    }
                    (_, WCODE_RW) if cx.views.store.settings.ff_keys != KeyPair::Seek => {
                        self.key_pair(cx.views.store.settings.ff_keys, -1, cx, fx);
                        Handled::Yes
                    }
                    (_, WCODE_FF) if cx.views.store.settings.ff_keys != KeyPair::Seek => {
                        self.key_pair(cx.views.store.settings.ff_keys, 1, cx, fx);
                        Handled::Yes
                    }
                    (Key::Left, _) | (_, WCODE_RW) => {
                        self.seek(-1, cx, fx);
                        Handled::Yes
                    }
                    (_, WCODE_FF) if cx.views.player.live => {
                        // Back to the live edge (the seek is clamped to it).
                        fx.push(Fx::App(YtFx::SeekBy(i64::MAX / 4)));
                        self.show_hud(cx, fx);
                        Handled::Yes
                    }
                    (Key::Right, _) | (_, WCODE_FF) => {
                        self.seek(1, cx, fx);
                        Handled::Yes
                    }
                    // CH+ goes on (the next video, faster), as in SmartTube.
                    (_, WCODE_CH_UP) => {
                        self.key_pair(cx.views.store.settings.channel_keys, 1, cx, fx);
                        Handled::Yes
                    }
                    (_, WCODE_CH_DOWN) => {
                        self.key_pair(cx.views.store.settings.channel_keys, -1, cx, fx);
                        Handled::Yes
                    }
                    (Key::Up, _) | (Key::Down, _) if !self.hud && self.in_shorts(cx) => {
                        self.step_queue(if *key == Key::Up { -1 } else { 1 }, cx, fx);
                        Handled::Yes
                    }
                    // From the seek bar up to the row of buttons, to the one last used; on hidden
                    // controls: they show, on play.
                    (Key::Up, _) => {
                        let cells = hud::layout(cx);
                        let row = |id: usize| cells.iter().any(|c| c.id == id && c.zone == hud::Zone::Bar);
                        self.osd_sel = if self.hud && hud::behind_live(cx.views.player).is_some() {
                            Some(OSD_LIVE)
                        } else if self.hud {
                            self.osd_mem.filter(|i| row(*i)).or_else(|| hud::across(&cells, OSD_PLAY, 1)).or_else(|| cells.first().map(|c| c.id))
                        } else {
                            Some(OSD_PLAY)
                        };
                        self.show_hud(cx, fx);
                        Handled::Yes
                    }
                    (_, _) if digit_key(*sym, *wcode).is_some() && cx.views.store.settings.seek_number_keys => {
                        // 0..9: jump to 0..90 % of the video.
                        let st = cx.views.player;
                        if st.duration_ms > 0 && !st.live {
                            let to = st.duration_ms * digit_key(*sym, *wcode).unwrap_or(0) / 10;
                            self.drop_seek_target();
                            fx.push(Fx::App(YtFx::SeekTo(to)));
                            fx.push(Fx::App(YtFx::Toast(ui::fmt_time(to))));
                            self.preview_until = cx.views.now_ms + 1500;
                        }
                        self.show_hud(cx, fx);
                        Handled::Yes
                    }
                    // From the seek bar down to what comes next; on hidden controls: they show, on
                    // the seek bar.
                    (Key::Down, _) => {
                        if self.hud {
                            self.enter_rows(cx);
                        }
                        self.show_hud(cx, fx);
                        Handled::Yes
                    }
                    _ => {
                        self.show_hud(cx, fx);
                        Handled::Yes
                    }
                }
            }
            _ => Handled::Yes,
        }
    }
}

impl Focusable<YtHost> for PlayerScreen {
    fn groups(&self, _cx: &Cx<'_, YtHost>, _out: &mut Vec<GroupSpec>) {}
    fn group_of(&self, _key: &u32, _cx: &Cx<'_, YtHost>) -> Option<GroupId> {
        None
    }
    fn neighbour(&self, _key: FocusKey<u32>, _dir: Dir, _cx: &Cx<'_, YtHost>) -> Step<u32> {
        Step::Edge
    }
    fn place(&self, _key: &u32, _cx: &Cx<'_, YtHost>, _at: At) -> Option<Placed> {
        None
    }
    fn reconcile(&self, want: FocusKey<u32>, _cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        want
    }
    fn seat(&self, _g: GroupId, _from: Placed, _cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        FocusKey { entry: self.entry, elem: 0 }
    }
}

impl Screen<YtHost> for PlayerScreen {
    fn name(&self) -> &'static str {
        "player"
    }
    fn state(&self) -> &dyn LogicalState {
        &self.state
    }
    fn crumb(&self, _cx: &Cx<'_, YtHost>) -> Option<Cow<'_, str>> {
        None
    }
    fn prepare(&mut self, _b: &mut Budget, _cx: &Cx<'_, YtHost>) {}
    fn draw(&mut self, f: &mut DrawFrame<'_, '_, YtHost>) {
        let p = f.painter;
        let cx = f.cx;
        let st = cx.views.player;
        // For a panel over the video (the live chat), drawn after this, to dim with the picture.
        // (Not by a player drawn ahead of its opening.)
        if NEWEST.with(|n| n.get()) == Some(self.entry) {
            let s = &cx.views.store.settings;
            ui::set_player_dim(if self.dimmed { s.screen_off_dimming } else { 0 }, ui::key_lifts_dim(s.screen_off_dimming, s.screen_off_timeout_secs));
            if std::mem::take(&mut self.fresh) {
                STAYS_DARK.with(|d| d.borrow_mut().take());
            }
        }
        // Screen dimming: black over the picture (and its subtitles) at the chosen amount. A
        // switched-off screen shows nothing at all, not even while a video loads.
        let dim_alpha = if self.dimmed { cx.views.store.settings.screen_off_dimming.min(100) as f32 / 100.0 } else { 0.0 };
        if dim_alpha >= 1.0 {
            ui::fill(p, Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, [0.0, 0.0, 0.0, 1.0]);
            return;
        }
        // Status in the middle while there is no picture yet / on failure.
        let centre = match &st.phase {
            Phase::Idle | Phase::Resolving | Phase::Loading => Some(String::new()),
            Phase::Failed(e) => Some(e.clone()),
            _ => None,
        };
        // Windows simulator: no media pipeline and no video plane; mark where the picture would be
        // (in the mini player's window the main loop marks it).
        #[cfg(feature = "sim")]
        if centre.is_none() && st.mini.is_none() {
            ui::fill(p, Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, [0.06, 0.06, 0.07, 1.0]);
            ui::text(p, "Simulator: no video", 960.0, 300.0, 36, ui::DIM, ui::ALIGN_CENTER, false);
            let res = if st.height > 0 { format!("{}p  \u{00B7}  ", st.height) } else { String::new() };
            ui::text(p, &format!("{res}fake clock, HUD and menus only"), 960.0, 356.0, 26, ui::DIM, ui::ALIGN_CENTER, false);
        }
        let no_picture = centre.is_some();
        if let Some(msg) = centre {
            ui::fill(p, Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, [0.0, 0.0, 0.0, 1.0]);
            if msg.is_empty() && self.hud {
                // The play button shows it.
            } else if msg.is_empty() && crate::opening::on() {
                // The picture it opened with.
            } else if msg.is_empty() {
                // Loading / starting: a spinner, no words.
                ui::spinner(p, cx.views.now_ms, 960.0, 540.0);
            } else {
                // The failure: a headline, YouTube's (or our) reason under it in full; a members-only
                // video just says so.
                ui::text(p, "Can't play this video", 960.0, 440.0, 40, ui::WHITE, ui::ALIGN_CENTER, true);
                // Network trouble and YouTube's common refusals in the interface's language;
                // anything else as it came.
                let msg = match crate::net::classify(&msg) {
                    Some(n) => format!("{}. {}", crate::i18n::tr(n.title()), crate::i18n::tr(n.advice())),
                    None => refusal_text(&msg, cx.views.store.signed_in).map_or_else(|| crate::i18n::tr_parts(&msg), |t| crate::i18n::tr(t).to_string()),
                };
                let lines = msg.lines().flat_map(|l| ui::wrap_lines(f.measure, l, 1300.0, 28, false, 9));
                for (i, line) in lines.take(11).enumerate() {
                    ui::text_raw(p, &line, 960.0, 510.0 + i as f32 * 42.0, 28, ui::DIM, ui::ALIGN_CENTER, false);
                }
            }
        }
        // Audio only: black where the picture would be, under everything else (dimming included).
        if st.audio_only && !no_picture {
            crate::audio_only::draw(p, f.measure, st, cx.views.now_ms);
        }
        // Rebuffering (the download fell behind): the picture stays, a spinner over it, and after a
        // moment the reason.
        if let (Some(since), false) = (st.buffering_since, no_picture) {
            if !self.hud {
                ui::fill(p, Rect::new(910.0, 490.0, 100.0, 100.0), 50.0, [0.0, 0.0, 0.0, 0.45]);
                ui::spinner(p, cx.views.now_ms, 960.0, 540.0);
            }
            if st.switching_source {
                // YouTube refused the stream partway: not the connection's fault.
                ui::text(p, "Switching to another stream source", 960.0, 626.0, 30, ui::WHITE, ui::ALIGN_CENTER, true);
            } else if cx.views.now_ms.wrapping_sub(since) > 2000 {
                ui::text(p, "Slow connection", 960.0, 626.0, 30, ui::WHITE, ui::ALIGN_CENTER, true);
            }
        }
        // Everything below (captions, OSD, toasts) is dimmed over HDR video.
        let _dim = ui::HdrDim::begin(ui::hdr_playing(st));
        if !no_picture {
            // Not around the audio-only black screen: off there, it lights no bars and fetches no
            // storyboard sheets.
            crate::ambient::draw(p, st, cx.views.store.settings.ambient_mode && !st.audio_only, cx.views.now_ms);
        }
        // The picture the video opened with, until it plays.
        crate::opening::draw_held(p, !self.hud, cx.views.now_ms);
        let ex = st.extras.clone();
        // (Not under the rows, which take the screen.)
        if cx.views.store.settings.subtitles && self.sugg_sel.is_none() {
            let at = |cues: &[yt_core::captions::Cue]| yt_core::captions::cue_at(cues, st.position_ms).map(|c| c.text.clone());
            let cue = at(&ex.cues);
            // (One language twice, when the video lacks the other, is one too many.)
            let second = if ex.second_language == cx.views.store.settings.subtitle_second { at(&ex.second_cues).filter(|t| Some(t) != cue.as_ref()) } else { None };
            if cue.is_some() || second.is_some() {
                // With the controls up: just above them, or higher if the subtitle offset already
                // puts them there.
                let osd_top = self.hud.then(|| self.covered_from());
                let s = &cx.views.store.settings;
                let bottom = match osd_top {
                    Some(top) => (s.subtitle_bottom_offset as f32).max(1080.0 - top + 12.0),
                    None => s.subtitle_bottom_offset as f32,
                };
                let bottom = if p.is_recording() { bottom } else { self.sub_bottom.step([bottom], 0.5, false)[0] };
                SUB_STYLE.with(|c| c.set(match s.subtitle_style.as_str() { "shadow" => 1, "box" => 2, _ => 0 }));
                let face = match s.subtitle_font.as_str() { "sans" => 1, "serif" => 2, "mono" => 3, "roboto" => 4, _ => 0 };
                // Bold faces are 1..4, regular ones 5..8; -1 is the app font's regular weight.
                SUB_FACE.with(|c| c.set(match (face, s.subtitle_bold) { (0, true) => 0, (0, false) => -1, (f, true) => f, (f, false) => f + 4 }));
                let ink = ui::subtitle_colour_named(&s.subtitle_color).unwrap_or(ui::WHITE);
                if ui::comments_open() {
                    // On the shrunk video beside the comments.
                    let [_, y, _, h] = ui::beside_panel(st.width, st.height);
                    draw_captions(p, f.measure, cue.as_deref(), second.as_deref(), s.subtitle_size as f32 * 0.7, 1080.0 - (y + h) + s.subtitle_bottom_offset as f32 * 0.6, ink, (618.0, 1100.0));
                } else {
                    draw_captions(p, f.measure, cue.as_deref(), second.as_deref(), s.subtitle_size as f32, bottom, ink, (960.0, 1700.0));
                }
            }
        }
        // Under the screen dimming, like the captions.
        if self.details_shown(cx) && !ui::comments_open() {
            // Below the title while the controls are up.
            let top = if self.hud && self.sugg_sel.is_none() { 230.0 } else { 40.0 };
            let top = if p.is_recording() { top } else { self.details_top.step([top], 0.5, false)[0] };
            crate::video_details::draw(p, f.measure, st, top, crate::video_details::drift(cx.views.now_ms as u64));
        }
        if dim_alpha > 0.0 {
            ui::fill(p, Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, [0.0, 0.0, 0.0, dim_alpha]);
        }
        if ui::comments_open() {
            return;
        }
        // They fade in and out.
        if let Some(mut u) = self.up_next.take() {
            if u.draw(p, f.measure, cx.views.now_ms, cx.views.store.settings.up_next_secs) {
                self.up_next = Some(u);
            }
        }
        let shown = self.hud || matches!(st.phase, Phase::Failed(_));
        let to = shown as u8 as f32;
        let k = if p.is_recording() { to } else { self.shown.step([to], 0.01, false)[0].clamp(0.0, 1.0) };
        // Hidden controls stay hidden while the video loads too (a video that follows another
        // starts without them unless the setting asks for them); a failure brings them up.
        if k <= 0.0 {
            common::toast(p, cx);
            return;
        }
        let p = p.alpha(crate::opening::controls_alpha() * k);
        if shown {
            self.draw_hud(p, f.measure, cx);
            self.last_sel = self.osd_sel;
        } else {
            // On their way out they keep the look they had.
            let now = std::mem::replace(&mut self.osd_sel, self.last_sel);
            self.draw_hud(p, f.measure, cx);
            self.osd_sel = now;
        }
    }
    fn render(&self) -> RenderStrategy {
        RenderStrategy::VideoPlane
    }
}


/// The viewer's rating of the playing video: what they last pressed, else what YouTube said.
pub fn rating(cx: &Cx<'_, YtHost>) -> Option<yt_core::watch::LikeStatus> {
    let st = cx.views.player;
    cx.views.store.rated.get(&st.video_id).copied().or_else(|| st.extras.watch.as_ref().map(|w| w.like_status))
}

/// The playing video is in a playlist: one of the account's (what the playlist picker last showed,
/// else what YouTube said when the video opened) or one on this TV.
pub(crate) fn in_playlist(cx: &Cx<'_, YtHost>) -> bool {
    let st = cx.views.player;
    let store = cx.views.store;
    let youtube = store.playlist_options.get(&st.video_id).map(|l| l.iter().any(|o| o.contains)).or(st.extras.in_playlist).unwrap_or(false);
    youtube || store.local.lists.iter().any(|l| l.contains(&st.video_id))
}

/// Subscribed to the playing video's channel: what the viewer last pressed, else what YouTube said.
pub(crate) fn subscribed_now(cx: &Cx<'_, YtHost>) -> bool {
    let w = cx.views.player.extras.watch.as_ref();
    let pressed = w.and_then(|w| w.subscribe_actions.channel_ids.first().or(Some(&w.channel_id))).and_then(|id| cx.views.store.subscribed.get(id).copied());
    pressed.or_else(|| w.and_then(|w| w.subscribed)).unwrap_or(false)
}

/// The storyboard frame at `at_ms` (the playhead, or the seek waiting for OK), above the seek
/// bar (while seeking). Returns its top edge, `None` for a video without a storyboard.
fn storyboard_preview(p: plx_ui::Painter, st: &crate::host::PlayerView, at_ms: u64, bar: Rect, frac: f32) -> Option<f32> {
    let ex = &st.extras;
    let level = yt_core::storyboard::best_level(&ex.levels, 320)?;
    let fr = yt_core::storyboard::frame_at(level, at_ms, st.duration_ms);
    let (tex, tw, th) = plx_ui::tex::resolve_wh_on(1, &fr.sheet_url, 0, 0, false);
    // The frame's own shape (a vertical video's is tall), within 384x216.
    let k = (384.0 / fr.w.max(1) as f32).min(216.0 / fr.h.max(1) as f32);
    let (pw, ph) = (fr.w as f32 * k, fr.h as f32 * k);
    let px = (bar.x + bar.w * frac - pw / 2.0).clamp(bar.x, bar.x + bar.w - pw);
    let r = Rect::new(px, bar.y - ph - 40.0, pw, ph);
    ui::fill(p, Rect::new(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0), 10.0, ui::WHITE);
    if tex != 0 && tw > 0.0 && th > 0.0 {
        // plx's uv is [u, v, width, height] (`Rect::cover_uv`), in the sheet's pixels.
        let uv = [fr.x as f32 / tw, fr.y as f32 / th, fr.w as f32 / tw, fr.h as f32 / th];
        p.tex_uv(tex, uv, r, crate::looks::rad(8.0), ui::dimmed(ui::WHITE));
    } else {
        ui::fill(p, r, 8.0, [0.1, 0.1, 0.12, 1.0]);
    }
    ui::text(p, &ui::fmt_time(at_ms), r.x + r.w / 2.0, r.y + r.h - 44.0, 28, ui::WHITE, ui::ALIGN_CENTER, true);
    Some(r.y - 4.0)
}

/// The name of the chapter at `at_ms` on a dark plate that ends above `over`, centred on the
/// playhead as far as the bar's ends allow. Returns the plate's top edge.
fn seek_chapter(p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, st: &crate::host::PlayerView, at_ms: u64, bar: Rect, frac: f32, over: f32) -> Option<f32> {
    let w = st.extras.watch.as_ref()?;
    let name = w.chapters[yt_core::watch::chapter_at(&w.chapters, at_ms)?].title.trim();
    if name.is_empty() {
        return None;
    }
    let r = chapter_plate(ui::text_width(m, name, 30, true), bar, frac, over);
    ui::fill(p, r, r.h / 2.0, [0.08, 0.08, 0.09, 0.9]);
    ui::text_cut(p, m, name, r.x + r.w / 2.0, r.y + 9.0, r.w - 48.0, 30, ui::WHITE, ui::ALIGN_CENTER, true);
    Some(r.y)
}

/// Where that plate goes for a name `text_w` wide.
fn chapter_plate(text_w: f32, bar: Rect, frac: f32, over: f32) -> Rect {
    let (w, h) = (text_w.min(1000.0) + 48.0, 54.0);
    Rect::new((bar.x + bar.w * frac - w / 2.0).clamp(bar.x, bar.x + bar.w - w), over - 12.0 - h, w, h)
}

/// The remote's number keys: 0..9 (SDL symbols / LG key codes 48..57).
fn digit_key(sym: u32, wcode: u32) -> Option<u64> {
    [sym, wcode].into_iter().find(|k| (48..=57).contains(k)).map(|k| (k - 48) as u64)
}

/// The text after the duration under the seek bar ("Time in the controls"): the time left, or the
/// wall-clock time the video ends at the current speed; `None` when off (or live / finished).
pub fn ending_text(st: &crate::host::PlayerView, s: &crate::settings::Settings) -> Option<String> {
    use crate::settings::ControlsTime;
    if st.live || st.duration_ms <= st.shown_ms() {
        return None;
    }
    let left = st.duration_ms - st.shown_ms();
    match s.controls_time {
        ControlsTime::Off => None,
        ControlsTime::Remaining => Some(crate::i18n::tr("{} left").replace("{}", &ui::fmt_time(left))),
        ControlsTime::Ending => {
            let rate = if st.rate > 0.0 { st.rate as f64 } else { 1.0 };
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
            let end = now + (left as f64 / 1000.0 / rate).round() as i64 + local_offset_secs();
            let (h, m) = ((end / 3600).rem_euclid(24), (end / 60).rem_euclid(60));
            let t = common::clock_text(h, m, s.time_24h);
            Some(crate::i18n::tr("Ends at {}").replace("{}", &t))
        }
    }
}

#[cfg(feature = "sim")]
fn local_offset_secs() -> i64 {
    crate::sim::local_offset_secs()
}

#[cfg(not(feature = "sim"))]
fn local_offset_secs() -> i64 {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff as i64
        }
    }
}

/// The playlist playing: the play queue when it is a playlist and holds the playing video.
fn playing_list<'a>(cx: &Cx<'a, YtHost>, current: &str) -> Option<&'a PlayQueue> {
    list_of(cx.views.store, current)
}

fn list_of<'a>(store: &'a crate::store::Store, current: &str) -> Option<&'a PlayQueue> {
    store.play_queue.as_ref().filter(|q| q.playlist && q.contains(current))
}

/// A playlist plays: `current` is in it, or is a "Play next" video in the middle of it.
fn in_a_list(store: &crate::store::Store, current: &str) -> bool {
    list_of(store, current).is_some() || resuming(store, current)
}

/// A "Play next" video plays in the middle of a playlist, which goes on after it.
fn resuming(store: &crate::store::Store, current: &str) -> bool {
    store.play_queue.as_ref().is_some_and(|q| q.playlist && !q.contains(current) && q.resume_after.as_ref().is_some_and(|v| q.contains(v)))
}

/// The playlist line ([`list_line`]) with a list icon before it, cut to `w` px.
fn list_eyebrow(p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, line: &str, x: f32, y: f32, w: f32, size: i32) {
    let s = size as f32;
    ui::icon::draw(p, ui::icon::Kind::List, Rect::new(x, y + s * 0.12, s, s), ui::WHITE, false);
    ui::text_cut(p, m, line, x + s + 12.0, y, w - s - 12.0, size, ui::WHITE, ui::ALIGN_LEFT, true);
}

/// The start of the line under the title: the channel, after "18+" for an age-restricted video.
pub(crate) fn author_line(st: &crate::player::Status, sep: &str) -> String {
    if st.age_restricted == Some(true) {
        format!("18+{sep}{}", st.author)
    } else {
        st.author.clone()
    }
}

/// The line under the title, made to fit `room`: `width` measures it with the given parts
/// (views, age, subscribers); the least needed go first (subscribers, then the age, then the
/// views) until it fits.
fn fit_byline(
    width: impl Fn(Option<&str>, Option<&str>, Option<&str>) -> f32,
    room: f32,
    views: Option<String>,
    age: Option<String>,
    subs: Option<String>,
) -> (Option<String>, Option<String>, Option<String>) {
    let (mut v, mut a, mut sb) = (views, age, subs);
    let fits = |v: &Option<String>, a: &Option<String>, sb: &Option<String>| width(v.as_deref(), a.as_deref(), sb.as_deref()) <= room;
    if !fits(&v, &a, &sb) {
        sb = None;
    }
    if !fits(&v, &a, &sb) {
        a = None;
    }
    if !fits(&v, &a, &sb) {
        v = None;
    }
    (v, a, sb)
}

#[cfg(test)]
mod button_tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn a_short_press_switches_the_subtitles() {
        let mut s = Settings { subtitle_language: "en".into(), subtitle_auto_translate: false, ..Default::default() };
        let of = |l: &[&str]| std::iter::once(("Off".to_string(), None)).chain(l.iter().map(|l| (l.to_string(), Some(l.to_string())))).collect::<Vec<_>>();
        assert_eq!(cc_switch(true, of(&["en", "de"]), &s), Some(None));
        assert_eq!(cc_switch(false, of(&["en", "de"]), &s), Some(Some("en".into())));
        assert_eq!(cc_switch(false, of(&["fr"]), &s), Some(Some("fr".into())), "the only one there is");
        assert_eq!(cc_switch(false, of(&["fr", "de"]), &s), None, "the viewer picks");
        s.subtitle_auto_translate = true;
        assert_eq!(cc_switch(false, of(&["fr", "de"]), &s), Some(Some("en".into())));
    }
}

#[cfg(test)]
mod dark_tests {
    use super::{carry_dim, starts_dark};

    #[test]
    fn a_dark_screen_stays_dark_for_the_video_that_follows() {
        carry_dim("next", (1.0, true));
        assert!(starts_dark("next"));
        assert!(super::dark(), "black between the two players too");
        assert!(!starts_dark("other"), "a video opened by the viewer lights up");
        carry_dim("next", (0.0, true));
        assert!(!starts_dark("next"), "the screen was lit");
        carry_dim("next", (0.5, false));
        assert!(!starts_dark("next"), "a partial dim at once goes by its setting");
    }
}

#[cfg(test)]
mod end_tests {
    use crate::next_up::{on_ended, EndAction, EndContext};
    use crate::settings::{PlaybackMode, Settings};

    #[test]
    fn the_end_decision_is_next_ups_on_what_the_store_and_player_hold() {
        // Nothing queued, no list, no watch page: the decision is the mode's own.
        let store = crate::store::Store::new(Settings::default());
        let player = crate::host::PlayerView::default();
        for mode in [PlaybackMode::PlayNext, PlaybackMode::RepeatOne, PlaybackMode::PauseEach, PlaybackMode::CloseEach, PlaybackMode::ListOnce, PlaybackMode::Shuffle] {
            for loop_short in [false, true] {
                let c = EndContext { current: "a", mode, loop_short, play_next: &[], queue: None, yt_playlist: None, autoplay: None };
                assert_eq!(super::end_action(&store, &player, "a", mode, loop_short, 7), on_ended(&c, crate::play_queue::seed(7)), "{mode:?}");
            }
        }
        // The settings' mode, and no Short to loop without a Shorts list.
        assert_eq!(super::end_of_video(&store, &player, "a", 7), super::end_action(&store, &player, "a", store.settings.playback_mode, false, 7));
        let mut store = store;
        store.settings.playback_mode = PlaybackMode::RepeatOne;
        assert_eq!(super::end_of_video(&store, &player, "a", 7), EndAction::Replay);
        store.settings.playback_mode = PlaybackMode::CloseEach;
        assert_eq!(super::end_of_video(&store, &player, "a", 7), EndAction::Close);
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn item(id: &str) -> yt_core::model::Item {
        yt_core::model::Item { id: id.into(), ..Default::default() }
    }

    /// A player whose watch page has loaded with this in it.
    fn watching(watch: yt_core::watch::WatchInfo) -> crate::host::PlayerView {
        crate::host::PlayerView { extras: std::sync::Arc::new(crate::player::Extras { watch: Some(watch), ..Default::default() }), ..Default::default() }
    }

    #[test]
    fn the_end_decision_reads_the_queue_the_play_next_list_and_the_watch_page() {
        use crate::play_queue::PlayQueue;
        let mut store = crate::store::Store::new(Settings::default());
        store.settings.playback_mode = PlaybackMode::PlayNext;
        store.settings.loop_shorts = false;
        let none = crate::host::PlayerView::default();
        // YouTube's pick, from the watch page.
        let auto = watching(yt_core::watch::WatchInfo { autoplay_next: Some(item("auto")), ..Default::default() });
        assert_eq!(super::end_of_video(&store, &auto, "a", 7), EndAction::Go("auto".into(), None));
        assert_eq!(super::end_of_video(&store, &none, "a", 7), EndAction::Stay, "nothing known to follow");
        // The playlist being played goes on, whatever YouTube picked.
        store.play_queue = Some(PlayQueue::playlist(Some("PL1".into()), "List".into(), ids(&["a", "b", "c"])));
        assert_eq!(super::end_of_video(&store, &auto, "a", 7), EndAction::Go("b".into(), Some("PL1".into())));
        // Still loading: the watch page's playlist knows what follows its last known video.
        store.play_queue.as_mut().unwrap().more = Some("token".into());
        let panel = watching(yt_core::watch::WatchInfo {
            playlist: Some(yt_core::watch::PlaylistPanel { id: "PL1".into(), items: vec![item("a"), item("b"), item("c"), item("d")], ..Default::default() }),
            ..Default::default()
        });
        assert_eq!(super::end_of_video(&store, &panel, "c", 7), EndAction::Go("d".into(), Some("PL1".into())));
        // A video chosen with "Play next" comes before all of it.
        store.play_next = vec![yt_core::local_playlists::Video { video_id: "q".into(), ..Default::default() }];
        assert_eq!(super::end_of_video(&store, &auto, "a", 7), EndAction::Queued("q".into()));
        store.play_next.clear();
        // A Short in a list of Shorts plays again with "Loop Shorts", and only there.
        store.play_queue = Some(PlayQueue::list(ids(&["s1", "s2"]), true));
        assert_eq!(super::end_of_video(&store, &none, "s1", 7), EndAction::Stay, "a list of cards waits for YouTube's pick");
        store.settings.loop_shorts = true;
        assert_eq!(super::end_of_video(&store, &none, "s1", 7), EndAction::Replay);
        assert_eq!(super::end_of_video(&store, &none, "other", 7), EndAction::Stay, "not one of the list's Shorts");
        store.play_queue = Some(PlayQueue::list(ids(&["s1", "s2"]), false));
        assert_ne!(super::end_of_video(&store, &none, "s1", 7), EndAction::Replay, "not a list of Shorts");
    }
}

#[cfg(test)]
mod byline_tests {
    #[test]
    fn the_least_needed_parts_go_first() {
        // Each part 100 px, the channel 100 px.
        let width = |v: Option<&str>, a: Option<&str>, s: Option<&str>| 100.0 + [v, a, s].iter().flatten().count() as f32 * 100.0;
        let parts = || (Some("views".to_string()), Some("age".to_string()), Some("subs".to_string()));
        let (v, a, s) = parts();
        assert_eq!(super::fit_byline(width, 400.0, v, a, s), parts(), "it all fits");
        let (v, a, s) = parts();
        assert_eq!(super::fit_byline(width, 300.0, v, a, s), (Some("views".into()), Some("age".into()), None));
        let (v, a, s) = parts();
        assert_eq!(super::fit_byline(width, 200.0, v, a, s), (Some("views".into()), None, None));
        let (v, a, s) = parts();
        assert_eq!(super::fit_byline(width, 50.0, v, a, s), (None, None, None));
    }
}

/// Where the player is in the playlist: "Playlist title · 3 of 15", or "3 of more than 40" while
/// the rest of it is loading (or could not be loaded); a mix, which has no end: "3 of 25 so far".
fn list_line(q: &PlayQueue, current: &str) -> String {
    use crate::i18n::tr;
    // A long title (some run to a hundred characters) would push the position off the line.
    let title = match q.title.chars().count() {
        0 => tr("Playlist").to_string(),
        n if n > 48 => format!("{}\u{2026}", q.title.chars().take(47).collect::<String>().trim_end()),
        _ => q.title.clone(),
    };
    let of = |words: &str, k: usize, n: usize| tr(words).replacen("{}", &k.to_string(), 1).replacen("{}", &n.to_string(), 1);
    match q.position(current) {
        // A mix never ends: how far into what YouTube has given so far.
        Some((k, n)) if q.infinite && n > 1 => format!("{title} \u{00B7} {}", of("{} of {} so far", k, n)),
        Some(_) if q.infinite => title,
        Some((k, n)) if q.complete() => format!("{title} \u{00B7} {}", of("{} of {}", k, n)),
        Some((k, n)) if n > 1 => format!("{title} \u{00B7} {}", of("{} of more than {}", k, n)),
        _ => title,
    }
}

/// The rows under the controls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RowKind {
    /// "Play next": the queued videos still to come, in their order.
    Queue,
    /// The playing playlist in play order, after its Shuffle button (not for a mix).
    Playlist,
    Suggestions,
}

/// A card of those rows.
enum Tile {
    /// The playlist's Shuffle button, and whether shuffle is on.
    Shuffle(bool),
    Video(yt_core::model::Item),
}

/// The rows under the controls: the playlist first while one plays (as YouTube shows it), then
/// the suggestions.
fn rows(cx: &Cx<'_, YtHost>, current: &str) -> Vec<RowKind> {
    let mut out = Vec::new();
    if !queued(cx, current).is_empty() {
        out.push(RowKind::Queue);
    }
    if playing_list(cx, current).is_some() {
        out.push(RowKind::Playlist);
    }
    if !suggestions(cx).is_empty() {
        out.push(RowKind::Suggestions);
    }
    out
}

/// The videos of "Play next" still to come (the playing one left out), in their order.
fn queued(cx: &Cx<'_, YtHost>, current: &str) -> Vec<yt_core::model::Item> {
    cx.views.store.play_next.iter().filter(|v| v.video_id != current).map(yt_core::local_playlists::Video::to_item).collect()
}

/// A row's heading: the playlist's line, "Play next", or "Suggestions".
fn row_heading(kind: RowKind, cx: &Cx<'_, YtHost>, current: &str) -> String {
    match (kind, playing_list(cx, current)) {
        (RowKind::Queue, _) => crate::i18n::tr("Play next").to_string(),
        (RowKind::Playlist, Some(q)) => list_line(q, current),
        _ => crate::i18n::tr("Suggestions").to_string(),
    }
}

/// The playlist row starts with its Shuffle button (a finite list of more than one video).
fn shuffle_offset(q: &PlayQueue) -> usize {
    q.can_shuffle() as usize
}

/// The number of cards in a row.
fn row_len(kind: RowKind, cx: &Cx<'_, YtHost>, current: &str) -> usize {
    match kind {
        RowKind::Queue => queued(cx, current).len(),
        RowKind::Playlist => playing_list(cx, current).map_or(0, |q| q.len() + shuffle_offset(q)),
        RowKind::Suggestions => suggestions(cx).len(),
    }
}

/// Whether the playing playlist is shuffled, as its Shuffle button shows it (the Shuffle playback
/// mode shuffles it unless the viewer switched that off); `None` when it offers no shuffle (no
/// playlist, or a mix).
pub(crate) fn playlist_shuffle(cx: &Cx<'_, YtHost>) -> Option<bool> {
    let q = playing_list(cx, &cx.views.player.video_id)?;
    let mode_on = cx.views.store.settings.playback_mode == PlaybackMode::Shuffle && !q.keep_order;
    (shuffle_offset(q) > 0).then(|| q.shuffled() || mode_on)
}

/// The card in column `col` of a row.
fn tile(kind: RowKind, cx: &Cx<'_, YtHost>, current: &str, col: usize) -> Option<Tile> {
    match kind {
        RowKind::Playlist => {
            let q = playing_list(cx, current)?;
            let off = shuffle_offset(q);
            if col < off {
                return Some(Tile::Shuffle(playlist_shuffle(cx).unwrap_or(false)));
            }
            // The playing video's own tile in a mix's panel comes without its title: the
            // player's.
            q.item(col - off).map(|mut it| {
                if it.title.is_empty() && it.id == current {
                    it.title = cx.views.player.title.clone();
                    it.lines = vec![cx.views.player.author.clone()];
                }
                Tile::Video(it)
            })
        }
        RowKind::Suggestions => suggestions(cx).into_iter().nth(col).map(Tile::Video),
        RowKind::Queue => queued(cx, current).into_iter().nth(col).map(Tile::Video),
    }
}

/// The video a card in the rows plays (a mix or playlist: its first).
fn video_of(it: &yt_core::model::Item) -> &str {
    match &it.endpoint {
        Some(yt_core::model::Endpoint::Watch { video_id, .. }) if !video_id.is_empty() => video_id,
        _ => &it.id,
    }
}

/// Video `id` as the rows have it: near the playing video in a playlist (which may be long), or
/// among the others; else YouTube's pick.
fn item_of(id: &str, cx: &Cx<'_, YtHost>) -> Option<yt_core::model::Item> {
    let current = &cx.views.player.video_id;
    let near = playing_col(cx, current).map_or(0..0, |c| c.saturating_sub(1)..c + 2);
    let listed = near.map(|c| tile(RowKind::Playlist, cx, current, c)).filter_map(|t| match t {
        Some(Tile::Video(it)) => Some(it),
        _ => None,
    });
    listed.chain(queued(cx, current)).chain(suggestions(cx)).chain(cx.views.player.extras.watch.as_ref().and_then(|w| w.autoplay_next.clone())).find(|it| video_of(it) == id)
}

/// The playing video's column in the playlist row.
fn playing_col(cx: &Cx<'_, YtHost>, current: &str) -> Option<usize> {
    let q = playing_list(cx, current)?;
    Some(q.index(current)? + shuffle_offset(q))
}

/// Next video when one ends: the next playlist item (or the first when repeating the list),
/// else the watch page's autoplay pick.
/// What each OSD button does, in words (its tooltip).
/// A button's name under or over it, translated; the like and dislike buttons add their count, as
/// SmartTube's do ("Like  6,992").
fn osd_label(i: usize, cx: &Cx<'_, YtHost>) -> String {
    let name = crate::i18n::tr(osd_name(i)).to_string();
    let ex = &cx.views.player.extras;
    let count = match i {
        OSD_LIKE => ex.votes.as_ref().map(|v| ui::full_count(v.likes)).or_else(|| ex.watch.as_ref().and_then(|w| w.like_count_text.clone())),
        OSD_DISLIKE => ex.votes.as_ref().map(|v| ui::full_count(v.dislikes)),
        OSD_COMMENTS if super::live_chat::available(cx).is_none() => comment_count(cx).map(str::to_string),
        _ => None,
    };
    match count {
        Some(c) => format!("{name}  {c}"),
        None => name,
    }
}

/// The video's comment count as YouTube writes it ("35", "1.2K"); none while the watch page
/// loads, where comments are off, or where there are none (#50).
fn comment_count<'a>(cx: &'a Cx<'_, YtHost>) -> Option<&'a str> {
    let w = cx.views.player.extras.watch.as_ref()?;
    w.comments_continuation.as_ref()?;
    w.comments_count_text.as_deref().map(str::trim).filter(|c| !c.is_empty() && *c != "0")
}

/// The Comments button is greyed out, as Chapters is without chapters (#50): the video's watch page
/// came and it has no comments (they are off: no comments token; or there are none: no count).
/// Not for a live video with its chat. It still opens the panel, which says so.
fn no_comments(cx: &Cx<'_, YtHost>) -> bool {
    cx.views.player.extras.watch.is_some() && super::live_chat::available(cx).is_none() && comment_count(cx).is_none()
}

/// The Video info button is greyed out when the video's page came with neither a description nor
/// chapters (#77): the page would show only what the player already shows. It still opens.
fn no_info(cx: &Cx<'_, YtHost>) -> bool {
    cx.views.player.extras.watch.as_ref().is_some_and(|w| w.description.trim().is_empty() && w.chapters.is_empty())
}

/// What a short press on the subtitles button does when it has a hold of its own: `Some(None)` off,
/// `Some(language)` on in it; `None` when the chosen language is not there (the viewer picks).
fn cc_switch(on: bool, choices: Vec<(String, Option<String>)>, s: &crate::settings::Settings) -> Option<Option<String>> {
    if on {
        return Some(None);
    }
    let langs: Vec<String> = choices.into_iter().filter_map(|(_, l)| l).collect();
    if let [only] = &langs[..] {
        return Some(Some(only.clone()));
    }
    let base = |l: &str| crate::i18n::known_language(l).split('-').next().unwrap_or(l).to_string();
    let there = langs.iter().any(|l| base(l) == base(&s.subtitle_language)) || s.subtitle_auto_translate;
    there.then(|| Some(s.subtitle_language.clone()))
}

/// The name of the button the settings call `key`.
pub(crate) fn button_name(key: &str) -> &'static str {
    osd_name(hud::id_of(key).unwrap_or(OSD_OPTIONS))
}

pub(crate) fn osd_name(i: usize) -> &'static str {
    crate::i18n::tr(match i {
        OSD_PLAY => "Play / pause",
        OSD_PREV => "Previous video",
        OSD_NEXT => "Next video",
        OSD_REPEAT => "Playback mode",
        OSD_SPEED => "Speed",
        OSD_DIM => "Screen dimming",
        OSD_CHAPTERS => "Chapters",
        OSD_COMMENTS => "Comments",
        OSD_SEARCH => "Search",
        OSD_OPTIONS => "Options",
        OSD_CHANNEL => "Channel",
        OSD_LIKE => "Like",
        OSD_DISLIKE => "Dislike",
        OSD_CC => "Subtitles",
        OSD_SAVE => "Save to playlist",
        OSD_SUBSCRIBE => "Subscribe",
        OSD_INFO => "Video info",
        OSD_QUALITY => "Quality",
        OSD_ZOOM => "Video zoom",
        OSD_BACK => "Skip back",
        OSD_FWD => "Skip forward",
        OSD_SLEEP => "Sleep timer",
        OSD_DOWNLOAD => "Download",
        OSD_QUEUE => "Up next",
        OSD_LIVE => "Go live",
        _ => "SponsorBlock",
    })
}


impl PlayerScreen {
    /// The rows taking the screen: the title on top, then the rows with their headings, the one being
    /// browsed in front. `k`: how far they have come up, 0 (the first peeks in at the foot of the
    /// screen, small) to 1.
    fn draw_rows_full(&mut self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, k: f32) {
        let st = cx.views.player;
        let words = p.alpha(crate::motion::smooth((k - 0.25) / 0.6));
        ui::fill(p.alpha(k.clamp(0.0, 1.0)), Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, [0.0, 0.0, 0.0, 0.82]);
        let all = rows(cx, &self.video_id);
        // Two rows: the title higher, so that each row's raised card and caption (347 px from its
        // top) stay clear of the next row's heading.
        let (title_y, top) = if all.len() > 1 { (56.0, 250.0) } else { (90.0, 560.0) };
        // Three rows (Play next, the playlist, the suggestions): two at a time, the browsed one
        // and the one above it.
        let first = self.sugg_row(cx).unwrap_or(0).saturating_sub(1).min(all.len().saturating_sub(2)) as f32;
        let first = if p.is_recording() { first } else { self.top_row.step([first], 0.002, false)[0] };
        let title = words.translate(0.0, 70.0 * (1.0 - k));
        ui::glide(title, m, &st.title, 96.0, title_y, 1728.0, 48, ui::WHITE, true, ui::GLIDE_PLAYER_TITLE);
        ui::text_raw(title, &st.author, 96.0, title_y + 66.0, 28, ui::DIM, ui::ALIGN_LEFT, false);
        self.row_rects.clear();
        // Small and low at first, where the cards peeked in.
        let small = PEEK_W / ROW_CARD_W;
        let moved = p.translate(0.0, (PEEK_Y - top) * (1.0 - k));
        let about = Rect::new(96.0, top, 1728.0, 1080.0);
        let zoom = plx_gfx::gfx::Zoom::about(about, (0.0, 0.0), small + (1.0 - small) * k);
        let moved = if k >= 1.0 { p } else { moved.zoomed(zoom) };
        for (r, kind) in all.iter().enumerate() {
            // A row past either end fades as it goes.
            let at = r as f32 - first;
            let a = (1.0 + at).min(2.0 - at).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let y = top + at * ROW_PITCH;
            let heading = row_heading(*kind, cx, &self.video_id);
            let on = *kind == self.sugg_kind;
            let p = if a < 1.0 { moved.alpha(a) } else { moved };
            ui::text_raw(p.alpha(crate::motion::smooth((k - 0.25) / 0.6)), &heading, 96.0, y - 74.0, 34, if on { ui::WHITE } else { ui::DIM }, ui::ALIGN_LEFT, true);
            self.draw_row(p, m, cx, r, self.sugg_sel.filter(|_| on), y);
        }
        common::toast(words, cx);
    }

    /// Row `r` of [`rows`] at `y`: `sel` is the selected column while it is browsed; otherwise a
    /// playlist rests on its playing video.
    fn draw_row(&mut self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, r: usize, sel: Option<usize>, y: f32) {
        let Some(&kind) = rows(cx, &self.video_id).get(r) else { return };
        let n = row_len(kind, cx, &self.video_id);
        let playing = match kind {
            RowKind::Playlist => playing_col(cx, &self.video_id),
            RowKind::Suggestions | RowKind::Queue => None,
        };
        let focus = sel.or(playing).unwrap_or(0);
        let current = self.video_id.clone();
        let rects = draw_cards(p, m, n, &|c| tile(kind, cx, &current, c), sel, focus, playing, y, kind as usize);
        self.row_rects.extend(rects.into_iter().map(|(c, rect)| ((kind, c), rect)));
    }
}

/// The rows' motion, kept between frames (one per row kind): where the row is scrolled to (in
/// cards) and how far each card is lifted (0..1), eased toward the selection as the lists' cards
/// are.
struct SuggMotion {
    /// The row it belongs to (first card, count): another row starts at rest.
    key: (String, usize),
    scroll: f32,
    pop: Vec<f32>,
    at: std::time::Instant,
}

thread_local! {
    static SUGG_MOTION: std::cell::RefCell<[Option<SuggMotion>; 3]> = const { std::cell::RefCell::new([None, None, None]) };
}

/// Moves `x` toward `to` for `dt` seconds (a critically damped ease without overshoot);
/// `true` while it is still on its way.
fn ease_to(x: &mut f32, to: f32, dt: f32) -> bool {
    const RATE: f32 = 12.0;
    *x += (to - *x) * (1.0 - (-RATE * dt).exp());
    if (to - *x).abs() < 0.002 {
        *x = to;
        false
    } else {
        true
    }
}

/// The part of a `w` x `h` thumbnail (as `tex_uv` takes it: x, y, width, height) that fills a
/// 16:9 card: its middle. YouTube's playlist and mix items often come as 4:3 pictures with black
/// bars baked in above and below; stretched over the card, the picture looked squashed.
fn crop_16_9(w: f32, h: f32) -> [f32; 4] {
    if w <= 0.0 || h <= 0.0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let card = 16.0 / 9.0;
    let pic = w / h;
    if pic < card {
        // Taller than 16:9: the middle band.
        let vh = pic / card;
        [0.0, (1.0 - vh) / 2.0, 1.0, vh]
    } else {
        // Wider: the middle part across.
        let uw = card / pic;
        [(1.0 - uw) / 2.0, 0.0, uw, 1.0]
    }
}

#[cfg(test)]
mod crop_tests {
    #[test]
    fn a_4_3_thumbnail_shows_its_16_9_middle() {
        let c = super::crop_16_9(480.0, 360.0);
        assert!((c[1] - 0.125).abs() < 1e-4 && (c[3] - 0.75).abs() < 1e-4, "{c:?}");
        assert_eq!(super::crop_16_9(1280.0, 720.0), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(super::crop_16_9(0.0, 0.0), [0.0, 0.0, 1.0, 1.0]);
    }
}

fn with_alpha(c: [f32; 4], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], c[3] * a]
}

fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t]
}

/// A row of `n` cards at `y` (`tile` gives each), returning where each visible one was drawn. It
/// glides to column `focus` (one before it stays in view); the selected card (`sel`) lifts on an
/// ease and its title and detail glide when they do not fit, as a selected card in a list does.
/// The `playing` card is marked. `slot` keeps this row's motion apart from the other row's.
#[allow(clippy::too_many_arguments)]
fn draw_cards(
    p: plx_ui::Painter,
    m: &dyn plx_machine::machine::Measure,
    n: usize,
    tile: &dyn Fn(usize) -> Option<Tile>,
    sel: Option<usize>,
    focus: usize,
    playing: Option<usize>,
    y: f32,
    slot: usize,
) -> Vec<(usize, Rect)> {
    const W: f32 = ROW_CARD_W;
    const H: f32 = ROW_CARD_H;
    const GAP: f32 = 32.0;
    const PITCH: f32 = W + GAP;
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let target = focus.saturating_sub(1) as f32;
    let first_id = match tile(0) {
        Some(Tile::Video(it)) => it.id,
        Some(Tile::Shuffle(_)) => match tile(1) {
            Some(Tile::Video(it)) => it.id,
            _ => String::new(),
        },
        None => String::new(),
    };
    let key = (first_id, n);
    let (scroll, pops) = SUGG_MOTION.with(|cell| {
        let mut cell = cell.borrow_mut();
        let now = std::time::Instant::now();
        let fresh = || {
            let mut pop = vec![0.0; n];
            // (Without motion it is there at once; else the selected card lifts as the row comes.)
            if let Some(v) = sel.and_then(|s| pop.get_mut(s)).filter(|_| crate::motion::level() == crate::motion::Level::Still) {
                *v = 1.0;
            }
            SuggMotion { key: key.clone(), scroll: target, pop, at: now }
        };
        let last = cell.len() - 1;
        let st = cell[slot.min(last)].get_or_insert_with(fresh);
        // Another row, or the row comes back after a while: it starts where it rests.
        if st.key != key || now.duration_since(st.at).as_secs_f32() > 0.5 {
            *st = fresh();
        }
        let dt = now.duration_since(st.at).as_secs_f32().min(0.1);
        st.at = now;
        let mut moving = ease_to(&mut st.scroll, target, dt);
        // Only the cards near the view are eased (a long playlist has thousands).
        let lo = (st.scroll.floor().max(0.0) as usize).saturating_sub(2);
        for (k, v) in st.pop.iter_mut().enumerate().skip(lo).take(10) {
            moving |= ease_to(v, if Some(k) == sel { 1.0 } else { 0.0 }, dt);
        }
        if moving {
            ui::animating();
        }
        let lo = st.scroll.floor().max(0.0) as usize;
        (st.scroll, st.pop.iter().skip(lo).take(7).copied().collect::<Vec<f32>>())
    });
    let first = scroll.floor().max(0.0) as usize;
    for k in first..n.min(first + 7) {
        let x = 96.0 + (k as f32 - scroll) * PITCH;
        if x > 1920.0 {
            break;
        }
        // A card leaving on the left fades as it goes (the one before the selection stays).
        let alpha = if x < 96.0 { (1.0 - (96.0 - x) / PITCH).clamp(0.0, 1.0) } else { 1.0 };
        if alpha <= 0.0 {
            continue;
        }
        let Some(t) = tile(k) else { continue };
        let pop = pops.get(k - first).copied().unwrap_or(0.0);
        let grow = 12.0 * pop;
        let r = Rect::new(x - grow, y - grow, W + 2.0 * grow, H + 2.0 * grow);
        let panel = Rect::new(x, y + H + 12.0 * pop + 10.0, W, 90.0);
        // The whole card, its caption too, is what a click hits.
        out.push((k, Rect::new(r.x, r.y, r.w, panel.y + panel.h - r.y)));
        if pop > 0.01 {
            let g = 5.0;
            ui::fill(p, Rect::new(r.x - g, r.y - g, r.w + 2.0 * g, r.h + 2.0 * g), 20.0 + g, with_alpha(ui::WHITE, alpha * pop));
            ui::fill(p, r, 20.0, [0.1, 0.1, 0.11, alpha]);
        }
        let ink = with_alpha(ui::WHITE, alpha * (0.88 + 0.12 * pop));
        let dim = with_alpha(ui::DIM, alpha);
        let tw = panel.w - 8.0;
        let it = match t {
            Tile::Shuffle(on) => {
                // The playlist's Shuffle: its icon on the card (in the accent colour while on),
                // its name and state under it.
                ui::fill(p, r, 20.0, with_alpha(mix([1.0, 1.0, 1.0, 0.08], [1.0, 1.0, 1.0, 0.2], pop), alpha));
                let sz = 96.0;
                let ink_icon = if on { ui::accent() } else { ui::WHITE };
                ui::icon::draw(p, ui::icon::Kind::Shuffle, Rect::new(r.x + (r.w - sz) / 2.0, r.y + (r.h - sz) / 2.0, sz, sz), with_alpha(ink_icon, alpha), false);
                ui::text(p, "Shuffle", panel.x + 4.0, panel.y + 4.0, 24, ink, ui::ALIGN_LEFT, true);
                ui::text(p, if on { "On" } else { "Off" }, panel.x + 4.0, panel.y + 42.0, 20, dim, ui::ALIGN_LEFT, false);
                continue;
            }
            Tile::Video(it) => it,
        };
        let url = it.thumbnail.clone().unwrap_or_default();
        let (tex, tw_px, th_px) = plx_ui::tex::resolve_wh_on(0, &url, 0, 0, false);
        if tex != 0 {
            p.tex_uv(tex, crop_16_9(tw_px, th_px), r, crate::looks::rad(20.0), with_alpha(ui::dimmed(ui::WHITE), alpha));
        } else {
            ui::fill(p, r, 20.0, [1.0, 1.0, 1.0, 0.08 * alpha]);
        }
        if let Some(b) = &it.badge {
            let bw = 14.0 * b.chars().count() as f32 + 20.0;
            let br = Rect::new(r.x + r.w - bw - 10.0, r.y + r.h - 44.0, bw, 34.0);
            ui::fill(p, br, 6.0, [0.0, 0.0, 0.0, 0.78 * alpha]);
            ui::text(p, b, br.x + bw / 2.0, br.y + 4.0, 22, with_alpha(ui::WHITE, alpha), ui::ALIGN_CENTER, true);
        }
        // The playing video: a play mark in its corner and a bar along its foot in the accent
        // colour.
        if playing == Some(k) {
            ui::fill(p, Rect::new(r.x, r.y + r.h - 8.0, r.w, 8.0), 4.0, with_alpha(ui::accent(), alpha));
            let c = Rect::new(r.x + 12.0, r.y + 12.0, 52.0, 52.0);
            ui::fill(p, c, 26.0, [0.0, 0.0, 0.0, 0.7 * alpha]);
            ui::icon::draw(p, ui::icon::Kind::Play, Rect::new(c.x + 15.0, c.y + 13.0, 26.0, 26.0), with_alpha(ui::WHITE, alpha), true);
        }
        // A card with nothing to say (a window's tile without its title) gets no caption, rather
        // than an empty band; with only its detail, that takes the title's place.
        let mut detail = it.lines.iter().filter(|l| !l.is_empty()).cloned().collect::<Vec<_>>().join(" \u{2022} ");
        let title = if it.title.is_empty() { std::mem::take(&mut detail) } else { it.title.clone() };
        if title.is_empty() {
            continue;
        }
        if Some(k) == sel {
            ui::glide(p, m, &title, panel.x + 4.0, panel.y + 4.0, tw, 24, ink, true, ui::GLIDE_CARD_TITLE);
            ui::glide(p, m, &detail, panel.x + 4.0, panel.y + 42.0, tw, 20, dim, false, ui::GLIDE_CARD_DETAIL);
        } else {
            ui::text_cut(p, m, &title, panel.x + 4.0, panel.y + 4.0, tw, 24, ink, ui::ALIGN_LEFT, true);
            ui::text_cut(p, m, &detail, panel.x + 4.0, panel.y + 42.0, tw, 20, dim, ui::ALIGN_LEFT, false);
        }
    }
    out
}

/// The playing video has chapters.
fn has_chapters(cx: &Cx<'_, YtHost>) -> bool {
    cx.views.player.extras.watch.as_ref().is_some_and(|w| !w.chapters.is_empty())
}

/// YouTube's reason for refusing a video (always English: requests are sent with hl=en) as one of
/// this app's translated sentences, when it is a common one.
fn refusal_text(reason: &str, signed_in: bool) -> Option<&'static str> {
    let r = reason.to_ascii_lowercase();
    let has = |k: &str| r.contains(k);
    Some(if r == crate::approved::REFUSED {
        "This channel is not on the list of approved channels."
    } else if has("available to this channel's members") || has("members-only") {
        "Only this channel's members can watch it."
    } else if has("not a bot") && signed_in {
        // Signed in already: a bot check of the whole connection, which passes after a while.
        "YouTube is checking this network for bots. Try again in a few minutes."
    } else if has("not a bot") {
        "YouTube asks to confirm you're not a bot: try again later, or sign in."
    } else if has("confirm your age") || has("age-restricted") || has("inappropriate for some users") {
        "YouTube asks to confirm your age: sign in with an adult account."
    } else if has("in your country") {
        "This video is not available in your country."
    } else if has("private") {
        "This video is private."
    } else if has("removed") || has("terminated") || has("no longer available") {
        "This video has been removed."
    } else if has("live event will begin") || has("premieres in") || has("premiere will begin") {
        "This live stream or premiere has not started yet."
    } else if r.trim_end_matches('.') == "video unavailable" || r.trim_end_matches('.') == "this video is unavailable" {
        "This video is not available."
    } else {
        return None;
    })
}

/// The first video in "Play next" other than the one playing.
fn queued_next(store: &crate::store::Store, current: &str) -> Option<String> {
    store.play_next.iter().map(|v| &v.video_id).find(|v| v.as_str() != current).cloned()
}

/// The playing video as a record for a playlist on this TV.
pub fn playing_video(st: &crate::host::PlayerView) -> yt_core::local_playlists::Video {
    yt_core::local_playlists::Video {
        video_id: st.video_id.clone(),
        title: st.title.clone(),
        channel: st.author.clone(),
        duration_secs: if st.live { 0 } else { st.duration_ms / 1000 },
        thumbnail: None,
    }
}

/// What YouTube's watch page has after `current`: the next one of its playlist, else its pick.
fn next_video(player: &crate::host::PlayerView, current: &str) -> Option<(String, Option<String>)> {
    let w = player.extras.watch.as_ref()?;
    let items: Option<(String, Vec<String>)> = w.playlist.as_ref().map(|pl| (pl.id.clone(), pl.items.iter().map(|i| i.id.clone()).collect()));
    crate::next_up::yt_next(items.as_ref().map(|(id, v)| (id.as_str(), v.as_slice())), autoplay_pick(w), current, false)
}

/// The watch page's autoplay pick as (video, playlist).
fn autoplay_pick(w: &yt_core::watch::WatchInfo) -> Option<(String, Option<String>)> {
    if crate::ai_channels::pick_reported(w) {
        let mut w = w.clone();
        crate::ai_channels::replace_pick(&mut w);
        return autoplay_pick(&w);
    }
    let n = w.autoplay_next.as_ref()?;
    Some(match &n.endpoint {
        Some(yt_core::model::Endpoint::Watch { video_id, playlist_id, .. }) if !video_id.is_empty() => (video_id.clone(), playlist_id.clone()),
        _ => (n.id.clone(), None),
    })
}

/// Caption lines centred on `at.0`, `bottom` px above the screen's bottom edge, outlined; a line
/// wider than `at.1` goes on in the next. Returns their height.
fn draw_caption_at(p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, text: &str, size: i32, bottom: f32, ink: [f32; 4], at: (f32, f32)) -> f32 {
    let m = CapMeasure(m);
    let lines: Vec<String> = text.lines().filter(|l| !l.trim().is_empty()).flat_map(|l| ui::wrap_lines(&m, l, at.1, size, true, 4)).collect();
    draw_caption_styled(p, &m, &lines, size, bottom, ink, at.0, SUB_STYLE.with(|s| s.get()));
    lines.len() as f32 * size as f32 * CAP_LINE
}

/// The subtitles and, smaller over them, the second ones. These keep their distance from the
/// bottom while the first language says nothing, so they do not jump.
#[allow(clippy::too_many_arguments)]
fn draw_captions(p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, first: Option<&str>, second: Option<&str>, size: f32, bottom: f32, ink: [f32; 4], at: (f32, f32)) {
    let h = first.map_or(0.0, |t| draw_caption_at(p, m, t, size as i32, bottom, ink, at));
    if let Some(t) = second {
        let faint = [ink[0] * 0.86, ink[1] * 0.86, ink[2] * 0.86, ink[3]];
        draw_caption_at(p, m, t, (size * 0.74) as i32, bottom + h.max(size * CAP_LINE) + size * 0.16, faint, at);
    }
}

/// The distance between caption lines, in the text's size.
const CAP_LINE: f32 = 1.3;

thread_local! {
    /// The subtitle style for this frame's captions (0 outline, 1 shadow, 2 box).
    static SUB_STYLE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    /// The subtitle face (0 app font, 1..=4 the subtitle fonts).
    static SUB_FACE: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

fn draw_caption_styled(p: plx_ui::Painter, m: &CapMeasure<'_>, lines: &[String], size: i32, bottom: f32, ink: [f32; 4], cx: f32, style: u8) {
    let lh = size as f32 * CAP_LINE;
    let top = 1080.0 - bottom - lh * lines.len() as f32;
    let o = (size as f32 / 16.0).max(2.0);
    let outline = [0.0, 0.0, 0.0, 0.92];
    for (i, line) in lines.iter().enumerate() {
        let y = top + i as f32 * lh;
        match style {
            1 => {
                cap_text(p, line, cx + o * 1.2, y + o * 1.2, size, [0.0, 0.0, 0.0, 0.85]);
            }
            2 => {
                ui::fill(p, caption_box(ui::text_width(m, line, size, true), size, cx, y), 6.0, [0.0, 0.0, 0.0, 0.72]);
            }
            _ => {
                for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o), (-o, -o), (o, -o), (-o, o), (o, o)] {
                    cap_text(p, line, cx + dx, y + dy, size, outline);
                }
            }
        }
        cap_text(p, line, cx, y, size, ink);
    }
}

/// The box behind a caption line `text_w` wide whose top is `y`: the same room on both sides, the
/// letters in its middle (0.6 em under the text's top), as high as the lines are apart so that two
/// lines' boxes meet.
fn caption_box(text_w: f32, size: i32, cx: f32, y: f32) -> Rect {
    let (size, pad) = (size as f32, 16.0);
    let h = size * CAP_LINE;
    Rect::new(cx - text_w / 2.0 - pad, y + size * 0.6 - h / 2.0, text_w + 2.0 * pad, h)
}

/// Widths in the chosen subtitle font, as [`cap_text`] draws it (whatever `bold` says).
struct CapMeasure<'a>(&'a dyn plx_machine::machine::Measure);

impl plx_machine::machine::Measure for CapMeasure<'_> {
    fn width(&self, s: &std::ffi::CStr, sz: i32, _bold: bool) -> f32 {
        match SUB_FACE.with(|c| c.get()) {
            0 => self.0.width(s, sz, true),
            -1 => self.0.width(s, sz, false),
            face => plx_gfx::text::text_width(s.as_ptr(), sz, ui::face_bits(face)),
        }
    }
    fn cap_h(&self, sz: i32) -> f32 {
        self.0.cap_h(sz)
    }
    fn line_h(&self, sz: i32) -> f32 {
        self.0.line_h(sz)
    }
}

/// One caption run in the chosen subtitle font.
fn cap_text(p: plx_ui::Painter, s: &str, x: f32, y: f32, size: i32, ink: [f32; 4]) {
    match SUB_FACE.with(|c| c.get()) {
        0 => {
            ui::text_raw(p, s, x, y, size, ink, ui::ALIGN_CENTER, true);
        }
        -1 => {
            ui::text_raw(p, s, x, y, size, ink, ui::ALIGN_CENTER, false);
        }
        face => {
            ui::text_face(p, s, x, y, size, ink, ui::ALIGN_CENTER, face);
        }
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::refusal_text;

    #[test]
    fn common_refusals_are_translated_sentences() {
        assert_eq!(refusal_text("This video is available to this channel's members on level: X. Join this channel.", false), Some("Only this channel's members can watch it."));
        assert_eq!(refusal_text("Sign in to confirm your age", false), Some("YouTube asks to confirm your age: sign in with an adult account."));
        assert_eq!(refusal_text("Video unavailable", false), Some("This video is not available."));
        assert_eq!(refusal_text("This video is private", false), Some("This video is private."));
        assert_eq!(refusal_text("no client could play abc: Profile(tv): ERROR boom", false), None);
        assert_eq!(refusal_text("Sign in to confirm you're not a bot", true), Some("YouTube is checking this network for bots. Try again in a few minutes."));
        assert_eq!(refusal_text("Sign in to confirm you're not a bot", false), Some("YouTube asks to confirm you're not a bot: try again later, or sign in."));
    }
}

#[cfg(test)]
mod seek_tests {
    use super::{chapter_plate, PlayerScreen, Rect};

    #[test]
    fn the_seek_chapter_stays_within_the_bar_and_over_the_frame() {
        let bar = Rect::new(96.0, 898.0, 1728.0, 12.0);
        for text_w in [40.0, 500.0, 3000.0] {
            for frac in [0.0, 0.3, 1.0] {
                let r = chapter_plate(text_w, bar, frac, 638.0);
                assert!(r.x >= bar.x && r.x + r.w <= bar.x + bar.w + 0.01, "{text_w} {frac}: {} {}", r.x, r.w);
                assert!(r.y + r.h < 638.0);
            }
        }
        let r = chapter_plate(200.0, bar, 0.5, 638.0);
        assert_eq!(r.x + r.w / 2.0, 960.0, "centred on the playhead");
    }
    #[test]
    fn a_held_seek_speeds_up_every_second_as_smarttube() {
        let mut p = PlayerScreen::new(plx_machine::machine::EntryId(1), "v".into(), None);
        let base = 10_000;
        // A press: the setting's step.
        p.seek_repeat = false;
        assert_eq!(p.held_step(1, base, 0), base);
        // Repeats in the first second: the same step; after a second: 1.5 times, and again.
        p.seek_repeat = true;
        assert_eq!(p.held_step(1, base, 500), base);
        assert_eq!(p.held_step(1, base, 1000), 15_000);
        assert_eq!(p.held_step(1, base, 1500), 15_000);
        assert_eq!(p.held_step(1, base, 2000), 22_500);
        // A new press starts over; so does the other direction.
        p.seek_repeat = false;
        assert_eq!(p.held_step(1, base, 2100), base);
        p.seek_repeat = true;
        assert_eq!(p.held_step(-1, base, 3200), base);
    }
}
