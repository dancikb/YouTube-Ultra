//! "Blocked words" (Settings > Content filters): videos with one of these words or phrases in
//! their title stay out of what YouTube picks and what is new (Home, the topics, Subscriptions,
//! channel groups, search results, the player's suggestions and its autoplay pick). What the
//! viewer kept or opened (playlists, the history, a channel's page) shows everything.
//!
//! Words are compared whole and in any case, so "war" does not hide "warm". Scripts written
//! without spaces between words (Chinese, Japanese, Thai) are looked for anywhere in the title.

use yt_core::model::{Item, ItemKind};

/// The blocked words, ready to compare.
#[derive(Clone, Debug, Default)]
pub struct Words(Vec<Entry>);

#[derive(Clone, Debug)]
struct Entry {
    text: String,
    /// Looked for anywhere, not as whole words.
    anywhere: bool,
}

/// `s` in lower case, its words (letters and digits) parted by single spaces, with one at each
/// end. An apostrophe inside a word is dropped ("don't" and "dont" are the same word); one after
/// a single letter parts two words ("l'élection").
fn plain(s: &str) -> String {
    let mut out = String::from(" ");
    for c in s.chars().flat_map(char::to_lowercase) {
        if is_part(c) {
            out.push(c);
        } else if !out.ends_with(' ') {
            let one_letter = out.chars().rev().nth(1) == Some(' ');
            if one_letter || !matches!(c, '\'' | '\u{2019}') {
                out.push(' ');
            }
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

/// A letter, a digit or a mark that belongs to the letter before it (accents, vowel signs).
fn is_part(c: char) -> bool {
    c.is_alphanumeric() || matches!(c as u32, 0x300..=0x36F | 0x900..=0xDFF | 0xE31..=0xE4E)
}

/// A letter of a script written without spaces between its words.
fn unspaced(c: char) -> bool {
    matches!(c as u32, 0xE00..=0xEFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF)
}

impl Words {
    pub fn new(list: &[String]) -> Words {
        Words(
            list.iter()
                .map(|w| plain(w))
                .filter(|w| !w.trim().is_empty())
                .map(|w| {
                    let anywhere = w.chars().any(unspaced);
                    Entry { text: if anywhere { w.trim().to_string() } else { w }, anywhere }
                })
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn in_title(&self, title: &str) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let t = plain(title);
        self.0.iter().any(|w| t.contains(if w.anywhere { w.text.trim() } else { &w.text }))
    }

    /// The card is left out: a video (or a list of them) with a blocked word in its title. A
    /// channel is not: its name is not a video's title.
    pub fn hide(&self, it: &Item) -> bool {
        it.kind != ItemKind::Channel && self.in_title(&it.title)
    }

    /// Worker: the player's suggestions and autoplay pick without them. The next video of a
    /// playlist stays: the viewer chose the playlist.
    pub fn clean_watch(&self, w: &mut yt_core::watch::WatchInfo) {
        if self.is_empty() {
            return;
        }
        // The pick's own card may have no title; the same video among the suggestions does.
        let blocked = w.autoplay_next.as_ref().is_some_and(|p| {
            !crate::ai_channels::in_playlist(p)
                && (self.hide(p) || w.suggestions.iter().flat_map(|s| s.items.iter()).any(|it| it.id == p.id && self.hide(it)))
        });
        w.suggestions.iter_mut().for_each(|s| s.items.retain(|it| !self.hide(it)));
        if blocked {
            crate::ai_channels::replace_pick(w);
        }
    }
}

/// Adds what was typed to the list: trimmed, once (in any case). False: it has no letter or digit,
/// or is there already.
pub fn add(list: &mut Vec<String>, typed: &str) -> bool {
    let new = plain(typed);
    if new.trim().is_empty() || list.iter().any(|w| plain(w) == new) {
        return false;
    }
    list.push(typed.split_whitespace().collect::<Vec<_>>().join(" "));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hides(words: &[&str], title: &str) -> bool {
        Words::new(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>()).in_title(title)
    }

    #[test]
    fn whole_words_in_any_case() {
        assert!(hides(&["war"], "The WAR begins"));
        assert!(hides(&["war"], "war"));
        assert!(hides(&["war"], "World-War: part 2"));
        assert!(!hides(&["war"], "Keeping warm in Warsaw"));
        assert!(hides(&["ÉLECTION"], "L'élection, minute par minute"));
        assert!(!hides(&["", "  ", "!?"], "Anything!?"));
        assert!(!hides(&[], "Anything"));
    }

    #[test]
    fn phrases_and_punctuation() {
        assert!(hides(&["you won't believe"], "You Won\u{2019}t BELIEVE this!"));
        assert!(hides(&["you wont believe"], "You won't believe this"));
        assert!(!hides(&["you won't believe"], "Believe it or not, you won't"));
        assert!(hides(&["GTA 6"], "GTA 6: trailer"));
        assert!(!hides(&["GTA 6"], "GTA 60 fps"));
    }

    #[test]
    fn scripts_without_spaces_are_found_inside() {
        assert!(hides(&["戦争"], "世界戦争の歴史"));
        assert!(hides(&["สงคราม"], "ประวัติศาสตร์สงครามโลก"));
        assert!(!hides(&["戦争"], "平和の歴史"));
    }

    #[test]
    fn a_word_is_listed_once() {
        let mut l = Vec::new();
        assert!(add(&mut l, "  Season   finale "));
        assert!(!add(&mut l, "season finale"));
        assert!(!add(&mut l, " ... "));
        assert_eq!(l, ["Season finale"]);
    }

    #[test]
    fn channels_stay_and_the_pick_is_replaced() {
        use yt_core::model::{Endpoint, Shelf};
        let w = Words::new(&["spoiler".to_string()]);
        assert!(!w.hide(&Item { kind: ItemKind::Channel, title: "Spoiler TV".into(), ..Default::default() }));
        let video = |id: &str, title: &str| Item {
            kind: ItemKind::Video,
            id: id.into(),
            title: title.into(),
            endpoint: Some(Endpoint::Watch { video_id: id.into(), playlist_id: None, params: None }),
            ..Default::default()
        };
        let mut info = yt_core::watch::WatchInfo {
            autoplay_next: Some(video("a", "")),
            suggestions: vec![Shelf { items: vec![video("a", "Big spoiler"), video("b", "Calm")], ..Default::default() }],
            ..Default::default()
        };
        w.clean_watch(&mut info);
        assert_eq!(info.suggestions[0].items.len(), 1);
        assert_eq!(info.autoplay_next.unwrap().id, "b");
    }
}
