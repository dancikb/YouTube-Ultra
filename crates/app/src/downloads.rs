//! Downloads in the app: the list of jobs and its worker, what the Downloads tab shows, and the
//! finished videos handed to the player (`yt_core::downloads` does the fetching and storing).

use crate::i18n::tr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use yt_core::downloads::{self as dl, Entry, Kind, Outcome, Saved, Server, Stop};
use yt_core::model::{Endpoint, Item, ItemKind, Page, Shelf};

/// The id of a card that stands for a download still running begins with this.
pub const JOB_ID: &str = "job:";

#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    Waiting,
    Running,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub entry: Entry,
    dir: PathBuf,
    pub done: u64,
    pub state: JobState,
}

impl Job {
    pub fn percent(&self) -> u8 {
        (self.done * 100).checked_div(self.entry.bytes).unwrap_or(0).min(100) as u8
    }

    /// "Downloading video  ·  9.4 MB of 32.6 MB".
    pub fn text(&self) -> String {
        match &self.state {
            JobState::Failed(why) => why.clone(),
            JobState::Waiting => tr("Waiting to download").to_string(),
            JobState::Running if self.entry.bytes == 0 => tr("Starting the download").to_string(),
            JobState::Running => tr("{} of {}").replacen("{}", &dl::size_text(self.done), 1).replacen("{}", &dl::size_text(self.entry.bytes), 1),
        }
    }
}

/// What the screens see of it, copied when it changed.
#[derive(Debug, Clone, Default)]
pub struct View {
    pub saved: Vec<Saved>,
    pub jobs: Vec<Job>,
}

impl View {
    pub fn saved(&self, id: &str) -> Option<&Saved> {
        self.saved.iter().find(|s| s.entry.id == id && !s.entry.is_audio()).or_else(|| self.saved.iter().find(|s| s.entry.id == id))
    }

    pub fn job(&self, key: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.entry.key() == key)
    }

    /// A job for the video, as video or sound.
    pub fn job_of(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.entry.id == id)
    }

    pub fn bytes(&self) -> u64 {
        self.saved.iter().map(|s| s.entry.bytes).sum::<u64>() + self.jobs.iter().map(|j| j.done).sum::<u64>()
    }
}

#[derive(Default)]
struct State {
    view: View,
    changed: bool,
    /// Said to the viewer once: a download that ended, and how.
    notes: Vec<String>,
    stop: Option<(String, Stop)>,
    worker: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();
/// A video is streaming, and downloads wait for it ("Download while watching" off).
static HOLD: AtomicBool = AtomicBool::new(false);
/// The viewer opened a sound-only download: videos with one play as sound until another card is opened.
static AS_AUDIO: AtomicBool = AtomicBool::new(false);

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(STATE.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(Default::default))
}

fn changed() {
    with(|s| s.changed = true);
    WAKE.notify_all();
    plx_machine::present::wake_from_worker();
}

/// A download is running or waiting its turn.
pub fn busy() -> bool {
    STATE.lock().unwrap().as_ref().is_some_and(|s| s.view.jobs.iter().any(|j| matches!(j.state, JobState::Running | JobState::Waiting)))
}

/// The list and what to say, when anything changed since the last call.
pub fn take() -> Option<(View, Vec<String>)> {
    with(|s| std::mem::take(&mut s.changed).then(|| (s.view.clone(), std::mem::take(&mut s.notes))))
}

/// Looks at the drives again: at start, and when the Downloads tab is opened (a USB drive may have
/// been plugged in or pulled out). Downloads that were not finished go on.
pub fn rescan() {
    #[cfg(feature = "sim")]
    if crate::sim::demo::on() {
        demo_start();
        return;
    }
    let _ = plx_base::task::spawn("dl-scan", || {
        let roots = dl::roots();
        let (saved, open) = (dl::saved(&roots), dl::unfinished(&roots));
        let work = with(|s| {
            s.view.saved = saved;
            for u in open {
                if s.view.job(&u.entry.key()).is_none() {
                    s.view.jobs.push(Job { entry: u.entry, dir: u.dir, done: 0, state: JobState::Waiting });
                }
            }
            s.view.jobs.iter().any(|j| j.state == JobState::Waiting)
        });
        changed();
        if work {
            start_worker();
        }
    });
}

/// The qualities offered for a download.
pub const QUALITIES: [u32; 6] = [2160, 1440, 1080, 720, 480, 360];

/// The best quality this TV can play from a file: above 1080p YouTube has VP9 and AV1 only, which
/// need the app's own playback engine.
pub fn max_height() -> u32 {
    #[cfg(not(feature = "sim"))]
    if !crate::feed::FeedPlayer::available() {
        return 1080;
    }
    2160
}

/// Where new downloads go.
pub fn root(usb: bool) -> Result<PathBuf, &'static str> {
    if !usb {
        return Ok(yt_core::paths::data_file(dl::DIR));
    }
    yt_core::backup::usb_dirs().into_iter().next().map(|d| d.join(dl::USB_DIR)).ok_or("No USB drive is plugged in. Choose where downloads go in Settings.")
}

/// Free space where new downloads go, less what is always kept free.
pub fn free(usb: bool) -> Option<u64> {
    #[cfg(feature = "sim")]
    if crate::sim::demo::on() {
        return Some(3_410_000_000);
    }
    // Asked for by a page drawn every frame: looked up every few seconds.
    static LAST: Mutex<Option<(bool, std::time::Instant, Option<u64>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, _, v)) = last.filter(|(u, at, _)| *u == usb && at.elapsed().as_secs() < 4) {
        return v;
    }
    let v = root(usb).ok().and_then(|p| {
        let there = p.ancestors().find(|a| a.exists())?.to_path_buf();
        dl::free_bytes(&there).map(|b| b.saturating_sub(dl::KEEP_FREE))
    });
    *last = Some((usb, std::time::Instant::now(), v));
    v
}

/// Adds downloads; the number that are new. One that is there already is left alone (another
/// quality of it is fetched anew).
pub fn add(entries: Vec<Entry>, usb: bool) -> Result<usize, String> {
    let root = root(usb).map_err(|e| tr(e).to_string())?;
    let mut n = 0;
    for mut e in entries {
        let key = e.key();
        let there = with(|s| s.view.job(&key).is_some() || s.view.saved.iter().any(|x| x.entry.key() == key && (e.is_audio() || x.entry.want_height == e.want_height)));
        if there {
            continue;
        }
        e.time = yt_core::fsutil::now_secs();
        let dir = if demo() {
            PathBuf::from(&key)
        } else {
            remove_saved(&key);
            dl::enqueue(&root, &e).map_err(|err| format!("{err:#}"))?
        };
        with(|s| s.view.jobs.push(Job { entry: e, dir, done: 0, state: JobState::Waiting }));
        n += 1;
    }
    changed();
    start_worker();
    Ok(n)
}

fn demo() -> bool {
    #[cfg(feature = "sim")]
    return crate::sim::demo::on();
    #[cfg(not(feature = "sim"))]
    false
}

fn remove_saved(key: &str) {
    let gone = with(|s| s.view.saved.iter().position(|x| x.entry.key() == key).map(|i| s.view.saved.remove(i)));
    if let Some(g) = gone.filter(|_| !demo()) {
        if let Err(e) = dl::delete(&g.dir) {
            crate::log(&format!("downloads: {e:#}"));
        }
    }
}

/// Deletes a finished download, or stops and forgets one under way.
pub fn remove(key: &str) {
    remove_saved(key);
    let idle = with(|s| {
        let i = s.view.jobs.iter().position(|j| j.entry.key() == key)?;
        if s.view.jobs[i].state == JobState::Running {
            s.stop = Some((key.to_string(), Stop::Cancel));
        }
        let j = s.view.jobs.remove(i);
        (j.state != JobState::Running).then_some(j)
    });
    if let Some(j) = idle.filter(|_| !demo()) {
        let _ = dl::delete(&j.dir);
    }
    changed();
}

pub fn remove_all() {
    let keys: Vec<String> = with(|s| s.view.saved.iter().map(|x| x.entry.key()).chain(s.view.jobs.iter().map(|j| j.entry.key())).collect());
    keys.iter().for_each(|k| remove(k));
}

/// A failed download goes on from where it stopped.
pub fn retry(key: &str) {
    with(|s| {
        if let Some(j) = s.view.jobs.iter_mut().find(|j| j.entry.key() == key && matches!(j.state, JobState::Failed(_))) {
            j.state = JobState::Waiting;
        }
    });
    changed();
    start_worker();
}

/// Every frame: whether downloads wait because a video streams from YouTube.
pub fn hold(on: bool) {
    if HOLD.swap(on, Ordering::Relaxed) != on {
        WAKE.notify_all();
    }
}

fn start_worker() {
    if demo() || with(|s| std::mem::replace(&mut s.worker, true)) {
        return;
    }
    if plx_base::task::spawn("downloads", work).is_none() {
        with(|s| s.worker = false);
    }
}

fn work() {
    let mut session = None;
    loop {
        let job = {
            let mut g = STATE.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                let s = g.get_or_insert_with(Default::default);
                match s.view.jobs.iter_mut().find(|j| j.state == JobState::Waiting) {
                    None => {
                        s.worker = false;
                        return;
                    }
                    Some(j) if !HOLD.load(Ordering::Relaxed) => {
                        j.state = JobState::Running;
                        s.stop = None;
                        s.changed = true;
                        break j.clone();
                    }
                    Some(_) => g = WAKE.wait(g).unwrap_or_else(|p| p.into_inner()),
                }
            }
        };
        plx_machine::present::wake_from_worker();
        let key = job.entry.key();
        crate::log(&format!("downloads: {key}: starting ({})", job.dir.display()));
        let mut host = Fetch { key: &key, session: &mut session };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dl::run(&job.dir, job.entry.clone(), &mut host))).unwrap_or_else(|_| Err(anyhow::anyhow!("the worker panicked")));
        with(|s| {
            let at = s.view.jobs.iter().position(|j| j.entry.key() == key);
            match r {
                Ok(Outcome::Done(entry)) => {
                    crate::log(&format!("downloads: {key}: done, {}p, {}", entry.height, dl::size_text(entry.bytes)));
                    match at {
                        Some(i) => {
                            s.view.jobs.remove(i);
                            // (One that came by itself does not speak up over what is watched.)
                            if !entry.auto {
                                s.notes.push(tr("Downloaded: {}").replace("{}", &entry.title));
                            }
                            s.view.saved.insert(0, Saved { entry, dir: job.dir });
                        }
                        // Cancelled in its last moment.
                        None => drop(dl::delete(&job.dir)),
                    }
                }
                Ok(Outcome::Stopped(why)) => {
                    if let Some(i) = at.filter(|_| why == Stop::Pause) {
                        s.view.jobs[i].state = JobState::Waiting;
                    }
                }
                Err(e) => {
                    crate::log(&format!("downloads: {key}: {e:#}"));
                    match at {
                        Some(i) => {
                            let why = crate::net::classify(&format!("{e:#}")).map_or_else(|| e.to_string(), |n| tr(n.title()).to_string());
                            if !s.view.jobs[i].entry.auto {
                                s.notes.push(tr("Could not download {}").replace("{}", &s.view.jobs[i].entry.title));
                            }
                            s.view.jobs[i].state = JobState::Failed(why);
                        }
                        None => drop(dl::delete(&job.dir)),
                    }
                    session = None;
                }
            }
        });
        changed();
    }
}

/// The worker's side of `yt_core::downloads::run`: a session of its own, so a page or a video
/// loading never waits for a download.
struct Fetch<'a> {
    key: &'a str,
    session: &'a mut Option<yt_core::session::Session>,
}

impl dl::Host for Fetch<'_> {
    fn resolve(&mut self, id: &str) -> anyhow::Result<yt_core::streams::Resolved> {
        let mut s = match self.session.take() {
            Some(s) => s,
            None => yt_core::session::Session::new()?,
        };
        // The TV client first: its addresses are not cut off partway.
        let r = s.resolve_tv(id).or_else(|_| s.resolve(id))?;
        *self.session = Some(s);
        Ok(r)
    }
    fn stop(&self) -> Option<Stop> {
        let asked = with(|s| s.stop.as_ref().filter(|(k, _)| k == self.key).map(|(_, w)| *w));
        asked.or_else(|| HOLD.load(Ordering::Relaxed).then_some(Stop::Pause))
    }
    fn progress(&mut self, e: &Entry, done: u64) {
        with(|s| {
            if let Some(j) = s.view.jobs.iter_mut().find(|j| j.entry.key() == self.key) {
                (j.entry, j.done) = (e.clone(), done);
            }
            s.changed = true;
        });
        plx_machine::present::wake_from_worker();
    }
}

// ---------- the Downloads tab ----------

fn picture(id: &str, dir: &Path) -> String {
    #[cfg(feature = "sim")]
    if demo() {
        return crate::sim::demo::thumb(id);
    }
    let f = dir.join("thumb.jpg");
    if f.exists() { format!("{FILE}{}", f.display()) } else { format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg") }
}

/// A picture on this TV, as the picture loader (`images.rs`) takes it.
pub const FILE: &str = "file://";

fn item(e: &Entry, dir: &Path, id: String, line: String, progress: Option<u8>) -> Item {
    Item {
        kind: if e.kind == Kind::Short { ItemKind::Short } else { ItemKind::Video },
        id,
        title: e.title.clone(),
        lines: vec![e.author.clone(), line].into_iter().filter(|l| !l.is_empty()).collect(),
        channel: Some(e.author.clone()).filter(|a| !a.is_empty()),
        channel_id: Some(e.channel_id.clone()).filter(|a| !a.is_empty()),
        thumbnail: Some(picture(&e.id, dir)),
        badge: (e.secs > 0).then(|| yt_core::local_playlists::duration_text(e.secs)),
        progress,
        endpoint: Some(Endpoint::Watch { video_id: e.id.clone(), playlist_id: None, params: None }),
        ..Default::default()
    }
}

/// The tab's page: what is being downloaded, then the videos, Shorts, sound and each playlist.
pub fn page(v: &View) -> Page {
    let mut shelves = Vec::new();
    let mut shelf = |title: String, items: Vec<Item>| {
        if !items.is_empty() {
            shelves.push(Shelf { title, items, ..Default::default() });
        }
    };
    let jobs = v.jobs.iter().map(|j| Item { lines: vec![j.text()], ..item(&j.entry, &j.dir, format!("{JOB_ID}{}", j.entry.key()), String::new(), Some(j.percent().max(1)))});
    shelf(tr("Downloading").into(), jobs.collect());
    let saved = |keep: &dyn Fn(&Entry) -> bool| -> Vec<Item> {
        v.saved
            .iter()
            .filter(|s| keep(&s.entry))
            .map(|s| {
                let size = dl::size_text(s.entry.bytes);
                let line = if s.entry.is_audio() { size } else { format!("{}p \u{2022} {size}", s.entry.height) };
                item(&s.entry, &s.dir, s.entry.key(), line, None)
            })
            .collect()
    };
    shelf(tr("Videos").into(), saved(&|e| e.kind == Kind::Video && e.playlist.is_none()));
    let mut lists: Vec<(String, String)> = Vec::new();
    for p in v.saved.iter().filter_map(|s| s.entry.playlist.clone()) {
        if !lists.iter().any(|l| l.0 == p.0) {
            lists.push(p);
        }
    }
    for (id, title) in lists {
        shelf(title, saved(&|e| e.kind != Kind::Audio && e.playlist.as_ref().is_some_and(|p| p.0 == id)));
    }
    shelf(tr("Shorts").into(), saved(&|e| e.kind == Kind::Short && e.playlist.is_none()));
    shelf(tr("Audio").into(), saved(&|e| e.is_audio()));
    Page { shelves, ..Default::default() }
}

/// The key of the download a card stands for: a finished one's, or one under way.
pub fn card_key(item_id: &str) -> &str {
    item_id.strip_prefix(JOB_ID).unwrap_or(item_id)
}

/// A card was opened: a sound-only download plays as sound, and the ones after it too.
pub fn opened(item_id: &str) {
    AS_AUDIO.store(item_id.ends_with(".audio"), Ordering::Relaxed);
}

/// The video plays as sound alone, from its sound-only download.
pub fn as_audio(id: &str) -> bool {
    AS_AUDIO.load(Ordering::Relaxed) && with(|s| s.view.saved.iter().any(|x| x.entry.id == id && x.entry.is_audio()))
}

pub fn is_saved(id: &str) -> bool {
    with(|s| s.view.saved.iter().any(|x| x.entry.id == id && !x.entry.is_audio()))
}

// ---------- the player ----------

/// The finished download of a video as its streams, on this TV: its picture and sound, or for
/// audio only the sound (of either kind of download). `None`: it is streamed.
pub fn local(id: &str, audio_only: bool) -> Option<yt_core::streams::Resolved> {
    static SERVER: OnceLock<Option<Server>> = OnceLock::new();
    let s = with(|s| {
        let of = |audio: bool| s.view.saved.iter().find(|x| x.entry.id == id && x.entry.is_audio() == audio).cloned();
        if audio_only { of(true).or_else(|| of(false)) } else { of(false) }
    })?;
    if !["video", "audio"].iter().any(|n| s.dir.join(n).exists()) {
        crate::log(&format!("downloads: {id}: its files are gone (drive pulled out?); streaming it"));
        return None;
    }
    let server = SERVER.get_or_init(|| Server::start().map_err(|e| crate::log(&format!("downloads: no local server: {e:#}"))).ok()).as_ref()?;
    crate::log(&format!("downloads: {id}: playing the copy on this TV ({}p)", s.entry.height));
    Some(s.resolved(server))
}

// ---------- demo content ----------

#[cfg(feature = "sim")]
fn demo_start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        with(|s| s.view = crate::sim::demo::downloads());
        let _ = plx_base::task::spawn("dl-demo", || loop {
            std::thread::sleep(std::time::Duration::from_millis(400));
            let moved = with(|s| {
                let Some(i) = s.view.jobs.iter().position(|j| !matches!(j.state, JobState::Failed(_))) else { return false };
                let j = &mut s.view.jobs[i];
                j.state = JobState::Running;
                if j.entry.bytes == 0 {
                    (j.entry.bytes, j.entry.height) = (148_300_000, j.entry.want_height);
                }
                j.done += 1_700_000;
                if j.done >= j.entry.bytes {
                    let j = s.view.jobs.remove(i);
                    s.notes.push(tr("Downloaded: {}").replace("{}", &j.entry.title));
                    s.view.saved.insert(0, Saved { entry: j.entry, dir: j.dir });
                }
                true
            });
            if moved {
                changed();
            }
        });
    });
    changed();
}

#[cfg(feature = "sim")]
impl View {
    pub fn demo(saved: Vec<Entry>, jobs: Vec<Entry>) -> View {
        View {
            saved: saved.into_iter().map(|entry| Saved { dir: PathBuf::from(entry.key()), entry }).collect(),
            jobs: jobs.into_iter().map(|entry| Job { dir: PathBuf::from(entry.key()), done: entry.bytes / 4, state: JobState::Waiting, entry }).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: &str, kind: Kind, playlist: Option<&str>) -> Saved {
        Saved { entry: Entry { id: id.into(), title: id.into(), kind, height: 1080, bytes: 95_700_000, secs: 61, playlist: playlist.map(|p| (p.into(), p.into())), ..Default::default() }, dir: PathBuf::from(id) }
    }

    #[test]
    fn the_tab_groups_downloads_and_every_card_has_an_id_of_its_own() {
        let v = View {
            saved: vec![saved("a", Kind::Video, None), saved("a", Kind::Audio, None), saved("b", Kind::Short, None), saved("c", Kind::Video, Some("Trip"))],
            jobs: vec![Job { entry: Entry { id: "d".into(), bytes: 200, ..Default::default() }, dir: PathBuf::new(), done: 50, state: JobState::Running }],
        };
        let p = page(&v);
        assert_eq!(p.shelves.iter().map(|s| s.items.len()).collect::<Vec<_>>(), [1, 1, 1, 1, 1]);
        assert_eq!(p.shelves[0].items[0].progress, Some(25));
        let mut ids: Vec<&str> = p.shelves.iter().flat_map(|s| s.items.iter().map(|i| i.id.as_str())).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids, ["a", "a.audio", "b", "c", "job:d"]);
        assert_eq!((card_key("job:a.audio"), card_key("a")), ("a.audio", "a"));
        assert_eq!(p.shelves[1].items[0].lines, ["1080p \u{2022} 95.7 MB"]);
        assert!(v.saved("a").is_some_and(|s| !s.entry.is_audio()));
    }
}
