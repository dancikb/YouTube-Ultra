//! The complete looks: what the page, its glass, the focus and the writing are made of. "glass" is
//! the app's own design, with the accent, background and glass settings as they are; the others
//! bring a ground and a material of their own.
//!
//! The screens keep naming their colours as they stand in "glass" (white ink, a white lens, black
//! ink on the lens). `ui::text`, `ui::fill`, `ui::icon::draw` and `glass` pass every colour through
//! here, which gives the one that stands for it in the look in use, by what it is drawn on
//! ([`Ground`]).

use crate::ui;
use plx_gfx::gfx::GlassFace;
use plx_ui::{Painter, Rect};
use std::cell::{Cell, RefCell};

type Ink = [f32; 4];

/// The looks by the names settings keep; the first is the default.
pub const LOOKS: &[&str] = &["glass", "ink", "daylight", "arcade", "aura"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    /// Floating glass on the viewer's own background.
    Glass,
    /// Black, thin lines, small corners: an OLED's pixels rest.
    Ink,
    /// Dark words on warm paper.
    Daylight,
    /// Indigo, orange and yellow, and not one round corner.
    Arcade,
    /// The colours of the video the focus is on, in the page and in its glass.
    Aura,
}

const ALL: [Theme; 5] = [Theme::Glass, Theme::Ink, Theme::Daylight, Theme::Arcade, Theme::Aura];

impl Theme {
    pub fn named(name: &str) -> Theme {
        LOOKS.iter().position(|n| *n == name).map_or(Theme::Glass, |i| ALL[i])
    }
}

/// A look's name as it is shown.
pub fn label(name: &str) -> &'static str {
    ["Glass", "Ink", "Daylight", "Arcade", "Aura"][Theme::named(name) as usize]
}

/// What something is drawn on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ground {
    /// The page and the sheets over it.
    Page,
    /// The tab bar's pills.
    Bar,
    /// The video, and the panels over it: dark in every look, as the picture around them is.
    Video,
    /// A picture, or a ground of a colour of its own: colours stay as they are given.
    Raw,
}

// ---------- the look in use ----------

/// One look gives way to another in this time (at once with Motion "still").
const BLEND_MS: f32 = 220.0;

#[derive(Clone, Copy)]
struct Now {
    from: Theme,
    to: Theme,
    /// How far `to` has taken over; 1: all of it.
    k: f32,
    last_ms: u32,
}

thread_local! {
    static NOW: Cell<Now> = const { Cell::new(Now { from: Theme::Glass, to: Theme::Glass, k: 1.0, last_ms: 0 }) };
    static GROUND: Cell<Ground> = const { Cell::new(Ground::Page) };
    static TRIED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// A look was tried on in the frame drawn last.
    static TRYING: Cell<bool> = const { Cell::new(false) };
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

/// Shows `name` instead of the look set, for as long as every frame asks for it: trying one on.
pub fn try_on(name: Option<&str>) {
    TRYING.set(name.is_some());
    TRIED.with(|t| {
        if t.borrow().as_deref() != name {
            *t.borrow_mut() = name.map(str::to_string);
            ui::animating();
        }
    });
}

/// Each frame, with the look the settings name.
pub fn set(name: &str, now_ms: u32) {
    let to = TRIED.with(|t| Theme::named(t.borrow().as_deref().unwrap_or(name)));
    let mut n = NOW.get();
    let dt = now_ms.wrapping_sub(n.last_ms).min(34) as f32;
    n.last_ms = now_ms;
    if n.to != to {
        // (The look the app starts with is there from the first frame.)
        let still = !STARTED.get() || crate::motion::level() == crate::motion::Level::Still;
        n = Now { from: n.to, to, k: if still { 1.0 } else { 0.0 }, ..n };
        ui::animating();
    } else if n.k < 1.0 {
        n.k = (n.k + dt / BLEND_MS).min(1.0);
        ui::animating();
    }
    if n.k >= 1.0 {
        n.from = n.to;
    }
    STARTED.set(true);
    NOW.set(n);
    // The cards are plx's to draw.
    let ink = tones(n.to, Ground::Page).ink;
    let own = n.from != Theme::Glass || n.to != Theme::Glass;
    plx_ui::card_row::set_skin(own.then(|| plx_ui::card_row::Skin { radius: card_rad(), rim: fill([1.0; 4]), label: [ink[0], ink[1], ink[2]] }));
}

/// A frame begins; `video`: what is drawn lies over the player's picture.
pub fn begin_frame(video: bool) {
    // (The list of looks may be gone without a word: a colour button opened another page.)
    if !TRYING.replace(false) {
        try_on(None);
    }
    GROUND.set(if video { Ground::Video } else { Ground::Page });
}

/// What is drawn while this lives is drawn on something else.
#[must_use]
pub struct On(Ground);

impl Drop for On {
    fn drop(&mut self) {
        GROUND.set(self.0);
    }
}

/// The tab bar's pills and what stands on them.
pub fn on_bar() -> On {
    On(GROUND.replace(Ground::Bar))
}

/// The page again, for a popup drawn while [`on_bar`] lives.
pub fn on_page() -> On {
    On(GROUND.replace(Ground::Page))
}

/// A panel that is dark in every look, as over a video, wherever it is opened.
pub fn on_video() -> On {
    On(GROUND.replace(Ground::Video))
}

/// A picture, or a ground in the accent colour: colours are drawn as they are given.
pub fn raw() -> On {
    On(GROUND.replace(Ground::Raw))
}

// ---------- what the looks are made of ----------

/// The colours of a look on one kind of ground.
#[derive(Clone, Copy)]
struct Tones {
    /// What white ink becomes.
    ink: [f32; 3],
    /// See-through ink is made this much stronger (an exponent: 1 leaves it, less lifts it).
    lift: f32,
    lens: [f32; 3],
    on_lens: [f32; 3],
    value_on_lens: [f32; 3],
    /// The times in a comment, which OK jumps to.
    link: [f32; 3],
    /// Where a picture is missing (None: as it is given).
    blank: Option<[f32; 3]>,
}

const fn rgb(v: u32) -> [f32; 3] {
    [((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0]
}

const fn with(c: [f32; 3], a: f32) -> Ink {
    [c[0], c[1], c[2], a]
}

const fn three(c: Ink) -> [f32; 3] {
    [c[0], c[1], c[2]]
}

const PAPER: [f32; 3] = rgb(0xf1efec);
const PAPER_INK: [f32; 3] = rgb(0x17130f);
const INDIGO: [f32; 3] = rgb(0x1c1a5e);
const INDIGO_SHEET: [f32; 3] = rgb(0x2a2782);
const ORANGE: [f32; 3] = rgb(0xff5a36);
const YELLOW: [f32; 3] = rgb(0xffd23f);

const PLAIN: Tones = Tones {
    ink: [1.0; 3],
    lift: 1.0,
    lens: [1.0; 3],
    on_lens: three(crate::glass::LENS_INK),
    value_on_lens: three(ui::VALUE_ON_LENS),
    link: three(ui::TIME_LINK),
    blank: None,
};

fn tones(t: Theme, g: Ground) -> Tones {
    match (t, g) {
        (_, Ground::Raw) | (Theme::Glass | Theme::Ink | Theme::Aura, _) | (Theme::Daylight, Ground::Video) => PLAIN,
        (Theme::Daylight, _) => Tones {
            ink: PAPER_INK,
            lift: 0.55,
            lens: PAPER_INK,
            on_lens: [1.0; 3],
            value_on_lens: rgb(0xff9aa6),
            link: rgb(0x0b57b8),
            blank: Some(rgb(0xdcd8d2)),
        },
        (Theme::Arcade, g) => Tones {
            ink: if g == Ground::Bar { INDIGO } else { [1.0; 3] },
            lift: 0.6,
            lens: YELLOW,
            on_lens: INDIGO,
            value_on_lens: rgb(0x9a1030),
            link: rgb(0x8fd0ff),
            blank: Some(rgb(0x3a37a0)),
        },
    }
}

/// The page's ground: None is the viewer's own background.
enum Page {
    Own,
    Flat([f32; 3]),
    Aura,
}

fn page(t: Theme) -> Page {
    match t {
        Theme::Glass => Page::Own,
        Theme::Ink => Page::Flat([0.0; 3]),
        Theme::Daylight => Page::Flat(PAPER),
        Theme::Arcade => Page::Flat(INDIGO),
        Theme::Aura => Page::Aura,
    }
}

/// The settings' background is the look's too.
pub fn own_background(name: &str) -> bool {
    Theme::named(name) == Theme::Glass
}

/// The look has glass that "Liquid Glass" can switch off.
pub fn has_glass(name: &str) -> bool {
    !matches!(Theme::named(name), Theme::Ink | Theme::Arcade)
}

/// The page's background this frame, given the viewer's own (its colour, and whether that is the
/// moving gradient). True: the gradient is drawn.
pub fn background(own: [f32; 3], own_aura: bool) -> ([f32; 3], bool) {
    let n = NOW.get();
    let of = |t| match page(t) {
        Page::Own if own_aura => None,
        Page::Own => Some(own),
        Page::Flat(c) => Some(c),
        Page::Aura => None,
    };
    let start = crate::aura::START;
    let (a, b) = (of(n.from), of(n.to));
    let flat = mix3(a.unwrap_or(start), b.unwrap_or(start), n.k);
    let aura = a.is_none() || b.is_none();
    // Between the gradient and a colour: the colour over it, coming or going.
    VEIL.set(match (a, b) {
        (Some(c), None) => with(c, 1.0 - n.k),
        (None, Some(c)) => with(c, n.k),
        _ => [0.0; 4],
    });
    (flat, aura)
}

thread_local! {
    static VEIL: Cell<Ink> = const { Cell::new([0.0; 4]) };
}

/// The flat ground over the moving gradient, while one gives way to the other.
pub fn veil() -> Option<Ink> {
    Some(VEIL.get()).filter(|v| v[3] > 0.0)
}

/// The material of bars and sheets: its colours over what is behind it, and whether that is
/// blurred. None: the app's own glass.
#[derive(Clone, Copy)]
pub struct Material {
    pub face: GlassFace,
    pub frost: bool,
}

fn solid(top: Ink, bot: Ink, rim: Ink, rim_w: f32) -> Material {
    Material { face: GlassFace { scrim_top: top, scrim_bot: bot, rim, rim_lit: rim, rim_w }, frost: false }
}

/// `under`: the page's colour where it stands.
fn material(t: Theme, g: Ground, under: [f32; 3]) -> Option<Material> {
    Some(match (t, g) {
        (Theme::Glass, _) | (Theme::Daylight | Theme::Aura, Ground::Video) => return None,
        (Theme::Ink, Ground::Video) => solid([0.0, 0.0, 0.0, 0.88], [0.0, 0.0, 0.0, 0.88], [1.0, 1.0, 1.0, 0.34], 2.0),
        (Theme::Ink, _) => solid([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 0.30], 2.0),
        (Theme::Daylight, _) => Material {
            face: GlassFace { scrim_top: [1.0, 1.0, 1.0, 0.90], scrim_bot: [0.985, 0.98, 0.97, 0.93], rim: [0.09, 0.07, 0.06, 0.12], rim_lit: [1.0, 1.0, 1.0, 0.9], rim_w: 1.5 },
            frost: true,
        },
        (Theme::Arcade, Ground::Bar) => solid(with(ORANGE, 1.0), with(ORANGE, 1.0), with(YELLOW, 1.0), 4.0),
        (Theme::Arcade, Ground::Video) => solid(with(INDIGO, 0.88), with(INDIGO, 0.88), with(YELLOW, 1.0), 4.0),
        (Theme::Arcade, _) => solid(with(INDIGO_SHEET, 1.0), with(INDIGO_SHEET, 1.0), with(ORANGE, 1.0), 4.0),
        (Theme::Aura, _) => Material {
            // The glass is of the light around it.
            face: GlassFace {
                scrim_top: with(under.map(|v| (v * 1.7 + 0.05).min(0.42)), 0.74),
                scrim_bot: with(under.map(|v| v * 0.9 + 0.01), 0.76),
                rim: [1.0, 1.0, 1.0, 0.16],
                rim_lit: [1.0, 1.0, 1.0, 0.42],
                rim_w: 1.5,
            },
            frost: true,
        },
    })
}

/// The material where a panel is drawn now; `usual` is the app's own glass.
pub fn panel(under: impl Fn() -> [f32; 3], usual: GlassFace) -> Option<Material> {
    let n = NOW.get();
    if n.from == Theme::Glass && n.to == Theme::Glass {
        return None;
    }
    let (g, u) = (GROUND.get(), under());
    let (a, b) = (material(n.from, g, u), material(n.to, g, u));
    if a.is_none() && b.is_none() {
        return None;
    }
    let usual = Material { face: usual, frost: true };
    let (a, b) = (a.unwrap_or(usual), b.unwrap_or(usual));
    if n.k >= 1.0 {
        return Some(b);
    }
    let m = |x: Ink, y: Ink| mix(x, y, n.k);
    let (x, y) = (a.face, b.face);
    Some(Material {
        face: GlassFace {
            scrim_top: m(x.scrim_top, y.scrim_top),
            scrim_bot: m(x.scrim_bot, y.scrim_bot),
            rim: m(x.rim, y.rim),
            rim_lit: m(x.rim_lit, y.rim_lit),
            rim_w: x.rim_w + (y.rim_w - x.rim_w) * n.k,
        },
        frost: a.frost || b.frost,
    })
}

// ---------- colours and corners ----------

fn mix(a: Ink, b: Ink, k: f32) -> Ink {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}

fn mix3(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}

fn spread(c: Ink) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn white(c: Ink) -> bool {
    c[0].min(c[1]).min(c[2]) > 0.95
}

fn same(c: Ink, d: Ink) -> bool {
    three(c) == three(d)
}

fn text_in(t: Theme, g: Ground, c: Ink) -> Ink {
    let s = tones(t, g);
    if white(c) {
        with(s.ink, c[3].powf(s.lift))
    } else if g != Ground::Raw && (same(c, crate::glass::LENS_INK) || c == [0.0, 0.0, 0.0, 1.0]) {
        // (Plain black is ink on the lens of an on-screen key.)
        if t == Theme::Glass { c } else { with(s.on_lens, c[3]) }
    } else if same(c, ui::VALUE_ON_LENS) {
        with(s.value_on_lens, c[3])
    } else if same(c, ui::TIME_LINK) {
        with(s.link, c[3])
    } else {
        c
    }
}

fn fill_in(t: Theme, g: Ground, c: Ink) -> Ink {
    let s = tones(t, g);
    if white(c) {
        // Whole, it is the focus: a ring, a knob of a scroll bar.
        with(if c[3] >= 1.0 { s.lens } else { s.ink }, c[3])
    } else if c[3] >= 1.0 && spread(c) < 0.05 && (0.09..0.5).contains(&c[0]) {
        s.blank.map_or(c, |b| with(b, 1.0))
    } else {
        c
    }
}

fn through(c: Ink, f: impl Fn(Theme, Ground, Ink) -> Ink) -> Ink {
    let (n, g) = (NOW.get(), GROUND.get());
    if n.from == n.to {
        return if n.to == Theme::Glass { c } else { f(n.to, g, c) };
    }
    mix(f(n.from, g, c), f(n.to, g, c), n.k)
}

/// The colour of a text or an icon that is `c` in "glass".
pub fn text(c: Ink) -> Ink {
    through(c, text_in)
}

/// The colour of a shape that is `c` in "glass".
pub fn fill(c: Ink) -> Ink {
    through(c, fill_in)
}

/// The accent colour, dark or light enough to read on the look's grounds.
pub fn accent(c: Ink) -> Ink {
    through(c, accent_in)
}

fn accent_in(t: Theme, g: Ground, c: Ink) -> Ink {
    match (t, g) {
        (Theme::Daylight, Ground::Page | Ground::Bar) => legible(c, PAPER),
        (Theme::Arcade, Ground::Bar) => [1.0, 1.0, 0.94, 1.0],
        (Theme::Arcade, Ground::Page | Ground::Video) => legible(c, INDIGO_SHEET),
        // (The gradient at its lightest, under a panel.)
        (Theme::Aura, Ground::Page) => legible(c, [0.20, 0.08, 0.13]),
        _ => c,
    }
}

/// The light the eye sees of a colour, as contrast is measured (WCAG).
fn light(c: [f32; 3]) -> f32 {
    let l = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
    0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
}

fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `c` moved away from `ground` until it reads on it as small text.
fn legible(c: Ink, ground: [f32; 3]) -> Ink {
    let end = if light(ground) > 0.4 { [0.0; 3] } else { [1.0; 3] };
    let at = |k: f32| mix3(three(c), end, k);
    let k = (0..=40).map(|i| i as f32 / 40.0).find(|k| contrast(at(*k), ground) >= 4.6).unwrap_or(1.0);
    with(at(k), c[3])
}

fn rad_in(t: Theme, rad: f32) -> f32 {
    match t {
        Theme::Ink => rad.min(10.0),
        // (Not quite none: the renderer draws no ring or card without corners.)
        Theme::Arcade => rad.min(1.5),
        _ => rad,
    }
}

/// The corners of something that has `rad` ones in "glass".
pub fn rad(rad: f32) -> f32 {
    let n = NOW.get();
    let (a, b) = (rad_in(n.from, rad), rad_in(n.to, rad));
    a + (b - a) * n.k
}

/// The corners of a card.
pub fn card_rad() -> f32 {
    rad(ui::CARD_RAD)
}

/// How much of the page's colour lies on the picture behind a playlist's head: enough to read it.
pub fn wash(usual: f32) -> f32 {
    let n = NOW.get();
    let of = |t| if t == Theme::Daylight { 0.84 } else { usual };
    of(n.from) + (of(n.to) - of(n.from)) * n.k
}

/// Hides what is under a page that is laid over another one, all but `1 - a` of it.
pub fn cover(p: Painter, a: f32) {
    let r = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let own = |t| matches!(t, Theme::Daylight | Theme::Arcade | Theme::Aura);
    let n = NOW.get();
    if GROUND.get() == Ground::Video || !(own(n.from) || own(n.to)) {
        ui::fill(p, r, 0.0, [0.0, 0.0, 0.0, a]);
    } else {
        ui::bg_veil(p, r, a.max(0.96), a.max(0.96));
    }
}

/// A small round sample of a look in `r`: its page, with its bar and its focus on it.
pub fn swatch(p: Painter, name: &str, r: Rect) {
    let _raw = raw();
    let t = Theme::named(name);
    let d = r.w.min(r.h);
    let r = Rect::new(r.x + (r.w - d) / 2.0, r.y + (r.h - d) / 2.0, d, d);
    // Its own colours whatever look is in use, so past `ui::fill`; round, as all samples are.
    let disc = |r: Rect, top: Ink, bot: Ink| p.rect(r, r.h / 2.0, ui::dimmed(top), ui::dimmed(bot), 0.0);
    let ring = 2.0;
    disc(Rect::new(r.x - ring, r.y - ring, d + 2.0 * ring, d + 2.0 * ring), [0.55, 0.55, 0.57, 1.0], [0.55, 0.55, 0.57, 1.0]);
    let (top, bot, dot) = match t {
        Theme::Glass => ([0.44, 0.45, 0.49, 1.0], [0.10, 0.10, 0.12, 1.0], [1.0; 4]),
        Theme::Ink => ([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], [1.0; 4]),
        Theme::Daylight => (with(PAPER, 1.0), with(PAPER, 1.0), with(PAPER_INK, 1.0)),
        Theme::Arcade => (with(ORANGE, 1.0), with(INDIGO, 1.0), with(YELLOW, 1.0)),
        Theme::Aura => ([0.85, 0.25, 0.42, 1.0], [0.16, 0.40, 0.85, 1.0], [1.0; 4]),
    };
    disc(r, top, bot);
    let s = d * 0.36;
    let at = Rect::new(r.x + (d - s) / 2.0, r.y + (d - s) / 2.0, s, s);
    p.rect(at, if t == Theme::Arcade { 0.0 } else { s / 2.0 }, ui::dimmed(dot), ui::dimmed(dot), 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUNDS: [Ground; 4] = [Ground::Page, Ground::Bar, Ground::Video, Ground::Raw];

    /// `c` laid over `on`.
    fn over(c: Ink, on: [f32; 3]) -> [f32; 3] {
        mix3(on, three(c), c[3])
    }

    /// What a panel of this look can come out as: over black, over white and over the page.
    fn panels(t: Theme, g: Ground, under: [f32; 3]) -> Vec<[f32; 3]> {
        let Some(m) = material(t, g, under) else { return vec![] };
        [[0.0; 3], [1.0; 3], under].iter().flat_map(|b| [over(m.face.scrim_top, *b), over(m.face.scrim_bot, *b)]).collect()
    }

    #[test]
    fn the_default_look_changes_nothing() {
        assert_eq!(Theme::named(&crate::settings::Settings::default().look), Theme::Glass);
        assert_eq!(Theme::named("no such look"), Theme::Glass);
        let some = [ui::WHITE, ui::DIM, ui::FAINT, crate::glass::LENS_INK, ui::VALUE_ON_LENS, ui::TIME_LINK, [0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 0.6], [0.13, 0.13, 0.14, 1.0], [1.0, 1.0, 1.0, 0.09]];
        for g in GROUNDS {
            for c in some {
                assert_eq!((text_in(Theme::Glass, g, c), fill_in(Theme::Glass, g, c), accent_in(Theme::Glass, g, c)), (c, c, c));
            }
            assert!(material(Theme::Glass, g, [0.0; 3]).is_none());
        }
        assert_eq!(rad_in(Theme::Glass, 39.0), 39.0);
    }

    #[test]
    fn a_picture_keeps_its_colours_in_every_look() {
        for t in ALL {
            for c in [ui::WHITE, ui::DIM, [0.0, 0.0, 0.0, 0.72], [0.0, 0.0, 0.0, 1.0], [0.13, 0.13, 0.14, 1.0]] {
                assert_eq!((text_in(t, Ground::Raw, c), fill_in(t, Ground::Raw, c), accent_in(t, Ground::Raw, c)), (c, c, c));
            }
        }
    }

    #[test]
    fn words_can_be_read_on_every_ground() {
        for t in ALL.into_iter().filter(|t| *t != Theme::Glass) {
            for g in [Ground::Page, Ground::Bar, Ground::Video] {
                let grounds: Vec<[f32; 3]> = match page(t) {
                    Page::Flat(c) => vec![c],
                    _ => vec![[0.0; 3], [0.10, 0.02, 0.02], [0.02, 0.09, 0.21], [0.12, 0.10, 0.02]],
                };
                let mut on: Vec<[f32; 3]> = grounds.iter().flat_map(|u| panels(t, g, *u)).collect();
                if g == Ground::Page {
                    on.extend(&grounds);
                }
                for b in on {
                    let c = |ink: Ink| contrast(over(text_in(t, g, ink), b), b);
                    assert!(c(ui::WHITE) >= 4.5, "{t:?} {g:?} on {b:?}: {}", c(ui::WHITE));
                    // The bar has no quiet words. Over the video the panels let the picture through,
                    // a little, as the app's own glass does.
                    if g == Ground::Page {
                        assert!(c(ui::DIM) >= 3.0, "{t:?} dim on {b:?}: {}", c(ui::DIM));
                    }
                }
                let s = tones(t, g);
                assert!(contrast(s.on_lens, s.lens) >= 7.0, "{t:?} {g:?} lens");
                assert!(contrast(s.value_on_lens, s.lens) >= 4.5, "{t:?} {g:?} value on the lens");
            }
        }
    }

    #[test]
    fn quiet_words_can_be_read_where_nothing_shines_through() {
        for (t, b) in [(Theme::Daylight, PAPER), (Theme::Daylight, [1.0; 3]), (Theme::Arcade, INDIGO), (Theme::Arcade, INDIGO_SHEET), (Theme::Ink, [0.0; 3])] {
            let c = |ink: Ink| contrast(over(text_in(t, Ground::Page, ink), b), b);
            assert!(c(ui::DIM) >= 4.5, "{t:?} dim: {}", c(ui::DIM));
            // (Ink is as strong as Glass.)
            assert!(c(ui::FAINT) >= if t == Theme::Ink { 3.0 } else { 3.6 }, "{t:?} faint: {}", c(ui::FAINT));
            assert!(c(ui::TIME_LINK) >= 4.5, "{t:?} link: {}", c(ui::TIME_LINK));
        }
    }

    #[test]
    fn every_accent_can_be_read() {
        for a in ["red", "blue", "green", "purple", "orange"].map(|n| ui::accent_named(n).unwrap()) {
            for b in [PAPER, [1.0; 3]] {
                assert!(contrast(three(accent_in(Theme::Daylight, Ground::Page, a)), b) >= 4.5, "{a:?}");
            }
            for b in [INDIGO, INDIGO_SHEET] {
                assert!(contrast(three(accent_in(Theme::Arcade, Ground::Page, a)), b) >= 4.5, "{a:?}");
            }
        }
        // The icon of the tab on screen, on the orange bar.
        assert!(contrast(three(accent_in(Theme::Arcade, Ground::Bar, ui::WHITE)), ORANGE) >= 2.9);
    }

    #[test]
    fn trying_a_look_on_leaves_no_trace() {
        crate::motion::set("lively");
        set("glass", 1000);
        try_on(Some("daylight"));
        for i in 1..=20 {
            set("glass", 1000 + i * 30);
        }
        assert_eq!(text(ui::WHITE), with(PAPER_INK, 1.0));
        assert!(!own_background("daylight") && own_background("glass"));
        try_on(None);
        set("glass", 2000);
        let half = { set("glass", 2030); set("glass", 2060); text(ui::WHITE)[0] };
        assert!(half > PAPER_INK[0] && half < 1.0, "on its way: {half}");
        for i in 1..=20 {
            set("glass", 2100 + i * 30);
        }
        assert_eq!((text(ui::WHITE), rad(22.0)), (ui::WHITE, 22.0));
    }
}
