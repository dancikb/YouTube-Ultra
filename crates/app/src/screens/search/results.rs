//! The results of a search, on Search's own page: they come up under the field, the keyboard
//! folds away above them, and scrolling back up ends at the field with the words in it. OK on the
//! field brings the keyboard back, the results waiting under it.

use super::*;
use crate::screens::feed::{self, FeedScreen};
use std::sync::Mutex;

/// The field while the results are up (with the keyboard out, the keys have the focus).
pub(super) const FIELD_BTN: u32 = 0x7A00_0000;
/// Between the keyboard and the results waiting under it.
const UNDER_KEYS: f32 = 44.0;
/// How much of the results is seen while the keyboard is out.
const WAITING: f32 = 0.45;

/// The results on the page, and how far the keyboard over them is folded away.
pub(super) struct Results {
    pub page: FeedScreen,
    pub key: FeedKey,
    /// The page was opened as results (a link, "Search for ..."): BACK leaves it at once.
    pub linked: bool,
    /// The keyboard is out.
    pub open: bool,
    fold: crate::motion::Follow<1>,
}

/// Results asked for with other filters, waiting for the page under the filters' menu.
static FILTERED: Mutex<Option<FeedKey>> = Mutex::new(None);

/// The filters' menu closes with these.
pub fn set_filtered(query: &str, params: Option<String>) {
    if let Ok(mut f) = FILTERED.lock() {
        *f = Some(FeedKey::Search { query: query.to_string(), params });
    }
}

pub(super) fn take_filtered() -> Option<FeedKey> {
    FILTERED.lock().ok().and_then(|mut f| f.take())
}

/// A key of the keyboard or a suggestion: what is there only while the keyboard is out.
pub(super) fn is_typing(elem: u32) -> bool {
    (KEY_BASE..SUG_BASE + 0x1000).contains(&elem)
}

/// The words `key` was searched with.
fn words(key: &FeedKey) -> Option<&str> {
    match key {
        FeedKey::Search { query, .. } => Some(query),
        k => k.channel_query(),
    }
}

impl SearchScreen {
    /// The page opened with results on it.
    pub fn results(entry: EntryId, key: FeedKey) -> Self {
        let mut s = Self::new(entry);
        s.put_results(key, true);
        s
    }

    fn put_results(&mut self, key: FeedKey, linked: bool) {
        if let Some(q) = words(&key) {
            self.query = q.to_string();
        }
        self.cursor = None;
        self.state = State(format!("{key:?}"));
        // The keyboard folds from where it is now.
        let fold = self.found.take().map_or_else(|| if linked { Default::default() } else { crate::motion::Follow::from([0.0]) }, |r| r.fold);
        self.found = Some(Results { page: FeedScreen::new(self.entry, key.clone()), key, linked, open: false, fold });
        self.fit_suggestions();
    }

    /// `key`'s results come up on this page, in place of those there.
    pub(super) fn show_results(&mut self, key: FeedKey, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        crate::textin::hide();
        if self.found.as_ref().is_some_and(|r| r.key == key) {
            return self.fold_keys(true, cx, fx);
        }
        let linked = self.found.as_ref().is_some_and(|r| r.linked);
        if let Some(r) = &mut self.found {
            r.page.step(&ScreenEvent::Unmount, cx, fx);
        }
        self.put_results(key, linked);
        if let Some(r) = &mut self.found {
            r.page.step(&ScreenEvent::Mount, cx, fx);
        }
        self.focus_req.set(Some(self.first_result(cx).unwrap_or(0)));
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// The first card found, once there is one.
    pub(super) fn first_result(&self, cx: &Cx<'_, YtHost>) -> Option<u32> {
        cx.views.store.feed(&self.found.as_ref()?.key)?.cards.first().map(|c| c.elem)
    }

    /// The keyboard goes and leaves the results: the focus on the first of them, or on the field.
    /// Words typed and not looked for are dropped.
    pub(super) fn fold_keys(&mut self, to_cards: bool, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        crate::textin::hide();
        self.focus_req.set(Some(self.first_result(cx).filter(|_| to_cards).unwrap_or(FIELD_BTN)));
        self.close_keys();
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// The focus is among the results: the field says what they are for.
    pub(super) fn close_keys(&mut self) {
        let Some(r) = &mut self.found else { return };
        r.open = false;
        if let Some(q) = words(&r.key) {
            self.query = q.to_string();
        }
        self.cursor = None;
    }

    pub(super) fn open_keys(&mut self, fx: &mut Effects<'_, YtHost>) {
        let Some(r) = &mut self.found else { return };
        r.open = true;
        self.focus_req.set(Some(self.first_key().elem));
        fx.push(Fx::App(YtFx::Suggest(self.query.clone())));
        if crate::textin::exclusive() {
            crate::textin::show();
        }
        fx.invalidate(plx_machine::present::Provenance::Input);
    }

    /// The keyboard is on the page (without results it always is).
    pub(super) fn typing(&self) -> bool {
        self.found.as_ref().is_none_or(|r| r.open)
    }

    pub(in crate::screens) fn has_results(&self) -> bool {
        self.found.is_some()
    }

    /// Where the page goes on under the keyboard.
    pub(in crate::screens) fn under_keys(&self) -> f32 {
        feed::SEARCH_TOP + self.room_for_keys()
    }

    /// How far the results stand under their own place while the keyboard is out.
    fn room_for_keys(&self) -> f32 {
        let foot = if crate::textin::exclusive() {
            TV_Y + TV_ROWS as f32 * TV_ROW_H
        } else {
            self.keys().last().map_or(KEYS_Y, |(_, r)| r.y + r.h + 26.0)
        };
        foot + UNDER_KEYS - feed::SEARCH_TOP
    }

    /// The suggestions beside the keys end where the results begin.
    pub(super) fn fit_suggestions(&mut self) {
        let room = if self.found.is_some() || self.within.is_some() { feed::SEARCH_TOP + self.room_for_keys() - 24.0 - self.sug.rect.y } else { 700.0 };
        self.sug.rect.h = (room / self.sug.row_h).floor().clamp(3.0, 10.0) * self.sug.row_h;
    }

    /// One frame of the keyboard folding away (0: it is out, 1: gone), the results moved with it.
    pub(super) fn fold(&mut self, recording: bool) -> f32 {
        let room = self.room_for_keys();
        let Some(r) = &mut self.found else { return 0.0 };
        let to = if r.open { 0.0 } else { 1.0 };
        let k = if recording { to } else { r.fold.step([to], 0.002, false)[0] };
        r.page.stand_under(room * (1.0 - k), WAITING + (1.0 - WAITING) * k, r.open);
        k
    }

    /// How far the page is scrolled: the field goes up with the results.
    pub(super) fn scrolled(&self) -> f32 {
        self.found.as_ref().map_or(0.0, |r| r.page.scrolled())
    }

    /// The field, which leaves room for the filters beside it.
    pub(super) fn field(&self, cx: &Cx<'_, YtHost>) -> Rect {
        let taken = self.found.as_ref().map_or(0.0, |r| match r.page.filters_w(cx) {
            w if w > 0.0 => w + 20.0,
            _ => 0.0,
        });
        Rect::new(FIELD.x, FIELD.y - self.scrolled(), FIELD.w - taken, FIELD.h)
    }

    /// An arrow from the field or among the results. `None`: from a key or a suggestion.
    pub(super) fn beside_results(&self, key: FocusKey<u32>, dir: Dir, cx: &Cx<'_, YtHost>) -> Option<Step<u32>> {
        let r = self.found.as_ref()?;
        if is_typing(key.elem) {
            return None;
        }
        let to = |elem: u32| Step::Move(FocusKey { entry: self.entry, elem });
        Some(match (key.elem, dir) {
            (FIELD_BTN, Dir::Down) => self.first_result(cx).map_or(Step::Edge, to),
            (FIELD_BTN, Dir::Right) if r.page.filters_w(cx) > 0.0 => to(feed::FILTER_BTN),
            (FIELD_BTN, _) | (feed::FILTER_BTN, Dir::Up | Dir::Right) => Step::Edge,
            (feed::FILTER_BTN, Dir::Left) => to(FIELD_BTN),
            _ => match r.page.neighbour(key, dir, cx) {
                // Up from the cards is the field, not the filters beside it.
                Step::Move(k) if k.elem == feed::FILTER_BTN => to(FIELD_BTN),
                s => s,
            },
        })
    }
}
