//! The "aura" background: a slowly turning gradient in the colours of the video the focus is on,
//! dark enough to read white text on. It eases from one video's colours to the next's.

use crate::motion::Level;
use plx_ui::{Painter, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// The gradient's corners: top left, top right, bottom right, bottom left.
pub type Corners = [[f32; 3]; 4];

/// The gradient for a picture (`rgba`, `w` x `h`): each quarter's liveliest hue, dark.
pub fn page_colours(w: u32, h: u32, rgba: &[u8]) -> Corners {
    let (w, h) = (w as usize, h as usize);
    // The light falls from one corner to the one across, and hues part: a picture of one colour
    // makes a gradient too.
    const LIGHT: [f32; 4] = [1.45, 0.9, 0.25, 0.9];
    const TURN: [f32; 4] = [0.0, 0.22, 0.0, -0.22];
    std::array::from_fn(|i| {
        let (right, low) = (i == 1 || i == 2, i >= 2);
        let c = colour(w, h, rgba, (if right { w / 2 } else { 0 }, if low { h / 2 } else { 0 }));
        let s = TURN[i].abs();
        std::array::from_fn(|k| {
            let next = c[if TURN[i] >= 0.0 { (k + 1) % 3 } else { (k + 2) % 3 }];
            (c[k] * (1.0 - s) + next * s) * LIGHT[i]
        })
    })
}

/// The liveliest hue of the quarter that starts at `from`, dark.
fn colour(w: usize, h: usize, rgba: &[u8], from: (usize, usize)) -> [f32; 3] {
    // Some hundred pixels are enough for one colour.
    let step = ((w * h / 4) as f32 / 600.0).sqrt().max(1.0) as usize;
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for y in (from.1..from.1 + h / 2).step_by(step) {
        for x in (from.0..from.0 + w / 2).step_by(step) {
            let Some(px) = rgba.get((y * w + x) * 4..(y * w + x) * 4 + 3) else { continue };
            let c = [px[0], px[1], px[2]].map(|v| v as f32 / 255.0);
            let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
            let k = 0.02 + (hi - lo);
            for i in 0..3 {
                sum[i] += c[i] * k;
            }
            weight += k;
        }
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
static SEEN: LazyLock<Mutex<HashMap<String, Corners>>> = LazyLock::new(Default::default);
/// Kept at most: colours forgotten are only some the page does not take.
const KEEP: usize = 2000;
/// The page gets two thirds of the way to new colours in this time.
const EASE_MS: f32 = 200.0;
/// The colours go once round the screen in this time.
const ROUND_MS: f32 = 24_000.0;
/// While nothing else moves, the gradient is drawn this often: enough for something this slow, and
/// a good part of the TV's time stays free.
const DRIFT_FRAME_MS: u32 = 50;
/// While nothing else moves, glass takes the gradient's new colours this often only: blurring what
/// is behind it is the dearest part of a frame.
pub const GLASS_MS: u32 = 250;

/// The gradient stands still this long after the last key.
pub const AWAKE_MS: u32 = 5 * 60_000;

/// A thumbnail was decoded (any of the picture workers).
pub fn note_picture(url: &str, w: u32, h: u32, rgba: &[u8]) {
    let c = page_colours(w, h, rgba);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() >= KEEP {
        seen.clear();
    }
    seen.insert(url.to_string(), c);
}

struct Page {
    /// "aura" is the background.
    on: bool,
    /// The picture of the card the focus is on, or was on last.
    thumb: String,
    now: Corners,
    to: Corners,
    /// How far the colours have gone round, in corners.
    turn: f32,
    turning: bool,
    /// Drawn in the last frame: a video or a held page has none of it.
    drawn: bool,
    last_ms: u32,
}

thread_local! {
    static PAGE: RefCell<Page> = const {
        RefCell::new(Page { on: false, thumb: String::new(), now: FIRST, to: FIRST, turn: 0.0, turning: false, drawn: false, last_ms: 0 })
    };
}

/// The page's colour before any picture is there: its name's sample in the settings.
pub const START: [f32; 3] = [0.045, 0.045, 0.075];
const FIRST: Corners = [[0.06, 0.05, 0.11], [0.03, 0.05, 0.09], [0.015, 0.015, 0.03], [0.05, 0.03, 0.08]];

/// Card drawing: the focus is on the card with this picture.
pub fn focus(thumb: &str) {
    PAGE.with(|p| {
        let p = &mut *p.borrow_mut();
        if !thumb.is_empty() && p.thumb != thumb {
            p.thumb = thumb.to_string();
        }
    });
}

/// Another background is in use.
pub fn off() {
    PAGE.with(|p| p.borrow_mut().on = false);
}

/// One frame while "aura" is the background: the gradient's middle colour, for what has to be of
/// one colour.
pub fn step(now_ms: u32) -> (f32, f32, f32) {
    PAGE.with(|p| {
        let p = &mut *p.borrow_mut();
        p.on = true;
        if let Some(c) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(&p.thumb) {
            p.to = *c;
        }
        let dt = now_ms.wrapping_sub(p.last_ms).min(100) as f32;
        p.last_ms = now_ms;
        if p.now != p.to {
            p.now = eased(p.now, p.to, dt);
            crate::ui::animating();
        }
        if p.turning {
            p.turn = (p.turn + dt * 4.0 / ROUND_MS * speed(crate::motion::level())).rem_euclid(4.0);
        }
        let c = at(&turned(&p.now, p.turn), 0.5, 0.5);
        (c[0], c[1], c[2])
    })
}

fn speed(level: Level) -> f32 {
    match level {
        Level::Still => 0.0,
        Level::Calm => 0.5,
        Level::Lively => 1.0,
        Level::Bouncy => 1.6,
    }
}

/// Every loop pass. `awake`: somebody may be looking. True: the gradient has moved enough since
/// the last frame (`since_ms` ago) to be drawn again.
pub fn due(awake: bool, since_ms: u32) -> bool {
    PAGE.with(|p| {
        let p = &mut *p.borrow_mut();
        p.turning = p.on && awake && speed(crate::motion::level()) > 0.0;
        p.turning && p.drawn && since_ms >= DRIFT_FRAME_MS
    })
}

/// A frame begins.
pub fn begin_frame() {
    PAGE.with(|p| p.borrow_mut().drawn = false);
}

/// Under every page that is no video (the dispatcher).
pub fn ground(p: Painter) {
    let Some(c) = corners() else { return };
    PAGE.with(|p| p.borrow_mut().drawn = true);
    p.ambient(Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0, c, false);
    if let Some(v) = crate::looks::veil() {
        p.rect(Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, v, v, 0.0);
    }
}

/// The gradient now; none when another background is in use.
pub fn corners() -> Option<Corners> {
    PAGE.with(|p| {
        let p = p.borrow();
        p.on.then(|| turned(&p.now, p.turn))
    })
}

/// The corners once their colours have gone `turn` corners round the screen.
fn turned(c: &Corners, turn: f32) -> Corners {
    let k = turn.fract();
    std::array::from_fn(|i| {
        let j = i + turn as usize;
        let (a, b) = (c[j % 4], c[(j + 1) % 4]);
        std::array::from_fn(|n| a[n] + (b[n] - a[n]) * k)
    })
}

/// The gradient's colour at (`x`, `y`), 0..=1 of the screen.
pub fn at(c: &Corners, x: f32, y: f32) -> [f32; 3] {
    let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
    std::array::from_fn(|n| {
        let top = c[0][n] + (c[1][n] - c[0][n]) * x;
        let low = c[3][n] + (c[2][n] - c[3][n]) * x;
        top + (low - top) * y
    })
}

/// `now` moved on towards `to` by `dt` ms; exactly there once no eye sees the rest.
fn eased(now: Corners, to: Corners, dt: f32) -> Corners {
    let k = 1.0 - (-dt / EASE_MS).exp();
    let next: Corners = std::array::from_fn(|c| std::array::from_fn(|i| now[c][i] + (to[c][i] - now[c][i]) * k));
    if next.iter().flatten().zip(to.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.001) { to } else { next }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(c: [u8; 3]) -> Vec<u8> {
        [c[0], c[1], c[2], 255].repeat(64 * 36)
    }
    fn light(p: [f32; 3]) -> f32 {
        0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
    }

    #[test]
    fn follows_the_pictures_hue_and_stays_dark() {
        let red = at(&page_colours(64, 36, &flat([230, 30, 30])), 0.5, 0.5);
        assert!(red[0] > red[1] * 1.8 && red[0] > red[2] * 1.8, "{red:?}");
        for c in [[255, 255, 255], [255, 255, 0], [0, 255, 255], [255, 0, 0], [0, 0, 255]] {
            for p in page_colours(64, 36, &flat(c)) {
                assert!(light(p) < 0.15 && p.iter().all(|v| (0.0..=0.31).contains(v)), "{c:?}: {p:?}");
            }
        }
    }

    #[test]
    fn a_picture_of_one_colour_makes_a_gradient_too() {
        let c = page_colours(64, 36, &flat([40, 90, 230]));
        assert!(light(c[0]) > light(c[2]) * 2.5, "{c:?}");
        assert!((c[1][0] / c[1][2] - c[3][0] / c[3][2]).abs() > 0.05, "two hues: {c:?}");
    }

    #[test]
    fn each_corner_takes_its_quarter_of_the_picture() {
        let mut px = flat([20, 20, 200]);
        for y in 0..18 {
            for x in 0..32 {
                px[(y * 64 + x) * 4..(y * 64 + x) * 4 + 3].copy_from_slice(&[220, 20, 20]);
            }
        }
        let c = page_colours(64, 36, &px);
        assert!(c[0][0] > c[0][2] * 2.0 && c[2][2] > c[2][0] * 2.0, "{c:?}");
    }

    #[test]
    fn the_colours_go_round_without_a_jump() {
        let c = page_colours(64, 36, &flat([230, 120, 30]));
        assert_eq!(turned(&c, 0.0), c);
        assert_eq!(turned(&c, 1.0)[0], c[1]);
        let mut before = turned(&c, 0.0);
        for i in 1..=400 {
            let now = turned(&c, (i as f32 / 100.0) % 4.0);
            assert!(before.iter().flatten().zip(now.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.01), "{i}");
            before = now;
        }
        assert_eq!(speed(Level::Still), 0.0);
    }

    #[test]
    fn eases_to_new_colours_and_arrives() {
        let (mut c, to) = ([[0.0, 0.1, 0.0]; 4], [[0.2, 0.0, 0.1]; 4]);
        c = eased(c, to, 16.0);
        assert!(c[0][0] > 0.0 && c[0][0] < 0.05 && c[0][1] < 0.1);
        for _ in 0..120 {
            c = eased(c, to, 16.0);
        }
        assert_eq!(c, to, "at rest");
    }

    #[test]
    fn a_black_or_broken_picture_gives_black() {
        assert!(page_colours(64, 36, &flat([0, 0, 0])).iter().flatten().all(|v| *v < 0.02));
        assert_eq!(page_colours(64, 36, &[]), [[0.0; 3]; 4]);
        assert_eq!(page_colours(1, 1, &[9, 9, 9, 255]), [[0.0; 3]; 4]);
    }
}
