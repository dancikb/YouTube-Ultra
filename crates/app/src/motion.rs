//! How things move ("Motion" in Settings > Appearance): one feel for the whole app. The curves, the way
//! a page's cards come in, and the way a sheet grows out of what opened it. Everything here runs
//! only after a press or when a page's cards arrive, and ends: at rest nothing asks for frames.

use plx_gfx::gfx::Zoom;
use plx_ui::{Painter, Rect};
use std::cell::Cell;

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

thread_local! {
    /// (Drawing is one thread's work.)
    static LEVEL: Cell<Level> = const { Cell::new(Level::Lively) };
}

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

/// All that a sheet growing out of `opener` covers on its way (Bouncy goes a little past the end).
fn way(sheet: Rect, opener: Option<Rect>) -> Rect {
    let o = opener.unwrap_or(sheet);
    let (x0, y0) = (sheet.x.min(o.x), sheet.y.min(o.y));
    let (x1, y1) = ((sheet.x + sheet.w).max(o.x + o.w), (sheet.y + sheet.h).max(o.y + o.h));
    let (mx, my) = ((x1 - x0) * 0.08, (y1 - y0) * 0.08);
    let (x, y) = ((x0 - mx).max(0.0), (y0 - my).max(0.0));
    Rect::new(x, y, (x1 + mx).min(1920.0) - x, (y1 + my).min(1080.0) - y)
}

/// 0..=1 with soft ends.
pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The "Motion" setting, each frame (the host).
pub fn set(name: &str) {
    let l = Level::named(name);
    LEVEL.set(l);
    plx_gfx::gfx::set_still(l == Level::Still);
    plx_gfx::gfx::set_spring_pace(l.pace());
    plx_ui::containers::transition::set_dip_pace(l.fade_pace() * slow());
    plx_ui::card_row::set_pop_bounce(l == Level::Bouncy);
}

pub fn level() -> Level {
    LEVEL.get()
}

/// One frame of something that follows the focus (the bar's lens); Bouncy swings past it.
pub fn glide(sp: &mut plx_ui::Spring, target: f32, dt: f32) {
    const K: f32 = 900.0;
    match level() {
        Level::Bouncy => sp.step_zeta(target, K * 0.6, 0.45, dt),
        _ => sp.step(target, K, dt),
    }
}

// ---------- things that follow something, frame by frame ----------

/// The frame being drawn. A page can be drawn more than once in one: what follows takes one step.
#[derive(Clone, Copy, Default)]
struct Frame {
    n: u32,
    ms: u32,
    /// Its length in seconds.
    dt: f32,
}

thread_local! {
    static FRAME: Cell<Frame> = const { Cell::new(Frame { n: 0, ms: 0, dt: 0.0 }) };
}

/// A frame begins (the main loop).
pub fn begin_frame(now: u32) {
    FRAME.with(|f| {
        let was = f.get();
        let ms = (now.wrapping_sub(was.ms) as f32).min(50.0) * slow();
        f.set(Frame { n: was.n.wrapping_add(1), ms: now, dt: ms / 1000.0 });
    });
}

/// How long this frame came after the one before it.
pub fn frame_ms() -> f32 {
    FRAME.with(Cell::get).dt * 1000.0
}

/// `N` numbers on their way to others. Not drawn in the frame before, they are there at once:
/// what was off the screen does not come flying from where it was last seen.
#[derive(Clone, Copy, Debug)]
pub struct Follow<const N: usize> {
    at: [plx_ui::Spring; N],
    /// The frame it was drawn in last.
    n: Option<u32>,
}

impl<const N: usize> Default for Follow<N> {
    fn default() -> Self {
        Follow { at: [plx_ui::Spring::at(0.0); N], n: None }
    }
}

impl<const N: usize> Follow<N> {
    /// It stands at `at`, as if drawn there in the frame before this one.
    pub fn from(at: [f32; N]) -> Self {
        Follow { at: at.map(plx_ui::Spring::at), n: Some(FRAME.with(Cell::get).n.wrapping_sub(1)) }
    }

    /// This frame's place on the way to `to`, `near` it counting as there. `swing`: Bouncy goes
    /// past it.
    pub fn step(&mut self, to: [f32; N], near: f32, swing: bool) -> [f32; N] {
        let f = FRAME.with(Cell::get);
        let seen = self.n.replace(f.n);
        if seen == Some(f.n) {
            return self.at.map(|s| s.pos);
        }
        let rest = to.map(plx_ui::Spring::at);
        if seen != Some(f.n.wrapping_sub(1)) || level() == Level::Still {
            self.at = rest;
            return to;
        }
        for (s, to) in self.at.iter_mut().zip(to) {
            if swing {
                glide(s, to, f.dt);
            } else {
                s.step(to, 500.0, f.dt);
            }
        }
        if self.at.iter().zip(to).all(|(s, to)| (s.pos - to).abs() < near && s.vel.abs() < near * 60.0) {
            self.at = rest;
        } else {
            crate::ui::animating();
        }
        self.at.map(|s| s.pos)
    }
}

/// The white lens of a list or a group of buttons, on its way to where the focus is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lens {
    at: Follow<4>,
    /// The panel or row of buttons it is in.
    group: u32,
}

impl Lens {
    /// Where it is drawn now. `to`: the focused element, `None` while the focus is elsewhere.
    pub fn step(&mut self, to: Option<Rect>) -> Option<Rect> {
        let Some(r) = to else {
            self.at = Follow::default();
            return None;
        };
        let [x, y, w, h] = self.at.step([r.x, r.y, r.w, r.h], 0.5, true);
        Some(Rect::new(x, y, w.max(1.0), h.max(1.0)))
    }

    /// The same where the focus goes between panels or rows of buttons: the lens glides inside
    /// one of them (`group`) and is at once in another, never across what lies between.
    pub fn step_in(&mut self, group: u32, to: Option<Rect>) -> Option<Rect> {
        if std::mem::replace(&mut self.group, group) != group {
            self.at = Follow::default();
        }
        self.step(to)
    }
}

/// The lens covers most of `r`: what is written there is dark now.
pub fn under(lens: Option<Rect>, r: Rect) -> bool {
    lens.is_some_and(|l| {
        let w = (l.x + l.w).min(r.x + r.w) - l.x.max(r.x);
        let h = (l.y + l.h).min(r.y + r.h) - l.y.max(r.y);
        w > r.w * 0.5 && h > r.h * 0.5
    })
}

/// What the rows of a list showed last: for a switch's knob on its way, a value that has just
/// changed, a row that changed its place.
#[derive(Clone, Debug, Default)]
pub struct Marks(std::collections::HashMap<u64, (u64, Follow<1>)>);

impl Marks {
    /// The things seen in a list and no longer drawn are few; past this many they go.
    const KEEP: usize = 900;

    fn entry(&mut self, key: &str, kind: u8) -> &mut (u64, Follow<1>) {
        if self.0.len() > Self::KEEP {
            self.0.clear();
        }
        self.0.entry(hash(&(key, kind))).or_default()
    }

    /// The knob of the switch named `key`: 0 off, 1 on.
    pub fn knob(&mut self, key: &str, on: bool) -> f32 {
        self.entry(key, 0).1.step([on as u8 as f32], 0.01, true)[0]
    }

    /// How far the value `v` of the row `key` has come in: 1 once it stands there.
    pub fn value(&mut self, key: &str, v: &str) -> f32 {
        let (was, k) = self.entry(key, 1);
        let new = hash(&v);
        if std::mem::replace(was, new) != new && k.n.is_some_and(|n| n == FRAME.with(Cell::get).n.wrapping_sub(1)) {
            *k = Follow::from([0.0]);
        }
        k.step([1.0], 0.01, false)[0].clamp(0.0, 1.0)
    }

    /// [`place`](Self::place), and how much of the row is there (0 to 1). `from`: it was not there
    /// before, and comes out of the row there, clearer the further it has come.
    pub fn place_from(&mut self, key: &str, i: usize, from: Option<usize>) -> (f32, f32) {
        if let Some(at) = from {
            self.entry(key, 2).1 = Follow::from([at as f32]);
            self.entry(key, 3).1 = Follow::from([0.0]);
        }
        let there = self.entry(key, 3).1.step([1.0], 0.01, false)[0].clamp(0.0, 1.0);
        (self.place(key, i), there * there * there)
    }

    /// The place (in rows) of the row named `key`, which belongs at `i`.
    pub fn place(&mut self, key: &str, i: usize) -> f32 {
        self.entry(key, 2).1.step([i as f32], 0.01, false)[0]
    }
}

fn hash(v: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// Rows coming in one after the other, once the page shows others.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cascade {
    /// Where they come from, in pixels.
    from: (f32, f32),
    clock: Option<Clock>,
}

const ROW_MS: f32 = 200.0;
const ROW_WAIT_MS: f32 = 16.0;
/// The rows after this many come with it.
const ROW_LAST: usize = 9;

impl Cascade {
    pub fn start(&mut self, dx: f32, dy: f32) {
        *self = Cascade { from: (dx, dy), clock: (level() != Level::Still).then(Clock::default) };
    }

    /// Once a frame, before the rows.
    pub fn step(&mut self) {
        let Some(c) = &mut self.clock else { return };
        if c.step(FRAME.with(Cell::get).ms) >= level().ms(ROW_MS + ROW_WAIT_MS * ROW_LAST as f32) {
            self.clock = None;
        } else {
            crate::ui::animating();
        }
    }

    /// The painter of row `i` of those shown.
    pub fn row(&self, p: Painter, i: usize) -> Painter {
        let Some(c) = self.clock else { return p };
        let level = level();
        let t = ((c.ms - level.ms(ROW_WAIT_MS * i.min(ROW_LAST) as f32)) / level.ms(ROW_MS)).clamp(0.0, 1.0);
        let left = (1.0 - level.ease(t)) * level.travel().max(0.5);
        p.translate(self.from.0 * left, self.from.1 * left).alpha(smooth(t * 1.6))
    }
}

/// A panel that slides in from the right edge: how much of its width is still outside, by when it
/// was opened and when it began to close. `None`: it is gone.
pub fn drawer(opened_ms: u32, closing_at: Option<u32>, now: u32) -> Option<f32> {
    let level = level();
    let share = |since: u32, ms: f32| {
        let ms = level.ms(ms);
        if ms <= 0.0 { 1.0 } else { (now.wrapping_sub(since) as f32 * slow() / ms).min(1.0) }
    };
    let t = share(opened_ms, 260.0);
    let out = closing_at.map_or(0.0, |at| share(at, 160.0));
    if out >= 1.0 {
        return None;
    }
    if t < 1.0 || closing_at.is_some() {
        crate::ui::animating();
    }
    // (No swing here: past its place it would leave a gap at the edge.)
    Some((1.0 - t).powi(3) + out * out)
}

/// A page during a page change (the dispatcher): it fades, and stands a little aside. A video
/// opens and closes its own way (`opening.rs`).
pub fn page_change(p: Painter, a: f32, way: plx_ui::dispatch::PageWay) -> Painter {
    if way.video || a >= 1.0 { p } else { p.translate(page_shift(a, way.coming, way.dir), 0.0).alpha(a) }
}

/// How far a page stands aside while it fades: `a` is how much of it is there. `dir`: 1 towards a
/// page further in (it comes from the right), -1 back, 0 neither.
fn page_shift(a: f32, coming: bool, dir: i8) -> f32 {
    let way = if coming { 90.0 } else { -60.0 };
    if a >= 1.0 { 0.0 } else { way * dir as f32 * (1.0 - a) * (1.0 - a) * level().travel() }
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
        let from = self.opener.or_else(|| OPENER.with(Cell::get).filter(|_| !self.begun));
        crate::glass::before_sheet(p, way(sheet, from));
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

    /// Frames 16 ms apart, `f` run in each; how many until it says it is there.
    fn frames_until(mut f: impl FnMut() -> bool) -> usize {
        let from = FRAME.with(Cell::get).ms;
        (1..400).find(|i| {
            begin_frame(from + *i as u32 * 16);
            f()
        }).expect("it arrives")
    }

    #[test]
    fn the_lens_glides_to_the_next_row_and_jumps_to_one_after_a_break() {
        set("lively");
        let row = |i: f32| Rect::new(10.0, 100.0 + 60.0 * i, 400.0, 54.0);
        let mut l = Lens::default();
        begin_frame(1000);
        assert_eq!(l.step(Some(row(0.0))).unwrap().y, 100.0, "first seen: there");
        begin_frame(1016);
        let y = l.step(Some(row(1.0))).unwrap().y;
        assert!(y > 100.0 && y < 160.0, "{y}");
        assert_eq!(l.step(Some(row(1.0))).unwrap().y, y, "the page drawn twice in a frame");
        let n = frames_until(|| l.step(Some(row(1.0))).unwrap().y == 160.0);
        assert!((5..30).contains(&n), "{n} frames");
        begin_frame(5000);
        begin_frame(5016);
        assert_eq!(l.step(Some(row(7.0))).unwrap().y, 520.0, "it was not on the screen");
        set("still");
        begin_frame(5032);
        assert_eq!(l.step(Some(row(2.0))).unwrap().y, 220.0);
        set("lively");
    }

    #[test]
    fn the_lens_does_not_cross_from_one_panel_to_another() {
        set("lively");
        let (left, right) = (Rect::new(80.0, 300.0, 500.0, 70.0), Rect::new(660.0, 160.0, 1170.0, 60.0));
        let mut l = Lens::default();
        begin_frame(1000);
        l.step_in(0, Some(left));
        begin_frame(1016);
        assert_eq!(l.step_in(1, Some(right)).unwrap().x, 660.0, "there at once");
        begin_frame(1032);
        let y = l.step_in(1, Some(Rect::new(660.0, 220.0, 1170.0, 60.0))).unwrap().y;
        assert!(y > 160.0 && y < 220.0, "inside a panel it glides: {y}");
        begin_frame(1048);
        assert_eq!(l.step_in(0, Some(left)).unwrap().x, 80.0, "and back");
    }

    #[test]
    fn ink_is_dark_where_the_lens_is() {
        let r = Rect::new(0.0, 100.0, 300.0, 50.0);
        assert!(under(Some(r), r) && !under(None, r));
        assert!(under(Some(Rect::new(0.0, 120.0, 300.0, 50.0)), r));
        assert!(!under(Some(Rect::new(0.0, 130.0, 300.0, 50.0)), r));
        assert!(!under(Some(Rect::new(400.0, 100.0, 300.0, 50.0)), r));
    }

    #[test]
    fn a_switch_slides_only_when_it_is_flipped() {
        set("lively");
        let mut m = Marks::default();
        begin_frame(1000);
        assert_eq!((m.knob("a", true), m.value("a", "On")), (1.0, 1.0), "first seen");
        begin_frame(1016);
        let (k, v) = (m.knob("a", false), m.value("a", "Off"));
        assert!(k > 0.0 && k < 1.0 && v < 1.0, "{k} {v}");
        frames_until(|| {
            let v = m.value("a", "Off");
            m.knob("a", false) == 0.0 && v == 1.0
        });
        assert_eq!(m.place("row", 3), 3.0);
    }

    #[test]
    fn rows_come_in_one_after_the_other_and_end_in_place() {
        for l in LEVELS {
            set(l);
            let mut c = Cascade::default();
            let p = Painter::root();
            c.start(0.0, 40.0);
            begin_frame(1000);
            c.step();
            if *l == "still" {
                assert_eq!(c.row(p, 5).dy(), 0.0);
                continue;
            }
            assert!(c.row(p, 0).dy() > 0.0, "{l}");
            frames_until(|| {
                c.step();
                assert!(c.clock.is_none() || c.row(p, 0).dy() <= c.row(p, 6).dy() || *l == "bouncy", "{l}");
                c.clock.is_none()
            });
            assert_eq!(c.row(p, 9).dy(), 0.0);
        }
        set("lively");
    }

    #[test]
    fn a_drawer_slides_in_and_out() {
        set("lively");
        assert_eq!(drawer(1000, None, 1000), Some(1.0));
        assert_eq!(drawer(1000, None, 2000), Some(0.0));
        assert!(drawer(1000, Some(2000), 2080).is_some_and(|x| x > 0.0 && x < 1.0));
        assert_eq!(drawer(1000, Some(2000), 2200), None);
        set("still");
        assert_eq!(drawer(1000, None, 1000), Some(0.0));
        assert_eq!(drawer(1000, Some(1000), 1000), None);
        set("lively");
    }

    #[test]
    fn a_page_further_in_comes_from_the_right() {
        set("lively");
        assert!(page_shift(0.2, true, 1) > 0.0 && page_shift(0.2, false, 1) < 0.0);
        assert!(page_shift(0.2, true, -1) < 0.0 && page_shift(0.2, false, -1) > 0.0);
        assert_eq!(page_shift(1.0, true, 1), 0.0);
        assert_eq!(page_shift(0.3, true, 0), 0.0);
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
