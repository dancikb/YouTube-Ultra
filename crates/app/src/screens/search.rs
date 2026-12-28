//! Search: an on-screen keyboard, the query line and live suggestions. OK on a suggestion or on
//! the Search key brings the results up on the same page ([`results`]).
//!
//! The same keyboard types names ([`SearchScreen::name`]): a playlist on this TV is named with
//! it; the Save key keeps the name and goes back. It also types the words looked for among the
//! settings ([`NamePurpose::SettingsSearch`]): its Search key leaves them for the settings screen
//! and goes back.

use crate::host::{LocalOp, NamePurpose, YtFx, YtHost, YtMsg};
use crate::store::FeedKey;
use crate::ui::{self, Row, VList};
use plx_machine::machine::{Canon, Cx, Effects, EntryId, FocusKey, Fx, GroupId, Handled, InputEvent, InputKind, LogicalState, Machine, NavOp, ScreenEvent, TextEdit};
use plx_ui::frame::Budget;
use plx_ui::screen::{
    Activate, AxisMask, At, Hover, Stop, Dir, DrawFrame, EdgeRule, ElemKind, Focusable, GroupKind, GroupSpec, Placed, RenderStrategy, Screen, Seat, Step,
};
use plx_ui::Rect;
use std::borrow::Cow;

pub mod results;
use results::{is_typing, Results, FIELD_BTN};

// (1 to 3 are the results' own, `feed.rs`.)
const G_KEYS: GroupId = GroupId(11);
const G_SUG: GroupId = GroupId(12);
const G_SUG2: GroupId = GroupId(13);
const G_FIELD: GroupId = GroupId(14);
const KEY_BASE: u32 = 0x1000_0000;
const SUG_BASE: u32 = 0x2000_0000;

/// The search field.
const FIELD: Rect = Rect::new(64.0, 136.0, 1792.0, 92.0);
const KEY_H: f32 = 80.0;
/// The space between two keys.
const KEY_GAP: f32 = 12.0;
const KEYS_X: f32 = 90.0;
const KEYS_Y: f32 = 288.0;
/// The width every row of keys fills.
const KEYS_W: f32 = 900.0;
/// The most keys in a row.
const ROW_MAX: usize = 10;

/// Beside the TV's own keyboard the suggestions stand in two columns between the field and it: LG's
/// keyboard slides up over the whole width and the lower third of the screen (a little more with
/// its row of words), and hid a list placed any lower.
const TV_ROWS: usize = 5;
const TV_Y: f32 = 292.0;
const TV_ROW_H: f32 = 66.0;

#[derive(Clone, Copy, PartialEq)]
enum K {
    Ch(char),
    Space,
    Back,
    Clear,
    /// Capital letters on / off (names only).
    Shift,
    /// The next set of letters: plain, the interface language's own alphabet, accented.
    Accents,
    /// The search field itself, when the TV's keyboard types: focused or pressed, it opens that
    /// keyboard.
    Field,
    Go,
}

/// The plain letters, as on every keyboard.
const LETTERS: &str = "qwertyuiopasdfghjklzxcvbnm";
/// The accented letters (Hungarian, German, Spanish, French and a few more), in the plain
/// letters' places.
const ACCENTED: &str = "áéíóöőúüűäßñçèêàâîôûëïœæãõ";

/// The keyboard's sets of letters: the plain ones, the interface language's own alphabet (Cyrillic,
/// Greek, Hebrew, Arabic, Armenian, Georgian), the accented Latin ones.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Layout {
    Latin,
    Native,
    Accented,
}

/// The alphabet of interface language `code` when it is not written in Latin letters and a key
/// per letter fits the keyboard. (Indic, Thai, Chinese, Japanese and Korean need an input method;
/// voice search types them.)
fn native_alphabet(code: &str) -> Option<&'static str> {
    Some(match code {
        "ru" => "абвгдеёжзийклмнопрстуфхцчшщъыьэюя",
        "uk" => "абвгґдеєжзиіїйклмнопрстуфхцчшщьюя",
        "bg" => "абвгдежзийклмнопрстуфхцчшщъьюя",
        "sr" => "абвгдђежзијклљмнњопрстћуфхцчџш",
        "el" => "αβγδεζηθικλμνξοπρστυφχψωάέήίόύώ",
        "he" => "אבגדהוזחטיכךלמםנןסעפףצץקרשת",
        "ar" => "ابتثجحخدذرزسشصضطظعغفقكلمنهويءآأؤإئةى",
        "fa" => "ابپتثجچحخدذرزژسشصضطظعغفقکگلمنوهیآ",
        "hy" => "աբգդեզէըթժիլխծկհձղճմյնշոչպջռսվտրցւփքօֆ",
        "ka" => "აბგდევზთიკლმნოპჟრსტუფქღყშჩცძწჭხჯჰ",
        _ => return None,
    })
}

/// The layout after `l` (the interface language's own alphabet only when it has one).
fn next_layout(l: Layout, native: bool) -> Layout {
    match l {
        Layout::Latin if native => Layout::Native,
        Layout::Latin | Layout::Native => Layout::Accented,
        Layout::Accented => Layout::Latin,
    }
}

fn letters(l: Layout) -> &'static str {
    match l {
        Layout::Latin => LETTERS,
        Layout::Accented => ACCENTED,
        Layout::Native => native_alphabet(crate::i18n::current()).unwrap_or(LETTERS),
    }
}

/// The keyboard's rows, each key with its share of the row's width: every row is full.
type Rows = Vec<Vec<(K, f32)>>;

/// The digits, the letters (of the layout) with the marks, the layout key and Backspace at their
/// end, and the wide keys under them. Names also get a Shift key for capital letters.
fn keys_for(naming: bool, layout: Layout) -> Rows {
    // The TV's keyboard types: the field is the one thing to focus (its Enter searches / saves).
    if crate::textin::exclusive() {
        return vec![vec![(K::Field, 1.0)]];
    }
    let mut rows: Rows = vec!["1234567890".chars().map(|c| (K::Ch(c), 1.0)).collect()];
    let mut mid: Vec<K> = letters(layout).chars().map(K::Ch).collect();
    if layout == Layout::Latin {
        // asdfghjkl' and áé zxcvbnm - Backspace, as on a phone.
        mid.insert(19, K::Ch('\''));
        mid.insert(20, K::Accents);
        mid.extend([K::Ch('-'), K::Back]);
    } else {
        mid.extend([K::Ch('\''), K::Ch('-'), K::Accents, K::Back]);
    }
    // As even as they go: 37 keys are 10, 9, 9 and 9, each row's keys a little wider for it.
    let n = mid.len().div_ceil(ROW_MAX);
    let (each, more) = (mid.len() / n, mid.len() % n);
    let mut it = mid.into_iter();
    for i in 0..n {
        rows.push(it.by_ref().take(each + usize::from(i < more)).map(|k| (k, 1.0)).collect());
    }
    rows.push(if naming {
        vec![(K::Shift, 1.5), (K::Clear, 1.5), (K::Space, 4.5), (K::Go, 2.5)]
    } else {
        vec![(K::Clear, 2.0), (K::Space, 5.0), (K::Go, 3.0)]
    });
    rows
}

/// The keys for an address: Latin letters, digits, the marks a URL needs and the controls.
fn address_keys() -> Rows {
    if crate::textin::exclusive() {
        return vec![vec![(K::Field, 1.0)]];
    }
    let mut rows: Rows = ["1234567890", "qwertyuiop", "asdfghjkl@", "zxcvbnm-_:"].iter().map(|r| r.chars().map(|c| (K::Ch(c), 1.0)).collect()).collect();
    rows.push(vec![(K::Shift, 1.5), (K::Clear, 1.5), (K::Ch('.'), 1.0), (K::Ch('/'), 1.0), (K::Back, 2.0), (K::Go, 3.0)]);
    rows
}

/// Where the keys are, in the order of their numbers.
fn place_keys(rows: &Rows) -> Vec<(K, Rect)> {
    let mut out = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let unit = (KEYS_W - KEY_GAP * (row.len() - 1) as f32) / row.iter().map(|k| k.1).sum::<f32>();
        let mut x = KEYS_X;
        for (k, share) in row {
            let w = unit * share;
            out.push((*k, if *k == K::Field { FIELD } else { Rect::new(x, KEYS_Y + r as f32 * (KEY_H + KEY_GAP), w, KEY_H) }));
            x += w + KEY_GAP;
        }
    }
    out
}

/// The key an arrow leads to from key `i`: beside it in its row, or the one of the next row it
/// stands over or under the most.
fn key_toward(keys: &[(K, Rect)], i: usize, dir: Dir) -> Option<usize> {
    let from = keys[i].1;
    match dir {
        Dir::Left => (i > 0 && keys[i - 1].1.y == from.y).then(|| i - 1),
        Dir::Right => (i + 1 < keys.len() && keys[i + 1].1.y == from.y).then_some(i + 1),
        Dir::Up | Dir::Down => {
            let y = if dir == Dir::Up { from.y - KEY_H - KEY_GAP } else { from.y + KEY_H + KEY_GAP };
            let mid = |r: &Rect| r.x + r.w / 2.0;
            let shared = |r: &Rect| (r.x + r.w).min(from.x + from.w) - r.x.max(from.x);
            keys.iter()
                .enumerate()
                .filter(|(_, (_, r))| (r.y - y).abs() < 1.0)
                .max_by(|(_, (_, a)), (_, (_, b))| {
                    let off = |r: &Rect| (mid(r) - mid(&from)).abs();
                    let d = shared(a) - shared(b);
                    // As much of one as of the other: the nearer one.
                    if d.abs() < 1.0 { off(b).total_cmp(&off(a)) } else { d.total_cmp(&0.0) }
                })
                .map(|(j, _)| j)
        }
    }
}

/// What is wrong with a typed proxy address, if anything (empty = no proxy, fine).
pub fn proxy_problem(p: &str) -> Option<&'static str> {
    if p.is_empty() {
        return None;
    }
    let scheme_ok = ["http://", "https://", "socks5://", "socks5h://"].iter().any(|s| p.starts_with(s));
    let host = p.split("://").nth(1).unwrap_or("").rsplit('@').next().unwrap_or("");
    if !scheme_ok || host.is_empty() || reqwest::Proxy::all(p).is_err() || reqwest::Url::parse(p).is_err() {
        return Some("Not a proxy address (http://, socks5:// or socks5h://host:port)");
    }
    None
}

/// A letter as a capital; "ß" stays as it is (it never starts a word, and "SS" is two letters).
fn capital(c: char) -> String {
    if c == 'ß' { c.to_string() } else { c.to_uppercase().collect() }
}

fn key_label(k: K, naming: bool, upper: bool, layout: Layout) -> String {
    match k {
        K::Ch(c) if upper => capital(c),
        K::Ch(c) => c.to_string(),
        K::Space => "Space".into(),
        K::Back => "\u{232B}".into(),
        K::Clear => "Clear".into(),
        // Shows what the letters become.
        K::Shift if upper => "abc".into(),
        K::Shift => "ABC".into(),
        // Shows what the letters become.
        K::Accents => match next_layout(layout, native_alphabet(crate::i18n::current()).is_some()) {
            Layout::Latin => "a\u{2013}z".into(),
            Layout::Accented => "\u{E1}\u{E9}".into(),
            Layout::Native => letters(Layout::Native).chars().take(3).collect(),
        },
        K::Field => String::new(),
        K::Go if naming => "Save".into(),
        K::Go => "Search".into(),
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

pub struct SearchScreen {
    entry: EntryId,
    /// The focus, gliding from button to button.
    lens: crate::motion::Lens,
    /// Set when the keyboard types a name instead of a search.
    naming: Option<NamePurpose>,
    /// The letters are typed as capitals.
    upper: bool,
    /// The set of letters shown.
    layout: Layout,
    /// Where typing goes, in characters (the TV keyboard's arrows move it); `None`: at the end.
    cursor: Option<usize>,
    /// The key the focus goes to on the next frame (the layout key, after the keys changed).
    focus_req: std::cell::Cell<Option<u32>>,
    query: String,
    recent: Vec<String>,
    sug: VList,
    /// The two columns of suggestions beside the TV's keyboard.
    tv_sug: [VList; 2],
    state: State,
    /// What was found, under the field.
    found: Option<Results>,
    /// The channel that is searched, on its own page (`feed::find`).
    within: Option<String>,
}

fn recent_searches() -> Vec<String> {
    yt_core::search_history::SearchHistory::load().list().iter().take(10).cloned().collect()
}

impl SearchScreen {
    pub fn new(entry: EntryId) -> Self {
        SearchScreen {
            lens: Default::default(),
            entry,
            naming: None,
            upper: false,
            layout: Layout::Latin,
            cursor: None,
            focus_req: std::cell::Cell::new(None),
            query: String::new(),
            recent: recent_searches(),
            sug: VList { entry, group: G_SUG, base: SUG_BASE, rect: Rect::new(1056.0, 308.0, 800.0, 700.0), row_h: 70.0, text_size: 29, state: Default::default() },
            tv_sug: [(G_SUG, 0), (G_SUG2, 1)].map(|(group, c)| VList {
                entry,
                group,
                base: SUG_BASE + (c * TV_ROWS) as u32,
                rect: Rect::new(64.0 + c as f32 * 908.0, TV_Y, 884.0, TV_ROWS as f32 * TV_ROW_H),
                row_h: TV_ROW_H,
                text_size: 29,
                state: Default::default(),
            }),
            state: State(String::new()),
            found: None,
            within: None,
        }
    }
    /// The search on channel `ch`'s page.
    pub(super) fn in_channel(entry: EntryId, ch: String) -> Self {
        let mut s = Self::new(entry);
        s.recent.clear();
        s.within = Some(ch);
        s.fit_suggestions();
        s.focus_req.set(Some(s.first_key().elem));
        s
    }
    /// The keyboard typing a name, the field starting with the current name (when renaming).
    pub fn name(entry: EntryId, purpose: NamePurpose) -> Self {
        let mut s = Self::new(entry);
        s.recent.clear();
        s.query = match &purpose {
            NamePurpose::RenameLocal(_, t) => t.clone(),
            NamePurpose::NewLocal(_) => String::new(),
            NamePurpose::SettingsSearch(q) => q.clone(),
            NamePurpose::RenameSection(_, n) | NamePurpose::RenameGroup(_, n) => n.clone(),
            NamePurpose::Proxy(p) => p.clone(),
            NamePurpose::BlockWord | NamePurpose::NewLayout => String::new(),
        };
        // A new name starts with a capital letter (the settings are searched in any case).
        s.upper = s.query.is_empty() && !matches!(purpose, NamePurpose::SettingsSearch(_) | NamePurpose::Proxy(_) | NamePurpose::BlockWord);
        s.state = State(s.query.clone());
        s.naming = Some(purpose);
        s
    }
    /// The keyboard types a name (not words to look for).
    fn names(&self) -> bool {
        self.naming.as_ref().is_some_and(|p| !matches!(p, NamePurpose::SettingsSearch(_)))
    }
    /// The keyboard types an address (a proxy URL).
    fn address(&self) -> bool {
        matches!(self.naming, Some(NamePurpose::Proxy(_)))
    }
    /// The keys and where they are.
    fn keys(&self) -> Vec<(K, Rect)> {
        place_keys(&if self.address() { address_keys() } else { keys_for(self.names(), self.layout) })
    }
    /// The key the focus starts on: the first letter.
    fn first_key(&self) -> FocusKey<u32> {
        self.kkey(self.keys().iter().position(|(k, _)| matches!(k, K::Ch(c) if !c.is_ascii_digit())).unwrap_or(0))
    }
    /// The last key of the row at height `y` (Left from the suggestions).
    fn key_at_side(&self, y: f32) -> FocusKey<u32> {
        let keys = self.keys();
        let off = |r: &Rect| (r.y + r.h / 2.0 - y).abs();
        let i = (0..keys.len()).min_by(|&a, &b| off(&keys[a].1).total_cmp(&off(&keys[b].1)).then(b.cmp(&a))).unwrap_or(0);
        self.kkey(i)
    }
    /// The lists the `n` suggestions stand in: each with its first one's number and how many.
    fn lists(&self, n: usize) -> Vec<(&VList, usize, usize)> {
        self.lists_beside(n, crate::textin::exclusive())
    }
    fn lists_beside(&self, n: usize, tv_keyboard: bool) -> Vec<(&VList, usize, usize)> {
        if tv_keyboard {
            let left = n.min(TV_ROWS);
            vec![(&self.tv_sug[0], 0, left), (&self.tv_sug[1], left, n - left)]
        } else {
            vec![(&self.sug, 0, n)]
        }
    }
    fn sug_key(&self, i: usize) -> FocusKey<u32> {
        FocusKey { entry: self.entry, elem: SUG_BASE + i as u32 }
    }
    fn kkey(&self, i: usize) -> FocusKey<u32> {
        FocusKey { entry: self.entry, elem: KEY_BASE + i as u32 }
    }
    /// Recent searches while nothing is typed, live suggestions after.
    fn suggestions<'a>(&'a self, cx: &'a Cx<'_, YtHost>) -> &'a [String] {
        let all: &[String] = if self.naming.is_some() {
            &[]
        } else if self.query.is_empty() {
            &self.recent
        } else {
            &cx.views.store.suggestions
        };
        &all[..if crate::textin::exclusive() { all.len().min(2 * TV_ROWS) } else { all.len() }]
    }
    fn search(&mut self, q: &str, record: bool, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        // The TV's keyboard goes with the search (a suggestion picked as well as its Enter).
        crate::textin::hide();
        if let Some(ch) = self.within.clone() {
            if q.trim().is_empty() {
                fx.push(Fx::App(YtFx::Toast("Type something to search for".into())));
                fx.invalidate(plx_machine::present::Provenance::Input);
            } else {
                self.show_results(FeedKey::channel_find(&ch, q.trim()), cx, fx);
            }
        } else if !q.trim().is_empty() {
            if record {
                let _ = yt_core::search_history::record(q.trim());
            }
            self.show_results(FeedKey::Search { query: q.trim().to_string(), params: None }, cx, fx);
            self.recent = recent_searches();
        }
    }
    /// Save: the typed name goes to its purpose and the keyboard closes. A blank name does
    /// nothing but say so.
    fn save_name(&self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        crate::textin::hide();
        let Some(purpose) = &self.naming else { return };
        if matches!(purpose, NamePurpose::SettingsSearch(_)) {
            super::settings_search::submit(&self.query);
            fx.push(Fx::Nav(NavOp::Pop));
            return;
        }
        // Before the blank-name check: an empty proxy clears it.
        if let NamePurpose::Proxy(_) = purpose {
            let p = self.query.trim().to_string();
            if let Some(why) = proxy_problem(&p) {
                fx.push(Fx::App(YtFx::Toast(why.into())));
                return;
            }
            fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.proxy_url = p))));
            fx.push(Fx::App(YtFx::Toast("Saved: applies after a restart".into())));
            fx.push(Fx::Nav(NavOp::Pop));
            return;
        }
        let title = self.query.trim().to_string();
        if title.is_empty() {
            let none = if self.names() { "Type a name first" } else { "Type something to search for" };
            fx.push(Fx::App(YtFx::Toast(none.into())));
            return;
        }
        let op = match purpose {
            NamePurpose::NewLocal(videos) => LocalOp::Create { title, videos: videos.clone() },
            NamePurpose::RenameLocal(id, _) => LocalOp::Rename { list_id: id.clone(), title },
            NamePurpose::SettingsSearch(_) | NamePurpose::Proxy(_) => return,
            NamePurpose::BlockWord => {
                let list = &cx.views.store.settings.blocked_words;
                if !crate::words::add(&mut list.clone(), &title) {
                    fx.push(Fx::App(YtFx::Toast("That word is on the list already".into())));
                    return;
                }
                fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| {
                    crate::words::add(&mut s.blocked_words, &title);
                }))));
                fx.push(Fx::Nav(NavOp::Pop));
                return;
            }
            NamePurpose::NewLayout => {
                if !crate::layout::name_free(&cx.views.store.settings, &title) {
                    fx.push(Fx::App(YtFx::Toast("There is a layout with that name already".into())));
                    return;
                }
                fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| crate::layout::change(s, |s| crate::layout::add(s, &title))))));
                fx.push(Fx::App(YtFx::Toast("Saved. What you change from now on is changed in this layout.".into())));
                fx.push(Fx::Nav(NavOp::Pop));
                return;
            }
            NamePurpose::RenameSection(key, _) => {
                let key = key.clone();
                fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| {
                    s.section_names.retain(|(k, _)| *k != key);
                    s.section_names.push((key, title));
                }))));
                fx.push(Fx::Nav(NavOp::Pop));
                return;
            }
            NamePurpose::RenameGroup(id, _) => {
                fx.push(Fx::App(YtFx::Act(crate::host::UserAction::RenameGroup(id.clone(), title))));
                fx.push(Fx::Nav(NavOp::Pop));
                return;
            }
        };
        fx.push(Fx::App(YtFx::Local(op)));
        fx.push(Fx::Nav(NavOp::Pop));
    }
    /// `s` typed where the cursor is.
    fn insert(&mut self, s: &str) {
        match self.cursor {
            None => self.query.push_str(s),
            Some(c) => {
                let at = self.query.char_indices().nth(c).map_or(self.query.len(), |(i, _)| i);
                self.query.insert_str(at, s);
                self.cursor = Some(c + s.chars().count());
            }
        }
    }

    /// The character before the cursor, deleted.
    fn backspace(&mut self) {
        match self.cursor {
            None => {
                self.query.pop();
            }
            Some(0) => {}
            Some(c) => {
                if let Some((i, _)) = self.query.char_indices().nth(c - 1) {
                    self.query.remove(i);
                }
                self.cursor = Some(c - 1);
            }
        }
    }

    /// The cursor one character left (`-1`) or right; at the end again, it follows the typing.
    fn move_cursor(&mut self, d: i32) {
        let n = self.query.chars().count();
        let c = self.cursor.unwrap_or(n) as i32 + d;
        self.cursor = if c >= n as i32 { None } else { Some(c.max(0) as usize) };
    }

    fn press(&mut self, cx: &Cx<'_, YtHost>, k: K, record: bool, fx: &mut Effects<'_, YtHost>) {
        match k {
            K::Ch(c) if self.upper && self.naming.is_some() => {
                self.insert(&capital(c));
                // As on a phone keyboard: one capital letter, then small letters again.
                self.upper = false;
            }
            K::Ch(c) => self.insert(&c.to_string()),
            K::Shift => self.upper = !self.upper,
            K::Field => crate::textin::show(),
            K::Accents => {
                self.layout = next_layout(self.layout, native_alphabet(crate::i18n::current()).is_some());
                // The letters' count changed: the focus stays on this key in its new place.
                if let Some(i) = self.keys().iter().position(|(k, _)| *k == K::Accents) {
                    self.focus_req.set(Some(KEY_BASE + i as u32));
                }
                // (Another alphabet may have another number of rows.)
                self.fit_suggestions();
            }
            K::Go if self.naming.is_some() => {
                self.save_name(cx, fx);
                // A refused name stays on this screen: its toast needs a frame.
                fx.invalidate(plx_machine::present::Provenance::Input);
                return;
            }
            K::Space => self.insert(" "),
            K::Back => self.backspace(),
            K::Clear => {
                self.query.clear();
                self.cursor = None;
            }
            K::Go => {
                let q = self.query.clone();
                self.search(&q, record, cx, fx);
                return;
            }
        }
        self.state = State(self.query.clone());
        // (Nothing typed: the last word's suggestions go.)
        if self.naming.is_none() {
            fx.push(Fx::App(YtFx::Suggest(self.query.clone())));
        }
        fx.invalidate(plx_machine::present::Provenance::Input);
    }
}

impl SearchScreen {
    /// What the results on the page do with `ev`; `None` when it is (also) the keyboard's.
    fn step_results(&mut self, ev: &ScreenEvent<YtHost>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Option<Handled> {
        use plx_machine::machine::{Edge, Key};
        self.found.as_ref()?;
        let on_results = cx.focus.current.is_some_and(|k| k.entry == self.entry && !is_typing(k.elem));
        match ev {
            ScreenEvent::Activate(e) if *e == FIELD_BTN => {
                if self.typing() {
                    self.fold_keys(true, cx, fx);
                } else {
                    self.open_keys(fx);
                }
                return Some(Handled::Yes);
            }
            ScreenEvent::Activate(e) if is_typing(*e) => return None,
            // BACK: the keyboard folds, the cards go back up to the field, and from there it leaves.
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Back, edge: Edge::Down, .. }, .. }) => {
                if self.typing() {
                    self.fold_keys(false, cx, fx);
                    return Some(Handled::Yes);
                }
                let linked = self.found.as_ref().is_some_and(|r| r.linked);
                if linked || cx.focus.current.is_none_or(|k| k.elem == FIELD_BTN) {
                    return Some(Handled::No);
                }
                self.focus_req.set(Some(FIELD_BTN));
                fx.invalidate(plx_machine::present::Provenance::Input);
                return Some(Handled::Yes);
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Text(_), .. }) => return None,
            ScreenEvent::Input(_) | ScreenEvent::Activate(_) | ScreenEvent::PressCommit(_) | ScreenEvent::PressHold(_) if !on_results => return None,
            ScreenEvent::FocusMoved { to, .. } if to.entry == self.entry => {
                if is_typing(to.elem) {
                    if let Some(r) = &mut self.found {
                        r.open = true;
                    }
                } else if self.typing() {
                    crate::textin::hide();
                    self.close_keys();
                }
            }
            // The filters' menu closed with others.
            ScreenEvent::Uncover => {
                if let Some(key) = results::take_filtered() {
                    self.show_results(key, cx, fx);
                    return Some(Handled::Yes);
                }
            }
            _ => {}
        }
        let handled = self.found.as_mut()?.page.step(ev, cx, fx);
        match ev {
            ScreenEvent::Input(_) | ScreenEvent::Activate(_) | ScreenEvent::PressCommit(_) | ScreenEvent::PressHold(_) => Some(handled),
            // The keyboard comes with the page only where nothing was found yet.
            ScreenEvent::Mount => Some(handled),
            _ => None,
        }
    }
}

impl Machine<YtHost> for SearchScreen {
    type Ev = ScreenEvent<YtHost>;
    fn step(&mut self, ev: &Self::Ev, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Handled {
        if let Some(a) = super::common::press_commit_as_activate(ev, cx, |e| self.found.is_none() || is_typing(e) || e == FIELD_BTN) {
            return self.step(&a, cx, fx);
        }
        if let Some(handled) = self.step_results(ev, cx, fx) {
            return handled;
        }
        match ev {
            ScreenEvent::Activate(e) if (KEY_BASE..SUG_BASE).contains(e) => {
                if let Some((k, _)) = self.keys().get((e - KEY_BASE) as usize).copied() {
                    self.press(cx, k, cx.views.store.settings.search_history, fx);
                }
                Handled::Yes
            }
            ScreenEvent::Activate(e) if *e >= SUG_BASE && is_typing(*e) => {
                if let Some(q) = self.suggestions(cx).get((e - SUG_BASE) as usize).cloned() {
                    self.search(&q, cx.views.store.settings.search_history, cx, fx);
                }
                Handled::Yes
            }
            ScreenEvent::Async(_, YtMsg::Suggestions) => {
                fx.invalidate(plx_machine::present::Provenance::Lifecycle);
                Handled::Yes
            }
            // The TV's keyboard: its text, Backspace and Enter, as if typed on the keys here.
            ScreenEvent::Input(InputEvent { kind: InputKind::Text(edit), .. }) => {
                let record = cx.views.store.settings.search_history;
                match edit {
                    TextEdit::Commit(t) if &**t == "\n" => {
                        crate::textin::hide();
                        self.press(cx, K::Go, record, fx);
                    }
                    TextEdit::Commit(t) => {
                        for c in t.chars().filter(|c| !c.is_control()) {
                            self.press(cx, if c == ' ' { K::Space } else { K::Ch(c) }, record, fx);
                        }
                    }
                    TextEdit::Backspace => self.press(cx, K::Back, record, fx),
                    TextEdit::Clear => self.press(cx, K::Clear, record, fx),
                    TextEdit::Left => self.move_cursor(-1),
                    TextEdit::Right => self.move_cursor(1),
                }
                fx.invalidate(plx_machine::present::Provenance::Input);
                Handled::Yes
            }
            ScreenEvent::FocusMoved { to, .. } if crate::textin::exclusive() && to.entry == self.entry && to.elem == KEY_BASE => {
                crate::textin::show();
                fx.invalidate(plx_machine::present::Provenance::Input);
                Handled::Yes
            }
            ScreenEvent::Mount if crate::textin::exclusive() => {
                crate::textin::show();
                Handled::Yes
            }
            // Back from the results: what was just searched for is a recent search now.
            ScreenEvent::Uncover if self.naming.is_none() && self.within.is_none() => {
                self.recent = recent_searches();
                fx.invalidate(plx_machine::present::Provenance::Lifecycle);
                Handled::Yes
            }
            // Left, or covered by the results: the TV's keyboard goes.
            ScreenEvent::Unmount | ScreenEvent::Cover => {
                crate::textin::hide();
                Handled::Yes
            }
            ScreenEvent::Input(_) => Handled::No,
            _ => Handled::Yes,
        }
    }
}

impl Focusable<YtHost> for SearchScreen {
    fn groups(&self, cx: &Cx<'_, YtHost>, out: &mut Vec<GroupSpec>) {
        if let Some(r) = &self.found {
            r.page.groups(cx, out);
            if !r.open {
                out.push(GroupSpec {
                    id: G_FIELD,
                    kind: GroupKind::Row { wrap: false },
                    seat: Seat::First,
                    reachable: AxisMask::BOTH,
                    edge: [EdgeRule::Geometric; 4],
                    extent: self.field(cx),
                    len: 1,
                    elem: ElemKind::Control,
                });
                return;
            }
        }
        let keys = self.keys();
        out.push(GroupSpec {
            id: G_KEYS,
            kind: GroupKind::Free,
            seat: Seat::Remembered,
            reachable: AxisMask::BOTH,
            edge: [EdgeRule::Geometric; 4],
            extent: keys.iter().map(|k| k.1).reduce(|a, b| Rect::new(a.x.min(b.x), a.y.min(b.y), (a.x + a.w).max(b.x + b.w) - a.x.min(b.x), (a.y + a.h).max(b.y + b.h) - a.y.min(b.y))).unwrap_or(FIELD),
            len: keys.len(),
            elem: ElemKind::Control,
        });
        for (l, _, len) in self.lists(self.suggestions(cx).len()) {
            if len > 0 {
                out.push(l.spec(len));
            }
        }
    }
    fn group_of(&self, key: &u32, cx: &Cx<'_, YtHost>) -> Option<GroupId> {
        if let Some(r) = self.found.as_ref().filter(|_| !is_typing(*key)) {
            return if *key == FIELD_BTN { Some(G_FIELD) } else { r.page.group_of(key, cx) };
        }
        Some(match key.checked_sub(SUG_BASE) {
            None => G_KEYS,
            Some(i) if crate::textin::exclusive() && i as usize >= TV_ROWS => G_SUG2,
            Some(_) => G_SUG,
        })
    }
    fn neighbour(&self, key: FocusKey<u32>, dir: Dir, cx: &Cx<'_, YtHost>) -> Step<u32> {
        if let Some(step) = self.beside_results(key, dir, cx) {
            return step;
        }
        // Down from the keyboard, or from the last suggestion, are the results.
        match self.beside_keys(key, dir, cx) {
            Step::Edge if dir == Dir::Down => self.first_result(cx).map_or(Step::Edge, |elem| Step::Move(FocusKey { entry: self.entry, elem })),
            s => s,
        }
    }
    fn place(&self, key: &u32, cx: &Cx<'_, YtHost>, at: At) -> Option<Placed> {
        if let Some(r) = self.found.as_ref().filter(|r| !is_typing(*key) || !r.open) {
            if *key == FIELD_BTN {
                let r = self.field(cx);
                return Some(Placed { rect: r, rest_rect: r, clip: Rect::new(0.0, 0.0, 1920.0, 1080.0), index: Some(0) });
            }
            return r.page.place(key, cx, at);
        }
        if *key >= SUG_BASE {
            let n = self.suggestions(cx).len();
            return self.lists(n).into_iter().find_map(|(l, _, len)| l.place(*key, len, l.focused(cx, len)));
        }
        let i = key.checked_sub(KEY_BASE)? as usize;
        self.keys().get(i).map(|&(_, r)| {
            Placed { rect: r, rest_rect: r, clip: Rect::new(0.0, 0.0, 1920.0, 1080.0), index: Some(i as u32) }
        })
    }
    fn reconcile(&self, want: FocusKey<u32>, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        if let Some(e) = self.focus_req.take() {
            return FocusKey { entry: self.entry, elem: e };
        }
        if let Some(r) = &self.found {
            if want.elem == FIELD_BTN {
                return want;
            }
            if !is_typing(want.elem) || !r.open {
                return r.page.reconcile(want, cx);
            }
        }
        // Fewer keys than before (another layout): the last one.
        let n = self.keys().len();
        if (KEY_BASE..SUG_BASE.min(KEY_BASE + 10_000)).contains(&want.elem) && (want.elem - KEY_BASE) as usize >= n {
            return self.kkey(n - 1);
        }
        if want.elem >= SUG_BASE && (want.elem - SUG_BASE) as usize >= self.suggestions(cx).len() {
            return self.first_key();
        }
        if want.elem < KEY_BASE {
            return self.first_key();
        }
        want
    }
    fn seat(&self, g: GroupId, from: Placed, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        if let Some(r) = self.found.as_ref().filter(|_| g.0 < G_KEYS.0) {
            return r.page.seat(g, from, cx);
        }
        match g {
            G_FIELD => FocusKey { entry: self.entry, elem: FIELD_BTN },
            G_SUG => self.sug_key(0),
            G_SUG2 => self.sug_key(TV_ROWS),
            _ => self.first_key(),
        }
    }
}

impl SearchScreen {
    /// An arrow from a key or a suggestion.
    fn beside_keys(&self, key: FocusKey<u32>, dir: Dir, cx: &Cx<'_, YtHost>) -> Step<u32> {
        let sugs = self.suggestions(cx).len();
        if key.elem >= SUG_BASE {
            let i = (key.elem - SUG_BASE) as usize;
            if !crate::textin::exclusive() {
                if dir == Dir::Left {
                    let y = self.sug.place(key.elem, sugs, Some(i)).map_or(KEYS_Y, |p| p.rect.y + p.rect.h / 2.0);
                    return Step::Move(self.key_at_side(y));
                }
                return self.sug.neighbour(key, dir, sugs);
            }
            let to = match dir {
                // Up from the top: the field, which brings the keyboard back.
                Dir::Up if i % TV_ROWS == 0 => return Step::Move(self.kkey(0)),
                Dir::Up => Some(i - 1),
                Dir::Down if i % TV_ROWS + 1 < TV_ROWS && i + 1 < sugs => Some(i + 1),
                Dir::Left if i >= TV_ROWS => Some(i - TV_ROWS),
                Dir::Right if i < TV_ROWS && sugs > TV_ROWS => Some((i + TV_ROWS).min(sugs - 1)),
                _ => None,
            };
            return to.map_or(Step::Edge, |j| Step::Move(self.sug_key(j)));
        }
        if crate::textin::exclusive() {
            return if dir == Dir::Down && sugs > 0 { Step::Move(self.sug_key(0)) } else { Step::Edge };
        }
        let keys = self.keys();
        let i = ((key.elem - KEY_BASE) as usize).min(keys.len() - 1);
        match key_toward(&keys, i, dir) {
            Some(j) => Step::Move(self.kkey(j)),
            None if dir == Dir::Right && sugs > 0 => Step::Move(self.sug.key(0)),
            None => Step::Edge,
        }
    }
}

impl Screen<YtHost> for SearchScreen {
    fn name(&self) -> &'static str {
        // (Results are a page of cards like the others: previews play there.)
        if self.typing() { "search" } else { "feed" }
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
        // Each key answers the pointer over half the gap around it too, so the keys tile the
        // keyboard with no gaps. A click types the key at once, as the button goes down: the Magic
        // Remote's pointer jiggles as it is pressed, and a press held until the button came up was
        // cancelled whenever the pointer slipped onto another key meanwhile (the key never typed).
        let folded = self.fold(p.is_recording());
        let page = p.translate(0.0, -self.scrolled());
        // Its way up under the field, as the results come.
        let gone = crate::motion::smooth(folded * 2.4);
        let up = p.translate(0.0, -90.0 * folded).alpha(1.0 - gone);
        let keys = self.keys();
        for (i, &(_, r)) in keys.iter().enumerate().filter(|_| self.typing()) {
            let half = KEY_GAP / 2.0;
            let hit = Rect::new(r.x - half, r.y - half, r.w + KEY_GAP, r.h + KEY_GAP);
            let p = f.painter;
            f.stop(p, Stop { key: self.kkey(i), rect: hit, rest_rect: hit, clip: Rect::new(0.0, 0.0, 1920.0, 1080.0), hover: Hover::Focus, activate: Activate::Direct });
        }
        let heading = match &self.naming {
            None if self.within.is_some() => "",
            None => "Search",
            Some(NamePurpose::NewLocal(_)) => "Name of the new playlist on this TV",
            Some(NamePurpose::RenameLocal(..)) => "New name of the playlist",
            Some(NamePurpose::SettingsSearch(_)) => "Search settings",
            Some(NamePurpose::RenameSection(..)) => "New name of the section",
            Some(NamePurpose::RenameGroup(..)) => "New name of the group",
            Some(NamePurpose::NewLayout) => "Name of the new layout",
            Some(NamePurpose::BlockWord) => "Hide videos with this word or phrase",
            Some(NamePurpose::Proxy(_)) => "Proxy for the app (empty for none)",
        };
        if self.scrolled() < FIELD.y + FIELD.h {
            self.draw_field(f, page, heading);
        }
        if gone < 1.0 {
            self.draw_keys(f, up, keys);
        }
        if let Some(r) = &mut self.found {
            let waiting = r.open;
            r.page.draw(f);
            // (They say what there is to say, too.)
            if waiting {
                // The results under the keyboard: a click goes on to them.
                let r = Rect::new(0.0, crate::screens::feed::SEARCH_TOP + r.page.under(), 1920.0, 1080.0);
                f.stop(p, Stop { key: FocusKey { entry: self.entry, elem: FIELD_BTN }, rect: r, rest_rect: r, clip: Rect::new(0.0, 0.0, 1920.0, 1080.0), hover: Hover::Ignore, activate: Activate::Direct });
            } else {
                let r = self.field(cx);
                ui::stop(f, FocusKey { entry: self.entry, elem: FIELD_BTN }, r, Rect::new(0.0, 0.0, 1920.0, 1080.0));
            }
        } else {
            // A refused name or address says why here.
            super::common::toast(p, cx);
        }
        #[cfg(feature = "sim")]
        if crate::textin::exclusive() && crate::textin::active() {
            // Where the TV's keyboard would be.
            ui::fill(p, Rect::new(0.0, 720.0, 1920.0, 360.0), 0.0, [0.20, 0.21, 0.24, 1.0]);
            ui::text_raw(p, "Simulator: the TV's keyboard is here", 960.0, 870.0, 30, ui::DIM, ui::ALIGN_CENTER, false);
        }
    }
    fn redraw_focused(&self, f: &mut DrawFrame<'_, '_, YtHost>, focus: Option<FocusKey<u32>>) {
        if let Some(r) = self.found.as_ref().filter(|r| !r.open) {
            r.page.redraw_focused(f, focus);
        }
    }
    fn render(&self) -> RenderStrategy {
        RenderStrategy::Page
    }
}

impl SearchScreen {
    /// The page's title and the field with the words in it, on `p`, which scrolls.
    fn draw_field(&self, f: &DrawFrame<'_, '_, YtHost>, p: plx_ui::Painter, heading: &str) {
        let cx = f.cx;
        match &self.within {
            Some(ch) => self.draw_channel(p, f, ch),
            None => {
                ui::text(p, heading, 64.0, 46.0, 46, ui::WHITE, ui::ALIGN_LEFT, true);
            }
        }
        // Query field
        let field = Rect { y: FIELD.y, ..self.field(cx) };
        let typing = self.typing();
        let field_focus = cx.focus.current.is_some_and(|k| k.entry == self.entry && (k.elem == FIELD_BTN || k.elem == KEY_BASE && crate::textin::exclusive()));
        if field_focus {
            ui::fill(p, Rect::new(field.x - 4.0, field.y - 4.0, field.w + 8.0, field.h + 8.0), field.h / 2.0 + 4.0, ui::WHITE);
            ui::fill(p, field, field.h / 2.0, [0.13, 0.13, 0.14, 1.0]);
        } else {
            crate::glass::panel(p, field, field.h / 2.0);
        }
        let glyph = if self.naming.is_none() { ui::icon::Kind::Search } else { ui::icon::Kind::Pencil };
        ui::icon::draw(p, glyph, Rect::new(field.x + 34.0, field.y + 28.0, 36.0, 36.0), ui::DIM, false);
        // The query as typed (its end, with the cursor, when it is longer than the field).
        let room = field.w - 140.0;
        if self.query.is_empty() {
            let hint = crate::i18n::tr(if self.within.is_some() {
                "Search this channel"
            } else if crate::textin::exclusive() {
                if crate::textin::active() { "Type with the TV's keyboard" } else { "Press OK to type" }
            } else if self.address() {
                "For example socks5h://192.168.0.10:1080"
            } else if self.names() {
                "Type the name with the keyboard below\u{2026}"
            } else {
                "Type with the keyboard below\u{2026}"
            });
            ui::text_cut(p, f.measure, hint, field.x + 92.0, field.y + 20.0, room, 40, ui::FAINT, ui::ALIGN_LEFT, false);
        } else {
            // Longer than the field: its start fades out at the left edge.
            let shown = match self.cursor {
                // (Nothing is typed now.)
                _ if !typing => self.query.clone(),
                None => format!("{}|", self.query),
                Some(c) => {
                    let at = self.query.char_indices().nth(c).map_or(self.query.len(), |(i, _)| i);
                    format!("{}|{}", &self.query[..at], &self.query[at..])
                }
            };
            ui::text_cut_start(p, f.measure, &shown, field.x + 92.0, field.y + 20.0, room, 40, ui::WHITE, false);
        }
    }

    /// The channel that is searched, in place of the title: its picture and its name.
    fn draw_channel(&self, p: plx_ui::Painter, f: &DrawFrame<'_, '_, YtHost>, ch: &str) {
        let head = f.cx.views.store.channel_headers.get(ch);
        let r = Rect::new(64.0, 34.0, 80.0, 80.0);
        let tex = head.and_then(|h| h.avatar.as_deref()).map_or(0, |u| plx_ui::tex::resolve_wh_on(0, u, 0, 0, false).0);
        if tex != 0 {
            p.tex_uv(tex, [0.0, 0.0, 1.0, 1.0], r, crate::looks::rad(40.0), ui::dimmed(ui::WHITE));
        } else {
            ui::fill(p, r, 40.0, [1.0, 1.0, 1.0, 0.14]);
        }
        let name = head.map_or(crate::i18n::tr("Channel"), |h| h.name.as_str());
        ui::text_cut(p, f.measure, name, 168.0, 46.0, 1600.0, 46, ui::WHITE, ui::ALIGN_LEFT, true);
    }

    /// The keys and the suggestions, on `p`, which folds away.
    fn draw_keys(&mut self, f: &mut DrawFrame<'_, '_, YtHost>, p: plx_ui::Painter, keys: Vec<(K, Rect)>) {
        let cx = f.cx;
        // Keyboard, on a slab of glass.
        if let Some((_, last)) = keys.last().filter(|_| !crate::textin::exclusive()) {
            let slab = Rect::new(KEYS_X - 26.0, KEYS_Y - 26.0, KEYS_W + 52.0, last.y + last.h - KEYS_Y + 52.0);
            crate::glass::panel(p, slab, 48.0);
        }
        let focused = cx.focus.current.filter(|k| k.entry == self.entry).map(|k| k.elem);
        let naming = self.names();
        for (k, r) in keys.iter().filter(|(k, _)| *k != K::Field) {
            crate::glass::key(p, *r, *k == K::Go);
        }
        let to = keys.iter().enumerate().find(|(i, (k, _))| *k != K::Field && focused == Some(KEY_BASE + *i as u32)).map(|(_, (_, r))| *r);
        let lens = if p.is_recording() { to } else { self.lens.step(to) };
        if let Some(l) = lens {
            crate::glass::lens(p, l, crate::glass::KEY_RAD);
        }
        for (k, r) in keys {
            if k == K::Field {
                continue; // drawn above, as the field
            }
            let is_focus = crate::motion::under(lens, r);
            let mut size = if matches!(k, K::Ch(_)) { 36 } else if r.w > KEY_H * 1.4 { 28 } else { 24 };
            let ink = if is_focus { [0.0, 0.0, 0.0, 1.0] } else { ui::WHITE };
            // A long word ("Очистить", "Leerzeichen") smaller until it fits its key.
            let label = key_label(k, naming, self.upper, self.layout);
            let label = crate::i18n::tr(&label);
            while size > 14 && ui::text_width(f.measure, label, size, true) > r.w - 12.0 {
                size -= 1;
            }
            let _raw = (k == K::Go && !is_focus).then(crate::looks::raw);
            ui::text_raw(p, label, r.x + r.w / 2.0, r.y + (r.h - size as f32 * 1.25) / 2.0, size, ink, ui::ALIGN_CENTER, true);
        }
        // Suggestions
        let sugs = self.suggestions(cx);
        let tv = crate::textin::exclusive();
        for (l, from, len) in self.lists(sugs.len()) {
            let rows: Vec<Row> = sugs[from..from + len].iter().map(|s| Row::new(s.clone()).icon(ui::icon::Kind::Search).raw()).collect();
            l.draw(p, f.measure, &rows, l.focused(cx, len));
            if self.typing() {
                l.stops(f, len);
            }
        }
        if self.naming.is_none() {
            let (x, y) = if tv { (88.0, 246.0) } else { (1080.0, 262.0) };
            if sugs.is_empty() {
                ui::text(p, "Suggestions appear here as you type.", x, y + if tv { 12.0 } else { 38.0 }, 28, ui::FAINT, ui::ALIGN_LEFT, false);
            } else if self.query.is_empty() {
                ui::text(p, "Recent searches", x, y, 26, ui::FAINT, ui::ALIGN_LEFT, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_addresses() {
        for ok in ["", "socks5h://192.168.0.10:1080", "socks5://127.0.0.1:1080", "http://proxy.lan:8080", "http://user:pw@10.0.0.1:3128"] {
            assert_eq!(proxy_problem(ok), None, "{ok}");
        }
        for bad in ["192.168.0.10:1080", "socks5h://", "ftp://10.0.0.1:21", "socks5h//10.0.0.1:1080"] {
            assert!(proxy_problem(bad).is_some(), "{bad}");
        }
        // Every key a URL needs is on the address keyboard.
        let keys = place_keys(&address_keys());
        for c in "socks5h://user@192.168.0.10:1080/".chars() {
            assert!(keys.iter().any(|k| k.0 == K::Ch(c)), "{c}");
        }
    }

    #[test]
    fn accented_layout_keeps_the_grid() {
        assert_eq!(ACCENTED.chars().count(), LETTERS.chars().count());
        assert_eq!(keys_for(true, Layout::Accented).len(), keys_for(true, Layout::Latin).len());
        assert_eq!(keys_for(false, Layout::Accented).len(), keys_for(false, Layout::Latin).len());
        let caps: String = "áéíóöőúüűß".chars().map(capital).collect();
        assert_eq!(caps, "ÁÉÍÓÖŐÚÜŰß");
        for c in "áéíóöőúüűäßñçèêà".chars() {
            assert!(ACCENTED.contains(c), "{c} missing");
        }
    }

    #[test]
    fn the_cursor_edits_where_it_is() {
        let mut s = SearchScreen::new(plx_machine::machine::EntryId(1));
        s.insert("ábc");
        s.move_cursor(-1);
        s.move_cursor(-1);
        s.insert("x");
        assert_eq!((s.query.as_str(), s.cursor), ("áxbc", Some(2)));
        s.backspace();
        s.backspace();
        assert_eq!((s.query.as_str(), s.cursor), ("bc", Some(0)));
        s.backspace();
        s.move_cursor(1);
        s.move_cursor(1);
        assert_eq!(s.cursor, None, "at the end it follows the typing again");
        s.insert("d");
        assert_eq!(s.query, "bcd");
    }

    /// No holes, whatever the letters: every row spans the keyboard, and all of it is on the screen.
    #[test]
    fn every_row_of_keys_is_full() {
        let alphabets = ["ru", "uk", "bg", "sr", "el", "he", "ar", "fa", "hy", "ka"].map(|c| native_alphabet(c).unwrap().chars().count() + 4);
        assert!(alphabets.iter().all(|n| n.div_ceil(ROW_MAX) <= 5), "at most seven rows");
        assert!(KEYS_Y + 7.0 * (KEY_H + KEY_GAP) <= 1040.0);
        for rows in [keys_for(false, Layout::Latin), keys_for(true, Layout::Latin), keys_for(false, Layout::Accented), address_keys()] {
            assert_eq!(rows.len(), 5);
            let keys = place_keys(&rows);
            let mut i = 0;
            for row in &rows {
                let (first, last) = (keys[i].1, keys[i + row.len() - 1].1);
                assert!((first.x - KEYS_X).abs() < 0.1 && (last.x + last.w - KEYS_X - KEYS_W).abs() < 0.1);
                i += row.len();
            }
        }
    }

    #[test]
    fn arrows_go_to_the_key_in_that_direction() {
        let keys = place_keys(&keys_for(false, Layout::Latin));
        let at = |k: K| keys.iter().position(|x| x.0 == k).unwrap();
        let go = |k: K, d: Dir| key_toward(&keys, at(k), d).map(|i| keys[i].0);
        assert!(go(K::Ch('q'), Dir::Down) == Some(K::Ch('a')) && go(K::Ch('a'), Dir::Up) == Some(K::Ch('q')));
        assert!(go(K::Ch('q'), Dir::Left).is_none() && go(K::Ch('p'), Dir::Right).is_none(), "a row does not run into the next");
        assert!(go(K::Accents, Dir::Down) == Some(K::Clear) && go(K::Back, Dir::Down) == Some(K::Go));
        assert!(go(K::Ch('v'), Dir::Down) == Some(K::Space) && go(K::Space, Dir::Down).is_none());
        assert!(go(K::Clear, Dir::Right) == Some(K::Space) && go(K::Space, Dir::Right) == Some(K::Go));
        // Every key can be reached from the first.
        let (mut seen, mut todo) = (vec![false; keys.len()], vec![0]);
        while let Some(i) = todo.pop() {
            if !std::mem::replace(&mut seen[i], true) {
                todo.extend([Dir::Left, Dir::Right, Dir::Up, Dir::Down].iter().filter_map(|d| key_toward(&keys, i, *d)));
            }
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn every_suggestion_has_a_place_above_the_tv_keyboard() {
        let s = SearchScreen::new(plx_machine::machine::EntryId(1));
        for n in 0..=2 * TV_ROWS {
            let mut next = 0;
            for (l, from, len) in s.lists_beside(n, true) {
                assert_eq!(from, next, "of {n}");
                next += len;
                for i in from..from + len {
                    assert_eq!(l.elem(i - from), SUG_BASE + i as u32, "of {n}");
                    let r = l.row_rect(i - from, 0);
                    assert!(r.y + r.h <= 660.0, "well above the keyboard, which starts at 720");
                }
            }
            assert_eq!(next, n);
        }
    }

    #[test]
    fn more_alphabets() {
        assert_eq!(native_alphabet("ru").unwrap().chars().count(), 33);
        assert_eq!(next_layout(Layout::Latin, true), Layout::Native);
        assert_eq!(next_layout(Layout::Latin, false), Layout::Accented);
        assert_eq!(next_layout(Layout::Native, true), Layout::Accented);
        assert_eq!(next_layout(Layout::Accented, true), Layout::Latin);
        assert_eq!(capital('ж'), "Ж");
    }
}
