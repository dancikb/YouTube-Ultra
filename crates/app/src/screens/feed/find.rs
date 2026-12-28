//! Searching a channel on its own page: the head goes up, the search field and the keyboard come
//! in its place, the channel's videos waiting under them, and what is found comes up under the
//! field ([`SearchScreen::in_channel`]). BACK from the field brings the channel back as it was.

use super::*;
use crate::screens::search::SearchScreen;
use plx_machine::machine::{Edge, InputEvent, InputKind, Key};

/// How far the head goes up as it leaves.
const HEAD_UP: f32 = 420.0;
/// How far under its place the field starts.
const FIELD_UP: f32 = 120.0;
/// How much of the channel's videos is seen under the keyboard.
const WAITING: f32 = 0.45;

pub(super) struct Finder {
    keys: SearchScreen,
    /// Closed: the channel is on its way back.
    open: bool,
    /// How far the search has come in, and how much of the channel's own cards shows then.
    /// (Begun at the first frame.)
    glide: Option<[crate::motion::Follow<1>; 2]>,
}

/// How the channel stands while it is searched.
#[derive(Clone, Copy)]
pub(super) struct Stand {
    pub came: f32,
    pub cards: f32,
    /// Where its cards begin.
    pub top: f32,
}

impl FeedScreen {
    /// The channel is searched: keys and the pointer are the search's.
    pub(super) fn finder(&self) -> Option<&SearchScreen> {
        self.find.as_ref().filter(|f| f.open).map(|f| &f.keys)
    }

    pub(super) fn open_finder(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let Some(ch) = self.channel().map(str::to_string) else { return };
        let mut keys = SearchScreen::in_channel(self.entry, ch);
        keys.step(&ScreenEvent::Mount, cx, fx);
        self.find = Some(Box::new(Finder { keys, open: true, glide: None }));
        // (The search takes the focus to its first key.)
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    fn close_finder(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        if let Some(f) = &mut self.find {
            f.keys.step(&ScreenEvent::Unmount, cx, fx);
            f.open = false;
        }
        self.focus_req.set(Some(FIND_BTN));
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// What the search does with `ev`; `None`: it is the channel's (too).
    pub(super) fn step_finder(&mut self, ev: &ScreenEvent<YtHost>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Option<Handled> {
        let f = self.find.as_mut().filter(|f| f.open)?;
        let handled = f.keys.step(ev, cx, fx);
        match ev {
            // Nothing left to go back to in the search.
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Back, edge: Edge::Down, .. }, .. }) if handled == Handled::No => {
                self.close_finder(cx, fx);
                Some(Handled::Yes)
            }
            ScreenEvent::Mount | ScreenEvent::Unmount | ScreenEvent::Cover | ScreenEvent::Uncover | ScreenEvent::Async(..) => None,
            _ => Some(handled),
        }
    }

    /// One frame of the way into the search or back; the channel stands so far aside.
    pub(super) fn stand_aside(&mut self, recording: bool) -> Option<Stand> {
        let f = self.find.as_mut()?;
        let came = f.open as u8 as f32;
        // What was found takes their place.
        let cards = if f.keys.has_results() { 0.0 } else { WAITING };
        let (came, cards) = if recording {
            (came, cards)
        } else {
            let [a, b] = f.glide.get_or_insert_with(|| [crate::motion::Follow::from([0.0]), crate::motion::Follow::from([1.0])]);
            (a.step([came], 0.002, false)[0].clamp(0.0, 1.0), b.step([cards], 0.01, false)[0])
        };
        if !f.open && came <= 0.0 {
            self.find = None;
            self.grid.set_top(grid_top(&self.key));
            return None;
        }
        let top = grid_top(&self.key);
        // They stand under the keys at rest, however far the page was scrolled.
        let top = top + (f.keys.under_keys() + self.grid.scroll() - top) * came;
        self.grid.set_top(top);
        Some(Stand { came, cards: 1.0 + (cards - 1.0) * came, top })
    }

    /// The channel's head on its way out, and the search over it.
    pub(super) fn draw_finder(&mut self, f: &mut DrawFrame<'_, '_, YtHost>, s: Stand) {
        let p = f.painter;
        let gone = crate::motion::smooth(s.came * 1.7);
        if gone < 1.0 {
            f.painter = p.translate(0.0, -HEAD_UP * s.came).alpha(1.0 - gone);
            self.draw_head(f);
        }
        f.painter = p.translate(0.0, FIELD_UP * (1.0 - s.came)).alpha(crate::motion::smooth(s.came * 1.7 - 0.7));
        if let Some(find) = self.find.as_mut().filter(|_| s.came > 0.4) {
            find.keys.draw(f);
        }
        f.painter = p;
    }
}
