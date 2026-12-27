//! The opening seconds of a video as a small file on this TV, for the previews on the home page:
//! nothing of it depends on how far YouTube serves an address, and it is there whole before the
//! TV's player asks for it.
//!
//! The file is stored like a download (`downloads.rs`), so its server and manifests serve it.

use crate::demux::mp4::parse_sidx;
use crate::demux::ranged::fetch_range;
use crate::downloads::{Entry, Saved};
use crate::streams::Resolved;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::path::Path;

/// Fetches the first `secs` seconds of the H.264 picture (the best up to `max_height`) into
/// `<root>/<video id>`.
pub fn fetch(http: &reqwest::blocking::Client, r: &Resolved, max_height: u64, secs: u64, root: &Path) -> Result<Saved> {
    let direct = |f: &&Value| f["url"].is_string() && f["initRange"].is_object() && f["indexRange"].is_object();
    let h264 = |f: &&Value| f["mimeType"].as_str().is_some_and(|m| m.starts_with("video/mp4") && m.contains("avc1"));
    let video = r.adaptive.iter().filter(direct).filter(h264).filter(|f| crate::mpd::rung(f) <= max_height).max_by_key(|f| crate::mpd::rung(f));
    let mut video = video.context("no H.264 stream for a clip")?.clone();
    let num = |v: &Value| v.as_u64().or_else(|| v.as_str()?.parse().ok());
    let (from, to) = (num(&video["indexRange"]["start"]).context("no index")?, num(&video["indexRange"]["end"]).context("no index")?);
    ensure!(from < to && to < 4 << 20, "index out of place: {from}-{to}");
    let url = video["url"].as_str().unwrap_or("").to_string();
    let ua = r.client.user_agent();
    let mut file = fetch_range(http, &url, ua, 0, to)?;
    ensure!(file.len() as u64 == to + 1, "short head");
    let (end, ms) = shorten_index(&mut file, from as usize, secs)?;
    file.extend(fetch_range(http, &url, ua, to + 1, end - 1)?);
    ensure!(file.len() as u64 == end, "short clip");
    video["contentLength"] = json!(end.to_string());
    video["approxDurationMs"] = json!(ms.to_string());
    // Only listed in the manifest, for players that want one: its sound is not fetched.
    let audio = r.adaptive.iter().find(|f| f["mimeType"].as_str().is_some_and(|m| m.starts_with("audio/mp4"))).cloned();
    let entry = Entry { id: r.video_id.clone(), secs: ms / 1000, bytes: end, video: Some(video), audio, ..Default::default() };
    Saved::store_clip(root, entry, &file)
}

/// Cuts the `sidx` box at `at` (the end of `head`) down to the fragments of the first `secs`
/// seconds. The room it leaves becomes a `free` box, so every byte keeps its place. Returns where
/// the last fragment ends and the clip's length in milliseconds.
fn shorten_index(head: &mut [u8], at: usize, secs: u64) -> Result<(u64, u64)> {
    let end = head.len() as u64;
    let b = head.get_mut(at..).context("index out of place")?;
    ensure!(b.len() >= 32 && &b[4..8] == b"sidx", "no sidx at {at}");
    let u32_at = |b: &[u8], i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
    let size = u32_at(b, 0) as usize;
    ensure!(size == b.len(), "sidx of {size} bytes in {}", b.len());
    let all = parse_sidx(&b[8..], end)?;
    let keep = all.iter().take_while(|s| s.start_ns < secs as i64 * 1_000_000_000).count().max(1);
    let last = all.get(keep - 1).context("empty sidx")?;
    let done = (last.offset + last.size, ((last.start_ns + last.duration_ns) / 1_000_000) as u64);
    let gap = (all.len() - keep) * 12;
    if gap > 0 {
        // After the version: id and timescale, then time and first offset, 32 or 64 bits each.
        let (first, count) = if b[8] == 0 { (24, 30) } else { (28, 38) };
        // (The low 32 bits: the offset is 0 in YouTube's files.)
        let first = if b[8] == 0 { first } else { first + 4 };
        let offset = u32_at(b, first).checked_add(gap as u32).context("sidx offset")?;
        b[first..first + 4].copy_from_slice(&offset.to_be_bytes());
        b[count..count + 2].copy_from_slice(&(keep as u16).to_be_bytes());
        b[..4].copy_from_slice(&((size - gap) as u32).to_be_bytes());
        let free = &mut b[size - gap..];
        free.fill(0);
        free[..4].copy_from_slice(&(gap as u32).to_be_bytes());
        free[4..8].copy_from_slice(b"free");
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sidx of `n` fragments of 5 s and 100 bytes, after 16 bytes of something else.
    fn head(version: u8, n: u16) -> Vec<u8> {
        let mut b = vec![version, 0, 0, 0];
        b.extend(1u32.to_be_bytes());
        b.extend(1000u32.to_be_bytes());
        b.extend(vec![0; if version == 0 { 8 } else { 16 }]);
        b.extend([0, 0]);
        b.extend(n.to_be_bytes());
        for _ in 0..n {
            b.extend(100u32.to_be_bytes());
            b.extend(5000u32.to_be_bytes());
            b.extend(0x9000_0000u32.to_be_bytes());
        }
        let mut v = vec![7; 16];
        v.extend((b.len() as u32 + 8).to_be_bytes());
        v.extend(b"sidx");
        v.extend(b);
        v
    }

    #[test]
    fn the_index_keeps_the_opening_and_every_byte_its_place() {
        for version in [0, 1] {
            let mut h = head(version, 20);
            let len = h.len();
            assert_eq!(shorten_index(&mut h, 16, 30).unwrap(), (len as u64 + 600, 30_000));
            assert_eq!(h.len(), len);
            let size = u32::from_be_bytes(h[16..20].try_into().unwrap()) as usize;
            let kept = parse_sidx(&h[24..16 + size], (16 + size) as u64).unwrap();
            assert_eq!((kept.len(), kept[0].offset, kept[5].start_ns), (6, len as u64, 25_000_000_000));
            assert_eq!(&h[16 + size + 4..16 + size + 8], b"free");
            // A video shorter than the clip stays as it is.
            let mut short = head(version, 3);
            assert_eq!(shorten_index(&mut short, 16, 30).unwrap().1, 15_000);
            assert_eq!(short, head(version, 3));
        }
        assert!(shorten_index(&mut head(0, 2), 3, 30).is_err());
    }

    /// Real YouTube: `LIVE_ID=<video>,... cargo test -p yt-core live_clip -- --ignored --nocapture`.
    /// The clip must be there quickly, and the TV's server must hand it out with a manifest.
    #[test]
    #[ignore = "needs the network"]
    fn live_clip() {
        crate::streams::set_fast_start(true); // as the app does
        let mut session = crate::session::Session::new().unwrap();
        let http = crate::net::client(std::time::Duration::from_secs(15));
        let root = std::env::var("LIVE_DIR").map_or_else(|_| crate::fsutil::temp_dir("clip"), Into::into);
        let server = crate::downloads::Server::start().unwrap();
        for id in std::env::var("LIVE_ID").unwrap().split(',') {
            let t = std::time::Instant::now();
            let r = session.resolve(id).unwrap();
            let resolved = t.elapsed();
            let clip = fetch(&http, &r, 360, 30, &root).unwrap();
            println!("{id}: streams {resolved:?} ({:?}), clip after {:?}: {} s, {} bytes, {}", r.client, t.elapsed(), clip.entry.secs, clip.entry.bytes, clip.dir.display());
            let served = clip.resolved(&server);
            assert!(served.mpd(crate::streams::Prefs { codec: "avc1", ..Default::default() }).is_some());
            let url = served.adaptive[0]["url"].as_str().unwrap();
            assert_eq!(http.get(url).send().unwrap().bytes().unwrap().len() as u64, clip.entry.bytes);
        }
    }
}
