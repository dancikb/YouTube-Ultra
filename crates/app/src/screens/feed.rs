//! A full-width grid page for any browse target: a channel, a playlist, a library entry, search
//! results. Title from the response; pages in more as you scroll; BACK returns.

use super::common;
use crate::host::{YtArg, YtFx, YtHost};
use crate::store::FeedKey;
use crate::glass::{self, Look};
use crate::ui::{self, icon, CardsSrc};
use plx_machine::machine::{Canon, Cx, Effects, EntryId, FocusKey, Fx, GroupId, Handled, LogicalState, Machine, NavOp, ScreenEvent};
use plx_ui::cards::{CardEvent, Grid, GridSpec};
use plx_ui::frame::Budget;
use plx_ui::screen::{At, Dir, DrawFrame, Focusable, GroupSpec, Placed, RenderStrategy, Screen, Step};
use plx_ui::Rect;
use std::borrow::Cow;
use yt_core::channel_videos::Sort;

mod find;

/// Where a search's results begin, under Search's field (`search::results` draws the field); a
/// channel's search too.
pub(super) const SEARCH_TOP: f32 = 276.0;
/// Left edge of the page.
const LEFT: f32 = 64.0;
/// Where the grid starts: under the title, or under a title with a line of buttons, or under a
/// playlist's head with its picture, or under a channel's (its banner, picture and tabs).
fn grid_top(key: &FeedKey) -> f32 {
    if has_art(key) {
        340.0
    } else if is_channel(key) {
        568.0
    } else if is_search(key) {
        SEARCH_TOP
    } else if playlist_of(key).is_some() || matches!(key, FeedKey::Group(_)) {
        222.0
    } else {
        150.0
    }
}

/// A playlist's page opens with its first video's picture beside the title.
fn has_art(key: &FeedKey) -> bool {
    playlist_of(key).is_some() && !key.is_queue()
}

/// A playlist's page: the YouTube playlist's id ("VL" taken off), or None for a playlist on this
/// TV. Its videos play as a playlist (`play_queue`), and the page offers Play all and Shuffle.
fn playlist_of(key: &FeedKey) -> Option<Option<&str>> {
    match key {
        FeedKey::Browse { id, .. } if id.len() > 2 && id.starts_with("VL") => Some(Some(&id[2..])),
        FeedKey::Local(_) => Some(None),
        _ => None,
    }
}

fn is_channel(key: &FeedKey) -> bool {
    matches!(key, FeedKey::Browse { id, .. } if id.starts_with("UC")) && key.channel_query().is_none()
}

/// What was searched for, on YouTube or on a channel: only the cards, under the field.
fn is_search(key: &FeedKey) -> bool {
    matches!(key, FeedKey::Search { .. }) || key.channel_query().is_some()
}

fn spec(key: &FeedKey) -> GridSpec {
    let (n, w) = (ui::card_cols(), 1920.0 - 2.0 * LEFT);
    // A channel's Shorts stand upright, as in the rows of Shorts.
    let (cols, style) = if key.channel_sort() == Some(Sort::Shorts) { (ui::short_cols(n), ui::short_style(n, w, 40.0)) } else { (n, ui::card_style(n, w, 40.0)) };
    GridSpec::new(grid_top(key), 96.0).columns(cols, style, LEFT)
}

/// A channel's banner, whole: YouTube's own crop of it is this wide for its height.
const BANNER: Rect = Rect::new(LEFT, 28.0, 1920.0 - 2.0 * LEFT, 297.0);
/// The channel's picture, over the banner's lower edge.
const FACE: Rect = Rect::new(LEFT + 28.0, 274.0, 176.0, 176.0);
/// The top of the channel's name and of the buttons at its right.
const NAME_Y: f32 = 342.0;
/// The channel's tabs.
const TABS_Y: f32 = 482.0;
const G: GroupId = GroupId(1);
const G_BTN: GroupId = GroupId(2);
/// A channel's Subscribe, Search and pin, above its tabs.
const G_ACT: GroupId = GroupId(3);
const SUB_BTN: u32 = 0x7900_0000;
/// A playlist's Play all and Shuffle, on the line where a channel has Subscribe.
const PLAY_BTN: u32 = 0x7900_0001;
const SHUFFLE_BTN: u32 = 0x7900_0002;
/// A channel's tabs: its own home page (the mixed shelves) first, then its videos (with the orders
/// newest / most popular / oldest at the line's right end) and its other lists.
const HOME_BTN: u32 = 0x7900_0003;
const SORT_BASE: u32 = 0x7900_0010;
const SORTS: usize = Sort::ALL.len();
const VIDEOS_BTN: u32 = 0x7900_000A;
/// Makes the channel (its Live list while that is shown) a tab, or takes the tab out.
const PIN_BTN: u32 = 0x7900_0004;
/// The search results' filters.
pub(super) const FILTER_BTN: u32 = 0x7900_0005;
/// A channel group's rename and delete.
const EDIT_BTN: u32 = 0x7900_0006;
/// Downloads a playlist's videos.
const DL_BTN: u32 = 0x7900_0007;
/// Searches the channel's videos.
const FIND_BTN: u32 = 0x7900_0008;
/// Takes the watched videos out of Watch later.
const TIDY_BTN: u32 = 0x7900_0009;
const BTN_H: f32 = 56.0;

/// The buttons of the page's own line (Subscribe; Play all and Shuffle; a channel's view chips).
fn is_button(elem: u32) -> bool {
    elem == SUB_BTN || elem == PLAY_BTN || elem == SHUFFLE_BTN || elem == HOME_BTN || elem == VIDEOS_BTN || elem == PIN_BTN || elem == FILTER_BTN || elem == EDIT_BTN || elem == DL_BTN || elem == FIND_BTN || elem == TIDY_BTN || (SORT_BASE..SORT_BASE + SORTS as u32).contains(&elem)
}

/// The buttons beside a channel's name.
fn is_action(elem: u32) -> bool {
    matches!(elem, SUB_BTN | FIND_BTN | PIN_BTN)
}

/// A channel sort's name in the interface language.
fn sort_label(sort: Sort) -> &'static str {
    let name = match sort {
        Sort::Latest => "Latest",
        Sort::Popular => "Popular",
        Sort::Oldest => "Oldest",
        Sort::Live => "Live",
        Sort::Shorts => "Shorts",
        Sort::Playlists => "Playlists",
    };
    crate::i18n::tr(name)
}

fn sort_elem(sort: Sort) -> u32 {
    SORT_BASE + Sort::ALL.iter().position(|s| *s == sort).unwrap_or(0) as u32
}

const BANNER_RAD: f32 = 30.0;
/// The size of a tab's word.
const TAB_TEXT: i32 = 27;

struct State(String);
impl LogicalState for State {
    fn write(&self, c: &mut Canon) {
        c.str(&self.0);
    }
    fn probe(&self, out: &mut String) {
        out.push_str(&self.0);
    }
}

pub struct FeedScreen {
    entry: EntryId,
    key: FeedKey,
    grid: Grid,
    state: State,
    arrival: crate::motion::Arrival,
    lens: std::cell::Cell<crate::motion::Lens>,
    /// A search's results wait under the keyboard: this far down, seen this much, and out of the
    /// pointer's reach.
    under: f32,
    seen: f32,
    waiting: bool,
    /// The channel is being searched, on its page.
    find: Option<Box<find::Finder>>,
    /// The button the focus goes to on the next frame.
    focus_req: std::cell::Cell<Option<u32>>,
}

/// One pill on the line under the title.
struct Button {
    elem: u32,
    rect: Rect,
    icon: Option<icon::Kind>,
    label: String,
    look: Look,
    /// Filled white (Play all) or in the accent colour (Subscribe).
    prominent: bool,
    accent: bool,
    /// A channel's tab: a word with a line under the open one, not a pill.
    tab: bool,
}

impl FeedScreen {
    pub fn new(entry: EntryId, key: FeedKey) -> Self {
        let grid = Grid::new(entry, spec(&key));
        FeedScreen { entry, state: State(format!("{key:?}")), key, grid, arrival: Default::default(), lens: Default::default(), under: 0.0, seen: 1.0, waiting: false, find: None, focus_req: Default::default() }
    }
    /// The cards stand `under` px lower than their place, `seen` of them there.
    pub(super) fn stand_under(&mut self, under: f32, seen: f32, waiting: bool) {
        (self.under, self.seen, self.waiting) = (under, seen, waiting);
        self.grid.set_top(SEARCH_TOP + under);
    }
    pub(super) fn under(&self) -> f32 {
        self.under
    }
    pub(super) fn scrolled(&self) -> f32 {
        self.grid.scroll()
    }
    /// The width of the filters' button, beside a search's field.
    pub(super) fn filters_w(&self, cx: &Cx<'_, YtHost>) -> f32 {
        self.buttons(cx).first().map_or(0.0, |b| b.rect.w)
    }
    /// OK (or the Play key) on card `e`: a "Play next" video plays from the queue, a playlist's
    /// video with the playlist after it, any other video with the list after it; the rest opens.
    fn open_elem(&self, e: u32, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(card) = cx.views.store.card(e) else { return };
        let src = self.src(cx);
        if let Some(v) = card.video_id().filter(|_| self.key.is_queue()) {
            common::play_from_queue(v, fx);
        } else if let Some(pl) = playlist_of(&self.key) {
            common::open_card_in_playlist(card, src.cards, pl, &self.title(cx), fx);
        } else {
            common::open_card_in(card, src.cards, fx);
        }
    }

    fn src<'a>(&self, cx: &Cx<'a, YtHost>) -> CardsSrc<'a> {
        let f = cx.views.store.feed(&self.key);
        CardsSrc { cards: f.map(|f| f.cards.as_slice()).unwrap_or(&[]), more: f.is_some_and(|f| f.continuation.is_some()) }
    }
    /// The channel id when this page is a channel.
    fn channel(&self) -> Option<&str> {
        match &self.key {
            FeedKey::Browse { id, .. } if is_channel(&self.key) => Some(id),
            _ => None,
        }
    }

    /// A channel's buttons: Subscribe, Search and the pin beside its name, then its tabs, then the
    /// orders of its videos while those are open.
    fn channel_buttons(&self, ch: &str, cx: &Cx<'_, YtHost>) -> Vec<Button> {
        use icon::Kind as K;
        let tr = crate::i18n::tr;
        let store = &cx.views.store;
        // A YouTube Kids profile: neither subscribing nor the lists (asked of the web client,
        // which would show it every video of the channel).
        if store.kids {
            return Vec::new();
        }
        let focus = cx.focus.current.filter(|k| k.entry == self.entry).map(|k| k.elem);
        let dy = -self.grid.scroll();
        let look = |elem: u32, on: bool| Look { focused: focus == Some(elem), on, off: false, filled: elem == PIN_BTN && on };
        let pill = |elem: u32, icon: Option<K>, label: String, on: bool, accent: bool, y: f32| {
            let rect = Rect::new(0.0, y + dy, glass::pill_w(cx.measure, icon.is_some(), &label), BTN_H);
            Button { elem, rect, icon, label, look: look(elem, on), prominent: false, accent, tab: false }
        };
        // Pills that end at the page's right edge.
        let to_right = |v: &mut Vec<Button>| {
            let mut x = 1920.0 - LEFT;
            for b in v.iter_mut().rev() {
                b.rect.x = x - b.rect.w;
                x = b.rect.x - 14.0;
            }
        };
        let now = self.view();
        let mut out = vec![match store.subscribed.get(ch) {
            Some(true) => pill(SUB_BTN, Some(K::Check), tr("Subscribed").into(), false, false, NAME_Y),
            Some(false) => pill(SUB_BTN, None, tr("Subscribe").into(), false, true, NAME_Y),
            None => pill(SUB_BTN, None, "\u{2026}".into(), false, false, NAME_Y),
        }];
        // (Child mode has no search.)
        if !store.settings.child_mode {
            out.push(pill(FIND_BTN, Some(K::Search), tr("Search").into(), false, false, NAME_Y));
        }
        let pinned = self.pin_id().is_some_and(|id| store.settings.pinned.iter().any(|p| p.1 == id));
        out.push(pill(PIN_BTN, Some(K::Pin), tr(if pinned { "Remove tab" } else { "Add as a tab" }).into(), pinned, false, NAME_Y));
        to_right(&mut out);

        let videos = now.is_some_and(Sort::is_order);
        let mut tabs = vec![(HOME_BTN, tr("Home"), self.key.is_channel_home()), (VIDEOS_BTN, tr("Videos"), videos)];
        let hide_shorts = store.settings.hide_shorts_everywhere || store.settings.hide_shorts_channels;
        let has = store.channel_headers.get(ch).map_or(&[][..], |h| &h.lists);
        for s in [Sort::Shorts, Sort::Live, Sort::Playlists] {
            // The open one stays, whatever the channel says it has (a pinned Live list).
            if now == Some(s) || (has.contains(&s) && !(s == Sort::Shorts && hide_shorts)) {
                tabs.push((sort_elem(s), sort_label(s), now == Some(s)));
            }
        }
        // The first word, not the lens around it, stands on the page's edge.
        let mut x = LEFT - 26.0;
        for (elem, label, on) in tabs {
            let w = (ui::text_width(cx.measure, label, TAB_TEXT, true) + 52.0).round();
            let rect = Rect::new(x, TABS_Y + dy, w, BTN_H);
            x += w + 6.0;
            out.push(Button { elem, rect, icon: None, label: label.into(), look: look(elem, on), prominent: false, accent: false, tab: true });
        }
        if videos {
            let mut orders: Vec<Button> = Sort::ALL.into_iter().filter(|s| s.is_order()).map(|s| pill(sort_elem(s), None, sort_label(s).into(), now == Some(s), false, TABS_Y)).collect();
            to_right(&mut orders);
            out.extend(orders);
        }
        out
    }

    /// The buttons under the title, left to right: a channel's ([`Self::channel_buttons`]), Play all and Shuffle on a playlist's (once it has videos), a search's filters.
    fn buttons(&self, cx: &Cx<'_, YtHost>) -> Vec<Button> {
        use icon::Kind as K;
        let tr = crate::i18n::tr;
        let store = &cx.views.store;
        // (elem, icon, label, on, prominent, accent)
        let mut v: Vec<(u32, Option<K>, String, bool, bool, bool)> = Vec::new();
        if let Some(ch) = self.channel() {
            return self.channel_buttons(ch, cx);
        }
        if playlist_of(&self.key).is_some() && self.src(cx).cards.iter().any(|c| c.video_id().is_some()) {
            v.push((PLAY_BTN, Some(K::Play), tr("Play all").into(), false, true, false));
            // The "Play next" page's second button empties the queue.
            v.push(if self.key.is_queue() {
                (SHUFFLE_BTN, Some(K::Trash), tr("Clear").into(), false, false, false)
            } else {
                (SHUFFLE_BTN, Some(K::Shuffle), tr("Shuffle").into(), false, false, false)
            });
            if !self.key.is_queue() {
                v.push((DL_BTN, Some(K::Download), tr("Download").into(), false, false, false));
            }
            if crate::watch_later::is_page(&self.key) && store.full_account() {
                v.push((TIDY_BTN, Some(K::Trash), tr("Remove watched").into(), false, false, false));
            }
        } else if matches!(self.key, FeedKey::Group(_)) {
            v.push((EDIT_BTN, Some(K::Pencil), tr("Edit group").into(), false, false, false));
        } else if let FeedKey::Search { params, .. } = &self.key {
            let f = &store.search_filters;
            let set = params.is_some() && !f.is_default();
            let label = if set { filters_summary(f) } else { tr("Filters").to_string() };
            v.push((FILTER_BTN, Some(K::Sliders), label, set, false, false));
        }
        let focus = cx.focus.current.filter(|k| k.entry == self.entry).map(|k| k.elem);
        let searched = matches!(self.key, FeedKey::Search { .. });
        // (A search's stands beside the field, at the right.)
        let y = grid_top(&self.key) - if searched { 122.0 } else { 24.0 + BTN_H + if has_art(&self.key) { 30.0 } else { 0.0 } } - self.grid.scroll();
        let mut x = self.text_x();
        if let Some((_, icon, label, ..)) = v.first().filter(|_| searched) {
            x = 1920.0 - LEFT - glass::pill_w(cx.measure, icon.is_some(), label);
        }
        v.into_iter()
            .map(|(elem, icon, label, on, prominent, accent)| {
                let w = glass::pill_w(cx.measure, icon.is_some(), &label);
                let rect = Rect::new(x, y, w, BTN_H);
                x += w + 14.0;
                Button { elem, rect, icon, label, look: Look { focused: focus == Some(elem), on, off: false, filled: elem == PLAY_BTN }, prominent, accent, tab: false }
            })
            .collect()
    }

    /// Where the title starts: beside the picture on a playlist's page.
    fn text_x(&self) -> f32 {
        if has_art(&self.key) { LEFT + 392.0 } else { LEFT }
    }

    /// The page's head: the title, what is in it, its buttons. It scrolls away with the cards.
    fn draw_head(&self, f: &mut DrawFrame<'_, '_, YtHost>) {
        let (p, cx) = (f.painter, f.cx);
        let dy = -self.grid.scroll();
        if dy < -grid_top(&self.key) {
            return;
        }
        if let Some(ch) = self.channel() {
            self.draw_channel(f, ch, dy);
            return self.draw_buttons(f);
        }
        if is_search(&self.key) {
            return self.draw_buttons(f);
        }
        let x = self.text_x();
        let title = self.title(cx);
        let room = 1920.0 - LEFT - x;
        if has_art(&self.key) {
            let src = self.src(cx);
            let art = src.cards.iter().find(|c| !c.thumb.is_empty()).map(|c| plx_ui::tex::resolve_wh_on(0, &c.thumb, 480, 270, false).0).unwrap_or(0);
            let r = Rect::new(LEFT, 64.0 + dy, 352.0, 198.0);
            if art != 0 {
                p.tex_uv(art, [0.0, 0.0, 1.0, 1.0], r, crate::looks::rad(24.0), ui::dimmed(ui::WHITE));
            } else {
                ui::fill(p, r, 24.0, [0.13, 0.13, 0.14, 1.0]);
            }
            let videos = src.cards.iter().filter(|c| c.video_id().is_some()).count();
            ui::text_cut(p, f.measure, &title, x, 72.0 + dy, room, 46, ui::WHITE, ui::ALIGN_LEFT, true);
            if videos > 0 {
                let more = if src.more { "+" } else { "" };
                let n = crate::i18n::tr("{} videos").replace("{}", &format!("{videos}{more}"));
                ui::text_raw(p, &n, x, 136.0 + dy, 25, ui::DIM, ui::ALIGN_LEFT, false);
            }
        } else {
            ui::text_cut(p, f.measure, &title, x, 60.0 + dy, room - 200.0, 46, ui::WHITE, ui::ALIGN_LEFT, true);
        }
        self.draw_buttons(f);
    }

    /// The head of a channel's page: its banner, its round picture, its name and numbers.
    fn draw_channel(&self, f: &mut DrawFrame<'_, '_, YtHost>, ch: &str, dy: f32) {
        let (p, cx) = (f.painter, f.cx);
        let at = |r: Rect| Rect::new(r.x, r.y + dy, r.w, r.h);
        let head = cx.views.store.channel_headers.get(ch);
        let picture = |url: Option<&str>| url.map_or((0, 0.0, 0.0), |u| plx_ui::tex::resolve_wh_on(0, u, 0, 0, false));
        let face = picture(head.and_then(|h| h.avatar.as_deref())).0;
        let banner = picture(head.and_then(|h| h.banner.as_deref()));
        let r = at(BANNER);
        if banner.0 != 0 {
            // Filled, its middle kept, should its shape differ.
            p.tex_uv(banner.0, r.cover_uv(banner.1, banner.2, plx_ui::Crop::Centre), r, crate::looks::rad(BANNER_RAD), ui::dimmed(ui::WHITE));
        } else {
            ui::fill(p, r, BANNER_RAD, [0.13, 0.13, 0.14, 1.0]);
            // A channel without one: the colour of its picture's ground, a few pixels stretched.
            if face != 0 && head.is_some_and(|h| h.banner.is_none()) {
                p.tex_uv(face, [0.485, 0.12, 0.03, 0.005], r, crate::looks::rad(BANNER_RAD), ui::dimmed([0.62, 0.62, 0.62, 1.0]));
            }
        }
        let r = at(FACE);
        let rim = 8.0;
        ui::fill(p, Rect::new(r.x - rim, r.y - rim, r.w + 2.0 * rim, r.h + 2.0 * rim), r.w / 2.0 + rim, ui::bg_under(p, r));
        if face != 0 {
            p.tex_uv(face, [0.0, 0.0, 1.0, 1.0], r, crate::looks::rad(r.w / 2.0), ui::dimmed(ui::WHITE));
        } else {
            ui::fill(p, r, r.w / 2.0, [0.24, 0.24, 0.26, 1.0]);
            let s = 84.0;
            icon::draw(p, icon::Kind::User, Rect::new(r.x + (r.w - s) / 2.0, r.y + (r.h - s) / 2.0, s, s), [1.0, 1.0, 1.0, 0.7], false);
        }
        // The words end where the buttons begin.
        let x = r.x + r.w + 28.0;
        let right = self.buttons(cx).iter().filter(|b| is_action(b.elem)).map(|b| b.rect.x).fold(1920.0 - LEFT, f32::min);
        let room = right - 32.0 - x;
        let y = NAME_Y + dy;
        let verified = head.is_some_and(|h| h.verified);
        let w = ui::text_cut(p, f.measure, &self.title(cx), x, y - 8.0, room - if verified { 44.0 } else { 0.0 }, 44, ui::WHITE, ui::ALIGN_LEFT, true);
        if verified {
            let mark = Rect::new(x + w + 14.0, y + 9.0, 28.0, 28.0);
            ui::fill(p, mark, 14.0, [0.62, 0.62, 0.64, 1.0]);
            icon::draw(p, icon::Kind::Check, Rect::new(mark.x + 5.0, mark.y + 5.0, 18.0, 18.0), glass::LENS_INK, false);
        }
        let Some(h) = head else { return };
        let facts = h.handle.iter().chain(&h.facts).map(String::as_str).collect::<Vec<_>>().join("  \u{00B7}  ");
        ui::text_cut(p, f.measure, &facts, x, y + 52.0, room, 25, ui::WHITE, ui::ALIGN_LEFT, false);
        ui::text_cut(p, f.measure, &h.description, x, y + 90.0, 1920.0 - LEFT - x, 22, ui::DIM, ui::ALIGN_LEFT, false);
    }

    fn draw_buttons(&self, f: &mut DrawFrame<'_, '_, YtHost>) {
        let (p, cx) = (f.painter, f.cx);
        let buttons = self.buttons(cx);
        for b in buttons.iter().filter(|b| !b.tab) {
            if b.accent {
                let _raw = crate::looks::raw();
                ui::fill(p, b.rect, b.rect.h / 2.0, ui::accent());
            } else {
                glass::pill_ground(p, b.rect, b.look, b.prominent);
            }
        }
        // One lens, gliding from button to button inside a group: the actions, the tabs, the order.
        let hot = buttons.iter().find(|b| b.look.focused);
        let group = hot.map_or(0, |b| if b.tab { 1 } else if is_action(b.elem) { 2 } else { 3 });
        let to = hot.map(|b| if b.tab { b.rect } else { glass::pill_lens(b.rect) });
        let mut l = self.lens.get();
        let lens = if p.is_recording() { to } else { l.step_in(group, to) };
        self.lens.set(l);
        if let Some(l) = lens {
            glass::lens(p, l, l.h / 2.0);
        }
        for mut b in buttons {
            b.look.focused = crate::motion::under(lens, b.rect);
            if b.tab {
                let r = b.rect;
                if b.look.on && !b.look.focused {
                    ui::fill(p, Rect::new(r.x + 26.0, r.y + r.h - 5.0, r.w - 52.0, 4.0), 2.0, ui::WHITE);
                }
                let ink = if b.look.focused { glass::LENS_INK } else if b.look.on { ui::WHITE } else { ui::DIM };
                ui::text_raw(p, &b.label, r.x + 26.0, r.y + 10.0, TAB_TEXT, ink, ui::ALIGN_LEFT, true);
            } else if b.accent && !b.look.focused {
                let _raw = crate::looks::raw();
                ui::text_raw(p, &b.label, b.rect.x + b.rect.w / 2.0, b.rect.y + 11.0, 25, ui::WHITE, ui::ALIGN_CENTER, true);
            } else {
                glass::pill(p, f.measure, b.rect, b.icon, &b.label, b.look, b.prominent);
            }
            if self.find.is_none() {
                ui::stop(f, FocusKey { entry: self.entry, elem: b.elem }, b.rect, Rect::new(0.0, 0.0, 1920.0, 1080.0));
            }
        }
    }

    /// What the pin button pins: the channel, or its Live list while that is on screen (#86).
    fn pin_id(&self) -> Option<String> {
        let ch = self.channel()?;
        let live = self.view() == Some(Sort::Live);
        Some(if live { format!("{ch}{}", crate::store::LIVE_PIN_SUFFIX) } else { ch.to_string() })
    }

    fn toggle_pin(&self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(id) = self.pin_id() else { return };
        let store = &cx.views.store;
        if store.settings.pinned.iter().any(|p| p.1 == id) {
            fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.unpin(&id)))));
            fx.push(Fx::App(YtFx::Toast("Tab removed".into())));
            return;
        }
        // The tab shows the name: not before YouTube has told it.
        let Some(name) = store.feed(&self.key).map(|f| f.title.clone()).filter(|t| !t.is_empty()) else { return };
        let live = self.view() == Some(Sort::Live);
        let title = if live { format!("{name}  \u{00B7}  {}", crate::i18n::tr("Live")) } else { name };
        let account = store.account_id();
        fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("{} is now a tab").replace("{}", &title))));
        fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.pin(title, id, None, &account)))));
    }

    /// The channel view on screen: its home page (None) or its videos in a sort.
    fn view(&self) -> Option<Sort> {
        self.key.channel_sort()
    }

    /// Switches the page to one of the channel's views (its home, or its videos in a sort): each
    /// is a feed of its own in the store, so going back to one is instant.
    fn set_view(&mut self, key: FeedKey, fx: &mut Effects<'_, YtHost>) {
        if key == self.key {
            return;
        }
        // The cards come from the side of the button that was pressed, as the home screen's tabs do.
        let place = |k: &FeedKey| k.channel_sort().and_then(|s| Sort::ALL.iter().position(|x| *x == s)).map_or(0, |i| i + 1);
        self.arrival.switched(Some(place(&key) > place(&self.key)));
        self.key = key;
        self.state = State(format!("{:?}", self.key));
        self.grid = Grid::new(self.entry, spec(&self.key));
        fx.push(Fx::App(YtFx::Load(self.key.clone())));
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// A channel's videos in another order.
    fn set_sort(&mut self, sort: Sort, fx: &mut Effects<'_, YtHost>) {
        let Some(ch) = self.channel().map(str::to_string) else { return };
        self.set_view(FeedKey::browse(&ch, Some(format!("{}{}", crate::store::CHANNEL_SORT_PREFIX, sort.key()))), fx);
    }

    /// Play all / Shuffle: the playlist from its first video, or in a random order (each video
    /// once; the rest of a YouTube playlist joins the order as it loads). A YouTube playlist's
    /// shuffle draws its first video from the whole playlist, not only the videos loaded on the
    /// page: the app asks for it and opens the player on it (`AppRig::shuffle_start`).
    fn play_all(&self, shuffle: bool, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(pl) = playlist_of(&self.key) else { return };
        if let Some(id) = pl.filter(|id| shuffle && !yt_core::playlist::is_mix(id)) {
            fx.push(Fx::App(YtFx::ShufflePlaylist { playlist_id: id.to_string(), title: self.title(cx), rand: crate::play_queue::seed(cx.views.now_ms) }));
            return;
        }
        let mut q = common::playlist_queue(self.src(cx).cards, pl, &self.title(cx));
        q.play_all = true;
        if shuffle {
            q.shuffle(None, crate::play_queue::seed(cx.views.now_ms));
        }
        let Some(first) = q.at(0).cloned() else { return };
        fx.push(Fx::App(YtFx::SetQueue(q)));
        fx.push(Fx::Nav(NavOp::Push(YtArg::Player { video_id: first, playlist: pl.map(str::to_string) })));
    }

    /// The page title, ready to draw: the app's own words translated, a channel's name and the
    /// query as they are.
    fn title(&self, cx: &Cx<'_, YtHost>) -> String {
        use crate::i18n::tr;
        if let Some(h) = self.channel().and_then(|ch| cx.views.store.channel_headers.get(ch)) {
            return h.name.clone();
        }
        if let Some(t) = cx.views.store.feed(&self.key).map(|f| f.title.clone()).filter(|t| !t.is_empty()) {
            // YouTube's own pages come back with English names ("History", "Watch later"), which
            // the table translates; a channel's name and a playlist on this TV are shown as they are.
            return if self.channel().is_some() || matches!(self.key, FeedKey::Local(_)) { t } else { tr(&t).to_string() };
        }
        match &self.key {
            // (Its words stand in the field over it.)
            FeedKey::Search { query, .. } => query.clone(),
            FeedKey::Browse { id, .. } if id.starts_with("VL") => tr("Playlist").into(),
            // The Library's "Playlists" (#75: it was titled "Channel").
            FeedKey::Browse { id, .. } if id == yt_core::session::feeds::PLAYLISTS => tr("Playlists").into(),
            FeedKey::Browse { .. } => tr("Channel").into(),
            FeedKey::Section(s) => tr(s.title()).into(),
            FeedKey::Related(_) => tr("Up next").into(),
            FeedKey::Group(id) => cx.views.store.groups.iter().find(|g| &g.0 == id).map(|g| g.1.clone()).unwrap_or_else(|| tr("Group").into()),
            FeedKey::Local(_) if self.key.is_queue() => tr("Play next").into(),
            FeedKey::Local(id) => cx.views.store.local.get(id).map(|l| l.title.clone()).unwrap_or_else(|| tr("Playlist").into()),
        }
    }
}

/// The search filters in effect, in words of the interface language ("This week · Videos").
fn filters_summary(f: &yt_core::search_filters::Filters) -> String {
    use crate::i18n::tr;
    use yt_core::search_filters::*;
    let mut parts: Vec<&str> = Vec::new();
    parts.extend(match f.upload_date {
        UploadDate::Any => None,
        UploadDate::Hour => Some("Last hour"),
        UploadDate::Today => Some("Today"),
        UploadDate::Week => Some("This week"),
        UploadDate::Month => Some("This month"),
        UploadDate::Year => Some("This year"),
    });
    parts.extend(match f.kind {
        Kind::Any => None,
        Kind::Video => Some("Videos"),
        Kind::Channel => Some("Channels"),
        Kind::Playlist => Some("Playlists"),
        Kind::Movie => Some("Movies"),
    });
    parts.extend(match f.duration {
        Duration::Any => None,
        Duration::Short => Some("Under 4 minutes"),
        Duration::Medium => Some("4 to 20 minutes"),
        Duration::Long => Some("Over 20 minutes"),
    });
    if f.live {
        parts.push("Live");
    }
    if f.hd_4k {
        parts.push("4K");
    }
    if f.hdr {
        parts.push("HDR");
    }
    parts.extend(match f.sort {
        Sort::Relevance | Sort::Rating => None,
        Sort::UploadDate => Some("newest first"),
        Sort::ViewCount => Some("most viewed"),
    });
    parts.iter().map(|p| tr(p)).collect::<Vec<_>>().join(" \u{00B7} ")
}

impl Machine<YtHost> for FeedScreen {
    type Ev = ScreenEvent<YtHost>;
    fn step(&mut self, ev: &Self::Ev, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Handled {
        if let Some(handled) = self.step_finder(ev, cx, fx) {
            return handled;
        }
        if let Some(a) = super::common::press_commit_as_activate(ev, cx, is_button) {
            return self.step(&a, cx, fx);
        }
        // The remote's Play key on a video plays it, as OK does.
        if let Some(e) = super::common::play_key_card(ev, cx) {
            self.open_elem(e, cx, fx);
            return Handled::Yes;
        }
        // A search's cards are kept while a page shows them (`Store::search_opened`).
        if matches!(self.key, FeedKey::Search { .. }) {
            match ev {
                ScreenEvent::Mount => fx.push(Fx::App(YtFx::FeedOpened(self.key.clone()))),
                ScreenEvent::Unmount => fx.push(Fx::App(YtFx::FeedClosed(self.key.clone()))),
                _ => {}
            }
        }
        match ev {
            ScreenEvent::Mount => {
                fx.push(Fx::App(YtFx::Load(self.key.clone())));
                if let Some(ch) = self.channel() {
                    fx.push(Fx::App(YtFx::LoadChannelInfo(ch.to_string())));
                }
            }
            ScreenEvent::Activate(SUB_BTN) => {
                if let Some(ch) = self.channel() {
                    let now = cx.views.store.subscribed.get(ch).copied().unwrap_or(false);
                    fx.push(Fx::App(YtFx::Act(crate::host::UserAction::Subscribe { channel_id: ch.to_string(), subscribe: !now })));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                }
                return Handled::Yes;
            }
            ScreenEvent::Activate(SHUFFLE_BTN) if self.key.is_queue() => {
                fx.push(Fx::App(YtFx::PlayNextClear));
                return Handled::Yes;
            }
            ScreenEvent::Activate(PLAY_BTN) if self.key.is_queue() => {
                if let Some(v) = cx.views.store.play_next.first() {
                    common::play_from_queue(&v.video_id, fx);
                }
                return Handled::Yes;
            }
            ScreenEvent::Activate(e @ (PLAY_BTN | SHUFFLE_BTN)) => {
                self.play_all(*e == SHUFFLE_BTN, cx, fx);
                return Handled::Yes;
            }
            ScreenEvent::Activate(DL_BTN) => {
                super::menu::ask_download(crate::host::Wanted::List(self.key.clone()), cx, fx);
                return Handled::Yes;
            }
            ScreenEvent::Activate(FILTER_BTN) => {
                if let FeedKey::Search { query, .. } = &self.key {
                    fx.push(Fx::Nav(NavOp::Present(YtArg::SearchFilters(query.clone()))));
                }
                return Handled::Yes;
            }
            ScreenEvent::Activate(FIND_BTN) => {
                self.open_finder(cx, fx);
                return Handled::Yes;
            }
            ScreenEvent::Activate(TIDY_BTN) => {
                fx.push(Fx::Nav(NavOp::Present(YtArg::Ask(crate::host::Question::TidyWatchLater))));
                return Handled::Yes;
            }
            ScreenEvent::Activate(EDIT_BTN) => {
                if let FeedKey::Group(id) = &self.key {
                    fx.push(Fx::Nav(NavOp::Present(YtArg::GroupMenu(id.clone()))));
                }
                return Handled::Yes;
            }
            ScreenEvent::Activate(HOME_BTN) => {
                if let Some(ch) = self.channel().map(str::to_string) {
                    self.set_view(FeedKey::channel_home(&ch), fx);
                }
                return Handled::Yes;
            }
            ScreenEvent::Activate(VIDEOS_BTN) => {
                // (On its videos already, in whichever order: nothing to open.)
                if !self.view().is_some_and(Sort::is_order) {
                    self.set_sort(Sort::Latest, fx);
                }
                return Handled::Yes;
            }
            ScreenEvent::Activate(PIN_BTN) => {
                self.toggle_pin(cx, fx);
                fx.invalidate(plx_machine::present::Provenance::Input);
                return Handled::Yes;
            }
            ScreenEvent::Activate(e) if (SORT_BASE..SORT_BASE + SORTS as u32).contains(e) => {
                self.set_sort(Sort::ALL[(e - SORT_BASE) as usize], fx);
                return Handled::Yes;
            }
            // A Shuffle still waiting for its first video opens nothing once the page is left.
            ScreenEvent::Cover | ScreenEvent::Unmount if playlist_of(&self.key).is_some() => {
                fx.push(Fx::App(YtFx::ShuffleCancel));
            }
            ScreenEvent::Async(..) => fx.invalidate(plx_machine::present::Provenance::Lifecycle),
            _ => {}
        }
        let src = self.src(cx);
        match self.grid.on(ev, cx, &src, fx) {
            Some(CardEvent::Activate(e)) => {
                self.open_elem(e, cx, fx);
                return Handled::Yes;
            }
            Some(CardEvent::Hold(e)) => {
                fx.push(Fx::Nav(NavOp::Present(YtArg::Menu(e))));
                return Handled::Yes;
            }
            Some(CardEvent::Want(_)) => fx.push(Fx::App(YtFx::More(self.key.clone()))),
            None => {}
        }
        match ev {
            ScreenEvent::Input(_) => Handled::No,
            _ => Handled::Yes,
        }
    }
}

impl Focusable<YtHost> for FeedScreen {
    fn groups(&self, cx: &Cx<'_, YtHost>, out: &mut Vec<GroupSpec>) {
        if let Some(find) = self.finder() {
            return find.groups(cx, out);
        }
        let buttons = self.buttons(cx);
        for id in [G_ACT, G_BTN] {
            let mut row = buttons.iter().filter(|b| is_action(b.elem) == (id == G_ACT));
            let len = row.clone().count();
            let Some(first) = row.next() else { continue };
            let last = row.next_back().unwrap_or(first);
            out.push(GroupSpec {
                id,
                kind: plx_ui::screen::GroupKind::Row { wrap: false },
                seat: plx_ui::screen::Seat::First,
                reachable: plx_ui::screen::AxisMask::BOTH,
                // The end of a line is its end: the other line is up or down, never sideways.
                edge: {
                    use plx_ui::screen::EdgeRule::{Geometric, Stop};
                    [Geometric, Geometric, Stop, Stop]
                },
                extent: Rect::new(first.rect.x, first.rect.y, last.rect.x + last.rect.w - first.rect.x, first.rect.h),
                len,
                elem: plx_ui::screen::ElemKind::Control,
            });
        }
        // While the cards are on their way the grid still counts one: a page entered with nothing
        // to seat got no focus at all, and nothing seated it when the cards came (#75: Library ›
        // Playlists the first time). Seated on that stand-in, `reconcile` moves it to the first
        // card once they are there.
        out.push(self.grid.group_spec(G, self.src(cx).cards.len().max(1)));
    }
    fn group_of(&self, key: &u32, cx: &Cx<'_, YtHost>) -> Option<GroupId> {
        if let Some(find) = self.finder() {
            return find.group_of(key, cx);
        }
        Some(if is_action(*key) { G_ACT } else if is_button(*key) { G_BTN } else { G })
    }
    fn neighbour(&self, key: FocusKey<u32>, dir: Dir, cx: &Cx<'_, YtHost>) -> Step<u32> {
        if let Some(find) = self.finder() {
            return find.neighbour(key, dir, cx);
        }
        let buttons = self.buttons(cx);
        // The way up to the line over the cards, or down to it: the open tab, else its first button.
        let line = buttons.iter().filter(|b| !is_action(b.elem));
        let line = line.clone().find(|b| b.tab && b.look.on).or(line.clone().next()).map(|b| b.elem);
        if let Some(from) = buttons.iter().find(|b| b.elem == key.elem) {
            let to = |e: Option<u32>| e.map_or(Step::Edge, |e| Step::Move(FocusKey { entry: self.entry, elem: e }));
            let action = is_action(key.elem);
            let row: Vec<&Button> = buttons.iter().filter(|b| is_action(b.elem) == action).collect();
            let i = row.iter().position(|b| b.elem == key.elem).unwrap_or(0);
            return match dir {
                Dir::Down if action => to(line),
                Dir::Down => to(self.src(cx).cards.first().map(|c| c.elem)),
                // To the button beside the name that is nearest above.
                Dir::Up if !action => {
                    let off = |b: &Button| (b.rect.x + b.rect.w / 2.0 - from.rect.x - from.rect.w / 2.0).abs();
                    to(buttons.iter().filter(|b| is_action(b.elem)).min_by(|a, b| off(a).total_cmp(&off(b))).map(|b| b.elem))
                }
                Dir::Left => to(i.checked_sub(1).map(|i| row[i].elem)),
                Dir::Right => to(row.get(i + 1).map(|b| b.elem)),
                _ => Step::Edge,
            };
        }
        let src = self.src(cx);
        match self.grid.neighbour(&src, key, dir) {
            Step::Edge if dir == Dir::Up && line.is_some() => Step::Move(FocusKey { entry: self.entry, elem: line.unwrap_or_default() }),
            Step::Edge if dir == Dir::Right => common::next_row_start(src.cards, key).map_or(Step::Edge, Step::Move),
            s => s,
        }
    }
    fn place(&self, key: &u32, cx: &Cx<'_, YtHost>, at: At) -> Option<Placed> {
        if let Some(find) = self.finder() {
            return find.place(key, cx, at);
        }
        if let Some((i, b)) = self.buttons(cx).iter().enumerate().find(|(_, b)| b.elem == *key) {
            return Some(Placed { rect: b.rect, rest_rect: b.rect, clip: Rect::new(0.0, 0.0, 1920.0, 1080.0), index: Some(i as u32) });
        }
        self.grid.place(cx, &self.src(cx), key, at)
    }
    fn reconcile(&self, want: FocusKey<u32>, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        if let Some(find) = self.finder() {
            return find.reconcile(want, cx);
        }
        if let Some(elem) = self.focus_req.take() {
            return FocusKey { entry: self.entry, elem };
        }
        let src = self.src(cx);
        if src.cards.iter().any(|c| c.elem == want.elem) || self.buttons(cx).iter().any(|b| b.elem == want.elem) {
            return want;
        }
        src.cards.first().map_or(want, |c| FocusKey { entry: self.entry, elem: c.elem })
    }
    fn seat(&self, g: GroupId, from: Placed, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        if let Some(find) = self.finder() {
            return find.seat(g, from, cx);
        }
        let src = self.src(cx);
        self.grid.seat(&src, from).unwrap_or(FocusKey { entry: self.entry, elem: src.cards.first().map_or(0, |c| c.elem) })
    }
}

impl Screen<YtHost> for FeedScreen {
    fn name(&self) -> &'static str {
        "feed"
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
        let aside = self.stand_aside(p.is_recording());
        let src = self.src(cx);
        let cards = p.alpha(self.seen * aside.map_or(1.0, |a| a.cards));
        // A playlist's page takes the colours of its first picture: a small piece of it, stretched
        // over the head and sunk into the page.
        if has_art(&self.key) {
            let tex = src.cards.iter().find(|c| !c.thumb.is_empty()).map_or(0, |c| plx_ui::tex::resolve_wh_on(0, &c.thumb, 480, 270, false).0);
            let y = -self.grid.scroll();
            if tex != 0 && y > -620.0 {
                let r = Rect::new(0.0, y, 1920.0, 620.0);
                p.tex_uv(tex, [0.485, 0.30, 0.515, 0.33], r, 0.0, ui::dimmed([0.62, 0.62, 0.62, 1.0]));
                ui::bg_veil(p, r, crate::looks::wash(0.30), 1.0);
            }
        }
        if aside.is_some_and(|a| a.cards <= 0.0) {
            // What was found on the channel stands there.
        } else if src.cards.is_empty() {
            self.arrival.draw(false, cx.views.now_ms);
            common::empty_state(cards.translate(0.0, aside.map_or(self.under, |a| a.top - grid_top(&self.key))), f.measure, cx.views.store.feed(&self.key), common::empty_text(&self.key), if is_channel(&self.key) { Rect::new(LEFT, 540.0, 1920.0 - 2.0 * LEFT, 440.0) } else { Rect::new(LEFT, 170.0, 1920.0 - 2.0 * LEFT, 800.0) }, cx.views.now_ms);
        } else {
            ui::reset_focused_caption();
            let coming = self.arrival.draw(true, cx.views.now_ms);
            self.grid.draw(f, cards, &src);
            ui::draw_focused_caption(p, f.measure, 20.0);
            drop(coming);
            if !self.waiting && aside.is_none() {
                self.grid.record_stops(f, cards, &src);
            }
        }
        if let Some(a) = aside {
            return self.draw_finder(f, a);
        }
        self.draw_head(f);
        if cx.views.store.settings.clock_on_pages {
            common::clock_line(p, cx, common::clock_rect(cx, crate::layout::Corner { right: true, bottom: true }));
        }
        common::toast(p, cx);
    }
    fn redraw_focused(&self, f: &mut DrawFrame<'_, '_, YtHost>, focus: Option<FocusKey<u32>>) {
        if let Some(find) = self.finder() {
            return find.redraw_focused(f, focus);
        }
        let p = f.painter;
        let src = self.src(f.cx);
        self.grid.redraw_focused(f, p, &src, focus);
    }
    fn render(&self) -> RenderStrategy {
        RenderStrategy::Page
    }
}
