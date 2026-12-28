//! Chapter selector over the player: a panel on the right listing the video's chapters with their
//! start times. Focus starts on the chapter being played; OK jumps there and closes, BACK or Left closes.
//! Up/Down, the wheel and the Magic Remote pointer move through the list. A long chapter name
//! wraps onto more lines (its row grows), so the whole name is readable.

use crate::host::{YtFx, YtHost};
use crate::ui::{self, VList};
use plx_machine::machine::{Canon, Cx, Edge, Effects, EntryId, FocusKey, Fx, GroupId, Handled, InputEvent, InputKind, Key, LogicalState, Machine, NavOp, ScreenEvent};
use plx_ui::frame::Budget;
use plx_ui::screen::{At, Dir, DrawFrame, Focusable, GroupSpec, Placed, RenderStrategy, Screen, Step};
use plx_ui::Rect;
use std::borrow::Cow;

const G: GroupId = GroupId(1);
const BASE: u32 = 0x7900_0000;
/// The panel on the right (the video keeps playing full size under the rest).
const PANEL: Rect = Rect::new(1260.0, 0.0, 660.0, 1080.0);
const TEXT: i32 = 26;
/// One line of a chapter name, the padding around a row's lines, the shortest row.
const LINE_H: f32 = 34.0;
const PAD: f32 = 15.0;
const MIN_H: f32 = 64.0;
/// A name longer than this many lines ends with "…".
const MAX_LINES: usize = 4;
/// Room for the start time on the right (with the gap before it).
const TIME_W: f32 = 120.0;

/// One chapter row: where it starts below the list's top (unscrolled), its height and its lines.
struct Lay {
    y: f32,
    h: f32,
    lines: Vec<String>,
}

struct State;
impl LogicalState for State {
    fn write(&self, c: &mut Canon) {
        c.u32(16);
    }
    fn probe(&self, out: &mut String) {
        out.push_str("chapters");
    }
}

pub struct ChaptersScreen {
    list: VList,
    /// How far the list was scrolled last time ([`ChaptersScreen::scroll`]).
    at: std::cell::Cell<f32>,
    /// Where it is drawn on the way there.
    shown: crate::motion::Follow<1>,
    lens: crate::motion::Lens,
    opened_ms: Option<u32>,
    /// It was closed at: the panel slides out ahead of the overlay's own fade.
    closing_at: Option<u32>,
}

impl ChaptersScreen {
    pub fn new(entry: EntryId) -> Self {
        ChaptersScreen { list: VList { entry, group: G, base: BASE, rect: Rect::new(PANEL.x + 20.0, 124.0, PANEL.w - 58.0, 896.0), row_h: MIN_H, text_size: TEXT, state: Default::default() }, at: Default::default(), shown: Default::default(), lens: Default::default(), opened_ms: None, closing_at: None }
    }
    fn chapters(cx: &Cx<'_, YtHost>) -> Vec<(String, u64)> {
        cx.views.player.extras.watch.as_ref().map(|w| w.chapters.iter().map(|c| (c.title.clone(), c.start_ms)).collect()).unwrap_or_default()
    }
    /// The rows: each as tall as its name's lines.
    fn layout(&self, m: &dyn plx_machine::machine::Measure, ch: &[(String, u64)]) -> Vec<Lay> {
        let w = self.list.rect.w - 28.0 - 24.0 - TIME_W;
        let mut y = 0.0;
        ch.iter()
            .map(|(t, _)| {
                let lines = ui::wrap_lines(m, t, w, TEXT, true, MAX_LINES);
                let h = (lines.len().max(1) as f32 * LINE_H + 2.0 * PAD).max(MIN_H);
                let l = Lay { y, h, lines };
                y += h;
                l
            })
            .collect()
    }
    /// How far the list is scrolled: it stays, and moves just enough for the focused row to show
    /// whole.
    fn scroll(&self, lay: &[Lay], focus: Option<usize>) -> f32 {
        let view = self.list.rect.h;
        let total = lay.last().map_or(0.0, |l| l.y + l.h);
        let mut s = self.at.get();
        if let Some(l) = focus.and_then(|f| lay.get(f)) {
            s = s.min(l.y).max(l.y + l.h - view);
        }
        let s = s.clamp(0.0, (total - view).max(0.0));
        self.at.set(s);
        s
    }
    fn row_rect(&self, l: &Lay, scroll: f32) -> Rect {
        Rect::new(self.list.rect.x, self.list.rect.y + l.y - scroll, self.list.rect.w, l.h - 6.0)
    }
    /// A row wholly inside the list's area.
    fn shows(&self, r: Rect) -> bool {
        r.y >= self.list.rect.y - 0.5 && r.y + r.h <= self.list.rect.y + self.list.rect.h + 0.5
    }
    /// The chapter being played.
    fn current(cx: &Cx<'_, YtHost>, ch: &[(String, u64)]) -> usize {
        let pos = cx.views.player.shown_ms();
        ch.iter().rposition(|c| c.1 <= pos).unwrap_or(0)
    }
}

impl Machine<YtHost> for ChaptersScreen {
    type Ev = ScreenEvent<YtHost>;
    fn step(&mut self, ev: &Self::Ev, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Handled {
        if let Some(a) = super::common::press_commit_as_activate(ev, cx, |_| true) {
            return self.step(&a, cx, fx);
        }
        match ev {
            // Counted as a menu: the wheel and the pointer's top / bottom edges step the rows.
            ScreenEvent::Mount => {
                ui::MENUS_OPEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Handled::Yes
            }
            ScreenEvent::Unmount => {
                ui::MENUS_OPEN.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                Handled::Yes
            }
            ScreenEvent::Activate(e) => {
                let ch = Self::chapters(cx);
                if let Some(i) = self.list.index(*e, ch.len()) {
                    fx.push(Fx::App(YtFx::JumpTo(ch[i].1)));
                    self.closing_at.get_or_insert(cx.views.now_ms);
                    // A presented overlay closes with Dismiss (Pop would act on the player's stack).
                    fx.push(Fx::Nav(NavOp::Dismiss(self.list.entry)));
                }
                Handled::Yes
            }
            // Left closes it as BACK does (#91), as in the option menus.
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Left, edge, .. }, .. }) => {
                if *edge == Edge::Down {
                    self.closing_at.get_or_insert(cx.views.now_ms);
                    fx.push(Fx::Nav(NavOp::Dismiss(self.list.entry)));
                }
                Handled::Yes
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Back, edge: Edge::Down, .. }, .. }) => {
                self.closing_at.get_or_insert(cx.views.now_ms);
                fx.invalidate(plx_machine::present::Provenance::Input);
                Handled::No
            }
            ScreenEvent::Input(_) => Handled::No,
            _ => Handled::Yes,
        }
    }
}

impl Focusable<YtHost> for ChaptersScreen {
    fn groups(&self, cx: &Cx<'_, YtHost>, out: &mut Vec<GroupSpec>) {
        out.push(self.list.spec(Self::chapters(cx).len().max(1)));
    }
    fn group_of(&self, _key: &u32, _cx: &Cx<'_, YtHost>) -> Option<GroupId> {
        Some(G)
    }
    fn neighbour(&self, key: FocusKey<u32>, dir: Dir, cx: &Cx<'_, YtHost>) -> Step<u32> {
        self.list.neighbour(key, dir, Self::chapters(cx).len())
    }
    fn place(&self, key: &u32, cx: &Cx<'_, YtHost>, _at: At) -> Option<Placed> {
        let ch = Self::chapters(cx);
        let i = self.list.index(*key, ch.len())?;
        let lay = self.layout(cx.measure, &ch);
        let r = self.row_rect(&lay[i], self.scroll(&lay, self.list.focused(cx, ch.len())));
        Some(Placed { rect: r, rest_rect: r, clip: self.list.rect, index: Some(i as u32) })
    }
    fn reconcile(&self, want: FocusKey<u32>, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        let ch = Self::chapters(cx);
        if self.list.index(want.elem, ch.len()).is_some() {
            return want;
        }
        // Start on the chapter being played.
        self.list.key(Self::current(cx, &ch))
    }
    fn seat(&self, _g: GroupId, _from: Placed, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        let ch = Self::chapters(cx);
        self.list.key(Self::current(cx, &ch))
    }
}

impl Screen<YtHost> for ChaptersScreen {
    fn name(&self) -> &'static str {
        "chapters"
    }
    fn state(&self) -> &dyn LogicalState {
        &State
    }
    fn crumb(&self, _cx: &Cx<'_, YtHost>) -> Option<Cow<'_, str>> {
        None
    }
    fn prepare(&mut self, _b: &mut Budget, _cx: &Cx<'_, YtHost>) {}
    fn draw(&mut self, f: &mut DrawFrame<'_, '_, YtHost>) {
        let p = f.painter;
        let cx = f.cx;
        let _dim = ui::HdrDim::begin(ui::hdr_playing(cx.views.player));
        // Slides in from the right, as the comments do.
        let since = *self.opened_ms.get_or_insert(cx.views.now_ms);
        let Some(outside) = crate::motion::drawer(since, self.closing_at, cx.views.now_ms) else { return };
        let p = p.translate(PANEL.w * outside, 0.0);
        crate::glass::side(p, PANEL);
        ui::text(p, "Chapters", PANEL.x + 44.0, 46.0, 34, ui::WHITE, ui::ALIGN_LEFT, true);
        let ch = Self::chapters(cx);
        if ch.is_empty() {
            ui::text(p, "No chapters", PANEL.x + PANEL.w / 2.0, 500.0, 28, ui::FAINT, ui::ALIGN_CENTER, false);
            return;
        }
        let cur = Self::current(cx, &ch);
        let lay = self.layout(f.measure, &ch);
        let focus = self.list.focused(cx, ch.len());
        let to = self.scroll(&lay, focus);
        let live = !p.is_recording();
        let scroll = if live { self.shown.step([to], 0.5, false)[0] } else { to };
        let place = focus.and_then(|i| lay.get(i)).map(|l| self.row_rect(l, to));
        let lens = if live { self.lens.step(place) } else { place };
        // While it scrolls, the rows at its ends are cut.
        let clip = (scroll != to).then(|| plx_ui::screen::ClipScope::open_in(p, Rect::new(PANEL.x, self.list.rect.y - 3.0, PANEL.w, self.list.rect.h + 3.0)));
        let playing = self.row_rect(&lay[cur], scroll);
        if focus != Some(cur) && (scroll != to || self.shows(playing)) {
            ui::fill(p, playing, 20.0, [1.0, 1.0, 1.0, 0.09]);
        }
        if let Some(l) = lens {
            crate::glass::lens(p, l, 20.0);
        }
        let mut hidden_below = false;
        for (i, l) in lay.iter().enumerate() {
            if self.shows(self.row_rect(l, to)) {
                ui::stop(f, self.list.key(i), self.row_rect(l, to), self.list.rect);
            } else {
                hidden_below |= l.y > to;
            }
            let r = self.row_rect(l, scroll);
            if !self.shows(r) && (scroll == to || r.y + r.h < self.list.rect.y || r.y > self.list.rect.y + self.list.rect.h) {
                continue;
            }
            let focused = focus == Some(i);
            let active = i == cur;
            let inked = crate::motion::under(lens, r);
            let col = if inked { crate::glass::LENS_INK } else if active { ui::accent() } else { ui::DIM };
            let top = r.y + (r.h - l.lines.len().max(1) as f32 * LINE_H) / 2.0 + (LINE_H - TEXT as f32 * 1.3) / 2.0;
            let tw = self.list.rect.w - 28.0 - 24.0 - TIME_W;
            for (k, line) in l.lines.iter().enumerate() {
                ui::text_cut(p, f.measure, line, r.x + 28.0, top + k as f32 * LINE_H, tw, TEXT, col, ui::ALIGN_LEFT, focused || active);
            }
            ui::text_raw(p, &ui::fmt_time(ch[i].1), r.x + r.w - 24.0, top, TEXT, if inked { ui::VALUE_ON_LENS } else { ui::DIM }, ui::ALIGN_RIGHT, false);
        }
        drop(clip);
        if to > 0.0 {
            ui::chevron(p, self.list.rect.x + self.list.rect.w / 2.0, self.list.rect.y - 14.0, true);
        }
        if hidden_below {
            ui::chevron(p, self.list.rect.x + self.list.rect.w / 2.0, self.list.rect.y + self.list.rect.h + 12.0, false);
        }
    }
    fn render(&self) -> RenderStrategy {
        RenderStrategy::Page
    }
}
