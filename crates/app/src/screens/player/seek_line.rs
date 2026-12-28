//! The played stretch of the seek bar. While a video is on its way to a place past its start (a
//! resume, a seek that loads again) the knob already stands there: the stretch up to it runs out
//! from the bar's start in a softer red, a light runs along it into the knob, and it fills once
//! the video plays there. How much of that moves is the "Motion" setting's.

use crate::motion::{smooth, Clock, Level};
use crate::ui;
use plx_ui::{Painter, Rect};

/// The stretch's way out to the knob.
const REACH_MS: f32 = 520.0;
/// From soft to the full red once the video is there.
const FILL_MS: f32 = 300.0;
/// One run of the light with the rest after it, and the share of that it runs.
const LIGHT_MS: f32 = 1700.0;
const LIGHT_RUNS: f32 = 0.78;
/// A seek that lands within this shows no sign of loading: it would only blink.
const SEEK_WAIT_MS: f32 = 350.0;
const SEEK_IN_MS: f32 = 200.0;
/// Not drawn for this long (the controls were hidden): what was fading is over.
const UNSEEN_MS: u32 = 200;
/// How opaque the stretch is while the video is on its way.
const SOFT: f32 = 0.5;

/// What the seek bar looks at each frame.
#[derive(Clone, Copy)]
pub struct Scene {
    pub now: u32,
    pub level: Level,
    /// The video is still on its way to where the knob stands.
    pub heading: bool,
    /// It is a start (not a seek in a video that already played).
    pub starting: bool,
    /// The controls can be seen (not while the opening picture still grows).
    pub seen: bool,
}

/// How the stretch looks in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// 0: played, in the full red. 1: still on its way.
    pub soft: f32,
    /// How much of the way to the knob the stretch has come.
    pub reach: f32,
    /// How far the light's head is, 0 at the bar's start, 1 at the knob; past 1 its tail runs in.
    pub light: Option<f32>,
}

const PLAYED: Look = Look { soft: 0.0, reach: 1.0, light: None };

#[derive(Default)]
pub struct SeekLine {
    heading: bool,
    /// The stretch runs out to the knob (a start), else only softens (a seek).
    runs_out: bool,
    /// Since the video set out.
    run: Clock,
    /// Since it got there, and how soft the stretch was then.
    there: Clock,
    from: f32,
    drawn: Option<u32>,
}

impl SeekLine {
    pub fn step(&mut self, sc: Scene) -> Look {
        let unseen = self.drawn.replace(sc.now).is_none_or(|at| sc.now.wrapping_sub(at) > UNSEEN_MS);
        if sc.heading && !self.heading {
            *self = SeekLine { heading: true, runs_out: sc.starting, drawn: self.drawn, ..Default::default() };
        } else if !sc.heading {
            if unseen {
                *self = SeekLine { drawn: self.drawn, ..Default::default() };
            } else if self.heading {
                self.from = self.soft();
                self.heading = false;
                self.there = Clock::default();
            }
        }
        if !self.heading && self.from <= 0.0 {
            return PLAYED;
        }
        if sc.seen {
            self.run.step(sc.now);
        }
        let reach = if self.runs_out { sc.level.ease(self.run.share(sc.level.ms(REACH_MS))).min(1.0) } else { 1.0 };
        let soft = if self.heading {
            self.soft()
        } else {
            self.there.step(sc.now);
            self.from * (1.0 - smooth(self.there.share(sc.level.ms(FILL_MS))))
        };
        if soft <= 0.0 && reach >= 1.0 {
            self.from = 0.0;
            return PLAYED;
        }
        Look { soft, reach, light: self.light(sc.level) }
    }

    fn soft(&self) -> f32 {
        if self.runs_out { 1.0 } else { smooth((self.run.ms - SEEK_WAIT_MS) / SEEK_IN_MS) }
    }

    /// The light sets out once the stretch is there; with "Still" there is none.
    fn light(&self, level: Level) -> Option<f32> {
        if level == Level::Still {
            return None;
        }
        let since = self.run.ms - level.ms(if self.runs_out { REACH_MS } else { SEEK_WAIT_MS });
        if since < 0.0 {
            return None;
        }
        let t = (since / level.ms(LIGHT_MS)).fract() / LIGHT_RUNS;
        // Head and tail: the run ends once the tail is in the knob too.
        (t < 1.0).then(|| smooth(t) * (1.0 + TAIL))
    }
}

/// The light's tail, as a share of the way to the knob, and at most this long.
const TAIL: f32 = 0.35;
const TAIL_PX: f32 = 300.0;
const SLICES: usize = 36;

/// How long the tail is on a stretch `way` long.
fn tail(way: f32) -> f32 {
    (way * TAIL).min(TAIL_PX)
}

/// The bar's line in `bar`, one piece per chapter (`cuts`: their edges, 0..=1) with a small gap
/// between them, played up to `head`.
pub fn draw(p: Painter, bar: Rect, cuts: &[f32], head: f32, look: Look) {
    let accent = ui::accent();
    let done = [accent[0], accent[1], accent[2], accent[3] * (1.0 - (1.0 - SOFT) * look.soft)];
    let way = head - bar.x;
    let end = bar.x + way * look.reach;
    for w in cuts.windows(2) {
        let gap = if w[1] < 1.0 { 4.0 } else { 0.0 };
        let (x0, x1) = (bar.x + bar.w * w[0], bar.x + bar.w * w[1] - gap);
        if x1 <= x0 {
            continue;
        }
        ui::fill(p, Rect::new(x0, bar.y, x1 - x0, bar.h), bar.h / 2.0, [1.0, 1.0, 1.0, 0.30]);
        let played = x1.min(end);
        if played <= x0 {
            continue;
        }
        ui::fill(p, Rect::new(x0, bar.y, played - x0, bar.h), bar.h / 2.0, done);
        if let Some(at) = look.light {
            // Short of the piece's round ends.
            light(p, bar, (x0 + bar.h / 2.0, played - bar.h / 2.0), light_head(bar.x, way, at), tail(way), look.soft);
        }
    }
    if look != PLAYED {
        ui::animating();
    }
}

/// Where the light's head is for `at` (see [`Look::light`]).
fn light_head(x: f32, way: f32, at: f32) -> f32 {
    x + (way + tail(way)) * at / (1.0 + TAIL)
}

/// The part of the light between `from` and `to`: brightest at its (soft) head, in a pale red.
fn light(p: Painter, bar: Rect, (from, to): (f32, f32), head: f32, tail: f32, a: f32) {
    let c = ui::accent().map(|c| c + (1.0 - c) * 0.72);
    let step = tail / SLICES as f32;
    for i in 0..SLICES {
        // On whole pixels: two slices sharing one would show as a line.
        let l = (head - tail + step * i as f32).round().max(from);
        let r = (head - tail + step * (i + 1) as f32).round().min(to);
        if r > l {
            let k = (i as f32 + 0.5) / SLICES as f32;
            ui::fill(p, Rect::new(l, bar.y, r - l, bar.h), 0.0, [c[0], c[1], c[2], 0.95 * a * k * k * ((1.0 - k) * 10.0).min(1.0)]);
        }
    }
}

/// How much the knob glows from the light running into it, 0..=1.
pub fn knob_glow(look: Look) -> f32 {
    // From just before the head arrives until the tail is in.
    look.light.map_or(0.0, |at| ((at - 0.92) / (TAIL + 0.08)).clamp(0.0, 1.0) * std::f32::consts::PI).sin().max(0.0) * look.soft
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(l: &mut SeekLine, from: u32, ms: u32, level: Level, heading: bool, starting: bool) -> Look {
        (from..from + ms).step_by(16).map(|now| l.step(Scene { now, level, heading, starting, seen: true })).last().unwrap()
    }

    #[test]
    fn a_resume_runs_out_to_the_knob_then_waits_then_fills() {
        let mut l = SeekLine::default();
        let first = run(&mut l, 0, 16, Level::Lively, true, true);
        assert_eq!((first.soft, first.reach, first.light), (1.0, 0.0, None));
        assert!((0.3..1.0).contains(&run(&mut l, 16, 100, Level::Lively, true, true).reach));
        let waits = run(&mut l, 112, 1200, Level::Lively, true, true);
        assert!(waits.reach == 1.0 && waits.soft == 1.0 && waits.light.is_some());
        let fills = run(&mut l, 1312, 160, Level::Lively, false, false);
        assert!(fills.soft > 0.0 && fills.soft < 1.0);
        assert_eq!(run(&mut l, 1472, 400, Level::Lively, false, false), PLAYED);
    }

    #[test]
    fn it_waits_for_the_opening_picture() {
        let mut l = SeekLine::default();
        for now in (0..340).step_by(16) {
            assert_eq!(l.step(Scene { now, level: Level::Lively, heading: true, starting: true, seen: false }).reach, 0.0);
        }
    }

    #[test]
    fn still_shows_the_place_without_moving() {
        let mut l = SeekLine::default();
        for now in (0..3000).step_by(16) {
            let look = l.step(Scene { now, level: Level::Still, heading: true, starting: true, seen: true });
            assert_eq!(look, Look { soft: 1.0, reach: 1.0, light: None });
        }
        assert_eq!(run(&mut l, 3000, 16, Level::Still, false, false), PLAYED);
    }

    #[test]
    fn a_quick_seek_does_not_blink_a_slow_one_shows() {
        let mut l = SeekLine::default();
        assert_eq!(run(&mut l, 0, 16, Level::Lively, false, false), PLAYED);
        let quick = run(&mut l, 16, 300, Level::Lively, true, false);
        assert_eq!((quick.soft, quick.reach, quick.light), (0.0, 1.0, None));
        assert_eq!(run(&mut l, 316, 16, Level::Lively, false, false), PLAYED);
        assert_eq!(run(&mut l, 332, 800, Level::Lively, true, false).soft, 1.0);
    }

    #[test]
    fn controls_brought_back_later_do_not_replay_the_end() {
        let mut l = SeekLine::default();
        run(&mut l, 0, 1000, Level::Lively, true, true);
        assert_eq!(run(&mut l, 9000, 16, Level::Lively, false, false), PLAYED);
    }

    #[test]
    fn bouncy_does_not_run_past_the_knob_and_the_light_ends_in_it() {
        let mut l = SeekLine::default();
        for now in (0..6000).step_by(16) {
            let look = l.step(Scene { now, level: Level::Bouncy, heading: true, starting: true, seen: true });
            assert!((0.0..=1.0).contains(&look.reach) && (0.0..=1.0).contains(&knob_glow(look)));
        }
        assert_eq!(light_head(96.0, 800.0, 0.0), 96.0);
        assert!((light_head(96.0, 800.0, 1.0 + TAIL) - tail(800.0) - 896.0).abs() < 0.01, "the tail is in too");
    }
}
