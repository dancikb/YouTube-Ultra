//! Settings in two panes: the categories down the left, the focused category's options on the
//! right. Up / Down on a category shows its options at once; Right or OK goes into them, and
//! Left or BACK comes back out. Each option row shows its value: an on / off switch, which OK (or
//! a click) flips, or the value, where OK opens the list of values to pick from.
//! A row that opens a page (blocked channels, segment markers) opens it in the right pane, the
//! category staying selected on the left. Changes are saved immediately.
//!
//! "Search settings" heads the left pane: OK opens the on-screen keyboard, and the options found
//! ([`super::settings_search`]) are listed on the right like a category's, each with its category
//! dimmed after it. OK on one goes to the option in its category, focused (a sub-page's option
//! opens the sub-page). Left and BACK in the results come back to "Search settings".

use crate::host::{SettingsPage, YtArg, YtFx, YtHost};
use crate::settings::{secs_label, Codec, ControlsTime, KeyPair, OkAction, PlaybackMode, RememberSpeed, SbAction, Settings, SPEEDS};
use crate::glass;
use yt_core::ext::sponsorblock::Category;
use crate::store::Section;
use super::player::hud;
use crate::ui::{self, VList};
use plx_machine::machine::{
    Canon, Cx, Edge, Effects, EntryId, FocusKey, Fx, GroupId, Handled, InputEvent, InputKind, Key, LogicalState, Machine, NavOp, ScreenEvent,
};
use plx_ui::frame::Budget;
use plx_ui::screen::{Activate, At, Hover, Stop, Dir, DrawFrame, Focusable, GroupSpec, Placed, RenderStrategy, Screen, Step};
use plx_machine::machine::Measure;
use plx_ui::{Painter, Rect};
use std::borrow::Cow;

const G_LEFT: GroupId = GroupId(1);
const G_RIGHT: GroupId = GroupId(2);
const LEFT_BASE: u32 = 0x3000_0000;
const RIGHT_BASE: u32 = 0x3100_0000;

/// The categories down the left pane, with their icons and what is in them.
const CATS: [(SettingsPage, ui::icon::Kind, &str); 11] = [
    (SettingsPage::Player, ui::icon::Kind::CirclePlay, "Buttons, seeking, screen dimming"),
    (SettingsPage::Playback, ui::icon::Kind::Hd, "Quality, speed, sound, resuming"),
    (SettingsPage::Subtitles, ui::icon::Kind::Captions, "Language, size, colour"),
    (SettingsPage::SponsorBlock, ui::icon::Kind::Shield, "Skipping, colours, titles"),
    (SettingsPage::Downloads, ui::icon::Kind::Download, "Quality, space on the TV"),
    (SettingsPage::Feed, ui::icon::Kind::Home, "Cards, previews, card menu"),
    (SettingsPage::Tabs, ui::icon::Kind::Grid, "Which tabs, and their order"),
    (SettingsPage::Interface, ui::icon::Kind::Palette, "Glass, colours, language, clock"),
    (SettingsPage::Content, ui::icon::Kind::Filter, "Shorts, watched videos, child mode"),
    (SettingsPage::Remote, ui::icon::Kind::Cast, "Buttons, casting, network"),
    (SettingsPage::About, ui::icon::Kind::User, "Sign-in, backup, updates"),
];

/// The category a page is shown under (a sub-page under the category that opens it).
fn category_of(page: SettingsPage) -> usize {
    let p = match page {
        SettingsPage::AutoDownload => SettingsPage::Downloads,
        SettingsPage::Blocked | SettingsPage::Words | SettingsPage::Approved => SettingsPage::Content,
        SettingsPage::Markers | SettingsPage::Excluded => SettingsPage::SponsorBlock,
        SettingsPage::CardMenu => SettingsPage::Feed,
        SettingsPage::Buttons => SettingsPage::Player,
        p => p,
    };
    CATS.iter().position(|c| c.0 == p).unwrap_or(0)
}

/// The search results' slot beside the categories' (in `cat`, `right_last` and `tops`). Its row,
/// "Search settings", heads the left pane, above the categories.
const SEARCH: usize = CATS.len();
/// The slots the right pane can show: the categories and the search results.
const SLOTS: usize = CATS.len() + 1;
/// The left pane's rows: "Search settings", then the categories.
const LEFT_N: usize = CATS.len() + 1;

/// The slot a left-pane row shows.
fn slot_of_row(row: usize) -> usize {
    if row == 0 { SEARCH } else { row - 1 }
}

/// The left-pane row of a slot.
fn row_of_slot(slot: usize) -> usize {
    if slot == SEARCH { 0 } else { slot + 1 }
}

/// The pages a settings search looks through, in the order their results are listed (a sub-page
/// right after the category that opens it). The blocked channels are content, not options.
const SEARCHED: [SettingsPage; 17] = [
    SettingsPage::Player,
    SettingsPage::Buttons,
    SettingsPage::Playback,
    SettingsPage::Subtitles,
    SettingsPage::SponsorBlock,
    SettingsPage::Markers,
    SettingsPage::Downloads,
    SettingsPage::Feed,
    SettingsPage::CardMenu,
    SettingsPage::Tabs,
    SettingsPage::Interface,
    SettingsPage::Content,
    SettingsPage::Words,
    SettingsPage::Approved,
    SettingsPage::AutoDownload,
    SettingsPage::Remote,
    SettingsPage::About,
];

/// A search result: the option's page, its row there and its label.
type Hit = (SettingsPage, usize, &'static str);

/// The options whose label, as shown or in English, holds every word of `query`.
fn find(query: &str, s: &Settings) -> Vec<Hit> {
    let words = super::settings_search::words(query);
    let mut out = Vec::new();
    for page in SEARCHED {
        for (i, it) in items(page, s).iter().enumerate() {
            let Some(l) = label_of(it, s) else { continue };
            if super::settings_search::matches(&words, &hit_name(l), l) {
                out.push((page, i, l));
            }
        }
    }
    out
}

/// The category a result is under, as its row names it (a sub-page after its category).
fn hit_place(page: SettingsPage) -> String {
    let top = CATS[category_of(page)].0;
    if top == page {
        crate::i18n::tr(title(page)).to_string()
    } else {
        format!("{} \u{203A} {}", crate::i18n::tr(title(top)), crate::i18n::tr(title(page)))
    }
}

// Layout (the 1920 x 1080 frame).
const LEFT_X: f32 = 72.0;
const LEFT_W: f32 = 500.0;
const LEFT_Y: f32 = 158.0;
const LEFT_ROW_H: f32 = 72.0;
const RIGHT_X: f32 = 652.0;
const RIGHT_W: f32 = 1172.0;
const LIST_Y: f32 = 158.0;
const RIGHT_ROW_H: f32 = 64.0;
const RIGHT_ROWS: f32 = 12.0;
const TEXT: i32 = 28;
const SWITCH_W: f32 = 70.0;
const SWITCH_H: f32 = 38.0;
/// A pane's glass stands this far around its rows.
const PANE_PAD: f32 = 14.0;
/// The line under the options: what the focused one does.
const HINT_Y: f32 = 964.0;

/// The bell in the corner is kept among the tabs, but is not one.
const BELL: &str = "notifications";

/// What the viewer puts in order, across places: the tabs (shown, hidden) and the player's
/// buttons (top right, above the seek bar, hidden). Right on a row picks it up, Up and Down move
/// it, over the edge of a place into the next; OK puts it into another place at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    Tabs,
    Buttons,
}

impl Order {
    /// The items of each place, by their names in the settings. The last place holds what is in
    /// no other, in the standard order.
    fn groups(self, s: &Settings) -> Vec<Vec<String>> {
        match self {
            Order::Tabs => {
                let all: Vec<&str> = Section::ALL.iter().map(|x| x.key()).filter(|k| *k != BELL).collect();
                let on: Vec<String> = s.sections.iter().filter(|k| all.contains(&k.as_str())).cloned().collect();
                let off = all.iter().filter(|k| !on.iter().any(|x| x == *k)).map(|k| k.to_string()).collect();
                vec![on, off]
            }
            Order::Buttons => {
                let known = |l: &[String]| -> Vec<String> { l.iter().filter(|k| hud::BUTTONS.iter().any(|b| b.0 == *k)).cloned().collect() };
                let (top, bar) = (known(&s.player_top), known(&s.player_bar));
                let off = hud::BUTTONS.iter().map(|b| b.0.to_string()).filter(|k| !top.contains(k) && !bar.contains(k)).collect();
                vec![top, bar, off]
            }
        }
    }

    fn set(self, s: &mut Settings, mut g: Vec<Vec<String>>) {
        match self {
            Order::Tabs => {
                // The bell, and the pinned pages moved among the tabs, are not in these lists.
                let on = std::mem::take(&mut g[0]);
                s.sections.retain(|k| on.contains(k) || k == BELL || crate::tabs::pinned_id(k).is_some());
                s.sections = crate::tabs::arranged(&s.sections, &on);
            }
            Order::Buttons => {
                s.player_top = std::mem::take(&mut g[0]);
                s.player_bar = std::mem::take(&mut g[1]);
            }
        }
    }

    /// Item `i` counted through the places: its place and name.
    fn at(self, s: &Settings, i: usize) -> Option<(usize, String)> {
        self.groups(s).into_iter().enumerate().flat_map(|(g, l)| l.into_iter().map(move |k| (g, k))).nth(i)
    }

    /// Where `key` is, counted through the places.
    fn position(self, s: &Settings, key: &str) -> Option<usize> {
        self.groups(s).into_iter().flatten().position(|k| k == key)
    }

    /// `key` one row up (-1) or down (1), into the next place at the end of its own.
    fn step(self, s: &mut Settings, key: &str, dir: i32) {
        let mut g = self.groups(s);
        let Some((p, i)) = g.iter().enumerate().find_map(|(p, l)| l.iter().position(|k| k == key).map(|i| (p, i))) else { return };
        let last = g.len() - 1;
        if dir < 0 {
            // (The last place has no order of its own: up is out of it.)
            if i > 0 && p < last {
                g[p].swap(i, i - 1);
            } else if p > 0 {
                let k = g[p].remove(i);
                g[p - 1].push(k);
            }
        } else if p < last {
            if i + 1 < g[p].len() {
                g[p].swap(i, i + 1);
            } else {
                let k = g[p].remove(i);
                g[p + 1].insert(0, k);
            }
        }
        self.set(s, g);
    }

    /// `key` to the end of the next place, round to the first.
    fn turn(self, s: &mut Settings, key: &str) {
        let mut g = self.groups(s);
        let Some(p) = g.iter().position(|l| l.iter().any(|k| k == key)) else { return };
        g[p].retain(|k| k != key);
        let to = (p + 1) % g.len();
        g[to].push(key.to_string());
        self.set(s, g);
    }

    fn label(self, key: &str) -> Option<&'static str> {
        match self {
            Order::Tabs => Section::from_key(key).map(Section::title),
            Order::Buttons => hud::BUTTONS.iter().find(|b| b.0 == key).map(|b| super::player::osd_name(b.1)),
        }
    }

    /// The player button's place, in words.
    fn place_name(place: usize) -> &'static str {
        ["Top right", "Above the seek bar", "Hidden"][place.min(2)]
    }
}

type Get = fn(&Settings) -> String;
type Change = fn(&mut Settings, i32);

enum Item {
    Page(&'static str, SettingsPage),
    Opt(&'static str, Get, Change),
    Action(&'static str, fn(&mut Effects<'_, YtHost>)),
    Info(&'static str, fn(&Cx<'_, YtHost>) -> String),
    /// A typed value: shown like an option's; OK opens the keyboard on it, the purpose (made
    /// from the settings, with the value as it is) saving what is typed.
    Text(&'static str, Get, fn(&Settings) -> crate::host::NamePurpose),
    /// A blocked channel (by index in the settings): OK unblocks it.
    Blocked(usize),
    /// A blocked word (by index in the settings): OK takes it off the list.
    Word(usize),
    /// An approved channel (by index in the settings): OK takes it off the list.
    Approved(usize),
    /// A channel whose new videos are downloaded: OK takes it off the list.
    AutoChannel(usize),
    /// A settings search result ([`Hit`]): OK goes to the option.
    Hit(SettingsPage, usize, &'static str),
    /// A card-menu item (by its place in `Settings::card_menu`): OK shows or hides it, Right
    /// picks it up to move with Up / Down.
    CardItem(usize),
    /// An item of an [`Order`], counted through its places.
    Placed(Order, usize),
    /// Puts something back as it was at first.
    Reset(&'static str, fn(&mut Settings)),
    /// A channel without SponsorBlock (by index in the settings): OK skips there again.
    Excluded(usize),
}

/// The label a row is found by (in a settings search, and again when going to it).
fn label_of(it: &Item, s: &Settings) -> Option<&'static str> {
    match it {
        Item::Opt(l, ..) | Item::Page(l, _) | Item::Action(l, _) | Item::Info(l, _) | Item::Text(l, ..) | Item::Reset(l, _) => Some(*l),
        Item::CardItem(i) => s.card_menu.get(*i).and_then(|k| card_label(k)),
        Item::Placed(o, i) => o.at(s, *i).and_then(|(_, k)| o.label(&k)),
        Item::Blocked(_) | Item::Word(_) | Item::Approved(_) | Item::AutoChannel(_) | Item::Excluded(_) | Item::Hit(..) => None,
    }
}

/// The next action for a colour button. "mini player" is offered only where there is one (`mini`:
/// the setting is on and the TV can place the picture).
fn cycle_key(k: &mut String, d: i32, mini: bool) {
    const A: &[&str] = &["none", "search", "settings", "accounts", "subtitles", "speed", "comments", "video info", "chapters", "screen off", "mini player"];
    let n = (A.len() - usize::from(!mini)) as i32;
    let i = A[..n as usize].iter().position(|x| *x == k).unwrap_or(0) as i32;
    *k = A[((i + d).rem_euclid(n)) as usize].into();
}

fn mini_offered(s: &Settings) -> bool {
    s.mini_player && crate::mini::available()
}

/// A card-menu item's settings label ("Card menu: Play"): what a settings search finds.
fn card_label(key: &str) -> Option<&'static str> {
    super::menu::CARD_ITEMS.iter().find(|(k, _)| *k == key).map(|(_, l)| *l)
}

/// A card-menu item's name on the "Card menu" page: its label without "Card menu: ", translated.
fn card_name(key: &str) -> String {
    card_label(key).map_or_else(|| key.to_string(), label_name)
}

/// A found row's name in the settings search. A card-menu item may be in the table only without
/// its "Card menu: ".
fn hit_name(label: &'static str) -> String {
    let t = crate::i18n::tr(label);
    if t == label && label.starts_with("Card menu: ") { label_name(label) } else { t.to_string() }
}

fn label_name(label: &'static str) -> String {
    let bare = label.trim_start_matches("Card menu: ");
    let t = crate::i18n::tr(bare);
    if t != bare || crate::i18n::tr(label) == label {
        return t.to_string();
    }
    // Translated only with the prefix: the translation's own prefix comes off.
    without_prefix(crate::i18n::tr(label))
}

/// "Kártyamenü: Lejátszás" -> "Lejátszás" ("Menu de la carte : Lire" -> "Lire").
fn without_prefix(label: &str) -> String {
    label.split_once(':').map_or(label, |(_, rest)| rest).trim().to_string()
}

/// Shows or hides the card-menu item `key`.
fn card_toggle(s: &mut Settings, key: &str) {
    if let Some(i) = s.card_menu_hidden.iter().position(|h| h == key) {
        s.card_menu_hidden.remove(i);
    } else {
        s.card_menu_hidden.push(key.to_string());
    }
}

/// Swaps the card-menu items `a` and `b` (by name: the order may have changed since).
fn card_swap(s: &mut Settings, a: &str, b: &str) {
    let (Some(i), Some(j)) = (s.card_menu.iter().position(|k| k == a), s.card_menu.iter().position(|k| k == b)) else { return };
    s.card_menu.swap(i, j);
}

fn language_name(code: &str) -> String {
    crate::i18n::language_name(code)
}

/// Language codes offered in language lists (each language once: aliases such as iw / zh-CN are
/// not offered), in alphabetical order of their names (#76).
fn language_codes() -> Vec<&'static str> {
    let mut l: Vec<&'static str> =
        crate::i18n::LANGUAGES.iter().map(|(c, _)| *c).filter(|c| !matches!(*c, "iw" | "tl" | "nb" | "zh-CN" | "zh-TW" | "zh")).collect();
    l.sort_by_cached_key(|c| crate::i18n::sort_key(&language_name(c)));
    l
}

/// Content country codes: "Automatic" first, then the countries in alphabetical order of their
/// names (#76).
fn country_codes() -> Vec<&'static str> {
    let mut l: Vec<&'static str> = crate::settings::COUNTRIES.iter().map(|(c, _)| *c).filter(|c| !c.is_empty()).collect();
    l.sort_by_cached_key(|c| crate::i18n::sort_key(&crate::settings::country_name(c)));
    l.insert(0, "");
    l
}

/// Steps through `list` (strings) from `cur` by `d`, wrapping.
fn cycle_str(list: &[&str], cur: &mut String, d: i32) {
    let i = list.iter().position(|x| *x == cur.as_str()).unwrap_or(0) as i32;
    *cur = list[((i + d).rem_euclid(list.len() as i32)) as usize].to_string();
}

/// [`cycle_str`] through the languages, from one saved under another code of it ("iw").
fn cycle_lang(list: &[&str], cur: &mut String, d: i32) {
    if !list.contains(&cur.as_str()) {
        *cur = crate::i18n::known_language(cur);
    }
    cycle_str(list, cur, d);
}

fn on_off(b: bool) -> String {
    if b { "On".into() } else { "Off".into() }
}

fn cycle<T: Copy + PartialEq>(list: &[T], cur: T, dir: i32) -> T {
    let i = list.iter().position(|x| *x == cur).unwrap_or(0) as i32;
    let n = list.len() as i32;
    list[((i + dir).rem_euclid(n)) as usize]
}

fn sb(a: SbAction) -> String {
    match a {
        SbAction::Off => "Off",
        SbAction::Skip => "Skip",
        SbAction::SkipWithToast => "Skip + notify",
        SbAction::Ask => "Ask",
    }
    .into()
}
const SB: &[SbAction] = &[SbAction::Off, SbAction::Skip, SbAction::SkipWithToast, SbAction::Ask];

/// A page's rows on this TV.
fn items(page: SettingsPage, s: &Settings) -> Vec<Item> {
    let mut v = all_items(page, s);
    // Not where the picture cannot be placed in a window (webOS 4): BACK stops the video there.
    if !crate::mini::available() {
        v.retain(|it| !matches!(it, Item::Opt("Mini player", ..)));
    }
    // What the look decides itself; both are as they were with "glass" again.
    if !crate::looks::own_background(&s.look) {
        v.retain(|it| !matches!(it, Item::Opt(BACKGROUND, ..)));
    }
    if !crate::looks::has_glass(&s.look) {
        v.retain(|it| !matches!(it, Item::Opt("Liquid Glass", ..)));
    }
    v
}

fn all_items(page: SettingsPage, s: &Settings) -> Vec<Item> {
    use Item::*;
    match page {
        SettingsPage::Blocked if s.blocked_channels.is_empty() && s.ai_reported.is_empty() => vec![Info("No blocked channels", |_| String::new())],
        SettingsPage::Blocked => (0..s.blocked_channels.len() + s.ai_reported.len()).map(Blocked).collect(),
        SettingsPage::Words => {
            let mut v = vec![Text("Add a word or phrase", |_| String::new(), |_| crate::host::NamePurpose::BlockWord)];
            v.extend((0..s.blocked_words.len()).map(Word));
            v
        }
        SettingsPage::AutoDownload if s.auto_channels.is_empty() => vec![Info("No channels yet", |_| String::new())],
        SettingsPage::AutoDownload => (0..s.auto_channels.len()).map(AutoChannel).collect(),
        SettingsPage::Approved if s.approved_channels.is_empty() => vec![Info("No approved channels yet", |_| String::new())],
        SettingsPage::Approved => (0..s.approved_channels.len()).map(Approved).collect(),
        SettingsPage::CardMenu => {
            let mut v: Vec<Item> = (0..s.card_menu.len()).map(CardItem).collect();
            v.push(Reset("Reset the card menu", |s| {
                let d = Settings::default();
                s.card_menu = d.card_menu;
                s.card_menu_hidden = d.card_menu_hidden;
            }));
            v
        }
        SettingsPage::Tabs => {
            let n = Order::Tabs.groups(s).iter().map(Vec::len).sum();
            let mut v: Vec<Item> = (0..n).map(|i| Placed(Order::Tabs, i)).collect();
            v.extend([
                Opt("Start in", |s| s.boot_label(), |s, d| s.step_boot(d)),
                Opt("Notifications bell", |s| on_off(s.sections.iter().any(|k| k == BELL)), |s, _| {
                    if let Some(i) = s.sections.iter().position(|k| k == BELL) {
                        s.sections.remove(i);
                    } else {
                        s.sections.push(BELL.into());
                    }
                }),
                Opt("Hide tab labels", |s| on_off(s.hide_tab_labels), |s, _| s.hide_tab_labels = !s.hide_tab_labels),
                Action("Edit screen", |fx| {
                    super::browse::edit::ask(None);
                    fx.push(Fx::Nav(NavOp::PopToArg(YtArg::Browse)));
                }),
                Reset("Reset the tabs", |s| s.sections = Settings::default().sections),
            ]);
            v
        }
        SettingsPage::Buttons => {
            let n = Order::Buttons.groups(s).iter().map(Vec::len).sum();
            let mut v: Vec<Item> = (0..n).map(|i| Placed(Order::Buttons, i)).collect();
            v.push(Reset("Reset the player buttons", |s| {
                s.player_top = crate::settings::player_top_default();
                s.player_bar = crate::settings::player_bar_default();
            }));
            v
        }
        SettingsPage::Markers => {
            // A category's colour on the seek bar, or no mark.
            macro_rules! marker {
                ($label:expr, $cat:expr) => {
                    Opt($label, |s| s.sb_marker($cat).into(), |s, d| {
                        let all: Vec<&str> = ["Default"].into_iter().chain(crate::settings::SB_COLOURS.iter().map(|c| c.0)).chain(["Hidden"]).collect();
                        let mut v = s.sb_marker($cat).to_string();
                        cycle_str(&all, &mut v, d);
                        s.set_sb_marker($cat, &v);
                    })
                };
            }
            vec![
                Opt("Segment markers on the seek bar", |s| on_off(s.sb_markers), |s, _| s.sb_markers = !s.sb_markers),
                marker!("Sponsor", "sponsor"),
                marker!("Self-promotion", "selfpromo"),
                marker!("Interaction reminder", "interaction"),
                marker!("Intro", "intro"),
                marker!("Outro / endcards", "outro"),
                marker!("Preview / recap", "preview"),
                marker!("Non-music section", "music_offtopic"),
                marker!("Filler", "filler"),
                marker!("Highlight", "poi_highlight"),
            ]
        }
        SettingsPage::Root => Vec::new(),
        SettingsPage::Excluded if s.sb_excluded_channels.is_empty() => vec![Info("SponsorBlock is on for every channel", |_| String::new())],
        SettingsPage::Excluded => (0..s.sb_excluded_channels.len()).map(Excluded).collect(),
        SettingsPage::Downloads => vec![
            Opt("Download quality", |s| if s.download_quality == 0 { "Ask each time".into() } else { format!("{}p", s.download_quality) }, |s, d| {
                let all: Vec<u32> = std::iter::once(0).chain(crate::downloads::QUALITIES.into_iter().filter(|q| *q <= crate::downloads::max_height())).collect();
                s.download_quality = cycle(&all, s.download_quality, d)
            }),
            Opt("Save downloads on", |s| if s.download_usb { "USB drive".into() } else { "This TV".into() }, |s, _| s.download_usb = !s.download_usb),
            Opt("Download while watching", |s| on_off(s.download_while_watching), |s, _| s.download_while_watching = !s.download_while_watching),
            Page("Download new videos of", SettingsPage::AutoDownload),
            Opt("Quality of new videos", |s| format!("{}p", s.auto_quality), |s, d| {
                let all: Vec<u32> = crate::downloads::QUALITIES.into_iter().filter(|q| *q <= crate::downloads::max_height()).collect();
                s.auto_quality = cycle(&all, s.auto_quality, d)
            }),
            Opt("Kept of each channel", |s| s.auto_keep.to_string(), |s, d| s.auto_keep = cycle(crate::auto_download::KEEP, s.auto_keep, d)),
            Info("Used by downloads", |cx| yt_core::downloads::size_text(cx.views.store.downloads.bytes())),
            Info("Free for downloads", |cx| {
                let usb = cx.views.store.settings.download_usb;
                crate::downloads::free(usb).map_or_else(|| crate::i18n::tr(if usb { "No USB drive" } else { "Unknown" }).to_string(), yt_core::downloads::size_text)
            }),
            Action("Delete all downloads", |fx| fx.push(Fx::Nav(NavOp::Present(YtArg::DownloadsClear)))),
        ],
        SettingsPage::Player => vec![
            Page("Player buttons", SettingsPage::Buttons),
            Opt("OK button during playback", |s| s.ok_action.label().into(), |s, d| s.ok_action = cycle(OkAction::ALL, s.ok_action, d)),
            Opt("Hide controls after", |s| if s.hud_timeout_secs == 0 { "Never".into() } else { secs_label(s.hud_timeout_secs) }, |s, d| {
                s.hud_timeout_secs = cycle(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], s.hud_timeout_secs, d)
            }),
            Opt("Seek step", |s| secs_label(s.seek_step_secs), |s, d| s.seek_step_secs = cycle(&[1, 2, 3, 5, 7, 10, 15, 20, 30, 60], s.seek_step_secs, d)),
            Opt("Confirm seeking with OK", |s| on_off(s.seek_confirm), |s, _| s.seek_confirm = !s.seek_confirm),
            Opt("Seek with number keys", |s| on_off(s.seek_number_keys), |s, _| s.seek_number_keys = !s.seek_number_keys),
            Opt("Time in the controls", |s| s.controls_time.label().into(), |s, d| s.controls_time = cycle(ControlsTime::ALL, s.controls_time, d)),
            Opt("Clock in player", |s| on_off(s.show_clock), |s, _| s.show_clock = !s.show_clock),
            Opt("Most replayed graph above the seek bar", |s| on_off(s.most_replayed), |s, _| s.most_replayed = !s.most_replayed),
            Opt("Show the chapter's name", |s| on_off(s.chapter_notification), |s, _| s.chapter_notification = !s.chapter_notification),
            Opt("Show the controls when the next video starts", |s| on_off(s.hud_on_next_video), |s, _| s.hud_on_next_video = !s.hud_on_next_video),
            Opt("Leave the player with a double BACK", |s| on_off(s.double_back_exit), |s, _| s.double_back_exit = !s.double_back_exit),
            Opt("Mini player", |s| on_off(s.mini_player), |s, _| s.mini_player = !s.mini_player),
            Opt("Live chat in live streams", |s| on_off(s.live_chat), |s, _| s.live_chat = !s.live_chat),
            Opt("Ambient mode", |s| on_off(s.ambient_mode), |s, _| s.ambient_mode = !s.ambient_mode),
            Opt("Screen dimming amount", |s| format!("{} %", s.screen_off_dimming), |s, d| {
                s.screen_off_dimming = cycle(crate::settings::DIM_PERCENTS, s.screen_off_dimming, d)
            }),
            Opt("Screen dimming timeout", |s| crate::settings::dim_timeout_label(s.screen_off_timeout_secs), |s, d| {
                s.screen_off_timeout_secs = cycle(crate::settings::DIM_TIMEOUTS, s.screen_off_timeout_secs, d)
            }),
            Opt("Video details", |s| on_off(s.video_details), |s, _| s.video_details = !s.video_details),
        ],
        SettingsPage::Playback => vec![
            Opt("Maximum quality", |s| format!("{}p", s.max_height), |s, d| s.max_height = cycle(&[480, 720, 1080, 1440, 2160], s.max_height, d)),
            Opt("Start quality (minimum)", |s| format!("{}p", s.min_height), |s, d| s.min_height = cycle(&[144, 360, 480, 720, 1080], s.min_height, d)),
            Opt(
                "Preferred codec",
                |s| match s.codec {
                    Codec::Avc => "H.264 (AVC)".into(),
                    Codec::Vp9 => "VP9".into(),
                    Codec::Av1 => "AV1".into(),
                },
                |s, d| s.codec = cycle(&[Codec::Avc, Codec::Vp9, Codec::Av1], s.codec, d),
            ),
            Opt("HDR", |s| on_off(s.hdr), |s, _| s.hdr = !s.hdr),
            Opt("Fast video start", |s| on_off(s.fast_start), |s, _| s.fast_start = !s.fast_start),
            Opt("Playback engine", |s| if s.engine == "auto" { "4K / VP9 / AV1 (engine B)".into() } else { "System player".into() }, |s, _| {
                s.engine = if s.engine == "auto" { "system".into() } else { "auto".into() }
            }),
            Opt("When a video ends", |s| s.playback_mode.label().into(), |s, d| s.playback_mode = cycle(PlaybackMode::ALL, s.playback_mode, d)),
            Opt("Default speed", |s| format!("{}x", s.speed), |s, d| {
                let i = crate::settings::speed_index(s.speed) as i32;
                s.speed = SPEEDS[((i + d).rem_euclid(SPEEDS.len() as i32)) as usize];
            }),
            Opt("Remember speed", |s| s.remember_speed.label().into(), |s, d| s.remember_speed = cycle(RememberSpeed::ALL, s.remember_speed, d)),
            Opt("Resume where you left off", |s| on_off(s.resume_playback), |s, _| s.resume_playback = !s.resume_playback),
            Opt("Resume short videos (under 5 minutes)", |s| on_off(s.resume_short_videos), |s, _| s.resume_short_videos = !s.resume_short_videos),
            Opt("Remember live stream position", |s| on_off(s.resume_live), |s, _| s.resume_live = !s.resume_live),
            Opt("Keep up with live", |s| on_off(s.keep_live), |s, _| s.keep_live = !s.keep_live),
            Opt("Loop Shorts", |s| on_off(s.loop_shorts), |s, _| s.loop_shorts = !s.loop_shorts),
            Opt("Keep Play next after closing", |s| on_off(s.keep_play_next), |s, _| s.keep_play_next = !s.keep_play_next),
            Opt("Preferred audio language", |s| if s.audio_language.is_empty() { "Original".into() } else { language_name(&s.audio_language) }, |s, d| {
                let mut l = vec![""];
                l.extend(language_codes());
                cycle_lang(&l, &mut s.audio_language, d);
            }),
            Opt("Audio only", |s| on_off(s.audio_only), |s, _| s.audio_only = !s.audio_only),
            Opt("Same volume for every video", |s| on_off(s.same_volume), |s, _| s.same_volume = !s.same_volume),
            Opt("Audio delay", |s| format!("{:+} ms", s.audio_delay_ms).replace("+0 ms", "0 ms"), |s, d| {
                let steps: Vec<i32> = (-10..=10).map(|i| i * 50).collect();
                s.audio_delay_ms = cycle(&steps, s.audio_delay_ms, d)
            }),
        ],
        SettingsPage::Subtitles => vec![
            Opt("Subtitles", |s| on_off(s.subtitles), |s, _| s.subtitles = !s.subtitles),
            Opt(
                "Language",
                |s| language_name(&s.subtitle_language),
                |s, d| cycle_lang(&language_codes(), &mut s.subtitle_language, d),
            ),
            Opt("Second language", |s| if s.subtitle_second.is_empty() { "Off".into() } else { language_name(&s.subtitle_second) }, |s, d| {
                let mut l = vec![""];
                l.extend(language_codes());
                cycle_lang(&l, &mut s.subtitle_second, d);
            }),
            Opt("Hold OK on the player's Subtitles button for the languages", |s| on_off(s.subtitle_hold), |s, _| s.subtitle_hold = !s.subtitle_hold),
            Opt("Subtitles per channel", |s| on_off(s.subtitles_per_channel), |s, _| s.subtitles_per_channel = !s.subtitles_per_channel),
            Opt("Auto-translate when missing", |s| on_off(s.subtitle_auto_translate), |s, _| s.subtitle_auto_translate = !s.subtitle_auto_translate),
            Opt("Size", |s| s.subtitle_size.to_string(), |s, d| s.subtitle_size = cycle(&[32, 38, 44, 52, 60, 72], s.subtitle_size, d)),
            Opt(SUBTITLE_COLOUR, |s| s.subtitle_color.clone(), |s, d| {
                const C: &[&str] = &["white", "light gray", "gray", "dark gray", "yellow", "light yellow", "cyan", "green", "orange", "pink"];
                let i = C.iter().position(|c| *c == s.subtitle_color).unwrap_or(0) as i32;
                s.subtitle_color = C[((i + d).rem_euclid(C.len() as i32)) as usize].into();
            }),
            Opt("Font", |s| s.subtitle_font.clone(), |s, d| {
                const F: &[&str] = &["default", "sans", "serif", "mono", "roboto"];
                let i = F.iter().position(|x| *x == s.subtitle_font).unwrap_or(0) as i32;
                s.subtitle_font = F[((i + d).rem_euclid(F.len() as i32)) as usize].into();
            }),
            Opt("Bold", |s| on_off(s.subtitle_bold), |s, _| s.subtitle_bold = !s.subtitle_bold),
            Opt("Style", |s| s.subtitle_style.clone(), |s, d| {
                const T: &[&str] = &["outline", "shadow", "box"];
                let i = T.iter().position(|x| *x == s.subtitle_style).unwrap_or(0) as i32;
                s.subtitle_style = T[((i + d).rem_euclid(T.len() as i32)) as usize].into();
            }),
            Opt("Position from bottom", |s| format!("{} {}", s.subtitle_bottom_offset, crate::i18n::tr("pixels")), |s, d| s.subtitle_bottom_offset = cycle(&[40, 90, 140, 200], s.subtitle_bottom_offset, d)),
        ],
        SettingsPage::SponsorBlock => vec![
            Opt("SponsorBlock", |s| on_off(s.sponsorblock), |s, _| s.sponsorblock = !s.sponsorblock),
            Opt("Sponsor", |s| sb(s.sb_sponsor), |s, d| s.sb_sponsor = cycle(SB, s.sb_sponsor, d)),
            Opt("Self-promotion", |s| sb(s.sb_selfpromo), |s, d| s.sb_selfpromo = cycle(SB, s.sb_selfpromo, d)),
            Opt("Interaction reminder", |s| sb(s.sb_interaction), |s, d| s.sb_interaction = cycle(SB, s.sb_interaction, d)),
            Opt("Intro", |s| sb(s.sb_intro), |s, d| s.sb_intro = cycle(SB, s.sb_intro, d)),
            Opt("Outro / endcards", |s| sb(s.sb_outro), |s, d| s.sb_outro = cycle(SB, s.sb_outro, d)),
            Opt("Preview / recap", |s| sb(s.sb_preview), |s, d| s.sb_preview = cycle(SB, s.sb_preview, d)),
            Opt("Non-music section", |s| sb(s.sb_music_offtopic), |s, d| s.sb_music_offtopic = cycle(SB, s.sb_music_offtopic, d)),
            Opt("Filler", |s| sb(s.sb_filler), |s, d| s.sb_filler = cycle(SB, s.sb_filler, d)),
            Opt("Highlight", |s| sb(s.sb_highlight), |s, d| s.sb_highlight = cycle(SB, s.sb_highlight, d)),
            Page("Colours on the seek bar", SettingsPage::Markers),
            Page("Channels without SponsorBlock", SettingsPage::Excluded),
            Opt("Skip message stays for", |s| secs_label(s.sb_notice_secs), |s, d| s.sb_notice_secs = cycle(&[2, 3, 4, 5, 6, 8, 10, 15], s.sb_notice_secs, d)),
            Opt("Go back with OK after a skip", |s| on_off(s.sb_unskip), |s, _| s.sb_unskip = !s.sb_unskip),
            Opt("Skip each segment only once", |s| on_off(s.sb_skip_once), |s, _| s.sb_skip_once = !s.sb_skip_once),
            Opt("Ignore short segments", |s| crate::settings::ms_label(s.sb_min_segment_ms), |s, d| {
                let l: Vec<u32> = (0..=40).map(|i| i * 500).collect();
                s.sb_min_segment_ms = cycle(&l, s.sb_min_segment_ms, d);
            }),
            Opt("Use the alternative server", |s| on_off(s.sb_alt_server), |s, _| s.sb_alt_server = !s.sb_alt_server),
            Opt("Paid promotion notice", |s| on_off(s.sb_paid_notice), |s, _| s.sb_paid_notice = !s.sb_paid_notice),
            Opt("DeArrow titles", |s| on_off(s.dearrow_titles), |s, _| s.dearrow_titles = !s.dearrow_titles),
            Opt("DeArrow thumbnails", |s| on_off(s.dearrow_thumbnails), |s, _| s.dearrow_thumbnails = !s.dearrow_thumbnails),
            Opt("Fallback thumbnail when DeArrow has none", |s| crate::settings::thumbnail_frame_label(&s.dearrow_fallback).into(), |s, d| {
                cycle_str(crate::settings::THUMBNAIL_FRAMES, &mut s.dearrow_fallback, d)
            }),
            Opt("Return YouTube Dislike", |s| on_off(s.return_dislikes), |s, _| s.return_dislikes = !s.return_dislikes),
        ],
        SettingsPage::Content => vec![
            Opt("Hide AI channels (AiSList)", |s| on_off(s.hide_ai_channels), |s, _| s.hide_ai_channels = !s.hide_ai_channels),
            Info("AI videos hidden so far", |_| ui::full_count(crate::ai_channels::hidden_count())),
            Opt("Hide Shorts everywhere", |s| on_off(s.hide_shorts_everywhere), |s, _| s.hide_shorts_everywhere = !s.hide_shorts_everywhere),
            Opt("Hide Shorts on Home", |s| on_off(s.hide_shorts_home), |s, _| s.hide_shorts_home = !s.hide_shorts_home),
            Opt("Hide Shorts in Subscriptions", |s| on_off(s.hide_shorts_subscriptions), |s, _| s.hide_shorts_subscriptions = !s.hide_shorts_subscriptions),
            Opt("Hide Shorts in Search", |s| on_off(s.hide_shorts_search), |s, _| s.hide_shorts_search = !s.hide_shorts_search),
            Opt("Hide Shorts in History", |s| on_off(s.hide_shorts_history), |s, _| s.hide_shorts_history = !s.hide_shorts_history),
            Opt("Hide Shorts on channel pages", |s| on_off(s.hide_shorts_channels), |s, _| s.hide_shorts_channels = !s.hide_shorts_channels),
            Opt("Hide watched videos on Home", |s| on_off(s.hide_watched_home), |s, _| s.hide_watched_home = !s.hide_watched_home),
            Opt("Hide watched videos in Subscriptions", |s| on_off(s.hide_watched_subscriptions), |s, _| {
                s.hide_watched_subscriptions = !s.hide_watched_subscriptions
            }),
            Opt("Hide watched videos in Notifications", |s| on_off(s.hide_watched_notifications), |s, _| {
                s.hide_watched_notifications = !s.hide_watched_notifications
            }),
            Opt("Hide watched videos in Watch later", |s| on_off(s.hide_watched_watch_later), |s, _| {
                s.hide_watched_watch_later = !s.hide_watched_watch_later
            }),
            Opt("When a Watch later video ends", |s| match s.watch_later_ended.as_str() {
                crate::watch_later::ASK => "Ask".into(),
                crate::watch_later::REMOVE => "Remove it".into(),
                _ => "Keep it".into(),
            }, |s, d| cycle_str(crate::watch_later::CHOICES, &mut s.watch_later_ended, d)),
            Opt("Hide upcoming streams on Home", |s| on_off(s.hide_upcoming_home), |s, _| s.hide_upcoming_home = !s.hide_upcoming_home),
            Opt("Hide upcoming streams in Subscriptions", |s| on_off(s.hide_upcoming_subscriptions), |s, _| {
                s.hide_upcoming_subscriptions = !s.hide_upcoming_subscriptions
            }),
            Opt("Hide upcoming streams on channel pages", |s| on_off(s.hide_upcoming_channels), |s, _| s.hide_upcoming_channels = !s.hide_upcoming_channels),
            Opt("Hide streams in Subscriptions", |s| on_off(s.hide_streams_subscriptions), |s, _| s.hide_streams_subscriptions = !s.hide_streams_subscriptions),
            Opt("Hide mixes", |s| on_off(s.hide_mixes), |s, _| s.hide_mixes = !s.hide_mixes),
            Opt("Hide members-only videos", |s| on_off(s.hide_members_only), |s, _| s.hide_members_only = !s.hide_members_only),
            Page("Blocked channels", SettingsPage::Blocked),
            Page("Blocked words", SettingsPage::Words),
            Opt("Watch history", |s| match s.watch_history.as_str() { "on" => "On".into(), "off" => "Off".into(), _ => "Automatic".into() }, |s, d| {
                cycle_str(&["auto", "on", "off"], &mut s.watch_history, d)
            }),
            // Switched off, the searches made so far are forgotten (in the host, where the change
            // is applied: an option's `change` must not do anything but change the settings, as
            // this screen also runs it on copies to list the option's values).
            Opt("Search history", |s| on_off(s.search_history), |s, _| s.search_history = !s.search_history),
            Action("Clear search history", |fx| fx.push(Fx::App(YtFx::Act(crate::host::UserAction::ClearSearchHistory)))),
            Action("Import channel groups from USB", |fx| fx.push(Fx::App(YtFx::Act(crate::host::UserAction::ImportGroups)))),
            Opt("Child mode (no search, no comments)", |s| on_off(s.child_mode), |s, _| s.child_mode = !s.child_mode),
            Opt("Approved channels only", |s| on_off(s.approved_only), |s, _| s.approved_only = !s.approved_only),
            Page("Approved channels", SettingsPage::Approved),
            Opt("Daily watch limit", |s| crate::watch_limit::label(s.watch_limit_mins), |s, d| s.watch_limit_mins = cycle(crate::watch_limit::CHOICES, s.watch_limit_mins, d)),
            Info("Watched today", |cx| crate::i18n::tr("{} min").replace("{}", &cx.views.store.watched_today.to_string())),
            Action("Set settings PIN", |fx| fx.push(Fx::Nav(NavOp::Push(YtArg::Pin(crate::host::PinPurpose::Set))))),
            Opt("Settings PIN", |s| (if s.settings_pin.is_empty() { "Off" } else { "On" }).into(), |s, _| s.settings_pin.clear()),
        ],
        SettingsPage::Feed => vec![
            Opt("Continue watching on Home", |s| on_off(s.continue_watching_home), |s, _| s.continue_watching_home = !s.continue_watching_home),
            Opt("Video length on Home and Subscriptions", |s| crate::length::label(&s.video_length).into(), |s, d| cycle_str(crate::length::ALL, &mut s.video_length, d)),
            Opt("Remember position in Subscriptions", |s| on_off(s.remember_subs_position), |s, _| s.remember_subs_position = !s.remember_subs_position),
            Opt("Card size", |s| match s.card_columns { 3 => "large".into(), 5 => "small".into(), _ => "medium".into() }, |s, d| {
                    s.card_columns = cycle(&[3u8, 4, 5], s.card_columns, d)
                }),
            Opt("Titles under thumbnails", |s| on_off(s.titles_under), |s, _| s.titles_under = !s.titles_under),
            Opt("Original video titles", |s| on_off(s.original_titles), |s, _| s.original_titles = !s.original_titles),
            Opt("Thumbnail picture", |s| crate::settings::thumbnail_frame_label(&s.thumbnail_frame).into(), |s, d| {
                    cycle_str(crate::settings::THUMBNAIL_FRAMES, &mut s.thumbnail_frame, d)
                }),
            Opt("Play a preview of the focused video", |s| on_off(s.video_previews), |s, _| s.video_previews = !s.video_previews),
            Page("Card menu", SettingsPage::CardMenu),
            Opt("Channels sorting", |s| (if s.channels_alphabetical { "Alphabetically" } else { "Last viewed" }).into(), |s, _| {
                    s.channels_alphabetical = !s.channels_alphabetical
                }),
            Opt("Recommendations on the TV's Home", |s| on_off(s.home_recommendations), |s, _| {
                s.home_recommendations = !s.home_recommendations
            }),
            Opt("The TV Home row shows", |s| s.home_row_label(), |s, d| s.step_home_row_source(d)),
        ],
        SettingsPage::Interface => {
            let mut v = vec![
            Opt(LOOK, |s| s.look.clone(), |s, d| cycle_str(crate::looks::LOOKS, &mut s.look, d)),
            Opt("Liquid Glass", |s| on_off(s.liquid_glass), |s, _| s.liquid_glass = !s.liquid_glass),
            Opt("Motion", |s| s.motion.clone(), |s, d| cycle_str(crate::motion::LEVELS, &mut s.motion, d)),
            Action("Edit screen", |fx| {
                    super::browse::edit::ask(None);
                    fx.push(Fx::Nav(NavOp::PopToArg(YtArg::Browse)));
                }),
            Opt("Festive logos", |s| on_off(s.festive_logos), |s, _| s.festive_logos = !s.festive_logos),
            Opt(ACCENT, |s| s.accent.clone(), |s, d| {
                const C: &[&str] = &["red", "blue", "green", "purple", "orange"];
                let i = C.iter().position(|c| *c == s.accent).unwrap_or(0) as i32;
                s.accent = C[((i + d).rem_euclid(C.len() as i32)) as usize].into();
            }),
            Opt(BACKGROUND, |s| s.background_name().into(), |s, d| {
                    let mut name = s.background_name().to_string();
                    cycle_str(&ui::BACKGROUNDS.map(|b| b.0), &mut name, d);
                    s.set_background_name(&name);
                }),
            Opt("Screen size", |s| format!("{}%", s.ui_scale), |s, d| s.ui_scale = cycle(&[100u8, 97, 95, 92, 90], s.ui_scale, d)),
            Opt("Interface language", |s| language_name(&s.ui_language), |s, d| {
                    let l = crate::i18n::picker_languages();
                    let i = l.iter().position(|x| *x == s.ui_language).unwrap_or(0) as i32;
                    s.ui_language = l[((i + d).rem_euclid(l.len() as i32)) as usize].into();
                }),
            Opt("Content country", |s| crate::settings::country_name(&s.content_country), |s, d| {
                    cycle_str(&country_codes(), &mut s.content_country, d);
                }),
            Opt("24-hour clock", |s| on_off(s.time_24h), |s, _| s.time_24h = !s.time_24h),
            Opt("Clock on video lists", |s| on_off(s.clock_on_pages), |s, _| s.clock_on_pages = !s.clock_on_pages),
            Opt("Blank screen when idle (OLED)", |s| match s.idle_blank_secs {
                    0 => "Off".into(),
                    n if n < 60 => format!("{n} {}", crate::i18n::tr("seconds")),
                    n => format!("{} {}", n / 60, crate::i18n::tr("minutes")),
                }, |s, d| s.idle_blank_secs = cycle(&[0u32, 30, 120, 300, 600, 1800], s.idle_blank_secs, d)),
            Opt("Frame meter", |s| on_off(s.frame_meter), |s, _| s.frame_meter = !s.frame_meter),
            Opt("TV temperature and CPU warnings", |s| on_off(s.tv_warnings), |s, _| s.tv_warnings = !s.tv_warnings),
            ];
            if s.tv_warnings {
                v.extend([
                    Opt("Warn above this temperature", |s| format!("{} °C", s.tv_warn_temp), |s, d| {
                        s.tv_warn_temp = cycle(&[60u32, 65, 70, 75, 80, 85, 90, 95, 100], s.tv_warn_temp, d)
                    }),
                    Opt("Warn above this CPU load", |s| format!("{}%", s.tv_warn_cpu), |s, d| {
                        s.tv_warn_cpu = cycle(&[50u32, 60, 70, 80, 90, 95, 100], s.tv_warn_cpu, d)
                    }),
                    Info("Current reading", |_| crate::tvhealth::reading_text()),
                ]);
            }
            // Only where the TV has a keyboard to choose (`textin::possible`).
            if crate::textin::possible() {
                v.push(Opt("Search keyboard", |s| (if s.tv_keyboard { "The TV's keyboard" } else { "This app's keyboard" }).into(), |s, _| {
                    s.tv_keyboard = !s.tv_keyboard
                }));
            }
            v
        }
        SettingsPage::Remote => vec![
            Opt("CH+ / CH- buttons", |s| s.channel_keys.label().into(), |s, d| s.channel_keys = cycle(KeyPair::ALL, s.channel_keys, d)),
            Opt("Fast-forward / rewind buttons", |s| s.ff_keys.label().into(), |s, d| s.ff_keys = cycle(KeyPair::ALL, s.ff_keys, d)),
            Opt("Red button", |s| s.color_keys[0].clone(), |s, d| {
                let mini = mini_offered(s);
                cycle_key(&mut s.color_keys[0], d, mini)
            }),
            Opt("Green button", |s| s.color_keys[1].clone(), |s, d| {
                let mini = mini_offered(s);
                cycle_key(&mut s.color_keys[1], d, mini)
            }),
            Opt("Yellow button", |s| s.color_keys[2].clone(), |s, d| {
                let mini = mini_offered(s);
                cycle_key(&mut s.color_keys[2], d, mini)
            }),
            Opt("Blue button", |s| s.color_keys[3].clone(), |s, d| {
                let mini = mini_offered(s);
                cycle_key(&mut s.color_keys[3], d, mini)
            }),
            Opt("Link with TV code (after restart)", |s| on_off(s.lounge_enabled), |s, _| s.lounge_enabled = !s.lounge_enabled),
            Opt("Show in the phone's cast menu (after restart)", |s| on_off(s.dial_enabled), |s, _| s.dial_enabled = !s.dial_enabled),
            Info("TV code", |cx| match &cx.views.store.lounge_code {
                Some(c) => c.clone(),
                None if cx.views.store.settings.lounge_enabled => crate::i18n::tr("getting a code\u{2026}").into(),
                None => crate::i18n::tr("off").into(),
            }),
            Info("On your phone", |_| crate::i18n::tr("YouTube \u{203A} Cast \u{203A} Link with TV code").into()),
            Opt("Show a message when a phone connects or disconnects", |s| on_off(s.lounge_connect_notice), |s, _| {
                s.lounge_connect_notice = !s.lounge_connect_notice
            }),
            Opt("Close the player when the phone disconnects", |s| on_off(s.lounge_close_on_disconnect), |s, _| {
                s.lounge_close_on_disconnect = !s.lounge_close_on_disconnect
            }),
            Opt("No watch history for videos started from the phone", |s| on_off(s.lounge_no_history), |s, _| s.lounge_no_history = !s.lounge_no_history),
            Opt("DNS over HTTPS (after restart)", |s| match s.doh.as_str() {
                "cloudflare" => "Cloudflare".into(),
                "google" => "Google".into(),
                // Quad9 is no longer offered: a saved choice means off.
                "quad9" => "off".into(),
                o => o.into(),
            }, |s, d| {
                const D: &[&str] = &["off", "cloudflare", "google"];
                let i = D.iter().position(|x| *x == s.doh).unwrap_or(0) as i32;
                s.doh = D[((i + d).rem_euclid(D.len() as i32)) as usize].into();
            }),
            Text("Proxy (after restart)", |s| if s.proxy_url.is_empty() { crate::i18n::tr("none").into() } else { s.proxy_url.clone() }, |s| {
                crate::host::NamePurpose::Proxy(s.proxy_url.clone())
            }),
        ],
        SettingsPage::About => {
            let mut v = vec![
            Action("Accounts (switch, add, remove)", |fx| fx.push(Fx::Nav(NavOp::Push(YtArg::Accounts)))),
            Action("Sign in with a code", |fx| fx.push(Fx::Nav(NavOp::Push(YtArg::SignIn)))),
            Opt("Ask to sign in at start", |s| on_off(s.ask_sign_in), |s, _| s.ask_sign_in = !s.ask_sign_in),
            Opt("Ask who's watching at start", |s| on_off(s.ask_who_at_start), |s, _| s.ask_who_at_start = !s.ask_who_at_start),
            Opt("Switch to the next account with one press (hold OK for the list)", |s| on_off(s.account_one_press), |s, _| s.account_one_press = !s.account_one_press),
            Opt("Hide the guest in the account switcher", |s| on_off(s.hide_guest), |s, _| s.hide_guest = !s.hide_guest),
            Action("Sign out", |fx| {
                fx.push(Fx::App(YtFx::SignOut));
                fx.push(Fx::App(YtFx::Toast("Signed out".into())));
            }),
            Action("Back up settings (USB or app storage)", |fx| fx.push(Fx::App(YtFx::Act(crate::host::UserAction::Backup)))),
            Action("Restore latest backup", |fx| fx.push(Fx::App(YtFx::Act(crate::host::UserAction::Restore)))),
            // Developer Mode on webOS 1-3 (or a package without its data folder): nothing the app
            // may write survives a restart, so say so instead of signing the viewer out silently.
            Info("Sign-in and settings", |_| {
                crate::i18n::tr(if crate::DATA_TEMPORARY.load(std::sync::atomic::Ordering::Relaxed) { "Lost at every restart (no writable folder)" } else { "Kept across restarts" }).into()
            }),
            Action("Problem report", |fx| fx.push(Fx::Nav(NavOp::Push(YtArg::ProblemReport)))),
            Info("Version", |_| app_version().into()),
            Info("Update", |_| update_text()),
            Opt("Update automatically", |s| on_off(s.auto_update), |s, _| s.auto_update = !s.auto_update),
            Action("Check for updates", |_| crate::update::check_now()),
            Action("What's new", |fx| {
                crate::whats_new::taken();
                fx.push(Fx::Nav(NavOp::Present(YtArg::WhatsNew)));
            }),
            Opt("Show what's new after an update", |s| on_off(s.show_whats_new), |s, _| s.show_whats_new = !s.show_whats_new),
            Info("Source", |_| "github.com/dancikb/YouTube-Ultra".into()),
            ];
            // The experimental app is updated by hand: a new package is installed over it.
            if crate::flavor::EXPERIMENTAL {
                v.retain(|i| !matches!(i, Info("Update", _) | Opt("Update automatically", ..) | Action("Check for updates", _)));
            }
            // Below "Check for updates", so the focus stays on it when this row appears.
            if crate::update::found() {
                let at = v.len() - 1;
                v.insert(at, Action("Install the update (closes the app)", |_| crate::update::install()));
            }
            v
        }
    }
}

fn title(page: SettingsPage) -> &'static str {
    match page {
        SettingsPage::Root => "Settings",
        SettingsPage::Playback => "Playback",
        SettingsPage::Subtitles => "Captions",
        SettingsPage::SponsorBlock => "SponsorBlock & DeArrow",
        SettingsPage::Content => "Content filters",
        SettingsPage::Interface => "Appearance",
        SettingsPage::Player => "Player",
        SettingsPage::Buttons => "Player buttons",
        SettingsPage::Feed => "Home & feed",
        SettingsPage::Tabs => "Tabs",
        SettingsPage::Downloads => "Downloads",
        SettingsPage::Excluded => "Channels without SponsorBlock",
        SettingsPage::Remote => "Remote & phone",
        SettingsPage::About => "Account & about",
        SettingsPage::Blocked => "Blocked channels",
        SettingsPage::Words => "Blocked words",
        SettingsPage::Approved => "Approved channels",
        SettingsPage::AutoDownload => "Download new videos of",
        SettingsPage::Markers => "Colours on the seek bar",
        SettingsPage::CardMenu => "Card menu",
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

pub struct SettingsScreen {
    /// `Root`: the two panes with the categories focusable; a sub-page (blocked channels, segment
    /// markers): its rows on the right, its category shown selected on the left.
    page: SettingsPage,
    /// "Search settings" and the categories (left pane).
    left: VList,
    /// The options of the category shown, or the search results (right pane).
    list: VList,
    /// The slot shown on the right (a category or [`SEARCH`]): the focused one while the focus is
    /// on the left.
    cat: std::cell::Cell<usize>,
    /// The option row last focused in each slot (Right returns to it).
    right_last: std::cell::Cell<[usize; SLOTS]>,
    /// The first option row shown, per slot ([`Self::top`]).
    tops: std::cell::Cell<[usize; SLOTS]>,
    /// Which option rows are on / off switches, by page and label (worked out once: it never
    /// changes; rows come and go within a page, so not by their place).
    switches: std::cell::RefCell<std::collections::HashMap<(u8, &'static str), bool>>,
    /// Which options are the TV's, the same for every account, by label (worked out once too).
    tv_wide: std::cell::RefCell<std::collections::HashMap<&'static str, bool>>,
    /// A focus the screen moved itself (into a category's options, BACK out of them).
    focus_req: std::cell::Cell<Option<u32>>,
    /// An option's drop-down list, while open.
    choice: Option<ui::ChoiceBox>,
    /// The row a closed drop-down belonged to (focus returns there).
    closed_row: std::cell::Cell<usize>,
    /// The words last looked for among the settings, and the options found.
    query: String,
    hits: Vec<Hit>,
    /// The row that opened a sub-page for a search result: the focus returns to it, not to the
    /// result, when the sub-page closes (the result list is no longer shown then).
    back_to: std::cell::Cell<Option<usize>>,
    /// The row a sub-page starts on (the option a search result led to).
    start: usize,
    /// The card-menu item picked up to move (Right on it): Up / Down move it, OK puts it down.
    moving: Option<String>,
    /// The lens, in the pane with the focus.
    lens: crate::motion::Lens,
    /// The right pane's rows, coming in, and the slot they were last those of.
    coming: crate::motion::Cascade,
    drawn: Option<usize>,
    state: State,
}

impl SettingsScreen {
    pub fn new(entry: EntryId, page: SettingsPage) -> Self {
        let start = if page == SettingsPage::Root { None } else { super::settings_search::take_start(page) };
        let list = VList {
            entry,
            group: G_RIGHT,
            base: RIGHT_BASE,
            rect: Rect::new(RIGHT_X, LIST_Y, RIGHT_W, RIGHT_ROW_H * RIGHT_ROWS),
            row_h: RIGHT_ROW_H,
            text_size: TEXT,
            state: Default::default(),
        };
        SettingsScreen {
            page,
            choice: None,
            closed_row: std::cell::Cell::new(0),
            left: VList {
                entry,
                group: G_LEFT,
                base: LEFT_BASE,
                rect: Rect::new(LEFT_X, LEFT_Y, LEFT_W, LEFT_ROW_H * LEFT_N as f32),
                row_h: LEFT_ROW_H,
                text_size: 30,
                state: Default::default(),
            },
            cat: std::cell::Cell::new(category_of(page)),
            right_last: std::cell::Cell::new([0; SLOTS]),
            tops: std::cell::Cell::new([0; SLOTS]),
            switches: Default::default(),
            tv_wide: Default::default(),
            focus_req: std::cell::Cell::new(start.map(|r| list.elem(r))),
            list,
            query: String::new(),
            hits: Vec::new(),
            back_to: std::cell::Cell::new(None),
            start: start.unwrap_or(0),
            moving: None,
            lens: Default::default(),
            coming: Default::default(),
            drawn: None,
            state: State(format!("{page:?}")),
        }
    }

    fn root(&self) -> bool {
        self.page == SettingsPage::Root
    }

    /// The slot shown: follows the focus while it is on the left pane.
    fn category(&self, cx: &Cx<'_, YtHost>) -> usize {
        if self.root() {
            if let Some(i) = self.left.focused(cx, LEFT_N) {
                self.cat.set(slot_of_row(i));
            }
        }
        self.cat.get()
    }

    /// The page whose rows the right pane shows (`Root` for the search results).
    fn shown(&self, cx: &Cx<'_, YtHost>) -> SettingsPage {
        if !self.root() {
            return self.page;
        }
        match self.category(cx) {
            SEARCH => SettingsPage::Root,
            c => CATS[c].0,
        }
    }

    fn rows(&self, cx: &Cx<'_, YtHost>) -> Vec<Item> {
        if self.root() && self.category(cx) == SEARCH {
            return self.hits.iter().map(|&(p, i, l)| Item::Hit(p, i, l)).collect();
        }
        items(self.shown(cx), &cx.views.store.settings)
    }

    /// The option row Right lands on in slot `c`: the one last focused there.
    fn right_key(&self, c: usize, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        let n = if c == SEARCH { self.hits.len() } else { items(CATS[c].0, &cx.views.store.settings).len() };
        self.list.key(self.right_last.get()[c].min(n.saturating_sub(1)))
    }

    /// OK on a search result: the option in its category, with the focus on it. An option on a
    /// sub-page opens that page focused on it, the row opening it focused beneath.
    fn go_to(&self, page: SettingsPage, row: usize, label: &'static str, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let s = &cx.views.store.settings;
        // Found again by its label: rows may have come or gone since the search (an update found).
        let row = items(page, s).iter().position(|it| label_of(it, s) == Some(label)).unwrap_or(row);
        let c = category_of(page);
        let target = if CATS[c].0 == page {
            row
        } else {
            let opener = items(CATS[c].0, s).iter().position(|it| matches!(it, Item::Page(_, p) if *p == page)).unwrap_or(0);
            super::settings_search::set_start(page, row);
            self.back_to.set(Some(opener));
            fx.push(Fx::Nav(NavOp::Push(YtArg::Settings(page))));
            opener
        };
        self.cat.set(c);
        let mut last = self.right_last.get();
        last[c] = target;
        self.right_last.set(last);
        self.focus(self.list.elem(target), fx);
    }

    /// The focus is on an option row (not a category, not an open drop-down).
    fn on_right(&self, cx: &Cx<'_, YtHost>) -> bool {
        cx.focus.current.is_some_and(|k| k.entry == self.list.entry && (RIGHT_BASE..ui::CHOICE_BASE).contains(&k.elem))
    }

    /// The values option `i` can take and the current one's index.
    fn values(&self, i: usize, cx: &Cx<'_, YtHost>) -> Option<(Vec<String>, usize)> {
        let Some(Item::Opt(label, get, change)) = self.rows(cx).into_iter().nth(i) else { return None };
        let (v, cur) = option_values(&cx.views.store.settings, get, change);
        let start = match label {
            "Interface language" => Some(language_name("system")),
            "Preferred audio language" => Some("Original".to_string()),
            "Language" => language_codes().first().map(|c| language_name(c)),
            "Content country" => Some(crate::settings::country_name("")),
            _ => None,
        };
        Some(match start {
            Some(st) if cur == 0 => (from_list_start(v, &st), 0),
            _ => (v, cur),
        })
    }

    fn change(&self, i: usize, dir: i32, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        let list = self.rows(cx);
        match list.get(i) {
            Some(Item::Blocked(b)) if dir >= 0 => {
                if let Some(name) = cx.views.store.settings.blocked_channels.get(*b).cloned() {
                    fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("{} unblocked").replace("{}", &name))));
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.blocked_channels.retain(|c| *c != name)))));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                } else if let Some(c) = reported_at(&cx.views.store.settings, *b).cloned() {
                    fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("{} unblocked").replace("{}", &c.name))));
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.ai_reported.retain(|x| *x != c)))));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                }
            }
            Some(Item::AutoChannel(a)) if dir >= 0 => {
                if let Some(c) = cx.views.store.settings.auto_channels.get(*a).cloned() {
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.auto_channels.retain(|x| x.id != c.id)))));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                }
            }
            Some(Item::Approved(a)) if dir >= 0 => {
                if let Some(c) = cx.views.store.settings.approved_channels.get(*a).cloned() {
                    fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("{} not approved any more").replace("{}", &c.title))));
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| crate::approved::set(&mut s.approved_channels, c, false)))));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                }
            }
            Some(Item::Word(w)) if dir >= 0 => {
                if let Some(word) = cx.views.store.settings.blocked_words.get(*w).cloned() {
                    fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("{} unblocked").replace("{}", &word))));
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.blocked_words.retain(|x| *x != word)))));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                }
            }
            Some(Item::Page(_, p)) if dir >= 0 => fx.push(Fx::Nav(NavOp::Push(YtArg::Settings(*p)))),
            Some(Item::Opt(_, _, change)) => {
                let change = *change;
                fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| change(s, dir)))));
                fx.invalidate(plx_machine::present::Provenance::Input);
            }
            Some(Item::Action(_, act)) if dir >= 0 => act(fx),
            Some(Item::Reset(_, back)) if dir >= 0 => {
                let back = *back;
                fx.push(Fx::App(YtFx::EditSettings(Box::new(back))));
                fx.push(Fx::App(YtFx::Toast(crate::i18n::tr("Done").into())));
                fx.invalidate(plx_machine::present::Provenance::Input);
            }
            Some(Item::Excluded(c)) if dir >= 0 => {
                if let Some(name) = cx.views.store.settings.sb_excluded_channels.get(*c).cloned() {
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| s.sb_excluded_channels.retain(|c| *c != name)))));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                }
            }
            Some(Item::Placed(o, i)) => {
                let (o, s) = (*o, &cx.views.store.settings);
                if let Some((_, key)) = o.at(s, *i) {
                    let mut after = s.clone();
                    o.turn(&mut after, &key);
                    // The focus goes along, so another press takes it on.
                    if let Some(to) = o.position(&after, &key) {
                        self.focus(self.list.elem(to), fx);
                    }
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| o.turn(s, &key)))));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                }
            }
            Some(Item::Text(_, _, purpose)) if dir >= 0 => fx.push(Fx::Nav(NavOp::Push(YtArg::NameEntry(purpose(&cx.views.store.settings))))),
            Some(Item::CardItem(c)) => {
                if let Some(key) = cx.views.store.settings.card_menu.get(*c).cloned() {
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| card_toggle(s, &key)))));
                    fx.invalidate(plx_machine::present::Provenance::Input);
                }
            }
            Some(Item::Hit(page, row, label)) if dir >= 0 => self.go_to(*page, *row, label, cx, fx),
            _ => {}
        }
    }

    /// The option row the right pane scrolls to: the focused one, the one an open drop-down
    /// belongs to, or (while a category has the focus) the one last focused in it, so the pane
    /// does not jump to its top and back.
    fn anchor(&self, cx: &Cx<'_, YtHost>, n: usize) -> Option<usize> {
        if let Some(c) = &self.choice {
            return Some(c.row);
        }
        self.list.focused(cx, n).or_else(|| self.root().then(|| self.right_last.get()[self.category(cx)].min(n.saturating_sub(1))))
    }

    /// The first option row shown: it stays where it is and only moves to keep the anchor row
    /// in view, so a pointer moving over the rows after the pane scrolled (the pointer resting at
    /// the screen's edge steps it) does not scroll it back.
    fn top(&self, cx: &Cx<'_, YtHost>, n: usize) -> usize {
        let vis = self.list.rows_visible();
        let mut t = self.tops.get()[self.category(cx)];
        if let Some(a) = self.anchor(cx, n) {
            if a < t {
                t = a;
            } else if a >= t + vis {
                t = a + 1 - vis;
            }
        }
        t.min(n.saturating_sub(vis))
    }

    /// Moves the focus to `elem` (applied in `reconcile`).
    fn focus(&self, elem: u32, fx: &mut Effects<'_, YtHost>) {
        self.focus_req.set(Some(elem));
        fx.invalidate(plx_machine::present::Provenance::Input);
    }
}

impl SettingsScreen {
    /// The name and the row of the item the focus is on, where items can be moved: the card
    /// menu's, the tabs, the player's buttons.
    fn movable(&self, cx: &Cx<'_, YtHost>) -> Option<(String, usize, Option<Order>)> {
        let rows = self.rows(cx);
        let i = self.list.focused(cx, rows.len())?;
        let s = &cx.views.store.settings;
        match rows.get(i)? {
            Item::CardItem(c) => Some((s.card_menu.get(*c)?.clone(), i, None)),
            Item::Placed(o, k) => Some((o.at(s, *k)?.1, i, Some(*o))),
            _ => None,
        }
    }

    /// Moving an item: Right picks it up, Up / Down then move it one place, and OK, Left, Right
    /// or BACK put it down. `None`: the event is not about moving.
    fn step_moving(&mut self, ev: &ScreenEvent<YtHost>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Option<Handled> {
        if self.choice.is_some() {
            return None;
        }
        let s = &cx.views.store.settings;
        let focused = self.movable(cx);
        // The focus went elsewhere (the pointer, a click): the item is put down where it is.
        if self.moving.is_some() && focused.as_ref().map(|f| &f.0) != self.moving.as_ref() {
            self.moving = None;
            fx.invalidate(plx_machine::present::Provenance::Input);
        }
        let key = |ev: &ScreenEvent<YtHost>| match ev {
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key, edge, .. }, .. }) => Some((*key, *edge)),
            _ => None,
        };
        match (&self.moving, ev) {
            (Some(_), ScreenEvent::Activate(_)) => {
                self.moving = None;
                fx.invalidate(plx_machine::present::Provenance::Input);
                Some(Handled::Yes)
            }
            (Some(m), _) => match key(ev)? {
                (Key::Up | Key::Down, Edge::Down | Edge::Repeat) => {
                    let (_, i, order) = focused?;
                    let dir = if key(ev)?.0 == Key::Up { -1 } else { 1 };
                    if let Some(o) = order {
                        let mut after = s.clone();
                        o.step(&mut after, m, dir);
                        let key = m.clone();
                        fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| o.step(s, &key, dir)))));
                        if let Some(to) = o.position(&after, m) {
                            self.focus(self.list.elem(to), fx);
                        }
                    } else if let Some(b) = i.checked_add_signed(dir as isize).and_then(|j| s.card_menu.get(j)) {
                        let (a, b) = (m.clone(), b.clone());
                        let j = i.saturating_add_signed(dir as isize);
                        fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| card_swap(s, &a, &b)))));
                        self.focus(self.list.elem(j), fx);
                    }
                    Some(Handled::Yes)
                }
                (Key::Left | Key::Right | Key::Back, edge) => {
                    if edge == Edge::Down {
                        self.moving = None;
                        fx.invalidate(plx_machine::present::Provenance::Input);
                    }
                    Some(Handled::Yes)
                }
                (Key::Up | Key::Down, _) => Some(Handled::Yes),
                _ => None,
            },
            (None, _) => match key(ev)? {
                (Key::Right, Edge::Down) => {
                    self.moving = Some(focused?.0);
                    fx.invalidate(plx_machine::present::Provenance::Input);
                    Some(Handled::Yes)
                }
                _ => None,
            },
        }
    }
}

/// The values an option can take (its `change` applied to a copy of the settings until it comes
/// back round), and the current one's index. Numbers (qualities, speeds, sizes, minutes) are put
/// in ascending order; others keep their cycle order.
fn option_values(settings: &Settings, get: Get, change: Change) -> (Vec<String>, usize) {
    let mut s = settings.clone();
    let first = get(&s);
    let mut v = vec![first.clone()];
    for _ in 0..300 {
        change(&mut s, 1);
        let x = get(&s);
        if x == first || v.contains(&x) {
            break;
        }
        v.push(x);
    }
    let num = |x: &str| {
        let lead: String = x.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        if lead.is_empty() || lead.starts_with('.') {
            return None;
        }
        lead.parse::<f64>().ok()
    };
    if v.len() > 2 && v.iter().all(|x| num(x).is_some()) {
        v.sort_by(|a, b| num(a).partial_cmp(&num(b)).unwrap_or(std::cmp::Ordering::Equal));
    }
    let cur = v.iter().position(|x| *x == first).unwrap_or(0);
    (v, cur)
}

/// The values of a long list option in its own order (#76): the current one first, then the list
/// from its start ("System", "Original", "Automatic", then A to Z), not from where the current one
/// stands, wrapping round. `start`: the list's first value as `get` shows it.
fn from_list_start(v: Vec<String>, start: &str) -> Vec<String> {
    let Some(k) = v.iter().position(|x| x == start).filter(|&k| k > 0) else { return v };
    let mut out = vec![v[0].clone()];
    out.extend(v[k..].iter().chain(v[1..k].iter()).filter(|x| **x != v[0]).cloned());
    out
}

/// An on / off option, drawn as a switch: it reads "On" or "Off", and changing it flips between
/// the two (a SponsorBlock category reads "Off" too, but has more values; "Settings PIN" can only
/// be turned off).
fn is_switch(s: &Settings, get: Get, change: Change) -> bool {
    let v = get(s);
    if v != "On" && v != "Off" {
        return false;
    }
    let mut t = s.clone();
    change(&mut t, 1);
    let flipped = get(&t);
    change(&mut t, 1);
    flipped != v && (flipped == "On" || flipped == "Off") && get(&t) == v
}

impl Machine<YtHost> for SettingsScreen {
    type Ev = ScreenEvent<YtHost>;
    fn step(&mut self, ev: &Self::Ev, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Handled {
        if let Some(a) = super::common::press_commit_as_activate(ev, cx, |_| true) {
            return self.step(&a, cx, fx);
        }
        let n = self.rows(cx).len();
        if let Some(h) = self.step_moving(ev, cx, fx) {
            return h;
        }
        match ev {
            ScreenEvent::Activate(e) if self.choice.as_ref().is_some_and(|c| c.owns(*e)) => {
                let c = self.choice.take().unwrap();
                self.closed_row.set(c.row);
                let k = c.list.index(*e, c.options.len()).unwrap_or(0);
                if let Some(Item::Opt(_, get, change)) = self.rows(cx).into_iter().nth(c.row) {
                    let target = c.options[k].clone();
                    fx.push(Fx::App(YtFx::EditSettings(Box::new(move |s| {
                        for _ in 0..300 {
                            if get(s) == target {
                                break;
                            }
                            change(s, 1);
                        }
                    }))));
                }
                fx.invalidate(plx_machine::present::Provenance::Input);
                Handled::Yes
            }
            // OK (or a click) on a category: into its options. On "Search settings": the keyboard,
            // with the words looked for last.
            ScreenEvent::Activate(e) if self.root() && self.left.index(*e, LEFT_N).is_some() => {
                let c = slot_of_row(self.left.index(*e, LEFT_N).unwrap_or(1));
                self.cat.set(c);
                if c == SEARCH {
                    fx.push(Fx::Nav(NavOp::Push(YtArg::NameEntry(crate::host::NamePurpose::SettingsSearch(self.query.clone())))));
                } else {
                    self.focus(self.right_key(c, cx).elem, fx);
                }
                Handled::Yes
            }
            ScreenEvent::Activate(e) => {
                if let Some(i) = self.list.index(*e, n) {
                    // More than two values: a drop-down list; two (on/off): flip.
                    match self.values(i, cx) {
                        Some((v, cur)) if v.len() > 2 => {
                            let anchor = self.list.place(*e, n, Some(i)).map(|p| p.rect).unwrap_or(self.list.rect);
                            let sample = match self.rows(cx).get(i) {
                                Some(Item::Opt(label, ..)) => sample_of(label),
                                _ => |_: &str| None,
                            };
                            let looks = matches!(self.rows(cx).get(i), Some(Item::Opt(LOOK, ..)));
                            let mut c = ui::ChoiceBox::new(self.list.entry, i, v, cur, anchor).swatches(sample);
                            c.looks = looks;
                            self.choice = Some(c);
                            fx.invalidate(plx_machine::present::Provenance::Input);
                        }
                        _ => self.change(i, 1, cx, fx),
                    }
                }
                Handled::Yes
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Back, edge: Edge::Down, .. }, .. }) if self.choice.is_some() => {
                if let Some(c) = self.choice.take() {
                    self.closed_row.set(c.row);
                }
                fx.invalidate(plx_machine::present::Provenance::Input);
                Handled::Yes
            }
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Back, .. }, .. }) if self.choice.is_some() => Handled::Yes,
            // BACK in the options: back to their category (BACK there closes the settings).
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Back, edge, .. }, .. }) if self.root() && self.on_right(cx) => {
                if *edge == Edge::Down {
                    self.focus(self.left.elem(row_of_slot(self.cat.get())), fx);
                }
                Handled::Yes
            }
            // Right does nothing in a drop-down; Left leaves it (its group's edge rule, as BACK).
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key: Key::Right, .. }, .. }) if self.choice.is_some() => Handled::Yes,
            ScreenEvent::Uncover => {
                let s = &cx.views.store.settings;
                if let Some(q) = super::settings_search::take_query().filter(|_| self.root()) {
                    // Back from the keyboard: the results on the right, the focus on the first
                    // (on "Search settings" when nothing matched).
                    self.hits = find(&q, s);
                    self.query = q;
                    self.cat.set(SEARCH);
                    let mut last = self.right_last.get();
                    last[SEARCH] = 0;
                    self.right_last.set(last);
                    let mut tops = self.tops.get();
                    tops[SEARCH] = 0;
                    self.tops.set(tops);
                    self.focus(if self.hits.is_empty() { self.left.elem(0) } else { self.list.elem(0) }, fx);
                } else {
                    if !self.query.is_empty() {
                        // Options may have come or gone meanwhile (an update found).
                        self.hits = find(&self.query, s);
                    }
                    if let Some(r) = self.back_to.take() {
                        self.focus(self.list.elem(r), fx);
                    }
                }
                fx.invalidate(plx_machine::present::Provenance::Nav);
                Handled::Yes
            }
            ScreenEvent::Input(_) => Handled::No,
            _ => Handled::Yes,
        }
    }
}

impl Focusable<YtHost> for SettingsScreen {
    fn groups(&self, cx: &Cx<'_, YtHost>, out: &mut Vec<GroupSpec>) {
        if let Some(c) = &self.choice {
            out.push(c.list.spec_left_back(c.options.len()));
            return;
        }
        if self.root() {
            out.push(self.left.spec(LEFT_N));
        }
        // A sub-page ("Card menu", ...): Left goes back to the page it was opened from.
        let n = self.rows(cx).len();
        out.push(if self.root() { self.list.spec(n) } else { self.list.spec_left_back(n) });
    }
    fn group_of(&self, key: &u32, _cx: &Cx<'_, YtHost>) -> Option<GroupId> {
        Some(if self.choice.as_ref().is_some_and(|c| c.owns(*key)) {
            ui::CHOICE_GROUP
        } else if *key < RIGHT_BASE {
            G_LEFT
        } else {
            G_RIGHT
        })
    }
    fn neighbour(&self, key: FocusKey<u32>, dir: Dir, cx: &Cx<'_, YtHost>) -> Step<u32> {
        if let Some(c) = &self.choice {
            return c.list.neighbour(key, dir, c.options.len());
        }
        if let Some(r) = self.left.index(key.elem, LEFT_N).filter(|_| self.root()) {
            let c = slot_of_row(r);
            return match dir {
                // No results to go into: the focus stays.
                Dir::Right if c == SEARCH && self.hits.is_empty() => Step::Move(key),
                Dir::Right => Step::Move(self.right_key(c, cx)),
                _ => self.left.neighbour(key, dir, LEFT_N),
            };
        }
        match self.list.neighbour(key, dir, self.rows(cx).len()) {
            Step::Edge if dir == Dir::Left && self.root() => Step::Move(self.left.key(row_of_slot(self.cat.get()))),
            s => s,
        }
    }
    fn place(&self, key: &u32, cx: &Cx<'_, YtHost>, _at: At) -> Option<Placed> {
        if let Some(c) = self.choice.as_ref().filter(|c| c.owns(*key)) {
            let n = c.options.len();
            return c.list.place(*key, n, c.list.focused(cx, n));
        }
        if self.root() && self.left.index(*key, LEFT_N).is_some() {
            return self.left.place(*key, LEFT_N, None);
        }
        let n = self.rows(cx).len();
        self.list.place_top(*key, n, self.top(cx, n))
    }
    fn reconcile(&self, want: FocusKey<u32>, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        let want = match self.focus_req.take() {
            Some(e) => FocusKey { entry: self.list.entry, elem: e },
            None => want,
        };
        if let Some(c) = &self.choice {
            return if c.owns(want.elem) { want } else { c.list.key(c.current) };
        }
        if want.elem >= ui::CHOICE_BASE {
            return self.list.key(self.closed_row.get());
        }
        if self.root() && self.left.index(want.elem, LEFT_N).is_some() {
            return want;
        }
        if self.list.index(want.elem, self.rows(cx).len()).is_some() {
            return want;
        }
        if self.root() {
            self.left.key(row_of_slot(self.cat.get()))
        } else {
            self.list.key(0)
        }
    }
    fn seat(&self, g: GroupId, _from: Placed, cx: &Cx<'_, YtHost>) -> FocusKey<u32> {
        if let (Some(c), true) = (&self.choice, g == ui::CHOICE_GROUP) {
            return c.list.key(c.current);
        }
        if g == G_LEFT {
            return self.left.key(row_of_slot(self.cat.get()));
        }
        if self.root() {
            self.right_key(self.cat.get(), cx)
        } else {
            self.list.key(self.start)
        }
    }
}

impl Screen<YtHost> for SettingsScreen {
    fn name(&self) -> &'static str {
        "settings"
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
        let cat = self.category(cx);
        let rows = self.rows(cx);
        let rf = self.list.focused(cx, rows.len());
        if let Some(i) = rf.filter(|_| self.root() && self.choice.is_none()) {
            let mut last = self.right_last.get();
            last[cat] = i;
            self.right_last.set(last);
        }
        let lf = if self.root() { self.left.focused(cx, LEFT_N) } else { None };
        // The row an open drop-down belongs to stays lit.
        let lit = self.choice.as_ref().map(|c| c.row).or(rf);
        let top = self.top(cx, rows.len());
        let mut tops = self.tops.get();
        tops[cat] = top;
        self.tops.set(tops);
        if !p.is_recording() {
            // Another category: its options come from the side the focus went to.
            if let Some(was) = self.drawn.replace(cat).filter(|was| *was != cat) {
                self.coming.start(0.0, if row_of_slot(cat) > row_of_slot(was) { 44.0 } else { -44.0 });
                // (Its own place, not the way there from the other category's.)
                self.list.state.jump();
            }
            self.coming.step();
        }
        // The panes, then the lens in the one with the focus, then what stands on them.
        self.draw_left_glass(p);
        self.draw_right_glass(p, f.measure, cx, cat, &rows, lit);
        if f.page_alpha >= 1.0 {
            glass::note_plain();
        }
        let to = lf.map(|i| self.left_lens(i)).or(lit.filter(|i| *i < rows.len()).map(|i| (self.list.row_rect(i, top), 22.0)));
        let lens = match to {
            Some((r, _)) if p.is_recording() => Some(r),
            // The search field, the categories and the options: three panels.
            to => self.lens.step_in(lf.map_or(2, |i| (slot_of_row(i) != SEARCH) as u32), to.map(|t| t.0)),
        };
        let picked = self.moving.is_some();
        if let (Some(l), Some((_, rad))) = (lens, to) {
            // (A row picked up has its own ground, over the rows it passes.)
            if !picked {
                glass::lens(p, l, rad);
            }
        }
        self.draw_left(p, f.measure, cat, lf, lens);
        self.draw_right(p, f.measure, cx, cat, &rows, lit, top, lens);
        match &self.choice {
            Some(c) => c.try_on(cx.focus.current.map(|k| k.elem)),
            None => crate::looks::try_on(None),
        }
        if let Some(c) = &self.choice {
            c.draw(f);
        } else {
            if self.root() {
                // While the options have the focus, the pointer passing over a category does not
                // take it (a click still does): the options stay put under a resting pointer.
                let hover = if self.on_right(cx) { Hover::OnlyIfFocused } else { Hover::Focus };
                for i in 0..LEFT_N {
                    let r = self.left.row_rect(i, 0);
                    f.stop(p, Stop { key: self.left.key(i), rect: r, rest_rect: r, clip: self.left.rect, hover, activate: Activate::Press });
                }
            }
            for i in (top..rows.len()).take(self.list.rows_visible()) {
                ui::stop(f, self.list.key(i), self.list.row_rect(i, top), self.list.rect);
            }
        }
        super::common::toast(p, cx);
    }
    fn render(&self) -> RenderStrategy {
        RenderStrategy::Page
    }
}

impl SettingsScreen {
    /// The left pane: the title with the version under it, "Search settings" (a search field,
    /// showing the words looked for) and the categories, each with what is in it.
    fn draw_left(&self, p: Painter, m: &dyn Measure, cat: usize, focus: Option<usize>, lens: Option<Rect>) {
        ui::text(p, "Settings", LEFT_X + 10.0, 44.0, 46, ui::WHITE, ui::ALIGN_LEFT, true);
        ui::text_raw(p, &format!("{} {}", crate::flavor::NAME, app_version()), LEFT_X + 10.0, 102.0, 22, ui::FAINT, ui::ALIGN_LEFT, false);
        for i in 0..LEFT_N {
            let slot = slot_of_row(i);
            let r = self.left.row_rect(i, 0);
            let focused = focus == Some(i);
            let selected = slot == cat;
            let inked = crate::motion::under(lens, r);
            let (ink, soft) = if inked { (glass::LENS_INK, [0.04, 0.04, 0.05, 0.6]) } else { (ui::WHITE, ui::DIM) };
            if slot == SEARCH {
                let r = search_field(r);
                if selected && !focused {
                    ui::fill(p, r, r.h / 2.0, glass::REST_LENS);
                }
                ui::icon::draw(p, ui::icon::Kind::Search, Rect::new(r.x + 24.0, r.y + 15.0, 28.0, 28.0), if inked { ink } else { ui::DIM }, false);
                // The words typed are shown as they are.
                let words = if self.query.is_empty() { crate::i18n::tr("Search settings") } else { &self.query };
                ui::text_cut(p, m, words, r.x + 68.0, r.y + 12.0, r.w - 96.0, 26, if inked { ink } else { ui::DIM }, ui::ALIGN_LEFT, focused);
                continue;
            }
            let (page, icon, about) = CATS[slot];
            if selected && !focused {
                ui::fill(p, r, 24.0, glass::REST_LENS);
            }
            let s = 32.0;
            ui::icon::draw(p, icon, Rect::new(r.x + 22.0, r.y + (r.h - s) / 2.0, s, s), if selected && !inked { ui::accent() } else { ink }, false);
            let (x, w) = (r.x + 76.0, r.w - 100.0);
            ui::text_cut(p, m, crate::i18n::tr(title(page)), x, r.y + 5.0, w, 26, ink, ui::ALIGN_LEFT, true);
            ui::text_cut(p, m, crate::i18n::tr(about), x, r.y + 37.0, w, 19, soft, ui::ALIGN_LEFT, false);
        }
    }

    /// Where the lens stands on row `i` of the left pane, and its corners.
    fn left_lens(&self, i: usize) -> (Rect, f32) {
        let r = self.left.row_rect(i, 0);
        if slot_of_row(i) == SEARCH {
            let r = search_field(r);
            (r, r.h / 2.0)
        } else {
            (r, 24.0)
        }
    }

    /// The glass of the left pane: the search field, a pill of its own above the categories.
    fn draw_left_glass(&self, p: Painter) {
        let field = search_field(self.left.row_rect(0, 0));
        glass::panel(p, field, field.h / 2.0);
        let cats = self.left.row_rect(1, 0);
        pane(p, Rect::new(cats.x, cats.y, cats.w, LEFT_ROW_H * CATS.len() as f32));
    }

    /// The glass of the right pane, and what is written round it.
    fn draw_right_glass(&self, p: Painter, m: &dyn Measure, cx: &Cx<'_, YtHost>, cat: usize, rows: &[Item], focus: Option<usize>) {
        if !rows.is_empty() {
            let shown = rows.len().min(self.list.rows_visible()) as f32;
            // Taller or shorter at once: its rows come in on it.
            pane(p, Rect::new(self.list.rect.x, self.list.rect.y, self.list.rect.w, self.list.row_h * shown));
        }
        self.draw_right_head(self.coming.row(p, 0), m, cx, cat, rows, focus);
    }

    /// The row's option is one of the TV's ([`crate::account_settings::TV`]).
    fn is_tv_wide(&self, item: &Item, s: &Settings) -> bool {
        match item {
            Item::Opt("Settings PIN", ..) | Item::Action("Set settings PIN", _) | Item::Text("Proxy (after restart)", ..) | Item::Page(_, SettingsPage::AutoDownload) => true,
            Item::Opt(label, _, change) => *self.tv_wide.borrow_mut().entry(label).or_insert_with(|| s.is_tv_wide(*change)),
            _ => false,
        }
    }

    /// The category's (or sub-page's) title, and what the focused option does.
    fn draw_right_head(&self, p: Painter, m: &dyn Measure, cx: &Cx<'_, YtHost>, cat: usize, rows: &[Item], focus: Option<usize>) {
        if self.root() && cat == SEARCH {
            ui::text(p, "Search settings", RIGHT_X + 10.0, 58.0, 46, ui::WHITE, ui::ALIGN_LEFT, true);
            if rows.is_empty() {
                let note = if self.query.is_empty() {
                    crate::i18n::tr("Press OK and type part of an option's name.").to_string()
                } else {
                    crate::i18n::tr("No option matches \u{201C}{}\u{201D}.").replace("{}", &self.query)
                };
                ui::text_cut(p, m, &note, RIGHT_X + 28.0, LIST_Y + 14.0, RIGHT_W - 56.0, TEXT, ui::FAINT, ui::ALIGN_LEFT, false);
            }
        } else if self.root() {
            ui::text(p, title(CATS[cat].0), RIGHT_X + 10.0, 58.0, 46, ui::WHITE, ui::ALIGN_LEFT, true);
        } else {
            // A sub-page: its category above its title.
            let (top_page, icon, _) = CATS[cat];
            ui::icon::draw(p, icon, Rect::new(RIGHT_X + 10.0, 36.0, 24.0, 24.0), ui::DIM, false);
            ui::text(p, title(top_page), RIGHT_X + 44.0, 32.0, 24, ui::DIM, ui::ALIGN_LEFT, false);
            ui::text(p, title(self.page), RIGHT_X + 10.0, 72.0, 44, ui::WHITE, ui::ALIGN_LEFT, true);
        }
        // With several accounts: whose settings these are.
        let accounts = &cx.views.store.accounts;
        let several = accounts.len() > 1;
        if several && !(self.root() && cat == SEARCH) {
            let who = accounts.iter().find(|a| a.current).map_or(crate::i18n::tr("Guest"), |a| a.name.as_str());
            let who = crate::i18n::tr("Settings of {}").replace("{}", who);
            ui::text_cut(p, m, &who, RIGHT_X + RIGHT_W - 10.0, 76.0, 420.0, 24, ui::DIM, ui::ALIGN_RIGHT, false);
        }
        if self.shown(cx) == SettingsPage::Buttons {
            buttons_preview(p, cx);
        }
        if let Some(hint) = focus.and_then(|i| rows.get(i)).and_then(hint) {
            for (k, line) in ui::wrap_lines(m, crate::i18n::tr(hint), RIGHT_W - 20.0, 24, false, 2).iter().enumerate() {
                ui::text_raw(p, line, RIGHT_X + 10.0, HINT_Y + 34.0 * k as f32, 24, ui::DIM, ui::ALIGN_LEFT, false);
            }
        }
    }

    /// The right pane's rows.
    #[allow(clippy::too_many_arguments)]
    fn draw_right(&self, page: Painter, m: &dyn Measure, cx: &Cx<'_, YtHost>, cat: usize, rows: &[Item], focus: Option<usize>, top: usize, lens: Option<Rect>) {
        let s = &cx.views.store.settings;
        let several = cx.views.store.accounts.len() > 1;
        let n = rows.len();
        let vis = self.list.rows_visible();
        let at = self.list.scrolled(page, top);
        let (shown, clip) = self.list.shown(page, at, n);
        let live = !page.is_recording();
        let marks = &self.list.state.marks;
        let named = |item: &Item| match item {
            Item::CardItem(c) => s.card_menu.get(*c).cloned(),
            Item::Placed(o, k) => o.at(s, *k).map(|(_, key)| key),
            _ => None,
        };
        // The row picked up comes last: it passes over the others.
        let up = self.moving.as_ref().and_then(|m| shown.clone().find(|i| named(&rows[*i]).as_ref() == Some(m)));
        for i in shown.filter(|i| Some(*i) != up).chain(up) {
            let item = &rows[i];
            // (A result list's rows are not the options they lead to.)
            let slot = if self.root() { cat } else { SLOTS };
            let focused = focus == Some(i);
            let name = named(item);
            // A row that was moved goes to its new place; the others make room.
            let place = match &name {
                Some(k) if live => marks.borrow_mut().place(k, i),
                _ => i as f32,
            };
            let r = self.list.row_at(place, at);
            let p = self.coming.row(page, i.saturating_sub(top));
            let moving = up == Some(i);
            // (On a ground of the accent colour.)
            let _raw = moving.then(crate::looks::raw);
            if moving {
                ui::fill(p, r, 22.0, ui::accent());
            }
            let inked = crate::motion::under(lens, r);
            if !focused && !inked && i > top && focus != Some(i - 1) {
                // A hairline between two rows.
                ui::fill(p, Rect::new(r.x + 24.0, r.y - 3.5, r.w - 48.0, 1.0), 0.0, [1.0, 1.0, 1.0, 0.07]);
            }
            let lens = inked && self.moving.is_none();
            let ty = r.y + (r.h - TEXT as f32 * 1.3) / 2.0;
            let knob = |key: &str, on: bool| if live { marks.borrow_mut().knob(key, on) } else { on as u8 as f32 };
            // A value: red, as in YTKACE.
            let ink = if moving { ui::WHITE } else if lens { ui::VALUE_ON_LENS } else { ui::accent() };
            let faint = if lens { [0.04, 0.04, 0.05, 0.5] } else { ui::FAINT };
            let right = r.x + r.w - 28.0;
            // What the row shows at its right end, and the room that takes.
            let used = match item {
                Item::Opt(label, get, change) => {
                    let v = if *label == LOOK { crate::looks::label(&s.look).to_string() } else { get(s) };
                    let on_off = *self.switches.borrow_mut().entry((self.shown(cx) as u8, *label)).or_insert_with(|| is_switch(s, *get, *change));
                    if on_off {
                        let k = knob(&format!("{slot}{label}"), v == "On");
                        glass::switch(p, switch_at(right, r), k);
                        SWITCH_W
                    } else {
                        let c = chevron(p, right, r, faint);
                        let k = if live { marks.borrow_mut().value(&format!("{slot}{label}"), &v) } else { 1.0 };
                        let p = p.translate(18.0 * (1.0 - k), 0.0).alpha(k);
                        let w = c + value(p, m, crate::i18n::tr(&v), right - c, ty, r.w, ink, focused);
                        // A colour: a sample of it before its name.
                        let usual = MARKED.iter().find(|(l, _)| l == label && v == "Default").map(|(_, cat)| s.sb_colour(cat)).map(|c| [c[0], c[1], c[2], 1.0]);
                        match sample_of(label)(&v).or(usual) {
                            _ if *label == LOOK => {
                                let d = TEXT as f32 + 4.0;
                                crate::looks::swatch(p, &s.look, Rect::new(right - w - 16.0 - d, r.y + (r.h - d) / 2.0, d, d));
                                w + 16.0 + d
                            }
                            Some(col) => {
                                let d = TEXT as f32;
                                ui::swatch(p, right - w - 16.0 - d, r.y + r.h / 2.0, d, col);
                                w + 16.0 + d
                            }
                            None => w,
                        }
                    }
                }
                Item::Page(..) | Item::Hit(..) => chevron(p, right, r, faint),
                // The value is content (a code, an address, a version) or translated where made.
                Item::Info(_, get) => value(p, m, &get(cx), right, ty, r.w, if lens { glass::LENS_INK } else { ui::DIM }, focused),
                Item::Approved(_) | Item::AutoChannel(_) => value(p, m, crate::i18n::tr("Remove"), right, ty, r.w, faint, focused),
                Item::Blocked(_) | Item::Word(_) => value(p, m, crate::i18n::tr("Unblock"), right, ty, r.w, faint, focused),
                Item::Excluded(_) => value(p, m, crate::i18n::tr("Skip here again"), right, ty, r.w, faint, focused),
                Item::Action(..) | Item::Reset(..) => 0.0,
                // Typed content: shown as it is.
                Item::Text(_, get, _) => {
                    let c = chevron(p, right, r, faint);
                    c + value(p, m, &get(s), right - c, ty, r.w, ink, focused)
                }
                Item::CardItem(_) | Item::Placed(..) if moving => value(p, m, crate::i18n::tr("Up / Down to move, OK to place"), right, ty, r.w, ui::WHITE, focused),
                Item::CardItem(c) => {
                    let shown = s.card_menu.get(*c).is_some_and(|k| !s.card_menu_hidden.contains(k));
                    let k = knob(name.as_deref().unwrap_or_default(), shown);
                    glass::switch(p, switch_at(right, r), k);
                    SWITCH_W
                }
                Item::Placed(o, k) => {
                    let place = o.at(s, *k).map_or(0, |(g, _)| g);
                    match o {
                        Order::Tabs => {
                            let k = knob(name.as_deref().unwrap_or_default(), place == 0);
                            glass::switch(p, switch_at(right, r), k);
                            SWITCH_W
                        }
                        Order::Buttons => value(p, m, crate::i18n::tr(Order::place_name(place)), right, ty, r.w, if place == 2 { faint } else { ink }, focused),
                    }
                }
            };
            // A button's icon before its name.
            let icon = match (item, &name) {
                (Item::Placed(Order::Buttons, _), Some(k)) => hud::BUTTONS.iter().find(|b| b.0 == k).map(|b| hud::icon_of(b.1, cx.views.player, s)),
                (Item::Placed(Order::Tabs, _), Some(k)) => Section::from_key(k).map(super::browse::section_icon),
                _ => None,
            };
            let mut lx = r.x + 28.0;
            if let Some(k) = icon {
                let d = 30.0;
                ui::icon::draw(p, k, Rect::new(lx, r.y + (r.h - d) / 2.0, d, d), if lens { glass::LENS_INK } else { ui::WHITE }, false);
                lx += d + 22.0;
            }
            let room = (right - lx - if used > 0.0 { used + 28.0 } else { 0.0 }).max(40.0);
            let label = match item {
                // A channel's name: shown as it is.
                Item::Blocked(b) => s.blocked_channels.get(*b).cloned().or_else(|| reported_at(s, *b).map(|c| format!("{} (AiSList)", c.name))).unwrap_or_default(),
                Item::Word(w) => s.blocked_words.get(*w).cloned().unwrap_or_default(),
                Item::AutoChannel(a) => s.auto_channels.get(*a).map(|c| c.title.clone()).unwrap_or_default(),
                Item::Approved(a) => s.approved_channels.get(*a).map(|c| c.title.clone()).unwrap_or_default(),
                Item::CardItem(c) => s.card_menu.get(*c).map(|k| card_name(k)).unwrap_or_default(),
                Item::Placed(Order::Tabs, _) => name.as_deref().and_then(Section::from_key).map(|x| crate::i18n::tr(&x.name(s)).to_string()).unwrap_or_default(),
                Item::Placed(o, _) => name.as_deref().and_then(|k| o.label(k)).unwrap_or_default().to_string(),
                Item::Excluded(c) => s.sb_excluded_channels.get(*c).cloned().unwrap_or_default(),
                Item::Opt(l, ..) | Item::Page(l, _) | Item::Action(l, _) | Item::Info(l, _) | Item::Text(l, ..) | Item::Reset(l, _) => crate::i18n::tr(l).to_string(),
                Item::Hit(_, _, l) => hit_name(l),
            };
            let label_ink = match item {
                _ if moving => ui::WHITE,
                _ if lens => glass::LENS_INK,
                // A hidden item: dimmed beside the shown ones.
                Item::CardItem(c) if s.card_menu.get(*c).is_some_and(|k| s.card_menu_hidden.contains(k)) => ui::FAINT,
                Item::Info(..) => ui::DIM,
                _ => ui::WHITE,
            };
            ui::text_cut(p, m, &label, lx, ty, room, TEXT, label_ink, ui::ALIGN_LEFT, focused);
            // A search result: its category after it, dimmed.
            if let Item::Hit(page, ..) = item {
                let w = ui::text_width(m, &label, TEXT, focused).min(room) + 22.0;
                if room - w > 60.0 {
                    ui::text_cut(p, m, &hit_place(*page), lx + w, ty, room - w, TEXT, faint, ui::ALIGN_LEFT, false);
                }
            } else if several && self.is_tv_wide(item, s) {
                let w = ui::text_width(m, &label, TEXT, focused).min(room) + 18.0;
                if room - w > 60.0 {
                    ui::text_cut(p, m, crate::i18n::tr("All accounts"), lx + w, ty + 5.0, room - w, 22, faint, ui::ALIGN_LEFT, false);
                }
            }
        }
        drop(clip);
        let p = page;
        // A scroll bar when the rows do not all fit.
        if n > vis {
            let track = self.list.rect;
            let (x, h) = (track.x + track.w + PANE_PAD + 14.0, track.h - 6.0);
            ui::fill(p, Rect::new(x, track.y, 6.0, h), 3.0, [1.0, 1.0, 1.0, 0.08]);
            let th = (h * vis as f32 / n as f32).max(40.0);
            let ty = track.y + (h - th) * at / (n - vis) as f32;
            ui::fill(p, Rect::new(x, ty, 6.0, th), 3.0, [1.0, 1.0, 1.0, 0.4]);
        }
    }
}

/// The options whose values are colours: their row and their list draw a sample of each.
const ACCENT: &str = "Accent colour";
const LOOK: &str = "Look";
const BACKGROUND: &str = "Background colour";
const SUBTITLE_COLOUR: &str = "Colour";
/// The SponsorBlock categories, as their rows are named.
const MARKED: [(&str, Category); 9] = [
    ("Sponsor", Category::Sponsor),
    ("Self-promotion", Category::SelfPromo),
    ("Interaction reminder", Category::Interaction),
    ("Intro", Category::Intro),
    ("Outro / endcards", Category::Outro),
    ("Preview / recap", Category::Preview),
    ("Non-music section", Category::MusicOfftopic),
    ("Filler", Category::Filler),
    ("Highlight", Category::PoiHighlight),
];

/// Row `i` of "Blocked channels" past the blocked ones: a channel reported to AiSList.
fn reported_at(s: &Settings, i: usize) -> Option<&crate::settings::ReportedChannel> {
    s.ai_reported.get(i.checked_sub(s.blocked_channels.len())?)
}

fn sample_of(label: &str) -> fn(&str) -> Option<[f32; 4]> {
    match label {
        ACCENT => ui::accent_named,
        BACKGROUND => ui::background_named,
        SUBTITLE_COLOUR => ui::subtitle_colour_named,
        _ if MARKED.iter().any(|(l, _)| *l == label) => crate::settings::sb_colour_named,
        _ => |_| None,
    }
}

/// The search field at the left pane's first row `r`.
fn search_field(r: Rect) -> Rect {
    Rect::new(r.x - PANE_PAD, r.y - 10.0, r.w + 2.0 * PANE_PAD, 58.0)
}

/// The glass a pane's rows stand on.
fn pane(p: Painter, r: Rect) {
    glass::panel(p, Rect::new(r.x - PANE_PAD, r.y - PANE_PAD, r.w + 2.0 * PANE_PAD, r.h + 2.0 * PANE_PAD - 6.0), 34.0);
}

fn switch_at(right: f32, r: Rect) -> Rect {
    Rect::new(right - SWITCH_W, r.y + (r.h - SWITCH_H) / 2.0, SWITCH_W, SWITCH_H)
}

/// The player's two lines of buttons as they are set now, at the page's top right.
fn buttons_preview(p: Painter, cx: &Cx<'_, YtHost>) {
    let s = &cx.views.store.settings;
    const D: f32 = 42.0;
    for (line, y) in [(&s.player_top, 30.0), (&s.player_bar, 82.0)] {
        let ids = hud::ids(line);
        let x0 = RIGHT_X + RIGHT_W - ids.len() as f32 * (D + 8.0) + 8.0;
        for (k, i) in ids.into_iter().enumerate() {
            let r = Rect::new(x0 + k as f32 * (D + 8.0), y, D, D);
            ui::fill(p, r, D / 2.0, [1.0, 1.0, 1.0, 0.1]);
            glass::icon_cell(p, r, hud::icon_of(i, cx.views.player, s), Default::default());
        }
    }
}

/// What a row does, where its name alone does not say it: shown under the options.
fn hint(it: &Item) -> Option<&'static str> {
    Some(match it {
        Item::CardItem(_) => "The card menu opens when you hold OK on a video, channel or playlist. OK shows or hides an item. To move it, press Right, then Up or Down, then OK.",
        Item::Placed(Order::Tabs, _) => "OK shows or hides the tab; hidden ones are under More. To move it, press Right, then Up or Down, then OK.",
        Item::Placed(Order::Buttons, _) => "OK moves the button to the other line or hides it. To change its order, press Right, then Up or Down, then OK.",
        Item::Opt(l, ..) | Item::Page(l, _) | Item::Action(l, _) | Item::Info(l, _) | Item::Text(l, ..) => match *l {
            "Liquid Glass" => "Bars and menus blur what is behind them. Switch it off if moving around feels slow on this TV.",
            LOOK => "The whole app's design: colours, corners and background. Move over one to try it on.",
            "Motion" => "How pages, menus and videos come and go. Still: nothing moves.",
            "Frame meter" => "Shows in a corner how smooth the last movement was: frames a second, the slowest frame and how many came late.",
            "Festive logos" => "The logo wears a hat at Halloween, Christmas and New Year.",
            "Update automatically" => "A new version installs itself after you leave the app. Off: the app asks first.",
            "Mini player" => "BACK keeps the video playing in a small window while you look around.",
            "Confirm seeking with OK" => "Left and Right only move the target on the seek bar; OK jumps there, BACK cancels.",
            "Most replayed graph above the seek bar" => "The curve of the parts people watch again, shown while seeking.",
            "Fast video start" => "Starts in a lower quality and rises within seconds.",
            "Playback engine" => "Engine B plays what the TV's own player cannot, such as 4K. Try the system player if a video stutters.",
            "Audio delay" => "Moves the sound against the picture, for a soundbar or Bluetooth speaker.",
            "Same volume for every video" => "Turns loud videos down to YouTube's reference level.",
            "Keep up with live" => "Catches up when a live stream falls behind.",
            "Go back with OK after a skip" => "While the message about a skipped segment is up, OK returns to where it was skipped.",
            "Ignore short segments" => "Segments shorter than this are played.",
            "Use the alternative server" => "For when the main SponsorBlock server cannot be reached.",
            "DeArrow titles" => "Titles written by viewers in place of clickbait.",
            "DeArrow thumbnails" => "A frame of the video in place of a made-up thumbnail.",
            "Screen dimming amount" => "How dark the player's Screen dimming button makes the picture; 100 % is black, for listening.",
            "Blank screen when idle (OLED)" => "A still page goes black after this long without a key, to spare the panel.",
            "When a Watch later video ends" => "Once watched to the end, a video can leave the Watch later list of your YouTube account.",
            "Daily watch limit" => "Videos stop after this long each day, for this account. In child mode no time can be added. With a settings PIN, switching to another account asks for it.",
            "Child mode (no search, no comments)" => "For this account only. With a settings PIN, switching to an account without child mode asks for it.",
            "Settings PIN" | "Set settings PIN" => "Opens Settings on every account, and guards child mode and the daily watch limit.",
            "Approved channels only" => "In child mode, only approved channels can be watched. To add one, switch child mode off and hold OK on the channel or one of its videos.",
            "Download new videos of" => "Hold OK on a channel, or on one of its videos, to add it. New videos come while the app is open.",
            "Kept of each channel" => "When a newer video has come, the oldest one that came by itself is deleted.",
            "Second language" => "Shows subtitles in another language too, smaller, above the first. Only when the video has them.",
            "Blocked words" => "Hides videos with a word or phrase in their title from Home, Subscriptions, search and suggestions.",
            "Hide AI channels (AiSList)" => "Leaves out channels on the community list of AI-made videos.",
            "Hide tab labels" => "Only the icons in the tab bar; the selected tab keeps its name.",
            "Link with TV code (after restart)" => "Lets the YouTube app on a phone play on this TV.",
            "Download quality" => "Up to 1080p plays on every LG TV. Larger files need more room and a TV that shows 4K.",
            "Save downloads on" => "A USB drive holds far more than the TV itself. Its downloads are there while the drive is plugged in.",
            "Download while watching" => "Switch this off if videos stop to load while something downloads.",
            "Free for downloads" => "The app always leaves 200 MB free on the drive.",
            "Problem report" => "A log to send along when something does not work.",
            _ => return None,
        },
        _ => return None,
    })
}

/// The chevron of a row that opens a page or a list, at the row's right end; returns its room.
fn chevron(p: Painter, right: f32, r: Rect, ink: [f32; 4]) -> f32 {
    let s = 26.0;
    // The glyph's stroke ends 15/24 of the box across: line it up with the switches' right edge.
    ui::icon::draw(p, ui::icon::Kind::Chevron, Rect::new(right - s * 16.2 / 24.0, r.y + (r.h - s) / 2.0, s, s), ink, false);
    30.0
}

/// A value right-aligned at `right`, at most half the row wide; returns the room it takes.
/// A row's value at the right, in at most half the row. One too long for that is cut with "…",
/// except on the focused row, where it glides back and forth to show all of it, as the titles
/// do (a long "Update failed: …" was unreadable).
#[allow(clippy::too_many_arguments)]
fn value(p: Painter, m: &dyn Measure, v: &str, right: f32, y: f32, row_w: f32, ink: [f32; 4], focused: bool) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let full = ui::text_width(m, v, TEXT, false);
    let w = full.min((row_w - 56.0) / 2.0);
    if focused && full > w {
        ui::glide(p, m, v, right - w, y, w, TEXT, ink, false, ui::GLIDE_SETTINGS_VALUE);
    } else {
        ui::text_cut(p, m, v, right, y, w, TEXT, ink, ui::ALIGN_RIGHT, false);
    }
    w
}

/// The version the package is released as (`pkg/appinfo.json`, the one place it is bumped).
fn update_text() -> String {
    use crate::i18n::tr;
    use crate::update::State;
    match crate::update::state() {
        State::Unknown => tr("Not checked yet").into(),
        State::Checking => tr("Checking\u{2026}").into(),
        State::UpToDate => tr("Up to date").into(),
        State::Available(r) => tr("Version {} available").replace("{}", &r.version),
        State::CheckFailed(e) => tr("Could not check: {}").replace("{}", &e),
        State::Downloading(Some(p)) => format!("{} {p}%", tr("Downloading\u{2026}")),
        State::Downloading(None) => tr("Downloading\u{2026}").into(),
        State::Installing => tr("Installing\u{2026} the app will close").into(),
        State::Installed => tr("Installed: open the app again").into(),
        State::InstallFailed(e) => tr("Update failed: {}").replace("{}", tr(&e)),
    }
}

fn app_version() -> &'static str {
    const INFO: &str = include_str!("../../pkg/appinfo.json");
    INFO.split("\"version\"")
        .nth(1)
        .and_then(|rest| rest.split('"').nth(1))
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn the_version_is_the_packages() {
        let v = super::app_version();
        assert!(v.split('.').count() == 3 && v.split('.').all(|n| n.parse::<u32>().is_ok()), "{v}");
        assert_ne!(v, "0.1.0");
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn the_search_row_heads_the_left_pane() {
        assert_eq!(slot_of_row(0), SEARCH);
        for c in 0..CATS.len() {
            assert_eq!(slot_of_row(row_of_slot(c)), c);
        }
        assert_eq!(row_of_slot(SEARCH), 0);
    }

    #[test]
    fn options_are_found_on_every_page_and_sub_page() {
        let s = Settings::default();
        let hits = find("speed", &s);
        assert!(hits.iter().any(|h| h.0 == SettingsPage::Playback && h.2 == "Default speed"), "{hits:?}");
        // A sub-page's option, with its row there, listed right after its category's.
        let hits = find("outro", &s);
        let pages: Vec<SettingsPage> = hits.iter().map(|h| h.0).collect();
        assert_eq!(pages, [SettingsPage::SponsorBlock, SettingsPage::Markers]);
        let (_, row, label) = hits[1];
        assert!(matches!(items(SettingsPage::Markers, &s)[row], Item::Opt(l, ..) if l == label));
        // Words in any order, capitals and accents ignored; nothing for a blank query.
        assert!(find("LIVE keep", &s).iter().any(|h| h.2 == "Keep up with live"));
        assert!(find("s\u{e9}ek st\u{e9}p", &s).iter().any(|h| h.2 == "Seek step"));
        assert!(find("  ", &s).is_empty());
        assert!(find("no option is called this", &s).is_empty());
        // The mini player's switch, only where the TV can place the picture (the simulator can).
        let hits = find("mini player", &s);
        assert_eq!(hits.iter().any(|h| h.0 == SettingsPage::Player && h.2 == "Mini player"), crate::mini::available(), "{hits:?}");
    }

    #[test]
    fn a_colour_button_can_be_given_the_mini_player() {
        let mut k = String::from("screen off");
        cycle_key(&mut k, 1, true);
        assert_eq!(k, "mini player");
        cycle_key(&mut k, 1, true);
        assert_eq!(k, "none");
        cycle_key(&mut k, -1, true);
        assert_eq!(k, "mini player");
        // Not where there is no mini player (the setting off, or a TV that cannot place it).
        let mut k = String::from("screen off");
        cycle_key(&mut k, 1, false);
        assert_eq!(k, "none");
        cycle_key(&mut k, -1, false);
        assert_eq!(k, "screen off");
        // One set so earlier moves on like any unknown value.
        let mut k = String::from("mini player");
        cycle_key(&mut k, 1, false);
        assert_eq!(k, "search");
    }

    #[test]
    fn ordering_the_tabs_here_leaves_the_pins_among_them_in_place() {
        let mut s = Settings { sections: ["home", "pin:UC1", "shorts", "library", "notifications"].map(String::from).to_vec(), ..Default::default() };
        Order::Tabs.step(&mut s, "library", -1);
        assert_eq!(s.sections, ["home", "pin:UC1", "library", "notifications", "shorts"]);
        // Hidden: the pin behind it stays.
        Order::Tabs.turn(&mut s, "home");
        assert_eq!(s.sections, ["pin:UC1", "library", "notifications", "shorts"]);
    }

    #[test]
    fn the_card_menu_page_lists_the_items_in_their_order() {
        let mut s = Settings::default();
        s.card_menu.swap(0, 1);
        let rows = items(SettingsPage::CardMenu, &s);
        assert_eq!(rows.len(), super::super::menu::CARD_ITEMS.len() + 1);
        assert!(matches!(rows[0], Item::CardItem(0)));
        assert_eq!(s.card_menu[0], "play_start");
        assert!(matches!(rows.last(), Some(Item::Reset("Reset the card menu", _))));
        // Moved by name and hidden / shown again.
        card_swap(&mut s, "play", "play_start");
        assert_eq!(s.card_menu[..2], ["play", "play_start"]);
        card_toggle(&mut s, "comments");
        assert_eq!(s.card_menu_hidden, ["comments"]);
        card_toggle(&mut s, "comments");
        assert!(s.card_menu_hidden.is_empty());
        // Still found by a settings search, on its page.
        let hits = find("card menu comments", &s);
        assert!(hits.iter().any(|h| h.0 == SettingsPage::CardMenu), "{hits:?}");
    }

    #[test]
    fn card_items_are_named_without_the_prefix() {
        assert_eq!(without_prefix("Kártyamenü: Összes lejátszása és keverés"), "Összes lejátszása és keverés");
        assert_eq!(without_prefix("Menu de la carte : S'abonner / se désabonner"), "S'abonner / se désabonner");
    }

    #[test]
    fn a_result_names_its_category() {
        assert_eq!(hit_place(SettingsPage::Playback), "Playback");
        assert_eq!(hit_place(SettingsPage::Markers), "SponsorBlock & DeArrow \u{203A} Colours on the seek bar");
    }

    #[test]
    fn a_long_list_reads_from_its_start_after_the_current_value() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Deutsch chosen: the walk from it wraps round; shown from the list's start (#76).
        let walked = v(&["Deutsch", "Español", "System", "English", "Čeština", "Dansk"]);
        assert_eq!(from_list_start(walked, "System"), v(&["Deutsch", "System", "English", "Čeština", "Dansk", "Español"]));
        let at_start = v(&["System", "English", "Deutsch"]);
        assert_eq!(from_list_start(at_start.clone(), "System"), at_start);
        assert_eq!(from_list_start(v(&["a", "b"]), "x"), v(&["a", "b"]), "no such start: as walked");
    }
}
