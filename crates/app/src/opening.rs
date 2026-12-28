//! A video opens out of its card: the card's picture grows until it fills the screen, blends into
//! the frame the video starts at, and stays until the video itself plays. Left with BACK, the
//! picture goes back into the card.

use crate::motion::{Clock, Level};
use crate::player::Phase;
use plx_ui::{Painter, Rect};
use std::cell::RefCell;

pub const FULL: [f32; 4] = [0.0, 0.0, 1920.0, 1080.0];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    /// From the card to the whole screen.
    Grow,
    /// The whole screen, until the video plays.
    Hold,
    /// Gone from over the playing video.
    Fade,
    /// BACK was pressed: the whole screen until the list is there.
    Leave,
    /// Into the card.
    Shrink,
}

/// What the state machine looks at each frame.
pub struct Scene<'a> {
    pub now: u32,
    pub level: Level,
    pub top: Option<&'a str>,
    pub phase: &'a Phase,
    /// The player's screen is switched off, or the mini player has the video.
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub struct Show {
    pub video_id: String,
    pub thumb: String,
    pub card: [f32; 4],
    pub stage: Stage,
    clock: Clock,
    /// Since it began, through its stages.
    age: Clock,
    /// The page it was opened from.
    origin: Option<String>,
}

impl Show {
    pub fn open(video_id: &str, thumb: &str, card: [f32; 4]) -> Show {
        Show { video_id: video_id.into(), thumb: thumb.into(), card, stage: Stage::Grow, clock: Clock::default(), age: Clock::default(), origin: None }
    }

    /// The video after the one that played: its picture is there at full size, without a card.
    pub fn next(video_id: &str, thumb: &str) -> Show {
        Show { stage: Stage::Hold, ..Show::open(video_id, thumb, FULL) }
    }

    pub fn leave(video_id: &str, thumb: &str, card: [f32; 4]) -> Show {
        Show { stage: Stage::Leave, ..Show::open(video_id, thumb, card) }
    }

    /// One frame. False: it is over.
    pub fn step(&mut self, sc: &Scene<'_>) -> bool {
        if sc.hidden {
            return false;
        }
        self.clock.step(sc.now);
        self.age.step(sc.now);
        let player = sc.top == Some("player");
        let failed = matches!(sc.phase, Phase::Failed(_));
        let elsewhere = self.stage == Stage::Grow && self.elsewhere(sc.top);
        let done = self.clock.ms >= sc.level.ms(self.ms());
        match self.stage {
            Stage::Grow if player && failed => return false,
            Stage::Grow if elsewhere => return false,
            Stage::Grow if done && player => self.go(Stage::Hold),
            Stage::Grow => return self.clock.ms < WAIT_MS,
            Stage::Hold if !player || failed => return false,
            Stage::Hold if !matches!(sc.phase, Phase::Idle | Phase::Resolving | Phase::Loading) => self.go(Stage::Fade),
            Stage::Hold => {}
            Stage::Fade => return player && !done,
            Stage::Leave if !player && self.age.ms >= LEAVE_IN_MS => self.go(Stage::Shrink),
            Stage::Leave => return self.clock.ms < WAIT_MS,
            Stage::Shrink => return !player && !done,
        }
        true
    }

    /// Another page than the player came up (a PIN is asked first): the picture must not cover it.
    fn elsewhere(&mut self, top: Option<&str>) -> bool {
        let Some(top) = top.filter(|t| *t != "player") else { return false };
        // A card's menu gives way to the page it was over.
        if self.origin.as_deref().is_none_or(|o| o == "menu") {
            self.origin = Some(top.to_string());
        }
        self.origin.as_deref() != Some(top)
    }

    fn go(&mut self, stage: Stage) {
        self.stage = stage;
        self.clock.ms = 0.0;
    }

    fn ms(&self) -> f32 {
        match self.stage {
            Stage::Grow => 340.0,
            Stage::Fade => 280.0,
            Stage::Shrink => 300.0,
            Stage::Hold | Stage::Leave => 0.0,
        }
    }

    /// Time in the present stage, ms.
    pub fn stage_ms(&self) -> f32 {
        self.clock.ms
    }

    /// Something of it changes from frame to frame.
    pub fn moves(&self) -> bool {
        self.stage != Stage::Hold
    }

    /// Where the picture is, how round its corners are, how opaque it is.
    pub fn place(&self, level: Level) -> ([f32; 4], f32, f32) {
        let t = self.clock.share(level.ms(self.ms()));
        let full = full_for(self.card);
        // How far it is towards the whole screen.
        let k = match self.stage {
            Stage::Grow => level.ease(t),
            // Into the card without going past it: that would show under the card's own frame.
            Stage::Shrink => 1.0 - Level::Calm.ease(t),
            _ => 1.0,
        };
        let r = std::array::from_fn(|i| if k == 1.0 { full[i] } else { self.card[i] + (full[i] - self.card[i]) * k });
        // The picture stays a moment longer: the TV shows the video's plane a little after the
        // player says that it plays.
        let a = match self.stage {
            Stage::Fade => 1.0 - crate::motion::smooth((t - 0.3) / 0.7),
            // Over the video that plays, not instead of it from one frame to the next.
            Stage::Leave | Stage::Shrink => crate::motion::smooth(self.age.ms / LEAVE_IN_MS),
            // (Out of a card it has been there for longer than this.)
            Stage::Hold => crate::motion::smooth(self.age.ms / NEXT_IN_MS),
            _ => 1.0,
        };
        (r, crate::looks::card_rad() * (1.0 - k).max(0.0), a)
    }
}

/// The whole-screen place of a picture shaped as `card` is: a Short stands between black sides.
pub fn full_for(card: [f32; 4]) -> [f32; 4] {
    let shape = card[2] / card[3].max(1.0);
    if shape > 1.6 {
        return FULL;
    }
    let w = 1080.0 * shape;
    [960.0 - w / 2.0, 0.0, w, 1080.0]
}

/// Without its page by then (a PIN is asked, BACK did not leave), the picture goes.
const WAIT_MS: f32 = 900.0;
const LEAVE_IN_MS: f32 = 70.0;
/// The picture of the video that follows another comes in over this long.
const NEXT_IN_MS: f32 = 220.0;
/// The video's own frame takes the thumbnail's place over this long.
const BLEND_MS: f32 = 250.0;
/// A video that is there sooner needs no spinner.
const SPINNER_MS: f32 = 700.0;
/// The player's controls come in over this long once the picture has arrived.
const CONTROLS_MS: f32 = 160.0;

// ---------- the one on screen ----------

/// The focused card with a video, as last drawn.
struct Card {
    video_id: String,
    thumb: String,
    rect: [f32; 4],
}

#[derive(Default)]
struct Now {
    card: Option<Card>,
    show: Option<Show>,
    /// The video's frame at its position, from its storyboard.
    board: Option<yt_core::storyboard::Frame>,
    blend: Clock,
    /// The storyboard sheet of the playing position, fetched ahead for the way back.
    warmed: String,
}

thread_local! {
    static NOW: RefCell<Now> = RefCell::new(Now::default());
}

/// Card drawing (`ui::CardsSrc::overlay`): the focused card at `screen`.
pub fn note_focused(card: &crate::store::Card, screen: Rect) {
    NOW.with(|n| {
        let n = &mut n.borrow_mut();
        let rect = [screen.x, screen.y, screen.w, screen.h];
        let id = card.video_id().filter(|_| !card.thumb.is_empty());
        match (id, &mut n.card) {
            (Some(id), Some(c)) if c.video_id == id && c.thumb == card.thumb => c.rect = rect,
            (Some(id), c) => *c = Some(Card { video_id: id.into(), thumb: card.thumb.clone(), rect }),
            (None, c) => *c = None,
        }
        let Now { card: Some(c), show: Some(s), .. } = &mut **n else { return };
        // The list may have moved meanwhile: into the card where it is now.
        if matches!(s.stage, Stage::Leave | Stage::Shrink) && s.video_id == c.video_id {
            s.card = c.rect;
        }
    });
}

/// `video_id` was asked for: out of the focused card, when it is that card's.
pub fn begin(video_id: &str) {
    if crate::motion::level() == Level::Still {
        return;
    }
    NOW.with(|n| {
        let n = &mut n.borrow_mut();
        let Some(c) = n.card.as_ref().filter(|c| c.video_id == video_id) else { return };
        n.show = Some(Show::open(video_id, &c.thumb, c.rect));
        n.board = None;
        n.blend = Clock::default();
    });
    crate::ui::animating();
}

/// `video_id` was picked from the player's own rows: out of its card there, at `rect`.
pub fn begin_from(video_id: &str, thumb: &str, rect: Rect) {
    start(Show::open(video_id, thumb, [rect.x, rect.y, rect.w, rect.h]));
}

/// `video_id` follows the one that played. A picture on its way out of a card goes on.
pub fn follow(video_id: &str, thumb: &str) {
    if !NOW.with(|n| n.borrow().show.as_ref().is_some_and(|s| s.stage == Stage::Grow && s.video_id == video_id)) {
        start(Show::next(video_id, thumb));
    }
}

fn start(show: Show) {
    if crate::motion::level() == Level::Still || show.thumb.is_empty() {
        return;
    }
    NOW.with(|n| {
        let n = &mut n.borrow_mut();
        n.show = Some(show);
        n.board = None;
        n.blend = Clock::default();
    });
    crate::ui::animating();
}

/// The player's page is left for the list the video was opened from.
pub fn leave(st: &crate::host::PlayerView) {
    if crate::motion::level() == Level::Still || matches!(st.phase, Phase::Failed(_)) || st.mini.is_some() || crate::screens::player::dark() {
        return;
    }
    NOW.with(|n| {
        let n = &mut n.borrow_mut();
        let Some(c) = n.card.as_ref().filter(|c| c.video_id == st.video_id) else { return };
        n.show = Some(Show::leave(&st.video_id, &c.thumb, c.rect));
        n.board = frame_of(st);
    });
    crate::ui::animating();
}

fn frame_of(st: &crate::host::PlayerView) -> Option<yt_core::storyboard::Frame> {
    let level = yt_core::storyboard::best_level(&st.extras.levels, 320)?;
    (st.duration_ms > 0 && !st.live).then(|| yt_core::storyboard::frame_at(level, st.shown_ms(), st.duration_ms))
}

/// Main thread, every loop pass, after the input was handled and before the frame is drawn.
pub fn frame(st: &crate::host::PlayerView, top: Option<&str>, now: u32) {
    NOW.with(|n| {
        let n = &mut *n.borrow_mut();
        let level = crate::motion::level();
        let on_player = top == Some("player") && st.mini.is_none();
        if on_player && level != Level::Still && st.phase == Phase::Playing && st.position_ms > 5000 {
            if let Some(f) = frame_of(st).filter(|f| f.sheet_url != n.warmed) {
                plx_ui::tex::warm_on(1, &f.sheet_url, 0, 0, false);
                n.warmed = f.sheet_url;
            }
        }
        let Some(s) = &mut n.show else { return };
        let same = st.video_id == s.video_id;
        // The player went on to another video before this one was seen.
        let gone = s.stage == Stage::Hold && !same && s.stage_ms() > 500.0;
        let phase = if same { &st.phase } else { &Phase::Idle };
        if !s.step(&Scene { now, level, top, phase, hidden: gone || st.mini.is_some() || crate::screens::player::dark() }) {
            n.show = None;
            crate::ui::animating();
            return;
        }
        if s.stage == Stage::Hold && same && n.board.is_none() {
            n.board = frame_of(st);
        }
        if s.moves() || s.stage_ms() < CONTROLS_MS.max(SPINNER_MS) + 50.0 {
            crate::ui::animating();
        }
    });
}

/// The picture stands for what loads: no other sign of it is needed yet.
pub fn on() -> bool {
    NOW.with(|n| n.borrow().show.is_some())
}

/// How much of the player's controls shows.
pub fn controls_alpha() -> f32 {
    NOW.with(|n| match &n.borrow().show {
        Some(s) if s.stage == Stage::Grow => 0.0,
        Some(s) if s.stage == Stage::Hold => crate::motion::smooth(s.stage_ms() / CONTROLS_MS),
        _ => 1.0,
    })
}

/// Over everything: the picture on its way to the whole screen, or back into its card.
pub fn draw_over(now: u32) {
    NOW.with(|n| {
        let n = &mut *n.borrow_mut();
        if n.show.as_ref().is_some_and(|s| matches!(s.stage, Stage::Grow | Stage::Leave | Stage::Shrink)) {
            n.draw(Painter::root(), now);
        }
    });
}

/// In the player, under the captions and controls: the picture until the video plays.
/// `spinner`: nothing else says that it loads.
pub fn draw_held(p: Painter, spinner: bool, now: u32) {
    NOW.with(|n| {
        let n = &mut *n.borrow_mut();
        let Some((stage, ms)) = n.show.as_ref().map(|s| (s.stage, s.stage_ms())) else { return };
        if !matches!(stage, Stage::Hold | Stage::Fade) {
            return;
        }
        n.draw(p, now);
        if spinner && stage == Stage::Hold && ms > SPINNER_MS {
            crate::ui::fill(p, Rect::new(910.0, 490.0, 100.0, 100.0), 50.0, [0.0, 0.0, 0.0, 0.45]);
            crate::ui::spinner(p, now, 960.0, 540.0);
        }
    });
}

impl Now {
    fn draw(&mut self, p: Painter, now: u32) {
        let Some(s) = &self.show else { return };
        let ([x, y, w, h], rad, a) = s.place(crate::motion::level());
        let r = Rect::new(x, y, w, h);
        let ink = |a: f32| crate::ui::dimmed([1.0, 1.0, 1.0, a]);
        let back = matches!(s.stage, Stage::Leave | Stage::Shrink);
        let full = full_for(s.card);
        // How far it is towards the whole screen.
        let k = ((w - s.card[2]) / (full[2] - s.card[2]).max(1.0)).clamp(0.0, 1.0);
        let board = self.board.as_ref().filter(|_| s.stage != Stage::Grow).and_then(|f| {
            let (tex, tw, th) = plx_ui::tex::resolve_wh_on(1, &f.sheet_url, 0, 0, false);
            (tex != 0 && tw > 0.0 && th > 0.0 && f.w > 1 && f.h > 1).then(|| {
                // Half a pixel in: the frames next to it on the sheet must not show at the edges.
                let uv = [(f.x as f32 + 0.5) / tw, (f.y as f32 + 0.5) / th, (f.w as f32 - 1.0) / tw, (f.h as f32 - 1.0) / th];
                (tex, uv, f.w as f32 / f.h as f32)
            })
        });
        let b = match (&board, back) {
            (None, _) => 0.0,
            // Lands on the card as the thumbnail that is there.
            (_, true) => crate::motion::smooth(k),
            _ => {
                self.blend.step(now);
                let b = self.blend.share(BLEND_MS);
                if b < 1.0 {
                    crate::ui::animating();
                }
                crate::motion::smooth(b)
            }
        };
        // The video's own shape inside the picture's place, as it will play there.
        let inner = board.map(|(_, _, shape)| {
            let (fw, fh) = if w / h.max(1.0) > shape { (h * shape, h) } else { (w, w / shape) };
            Rect::new(x + (w - fw) / 2.0, y + (h - fh) / 2.0, fw, fh)
        });
        let covered = inner.is_some_and(|i| i.w > w * 0.97 && i.h > h * 0.97);
        let (tex, tw, th) = plx_ui::tex::resolve_wh_on(0, &s.thumb, 480, 270, false);
        if b < 1.0 {
            // Fades only where the frame does not cover it.
            let under = if covered { a } else { a * (1.0 - b) };
            if tex != 0 && tw > 0.0 && th > 0.0 {
                p.tex_uv(tex, r.cover_uv(tw, th, plx_ui::Crop::Centre), r, rad, ink(under));
            } else {
                p.rect(r, rad, [0.1, 0.1, 0.12, under], [0.1, 0.1, 0.12, under], 0.0);
            }
        }
        if let (Some((tex, uv, _)), Some(i)) = (board, inner) {
            if b > 0.0 {
                p.tex_uv(tex, uv, i, rad, ink(a * b));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CARD: [f32; 4] = [64.0, 160.0, 416.0, 234.0];

    fn run(s: &mut Show, from: u32, ms: u32, top: &str, phase: &Phase) -> bool {
        (from..from + ms).step_by(16).all(|now| s.step(&Scene { now, level: Level::Lively, top: Some(top), phase, hidden: false }))
    }

    #[test]
    fn grows_from_the_card_to_the_whole_screen_and_waits_for_the_video() {
        let mut s = Show::open("a", "t", CARD);
        assert!(run(&mut s, 0, 16, "browse", &Phase::Idle));
        assert_eq!(s.place(Level::Lively).0, CARD);
        assert!(run(&mut s, 16, 160, "player", &Phase::Resolving));
        let mid = s.place(Level::Lively).0;
        assert!(mid[2] > CARD[2] && mid[2] < 1920.0 && s.stage == Stage::Grow);
        assert!(run(&mut s, 176, 4000, "player", &Phase::Loading));
        assert_eq!((s.stage, s.place(Level::Lively)), (Stage::Hold, (FULL, 0.0, 1.0)));
    }

    #[test]
    fn the_next_video_shows_its_picture_until_it_plays() {
        let mut s = Show::next("b", "t");
        assert!(run(&mut s, 0, 16, "player", &Phase::Idle));
        assert_eq!(s.place(Level::Lively).0, FULL);
        assert!(s.place(Level::Lively).2 < 0.1, "it fades in");
        assert!(run(&mut s, 16, 2000, "player", &Phase::Loading));
        assert_eq!((s.stage, s.place(Level::Lively).2), (Stage::Hold, 1.0));
        assert!(!run(&mut s, 2016, 1500, "player", &Phase::Playing), "then it goes");
    }

    #[test]
    fn a_video_that_is_ready_early_still_waits_for_the_picture_to_arrive() {
        let mut s = Show::open("a", "t", CARD);
        assert!(run(&mut s, 0, 160, "player", &Phase::Playing));
        assert_eq!(s.stage, Stage::Grow);
        assert!(!run(&mut s, 160, 1500, "player", &Phase::Playing), "then it goes");
    }

    #[test]
    fn a_page_that_comes_instead_of_the_player_is_not_covered() {
        let step = |s: &mut Show, now, top| s.step(&Scene { now, level: Level::Lively, top: Some(top), phase: &Phase::Idle, hidden: false });
        let mut s = Show::open("a", "t", CARD);
        assert!(step(&mut s, 0, "browse") && !step(&mut s, 16, "pin"));
        // From a card's menu, which closes first.
        let mut s = Show::open("a", "t", CARD);
        assert!(step(&mut s, 0, "menu") && step(&mut s, 16, "browse") && step(&mut s, 32, "player"));
    }

    #[test]
    fn leaving_starts_over_the_video_without_a_cut() {
        let mut s = Show::leave("a", "t", CARD);
        run(&mut s, 0, 16, "player", &Phase::Playing);
        assert_eq!(s.place(Level::Lively).2, 0.0);
        run(&mut s, 16, 160, "browse", &Phase::Idle);
        assert_eq!(s.place(Level::Lively).2, 1.0);
    }

    #[test]
    fn fades_once_the_video_plays() {
        let mut s = Show::open("a", "t", CARD);
        run(&mut s, 0, 1000, "player", &Phase::Loading);
        assert!(run(&mut s, 1000, 200, "player", &Phase::Playing));
        assert_eq!(s.stage, Stage::Fade);
        let a = s.place(Level::Lively).2;
        assert!(a > 0.0 && a < 1.0);
        assert!(!run(&mut s, 1200, 600, "player", &Phase::Playing));
    }

    #[test]
    fn a_failure_a_dark_screen_and_another_page_end_it() {
        let mut s = Show::open("a", "t", CARD);
        run(&mut s, 0, 1000, "player", &Phase::Loading);
        fn sc<'a>(top: &'a str, phase: &'a Phase, hidden: bool) -> Scene<'a> {
            Scene { now: 1016, level: Level::Lively, top: Some(top), phase, hidden }
        }
        let failed = Phase::Failed("x".into());
        assert!(!s.clone().step(&sc("player", &failed, false)));
        assert!(!s.clone().step(&sc("player", &Phase::Loading, true)));
        assert!(!s.clone().step(&sc("browse", &Phase::Idle, false)));
        // The player never came (a PIN page, the watch limit): not for ever over what did.
        let mut s = Show::open("a", "t", CARD);
        assert!(!run(&mut s, 0, 1500, "pin", &Phase::Idle));
    }

    #[test]
    fn back_shrinks_it_into_the_card_once_the_list_is_there() {
        let mut s = Show::leave("a", "t", CARD);
        assert!(run(&mut s, 0, 80, "player", &Phase::Playing));
        assert_eq!(s.place(Level::Lively).0, FULL);
        assert!(run(&mut s, 80, 120, "browse", &Phase::Idle));
        let mid = s.place(Level::Lively).0;
        assert!(s.stage == Stage::Shrink && mid[2] < 1920.0 && mid[2] > CARD[2]);
        assert!(!run(&mut s, 200, 1000, "browse", &Phase::Idle));
        // BACK did not leave after all.
        assert!(!run(&mut Show::leave("a", "t", CARD), 0, 1500, "player", &Phase::Playing));
    }

    #[test]
    fn a_short_keeps_its_shape() {
        assert_eq!(full_for(CARD), FULL);
        let r = full_for([64.0, 160.0, 220.0, 330.0]);
        assert_eq!((r[1], r[3]), (0.0, 1080.0));
        assert!((r[2] - 720.0).abs() < 1.0 && (r[0] - 600.0).abs() < 1.0);
    }
}
