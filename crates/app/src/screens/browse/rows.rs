//! A section's titled rows as a plx `Stack` page. Home's stand in the viewer's order and sizes
//! (`layout.rs`); while they are edited the hidden ones are there too, and rows slide to where
//! they are moved.

use super::*;
use crate::layout::{Row, Size};
use plx_ui::card_row::RowStyle;
use plx_ui::cards::{Kind, SectionSpec, StackPage};
use std::cell::{Cell, RefCell};

pub(super) const SPACER: usize = usize::MAX;
/// A row's key: which of YouTube's rows it is, and above that its shape: one of Shorts, its size,
/// the edge the bar is on, how many cards the page shows across. The stack keeps a row's shape with its key, so a row that gets another
/// one (its size changes, a row of videos moves to where Shorts were) needs another key.
const PLACE: usize = (1 << 20) - 1;
const SHORTS: usize = 1 << 20;
const SIZE: u32 = 21;
const EDGE: u32 = 23;
const COLS: u32 = 25;

fn shape(shorts: bool, size: Size) -> usize {
    (shorts as usize * SHORTS) | (size as usize) << SIZE | (layout::edge() as usize) << EDGE | (ui::card_cols() & 3) << COLS
}

/// The row (of the feed's) a key stands for.
pub(super) fn row_of(key: usize) -> usize {
    key & PLACE
}

/// The cards of a row of this shape (a section holds a `&'static` style; there are few).
fn style(shorts: bool, size: Size) -> &'static RowStyle {
    thread_local! {
        static MADE: RefCell<HashMap<(Edge, usize, bool, Size), &'static RowStyle>> = RefCell::default();
    }
    let (edge, cols) = (layout::edge(), ui::card_cols());
    MADE.with(|m| {
        *m.borrow_mut().entry((edge, cols, shorts, size)).or_insert_with(|| {
            let page = edge.page();
            let n = if shorts { ui::short_cols(cols) } else { cols } as f32;
            let n = match size {
                Size::Small => n + 2.0,
                Size::Normal => n,
                // The end of a card shows that there are more.
                Size::Big if shorts => n * 0.72,
                Size::Big => (n * 0.6).max(2.1),
            };
            Box::leak(Box::new(RowStyle { margin_x: page.left, margin_right: Some(page.right), ..ui::row_style(n, shorts, page.width(), 40.0) }))
        })
    })
}

/// A row of nothing but Shorts.
fn all_shorts(cards: &[crate::store::Card]) -> bool {
    !cards.is_empty() && cards.iter().all(|c| c.item.kind == yt_core::model::ItemKind::Short)
}

pub(super) struct Rows {
    pub key: FeedKey,
    /// They are being arranged: the hidden ones are shown as well.
    pub edit: bool,
    /// The row at the top, as of the last layout.
    first: Cell<usize>,
}

impl Rows {
    pub fn new(key: FeedKey) -> Self {
        Rows { key, edit: false, first: Cell::new(0) }
    }

    /// The rows as they stand on the page.
    pub fn order(&self, cx: &Cx<'_, YtHost>) -> Vec<Row> {
        let Some(f) = cx.views.store.feed(&self.key) else { return Vec::new() };
        let titles: Vec<&str> = f.shelves.iter().map(|r| r.title.as_str()).collect();
        let kept: &[layout::HomeRow] = if self.key == FeedKey::Section(Section::Home) { &cx.views.store.settings.home_rows } else { &[] };
        layout::rows(&titles, kept, self.edit)
    }

    /// The key of `row` in the stack.
    pub fn key_of(&self, cx: &Cx<'_, YtHost>, row: Row) -> usize {
        let shorts = cx.views.store.feed(&self.key).and_then(|f| f.shelves.get(row.at).map(|r| all_shorts(&f.cards[r.range.clone()])));
        row.at | shape(shorts.unwrap_or(false), row.size)
    }

    /// The first card of the page.
    pub fn first_card(&self, cx: &Cx<'_, YtHost>) -> Option<u32> {
        let f = cx.views.store.feed(&self.key)?;
        self.order(cx).iter().find_map(|r| f.cards[f.shelves[r.at].range.clone()].first()).map(|c| c.elem)
    }

    /// The place of card `e`'s row on the page, and how many rows there are.
    pub fn place_of(&self, e: u32, cx: &Cx<'_, YtHost>) -> Option<(usize, usize)> {
        let f = cx.views.store.feed(&self.key)?;
        let i = f.cards.iter().position(|c| c.elem == e)?;
        let order = self.order(cx);
        order.iter().position(|r| f.shelves[r.at].range.contains(&i)).map(|p| (p, order.len()))
    }
}

/// A row's own words (an untitled one in a titled page reads as YouTube's own suggestions, as
/// SmartTube has it).
pub(super) fn title_of(title: &str) -> &str {
    if title.is_empty() { crate::i18n::tr("Suggestions") } else { title }
}

impl StackPage<YtHost> for Rows {
    type Key = usize;
    type Cards<'a> = CardsSrc<'a>;
    fn revision(&self, cx: &Cx<'_, YtHost>) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        if let Some(f) = cx.views.store.feed(&self.key) {
            (f.shelves.len(), f.gen).hash(&mut h);
        }
        (self.edit, layout::edge(), ui::card_cols()).hash(&mut h);
        if self.key == FeedKey::Section(Section::Home) {
            for r in &cx.views.store.settings.home_rows {
                (&r.title, r.size, r.hidden).hash(&mut h);
            }
        }
        h.finish()
    }
    fn sections(&self, cx: &Cx<'_, YtHost>, out: &mut Vec<SectionSpec<usize>>) {
        out.push(SectionSpec::new(SPACER, Kind::Custom { height: layout::edge().page().rows_top, focusable: false }, GroupId(90)));
        let Some(f) = cx.views.store.feed(&self.key) else { return };
        let order = self.order(cx);
        self.first.set(order.first().map_or(0, |r| r.at));
        for row in order {
            let shorts = all_shorts(&f.cards[f.shelves[row.at].range.clone()]);
            out.push(SectionSpec::new(row.at | shape(shorts, row.size), Kind::Shelf { style: style(shorts, row.size), heading: 56.0 }, GroupId(100 + row.at as u32)));
        }
    }
    fn fallback(&self, cx: &Cx<'_, YtHost>, out: &mut Vec<usize>) {
        out.extend(self.order(cx).into_iter().take(1).map(|r| self.key_of(cx, r)));
    }
    fn cards<'a>(&'a self, cx: &'a Cx<'_, YtHost>, k: usize) -> Option<CardsSrc<'a>> {
        let f = cx.views.store.feed(&self.key)?;
        let r = f.shelves.get(row_of(k))?;
        // A row with a token asks for more as focus nears its end (plx's look-ahead).
        Some(CardsSrc { cards: &f.cards[r.range.clone()], more: r.continuation.is_some() })
    }
    /// The first row is revealed with the page at its top: its heading stays below the title
    /// band (plx's usual margin would let a scroll kept from before hide it there).
    fn reveal_margin(&self, k: usize) -> f32 {
        if row_of(k) == self.first.get() { layout::edge().page().rows_top } else { plx_ui::consts::MARGIN_Y }
    }
    /// Room under every shelf for the caption of the shelf below (plx asserts at least this much).
    fn shelf_foot(&self, _cx: &Cx<'_, YtHost>, _k: usize) -> f32 {
        plx_ui::consts::UNDER_LABEL_AIR
    }
    fn draw_heading(&self, k: usize, f: &mut DrawFrame<'_, '_, YtHost>, r: Rect, _lift: f32) {
        let store = &f.cx.views.store;
        let Some(row) = store.feed(&self.key).and_then(|fd| fd.shelves.get(row_of(k))) else { return };
        let left = layout::edge().page().left;
        let p = if self.edit { moved(f.painter, r) } else { motion::with_cards(f.painter, r) };
        let title = title_of(&row.title);
        ui::text(p, title, left, r.y + 6.0, 31, ui::WHITE, ui::ALIGN_LEFT, true);
        if self.edit {
            let kept = store.settings.home_rows.iter().find(|h| h.title == row.title);
            let size = match kept.map(|h| (h.hidden, h.size)) {
                Some((true, _)) => "Hidden",
                Some((_, Size::Small)) => "Small",
                Some((_, Size::Big)) => "Big",
                _ => "Normal",
            };
            let w = ui::text_width(f.measure, crate::i18n::tr(title), 31, true);
            ui::text(p, size, left + w + 22.0, r.y + 13.0, 23, ui::DIM, ui::ALIGN_LEFT, false);
        }
    }
}

// ---------- rows on their way to other places ----------

/// A row while the page is edited: from and to where it is on the screen, how far it is drawn
/// from there, and how much of it.
#[derive(Clone, Copy)]
struct Moved {
    from: f32,
    to: f32,
    dy: f32,
    a: f32,
}

thread_local! {
    static MOVED: RefCell<Vec<Moved>> = const { RefCell::new(Vec::new()) };
}

fn moved_at(y: f32) -> (f32, f32) {
    MOVED.with(|m| m.borrow().iter().find(|m| y >= m.from && y < m.to).map_or((0.0, 1.0), |m| (m.dy, m.a)))
}

/// The painter of what belongs to the row at `r`.
pub(super) fn moved(p: plx_ui::Painter, r: Rect) -> plx_ui::Painter {
    let (dy, a) = moved_at(p.to_screen(r).0.y + 1.0);
    p.translate(0.0, dy).alpha(a)
}

/// While alive, the cards drawn stand where their rows are on their way.
pub(super) struct Moving(());

impl Drop for Moving {
    fn drop(&mut self) {
        plx_ui::cards::set_arrival(None);
    }
}

/// Each row's top in the page, on its way there, by the key of its place.
#[derive(Default)]
pub(super) struct Slots(HashMap<usize, motion::Follow<1>>);

impl Slots {
    /// Rows at `rects` (by number, with whether they are hidden) as the page `p` draws them;
    /// `scroll`: how far the page is scrolled. Hold what it returns while the cards are drawn.
    pub fn step(&mut self, p: plx_ui::Painter, rects: &[(usize, Rect, bool)], scroll: f32) -> Moving {
        let list = rects
            .iter()
            .map(|(at, r, hidden)| {
                let top = r.y + scroll;
                let from = self.0.entry(*at).or_insert_with(|| motion::Follow::from([top])).step([top], 0.5, true)[0];
                let s = p.to_screen(*r).0;
                Moved { from: s.y, to: s.y + s.h, dy: from - top, a: if *hidden { 0.28 } else { 1.0 } }
            })
            .collect();
        MOVED.with(|m| m.replace(list));
        plx_ui::cards::set_arrival(Some(|r| {
            let (dy, a) = moved_at(r.y);
            (0.0, dy, a)
        }));
        Moving(())
    }
}
