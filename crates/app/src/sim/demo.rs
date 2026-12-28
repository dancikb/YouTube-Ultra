//! Demo content for the simulator (`YTNATIVE_SIM_DEMO=1`): invented videos, pictures drawn here and a
//! made-up account, so every screen can be opened and tested without YouTube or a sign-in.

use crate::player::{Extras, Phase, Status};
use crate::store::{AccountRow, FeedKey, Section, Store};
use std::sync::{Arc, OnceLock};
use yt_core::model::{Endpoint, Item, ItemKind, Page, Shelf, Tab};

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("YTNATIVE_SIM_DEMO").is_some_and(|v| v != "0"))
}

const CHANNELS: [&str; 10] = [
    "Harbour Kitchen", "Second Unit Films", "North Ridge Cycling", "Tiny Orchestra", "Field Notes", "Bench Power", "Lumen Lab", "Slow Travel Radio", "Pixel Foundry", "Garden State",
];
const TITLES: [&str; 24] = [
    "I baked the same loaf 30 times to find the one step that matters",
    "Shooting a short film with one lens and no crew",
    "Riding the coast road before the storm closes it",
    "A string quartet learns drum and bass in a day",
    "The river that changed direction",
    "Rebuilding a 1970s amplifier from a box of parts",
    "Why this lamp flickers on camera but not to your eye",
    "Twelve hours on the sleeper train to Lisbon",
    "Making a game in a weekend with one button",
    "What grows in a north-facing garden",
    "Weeknight noodles, four ways",
    "How film editors hide a cut",
    "The climb everyone gets wrong",
    "Live from the rehearsal room",
    "Counting owls after midnight",
    "Is an active speaker worth it?",
    "Colour, explained with one candle",
    "A quiet morning in Matera",
    "Pixel art lighting from scratch",
    "Pruning roses without fear",
    "The knife skills nobody shows you",
    "Editing dialogue that breathes",
    "Winter tyres versus common sense",
    "One melody, seven instruments",
];

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn video(n: usize) -> Item {
    let ch = CHANNELS[(n * 7 + n / 10) % CHANNELS.len()];
    let secs = 95 + (n * 387) % 3300;
    let views = ["12K", "1.4M", "386K", "58K", "2.1M", "940K"][n % 6];
    let age = ["3 hours ago", "yesterday", "4 days ago", "2 weeks ago", "5 months ago", "1 year ago"][(n / 2) % 6];
    let live = n % 13 == 12;
    let id = format!("demo{n:07}");
    Item {
        kind: if live { ItemKind::Live } else { ItemKind::Video },
        title: TITLES[n % TITLES.len()].into(),
        lines: vec![ch.into(), if live { "4.2K watching".into() } else { format!("{views} views \u{2022} {age}") }],
        channel: Some(ch.into()),
        channel_id: Some(format!("UCdemo{:0>18}", n % CHANNELS.len())),
        thumbnail: Some(format!("demo:video/{n}")),
        badge: Some(if live { "LIVE".into() } else { crate::ui::fmt_time(secs as u64 * 1000) }),
        progress: (n % 5 == 1).then_some(20 + (n * 13 % 70) as u8),
        endpoint: Some(Endpoint::Watch { video_id: id.clone(), playlist_id: None, params: None }),
        id,
        ..Default::default()
    }
}

fn short(n: usize) -> Item {
    Item { kind: ItemKind::Short, id: format!("short{n:06}"), badge: None, thumbnail: Some(format!("demo:short/{n}")), progress: None,
        endpoint: Some(Endpoint::Watch { video_id: format!("short{n:06}"), playlist_id: None, params: None }), ..video(n * 3 + 1) }
}

/// The picture of a demo video by its id.
pub fn thumb(id: &str) -> String {
    let n: usize = id.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(0);
    format!("demo:{}/{n}", if id.starts_with("short") { "short" } else { "video" })
}

/// A few finished downloads and one under way.
pub fn downloads() -> crate::downloads::View {
    use yt_core::downloads::{Entry, Kind};
    let e = |it: Item, kind: Kind, height: u32, mb: u64, list: Option<&str>| Entry {
        title: it.title,
        author: it.channel.unwrap_or_default(),
        secs: it.badge.as_deref().and_then(crate::store::parse_duration).unwrap_or(41_000) / 1000,
        kind,
        height,
        want_height: height,
        bytes: mb * 1_037_000,
        playlist: list.map(|t| (t.into(), t.into())),
        id: it.id,
        ..Default::default()
    };
    let mut saved: Vec<Entry> = [3, 11, 24, 35, 47].iter().enumerate().map(|(i, n)| e(video(*n), Kind::Video, [1080, 2160, 720, 1080, 1080][i], 96 + 61 * i as u64, None)).collect();
    saved.extend((0..6).map(|n| e(video(n * 3 + 50), Kind::Video, 1080, 140 + n as u64 * 9, Some("Sunday cooking"))));
    saved.extend((3..7).map(|n| e(short(n), Kind::Short, 1080, 9 + n as u64, None)));
    saved.extend([5, 13, 27].iter().map(|n| e(video(*n), Kind::Audio, 0, 14, None)));
    crate::downloads::View::demo(saved, vec![e(video(18), Kind::Video, 1080, 326, None)])
}

fn channel(i: usize) -> Item {
    Item {
        kind: ItemKind::Channel,
        id: format!("UCdemo{i:0>18}"),
        title: CHANNELS[i].into(),
        lines: vec![format!("{}K subscribers", 482 - i * 31)],
        thumbnail: Some(format!("demo:face/{i}")),
        endpoint: Some(Endpoint::Browse { browse_id: format!("UCdemo{i:0>18}"), params: None }),
        ..Default::default()
    }
}

fn playlist(n: usize, title: &str) -> Item {
    Item {
        kind: ItemKind::Playlist,
        id: format!("PLdemo{n}"),
        title: title.into(),
        lines: vec![format!("{} videos", 8 + n * 5)],
        thumbnail: Some(format!("demo:video/{}", n * 5 + 40)),
        badge: Some(format!("{} videos", 8 + n * 5)),
        endpoint: Some(Endpoint::Browse { browse_id: format!("VLPLdemo{n}"), params: None }),
        ..Default::default()
    }
}

fn shelf(title: &str, items: Vec<Item>) -> Shelf {
    Shelf { title: title.into(), items, ..Default::default() }
}

/// The page behind `key`.
pub fn page(key: &FeedKey, more: bool) -> Page {
    let seed = (hash(&format!("{key:?}")) % 200) as usize;
    let videos = |from: usize, n: usize| (from..from + n).map(video).collect::<Vec<_>>();
    if more {
        return Page { shelves: vec![shelf("", videos(seed + 400, 24))], ..Default::default() };
    }
    let mut p = Page::default();
    match key {
        FeedKey::Section(Section::Home) => {
            p.shelves = vec![
                shelf("Recommended", videos(0, 12)),
                shelf("Shorts", (0..14).map(short).collect()),
                shelf("Kitchen", videos(30, 10)),
                shelf("Live now", (1..8).map(|i| video(i * 13 - 1)).collect()),
                shelf("Music", videos(60, 10)),
            ];
        }
        FeedKey::Section(Section::Shorts) => p.shelves = vec![shelf("", (0..30).map(short).collect())],
        FeedKey::Section(Section::Channels) => {
            p.tabs = CHANNELS
                .iter()
                .enumerate()
                .map(|(i, c)| Tab {
                    title: (*c).into(),
                    thumbnail: Some(format!("demo:face/{i}")),
                    selected: false,
                    endpoint: Some(Endpoint::Browse { browse_id: format!("UCdemo{i:0>18}"), params: None }),
                })
                .collect();
        }
        FeedKey::Section(Section::Library) => {
            p.shelves = vec![
                shelf("History", videos(80, 10)),
                shelf("Playlists", ["Watch later", "Liked videos", "Sunday cooking", "Films to finish", "Practice room"].iter().enumerate().map(|(i, t)| playlist(i, t)).collect()),
            ];
        }
        FeedKey::Search { query, .. } => {
            p.title = None;
            let n = hash(query) as usize;
            let mut found = vec![channel(n % CHANNELS.len())];
            found.extend(videos(n % 90, 27));
            p.shelves = vec![shelf("", found)];
        }
        FeedKey::Browse { id, .. } if id.starts_with("UC") => {
            let i = id.trim_start_matches("UCdemo").parse::<usize>().unwrap_or(0) % CHANNELS.len();
            p.title = Some(CHANNELS[i].into());
            use yt_core::channel_videos::Sort;
            p.channel = Some(yt_core::model::ChannelHeader {
                id: id.clone(),
                name: CHANNELS[i].into(),
                verified: i % 3 != 2,
                handle: Some(format!("@{}", CHANNELS[i].to_lowercase().replace(' ', ""))),
                facts: vec![format!("{}K subscribers", 482 - i * 31), format!("{} videos", 214 + i * 57)],
                description: "New films every Thursday, made slowly and with care. Behind the scenes, long versions and the odd experiment that went wrong.".into(),
                avatar: Some(format!("demo:face/{i}")),
                // One channel without a banner.
                banner: (i != 4).then(|| format!("demo:banner/{i}")),
                lists: vec![Sort::Live, Sort::Shorts, Sort::Playlists],
            });
            match key.channel_sort() {
                Some(Sort::Shorts) => p.shelves = vec![shelf("", (0..30).map(short).collect())],
                Some(Sort::Playlists) => p.shelves = vec![shelf("", ["Start here", "Field recordings", "Season one", "Season two", "Shorter ones", "With guests"].iter().enumerate().map(|(k, t)| playlist(k, t)).collect())],
                _ => p.shelves = vec![shelf("", (0..30).map(|k| Item { channel: Some(CHANNELS[i].into()), lines: vec![format!("{}K views \u{2022} {} days ago", 12 + k * 7, k + 1)], ..video(k * 10 + i) }).collect())],
            }
        }
        FeedKey::Browse { id, .. } if id.starts_with("VL") => {
            p.title = Some("Sunday cooking".into());
            p.shelves = vec![shelf("", videos(seed, 23))];
        }
        _ => p.shelves = vec![shelf("", videos(seed, 28))],
    }
    if !matches!(key, FeedKey::Browse { .. } | FeedKey::Section(Section::Channels | Section::Library | Section::Home)) {
        p.continuation = Some("more".into());
    }
    p
}

/// A signed-in viewer that does not exist, unless there are accounts to test switching with.
pub fn account(store: &mut Store) {
    if !store.accounts.is_empty() {
        return;
    }
    let row = |id: &str, name: &str, i: usize, current| AccountRow { id: id.into(), name: name.into(), current, kids: false, avatar: Some(format!("demo:face/{i}")) };
    store.accounts = vec![row("demo-a", "Robin Vale", 3, true), row("demo-b", "Living room", 6, false)];
    store.signed_in = true;
    store.guest = false;
    store.kids = false;
    store.account = Some("Robin Vale".into());
    store.account_avatar = Some("demo:face/3".into());
}

/// The number a demo video's id ends with.
fn number(video_id: &str) -> usize {
    video_id.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(4)
}

/// A video's page: its details, chapters and suggestions.
pub fn watch(video_id: &str) -> yt_core::watch::WatchInfo {
    let n = number(video_id);
    let it = video(n);
    let chapter = |t: &str, at: u64| yt_core::watch::Chapter { title: t.into(), start_ms: at * 1000, thumbnail: None };
    yt_core::watch::WatchInfo {
    video_id: video_id.into(),
    title: it.title.clone(),
    channel_id: it.channel_id.clone().unwrap_or_default(),
    channel_name: it.channel.clone().unwrap_or_default(),
    channel_avatar: Some(format!("demo:face/{}", n % 10)),
    subscribed: Some(n % 2 == 0),
    subscriber_count_text: Some("482K subscribers".into()),
    view_count_text: Some("386,204 views".into()),
    short_view_count_text: Some("386K views".into()),
    published_text: Some("4 days ago".into()),
    // (Longer than the screen: the page scrolls it.)
    description: "Thirty loaves, one oven and a notebook.\n\nEvery loaf used the same flour, the same water and the same tin. Only one step changed each time.\n\n0:00 The first loaf\n2:20 Water\n5:40 Time\n11:10 The oven\n\nMusic by Tiny Orchestra.\n\nThe notebook:".to_string() + &(1..=30).map(|i| format!("\n{i}. {}", ["Too wet", "Good crust", "Slept too long", "Better"][i % 4])).collect::<String>(),
    like_count_text: Some("21K".into()),
    chapters: vec![chapter("The first loaf", 0), chapter("Water", 140), chapter("Time", 340), chapter("The oven", 670)],
    heatmap: (0..100).map(|i| yt_core::watch::HeatMarker { start_ms: i * 9710, duration_ms: 9710, intensity: (0.5 + 0.5 * ((i as f32) * 0.21).sin()) * (0.4 + 0.6 * ((i as f32) * 0.05).cos().abs()) }).collect(),
    suggestions: vec![shelf("Up next", (n + 1..n + 16).map(video).collect())],
    comments_continuation: Some("demo".into()),
    comments_count_text: Some("1.2K".into()),
    autoplay_next: Some(video(n + 1)),
    ..Default::default()
        }
}

/// The video as the player shows it: playing, with chapters, segments, comments and suggestions.
pub fn play(s: &mut Status, video_id: &str, start_ms: u64) {
    let n = number(video_id);
    let it = video(n);
    s.title = it.title.clone();
    s.author = it.channel.clone().unwrap_or_default();
    s.video_id = video_id.into();
    s.channel_id = it.channel_id.clone().unwrap_or_default();
    s.live = it.kind == ItemKind::Live;
    // (As long as its card says.)
    s.duration_ms = if s.live { 0 } else { it.badge.as_deref().and_then(crate::store::parse_duration).unwrap_or(971_000) };
    s.position_ms = if start_ms > 2000 { start_ms } else { 0 };
    if s.live {
        s.position_ms = 1_800_000;
    }
    s.live_edge_ms = s.position_ms + 12_000;
    s.age_restricted = Some(false);
    s.qualities = vec![(2160, 60), (1440, 60), (1080, 60), (720, 60), (480, 30), (360, 30)];
    (s.width, s.height, s.fps) = (1920, 1080, 60);
    s.captions = ["en", "de", "es"]
        .iter()
        .map(|l| yt_core::streams::CaptionTrack { base_url: String::new(), name: crate::i18n::language_name(l), language: (*l).into(), auto: *l == "en", translatable: true, dub: false })
        .collect();
    let seg = |category, a: u64, b: u64| yt_core::ext::sponsorblock::Segment {
        category,
        start_ms: a * 1000,
        end_ms: b * 1000,
        action_type: yt_core::ext::sponsorblock::ActionType::Skip,
        uuid: format!("demo{a}"),
    };
    use yt_core::ext::sponsorblock::Category;
    s.extras = Arc::new(Extras {
        watch: Some(watch(video_id)),
        segments: vec![seg(Category::Sponsor, 62, 118), seg(Category::SelfPromo, 520, 548), seg(Category::Outro, 930, 965)],
        votes: Some(yt_core::ext::ryd::Votes { likes: 21_480, dislikes: 312, rating: 4.9, view_count: 386_204, deleted: false }),
        cues: (0..160).map(|i| yt_core::captions::Cue { start_ms: i * 6000, end_ms: i * 6000 + 4500, text: "The dough should feel\nlike your earlobe".into() }).collect(),
        second_cues: (0..160).map(|i| yt_core::captions::Cue { start_ms: i * 6000, end_ms: i * 6000 + 5500, text: "La masa debe sentirse como el l\u{f3}bulo de la oreja".into() }).collect(),
        second_language: "es".into(),
        // One picture a sheet, for the frame over the seek bar.
        levels: yt_core::storyboard::parse("demo:frame/$M|480#270#40#1#1#0#$M#demo"),
        ..Default::default()
    });
    s.phase = Phase::Playing;
}

pub fn comments(reply: bool) -> yt_core::comments::CommentsPage {
    let texts = [
        "The bit at 5:40 finally made proofing click for me.",
        "I tried loaf 17 and my kitchen smells incredible. Thank you for writing the numbers down.",
        "Can we talk about how calm this is? No countdown, no shouting, just bread.",
        "As a baker of twenty years: the water step is the one everybody skips. Lovely to see it tested properly rather than repeated from an old book.",
        "Watching this at 1 am was a mistake.",
        "What tin is that?",
        "The notebook deserves its own video.",
    ];
    yt_core::comments::CommentsPage {
        comments: (0..if reply { 4 } else { 21 })
            .map(|i| yt_core::comments::Comment {
                id: format!("c{reply}{i}"),
                author: format!("@{}", ["rye.and.shine", "mira_k", "slowoven", "tomasz", "kit.b", "dee", "crumbshot"][i % 7]),
                author_avatar: Some(format!("demo:face/{i}")),
                text: texts[i % 7].into(),
                published_text: format!("{} days ago", i + 1),
                like_count_text: Some(format!("{}", 940 - i * 41)),
                reply_count: if reply { 0 } else { (i % 3) as u32 * 4 },
                replies_continuation: (!reply && i % 3 > 0).then(|| "demo-replies".into()),
                is_pinned: i == 0 && !reply,
                ..Default::default()
            })
            .collect(),
        parent: None,
        next: None,
    }
}

/// The live chat of a live demo video: one of each kind of message and author.
pub fn chat() -> yt_core::live_chat::LiveChatPage {
    use yt_core::live_chat::{ChatMessage, Kind, LiveChatPage, Role};
    let rows = [
        ("dee", "Good evening from a very rainy balcony", Role::Viewer, Kind::Text, None),
        ("Lumen Lab", "Welcome, everyone. We start in five minutes.", Role::Owner, Kind::Text, None),
        ("mira_k", "Please keep questions short so that we can take them all tonight.", Role::Moderator, Kind::Text, None),
        ("tomasz", "Been here since the first stream", Role::Member, Kind::Text, None),
        ("slowoven", "For the new microphone!", Role::Viewer, Kind::Paid { amount: "\u{20ac}5.00".into() }, Some(0xFF1DE9B6)),
        ("kit.b", "Worth every cent", Role::Viewer, Kind::Paid { amount: "\u{20ac}20.00".into() }, Some(0xFFFFCA28)),
        ("crumbshot", "", Role::Member, Kind::Membership { header: "Member for 6 months".into() }, None),
    ];
    let messages = (0..21)
        .map(|i| {
            let (author, text, role, kind, color) = rows[i % rows.len()].clone();
            ChatMessage { id: format!("chat{i}"), author: author.into(), text: text.into(), kind, role, color, ..Default::default() }
        })
        .collect();
    LiveChatPage { messages, continuation: Some("demo".into()), timeout_ms: Some(600_000), ..Default::default() }
}

/// A picture for a `demo:` address: a soft landscape in the hash's colours, a face for `face/`.
pub fn picture(url: &str) -> Option<(u32, u32, Vec<u8>)> {
    let rest = url.strip_prefix("demo:")?;
    let h = hash(rest);
    let (w, hh) = if rest.starts_with("short") { (270u32, 405u32) } else if rest.starts_with("face") { (128, 128) } else if rest.starts_with("banner") { (1792, 297) } else { (480, 270) };
    let hue = |t: f32| {
        let c = |o: f32| (0.5 + 0.5 * ((t + o) * std::f32::consts::TAU).cos()).powf(1.2);
        [c(0.0), c(0.33), c(0.67)]
    };
    let t0 = (h % 997) as f32 / 997.0;
    let (sky, sun, land) = (hue(t0), hue(t0 + 0.12), hue(t0 + 0.45));
    let (sx, sy) = (0.2 + 0.6 * ((h >> 12) % 100) as f32 / 100.0, 0.25 + 0.25 * ((h >> 20) % 100) as f32 / 100.0);
    let ph = ((h >> 30) % 100) as f32 / 10.0;
    let mut out = Vec::with_capacity((w * hh * 4) as usize);
    for y in 0..hh {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / hh as f32);
            let aspect = w as f32 / hh as f32;
            let d = (((u - sx) * aspect).powi(2) + (v - sy).powi(2)).sqrt();
            let glow = (1.0 - d * 1.6).clamp(0.0, 1.0).powi(2);
            let mut c = [0.0f32; 3];
            for i in 0..3 {
                c[i] = sky[i] * (0.30 + 0.35 * v) + sun[i] * glow * 0.7 + if d < 0.09 { 0.45 } else { 0.0 };
            }
            for (k, base) in [(0usize, 0.58f32), (1, 0.70), (2, 0.84)] {
                let ridge = base + 0.07 * ((u * (5.0 + k as f32 * 3.0)) + ph + k as f32).sin() + 0.03 * ((u * 17.0) + ph * 2.0).sin();
                if v > ridge {
                    let s = 0.42 - 0.13 * k as f32;
                    for i in 0..3 {
                        c[i] = land[i] * s + 0.03;
                    }
                }
            }
            out.extend(c.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8));
            out.push(255);
        }
    }
    Some((w, hh, out))
}
