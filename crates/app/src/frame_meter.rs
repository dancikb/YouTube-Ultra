//! "Frame meter" (Settings > TV & app): how smooth the last movement was, in numbers, for a problem
//! report or for comparing the Motion steps on a TV.

/// A pause this long between two frames is the app at rest, not a slow frame.
const REST_MS: f32 = 250.0;
/// A movement shorter than this many frames says nothing.
const FEW: u32 = 6;
/// Later than this, a 60 Hz screen showed the frame before twice.
const LATE_MS: f32 = 25.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub fps: f32,
    pub worst_ms: f32,
    /// Frames that came later than one screen refresh and a half.
    pub late: u32,
    pub frames: u32,
}

#[derive(Default)]
pub struct Meter {
    last_us: Option<u64>,
    n: u32,
    sum: f32,
    worst: f32,
    late: u32,
    pub reading: Option<Reading>,
}

impl Meter {
    /// A frame was shown at `now_us`; `moving`: something on it moves.
    pub fn frame(&mut self, now_us: u64, moving: bool) {
        let ms = self.last_us.replace(now_us).map(|t| now_us.saturating_sub(t) as f32 / 1000.0);
        match ms {
            Some(ms) if moving && ms < REST_MS => {
                self.n += 1;
                self.sum += ms;
                self.worst = self.worst.max(ms);
                self.late += u32::from(ms > LATE_MS);
                if self.n >= FEW {
                    self.reading = Some(Reading { fps: 1000.0 * self.n as f32 / self.sum, worst_ms: self.worst, late: self.late, frames: self.n });
                }
            }
            // (Its own last frame, and one on its own, belong to no movement.)
            _ => *self = Meter { last_us: self.last_us, reading: self.reading, ..Default::default() },
        }
    }
}

/// The reading's text is drawn anew this often while things move: more would cost what it measures.
const SHOW_MS: u64 = 400;

/// The meter on the screen.
#[derive(Default)]
pub struct Overlay {
    meter: Meter,
    shown: Option<Reading>,
    shown_at_us: u64,
    logged: Option<Reading>,
    moved_us: u64,
}

impl Overlay {
    /// A frame was shown.
    /// `moving`: for something other than the background's slow drift, which is drawn less often
    /// on purpose.
    pub fn frame(&mut self, now_us: u64, moving: bool) {
        self.meter.frame(now_us, moving);
        if moving {
            self.moved_us = now_us;
        }
    }

    /// Every loop pass. True: the movement is over and its numbers are not on the screen yet.
    pub fn due(&mut self, now_us: u64) -> bool {
        let over = now_us.saturating_sub(self.moved_us) as f32 / 1000.0 > REST_MS;
        let Some(r) = self.meter.reading.filter(|_| over) else { return false };
        if self.logged != Some(r) {
            self.logged = Some(r);
            crate::log(&format!("frames: {} ({})", r.text(), crate::motion::LEVELS[crate::motion::level() as usize]));
        }
        self.shown.replace(r) != Some(r)
    }

    pub fn draw(&mut self, now_us: u64) {
        if now_us.saturating_sub(self.shown_at_us) > SHOW_MS * 1000 {
            self.shown = self.meter.reading;
            self.shown_at_us = now_us;
        }
        let Some(r) = self.shown else { return };
        use crate::ui;
        let p = plx_ui::Painter::root();
        let _raw = crate::looks::raw();
        let at = plx_ui::Rect::new(24.0, 1080.0 - 24.0 - 44.0, 560.0, 44.0);
        ui::fill(p, at, 14.0, [0.0, 0.0, 0.0, 0.75]);
        ui::text_raw(p, &format!("{} \u{00B7} {}", r.text(), crate::motion::LEVELS[crate::motion::level() as usize]), at.x + 18.0, at.y + 7.0, 22, [0.6, 1.0, 0.6, 1.0], ui::ALIGN_LEFT, false);
    }
}

impl Reading {
    fn text(&self) -> String {
        format!("{:.0} fps \u{00B7} slowest {:.0} ms \u{00B7} {} of {} late", self.fps, self.worst_ms, self.late, self.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_a_movement_and_not_the_rest_after_it() {
        let mut m = Meter::default();
        let mut t = 0;
        for i in 0..31 {
            m.frame(t, true);
            t += if i == 10 { 50_000 } else { 16_667 };
        }
        let r = m.reading.unwrap();
        assert_eq!((r.frames, r.late, r.worst_ms.round()), (30, 1, 50.0));
        assert!((r.fps - 56.0).abs() < 1.5, "{r:?}");
        // At rest for seconds, then one frame: the last movement still stands.
        m.frame(t + 5_000_000, false);
        assert_eq!(m.reading, Some(r));
        // The next movement starts from nothing.
        t += 6_000_000;
        for _ in 0..12 {
            m.frame(t, true);
            t += 16_667;
        }
        assert_eq!(m.reading.unwrap().late, 0);
    }

    #[test]
    fn a_frame_or_two_are_no_movement() {
        let mut m = Meter::default();
        for i in 0..3 {
            m.frame(i * 16_667, true);
        }
        assert_eq!(m.reading, None);
    }
}
