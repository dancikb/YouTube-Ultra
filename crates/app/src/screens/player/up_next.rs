//! "Up next": when a video ends and YouTube's next one would follow, its card counts down first,
//! with Play now and Cancel. What follows is decided by "When a video ends" (`next_up.rs`); a list
//! the viewer started goes on at once, without a card.

use super::*;
use crate::glass::{self, Look};
use crate::next_up::EndAction;
use crate::ui::icon::Kind;
use yt_core::model::Item;

/// The card's picture.
const PIC: Rect = Rect::new(640.0, 226.0, 640.0, 360.0);
const BTN_Y: f32 = 760.0;
const BTN_H: f32 = 56.0;
const GAP: f32 = 18.0;
/// The viewer browses the suggestions as the video ends: it waits until they stop for this long.
pub(super) const BROWSING_MS: u32 = 15_000;

/// The countdown of one video that follows.
pub(super) struct UpNext {
    action: EndAction,
    item: Item,
    /// Counting since (views.now_ms clock).
    since: u32,
    /// Cancel has the focus, not Play now.
    cancel: bool,
    /// Called off: it fades away.
    gone: bool,
    /// How far it has come in; begun at its first frame.
    seen: Option<crate::motion::Follow<1>>,
    lens: crate::motion::Lens,
    /// The buttons as drawn last, for the pointer: Play now, Cancel.
    buttons: [Rect; 2],
}

/// What a key or a click means to it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Ask {
    /// Play it now.
    Play,
    /// Call it off; the controls come up.
    Cancel,
    /// The focus goes to Play now (`false`) or Cancel.
    To(bool),
    /// Not for the countdown.
    Other,
    Nothing,
}

/// `a` plays YouTube's pick rather than going on in a list the viewer started. (A page of videos,
/// such as Home, is walked in the modes for lists only: `next_up`.)
pub(super) fn counts(a: &EndAction, current: &str, mode: PlaybackMode, queue: Option<&PlayQueue>) -> bool {
    match a {
        EndAction::Go(v, None) => !queue.is_some_and(|q| q.contains(v) && (q.playlist || (mode != PlaybackMode::PlayNext && q.contains(current)))),
        _ => false,
    }
}

/// Whole seconds left of `secs`, at least 1, and the share that has passed.
fn left(since: u32, now: u32, secs: u32) -> (u32, f32) {
    let all = (secs * 1000).max(1);
    let gone = now.wrapping_sub(since).min(all);
    ((all - gone).div_ceil(1000).max(1), gone as f32 / all as f32)
}

/// What a key pressed while it counts does; `on_cancel`: Cancel has the focus.
pub(super) fn ask(key: Key, wcode: u32, on_cancel: bool) -> Ask {
    if [WCODE_PLAY, WCODE_PLAYPAUSE].contains(&wcode) {
        return Ask::Play;
    }
    if WCODE_STOP.contains(&wcode) {
        return Ask::Other;
    }
    match key {
        Key::Ok if on_cancel => Ask::Cancel,
        Key::Ok => Ask::Play,
        Key::Left => Ask::To(false),
        Key::Right => Ask::To(true),
        Key::Back | Key::Up | Key::Down => Ask::Cancel,
        _ if wcode == WCODE_PAUSE => Ask::Cancel,
        _ => Ask::Nothing,
    }
}

impl UpNext {
    pub fn new(action: EndAction, item: Item, now: u32) -> UpNext {
        UpNext { action, item, since: now, cancel: false, gone: false, seen: None, lens: Default::default(), buttons: Default::default() }
    }

    pub fn counting(&self) -> bool {
        !self.gone
    }

    /// The viewer is back from a page over the player or from another app: it counts from the
    /// start.
    pub fn again(&mut self, now: u32) {
        self.since = now;
    }

    pub fn due(&self, now: u32, secs: u32) -> bool {
        self.counting() && now.wrapping_sub(self.since) >= secs * 1000
    }

    pub fn call_off(&mut self) {
        self.gone = true;
    }

    pub fn on_cancel(&self) -> bool {
        self.cancel
    }

    pub fn focus(&mut self, cancel: bool) {
        self.cancel = cancel;
    }

    /// The button at `x`, `y`: Cancel (`true`) or Play now, also a click on the picture.
    pub fn at(&self, x: f32, y: f32) -> Option<bool> {
        if self.buttons[1].contains(x, y) {
            return Some(true);
        }
        (self.buttons[0].contains(x, y) || PIC.contains(x, y)).then_some(false)
    }

    /// What to do now that it plays, its picture growing out of the card.
    pub fn take(self) -> EndAction {
        crate::opening::begin_from(video_of(&self.item), self.item.thumbnail.as_deref().unwrap_or(""), PIC);
        self.action
    }

    /// Draws it over the ended video. False: it has faded away.
    pub fn draw(&mut self, p: plx_ui::Painter, m: &dyn plx_machine::machine::Measure, now: u32, secs: u32) -> bool {
        let to = self.counting() as u8 as f32;
        let k = if p.is_recording() { to } else { self.seen.get_or_insert_with(|| crate::motion::Follow::from([0.0])).step([to], 0.01, false)[0].clamp(0.0, 1.0) };
        if self.gone && k <= 0.0 {
            return false;
        }
        let (n, share) = left(self.since, now, secs);
        // The line moves smoothly, or with the seconds where nothing is to move.
        let still = crate::motion::level() == crate::motion::Level::Still;
        let share = if still { 1.0 - n as f32 / secs.max(1) as f32 } else { share };
        if self.counting() {
            if still { ui::animating_in(1000 - (now.wrapping_sub(self.since) % 1000) as u64) } else { ui::animating() }
        }
        let p = p.alpha(k);
        ui::fill(p, Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, [0.0, 0.0, 0.0, 0.78]);
        let p = p.translate(0.0, 40.0 * (1.0 - k));
        let head = crate::i18n::tr("Up next in {}").replace("{}", &n.to_string());
        ui::text_raw(p, &head, 960.0, PIC.y - 78.0, 36, ui::WHITE, ui::ALIGN_CENTER, true);
        let (tex, tw, th) = plx_ui::tex::resolve_wh_on(0, self.item.thumbnail.as_deref().unwrap_or(""), 0, 0, false);
        if tex != 0 {
            p.tex_uv(tex, crop_16_9(tw, th), PIC, crate::looks::rad(24.0), ui::dimmed(ui::WHITE));
        } else {
            ui::fill(p, PIC, 24.0, [1.0, 1.0, 1.0, 0.1]);
        }
        let title = &self.item.title;
        ui::text_cut(p, m, title, 960.0, PIC.y + PIC.h + 42.0, 1300.0, 38, ui::WHITE, ui::ALIGN_CENTER, true);
        let detail = self.item.lines.iter().filter(|l| !l.is_empty()).cloned().collect::<Vec<_>>().join(" \u{2022} ");
        ui::text_cut(p, m, &detail, 960.0, PIC.y + PIC.h + 98.0, 1300.0, 25, ui::DIM, ui::ALIGN_CENTER, false);
        // The time that has passed, between the picture and the title.
        let line = Rect::new(PIC.x, PIC.y + PIC.h + 16.0, PIC.w, 6.0);
        ui::fill(p, line, 3.0, [1.0, 1.0, 1.0, 0.2]);
        ui::fill(p, Rect::new(line.x, line.y, (line.w * share).max(6.0), line.h), 3.0, ui::accent());

        let words = [(Some(Kind::Play), crate::i18n::tr("Play now")), (None, crate::i18n::tr("Cancel"))];
        let w = words.map(|(i, l)| glass::pill_w(m, i.is_some(), l));
        let x = 960.0 - (w[0] + GAP + w[1]) / 2.0;
        self.buttons = [Rect::new(x, BTN_Y, w[0], BTN_H), Rect::new(x + w[0] + GAP, BTN_Y, w[1], BTN_H)];
        for r in self.buttons {
            glass::over_video(p, r, r.h / 2.0);
        }
        let to = Some(glass::pill_lens(self.buttons[self.cancel as usize]));
        let lens = if p.is_recording() { to } else { self.lens.step(to) };
        if let Some(l) = lens {
            glass::lens(p, l, l.h / 2.0);
        }
        for (r, (icon, label)) in self.buttons.into_iter().zip(words) {
            let look = Look { focused: crate::motion::under(lens, r), filled: true, ..Default::default() };
            glass::pill(p, m, r, icon, label, look, false);
        }
        true
    }
}

impl PlayerScreen {
    /// The video that would follow is known and comes with a countdown.
    pub(super) fn count_down(&mut self, a: &EndAction, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> bool {
        let s = &cx.views.store.settings;
        // Nobody looks at a dark screen or at a black one with the sound only.
        if s.up_next_secs == 0 || !cx.views.seen.lit || self.dimmed || cx.views.player.audio_only || self.in_shorts(cx) || !counts(a, &self.video_id, s.playback_mode, cx.views.store.play_queue.as_ref()) {
            return false;
        }
        let EndAction::Go(v, None) = a else { return false };
        let Some(item) = item_of(v, cx).filter(|it| !it.title.is_empty()) else { return false };
        self.up_next = Some(UpNext::new(EndAction::Go(v.clone(), None), item, cx.views.now_ms));
        self.hud = false;
        (self.osd_sel, self.sugg_sel, self.seek_target) = (None, None, None);
        fx.push(Fx::CancelTimer(T_HIDE));
        fx.invalidate(plx_machine::present::Provenance::Timer(T_TICK));
        true
    }

    pub(super) fn play_up_next(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        if let Some(u) = self.up_next.take() {
            self.carry_out(u.take(), cx, fx);
        }
    }

    /// Called off: the ended video stays, with the controls.
    fn cancel_up_next(&mut self, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) {
        if let Some(u) = &mut self.up_next {
            u.call_off();
        }
        self.show_hud(cx, fx);
        self.osd_sel = Some(OSD_PLAY);
    }

    /// Input while it counts; `None`: the player's own.
    pub(super) fn step_up_next(&mut self, ev: &ScreenEvent<YtHost>, cx: &Cx<'_, YtHost>, fx: &mut Effects<'_, YtHost>) -> Option<Handled> {
        let u = self.up_next.as_mut().filter(|u| u.counting())?;
        let what = match ev {
            ScreenEvent::Input(InputEvent { kind: InputKind::Key { key, wcode, edge, .. }, .. }) => match ask(*key, *wcode, u.on_cancel()) {
                Ask::Other => return None,
                a if *edge == Edge::Down => a,
                _ => Ask::Nothing,
            },
            ScreenEvent::Input(InputEvent { kind: InputKind::Pointer { x, y, .. }, .. }) => u.at(*x, *y).map_or(Ask::Nothing, Ask::To),
            ScreenEvent::Input(InputEvent { kind: InputKind::Click { x, y, .. }, .. }) => match u.at(*x, *y) {
                Some(true) => Ask::Cancel,
                Some(false) => Ask::Play,
                None => Ask::Nothing,
            },
            ScreenEvent::Input(InputEvent { kind: InputKind::Wheel { .. } | InputKind::Drag { .. } | InputKind::PointerHidden, .. }) => Ask::Nothing,
            _ => return None,
        };
        self.last_key_ms = cx.views.now_ms;
        match what {
            Ask::Play => self.play_up_next(cx, fx),
            Ask::Cancel => self.cancel_up_next(cx, fx),
            Ask::To(c) => u.focus(c),
            Ask::Other | Ask::Nothing => {}
        }
        fx.invalidate(plx_machine::present::Provenance::Input);
        Some(Handled::Yes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_youtubes_pick_counts_down() {
        use PlaybackMode::{ListOnce, PlayNext};
        let go = |pl: Option<&str>| EndAction::Go("b".into(), pl.map(Into::into));
        let list = PlayQueue::playlist(None, String::new(), vec!["a".into(), "b".into()]);
        let page = PlayQueue::list(vec!["a".into(), "b".into()], false);
        assert!(counts(&go(None), "a", PlayNext, None));
        assert!(!counts(&go(None), "a", PlayNext, Some(&list)), "the next one of a list on this TV");
        assert!(counts(&go(None), "a", PlayNext, Some(&page)), "YouTube's pick is on Home too");
        assert!(!counts(&go(None), "a", ListOnce, Some(&page)), "Home is walked");
        assert!(!counts(&go(Some("PL1")), "a", PlayNext, None));
        for a in [EndAction::Replay, EndAction::Queued("b".into()), EndAction::Close, EndAction::Stay] {
            assert!(!counts(&a, "a", PlayNext, None), "{a:?}");
        }
    }

    #[test]
    fn it_counts_whole_seconds_down_to_one() {
        assert_eq!(left(1000, 1000, 5).0, 5);
        assert_eq!(left(1000, 1001, 5).0, 5);
        assert_eq!(left(1000, 5500, 5).0, 1);
        assert_eq!(left(1000, 9000, 5), (1, 1.0));
        let mut u = UpNext::new(EndAction::Go("b".into(), None), Item::default(), 1000);
        assert!(!u.due(5999, 5) && u.due(6000, 5));
        u.again(6000);
        assert!(!u.due(6000, 5));
        u.call_off();
        assert!(!u.due(60_000, 5));
    }

    #[test]
    fn keys_play_it_or_call_it_off() {
        assert_eq!(ask(Key::Ok, 0, false), Ask::Play);
        assert_eq!(ask(Key::Ok, 0, true), Ask::Cancel);
        assert_eq!(ask(Key::Back, 0, false), Ask::Cancel);
        assert_eq!(ask(Key::Right, 0, false), Ask::To(true));
        assert_eq!(ask(Key::Ok, WCODE_STOP[0], false), Ask::Other, "STOP leaves the player");
    }
}
