//! A channel's videos in a chosen order.
//!
//! The TV client's channel page comes as shelves in YouTube's own mixed order (a "Live now" row,
//! a featured row, the popular uploads, ...), and it has no sorting. The web client's "Videos" tab
//! does: its chip bar offers newest / popular / oldest, and the chips are continuation tokens over
//! the same list, so they page on like any other list. This module asks the web client for that
//! list and hands back the parsed page; nothing here is used for playback. The same answers carry
//! the channel's header (its banner, picture and numbers), and the client's other tabs its live
//! streams, Shorts and playlists.

use crate::innertube::{Api, Client};
use crate::innertube::text;
use crate::model::{ChannelHeader, Endpoint, ItemKind, Page};
use anyhow::Result;
use serde_json::{json, Value};

/// The "Videos" tab's `params` (protobuf: `{2:"videos", 110:{1:{7:{}}}}`).
const VIDEOS_TAB: &str = "EgZ2aWRlb3PyBgQKAjoA";
/// The "Live" tab's `params` (protobuf: `{2:"streams", 110:{1:{15:{}}}}`): streams to come, live
/// now and past, in this order (#86).
const STREAMS_TAB: &str = "EgdzdHJlYW1z8gYECgJ6AA%3D%3D";
/// The "Shorts" tab's `params`.
const SHORTS_TAB: &str = "EgZzaG9ydHPyBgUKA5oBAA%3D%3D";
/// The "Playlists" tab's `params`.
const PLAYLISTS_TAB: &str = "EglwbGF5bGlzdHPyBgQKAkIA";
/// The channel's own search, whose words go beside it as `query`.
const SEARCH_TAB: &str = "EgZzZWFyY2jyBgQKAloA";

/// The order of a channel's videos, as its Videos tab's chips offer it, or another of its lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sort {
    Latest,
    Popular,
    Oldest,
    /// The channel's Live tab instead of its videos.
    Live,
    /// Its Shorts tab.
    Shorts,
    /// Its Playlists tab.
    Playlists,
}

impl Sort {
    pub const ALL: [Sort; 6] = [Sort::Latest, Sort::Popular, Sort::Oldest, Sort::Live, Sort::Shorts, Sort::Playlists];

    /// The value of this order in a page's address ("latest", "popular", "live"...).
    pub fn key(self) -> &'static str {
        match self {
            Sort::Latest => "latest",
            Sort::Popular => "popular",
            Sort::Oldest => "oldest",
            Sort::Live => "live",
            Sort::Shorts => "shorts",
            Sort::Playlists => "playlists",
        }
    }

    /// A list with a tab of its own: the tab's `params` and the end of its address.
    fn tab(self) -> Option<(&'static str, &'static str)> {
        match self {
            Sort::Live => Some((STREAMS_TAB, "/streams")),
            Sort::Shorts => Some((SHORTS_TAB, "/shorts")),
            Sort::Playlists => Some((PLAYLISTS_TAB, "/playlists")),
            Sort::Latest | Sort::Popular | Sort::Oldest => None,
        }
    }

    /// One of the orders of the channel's videos (not a list of its own).
    pub fn is_order(self) -> bool {
        self.tab().is_none()
    }

    pub fn from_key(k: &str) -> Option<Sort> {
        Sort::ALL.into_iter().find(|s| s.key() == k)
    }

    /// The sort's position in the Videos tab's chip bar (newest, popular, oldest).
    fn chip(self) -> usize {
        match self {
            Sort::Popular => 1,
            Sort::Oldest => 2,
            _ => 0,
        }
    }
}

/// One page of a channel's videos in `sort` order; `continuation` is the previous page's token.
pub fn page(api: &Api<'_>, channel_id: &str, sort: Sort, continuation: Option<&str>) -> Result<Page> {
    if let Some(c) = continuation {
        let mut out = crate::parse::page(&browse(api, json!({ "continuation": c }))?);
        if sort == Sort::Playlists {
            open_as_pages(&mut out);
        }
        return Ok(out);
    }
    if let Some((params, address)) = sort.tab() {
        let raw = browse(api, json!({ "browseId": channel_id, "params": params }))?;
        let mut out = with_header(&raw, channel_id);
        // A channel that never streamed has no Live tab: YouTube answers with its Home tab.
        if !on_tab(&raw, address) {
            out.shelves.clear();
            out.continuation = None;
        }
        if sort == Sort::Playlists {
            open_as_pages(&mut out);
        }
        return Ok(out);
    }
    let first_raw = browse(api, json!({ "browseId": channel_id, "params": VIDEOS_TAB }))?;
    let first = with_header(&first_raw, channel_id);
    if sort == Sort::Latest {
        return Ok(first);
    }
    // The sort's own page arrives as a continuation, without a header: the name comes from the
    // list's first page.
    // A channel with a few videos has no sorts: its videos as they are.
    let Some(token) = chip_token(&first_raw, sort.chip()) else { return Ok(first) };
    let mut out = crate::parse::page(&browse(api, json!({ "continuation": token }))?);
    if out.title.is_none() {
        out.title = first.title;
    }
    out.channel = first.channel;
    Ok(out)
}

/// The channel's header alone, for a page that does not come from the web client.
pub fn header_of(api: &Api<'_>, channel_id: &str) -> Result<Option<ChannelHeader>> {
    Ok(header(&browse(api, json!({ "browseId": channel_id, "params": VIDEOS_TAB }))?, channel_id))
}

fn with_header(raw: &Value, channel_id: &str) -> Page {
    Page { channel: header(raw, channel_id), ..crate::parse::page(raw) }
}

/// A playlist's card opens the playlist's page (the web's starts its first video), and says only
/// how many videos it has: its lines are links there ("Playlist", "View full playlist").
fn open_as_pages(page: &mut Page) {
    for i in page.shelves.iter_mut().flat_map(|s| s.items.iter_mut()).filter(|i| i.kind == ItemKind::Playlist && !i.id.is_empty()) {
        i.endpoint = Some(Endpoint::Browse { browse_id: format!("VL{}", i.id), params: None });
        i.lines.clear();
    }
}

/// The banner's width asked for: what the page draws it at.
const BANNER_W: u32 = 1792;
const AVATAR_W: u32 = 240;

/// The channel's header in a page of the web client; `None` where there is none (a continuation,
/// a channel that was closed).
fn header(resp: &Value, channel_id: &str) -> Option<ChannelHeader> {
    let h = &resp["header"]["pageHeaderRenderer"]["content"]["pageHeaderViewModel"];
    let meta = &resp["metadata"]["channelMetadataRenderer"];
    let title = &h["title"]["dynamicTextViewModel"]["text"];
    let name = text(title).or_else(|| text(&meta["title"])).filter(|t| !t.trim().is_empty())?;
    let verified = title["attachmentRuns"].as_array().into_iter().flatten().any(|r| {
        let sources = &r["element"]["type"]["imageType"]["image"]["sources"];
        sources.as_array().into_iter().flatten().any(|s| s["clientResource"]["imageName"].as_str().is_some_and(|n| n.starts_with("CHECK_CIRCLE")))
    });
    let rows = h["metadata"]["contentMetadataViewModel"]["metadataRows"].as_array();
    let parts = rows.into_iter().flatten().filter_map(|r| r["metadataParts"].as_array()).flatten().filter_map(|p| text(&p["text"]));
    let (handles, facts): (Vec<String>, Vec<String>) = parts.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).partition(|p| p.starts_with('@'));
    let largest = |sources: &Value| {
        let best = sources.as_array()?.iter().max_by_key(|t| t["width"].as_u64().unwrap_or(0))?;
        best["url"].as_str().map(str::to_string)
    };
    let avatar = largest(&h["image"]["decoratedAvatarViewModel"]["avatar"]["avatarViewModel"]["image"]["sources"]).or_else(|| largest(&meta["avatar"]["thumbnails"]));
    let tabs = resp["contents"]["twoColumnBrowseResultsRenderer"]["tabs"].as_array();
    let has = |address: &str| tabs.into_iter().flatten().any(|t| tab_address(&t["tabRenderer"]).ends_with(address));
    Some(ChannelHeader {
        id: channel_id.to_string(),
        name: name.trim().to_string(),
        verified,
        handle: handles.into_iter().next(),
        facts,
        // One line of it is shown.
        description: meta["description"].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect(),
        avatar: avatar.map(|u| sized(&u, 's', AVATAR_W)),
        banner: largest(&h["banner"]["imageBannerViewModel"]["image"]["sources"]).map(|u| sized(&u, 'w', BANNER_W)),
        lists: Sort::ALL.into_iter().filter(|s| s.tab().is_some_and(|(_, address)| has(address))).collect(),
    })
}

/// A picture of Google's image server at another size: its address ends "=s160-c-k-..." (`by` 's',
/// a square) or "=w2560-fcrop64=1,..." (`by` 'w'). Any other address as it is.
fn sized(url: &str, by: char, px: u32) -> String {
    let Some((head, rest)) = url.split_once(&format!("={by}")) else { return url.to_string() };
    let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if after.len() == rest.len() || !(after.is_empty() || after.starts_with('-')) {
        return url.to_string();
    }
    format!("{head}={by}{px}{after}")
}

/// The videos of a channel that match `query` (the search box of its web page), best match first.
pub fn search(api: &Api<'_>, channel_id: &str, query: &str, continuation: Option<&str>) -> Result<Page> {
    let body = match continuation {
        Some(c) => json!({ "continuation": c }),
        None => json!({ "browseId": channel_id, "params": SEARCH_TAB, "query": query }),
    };
    let mut out = with_header(&browse(api, body)?, channel_id);
    // Its playlists come among the videos; the page is for finding a video.
    out.shelves.iter_mut().for_each(|s| s.items.retain(|i| !matches!(i.kind, ItemKind::Playlist | ItemKind::Mix | ItemKind::Channel)));
    // As on the channel's other lists, its name is not on every card.
    for i in out.shelves.iter_mut().flat_map(|s| s.items.iter_mut()) {
        if i.lines.first() == i.channel.as_ref() {
            i.lines.remove(0);
        }
    }
    Ok(out)
}

/// The answer's open tab is the one asked for (told by its address: its name is in the request's
/// language).
fn on_tab(resp: &Value, address: &str) -> bool {
    let tabs = resp["contents"]["twoColumnBrowseResultsRenderer"]["tabs"].as_array();
    tabs.into_iter().flatten().map(|t| &t["tabRenderer"]).any(|t| t["selected"].as_bool() == Some(true) && tab_address(t).ends_with(address))
}

fn tab_address(tab: &Value) -> &str {
    tab["endpoint"]["commandMetadata"]["webCommandMetadata"]["url"].as_str().unwrap_or_default()
}

/// The channel id a YouTube feed tab's `params` names, when it names one: the Channels section's
/// cards browse `FEsubscriptions` with the channel's own tab, and the tab's protobuf carries the
/// channel id (the app otherwise never sees it).
pub fn channel_in_params(params: &str) -> Option<String> {
    let bytes = crate::comment_threads::decode_b64(params)?;
    let id = bytes.windows(24).find(|w| {
        w.starts_with(b"UC") && w[2..].iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
    })?;
    String::from_utf8(id.to_vec()).ok()
}

/// The web client's browse call; the lists are public, so no account goes with it.
fn browse(api: &Api<'_>, body: Value) -> Result<Value> {
    api.call(Client::Web, "browse", body, None)
}

/// The continuation token of the `index`th chip of the Videos tab's chip bar.
fn chip_token(resp: &Value, index: usize) -> Option<String> {
    let mut chips = Vec::new();
    collect_chips(resp, &mut chips);
    let chip = chips.get(index)?;
    chip["tapCommand"]["innertubeCommand"]["continuationCommand"]["token"].as_str().map(str::to_string)
}

fn collect_chips<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    if out.len() > 4 {
        return;
    }
    match v {
        Value::Object(m) => {
            if let Some(c) = m.get("chipViewModel") {
                out.push(c);
                return;
            }
            for (k, x) in m {
                if k != "frameworkUpdates" && k != "responseContext" {
                    collect_chips(x, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect_chips(x, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sort_names_are_the_feed_keys() {
        for s in Sort::ALL {
            assert_eq!(Sort::from_key(s.key()), Some(s));
        }
        assert_eq!(Sort::from_key("nope"), None);
    }

    #[test]
    fn a_channels_feed_tab_params_name_the_channel() {
        // The Channels section's card for "shiey", as the TV client returned it.
        assert_eq!(
            channel_in_params("igMaChhVQ1pCSTZQZzI2NVJ5UVoxTDhweGJuUUE%3D").as_deref(),
            Some("UCZBI6Pg265RyQZ1L8pxbnQA")
        );
        assert_eq!(channel_in_params("EgZ2aWRlb3PyBgQKAjoA"), None);
    }

    #[test]
    fn a_channel_without_a_live_tab_is_told_by_the_tab_that_opened() {
        let resp = |open: &str| {
            let tab = |name: &str| json!({"tabRenderer": {"title": "x", "selected": name == open,
                "endpoint": {"commandMetadata": {"webCommandMetadata": {"url": format!("/@NASA/{name}")}}}}});
            json!({"contents": {"twoColumnBrowseResultsRenderer": {"tabs": [tab("featured"), tab("videos"), tab("streams"), {"expandableTabRenderer": {}}]}}})
        };
        assert!(on_tab(&resp("streams"), "/streams"));
        assert!(!on_tab(&resp("featured"), "/streams"));
        assert!(!on_tab(&json!({}), "/streams"));
    }

    #[test]
    fn the_header_has_what_the_channel_shows() {
        let part = |t: &str| json!({"text": {"content": t}});
        let tab = |name: &str| json!({"tabRenderer": {"endpoint": {"commandMetadata": {"webCommandMetadata": {"url": format!("/@veritasium/{name}")}}}}});
        let resp = json!({
            "header": {"pageHeaderRenderer": {"content": {"pageHeaderViewModel": {
                "title": {"dynamicTextViewModel": {"text": {"content": "Veritasium", "attachmentRuns": [
                    {"element": {"type": {"imageType": {"image": {"sources": [{"clientResource": {"imageName": "CHECK_CIRCLE_FILLED"}}]}}}}}]}}},
                "image": {"decoratedAvatarViewModel": {"avatar": {"avatarViewModel": {"image": {"sources": [
                    {"url": "https://yt3/a=s72-c-k-rj", "width": 72}, {"url": "https://yt3/a=s160-c-k-rj", "width": 160}]}}}}},
                "metadata": {"contentMetadataViewModel": {"metadataRows": [
                    {"metadataParts": [part("@veritasium")]}, {"metadataParts": [part("21.5M subscribers"), part("560 videos")]}]}},
                "banner": {"imageBannerViewModel": {"image": {"sources": [{"url": "https://yt3/b=w2560-fcrop64=1,00005a57ffffa5a8-k", "width": 2560}]}}}
            }}}},
            "metadata": {"channelMetadataRenderer": {"title": "Veritasium", "description": "An element\n\nof truth"}},
            "contents": {"twoColumnBrowseResultsRenderer": {"tabs": [tab("featured"), tab("videos"), tab("shorts"), tab("playlists"), tab("posts")]}}
        });
        let h = header(&resp, "UCx").unwrap();
        assert_eq!((h.id.as_str(), h.name.as_str(), h.verified, h.handle.as_deref()), ("UCx", "Veritasium", true, Some("@veritasium")));
        assert_eq!(h.facts, ["21.5M subscribers", "560 videos"]);
        assert_eq!(h.description, "An element of truth");
        assert_eq!(h.avatar.as_deref(), Some("https://yt3/a=s240-c-k-rj"));
        assert_eq!(h.banner.as_deref(), Some("https://yt3/b=w1792-fcrop64=1,00005a57ffffa5a8-k"));
        assert_eq!(h.lists, [Sort::Shorts, Sort::Playlists]);
        // A further page of a list has none.
        assert_eq!(header(&json!({"onResponseReceivedActions": []}), "UCx"), None);
    }

    #[test]
    fn a_picture_is_asked_for_at_its_size() {
        assert_eq!(sized("https://yt3/x=s160-c", 's', 240), "https://yt3/x=s240-c");
        assert_eq!(sized("https://yt3/x=s160", 's', 240), "https://yt3/x=s240");
        for other in ["https://yt3/x", "https://i.ytimg.com/a.jpg?v=small", "demo:face/1"] {
            assert_eq!(sized(other, 's', 240), other);
        }
    }

    /// Live: a channel with everything (2026-12).
    #[test]
    #[ignore]
    fn live_a_channels_header_shorts_and_playlists() {
        let http = crate::net::builder().timeout(std::time::Duration::from_secs(30)).build().unwrap();
        let cfg = crate::bootstrap::fetch(&http).unwrap();
        let api = Api { http: &http, cfg: &cfg };
        let ch = "UCHnyfMqiRRG1u-2MsSQLbXA";
        for sort in [Sort::Latest, Sort::Popular, Sort::Shorts, Sort::Playlists] {
            let p = page(&api, ch, sort, None).unwrap();
            let h = p.channel.clone().unwrap();
            assert_eq!((h.name.as_str(), h.verified, h.facts.len()), ("Veritasium", true, 2), "{sort:?}");
            assert!(h.avatar.is_some() && h.banner.is_some());
            assert_eq!(h.lists, [Sort::Shorts, Sort::Playlists]);
            let kind = match sort {
                Sort::Shorts => ItemKind::Short,
                Sort::Playlists => ItemKind::Playlist,
                _ => ItemKind::Video,
            };
            let items: Vec<_> = p.shelves.iter().flat_map(|s| &s.items).collect();
            assert!(items.len() > 10 && items.iter().filter(|i| i.kind == kind).count() * 2 > items.len(), "{sort:?}: {}", items.len());
            assert!(items.iter().all(|i| !i.title.is_empty() && i.thumbnail.is_some() && i.endpoint.is_some()));
            println!("{sort:?}: {} | {:?} | {:?}", items[0].title, items[0].lines, items[0].badge);
            // (Its few playlists are one page: NASA has more.)
            let ch = if sort == Sort::Playlists { "UCLA_DiR1FfKNvjuUpBHmylQ" } else { ch };
            let first = page(&api, ch, sort, None).unwrap();
            let more = page(&api, ch, sort, first.continuation.as_deref()).unwrap();
            assert!(more.item_count() > 0, "{sort:?}: a second page");
            assert!(sort != Sort::Playlists || more.shelves[0].items.iter().all(|i| matches!(&i.endpoint, Some(Endpoint::Browse { browse_id, .. }) if browse_id.starts_with("VL"))));
        }
    }

    /// Live: NASA streams all the time; Veritasium has no Live tab (2026-12).
    #[test]
    #[ignore]
    fn live_a_channels_streams() {
        let http = crate::net::builder().timeout(std::time::Duration::from_secs(30)).build().unwrap();
        let cfg = crate::bootstrap::fetch(&http).unwrap();
        let api = Api { http: &http, cfg: &cfg };
        let p = page(&api, "UCLA_DiR1FfKNvjuUpBHmylQ", Sort::Live, None).unwrap();
        let items: Vec<_> = p.shelves.iter().flat_map(|s| &s.items).collect();
        assert!(items.iter().any(|i| i.kind == crate::model::ItemKind::Live), "a stream live now");
        assert!(items.iter().any(|i| i.lines.iter().any(|l| crate::search_filters::was_streamed(l))), "a past stream");
        let more = page(&api, "UCLA_DiR1FfKNvjuUpBHmylQ", Sort::Live, p.continuation.as_deref()).unwrap();
        assert!(more.item_count() > 0, "a second page");
        let none = page(&api, "UCHnyfMqiRRG1u-2MsSQLbXA", Sort::Live, None).unwrap();
        assert_eq!((none.item_count(), none.title.as_deref()), (0, Some("Veritasium")));
    }

    /// Live: Veritasium's videos about light.
    #[test]
    #[ignore]
    fn live_a_channel_is_searched() {
        let http = crate::net::builder().timeout(std::time::Duration::from_secs(30)).build().unwrap();
        let cfg = crate::bootstrap::fetch(&http).unwrap();
        let api = Api { http: &http, cfg: &cfg };
        let ch = "UCHnyfMqiRRG1u-2MsSQLbXA";
        let p = search(&api, ch, "speed of light", None).unwrap();
        let items: Vec<_> = p.shelves.iter().flat_map(|s| &s.items).collect();
        assert_eq!(p.title.as_deref(), Some("Veritasium"));
        assert!(items.len() > 5, "{} videos", items.len());
        assert!(items.iter().any(|i| i.title.to_lowercase().contains("light")));
        for i in items.iter().take(3) {
            println!("{} | {} | {:?} | {:?} | {:?}", i.id, i.title, i.lines, i.badge, i.channel);
        }
        let more = search(&api, ch, "speed of light", p.continuation.as_deref()).unwrap();
        assert!(more.item_count() > 0, "a second page");
        assert_ne!(more.shelves[0].items[0].id, items[0].id);
        assert_eq!(search(&api, ch, "zzqxjkvw nothing", None).unwrap().item_count(), 0);
    }

    #[test]
    fn the_chip_tokens_are_taken_in_order() {
        let resp = json!({
            "content": { "chipBarViewModel": { "chips": [
                { "chipViewModel": { "text": "Latest", "tapCommand": { "innertubeCommand": { "continuationCommand": { "token": "NEWEST" } } } } },
                { "chipViewModel": { "text": "Popular", "tapCommand": { "innertubeCommand": { "continuationCommand": { "token": "POPULAR" } } } } },
                { "chipViewModel": { "text": "Oldest", "tapCommand": { "innertubeCommand": { "continuationCommand": { "token": "OLDEST" } } } } },
            ] } }
        });
        assert_eq!(chip_token(&resp, 0).as_deref(), Some("NEWEST"));
        assert_eq!(chip_token(&resp, 1).as_deref(), Some("POPULAR"));
        assert_eq!(chip_token(&resp, 2).as_deref(), Some("OLDEST"));
        assert_eq!(chip_token(&resp, 3), None);
    }

    /// Live: NASA's channel in the three orders, and one more page (the web client's tokens).
    #[test]
    #[ignore]
    fn live_a_channels_videos_in_three_orders() {
        let http = crate::net::builder().timeout(std::time::Duration::from_secs(30)).build().unwrap();
        let cfg = crate::bootstrap::fetch(&http).unwrap();
        let api = Api { http: &http, cfg: &cfg };
        let first = |sort| {
            let p = page(&api, "UCLA_DiR1FfKNvjuUpBHmylQ", sort, None).unwrap();
            let id = p.shelves.first().and_then(|s| s.items.first()).map(|i| i.id.clone()).unwrap_or_default();
            (id, p.continuation, p.title)
        };
        let (latest, next, title) = first(Sort::Latest);
        let (popular, _, _) = first(Sort::Popular);
        let (oldest, _, _) = first(Sort::Oldest);
        assert_eq!(title.as_deref(), Some("NASA"), "the channel's name comes with the list's first page");
        assert!(!latest.is_empty() && !popular.is_empty() && !oldest.is_empty());
        assert_ne!(latest, popular);
        assert_ne!(popular, oldest);
        let more = page(&api, "UCLA_DiR1FfKNvjuUpBHmylQ", Sort::Latest, next.as_deref()).expect("a second page");
        assert!(!more.shelves.is_empty());
    }
}
