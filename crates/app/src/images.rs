//! Thumbnails: our `plx_ui::tex::Source`. A draw probes a URL; a miss interns it as a PosterKey
//! and queues a fetch; worker threads download + decode; the main thread hands decoded pixels to
//! the render cache (`tex::accept`) and uploads them under the frame budget (`tex::prepare`).

use plx_machine::machine::{PosterKey, PresentHandle};
use plx_machine::present::Present;
use plx_ui::frame::Budget;
use plx_ui::tex::{self, Decoded, PosterError, PosterReady, Tex, Uploader, Warm};
use std::collections::{HashMap, VecDeque};
use std::sync::{Condvar, Mutex};

const WORKERS: usize = 3;
/// A whole thumbnail download.
const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// The picture for a video DeArrow has no thumbnail for: 0 YouTube's default, 1..3 its frame
/// from the start / middle / end (set from the settings every frame).
static DEARROW_FALLBACK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_dearrow_fallback(frame: yt_core::ext::dearrow::FallbackFrame) {
    use yt_core::ext::dearrow::FallbackFrame as F;
    let v = match frame {
        F::Default => 0,
        F::Start => 1,
        F::Middle => 2,
        F::End => 3,
    };
    DEARROW_FALLBACK.store(v, std::sync::atomic::Ordering::Relaxed);
}

fn dearrow_fallback() -> yt_core::ext::dearrow::FallbackFrame {
    use yt_core::ext::dearrow::FallbackFrame as F;
    match DEARROW_FALLBACK.load(std::sync::atomic::Ordering::Relaxed) {
        1 => F::Start,
        2 => F::Middle,
        3 => F::End,
        _ => F::Default,
    }
}
/// Thumbnails are scaled down to at most this width before upload (YouTube serves 640x360+).
const MAX_W: u32 = 480;
/// A failed thumbnail is fetched again after this long, at most this often.
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(60);
const RETRIES: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Queued,
    Ready,
    Failed,
}

struct Entry {
    key: PosterKey,
    status: Status,
    /// The pass a draw last wanted it in; none for one only fetched ahead.
    wanted: Option<u32>,
}

#[derive(Default)]
struct State {
    by_url: HashMap<String, Entry>,
    queue: VecDeque<(PosterKey, String)>,
    /// Counts the passes of the main loop.
    pass: u32,
    done: Vec<PosterReady<PosterKey>>,
    next: u32,
    started: bool,
    /// How often a thumbnail failed in a row, and when last.
    failures: HashMap<String, (u32, std::time::Instant)>,
    /// `net::online_gen` when the failures in `by_url` were last cleared.
    failed_gen: u32,
}

impl State {
    /// The next one to fetch: what was drawn last goes before what has scrolled away since, and
    /// both before what is only fetched ahead; the first asked for goes first.
    fn next_job(&mut self) -> Option<(PosterKey, String)> {
        let mut best: Option<(Option<u32>, usize)> = None;
        for (i, (_, url)) in self.queue.iter().enumerate() {
            let wanted = self.by_url.get(url).and_then(|e| e.wanted);
            if best.is_none_or(|(b, _)| wanted > b) {
                best = Some((wanted, i));
            }
        }
        self.queue.remove(best?.1)
    }
}

/// The files of the last pictures, so that one the render cache let go of (it holds a few dozen
/// textures) comes back from memory, not from the network: scrolling back shows it at once.
#[derive(Default)]
struct Files {
    by_url: HashMap<String, (std::sync::Arc<[u8]>, u64)>,
    bytes: usize,
    clock: u64,
}

/// What they may take together: some three hundred thumbnails.
const FILES_MAX: usize = 10 << 20;

impl Files {
    fn get(&mut self, url: &str) -> Option<std::sync::Arc<[u8]>> {
        self.clock += 1;
        let e = self.by_url.get_mut(url)?;
        e.1 = self.clock;
        Some(e.0.clone())
    }

    fn put(&mut self, url: &str, file: std::sync::Arc<[u8]>) {
        // (One that would throw out many others is not kept.)
        if file.len() > FILES_MAX / 16 {
            return;
        }
        self.clock += 1;
        self.bytes += file.len();
        if let Some((old, _)) = self.by_url.insert(url.to_string(), (file, self.clock)) {
            self.bytes -= old.len();
        }
        while self.bytes > FILES_MAX {
            let Some(url) = self.by_url.iter().min_by_key(|(_, e)| e.1).map(|(u, _)| u.clone()) else { break };
            if let Some((old, _)) = self.by_url.remove(&url) {
                self.bytes -= old.len();
            }
        }
    }
}

static FILES: std::sync::LazyLock<Mutex<Files>> = std::sync::LazyLock::new(Default::default);

pub struct Thumbs {
    st: Mutex<State>,
    cv: Condvar,
}

pub static THUMBS: std::sync::LazyLock<Thumbs> = std::sync::LazyLock::new(|| Thumbs { st: Mutex::new(State::default()), cv: Condvar::new() });

impl Thumbs {
    /// `drawn`: a draw wants it now, it is not only fetched ahead.
    fn request(&self, url: &str, drawn: bool) -> (PosterKey, Status, bool) {
        let mut st = self.st.lock().unwrap();
        // Back online: thumbnails that failed while the network was down are fetched again.
        let gen = crate::net::online_gen();
        if st.failed_gen != gen {
            st.failed_gen = gen;
            st.by_url.retain(|_, e| e.status != Status::Failed);
            st.failures.clear();
        }
        // One that failed otherwise (a server's hiccup) a few more times, a minute apart.
        if st.failures.get(url).is_some_and(|(n, at)| *n <= RETRIES && at.elapsed() >= RETRY_AFTER) && st.by_url.get(url).is_some_and(|e| e.status == Status::Failed) {
            st.by_url.remove(url);
        }
        let wanted = drawn.then_some(st.pass);
        if let Some(e) = st.by_url.get_mut(url) {
            e.wanted = wanted.or(e.wanted);
            return (e.key, e.status, false);
        }
        st.next += 1;
        let k = PosterKey(st.next);
        st.by_url.insert(url.to_string(), Entry { key: k, status: Status::Queued, wanted });
        st.queue.push_back((k, url.to_string()));
        if !st.started {
            st.started = true;
            for i in 0..WORKERS {
                let _ = plx_base::task::spawn(if i == 0 { "thumb0" } else { "thumb" }, || (*THUMBS).work());
            }
        }
        drop(st);
        self.cv.notify_one();
        (k, Status::Queued, true)
    }

    fn work(&'static self) {
        // A blocked address gives up after the connect limit, not the whole 20 s (issue #55).
        let http = match yt_core::net::builder().connect_timeout(yt_core::net::IMAGE_CONNECT_TIMEOUT).timeout(FETCH_TIMEOUT).build() {
            Ok(c) => c,
            Err(_) => return,
        };
        loop {
            let (key, url) = {
                let mut st = self.st.lock().unwrap();
                loop {
                    if let Some(j) = st.next_job() {
                        break j;
                    }
                    st = self.cv.wait(st).unwrap();
                }
            };
            let gen = crate::net::online_gen();
            let result = fetch(&http, &url);
            let mut st = self.st.lock().unwrap();
            let ok = result.is_ok();
            if ok {
                st.failures.remove(&url);
            } else {
                let n = st.failures.get(&url).map_or(0, |f| f.0);
                st.failures.insert(url.clone(), (n + 1, std::time::Instant::now()));
            }
            if !ok && gen != crate::net::online_gen() {
                // Failed across a return online: forgotten, so the next draw fetches it again.
                st.by_url.remove(&url);
            } else if let Some(e) = st.by_url.get_mut(&url) {
                e.status = if ok { Status::Ready } else { Status::Failed };
            }
            st.done.push(PosterReady { key, result });
            drop(st);
            plx_machine::present::wake_from_worker();
        }
    }

    /// Thumbnail URLs currently known (diagnostics).
    pub fn known(&self) -> usize {
        self.st.lock().unwrap().by_url.len()
    }

    /// Main thread, every frame: hand finished decodes to the render cache.
    pub fn deliver(&self) {
        let done = {
            let mut st = self.st.lock().unwrap();
            st.pass = st.pass.wrapping_add(1);
            std::mem::take(&mut st.done)
        };
        for r in done {
            tex::accept(r);
        }
    }
}

fn fetch(http: &reqwest::blocking::Client, url: &str) -> Result<Decoded, PosterError> {
    match fetch_one(http, url) {
        Ok(d) => Ok(d),
        // DeArrow renders crowd thumbnails on demand and often has none yet (204 / 404 / an
        // empty body): fall back to the video's own thumbnail instead of a blank card.
        Err(e) if url.contains("dearrow-thumb") => match url.split("videoID=").nth(1).map(|r| r.split('&').next().unwrap_or(r)) {
            Some(id) if !id.is_empty() => fetch_one(http, &dearrow_fallback().url(id)),
            _ => Err(e),
        },
        Err(e) => Err(e),
    }
}

fn fetch_one(http: &reqwest::blocking::Client, url: &str) -> Result<Decoded, PosterError> {
    #[cfg(feature = "sim")]
    if let Some((w, h, rgba)) = crate::sim::demo::picture(url) {
        if !url.contains("/sb/") {
            crate::aura::note_picture(url, w as u32, h as u32, &rgba);
        }
        return Ok(Decoded { w: w as u16, h: h as u16, rgba: rgba.into_boxed_slice() });
    }
    // The picture of a download, on this TV.
    if let Some(path) = url.strip_prefix(crate::downloads::FILE) {
        let bytes = std::fs::read(path).map_err(|_| PosterError::Fetch)?;
        let (w, h, rgba) = plx_gfx::img::img_decode_owned(&bytes).ok_or(PosterError::Decode)?;
        let (w, h, rgba) = downscale(w, h, rgba);
        crate::aura::note_picture(url, w, h, &rgba);
        return Ok(Decoded { w: w as u16, h: h as u16, rgba: rgba.into_boxed_slice() });
    }
    let kept = FILES.lock().unwrap().get(url);
    let (w, h, rgba) = match kept {
        Some(file) => plx_gfx::img::img_decode_owned(&file).ok_or(PosterError::Decode)?,
        None => {
            let bytes = yt_core::net::get_with_frontend_fallback(http, url, FETCH_TIMEOUT, crate::log).and_then(|r| r.error_for_status()).and_then(|r| r.bytes()).map_err(|_| PosterError::Fetch)?;
            let picture = plx_gfx::img::img_decode_owned(&bytes).ok_or(PosterError::Decode)?;
            FILES.lock().unwrap().put(url, bytes.as_ref().into());
            picture
        }
    };
    // Storyboard sheets also light the bars around a narrow picture (ambient mode).
    if url.contains("/sb/") {
        crate::ambient::note_sheet(url, w, h, &rgba);
    }
    // Storyboard sheets are frame grids: keep full resolution so each frame stays sharp. A
    // channel's banner is asked for at the size it is drawn at.
    let (w, h, rgba) = if url.contains("/sb/") || url.contains("-fcrop64=") { (w, h, rgba) } else { downscale(w, h, rgba) };
    if !url.contains("/sb/") {
        crate::aura::note_picture(url, w, h, &rgba);
    }
    Ok(Decoded { w: w as u16, h: h as u16, rgba: rgba.into_boxed_slice() })
}

/// Box-filter downscale by an integer factor so the texture is at most MAX_W wide.
fn downscale(w: u32, h: u32, rgba: Vec<u8>) -> (u32, u32, Vec<u8>) {
    let f = w.div_ceil(MAX_W).max(1);
    let (nw, nh) = (w / f, h / f);
    if f == 1 || nh == 0 {
        return (w, h, rgba);
    }
    let (f, stride, n) = (f as usize, w as usize * 4, f * f);
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    // Row by row, the way it lies in memory: the sums of `f` rows, then their means.
    let mut sums = vec![[0u32; 4]; nw as usize];
    for rows in rgba.chunks_exact(stride * f).take(nh as usize) {
        sums.fill([0; 4]);
        for row in rows.chunks_exact(stride) {
            for (sum, px) in sums.iter_mut().zip(row.chunks_exact(4 * f)) {
                for p in px.chunks_exact(4) {
                    for c in 0..4 {
                        sum[c] += p[c] as u32;
                    }
                }
            }
        }
        out.extend(sums.iter().flat_map(|s| s.map(|v| (v / n) as u8)));
    }
    (nw, nh, out)
}

impl tex::Source for Thumbs {
    fn probe(&self, _srv: u16, path: &str, _w: i32, _h: i32, _png: bool) -> Option<PosterKey> {
        if path.is_empty() {
            return None;
        }
        let (k, s, _) = self.request(path, true);
        (s == Status::Ready).then_some(k)
    }
    fn warm(&self, _srv: u16, path: &str, _w: i32, _h: i32, _png: bool) -> Warm {
        if path.is_empty() {
            return Warm::Known;
        }
        if self.request(path, false).2 { Warm::Claimed } else { Warm::Known }
    }
    /// The cards the row is about to show: only while nothing else waits.
    fn warm_ahead(&self, srv: u16, path: &str, w: i32, h: i32, png: bool) -> Warm {
        let st = self.st.lock().unwrap();
        if !st.queue.is_empty() && !st.by_url.contains_key(path) {
            return Warm::Full;
        }
        drop(st);
        self.warm(srv, path, w, h, png)
    }
    fn logo(&self, _srv: u16, _logo: &str) -> Option<PosterKey> {
        None
    }
    fn logo_warm(&self, _srv: u16, _logo: &str) -> Warm {
        Warm::Known
    }
    fn failed(&self, _srv: u16, path: &str, _w: i32, _h: i32, _png: bool) -> bool {
        self.st.lock().unwrap().by_url.get(path).is_some_and(|e| e.status == Status::Failed)
    }
    fn unresident(&self, key: PosterKey, _refused: bool) {
        // Evicted: forget it so a later draw fetches again. A failed fetch stays known as failed
        // (forgetting it would download it again on every draw, forever).
        self.st.lock().unwrap().by_url.retain(|_, e| e.key != key || e.status == Status::Failed);
    }
    fn idle(&self) -> bool {
        let st = self.st.lock().unwrap();
        st.queue.is_empty() && st.done.is_empty()
    }
}

/// The GL half of the cache (plx-native's `GfxUploader`).
pub struct GfxUploader;

impl Uploader for GfxUploader {
    fn upload(&mut self, d: &Decoded) -> Tex {
        let id = plx_gfx::img::img_upload_rgba(d.rgba.as_ptr(), d.w as i32, d.h as i32);
        Tex { id, w: d.w, h: d.h }
    }
    fn warm(&mut self, t: Tex) {
        if t.id != 0 {
            plx_gfx::gfx::warm_tex(t.id);
        }
    }
    fn free(&mut self, t: Tex) {
        if t.id != 0 {
            plx_gfx::gfx::delete_tex(t.id);
        }
    }
}

/// Called from the Rig's per-frame `prepare`.
pub fn prepare(b: &mut Budget, present: &mut Present) {
    tex::prepare(b, &mut GfxUploader, &mut PresentHandle(present), crate::now_us);
}

#[cfg(test)]
mod tests {
    use super::*;
    use plx_ui::tex::Source;

    #[test]
    fn what_is_on_screen_is_fetched_first() {
        let t = Thumbs { st: Mutex::new(State { started: true, ..Default::default() }), cv: Condvar::new() };
        t.request("ahead", false);
        t.request("gone", true);
        t.deliver();
        t.request("seen 1", true);
        t.request("seen 2", true);
        assert!(matches!(t.warm_ahead(0, "next", 0, 0, false), Warm::Full), "something waits");
        let order: Vec<String> = std::iter::from_fn(|| t.st.lock().unwrap().next_job()).map(|j| j.1).collect();
        assert_eq!(order, ["seen 1", "seen 2", "gone", "ahead"]);
        assert!(matches!(t.warm_ahead(0, "next", 0, 0, false), Warm::Claimed));
    }

    #[test]
    fn the_files_kept_stay_under_their_limit() {
        let mut f = Files::default();
        let file = |n: usize| -> std::sync::Arc<[u8]> { vec![0u8; n].into() };
        for i in 0..40 {
            f.put(&i.to_string(), file(FILES_MAX / 20));
            f.get("0");
        }
        assert!(f.bytes <= FILES_MAX && f.by_url.len() == 20);
        assert!(f.get("0").is_some() && f.get("39").is_some() && f.get("1").is_none(), "the one used longest ago goes");
        f.put("0", file(10));
        assert_eq!(f.bytes, f.by_url.values().map(|e| e.0.len()).sum::<usize>());
        f.put("big", file(FILES_MAX));
        assert!(f.get("big").is_none());
    }

    #[test]
    fn a_picture_is_scaled_to_the_means_of_its_squares() {
        // 1000 wide: by three, one column and one row left over.
        let (w, h) = (1000u32, 7u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % w % 3 * 30) as u8, (i / w % 3 * 60) as u8, 9, 255]).collect();
        let (nw, nh, out) = downscale(w, h, rgba);
        assert_eq!((nw, nh, out.len()), (333, 2, 333 * 2 * 4));
        assert!(out.chunks(4).all(|p| p == [30, 60, 9, 255]));
        assert_eq!(downscale(480, 1, vec![7; 480 * 4]), (480, 1, vec![7; 480 * 4]));
    }
}
