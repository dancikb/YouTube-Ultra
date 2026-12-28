//! The Magic Remote's pointer drags what the arrows carry: a tab along the bar, and while the screen
//! is edited (`edit.rs`) also the round buttons, the rows of Home, the clock and the bar itself.
//! Pressed and moved a little way, the thing is picked up; it goes along, and is dropped where the
//! button is let go.

use super::edit::Held;
use super::*;
use crate::screens::player::DRAG_PX;
use plx_machine::machine::{Edge as Press, InputEvent, InputKind, Key};
use plx_machine::present::Provenance;

/// A row goes on to its next place after this long at the soonest: the page moves under it.
const ROW_MS: u32 = 220;
/// Dragged this near to the top or the foot of the screen, a row takes the page along.
const ENDS: (f32, f32) = (190.0, 860.0);
/// The bar changes over once the pointer is this near to another edge (a part of the way across).
const NEAR_EDGE: f32 = 0.24;

pub(super) struct Grab {
    from: (f32, f32),
    elem: Option<u32>,
    /// It has something in hand.
    on: bool,
    /// It dropped it: the press it began with means nothing more.
    done: bool,
    at: (f32, f32),
    /// When a row last went on.
    row_ms: u32,
    /// Where the tabs were scrolled to when it was picked up: they stay there under the pointer,
    /// but at the ends of the bar.
    scroll: Option<f32>,
}

/// The way (-1, 0, 1) the thing `at` of these goes for a pointer at `to` along them: past the middle
/// of a neighbour it takes that one's place. `spans`: where each begins, and its length.
fn way(spans: &[(f32, f32)], at: usize, to: f32) -> i32 {
    let mid = |i: usize| spans.get(i).map(|(a, len)| a + len / 2.0);
    if mid(at + 1).is_some_and(|m| to > m) {
        1
    } else if at.checked_sub(1).and_then(mid).is_some_and(|m| to < m) {
        -1
    } else {
        0
    }
}

/// The edge a bar dragged to here stands on.
fn edge_at((x, y): (f32, f32), now: Edge) -> Edge {
    let far = [(Edge::Top, y / 1080.0), (Edge::Bottom, 1.0 - y / 1080.0), (Edge::Left, x / 1920.0), (Edge::Right, 1.0 - x / 1920.0)];
    let near = far.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).filter(|e| e.1 < NEAR_EDGE);
    near.map_or(now, |e| e.0)
}

impl BrowseScreen {
    /// The page may scroll to the row under the arrows, or in hand.
    pub(super) fn drag_scrolls(&self) -> bool {
        self.grab.as_ref().is_none_or(|g| !g.on || g.at.1 < ENDS.0 || g.at.1 > ENDS.1)
    }

    /// The pointer has something in hand.
    pub(super) fn dragging(&self) -> bool {
        self.grab.as_ref().is_some_and(|g| g.on)
    }

    /// Where the bar's tabs are scrolled to while the pointer has something in hand.
    pub(super) fn drag_scroll(&self) -> Option<f32> {
        self.grab.as_ref().filter(|g| g.on)?.scroll
    }

    /// What the pointer does with its button down; `None`: nothing of its own.
    pub(super) fn drag_step(&mut self, ev: &ScreenEvent<YtHost>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Option<Handled> {
        match ev {
            ScreenEvent::Input(InputEvent { kind: InputKind::Click { x, y, hit }, .. }) => {
                self.grab = Some(Grab { from: (*x, *y), elem: *hit, on: false, done: false, at: (*x, *y), row_ms: 0, scroll: None });
                // With something in hand from the remote, a click drops it: a tab at the place
                // clicked, anything else where it is.
                if self.carry.is_none() && self.edit_held().is_none() {
                    return None;
                }
                if let Some(g) = &mut self.grab {
                    g.done = true;
                }
                if self.edit.is_some() {
                    self.edit_drop(cx, fx);
                } else {
                    let (lead, n) = tab_range(&nav_items(cx));
                    let to = hit.and_then(|e| e.checked_sub(NAV_BASE)).and_then(|i| (i as usize).checked_sub(lead)).filter(|i| *i < n);
                    if let (Some(to), Some(c)) = (to, &mut self.carry) {
                        c.go(to);
                    }
                    self.lead.set(lead);
                    self.drop_tab(fx);
                }
                fx.invalidate(Provenance::Input);
                Some(Handled::Yes)
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Drag { x, y, .. }, .. }) => {
                let g = self.grab.as_mut().filter(|g| !g.done)?;
                g.at = (*x, *y);
                if !g.on {
                    if (x - g.from.0).hypot(y - g.from.1) < DRAG_PX {
                        return None;
                    }
                    let elem = g.elem;
                    let scroll = self.bar(&self.items(cx), cx).scroll;
                    if !elem.is_some_and(|e| self.drag_pick(e, cx, fx)) {
                        self.grab = None;
                        return None;
                    }
                    if let Some(g) = &mut self.grab {
                        g.on = true;
                        g.scroll = Some(scroll);
                    }
                }
                self.drag_to(cx, fx);
                fx.invalidate(Provenance::Input);
                Some(Handled::Yes)
            }
            // Held still, it goes on where there is more to come: the bar's tabs, the rows.
            ScreenEvent::Tick(..) if self.dragging() => {
                if self.carry.is_some() {
                    let bar = self.bar(&self.items(cx), cx);
                    if let Some(g) = &mut self.grab {
                        g.scroll = Some(bar.scroll + bar.pull(g.at));
                    }
                }
                self.drag_to(cx, fx);
                fx.invalidate(Provenance::Input);
                None
            }
            // Let go.
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Ok, edge: Press::Up, .. }, .. }) => {
                let g = self.grab.as_mut().filter(|g| g.on)?;
                (g.on, g.done) = (false, true);
                if self.edit.is_some() {
                    self.edit_drop(cx, fx);
                } else {
                    self.drop_tab(fx);
                }
                fx.invalidate(Provenance::Input);
                Some(Handled::Yes)
            }
            // A key of the remote: what is in hand is carried by the arrows from here.
            // (The pointer at the screen's edge sends arrows without a code.)
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { edge: Press::Down, sym, wcode, .. }, .. }) if *sym != 0 || *wcode != 0 => {
                self.grab = None;
                None
            }
            ScreenEvent::Cover => {
                self.grab = None;
                None
            }
            // Nor do the rows scroll there under what is being arranged.
            ScreenEvent::Input(InputEvent { kind: InputKind::Pan { .. }, .. }) if self.edit.is_some() || self.carry.is_some() => Some(Handled::Yes),
            // The press it began with is no click and no hold.
            ScreenEvent::PressCommit(_) | ScreenEvent::PressHold(_) if self.grab.as_ref().is_some_and(|g| g.on || g.done) => Some(Handled::Yes),
            _ => None,
        }
    }

    /// Picks up what is drawn as `e`.
    fn drag_pick(&mut self, e: u32, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> bool {
        if self.edit.is_some() {
            return self.edit_pick(e, cx, fx);
        }
        let items = nav_items(cx);
        let tab = nav_index(e, &items).map(|i| items[i].clone());
        let Some(tab @ (NavItem::Section(_) | NavItem::Pinned(..))) = tab.filter(|_| self.carry.is_none()) else { return false };
        self.held = Some(tab.clone());
        self.lifted = Some(tab);
        self.take_up(0, cx, fx);
        true
    }

    /// What is in hand goes towards the pointer.
    fn drag_to(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some((x, y)) = self.grab.as_ref().map(|g| g.at) else { return };
        let edge = layout::edge();
        if self.carry.is_some() {
            let to = if edge.upright() { y } else { x };
            for _ in 0..40 {
                let items = self.items(cx);
                let bar = self.bar(&items, cx);
                let (Some(from), Some(c)) = (self.carried_from(&items), &mut self.carry) else { return };
                let n = c.order().len();
                let spans: Vec<(f32, f32)> = bar.cells[from..from + n].iter().map(|r| if edge.upright() { (r.y, r.h) } else { (r.x, r.w) }).collect();
                let dir = way(&spans, c.at(), to);
                if dir == 0 || !c.step(dir) {
                    break;
                }
                let at = from + c.at();
                if self.edit.is_some() {
                    self.edit_go(edit::Piece::Bar(at), cx, fx);
                } else {
                    self.follow_carry();
                }
            }
            return;
        }
        match self.edit_held() {
            Some(Held::Bar) => {
                let to = edge_at((x, y), edge);
                if to != edge {
                    self.edit_try(fx, move |s| s.bar_edge = to.name().into());
                }
            }
            Some(Held::Row(_)) => {
                let now = cx.views.now_ms;
                let Some((spans, at)) = self.edit_row_spans() else { return };
                let dir = way(spans, at, y);
                if dir != 0 && self.grab.as_ref().is_some_and(|g| g.row_ms == 0 || now.wrapping_sub(g.row_ms) >= ROW_MS) {
                    if let Some(g) = &mut self.grab {
                        g.row_ms = now.max(1);
                    }
                    self.edit_carry(if dir < 0 { Dir::Up } else { Dir::Down }, cx, fx);
                }
            }
            Some(Held::Clock) => {
                let s = &cx.views.store.settings;
                let middle = |c: layout::Corner| {
                    let r = common::clock_rect(cx, c);
                    (r.x + r.w / 2.0 - x).hypot(r.y + r.h / 2.0 - y)
                };
                let [a, b] = layout::corners(edge);
                let to = if middle(a) < middle(b) { a } else { b };
                if !s.clock_on_pages || layout::corner(edge, &s.clock_corner) != to {
                    self.edit_try(fx, move |s| layout::put_clock(s, to));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thing_goes_on_past_the_middle_of_its_neighbour_and_stays_there() {
        // One of 60 between two of 200.
        let spans = [(0.0, 200.0), (200.0, 60.0), (260.0, 200.0)];
        assert_eq!(way(&spans, 1, 230.0), 0);
        assert_eq!(way(&spans, 1, 355.0), 0);
        assert_eq!(way(&spans, 1, 365.0), 1);
        // There, the pointer where it was does not send it back.
        assert_eq!(way(&[(0.0, 200.0), (200.0, 200.0), (400.0, 60.0)], 2, 365.0), 0);
        assert_eq!(way(&spans, 1, 95.0), -1);
        assert_eq!((way(&spans, 0, -50.0), way(&spans, 2, 900.0)), (0, 0));
        assert_eq!(way(&[], 0, 5.0), 0);
    }

    #[test]
    fn the_bar_goes_to_the_edge_the_pointer_is_near() {
        assert_eq!(edge_at((960.0, 20.0), Edge::Left), Edge::Top);
        assert_eq!(edge_at((960.0, 1000.0), Edge::Top), Edge::Bottom);
        assert_eq!(edge_at((60.0, 500.0), Edge::Top), Edge::Left);
        assert_eq!(edge_at((1900.0, 500.0), Edge::Top), Edge::Right);
        assert_eq!(edge_at((960.0, 540.0), Edge::Right), Edge::Right, "in the middle it stays");
    }
}
