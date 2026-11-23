//! 鼠标输入的纯判定：双击（卡片→胶囊）与拖动阈值（拖动 ≠ 点击）。
//!
//! 窗口类没有 `CS_DBLCLKS`（NOACTIVATE 的悬浮窗不需要），所以双击只能自己数：
//! 两次左键抬起在时间窗与位移窗内即算双击。拖动同理——按下到抬起位移超过
//! 阈值才算拖动，否则仍按点击处理（胶囊点一下展开）。
//!
//! 这里不碰 Win32，时间由调用方以毫秒注入，因此可直接单测。

use crate::mode::UiMode;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};

/// 双击的时间窗（Windows 默认 500 ms）。
pub const DOUBLE_CLICK_MS: u64 = 500;
/// 双击允许的位移（物理 px）：手抖不能算两次不同位置。
pub const DOUBLE_CLICK_PX: i32 = 6;
/// 按下到抬起的位移超过它才算拖动（物理 px）。
pub const DRAG_THRESHOLD_PX: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Click {
    pub at_ms: u64,
    pub x: i32,
    pub y: i32,
}

/// 这次抬起是否构成双击（并与上一次点击比较）。返回 true 时调用方应清掉记录，
/// 让连击不会把第三次也算成双击。
#[allow(dead_code)]
pub fn is_double_click(last: Option<Click>, now: Click) -> bool {
    is_double_click_with(DOUBLE_CLICK_MS, last, now)
}

pub fn is_double_click_with(window_ms: u64, last: Option<Click>, now: Click) -> bool {
    let Some(prev) = last else {
        return false;
    };
    let dt = now.at_ms.saturating_sub(prev.at_ms);
    let dx = (now.x - prev.x).abs();
    let dy = (now.y - prev.y).abs();
    dt <= window_ms && dx <= DOUBLE_CLICK_PX && dy <= DOUBLE_CLICK_PX
}

/// 位移是否够得上拖动。
#[allow(dead_code)]
pub fn is_drag(start: (i32, i32), cur: (i32, i32)) -> bool {
    (cur.0 - start.0).abs() > DRAG_THRESHOLD_PX || (cur.1 - start.1).abs() > DRAG_THRESHOLD_PX
}

/// 一次左键抬起要执行的动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickAction {
    /// 双击卡片：手动收回顶部胶囊。
    CollapseCard,
    /// 单击胶囊：展开并 pin。
    ExpandIsland,
}

/// 点击语义由**手势起点形态**决定：双击的判定看第一击发生在哪一态。
///
/// 第一击在胶囊上会立刻把形变目标改成卡片，若第二击按「当前目标形态」判定，
/// 就会被误判成「卡片双击」而把刚展开的卡片收回去。因此第二击沿用第一击的形态。
pub fn click_action(mode_at_gesture_start: UiMode, dbl: bool) -> Option<ClickAction> {
    match (mode_at_gesture_start, dbl) {
        (UiMode::Expanded, true) => Some(ClickAction::CollapseCard),
        (UiMode::Island, false) => Some(ClickAction::ExpandIsland),
        _ => None,
    }
}

const DRAG_METRIC_DEFAULT: i32 = 4;

#[allow(dead_code)]
pub const DRAG_HOLD_MS: u64 = 400;

#[allow(dead_code)]
pub const HOVER_INTENT_MS: u64 = 120;

#[allow(dead_code)]
pub const HOVER_ENTER_MS: u64 = 240;

#[allow(dead_code)]
pub const HOVER_LEAVE_MS: u64 = 160;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
    pub drag_x_px: i32,
    pub drag_y_px: i32,
    pub double_click_ms: u64,
}

#[allow(dead_code)]
impl Thresholds {
    pub fn from_raw(cx_drag: i32, cy_drag: i32, double_click_ms: u32, scale: f32) -> Self {
        Self {
            drag_x_px: scaled_metric(cx_drag, scale),
            drag_y_px: scaled_metric(cy_drag, scale),
            double_click_ms: if double_click_ms == 0 {
                DOUBLE_CLICK_MS
            } else {
                double_click_ms as u64
            },
        }
    }

    pub fn system(scale: f32) -> Self {
        unsafe {
            Self::from_raw(
                GetSystemMetrics(SM_CXDRAG),
                GetSystemMetrics(SM_CYDRAG),
                GetDoubleClickTime(),
                scale,
            )
        }
    }
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            drag_x_px: DRAG_THRESHOLD_PX,
            drag_y_px: DRAG_THRESHOLD_PX,
            double_click_ms: DOUBLE_CLICK_MS,
        }
    }
}

fn scaled_metric(raw: i32, scale: f32) -> i32 {
    let logical = if raw > 0 { raw } else { DRAG_METRIC_DEFAULT };
    ((logical as f32) * scale.max(0.5)).round() as i32
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Click,
    Drag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PressPoint {
    x: i32,
    y: i32,
    at_ms: u64,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GestureState {
    thresholds: Thresholds,
    press: Option<PressPoint>,
    dragging: bool,
}

#[allow(dead_code)]
impl GestureState {
    pub fn new() -> Self {
        Self {
            thresholds: Thresholds::default(),
            press: None,
            dragging: false,
        }
    }

    pub fn set_thresholds(&mut self, thresholds: Thresholds) {
        self.thresholds = thresholds;
    }

    pub fn down(&mut self, x: i32, y: i32, at_ms: u64) {
        self.press = Some(PressPoint { x, y, at_ms });
        self.dragging = false;
    }

    pub fn moved(&mut self, x: i32, y: i32) -> bool {
        let Some(p) = self.press else {
            return false;
        };
        if !self.dragging && self.exceeds(p, x, y) {
            self.dragging = true;
        }
        self.dragging
    }

    pub fn up(&mut self, x: i32, y: i32, at_ms: u64) -> Option<Press> {
        let p = self.press.take()?;
        let held = at_ms.saturating_sub(p.at_ms) > DRAG_HOLD_MS;
        let dragged = self.dragging || held || self.exceeds(p, x, y);
        self.dragging = false;
        Some(if dragged { Press::Drag } else { Press::Click })
    }

    pub fn capture_lost(&mut self) {
        self.press = None;
        self.dragging = false;
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    pub fn pressed(&self) -> bool {
        self.press.is_some()
    }

    fn exceeds(&self, p: PressPoint, x: i32, y: i32) -> bool {
        (x - p.x).abs() > self.thresholds.drag_x_px || (y - p.y).abs() > self.thresholds.drag_y_px
    }
}

impl Default for GestureState {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverGate {
    intent_at: Option<u64>,
    on: bool,
}

#[allow(dead_code)]
impl HoverGate {
    pub fn new() -> Self {
        Self {
            intent_at: None,
            on: false,
        }
    }

    pub fn pointer(&mut self, over: bool, now_ms: u64) -> bool {
        if !over {
            self.intent_at = None;
            self.on = false;
            return false;
        }
        if self.on {
            return true;
        }
        match self.intent_at {
            None => {
                self.intent_at = Some(now_ms);
                false
            }
            Some(t) if now_ms.saturating_sub(t) >= HOVER_INTENT_MS => {
                self.on = true;
                true
            }
            Some(_) => false,
        }
    }
}

impl Default for HoverGate {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(ms: u64, x: i32, y: i32) -> Click {
        Click { at_ms: ms, x, y }
    }

    #[test]
    fn two_quick_clicks_at_same_spot_are_a_double_click() {
        let first = click(1000, 500, 300);
        assert!(is_double_click(Some(first), click(1200, 502, 301)));
        assert!(
            is_double_click(Some(first), click(1500, 500, 300)),
            "500 ms 边界内"
        );
    }

    #[test]
    fn slow_or_far_clicks_are_not_double_clicks() {
        let first = click(1000, 500, 300);
        assert!(
            !is_double_click(Some(first), click(1600, 500, 300)),
            "超时不算"
        );
        assert!(
            !is_double_click(Some(first), click(1100, 540, 300)),
            "位移过大不算"
        );
        assert!(
            !is_double_click(None, click(1100, 500, 300)),
            "第一次点击不算"
        );
    }

    #[test]
    fn third_click_after_a_double_click_starts_over() {
        // 调用方在判定成功后清空记录，所以第三次不会连成第二组双击
        let first = click(1000, 500, 300);
        let second = click(1150, 500, 300);
        assert!(is_double_click(Some(first), second));
        assert!(!is_double_click(None, click(1250, 500, 300)));
    }

    #[test]
    fn tiny_jitter_is_still_a_click_not_a_drag() {
        assert!(!is_drag((500, 300), (502, 301)));
        assert!(!is_drag((500, 300), (503, 303)));
        assert!(is_drag((500, 300), (504, 300)));
        assert!(is_drag((500, 300), (500, 320)));
    }

    #[test]
    fn double_click_started_on_island_does_not_collapse_the_card() {
        // 第一击在胶囊上已经展开，第二击沿用起点形态：不再触发收回
        assert_eq!(click_action(UiMode::Island, true), None);
    }

    #[test]
    fn double_click_on_card_collapses_to_island() {
        assert_eq!(
            click_action(UiMode::Expanded, true),
            Some(ClickAction::CollapseCard)
        );
    }

    #[test]
    fn single_click_on_island_expands() {
        assert_eq!(
            click_action(UiMode::Island, false),
            Some(ClickAction::ExpandIsland)
        );
    }

    #[test]
    fn single_click_on_card_is_a_no_op() {
        assert_eq!(click_action(UiMode::Expanded, false), None);
    }

    #[test]
    fn system_thresholds_scale_to_physical_pixels() {
        assert_eq!(
            Thresholds::from_raw(4, 4, 500, 1.5),
            Thresholds {
                drag_x_px: 6,
                drag_y_px: 6,
                double_click_ms: 500
            }
        );
        assert_eq!(
            Thresholds::from_raw(4, 5, 400, 2.0),
            Thresholds {
                drag_x_px: 8,
                drag_y_px: 10,
                double_click_ms: 400
            }
        );
        assert_eq!(Thresholds::from_raw(4, 4, 0, 1.0).double_click_ms, 500);
        assert_eq!(
            Thresholds::from_raw(0, 0, 0, 1.0),
            Thresholds {
                drag_x_px: 4,
                drag_y_px: 4,
                double_click_ms: 500
            }
        );
    }

    #[test]
    fn double_click_uses_the_system_time() {
        let first = click(1000, 10, 10);
        let later = click(1700, 10, 10);
        assert!(!is_double_click(Some(first), later), "默认 500 ms 不算");
        assert!(is_double_click_with(700, Some(first), later));
    }

    #[test]
    fn quick_press_is_a_click_and_a_long_press_is_a_drag() {
        let mut g = GestureState::new();
        g.down(100, 100, 0);
        assert_eq!(g.up(100, 100, 120), Some(Press::Click));
        g.down(100, 100, 1000);
        assert_eq!(g.up(100, 100, 1401), Some(Press::Drag));
        g.down(100, 100, 2000);
        assert_eq!(
            g.up(100, 100, 2400),
            Some(Press::Click),
            "400 ms 边界算点击"
        );
    }

    #[test]
    fn motion_past_the_scaled_threshold_latches_the_drag() {
        let mut g = GestureState::new();
        g.set_thresholds(Thresholds::from_raw(4, 4, 500, 1.5));
        g.down(100, 100, 0);
        assert!(!g.moved(106, 100), "6 px 未超过 6 px 阈值");
        assert!(g.moved(107, 100));
        assert!(g.moved(100, 100), "滞回：回到起点仍是拖动");
        assert_eq!(g.up(100, 100, 50), Some(Press::Drag));
    }

    #[test]
    fn thresholds_are_per_axis() {
        let mut g = GestureState::new();
        g.set_thresholds(Thresholds::from_raw(4, 8, 500, 1.0));
        g.down(0, 0, 0);
        assert!(!g.moved(0, 8));
        assert!(g.moved(0, 9));
        g.capture_lost();
        g.down(0, 0, 0);
        assert!(g.moved(5, 0));
    }

    #[test]
    fn capture_lost_clears_the_press() {
        let mut g = GestureState::new();
        g.down(10, 10, 0);
        assert!(g.moved(50, 50));
        assert!(g.dragging());
        g.capture_lost();
        assert!(!g.dragging());
        assert!(!g.pressed());
        assert_eq!(g.up(50, 50, 100), None);
    }

    #[test]
    fn release_without_press_is_none() {
        let mut g = GestureState::new();
        assert_eq!(g.up(0, 0, 100), None);
        assert!(!g.moved(10, 10));
    }

    #[test]
    fn hover_waits_for_the_intent_delay() {
        let mut h = HoverGate::new();
        assert!(!h.pointer(true, 1000));
        assert!(!h.pointer(true, 1119));
        assert!(h.pointer(true, 1120));
        assert!(h.pointer(true, 1150), "已进入不再重复计时");
    }

    #[test]
    fn leaving_and_reentering_restarts_the_intent_delay() {
        let mut h = HoverGate::new();
        assert!(!h.pointer(true, 0));
        assert!(h.pointer(true, 200));
        assert!(!h.pointer(false, 300));
        assert!(!h.pointer(true, 310));
        assert!(!h.pointer(true, 429));
        assert!(h.pointer(true, 430));
    }

    #[test]
    fn hover_and_hold_durations_match_the_spec() {
        assert_eq!(HOVER_INTENT_MS, 120);
        assert_eq!(HOVER_ENTER_MS, 240);
        assert_eq!(HOVER_LEAVE_MS, 160);
        assert_eq!(DRAG_HOLD_MS, 400);
    }
}
