//! The app's one material: YTKACE's floating glass, for a television. Pills, circles and sheets
//! that blur the page under them (the renderer's own backdrop blur), and the white lens the focus
//! wears. Over the video, which is a hardware plane no shader can read, and on a TV where the blur
//! is off (Settings, "Liquid Glass") or unavailable, the same shapes stand on a smoked fill.

use crate::looks;
use crate::ui::{self, icon};
use plx_gfx::gfx::{GlassFace, GlassRim};
use plx_machine::machine::Measure;
use plx_ui::{Painter, Rect};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

static BLUR: AtomicBool = AtomicBool::new(true);

/// The "Liquid Glass" setting.
pub fn set_on(on: bool) {
    BLUR.store(on, Ordering::Relaxed);
}

/// Ink on the focus lens.
pub const LENS_INK: [f32; 4] = [0.04, 0.04, 0.05, 1.0];
/// A selected tab or chip that does not have the focus.
pub const REST_LENS: [f32; 4] = [1.0, 1.0, 1.0, 0.16];
/// The switch's red (deeper than the accent, as YTKACE's).
const SWITCH_ON: [f32; 4] = [0.82, 0.0, 0.13, 1.0];
const SWITCH_OFF: [f32; 4] = [0.42, 0.42, 0.44, 1.0];

fn mix(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}

const FACE: GlassFace = GlassFace {
    scrim_top: [0.16, 0.16, 0.18, 0.50],
    scrim_bot: [0.07, 0.07, 0.08, 0.62],
    rim: [1.0, 1.0, 1.0, 0.10],
    rim_lit: [1.0, 1.0, 1.0, 0.26],
    rim_w: 1.5,
};

thread_local! {
    /// How much light the scrims drawn so far in this frame leave of the page: what the glass on
    /// them blurs was copied before they were drawn.
    static SCRIM: Cell<f32> = const { Cell::new(1.0) };
    /// Only the page's ground was behind all glass of the frame.
    static PLAIN: Cell<bool> = const { Cell::new(false) };
}

/// A frame begins.
pub fn begin_frame() {
    SCRIM.set(1.0);
}

/// A page says that nothing but its ground lies behind its glass, which can stay as it is while
/// the things on it move.
pub fn note_plain() {
    PLAIN.set(true);
}

/// Whether the last frame's page said [`note_plain`].
pub fn take_plain() -> bool {
    PLAIN.replace(false)
}

/// What a sheet's glass will blur, copied before the scrim under it is drawn. `r`: all the sheet
/// will cover on its way.
pub fn before_sheet(p: Painter, r: Rect) {
    if BLUR.load(Ordering::Relaxed) && !p.is_recording() {
        let r = p.to_screen(r).0;
        plx_gfx::gfx::blur_prepare(r.x, r.y, r.w, r.h);
    }
}

/// Glass over a page. Draw it after what shows through it and before what stands on it.
pub fn panel(p: Painter, r: Rect, rad: f32) {
    let (k, rad) = (SCRIM.get(), looks::rad(rad));
    if let Some(m) = looks::panel(|| behind(p, r), FACE) {
        if m.frost && BLUR.load(Ordering::Relaxed) && p.backdrop_blur(r, 0.0, rad, [k, k, k, 1.0], GlassRim::Standing, m.face, 0.0, false) {
            return;
        }
        // Without a blur, frosted glass is as good as whole.
        return sheet(p, r, rad, m, if m.frost { 0.97 } else { 0.0 });
    }
    if BLUR.load(Ordering::Relaxed) && p.backdrop_blur(r, 0.0, rad, [k, k, k, 1.0], GlassRim::Standing, FACE, 0.0, false) {
        return;
    }
    smoked(p, r, rad, 0.94);
}

/// The shape of a panel without its blur: for one that flies too fast for it.
pub fn plain(p: Painter, r: Rect, rad: f32) {
    smoked(p, r, rad, 0.94);
}

/// The page's colour behind `r`.
fn behind(p: Painter, r: Rect) -> [f32; 3] {
    let c = ui::bg_under(p, r);
    [c[0], c[1], c[2]]
}

/// A look's material, not blurred, at least `a` opaque.
fn sheet(p: Painter, r: Rect, rad: f32, m: looks::Material, a: f32) {
    let at = |c: [f32; 4]| ui::dimmed([c[0], c[1], c[2], c[3].max(a)]);
    p.rect(r, rad, at(m.face.scrim_top), at(m.face.scrim_bot), 0.0);
    p.rring(r, rad, m.face.rim_w, ui::dimmed(m.face.rim));
}

/// Glass where nothing can be blurred: over the video.
pub fn over_video(p: Painter, r: Rect, rad: f32) {
    smoked(p, r, rad, 0.58);
}

fn smoked(p: Painter, r: Rect, rad: f32, a: f32) {
    let rad = looks::rad(rad);
    if let Some(m) = looks::panel(|| behind(p, r), FACE) {
        return sheet(p, r, rad, m, a);
    }
    let edge = ui::dimmed([1.0, 1.0, 1.0, 0.17]);
    p.rect(Rect::new(r.x - 1.5, r.y - 1.5, r.w + 3.0, r.h + 3.0), rad + 1.5, edge, [edge[0], edge[1], edge[2], 0.06], 0.0);
    p.rect(r, rad, [0.13, 0.13, 0.145, a], [0.075, 0.075, 0.085, a], 0.0);
}

/// The focus: a white lens that stands off the glass.
pub fn lens(p: Painter, r: Rect, rad: f32) {
    ui::fill(p, Rect::new(r.x - 3.0, r.y + 2.0, r.w + 6.0, r.h + 6.0), rad + 3.0, [0.0, 0.0, 0.0, 0.28]);
    ui::fill(p, r, rad, ui::WHITE);
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Look {
    pub focused: bool,
    /// Switched on (its icon in the accent colour).
    pub on: bool,
    /// Nothing to do now: greyed out.
    pub off: bool,
    /// Draw the icon filled.
    pub filled: bool,
}

impl Look {
    pub fn ink(self) -> [f32; 4] {
        match (self.focused, self.off, self.on) {
            (true, true, _) => [0.04, 0.04, 0.05, 0.45],
            (true, _, _) => LENS_INK,
            (_, true, _) => [1.0, 1.0, 1.0, 0.32],
            (_, _, true) => ui::accent(),
            _ => ui::WHITE,
        }
    }
}

/// An icon in the round (or pill) cell `r` of a glass group.
pub fn icon_cell(p: Painter, r: Rect, k: icon::Kind, look: Look) {
    let s = (r.h * 0.46).round();
    icon::draw(p, k, Rect::new(r.x + (r.w - s) / 2.0, r.y + (r.h - s) / 2.0, s, s), look.ink(), look.filled);
}

/// A pill button's ground. `prominent`: YTKACE's white "Play all".
pub fn pill_ground(p: Painter, r: Rect, look: Look, prominent: bool) {
    let a = if prominent { 0.88 } else if look.on { 0.26 } else { 0.11 };
    ui::fill(p, r, r.h / 2.0, [1.0, 1.0, 1.0, a]);
}

/// Where the lens of a focused pill stands: a little larger than the pill.
pub fn pill_lens(r: Rect) -> Rect {
    let g = 4.0;
    Rect::new(r.x - g, r.y - g, r.w + 2.0 * g, r.h + 2.0 * g)
}

/// What stands on a pill button ([`pill_ground`]): a word, and an icon before it. [`pill_w`]
/// gives its width.
pub fn pill(p: Painter, m: &dyn Measure, r: Rect, k: Option<icon::Kind>, label: &str, look: Look, prominent: bool) {
    let white = look.focused || prominent;
    let ink = if white { LENS_INK } else if look.off { [1.0, 1.0, 1.0, 0.4] } else { ui::WHITE };
    let tw = ui::text_width(m, label, PILL_TEXT, true);
    let iw = if k.is_some() { PILL_ICON + 12.0 } else { 0.0 };
    let x = r.x + (r.w - tw - iw) / 2.0;
    if let Some(k) = k {
        icon::draw(p, k, Rect::new(x, r.y + (r.h - PILL_ICON) / 2.0, PILL_ICON, PILL_ICON), ink, look.filled);
    }
    ui::text_raw(p, label, x + iw, r.y + (r.h - PILL_TEXT as f32 * 1.3) / 2.0, PILL_TEXT, ink, ui::ALIGN_LEFT, true);
}

const PILL_TEXT: i32 = 25;
const PILL_ICON: f32 = 27.0;

pub fn pill_w(m: &dyn Measure, icon: bool, label: &str) -> f32 {
    (ui::text_width(m, label, PILL_TEXT, true) + if icon { PILL_ICON + 12.0 } else { 0.0 } + 56.0).round()
}

/// An on / off switch: a red track with the white knob at its right when on. `k`: the knob's
/// place, 0 off to 1 on.
pub fn switch(p: Painter, r: Rect, k: f32) {
    let _raw = looks::raw();
    let c = k.clamp(0.0, 1.0);
    ui::fill(p, r, r.h / 2.0, mix(SWITCH_OFF, SWITCH_ON, c));
    let d = r.h - 8.0;
    // Wider on its way, as a drop is.
    let w = d * (1.35 + 0.8 * c * (1.0 - c));
    let x = (r.x + 4.0 + (r.w - w - 8.0) * k).clamp(r.x + 2.0, r.x + r.w - w - 2.0);
    ui::fill(p, Rect::new(x, r.y + 4.0, w, d), d / 2.0, ui::WHITE);
}

/// The page under a sheet, darkened.
pub fn scrim(p: Painter, a: f32) {
    ui::fill(p, Rect::new(0.0, 0.0, 1920.0, 1080.0), 0.0, [0.0, 0.0, 0.0, a]);
    if !p.is_recording() {
        SCRIM.set(SCRIM.get() * (1.0 - a.clamp(0.0, 1.0)));
    }
}

/// The shade scrolled content sinks into under the tab bar.
pub fn top_shade(p: Painter, h: f32) {
    ui::bg_veil(p, Rect::new(0.0, 0.0, 1920.0, h * 0.55), 0.96, 0.80);
    ui::bg_veil(p, Rect::new(0.0, h * 0.55, 1920.0, h * 0.45), 0.80, 0.0);
}

/// The same under a bar at the foot of the screen.
pub fn bottom_shade(p: Painter, h: f32) {
    ui::bg_veil(p, Rect::new(0.0, 1080.0 - h, 1920.0, h * 0.45), 0.0, 0.80);
    ui::bg_veil(p, Rect::new(0.0, 1080.0 - h * 0.55, 1920.0, h * 0.55), 0.80, 0.96);
}

/// The floating sheet of a side panel (comments, chapters, the live chat) that takes the screen
/// edge `r`: inset, so it stands beside the picture as a sheet of its own.
pub fn side(p: Painter, r: Rect) {
    let m = 18.0;
    smoked(p, Rect::new(r.x, r.y + m, r.w - m, r.h - 2.0 * m), 40.0, 0.97);
}

/// A white plate for a QR code: `r` is the code itself.
pub fn qr_plate(p: Painter, r: Rect) {
    let _raw = looks::raw();
    let m = 30.0;
    ui::fill(p, Rect::new(r.x - m, r.y - m, r.w + 2.0 * m, r.h + 2.0 * m), 40.0, ui::WHITE);
}

pub const KEY_RAD: f32 = 24.0;

/// The ground of a key of an on-screen keyboard or a number pad.
pub fn key(p: Painter, r: Rect, on: bool) {
    let rad = KEY_RAD;
    let _raw = on.then(looks::raw);
    ui::fill(p, r, rad, if on { ui::accent() } else { [1.0, 1.0, 1.0, 0.09] });
}
