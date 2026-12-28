//! Moving one of the player's buttons in the player itself, as a tab is moved in the bar
//! (`tabs.rs`): held OK lifts it with a menu beside it, the arrows carry it along its line and to
//! the other one, OK drops it and BACK takes it back to where it was.

use super::hud;
use crate::settings::Settings;
use std::sync::Mutex;

type History = crate::layout::History<Vec<String>>;

/// The cluster at the top right and the row above the seek bar, by the settings' names.
pub(super) type Lines = [Vec<String>; 2];

/// More buttons in the cluster leave the title no room.
pub(super) const TOP_MOST: usize = 12;

pub(super) fn lines(s: &Settings) -> Lines {
    [s.player_top.clone(), s.player_bar.clone()]
}

/// A lifted button. The lines are the settings' whole ones: a button that does not show now (no
/// chapters in this video) stays among its neighbours, and may come and go meanwhile.
#[derive(Clone, Debug)]
pub(super) struct Carry {
    was: Lines,
    lines: Lines,
    key: String,
    /// The lines before it changed over, while it was not moved along since: the way back leads
    /// to the same place.
    back: Option<Lines>,
    /// The pointer drags it: letting go drops it.
    pub dragged: bool,
}

impl Carry {
    pub fn lift(lines: Lines, key: &str) -> Option<Self> {
        lines.iter().flatten().any(|k| k == key).then(|| Carry { was: lines.clone(), lines, key: key.into(), back: None, dragged: false })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn lines(&self) -> &Lines {
        &self.lines
    }

    /// The line it is in: 0 the cluster, 1 the row.
    pub fn line(&self) -> usize {
        self.lines[1].contains(&self.key) as usize
    }

    /// The other buttons of `line` that show.
    fn others<'a>(&'a self, line: usize, shown: &'a dyn Fn(&str) -> bool) -> impl Iterator<Item = &'a String> + 'a {
        self.lines[line].iter().filter(move |k| **k != self.key && shown(k))
    }

    /// How many buttons `line` shows with this one in it.
    pub fn count(&self, line: usize, shown: &dyn Fn(&str) -> bool) -> usize {
        self.others(line, shown).count() + 1
    }

    /// Whether it may stand in `line`.
    pub fn fits_in(&self, line: usize, shown: &dyn Fn(&str) -> bool) -> bool {
        line == self.line() || line != 0 || self.count(0, shown) <= TOP_MOST
    }

    /// Its place among those that show in its line.
    fn place(&self, shown: &dyn Fn(&str) -> bool) -> usize {
        self.lines[self.line()].iter().take_while(|k| **k != self.key).filter(|k| shown(k)).count()
    }

    /// Into `line`, as the `k`th that shows there. False where that changes nothing.
    pub fn put(&mut self, line: usize, k: usize, shown: &dyn Fn(&str) -> bool) -> bool {
        let k = k.min(self.count(line, shown) - 1);
        if (line, k) == (self.line(), self.place(shown)) || !self.fits_in(line, shown) {
            return false;
        }
        let next = self.others(line, shown).nth(k).cloned();
        let last = self.others(line, shown).last().cloned();
        for l in &mut self.lines {
            l.retain(|x| *x != self.key);
        }
        let l = &mut self.lines[line];
        let at = |l: &[String], key: &Option<String>| key.as_ref().and_then(|n| l.iter().position(|x| x == n));
        let i = at(l, &next).or_else(|| at(l, &last).map(|i| i + 1)).unwrap_or(l.len());
        l.insert(i, self.key.clone());
        self.back = None;
        true
    }

    /// One place to the left (-1) or right (1). False at the end of the line.
    pub fn step(&mut self, dir: i32, shown: &dyn Fn(&str) -> bool) -> bool {
        match self.place(shown).checked_add_signed(dir as isize) {
            Some(k) => self.put(self.line(), k, shown),
            None => false,
        }
    }

    /// Up (-1) or down (1) into the other line, as the `k`th there, or back to where it came from.
    pub fn cross(&mut self, dir: i32, k: usize, shown: &dyn Fn(&str) -> bool) -> bool {
        let to = if dir < 0 { 0 } else { 1 };
        if to == self.line() || !self.fits_in(to, shown) {
            return false;
        }
        let here = self.lines.clone();
        match self.back.take() {
            Some(before) => self.lines = before,
            None => {
                self.put(to, k, shown);
            }
        }
        self.back = Some(here);
        true
    }

    /// The buttons that show stand in another order than before.
    pub fn moved(&self, shown: &dyn Fn(&str) -> bool) -> bool {
        let seen = |l: &Lines| -> Vec<Vec<String>> { l.iter().map(|l| l.iter().filter(|k| shown(k)).cloned().collect()).collect() };
        seen(&self.lines) != seen(&self.was)
    }

    /// The settings still have the lines it was lifted from (no other account's).
    pub fn fits(&self, s: &Settings) -> bool {
        self.was[0] == s.player_top && self.was[1] == s.player_bar
    }
}

// ---------- taking moves back ----------

static HISTORY: Mutex<History> = Mutex::new(History::new());

/// The lines as one list, for [`History`].
fn flat(s: &Settings) -> Vec<String> {
    let mut v = s.player_top.clone();
    v.push(String::new());
    v.extend_from_slice(&s.player_bar);
    v
}

/// Changes the lines so that it can be taken back.
fn change(s: &mut Settings, h: &mut History, f: impl FnOnce(&mut Settings)) {
    let before = flat(s);
    f(s);
    h.note(before, flat(s));
}

fn undo_in(s: &mut Settings, h: &mut History) {
    let Some(before) = h.last(&flat(s)).cloned() else { return };
    let mut l = before.splitn(2, String::is_empty);
    s.player_top = l.next().unwrap_or_default().to_vec();
    s.player_bar = l.next().unwrap_or_default().to_vec();
    h.undone();
}

fn history() -> std::sync::MutexGuard<'static, History> {
    HISTORY.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn set(s: &mut Settings, lines: Lines) {
    change(s, &mut history(), |s| [s.player_top, s.player_bar] = lines);
}

/// `key` out of the player (Settings, "Player buttons", brings it back).
pub(crate) fn hide(s: &mut Settings, key: &str) {
    change(s, &mut history(), |s| {
        s.player_top.retain(|k| k != key);
        s.player_bar.retain(|k| k != key);
    });
}

pub(crate) fn can_undo(s: &Settings) -> bool {
    history().last(&flat(s)).is_some()
}

pub(crate) fn undo(s: &mut Settings) {
    undo_in(s, &mut history());
}

// ---------- between the player and the held button's menu ----------

/// The menu of the held button asks for it to be carried, by so many places at once (-1, 0, 1).
static ASKED: Mutex<Option<i32>> = Mutex::new(None);

pub(crate) fn carry(dir: i32) {
    *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
}

pub(super) fn take_asked() -> Option<i32> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

thread_local! {
    static HELD_AT: std::cell::Cell<Option<plx_ui::Rect>> = const { std::cell::Cell::new(None) };
    static LIFTED: std::cell::RefCell<Option<hud::Lifted>> = const { std::cell::RefCell::new(None) };
}

/// The button whose menu is about to open is at `r`.
pub(super) fn hold_at(r: Option<plx_ui::Rect>) {
    HELD_AT.with(|h| h.set(r));
}

/// The held button's place, once: for its menu.
pub(crate) fn take_held_at() -> Option<plx_ui::Rect> {
    HELD_AT.with(std::cell::Cell::take)
}

/// The lifted button as it was drawn in this frame.
pub(super) fn note_lifted(l: Option<hud::Lifted>) {
    LIFTED.with(|x| x.replace(l));
}

/// The lifted button again, over its menu.
pub(crate) fn draw_lifted(p: plx_ui::Painter) {
    if let Some(l) = LIFTED.with(|l| l.borrow().clone()) {
        l.draw(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }
    fn lift(top: &str, bar: &str, key: &str) -> Carry {
        Carry::lift([v(top), v(bar)], key).unwrap()
    }
    fn now(c: &Carry) -> (String, String) {
        (c.lines[0].join(" "), c.lines[1].join(" "))
    }
    fn is(c: &Carry, top: &str, bar: &str) {
        assert_eq!(now(c), (top.to_string(), bar.to_string()));
    }
    const ALL: &dyn Fn(&str) -> bool = &|_| true;
    /// What starts with a capital does not show.
    const LOWER: &dyn Fn(&str) -> bool = &|k| !k.starts_with(char::is_uppercase);

    #[test]
    fn it_goes_along_its_line_and_stops_at_the_ends() {
        let mut c = lift("t", "a b c", "b");
        assert!(c.step(1, ALL));
        is(&c, "t", "a c b");
        assert!(!c.step(1, ALL));
        assert!(c.step(-1, ALL) && c.step(-1, ALL) && !c.step(-1, ALL));
        is(&c, "t", "b a c");
    }

    #[test]
    fn a_button_that_does_not_show_is_passed_over_and_not_lost() {
        let mut c = lift("t", "a X b Y", "b");
        assert!(c.step(-1, LOWER));
        is(&c, "t", "b a X Y");
        assert!(c.step(1, LOWER));
        is(&c, "t", "a b X Y");
        assert!(!c.moved(LOWER), "it looks as before");
        assert!(!c.step(1, LOWER));
    }

    #[test]
    fn up_and_down_change_the_line_and_the_way_back_is_the_same() {
        let mut c = lift("t u", "a b c", "b");
        assert!(!c.cross(1, 0, ALL), "it is in the lower one");
        assert!(c.cross(-1, 1, ALL));
        is(&c, "t b u", "a c");
        assert_eq!(c.line(), 0);
        assert!(!c.cross(-1, 0, ALL));
        assert!(c.cross(1, 0, ALL));
        is(&c, "t u", "a b c");
        assert!(!c.moved(ALL));
        // Moved along up there: down again it goes where it is asked to.
        assert!(c.cross(-1, 1, ALL) && c.step(1, ALL) && c.cross(1, 2, ALL));
        is(&c, "t u", "a c b");
    }

    #[test]
    fn an_empty_line_takes_it_and_a_line_can_be_left_empty() {
        let mut c = lift("", "a", "a");
        assert!(c.cross(-1, 0, ALL));
        is(&c, "a", "");
        assert!(c.cross(1, 0, ALL));
        is(&c, "", "a");
    }

    #[test]
    fn a_full_cluster_takes_no_more() {
        let full: Vec<String> = (0..TOP_MOST).map(|i| format!("t{i}")).collect();
        let mut c = Carry::lift([full.clone(), v("a b")], "a").unwrap();
        assert!(!c.cross(-1, 0, ALL) && !c.put(0, 3, ALL) && !c.moved(ALL));
        // One of its own still moves in it.
        let mut own = Carry::lift([full, v("a b")], "t3").unwrap();
        assert!(own.step(1, ALL));
    }

    #[test]
    fn the_pointer_puts_it_at_once_where_it_points() {
        let mut c = lift("t u", "a b c d", "a");
        assert!(c.put(1, 3, ALL));
        is(&c, "t u", "b c d a");
        assert!(!c.put(1, 9, ALL), "there already");
        assert!(c.put(0, 0, ALL));
        is(&c, "a t u", "b c d");
    }

    #[test]
    fn a_button_that_is_nowhere_cannot_be_lifted() {
        assert!(Carry::lift([v("a"), v("b")], "c").is_none());
    }

    #[test]
    fn other_lines_in_the_settings_are_noticed() {
        let mut s = Settings::default();
        let c = Carry::lift(lines(&s), "like").unwrap();
        assert!(c.fits(&s));
        s.player_top.pop();
        assert!(!c.fits(&s));
    }

    #[test]
    fn moves_between_the_lines_and_hiding_are_taken_back_step_by_step() {
        let mut h = History::new();
        let mut s = Settings { player_top: v("t"), player_bar: v("a b"), ..Default::default() };
        change(&mut s, &mut h, |s| [s.player_top, s.player_bar] = [v("t a"), v("b")]);
        change(&mut s, &mut h, |s| s.player_top.clear());
        undo_in(&mut s, &mut h);
        assert_eq!((&s.player_top, &s.player_bar), (&v("t a"), &v("b")));
        undo_in(&mut s, &mut h);
        assert_eq!((&s.player_top, &s.player_bar), (&v("t"), &v("a b")));
        undo_in(&mut s, &mut h);
        assert_eq!(s.player_bar, v("a b"), "nothing more to take back");
        // Put in another order in Settings meanwhile.
        change(&mut s, &mut h, |s| s.player_bar.reverse());
        s.player_bar.push("c".into());
        undo_in(&mut s, &mut h);
        assert_eq!(s.player_bar, v("b a c"));
    }
}
