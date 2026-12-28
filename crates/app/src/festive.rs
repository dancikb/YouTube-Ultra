//! The logo's hats: a Santa hat over Christmas, a party hat at New Year, a witch's hat before
//! Halloween. By the date and the interface language, so they come and go without an update, unless
//! switched off (Settings → Appearance → Festive logos). The tab bar's logo wears the hat, and so
//! does the launch picture: the TV shows its own (`splash.png`, the same every day) before the app
//! runs, and while Home loads the app draws that picture again with the hat on, in the same place.

use crate::store::{FeedKey, Store};
use plx_ui::{Painter, Rect};
use std::sync::atomic::{AtomicU8, Ordering};

/// The logo and the name under it, cut out of the full 1920x1080 picture.
const PNG: &[u8] = include_bytes!("../../../assets/splash-logo.png");
/// Where the cut-out is on the screen, and the red badge in it.
const AT: (f32, f32) = (660.0, 300.0);
const BADGE: Rect = Rect { x: 846.0, y: 420.0, w: 216.0, h: 156.0 };
const FADE_MS: u32 = 250;
/// With Home there at once (it is kept from the last time) the hat would be gone unseen.
const MIN_MS: u32 = 1200;
/// Home still not there (a slow connection): the page and its spinner take over.
const MAX_MS: u32 = 3000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Season {
    Halloween = 1,
    Christmas,
    NewYear,
}

/// What this day (month 1..=12) is in, in this interface language. Christmas lasts to the Orthodox
/// (7 January) or Armenian (6 January) one where that is the one kept; it and Halloween are left
/// out in the languages of places where they are not commonly celebrated.
fn season(lang: &str, month: u32, day: u32) -> Option<Season> {
    let last = match lang {
        "tr" | "az" | "ar" | "he" | "fa" | "hi" | "te" | "th" | "vi" | "id" | "ms" | "zh" | "zh-TW" => None,
        "ru" | "sr" | "ka" => Some(7),
        "hy" => Some(6),
        _ => Some(0),
    };
    match (month, day) {
        (12, 31) | (1, 1) => Some(Season::NewYear),
        (12, _) if last.is_some() => Some(Season::Christmas),
        (1, d) if last.is_some_and(|l| d <= l) => Some(Season::Christmas),
        (10, 25..) if last.is_some() => Some(Season::Halloween),
        _ => None,
    }
}

/// Today's season as `Season as u8` (0: none, or switched off).
static NOW: AtomicU8 = AtomicU8::new(0);

/// The day, the language or the setting may have changed (called once a frame; the clock is read
/// once a minute).
pub fn refresh(on: bool, now: u32) {
    thread_local!(static LAST: std::cell::Cell<Option<(u32, (u32, u32))>> = const { std::cell::Cell::new(None) });
    let (_, (month, day)) = LAST.get().filter(|(at, _)| now.wrapping_sub(*at) < 60_000).unwrap_or_else(|| {
        let (_, m, d) = crate::screens::common::today();
        LAST.set(Some((now, (m, d))));
        (now, (m, d))
    });
    #[cfg(feature = "sim")]
    let (month, day) = sim_date().unwrap_or((month, day));
    NOW.store(if on { season(crate::i18n::current(), month, day).map_or(0, |s| s as u8) } else { 0 }, Ordering::Relaxed);
}

/// `YTNATIVE_SIM_DATE=12-24`: the simulator's date for the hats.
#[cfg(feature = "sim")]
fn sim_date() -> Option<(u32, u32)> {
    let v = std::env::var("YTNATIVE_SIM_DATE").ok()?;
    let (m, d) = v.split_once('-')?;
    Some((m.parse().ok()?, d.parse().ok()?))
}

fn current() -> Option<Season> {
    [Season::Halloween, Season::Christmas, Season::NewYear].into_iter().find(|s| *s as u8 == NOW.load(Ordering::Relaxed))
}

macro_rules! layer {
    ($body:literal) => {
        concat!(r##"<svg viewBox="0 0 24 24" fill="#ffffff" stroke-linecap="round" stroke-linejoin="round">"##, $body, "</svg>")
    };
}
type Layer = (&'static str, [f32; 4]);
const SANTA: [Layer; 2] = [
    (layer!(r##"<path d="M2.8 4.2C4 1.2 7.6.2 11.4.7c4 .7 7.2 4.2 9.2 8.9L7.3 12.8C7.2 9.4 5.6 6 2.8 4.2z"/>"##), [0.80, 0.03, 0.15, 1.0]),
    (layer!(r##"<circle cx="3.2" cy="4.6" r="2.9"/><path d="M7.9 13.6 21 10.5" fill="none" stroke="#ffffff" stroke-width="4.4"/>"##), [1.0, 1.0, 1.0, 1.0]),
];
const PARTY: [Layer; 2] = [
    (layer!(r##"<path d="M9.2 2.6 20.8 10.6 7.2 13.8z"/>"##), [0.16, 0.45, 1.0, 1.0]),
    (
        layer!(r##"<circle cx="9" cy="2.7" r="2.3"/><path d="M8.5 7.2 13.2 6M7.4 13.8l13.4-3.2" fill="none" stroke="#ffffff" stroke-width="2"/>"##),
        [1.0, 0.80, 0.20, 1.0],
    ),
];
const WITCH: [Layer; 2] = [
    (
        layer!(r##"<path d="M4.4 2.6C8.4.4 12 1 13.4 2.6L18.6 10 8 12.6 8.6 4.6C7.4 3.4 6 2.8 4.4 2.6z"/><path d="M4.6 14.4 22.4 10" fill="none" stroke="#ffffff" stroke-width="2.8"/>"##),
        [0.47, 0.25, 0.80, 1.0],
    ),
    (layer!(r##"<path d="M8.6 11.4 17.4 9.2" fill="none" stroke="#ffffff" stroke-width="2.4" stroke-linecap="butt"/>"##), [1.0, 0.55, 0.10, 1.0]),
];

/// Today's hat, on the corner of the logo's red badge `badge`.
pub fn hat(p: Painter, badge: Rect) {
    let Some(s) = current() else { return };
    let layers = match s {
        Season::Halloween => &WITCH,
        Season::Christmas => &SANTA,
        Season::NewYear => &PARTY,
    };
    let side = badge.w * 0.83;
    let r = Rect::new(badge.x - badge.w * 0.27, badge.y - badge.w * 0.38, side, side);
    for (svg, ink) in layers {
        plx_ui::icons::draw_svg(p, plx_ui::icons::Svg::new(svg), r, crate::ui::dimmed(*ink));
    }
}

/// How visible it is: whole until `ended` (ms after the start), then fading; 0 once gone.
fn alpha(age: u32, ended: Option<u32>) -> f32 {
    let end = ended.unwrap_or(MAX_MS).min(MAX_MS);
    1.0 - (age.saturating_sub(end) as f32 / FADE_MS as f32).min(1.0)
}

#[derive(Default)]
pub struct Splash {
    /// `None` until the first frame decided whether it shows.
    on: Option<bool>,
    since: u32,
    ended: Option<u32>,
    tex: std::ffi::c_uint,
    size: (f32, f32),
}

impl Splash {
    /// Over the page just drawn. `busy`: a key was pressed, or another page than the first is up.
    pub fn draw(&mut self, store: &Store, busy: bool, now: u32) {
        if self.on == Some(false) {
            return;
        }
        if self.on.is_none() {
            let t = std::time::Instant::now();
            self.on = Some(!busy && current().is_some() && self.load());
            self.since = now;
            if self.on == Some(false) {
                return;
            }
            crate::log(&format!("splash: {:?}, ready in {} us", current(), t.elapsed().as_micros()));
        }
        let age = now.wrapping_sub(self.since);
        let loaded = || store.feeds.iter().any(|(k, f)| !matches!(k, FeedKey::Local(_)) && (!f.cards.is_empty() || f.error.is_some()));
        if self.ended.is_none() && (busy || (age >= MIN_MS && loaded())) {
            self.ended = Some(age);
        }
        let a = alpha(age, self.ended);
        if a <= 0.0 {
            self.on = Some(false);
            plx_gfx::gfx::delete_tex(self.tex);
            crate::log(&format!("splash: gone after {age} ms"));
            return;
        }
        let p = Painter::root();
        let _raw = crate::looks::raw();
        crate::ui::fill(p, Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, [0.0, 0.0, 0.0, a]);
        p.tex_uv(self.tex, [0.0, 0.0, 1.0, 1.0], Rect::new(AT.0, AT.1, self.size.0, self.size.1), 0.0, [1.0, 1.0, 1.0, a]);
        hat(p.alpha(a), BADGE);
        crate::ui::animating();
    }

    fn load(&mut self) -> bool {
        let Some((w, h, px)) = plx_gfx::img::img_decode_owned(PNG) else { return false };
        self.size = (w as f32, h as f32);
        self.tex = plx_gfx::gfx::upload_rgba(0, w as _, h as _, px.as_ptr());
        self.tex != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hats_come_and_go_by_themselves() {
        use Season::*;
        for (m, d, want) in [
            (10, 24, None),
            (10, 31, Some(Halloween)),
            (11, 1, None),
            (12, 1, Some(Christmas)),
            (12, 27, Some(Christmas)),
            (12, 31, Some(NewYear)),
            (1, 1, Some(NewYear)),
            (1, 2, None),
            (7, 24, None),
        ] {
            assert_eq!(season("en", m, d), want, "{m}-{d}");
            for lang in ["tr", "ar", "zh-TW"] {
                assert_eq!(season(lang, m, d), want.filter(|s| *s == NewYear), "{lang} {m}-{d}");
            }
        }
        assert_eq!(season("sr", 1, 7), Some(Christmas));
        assert_eq!((season("ka", 1, 8), season("hy", 1, 7)), (None, None));
    }

    #[test]
    fn it_fades_once_there_is_something_to_show() {
        assert_eq!(alpha(500, None), 1.0);
        assert_eq!(alpha(500, Some(500)), 1.0);
        assert_eq!(alpha(625, Some(500)), 0.5);
        assert_eq!(alpha(750, Some(500)), 0.0);
        assert_eq!(alpha(MAX_MS + FADE_MS, None), 0.0, "a slow connection");
    }

    #[test]
    fn its_picture_reads() {
        let (w, h, _) = plx_gfx::img::img_decode_owned(PNG).unwrap();
        assert!(AT.0 + w as f32 <= 1920.0 && AT.1 + h as f32 <= 1080.0);
    }
}
