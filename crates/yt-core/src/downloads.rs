//! Videos kept on this TV (or on a USB drive plugged into it), to watch without a connection.
//!
//! One folder per download, `<root>/<key>/`: the files YouTube streams (`video`, `audio`), the
//! picture (`thumb.jpg`), subtitles (`cap0`...) and `info.json`, which is written last: a folder with it is a
//! complete download. Until then `job.json` says what was being fetched, so a download goes on
//! where it stopped after the app was closed or the connection was lost.
//!
//! Nothing is muxed: both playback engines read a video by byte ranges over HTTP, so a download is
//! played by handing them the same formats with their addresses on this TV ([`Server`]).

use crate::innertube::Client;
use crate::streams::{CaptionTrack, Resolved};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// The folder of the downloads, in the app's data folder and on a USB drive.
pub const DIR: &str = "downloads";
pub const USB_DIR: &str = "YouTube Ultra";
const INFO: &str = "info.json";
const JOB: &str = "job.json";
/// Kept free on the drive: a TV with a full disk misbehaves in ways nobody links to this app.
pub const KEEP_FREE: u64 = 200 << 20;
/// Bytes asked for at a time; between two of them a download can be stopped.
const WINDOW: u64 = 6 << 20;
/// New connections after this many windows: YouTube slows a connection down as it carries more.
const WINDOWS_PER_CLIENT: u32 = 4;
/// Failures in a row without a byte in between before a download gives up.
const TRIES: u32 = 5;
const MAX_CAPTIONS: usize = 12;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Video,
    Short,
    /// The sound alone.
    Audio,
}

/// One download: what was asked for (`want_height`, `kind`), and once it runs what it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub secs: u64,
    #[serde(default)]
    pub kind: Kind,
    /// The tallest quality wanted (720, 1080...); the best one up to it is taken.
    #[serde(default)]
    pub want_height: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: u32,
    /// Size of all parts.
    #[serde(default)]
    pub bytes: u64,
    /// When it was asked for, then when it was finished (seconds since 1970).
    #[serde(default)]
    pub time: u64,
    /// The playlist it was downloaded with: its id and title.
    #[serde(default)]
    pub playlist: Option<(String, String)>,
    /// YouTube's description of the files, without their addresses.
    #[serde(default)]
    pub video: Option<Value>,
    #[serde(default)]
    pub audio: Option<Value>,
    /// `playerConfig.audioConfig`: how loud it is.
    #[serde(default)]
    pub loudness: Value,
    #[serde(default)]
    pub captions: Vec<CaptionTrack>,
    #[serde(default)]
    pub storyboard: Option<String>,
}

impl Entry {
    pub fn key(&self) -> String {
        key(&self.id, self.kind == Kind::Audio)
    }

    pub fn is_audio(&self) -> bool {
        self.kind == Kind::Audio
    }
}

/// The folder name of a video's download; its sound alone is a download of its own.
pub fn key(id: &str, audio: bool) -> String {
    format!("{id}{}", if audio { ".audio" } else { "" })
}

/// A name that can only be a folder of ours (keys come back in over HTTP).
fn valid_key(k: &str) -> bool {
    let id = k.strip_suffix(".audio").unwrap_or(k);
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A finished download and its folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub entry: Entry,
    pub dir: PathBuf,
}

/// The folders downloads can be in: the app's own first, then every USB drive.
pub fn roots() -> Vec<PathBuf> {
    let mut v = vec![crate::paths::data_file(DIR)];
    v.extend(crate::backup::usb_dirs().into_iter().map(|d| d.join(USB_DIR)));
    v
}

fn folders(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(valid_key))
        .collect();
    v.sort();
    v
}

fn read_entry(path: &Path) -> Option<Entry> {
    let e: Entry = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let dir = path.parent()?.file_name()?.to_str()?;
    (e.key() == dir).then_some(e)
}

/// The finished downloads, newest first.
pub fn saved(roots: &[PathBuf]) -> Vec<Saved> {
    let mut v: Vec<Saved> = roots
        .iter()
        .flat_map(|r| folders(r))
        .filter_map(|dir| {
            let entry = read_entry(&dir.join(INFO))?;
            complete(&entry, &dir).then_some(Saved { entry, dir })
        })
        .collect();
    v.sort_by(|a, b| b.entry.time.cmp(&a.entry.time).then_with(|| a.entry.id.cmp(&b.entry.id)));
    v
}

/// Downloads that were not finished, oldest first.
pub fn unfinished(roots: &[PathBuf]) -> Vec<Saved> {
    let mut v: Vec<Saved> = roots
        .iter()
        .flat_map(|r| folders(r))
        .filter(|d| !d.join(INFO).exists())
        .filter_map(|dir| Some(Saved { entry: read_entry(&dir.join(JOB))?, dir }))
        .collect();
    v.sort_by_key(|s| s.entry.time);
    v
}

/// Every part is there at its full size (a drive pulled out while copying can leave less).
fn complete(e: &Entry, dir: &Path) -> bool {
    parts(e).iter().all(|(name, f)| size(f).is_some_and(|n| std::fs::metadata(dir.join(name)).is_ok_and(|m| m.len() == n)))
        && e.audio.is_some()
        && (e.is_audio() || e.video.is_some())
}

fn parts(e: &Entry) -> Vec<(&'static str, &Value)> {
    [("video", e.video.as_ref()), ("audio", e.audio.as_ref())].into_iter().filter_map(|(n, f)| Some((n, f?))).collect()
}

fn size(f: &Value) -> Option<u64> {
    f["contentLength"].as_u64().or_else(|| f["contentLength"].as_str()?.parse().ok()).filter(|n| *n > 0)
}

pub fn delete(dir: &Path) -> Result<()> {
    // Only ever a download's folder, whatever is passed in.
    ensure!(dir.file_name().and_then(|n| n.to_str()).is_some_and(valid_key), "not a download: {}", dir.display());
    // The record goes first: a folder half deleted must not look like a download.
    let _ = std::fs::remove_file(dir.join(INFO));
    std::fs::remove_dir_all(dir).with_context(|| format!("deleting {}", dir.display()))
}

/// Bytes the app may still write on the drive `path` is on (None: not known).
#[cfg(unix)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)] // the field widths differ between targets
    Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

#[cfg(not(unix))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

/// "95.7 MB", "1.24 GB".
pub fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    match mb {
        m if m >= 1000.0 => format!("{:.2} GB", m / 1000.0),
        m if m >= 100.0 => format!("{m:.0} MB"),
        m => format!("{m:.1} MB"),
    }
}

// ---------- choosing the files ----------

/// The files of a download: the best H.264 up to 1080p, which every LG TV plays, above that VP9 or
/// AV1 (what YouTube has there), with the AAC sound of the default language.
pub fn choose(formats: &[Value], want_height: u32, audio_only: bool) -> Option<(Option<Value>, Value)> {
    let usable = |f: &&Value| f["url"].is_string() && size(f).is_some() && f["initRange"].is_object() && f["indexRange"].is_object();
    let rate = |f: &&Value| f["bitrate"].as_u64().unwrap_or(0);
    let audio = crate::mpd::audio_formats(formats, None).into_iter().filter(usable).max_by_key(rate)?.clone();
    if audio_only {
        return Some((None, audio));
    }
    let codec = |f: &Value| {
        let m = f["mimeType"].as_str().unwrap_or("");
        match () {
            _ if m.contains("avc1") => 3,
            _ if m.contains("vp9") || m.contains("vp09.00") => 2,
            _ if m.contains("av01") => 1,
            _ => 0, // HDR, and what only some TVs play
        }
    };
    let rung = crate::mpd::rung;
    let video: Vec<&Value> = formats.iter().filter(|f| f["mimeType"].as_str().is_some_and(|m| m.starts_with("video/")) && rung(f) > 0).filter(usable).collect();
    let fits = |f: &&&Value| rung(f) <= want_height.max(1) as u64;
    let best = video.iter().filter(fits).map(|f| rung(f)).max().or_else(|| video.iter().map(|f| rung(f)).min())?;
    let v = video.into_iter().filter(|f| rung(f) == best).max_by_key(|f| (codec(f), rate(f)))?;
    Some((Some(v.clone()), audio))
}

/// The qualities a video can be downloaded in, best first: (height, frame rate, bytes with sound).
pub fn qualities(formats: &[Value]) -> Vec<(u32, u32, u64)> {
    let mut hs: Vec<u32> = formats.iter().filter(|f| f["mimeType"].as_str().is_some_and(|m| m.starts_with("video/"))).map(|f| crate::mpd::rung(f) as u32).filter(|h| *h > 0).collect();
    hs.sort_unstable_by(|a, b| b.cmp(a));
    hs.dedup();
    hs.into_iter()
        .filter_map(|h| {
            let (v, a) = choose(formats, h, false)?;
            let v = v?;
            (crate::mpd::rung(&v) as u32 == h).then(|| (h, v["fps"].as_u64().unwrap_or(30) as u32, size(&v).unwrap_or(0) + size(&a).unwrap_or(0)))
        })
        .collect()
}

fn without_url(f: &Value) -> Value {
    let mut f = f.clone();
    if let Some(o) = f.as_object_mut() {
        o.retain(|k, _| !matches!(k.as_str(), "url" | "signatureCipher" | "cipher"));
    }
    f
}

/// The same file as before, so its first part on disk still fits.
fn same_file(a: &Value, b: &Value) -> bool {
    a["itag"] == b["itag"] && size(a) == size(b) && a["lastModified"] == b["lastModified"] && a["audioTrack"]["id"] == b["audioTrack"]["id"]
}

// ---------- downloading ----------

/// Why a download stopped before its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// It goes on later.
    Pause,
    /// Not wanted any more: what is there of it is deleted.
    Cancel,
}

pub enum Outcome {
    Done(Entry),
    Stopped(Stop),
}

/// What a download asks its caller for while it runs.
pub trait Host {
    /// The video's streams; asked again when their addresses stopped working.
    fn resolve(&mut self, id: &str) -> Result<Resolved>;
    fn stop(&self) -> Option<Stop>;
    /// After every piece, and once the sizes are known.
    fn progress(&mut self, e: &Entry, done: u64);
    /// Its picture's address.
    fn thumbnail(&self, id: &str) -> String {
        format!("https://i.ytimg.com/vi/{id}/hq720.jpg")
    }
}

/// Writes `e` down as a download to do in `root`, so it survives a restart. Returns its folder.
pub fn enqueue(root: &Path, e: &Entry) -> Result<PathBuf> {
    ensure!(valid_key(&e.key()), "not a video id: {}", e.id);
    let dir = root.join(e.key());
    crate::fsutil::save_json(&dir.join(JOB), e)?;
    Ok(dir)
}

/// Fetches `e` into `dir` from where it stopped.
pub fn run(dir: &Path, e: Entry, host: &mut dyn Host) -> Result<Outcome> {
    run_from(dir, e, host, 0)
}

fn run_from(dir: &Path, mut e: Entry, host: &mut dyn Host, restarts: u32) -> Result<Outcome> {
    std::fs::create_dir_all(dir)?;
    let mut urls = open(dir, &mut e, host)?;
    let mut failures = 0;
    for i in 0..2 {
        let name = ["video", "audio"][i];
        let Some(want) = parts(&e).into_iter().find(|p| p.0 == name).and_then(|p| size(p.1)) else { continue };
        let path = dir.join(name);
        let mut f = OpenOptions::new().create(true).append(true).open(&path)?;
        let mut at = f.metadata()?.len();
        let (mut http, mut used) = (None::<reqwest::blocking::Client>, 0);
        while at < want {
            if let Some(s) = host.stop() {
                if s == Stop::Cancel {
                    drop(f);
                    delete(dir)?;
                }
                return Ok(Outcome::Stopped(s));
            }
            if http.is_none() || used >= WINDOWS_PER_CLIENT {
                http = Some(crate::net::client(Duration::from_secs(60)));
                used = 0;
            }
            used += 1;
            let before = at;
            let (url, ua) = (&urls.0[i], &urls.1);
            let r = crate::demux::ranged::fetch_range_with(http.as_ref().unwrap(), url, ua, at, (at + WINDOW).min(want) - 1, &mut |d| {
                f.write_all(d)?;
                at += d.len() as u64;
                Ok(())
            });
            if at > before {
                failures = 0;
                host.progress(&e, done(dir, &e));
            }
            if let Err(err) = r {
                failures += 1;
                if failures >= TRIES || is_full(&err) {
                    return Err(err);
                }
                eprintln!("[downloads] {}: {name} at {at} of {want}: {err:#}; asking for new addresses", e.id);
                if crate::gvhosts::is_unanswered(&err) {
                    crate::gvhosts::mark_failed(url);
                }
                std::thread::sleep(Duration::from_millis(if cfg!(test) { 1 } else { 1500 * failures as u64 }));
                at = f.metadata()?.len();
                match open(dir, &mut e, host) {
                    Ok(u) => urls = u,
                    Err(err) if failures + 1 >= TRIES => return Err(err),
                    Err(_) => {}
                }
                http = None;
                if !path.exists() {
                    // YouTube has another copy of the video by now: from the start.
                    ensure!(restarts < TRIES, "{err:#}");
                    return run_from(dir, e, host, restarts + 1);
                }
            }
        }
        f.sync_all()?;
    }
    ensure!(complete(&e, dir), "the files do not have their full size");
    e.time = crate::fsutil::now_secs();
    crate::fsutil::save_json(&dir.join(INFO), &e)?;
    let _ = std::fs::remove_file(dir.join(JOB));
    Ok(Outcome::Done(e))
}

fn is_full(e: &anyhow::Error) -> bool {
    e.chain().filter_map(|c| c.downcast_ref::<std::io::Error>()).any(|e| matches!(e.raw_os_error(), Some(28 | 112)))
}

fn done(dir: &Path, e: &Entry) -> u64 {
    parts(e).iter().map(|(n, _)| std::fs::metadata(dir.join(n)).map_or(0, |m| m.len())).sum()
}

/// Asks for the streams and settles which files are fetched: those of the job when YouTube still
/// has them, else the best ones for it, from the start. Returns their addresses and the user agent
/// they are asked with.
fn open(dir: &Path, e: &mut Entry, host: &mut dyn Host) -> Result<([String; 2], String)> {
    let r = host.resolve(&e.id)?;
    if r.is_live || r.is_upcoming {
        bail!("Live streams cannot be downloaded");
    }
    let find = |f: &Option<Value>| f.as_ref().and_then(|old| r.adaptive.iter().find(|n| n["url"].is_string() && same_file(old, n)).cloned());
    let kept = match (find(&e.video), find(&e.audio)) {
        (v, Some(a)) if v.is_some() || e.is_audio() => Some((v, a)),
        _ => None,
    };
    let fresh = kept.is_none();
    let (video, audio) = kept.or_else(|| choose(&r.adaptive, e.want_height, e.is_audio())).context("YouTube offers no files of this video to download")?;
    let url = |f: &Value| crate::gvhosts::avoiding_failed(f["url"].as_str().unwrap_or(""));
    let urls = [video.as_ref().map(url).unwrap_or_default(), url(&audio)];
    let ua = r.client.user_agent().to_string();
    if fresh {
        for n in ["video", "audio"] {
            let _ = std::fs::remove_file(dir.join(n));
        }
        e.height = video.as_ref().map_or(0, |v| crate::mpd::rung(v) as u32);
        e.fps = video.as_ref().map_or(0, |v| v["fps"].as_u64().unwrap_or(30) as u32);
        e.bytes = video.as_ref().and_then(size).unwrap_or(0) + size(&audio).unwrap_or(0);
        (e.video, e.audio) = (video.as_ref().map(without_url), Some(without_url(&audio)));
    }
    if !r.title.is_empty() {
        (e.title, e.author, e.channel_id, e.secs) = (r.title.clone(), r.author.clone(), r.channel_id.clone(), r.length_secs);
    }
    e.loudness = r.raw["playerConfig"]["audioConfig"].clone();
    e.storyboard = r.storyboard_spec.clone();
    if let Some(free) = free_bytes(dir) {
        let left = e.bytes.saturating_sub(done(dir, e));
        if free < left + KEEP_FREE {
            bail!("Not enough space: this video needs {}, and {} are free", size_text(left), size_text(free.saturating_sub(KEEP_FREE)));
        }
    }
    let http = crate::net::client(Duration::from_secs(20));
    if !dir.join("thumb.jpg").exists() {
        let hq = format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", e.id);
        for u in [host.thumbnail(&e.id), hq] {
            let got = http.get(&u).send().and_then(|r| r.error_for_status()).and_then(|r| r.bytes());
            if got.is_ok_and(|b| b.len() > 100 && crate::fsutil::write_atomic(&dir.join("thumb.jpg"), &b).is_ok()) {
                break;
            }
        }
    }
    if e.captions.is_empty() {
        e.captions = save_captions(dir, &http, &r.captions);
    }
    crate::fsutil::save_json(&dir.join(JOB), e)?;
    host.progress(e, done(dir, e));
    Ok((urls, ua))
}

/// The subtitles people wrote and the transcript of the original speech, as `cap0`, `cap1`... The
/// tracks kept, in that order; one that cannot be had is left out.
fn save_captions(dir: &Path, http: &reqwest::blocking::Client, tracks: &[CaptionTrack]) -> Vec<CaptionTrack> {
    let mut kept = Vec::new();
    for t in tracks.iter().filter(|t| !t.dub && !t.base_url.is_empty()).take(MAX_CAPTIONS) {
        let url = crate::captions::track_url(t, crate::captions::Format::Srv3, None);
        let Ok(body) = http.get(url).send().and_then(|r| r.error_for_status()).and_then(|r| r.text()) else { continue };
        if crate::captions::parse(&body, t.auto).is_empty() || crate::fsutil::write_atomic(&dir.join(format!("cap{}", kept.len())), body.as_bytes()).is_err() {
            continue;
        }
        kept.push(CaptionTrack { base_url: String::new(), translatable: false, ..t.clone() });
    }
    kept
}

// ---------- playing ----------

impl Saved {
    /// The download as the streams of a video, its files on `server`.
    pub fn resolved(&self, server: &Server) -> Resolved {
        let e = &self.entry;
        server.add(&self.dir);
        let at = |name: &str| format!("http://127.0.0.1:{}/{}/{name}", server.port, e.key());
        let adaptive = parts(e)
            .into_iter()
            .map(|(name, f)| {
                let mut f = f.clone();
                f["url"] = json!(at(name));
                f
            })
            .collect();
        Resolved {
            // These addresses never run out, as the TV client's: nothing is prepared to replace them.
            client: Client::Tv,
            video_id: e.id.clone(),
            title: e.title.clone(),
            author: e.author.clone(),
            channel_id: e.channel_id.clone(),
            length_secs: e.secs,
            is_live: false,
            is_upcoming: false,
            adaptive,
            hls: None,
            dash_live: None,
            sabr: None,
            expires_secs: u64::MAX / 4,
            captions: e.captions.iter().enumerate().map(|(i, t)| CaptionTrack { base_url: at(&format!("cap{i}?v={}", e.id)), ..t.clone() }).collect(),
            translations: Vec::new(),
            storyboard_spec: e.storyboard.clone(),
            raw: json!({"playerConfig": {"audioConfig": e.loudness}}),
            age_restricted: None,
        }
    }

    /// Stores a clip (`clip.rs`) in `<root>/<key>`, so that [`resolved`](Self::resolved) plays it.
    pub(crate) fn store_clip(root: &Path, entry: Entry, video: &[u8]) -> Result<Saved> {
        let dir = root.join(entry.key());
        ensure!(valid_key(&entry.key()), "not a video id");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("video"), video)?;
        crate::fsutil::save_json(&dir.join(INFO), &entry)?;
        Ok(Saved { entry, dir })
    }

    pub fn thumb(&self) -> Option<PathBuf> {
        Some(self.dir.join("thumb.jpg")).filter(|p| p.exists())
    }
}

/// A small HTTP server for the TV's players, reachable from this TV only: GET and HEAD with byte
/// ranges, connections kept open.
pub struct Server {
    pub port: u16,
    dirs: Arc<RwLock<Vec<PathBuf>>>,
}

impl Server {
    pub fn start() -> Result<Server> {
        let l = TcpListener::bind(("127.0.0.1", 0))?;
        let port = l.local_addr()?.port();
        let dirs: Arc<RwLock<Vec<PathBuf>>> = Default::default();
        let d = dirs.clone();
        std::thread::Builder::new().name("dl-server".into()).spawn(move || {
            for c in l.incoming().flatten() {
                let d = d.clone();
                let _ = std::thread::Builder::new().name("dl-conn".into()).stack_size(128 << 10).spawn(move || {
                    let _ = serve(c, &d);
                });
            }
        })?;
        Ok(Server { port, dirs })
    }

    /// Lets the players have the files of this folder.
    fn add(&self, dir: &Path) {
        let mut d = self.dirs.write().unwrap();
        d.retain(|x| x.file_name() != dir.file_name());
        d.push(dir.to_path_buf());
    }
}

fn serve(c: TcpStream, dirs: &RwLock<Vec<PathBuf>>) -> Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(60)))?;
    c.set_write_timeout(Some(Duration::from_secs(120)))?; // a paused player reads nothing for a while
    c.set_nodelay(true)?;
    let mut out = c.try_clone()?;
    let mut input = BufReader::new(c);
    loop {
        let mut head = Vec::new();
        loop {
            let mut line = String::new();
            if input.by_ref().take(8 << 10).read_line(&mut line)? == 0 {
                return Ok(()); // closed
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            ensure!(head.len() < 100, "too many headers");
            head.push(line.to_string());
        }
        let Some(first) = head.first() else { continue };
        let mut w = first.split_whitespace();
        let (method, target) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
        let header = |k: &str| head.iter().skip(1).find_map(|l| l.split_once(':').filter(|(n, _)| n.trim().eq_ignore_ascii_case(k)).map(|(_, v)| v.trim()));
        let close = header("connection").is_some_and(|v| v.eq_ignore_ascii_case("close")) || first.ends_with("HTTP/1.0");
        let file = match method {
            "GET" | "HEAD" => find(target, dirs).and_then(|(p, mime)| Some((File::open(p).ok()?, mime))),
            _ => None,
        };
        let Some((mut f, mime)) = file else {
            out.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
            continue;
        };
        let len = f.metadata()?.len();
        let range = match header("range").map(|r| parse_range(r, len)) {
            Some(None) => {
                out.write_all(format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\n\r\n").as_bytes())?;
                continue;
            }
            Some(r) => r,
            None => None,
        };
        let (status, a, n) = match range {
            Some((a, b)) => ("206 Partial Content", a, b + 1 - a),
            None => ("200 OK", 0, len),
        };
        let mut h = format!("HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {n}\r\n");
        if range.is_some() {
            h += &format!("Content-Range: bytes {a}-{}/{len}\r\n", a + n - 1);
        }
        out.write_all((h + "\r\n").as_bytes())?;
        if method == "GET" {
            f.seek(SeekFrom::Start(a))?;
            ensure!(std::io::copy(&mut f.take(n), &mut out)? == n, "the file got shorter");
        }
        if close {
            return Ok(());
        }
    }
}

/// The file behind `/<key>/<name>?...`, of a folder that was added.
fn find(target: &str, dirs: &RwLock<Vec<PathBuf>>) -> Option<(PathBuf, String)> {
    let (key, name) = target.split('?').next()?.strip_prefix('/')?.split_once('/')?;
    let cap = name.strip_prefix("cap").is_some_and(|n| !n.is_empty() && n.len() < 3 && n.bytes().all(|b| b.is_ascii_digit()));
    if !valid_key(key) || !(cap || matches!(name, "video" | "audio")) {
        return None;
    }
    let dir = dirs.read().unwrap().iter().find(|d| d.file_name().and_then(|n| n.to_str()) == Some(key))?.clone();
    let mime = if cap {
        "text/xml; charset=utf-8".to_string()
    } else {
        let e = read_entry(&dir.join(INFO))?;
        let f = if name == "video" { e.video } else { e.audio }?;
        f["mimeType"].as_str()?.split(';').next()?.to_string()
    };
    Some((dir.join(name), mime))
}

/// "bytes=5-9", "bytes=5-", "bytes=-5" on a file of `len` bytes: the first and last byte.
fn parse_range(h: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = h.strip_prefix("bytes=")?.split(',').next()?.trim().split_once('-')?;
    let last = len.checked_sub(1)?;
    let (a, b) = match (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok()) {
        (Some(a), b) => (a, b.unwrap_or(last).min(last)),
        (None, Some(n)) if n > 0 => (len.saturating_sub(n), last),
        _ => return None,
    };
    (a <= b).then_some((a, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    fn fmt(itag: u64, mime: &str, h: u64, len: usize, url: &str) -> Value {
        json!({"itag": itag, "mimeType": mime, "width": h * 16 / 9, "height": h, "fps": 30, "bitrate": len, "contentLength": len.to_string(), "url": url,
               "initRange": {"start": "0", "end": "9"}, "indexRange": {"start": "10", "end": "19"}})
    }

    const AVC: &str = "video/mp4; codecs=\"avc1.640028\"";
    const VP9: &str = "video/webm; codecs=\"vp9\"";
    const AAC: &str = "audio/mp4; codecs=\"mp4a.40.2\"";

    #[test]
    fn the_files_chosen_play_on_every_tv_up_to_1080p() {
        let f = [
            fmt(313, VP9, 2160, 9000, "u"),
            fmt(137, AVC, 1080, 5000, "u"),
            fmt(248, VP9, 1080, 4000, "u"),
            fmt(136, AVC, 720, 2000, "u"),
            fmt(139, AAC, 0, 100, "u"),
            fmt(140, AAC, 0, 300, "u"),
        ];
        let pick = |h| choose(&f, h, false).map(|(v, a)| (v.unwrap()["itag"].as_u64().unwrap(), a["itag"].as_u64().unwrap())).unwrap();
        assert_eq!(pick(1080), (137, 140));
        assert_eq!(pick(4320), (313, 140));
        assert_eq!(pick(900), (136, 140));
        assert_eq!(pick(144), (136, 140)); // nothing that small: the smallest there is
        assert!(choose(&f, 1080, true).unwrap().0.is_none());
        assert_eq!(qualities(&f), vec![(2160, 30, 9300), (1080, 30, 5300), (720, 30, 2300)]);
    }

    #[test]
    fn ranges_as_players_ask_for_them() {
        assert_eq!(parse_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=90-200", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
    }

    #[test]
    fn only_folders_of_downloads_have_a_valid_key() {
        assert!(valid_key("dQw4w9WgXcQ") && valid_key("dQw4w9WgXcQ.audio") && valid_key("_-_"));
        for k in ["", "..", ".audio", "a/b", "a\\b", "a.b"] {
            assert!(!valid_key(k), "{k}");
        }
        assert!(delete(Path::new("/tmp/..")).is_err());
    }

    fn bytes(n: usize, seed: u8) -> Vec<u8> {
        (0..n).map(|i| (i as u32).wrapping_mul(31).wrapping_add(seed as u32) as u8 ^ (i >> 8) as u8).collect()
    }

    /// "YouTube": another folder served by our own server, refusing after a while when asked to.
    struct Fake {
        server: Server,
        formats: Vec<Value>,
        resolves: u32,
        stop_at: u64,
        stop: Mutex<Option<Stop>>,
        seen: AtomicU32,
        bad_first: bool,
    }

    impl Host for Fake {
        fn resolve(&mut self, id: &str) -> Result<Resolved> {
            self.resolves += 1;
            let s = Saved { entry: Entry { id: id.into(), title: "T".into(), secs: 61, ..Default::default() }, dir: PathBuf::from(id) };
            let mut r = s.resolved(&self.server);
            r.adaptive = self.formats.clone();
            if self.bad_first && self.resolves == 1 {
                for f in &mut r.adaptive {
                    f["url"] = json!(format!("http://127.0.0.1:{}/gone/video", self.server.port));
                }
            }
            Ok(r)
        }
        fn stop(&self) -> Option<Stop> {
            *self.stop.lock().unwrap()
        }
        fn progress(&mut self, _e: &Entry, done: u64) {
            self.seen.fetch_add(1, Ordering::Relaxed);
            if self.stop_at > 0 && done >= self.stop_at {
                *self.stop.lock().unwrap() = Some(Stop::Pause);
            }
        }
        fn thumbnail(&self, _: &str) -> String {
            format!("http://127.0.0.1:{}/none/video", self.server.port)
        }
    }

    fn fake(root: &Path, video: &[u8], audio: &[u8]) -> Fake {
        let src = root.join("source");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("video"), video).unwrap();
        std::fs::write(src.join("audio"), audio).unwrap();
        let mut e = Entry { id: "source".into(), ..Default::default() };
        let server = Server::start().unwrap();
        server.add(&src);
        let at = |n: &str| format!("http://127.0.0.1:{}/source/{n}", server.port);
        let formats = vec![fmt(137, AVC, 1080, video.len(), &at("video")), fmt(140, AAC, 0, audio.len(), &at("audio"))];
        (e.video, e.audio) = (Some(formats[0].clone()), Some(formats[1].clone()));
        crate::fsutil::save_json(&src.join(INFO), &e).unwrap();
        Fake { server, formats, resolves: 0, stop_at: 0, stop: Mutex::new(None), seen: AtomicU32::new(0), bad_first: false }
    }

    #[test]
    fn a_download_stops_goes_on_and_plays() {
        let root = crate::fsutil::temp_dir("downloads");
        let (v, a) = (bytes(30 << 20, 1), bytes(700_001, 2));
        let mut host = fake(&root, &v, &a);
        host.stop_at = 1;
        host.bad_first = true;
        let lib = root.join("lib");
        let e = Entry { id: "abcdefghijk".into(), want_height: 1080, time: 5, ..Default::default() };
        let dir = enqueue(&lib, &e).unwrap();
        assert_eq!(unfinished(&[lib.clone()]).len(), 1);
        // The first addresses are refused: asked for again, and it goes on. Then it is paused.
        assert!(matches!(run(&dir, e, &mut host).unwrap(), Outcome::Stopped(Stop::Pause)));
        assert_eq!(host.resolves, 2);
        let part = std::fs::metadata(dir.join("video")).unwrap().len();
        assert!(part > 0 && part < v.len() as u64 && saved(&[lib.clone()]).is_empty());
        // After a restart: from job.json, the rest only.
        (host.stop_at, host.stop, host.bad_first) = (0, Mutex::new(None), false);
        let again = unfinished(&[lib.clone()]).remove(0);
        assert!(matches!(run(&again.dir, again.entry, &mut host).unwrap(), Outcome::Done(_)));
        assert!(std::fs::read(dir.join("video")).unwrap() == v && std::fs::read(dir.join("audio")).unwrap() == a);
        assert!(unfinished(&[lib.clone()]).is_empty());
        let s = saved(&[lib.clone()]).remove(0);
        assert_eq!((s.entry.height, s.entry.bytes, s.entry.title.as_str()), (1080, (v.len() + a.len()) as u64, "T"));
        // Played: the same formats, their addresses on this TV, no trace of YouTube's.
        assert!(s.entry.video.as_ref().unwrap()["url"].is_null());
        let server = Server::start().unwrap();
        let r = s.resolved(&server);
        assert!(crate::streams::from_tv_client(&r) && r.mpd(Default::default()).unwrap().contains(&format!("127.0.0.1:{}/abcdefghijk/video</BaseURL>", server.port)));
        let http = crate::net::client(Duration::from_secs(5));
        let got = crate::demux::ranged::fetch_range(&http, r.adaptive[0]["url"].as_str().unwrap(), "x", 1000, 2_000_000).unwrap();
        assert!(got == v[1000..=2_000_000]);
        let base = format!("http://127.0.0.1:{}", server.port);
        for bad in ["/abcdefghijk/info.json", "/../lib/abcdefghijk/video", "/other/video", "/"] {
            assert_eq!(http.get(format!("{base}{bad}")).send().unwrap().status(), 404, "{bad}");
        }
        // A file cut short is not a download any more; deleting takes the folder away.
        OpenOptions::new().write(true).open(dir.join("audio")).unwrap().set_len(5).unwrap();
        assert!(saved(&[lib.clone()]).is_empty());
        delete(&dir).unwrap();
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_cancelled_download_leaves_nothing() {
        let root = crate::fsutil::temp_dir("downloads-cancel");
        let mut host = fake(&root, &bytes(100, 1), &bytes(100, 2));
        host.stop = Mutex::new(Some(Stop::Cancel));
        let e = Entry { id: "abc".into(), want_height: 720, ..Default::default() };
        let dir = enqueue(&root.join("lib"), &e).unwrap();
        assert!(matches!(run(&dir, e, &mut host).unwrap(), Outcome::Stopped(Stop::Cancel)));
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!((size_text(95_700_000), size_text(9_440_000), size_text(1_240_000_000), size_text(432_100_000)), ("95.7 MB".into(), "9.4 MB".into(), "1.24 GB".into(), "432 MB".into()));
    }

    /// A real download: `LIVE_ID` (a video id) at `LIVE_HEIGHT`, into `LIVE_DIR`, then read back
    /// from our own server as a player does.
    #[test]
    #[ignore]
    fn live_download() {
        struct Live(crate::session::Session, u64);
        impl Host for Live {
            fn resolve(&mut self, id: &str) -> Result<Resolved> {
                self.0.resolve_tv(id).or_else(|_| self.0.resolve(id))
            }
            fn stop(&self) -> Option<Stop> {
                None
            }
            fn progress(&mut self, _e: &Entry, done: u64) {
                self.1 = done;
            }
        }
        let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
        let root = PathBuf::from(env("LIVE_DIR", &std::env::temp_dir().join("live-download").to_string_lossy()));
        let e = Entry { id: env("LIVE_ID", "jNQXAC9IVRw"), want_height: env("LIVE_HEIGHT", "1080").parse().unwrap(), ..Default::default() };
        let dir = enqueue(&root, &e).unwrap();
        let mut host = Live(crate::session::Session::new().unwrap(), 0);
        let t = std::time::Instant::now();
        assert!(matches!(run(&dir, e, &mut host).unwrap(), Outcome::Done(_)));
        let s = saved(&[root]).remove(0);
        println!("{}p{} {} in {:.1}s, {} captions, thumb {:?}, storyboard {:?}", s.entry.height, s.entry.fps, size_text(s.entry.bytes), t.elapsed().as_secs_f32(), s.entry.captions.len(), s.thumb().is_some(), s.entry.storyboard.is_some());
        assert_eq!(host.1, s.entry.bytes);
        let server = Server::start().unwrap();
        let r = s.resolved(&server);
        for f in &r.adaptive {
            let url = f["url"].as_str().unwrap();
            println!("{url}");
            if env("LIVE_FFPROBE", "") == "1" {
                let o = std::process::Command::new("ffmpeg").env("no_proxy", "127.0.0.1").args(["-v", "error", "-ss", "5", "-i", url, "-t", "5", "-f", "null", "-"]).output().unwrap();
                assert!(o.status.success() && o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
            }
        }
    }
}
