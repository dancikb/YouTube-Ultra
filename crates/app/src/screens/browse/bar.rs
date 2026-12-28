//! The bar of the root screen: where its pills and what stands on them are, on whichever edge of
//! the screen the viewer put it (`layout.rs`), and how it is drawn. Along the top and the bottom
//! it is the tabs in a middle pill and the round buttons in one at the right. Down a side it is a
//! slim strip of icons, which opens over the page and says its names while the focus is on it.

use super::*;
use crate::looks;

/// The bar's distance from its edge, its thickness, and the cells in it.
const INSET: f32 = 26.0;
const THICK: f32 = 78.0;
const PAD: f32 = 8.0;
pub(super) const CELL: f32 = THICK - 2.0 * PAD;
const GAP: f32 = 4.0;
const TAB_TEXT: i32 = 25;
const TAB_ICON: f32 = 29.0;
/// The most a tab's words take.
const WORDS: f32 = 300.0;
/// A tab is this much wider than its words.
const AROUND: f32 = TAB_ICON + 11.0 + 44.0;
/// Down a side: the pills stay below the badge, with this much between them.
const SIDE_TOP: f32 = 92.0;
const SIDE_GAP: f32 = 22.0;
/// A menu or a line that belongs to the bar begins this far from it.
const OFF: f32 = 32.0;

/// How much larger a lifted tab is, and how far it hangs from the bar.
const LIFT_GROW: f32 = 0.12;
const LIFT_DROP: f32 = 14.0;

/// This near to an end of a bar that scrolls, a tab dragged there scrolls it on: this far a frame.
const PULL_AT: f32 = 50.0;
const PULL: f32 = 12.0;

/// The pills, among the places things on the bar slide between.
const PILL: &str = "pill";
const PILL_RIGHT: &str = "pill of buttons";

/// Where the bar's items are drawn this frame.
pub(super) struct Bar {
    edge: Edge,
    /// One per item. A tab scrolled out of its pill keeps the place it would have.
    pub cells: Vec<Rect>,
    pub tabs: Rect,
    /// The part of the pill the tabs themselves scroll in: all of it but what stands before them.
    strip: Rect,
    /// The tabs are longer than their pill: it scrolls, its ends clipped.
    pub scrolls: bool,
    /// How far.
    pub scroll: f32,
    pub buttons: Rect,
}

impl Bar {
    pub fn upright(&self) -> bool {
        self.edge.upright()
    }

    /// A pointer here has the tabs scroll on under it: how far at a time.
    pub fn pull(&self, (x, y): (f32, f32)) -> f32 {
        let (at, from, to) = if self.upright() { (y, self.strip.y, self.strip.y + self.strip.h) } else { (x, self.strip.x, self.strip.x + self.strip.w) };
        match () {
            _ if !self.scrolls => 0.0,
            _ if at < from + PULL_AT => -PULL,
            _ if at > to - PULL_AT => PULL,
            _ => 0.0,
        }
    }

    /// All that the bar covers.
    pub fn extent(&self) -> Rect {
        let (a, b) = (self.tabs, self.buttons);
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect::new(x, y, (a.x + a.w).max(b.x + b.w) - x, (a.y + a.h).max(b.y + b.h) - y)
    }

    fn clip_of(&self, item: &NavItem) -> Rect {
        match item {
            i if i.is_tab() => self.strip,
            NavItem::Search | NavItem::Grip => self.tabs,
            _ => self.buttons,
        }
    }
}

/// A tab off the bar as it was drawn in this frame.
#[derive(Clone)]
pub(super) struct Lifted {
    /// Its place on the bar.
    r: Rect,
    kind: icon::Kind,
    /// Empty: the icon alone.
    label: String,
    /// 0 on the bar, 1 lifted.
    k: f32,
}

thread_local! {
    static LIFTED: std::cell::RefCell<Option<Lifted>> = const { std::cell::RefCell::new(None) };
    /// The cell of the tab whose menu is about to open.
    pub(super) static HELD_AT: std::cell::Cell<Option<Rect>> = const { std::cell::Cell::new(None) };
}

/// The step off the bar, towards the page.
fn inward(edge: Edge, by: f32) -> (f32, f32) {
    match edge {
        Edge::Top => (0.0, by),
        Edge::Bottom => (0.0, -by),
        Edge::Left => (by, 0.0),
        Edge::Right => (-by, 0.0),
    }
}

impl Lifted {
    fn draw(&self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure) {
        let _on = looks::on_bar();
        let (r, k) = (self.r, self.k);
        let (dx, dy) = inward(layout::edge(), LIFT_DROP * k);
        let p = p.translate(dx, dy);
        let s = 1.0 + LIFT_GROW * k;
        let p = if s == 1.0 { p } else { p.zoomed(plx_gfx::gfx::Zoom::about(r, (0.5, 0.5), s)) };
        ui::fill(p, Rect::new(r.x - 8.0, r.y + 4.0, r.w + 16.0, r.h + 14.0), r.h / 2.0 + 8.0, [0.0, 0.0, 0.0, 0.22 * k.clamp(0.0, 1.0)]);
        glass::lens(p, r, r.h / 2.0);
        tab_face(p, m, r, self.kind, &self.label, glass::LENS_INK, glass::LENS_INK);
    }
}

/// The held tab's place on the bar, once: for its menu.
pub fn take_held_at() -> Option<Rect> {
    HELD_AT.with(std::cell::Cell::take)
}

/// The lifted tab again, over the shade its menu lays on the page.
pub fn draw_lifted(p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure) {
    if let Some(l) = LIFTED.with(|l| l.borrow().clone()) {
        l.draw(p, m);
    }
}

/// Where a sheet of this size stands that belongs to the tab at `tab`: beside the bar, in line
/// with the tab.
pub fn sheet_at(tab: Rect, w: f32, h: f32) -> (f32, f32) {
    let x = (tab.x + (tab.w - w) / 2.0).clamp(64.0, 1856.0 - w);
    let y = (tab.y + (tab.h - h) / 2.0).clamp(INSET, (1080.0 - INSET - h).max(INSET));
    match layout::edge() {
        Edge::Top => (x, INSET + THICK + OFF),
        Edge::Bottom => (x, 1080.0 - INSET - THICK - OFF - h),
        Edge::Left => (tab.x + tab.w + PAD + OFF, y),
        Edge::Right => (tab.x - PAD - OFF - w, y),
    }
}

/// Where a line of this size stands that says something about the bar.
pub(super) fn line_at(w: f32, h: f32) -> Rect {
    let y = if layout::edge() == Edge::Bottom { 1080.0 - INSET - THICK - OFF - h } else { INSET + THICK + OFF };
    Rect::new(960.0 - w / 2.0, y, w, h)
}

/// Where a note of this size stands, `off` from the bar, that belongs to the button at `cell`.
fn note_at(cell: Rect, w: f32, h: f32, off: f32) -> Rect {
    let x = (cell.x + cell.w / 2.0 - w / 2.0).min(1920.0 - 64.0 - w).max(64.0);
    let y = (cell.y + (cell.h - h) / 2.0).clamp(INSET, 1080.0 - INSET - h);
    match layout::edge() {
        Edge::Top => Rect::new(x, INSET + THICK + off, w, h),
        Edge::Bottom => Rect::new(x, 1080.0 - INSET - THICK - off - h, w, h),
        Edge::Left => Rect::new(cell.x + cell.w + PAD + off, y, w, h),
        Edge::Right => Rect::new(cell.x - PAD - off - w, y, w, h),
    }
}

/// How wide a tab is that shows its words.
fn tab_w(m: &dyn plx_machine::machine::Measure, label: &str) -> f32 {
    ui::text_width(m, label, TAB_TEXT, true).min(WORDS) + AROUND
}

/// What stands on a tab: its icon, and its words unless it is an icon alone. While the bar changes
/// its shape the words come as their room does.
fn tab_face(p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, r: Rect, kind: icon::Kind, label: &str, ink: [f32; 4], tint: [f32; 4]) {
    let k = if label.is_empty() { 0.0 } else { ((r.w - CELL) / (tab_w(m, label) - CELL)).clamp(0.0, 1.0) };
    let mid = (r.w.min(CELL + 14.0) - TAB_ICON) / 2.0;
    let ix = r.x + mid + (20.0 - mid) * k;
    icon::draw(p, kind, Rect::new(ix, r.y + (r.h - TAB_ICON) / 2.0, TAB_ICON, TAB_ICON), tint, false);
    if k > 0.5 {
        let _clip = (k < 1.0).then(|| plx_ui::screen::ClipScope::open_in(p, r));
        let a = motion::smooth(k * 2.0 - 1.0);
        ui::text_cut(p.alpha(a), m, label, ix + TAB_ICON + 11.0, r.y + (r.h - TAB_TEXT as f32 * 1.3) / 2.0, WORDS, TAB_TEXT, ink, ui::ALIGN_LEFT, true);
    }
}

/// The bar on its way to another edge. Its glass blurs what it passes, which not every TV can do
/// in time: where it was too slow once, the bar goes as a plain dark one from then on.
#[derive(Default)]
pub(super) struct Flight {
    frames: u32,
    ms: f32,
}

static PLAIN_FLIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// A frame longer than this on average is too slow (45 in a second).
const SLOW_MS: f32 = 22.0;

impl Flight {
    fn plain() -> bool {
        PLAIN_FLIGHT.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn step(&mut self) {
        self.frames += 1;
        self.ms += motion::frame_ms();
    }

    fn landed(self) {
        if self.frames < 6 {
            return;
        }
        let mean = self.ms / self.frames as f32;
        crate::log(&format!("bar: {} frames to another edge, {mean:.1} ms each, {}", self.frames, if Self::plain() { "plain" } else { "glass" }));
        if mean > SLOW_MS {
            PLAIN_FLIGHT.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

impl BrowseScreen {
    /// The strip down a side is open: the focus is on it, or on what was opened from it.
    fn opens(&self, cx: &Cx<'_, YtHost>) -> bool {
        self.edit.is_some() || self.nav_open.get() && cx.focus.current.is_none_or(|k| k.entry != self.entry || k.elem >= NAV_BASE)
    }

    /// Lays the bar out: the round buttons at the end, the tabs centred on the screen when there
    /// is room, scrolled in a clipped pill when there is not.
    pub(super) fn bar(&self, items: &[NavItem], cx: &Cx<'_, YtHost>) -> Bar {
        let edge = layout::edge();
        let (lead, n_tabs) = tab_range(items);
        let n_buttons = items.len() - lead - n_tabs;
        let shown = self.shown_index(items);
        let labels = !cx.views.store.settings.hide_tab_labels;
        let word_w = |i: usize| tab_w(cx.measure, &self.tab_label(&items[i], cx));
        let run = |n: usize| (n as f32 * (CELL + GAP) - GAP).max(0.0) + 2.0 * PAD;
        let focus = || cx.focus.current.filter(|k| k.entry == self.entry).and_then(|k| nav_index(k.elem, items));
        // Scrolled so the focused tab (else the one on screen) is in the middle.
        let at = self.edit_at_bar().or_else(|| self.off_bar(items)).or_else(focus).filter(|i| items.get(*i).is_some_and(NavItem::is_tab)).unwrap_or(shown).clamp(lead, lead + n_tabs - 1) - lead;
        let mut cells = Vec::with_capacity(items.len());
        if edge.upright() {
            // The names' width, whether they show or not: the strip glides to it.
            let open_w = (0..lead + n_tabs).map(word_w).fold(CELL, f32::max);
            let w = CELL + (open_w - CELL) * self.open_k;
            let x = |w: f32| if edge == Edge::Left { INSET + PAD } else { 1920.0 - INSET - PAD - w };
            let (bh, step) = (run(n_buttons), CELL + GAP);
            let lead_h = lead as f32 * step;
            let want = run(lead + n_tabs);
            let h = want.min(1080.0 - INSET - bh - SIDE_GAP - SIDE_TOP);
            let y = ((1080.0 - h - SIDE_GAP - bh) / 2.0).max(SIDE_TOP).min(1080.0 - INSET - bh - SIDE_GAP - h);
            let tabs = Rect::new(x(w) - PAD, y, w + 2.0 * PAD, h);
            let strip = Rect::new(tabs.x, y + lead_h, tabs.w, h - lead_h);
            let buttons = Rect::new(x(CELL) - PAD, y + h + SIDE_GAP, THICK, bh);
            let (room, total) = (strip.h - 2.0 * PAD, n_tabs as f32 * step - GAP);
            let scroll = self.drag_scroll().unwrap_or(at as f32 * step + CELL / 2.0 - room / 2.0).clamp(0.0, (total - room).max(0.0));
            cells.extend((0..lead).map(|i| Rect::new(x(w), y + PAD + i as f32 * step, w, CELL)));
            cells.extend((0..n_tabs).map(|i| Rect::new(x(w), strip.y + PAD - scroll + i as f32 * step, w, CELL)));
            cells.extend((0..n_buttons).map(|i| Rect::new(x(CELL), buttons.y + PAD + i as f32 * step, CELL, CELL)));
            return Bar { edge, cells, tabs, strip, scrolls: total > room + 0.5, scroll, buttons };
        }
        let y = if edge == Edge::Top { INSET } else { 1080.0 - INSET - THICK };
        let bw = run(n_buttons);
        let buttons = Rect::new(1920.0 - 64.0 - bw, y, bw, THICK);
        let widths: Vec<f32> = (0..lead + n_tabs)
            .map(|i| match &items[i] {
                NavItem::Search => CELL,
                NavItem::Grip => word_w(i),
                // Without labels the tab on screen still says where you are.
                _ if labels || i == shown => word_w(i),
                _ => CELL + 14.0,
            })
            .collect();
        let lead_w: f32 = widths[..lead].iter().sum();
        let want = widths.iter().sum::<f32>() + 2.0 * PAD;
        // (While it is edited there is no wordmark.)
        let lo = if self.edit.is_some() { 64.0 } else { 64.0 + common::LOGO_W + 36.0 };
        let hi = buttons.x - 36.0;
        let w = want.min(hi - lo);
        let x = (960.0 - w / 2.0).min(hi - w).max(lo);
        let tabs = Rect::new(x, y, w, THICK);
        let strip = Rect::new(x + lead_w, y, w - lead_w, THICK);
        let room = strip.w - 2.0 * PAD;
        let total: f32 = widths[lead..].iter().sum();
        let mid: f32 = widths[lead..lead + at].iter().sum::<f32>() + widths[lead + at] / 2.0;
        let scroll = self.drag_scroll().unwrap_or(mid - room / 2.0).clamp(0.0, (total - room).max(0.0));
        let mut along = x + PAD;
        for (i, w) in widths.iter().enumerate() {
            if i == lead {
                along = strip.x + PAD - scroll;
            }
            cells.push(Rect::new(along, y + PAD, *w, CELL));
            along += w;
        }
        cells.extend((0..n_buttons).map(|i| Rect::new(buttons.x + PAD + i as f32 * (CELL + GAP), y + PAD, CELL, CELL)));
        Bar { edge, cells, tabs, strip, scrolls: total > room + 0.5, scroll, buttons }
    }

    /// The small popup beside the "What's new" button (at `cell`).
    fn draw_news(&self, f: &mut DrawFrame<'_, '_, YtHost>, cell: Rect, a: f32, key: FocusKey<u32>, focused: bool) {
        let _off = looks::on_page();
        let p = f.painter.alpha(a);
        let title = crate::i18n::tr("Updated to version {}").replace("{}", crate::update::current_version());
        let more = crate::i18n::tr("See what's new");
        let w = ui::text_width(f.measure, &title, 25, true).max(ui::text_width(f.measure, more, 23, false)) + 56.0;
        let r = note_at(cell, w, 96.0, 12.0);
        glass::panel(p, r, 28.0);
        if focused {
            ui::fill(p, Rect::new(r.x + 6.0, r.y + 6.0, r.w - 12.0, r.h - 12.0), 22.0, [1.0, 1.0, 1.0, 0.10]);
        }
        ui::text_raw(p, &title, r.x + 28.0, r.y + 14.0, 25, ui::WHITE, ui::ALIGN_LEFT, true);
        ui::text_raw(p, more, r.x + 28.0, r.y + 50.0, 23, [1.0, 1.0, 1.0, 0.8], ui::ALIGN_LEFT, false);
        ui::stop(f, key, r, r);
    }

    /// While the bar changes, all of it is drawn on the way to its place instead of in it.
    fn slide_bar(&mut self, items: &[NavItem], bar: &mut Bar) {
        if self.sliding {
            let (slots, drawn) = (&mut self.slots, &self.drawn);
            let mut there = true;
            let mut on = |key: String, to: Rect| {
                let goal = [to.x, to.y, to.w, to.h];
                let from = drawn.get(&key).map_or(goal, |r| [r.x, r.y, r.w, r.h]);
                let [x, y, w, h] = slots.entry(key).or_insert_with(|| motion::Follow::from(from)).step(goal, 0.5, true);
                there &= [x, y, w, h] == goal;
                Rect::new(x, y, w.max(1.0), h.max(1.0))
            };
            let was = bar.tabs;
            bar.tabs = on(PILL.into(), was);
            let s = bar.strip;
            bar.strip = Rect::new(s.x + bar.tabs.x - was.x, s.y + bar.tabs.y - was.y, (s.w + bar.tabs.w - was.w).max(1.0), (s.h + bar.tabs.h - was.h).max(1.0));
            bar.buttons = on(PILL_RIGHT.into(), bar.buttons);
            for (item, c) in items.iter().zip(&mut bar.cells) {
                *c = on(item.key(), *c);
            }
            if there && self.carry.is_none() {
                self.sliding = false;
                self.slots.clear();
            }
        }
        self.drawn.clear();
        self.drawn.extend([(PILL.to_string(), bar.tabs), (PILL_RIGHT.to_string(), bar.buttons)]);
        self.drawn.extend(items.iter().zip(&bar.cells).map(|(i, c)| (i.key(), *c)));
    }

    /// The bar is on another edge than in the last frame, or opens, or closes.
    fn step_bar(&mut self, cx: &Cx<'_, YtHost>) {
        let edge = layout::edge();
        if self.bar_edge != edge {
            self.bar_edge = edge;
            self.sliding = true;
            self.flight = Some(Flight::default());
            // It lands open or closed, whichever it is to be.
            self.opening = motion::Follow::from([self.opens(cx) as u8 as f32]);
        }
        self.open_k = self.opening.step([self.opens(cx) as u8 as f32], 0.005, false)[0].clamp(0.0, 1.0);
        if self.sliding {
            if let Some(f) = &mut self.flight {
                f.step();
            }
        } else if let Some(f) = self.flight.take() {
            f.landed();
        }
    }

    pub(super) fn draw_bar(&mut self, f: &mut DrawFrame<'_, '_, YtHost>) {
        let (p, cx) = (f.painter, f.cx);
        self.step_bar(cx);
        let items = self.items(cx);
        let mut bar = self.bar(&items, cx);
        self.slide_bar(&items, &mut bar);
        let off = self.off_bar(&items);
        let on_bar = looks::on_bar();
        let pill = if self.flight.is_some() && Flight::plain() { glass::plain } else { glass::panel };
        pill(p, bar.tabs, THICK / 2.0);
        pill(p, bar.buttons, THICK / 2.0);
        let shown = self.shown_index(&items);
        let focus = match &self.edit {
            Some(_) => self.edit_at_bar(),
            None => cx.focus.current.filter(|_| self.on_nav(cx)).and_then(|k| nav_index(k.elem, &items)),
        };
        // One lens for the whole bar: white where the focus is, else resting on the tab on screen.
        // It glides from cell to cell inside a pill, and is at once in the other one.
        // With a tab carried it lies, pale, where the tab would land.
        let focus = focus.filter(|i| self.carry.is_none() && *i < items.len());
        let at = off.filter(|_| self.carry.is_some()).or(focus).unwrap_or(shown).min(items.len() - 1);
        let (to, white) = (bar.cells[at], if focus.is_some() { 1.0 } else { 0.0 });
        let now = cx.views.now_ms;
        let dt = now.wrapping_sub(self.lens_ms).min(50) as f32;
        self.lens_ms = now;
        let goal = [to.x, to.y, to.w, white];
        let right_pill = bar.clip_of(&items[at]) == bar.buttons;
        let crossed = std::mem::replace(&mut self.lens_right, right_pill) != right_pill;
        let mut lens = self.lens.filter(|_| !crossed).unwrap_or(goal.map(plx_ui::Spring::at));
        for (sp, to) in lens.iter_mut().zip(goal) {
            crate::motion::glide(sp, to, dt / 1000.0);
        }
        // Half a pixel off and slow: there.
        if lens.iter().zip(goal).zip([0.5, 0.5, 0.5, 0.01]).all(|((sp, to), near)| (sp.pos - to).abs() < near && sp.vel.abs() < near * 60.0) {
            lens = goal.map(plx_ui::Spring::at);
        } else {
            ui::animating();
        }
        // Its cell is on its own way (all of the bar is, or a strip that opens).
        let own: &[usize] = if self.sliding { &[0, 1, 2] } else if bar.edge.upright() { &[0, 2] } else { &[1] };
        for i in own {
            lens[*i] = plx_ui::Spring::at(goal[*i]);
        }
        self.lens = Some(lens);
        let up = self.lifted.is_some() && off.is_some();
        let lift = self.lift.step([if up { 1.0 } else { 0.0 }], 0.01, true)[0];
        if !up && lift == 0.0 {
            self.lifted = None;
        }
        let mut lifted = None;
        let [x, y, w, a] = lens.map(|s| s.pos);
        let a = a.clamp(0.0, 1.0);
        // Under a lifted tab its place is empty.
        let empty = up && off == Some(at);
        let draw_lens = || {
            let lens = Rect::new(x, y, w.max(0.0), to.h);
            if a < 1.0 {
                ui::fill(p, lens, lens.h / 2.0, [1.0, 1.0, 1.0, glass::REST_LENS[3] * (1.0 - a)]);
            }
            if a > 0.0 {
                glass::lens(p.alpha(a), lens, lens.h / 2.0);
            }
        };
        let in_strip = bar.scrolls && items[at].is_tab();
        if !empty && !in_strip {
            draw_lens();
        }
        let more = items.iter().position(|i| *i == NavItem::More);
        let mark = items.iter().position(|i| *i == NavItem::HiddenMark);
        // What is put away shows, pale, while the bar is edited.
        let away = |i: usize| self.edit.is_some() && (items[i].is_tab() && more.is_some_and(|m| i > m) || mark.is_some_and(|m| i >= m));
        {
            // Only the tabs themselves are clipped, not what stands before them or the buttons.
            let s = bar.strip;
            let clip = if bar.edge.upright() { Rect::new(s.x - 40.0, s.y + 4.0, s.w + 80.0, s.h - 8.0) } else { Rect::new(s.x + 4.0, s.y - 26.0, s.w - 8.0, s.h + 96.0) };
            let _clip = bar.scrolls.then(|| plx_ui::screen::ClipScope::open_in(p, clip));
            if !empty && in_strip {
                draw_lens();
            }
            for (i, item) in items.iter().enumerate().filter(|(_, i)| i.is_tab()) {
                let r = bar.cells[i];
                let kind = match item {
                    NavItem::Section(s) => section_icon(*s),
                    NavItem::Pinned(..) => icon::Kind::Pin,
                    _ if i == shown && self.shown.is_none() => section_icon(self.section),
                    _ => icon::Kind::Grid,
                };
                // Ink turns dark as the lens arrives under it.
                let inked = focus == Some(i) && a > 0.5;
                let label = if bar.edge.upright() || !cx.views.store.settings.hide_tab_labels || i == shown { self.tab_label(item, cx) } else { String::new() };
                if self.lifted.as_ref() == Some(item) {
                    lifted = Some(Lifted { r, kind, label, k: lift });
                    continue;
                }
                let ink = if inked { glass::LENS_INK } else { ui::WHITE };
                let tint = if inked { ink } else if i == shown { ui::accent() } else { ink };
                tab_face(if away(i) && !inked { p.alpha(0.5) } else { p }, f.measure, r, kind, &label, ink, tint);
            }
        }
        for (i, item) in items.iter().enumerate().filter(|(_, i)| !i.is_tab()) {
            let r = bar.cells[i];
            let look = Look { focused: focus == Some(i) && a > 0.5, on: i == shown || *item == NavItem::Length, ..Default::default() };
            let kind = match item {
                NavItem::Queue => icon::Kind::ListPlus,
                NavItem::Search => icon::Kind::Search,
                NavItem::Bell => icon::Kind::Bell,
                NavItem::Length => icon::Kind::Filter,
                NavItem::Settings => icon::Kind::Gear,
                NavItem::News => icon::Kind::Sparkles,
                NavItem::Grip => icon::Kind::Expand,
                NavItem::HiddenMark => icon::Kind::Block,
                _ => icon::Kind::User,
            };
            if self.lifted.as_ref() == Some(item) {
                lifted = Some(Lifted { r, kind, label: String::new(), k: lift });
                continue;
            }
            let p = if away(i) && !look.focused { p.alpha(0.45) } else { p };
            // (Down a side it has its name on it.)
            if *item == NavItem::Grip || *item == NavItem::Search && bar.upright() {
                tab_face(p, f.measure, r, kind, &self.tab_label(item, cx), look.ink(), look.ink());
                continue;
            }
            // The account's own picture.
            let face = cx.views.store.account_avatar.as_deref().filter(|u| *item == NavItem::Account && cx.views.store.signed_in && !u.is_empty());
            let tex = face.map_or(0, |url| plx_ui::tex::resolve_wh_on(0, url, 0, 0, false).0);
            if tex != 0 {
                let d = CELL - 18.0;
                p.tex_uv(tex, [0.0, 0.0, 1.0, 1.0], Rect::new(r.x + (r.w - d) / 2.0, r.y + (r.h - d) / 2.0, d, d), looks::rad(d / 2.0), ui::dimmed(ui::WHITE));
            } else {
                let s = TAB_ICON;
                icon::draw(p, kind, Rect::new(r.x + (r.w - s) / 2.0, r.y + (r.h - s) / 2.0, s, s), look.ink(), false);
            }
            // After an update, for a while: what the new button is about. A click on it opens it.
            if *item == NavItem::News {
                if let Some(left) = crate::whats_new::popup_left(cx.views.now_ms) {
                    const FADE_MS: u32 = 300;
                    self.draw_news(f, r, (left as f32 / FADE_MS as f32).min(1.0), self.nav_key(i), focus == Some(i));
                    match left.checked_sub(FADE_MS) {
                        Some(still) => ui::animating_in(still as u64),
                        None => ui::animating(),
                    }
                    continue;
                }
            }
            // A round button says its name beside the bar while it has the focus.
            if focus == Some(i) {
                let _off = looks::on_page();
                let name = self.button_name(item, cx);
                let tip = note_at(r, ui::text_width(f.measure, &name, 21, true) + 36.0, 40.0, 10.0);
                glass::panel(p, tip, 20.0);
                ui::text_raw(p, &name, tip.x + 18.0, tip.y + 6.0, 21, ui::WHITE, ui::ALIGN_LEFT, true);
            }
        }
        // Off the bar, so over all that stands on it.
        if let Some(l) = &lifted {
            l.draw(p, f.measure);
        }
        LIFTED.with(|l| l.replace(lifted));
        drop(on_bar);
        if let Some(c) = self.carry.as_ref().filter(|_| self.edit.is_none()) {
            let hint = match (bar.edge.upright(), c.away()) {
                (_, true) if self.dragging() => "Let go to put it away under More.",
                _ if self.dragging() => "Let go to drop the tab here.",
                (false, true) => "OK puts it away under More. Left brings it back.",
                (true, true) => "OK puts it away under More. Up brings it back.",
                (false, false) => "Left and Right move the tab. OK drops it, Back puts it back.",
                (true, false) => "Up and Down move the tab. OK drops it, Back puts it back.",
            };
            let hint = crate::i18n::tr(hint);
            let r = line_at(ui::text_width(f.measure, hint, 25, true) + 64.0, 60.0);
            let p = p.alpha(lift.clamp(0.0, 1.0));
            glass::panel(p, r, 30.0);
            ui::text_raw(p, hint, r.x + 32.0, r.y + 14.0, 25, ui::WHITE, ui::ALIGN_LEFT, true);
        }
        for (i, item) in items.iter().enumerate() {
            let key = if self.edit.is_some() { self.edit_key(edit::Piece::Bar(i)) } else { self.nav_key(i) };
            ui::stop(f, key, bar.cells[i], bar.clip_of(item));
        }
    }

    fn button_name(&self, item: &NavItem, cx: &Cx<'_, YtHost>) -> String {
        match item {
            NavItem::Queue => format!("{} ({})", crate::i18n::tr("Play next"), cx.views.store.play_next.len()),
            NavItem::Search => crate::i18n::tr("Search").to_string(),
            NavItem::Bell => crate::i18n::tr("Notifications").to_string(),
            NavItem::Length => crate::i18n::tr(crate::length::label(&cx.views.store.settings.video_length)).to_string(),
            NavItem::Settings => crate::i18n::tr("Settings").to_string(),
            NavItem::News => crate::i18n::tr("What's new").to_string(),
            NavItem::HiddenMark => crate::i18n::tr("Hidden").to_string(),
            _ => match (&cx.views.store.account, cx.views.store.signed_in) {
                (Some(a), true) if !a.trim().is_empty() => a.clone(),
                (_, true) => crate::i18n::tr("Account").to_string(),
                _ if cx.views.store.guest => crate::i18n::tr("Guest").to_string(),
                _ => crate::i18n::tr("Sign in").to_string(),
            },
        }
    }

    /// The shade the page sinks into under a bar at the top or the bottom, and the wordmark: its
    /// badge alone over a bar down a side.
    pub(super) fn draw_ground(&self, p: plx_ui::Painter) {
        let edge = layout::edge();
        match edge {
            Edge::Top => glass::top_shade(p, INSET + THICK + 44.0),
            Edge::Bottom => glass::bottom_shade(p, INSET + THICK + 44.0),
            _ => {}
        }
        let mid = |x: f32| x + (THICK - 54.0) / 2.0;
        match edge {
            _ if self.edit.is_some() => {}
            Edge::Top => common::logo(p, 64.0, INSET + (THICK - 40.0) / 2.0),
            Edge::Bottom => common::logo(p, 64.0, 1080.0 - INSET - THICK + (THICK - 40.0) / 2.0),
            Edge::Left => common::badge(p, mid(INSET), 32.0),
            Edge::Right => common::badge(p, mid(1920.0 - INSET - THICK), 32.0),
        }
    }
}
