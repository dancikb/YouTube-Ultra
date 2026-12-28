//! "Approved channels only" (Settings > Accounts & child mode): in child mode, only the videos of the
//! channels on the list can be found and played. Home is their newest videos.
//!
//! The list decides twice. What the pages, suggestions and the autoplay pick show is filtered by
//! the channel their cards name, and a card that names none is left out. What plays is checked
//! once YouTube says whose video it is, so nothing started another way (a phone, a link, the
//! queue, a playlist) gets past it.

use crate::settings::Settings;
use std::sync::Mutex;
use yt_core::channel_groups::ChannelRef;
use yt_core::model::{Endpoint, Item, ItemKind, Page, Tab};

/// Why a video does not play (as a refusal of YouTube's is told: `screens::player::refusal_text`).
pub const REFUSED: &str = "channel not approved";

/// The list in force, for the workers (None: every channel).
static IN_FORCE: Mutex<Option<Vec<ChannelRef>>> = Mutex::new(None);

/// What child mode leaves of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Child {
    Off,
    /// No search, no comments.
    On,
    /// The approved channels too.
    Approved,
}

pub fn child(s: &Settings) -> Child {
    match (s.child_mode, s.approved_only) {
        (false, _) => Child::Off,
        (true, false) => Child::On,
        (true, true) => Child::Approved,
    }
}

/// Only approved channels, now.
pub fn on(s: &Settings) -> bool {
    child(s) == Child::Approved
}

pub fn contains(list: &[ChannelRef], id: &str) -> bool {
    !id.is_empty() && list.iter().any(|c| c.id == id)
}

/// Puts a channel on the list or takes it off.
pub fn set(list: &mut Vec<ChannelRef>, c: ChannelRef, approve: bool) {
    list.retain(|x| x.id != c.id);
    if approve && c.id.starts_with("UC") {
        list.push(c);
        list.sort_by_cached_key(|c| c.title.to_lowercase());
    }
}

/// The settings were read or changed: what the workers go by. True: it is not what it was.
pub fn sync(s: &Settings) -> bool {
    let now = on(s).then(|| s.approved_channels.clone());
    let mut kept = IN_FORCE.lock().unwrap_or_else(|e| e.into_inner());
    let changed = *kept != now;
    *kept = now;
    changed
}

/// Worker: the list, when only its channels are allowed.
pub fn in_force() -> Option<Vec<ChannelRef>> {
    IN_FORCE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Worker: an error for a video of any other channel, or of one YouTube did not name.
pub fn check(channel_id: &str) -> anyhow::Result<()> {
    match in_force() {
        Some(list) if !contains(&list, channel_id) => anyhow::bail!(REFUSED),
        _ => Ok(()),
    }
}

/// The card can stay. `page`: the channel whose page it is on, which its own cards often do not
/// name again.
pub fn allows(list: &[ChannelRef], it: &Item, page: Option<&str>) -> bool {
    let id = match &it.endpoint {
        Some(Endpoint::Browse { browse_id, .. }) if it.kind == ItemKind::Channel || browse_id.starts_with("UC") => Some(browse_id.as_str()),
        _ => it.channel_id.as_deref().or(page),
    };
    id.is_some_and(|id| contains(list, id))
}

/// Worker: the player's suggestions and autoplay pick, from approved channels only.
pub fn clean_watch(list: &[ChannelRef], w: &mut yt_core::watch::WatchInfo) {
    w.suggestions.iter_mut().for_each(|s| s.items.retain(|it| allows(list, it, None)));
    // The pick itself names no channel; the same video among the suggestions does. The next
    // video of a playlist stays (the player asks again whose it is).
    let known = |id: &str| w.suggestions.iter().flat_map(|s| s.items.iter()).any(|it| it.id == id);
    if w.autoplay_next.as_ref().is_some_and(|p| !crate::ai_channels::in_playlist(p) && !known(&p.id)) {
        crate::ai_channels::replace_pick(w);
    }
}

/// The Channels page: the approved ones.
pub fn channels_page(list: &[ChannelRef]) -> Page {
    let tabs = list
        .iter()
        .map(|c| Tab {
            title: if c.title.trim().is_empty() { c.id.clone() } else { c.title.clone() },
            thumbnail: c.icon.clone(),
            selected: false,
            endpoint: Some(Endpoint::Browse { browse_id: c.id.clone(), params: None }),
        })
        .collect();
    Page { tabs, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(id: &str, title: &str) -> ChannelRef {
        ChannelRef { id: id.into(), title: title.into(), icon: None }
    }

    fn video(id: &str, channel: Option<&str>) -> Item {
        Item {
            kind: ItemKind::Video,
            id: id.into(),
            title: id.into(),
            channel_id: channel.map(Into::into),
            endpoint: Some(Endpoint::Watch { video_id: id.into(), playlist_id: None, params: None }),
            ..Default::default()
        }
    }

    #[test]
    fn only_with_child_mode() {
        let mut s = Settings { approved_only: true, ..Default::default() };
        assert!(!on(&s));
        s.child_mode = true;
        assert!(on(&s));
        s.approved_only = false;
        assert_eq!(child(&s), Child::On);
    }

    #[test]
    fn the_list_has_each_channel_once() {
        let mut l = Vec::new();
        set(&mut l, ch("UC2", "zebra"), true);
        set(&mut l, ch("UC1", "Apple"), true);
        set(&mut l, ch("UC2", "Zebra TV"), true);
        assert_eq!(l.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Apple", "Zebra TV"]);
        set(&mut l, ch("@handle", "no id"), true);
        assert_eq!(l.len(), 2, "a channel is known by its id");
        set(&mut l, ch("UC1", ""), false);
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn a_card_without_a_channel_is_left_out() {
        let l = [ch("UC1", "One")];
        assert!(allows(&l, &video("a", Some("UC1")), None));
        assert!(!allows(&l, &video("a", Some("UC2")), None));
        assert!(!allows(&l, &video("a", None), None));
        assert!(!allows(&l, &video("a", Some("")), None));
        // On an approved channel's page its videos name no channel; other channels' do.
        assert!(allows(&l, &video("a", None), Some("UC1")));
        assert!(!allows(&l, &video("a", Some("UC2")), Some("UC1")));
        assert!(!allows(&l, &video("a", None), Some("UC2")));
        let mut card = Item { kind: ItemKind::Channel, endpoint: Some(Endpoint::Browse { browse_id: "UC1".into(), params: None }), ..Default::default() };
        assert!(allows(&l, &card, None));
        card.endpoint = Some(Endpoint::Browse { browse_id: "UC2".into(), params: None });
        assert!(!allows(&l, &card, Some("UC1")));
    }

    #[test]
    fn autoplay_goes_on_with_an_approved_channel() {
        let l = [ch("UC1", "One")];
        let mut w = yt_core::watch::WatchInfo {
            video_id: "now".into(),
            suggestions: vec![yt_core::model::Shelf { items: vec![video("a", Some("UC2")), video("b", Some("UC1"))], ..Default::default() }],
            autoplay_next: Some(video("a", None)),
            ..Default::default()
        };
        clean_watch(&l, &mut w);
        assert_eq!(w.suggestions[0].items.len(), 1);
        assert_eq!(w.autoplay_next.clone().unwrap().id, "b");
        clean_watch(&[], &mut w);
        assert!(w.autoplay_next.is_none(), "nothing plays next");
    }
}
