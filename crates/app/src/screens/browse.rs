//! The root screen: the selected section's cards under a floating bar of glass. The bar holds the
//! tabs in its middle pill and search, notifications, the account and settings in a second one at
//! the right. Up from the first row (or BACK) goes to the bar; resting on a tab switches to it
//! (`NAV_SETTLE_MS`), so Down goes straight into its cards; OK on it reloads it. Holding OK on a
//! tab lifts it off the bar with its menu under it: Left and Right carry it along the bar, OK drops
//! it and BACK takes it back (`tabs.rs`). Holding OK on a card opens its menu; the grid pages in more
//! cards as you scroll. The sections that are not tabs are in the "More" sheet.
//!
//! The bar can stand on any edge of the screen (`browse/bar.rs`), Home's rows in any order
//! (`browse/rows.rs`), and all of it is arranged in place (`browse/edit.rs`).

mod bar;
mod drag;
pub mod edit;
mod rows;

use super::common;
use crate::host::{YtArg, YtFx, YtHost, YtMsg};
use crate::store::{FeedKey, Section};
use crate::glass::{self, Look};
use crate::layout::{self, Edge};
use crate::motion;
use crate::tabs::Carry;
use crate::ui::{self, icon, CardsSrc};
use plx_machine::machine::{Canon, Cx, Effects, EntryId, FocusKey, Fx, GroupId, Handled, LogicalState, Machine, NavOp, ScreenEvent};
use plx_ui::cards::{CardEvent, Grid, GridSpec, Stack, StackEvent};
use plx_ui::screen::Part;
use plx_ui::frame::Budget;
use plx_ui::screen::{At, Dir, DrawFrame, Focusable, GroupSpec, Placed, RenderStrategy, Screen, Step};
use plx_ui::Rect;
use std::borrow::Cow;
use std::collections::HashMap;

pub use bar::{draw_lifted, sheet_at, take_held_at};
use rows::Rows;

/// The grid keeps its scroll while focus is on the bar: BACK from a list scrolled down
/// (Notifications, Channels...) must not send the list to its top and back again.
fn spec(shorts: bool) -> GridSpec {
    let (n, page) = (ui::card_cols(), layout::edge().page());
    let (cols, style) = if shorts { (ui::short_cols(n), ui::short_style(n, page.width(), 40.0)) } else { (n, ui::card_style(n, page.width(), 40.0)) };
    GridSpec { home_when_unfocused: false, foot: page.foot, ..GridSpec::new(page.grid_top, page.line).columns(cols, style, page.left) }
}

/// The rows of a page of them.
fn stack(entry: EntryId) -> Stack<usize> {
    Stack::new(entry).foot(layout::edge().page().foot)
}
const G_NAV: GroupId = GroupId(1);
const G_GRID: GroupId = GroupId(2);
const G_EDIT: GroupId = GroupId(3);
const NAV_BASE: u32 = 0x4000_0000;
const T_BACK: plx_machine::machine::TimerId = plx_machine::machine::TimerId(32);
/// The section picked in the "More" sheet, taken by the next event this screen gets.
static PICKED: std::sync::Mutex<Option<Section>> = std::sync::Mutex::new(None);

/// Shows `s` on the root screen once the sheet over it is gone.
pub fn pick(s: Section) {
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
}

/// What the held tab's menu asks for, taken by the next event this screen gets: the tab is to be
/// carried, by so many places at once (-1, 0, 1).
static CARRY: std::sync::Mutex<Option<i32>> = std::sync::Mutex::new(None);

pub fn carry(dir: i32) {
    *CARRY.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
}

/// The keys of the tabs on the bar, in order, without "More".
pub fn tab_keys(store: &crate::store::Store) -> Vec<String> {
    let s = &store.settings;
    // A YouTube Kids profile: no pinned pages or channel groups (they load as signed out, not
    // through YouTube Kids).
    let account = store.account_id();
    let pins: Vec<&str> = s
        .pinned
        .iter()
        .map(|p| p.1.as_str())
        .filter(|id| !store.kids && s.pin_shown_for(id, &account) && (!crate::approved::on(s) || crate::approved::contains(&s.approved_channels, id)))
        .collect();
    // The inbox has the bell.
    let can = |k: &str| Section::from_key(k).is_some_and(|x| x != Section::Notifications && x.allowed(store.signed_in, crate::approved::child(s), store.kids));
    crate::tabs::on_bar(&s.sections, &pins, can)
}

/// The sections that can be opened but are not tabs, for the "More" sheet.
pub fn untabbed(cx: &Cx<'_, YtHost>) -> Vec<Section> {
    let s = &cx.views.store.settings;
    let can = |x: &Section| x.allowed(cx.views.store.signed_in, crate::approved::child(s), cx.views.store.kids);
    Section::ALL.iter().copied().filter(|x| *x != Section::Notifications && can(x) && !s.sections.iter().any(|k| k == x.key())).collect()
}

const T_NAV: plx_machine::machine::TimerId = plx_machine::machine::TimerId(33);
/// How long the focus rests on a tab before it is switched to: moving along the bar with the keys loads only the section stopped at.
const NAV_SETTLE_MS: u32 = 250;
/// A Left / Right key last seen this recently is still held (the remote repeats a held key about
/// every 100 ms after the first half second).
const HELD_KEY_MS: u32 = 700;
/// A second BACK on Home's tab within this time leaves the app.
const BACK_TWICE_MS: u32 = 3000;

/// The icon of a section.
pub fn section_icon(s: Section) -> ui::icon::Kind {
    use ui::icon::Kind as K;
    match s {
        Section::Home => K::Home,
        Section::Subscriptions => K::Subs,
        Section::Channels => K::Users,
        Section::History => K::History,
        Section::Library => K::Library,
        Section::Music => K::Music,
        Section::Gaming => K::Gamepad,
        Section::News => K::News,
        Section::Podcasts => K::Mic,
        Section::Live => K::Live,
        Section::Movies => K::Film,
        Section::Sports => K::Trophy,
        Section::Notifications => K::Bell,
        Section::Shorts => K::Shorts,
        Section::MyVideos => K::User,
        Section::Downloads => K::Download,
        Section::Kids => K::Star,
    }
}

/// What stands on the bar: Search (an icon before the tabs, one step from Home), the tabs, then
/// the round buttons at its right.
#[derive(Clone, Debug, PartialEq)]
enum NavItem {
    Section(Section),
    /// A pinned channel or playlist: (title, browse id, params).
    Pinned(String, String, Option<String>),
    /// The sheet of everything that is not a tab.
    More,
    /// "Play next", while videos are queued.
    Queue,
    Search,
    Bell,
    /// While Home and Subscriptions are narrowed to a length of video.
    Length,
    Account,
    Settings,
    /// "What's new", from an update until it is opened (or the app is closed).
    News,
    /// While the bar is edited: what moves all of it, and the mark the hidden buttons stand after.
    Grip,
    HiddenMark,
}

impl NavItem {
    fn is_tab(&self) -> bool {
        matches!(self, NavItem::Section(_) | NavItem::Pinned(..) | NavItem::More)
    }

    /// Its name in the order of the tabs (`tabs.rs`) or of the round buttons (`layout.rs`).
    fn key(&self) -> String {
        match self {
            // (The inbox as a section is not the bell, nor both on the bar.)
            NavItem::Section(s) => s.key().into(),
            NavItem::Pinned(_, id, _) => crate::tabs::pin_key(id),
            NavItem::More => "more".into(),
            NavItem::Queue => "queue".into(),
            NavItem::Search => "search".into(),
            NavItem::Bell => layout::BELL.into(),
            NavItem::Length => "length".into(),
            NavItem::Account => layout::ACCOUNT.into(),
            NavItem::Settings => layout::GEAR.into(),
            NavItem::News => "news".into(),
            NavItem::Grip => "grip".into(),
            NavItem::HiddenMark => "hidden".into(),
        }
    }

    /// One of `layout::BUTTONS`.
    fn button(key: &str) -> NavItem {
        match key {
            layout::BELL => NavItem::Bell,
            layout::ACCOUNT => NavItem::Account,
            _ => NavItem::Settings,
        }
    }
}

struct State(String);
impl LogicalState for State {
    fn write(&self, c: &mut Canon) {
        c.str(&self.0);
    }
    fn probe(&self, out: &mut String) {
        out.push_str(&self.0);
    }
}

pub struct BrowseScreen {
    entry: EntryId,
    grid: Grid,
    stack: Stack<usize>,
    rows: Rows,
    section: Section,
    /// A pinned channel / playlist shown in place of the section (its tab): its feed and title.
    /// OK on the tab opens its own page.
    shown: Option<(FeedKey, String)>,
    /// The lens on the bar, gliding to its cell (left, top, width, how white), and the clock it
    /// was last stepped at.
    lens: Option<[plx_ui::Spring; 4]>,
    lens_ms: u32,
    /// The lens is in the right pill (bell, account, settings), not among the tabs.
    lens_right: bool,
    /// Last BACK on Home's tab (a second one soon after exits).
    back_at: u32,
    exit_armed: bool,
    /// When a Left or Right key was last seen held (0 when released): a held key walks the
    /// bar without switching, and the tab is switched to once it is let go (#37).
    nav_key_ms: u32,
    /// The bar was asked for (Up from the first row, BACK, the pointer): focus may stay there.
    nav_open: std::cell::Cell<bool>,
    /// A focus move the screen asks for (taken by the next `reconcile`).
    focus_req: std::cell::Cell<Option<u32>>,
    /// The card focus was last on (where Down from the bar returns it).
    content_last: std::cell::Cell<u32>,
    state: State,
    /// Cards per row the grid / rows were built for.
    cols: usize,
    /// The section's rows when another screen covered this one (`Feed::gen`): rows rebuilt
    /// meanwhile (the Library's "On this TV" row after a change) are scrolled to again.
    covered_gen: u32,
    /// Frames left in which the focused row is revealed again (see `Uncover`).
    reveal_ticks: u8,
    /// The last `Store::subs_seek` request handled ("Remember position in Subscriptions", #38).
    subs_seek_seen: u32,
    /// `Store::groups_rev` this screen last saw.
    groups_rev_seen: u32,
    /// The cards coming in, and the tab they take the place of on its way out.
    arrival: motion::Arrival,
    leaving: Option<Leaving>,
    /// The tab whose menu is up: off the bar already.
    held: Option<NavItem>,
    /// The tab on its way along the bar.
    carry: Option<Carry<NavItem>>,
    /// The tab drawn lifted (until it is back on the bar), and how far it is.
    lifted: Option<NavItem>,
    lift: motion::Follow<1>,
    /// Items before the tabs (Search), when the tab was last carried.
    lead: std::cell::Cell<usize>,
    /// The tabs and their pill on the way to their places, by their keys, while they are being put
    /// in order; where they were drawn last, for the way's beginning.
    slots: HashMap<String, motion::Follow<4>>,
    sliding: bool,
    drawn: HashMap<String, Rect>,
    /// The edge the bar was drawn on last, and its way to another one.
    bar_edge: Edge,
    flight: Option<bar::Flight>,
    /// How far the strip down a side is open.
    opening: motion::Follow<1>,
    open_k: f32,
    /// The screen is being edited.
    edit: Option<edit::Edit>,
    /// The pointer's button is down, or was.
    grab: Option<drag::Grab>,
    /// The page: the edge it was laid out for and the one it was drawn for, its scale and corner
    /// (smaller while it is edited), and their way.
    laid: Edge,
    page_edge: Edge,
    page_at: [f32; 3],
    page_way: motion::Follow<3>,
}

/// The page of the tab just left.
struct Leaving {
    grid: Grid,
    stack: Stack<usize>,
    rows: Rows,
    /// The new tab is to its right.
    right: bool,
    clock: motion::Clock,
}

/// The tabs, without "More".
fn tabs_of(store: &crate::store::Store) -> Vec<NavItem> {
    tab_keys(store)
        .iter()
        .filter_map(|k| match crate::tabs::pinned_id(k) {
            Some(id) => store.settings.pinned.iter().find(|p| p.1 == id).map(|(t, id, p)| NavItem::Pinned(t.clone(), id.clone(), p.clone())),
            None => Section::from_key(k).map(NavItem::Section),
        })
        .collect()
}

fn nav_items(cx: &Cx<'_, YtHost>) -> Vec<NavItem> {
    let store = &cx.views.store;
    let s = &store.settings;
    let mut v: Vec<NavItem> = Vec::new();
    if !s.child_mode {
        v.push(NavItem::Search);
    }
    v.extend(tabs_of(store));
    v.push(NavItem::More);
    if !store.play_next.is_empty() {
        v.push(NavItem::Queue);
    }
    let at = v.len();
    let bell = Section::Notifications.allowed(store.signed_in, crate::approved::child(s), store.kids);
    v.extend(layout::buttons(s).into_iter().filter(|b| layout::button_shown(s, b) && (*b != layout::BELL || bell)).map(NavItem::button));
    if s.video_length != crate::length::ANY {
        // Beside the bell, else before the others.
        let at = v.iter().position(|i| *i == NavItem::Bell).map_or(at, |i| i + 1);
        v.insert(at, NavItem::Length);
    }
    // Last, so the others keep their places when it goes.
    if crate::whats_new::offered() {
        v.push(NavItem::News);
    }
    v
}

/// Where the tabs ("More" the last) stand among the bar's items: the first, and how many.
fn tab_range(items: &[NavItem]) -> (usize, usize) {
    (items.iter().position(NavItem::is_tab).unwrap_or(0), items.iter().filter(|i| i.is_tab()).count())
}

fn nav_index(e: u32, items: &[NavItem]) -> Option<usize> {
    e.checked_sub(NAV_BASE).map(|i| i as usize).filter(|i| *i < items.len())
}

impl BrowseScreen {
    pub fn new(entry: EntryId, cx: &Cx<'_, YtHost>) -> Self {
        let store = &cx.views.store;
        let section = Section::boot(&store.settings.boot_section, &store.settings, store.signed_in, store.kids);
        // "Start in" a pinned page (#86): as if its tab was picked, when it is there.
        let boot = store.settings.boot_pin().map(|p| p.1.as_str());
        let shown = nav_items(cx).iter().find(|i| matches!(i, NavItem::Pinned(_, id, _) if Some(id.as_str()) == boot)).and_then(Self::feed_of);
        let key = shown.as_ref().map_or(FeedKey::Section(section), |s| s.0.clone());
        BrowseScreen {
            entry,
            grid: Grid::new(entry, spec(section == Section::Shorts)),
            cols: ui::card_cols(),
            stack: stack(entry),
            rows: Rows::new(key.clone()),
            section,
            state: State(match &shown {
                Some(_) => format!("{key:?}"),
                None => section.key().into(),
            }),
            shown,
            lens: None,
            lens_ms: 0,
            lens_right: false,
            back_at: 0,
            exit_armed: false,
            nav_key_ms: 0,
            nav_open: std::cell::Cell::new(false),
            focus_req: std::cell::Cell::new(None),
            content_last: std::cell::Cell::new(0),
            covered_gen: 0,
            reveal_ticks: 0,
            subs_seek_seen: store.subs_seek.0,
            groups_rev_seen: store.groups_rev,
            arrival: Default::default(),
            leaving: None,
            held: None,
            carry: None,
            lifted: None,
            lift: Default::default(),
            lead: std::cell::Cell::new(0),
            slots: Default::default(),
            sliding: false,
            drawn: Default::default(),
            bar_edge: layout::edge(),
            flight: None,
            opening: Default::default(),
            open_k: 0.0,
            edit: None,
            grab: None,
            laid: layout::edge(),
            page_edge: layout::edge(),
            page_at: [1.0, 0.0, 0.0],
            page_way: Default::default(),
        }
    }

    /// The bar's items as they stand now: with a tab carried, in the order it has them.
    fn items(&self, cx: &Cx<'_, YtHost>) -> Vec<NavItem> {
        if self.edit.is_some() {
            return self.edit_items(cx);
        }
        let mut v = nav_items(cx);
        if let Some(c) = &self.carry {
            let (lead, n) = tab_range(&v);
            v.splice(lead..lead + n, c.order().iter().cloned());
        }
        v
    }

    /// The tab off the bar, in `items`.
    fn off_bar(&self, items: &[NavItem]) -> Option<usize> {
        match &self.carry {
            Some(c) => self.carried_from(items).map(|from| from + c.at()),
            None => self.held.as_ref().and_then(|h| items.iter().position(|i| i == h)),
        }
    }

    /// The tab whose menu was up goes along the bar.
    fn take_up(&mut self, dir: i32, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let items = nav_items(cx);
        let (lead, n) = tab_range(&items);
        let tabs = items[lead..lead + n].to_vec();
        let Some(at) = self.held.take().and_then(|h| tabs.iter().position(|t| *t == h)) else { return };
        // A pinned page is not under "More", and one section stays on the bar.
        let sections = tabs.iter().filter(|t| matches!(t, NavItem::Section(_))).count();
        let may_leave = matches!(tabs[at], NavItem::Section(_)) && sections > 1;
        let mut c = Carry::lift(tabs, NavItem::More, at, may_leave);
        c.step(dir);
        self.carry = Some(c);
        self.sliding = true;
        self.lead.set(lead);
        self.nav_open.set(true);
        fx.push(Fx::CancelTimer(T_NAV));
        self.follow_carry();
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// The focus stays on the carried tab.
    fn follow_carry(&self) {
        if let Some(c) = &self.carry {
            let lead = self.lead.get();
            self.focus_req.set(Some(NAV_BASE + (lead + c.at()) as u32));
        }
    }

    /// The carried tab stays where it is now.
    fn drop_tab(&mut self, fx: &mut Effects<'_, YtHost>) {
        let Some(c) = self.carry.take() else { return };
        fx.invalidate(plx_machine::present::Provenance::Input);
        let lead = self.lead.get();
        let away = c.away().then(|| c.order()[c.at()].key());
        let at = if away.is_some() { c.kept().len() } else { c.at() };
        self.focus_req.set(Some(NAV_BASE + (lead + at) as u32));
        if away.is_some() {
            // Under "More": nothing of it lands on the bar.
            self.lifted = None;
            self.lift = Default::default();
            fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("Hidden (Settings \u{203A} Home & tabs \u{203A} Tabs brings it back)").to_string())));
        }
        if c.moved() {
            let shown: Vec<String> = c.kept().iter().map(NavItem::key).collect();
            fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| {
                layout::change(s, |s| s.sections = crate::tabs::dropped(&s.sections, &shown, away.as_deref()));
            }))));
        }
    }

    /// The carried tab goes back to where it was.
    fn put_back(&mut self, fx: &mut Effects<'_, YtHost>) {
        if let Some(c) = self.carry.take() {
            self.focus_req.set(Some(NAV_BASE + (self.lead.get() + c.from()) as u32));
            fx.invalidate(plx_machine::present::Provenance::Input);
        }
    }

    /// What a tab being carried does with an event; `None`: nothing of its own.
    fn carry_step(&mut self, ev: &ScreenEvent<YtHost>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Option<Handled> {
        use plx_machine::machine::{Edge, InputEvent, InputKind, Key};
        let (back, on) = if layout::edge().upright() { (Key::Up, Key::Down) } else { (Key::Left, Key::Right) };
        let items = nav_items(cx);
        let (lead, n) = tab_range(&items);
        self.lead.set(lead);
        // Another account, a pin that went: there is another bar now.
        if !self.carry.as_ref()?.fits(&items[lead..lead + n]) {
            self.carry = None;
            self.lifted = None;
            return None;
        }
        match ev {
            // Another page came over it.
            ScreenEvent::Cover => {
                self.put_back(fx);
                None
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key, edge, sym, wcode, .. }, .. }) => {
                // (The wheel and a pointer resting at the screen's edge send arrows without a code.)
                let real = *sym != 0 || *wcode != 0;
                match (key, edge) {
                    (k, Edge::Down | Edge::Repeat) if real && (*k == back || *k == on) => {
                        if self.carry.as_mut()?.step(if *k == back { -1 } else { 1 }) {
                            self.follow_carry();
                            fx.invalidate(plx_machine::present::Provenance::Input);
                        }
                    }
                    (Key::Ok, Edge::Down) => self.drop_tab(fx),
                    (Key::Back, Edge::Down) => self.put_back(fx),
                    (Key::Left | Key::Right | Key::Up | Key::Down | Key::Ok | Key::Back, _) => {}
                    _ => return None,
                }
                Some(Handled::Yes)
            }
            // A click: on a tab's place it goes there, anywhere else it stays where it is.
            ScreenEvent::PressCommit(_) | ScreenEvent::Activate(_) => {
                let e = match ev {
                    ScreenEvent::Activate(e) => Some(*e),
                    _ => cx.focus.current.map(|k| k.elem),
                };
                if let Some(to) = e.and_then(|e| e.checked_sub(NAV_BASE)).and_then(|i| (i as usize).checked_sub(lead)).filter(|i| *i < n) {
                    self.carry.as_mut()?.go(to);
                }
                self.drop_tab(fx);
                Some(Handled::Yes)
            }
            ScreenEvent::PressHold(_) | ScreenEvent::Timer(T_NAV) | ScreenEvent::FocusMoved { .. } => Some(Handled::Yes),
            _ => None,
        }
    }

    fn key(&self) -> FeedKey {
        match &self.shown {
            Some((k, _)) => k.clone(),
            None => FeedKey::Section(self.section),
        }
    }

    /// The Shorts section is on screen: a grid of upright cards.
    fn shorts_page(&self) -> bool {
        self.key() == FeedKey::Section(Section::Shorts)
    }

    /// The bar's item for what is on screen: its tab, or the bell, or "More" for the rest.
    fn is_shown(&self, item: &NavItem) -> bool {
        match (&self.shown, item) {
            (None, NavItem::Section(s)) => *s == self.section,
            (Some((k, _)), NavItem::Pinned(_, id, params)) => *k == FeedKey::browse(id, params.clone()),
            _ => false,
        }
    }

    fn shown_index(&self, items: &[NavItem]) -> usize {
        items
            .iter()
            .position(|i| self.is_shown(i))
            .or_else(|| items.iter().position(|i| *i == if self.section == Section::Notifications { NavItem::Bell } else { NavItem::More }))
            .unwrap_or(0)
    }

    /// The words on a tab. "More" carries the name of the section opened from it.
    fn tab_label(&self, item: &NavItem, cx: &Cx<'_, YtHost>) -> String {
        let s = &cx.views.store.settings;
        match item {
            NavItem::Section(x) => crate::i18n::tr(&x.name(s)).to_string(),
            NavItem::Pinned(t, ..) => t.clone(),
            NavItem::Grip => crate::i18n::tr("Move bar").to_string(),
            NavItem::Search => crate::i18n::tr("Search").to_string(),
            _ if self.edit.is_none() && self.shown.is_none() && self.section != Section::Notifications && !s.sections.iter().any(|k| k == self.section.key()) => {
                crate::i18n::tr(&self.section.name(s)).to_string()
            }
            _ => crate::i18n::tr("More").to_string(),
        }
    }

    fn nav_key(&self, i: usize) -> FocusKey<u32> {
        FocusKey { entry: self.entry, elem: NAV_BASE + i as u32 }
    }

    /// Focus is on the bar because it was asked there.
    fn on_nav(&self, cx: &Cx<'_, YtHost>) -> bool {
        self.nav_open.get() && cx.focus.current.is_some_and(|k| k.entry == self.entry && k.elem >= NAV_BASE)
    }

    /// The card Down from the bar goes to: the one focus left, else the first.
    fn way_down(&self, cx: &Cx<'_, YtHost>) -> Option<u32> {
        let last = self.content_last.get();
        self.src(cx).cards.iter().any(|c| c.elem == last).then_some(last).or_else(|| self.first_card(cx))
    }

    /// The first card of the page, as its rows stand.
    fn first_card(&self, cx: &Cx<'_, YtHost>) -> Option<u32> {
        if self.rows_mode(cx) { self.rows.first_card(cx) } else { self.src(cx).cards.first().map(|c| c.elem) }
    }

    /// Whether card `e` is in the first row of the page, and in the last one there will be.
    fn at_ends(&self, e: u32, cx: &Cx<'_, YtHost>) -> (bool, bool) {
        let Some(f) = cx.views.store.feed(&self.key()) else { return (true, true) };
        let (row, n) = if f.has_rows() {
            let Some(at) = self.rows.place_of(e, cx) else { return (true, false) };
            at
        } else {
            let cols = spec(self.shorts_page()).cols;
            let Some(i) = f.cards.iter().position(|c| c.elem == e) else { return (true, false) };
            (i / cols, f.cards.len().div_ceil(cols))
        };
        (row == 0, row + 1 >= n && f.continuation.is_none())
    }

    /// Whether the row of card `e` has more cards to come.
    fn row_goes_on(&self, e: u32, cx: &Cx<'_, YtHost>) -> bool {
        let Some(f) = cx.views.store.feed(&self.key()) else { return false };
        f.shelves.iter().any(|r| r.continuation.is_some() && f.cards[r.range.clone()].iter().any(|c| c.elem == e))
    }

    /// A pinned item as its tab shows it in place: its feed and title.
    fn feed_of(item: &NavItem) -> Option<(FeedKey, String)> {
        match item {
            NavItem::Pinned(t, id, params) => Some((FeedKey::browse(id, params.clone()), t.clone())),
            _ => None,
        }
    }

    /// New grid and rows for what is now on screen.
    fn relayout(&mut self) {
        self.grid = Grid::new(self.entry, spec(self.shorts_page()));
        self.cols = ui::card_cols();
        self.stack = stack(self.entry);
        self.laid = layout::edge();
        self.stack.anchor(self.edit.is_none());
        self.rows = Rows::new(self.key());
        self.rows.edit = self.edit.is_some();
        // The card focus was on belongs to the page left behind.
        self.content_last.set(0);
    }

    /// The bar went to another edge, or another layout has cards of another size: the page is laid
    /// out for it, where it was scrolled to.
    fn follow_edge(&mut self) {
        if (self.laid, self.cols) == (layout::edge(), ui::card_cols()) {
            return;
        }
        (self.laid, self.cols) = (layout::edge(), ui::card_cols());
        let at = self.grid.scroll();
        self.grid = Grid::new(self.entry, spec(self.shorts_page()));
        self.grid.restore_scroll(at);
        self.stack = std::mem::replace(&mut self.stack, Stack::new(self.entry)).foot(self.laid.page().foot);
    }

    /// [`Self::relayout`] for another tab: the page moves the way the viewer went along the bar,
    /// from the tab at `from`.
    fn slide(&mut self, from: usize, cx: &Cx<'_, YtHost>) {
        let to = self.shown_index(&nav_items(cx));
        let right = (to != from).then_some(to > from);
        let (key, shorts) = (self.key(), self.shorts_page());
        let grid = std::mem::replace(&mut self.grid, Grid::new(self.entry, spec(shorts)));
        let stack = std::mem::replace(&mut self.stack, Stack::new(self.entry));
        let rows = std::mem::replace(&mut self.rows, Rows::new(key));
        self.relayout();
        self.leaving = right.filter(|_| motion::level() != motion::Level::Still).map(|right| Leaving { grid, stack, rows, right, clock: Default::default() });
        self.arrival.switched(right);
    }

    /// The tab just left, on its way out under the one coming in.
    fn draw_leaving(&mut self, f: &mut DrawFrame<'_, '_, YtHost>) {
        let (cx, Some(l)) = (f.cx, &mut self.leaving) else { return };
        let Some(p) = motion::going_out(f.painter, l.right, &mut l.clock, cx.views.now_ms) else {
            self.leaving = None;
            return;
        };
        let Some(feed) = cx.views.store.feed(&l.rows.key) else { return };
        // A frame of its own: nothing on it can be pressed.
        let mut gone = DrawFrame::new(cx, p);
        ui::reset_focused_caption();
        if feed.has_rows() {
            Part::draw(&mut l.stack.view(&l.rows), &mut gone, Rect::new(0.0, 0.0, 1920.0, 1080.0));
        } else if !feed.cards.is_empty() {
            l.grid.draw(&mut gone, p, &CardsSrc { cards: &feed.cards, more: false });
        }
    }

    /// Shows a pinned item in place of the section.
    fn show_feed(&mut self, shown: (FeedKey, String), cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        if self.shown.as_ref().is_some_and(|(k, _)| *k == shown.0) {
            return;
        }
        let from = self.shown_index(&nav_items(cx));
        self.state = State(format!("{:?}", shown.0));
        self.shown = Some(shown);
        self.slide(from, cx);
        if cx.views.store.feed(&self.key()).is_none_or(|f| f.error.is_some()) {
            fx.push(Fx::App(YtFx::Load(self.key())));
        }
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    fn src<'a>(&self, cx: &Cx<'a, YtHost>) -> CardsSrc<'a> {
        let f = cx.views.store.feed(&self.key());
        CardsSrc { cards: f.map(|f| f.cards.as_slice()).unwrap_or(&[]), more: f.is_some_and(|f| f.continuation.is_some()) }
    }

    fn switch(&mut self, section: Section, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        if section == self.section && self.shown.is_none() {
            return;
        }
        let from = self.shown_index(&nav_items(cx));
        self.section = section;
        self.shown = None;
        self.state = State(section.key().into());
        self.slide(from, cx);
        // Not loaded yet, or it failed (the network was down): load it now.
        if cx.views.store.feed(&self.key()).is_none_or(|f| f.error.is_some()) {
            fx.push(Fx::App(YtFx::Load(self.key())));
        }
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// The section on screen cannot be opened any more (signed out, child mode turned on, the inbox
    /// turned off): Home takes its place, as at start, instead of a grid that stays empty.
    fn leave_missing_section(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        if self.shown.is_some() {
            // An unpinned item: back to the section.
            if !nav_items(cx).iter().any(|i| Self::feed_of(i).is_some() && self.is_shown(i)) {
                self.shown = None;
                self.state = State(self.section.key().into());
                self.relayout();
                fx.invalidate(plx_machine::present::Provenance::Lifecycle);
            } else {
                return;
            }
        }
        let store = &cx.views.store;
        let to = Section::boot(self.section.key(), &store.settings, store.signed_in, store.kids);
        if to != self.section {
            self.switch(to, cx, fx);
        }
    }

    fn activate_nav(&mut self, item: &NavItem, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        match item {
            NavItem::Section(s) => {
                self.switch(*s, cx, fx);
                // Reload on explicit OK so the feed can be refreshed.
                fx.push(Fx::App(YtFx::Load(self.key())));
            }
            NavItem::Search => fx.push(Fx::Nav(NavOp::Push(YtArg::Search))),
            NavItem::Pinned(_, id, params) => fx.push(Fx::Nav(NavOp::Push(YtArg::Feed(FeedKey::browse(id, params.clone()))))),
            NavItem::Queue => fx.push(Fx::Nav(NavOp::Push(YtArg::Feed(FeedKey::queue())))),
            NavItem::More => fx.push(Fx::Nav(NavOp::Present(YtArg::MoreSections))),
            NavItem::Bell => {
                self.switch(Section::Notifications, cx, fx);
                fx.push(Fx::App(YtFx::Load(self.key())));
            }
            NavItem::Length => fx.push(Fx::Nav(NavOp::Present(YtArg::SectionMenu(crate::length::MENU.into())))),
            NavItem::News => {
                crate::whats_new::taken();
                fx.push(Fx::Nav(NavOp::Present(YtArg::WhatsNew)));
            }
            NavItem::Settings => {
                let locked = !cx.views.store.settings.settings_pin.is_empty();
                fx.push(Fx::Nav(NavOp::Push(if locked {
                    YtArg::Pin(crate::host::PinPurpose::OpenSettings)
                } else {
                    YtArg::Settings(crate::host::SettingsPage::Root)
                })));
            }
            NavItem::Account => {
                let store = &cx.views.store;
                if store.settings.account_one_press && !store.accounts.is_empty() && super::accounts::switch_to_next(cx, fx) {
                    return;
                }
                // A drop-down of the accounts and Guest (back to one of them, #79); a held OK opens
                // the page that also adds and removes them.
                fx.push(Fx::Nav(match (store.accounts.len(), store.signed_in) {
                    (0, false) => NavOp::Push(YtArg::SignIn),
                    (0, true) => NavOp::Push(YtArg::Accounts),
                    _ => NavOp::Present(YtArg::AccountsSwitch),
                }))
            }
            NavItem::Grip | NavItem::HiddenMark => {}
        }
    }

    /// Subscriptions on screen with "Remember position in Subscriptions" on (#38).
    fn remembers_subs(&self, cx: &Cx<'_, YtHost>) -> bool {
        self.shown.is_none() && self.section == Section::Subscriptions && cx.views.store.settings.remember_subs_position && !self.rows_mode(cx)
    }

    /// The host loaded Subscriptions down to the remembered video: select it, unless the viewer
    /// already moved away from the first video meanwhile.
    fn apply_subs_seek(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let (n, id) = &cx.views.store.subs_seek;
        if *n == self.subs_seek_seen {
            return;
        }
        self.subs_seek_seen = *n;
        if !self.remembers_subs(cx) || self.nav_open.get() {
            return;
        }
        let src = self.src(cx);
        let last = self.content_last.get();
        if last != 0 && src.cards.first().is_some_and(|c| c.elem != last) {
            return;
        }
        if let Some(c) = src.cards.iter().find(|c| c.item.id == *id) {
            self.focus_req.set(Some(c.elem));
            self.content_last.set(c.elem);
            fx.invalidate(plx_machine::present::Provenance::Lifecycle);
        }
    }

    /// Signed out, Channels lists the channels subscribed to on this TV and the local groups'
    /// channels, and Subscriptions shows the former's videos: after a change (a channel subscribed
    /// to or added from a card's menu, a group deleted), those lists load again.
    fn reload_group_channels(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let rev = cx.views.store.groups_rev;
        if rev == self.groups_rev_seen {
            return;
        }
        self.groups_rev_seen = rev;
        for key in [FeedKey::Section(Section::Channels), FeedKey::Section(Section::Subscriptions)] {
            if !cx.views.store.signed_in && cx.views.store.feed(&key).is_some() {
                fx.push(Fx::App(YtFx::Load(key)));
            }
        }
    }

    /// OK (or the Play key) on card `e`: a video plays with its row (or the grid) as what follows,
    /// a "Play next" video from the queue; anything else opens.
    fn open_elem(&self, e: u32, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(card) = cx.views.store.card(e) else { return };
        if self.rows_mode(cx) {
            if let Some(f) = cx.views.store.feed(&self.key()) {
                let row = f.shelves.iter().find(|r| f.cards[r.range.clone()].iter().any(|c| c.elem == e));
                let list = row.map(|r| &f.cards[r.range.clone()]).unwrap_or(&f.cards[..]);
                common::open_card_in(card, list, fx);
            }
            return;
        }
        match card.video_id().filter(|_| self.key().is_queue()) {
            Some(v) => common::play_from_queue(v, fx),
            None => common::open_card_in(card, self.src(cx).cards, fx),
        }
    }

    fn rows_mode(&self, cx: &Cx<'_, YtHost>) -> bool {
        cx.views.store.feed(&self.key()).is_some_and(|f| f.has_rows())
    }

}

impl Machine<YtHost> for BrowseScreen {
    type Ev = ScreenEvent<YtHost>;
    fn step(&mut self, ev: &Self::Ev, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Handled {
        self.follow_edge();
        self.take_asked(cx, fx);
        let asked = CARRY.lock().unwrap_or_else(|e| e.into_inner()).take();
        match asked {
            Some(dir) => self.take_up(dir, cx, fx),
            // Its menu is gone, and the tab was not taken along.
            None if matches!(ev, ScreenEvent::Uncover) => self.held = None,
            None => {}
        }
        if let Some(h) = self.drag_step(ev, cx, fx) {
            return h;
        }
        if self.edit.is_some() {
            if let Some(h) = self.edit_step(ev, cx, fx) {
                return h;
            }
        } else if self.carry.is_some() {
            if let Some(h) = self.carry_step(ev, cx, fx) {
                return h;
            }
        }
        if let Some(a) = common::press_commit_as_activate(ev, cx, |e| e >= NAV_BASE) {
            return self.step(&a, cx, fx);
        }
        // The remote's Play key on a video plays it, as OK does.
        if let Some(e) = common::play_key_card(ev, cx) {
            self.open_elem(e, cx, fx);
            return Handled::Yes;
        }
        let items = self.items(cx);
        self.apply_subs_seek(cx, fx);
        self.reload_group_channels(cx, fx);
        // Picked in the "More" sheet: shown, with the focus in its cards.
        if let Some(s) = PICKED.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.switch(s, cx, fx);
            // Loaded again, as OK on a tab does (a load already under way is not repeated).
            fx.push(Fx::App(YtFx::Load(self.key())));
            self.nav_open.set(false);
            self.focus_req.set(self.way_down(cx));
        }
        if let ScreenEvent::Input(plx_machine::machine::InputEvent {
            kind: plx_machine::machine::InputKind::Key { key, edge, .. }, ..
        }) = ev {
            use plx_machine::machine::Key;
            // The arrows along the bar.
            if if layout::edge().upright() { matches!(key, Key::Up | Key::Down) } else { matches!(key, Key::Left | Key::Right) } {
                self.nav_key_ms = match edge {
                    plx_machine::machine::Edge::Up => 0,
                    _ => cx.views.now_ms.max(1),
                };
            }
        }
        if let ScreenEvent::FocusMoved { to, by, .. } = ev {
            if to.elem >= NAV_BASE {
                // The pointer goes to the bar by itself.
                if *by == plx_machine::machine::By::Pointer {
                    self.nav_open.set(true);
                }
            } else {
                self.nav_open.set(false);
                self.content_last.set(to.elem);
                // The viewer's own move in Subscriptions: remembered for its next load (#38).
                if matches!(by, plx_machine::machine::By::Dir | plx_machine::machine::By::Pointer) && self.remembers_subs(cx) {
                    if let Some(card) = cx.views.store.card(to.elem) {
                        if cx.views.store.subs_position.as_deref() != Some(card.item.id.as_str()) {
                            fx.push(Fx::App(YtFx::SubsPosition(card.item.id.clone())));
                        }
                    }
                }
            }
        }
        // Another key after a first BACK: the viewer goes on, the next one starts over.
        if let ScreenEvent::Input(plx_machine::machine::InputEvent { kind: plx_machine::machine::InputKind::Key { key, edge: plx_machine::machine::Edge::Down, .. }, .. }) = ev {
            if self.back_at != 0 && *key != plx_machine::machine::Key::Back {
                self.back_at = 0;
                fx.push(Fx::CancelTimer(T_BACK));
            }
        }
        // BACK: from the cards to the tab on screen, from any tab to Home, and twice on Home's out.
        if let ScreenEvent::Input(plx_machine::machine::InputEvent {
            kind: plx_machine::machine::InputKind::Key { key: plx_machine::machine::Key::Back, edge, .. }, ..
        }) = ev {
            if *edge != plx_machine::machine::Edge::Down {
                return if self.exit_armed { Handled::No } else { Handled::Yes };
            }
            let home = tab_range(&items).0;
            let at = cx.focus.current.filter(|_| self.on_nav(cx)).and_then(|k| nav_index(k.elem, &items));
            match at {
                None => {
                    self.nav_open.set(true);
                    self.focus_req.set(Some(NAV_BASE + self.shown_index(&items) as u32));
                }
                Some(i) if i != home || !self.is_shown(&items[home]) => {
                    fx.push(Fx::CancelTimer(T_NAV));
                    match &items[home] {
                        NavItem::Section(s) => self.switch(*s, cx, fx),
                        item => {
                            if let Some(shown) = Self::feed_of(item) {
                                self.show_feed(shown, cx, fx);
                            }
                        }
                    }
                    self.focus_req.set(Some(NAV_BASE + home as u32));
                }
                Some(_) => {
                    let now = cx.views.now_ms.max(1);
                    if self.back_at != 0 && now.wrapping_sub(self.back_at) < BACK_TWICE_MS {
                        self.exit_armed = true;
                        return Handled::No;
                    }
                    self.back_at = now;
                    fx.push(Fx::App(YtFx::Toast("Press BACK again to exit".into())));
                    fx.push(Fx::CancelTimer(T_BACK));
                    fx.push(Fx::Timer { id: T_BACK, after_ms: BACK_TWICE_MS });
                }
            }
            fx.invalidate(plx_machine::present::Provenance::Input);
            return Handled::Yes;
        }
        match ev {
            ScreenEvent::Mount => {
                // Not over a guest (#79): accounts are there to switch to.
                if !cx.views.store.signed_in && cx.views.store.accounts.is_empty() && cx.views.store.settings.ask_sign_in {
                    fx.push(Fx::Nav(NavOp::Push(YtArg::SignInPrompt)));
                } else if super::accounts::ask_who_now(cx) {
                    fx.push(Fx::Nav(NavOp::Push(YtArg::WhoIsWatching)));
                }
                if cx.views.store.feed(&self.key()).is_none() {
                    fx.push(Fx::App(YtFx::Load(self.key())));
                }
            }
            ScreenEvent::Cover => {
                self.covered_gen = cx.views.store.feed(&self.key()).map_or(0, |f| f.gen);
            }
            ScreenEvent::Uncover | ScreenEvent::Async(_, YtMsg::Account) => {
                // Another account can have other tabs: the focus stays on the account button.
                if matches!(ev, ScreenEvent::Async(..)) && self.on_nav(cx) {
                    self.focus_req.set(self.items(cx).iter().position(|i| *i == NavItem::Account).map(|i| NAV_BASE + i as u32));
                }
                self.leave_missing_section(cx, fx);
                // The rows changed while covered (a playlist on this TV made, renamed or copied
                // from another screen): the scroll kept for the old rows would put the focused
                // row's heading under the title band, so the focused row is revealed again, over the
                // next few frames: the rows' own landing moves the scroll on the first of them.
                let gen = cx.views.store.feed(&self.key()).map_or(0, |f| f.gen);
                if self.rows_mode(cx) && gen != self.covered_gen {
                    self.reveal_ticks = 6;
                }
                // Back from settings with another card size: rebuild the layouts.
                if self.cols != ui::card_cols() {
                    self.cols = ui::card_cols();
                    self.grid = Grid::new(self.entry, spec(self.shorts_page()));
                    self.stack = stack(self.entry);
                    self.stack.anchor(true);
                }
                // Back from sign-in or settings: feeds may have been cleared. Signed out, an empty
                // Home loads again too: once something was watched, YouTube recommends from it
                // (the TV's visitor, #69).
                let feed = cx.views.store.feed(&self.key());
                let empty_home = !cx.views.store.signed_in
                    && self.key() == FeedKey::Section(Section::Home)
                    && feed.is_some_and(|f| f.cards.is_empty() && !f.loading);
                if feed.is_none() || empty_home {
                    fx.push(Fx::App(YtFx::Load(self.key())));
                }
                fx.invalidate(plx_machine::present::Provenance::Nav);
            }
            ScreenEvent::Async(_, YtMsg::Loaded(_) | YtMsg::Failed(..) | YtMsg::SignIn) => {
                self.leave_missing_section(cx, fx);
                fx.invalidate(plx_machine::present::Provenance::Lifecycle);
            }
            // Moving along the bar with the keys switches to the tab the focus rests on
            // (`T_NAV`); the pointer only moves the selection, and a click switches.
            ScreenEvent::FocusMoved { to, by, .. } if to.elem >= NAV_BASE => {
                fx.push(Fx::CancelTimer(T_NAV));
                if *by == plx_machine::machine::By::Dir {
                    fx.push(Fx::Timer { id: T_NAV, after_ms: NAV_SETTLE_MS });
                }
                fx.invalidate(plx_machine::present::Provenance::Input);
            }
            ScreenEvent::Timer(T_NAV) => {
                // The key that moved here is still held: switch once it is let go. A key-up the
                // TV never sent counts as let go once no repeat came for a while.
                if self.nav_key_ms != 0 && cx.views.now_ms.wrapping_sub(self.nav_key_ms) < HELD_KEY_MS {
                    fx.push(Fx::Timer { id: T_NAV, after_ms: NAV_SETTLE_MS });
                    return Handled::Yes;
                }
                let on = cx.focus.current.filter(|_| self.on_nav(cx));
                match on.and_then(|k| nav_index(k.elem, &items)).map(|i| items[i].clone()) {
                    Some(NavItem::Section(s)) => self.switch(s, cx, fx),
                    Some(item) => {
                        if let Some(shown) = Self::feed_of(&item) {
                            self.show_feed(shown, cx, fx);
                        }
                    }
                    None => {}
                }
                // On to the rows below: a section of shelves builds its new rows from the event
                // it gets, and without one the switched-to page stayed empty until the next
                // event came along, seconds later when the app was idle.
            }
            ScreenEvent::Timer(T_BACK) => {
                self.back_at = 0;
                return Handled::Yes;
            }
            // Hold OK on a tab: it comes off the bar, its menu under it.
            ScreenEvent::PressHold(_) if cx.focus.current.is_some_and(|k| k.entry == self.entry && k.elem >= NAV_BASE) => {
                let e = cx.focus.current.unwrap().elem;
                let item = nav_index(e, &items).map(|i| items[i].clone());
                if let Some(tab @ (NavItem::Section(_) | NavItem::Pinned(..))) = &item {
                    self.held = Some(tab.clone());
                    self.lifted = self.held.clone();
                    bar::HELD_AT.with(|h| h.set(self.drawn.get(&tab.key()).copied()));
                }
                match item {
                    Some(NavItem::Section(s)) => fx.push(Fx::Nav(NavOp::Present(YtArg::SectionMenu(s.key().to_string())))),
                    // A pinned channel or playlist: unpin it from here (#78).
                    Some(NavItem::Pinned(_, id, _)) => fx.push(Fx::Nav(NavOp::Present(YtArg::PinnedMenu(id)))),
                    // Held OK on the account: the menu that adds and removes users.
                    Some(NavItem::Account) => {
                        let arg = if cx.views.store.signed_in || cx.views.store.guest { YtArg::Accounts } else { YtArg::SignIn };
                        fx.push(Fx::Nav(NavOp::Push(arg)));
                    }
                    _ => return Handled::No,
                }
                return Handled::Yes;
            }
            ScreenEvent::Activate(e) if *e >= NAV_BASE => {
                if let Some(i) = nav_index(*e, &items) {
                    let item = items[i].clone();
                    self.activate_nav(&item, cx, fx);
                }
                return Handled::Yes;
            }
            _ => {}
        }
        if self.rows_mode(cx) {
            // Near the last rows: ask for the next page of shelves.
            if let ScreenEvent::FocusMoved { to, .. } = ev {
                if let Some(f) = cx.views.store.feed(&self.key()) {
                    if self.rows.place_of(to.elem, cx).is_some_and(|(row, n)| row + 3 >= n) && f.continuation.is_some() {
                        fx.push(Fx::App(YtFx::More(self.key())));
                    }
                }
            }
            let ev_out = self.stack.on(&self.rows, ev, cx, fx);
            if self.edit.is_some() && matches!(ev, ScreenEvent::Tick(..)) {
                self.edit_settle(cx);
            }
            if self.reveal_ticks > 0 && matches!(ev, ScreenEvent::Tick(..)) {
                self.reveal_ticks -= 1;
                self.stack.reveal(&self.rows, cx);
                fx.invalidate(plx_machine::present::Provenance::Lifecycle);
            }
            match ev_out {
                Some(StackEvent::Card(_, CardEvent::Activate(e))) => {
                    self.open_elem(e, cx, fx);
                    return Handled::Yes;
                }
                Some(StackEvent::Card(_, CardEvent::Hold(e))) => {
                    fx.push(Fx::Nav(NavOp::Present(YtArg::Menu(e))));
                    return Handled::Yes;
                }
                Some(StackEvent::Card(k, CardEvent::Want(_))) if k != rows::SPACER => {
                    fx.push(Fx::App(YtFx::MoreShelf { key: self.key(), row: rows::row_of(k) }));
                    return Handled::Yes;
                }
                _ => {}
            }
            return match ev {
                ScreenEvent::Input(_) => Handled::No,
                _ => Handled::Yes,
            };
        }
        let src = self.src(cx);
        // The grid no longer scrolls home when unfocused (`spec`): a section whose feed was cleared
        // (back from sign-in or settings) starts its reloaded cards from the top instead.
        if src.cards.is_empty() && self.grid.scroll() != 0.0 {
            self.grid.restore_scroll(0.0);
        }
        match self.grid.on(ev, cx, &src, fx) {
            Some(CardEvent::Activate(e)) => {
                self.open_elem(e, cx, fx);
                return Handled::Yes;
            }
            Some(CardEvent::Hold(e)) => {
                fx.push(Fx::Nav(NavOp::Present(YtArg::Menu(e))));
                return Handled::Yes;
            }
            Some(CardEvent::Want(_)) => fx.push(Fx::App(YtFx::More(self.key()))),
            None => {}
        }
        match ev {
            ScreenEvent::Input(_) => Handled::No,
            _ => Handled::Yes,
        }
    }
}

/// The arrow that leads from the bar into the page.
fn from_bar(edge: Edge) -> Dir {
    match edge {
        Edge::Top => Dir::Down,
        Edge::Bottom => Dir::Up,
        Edge::Left => Dir::Right,
        Edge::Right => Dir::Left,
    }
}

impl Focusable<YtHost> for BrowseScreen {
    fn groups(&self, cx: &Cx<'_, YtHost>, out: &mut Vec<GroupSpec>) {
        // The bar is entered by `neighbour` and BACK only: it lies over the page, and the geometric
        // search for Up from a row scrolled under it would find it before the row above.
        let items = self.items(cx);
        let bar = self.bar(&items, cx);
        let editing = self.edit.is_some();
        out.push(GroupSpec {
            id: if editing { G_EDIT } else { G_NAV },
            kind: if bar.upright() { plx_ui::screen::GroupKind::Column } else { plx_ui::screen::GroupKind::Row { wrap: false } },
            seat: plx_ui::screen::Seat::Remembered,
            reachable: plx_ui::screen::AxisMask(0),
            edge: [plx_ui::screen::EdgeRule::Stop; 4],
            extent: if editing { Rect::FULL } else { bar.extent() },
            len: items.len(),
            // Holdable, as cards are: holding OK on a tab opens its menu.
            elem: plx_ui::screen::ElemKind::Card,
        });
        // Nothing else has the focus while the screen is edited.
        if editing {
            return;
        }
        if self.rows_mode(cx) {
            self.stack.view(&self.rows).groups(cx, out);
        } else {
            out.push(self.grid.group_spec(G_GRID, self.src(cx).cards.len()));
        }
    }
    fn group_of(&self, key: &u32, cx: &Cx<'_, YtHost>) -> Option<GroupId> {
        if *key >= NAV_BASE {
            return Some(if self.edit.is_some() { G_EDIT } else { G_NAV });
        }
        if self.rows_mode(cx) {
            return self.stack.view(&self.rows).group_of(key, cx);
        }
        Some(G_GRID)
    }
    fn neighbour(&self, key: FocusKey<u32>, dir: Dir, cx: &Cx<'_, YtHost>) -> Step<u32> {
        // (Its arrows are the screen's own: `edit_step`.)
        if self.edit.is_some() {
            return Step::Edge;
        }
        let edge = layout::edge();
        let items = self.items(cx);
        let to_bar = || {
            self.nav_open.set(true);
            Step::Move(self.nav_key(self.shown_index(&items)))
        };
        if key.elem >= NAV_BASE {
            // Focus parked on the bar (start-up, before the section's cards are there): the first
            // key only makes it seen there.
            if !self.nav_open.get() {
                return to_bar();
            }
            let Some(i) = nav_index(key.elem, &items) else { return to_bar() };
            let (back, on) = if edge.upright() { (Dir::Up, Dir::Down) } else { (Dir::Left, Dir::Right) };
            return match dir {
                d if d == back && i > 0 => Step::Move(self.nav_key(i - 1)),
                d if d == on && i + 1 < items.len() => Step::Move(self.nav_key(i + 1)),
                d if d == from_bar(edge) => self.way_down(cx).map_or(Step::Edge, |elem| Step::Move(FocusKey { entry: self.entry, elem })),
                _ => Step::Edge,
            };
        }
        // Up from the first row goes to a bar at the foot too: it is the shorter way.
        let (first, last) = self.at_ends(key.elem, cx);
        if !edge.upright() && dir == Dir::Up && first || edge == Edge::Bottom && dir == Dir::Down && last {
            return to_bar();
        }
        if self.rows_mode(cx) {
            return match self.stack.view(&self.rows).neighbour(key, dir, cx) {
                Step::Edge if edge == Edge::Left && dir == Dir::Left => to_bar(),
                Step::Edge if edge == Edge::Right && dir == Dir::Right && !self.row_goes_on(key.elem, cx) => to_bar(),
                Step::Edge if dir == Dir::Left => Step::Move(key),
                s => s,
            };
        }
        let src = self.src(cx);
        match self.grid.neighbour(&src, key, dir) {
            Step::Edge if edge == Edge::Left && dir == Dir::Left || edge == Edge::Right && dir == Dir::Right => to_bar(),
            // A grid of videos (no sideways scrolling): Right at a row's end goes on to the next row.
            Step::Edge if dir == Dir::Right => super::common::next_row_start(src.cards, key).map_or(Step::Edge, Step::Move),
            s => s,
        }
    }
    fn place(&self, key: &u32, cx: &Cx<'_, YtHost>, at: At) -> Option<Placed> {
        if self.edit.is_some() {
            return Some(Placed { rect: Rect::FULL, rest_rect: Rect::FULL, clip: Rect::FULL, index: Some(0) });
        }
        if *key >= NAV_BASE {
            let items = self.items(cx);
            let i = nav_index(*key, &items)?;
            let bar = self.bar(&items, cx);
            let r = bar.cells[i];
            return Some(Placed { rect: r, rest_rect: r, clip: Rect::new(0.0, 0.0, 1920.0, 1080.0), index: Some(i as u32) });
        }
        if self.rows_mode(cx) {
            return self.stack.view(&self.rows).place(key, cx, at);
        }
        self.grid.place(cx, &self.src(cx), key, at)
    }
    fn reconcile(&self, want: FocusKey<u32>, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        let items = self.items(cx);
        // A focus the screen asked for, when it is still there (the card Down returns
        // to may belong to a section switched away from meanwhile: then the usual rules apply).
        let want = match self.focus_req.take() {
            Some(e) => FocusKey { entry: self.entry, elem: e },
            None => want,
        };
        if self.edit.is_some() {
            return self.edit_reconcile(want);
        }
        // Focus on the bar without it being asked for (start-up, before the content loaded):
        // move to the content once it is there.
        if want.elem >= NAV_BASE && !self.nav_open.get() {
            if let Some(elem) = self.first_card(cx) {
                return FocusKey { entry: self.entry, elem };
            }
        }
        if self.rows_mode(cx) && want.elem < NAV_BASE {
            return self.stack.view(&self.rows).reconcile(want, cx);
        }
        let src = self.src(cx);
        let valid = if want.elem >= NAV_BASE { nav_index(want.elem, &items).is_some() } else { src.cards.iter().any(|c| c.elem == want.elem) };
        if valid {
            return want;
        }
        match src.cards.first() {
            Some(c) => FocusKey { entry: self.entry, elem: c.elem },
            None => self.nav_key(self.shown_index(&items)),
        }
    }
    fn seat(&self, g: GroupId, from: Placed, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        if self.edit.is_some() {
            return self.edit_reconcile(self.nav_key(0));
        }
        if self.rows_mode(cx) && g != G_NAV {
            return self.stack.view(&self.rows).seat(g, from, cx);
        }
        let src = self.src(cx);
        if g == G_GRID {
            if let Some(k) = self.grid.seat(&src, from) {
                return k;
            }
        }
        match src.cards.first() {
            Some(c) if g == G_GRID => FocusKey { entry: self.entry, elem: c.elem },
            _ => self.nav_key(self.shown_index(&self.items(cx))),
        }
    }
}

impl Screen<YtHost> for BrowseScreen {
    fn name(&self) -> &'static str {
        "browse"
    }
    fn state(&self) -> &dyn LogicalState {
        &self.state
    }
    fn crumb(&self, _cx: &Cx<'_, YtHost>) -> Option<Cow<'_, str>> {
        None
    }
    fn prepare(&mut self, _b: &mut Budget, _cx: &Cx<'_, YtHost>) {}
    fn draw(&mut self, f: &mut DrawFrame<'_, '_, YtHost>) {
        let screen = f.painter;
        let cx = f.cx;
        let page = layout::edge().page();
        // The page, all of it smaller while it is edited.
        let p = self.page_painter(screen);
        f.painter = p;
        crate::preview::on_home(true);
        self.draw_leaving(f);
        // Content
        let coming = self.arrival.draw(!self.src(cx).cards.is_empty(), cx.views.now_ms);
        let feed = cx.views.store.feed(&self.key());
        let src = self.src(cx);
        ui::PAGE_SCROLLS.store(self.rows_mode(cx) && !self.on_nav(cx), std::sync::atomic::Ordering::Relaxed);
        if self.rows_mode(cx) && self.edit.is_some() {
            self.draw_edit_rows(f, p);
        } else if self.rows_mode(cx) {
            let mut view = self.stack.view(&self.rows);
            ui::reset_focused_caption();
            Part::draw(&mut view, f, Rect::new(0.0, 0.0, 1920.0, 1080.0));
            ui::draw_focused_caption(p, f.measure, 20.0);
            if coming.is_none() {
                ui::draw_row_arrows(p, page.left, 1920.0 - page.right);
            }
            view.record_stops(f);
        } else if src.cards.is_empty() {
            let empty = if self.key() == FeedKey::Section(Section::Channels) && !cx.views.store.signed_in {
                ("No channels yet", "Hold OK on a channel and choose Add to a new group to list it here.")
            } else if self.key().has_lengths() && cx.views.store.settings.video_length != crate::length::ANY {
                ("No videos of this length", "Hold OK on the tab to show every length again.")
            } else {
                common::empty_text(&self.key())
            };
            common::empty_state(p, f.measure, feed, empty, Rect::new(page.left, 150.0, page.width(), 800.0), cx.views.now_ms);
        } else {
            ui::reset_focused_caption();
            if self.edit.is_some() {
                self.grid.draw(&mut DrawFrame::new(cx, p), p, &src);
            } else {
                self.grid.draw(f, p, &src);
                ui::draw_focused_caption(p, f.measure, 20.0);
                self.grid.record_stops(f, p, &src);
            }
        }
        drop(coming);
        crate::preview::on_home(false);
        f.painter = screen;
        // The bar, over whatever scrolls under it.
        self.draw_ground(screen);
        self.draw_bar(f);
        if self.edit.is_some() {
            self.draw_edit(f);
            // (Clear of the strip at the foot.)
            return common::toast_at(f.painter, cx, if layout::edge() == Edge::Bottom { 880.0 } else { 800.0 });
        }
        if cx.views.store.settings.clock_on_pages {
            common::clock_line(screen, cx, common::clock_rect(cx, layout::corner(layout::edge(), &cx.views.store.settings.clock_corner)));
        }
        common::toast(f.painter, cx);
    }
    fn redraw_focused(&self, f: &mut DrawFrame<'_, '_, YtHost>, focus: Option<FocusKey<u32>>) {
        if self.rows_mode(f.cx) {
            self.stack.view(&self.rows).redraw_focused(f, focus);
            return;
        }
        let p = f.painter;
        let src = self.src(f.cx);
        self.grid.redraw_focused(f, p, &src, focus);
    }
    fn render(&self) -> RenderStrategy {
        RenderStrategy::Page
    }
}

#[cfg(test)]
mod tests {
    /// Going to the bar moves focus off the grid: the grid must keep its scroll then, so a list
    /// scrolled down (Notifications, Channels...) stays where it is under it.
    #[test]
    fn the_grid_keeps_its_scroll_while_the_bar_has_focus() {
        assert!(!super::spec(false).home_when_unfocused);
        assert!(!super::spec(true).home_when_unfocused);
    }
}