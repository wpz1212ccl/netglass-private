//! 胶囊态（岛）的纯逻辑：呼吸相位、三态色、颜色插值、玻璃亮度。
//!
//! 这里只放不依赖 Win32/D2D 的决策，便于单测；绘制与定时器在 render.rs / main.rs。
//! 数值标尺为 `.mdot` / `breatheTick` / `.pillbg`。

use crate::facts::{SystemTheme, ThemeChoice};
use crate::mode::{BREATHE_PERIOD_MS, BREATHE_PHASES, CAPSULE_RADIUS};

/// 呼吸灯三态色（对照 `.mdot` / `.mdot.acc` / `.mdot.acc.cat`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DotColor {
    Green,
    Yellow,
    Orange,
    Red,
    Grey,
}

impl DotColor {
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            DotColor::Green => (0x34, 0xC7, 0x59),
            DotColor::Yellow => (0xFF, 0xD6, 0x0A),
            DotColor::Orange => (0xFF, 0x9F, 0x0A),
            DotColor::Red => (0xFF, 0x3B, 0x30),
            DotColor::Grey => (0x9A, 0xA1, 0xAA),
        }
    }

    /// box-shadow 光晕强度：绿 .35 / 橙 .5 / 红 .5。
    pub fn glow(self) -> f32 {
        match self {
            DotColor::Green => 0.35,
            DotColor::Yellow => 0.5,
            DotColor::Orange => 0.5,
            DotColor::Red => 0.5,
            DotColor::Grey => 0.0,
        }
    }
}

/// 加速器状态 → 呼吸灯颜色。SakuraCat 优先（红），其它加速器橙，无加速绿。
pub fn dot_color(accelerating: &[String]) -> DotColor {
    if accelerating.iter().any(|a| a == "SakuraCat") {
        DotColor::Red
    } else if !accelerating.is_empty() {
        DotColor::Orange
    } else {
        DotColor::Green
    }
}

pub fn breathe_at(elapsed_ms: f64) -> (f32, f32) {
    let t = elapsed_ms.rem_euclid(BREATHE_PERIOD_MS) / BREATHE_PERIOD_MS;
    let s = 0.5 - 0.5 * (t * std::f64::consts::TAU).cos();
    ((1.0 - 0.45 * s) as f32, (1.0 - 0.2 * s) as f32)
}

pub fn breathe_phase(elapsed_ms: f64) -> u8 {
    let t = elapsed_ms.rem_euclid(BREATHE_PERIOD_MS) / BREATHE_PERIOD_MS;
    ((t * BREATHE_PHASES as f64) as u8).min(BREATHE_PHASES - 1)
}

/// 呼吸只在岛态、非电池、非隐藏、非形变时运行；其余情况回到静态点。
pub fn should_breathe(island: bool, battery: bool, hidden: bool, morph: bool) -> bool {
    breathe_enabled(
        crate::anim::reduced_motion(),
        island,
        battery,
        hidden,
        morph,
    )
}

/// 三态色插值时长（CSS transition .4s）。
pub const COLOR_FADE_SECS: f64 = 0.4;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tint {
    pub rgb: (u8, u8, u8),
    pub glow: f32,
}

impl Tint {
    pub fn of(color: DotColor) -> Self {
        Self {
            rgb: color.rgb(),
            glow: color.glow(),
        }
    }
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let t = t.clamp(0.0, 1.0);
    (a as f32 + (b as f32 - a as f32) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

/// 三态色 0.4 s 插值；中途改目标从当前插值继续，不跳变。
#[derive(Clone, Copy, Debug)]
pub struct TintTween {
    from: Tint,
    to: Tint,
    t: f32,
}

impl TintTween {
    pub fn new(color: DotColor) -> Self {
        let tint = Tint::of(color);
        Self {
            from: tint,
            to: tint,
            t: 1.0,
        }
    }

    pub fn set(&mut self, color: DotColor) {
        let target = Tint::of(color);
        let current = self.current();
        if target == current {
            self.from = target;
            self.to = target;
            self.t = 1.0;
            return;
        }
        self.from = current;
        self.to = target;
        self.t = 0.0;
    }

    pub fn step(&mut self, dt_secs: f64) {
        if self.t < 1.0 {
            self.t = (self.t + (dt_secs / COLOR_FADE_SECS) as f32).min(1.0);
        }
    }

    pub fn current(&self) -> Tint {
        let t = self.t.clamp(0.0, 1.0);
        Tint {
            rgb: (
                lerp_u8(self.from.rgb.0, self.to.rgb.0, t),
                lerp_u8(self.from.rgb.1, self.to.rgb.1, t),
                lerp_u8(self.from.rgb.2, self.to.rgb.2, t),
            ),
            glow: self.from.glow + (self.to.glow - self.from.glow) * t,
        }
    }

    pub fn settled(&self) -> bool {
        self.t >= 1.0
    }
}

/// `.card.collapsed.hot .pillbg` brightness(1.05)；`:active` brightness(.965)。
/// active 优先：按下时给即时反馈，比悬停高光更重要。
pub fn glass_brightness(hot: bool, active: bool) -> f32 {
    if active {
        0.965
    } else if hot {
        1.05
    } else {
        1.0
    }
}

pub fn capsule_radius(w: f32, h: f32, scale: f32) -> f32 {
    let _ = w;
    (CAPSULE_RADIUS as f32 * scale).min(h / 2.0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IslandTheme {
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct IslandPalette {
    pub surface: (u8, u8, u8),
    pub surface_alpha: f32,
    pub rim: (u8, u8, u8),
    pub rim_alpha: f32,
    pub primary: (u8, u8, u8),
    pub secondary: (u8, u8, u8),
    pub tertiary: (u8, u8, u8),
}

impl IslandTheme {
    pub fn from_choice(system: SystemTheme, choice: ThemeChoice) -> Self {
        match (choice, system) {
            (ThemeChoice::Light, _) => Self::Light,
            (ThemeChoice::Dark, _) => Self::Dark,
            (ThemeChoice::Auto, SystemTheme::Dark) => Self::Dark,
            (ThemeChoice::Auto, _) => Self::Light,
        }
    }

    pub fn from_backdrop(bg: (u8, u8, u8)) -> Self {
        if crate::card::relative_luminance(bg) < 0.4 {
            Self::Dark
        } else {
            Self::Light
        }
    }

    pub fn palette(self) -> IslandPalette {
        match self {
            Self::Light => IslandPalette {
                surface: (247, 248, 250),
                surface_alpha: 0.96,
                rim: (18, 21, 26),
                rim_alpha: 0.10,
                primary: (18, 21, 26),
                secondary: (60, 67, 77),
                tertiary: (86, 95, 106),
            },
            Self::Dark => IslandPalette {
                surface: (27, 30, 36),
                surface_alpha: 0.96,
                rim: (255, 255, 255),
                rim_alpha: 0.16,
                primary: (244, 246, 250),
                secondary: (194, 200, 209),
                tertiary: (152, 161, 172),
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DotMark {
    Solid,
    Bar,
    Diamond,
}

impl DotMark {
    pub fn of(color: DotColor) -> Self {
        match color {
            DotColor::Green => Self::Solid,
            DotColor::Yellow => Self::Bar,
            DotColor::Orange => Self::Bar,
            DotColor::Red => Self::Diamond,
            DotColor::Grey => Self::Solid,
        }
    }

    pub fn from_rgb(rgb: (u8, u8, u8)) -> Self {
        let mut best = DotColor::Green;
        let mut best_d = u32::MAX;
        for color in [
            DotColor::Green,
            DotColor::Yellow,
            DotColor::Orange,
            DotColor::Red,
            DotColor::Grey,
        ] {
            let c = color.rgb();
            let dr = c.0 as i32 - rgb.0 as i32;
            let dg = c.1 as i32 - rgb.1 as i32;
            let db = c.2 as i32 - rgb.2 as i32;
            let d = (dr * dr + dg * dg + db * db) as u32;
            if d < best_d {
                best_d = d;
                best = color;
            }
        }
        Self::of(best)
    }
}

pub fn breathe_enabled(
    reduced: bool,
    island: bool,
    battery: bool,
    hidden: bool,
    morph: bool,
) -> bool {
    !reduced && island && !battery && !hidden && !morph
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mode;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn dot_color_prefers_sakuracat() {
        assert_eq!(dot_color(&[]), DotColor::Green);
        assert_eq!(dot_color(&names(&["Watt"])), DotColor::Orange);
        assert_eq!(dot_color(&names(&["SakuraCat"])), DotColor::Red);
        assert_eq!(
            dot_color(&names(&["Watt", "SakuraCat"])),
            DotColor::Red,
            "SakuraCat 优先级最高"
        );
    }

    #[test]
    fn breathe_phase_matches_css_table() {
        let period = BREATHE_PERIOD_MS;
        let (o0, s0) = breathe_at(0.0);
        assert!(close(o0, 1.0) && close(s0, 1.0), "t=0 静态满亮");

        let (o500, s500) = breathe_at(period / 4.0);
        assert!(
            close(o500, 0.775) && close(s500, 0.9),
            "t=0.25: {o500},{s500}"
        );

        let (o1000, s1000) = breathe_at(period / 2.0);
        assert!(
            close(o1000, 0.55) && close(s1000, 0.8),
            "t=0.5: {o1000},{s1000}"
        );

        let (o1500, s1500) = breathe_at(period * 0.75);
        assert!(close(o1500, 0.775) && close(s1500, 0.9));

        let (o2000, s2000) = breathe_at(period);
        assert!(close(o2000, 1.0) && close(s2000, 1.0), "2 s 周期回到起点");
        let (o2500, s2500) = breathe_at(period * 1.25);
        assert!(close(o2500, 0.775) && close(s2500, 0.9), "相位按 2 s 取模");
    }

    #[test]
    fn breathe_phase_maps_cycle_to_tiles() {
        assert_eq!(breathe_phase(0.0), 0);
        assert_eq!(
            breathe_phase(BREATHE_PERIOD_MS / 2.0),
            BREATHE_PHASES / 2,
            "半周期"
        );
        assert_eq!(
            breathe_phase(BREATHE_PERIOD_MS - 1.0),
            BREATHE_PHASES - 1,
            "末帧不越界"
        );
        assert_eq!(breathe_phase(BREATHE_PERIOD_MS), 0, "2 s 回到首帧");
        assert_eq!(
            breathe_phase(BREATHE_PERIOD_MS * 1.25),
            BREATHE_PHASES / 4,
            "相位按 2 s 取模"
        );
    }

    #[test]
    fn breathe_only_when_visible_island_on_ac() {
        assert!(should_breathe(true, false, false, false));
        assert!(
            !should_breathe(false, false, false, false),
            "展开/隐藏不呼吸"
        );
        assert!(!should_breathe(true, true, false, false), "电池供电静态点");
        assert!(!should_breathe(true, false, true, false), "隐藏时暂停");
        assert!(!should_breathe(true, false, false, true), "形变期间暂停");
    }

    #[test]
    fn tint_tween_interpolates_over_400ms() {
        let mut tw = TintTween::new(DotColor::Green);
        assert_eq!(tw.current(), Tint::of(DotColor::Green));
        assert!(tw.settled());

        tw.set(DotColor::Red);
        assert!(!tw.settled());
        tw.step(0.2);
        let mid = tw.current();
        assert_eq!(mid.rgb, (154, 129, 69), "绿→红中点");
        assert!(close(mid.glow, 0.425));

        tw.step(0.2);
        assert_eq!(tw.current(), Tint::of(DotColor::Red));
        assert!(tw.settled());
    }

    #[test]
    fn tint_tween_retarget_continues_from_current() {
        let mut tw = TintTween::new(DotColor::Green);
        tw.set(DotColor::Red);
        tw.step(0.2);
        let before = tw.current();
        tw.set(DotColor::Green);
        assert_eq!(tw.current(), before, "改目标瞬间不跳色");
        assert!(!tw.settled(), "中途改目标重新计时");
        tw.step(0.2);
        // 从当前插值(154,129,69)往绿色走 50%
        assert_eq!(tw.current().rgb, (103, 164, 79));
        tw.step(0.2);
        assert_eq!(tw.current(), Tint::of(DotColor::Green));
    }

    #[test]
    fn glass_brightness_follows_css() {
        assert!(close(glass_brightness(false, false), 1.0));
        assert!(close(glass_brightness(true, false), 1.05), "hover 提亮 5%");
        assert!(close(glass_brightness(false, true), 0.965), "按下微暗 3.5%");
        assert!(close(glass_brightness(true, true), 0.965), "active 优先");
    }

    #[test]
    fn capsule_radius_clamps_to_half_height() {
        let (w, h) = (mode::ISLAND_W as f32, mode::ISLAND_H as f32);
        let (hot_w, hot_h) = (mode::ISLAND_HOT_W as f32, mode::ISLAND_HOT_H as f32);
        assert!(close(capsule_radius(w * 1.5, h * 1.5, 1.5), h * 0.75));
        assert!(close(
            capsule_radius(hot_w * 1.5, hot_h * 1.5, 1.5),
            CAPSULE_RADIUS as f32 * 1.5
        ));
        assert!(close(capsule_radius(w, h, 1.0), h / 2.0), "胶囊被钳到 h/2");
        assert!(close(
            capsule_radius(hot_w, hot_h, 1.0),
            CAPSULE_RADIUS as f32
        ));
        assert!(close(capsule_radius(300.0, h, 1.0), h / 2.0));
    }

    #[test]
    fn dot_mark_splits_each_status_into_a_distinct_shape() {
        let marks = [
            DotMark::of(DotColor::Green),
            DotMark::of(DotColor::Orange),
            DotMark::of(DotColor::Red),
        ];
        assert_eq!(marks[0], DotMark::Solid);
        assert_eq!(marks[1], DotMark::Bar);
        assert_eq!(marks[2], DotMark::Diamond);
        assert!(marks[0] != marks[1] && marks[1] != marks[2] && marks[0] != marks[2]);
    }

    #[test]
    fn dot_mark_recovers_the_status_from_tint_rgb() {
        for color in [
            DotColor::Green,
            DotColor::Yellow,
            DotColor::Orange,
            DotColor::Red,
            DotColor::Grey,
        ] {
            assert_eq!(DotMark::from_rgb(color.rgb()), DotMark::of(color));
        }
        assert_eq!(DotMark::from_rgb((52, 199, 89)), DotMark::Solid);
        assert_eq!(DotMark::from_rgb((255, 59, 48)), DotMark::Diamond);
        assert_eq!(
            DotMark::of(DotColor::Yellow),
            DotMark::Bar,
            "琥珀色与橙色同用警示条，红色仍是菱形"
        );
        assert_eq!(
            DotMark::from_rgb(DotColor::Grey.rgb()),
            DotMark::Solid,
            "灰色是中性实心点，不能落回某个工作色"
        );
    }

    #[test]
    fn island_theme_prefers_explicit_choice_over_system() {
        use crate::facts::{SystemTheme, ThemeChoice};
        assert_eq!(
            IslandTheme::from_choice(SystemTheme::Dark, ThemeChoice::Light),
            IslandTheme::Light
        );
        assert_eq!(
            IslandTheme::from_choice(SystemTheme::Light, ThemeChoice::Dark),
            IslandTheme::Dark
        );
        assert_eq!(
            IslandTheme::from_choice(SystemTheme::Dark, ThemeChoice::Auto),
            IslandTheme::Dark
        );
        assert_eq!(
            IslandTheme::from_choice(SystemTheme::Light, ThemeChoice::Auto),
            IslandTheme::Light
        );
        assert_eq!(
            IslandTheme::from_choice(SystemTheme::Unknown, ThemeChoice::Auto),
            IslandTheme::Light
        );
    }

    #[test]
    fn island_theme_follows_the_backdrop_brightness() {
        assert_eq!(IslandTheme::from_backdrop((0, 0, 0)), IslandTheme::Dark);
        assert_eq!(IslandTheme::from_backdrop((30, 30, 30)), IslandTheme::Dark);
        assert_eq!(
            IslandTheme::from_backdrop((128, 128, 128)),
            IslandTheme::Dark
        );
        assert_eq!(
            IslandTheme::from_backdrop((240, 240, 240)),
            IslandTheme::Light
        );
        assert_eq!(
            IslandTheme::from_backdrop((255, 255, 255)),
            IslandTheme::Light
        );
    }

    #[test]
    fn island_palette_clears_the_body_floor_on_every_backdrop() {
        for theme in [IslandTheme::Light, IslandTheme::Dark] {
            let p = theme.palette();
            for bg in [(0, 0, 0), (30, 30, 30), (128, 128, 128), (240, 240, 240)] {
                let surface = crate::card::blend(p.surface, p.surface_alpha, bg);
                for text in [p.primary, p.secondary, p.tertiary] {
                    assert!(
                        crate::card::contrast_ratio(text, surface) >= crate::card::BODY_FLOOR,
                        "{theme:?} {text:?} on {bg:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn reduced_motion_silences_breathing() {
        assert!(breathe_enabled(false, true, false, false, false));
        assert!(!breathe_enabled(true, true, false, false, false));
        assert!(!breathe_enabled(false, false, false, false, false));
        assert!(!breathe_enabled(false, true, true, false, false));
    }
}
