//! How things move ("Motion" in Settings > Look): one feel for the whole app. The curves, the way
//! a page's cards come in, and the way a sheet grows out of what opened it. Everything here runs
//! only after a press or when a page's cards arrive, and ends: at rest nothing asks for frames.

use plx_gfx::gfx::Zoom;
use plx_ui::{Painter, Rect};
use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    /// Nothing moves: pages and menus change at once (motion sickness, a slow TV).
    Still,
    Calm,
    Lively,
    Bouncy,
}

/// The names settings keep.
pub const LEVELS: &[&str] = &["still", "calm", "lively", "bouncy"];

/// How much Bouncy goes past its end (an ease-out-back's constant).
const BOUNCE: f32 = 1.9;
/// The most one late frame moves an animation on.
const SLOW_FRAME_MS: f32 = 34.0;
/// One card's way into its place, a page's way out, and a sheet's opening.
const ARRIVE_MS: f32 = 280.0;
const OUT_MS: f32 = 130.0;
const SHEET_MS: f32 = 260.0;

static LEVEL: AtomicU8 = AtomicU8::new(2);

impl Level {
    pub fn named(name: &str) -> Level {
        match name {
            "still" => Level::Still,
            "calm" => Level::Calm,
            "bouncy" => Level::Bouncy,
            _ => Level::Lively,
        }
    }

    /// `t` (0..=1 of an animation's time) to how far it has come. 0 at the start, 1 at the end;
    /// only Bouncy goes past 1 on the way.
    pub fn ease(self, t: f32) -> f32 {
        if t >= 1.0 || self == Level::Still {
            return 1.0;
        }
        if t <= 0.0 {
            return 0.0;
        }
        let u = 1.0 - t;
        match self {
            Level::Calm => 1.0 - u * u * u,
            // Past its place by about a tenth, and back.
            Level::Bouncy => 1.0 - u * u * ((1.0 + BOUNCE) * u - BOUNCE),
            _ => 1.0 - u * u * u * u,
        }
    }

    /// An animation written for `ms` lasts this long.
    pub fn ms(self, ms: f32) -> f32 {
        match self {
            Level::Still => 0.0,
            Level::Calm => ms * 1.45,
            Level::Lively => ms,
            Level::Bouncy => ms * 1.3,
        }
    }

    /// How far things come from, against Lively.
    fn travel(self) -> f32 {
        match self {
            Level::Still => 0.0,
            Level::Calm => 0.35,
            Level::Lively => 1.0,
            Level::Bouncy => 1.25,
        }
    }

    /// The stiffness of the engine's springs (the focus, scrolling), against Lively: a third of
    /// it takes 1.7 times as long.
    fn pace(self) -> f32 {
        if self == Level::Calm { 0.33 } else { 1.0 }
    }

    /// How fast one page fades into the next, against Lively.
    fn fade_pace(self) -> f32 {
        match self {
            // Gone in one frame, there in the next.
            Level::Still => 1000.0,
            Level::Calm => 0.55,
            _ => 1.0,
        }
    }
}

/// How far an animation has run. A frame that comes late (a new page being built) moves it on by
/// one slow frame at most, so what follows is still seen instead of skipped.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Clock {
    at: Option<u32>,
    pub ms: f32,
}

impl Clock {
    pub fn step(&mut self, now: u32) -> f32 {
        if let Some(at) = self.at {
            self.ms += (now.wrapping_sub(at) as f32).min(SLOW_FRAME_MS) * slow();
        }
        self.at = Some(now);
        self.ms
    }

    /// How much of `ms` has passed, 0..=1.
    pub fn share(&self, ms: f32) -> f32 {
        if ms <= 0.0 { 1.0 } else { (self.ms / ms).min(1.0) }
    }
}

/// Windows simulator: `YTNATIVE_SIM_SLOW=10` runs every animation at a tenth of its speed.
fn slow() -> f32 {
    #[cfg(feature = "sim")]
    {
        static BY: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        return *BY.get_or_init(|| std::env::var("YTNATIVE_SIM_SLOW").ok().and_then(|v| v.parse::<f32>().ok()).map_or(1.0, |v| 1.0 / v.max(1.0)));
    }
    #[cfg(not(feature = "sim"))]
    1.0
}

/// How a page's cards come in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum From {
    Below,
    /// Another tab: from the side the viewer moved towards (true: the right).
    Side(bool),
}

/// Where a card resting at `r` stands `ms` into its page's coming in: (dx, dy, alpha).
pub fn arriving(level: Level, from: From, ms: f32, r: Rect) -> (f32, f32, f32) {
    let across = (r.x / 1920.0).clamp(0.0, 1.0);
    let down = ((r.y - 150.0) / 330.0).clamp(0.0, 3.0);
    let (wait, way) = match from {
        From::Below => (across * 130.0 + down * 60.0, 64.0),
        From::Side(right) => ((if right { across } else { 1.0 - across }) * 90.0 + down * 25.0, 260.0),
    };
    let len = level.ms(ARRIVE_MS);
    let t = if len <= 0.0 { 1.0 } else { ((ms - level.ms(wait)) / len).clamp(0.0, 1.0) };
    if t >= 1.0 {
        return (0.0, 0.0, 1.0);
    }
    let left = (1.0 - level.ease(t)) * way * level.travel();
    let a = smooth(t * 2.0);
    match from {
        From::Below => (0.0, left, a),
        From::Side(true) => (left, 0.0, a),
        From::Side(false) => (-left, 0.0, a),
    }
}

/// Every card has landed by then.
pub fn arrival_ms(level: Level) -> f32 {
    level.ms(ARRIVE_MS + 130.0 + 3.0 * 60.0 + 1.0)
}

/// A sheet on its way out of what opened it: its scale, and how far its middle still is from its
/// resting place. `k`: 0 at the opener, 1 at rest.
pub fn grown(sheet: Rect, opener: Option<Rect>, k: f32) -> (f32, f32, f32) {
    let (s0, dx, dy) = match opener {
        Some(o) => (
            (o.w / sheet.w).min(o.h / sheet.h).clamp(0.2, 0.8),
            o.x + o.w / 2.0 - sheet.x - sheet.w / 2.0,
            o.y + o.h / 2.0 - sheet.y - sheet.h / 2.0,
        ),
        None => (0.92, 0.0, 0.0),
    };
    if k == 1.0 {
        return (1.0, 0.0, 0.0);
    }
    (s0 + (1.0 - s0) * k, dx * (1.0 - k), dy * (1.0 - k))
}

/// 0..=1 with soft ends.
pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The "Motion" setting, each frame (the host).
pub fn set(name: &str) {
    let l = Level::named(name);
    LEVEL.store(l as u8, Ordering::Relaxed);
    plx_gfx::gfx::set_still(l == Level::Still);
    plx_gfx::gfx::set_spring_pace(l.pace());
    plx_ui::containers::transition::set_dip_pace(l.fade_pace());
    plx_ui::card_row::set_pop_bounce(l == Level::Bouncy);
}

pub fn level() -> Level {
    match LEVEL.load(Ordering::Relaxed) {
        0 => Level::Still,
        1 => Level::Calm,
        3 => Level::Bouncy,
        _ => Level::Lively,
    }
}

/// One frame of something that follows the focus (the bar's lens); Bouncy swings past it.
pub fn glide(sp: &mut plx_ui::Spring, target: f32, dt: f32) {
    const K: f32 = 900.0;
    match level() {
        Level::Bouncy => sp.step_zeta(target, K * 0.6, 0.45, dt),
        _ => sp.step(target, K, dt),
    }
}

// ---------- a page's cards coming in ----------

/// A page whose cards are coming in: its screen keeps one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Arrival {
    /// The page had cards the last time it was drawn.
    had: bool,
    going: Option<(From, Clock)>,
    /// The tab was switched to from this side: for the cards that are there at once.
    side: Option<bool>,
}

thread_local! {
    static NOW: Cell<Option<(From, f32)>> = const { Cell::new(None) };
}

/// While alive, the cards drawn stand where the page's coming in has them.
pub struct Coming(());

impl Drop for Coming {
    fn drop(&mut self) {
        NOW.with(|n| n.set(None));
        plx_ui::cards::set_arrival(None);
    }
}

impl Arrival {
    /// Another tab is on screen now, to the right or the left of the one before.
    pub fn switched(&mut self, right: Option<bool>) {
        *self = Arrival { had: false, going: None, side: right };
    }

    /// The page is drawn, with cards or not yet. Hold what it returns while the cards are drawn.
    pub fn draw(&mut self, cards: bool, now: u32) -> Option<Coming> {
        let side = self.side.take();
        if !cards {
            self.had = false;
            return None;
        }
        if !std::mem::replace(&mut self.had, true) {
            // Under a page change the page is one picture: its cards come with it.
            let fresh = level() != Level::Still && !plx_ui::containers::transition::page_image_held();
            self.going = fresh.then(|| (side.map_or(From::Below, From::Side), Clock::default()));
        }
        let (from, clock) = self.going.as_mut()?;
        let ms = clock.step(now);
        if ms >= arrival_ms(level()) {
            self.going = None;
            return None;
        }
        crate::ui::animating();
        let from = *from;
        NOW.with(|n| n.set(Some((from, ms))));
        plx_ui::cards::set_arrival(Some(|r| NOW.with(Cell::get).map_or((0.0, 0.0, 1.0), |(from, ms)| arriving(level(), from, ms, r))));
        Some(Coming(()))
    }
}

/// Where something that belongs to the cards (a row's title at `r`) is drawn now.
pub fn with_cards(p: Painter, r: Rect) -> Painter {
    match NOW.with(Cell::get) {
        Some((from, ms)) => {
            let (dx, dy, a) = arriving(level(), from, ms, p.to_screen(r).0);
            p.translate(dx, dy).alpha(a)
        }
        None => p,
    }
}

/// A page on its way out while the next one comes in: `None` once it is gone.
pub fn going_out(p: Painter, right: bool, clock: &mut Clock, now: u32) -> Option<Painter> {
    clock.step(now);
    let t = clock.share(level().ms(OUT_MS));
    if t >= 1.0 {
        return None;
    }
    crate::ui::animating();
    let way = 150.0 * level().travel() * t * t;
    Some(p.translate(if right { -way } else { way }, 0.0).alpha(1.0 - smooth(t)))
}

// ---------- a sheet growing out of its opener ----------

thread_local! {
    /// Where the focus was drawn last, on a page or in the player.
    static OPENER: Cell<Option<Rect>> = const { Cell::new(None) };
}

/// The focused element's place, while no sheet is up.
pub fn note_opener(r: Option<Rect>) {
    OPENER.with(|o| o.set(r));
}

/// A sheet's own state: it opens on its clock and closes with the container's fade.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sheet {
    opener: Option<Rect>,
    clock: Clock,
    begun: bool,
    appear: f32,
    closing: bool,
}

/// How a sheet is drawn this frame.
pub struct Drawn {
    /// For the sheet's glass: moved, scaled and fading.
    pub glass: (Painter, Rect, f32),
    /// For what stands on it.
    pub inside: Painter,
    /// How dark the page under it is, 0..=1 of the sheet's usual.
    pub dim: f32,
}

impl Sheet {
    /// A list that drops down from a row of a page or of a sheet.
    pub fn from(opener: Rect) -> Sheet {
        Sheet { opener: Some(opener), begun: true, ..Default::default() }
    }

    /// `appear`: the container's fade (1 for a list that is part of a page).
    pub fn draw(&mut self, p: Painter, sheet: Rect, appear: f32, now: u32) -> Drawn {
        let level = level();
        // A walk that only prepares the text is no frame of it.
        if p.is_recording() {
            return Drawn { glass: (p, sheet, 1.0), inside: p, dim: 1.0 };
        }
        if !std::mem::replace(&mut self.begun, true) {
            self.opener = OPENER.with(Cell::get);
        }
        self.closing |= appear < self.appear;
        self.appear = appear;
        self.clock.step(now);
        let t = self.clock.share(level.ms(SHEET_MS));
        if level != Level::Still && t < 1.0 {
            crate::ui::animating();
        }
        let (k, a) = match (level, self.closing) {
            // At once, gone as soon as it is dismissed.
            (Level::Still, closing) => (1.0, if closing { 0.0 } else { 1.0 }),
            (_, true) => (level.ease(t) * appear, smooth(appear.min(t * 2.5))),
            _ => (level.ease(t), smooth(t * 2.5)),
        };
        let (s, dx, dy) = grown(sheet, self.opener, k);
        let moved = p.translate(dx, dy);
        let zoom = Zoom::about(sheet, (0.5, 0.5), s);
        // What stands on the glass comes a moment after it.
        let words = if self.closing { a } else { a * smooth((t - 0.12) * 2.5) };
        let inside = if zoom.is_none() { moved.alpha(words) } else { moved.zoomed(zoom).alpha(words) };
        Drawn { glass: (moved.alpha(a), zoom.map(sheet), s), inside, dim: a }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALL: [Level; 4] = [Level::Still, Level::Calm, Level::Lively, Level::Bouncy];

    #[test]
    fn every_name_is_a_level_and_an_unknown_one_is_the_default() {
        assert_eq!(LEVELS.iter().map(|n| Level::named(n)).collect::<Vec<_>>(), ALL);
        assert_eq!(Level::named("?"), Level::named(&crate::settings::Settings::default().motion));
    }

    #[test]
    fn an_animation_starts_at_nothing_and_ends_in_place() {
        for l in ALL {
            assert!(l.ease(1.0) == 1.0 && l.ease(7.0) == 1.0, "{l:?}");
        }
        for l in &ALL[1..] {
            assert_eq!(l.ease(0.0), 0.0, "{l:?}");
        }
        assert_eq!(Level::Still.ease(0.0), 1.0, "nothing moves");
        assert_eq!(Level::Still.ms(300.0), 0.0);
    }

    #[test]
    fn only_bouncy_goes_past_its_end() {
        let top = |l: Level| (0..=100).map(|i| l.ease(i as f32 / 100.0)).fold(0.0, f32::max);
        assert_eq!(top(Level::Calm), 1.0);
        assert_eq!(top(Level::Lively), 1.0);
        assert!(top(Level::Bouncy) > 1.02 && top(Level::Bouncy) < 1.15);
    }

    /// Dan could not tell the steps apart on the TV: 15 % of a third of a second is nothing.
    #[test]
    fn the_steps_can_be_told_apart() {
        let [_, calm, lively, bouncy] = ALL;
        assert!(calm.ms(300.0) >= lively.ms(300.0) * 1.4);
        assert!(calm.pace() < lively.pace() * 0.5, "the focus and the scrolling too");
        assert!(calm.travel() < lively.travel() * 0.5 && lively.travel() < bouncy.travel());
        let top = (0..=100).map(|i| bouncy.ease(i as f32 / 100.0)).fold(0.0, f32::max);
        assert!(top > 1.08, "{top}");
        // The springs of the engine follow.
        set("calm");
        let (mut a, mut va, mut b, mut vb) = (0.0, 0.0, 0.0, 0.0);
        plx_gfx::gfx::spring(&mut a, &mut va, 1.0, 300.0, 0.05);
        set("lively");
        plx_gfx::gfx::spring(&mut b, &mut vb, 1.0, 300.0, 0.05);
        assert!(a < b * 0.6, "{a} {b}");
    }

    #[test]
    fn a_late_frame_does_not_skip_the_animation() {
        let mut c = Clock::default();
        assert_eq!(c.step(1000), 0.0);
        assert_eq!(c.step(1016), 16.0);
        assert_eq!(c.step(1016), 16.0, "drawn twice in one frame");
        assert!(c.step(1500) < 60.0);
    }

    #[test]
    fn cards_land_one_after_the_other() {
        let at = |x: f32, y: f32| Rect::new(x, y, 400.0, 225.0);
        for l in &ALL[1..] {
            let ms = 100.0;
            let first = arriving(*l, From::Below, ms, at(64.0, 160.0));
            let last = arriving(*l, From::Below, ms, at(1450.0, 160.0));
            let under = arriving(*l, From::Below, ms, at(64.0, 600.0));
            assert!(first.1 < last.1 && first.1 < under.1, "{l:?}: {first:?} {last:?} {under:?}");
            assert!(first.2 >= last.2);
            // From the right: the left card leads. From the left: the right one does.
            let r = |right, x| arriving(*l, From::Side(right), ms, at(x, 160.0));
            assert!(r(true, 64.0).0 >= 0.0 && r(true, 64.0).0 < r(true, 1450.0).0);
            assert!(r(false, 1450.0).0 <= 0.0 && r(false, 1450.0).0 > r(false, 64.0).0);
        }
    }

    #[test]
    fn at_the_end_every_card_is_exactly_in_place() {
        for l in ALL {
            for from in [From::Below, From::Side(true), From::Side(false)] {
                for (x, y) in [(-500.0, -400.0), (64.0, 160.0), (1900.0, 1079.0)] {
                    assert_eq!(arriving(l, from, arrival_ms(l), Rect::new(x, y, 400.0, 225.0)), (0.0, 0.0, 1.0), "{l:?}");
                }
            }
        }
        assert_eq!(arrival_ms(Level::Still), 0.0);
        assert!(ALL.iter().all(|l| arrival_ms(*l) < 900.0), "the viewer is not kept waiting");
    }

    #[test]
    fn a_sheet_starts_on_its_opener_and_ends_in_its_place() {
        let (sheet, card) = (Rect::new(610.0, 200.0, 700.0, 680.0), Rect::new(64.0, 160.0, 400.0, 225.0));
        assert_eq!(grown(sheet, Some(card), 1.0), (1.0, 0.0, 0.0));
        let (s, dx, dy) = grown(sheet, Some(card), 0.0);
        assert!(s > 0.0 && s < 1.0);
        assert_eq!((960.0 + dx, 540.0 + dy), (264.0, 272.5), "its middle on the card's");
        let (s, dx, dy) = grown(sheet, None, 0.0);
        assert!(s > 0.85 && s < 1.0 && dx == 0.0 && dy == 0.0, "nothing to grow out of");
    }
}
