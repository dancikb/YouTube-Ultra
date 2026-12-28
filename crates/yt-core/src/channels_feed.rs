//! The videos of a few chosen channels as one endless list, newest first (Home with "Approved
//! channels only").
//!
//! It starts with the channels' RSS feeds, which are quick and dated to the second but end after
//! 15 videos each. The channels' Videos tabs take over from there. They cannot be merged exactly
//! (each comes a page at a time, dated "3 weeks ago"), so every further page asks the channels
//! whose lists have come the least far back in time, and the ages stay close to in order.

use crate::channel_groups::{self, ChannelFeed, ChannelRef, FeedCache};
use crate::model::{Item, ItemKind, Page, Shelf};
use crate::search_filters::age_secs;
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Channels asked for one page.
const CHANNELS_PER_PAGE: usize = 4;

/// What the list's continuation tokens start with; YouTube's own never do.
const TOKEN: &str = "channels-feed:";

/// Where a channel's list goes on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Cursor {
    id: String,
    name: String,
    /// None: from its newest video.
    token: Option<String>,
    /// The age of the oldest video so far, in seconds.
    reached: u64,
}

pub fn is_token(continuation: &str) -> bool {
    continuation.starts_with(TOKEN)
}

/// A page of the videos of `channels`; `continuation` is the previous page's. `videos` loads a
/// page of a channel's Videos tab (channel id, that list's continuation). Fails only when nothing
/// at all could be loaded.
pub fn page(
    http: &reqwest::blocking::Client,
    channels: &[ChannelRef],
    continuation: Option<&str>,
    videos: impl Fn(&str, Option<&str>) -> Result<Page>,
) -> Result<Page> {
    if let Some(c) = continuation.and_then(|c| c.strip_prefix(TOKEN)) {
        let mut cursors: Vec<Cursor> = serde_json::from_str(c)?;
        // One taken off the list since.
        cursors.retain(|c| channels.iter().any(|x| x.id == c.id));
        return next(cursors, Vec::new(), None, videos);
    }
    let ids: Vec<String> = channels.iter().map(|c| c.id.clone()).collect();
    let mut feeds = Vec::new();
    let mut failed = None;
    for (_, r) in channel_groups::fetch_feeds(http, &ids, FeedCache::global()) {
        match r {
            Ok(f) => feeds.push(f),
            Err(e) => failed = Some(e),
        }
    }
    first(channels, feeds.iter().map(|f| f.as_ref()), failed, crate::fsutil::now_secs(), videos)
}

/// The first page. A few channels' feeds alone would leave it nearly empty: the first page of
/// their lists comes with them.
fn first<'a>(
    channels: &[ChannelRef],
    feeds: impl IntoIterator<Item = &'a ChannelFeed>,
    failed: Option<anyhow::Error>,
    now: u64,
    videos: impl Fn(&str, Option<&str>) -> Result<Page>,
) -> Result<Page> {
    let cursors: Vec<Cursor> = channels.iter().map(|c| Cursor { id: c.id.clone(), name: c.title.clone(), token: None, reached: 0 }).collect();
    let items: Vec<Item> = channel_groups::merge_feeds("", feeds, now).shelves.into_iter().flat_map(|s| s.items).collect();
    if channels.len() > CHANNELS_PER_PAGE && !items.is_empty() {
        return Ok(as_page(items, &cursors));
    }
    next(cursors, items, failed, videos)
}

/// The next page of the lists that are the least far back, with `items` (the feeds') among it.
fn next(mut cursors: Vec<Cursor>, mut items: Vec<Item>, mut failed: Option<anyhow::Error>, videos: impl Fn(&str, Option<&str>) -> Result<Page>) -> Result<Page> {
    cursors.sort_by_key(|c| c.reached);
    let later = cursors.split_off(cursors.len().min(CHANNELS_PER_PAGE));
    let mut left = Vec::new();
    let mut loaded = false;
    for mut c in cursors {
        let page = match videos(&c.id, c.token.as_deref()) {
            Ok(p) => p,
            // The others go on without it.
            Err(e) => {
                failed = Some(e);
                continue;
            }
        };
        loaded = true;
        for it in page.shelves.into_iter().flat_map(|s| s.items) {
            if !matches!(it.kind, ItemKind::Video | ItemKind::Live) {
                continue;
            }
            let it = named(it, &c);
            c.reached = c.reached.max(age_secs(&it.lines).unwrap_or(0));
            // A list's card says more than the feed's (its length).
            match items.iter_mut().find(|x| x.id == it.id) {
                Some(x) => *x = it,
                None => items.push(it),
            }
        }
        if page.continuation.is_some() {
            c.token = page.continuation;
            left.push(c);
        }
    }
    if let (false, true, Some(e)) = (loaded, items.is_empty(), failed) {
        return Err(e.context("no channel's videos could be loaded"));
    }
    left.extend(later);
    // (Cards without an age are streams and premieres to come.)
    items.sort_by_key(|it| age_secs(&it.lines).unwrap_or(0));
    Ok(as_page(items, &left))
}

/// A card of a channel's own list, which does not say whose it is: its first line is the views,
/// which the parser takes for the name.
fn named(mut it: Item, c: &Cursor) -> Item {
    if it.channel_id.is_some() {
        return it;
    }
    it.channel_id = Some(c.id.clone());
    if it.lines.len() > 1 && it.channel.is_some() && it.lines.first() == it.channel.as_ref() {
        it.lines.remove(0);
    }
    it.channel = Some(c.name.clone()).filter(|n| !n.is_empty());
    it.lines.splice(0..0, it.channel.clone());
    it
}

fn as_page(items: Vec<Item>, left: &[Cursor]) -> Page {
    let continuation = if left.is_empty() { None } else { serde_json::to_string(left).ok().map(|j| format!("{TOKEN}{j}")) };
    let shelves = if items.is_empty() { Vec::new() } else { vec![Shelf { items, ..Default::default() }] };
    Page { shelves, continuation, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel_groups::FeedEntry;
    use std::cell::RefCell;

    const NOW: u64 = 1_800_000_000;
    const DAY: u64 = 86_400;

    fn ch(id: &str) -> ChannelRef {
        ChannelRef { id: id.into(), title: format!("Channel {id}"), icon: None }
    }

    fn video(id: &str, days: u64) -> Item {
        Item { kind: ItemKind::Video, id: id.into(), channel: Some("5 views".into()), lines: vec!["5 views".into(), format!("5 views \u{2022} {days} days ago")], badge: Some("12:34".into()), ..Default::default() }
    }

    fn list(items: Vec<Item>, continuation: Option<&str>) -> Page {
        Page { shelves: vec![Shelf { items, ..Default::default() }], continuation: continuation.map(Into::into), ..Default::default() }
    }

    fn feed(channel: &str, videos: &[(&str, u64)]) -> ChannelFeed {
        let entries = videos.iter().map(|(id, days)| FeedEntry { video_id: id.to_string(), channel_id: channel.into(), published: NOW - days * DAY, ..Default::default() });
        ChannelFeed { channel_id: channel.into(), title: channel.into(), entries: entries.collect() }
    }

    fn ids(p: &Page) -> Vec<&str> {
        p.shelves.iter().flat_map(|s| &s.items).map(|i| i.id.as_str()).collect()
    }

    fn cursors(p: &Page) -> Vec<Cursor> {
        serde_json::from_str(p.continuation.as_deref().unwrap().strip_prefix(TOKEN).unwrap()).unwrap()
    }

    #[test]
    fn one_channel_goes_on_past_its_feed() {
        let http = reqwest::blocking::Client::new();
        let videos = |id: &str, c: Option<&str>| {
            assert_eq!(id, "UC1");
            Ok(match c {
                None => list(vec![video("a", 1), video("b", 2), video("c", 5)], Some("T2")),
                Some("T2") => list(vec![video("d", 6)], None),
                _ => panic!("no such page"),
            })
        };
        let f = feed("UC1", &[("a", 1), ("short", 3)]);
        let p = first(&[ch("UC1")], [&f], None, NOW, videos).unwrap();
        assert_eq!(ids(&p), ["a", "b", "short", "c"]);
        let a = &p.shelves[0].items[0];
        assert_eq!(a.badge.as_deref(), Some("12:34"), "the list's card, with its length");
        assert_eq!((a.channel_id.as_deref(), a.channel.as_deref()), (Some("UC1"), Some("Channel UC1")));
        assert_eq!(a.lines, ["Channel UC1", "5 views \u{2022} 1 days ago"]);
        let more = p.continuation.unwrap();
        assert!(is_token(&more));
        let p = page(&http, &[ch("UC1")], Some(&more), videos).unwrap();
        assert_eq!((ids(&p), p.continuation.is_none()), (vec!["d"], true));
        let p = page(&http, &[ch("UC2")], Some(&more), videos).unwrap();
        assert_eq!((p.item_count(), p.continuation), (0, None), "taken off the list since");
    }

    #[test]
    fn the_lists_least_far_back_go_on_first() {
        let asked = RefCell::new(Vec::new());
        let videos = |id: &str, _: Option<&str>| {
            asked.borrow_mut().push(id.to_string());
            // UC0 posts every day, UC5 hardly ever.
            let n: u64 = id[2..].parse().unwrap();
            Ok(list(vec![video(id, 1 + n * 10)], Some("more")))
        };
        let all: Vec<ChannelRef> = (0..6).map(|n| ch(&format!("UC{n}"))).collect();
        let f = feed("UC0", &[("a", 1)]);
        let p = first(&all, [&f], None, NOW, videos).unwrap();
        assert_eq!((ids(&p), asked.borrow().len()), (vec!["a"], 0), "many channels: their feeds are enough to start");
        let p = next(cursors(&p), Vec::new(), None, videos).unwrap();
        assert_eq!(ids(&p), ["UC0", "UC1", "UC2", "UC3"]);
        asked.borrow_mut().clear();
        next(cursors(&p), Vec::new(), None, videos).unwrap();
        assert_eq!(*asked.borrow(), ["UC4", "UC5", "UC0", "UC1"]);
    }

    #[test]
    fn a_failed_channel_does_not_take_the_others_along() {
        let videos = |id: &str, _: Option<&str>| if id == "UC1" { anyhow::bail!("gone") } else { Ok(list(vec![video("b", 1)], None)) };
        let p = first(&[ch("UC1"), ch("UC2")], [], None, NOW, videos).unwrap();
        assert_eq!((ids(&p), p.continuation.is_none()), (vec!["b"], true));
        assert!(first(&[ch("UC1")], [], None, NOW, videos).is_err());
        let f = feed("UC1", &[("a", 1)]);
        assert_eq!(ids(&first(&[ch("UC1")], [&f], None, NOW, videos).unwrap()), ["a"], "its feed alone");
        assert_eq!(first(&[], [], None, NOW, videos).unwrap().item_count(), 0, "no channels");
    }

    /// Live: a single channel's list goes on, in order.
    #[test]
    #[ignore]
    fn live_one_channel() {
        let http = crate::net::builder().timeout(std::time::Duration::from_secs(30)).build().unwrap();
        let cfg = crate::bootstrap::fetch(&http).unwrap();
        let api = crate::innertube::Api { http: &http, cfg: &cfg };
        let list = [ChannelRef { id: "UCHnyfMqiRRG1u-2MsSQLbXA".into(), title: "Veritasium".into(), icon: None }];
        let videos = |id: &str, c: Option<&str>| crate::channel_videos::page(&api, id, crate::channel_videos::Sort::Latest, c);
        let mut token = None;
        for n in 0..3 {
            let p = page(&http, &list, token.as_deref(), videos).unwrap();
            println!("page {n}: {} cards", p.item_count());
            for i in p.shelves[0].items.iter().take(4) {
                println!("  {:?} {} | {} | {:?} | {:?}", i.kind, i.id, i.title, i.lines, i.badge);
            }
            assert!(p.item_count() >= 20);
            token = p.continuation;
        }
    }
}
