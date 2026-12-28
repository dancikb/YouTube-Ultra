//! The "aura" background: the page takes the colour of the video the focus is on, dark enough to
//! read white text on, and eases from one to the next.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// The page colour for a picture (`rgba`, `w` x `h`): its liveliest hue, dark.
pub fn page_colour(w: u32, h: u32, rgba: &[u8]) -> [f32; 3] {
    let n = (w as usize * h as usize).min(rgba.len() / 4);
    // Every few pixels are enough for one colour.
    let step = (n / 2000).max(1);
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for px in rgba[..n * 4].chunks_exact(4).step_by(step) {
        let c = [px[0], px[1], px[2]].map(|v| v as f32 / 255.0);
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let k = 0.02 + (hi - lo);
        for i in 0..3 {
            sum[i] += c[i] * k;
        }
        weight += k;
    }
    if weight <= 0.0 {
        return [0.0; 3];
    }
    let c = sum.map(|v| v / weight);
    let grey = (c[0] + c[1] + c[2]) / 3.0;
    let c = c.map(|v| (grey + (v - grey) * 1.4).max(0.0));
    let light = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let hi = c[0].max(c[1]).max(c[2]);
    // The brightest channel and the light the eye sees each have a ceiling.
    let k = (0.21 / hi.max(0.01)).min(0.095 / light.max(0.005)).min(0.6);
    c.map(|v| v * k)
}

/// The colours of the pictures fetched, by address.
static SEEN: LazyLock<Mutex<HashMap<String, [f32; 3]>>> = LazyLock::new(Default::default);
/// Kept at most: a colour forgotten is only one the page does not take.
const KEEP: usize = 2000;
/// The page gets two thirds of the way to a new colour in this time.
const EASE_MS: f32 = 200.0;

/// A thumbnail was decoded (any of the picture workers).
pub fn note_picture(url: &str, w: u32, h: u32, rgba: &[u8]) {
    let c = page_colour(w, h, rgba);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() >= KEEP {
        seen.clear();
    }
    seen.insert(url.to_string(), c);
}

struct Page {
    /// The picture of the card the focus is on, or was on last.
    thumb: String,
    now: [f32; 3],
    to: [f32; 3],
    last_ms: u32,
}

thread_local! {
    static PAGE: RefCell<Page> = const { RefCell::new(Page { thumb: String::new(), now: START, to: START, last_ms: 0 }) };
}

/// The page's colour before any picture is there.
pub const START: [f32; 3] = [0.045, 0.045, 0.075];

/// Card drawing: the focus is on the card with this picture.
pub fn focus(thumb: &str) {
    PAGE.with(|p| {
        let p = &mut *p.borrow_mut();
        if !thumb.is_empty() && p.thumb != thumb {
            p.thumb = thumb.to_string();
        }
    });
}

/// The page's colour now. Once a frame, while "aura" is the background.
pub fn step(now_ms: u32) -> (f32, f32, f32) {
    PAGE.with(|p| {
        let p = &mut *p.borrow_mut();
        if let Some(c) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(&p.thumb) {
            p.to = *c;
        }
        let dt = now_ms.wrapping_sub(p.last_ms).min(50) as f32;
        p.last_ms = now_ms;
        if p.now != p.to {
            p.now = eased(p.now, p.to, dt);
            crate::ui::animating();
        }
        (p.now[0], p.now[1], p.now[2])
    })
}

/// `now` moved on towards `to` by `dt` ms; exactly there once no eye sees the rest.
fn eased(now: [f32; 3], to: [f32; 3], dt: f32) -> [f32; 3] {
    let k = 1.0 - (-dt / EASE_MS).exp();
    let next: [f32; 3] = std::array::from_fn(|i| now[i] + (to[i] - now[i]) * k);
    if (0..3).all(|i| (next[i] - to[i]).abs() < 0.001) { to } else { next }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(c: [u8; 3]) -> Vec<u8> {
        [c[0], c[1], c[2], 255].repeat(64 * 36)
    }

    #[test]
    fn follows_the_pictures_hue_and_stays_dark() {
        let red = page_colour(64, 36, &flat([230, 30, 30]));
        assert!(red[0] > red[1] * 2.0 && red[0] > red[2] * 2.0, "{red:?}");
        for c in [[255, 255, 255], [255, 255, 0], [0, 255, 255], [255, 0, 0], [0, 0, 255]] {
            let p = page_colour(64, 36, &flat(c));
            let light = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            assert!(light < 0.15 && p.iter().all(|v| (0.0..=0.25).contains(v)), "{c:?}: {p:?}");
        }
    }

    #[test]
    fn eases_to_a_new_colour_and_arrives() {
        let (mut c, to) = ([0.0, 0.1, 0.0], [0.2, 0.0, 0.1]);
        c = eased(c, to, 16.0);
        assert!(c[0] > 0.0 && c[0] < 0.05 && c[1] < 0.1);
        for _ in 0..120 {
            c = eased(c, to, 16.0);
        }
        assert_eq!(c, to, "at rest: no more frames");
    }

    #[test]
    fn a_black_or_broken_picture_gives_black() {
        assert!(page_colour(64, 36, &flat([0, 0, 0])).iter().all(|v| *v < 0.02));
        assert_eq!(page_colour(64, 36, &[]), [0.0; 3]);
    }

    #[test]
    fn a_small_bright_part_beats_a_grey_rest() {
        let mut px = flat([90, 90, 90]);
        for p in px.chunks_mut(4).take(64 * 12) {
            p.copy_from_slice(&[20, 40, 240, 255]);
        }
        let c = page_colour(64, 36, &px);
        assert!(c[2] > c[0] * 1.5, "{c:?}");
    }
}
