//! "Edit screen": the home screen a little smaller, with everything on it to be picked up and put
//! elsewhere by the remote's arrows, OK and BACK. The arrows go from piece to piece, OK picks one
//! up and drops it, BACK puts it back, and a strip holds what is not a piece: the layouts, Look,
//! Motion, Undo, Start over, Done. The pointer drags a piece to its place (`drag.rs`). A change is
//! in force while it is tried on (the settings hold it), so BACK and Undo put the layout of before
//! in force again (`layout.rs`).

use super::*;
use crate::layout::Moment;
use crate::looks;
use plx_machine::machine::{Edge as Press, InputEvent, InputKind, Key};
use plx_machine::present::Provenance;
use std::sync::atomic::{AtomicBool, Ordering};

/// Above every other element of the screen.
const BASE: u32 = 0x5000_0000;
const CLASS: u32 = 0x1000;

/// What the arrows go to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Piece {
    /// An item of the bar.
    Bar(usize),
    /// A row, by its place on the page.
    Row(usize),
    Clock,
    Tool(usize),
    /// One of the choices of a tool.
    Choice(usize),
}

impl Piece {
    fn elem(self) -> u32 {
        let (class, i) = match self {
            Piece::Bar(i) => (0, i),
            Piece::Row(i) => (1, i),
            Piece::Clock => (2, 0),
            Piece::Tool(i) => (3, i),
            Piece::Choice(i) => (4, i),
        };
        BASE + class * CLASS + i as u32
    }

    fn of(e: u32) -> Option<Piece> {
        let n = e.checked_sub(BASE)?;
        let i = (n % CLASS) as usize;
        Some(match n / CLASS {
            0 => Piece::Bar(i),
            1 => Piece::Row(i),
            2 => Piece::Clock,
            3 => Piece::Tool(i),
            4 => Piece::Choice(i),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Layout,
    Look,
    Motion,
    Undo,
    StartOver,
    Done,
}

const TOOLS: [(Tool, &str, icon::Kind); 6] = [
    (Tool::Layout, "Layout", icon::Kind::Layers),
    (Tool::Look, "Look", icon::Kind::Palette),
    (Tool::Motion, "Motion", icon::Kind::Gauge),
    (Tool::Undo, "Undo", icon::Kind::Undo),
    (Tool::StartOver, "Start over", icon::Kind::Repeat),
    (Tool::Done, "Done", icon::Kind::Check),
];

impl Tool {
    /// What it offers to choose from, by the settings' names, with the one in force.
    fn choices(self, s: &crate::settings::Settings) -> (Vec<String>, usize) {
        let own = |l: &[&str]| -> Vec<String> { l.iter().map(|n| n.to_string()).collect() };
        let (names, now) = match self {
            Tool::Layout => (layout::names(s), &s.layout_now),
            Tool::Look => (own(looks::LOOKS), &s.look),
            Tool::Motion => (own(motion::LEVELS), &s.motion),
            _ => return (Vec::new(), 0),
        };
        let at = names.iter().position(|n| n == now).unwrap_or(0);
        (names, at)
    }

    fn name_of(self, choice: &str) -> &str {
        match self {
            Tool::Layout => layout::label(choice),
            Tool::Look => looks::label(choice),
            Tool::Motion => match choice {
                "still" => "Still",
                "calm" => "Calm",
                "lively" => "Lively",
                "bouncy" => "Bouncy",
                c => c,
            },
            _ => choice,
        }
    }

    fn piece(self) -> Piece {
        Piece::Tool(TOOLS.iter().position(|t| t.0 == self).unwrap_or(0))
    }
}

/// What is picked up.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Held {
    Bar,
    /// (Carried in [`BrowseScreen::carry`].)
    Tab,
    Button,
    /// By its title.
    Row(String),
    Clock,
}

pub(super) struct Edit {
    at: Piece,
    /// The item of the bar it is, to be found again when the bar changes.
    on: Option<NavItem>,
    held: Option<Held>,
    /// The tool whose choices are open.
    pick: Option<Tool>,
    /// The layout when the thing in hand was picked up, or the choices opened.
    before: Option<Moment>,
    /// Where the arrows were last on the page and on the bar.
    last_row: usize,
    last_bar: usize,
    lens: motion::Lens,
    frame: motion::Lens,
    /// How far the strip, and the line of the thing in hand, are in.
    tools: motion::Follow<1>,
    slots: rows::Slots,
    /// Where each row was drawn last: its top on the screen, and its height.
    row_spans: Vec<(f32, f32)>,
}

/// Asked for from a menu or Settings, taken by the next event the screen gets: the card whose row
/// is to be edited first.
static ASKED: std::sync::Mutex<Option<Option<u32>>> = std::sync::Mutex::new(None);

static OPEN: AtomicBool = AtomicBool::new(false);

/// However it ends: the page can also go with the editing still on.
impl Drop for Edit {
    fn drop(&mut self) {
        OPEN.store(false, Ordering::Relaxed);
    }
}

/// The screen is being edited.
pub fn open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

pub fn ask(card: Option<u32>) {
    *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(card);
}

/// How the page stands while it is edited: its scale, and where its corner goes.
fn shrunk(edge: Edge) -> [f32; 3] {
    match edge {
        Edge::Top => [0.88, 115.0, 26.0],
        Edge::Bottom => [0.88, 115.0, 164.0],
        Edge::Left => [0.80, 262.0, 60.0],
        Edge::Right => [0.80, 122.0, 60.0],
    }
}

/// The zoom that puts a page at `[scale, x, y]`: about the one point that stays where it is, since
/// shelves take a painter's own translation back out. (A page that only moves is taken a hair
/// smaller, so there is such a point.)
fn about([s, x, y]: [f32; 3]) -> plx_gfx::gfx::Zoom {
    let s = if (s - 1.0).abs() < 0.002 { 0.998 } else { s };
    plx_gfx::gfx::Zoom { s, ox: x / (1.0 - s), oy: y / (1.0 - s) }
}

/// The strip of tools and the line over it: at the foot of the screen, or at its top when the bar
/// is at the foot.
const STRIP_H: f32 = 78.0;
fn strip_y(edge: Edge) -> f32 {
    if edge == Edge::Bottom { 24.0 } else { 1080.0 - 24.0 - STRIP_H }
}
/// The line that says what the arrows do.
fn hint_y(edge: Edge, second: bool) -> f32 {
    let step = 86.0 + second as u8 as f32 * 92.0;
    if edge == Edge::Bottom { strip_y(edge) + step } else { strip_y(edge) - step + (STRIP_H - 60.0) }
}

impl BrowseScreen {
    /// The bar's item under the arrows, or in hand, while the screen is edited.
    pub(super) fn edit_at_bar(&self) -> Option<usize> {
        match self.edit.as_ref()?.at {
            Piece::Bar(i) => Some(i),
            _ => None,
        }
    }

    pub(super) fn edit_key(&self, piece: Piece) -> FocusKey<u32> {
        FocusKey { entry: self.entry, elem: piece.elem() }
    }

    /// The bar while it is edited: what moves it, all the tabs and what is put away behind them,
    /// and the round buttons, the hidden ones behind a mark.
    pub(super) fn edit_items(&self, cx: &Cx<'_, YtHost>) -> Vec<NavItem> {
        let store = &cx.views.store;
        let s = &store.settings;
        let mut v = vec![NavItem::Grip];
        v.extend(tabs_of(store));
        v.push(NavItem::More);
        v.extend(untabbed(cx).into_iter().map(NavItem::Section));
        let bell = Section::Notifications.allowed(store.signed_in, crate::approved::child(s), store.kids);
        let all: Vec<&str> = layout::buttons(s).into_iter().filter(|b| *b != layout::BELL || bell).collect();
        let (on, off): (Vec<&str>, Vec<&str>) = all.into_iter().partition(|b| layout::button_shown(s, b));
        v.extend(on.into_iter().map(NavItem::button));
        v.push(NavItem::HiddenMark);
        v.extend(off.into_iter().map(NavItem::button));
        if let (Some(c), Some(at)) = (&self.carry, self.carried_from(&v)) {
            v.splice(at..at + c.order().len(), c.order().iter().cloned());
        }
        v
    }

    /// Where what is carried along the bar begins among `items`: the tabs, or the buttons.
    pub(super) fn carried_from(&self, items: &[NavItem]) -> Option<usize> {
        let (lead, n) = tab_range(items);
        match self.edit.as_ref().map(|e| &e.held) {
            Some(Some(Held::Button)) => Some(lead + n),
            Some(Some(Held::Tab)) | None => Some(lead),
            _ => None,
        }
    }

    /// Asked for since the last event: the screen is edited from now on.
    pub(super) fn take_asked(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(card) = ASKED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        if self.edit.is_some() {
            return;
        }
        // The tab the menu belonged to stays under the arrows.
        let from = self.held.take().or_else(|| cx.focus.current.filter(|_| self.on_nav(cx)).and_then(|k| nav_index(k.elem, &nav_items(cx))).map(|i| nav_items(cx)[i].clone()));
        // (Its rows are Home's: they are arranged there.)
        if tab_keys(&cx.views.store).iter().any(|k| k == Section::Home.key()) {
            self.switch(Section::Home, cx, fx);
        }
        fx.push(Fx::CancelTimer(T_NAV));
        self.nav_open.set(true);
        self.edit = Some(Edit {
            at: Piece::Bar(0),
            on: None,
            held: None,
            pick: None,
            before: None,
            last_row: 0,
            last_bar: 0,
            lens: Default::default(),
            frame: Default::default(),
            tools: motion::Follow::from([0.0]),
            slots: Default::default(),
            row_spans: Vec::new(),
        });
        OPEN.store(true, Ordering::Relaxed);
        self.rows.edit = true;
        self.sliding = true;
        self.stack.anchor(false);
        let at = match (card.and_then(|e| self.rows.place_of(e, cx)), from) {
            (Some((row, _)), _) if self.rows_mode(cx) => Piece::Row(row),
            (_, Some(tab)) => Piece::Bar(self.edit_items(cx).iter().position(|i| *i == tab && pickable(i)).unwrap_or(0)),
            _ => Piece::Bar(0),
        };
        self.edit_go(at, cx, fx);
    }

    /// The screen is as it was put; `focus`: the arrows go on from here.
    fn edit_end(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        self.edit_put_back(cx, fx);
        let Some(e) = self.edit.take() else { return };
        self.rows.edit = false;
        self.sliding = true;
        self.stack.anchor(true);
        // The row the arrows were on, else the bar, from where they go back to the row on screen.
        let r = if let Piece::Row(r) = e.at { r } else { e.last_row };
        let card = cx.views.store.feed(&self.key()).and_then(|f| {
            let at = self.edit_rows(cx).get(r).filter(|r| !r.hidden)?.at;
            f.cards[f.shelves[at].range.clone()].first().map(|c| c.elem)
        });
        if let Some(c) = card {
            self.content_last.set(c);
        }
        let to = match card.filter(|_| matches!(e.at, Piece::Row(_))) {
            Some(c) => {
                self.nav_open.set(false);
                c
            }
            None => NAV_BASE + self.shown_index(&nav_items(cx)) as u32,
        };
        self.focus_req.set(Some(to));
        fx.invalidate(Provenance::Input);
    }

    /// The rows of the page, hidden ones too; none on a page without.
    fn edit_rows(&self, cx: &Cx<'_, YtHost>) -> Vec<layout::Row> {
        if !self.rows_mode(cx) || self.key() != FeedKey::Section(Section::Home) {
            return Vec::new();
        }
        let titles: Vec<&str> = cx.views.store.feed(&self.key()).map(|f| f.shelves.iter().map(|r| r.title.as_str()).collect()).unwrap_or_default();
        layout::rows(&titles, &cx.views.store.settings.home_rows, true)
    }

    /// Their titles in order, each once.
    fn edit_titles(&self, cx: &Cx<'_, YtHost>) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for r in self.edit_rows(cx) {
            let t = self.row_title(r.at, cx);
            if !v.contains(&t) {
                v.push(t);
            }
        }
        v
    }

    fn row_title(&self, at: usize, cx: &Cx<'_, YtHost>) -> String {
        cx.views.store.feed(&self.key()).and_then(|f| f.shelves.get(at)).map(|r| r.title.clone()).unwrap_or_default()
    }

    /// The arrows are on `at` now.
    pub(super) fn edit_go(&mut self, at: Piece, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let rows = self.edit_rows(cx);
        let on = if let Piece::Bar(i) = at { self.edit_items(cx).get(i).cloned() } else { None };
        let Some(e) = &mut self.edit else { return };
        (e.at, e.on) = (at, on);
        match at {
            Piece::Row(r) => e.last_row = r,
            Piece::Bar(i) => e.last_bar = i,
            _ => {}
        }
        self.focus_req.set(Some(at.elem()));
        if let Some(row) = rows.get(e.last_row).copied() {
            self.edit_scroll(row, cx);
            // Near the last rows: the next ones.
            if e_near_end(at, rows.len()) && cx.views.store.feed(&self.key()).is_some_and(|f| f.continuation.is_some()) {
                fx.push(Fx::App(YtFx::More(self.key())));
            }
        }
        fx.invalidate(Provenance::Input);
    }

    /// The page moves to where `row` is seen with a little of the one before it.
    fn edit_scroll(&mut self, row: layout::Row, cx: &Cx<'_, YtHost>) {
        let k = self.rows.key_of(cx, row);
        if let Some(r) = self.stack.section_rect(&self.rows, cx, k) {
            let top = r.y + self.stack.scroll();
            self.stack.scroll_to((top - layout::edge().page().rows_top - 130.0).max(0.0));
        }
    }

    /// From the piece under the arrows to the next one that way.
    fn edit_next(&self, dir: Dir, cx: &Cx<'_, YtHost>) -> Option<Piece> {
        let e = self.edit.as_ref()?;
        let edge = layout::edge();
        let items = self.edit_items(cx);
        let rows = self.edit_rows(cx).len();
        let tool = Piece::Tool(TOOLS.len() - 1);
        let page = if rows > 0 { Piece::Row(e.last_row.min(rows - 1)) } else { tool };
        let bar = Piece::Bar(e.last_bar.min(items.len() - 1));
        let (back, on) = if edge.upright() { (Dir::Up, Dir::Down) } else { (Dir::Left, Dir::Right) };
        // The strip is across from the bar, or at the foot beside it.
        let (to_tools, from_tools) = if edge == Edge::Bottom { (Dir::Up, Dir::Down) } else { (Dir::Down, Dir::Up) };
        let clock_left = !layout::corner(edge, &cx.views.store.settings.clock_corner).right && cx.views.store.settings.clock_on_pages;
        let towards_bar = match edge {
            Edge::Top => Dir::Up,
            Edge::Bottom => Dir::Down,
            Edge::Left => Dir::Left,
            Edge::Right => Dir::Right,
        };
        let from_bar = from_bar(edge);
        match e.at {
            Piece::Bar(i) if dir == back => (0..i).rev().find(|i| pickable(&items[*i])).map(Piece::Bar),
            Piece::Bar(i) if dir == on => (i + 1..items.len()).find(|i| pickable(&items[*i])).map(Piece::Bar),
            Piece::Bar(_) => (dir == from_bar).then_some(page),
            Piece::Row(r) => match dir {
                Dir::Up if r > 0 => Some(Piece::Row(r - 1)),
                Dir::Down if r + 1 < rows => Some(Piece::Row(r + 1)),
                // A shortcut past the other rows: one side leads to the bar, the other to the
                // strip.
                d if d == towards_bar => Some(bar),
                d if d == to_tools => Some(tool),
                Dir::Left if edge != Edge::Right => Some(bar),
                Dir::Left | Dir::Right => Some(tool),
                _ => None,
            },
            Piece::Tool(i) => match dir {
                Dir::Left if i > 0 => Some(Piece::Tool(i - 1)),
                Dir::Right if i + 1 < TOOLS.len() => Some(Piece::Tool(i + 1)),
                Dir::Left if clock_left => Some(Piece::Clock),
                Dir::Left => (edge == Edge::Left).then_some(bar),
                Dir::Right if clock_left => (edge == Edge::Right).then_some(bar),
                Dir::Right => Some(Piece::Clock),
                d if d == from_tools => Some(if rows > 0 { page } else { bar }),
                _ => None,
            },
            Piece::Clock => match dir {
                Dir::Left if clock_left => (edge == Edge::Left).then_some(bar),
                Dir::Left => Some(tool),
                Dir::Right if clock_left => Some(Piece::Tool(0)),
                Dir::Right => (edge == Edge::Right).then_some(bar),
                d if d == from_tools => Some(if rows > 0 { page } else { bar }),
                // (At the top of a side bar's page: the strip is below.)
                d if d == to_tools => Some(tool),
                _ => None,
            },
            Piece::Choice(_) => None,
        }
    }

    /// Changes the settings at once: what is in hand, or tried on, is seen in its place.
    pub(super) fn edit_try(&self, fx: &mut Effects<'_, YtHost>, f: impl FnOnce(&mut crate::settings::Settings) + Send + 'static) {
        fx.push(Fx::App(YtFx::EditSettings(Box::new(f))));
        fx.invalidate(Provenance::Input);
    }

    /// What OK does here.
    fn edit_ok(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let items = self.edit_items(cx);
        let rows = self.edit_rows(cx);
        let s = &cx.views.store.settings;
        let Some(e) = &mut self.edit else { return };
        if let Some(tool) = e.pick.take() {
            if let Some(before) = e.before.take() {
                self.edit_try(fx, move |s| layout::changed(s, before));
            }
            return self.edit_go(tool.piece(), cx, fx);
        }
        if e.held.is_some() {
            return self.edit_drop(cx, fx);
        }
        match e.at {
            Piece::Bar(i) => {
                let Some(item) = items.get(i).filter(|i| pickable(i)) else { return };
                let (lead, n) = tab_range(&items);
                if *item == NavItem::Grip {
                    e.held = Some(Held::Bar);
                } else {
                    // A pinned page is not under "More", one section stays on the bar, and
                    // Settings always does.
                    let (range, more, may_leave) = if item.is_tab() {
                        let more = items.iter().position(|i| *i == NavItem::More).unwrap_or(0);
                        let sections = items[..more].iter().filter(|t| matches!(t, NavItem::Section(_))).count();
                        (lead..lead + n, NavItem::More, matches!(item, NavItem::Section(_)) && (sections > 1 || i > more))
                    } else {
                        (lead + n..items.len(), NavItem::HiddenMark, *item != NavItem::Settings)
                    };
                    e.held = Some(if item.is_tab() { Held::Tab } else { Held::Button });
                    self.carry = Some(Carry::lift(items[range.clone()].to_vec(), more, i - range.start, may_leave));
                    self.lifted = Some(item.clone());
                    self.sliding = true;
                }
                e.before = Some(Moment::of(s));
            }
            Piece::Row(r) => {
                let Some(row) = rows.get(r) else { return };
                let title = cx.views.store.feed(&FeedKey::Section(Section::Home)).and_then(|f| f.shelves.get(row.at)).map(|r| r.title.clone()).unwrap_or_default();
                e.held = Some(Held::Row(title));
                e.before = Some(Moment::of(s));
            }
            Piece::Clock => {
                e.held = Some(Held::Clock);
                e.before = Some(Moment::of(s));
            }
            Piece::Tool(i) => match TOOLS[i.min(TOOLS.len() - 1)].0 {
                tool @ (Tool::Layout | Tool::Look | Tool::Motion) => {
                    e.pick = Some(tool);
                    e.before = Some(Moment::of(s));
                    let at = tool.choices(s).1;
                    return self.edit_go(Piece::Choice(at), cx, fx);
                }
                Tool::Undo => {
                    if layout::can_undo(s) {
                        self.sliding = true;
                        self.edit_try(fx, layout::undo);
                    }
                }
                Tool::StartOver => {
                    self.sliding = true;
                    self.edit_try(fx, |s| layout::change(s, layout::start_over));
                    fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("Everything is as the app comes. Undo takes it back.").to_string())));
                }
                Tool::Done => return self.edit_end(cx, fx),
            },
            Piece::Choice(_) => {}
        }
        fx.invalidate(Provenance::Input);
    }

    /// What is in hand stays where it is now.
    pub(super) fn edit_drop(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(e) = &mut self.edit else { return };
        let (Some(held), Some(before)) = (e.held.take(), e.before.take()) else { return };
        match held {
            Held::Tab | Held::Button => {
                let Some(c) = self.carry.take().filter(Carry::moved) else {
                    return fx.invalidate(Provenance::Input);
                };
                let keys = |i: &[NavItem]| -> Vec<String> { i.iter().map(NavItem::key).collect() };
                let shown = keys(c.kept());
                let rest = keys(&c.order()[c.kept().len() + 1..]);
                let away = c.away().then(|| c.order()[c.at()].key());
                self.edit_try(fx, move |s| {
                    layout::change(s, |s| match held {
                        Held::Tab => s.sections = crate::tabs::dropped(&s.sections, &shown, away.as_deref()),
                        _ => layout::set_buttons(s, &shown, &rest),
                    });
                });
            }
            _ => self.edit_try(fx, move |s| layout::changed(s, before)),
        }
        let _ = cx;
    }

    /// What is in hand, or tried on, goes back to how it was.
    fn edit_put_back(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(e) = &mut self.edit else { return };
        let Some(before) = e.before.take() else { return };
        let picked = e.pick.take();
        let held = e.held.take();
        // (A tab or a button is found again where it was: `on`.)
        self.carry = None;
        // The row's place of before.
        if let Some(Held::Row(title)) = held {
            let f = cx.views.store.feed(&FeedKey::Section(Section::Home));
            let titles: Vec<&str> = f.map(|f| f.shelves.iter().map(|r| r.title.as_str()).collect()).unwrap_or_default();
            if let Some(r) = layout::rows(&titles, before.home_rows(), true).iter().position(|r| titles[r.at] == title) {
                e.at = Piece::Row(r);
                e.last_row = r;
            }
        }
        if let Some(tool) = picked {
            e.at = tool.piece();
        }
        self.focus_req.set(Some(e.at.elem()));
        self.sliding = true;
        self.edit_try(fx, move |s| before.put(s));
    }

    /// An arrow with something in hand.
    pub(super) fn edit_carry(&mut self, dir: Dir, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let edge = layout::edge();
        let step = if matches!(dir, Dir::Left | Dir::Up) { -1 } else { 1 };
        let across = matches!(dir, Dir::Left | Dir::Right);
        match self.edit.as_ref().and_then(|e| e.held.clone()) {
            Some(Held::Bar) => {
                let to = match dir {
                    Dir::Up => Edge::Top,
                    Dir::Down => Edge::Bottom,
                    Dir::Left => Edge::Left,
                    Dir::Right => Edge::Right,
                };
                if to != edge {
                    self.edit_try(fx, move |s| s.bar_edge = to.name().into());
                }
            }
            Some(Held::Tab | Held::Button) if across != edge.upright() => {
                if let Some(c) = &mut self.carry {
                    if c.step(step) {
                        let from = self.carried_from(&self.edit_items(cx)).unwrap_or(0);
                        let at = from + self.carry.as_ref().map_or(0, Carry::at);
                        self.edit_go(Piece::Bar(at), cx, fx);
                    }
                }
            }
            Some(Held::Row(title)) => {
                let shown = self.edit_titles(cx);
                if across {
                    self.edit_try(fx, move |s| layout::size_row(&mut s.home_rows, &shown, &title, step));
                } else if let Some(i) = shown.iter().position(|t| *t == title) {
                    let mut after = shown.clone();
                    let to = i as i32 + step;
                    if to >= 0 && (to as usize) < after.len() {
                        after.swap(i, to as usize);
                        self.edit_try(fx, move |s| layout::move_row(&mut s.home_rows, &shown, &title, step));
                    }
                }
            }
            Some(Held::Clock) => self.edit_try(fx, move |s| layout::step_clock(s, edge, step)),
            _ => {}
        }
    }

    /// What the screen does with an event while it is edited; `None`: nothing of its own.
    pub(super) fn edit_step(&mut self, ev: &ScreenEvent<YtHost>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Option<Handled> {
        // The row in hand is where the settings have it by now; another account or a reloaded page
        // can have fewer pieces.
        self.edit_settle(cx);
        match ev {
            // Another page came over it (a phone started a video).
            ScreenEvent::Cover => {
                self.edit_end(cx, fx);
                None
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key, edge, sym, wcode, .. }, .. }) => {
                let dir = match key {
                    Key::Left => Some(Dir::Left),
                    Key::Right => Some(Dir::Right),
                    Key::Up => Some(Dir::Up),
                    Key::Down => Some(Dir::Down),
                    _ => None,
                };
                // (The wheel and a pointer resting at the screen's edge send arrows without a code.)
                let real = *sym != 0 || *wcode != 0;
                match (dir, key, edge) {
                    (Some(d), _, Press::Down | Press::Repeat) if real => {
                        let e = self.edit.as_ref()?;
                        if let Some(tool) = e.pick {
                            let n = tool.choices(&cx.views.store.settings).0.len();
                            if let (Piece::Choice(i), Dir::Left | Dir::Right) = (e.at, d) {
                                let to = if d == Dir::Left { i.checked_sub(1) } else { Some(i + 1).filter(|i| *i < n) };
                                if let Some(to) = to {
                                    self.edit_choose(to, cx, fx);
                                }
                            }
                        } else if e.held.is_some() {
                            // The bar flies on a press of its own.
                            if *edge == Press::Down || e.held != Some(Held::Bar) {
                                self.edit_carry(d, cx, fx);
                            }
                        } else if let Some(to) = self.edit_next(d, cx) {
                            self.edit_go(to, cx, fx);
                        }
                    }
                    (_, Key::Ok, Press::Down) => self.edit_ok(cx, fx),
                    (_, Key::Back, Press::Down) => {
                        if self.edit.as_ref()?.before.is_some() {
                            self.edit_put_back(cx, fx);
                        } else {
                            self.edit_end(cx, fx);
                        }
                    }
                    (Some(_), ..) | (_, Key::Ok | Key::Back, _) => {}
                    _ => return Some(Handled::No),
                }
                Some(Handled::Yes)
            }
            ScreenEvent::PressCommit(_) | ScreenEvent::Activate(_) => {
                let e = match ev {
                    ScreenEvent::Activate(e) => Some(*e),
                    _ => cx.focus.current.map(|k| k.elem),
                };
                let piece = e.and_then(Piece::of);
                let (busy, picking) = self.edit.as_ref().map(|e| (e.held.is_some(), e.pick.is_some()))?;
                match piece {
                    Some(Piece::Choice(i)) if picking => {
                        self.edit_choose(i, cx, fx);
                        self.edit_ok(cx, fx);
                    }
                    // A click anywhere drops what is in hand.
                    _ if busy || picking => self.edit_ok(cx, fx),
                    Some(p) => {
                        self.edit_go(p, cx, fx);
                        self.edit_ok(cx, fx);
                    }
                    None => {}
                }
                Some(Handled::Yes)
            }
            ScreenEvent::FocusMoved { to, by, .. } => {
                let free = self.edit.as_ref().is_some_and(|e| e.held.is_none() && e.pick.is_none());
                if let (true, plx_machine::machine::By::Pointer, Some(p)) = (free, by, Piece::of(to.elem)) {
                    if let Some(e) = &mut self.edit {
                        e.at = p;
                    }
                    fx.invalidate(Provenance::Input);
                }
                Some(Handled::Yes)
            }
            ScreenEvent::PressHold(_) | ScreenEvent::Timer(T_NAV) => Some(Handled::Yes),
            _ => None,
        }
    }

    /// The pointer picks up the piece drawn as `e`, with nothing else in hand.
    pub(super) fn edit_pick(&mut self, e: u32, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> bool {
        let Some(piece @ (Piece::Bar(_) | Piece::Row(_) | Piece::Clock)) = Piece::of(e) else { return false };
        if self.edit.as_ref().is_none_or(|e| e.held.is_some() || e.pick.is_some()) {
            return false;
        }
        self.edit_go(piece, cx, fx);
        self.edit_ok(cx, fx);
        self.edit_held().is_some()
    }

    pub(super) fn edit_held(&self) -> Option<Held> {
        self.edit.as_ref()?.held.clone()
    }

    /// Where the rows are on the screen, and which of them the arrows are on.
    pub(super) fn edit_row_spans(&self) -> Option<(&[(f32, f32)], usize)> {
        let e = self.edit.as_ref()?;
        let Piece::Row(at) = e.at else { return None };
        Some((&e.row_spans, at))
    }

    fn edit_choose(&mut self, to: usize, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(tool) = self.edit.as_ref().and_then(|e| e.pick) else { return };
        let Some(name) = tool.choices(&cx.views.store.settings).0.get(to).cloned() else { return };
        // (Another layout: the bar and all on it go to its places.)
        self.sliding |= tool == Tool::Layout;
        self.edit_try(fx, move |s| match tool {
            Tool::Layout => layout::switch(s, &name),
            Tool::Look => s.look = name,
            _ => s.motion = name,
        });
        self.edit_go(Piece::Choice(to), cx, fx);
    }

    /// What the arrows are on is where the settings have it by now: a row in hand went on, a tab
    /// was dropped, the bar or the page has fewer pieces (another account).
    pub(super) fn edit_settle(&mut self, cx: &Cx<'_, YtHost>) {
        let rows = self.edit_rows(cx);
        let items = self.edit_items(cx);
        let Some(e) = &self.edit else { return };
        let to = match (e.at, &e.held) {
            (Piece::Row(_), _) if rows.is_empty() => Piece::Bar(0),
            (Piece::Row(r), Some(Held::Row(t))) => Piece::Row(rows.iter().position(|x| self.row_title(x.at, cx) == *t).unwrap_or(r.min(rows.len() - 1))),
            (Piece::Row(r), _) => Piece::Row(r.min(rows.len() - 1)),
            (Piece::Bar(i), _) => {
                let on = e.on.as_ref().and_then(|on| items.iter().position(|x| x == on));
                Piece::Bar(on.unwrap_or(i.min(items.len() - 1)))
            }
            (at, _) => at,
        };
        let row = rows.get(if let Piece::Row(r) = to { r } else { e.last_row }).copied();
        let Some(e) = &mut self.edit else { return };
        if to != e.at {
            e.at = to;
            self.focus_req.set(Some(to.elem()));
        }
        match to {
            Piece::Row(r) => e.last_row = r,
            Piece::Bar(i) => e.last_bar = i,
            _ => {}
        }
        // (Under the pointer the page stays, but for a row taken to its end.)
        if let (Piece::Row(_), Some(row), true) = (to, row, self.drag_scrolls()) {
            self.edit_scroll(row, cx);
        }
    }

    /// The focus while the screen is edited: always one of its pieces.
    pub(super) fn edit_reconcile(&self, want: FocusKey<u32>) -> FocusKey<u32> {
        match &self.edit {
            Some(e) if Piece::of(want.elem).is_none() => self.edit_key(e.at),
            _ => want,
        }
    }

    // ---------- drawing ----------

    /// The page's painter: a little smaller while it is edited, and on its way when the bar's edge
    /// changes, from where the cards were for the bar's old place.
    pub(super) fn page_painter(&mut self, p: plx_ui::Painter) -> plx_ui::Painter {
        let edge = layout::edge();
        let goal = if self.edit.is_some() { shrunk(edge) } else { [1.0, 0.0, 0.0] };
        if self.page_edge != edge {
            let (old, new) = (self.page_edge.page(), edge.page());
            self.page_edge = edge;
            let [s, x, y] = self.page_at;
            let r = old.width() / new.width();
            self.page_way = motion::Follow::from([s * r, x + s * (old.left - new.left * r), y + s * (old.rows_top - new.rows_top * r)]);
        }
        self.page_at = self.page_way.step(goal, 0.0005, false);
        if self.page_at == [1.0, 0.0, 0.0] { p } else { p.zoomed(about(self.page_at)) }
    }

    /// The rows while they are edited, with the frame of the one under the arrows.
    pub(super) fn draw_edit_rows(&mut self, f: &mut DrawFrame<'_, '_, YtHost>, p: plx_ui::Painter) {
        let cx = f.cx;
        let rects: Vec<(usize, Rect, bool)> = self
            .rows
            .order(cx)
            .into_iter()
            .filter_map(|r| self.stack.section_rect(&self.rows, cx, self.rows.key_of(cx, r)).map(|rect| (r.at, rect, r.hidden)))
            .collect();
        let page = layout::edge().page();
        // (The next row's title begins right under the captions.)
        let frame = |r: Rect| Rect::new(page.left - 26.0, r.y - 8.0, page.width() + 52.0, r.h - 6.0);
        let Some(e) = &mut self.edit else { return };
        let on = if let Piece::Row(i) = e.at { rects.get(i).copied() } else { None };
        let held = matches!(e.held, Some(Held::Row(_)));
        let _moving = e.slots.step(p, &rects, self.stack.scroll());
        e.row_spans = rects.iter().map(|(_, r, _)| p.to_screen(*r).0).map(|r| (r.y, r.h)).collect();
        // The frame lies on the page, so it scrolls with it and only glides from row to row.
        let scroll = self.stack.scroll();
        let lens = e.frame.step(on.map(|(_, r, _)| { let r = frame(r); Rect::new(r.x, r.y + scroll, r.w, r.h) }));
        if let Some(r) = lens {
            let r = Rect::new(r.x, r.y - scroll, r.w, r.h);
            ui::fill(p, Rect::new(r.x - 5.0, r.y - 5.0, r.w + 10.0, r.h + 10.0), 35.0, ui::WHITE);
            {
                let _raw = looks::raw();
                ui::fill(p, r, 30.0, ui::bg_under(p, r));
            }
            ui::fill(p, r, 30.0, [1.0, 1.0, 1.0, if held { 0.20 } else { 0.07 }]);
        }
        // A frame of its own: no card on it can be pressed.
        let mut quiet = DrawFrame::new(cx, p);
        ui::reset_focused_caption();
        Part::draw(&mut self.stack.view(&self.rows), &mut quiet, Rect::new(0.0, 0.0, 1920.0, 1080.0));
        ui::reset_focused_caption();
        let was = std::mem::replace(&mut f.painter, p);
        for (i, (_, r, _)) in rects.iter().enumerate() {
            if r.y < 1300.0 && r.y + r.h > -200.0 {
                ui::stop(f, self.edit_key(Piece::Row(i)), frame(*r), Rect::new(-2000.0, -2000.0, 6000.0, 6000.0));
            }
        }
        f.painter = was;
    }

    /// What the arrows and OK do now.
    fn edit_hint(&self, cx: &Cx<'_, YtHost>) -> &'static str {
        let Some(e) = &self.edit else { return "" };
        let upright = layout::edge().upright();
        let away = self.carry.as_ref().is_some_and(Carry::away);
        match (&e.held, e.pick, e.at) {
            (Some(Held::Tab), ..) if self.dragging() && away => "Let go to put it away under More.",
            (Some(Held::Button), ..) if self.dragging() && away && self.lifted != Some(NavItem::Settings) => "Let go to hide it.",
            (Some(Held::Bar), ..) if self.dragging() => "Drag it to the edge it should stand on.",
            (Some(_), ..) if self.dragging() => "Let go to drop it here.",
            (_, Some(Tool::Layout), _) => "Left and Right switch to it. What you change next is changed in that layout. OK keeps it, Back returns.",
            (_, Some(_), _) => "Left and Right try it on. OK keeps it, Back puts the old one back.",
            (Some(Held::Bar), ..) => "Press the way the bar should go. OK drops it, Back puts it back.",
            (Some(Held::Tab), ..) if away => "Under More. OK leaves it there, Back puts it back.",
            (Some(Held::Tab), ..) if upright => "Up and Down move the tab, past More puts it away. OK drops it.",
            (Some(Held::Tab), ..) => "Left and Right move the tab, past More puts it away. OK drops it.",
            (Some(Held::Button), ..) if away => "Hidden. OK leaves it so, Back puts it back.",
            (Some(Held::Button), ..) if self.lifted == Some(NavItem::Settings) => "The arrows move it. Settings always stays on the bar.",
            (Some(Held::Button), ..) if upright => "Up and Down move the button, past the mark hides it. OK drops it.",
            (Some(Held::Button), ..) => "Left and Right move the button, past the mark hides it. OK drops it.",
            (Some(Held::Row(_)), ..) => "Up and Down move the row. Right makes it bigger, Left smaller, then hides it. OK drops it.",
            (Some(Held::Clock), ..) if cx.views.store.settings.clock_on_pages => "The arrows move the clock, past its last corner it is hidden. OK drops it.",
            (Some(Held::Clock), ..) => "The clock is hidden. An arrow back brings it out. OK drops it.",
            (_, _, Piece::Bar(0)) => "OK picks up the whole bar. Back leaves editing.",
            (_, _, Piece::Row(_)) => "OK picks up this row. Back leaves editing.",
            (_, _, Piece::Tool(_)) => "OK chooses. Back leaves editing.",
            _ => "OK picks this up. Back leaves editing.",
        }
    }

    /// All that lies over the page and the bar while they are edited.
    pub(super) fn draw_edit(&mut self, f: &mut DrawFrame<'_, '_, YtHost>) {
        let (p, cx, m) = (f.painter, f.cx, f.measure);
        let edge = layout::edge();
        let s = &cx.views.store.settings;
        let hint = crate::i18n::tr(self.edit_hint(cx));
        let clock = common::clock_rect(cx, layout::corner(edge, &s.clock_corner));
        let undo = layout::can_undo(s);
        let entry = self.entry;
        let Some(e) = &mut self.edit else { return };
        let key = |piece: Piece| FocusKey { entry, elem: piece.elem() };
        let y = strip_y(edge);

        // The clock, faint where it would be when it is hidden.
        let (on, held) = (e.at == Piece::Clock, e.held == Some(Held::Clock));
        if on {
            let r = Rect::new(clock.x - 6.0, clock.y - 6.0, clock.w + 12.0, clock.h + 12.0);
            ui::fill(p, r, r.h / 2.0, [1.0, 1.0, 1.0, if held { 1.0 } else { 0.75 }]);
        }
        common::clock_line(p.alpha(if s.clock_on_pages { 1.0 } else { 0.45 }), cx, clock);
        ui::stop(f, key(Piece::Clock), clock, Rect::FULL);

        // Where the bar in hand can go.
        if e.held == Some(Held::Bar) {
            for (at, r) in [
                (Edge::Top, Rect::new(460.0, 26.0, 1000.0, 78.0)),
                (Edge::Bottom, Rect::new(460.0, 976.0, 1000.0, 78.0)),
                (Edge::Left, Rect::new(26.0, 240.0, 78.0, 600.0)),
                (Edge::Right, Rect::new(1816.0, 240.0, 78.0, 600.0)),
            ] {
                if at != edge {
                    ui::fill(p, r, 39.0, [1.0, 1.0, 1.0, 0.13]);
                }
            }
        }

        // The strip. It makes room for what is in hand: the line about it stands there then.
        let k = e.tools.step([e.held.is_none() as u8 as f32], 0.01, true)[0];
        let way = if edge == Edge::Bottom { -120.0 } else { 120.0 };
        if k > 0.0 {
            let p = p.translate(0.0, way * (1.0 - k)).alpha(k.min(1.0));
            let widths: Vec<f32> = TOOLS.iter().map(|t| glass::pill_w(m, true, crate::i18n::tr(t.1))).collect();
            let w = widths.iter().sum::<f32>() + 16.0 + 6.0 * (TOOLS.len() - 1) as f32;
            let strip = Rect::new(960.0 - w / 2.0, y, w, STRIP_H);
            glass::panel(p, strip, STRIP_H / 2.0);
            let mut x = strip.x + 8.0;
            let cells: Vec<Rect> = widths
                .iter()
                .map(|w| {
                    let r = Rect::new(x, y + 8.0, *w, STRIP_H - 16.0);
                    x += w + 6.0;
                    r
                })
                .collect();
            // (A look shows itself in a round sample before its name.)
            const SAMPLE: f32 = 34.0;
            let choices: Vec<(Rect, String)> = if let Some(tool) = e.pick {
                let names = tool.choices(s).0;
                let more = if tool == Tool::Look { SAMPLE + 6.0 } else { 0.0 };
                let widths: Vec<f32> = names.iter().map(|n| glass::pill_w(m, false, crate::i18n::tr(tool.name_of(n))) + more).collect();
                let w = widths.iter().sum::<f32>() + 16.0;
                let cy = if edge == Edge::Bottom { y + STRIP_H + 14.0 } else { y - STRIP_H - 14.0 };
                glass::panel(p, Rect::new(960.0 - w / 2.0, cy, w, STRIP_H), STRIP_H / 2.0);
                let mut x = 960.0 - w / 2.0 + 8.0;
                names
                    .into_iter()
                    .zip(widths)
                    .map(|(n, w)| {
                        let r = Rect::new(x, cy + 8.0, w, STRIP_H - 16.0);
                        x += w;
                        (r, n)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let (group, to) = match e.at {
                Piece::Tool(i) => (0, cells.get(i).copied()),
                Piece::Choice(i) => (1, choices.get(i).map(|c| c.0)),
                _ => (0, None),
            };
            let lens = e.lens.step_in(group, to);
            if let Some(l) = lens {
                glass::lens(p, l, l.h / 2.0);
            }
            for (i, ((tool, name, icon), r)) in TOOLS.iter().zip(&cells).enumerate() {
                let look = Look { focused: motion::under(lens, *r), off: *tool == Tool::Undo && !undo, on: false, filled: false };
                glass::pill(p, m, *r, Some(*icon), crate::i18n::tr(name), look, false);
                if e.held.is_none() && e.pick.is_none() {
                    ui::stop(f, key(Piece::Tool(i)), *r, Rect::FULL);
                }
            }
            for (i, (r, name)) in choices.iter().enumerate() {
                let look = Look { focused: motion::under(lens, *r), ..Default::default() };
                let tool = e.pick.unwrap_or(Tool::Motion);
                let mut words = *r;
                if tool == Tool::Look {
                    looks::swatch(p, name, Rect::new(r.x + 16.0, r.y + (r.h - SAMPLE) / 2.0, SAMPLE, SAMPLE));
                    words = Rect::new(r.x + SAMPLE + 6.0, r.y, r.w - SAMPLE - 6.0, r.h);
                }
                glass::pill(p, m, words, None, crate::i18n::tr(tool.name_of(name)), look, false);
                ui::stop(f, key(Piece::Choice(i)), *r, Rect::FULL);
            }
        }

        let w = ui::text_width(m, hint, 25, true) + 64.0;
        let second = e.pick.is_some();
        let hy = hint_y(edge, second);
        let rest = y + 9.0;
        let r = Rect::new(960.0 - w / 2.0, rest + (hy - rest) * k.clamp(0.0, 1.0), w, 60.0);
        glass::panel(p, r, 30.0);
        ui::text_raw(p, hint, r.x + 32.0, r.y + 14.0, 25, ui::WHITE, ui::ALIGN_LEFT, true);
    }
}

/// The arrows stop at it, and OK picks it up.
fn pickable(i: &NavItem) -> bool {
    !matches!(i, NavItem::More | NavItem::HiddenMark)
}

fn e_near_end(at: Piece, rows: usize) -> bool {
    matches!(at, Piece::Row(r) if r + 3 >= rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_piece_is_found_again_by_its_element() {
        for p in [Piece::Bar(0), Piece::Bar(25), Piece::Row(140), Piece::Clock, Piece::Tool(3), Piece::Choice(2)] {
            assert_eq!(Piece::of(p.elem()), Some(p));
        }
        assert_eq!(Piece::of(NAV_BASE + 3), None);
        assert_eq!(Piece::of(12), None);
    }

    #[test]
    fn a_page_stands_where_it_is_put() {
        for at in [[0.88, 115.0, 26.0], [1.05, -90.0, 40.0], [1.0, 0.0, 94.0]] {
            let r = about(at).map(Rect::new(0.0, 0.0, 1000.0, 1000.0));
            assert!((r.x - at[1]).abs() < 0.1 && (r.y - at[2]).abs() < 0.1 && (r.w - 1000.0 * at[0]).abs() < 2.1, "{r:?}");
        }
    }

    #[test]
    fn the_smaller_page_leaves_room_for_the_bar_and_the_strip() {
        for (edge, left, right) in [(Edge::Top, 64.0, 1856.0), (Edge::Bottom, 64.0, 1856.0), (Edge::Left, 340.0, 1880.0), (Edge::Right, 40.0, 1580.0)] {
            let ([s, x, _], page) = (shrunk(edge), edge.page());
            let (a, b) = (x + s * page.left, x + s * (1920.0 - page.right));
            assert!(a >= left && b <= right, "{edge:?}: {a} to {b}");
        }
    }
}
