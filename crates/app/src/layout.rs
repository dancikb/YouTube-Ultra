//! Where things stand on the home screen, as the viewer put them: the edge the bar is on, the rows
//! of Home, the round buttons and the clock. "Edit screen" (`screens/browse/edit.rs`) changes it
//! in place. What was never touched is as the app comes.

use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

/// The edge of the screen the bar is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// The room the bar leaves for the page.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Page {
    /// Free at the left and at the right of the cards.
    pub left: f32,
    pub right: f32,
    /// Where the first titled row begins, and the first row of a grid of cards.
    pub rows_top: f32,
    pub grid_top: f32,
    /// The line a grid's rows stop at when scrolled up.
    pub line: f32,
    /// Kept free under the last row.
    pub foot: f32,
}

impl Page {
    pub fn width(&self) -> f32 {
        1920.0 - self.left - self.right
    }
}

impl Edge {
    const ALL: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

    pub fn name(self) -> &'static str {
        match self {
            Edge::Top => "top",
            Edge::Bottom => "bottom",
            Edge::Left => "left",
            Edge::Right => "right",
        }
    }

    pub fn named(name: &str) -> Edge {
        Self::ALL.into_iter().find(|e| e.name() == name).unwrap_or(Edge::Top)
    }

    /// The bar runs down a side of the screen.
    pub fn upright(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }

    pub fn page(self) -> Page {
        /// A side bar's strip of icons, and the air beside it.
        const SIDE: f32 = 156.0;
        let top = Page { left: 64.0, right: 64.0, rows_top: 124.0, grid_top: 158.0, line: 96.0, foot: 54.0 };
        let free = Page { rows_top: 30.0, grid_top: 64.0, line: 40.0, ..top };
        match self {
            Edge::Top => top,
            Edge::Bottom => Page { foot: 134.0, ..free },
            Edge::Left => Page { left: SIDE, ..free },
            Edge::Right => Page { right: SIDE, ..free },
        }
    }
}

static EDGE: AtomicU8 = AtomicU8::new(0);

/// The settings in force, each frame (the host).
pub fn set(s: &Settings) {
    EDGE.store(Edge::named(&s.bar_edge) as u8, Ordering::Relaxed);
}

/// Where the bar is now.
pub fn edge() -> Edge {
    Edge::ALL[EDGE.load(Ordering::Relaxed) as usize % 4]
}

// ---------- the rows of Home ----------

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Small,
    #[default]
    Normal,
    Big,
}

/// A row of Home the viewer arranged. YouTube decides which rows there are, and names them only
/// by their titles.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeRow {
    pub title: String,
    pub size: Size,
    pub hidden: bool,
}

/// One row of the page: which of YouTube's it is, and how it is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Row {
    pub at: usize,
    pub size: Size,
    pub hidden: bool,
}

/// The rows titled `titles` (as YouTube sent them) in the viewer's order: those arranged first,
/// then the ones never seen while arranging. `all`: the hidden ones too.
pub fn rows(titles: &[&str], kept: &[HomeRow], all: bool) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::with_capacity(titles.len());
    for k in kept {
        out.extend(titles.iter().enumerate().filter(|(_, t)| **t == k.title).map(|(at, _)| Row { at, size: k.size, hidden: k.hidden }));
    }
    out.extend(titles.iter().enumerate().filter(|(_, t)| !kept.iter().any(|k| k.title == **t)).map(|(at, _)| Row { at, size: Size::Normal, hidden: false }));
    // (A page of nothing but hidden rows would be an empty one.)
    if !all && out.iter().any(|r| !r.hidden) {
        out.retain(|r| !r.hidden);
    }
    out
}

/// Keeps `shown` (titles, each once) as the order of the rows. The rows arranged before that did
/// not come this time stay behind the one they followed.
fn keep_order(kept: &mut Vec<HomeRow>, shown: &[String]) {
    let old: Vec<String> = kept.iter().map(|k| k.title.clone()).collect();
    let rows = crate::tabs::arranged(&old, shown);
    *kept = rows.into_iter().map(|title| kept.iter().find(|k| k.title == title).cloned().unwrap_or(HomeRow { title, ..Default::default() })).collect();
}

/// The row `title` of those `shown` one place up (-1) or down (1).
pub fn move_row(kept: &mut Vec<HomeRow>, shown: &[String], title: &str, dir: i32) {
    let mut shown = shown.to_vec();
    if let Some(i) = shown.iter().position(|t| t == title) {
        let to = i as i32 + dir.signum();
        if to >= 0 && (to as usize) < shown.len() {
            shown.swap(i, to as usize);
        }
    }
    keep_order(kept, &shown);
}

/// The row `title` one size larger (1) or smaller (-1); smaller than small it is hidden, as long
/// as another row is left.
pub fn size_row(kept: &mut Vec<HomeRow>, shown: &[String], title: &str, dir: i32) {
    keep_order(kept, shown);
    let others = kept.iter().any(|k| k.title != title && !k.hidden && shown.contains(&k.title));
    let Some(row) = kept.iter_mut().find(|k| k.title == title) else { return };
    match (row.hidden, row.size, dir > 0) {
        (true, _, true) => (row.hidden, row.size) = (false, Size::Small),
        (true, _, false) => {}
        (_, Size::Small, false) => row.hidden = others,
        (_, Size::Small, true) | (_, Size::Big, false) => row.size = Size::Normal,
        (_, Size::Normal, false) => row.size = Size::Small,
        (_, Size::Normal | Size::Big, true) => row.size = Size::Big,
    }
}

// ---------- the round buttons ----------

pub const BELL: &str = "notifications";
pub const ACCOUNT: &str = "account";
pub const GEAR: &str = "settings";
/// The round buttons that can change places, in their first order.
pub const BUTTONS: [&str; 3] = [BELL, ACCOUNT, GEAR];

/// The viewer's order of [`BUTTONS`], every one in it once.
pub fn buttons(s: &Settings) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    let kept = s.bar_buttons.iter().filter_map(|k| BUTTONS.into_iter().find(|b| b == k));
    for b in kept.chain(BUTTONS) {
        if !v.contains(&b) {
            v.push(b);
        }
    }
    v
}

/// Whether the button is on the bar (the bell also needs somebody signed in).
pub fn button_shown(s: &Settings, b: &str) -> bool {
    match b {
        BELL => s.sections.iter().any(|k| k == BELL),
        ACCOUNT => !s.hide_account,
        _ => true,
    }
}

/// The buttons dropped in this order, those in `hidden` off the bar. One in neither list (the
/// bell, signed out) stays as it was.
pub fn set_buttons(s: &mut Settings, shown: &[String], hidden: &[String]) {
    s.bar_buttons = shown.iter().chain(hidden).cloned().collect();
    s.bar_buttons = buttons(s).into_iter().map(String::from).collect();
    for (keys, on) in [(shown, true), (hidden, false)] {
        for k in keys {
            match k.as_str() {
                ACCOUNT => s.hide_account = !on,
                BELL if on && !button_shown(s, BELL) => s.sections.push(BELL.into()),
                BELL if !on => s.sections.retain(|x| x != BELL),
                _ => {}
            }
        }
    }
}

// ---------- the clock ----------

/// The corner of the clock: at the right, at the bottom.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Corner {
    pub right: bool,
    pub bottom: bool,
}

/// The corners the bar leaves free, in the order the arrows go through them.
pub fn corners(edge: Edge) -> [Corner; 2] {
    let c = |right, bottom| Corner { right, bottom };
    match edge {
        Edge::Top => [c(false, true), c(true, true)],
        Edge::Bottom => [c(false, false), c(true, false)],
        Edge::Left => [c(true, false), c(true, true)],
        Edge::Right => [c(false, false), c(false, true)],
    }
}

/// The free corner that is nearest to the one the viewer chose.
pub fn corner(edge: Edge, chosen: &str) -> Corner {
    let want = Corner { right: !chosen.ends_with('l'), bottom: !chosen.starts_with('t') };
    let [a, b] = corners(edge);
    let same = |c: Corner| (c.right == want.right) as u8 + (c.bottom == want.bottom) as u8;
    if same(a) > same(b) { a } else { b }
}

/// The clock one place on (1) or back (-1): its two corners, then off.
pub fn step_clock(s: &mut Settings, edge: Edge, dir: i32) {
    let places = corners(edge);
    let at = if s.clock_on_pages { (places[1] == corner(edge, &s.clock_corner)) as i32 } else { 2 };
    let to = (at + dir.signum()).clamp(0, 2) as usize;
    match places.get(to) {
        Some(c) => put_clock(s, *c),
        None => s.clock_on_pages = false,
    }
}

/// The clock into one of its corners.
pub fn put_clock(s: &mut Settings, c: Corner) {
    s.clock_on_pages = true;
    s.clock_corner = format!("{}{}", if c.bottom { 'b' } else { 't' }, if c.right { 'r' } else { 'l' });
}

// ---------- the whole of it, and taking changes back ----------

macro_rules! layout {
    ($($field:ident: $type:ty),* $(,)?) => {
        /// All that Edit screen changes, as it stood at one time.
        #[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
        #[serde(default)]
        pub struct Layout {
            $($field: $type),*
        }

        impl Default for Layout {
            fn default() -> Layout {
                Layout::first()
            }
        }

        impl Layout {
            pub fn of(s: &Settings) -> Layout {
                Layout { $($field: s.$field.clone()),* }
            }

            /// Puts it in force again.
            pub fn put(&self, s: &mut Settings) {
                $(s.$field = self.$field.clone();)*
            }
        }
    };
}

layout! {
    sections: Vec<String>,
    bar_edge: String,
    home_rows: Vec<HomeRow>,
    bar_buttons: Vec<String>,
    hide_account: bool,
    clock_on_pages: bool,
    clock_corner: String,
    motion: String,
    look: String,
    card_columns: u8,
    hide_tab_labels: bool,
}

impl Layout {
    /// As the app comes.
    pub fn first() -> Layout {
        Layout::of(&Settings::default())
    }
}

// ---------- several layouts, for different moments ----------
//
// The settings hold the layout in use, as they always did; what is changed is changed in that one.
// The others wait in `Settings::layouts` until they are switched to.

/// The viewer's own layout, the only one there was before.
pub const EVERYDAY: &str = "";
/// A calm one, and one with little on it: made from the everyday one, until they are changed.
const EVENING: &str = "evening";
const SIMPLE: &str = "simple";

/// A layout that is not in use, or one the viewer made (it keeps its place here while in use).
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub name: String,
    pub layout: Layout,
}

/// What the clock switched to, and the layout it goes back to.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Timed {
    pub to: String,
    pub back: String,
}

/// A layout's name as it is shown.
pub fn label(name: &str) -> &str {
    match name {
        EVERYDAY => "Everyday",
        EVENING => "Evening",
        SIMPLE => "Simple",
        n => n,
    }
}

fn is_own(name: &str) -> bool {
    ![EVERYDAY, EVENING, SIMPLE].contains(&name)
}

/// All there are to choose from.
pub fn names(s: &Settings) -> Vec<String> {
    let own = s.layouts.iter().map(|l| l.name.as_str()).filter(|n| is_own(n));
    [EVERYDAY, EVENING, SIMPLE].into_iter().chain(own).map(String::from).collect()
}

/// Whether the layout in use is one the viewer made.
pub fn own_in_use(s: &Settings) -> bool {
    is_own(&s.layout_now)
}

fn saved<'a>(s: &'a Settings, name: &str) -> Option<&'a Layout> {
    s.layouts.iter().find(|l| l.name == name).map(|l| &l.layout)
}

fn everyday(s: &Settings) -> Layout {
    if s.layout_now == EVERYDAY { Layout::of(s) } else { saved(s, EVERYDAY).cloned().unwrap_or_default() }
}

/// How the layout `name` comes, before the viewer changes it.
fn fresh(s: &Settings, name: &str) -> Layout {
    let mut l = match name {
        EVENING | SIMPLE => everyday(s),
        _ => return Layout::first(),
    };
    if name == EVENING {
        l.look = "ink".into();
        l.clock_on_pages = true;
        if l.motion != "still" {
            l.motion = "calm".into();
        }
    } else {
        l.sections.retain(|k| ["home", "subscriptions"].contains(&k.as_str()) || crate::tabs::pinned_id(k).is_some());
        l.card_columns = 3;
        l.hide_tab_labels = false;
    }
    l
}

/// Puts the layout `name` in use. What the one in use is like now is kept for its next time.
pub fn switch(s: &mut Settings, name: &str) {
    if s.layout_now == name || is_own(name) && saved(s, name).is_none() {
        return;
    }
    keep(s);
    let next = saved(s, name).cloned().unwrap_or_else(|| fresh(s, name));
    s.layout_now = name.into();
    next.put(s);
}

fn keep(s: &mut Settings) {
    let (name, now) = (s.layout_now.clone(), Layout::of(s));
    // (One that is as it comes goes on following the everyday one.)
    if [EVENING, SIMPLE].contains(&name.as_str()) && now == fresh(s, &name) {
        s.layouts.retain(|l| l.name != name);
    } else if let Some(l) = s.layouts.iter_mut().find(|l| l.name == name) {
        l.layout = now;
    } else {
        s.layouts.push(Saved { name, layout: now });
    }
}

/// The next (1) or the previous (-1) of all layouts after `name`.
pub fn next_name(s: &Settings, name: &str, dir: i32) -> String {
    let all = names(s);
    let at = all.iter().position(|n| n == name).unwrap_or(0) as i32;
    all[(at + dir).rem_euclid(all.len() as i32) as usize].clone()
}

/// Whether a new layout can have this name.
pub fn name_free(s: &Settings, name: &str) -> bool {
    let same = |n: &str| n.to_lowercase() == name.trim().to_lowercase();
    !name.trim().is_empty() && !names(s).iter().any(|n| same(n) || same(label(n)))
}

/// A new layout, like the one in use, and in use from now on.
pub fn add(s: &mut Settings, name: &str) {
    if name_free(s, name) {
        keep(s);
        s.layout_now = name.trim().into();
        keep(s);
    }
}

/// Deletes the layout in use, if it is the viewer's own: the everyday one takes its place.
pub fn remove_in_use(s: &mut Settings) {
    let name = s.layout_now.clone();
    if !is_own(&name) {
        return;
    }
    switch(s, EVERYDAY);
    s.layouts.retain(|l| l.name != name);
    if s.layout_for_time == name {
        s.layout_for_time = EVENING.into();
        s.layout_by_time = false;
    }
    if let Some(t) = &mut s.layout_timed {
        if t.back == name {
            t.back = EVERYDAY.into();
        }
    }
}

/// The layout in use as it comes.
pub fn start_over(s: &mut Settings) {
    fresh(s, &s.layout_now.clone()).put(s);
}

/// Goes over to the layout for this time of the day (in hours), and back once the time is over.
/// Only as the time begins and ends: what the viewer switches to meanwhile stays. True: the
/// settings changed.
pub fn follow_time(s: &mut Settings, hour: u8) -> bool {
    let (from, until) = (s.layout_from, s.layout_until);
    let now = if from <= until { (from..until).contains(&hour) } else { hour >= from || hour < until };
    let want = (s.layout_by_time && now).then(|| s.layout_for_time.clone()).filter(|n| names(s).contains(n));
    if s.layout_timed.as_ref().map(|t| &t.to) == want.as_ref() {
        return false;
    }
    if let Some(t) = s.layout_timed.take() {
        if s.layout_now == t.to {
            switch(s, &t.back);
        }
    }
    if let Some(to) = want {
        let back = s.layout_now.clone();
        switch(s, &to);
        s.layout_timed = Some(Timed { to, back });
    }
    forget();
    true
}

/// All about the layouts at one time, so that what was tried on can be put back.
#[derive(Clone, PartialEq, Debug)]
pub struct Moment {
    now: String,
    layout: Layout,
    others: Vec<Saved>,
}

impl Moment {
    pub fn of(s: &Settings) -> Moment {
        Moment { now: s.layout_now.clone(), layout: Layout::of(s), others: s.layouts.clone() }
    }

    pub fn put(self, s: &mut Settings) {
        s.layout_now = self.now;
        s.layouts = self.others;
        self.layout.put(s);
    }

    pub fn home_rows(&self) -> &[HomeRow] {
        &self.layout.home_rows
    }
}

// ---------- taking changes back ----------

/// The layouts before the last changes.
pub struct History<T>(Vec<(T, T)>);

/// Changes that can be taken back.
const KEPT: usize = 20;

impl<T: PartialEq> History<T> {
    pub const fn new() -> Self {
        History(Vec::new())
    }

    pub fn note(&mut self, before: T, after: T) {
        if before == after {
            return;
        }
        if self.0.len() == KEPT {
            self.0.remove(0);
        }
        self.0.push((before, after));
    }

    /// What was before the last change, while things still are as that change left them (not
    /// changed in Settings since, nor another account's).
    pub fn last(&self, now: &T) -> Option<&T> {
        self.0.last().filter(|(_, after)| after == now).map(|(before, _)| before)
    }

    /// The last change was taken back.
    pub fn undone(&mut self) {
        self.0.pop();
    }
}

static HISTORY: Mutex<History<Layout>> = Mutex::new(History::new());

fn history() -> std::sync::MutexGuard<'static, History<Layout>> {
    HISTORY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Changes the layout, so that it can be taken back.
pub fn change(s: &mut Settings, f: impl FnOnce(&mut Settings)) {
    let before = Moment::of(s);
    f(s);
    changed(s, before);
}

/// The layout was `before`, and the change that began then is done.
pub fn changed(s: &Settings, before: Moment) {
    // Undo is about one layout: it must not put one's changes into another.
    if before.now != s.layout_now {
        return forget();
    }
    history().note(before.layout, Layout::of(s));
}

/// Nothing can be taken back any more.
fn forget() {
    history().0.clear();
}

pub fn can_undo(s: &Settings) -> bool {
    history().last(&Layout::of(s)).is_some()
}

pub fn undo(s: &mut Settings) {
    let mut h = history();
    if let Some(before) = h.last(&Layout::of(s)).cloned() {
        before.put(s);
        h.undone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn order(titles: &str, kept: &[HomeRow], all: bool) -> String {
        let t: Vec<&str> = titles.split_whitespace().collect();
        rows(&t, kept, all).iter().map(|r| t[r.at]).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn untouched_rows_come_as_youtube_sends_them() {
        assert_eq!(order("a b c", &[], false), "a b c");
    }

    #[test]
    fn a_moved_row_keeps_its_place_and_new_ones_join_at_the_end() {
        let mut kept = Vec::new();
        move_row(&mut kept, &v("a b c"), "c", -1);
        assert_eq!(order("a b c", &kept, false), "a c b");
        // Another day: other rows, in another order.
        assert_eq!(order("new b c a", &kept, false), "a c b new");
        assert_eq!(order("b new a", &kept, false), "a b new");
        // One that did not come keeps its place while the others move.
        move_row(&mut kept, &v("a b"), "b", -1);
        assert_eq!(order("a b c", &kept, false), "b a c");
        move_row(&mut kept, &v("b a c"), "b", -1);
        assert_eq!(order("a b c", &kept, false), "b a c", "the first one goes no further");
    }

    #[test]
    fn a_row_goes_through_its_sizes_and_past_small_it_is_hidden() {
        let (mut kept, shown) = (Vec::new(), v("a b"));
        let now = |k: &[HomeRow]| k.iter().find(|k| k.title == "a").map(|k| (k.size, k.hidden)).unwrap();
        size_row(&mut kept, &shown, "a", 1);
        assert_eq!(now(&kept), (Size::Big, false));
        for _ in 0..3 {
            size_row(&mut kept, &shown, "a", -1);
        }
        assert_eq!(now(&kept), (Size::Small, true));
        assert_eq!((order("a b", &kept, false), order("a b", &kept, true)), ("b".into(), "a b".into()));
        // The last one stays.
        for _ in 0..4 {
            size_row(&mut kept, &shown, "b", -1);
        }
        assert_eq!(order("a b", &kept, false), "b");
        size_row(&mut kept, &shown, "a", 1);
        assert_eq!(now(&kept), (Size::Small, false));
    }

    #[test]
    fn a_day_with_nothing_but_hidden_rows_shows_them() {
        let kept = [HomeRow { title: "a".into(), hidden: true, ..Default::default() }];
        assert_eq!(order("a", &kept, false), "a");
    }

    #[test]
    fn two_rows_of_one_name_go_together() {
        let mut kept = Vec::new();
        move_row(&mut kept, &v("a b"), "a", 1);
        assert_eq!(order("a a b", &kept, false), "b a a");
    }

    #[test]
    fn the_buttons_come_in_the_viewers_order_and_the_gear_always() {
        let mut s = Settings::default();
        assert_eq!(buttons(&s), BUTTONS);
        set_buttons(&mut s, &v("settings notifications"), &v("account"));
        assert_eq!(buttons(&s), [GEAR, BELL, ACCOUNT]);
        assert!(s.hide_account && button_shown(&s, BELL));
        set_buttons(&mut s, &v("account settings"), &v("notifications"));
        assert!(!s.hide_account && !button_shown(&s, BELL) && button_shown(&s, GEAR));
        // Signed out there is no bell to put anywhere.
        set_buttons(&mut s, &v("settings account"), &[]);
        assert!(!button_shown(&s, BELL));
        s.bar_buttons = v("nonsense account account");
        assert_eq!(buttons(&s), [ACCOUNT, BELL, GEAR]);
    }

    #[test]
    fn the_clock_stays_out_of_the_bars_way() {
        let c = |right, bottom| Corner { right, bottom };
        assert_eq!(corner(Edge::Top, "br"), c(true, true), "where it always was");
        assert_eq!(corner(Edge::Bottom, "br"), c(true, false));
        assert_eq!(corner(Edge::Bottom, "bl"), c(false, false));
        assert_eq!(corner(Edge::Left, "tl"), c(true, false));
        assert_eq!(corner(Edge::Right, "br"), c(false, true));
    }

    #[test]
    fn the_clock_goes_through_its_corners_and_off() {
        let mut s = Settings { clock_on_pages: true, ..Default::default() };
        step_clock(&mut s, Edge::Top, 1);
        assert!(!s.clock_on_pages);
        step_clock(&mut s, Edge::Top, -1);
        assert_eq!((s.clock_on_pages, s.clock_corner.as_str()), (true, "br"));
        step_clock(&mut s, Edge::Top, -1);
        step_clock(&mut s, Edge::Top, -1);
        assert_eq!((s.clock_on_pages, s.clock_corner.as_str()), (true, "bl"));
    }

    #[test]
    fn changes_are_undone_one_by_one_until_something_else_changed() {
        let mut h = History::new();
        h.note(v("a b c"), v("b a c"));
        h.note(v("b a c"), v("b c a"));
        assert_eq!(h.last(&v("b c a")), Some(&v("b a c")));
        assert_eq!(h.last(&v("c b a")), None, "changed in Settings");
        h.undone();
        assert_eq!(h.last(&v("b a c")), Some(&v("a b c")));
        h.undone();
        assert_eq!(h.last(&v("a b c")), None);
    }

    #[test]
    fn a_drop_in_the_same_place_is_nothing_to_undo_and_old_changes_go() {
        let mut h = History::new();
        h.note(1, 1);
        assert_eq!(h.last(&1), None);
        for i in 0..50 {
            h.note(i, i + 1);
        }
        assert_eq!(h.0.len(), KEPT);
    }

    #[test]
    fn a_layout_comes_back_whole() {
        let mut s = Settings::default();
        let before = Layout::of(&s);
        assert_eq!(before, Layout::first());
        s.bar_edge = "left".into();
        s.sections.reverse();
        step_clock(&mut s, Edge::Left, -1);
        size_row(&mut s.home_rows, &v("a b"), "a", 1);
        assert_ne!(Layout::of(&s), before);
        before.put(&mut s);
        assert_eq!(Layout::of(&s), before);
    }

    /// Through the file and back.
    fn saved_and_read(s: &Settings) -> Settings {
        Settings::from_json(Some(serde_json::to_value(s).unwrap()))
    }

    #[test]
    fn a_viewer_with_one_layout_sees_no_change() {
        // A file from before there were layouts.
        let mut s = Settings::from_json(Some(serde_json::json!({ "look": "arcade", "sections": ["home", "music"] })));
        let before = Layout::of(&s);
        assert_eq!((s.layout_now.as_str(), names(&s).len()), (EVERYDAY, 3));
        for hour in 0..24 {
            assert!(!follow_time(&mut s, hour));
        }
        assert_eq!(Layout::of(&s), before);
        assert!(s.layouts.is_empty());
    }

    #[test]
    fn each_layout_keeps_its_own_changes() {
        let mut s = Settings { bar_edge: "left".into(), ..Default::default() };
        let mine = Layout::of(&s);
        switch(&mut s, EVENING);
        assert_eq!((s.look.as_str(), s.motion.as_str(), s.bar_edge.as_str()), ("ink", "calm", "left"));
        s.look = "aura".into();
        let mut s = saved_and_read(&s);
        switch(&mut s, SIMPLE);
        // Made from the everyday one, not from the one before it.
        assert_eq!((s.look.as_str(), s.motion.as_str(), s.card_columns), ("glass", "lively", 3));
        assert_eq!(s.sections, v("home subscriptions"));
        switch(&mut s, EVERYDAY);
        assert_eq!(Layout::of(&s), mine);
        switch(&mut s, EVENING);
        assert_eq!(s.look, "aura");
        switch(&mut s, "no such layout");
        assert_eq!(s.layout_now, EVENING);
    }

    #[test]
    fn one_that_was_not_changed_follows_the_everyday_one() {
        let mut s = Settings::default();
        switch(&mut s, SIMPLE);
        switch(&mut s, EVERYDAY);
        s.bar_edge = "right".into();
        switch(&mut s, SIMPLE);
        assert_eq!(s.bar_edge, "right");
    }

    #[test]
    fn going_through_all_of_them_comes_back_to_the_same() {
        let mut s = Settings::default();
        add(&mut s, "Movie night");
        s.look = "aura".into();
        let before = Layout::of(&s);
        for _ in 0..names(&s).len() {
            let next = next_name(&s, &s.layout_now, 1);
            switch(&mut s, &next);
        }
        assert_eq!((s.layout_now.as_str(), Layout::of(&s)), ("Movie night", before));
        assert_eq!(names(&s).len(), 4);
    }

    #[test]
    fn a_new_layout_begins_as_a_copy_and_goes_again() {
        let mut s = Settings { look: "daylight".into(), ..Default::default() };
        for no in ["", " ", "Evening", "everyday", "SIMPLE"] {
            assert!(!name_free(&s, no), "{no}");
        }
        add(&mut s, " Weekend ");
        assert_eq!((s.layout_now.as_str(), s.look.as_str()), ("Weekend", "daylight"));
        assert!(!name_free(&s, "weekend") && own_in_use(&s));
        s.look = "arcade".into();
        s.layout_for_time = "Weekend".into();
        s.layout_by_time = true;
        remove_in_use(&mut s);
        assert_eq!((s.layout_now.as_str(), s.look.as_str()), (EVERYDAY, "daylight"));
        assert_eq!(names(&s).len(), 3);
        assert!(!s.layout_by_time);
        remove_in_use(&mut s);
        assert_eq!(names(&s).len(), 3, "those that come with the app stay");
    }

    fn evening() -> Settings {
        Settings { layout_by_time: true, layout_from: 20, layout_until: 6, ..Default::default() }
    }

    #[test]
    fn the_clock_switches_in_the_evening_and_back_in_the_morning() {
        let mut s = evening();
        assert!(!follow_time(&mut s, 19));
        assert!(follow_time(&mut s, 20));
        assert_eq!(s.layout_now, EVENING);
        // The app was closed meanwhile.
        let mut s = saved_and_read(&s);
        assert!(!follow_time(&mut s, 23) && !follow_time(&mut s, 5));
        assert!(follow_time(&mut s, 6));
        assert_eq!((s.layout_now.as_str(), s.layout_timed), (EVERYDAY, None));
    }

    #[test]
    fn the_viewers_own_switch_wins_until_the_next_time() {
        let mut s = evening();
        follow_time(&mut s, 21);
        switch(&mut s, SIMPLE);
        assert!(!follow_time(&mut s, 22));
        assert_eq!(s.layout_now, SIMPLE);
        follow_time(&mut s, 7);
        assert_eq!(s.layout_now, SIMPLE);
        follow_time(&mut s, 20);
        assert_eq!(s.layout_now, EVENING);
        // Back to what it was then; and off at once when the option goes off.
        s.layout_by_time = false;
        follow_time(&mut s, 21);
        assert_eq!(s.layout_now, SIMPLE);
    }

    #[test]
    fn another_layout_or_other_hours_apply_at_once() {
        let mut s = evening();
        follow_time(&mut s, 21);
        s.layout_for_time = SIMPLE.into();
        assert!(follow_time(&mut s, 21));
        assert_eq!(s.layout_timed, Some(Timed { to: SIMPLE.into(), back: EVERYDAY.into() }));
        s.layout_from = 22;
        follow_time(&mut s, 21);
        assert_eq!(s.layout_now, EVERYDAY);
        (s.layout_from, s.layout_until) = (9, 12);
        follow_time(&mut s, 9);
        assert_eq!(s.layout_now, SIMPLE);
        follow_time(&mut s, 12);
        assert_eq!(s.layout_now, EVERYDAY);
        // From and until the same hour: never.
        (s.layout_from, s.layout_until) = (9, 9);
        assert!((0..24).all(|h| !follow_time(&mut s, h)));
    }

    #[test]
    fn a_layout_changes_nothing_that_limits_a_viewer() {
        let mut s = Settings { child_mode: true, approved_only: true, watch_limit_mins: 60, settings_pin: "hash".into(), ..evening() };
        let limits = |s: &Settings| {
            let mut m = serde_json::to_value(s).unwrap();
            let layout = serde_json::to_value(Layout::of(s)).unwrap();
            let own = ["layouts", "layout_now", "layout_timed"].map(String::from);
            for k in layout.as_object().unwrap().keys().chain(&own) {
                m.as_object_mut().unwrap().remove(k);
            }
            m
        };
        let before = limits(&s);
        for name in [EVENING, SIMPLE, EVERYDAY] {
            switch(&mut s, name);
            assert_eq!(limits(&s), before);
        }
        follow_time(&mut s, 23);
        assert_eq!(limits(&s), before);
        let layout = serde_json::to_value(Layout::first()).unwrap();
        for k in ["child_mode", "approved_only", "approved_channels", "watch_limit_mins", "settings_pin"] {
            assert!(layout.get(k).is_none(), "{k}");
        }
    }

    #[test]
    fn what_was_tried_on_is_put_back_with_its_name() {
        let mut s = Settings::default();
        let before = Moment::of(&s);
        switch(&mut s, SIMPLE);
        switch(&mut s, EVENING);
        before.clone().put(&mut s);
        assert_eq!(Moment::of(&s), before);
        assert!(s.layouts.is_empty());
    }

    #[test]
    fn starting_over_is_about_the_layout_in_use() {
        let mut s = Settings { look: "aura".into(), ..Default::default() };
        switch(&mut s, SIMPLE);
        s.bar_edge = "left".into();
        start_over(&mut s);
        assert_eq!((s.bar_edge.as_str(), s.card_columns, s.look.as_str()), ("top", 3, "aura"));
        switch(&mut s, EVERYDAY);
        assert_eq!(s.look, "aura");
        start_over(&mut s);
        assert_eq!(Layout::of(&s), Layout::first());
    }

    #[test]
    fn an_unknown_edge_is_the_top() {
        assert_eq!(Edge::named("middle"), Edge::Top);
        for e in Edge::ALL {
            assert_eq!(Edge::named(e.name()), e);
            assert_eq!(Edge::ALL[e as usize], e);
        }
    }
}
