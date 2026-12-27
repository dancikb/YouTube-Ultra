//! "Download new videos" of chosen channels: while the app is open, the channels' public feeds are
//! looked at now and then, and their newest videos are downloaded. Of each channel only the last
//! few are kept; an older one that came this way is deleted when a newer one has come. What the
//! viewer downloaded by hand is never touched, and what they deleted does not come back.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use yt_core::channel_groups::{ChannelFeed, ChannelRef, FeedEntry};
use yt_core::downloads::{Entry, Kind, Saved};

/// How many videos of a channel are kept.
pub const KEEP: &[u32] = &[1, 2, 3, 5, 10];
/// The first look comes this long after the start (the pages load first), the next ones apart.
pub const FIRST_MS: u32 = 40_000;
pub const EVERY_MS: u32 = 30 * 60_000;
/// A video that cannot be downloaded (a stream still going, a premiere) is tried this often.
const TRIES: u32 = 6;
/// Videos remembered as dealt with, over all channels.
const REMEMBERED: usize = 1000;

const FILE_NAME: &str = "auto_downloads.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Auto {
    /// By channel id: videos published after this (seconds since 1970) are new.
    since: BTreeMap<String, u64>,
    /// Videos dealt with, oldest first, and how often each failed.
    done: Vec<(String, u32)>,
}

impl Auto {
    pub fn load() -> Self {
        yt_core::fsutil::load_json_or_default(&yt_core::paths::data_file(FILE_NAME))
    }

    pub fn save(&self) {
        if let Err(e) = yt_core::fsutil::save_json(&yt_core::paths::data_file(FILE_NAME), self) {
            crate::log(&format!("auto downloads: {e:#}"));
        }
    }

    /// What to download of `feed` now, oldest first. The first time it is the channel's newest
    /// video, from then on what is published later.
    pub fn pick<'a>(&mut self, feed: &'a ChannelFeed, keep: u32, now: u64) -> Vec<&'a FeedEntry> {
        let mut videos: Vec<&FeedEntry> = feed.entries.iter().filter(|e| !e.short && e.published <= now).collect();
        videos.sort_by(|a, b| b.published.cmp(&a.published));
        let (since, most) = match self.since.get(&feed.channel_id) {
            Some(s) => (*s, keep as usize),
            None => {
                self.since.insert(feed.channel_id.clone(), videos.first().map_or(now, |v| v.published.saturating_sub(1)));
                (0, 1)
            }
        };
        let mut v: Vec<&FeedEntry> =
            videos.into_iter().take(most).filter(|e| e.published > since && !self.done.iter().any(|(id, n)| *id == e.video_id && (*n == 0 || *n >= TRIES))).collect();
        v.reverse();
        v
    }

    /// The video is being downloaded (or was there already).
    pub fn took(&mut self, id: &str) {
        if !self.done.iter().any(|(d, _)| d == id) {
            self.done.push((id.to_string(), 0));
        }
        if self.done.len() > REMEMBERED {
            self.done.drain(..self.done.len() - REMEMBERED);
        }
    }

    /// Its download failed: tried again at the next look, some times.
    pub fn failed(&mut self, id: &str) {
        match self.done.iter_mut().find(|(d, _)| d == id) {
            Some((_, n)) => *n += 1,
            None => self.done.push((id.to_string(), 1)),
        }
    }

    /// It is here: deleted later, it stays away.
    pub fn arrived(&mut self, id: &str) {
        if let Some((_, n)) = self.done.iter_mut().find(|(d, _)| d == id) {
            *n = 0;
        }
    }

    /// Channels taken off the list start afresh when they come back.
    pub fn follow(&mut self, channels: &[ChannelRef]) {
        self.since.retain(|id, _| channels.iter().any(|c| c.id == *id));
    }
}

pub fn entry(e: &FeedEntry, height: u32) -> Entry {
    Entry {
        id: e.video_id.clone(),
        title: e.title.clone(),
        author: e.channel_title.clone(),
        channel_id: e.channel_id.clone(),
        kind: Kind::Video,
        want_height: height,
        auto: true,
        ..Default::default()
    }
}

/// The downloads to delete: of each channel on the list, those past its newest `keep` that came
/// by themselves. `playing`: left alone.
pub fn surplus(saved: &[Saved], channels: &[ChannelRef], keep: u32, playing: &str) -> Vec<String> {
    let mut gone = Vec::new();
    for c in channels {
        let mut of: Vec<&Entry> = saved.iter().map(|s| &s.entry).filter(|e| e.auto && e.channel_id == c.id).collect();
        of.sort_by(|a, b| b.time.cmp(&a.time));
        gone.extend(of.into_iter().skip(keep as usize).filter(|e| e.id != playing).map(Entry::key));
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(videos: &[(&str, u64)]) -> ChannelFeed {
        ChannelFeed {
            channel_id: "UC1".into(),
            title: "One".into(),
            entries: videos.iter().map(|(id, t)| FeedEntry { video_id: (*id).into(), channel_id: "UC1".into(), published: *t, short: id.starts_with('s'), ..Default::default() }).collect(),
        }
    }

    fn ids(v: Vec<&FeedEntry>) -> Vec<String> {
        v.into_iter().map(|e| e.video_id.clone()).collect()
    }

    fn channel(id: &str) -> ChannelRef {
        ChannelRef { id: id.into(), ..Default::default() }
    }

    #[test]
    fn the_newest_video_then_the_new_ones() {
        let mut a = Auto::default();
        let first = feed(&[("s1", 95), ("c", 90), ("b", 80), ("a", 70)]);
        assert_eq!(ids(a.pick(&first, 3, 100)), ["c"], "no Short, and not the whole back catalogue");
        a.took("c");
        assert!(a.pick(&first, 3, 110).is_empty());
        let later = feed(&[("next", 900), ("e", 130), ("d", 120), ("c", 90), ("b", 80)]);
        assert_eq!(ids(a.pick(&later, 3, 200)), ["d", "e"], "oldest first; a premiere to come waits");
        assert_eq!(ids(a.pick(&later, 1, 200)), ["e"], "no more than are kept");
        // Taken off the list and put on it again.
        a.follow(&[]);
        assert_eq!(ids(a.pick(&later, 3, 200)), ["e"]);
    }

    #[test]
    fn a_failed_one_is_tried_again_some_times() {
        let mut a = Auto::default();
        let f = feed(&[("live", 90)]);
        assert_eq!(a.pick(&f, 3, 100).len(), 1);
        a.took("live");
        assert!(a.pick(&f, 3, 100).is_empty());
        for _ in 1..TRIES {
            a.failed("live");
            assert_eq!(a.pick(&f, 3, 100).len(), 1);
            a.took("live");
        }
        a.failed("live");
        assert!(a.pick(&f, 3, 100).is_empty(), "given up");
        // One that came at last and was deleted by hand stays away.
        let mut a = Auto::default();
        a.pick(&f, 3, 100);
        a.took("live");
        a.failed("live");
        a.arrived("live");
        assert!(a.pick(&f, 3, 100).is_empty());
    }

    #[test]
    fn only_old_ones_that_came_by_themselves_go() {
        let saved = |id: &str, ch: &str, time: u64, auto: bool| Saved { entry: Entry { id: id.into(), channel_id: ch.into(), time, auto, ..Default::default() }, dir: id.into() };
        let all = [saved("a", "UC1", 1, true), saved("b", "UC1", 2, true), saved("mine", "UC1", 0, false), saved("c", "UC1", 3, true), saved("x", "UC2", 1, true)];
        let on = [channel("UC1")];
        assert_eq!(surplus(&all, &on, 2, ""), ["a"]);
        assert_eq!(surplus(&all, &on, 1, "a"), ["b"], "not the one on screen");
        assert!(surplus(&all, &on, 3, "").is_empty());
        assert!(surplus(&all, &[], 1, "").is_empty(), "a channel taken off the list keeps its videos");
    }
}
