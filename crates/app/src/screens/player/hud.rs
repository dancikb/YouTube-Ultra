//! The player's controls, after YTKACE's: circles of glass over the picture. The title at the top
//! left with the video's channel, a cluster of buttons and the time at the top right, the
//! transport in the middle, and above a thin red seek bar the time at the left and a row of
//! buttons at the right. Which buttons the cluster and the row hold, and in which order, is the
//! viewer's choice (Settings, "Player buttons"): [`BUTTONS`] names them.
//!
//! With the remote the four lines follow each other from top to bottom: cluster, transport, row,
//! seek bar; below the bar the queue, the playing playlist and the suggestions come up.

use super::*;
use crate::glass::{self, Look};
use crate::settings::Settings;
use ui::icon::Kind;

/// The buttons the viewer can place, by the name the settings keep them under.
pub const BUTTONS: &[(&str, usize)] = &[
    ("sponsorblock", OSD_SB),
    ("captions", OSD_CC),
    ("quality", OSD_QUALITY),
    ("options", OSD_OPTIONS),
    ("like", OSD_LIKE),
    ("dislike", OSD_DISLIKE),
    ("comments", OSD_COMMENTS),
    ("save", OSD_SAVE),
    ("download", OSD_DOWNLOAD),
    ("chapters", OSD_CHAPTERS),
    ("loop", OSD_REPEAT),
    ("speed", OSD_SPEED),
    ("sleep", OSD_SLEEP),
    ("info", OSD_INFO),
    ("subscribe", OSD_SUBSCRIBE),
    ("queue", OSD_QUEUE),
    ("zoom", OSD_ZOOM),
    ("dim", OSD_DIM),
    ("search", OSD_SEARCH),
];

/// Where a line of buttons is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Zone {
    /// The channel at the left, the cluster at the right.
    Top,
    /// The transport.
    Centre,
    /// The row above the seek bar.
    Bar,
}

/// A button on the screen: the OSD id it acts as, its line and its place.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Cell {
    pub id: usize,
    pub zone: Zone,
    pub r: Rect,
}

const LEFT: f32 = 96.0;
const RIGHT: f32 = 1824.0;
const TOP_Y: f32 = 54.0;
const BTN: f32 = 66.0;
const GAP: f32 = 16.0;
const AVATAR: f32 = 84.0;
const MID_Y: f32 = 540.0;
const ROW_Y: f32 = 842.0;
const BAR_Y: f32 = 940.0;
/// The seek bar's touch line, for the pointer.
pub(super) const BAR: Rect = Rect::new(LEFT, BAR_Y - 3.0, RIGHT - LEFT, 6.0);
/// The top of what the controls cover at the bottom: subtitles stay above it.
pub(super) const CONTROLS_TOP: f32 = 792.0;
const COMPACT_TOP: f32 = 850.0;

/// A button in line `line` (0 the cluster, 1 the row) of `n` counted from the left, for what is at `x`.
pub(super) fn slot_at(cx: &Cx<'_, YtHost>, line: usize, n: usize, x: f32) -> usize {
    slot(if line == 0 { RIGHT - clock_room(cx) } else { RIGHT }, n, x)
}

fn slot(right: f32, n: usize, x: f32) -> usize {
    let x0 = right - n as f32 * (BTN + GAP) + GAP / 2.0;
    (((x - x0) / (BTN + GAP)).floor().max(0.0) as usize).min(n.saturating_sub(1))
}

/// The line the pointer means at `y`.
pub(super) fn line_at(y: f32) -> Option<usize> {
    if y < 260.0 {
        Some(0)
    } else if y > 740.0 {
        Some(1)
    } else {
        None
    }
}

/// The name the settings keep button `id` under; `None` for one that has a fixed place.
pub(super) fn key_of(id: usize) -> Option<&'static str> {
    BUTTONS.iter().find(|b| b.1 == id).map(|b| b.0)
}

pub(super) fn id_of(key: &str) -> Option<usize> {
    BUTTONS.iter().find(|b| b.0 == key).map(|b| b.1)
}

/// How much larger a lifted button is, and how far it stands off its line.
const LIFT_GROW: f32 = 0.2;
const LIFT_OFF: f32 = 14.0;
/// The line that says how to carry a button, between the transport and the row.
const HINT_Y: f32 = 704.0;

/// A lifted button as it was drawn in this frame.
#[derive(Clone)]
pub(crate) struct Lifted {
    /// Its place in its line.
    r: Rect,
    kind: Kind,
    filled: bool,
    /// The speed is its own icon.
    text: Option<(String, i32)>,
    /// 0 in its place, 1 lifted.
    k: f32,
}

impl Lifted {
    pub fn draw(&self, p: plx_ui::Painter) {
        let (r, k) = (self.r, self.k);
        // Off the line and into the picture.
        let off = if r.y < MID_Y { LIFT_OFF } else { -LIFT_OFF };
        let p = p.translate(0.0, off * k);
        let s = 1.0 + LIFT_GROW * k;
        let p = if s == 1.0 { p } else { p.zoomed(plx_gfx::gfx::Zoom::about(r, (0.5, 0.5), s)) };
        ui::fill(p, Rect::new(r.x - 8.0, r.y + 2.0, r.w + 16.0, r.h + 14.0), r.h / 2.0 + 8.0, [0.0, 0.0, 0.0, 0.3 * k.clamp(0.0, 1.0)]);
        glass::lens(p, r, r.h / 2.0);
        match &self.text {
            Some((t, size)) => {
                ui::text_raw(p, t, r.x + r.w / 2.0, cy_of(r) - *size as f32 * 0.66, *size, glass::LENS_INK, ui::ALIGN_CENTER, true);
            }
            None => glass::icon_cell(p, r, self.kind, Look { focused: true, filled: self.filled, ..Default::default() }),
        }
    }
}

/// The room the time in the corner takes, with the gap before it.
fn clock_room(cx: &Cx<'_, YtHost>) -> f32 {
    if cx.views.store.settings.show_clock {
        ui::text_width(cx.measure, &common::clock(&cx.views), 34, true) + 28.0
    } else {
        0.0
    }
}

/// The ids of a list the settings keep, in its order; names of another version are passed over.
pub fn ids(names: &[String]) -> Vec<usize> {
    names.iter().filter_map(|n| BUTTONS.iter().find(|(k, _)| k == n).map(|(_, i)| *i)).collect()
}

/// How far a live stream is behind live, once that is worth going back for (engine B plays some
/// seconds behind the newest picture even at live).
pub(super) fn behind_live(st: &crate::player::Status) -> Option<u64> {
    let behind = st.live_edge_ms.saturating_sub(st.position_ms);
    (st.live && behind >= 20_000).then_some(behind)
}

/// What a live stream shows where a video has its time.
fn live_label(st: &crate::player::Status) -> String {
    match behind_live(st) {
        Some(ms) => crate::i18n::tr("{} behind live").replace("{}", &ui::fmt_time(ms)),
        None => crate::i18n::tr("LIVE").to_string(),
    }
}

/// The room of [`live_label`]'s dot.
const LIVE_DOT: f32 = 26.0;

/// Whether button `i` shows for this video and this viewer, wherever it is placed.
fn shows(cx: &Cx<'_, YtHost>, i: usize) -> bool {
    !(kids_off(cx, i)
        || (i == OSD_CHAPTERS && !has_chapters(cx))
        || (cx.views.store.settings.child_mode && matches!(i, OSD_COMMENTS | OSD_SEARCH | OSD_DOWNLOAD))
        || (cx.views.player.live && i == OSD_DOWNLOAD))
}

/// [`shows`] by the settings' name.
pub(super) fn key_shows(cx: &Cx<'_, YtHost>, key: &str) -> bool {
    id_of(key).is_some_and(|i| shows(cx, i))
}

/// The buttons of the player, line by line, left to right.
pub(super) fn layout(cx: &Cx<'_, YtHost>) -> Vec<Cell> {
    let s = &cx.views.store.settings;
    layout_of(cx, &s.player_top, &s.player_bar)
}

/// [`layout`] with these buttons in the cluster and the row.
pub(super) fn layout_of(cx: &Cx<'_, YtHost>, top: &[String], bar: &[String]) -> Vec<Cell> {
    let st = cx.views.player;
    let top: Vec<usize> = ids(top).into_iter().filter(|i| shows(cx, *i)).collect();
    let bar: Vec<usize> = ids(bar).into_iter().filter(|i| shows(cx, *i)).collect();
    let failed = matches!(st.phase, Phase::Failed(_));
    let mut cells = place(&top, &bar, !st.channel_id.is_empty(), !failed, clock_room(cx));
    if st.live && !failed {
        // As wide whatever the digits, so it does not tremble as they count.
        let text: String = live_label(st).chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
        let w = ui::text_width(cx.measure, &text, 26, true) + LIVE_DOT + 48.0;
        let at = cells.iter().position(|c| c.zone == Zone::Bar).unwrap_or(cells.len());
        cells.insert(at, Cell { id: OSD_LIVE, zone: Zone::Bar, r: Rect::new(LEFT, ROW_Y + 5.0, w, 56.0) });
    }
    cells
}

/// [`layout`] on its own: the channel's picture when there is a channel, the transport unless the
/// video failed (its reason stands there), `clock` px kept free at the top right.
fn place(top: &[usize], bar: &[usize], channel: bool, transport: bool, clock: f32) -> Vec<Cell> {
    let mut out = Vec::new();
    if channel {
        out.push(Cell { id: OSD_CHANNEL, zone: Zone::Top, r: Rect::new(LEFT, TOP_Y - 9.0, AVATAR, AVATAR) });
    }
    let mut line = |ids: &[usize], zone: Zone, right: f32, y: f32, out: &mut Vec<Cell>| {
        let w = ids.len() as f32 * (BTN + GAP) - GAP;
        let x = right - w;
        out.extend(ids.iter().enumerate().map(|(k, &id)| Cell { id, zone, r: Rect::new(x + k as f32 * (BTN + GAP), y, BTN, BTN) }));
    };
    line(top, Zone::Top, RIGHT - clock, TOP_Y, &mut out);
    if transport {
        const PLAY: f32 = 136.0;
        const SIDE: f32 = 96.0;
        const APART: f32 = 40.0;
        let step = SIDE + APART;
        let first = 960.0 - PLAY / 2.0 - 2.0 * step;
        for (id, x, d) in [
            (OSD_PREV, first, SIDE),
            (OSD_BACK, first + step, SIDE),
            (OSD_PLAY, 960.0 - PLAY / 2.0, PLAY),
            (OSD_FWD, 960.0 + PLAY / 2.0 + APART, SIDE),
            (OSD_NEXT, 960.0 + PLAY / 2.0 + APART + step, SIDE),
        ] {
            out.push(Cell { id, zone: Zone::Centre, r: Rect::new(x, MID_Y - d / 2.0, d, d) });
        }
    }
    line(bar, Zone::Bar, RIGHT, ROW_Y, &mut out);
    out
}

/// The button to the left (`dir` -1) or right of `sel` in its line; at its end, `sel` itself.
pub(super) fn beside(cells: &[Cell], sel: usize, dir: i32) -> usize {
    let Some(at) = cells.iter().position(|c| c.id == sel) else { return sel };
    let to = at as i32 + dir;
    match usize::try_from(to).ok().and_then(|t| cells.get(t)) {
        Some(c) if c.zone == cells[at].zone => c.id,
        _ => sel,
    }
}

/// Where Up (`dir` -1) or Down leads from `sel`: the nearest button of the next line that has
/// one, `None` past the last (up: the controls hide; down: the seek bar). Into the transport it
/// is always play.
pub(super) fn across(cells: &[Cell], sel: usize, dir: i32) -> Option<usize> {
    const LINES: [Zone; 3] = [Zone::Top, Zone::Centre, Zone::Bar];
    let from = cells.iter().find(|c| c.id == sel)?;
    let mut line = LINES.iter().position(|z| *z == from.zone)? as i32 + dir;
    while let Some(zone) = usize::try_from(line).ok().and_then(|l| LINES.get(l)) {
        if *zone == Zone::Centre && cells.iter().any(|c| c.id == OSD_PLAY) {
            return Some(OSD_PLAY);
        }
        let mid = |c: &Cell| c.r.x + c.r.w / 2.0;
        let near = cells.iter().filter(|c| c.zone == *zone).min_by(|a, b| (mid(a) - mid(from)).abs().total_cmp(&(mid(b) - mid(from)).abs()));
        if let Some(c) = near {
            return Some(c.id);
        }
        line += dir;
    }
    None
}

/// The movable button closest to the place `at`, in its line before any other.
fn nearest(cells: &[Cell], at: [f32; 2]) -> Option<usize> {
    let far = |c: &Cell| (c.r.x - at[0]).abs() + 10.0 * (c.r.y - at[1]).abs();
    cells.iter().filter(|c| key_of(c.id).is_some()).min_by(|a, b| far(a).total_cmp(&far(b))).map(|c| c.id)
}

fn cy_of(r: Rect) -> f32 {
    r.y + r.h / 2.0
}

/// A button's icon as things stand, and whether it is on, greyed out, filled.
fn face(i: usize, me: &PlayerScreen, cx: &Cx<'_, YtHost>) -> (Kind, Look) {
    let st = cx.views.player;
    let s = &cx.views.store.settings;
    let rated = rating(cx);
    let liked = matches!(rated, Some(yt_core::watch::LikeStatus::Like));
    let disliked = matches!(rated, Some(yt_core::watch::LikeStatus::Dislike));
    let kind = icon_of(i, st, s);
    let on = match i {
        OSD_CC => s.subtitles,
        OSD_LIKE => liked,
        OSD_DISLIKE => disliked,
        OSD_SUBSCRIBE => subscribed_now(cx),
        OSD_SAVE => in_playlist(cx),
        OSD_SB => s.sponsorblock,
        OSD_QUALITY => st.quality_pick != 0,
        OSD_ZOOM => st.zoom != Default::default(),
        OSD_REPEAT => s.playback_mode != PlaybackMode::PlayNext,
        OSD_DIM => me.dimmed || s.screen_off_armed,
        OSD_SLEEP => cx.views.store.sleep.is_some(),
        OSD_DOWNLOAD => cx.views.store.downloads.saved(&st.video_id).is_some(),
        _ => false,
    };
    let off = (i == OSD_COMMENTS && no_comments(cx)) || (i == OSD_INFO && no_info(cx));
    let filled = matches!(i, OSD_PLAY | OSD_PREV | OSD_NEXT) || (on && matches!(i, OSD_LIKE | OSD_DISLIKE | OSD_SAVE | OSD_SLEEP | OSD_DOWNLOAD));
    (kind, Look { focused: false, on, off, filled })
}

/// The icon of button `i` (also on the settings' "Player buttons" page).
pub fn icon_of(i: usize, st: &crate::player::Status, s: &Settings) -> Kind {
    match i {
        OSD_PLAY if matches!(st.phase, Phase::Paused | Phase::Ended) => Kind::Play,
        OSD_PLAY => Kind::Pause,
        OSD_PREV => Kind::Prev,
        OSD_NEXT => Kind::Next,
        OSD_BACK => Kind::Back10,
        OSD_FWD => Kind::Fwd10,
        OSD_REPEAT => match s.playback_mode {
            PlaybackMode::RepeatOne => Kind::Repeat1,
            PlaybackMode::ListOnce => Kind::ListEnd,
            PlaybackMode::ListRepeat => Kind::Repeat,
            PlaybackMode::Shuffle => Kind::Shuffle,
            PlaybackMode::Reverse => Kind::ListReverse,
            PlaybackMode::PauseEach => Kind::PauseEnd,
            PlaybackMode::CloseEach => Kind::Leave,
            PlaybackMode::PlayNext => Kind::Autoplay,
        },
        OSD_SPEED => Kind::Gauge,
        OSD_DIM => Kind::ScreenOff,
        OSD_CHAPTERS => Kind::List,
        OSD_COMMENTS => Kind::Chat,
        OSD_SEARCH => Kind::Search,
        OSD_CHANNEL => Kind::User,
        OSD_LIKE => Kind::ThumbUp,
        OSD_DISLIKE => Kind::ThumbDown,
        OSD_CC => Kind::Cc,
        OSD_SAVE => Kind::ListPlus,
        OSD_SUBSCRIBE => Kind::Bell,
        OSD_INFO => Kind::Info,
        OSD_SB => Kind::Shield,
        OSD_QUALITY => Kind::Hd,
        OSD_ZOOM => Kind::Expand,
        OSD_SLEEP => Kind::Moon,
        OSD_DOWNLOAD => Kind::Download,
        OSD_QUEUE => Kind::Library,
        _ => Kind::Gear,
    }
}

/// What stands on the speed button, `w` wide, and its size.
fn speed_face(m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, w: f32) -> (String, i32) {
    let rate = cx.views.player.rate;
    let t = format!("{}x", (if rate > 0.0 { rate } else { 1.0 } * 100.0).round() / 100.0);
    let size = if ui::text_width(m, &t, 24, true) > w - 14.0 { 19 } else { 24 };
    (t, size)
}

impl PlayerScreen {
    /// Seeking from the bar shows only the bar, the times and the storyboard frame, until another
    /// key than the seek keys is pressed.
    fn seeking_only(&self) -> bool {
        self.compact && self.osd_sel.is_none()
    }

    /// The top of what the controls cover now: subtitles stay above it.
    pub(super) fn covered_from(&self) -> f32 {
        if self.carry.is_some() {
            HINT_Y
        } else if self.seeking_only() {
            COMPACT_TOP
        } else {
            CONTROLS_TOP
        }
    }

    pub(super) fn draw_hud(&mut self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>) {
        self.cells.clear();
        self.row_rects.clear();
        // Down from the controls the page moves up: they leave over the top, and what peeked in at
        // the foot of the screen comes up and grows into the first row.
        let browsing = self.sugg_sel.is_some();
        let to = browsing as u8 as f32;
        let k = if p.is_recording() { to } else { self.rise.step([to], 0.002, false)[0] };
        if k > 0.0 {
            self.draw_rows_full(p, m, cx, k);
        }
        if k >= 1.0 {
            return;
        }
        let controls = if k > 0.0 { p.translate(0.0, -300.0 * k).alpha(1.0 - crate::motion::smooth(k * 1.7)) } else { p };
        self.draw_controls(controls, m, cx, k > 0.0);
        if browsing || !self.hud {
            // On their way out: nothing to press.
            self.cells.clear();
        }
        if !browsing {
            self.row_rects.clear();
        }
    }

    /// The title, the buttons, the time and the bar. `leaving`: the rows are on their way over them.
    fn draw_controls(&mut self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, leaving: bool) {
        let compact = self.seeking_only();
        // The buttons fade away while seeking from the bar, and come back.
        let to = !compact as u8 as f32;
        let full = if p.is_recording() { to } else { self.full.step([to], 0.01, false)[0] };
        let whole = p;
        let p = if full < 1.0 { p.alpha(full.clamp(0.0, 1.0)) } else { p };
        if full > 0.0 {
            p.rect(Rect::new(0.0, 0.0, 1920.0, 300.0), 0.0, ui::dimmed([0.0, 0.0, 0.0, 0.78]), [0.0, 0.0, 0.0, 0.0], 0.0);
        }
        whole.rect(Rect::new(0.0, 640.0, 1920.0, 240.0), 0.0, [0.0, 0.0, 0.0, 0.0], ui::dimmed([0.0, 0.0, 0.0, 0.66]), 0.0);
        whole.rect(Rect::new(0.0, 880.0, 1920.0, 200.0), 0.0, ui::dimmed([0.0, 0.0, 0.0, 0.66]), ui::dimmed([0.0, 0.0, 0.0, 0.88]), 0.0);
        let mut free = RIGHT;
        if full > 0.0 {
            // The buttons where they belong; drawn on the way there while one is moved.
            let cells = self.layout(cx);
            self.keep_selected(&cells);
            let drawn = self.slide(&cells);
            self.draw_title(p, m, cx, &cells);
            free = cells.iter().filter(|c| c.zone == Zone::Bar && c.id != OSD_LIVE).map(|c| c.r.x).fold(RIGHT, f32::min) - 32.0;
            let up = self.off_line();
            let lift = self.lift.step([up.is_some() as u8 as f32], 0.01, true)[0];
            if up.is_some() {
                self.lifted = up;
            } else if lift == 0.0 {
                self.lifted = None;
            }
            for c in drawn.iter().filter(|c| c.id != OSD_CHANNEL && self.lifted != Some(c.id)) {
                glass::over_video(p, c.r, c.r.h / 2.0);
            }
            // One lens, gliding from button to button inside a row (the channel and "live" stand
            // on their own at the far end of theirs).
            let hot = drawn.iter().find(|c| self.is_hot(**c) && self.lifted.is_none());
            let row = hot.map_or(0, |c| (c.r.y + c.r.h / 2.0) as u32 * 4 + (c.id == OSD_CHANNEL) as u32 + 2 * (c.id == OSD_LIVE) as u32);
            let to = hot.map(|c| if c.id == OSD_CHANNEL { glass::pill_lens(c.r) } else { c.r });
            let lens = if p.is_recording() { to } else { self.lens.step_in(row, to) };
            if let Some(l) = lens {
                glass::lens(p, l, l.h / 2.0);
            }
            for c in drawn.iter().filter(|c| self.lifted != Some(c.id)) {
                self.draw_button(p, m, cx, *c, lens);
            }
            for c in drawn.iter().filter(|_| self.lifted.is_none()) {
                self.draw_name(p, m, cx, *c);
            }
            // Off its line, so over all the others.
            let lifted = self.lifted.and_then(|id| drawn.iter().find(|c| c.id == id)).map(|c| {
                let (kind, look) = face(c.id, self, cx);
                Lifted { r: c.r, kind, filled: look.filled, text: (c.id == OSD_SPEED).then(|| speed_face(m, cx, c.r.w)), k: lift }
            });
            if let Some(l) = &lifted {
                l.draw(p);
            }
            carry::note_lifted(lifted);
            if let Some(c) = &self.carry {
                self.draw_hint(p.alpha(lift.clamp(0.0, 1.0)), m, cx, c);
            }
            if !compact {
                self.cells = cells;
            }
        } else {
            self.drawn.clear();
            carry::note_lifted(None);
        }
        self.draw_time(whole, m, cx, if compact { RIGHT } else { free }, compact);
        let seek_top = self.draw_bar(whole, m, cx);
        if full > 0.0 && !leaving {
            self.draw_peek(p, m, cx);
        }
        let p = whole;
        // Over the chapter's name and the frame while seeking.
        let toast_y = if compact { 760.0 } else if self.carry.is_some() { HINT_Y - 82.0 } else { 664.0 };
        common::toast_at(p, cx, seek_top.map_or(toast_y, |top| toast_y.min(top - 90.0)));
    }

    /// The buttons as they are placed now: with one carried, where it has them.
    pub(super) fn layout(&self, cx: &Cx<'_, YtHost>) -> Vec<Cell> {
        match &self.carry {
            Some(c) => layout_of(cx, &c.lines()[0], &c.lines()[1]),
            None => layout(cx),
        }
    }

    /// The button off its line: its menu is up, or it is carried.
    fn off_line(&self) -> Option<usize> {
        self.carry.as_ref().and_then(|c| id_of(c.key())).or(self.held)
    }

    /// The selected button is gone (hidden from its menu, or not for this video): the nearest one
    /// to where it was is selected.
    fn keep_selected(&mut self, cells: &[Cell]) {
        let Some(sel) = self.osd_sel.filter(|sel| cells.iter().all(|c| c.id != *sel)) else { return };
        if let Some(to) = self.drawn.get(&sel).and_then(|at| nearest(cells, *at)) {
            self.osd_sel = Some(to);
        }
    }

    /// `cells` as they are drawn in this frame: once their order changes, each button is on its way
    /// to its place.
    fn slide(&mut self, cells: &[Cell]) -> Vec<Cell> {
        let order: Vec<usize> = cells.iter().filter(|c| key_of(c.id).is_some()).map(|c| c.id).collect();
        let was = std::mem::replace(&mut self.order, order);
        if self.carry.is_some() || (was != self.order && !self.drawn.is_empty()) {
            self.sliding = true;
        }
        let mut out = cells.to_vec();
        if self.sliding {
            let mut there = true;
            for c in out.iter_mut().filter(|c| key_of(c.id).is_some()) {
                let to = [c.r.x, c.r.y];
                let from = self.drawn.get(&c.id).copied().unwrap_or(to);
                let [x, y] = self.slots.entry(c.id).or_insert_with(|| crate::motion::Follow::from(from)).step(to, 0.5, true);
                there &= [x, y] == to;
                c.r = Rect::new(x, y, c.r.w, c.r.h);
            }
            if there && self.carry.is_none() {
                self.sliding = false;
                self.slots.clear();
            }
        }
        self.drawn = out.iter().map(|c| (c.id, [c.r.x, c.r.y])).collect();
        out
    }

    /// How to carry the button.
    fn draw_hint(&self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, c: &carry::Carry) {
        let shown = |k: &str| key_shows(cx, k);
        let hint = crate::i18n::tr(if c.line() == 0 {
            "Left and Right move the button, Down takes it to the lower row. OK drops it, Back puts it back."
        } else if c.fits_in(0, &shown) {
            "Left and Right move the button, Up takes it to the top. OK drops it, Back puts it back."
        } else {
            "Left and Right move the button. The top has no room for more. OK drops it, Back puts it back."
        });
        let w = ui::text_width(m, hint, 25, true) + 64.0;
        let r = Rect::new(960.0 - w / 2.0, HINT_Y, w, 60.0);
        ui::fill(p, r, 30.0, [0.08, 0.08, 0.09, 0.9]);
        ui::text_raw(p, hint, r.x + 32.0, r.y + 14.0, 25, ui::WHITE, ui::ALIGN_LEFT, true);
    }

    /// The channel's picture, the title and the line under it: channel, views, age; under that
    /// the playlist being played and YouTube's AI disclosure ("Made with AI").
    fn draw_title(&self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, cells: &[Cell]) {
        let st = cx.views.player;
        let w = st.extras.watch.as_ref();
        let x = if cells.iter().any(|c| c.id == OSD_CHANNEL) { LEFT + AVATAR + 24.0 } else { LEFT };
        let end = cells.iter().filter(|c| c.zone == Zone::Top && c.id != OSD_CHANNEL).map(|c| c.r.x).fold(RIGHT - clock_room(cx), f32::min);
        let room = end - 56.0 - x;
        ui::glide(p, m, &st.title, x, TOP_Y - 12.0, room, 42, ui::WHITE, true, ui::GLIDE_PLAYER_TITLE);
        let sep = "  \u{00B7}  ";
        let line = |v: Option<&str>, a: Option<&str>, subs: Option<&str>| {
            let mut t = author_line(st, sep);
            for part in [subs, v, a].into_iter().flatten() {
                t.push_str(sep);
                t.push_str(part);
            }
            t
        };
        let (views, age, subs) = fit_byline(
            |v, a, subs| ui::text_width(m, &line(v, a, subs), 27, false),
            room,
            w.and_then(|w| w.short_view_count_text.clone()),
            w.and_then(common::video_age),
            w.and_then(|w| w.subscriber_count_text.clone()),
        );
        ui::text_cut(p, m, &line(views.as_deref(), age.as_deref(), subs.as_deref()), x, TOP_Y + 46.0, room, 27, ui::DIM, ui::ALIGN_LEFT, false);
        let y = TOP_Y + 96.0;
        let tag_w = w.and_then(|w| w.how_made.as_ref()).map_or(0.0, |h| ui::tag(p, m, &h.header, x, y + 2.0, 22));
        if let Some(q) = playing_list(cx, &self.video_id) {
            list_eyebrow(p, m, &list_line(q, &self.video_id), x + tag_w, y, room - tag_w, 25);
        }
        if cx.views.store.settings.show_clock {
            ui::text_raw(p, &common::clock(&cx.views), RIGHT, TOP_Y + 9.0, 34, ui::WHITE, ui::ALIGN_RIGHT, true);
        }
    }

    fn is_hot(&self, c: Cell) -> bool {
        self.osd_sel == Some(c.id) || self.pointer.is_some_and(|(x, y)| c.r.contains(x, y))
    }

    fn draw_button(&self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, c: Cell, lens: Option<Rect>) {
        let st = cx.views.player;
        let r = c.r;
        if self.is_hot(c) && !ui::menu_open() {
            // A menu it opens grows out of it.
            crate::motion::note_opener(Some(r));
        }
        let hot = crate::motion::under(lens, r);
        if c.id == OSD_CHANNEL {
            let url = st.extras.watch.as_ref().and_then(|w| w.channel_avatar.clone());
            let tex = url.map_or(0, |u| plx_ui::tex::resolve_wh_on(0, &u, 0, 0, false).0);
            if tex != 0 {
                p.tex_uv(tex, [0.0, 0.0, 1.0, 1.0], r, crate::looks::rad(r.w / 2.0), ui::dimmed(ui::WHITE));
            } else {
                ui::fill(p, r, r.h / 2.0, [0.24, 0.24, 0.26, 1.0]);
                let s = 38.0;
                ui::icon::draw(p, Kind::User, Rect::new(r.x + (r.w - s) / 2.0, r.y + (r.h - s) / 2.0, s, s), ui::WHITE, false);
            }
            return;
        }
        if c.id == OSD_LIVE {
            // Red at live, grey behind it.
            let live = behind_live(st).is_none();
            let ink = Look { focused: hot, ..Default::default() }.ink();
            ui::fill(p, Rect::new(r.x + 24.0, cy_of(r) - 7.0, 14.0, 14.0), 7.0, if live { ui::accent() } else { [0.55, 0.55, 0.57, 1.0] });
            ui::text_tabular(p, m, &live_label(st), r.x + 24.0 + LIVE_DOT, cy_of(r) - 17.0, 26, ink, ui::ALIGN_LEFT, true);
            return;
        }
        let (kind, look) = face(c.id, self, cx);
        let look = Look { focused: hot, ..look };
        let (cx_, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        // What is loading is waited for on the play button.
        let busy = matches!(st.phase, Phase::Idle | Phase::Resolving | Phase::Loading) || st.buffering_since.is_some();
        if c.id == OSD_PLAY && busy {
            if hot {
                ui::fill(p, Rect::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, r.h - 16.0), r.h / 2.0 - 8.0, [0.08, 0.08, 0.09, 1.0]);
            }
            ui::spinner(p, cx.views.now_ms, cx_, cy);
            return;
        }
        // The speed is its own icon, as in YTKACE.
        if c.id == OSD_SPEED {
            let look = Look { on: st.rate > 0.0 && (st.rate - 1.0).abs() > 0.01, ..look };
            let (t, size) = speed_face(m, cx, r.w);
            ui::text_raw(p, &t, cx_, cy - size as f32 * 0.66, size, look.ink(), ui::ALIGN_CENTER, true);
            return;
        }
        glass::icon_cell(p, r, kind, look);
        if matches!(c.id, OSD_BACK | OSD_FWD) {
            let secs = cx.views.store.settings.seek_step_secs.max(1).to_string();
            ui::text_raw(p, &secs, cx_, cy - 12.0, 17, look.ink(), ui::ALIGN_CENTER, true);
        }
    }

    /// The focused button's name beside it, as a tooltip: under the cluster and the transport,
    /// over the row.
    fn draw_name(&self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, c: Cell) {
        if self.osd_sel != Some(c.id) || matches!(c.id, OSD_PLAY) {
            return;
        }
        let name = match c.id {
            OSD_COMMENTS if super::super::live_chat::available(cx).is_some() => crate::i18n::tr("Live chat").to_string(),
            OSD_CHANNEL if !cx.views.player.author.is_empty() => crate::i18n::tr("Open {}").replace("{}", &cx.views.player.author),
            OSD_LIVE if behind_live(cx.views.player).is_none() => crate::i18n::tr("You are watching live").to_string(),
            OSD_REPEAT => crate::i18n::tr(cx.views.store.settings.playback_mode.label()).to_string(),
            i => osd_label(i, cx),
        };
        let w = ui::text_width(m, &name, 23, true) + 36.0;
        let x = (c.r.x + c.r.w / 2.0 - w / 2.0).clamp(LEFT, RIGHT - w);
        let y = if c.zone == Zone::Bar { c.r.y - 58.0 } else { c.r.y + c.r.h + 16.0 };
        let r = Rect::new(x, y, w, 42.0);
        ui::fill(p, r, 21.0, [0.08, 0.08, 0.09, 0.9]);
        ui::text_raw(p, &name, x + w / 2.0, y + 6.0, 23, ui::WHITE, ui::ALIGN_CENTER, true);
    }

    /// The time over the seek bar with the chapter after it, and under the bar the picture's
    /// quality and when the video ends.
    fn draw_time(&self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>, free: f32, compact: bool) {
        let st = cx.views.player;
        let s = &cx.views.store.settings;
        let y = ROW_Y + 18.0;
        if st.live {
            // With the buttons on screen it is one of them (`OSD_LIVE`).
            if compact {
                let mut x = LEFT;
                if behind_live(st).is_none() {
                    ui::fill(p, Rect::new(x, y + 12.0, 14.0, 14.0), 7.0, ui::accent());
                    x += LIVE_DOT;
                }
                ui::text_tabular(p, m, &live_label(st), x, y, 28, ui::WHITE, ui::ALIGN_LEFT, true);
            }
        } else {
            // Where a seek waiting for OK goes, else the playhead.
            let shown = self.seek_target.unwrap_or(st.shown_ms());
            let mut x = LEFT + ui::text_tabular(p, m, &ui::fmt_time(shown), LEFT, y, 28, ui::WHITE, ui::ALIGN_LEFT, true);
            // (The length may not be known yet while the video is looked up.)
            if st.duration_ms > 0 {
                x += 9.0 + ui::text_tabular(p, m, &format!("/ {}", ui::fmt_time(st.duration_ms)), x + 9.0, y, 28, ui::DIM, ui::ALIGN_LEFT, false);
            }
            let chapters = st.extras.watch.as_ref().map_or(&[][..], |w| &w.chapters[..]);
            if let Some(i) = yt_core::watch::chapter_at(chapters, shown) {
                let room = free - x - 24.0;
                if room > 120.0 {
                    ui::glide(p, m, &chapters[i].title, x + 24.0, y, room, 28, ui::WHITE, false, ui::GLIDE_PLAYER_CHAPTER);
                }
            }
        }
        let y = BAR_Y + 14.0;
        let mut info = Vec::new();
        let h = if st.height > 0 { st.height } else { st.quality_hint };
        if h > 0 {
            info.push(format!("{}p{}", h, if st.fps > 30 { st.fps.to_string() } else { String::new() }));
            if !st.hdr.is_empty() && !st.hdr.eq_ignore_ascii_case("none") {
                info.push(st.hdr.to_string());
            }
        }
        if st.phase == Phase::Ended {
            info.insert(0, crate::i18n::tr("Ended").to_string());
        }
        ui::text_raw(p, &info.join("  \u{00B7}  "), LEFT, y, 21, ui::DIM, ui::ALIGN_LEFT, false);
        if let Some(t) = ending_text(st, s) {
            ui::text_tabular(p, m, &t, RIGHT, y, 21, ui::DIM, ui::ALIGN_RIGHT, false);
        }
    }

    /// The seek bar: red, one piece per chapter, SponsorBlock's segments in their colours, the
    /// most replayed curve on it; thicker with a knob while it has the focus. Over it the
    /// storyboard's frame while seeking, with the chapter's name on top. Returns the top edge of
    /// that name.
    fn draw_bar(&mut self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>) -> Option<f32> {
        let st = cx.views.player;
        let s = &cx.views.store.settings;
        let ex = &st.extras;
        let focus = self.osd_sel.is_none() && self.osd_back.is_none();
        let h = if focus { 10.0 } else { 6.0 };
        let bar = Rect::new(BAR.x, BAR_Y - h / 2.0, BAR.w, h);
        let of = |ms: u64| if st.duration_ms > 0 { (ms as f32 / st.duration_ms as f32).clamp(0.0, 1.0) } else { 0.0 };
        // A live video plays at its edge: the bar is full there.
        let frac = if st.live && st.live_edge_ms > 0 { (st.position_ms as f32 / st.live_edge_ms as f32).clamp(0.0, 1.0) } else { of(self.seek_target.unwrap_or(st.shown_ms())) };
        let mut cuts = vec![0.0];
        cuts.extend(ex.watch.iter().flat_map(|w| w.chapters.iter().skip(1)).map(|c| of(c.start_ms)));
        cuts.push(1.0);
        let head = bar.x + bar.w * frac;
        let look = self.seek_line.step(seek_line::Scene {
            now: cx.views.now_ms,
            level: crate::motion::level(),
            heading: self.seek_target.is_none() && st.heading_there(),
            starting: st.phase == Phase::Resolving || st.start_seek_pending(),
            seen: crate::opening::controls_alpha() > 0.0,
        });
        seek_line::draw(p, bar, &cuts, head, look);
        if st.duration_ms > 0 {
            if let Some(w) = ex.watch.as_ref().filter(|_| s.most_replayed && !st.live && focus) {
                // Only while seeking: the time and the buttons stand where it rises.
                draw_most_replayed(p, bar, 20.0, &w.heatmap, st.duration_ms, s.sb_markers.then_some(&ex.segments[..]), s, focus);
            }
            if s.sb_markers {
                for seg in ex.segments.iter().filter(|s| s.is_ranged()) {
                    let c = s.sb_colour(&seg.category);
                    let (x0, x1) = (bar.x + bar.w * of(seg.start_ms), bar.x + bar.w * of(seg.end_ms));
                    ui::fill(p, Rect::new(x0, bar.y, (x1 - x0).max(4.0), h), 2.0, [c[0], c[1], c[2], 0.95]);
                }
            }
        }
        let k = if focus { 14.0 } else { 7.0 };
        let glow = seek_line::knob_glow(look);
        if glow > 0.0 {
            // The light has run into it.
            let g = k + 9.0 * glow;
            let c = ui::accent();
            ui::fill(p, Rect::new(head - g, BAR_Y - g, 2.0 * g, 2.0 * g), g, [c[0], c[1], c[2], 0.45 * glow]);
        }
        ui::fill(p, Rect::new(head - k, BAR_Y - k, 2.0 * k, 2.0 * k), k, if focus { ui::WHITE } else { ui::accent() });
        if focus {
            ui::fill(p, Rect::new(head - 8.0, BAR_Y - 8.0, 16.0, 16.0), 8.0, ui::accent());
        }
        if st.duration_ms > 0 && cx.views.now_ms < self.preview_until {
            let at = self.seek_target.unwrap_or(st.shown_ms());
            let over = Rect::new(bar.x, ROW_Y + 20.0, bar.w, h);
            // Without a frame the name beside the time says it alone.
            return storyboard_preview(p, st, at, over, frac).and_then(|top| seek_chapter(p, m, st, at, over, frac, top));
        }
        None
    }

    /// What is below the seek bar peeks in at the foot of the screen: the queue, the playlist
    /// from the playing video on, else the suggestions.
    fn draw_peek(&self, p: plx_ui::Painter, _m: &dyn plx_machine::machine::Measure, cx: &Cx<'_, YtHost>) {
        const W: f32 = PEEK_W;
        const Y: f32 = PEEK_Y;
        let Some(&first) = rows(cx, &self.video_id).first() else { return };
        let skip = match first {
            RowKind::Playlist => playing_col(cx, &self.video_id).unwrap_or(0),
            RowKind::Suggestions | RowKind::Queue => 0,
        };
        let videos = (skip..row_len(first, cx, &self.video_id)).filter_map(|c| match tile(first, cx, &self.video_id, c) {
            Some(Tile::Video(it)) => Some(it),
            _ => None,
        });
        for (k, it) in videos.take(5).enumerate() {
            let r = Rect::new(LEFT + k as f32 * (W + 32.0), Y, W, W * 9.0 / 16.0);
            let (tex, tw, th) = plx_ui::tex::resolve_wh_on(0, it.thumbnail.as_deref().unwrap_or_default(), 0, 0, false);
            if tex != 0 {
                p.tex_uv(tex, crop_16_9(tw, th), r, crate::looks::rad(18.0), ui::dimmed([1.0, 1.0, 1.0, 0.8]));
            } else {
                ui::fill(p, r, 18.0, [1.0, 1.0, 1.0, 0.08]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Cell> {
        let s = Settings::default();
        place(&ids(&s.player_top), &ids(&s.player_bar), true, true, 120.0)
    }

    #[test]
    fn nothing_overlaps_and_everything_is_on_screen() {
        // Every button there is on one line still fits beside the time.
        let every: Vec<usize> = BUTTONS.iter().map(|b| b.1).collect();
        for cells in [all(), place(&[], &every, true, true, 0.0)] {
            for (k, a) in cells.iter().enumerate() {
                assert!(a.r.x >= LEFT && a.r.x + a.r.w <= RIGHT + 0.5, "{a:?}");
                for b in &cells[k + 1..] {
                    let apart = a.r.x + a.r.w <= b.r.x || b.r.x + b.r.w <= a.r.x || a.r.y + a.r.h <= b.r.y || b.r.y + b.r.h <= a.r.y;
                    assert!(apart, "{a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn the_remote_moves_line_by_line() {
        let c = all();
        assert_eq!(across(&c, OSD_OPTIONS, 1), Some(OSD_PLAY));
        assert_eq!(across(&c, OSD_CHANNEL, -1), None, "above the top line the controls hide");
        let down = across(&c, OSD_PLAY, 1).unwrap();
        assert_eq!(c.iter().find(|x| x.id == down).unwrap().zone, Zone::Bar);
        assert_eq!(across(&c, down, 1), None, "the seek bar");
        assert_eq!(across(&c, down, -1), Some(OSD_PLAY));
        assert_eq!(beside(&c, OSD_PLAY, 1), OSD_FWD);
        assert_eq!(beside(&c, OSD_NEXT, 1), OSD_NEXT, "a line's end does not run into the next line");
        assert_eq!(beside(&c, OSD_PREV, -1), OSD_PREV);
        // An empty line is passed over.
        let bare = place(&[], &[], false, true, 0.0);
        assert_eq!(across(&bare, OSD_PLAY, -1), None);
        assert_eq!(across(&bare, OSD_PLAY, 1), None);
        let failed = place(&[OSD_OPTIONS], &[OSD_LIKE], false, false, 0.0);
        assert_eq!(across(&failed, OSD_OPTIONS, 1), Some(OSD_LIKE));
    }

    #[test]
    fn what_points_at_a_button_finds_its_place_in_the_line() {
        let c = all();
        for (zone, right) in [(Zone::Top, RIGHT - 120.0), (Zone::Bar, RIGHT)] {
            let line: Vec<&Cell> = c.iter().filter(|c| c.zone == zone && c.id != OSD_CHANNEL).collect();
            for (k, b) in line.iter().enumerate() {
                assert_eq!(slot(right, line.len(), b.r.x + b.r.w / 2.0), k);
            }
            assert_eq!(slot(right, line.len(), 0.0), 0);
            assert_eq!(slot(right, line.len(), 1920.0), line.len() - 1);
        }
    }

    #[test]
    fn next_to_a_button_that_went_is_another_of_its_line() {
        let c = all();
        let at = |id: usize| c.iter().find(|c| c.id == id).map(|c| [c.r.x, c.r.y]).unwrap();
        let without = |id: usize| c.iter().copied().filter(|c| c.id != id).collect::<Vec<_>>();
        assert_eq!(nearest(&without(OSD_INFO), at(OSD_INFO)), Some(OSD_SLEEP));
        assert_eq!(nearest(&without(OSD_SB), at(OSD_SB)), Some(OSD_CC));
        assert_eq!(nearest(&place(&[], &[], true, true, 0.0), at(OSD_SB)), None);
    }

    #[test]
    fn behind_live_is_told_from_the_usual_delay() {
        let st = |live, position_ms| crate::player::Status { live, position_ms, live_edge_ms: 100_000, ..Default::default() };
        assert_eq!(behind_live(&st(true, 88_000)), None);
        assert_eq!(behind_live(&st(true, 40_000)), Some(60_000));
        assert_eq!(behind_live(&st(false, 40_000)), None);
        assert_eq!(live_label(&st(true, 88_000)), "LIVE");
        assert_eq!(live_label(&st(true, 40_000)), "1:00 behind live");
    }

    #[test]
    fn unknown_button_names_are_passed_over() {
        assert_eq!(ids(&["like".into(), "teleport".into(), "speed".into()]), [OSD_LIKE, OSD_SPEED]);
    }
}
