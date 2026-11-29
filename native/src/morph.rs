use std::time::Instant;

use crate::anim;
use crate::mode::UiMode;

const CONTENT_IN_MS: f64 = 260.0;
const FADE_MS: f64 = 220.0;
const CONTENT_ENTER_ERR: f64 = 0.015;
const MORPH_TIMEOUT_MS: f64 = 2000.0;
const ALPHA_STEPS: f32 = 16.0;
const IDLE_ALPHA_STEP: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimerKind {
    Morph,
    Fade,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeFrame {
    pub radius: f32,
    pub buffer: (i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Repaint,
    PresentCurrent,
    Present(anim::Rect),
    Snap(anim::Rect),
    ShapePaint {
        rect: anim::Rect,
        radius: f32,
        alpha: u8,
        buffer: (i32, i32),
    },
    EnterContent {
        to: anim::Rect,
    },
    Finished {
        target: UiMode,
        to: anim::Rect,
    },
    Watchdog {
        elapsed_ms: f64,
        error: f64,
    },
    Hide,
    Timer {
        kind: TimerKind,
        on: bool,
    },
}

#[derive(Default)]
pub struct Effects {
    items: Vec<Effect>,
}

impl Effects {
    fn push(&mut self, effect: Effect) {
        self.items.push(effect);
    }
}

impl IntoIterator for Effects {
    type Item = Effect;
    type IntoIter = std::vec::IntoIter<Effect>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}

pub struct MorphInput {
    pub geometry: Option<anim::Rect>,
    pub visible: bool,
    pub reduced_motion: bool,
    pub scale: f32,
}

struct Transition {
    from: anim::Rect,
    to: anim::Rect,
    target: UiMode,
    t0: Instant,
    cur: anim::Rect,
    enter_at: Option<f64>,
    alpha_step: u8,
}

struct Fade {
    t0: Instant,
    out: bool,
}

pub struct MorphController {
    state: Option<Transition>,
    fade: Option<Fade>,
    morph_timer: bool,
    fade_timer: bool,
}

impl Default for MorphController {
    fn default() -> Self {
        Self::new()
    }
}

impl MorphController {
    pub fn new() -> Self {
        Self {
            state: None,
            fade: None,
            morph_timer: false,
            fade_timer: false,
        }
    }

    pub fn is_morphing(&self) -> bool {
        self.state.is_some()
    }

    pub fn target(&self) -> Option<UiMode> {
        self.state.as_ref().map(|t| t.target)
    }

    pub fn begin(&mut self, now: Instant, from: anim::Rect, to: anim::Rect, target: UiMode) {
        self.fade = None;
        self.state = Some(Transition {
            from,
            to,
            target,
            t0: now,
            cur: from,
            enter_at: None,
            alpha_step: IDLE_ALPHA_STEP,
        });
    }

    pub fn fade(&mut self, now: Instant, out: bool) {
        self.fade = Some(Fade { t0: now, out });
    }

    pub fn stop(&mut self) {
        self.state = None;
    }

    pub fn retarget(&mut self, to: anim::Rect) {
        if let Some(t) = self.state.as_mut() {
            t.to = to;
        }
    }

    pub fn retreat_ms(&self) -> f64 {
        self.state
            .as_ref()
            .map(|t| retreat_window(t.target))
            .unwrap_or(0.0)
    }

    pub fn shape_frame(&self, rect: anim::Rect, scale: f32) -> Option<ShapeFrame> {
        let t = self.state.as_ref()?;
        Some(frame_of(t.from, t.to, rect, scale))
    }

    pub fn content_alpha(&self, now: Instant) -> f32 {
        let Some(t) = self.state.as_ref() else {
            return 1.0;
        };
        let elapsed = elapsed_ms(t.t0, now);
        match t.enter_at {
            None => fade_out_alpha(elapsed, t.target),
            Some(at) => content_in_alpha(elapsed - at),
        }
    }

    pub fn fade_alpha(&self, now: Instant) -> u8 {
        let Some(f) = self.fade.as_ref() else {
            return 255;
        };
        let k = (elapsed_ms(f.t0, now) / FADE_MS).clamp(0.0, 1.0);
        let a = if f.out { 1.0 - k } else { k };
        (a * 255.0).round() as u8
    }

    pub fn tick(&mut self, now: Instant, input: &MorphInput) -> Effects {
        let mut fx = Effects::default();
        if let Some(geometry) = input.geometry {
            self.on_geometry(now, geometry, input.scale, &mut fx);
        }
        if input.visible {
            self.advance(now, input, &mut fx);
        }
        self.advance_fade(now, &mut fx);
        self.sync_timers(input.visible, &mut fx);
        fx
    }

    fn on_geometry(&mut self, now: Instant, rect: anim::Rect, scale: f32, fx: &mut Effects) {
        let alpha = self.fade_alpha(now);
        let Some(t) = self.state.as_mut() else {
            return;
        };
        t.cur = rect;
        if t.enter_at.is_some() {
            return;
        }
        if elapsed_ms(t.t0, now) < retreat_window(t.target) {
            return;
        }
        let frame = frame_of(t.from, t.to, rect, scale);
        fx.push(Effect::ShapePaint {
            rect,
            radius: frame.radius,
            alpha,
            buffer: frame.buffer,
        });
    }

    fn advance(&mut self, now: Instant, input: &MorphInput, fx: &mut Effects) {
        let Some(t) = self.state.as_ref() else {
            return;
        };
        let elapsed = elapsed_ms(t.t0, now);
        let (cur, target, to, enter_at) = (t.cur, t.target, t.to, t.enter_at);

        if let Some(at) = enter_at {
            if elapsed - at >= CONTENT_IN_MS {
                self.state = None;
                fx.push(Effect::Finished { target, to });
                return;
            }
            self.throttle_alpha(content_in_alpha(elapsed - at), to, fx);
            return;
        }

        if elapsed >= MORPH_TIMEOUT_MS {
            fx.push(Effect::Watchdog {
                elapsed_ms: elapsed,
                error: size_error(cur, to),
            });
            self.enter(elapsed, fx);
            return;
        }

        if elapsed < retreat_window(target) {
            self.throttle_alpha(fade_out_alpha(elapsed, target), cur, fx);
            return;
        }

        if !content_ready(input.reduced_motion, elapsed, target, cur, to) {
            return;
        }
        self.enter(elapsed, fx);
    }

    fn throttle_alpha(&mut self, alpha: f32, rect: anim::Rect, fx: &mut Effects) {
        let Some(t) = self.state.as_mut() else {
            return;
        };
        let step = (alpha * ALPHA_STEPS).round() as u8;
        if step == t.alpha_step {
            return;
        }
        t.alpha_step = step;
        fx.push(Effect::Repaint);
        fx.push(Effect::Present(rect));
    }

    fn enter(&mut self, elapsed: f64, fx: &mut Effects) {
        let Some(t) = self.state.as_mut() else {
            return;
        };
        let to = t.to;
        t.cur = to;
        t.enter_at = Some(elapsed);
        t.alpha_step = 0;
        fx.push(Effect::Snap(to));
        fx.push(Effect::EnterContent { to });
        fx.push(Effect::Repaint);
        fx.push(Effect::Present(to));
    }

    fn advance_fade(&mut self, now: Instant, fx: &mut Effects) {
        let Some(f) = self.fade.as_ref() else {
            return;
        };
        let elapsed = elapsed_ms(f.t0, now);
        if elapsed <= 0.0 {
            return;
        }
        let out = f.out;
        fx.push(Effect::PresentCurrent);
        if elapsed < FADE_MS {
            return;
        }
        self.fade = None;
        if out {
            fx.push(Effect::Hide);
        }
    }

    fn sync_timers(&mut self, visible: bool, fx: &mut Effects) {
        let morph_on = self.state.is_some() && visible;
        if morph_on != self.morph_timer {
            self.morph_timer = morph_on;
            fx.push(Effect::Timer {
                kind: TimerKind::Morph,
                on: morph_on,
            });
        }
        let fade_on = self.fade.is_some() && visible;
        if fade_on != self.fade_timer {
            self.fade_timer = fade_on;
            fx.push(Effect::Timer {
                kind: TimerKind::Fade,
                on: fade_on,
            });
        }
    }
}

fn elapsed_ms(t0: Instant, now: Instant) -> f64 {
    now.saturating_duration_since(t0).as_secs_f64() * 1000.0
}

fn enter_delay_ms(target: UiMode) -> f64 {
    match target {
        UiMode::Expanded => 360.0,
        _ => 250.0,
    }
}

fn retreat_window(target: UiMode) -> f64 {
    crate::mode::motion_for(target).delay_ms as f64
}

fn fade_out_alpha(t_ms: f64, target: UiMode) -> f32 {
    let window = retreat_window(target);
    if t_ms <= 0.0 || window <= 0.0 {
        return 1.0;
    }
    if t_ms >= window {
        return 0.0;
    }
    (1.0 - t_ms / window) as f32
}

fn size_error(cur: anim::Rect, target: anim::Rect) -> f64 {
    let dw = (cur.w - target.w).abs() as f64 / target.w.max(1) as f64;
    let dh = (cur.h - target.h).abs() as f64 / target.h.max(1) as f64;
    dw.max(dh)
}

fn content_ready(
    reduced: bool,
    t_ms: f64,
    target: UiMode,
    cur: anim::Rect,
    to: anim::Rect,
) -> bool {
    if reduced {
        return t_ms >= retreat_window(target);
    }
    t_ms >= enter_delay_ms(target) && size_error(cur, to) <= CONTENT_ENTER_ERR
}

fn content_in_alpha(elapsed_ms: f64) -> f32 {
    if elapsed_ms <= 0.0 {
        return 0.0;
    }
    let k = (elapsed_ms / CONTENT_IN_MS).clamp(0.0, 1.0) as f32;
    crate::fx::ease_morph(k)
}

fn shape_progress(from_w: i32, to_w: i32, w: i32) -> f32 {
    let span = (to_w - from_w) as f32;
    if span.abs() < 1.0 {
        return 1.0;
    }
    ((w - from_w) as f32 / span).clamp(0.0, 1.4)
}

fn morph_radius(t: f32, w: f32, h: f32, scale: f32) -> f32 {
    let card_r = crate::card::RADIUS * scale;
    let cap_r = (crate::mode::CAPSULE_RADIUS as f32 * scale).min(h / 2.0);
    let r = card_r + (cap_r - card_r) * t.clamp(0.0, 1.0);
    r.min(w / 2.0).min(h / 2.0)
}

fn shape_buffer(scale: f32) -> (i32, i32) {
    let w = (crate::mode::CARD_W * scale as f64).round() as i32;
    let h = (crate::mode::CARD_H * scale as f64).round() as i32;
    (
        (w as f64 * 1.16).round() as i32 + 8,
        (h as f64 * 1.16).round() as i32 + 8,
    )
}

fn morph_frame_radius(r: anim::Rect, from_w: i32, to_w: i32, scale: f32) -> f32 {
    morph_radius(
        shape_progress(from_w, to_w, r.w),
        r.w as f32,
        r.h as f32,
        scale,
    )
}

fn frame_of(from: anim::Rect, to: anim::Rect, rect: anim::Rect, scale: f32) -> ShapeFrame {
    ShapeFrame {
        radius: morph_frame_radius(rect, from.w, to.w, scale),
        buffer: shape_buffer(scale),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn rect(w: i32, h: i32) -> anim::Rect {
        anim::Rect::new(0, 0, w, h)
    }

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    fn input(geometry: Option<anim::Rect>, reduced_motion: bool) -> MorphInput {
        MorphInput {
            geometry,
            visible: true,
            reduced_motion,
            scale: 1.5,
        }
    }

    fn effects(fx: Effects) -> Vec<Effect> {
        fx.into_iter().collect()
    }

    #[test]
    fn enter_delay_matches_frontend_events() {
        assert_eq!(enter_delay_ms(UiMode::Expanded), 360.0);
        assert_eq!(enter_delay_ms(UiMode::Island), 250.0);
    }

    #[test]
    fn content_retreats_exactly_over_the_spring_delay() {
        assert_eq!(fade_out_alpha(0.0, UiMode::Expanded), 1.0);
        assert!((fade_out_alpha(45.0, UiMode::Expanded) - 0.5).abs() < 0.01);
        assert_eq!(fade_out_alpha(90.0, UiMode::Expanded), 0.0);
        assert_eq!(retreat_window(UiMode::Island), 50.0);
        assert_eq!(retreat_window(UiMode::Expanded), 90.0);
        assert_eq!(fade_out_alpha(50.0, UiMode::Island), 0.0);
        assert_eq!(fade_out_alpha(400.0, UiMode::Expanded), 0.0);
    }

    #[test]
    fn content_fades_in_over_260ms_from_zero() {
        assert_eq!(content_in_alpha(0.0), 0.0);
        assert!(content_in_alpha(40.0) > 0.0);
        assert!(content_in_alpha(40.0) < 0.35);
        assert!(content_in_alpha(130.0) > 0.5);
        assert!(content_in_alpha(CONTENT_IN_MS) > 0.99);
        assert_eq!(content_in_alpha(5000.0), 1.0);
    }

    #[test]
    fn midframes_have_no_text() {
        let to = rect(480, 300);
        assert!(!content_ready(
            false,
            150.0,
            UiMode::Expanded,
            rect(300, 190),
            to
        ));
        assert!(!content_ready(
            false,
            90.0,
            UiMode::Expanded,
            rect(217, 52),
            to
        ));
        assert!(!content_ready(
            false,
            300.0,
            UiMode::Expanded,
            rect(400, 250),
            to
        ));
        assert!(!content_ready(
            false,
            400.0,
            UiMode::Expanded,
            rect(432, 270),
            to
        ));
        assert!(!content_ready(
            false,
            400.0,
            UiMode::Expanded,
            rect(466, 291),
            to
        ));
        assert!(content_ready(
            false,
            400.0,
            UiMode::Expanded,
            rect(474, 296),
            to
        ));
    }

    #[test]
    fn island_enters_earlier_than_expand() {
        let to = rect(216, 51);
        assert!(content_ready(
            false,
            251.0,
            UiMode::Island,
            rect(215, 51),
            to
        ));
        assert!(!content_ready(
            false,
            251.0,
            UiMode::Expanded,
            rect(474, 296),
            rect(480, 300)
        ));
    }

    #[test]
    fn size_error_is_relative_to_target() {
        assert!((size_error(rect(240, 150), rect(480, 300)) - 0.5).abs() < 1e-9);
        assert_eq!(size_error(rect(480, 300), rect(480, 300)), 0.0);
        assert!(size_error(rect(511, 320), rect(480, 300)) > 0.06);
    }

    #[test]
    fn shape_progress_tracks_window_width() {
        assert!((shape_progress(216, 480, 348) - 0.5).abs() < 0.01);
        assert_eq!(shape_progress(216, 480, 216), 0.0);
        assert_eq!(shape_progress(216, 480, 480), 1.0);
        assert!(shape_progress(216, 480, 520) > 1.0);
        assert!(shape_progress(216, 480, 520) <= 1.4);
    }

    #[test]
    fn radius_interpolates_between_squircle_and_capsule() {
        let scale = 1.5;
        assert!((morph_radius(0.0, 480.0, 300.0, scale) - 52.5).abs() < 0.01);
        assert!((morph_radius(1.0, 216.0, 51.0, scale) - 25.5).abs() < 0.01);
        let mid = morph_radius(0.5, 348.0, 175.0, scale);
        assert!(mid > 25.5 && mid < 52.5, "{mid}");
    }

    #[test]
    fn shape_buffer_fits_spring_overshoot() {
        let (w, h) = shape_buffer(1.5);
        assert!(w >= 514 && h >= 332, "缓冲装不下过冲：{w}x{h}");
        let (w1, h1) = shape_buffer(1.0);
        assert!(w1 >= 344 && h1 >= 224, "{w1}x{h1}");
    }

    #[test]
    fn morph_frame_radius_uses_current_rect() {
        let r = morph_frame_radius(anim::Rect::new(0, 0, 348, 175), 480, 216, 1.5);
        assert!(r > 25.5 && r < 52.5, "{r}");
        let r = morph_frame_radius(anim::Rect::new(0, 0, 216, 51), 480, 216, 1.5);
        assert!((r - 25.5).abs() < 0.01);
    }

    #[test]
    fn reduced_motion_trades_the_shape_phase_for_a_fade() {
        let to = rect(480, 300);
        let mid = rect(300, 190);
        assert!(!content_ready(true, 0.0, UiMode::Expanded, to, to));
        assert!(!content_ready(true, 89.0, UiMode::Expanded, to, to));
        assert!(content_ready(true, 90.0, UiMode::Expanded, mid, to));
        assert!(!content_ready(false, 90.0, UiMode::Expanded, to, to));
        assert!(content_ready(false, 360.0, UiMode::Expanded, to, to));
        assert!(content_ready(
            true,
            250.0,
            UiMode::Island,
            mid,
            rect(216, 51)
        ));
    }

    #[test]
    fn expand_runs_fade_shape_snap_content_then_finishes() {
        let t0 = Instant::now();
        let island = rect(216, 51);
        let card = rect(480, 300);
        let mut c = MorphController::new();
        c.begin(t0, island, card, UiMode::Expanded);
        assert!(c.is_morphing());
        assert_eq!(c.target(), Some(UiMode::Expanded));

        assert_eq!(
            effects(c.tick(t0, &input(None, false))),
            vec![Effect::Timer {
                kind: TimerKind::Morph,
                on: true
            }]
        );
        assert_eq!(
            effects(c.tick(at(t0, 45), &input(None, false))),
            vec![Effect::Repaint, Effect::Present(island)]
        );

        let mid = rect(300, 190);
        let frame = c.shape_frame(mid, 1.5).unwrap();
        assert_eq!(
            effects(c.tick(at(t0, 100), &input(Some(mid), false))),
            vec![Effect::ShapePaint {
                rect: mid,
                radius: frame.radius,
                alpha: 255,
                buffer: frame.buffer
            }]
        );

        let fx = effects(c.tick(at(t0, 360), &input(Some(card), false)));
        assert_eq!(fx.len(), 5, "{fx:?}");
        assert_eq!(fx[1], Effect::Snap(card));
        assert_eq!(fx[2], Effect::EnterContent { to: card });
        assert_eq!(fx[4], Effect::Present(card));

        assert_eq!(
            effects(c.tick(at(t0, 620), &input(None, false))),
            vec![
                Effect::Finished {
                    target: UiMode::Expanded,
                    to: card
                },
                Effect::Timer {
                    kind: TimerKind::Morph,
                    on: false
                }
            ]
        );
        assert!(!c.is_morphing());
    }

    #[test]
    fn collapse_enters_content_on_the_short_timeline() {
        let t0 = Instant::now();
        let island = rect(216, 51);
        let card = rect(480, 300);
        let mut c = MorphController::new();
        c.begin(t0, card, island, UiMode::Island);
        c.tick(t0, &input(None, false));
        assert_eq!(c.retreat_ms(), 50.0);

        let fx = effects(c.tick(at(t0, 60), &input(Some(rect(300, 150)), false)));
        assert!(
            matches!(fx.as_slice(), [Effect::ShapePaint { .. }]),
            "{fx:?}"
        );

        let fx = effects(c.tick(at(t0, 260), &input(Some(island), false)));
        assert!(
            fx.iter().any(|e| matches!(e, Effect::EnterContent { .. })),
            "{fx:?}"
        );
        assert!(fx.contains(&Effect::Present(island)));
    }

    #[test]
    fn watchdog_enters_content_after_two_seconds() {
        let t0 = Instant::now();
        let island = rect(216, 51);
        let card = rect(480, 300);
        let mut c = MorphController::new();
        c.begin(t0, island, card, UiMode::Expanded);
        c.tick(t0, &input(None, false));

        let stuck = rect(300, 190);
        let fx = effects(c.tick(at(t0, 1999), &input(Some(stuck), false)));
        assert!(
            fx.iter().all(|e| matches!(e, Effect::ShapePaint { .. })),
            "{fx:?}"
        );

        let fx = effects(c.tick(at(t0, 2400), &input(None, false)));
        assert_eq!(
            fx[0],
            Effect::Watchdog {
                elapsed_ms: 2400.0,
                error: 0.375
            }
        );
        assert!(fx.contains(&Effect::EnterContent { to: card }));

        let fx = effects(c.tick(at(t0, 2660), &input(None, false)));
        assert!(matches!(
            fx.as_slice(),
            [Effect::Finished { .. }, Effect::Timer { .. }]
        ));
    }

    #[test]
    fn reduced_motion_skips_the_size_gate() {
        let t0 = Instant::now();
        let island = rect(216, 51);
        let card = rect(480, 300);
        let mut c = MorphController::new();
        c.begin(t0, island, card, UiMode::Expanded);
        c.tick(t0, &input(None, true));

        let far = rect(300, 190);
        let fx = effects(c.tick(at(t0, 89), &input(Some(far), true)));
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::EnterContent { .. })),
            "{fx:?}"
        );

        let fx = effects(c.tick(at(t0, 90), &input(Some(far), true)));
        assert!(fx.contains(&Effect::EnterContent { to: card }), "{fx:?}");
    }

    #[test]
    fn morph_flag_pauses_breathe_and_drops_timer_when_hidden() {
        let t0 = Instant::now();
        let mut c = MorphController::new();
        c.begin(t0, rect(216, 51), rect(480, 300), UiMode::Expanded);
        c.tick(t0, &input(None, false));
        assert!(c.is_morphing());

        let hidden = MorphInput {
            geometry: None,
            visible: false,
            reduced_motion: false,
            scale: 1.5,
        };
        assert_eq!(
            effects(c.tick(at(t0, 16), &hidden)),
            vec![Effect::Timer {
                kind: TimerKind::Morph,
                on: false
            }]
        );
        assert!(c.is_morphing());

        c.stop();
        assert!(!c.is_morphing());
        assert_eq!(c.target(), None);
    }

    #[test]
    fn fade_out_presents_current_rect_then_hides() {
        let t0 = Instant::now();
        let mut c = MorphController::new();
        c.fade(t0, true);
        assert_eq!(c.fade_alpha(t0), 255);
        assert_eq!(
            effects(c.tick(t0, &input(None, false))),
            vec![Effect::Timer {
                kind: TimerKind::Fade,
                on: true
            }]
        );
        assert_eq!(c.fade_alpha(at(t0, 110)), 128);
        assert_eq!(
            effects(c.tick(at(t0, 110), &input(None, false))),
            vec![Effect::PresentCurrent]
        );
        assert_eq!(
            effects(c.tick(at(t0, 220), &input(None, false))),
            vec![
                Effect::PresentCurrent,
                Effect::Hide,
                Effect::Timer {
                    kind: TimerKind::Fade,
                    on: false
                }
            ]
        );
    }

    #[test]
    fn fade_in_ends_without_hiding() {
        let t0 = Instant::now();
        let mut c = MorphController::new();
        c.fade(t0, false);
        assert_eq!(c.fade_alpha(t0), 0);
        assert!(
            effects(c.tick(t0, &input(None, false))).contains(&Effect::Timer {
                kind: TimerKind::Fade,
                on: true
            })
        );
        let fx = effects(c.tick(at(t0, 220), &input(None, false)));
        assert!(!fx.contains(&Effect::Hide), "{fx:?}");
        assert_eq!(
            fx,
            vec![
                Effect::PresentCurrent,
                Effect::Timer {
                    kind: TimerKind::Fade,
                    on: false
                }
            ]
        );
        assert_eq!(c.fade_alpha(at(t0, 220)), 255);
    }
}
