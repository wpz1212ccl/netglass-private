#![allow(dead_code)]

use crate::anim::Rect;

pub const SNAP_DIP: f64 = 12.0;
pub const EDGE_MARGIN_DIP: f64 = 8.0;
pub const HIT_INSET_DIP: f64 = 3.0;
pub const MENU_ZONE_W_DIP: f64 = 48.0;
pub const MENU_ZONE_H_DIP: f64 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeDip {
    pub w: f64,
    pub h: f64,
}

impl SizeDip {
    pub fn new(w: f64, h: f64) -> Self {
        Self { w, h }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    TopCenter,
    TopRight,
    BottomRight,
    Left,
    Right,
    Custom,
}

impl Anchor {
    pub const DEFAULT: Self = Self::BottomRight;

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopCenter => "top-center",
            Self::TopRight => "top-right",
            Self::BottomRight => "bottom-right",
            Self::Left => "left",
            Self::Right => "right",
            Self::Custom => "custom",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "top-center" => Some(Self::TopCenter),
            "top-right" => Some(Self::TopRight),
            "bottom-right" => Some(Self::BottomRight),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub device: String,
    pub bounds: Rect,
    pub work: Rect,
    pub dpi: u32,
    pub primary: bool,
}

impl Monitor {
    pub fn scale(&self) -> f32 {
        dpi_scale(self.dpi)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Displays {
    pub monitors: Vec<Monitor>,
}

impl Displays {
    pub fn new(monitors: Vec<Monitor>) -> Self {
        Self { monitors }
    }

    pub fn primary(&self) -> Option<&Monitor> {
        self.monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| self.monitors.first())
    }

    pub fn by_device(&self, device: &str) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.device == device)
    }

    pub fn at_point(&self, x: i32, y: i32) -> Option<&Monitor> {
        self.monitors
            .iter()
            .find(|m| contains(m.bounds, x, y))
            .or_else(|| {
                self.monitors
                    .iter()
                    .min_by_key(|m| distance_sq(m.bounds, x, y))
            })
    }

    pub fn overlapping(&self, r: Rect) -> Option<&Monitor> {
        let mut best: Option<(&Monitor, i64)> = None;
        for m in &self.monitors {
            let area = overlap_area(m.bounds, r);
            if area > 0 && best.is_none_or(|(_, a)| area > a) {
                best = Some((m, area));
            }
        }
        best.map(|(m, _)| m)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub device: String,
    pub work: Rect,
    pub dpi: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Placement {
    pub fn from_rect(device: &str, work: Rect, dpi: u32, rect: Rect) -> Self {
        let scale = dpi_scale(dpi) as f64;
        Self {
            device: device.to_string(),
            work,
            dpi,
            x: (rect.x - work.x) as f64 / scale,
            y: (rect.y - work.y) as f64 / scale,
            w: rect.w as f64 / scale,
            h: rect.h as f64 / scale,
        }
    }

    pub fn saved_rect(&self) -> Rect {
        let scale = dpi_scale(self.dpi);
        Rect::new(
            self.work.x + px(self.x, scale),
            self.work.y + px(self.y, scale),
            px(self.w, scale),
            px(self.h, scale),
        )
    }

    pub fn monitor<'a>(&self, displays: &'a Displays) -> Option<&'a Monitor> {
        displays
            .by_device(&self.device)
            .or_else(|| displays.overlapping(self.saved_rect()))
            .or_else(|| displays.primary())
    }

    pub fn resolve(&self, displays: &Displays, snap: bool) -> Rect {
        let Some(m) = self.monitor(displays) else {
            return self.saved_rect();
        };
        let scale = m.scale();
        let origin = if m.device == self.device {
            (m.work.x + px(self.x, scale), m.work.y + px(self.y, scale))
        } else {
            let saved = self.saved_rect();
            (saved.x, saved.y)
        };
        let r = clamp_into(
            Rect::new(origin.0, origin.1, px(self.w, scale), px(self.h, scale)),
            m.work,
        );
        if snap {
            snap_into_work(r, m.work, scale)
        } else {
            r
        }
    }
}

pub fn clamp_into(r: Rect, work: Rect) -> Rect {
    let max_x = (right(work) - r.w).max(work.x);
    let max_y = (bottom(work) - r.h).max(work.y);
    Rect::new(r.x.clamp(work.x, max_x), r.y.clamp(work.y, max_y), r.w, r.h)
}

pub fn snap_into_work(r: Rect, work: Rect, scale: f32) -> Rect {
    let t = px(SNAP_DIP, scale);
    let x = if (r.x - work.x).abs() <= t {
        work.x
    } else if (right(work) - right(r)).abs() <= t {
        right(work) - r.w
    } else {
        r.x
    };
    let y = if (r.y - work.y).abs() <= t {
        work.y
    } else if (bottom(work) - bottom(r)).abs() <= t {
        bottom(work) - r.h
    } else {
        r.y
    };
    Rect::new(x, y, r.w, r.h)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Foreground {
    pub rect: Rect,
    pub maximized: bool,
}

pub fn anchor_rect(
    anchor: Anchor,
    custom: Option<(f64, f64)>,
    size: SizeDip,
    work: Rect,
    scale: f32,
) -> Rect {
    let w = px(size.w, scale).max(1);
    let h = px(size.h, scale).max(1);
    let edge = px(EDGE_MARGIN_DIP, scale);
    let r = match anchor {
        Anchor::TopCenter => Rect::new(work.x + (work.w - w) / 2, work.y, w, h),
        Anchor::TopRight => Rect::new(right(work) - w - edge, work.y, w, h),
        Anchor::BottomRight => Rect::new(right(work) - w - edge, bottom(work) - h - edge, w, h),
        Anchor::Left => Rect::new(work.x + edge, work.y + (work.h - h) / 2, w, h),
        Anchor::Right => Rect::new(right(work) - w - edge, work.y + (work.h - h) / 2, w, h),
        Anchor::Custom => match custom {
            Some((cx, cy)) => Rect::new(work.x + px(cx, scale), work.y + px(cy, scale), w, h),
            None => return anchor_rect(Anchor::BottomRight, None, size, work, scale),
        },
    };
    clamp_into(r, work)
}

pub fn dodge(
    anchor: Anchor,
    size: SizeDip,
    work: Rect,
    scale: f32,
    fg: Option<Foreground>,
) -> Anchor {
    if anchor != Anchor::TopCenter {
        return anchor;
    }
    let Some(fg) = fg else {
        return anchor;
    };
    let base = anchor_rect(Anchor::TopCenter, None, size, work, scale);
    if !intersects(base, fg.rect) {
        return anchor;
    }
    if fg.maximized {
        return Anchor::BottomRight;
    }
    let edge = px(EDGE_MARGIN_DIP, scale);
    let need = base.w + edge * 2;
    let free_left = fg.rect.x.clamp(work.x, right(work)) - work.x;
    let free_right = right(work) - right(fg.rect).clamp(work.x, right(work));
    let picked = match (free_left >= need, free_right >= need) {
        (true, true) => {
            if free_right > free_left {
                Anchor::Right
            } else {
                Anchor::Left
            }
        }
        (true, false) => Anchor::Left,
        (false, true) => Anchor::Right,
        (false, false) => return Anchor::BottomRight,
    };
    let r = anchor_rect(picked, None, size, work, scale);
    if intersects(r, menu_zone(fg, scale)) {
        return Anchor::BottomRight;
    }
    picked
}

pub fn island_rect(
    anchor: Anchor,
    custom: Option<(f64, f64)>,
    size: SizeDip,
    work: Rect,
    scale: f32,
    fg: Option<Foreground>,
) -> Rect {
    let resolved = if anchor == Anchor::Custom {
        anchor
    } else {
        dodge(anchor, size, work, scale, fg)
    };
    let r = anchor_rect(resolved, custom, size, work, scale);
    match fg {
        Some(fg) if intersects(r, menu_zone(fg, scale)) => {
            anchor_rect(Anchor::BottomRight, None, size, work, scale)
        }
        _ => r,
    }
}

pub fn island_work_area(displays: &Displays, fg: Option<Rect>) -> Option<Rect> {
    let by_fg = fg.and_then(|r| {
        displays
            .overlapping(r)
            .or_else(|| displays.at_point(r.x + r.w / 2, r.y + r.h / 2))
    });
    by_fg.or_else(|| displays.primary()).map(|m| m.work)
}

pub fn hit_rect(rect: Rect, hovered: bool, scale: f32) -> Rect {
    if hovered {
        return rect;
    }
    let inset = px(HIT_INSET_DIP, scale);
    let w = (rect.w - inset * 2).max(1);
    let h = (rect.h - inset * 2).max(1);
    Rect::new(rect.x + (rect.w - w) / 2, rect.y + (rect.h - h) / 2, w, h)
}

pub fn hit(rect: Rect, hovered: bool, scale: f32, x: i32, y: i32) -> bool {
    contains(hit_rect(rect, hovered, scale), x, y)
}

fn menu_zone(fg: Foreground, scale: f32) -> Rect {
    Rect::new(
        fg.rect.x,
        fg.rect.y,
        px(MENU_ZONE_W_DIP, scale).min(fg.rect.w.max(0)),
        px(MENU_ZONE_H_DIP, scale).min(fg.rect.h.max(0)),
    )
}

fn dpi_scale(dpi: u32) -> f32 {
    (dpi as f32 / 96.0).max(0.5)
}

fn px(dip: f64, scale: f32) -> i32 {
    (dip * scale as f64).round() as i32
}

fn right(r: Rect) -> i32 {
    r.x.saturating_add(r.w)
}

fn bottom(r: Rect) -> i32 {
    r.y.saturating_add(r.h)
}

fn contains(r: Rect, x: i32, y: i32) -> bool {
    x >= r.x && x < right(r) && y >= r.y && y < bottom(r)
}

fn intersects(a: Rect, b: Rect) -> bool {
    a.x < right(b) && right(a) > b.x && a.y < bottom(b) && bottom(a) > b.y
}

fn overlap_area(a: Rect, b: Rect) -> i64 {
    let w = (right(a).min(right(b)) - a.x.max(b.x)).max(0) as i64;
    let h = (bottom(a).min(bottom(b)) - a.y.max(b.y)).max(0) as i64;
    w * h
}

fn distance_sq(r: Rect, x: i32, y: i32) -> i64 {
    let dx = if x < r.x {
        r.x - x
    } else if x >= right(r) {
        x - right(r) + 1
    } else {
        0
    } as i64;
    let dy = if y < r.y {
        r.y - y
    } else if y >= bottom(r) {
        y - bottom(r) + 1
    } else {
        0
    } as i64;
    dx * dx + dy * dy
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mode;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::new(x, y, w, h)
    }

    fn mon(device: &str, bounds: Rect, work: Rect, dpi: u32, primary: bool) -> Monitor {
        Monitor {
            device: device.to_string(),
            bounds,
            work,
            dpi,
            primary,
        }
    }

    fn island() -> SizeDip {
        SizeDip::new(mode::ISLAND_W, mode::ISLAND_H)
    }

    #[test]
    fn placement_roundtrips_at_100_percent() {
        let m = mon("A", r(0, 0, 1920, 1080), r(0, 0, 1920, 1040), 96, true);
        let d = Displays::new(vec![m.clone()]);
        let p = Placement::from_rect("A", m.work, 96, r(100, 120, 320, 200));
        assert_eq!(p.x, 100.0);
        assert_eq!(p.w, 320.0);
        assert_eq!(p.resolve(&d, true), r(100, 120, 320, 200));
        assert_eq!(p.resolve(&d, false), r(100, 120, 320, 200));
    }

    #[test]
    fn placement_is_dip_on_150_and_200_percent() {
        let m150 = mon("A", r(0, 0, 2880, 1620), r(0, 0, 2880, 1620), 144, true);
        let p = Placement::from_rect("A", m150.work, 144, r(150, 225, 480, 300));
        assert_eq!((p.x, p.y, p.w, p.h), (100.0, 150.0, 320.0, 200.0));
        assert_eq!(
            p.resolve(&Displays::new(vec![m150]), false),
            r(150, 225, 480, 300)
        );

        let m200 = mon("A", r(0, 0, 3840, 2160), r(0, 0, 3840, 2160), 192, true);
        assert_eq!(
            p.resolve(&Displays::new(vec![m200]), false),
            r(200, 300, 640, 400)
        );
    }

    #[test]
    fn placement_clamps_into_work_area() {
        let m = mon("A", r(0, 0, 1920, 1080), r(0, 0, 1920, 1040), 96, true);
        let d = Displays::new(vec![m.clone()]);
        let p = Placement::from_rect("A", m.work, 96, r(1700, 1000, 320, 200));
        assert_eq!(p.resolve(&d, false), r(1600, 840, 320, 200));
    }

    #[test]
    fn negative_coordinate_monitor_keeps_position() {
        let left = mon(
            "LEFT",
            r(-1920, 0, 1920, 1080),
            r(-1920, 0, 1920, 1040),
            96,
            false,
        );
        let primary = mon("P", r(0, 0, 1920, 1080), r(0, 0, 1920, 1040), 96, true);
        let d = Displays::new(vec![left.clone(), primary]);
        let p = Placement::from_rect("LEFT", left.work, 96, r(-1800, 100, 320, 200));
        assert_eq!(p.resolve(&d, false), r(-1800, 100, 320, 200));
    }

    #[test]
    fn negative_coordinate_monitor_at_150_percent() {
        let left = mon(
            "LEFT",
            r(-2880, -200, 2880, 1800),
            r(-2880, -200, 2880, 1740),
            144,
            false,
        );
        let d = Displays::new(vec![left.clone()]);
        let p = Placement::from_rect("LEFT", left.work, 144, r(-2700, 25, 480, 300));
        assert_eq!(p.resolve(&d, false), r(-2700, 25, 480, 300));
    }

    #[test]
    fn missing_monitor_falls_back_to_primary_and_clamps() {
        let primary = mon("P", r(0, 0, 1920, 1080), r(0, 0, 1920, 1040), 96, true);
        let d = Displays::new(vec![primary]);
        let p = Placement::from_rect("GONE", r(1920, 0, 1920, 1040), 96, r(2000, 100, 320, 200));
        assert_eq!(p.resolve(&d, false), r(1600, 100, 320, 200));
    }

    #[test]
    fn missing_monitor_prefers_the_largest_overlap() {
        let a = mon("A", r(0, 0, 1400, 900), r(0, 0, 1400, 900), 96, false);
        let b = mon("B", r(1400, 0, 1400, 900), r(1400, 0, 1400, 900), 96, false);
        let d = Displays::new(vec![a, b]);
        let p = Placement::from_rect("GONE", r(1000, 0, 800, 600), 96, r(1200, 100, 320, 200));
        assert_eq!(p.resolve(&d, false), r(1080, 100, 320, 200));
    }

    #[test]
    fn no_monitors_returns_saved_rect() {
        let p = Placement::from_rect("GONE", r(0, 0, 1920, 1040), 96, r(400, 300, 320, 200));
        assert_eq!(
            p.resolve(&Displays::default(), false),
            r(400, 300, 320, 200)
        );
    }

    #[test]
    fn snap_catches_edges_within_twelve_dip() {
        let m = mon("A", r(0, 0, 2880, 1620), r(0, 0, 2880, 1620), 144, true);
        let d = Displays::new(vec![m.clone()]);
        let near = Placement::from_rect("A", m.work, 144, r(15, 20, 480, 300));
        assert_eq!(near.resolve(&d, true), r(0, 20, 480, 300));
        assert_eq!(near.resolve(&d, false), r(15, 20, 480, 300));

        let far = Placement::from_rect("A", m.work, 144, r(100, 100, 480, 300));
        assert_eq!(far.resolve(&d, true), r(100, 100, 480, 300));
    }

    #[test]
    fn snap_catches_right_and_bottom_edges() {
        let work = r(0, 0, 1920, 1040);
        let size = r(0, 0, 320, 200);
        let near = Rect::new(1920 - 320 - 11, 1040 - 200 - 11, size.w, size.h);
        assert_eq!(snap_into_work(near, work, 1.0), r(1600, 840, 320, 200));
        let far = Rect::new(1920 - 320 - 13, 1040 - 200 - 13, size.w, size.h);
        assert_eq!(snap_into_work(far, work, 1.0), far);
    }

    #[test]
    fn every_anchor_places_the_island_inside_work() {
        let work = r(0, 0, 1920, 1040);
        let s = island();
        assert_eq!(
            anchor_rect(Anchor::TopCenter, None, s, work, 1.0),
            r(888, 0, 144, 34)
        );
        assert_eq!(
            anchor_rect(Anchor::TopRight, None, s, work, 1.0),
            r(1768, 0, 144, 34)
        );
        assert_eq!(
            anchor_rect(Anchor::BottomRight, None, s, work, 1.0),
            r(1768, 998, 144, 34)
        );
        assert_eq!(
            anchor_rect(Anchor::Left, None, s, work, 1.0),
            r(8, 503, 144, 34)
        );
        assert_eq!(
            anchor_rect(Anchor::Right, None, s, work, 1.0),
            r(1768, 503, 144, 34)
        );
        assert_eq!(
            anchor_rect(Anchor::Custom, Some((100.0, 200.0)), s, work, 1.0),
            r(100, 200, 144, 34)
        );
    }

    #[test]
    fn anchors_scale_with_dpi() {
        let work = r(0, 0, 3840, 2080);
        let r200 = anchor_rect(Anchor::BottomRight, None, island(), work, 2.0);
        assert_eq!(r200, r(3840 - 288 - 16, 2080 - 68 - 16, 288, 68));
        let work150 = r(0, 0, 2880, 1560);
        let r150 = anchor_rect(Anchor::TopRight, None, island(), work150, 1.5);
        assert_eq!(r150, r(2880 - 216 - 12, 0, 216, 51));
    }

    #[test]
    fn custom_island_position_is_clamped_and_defaults_to_bottom_right() {
        let work = r(0, 0, 1920, 1040);
        assert_eq!(
            anchor_rect(Anchor::Custom, Some((5000.0, -50.0)), island(), work, 1.0),
            r(1920 - 144, 0, 144, 34)
        );
        assert_eq!(
            anchor_rect(Anchor::Custom, None, island(), work, 1.0),
            anchor_rect(Anchor::BottomRight, None, island(), work, 1.0)
        );
    }

    #[test]
    fn anchor_names_roundtrip() {
        let names = [
            (Anchor::TopCenter, "top-center"),
            (Anchor::TopRight, "top-right"),
            (Anchor::BottomRight, "bottom-right"),
            (Anchor::Left, "left"),
            (Anchor::Right, "right"),
            (Anchor::Custom, "custom"),
        ];
        for (anchor, name) in names {
            assert_eq!(anchor.as_str(), name);
            assert_eq!(Anchor::parse(name), Some(anchor));
            assert_eq!(Anchor::parse(&format!(" {name} ")), Some(anchor));
        }
        assert_eq!(Anchor::parse("center"), None);
        assert_eq!(Anchor::DEFAULT, Anchor::BottomRight);
    }

    #[test]
    fn free_top_keeps_top_center() {
        let work = r(0, 0, 1920, 1040);
        let fg = Foreground {
            rect: r(100, 300, 800, 600),
            maximized: false,
        };
        assert_eq!(
            dodge(Anchor::TopCenter, island(), work, 1.0, Some(fg)),
            Anchor::TopCenter
        );
        assert_eq!(
            dodge(Anchor::TopCenter, island(), work, 1.0, None),
            Anchor::TopCenter
        );
    }

    #[test]
    fn maximized_window_sends_top_center_to_bottom_right() {
        let work = r(0, 0, 1920, 1040);
        let fg = Foreground {
            rect: r(-8, -8, 1936, 1056),
            maximized: true,
        };
        assert_eq!(
            dodge(Anchor::TopCenter, island(), work, 1.0, Some(fg)),
            Anchor::BottomRight
        );
        let placed = island_rect(Anchor::TopCenter, None, island(), work, 1.0, Some(fg));
        assert_eq!(
            placed,
            anchor_rect(Anchor::BottomRight, None, island(), work, 1.0)
        );
    }

    #[test]
    fn partial_cover_dodges_to_the_free_side() {
        let work = r(0, 0, 1920, 1040);
        let left_window = Foreground {
            rect: r(0, 0, 1700, 1000),
            maximized: false,
        };
        assert_eq!(
            dodge(Anchor::TopCenter, island(), work, 1.0, Some(left_window)),
            Anchor::Right
        );
        let right_window = Foreground {
            rect: r(300, 0, 1620, 1000),
            maximized: false,
        };
        assert_eq!(
            dodge(Anchor::TopCenter, island(), work, 1.0, Some(right_window)),
            Anchor::Left
        );
    }

    #[test]
    fn both_sides_free_dodges_to_the_roomier_one() {
        let work = r(0, 0, 1920, 1040);
        let wide_right = Foreground {
            rect: r(700, 0, 700, 1000),
            maximized: false,
        };
        assert_eq!(
            dodge(Anchor::TopCenter, island(), work, 1.0, Some(wide_right)),
            Anchor::Left
        );
        let wide_left = Foreground {
            rect: r(400, 0, 700, 1000),
            maximized: false,
        };
        assert_eq!(
            dodge(Anchor::TopCenter, island(), work, 1.0, Some(wide_left)),
            Anchor::Right
        );
    }

    #[test]
    fn narrow_strips_on_both_sides_never_enter_the_menu_zone() {
        let work = r(0, 0, 1920, 1040);
        let fg = Foreground {
            rect: r(20, 0, 1880, 1000),
            maximized: false,
        };
        assert_eq!(
            dodge(Anchor::TopCenter, island(), work, 1.0, Some(fg)),
            Anchor::BottomRight
        );
        let placed = island_rect(Anchor::TopCenter, None, island(), work, 1.0, Some(fg));
        assert!(!intersects(placed, r(20, 0, 48, 32)));
        assert_eq!(placed, r(1768, 998, 144, 34));
    }

    #[test]
    fn only_top_center_dodges() {
        let work = r(0, 0, 1920, 1040);
        let fg = Foreground {
            rect: r(-8, -8, 1936, 1056),
            maximized: true,
        };
        for anchor in [
            Anchor::TopRight,
            Anchor::BottomRight,
            Anchor::Left,
            Anchor::Right,
            Anchor::Custom,
        ] {
            assert_eq!(
                dodge(anchor, island(), work, 1.0, Some(fg)),
                anchor,
                "{anchor:?}"
            );
        }
    }

    #[test]
    fn island_follows_foreground_monitor() {
        let primary = mon("P", r(0, 0, 1920, 1080), r(0, 0, 1920, 1040), 96, true);
        let secondary = mon(
            "S",
            r(1920, 0, 1920, 1080),
            r(1920, 0, 1920, 1000),
            144,
            false,
        );
        let d = Displays::new(vec![primary, secondary]);
        assert_eq!(
            island_work_area(&d, Some(r(2400, 200, 600, 400))),
            Some(r(1920, 0, 1920, 1000))
        );
        assert_eq!(
            island_work_area(&d, Some(r(100, 200, 600, 400))),
            Some(r(0, 0, 1920, 1040))
        );
        assert_eq!(island_work_area(&d, None), Some(r(0, 0, 1920, 1040)));
    }

    #[test]
    fn card_stays_on_its_own_monitor() {
        let primary = mon("P", r(0, 0, 1920, 1080), r(0, 0, 1920, 1040), 96, true);
        let secondary = mon(
            "S",
            r(1920, 0, 1920, 1080),
            r(1920, 0, 1920, 1000),
            144,
            false,
        );
        let d = Displays::new(vec![primary, secondary]);
        let p = Placement::from_rect("S", r(1920, 0, 1920, 1000), 144, r(2100, 100, 480, 300));
        assert_eq!(p.resolve(&d, false), r(2100, 100, 480, 300));
    }

    #[test]
    fn hit_area_shrinks_when_not_hovered() {
        let rect = r(100, 100, 288, 68);
        assert!(hit(rect, true, 2.0, 100, 100));
        assert!(!hit(rect, false, 2.0, 100, 100));
        assert!(hit(rect, false, 2.0, 106, 106));
        assert!(hit(rect, false, 2.0, 381, 161));
        assert!(!hit(rect, false, 2.0, 385, 165));
    }
}
