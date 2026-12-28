//! The order of the tabs, and moving one in the bar itself: held OK lifts it, Left and Right carry
//! it, OK drops it and BACK takes it back to where it was.
//!
//! `Settings::sections` lists the sections that are tabs, in their order. A pinned channel or
//! playlist that was moved stands in it too, as `pin:` and its id; one that was not comes after
//! all the others.

use std::sync::Mutex;

/// Before the id of a pinned page, in the order of the tabs.
const PIN: &str = "pin:";

pub fn pin_key(id: &str) -> String {
    format!("{PIN}{id}")
}

/// The pinned page `key` stands for.
pub fn pinned_id(key: &str) -> Option<&str> {
    key.strip_prefix(PIN)
}

/// The keys of the tabs on the bar, in order. `pins`: the ids of the pinned pages that show now.
pub fn on_bar(sections: &[String], pins: &[&str], allowed: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = sections
        .iter()
        .filter(|k| match pinned_id(k) {
            Some(id) => pins.contains(&id),
            None => allowed(k),
        })
        .cloned()
        .collect();
    if out.iter().all(|k| pinned_id(k).is_some()) {
        out.insert(0, "home".into());
    }
    for id in pins {
        let key = pin_key(id);
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

/// `old` with the keys in `shown` put in that order. The others (a section this viewer cannot
/// open, the bell, another account's pin) stay behind the key they followed.
pub fn arranged(old: &[String], shown: &[String]) -> Vec<String> {
    let mut out = shown.to_vec();
    for (i, k) in old.iter().enumerate().filter(|(_, k)| !shown.contains(k)) {
        let at = i.checked_sub(1).and_then(|p| out.iter().position(|o| *o == old[p])).map_or(0, |p| p + 1);
        out.insert(at, k.clone());
    }
    out
}

/// `old` once the tabs on the bar were dropped as `shown`, without `away` (put away under "More").
pub fn dropped(old: &[String], shown: &[String], away: Option<&str>) -> Vec<String> {
    let old: Vec<String> = old.iter().filter(|k| Some(k.as_str()) != away).cloned().collect();
    arranged(&old, shown)
}

/// A tab lifted off the bar.
#[derive(Clone, Debug)]
pub struct Carry<T> {
    /// The bar as it was, and as it is now. What stands after `more` is put away under it.
    was: Vec<T>,
    order: Vec<T>,
    more: T,
    at: usize,
    may_leave: bool,
}

impl<T: Clone + PartialEq> Carry<T> {
    /// The tab `at` of `tabs`, of which `more` is the last. `may_leave`: it can be put away.
    pub fn lift(tabs: Vec<T>, more: T, at: usize, may_leave: bool) -> Self {
        Carry { was: tabs.clone(), order: tabs, more, at, may_leave }
    }

    /// One place to the left (-1) or right (1). False at the end of its way.
    pub fn step(&mut self, dir: i32) -> bool {
        let to = self.at as i32 + dir.signum();
        if to < 0 || to as usize >= self.order.len() || to as usize == self.at {
            return false;
        }
        let to = to as usize;
        if self.order[to] == self.more && !self.may_leave {
            return false;
        }
        self.order.swap(self.at, to);
        self.at = to;
        true
    }

    /// On to place `to`, as far as it goes.
    pub fn go(&mut self, to: usize) {
        while self.at != to && self.step(if to > self.at { 1 } else { -1 }) {}
    }

    pub fn order(&self) -> &[T] {
        &self.order
    }

    /// Where the tab is in [`Self::order`].
    pub fn at(&self) -> usize {
        self.at
    }

    /// Where it was lifted.
    pub fn from(&self) -> usize {
        self.was.iter().position(|t| *t == self.order[self.at]).unwrap_or(self.at)
    }

    fn more_at(&self) -> usize {
        self.order.iter().position(|t| *t == self.more).unwrap_or(self.order.len())
    }

    /// It is past "More": dropped here it goes under it.
    pub fn away(&self) -> bool {
        self.at > self.more_at()
    }

    /// The tabs that stay on the bar, without "More".
    pub fn kept(&self) -> &[T] {
        &self.order[..self.more_at()]
    }

    pub fn moved(&self) -> bool {
        self.order != self.was
    }

    /// The same tabs, in whatever order, are still there to be put in order.
    pub fn fits(&self, tabs: &[T]) -> bool {
        tabs == self.was
    }
}

/// The orders before the last moves, for "Undo the last move".
#[derive(Default)]
pub struct History(Vec<(Vec<String>, Vec<String>)>);

/// Moves that can be taken back.
const KEPT: usize = 20;

impl History {
    pub const fn new() -> Self {
        History(Vec::new())
    }

    pub fn note(&mut self, before: Vec<String>, after: Vec<String>) {
        if before == after {
            return;
        }
        if self.0.len() == KEPT {
            self.0.remove(0);
        }
        self.0.push((before, after));
    }

    /// The order before the last move, while the tabs still are as that move left them (not
    /// changed in Settings since, nor another account's).
    pub fn last(&self, now: &[String]) -> Option<&Vec<String>> {
        self.0.last().filter(|(_, after)| after == now).map(|(before, _)| before)
    }

    /// The last move was taken back.
    pub fn undone(&mut self) {
        self.0.pop();
    }
}

static HISTORY: Mutex<History> = Mutex::new(History::new());

pub fn history() -> std::sync::MutexGuard<'static, History> {
    HISTORY.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn a_pin_that_was_never_moved_comes_last_and_a_moved_one_stands_in_its_place() {
        let on = |s: &str, pins: &[&str]| on_bar(&v(s), pins, |_| true);
        assert_eq!(on("home shorts", &["A", "B"]), v("home shorts pin:A pin:B"));
        assert_eq!(on("home pin:B shorts", &["A", "B"]), v("home pin:B shorts pin:A"));
    }

    #[test]
    fn the_bar_leaves_out_what_the_viewer_cannot_open() {
        let on = on_bar(&v("home pin:gone subscriptions library"), &[], |k| k != "subscriptions");
        assert_eq!(on, v("home library"));
    }

    #[test]
    fn a_bar_without_a_section_gets_home() {
        assert_eq!(on_bar(&[], &[], |_| true), v("home"));
        assert_eq!(on_bar(&v("pin:A"), &["A"], |_| true), v("home pin:A"));
    }

    #[test]
    fn what_the_viewer_does_not_see_stays_behind_what_it_followed() {
        let old = v("home subscriptions library downloads notifications");
        // Signed out: no Subscriptions, no bell.
        assert_eq!(arranged(&old, &v("downloads home library")), v("downloads notifications home subscriptions library"));
        assert_eq!(arranged(&v("hidden home"), &v("home")), v("hidden home"));
        assert_eq!(arranged(&v("home shorts"), &v("home pin:A shorts")), v("home pin:A shorts"));
    }

    #[test]
    fn a_tab_put_away_leaves_the_list_and_the_bell_stays() {
        let old = v("home shorts notifications library");
        assert_eq!(dropped(&old, &v("home library"), Some("shorts")), v("home notifications library"));
        assert_eq!(dropped(&old, &v("library home shorts"), None), v("library home shorts notifications"));
    }

    fn carry(at: usize, may_leave: bool) -> Carry<char> {
        Carry::lift("abcM".chars().collect(), 'M', at, may_leave)
    }
    fn walk(c: &mut Carry<char>, dirs: &[i32]) -> String {
        for d in dirs {
            c.step(*d);
        }
        c.order().iter().collect()
    }

    #[test]
    fn a_carried_tab_trades_places_with_its_neighbours() {
        let mut c = carry(1, true);
        assert!(!c.moved());
        assert_eq!(walk(&mut c, &[1]), "acbM");
        assert!(c.moved() && c.at() == 2);
        assert_eq!(walk(&mut c, &[-1, -1]), "bacM");
        assert!(!c.step(-1), "the left end");
        assert_eq!(c.kept(), ['b', 'a', 'c']);
        assert_eq!(c.from(), 1);
        c.go(2);
        assert_eq!(c.order(), ['a', 'c', 'b', 'M']);
    }

    #[test]
    fn a_tab_back_in_its_place_was_not_moved() {
        let mut c = carry(1, true);
        walk(&mut c, &[1, -1]);
        assert!(!c.moved());
    }

    #[test]
    fn past_more_a_tab_is_put_away_and_can_come_back() {
        let mut c = carry(2, true);
        assert_eq!(walk(&mut c, &[1]), "abMc");
        assert!(c.away() && !c.step(1));
        assert_eq!(c.kept(), ['a', 'b']);
        walk(&mut c, &[-1]);
        assert!(!c.away() && !c.moved());
    }

    #[test]
    fn a_tab_that_must_stay_stops_before_more() {
        let mut c = carry(2, false);
        assert!(!c.step(1));
        assert_eq!(walk(&mut c, &[1]), "abcM");
    }

    #[test]
    fn a_change_of_the_tabs_meanwhile_is_noticed() {
        let mut c = carry(0, true);
        c.step(1);
        assert!(c.fits(&['a', 'b', 'c', 'M']));
        assert!(!c.fits(&['a', 'b', 'M']));
    }

    #[test]
    fn moves_are_undone_one_by_one_until_something_else_changed_the_tabs() {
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
    fn a_drop_in_the_same_place_is_nothing_to_undo_and_old_moves_go() {
        let mut h = History::new();
        h.note(v("a b"), v("a b"));
        assert_eq!(h.last(&v("a b")), None);
        for i in 0..50 {
            h.note(vec![i.to_string()], vec![(i + 1).to_string()]);
        }
        assert_eq!(h.0.len(), KEPT);
    }
}
