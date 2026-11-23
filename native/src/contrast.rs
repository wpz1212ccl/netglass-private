use windows::core::{Error, Result};
use windows::Win32::Foundation::E_FAIL;

use crate::card;
use crate::fx;
use crate::island;
use crate::mode;
use crate::render;
use crate::window;

const BACKGROUNDS: [(u8, u8, u8); 4] = [
    (0x00, 0x00, 0x00),
    (0x1E, 0x1E, 0x1E),
    (0x80, 0x80, 0x80),
    (0xF0, 0xF0, 0xF0),
];

#[derive(Clone, Copy)]
struct Band {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

const TOP: usize = 0;
const MAIN: usize = 1;
const FOOT: usize = 2;
const DETAILS: usize = 3;

const CARD_BANDS: [Band; 4] = [
    Band {
        x0: 22,
        y0: 18,
        x1: 298,
        y1: 34,
    },
    Band {
        x0: 22,
        y0: 56,
        x1: 298,
        y1: 102,
    },
    Band {
        x0: 22,
        y0: 120,
        x1: 298,
        y1: 133,
    },
    Band {
        x0: 22,
        y0: 106,
        x1: 298,
        y1: 190,
    },
];

const ISLAND_BAND: Band = Band {
    x0: 12,
    y0: 4,
    x1: 132,
    y1: 30,
};

#[derive(Clone, Copy)]
struct TextRun {
    ink: card::Ink,
    band: usize,
    large: bool,
}

const CARD_RUNS: [TextRun; 11] = [
    TextRun {
        ink: card::CARD_INK,
        band: TOP,
        large: false,
    },
    TextRun {
        ink: card::CARD_INK_TERTIARY,
        band: TOP,
        large: false,
    },
    TextRun {
        ink: card::CARD_INK,
        band: MAIN,
        large: true,
    },
    TextRun {
        ink: card::CARD_INK_TERTIARY,
        band: MAIN,
        large: false,
    },
    TextRun {
        ink: card::CARD_INK_SECONDARY,
        band: MAIN,
        large: false,
    },
    TextRun {
        ink: card::CARD_INK_SECONDARY,
        band: FOOT,
        large: false,
    },
    TextRun {
        ink: card::CARD_WARN,
        band: FOOT,
        large: false,
    },
    TextRun {
        ink: card::CARD_ERROR,
        band: FOOT,
        large: false,
    },
    TextRun {
        ink: card::CARD_INK_SECONDARY,
        band: DETAILS,
        large: false,
    },
    TextRun {
        ink: card::CARD_WARN,
        band: DETAILS,
        large: false,
    },
    TextRun {
        ink: card::CARD_ERROR,
        band: DETAILS,
        large: false,
    },
];

fn frame() -> render::Frame {
    render::Frame {
        title: "宽带连接".to_string(),
        state: "已连接".to_string(),
        down_value: "2.9".to_string(),
        down_unit: "MB/s".to_string(),
        up_value: "148".to_string(),
        up_unit: "KB/s".to_string(),
        wifi: "已连接".to_string(),
        wifi_ok: true,
        proxy: "Watt 加速中".to_string(),
        proxy_tone: card::Tone::Normal,
        details: card::detail_rows(
            Some(23.0),
            3.0e6,
            Some(1000.0),
            151_552.0,
            ("未启用", card::Tone::Warn),
        ),
        hist: Vec::new(),
        hover: false,
        hover_fx: fx::HoverFx::IDLE,
        active: false,
        dot: render::DotPaint::default(),
        content_alpha: 0.0,
    }
}

fn over_backdrop(pixel: (u8, u8, u8, u8), bg: (u8, u8, u8)) -> (u8, u8, u8) {
    let a = pixel.3 as f32 / 255.0;
    let put = |p: u8, b: u8| (p as f32 + b as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    (put(pixel.2, bg.0), put(pixel.1, bg.1), put(pixel.0, bg.2))
}

fn worst_pixel(surface: &window::Surface, band: &Band, bg: (u8, u8, u8)) -> Option<(u8, u8, u8)> {
    let mut worst: Option<((u8, u8, u8), f32)> = None;
    let mut y = band.y0;
    while y <= band.y1 {
        let mut x = band.x0;
        while x <= band.x1 {
            let px = over_backdrop(surface.bgra_at(x, y), bg);
            let lum = card::relative_luminance(px);
            if worst.map(|(_, w)| lum < w).unwrap_or(true) {
                worst = Some((px, lum));
            }
            x += 2;
        }
        y += 2;
    }
    worst.map(|(px, _)| px)
}

fn expanded_line(bg: (u8, u8, u8)) -> Result<(f32, f32)> {
    let w = mode::CARD_W as i32;
    let h = mode::CARD_H as i32;
    let surface = window::Surface::new(None, w, h)?;
    let renderer = render::Renderer::new(surface.mem_dc, w, h, 1.0)?;
    renderer.set_backdrop(Some(bg));
    renderer.paint(&frame())?;
    let mut bands = [None; CARD_BANDS.len()];
    for (i, band) in CARD_BANDS.iter().enumerate() {
        bands[i] = worst_pixel(&surface, band, bg);
    }
    let mut body = f32::MAX;
    let mut large = f32::MAX;
    for run in CARD_RUNS {
        let Some(px) = bands[run.band] else {
            continue;
        };
        let ratio = run.ink.contrast(px);
        if run.large {
            large = large.min(ratio);
        } else {
            body = body.min(ratio);
        }
    }
    Ok((body, large))
}

fn island_line(bg: (u8, u8, u8)) -> Result<(f32, f32)> {
    let w = mode::ISLAND_W as i32;
    let h = mode::ISLAND_H as i32;
    let surface = window::Surface::new(None, w, h)?;
    let renderer = render::Renderer::new(surface.mem_dc, w, h, 1.0)?;
    let theme = island::IslandTheme::from_backdrop(bg);
    renderer.set_theme(theme);
    renderer.paint_island(&frame())?;
    let Some(px) = worst_pixel(&surface, &ISLAND_BAND, bg) else {
        return Ok((f32::MAX, f32::MAX));
    };
    let palette = theme.palette();
    let opaque = |rgb: (u8, u8, u8)| card::Ink { rgb, alpha: 1.0 };
    let body = opaque(palette.secondary)
        .contrast(px)
        .min(opaque(palette.tertiary).contrast(px));
    Ok((body, opaque(palette.primary).contrast(px)))
}

fn passes(body: f32, large: f32) -> bool {
    body >= card::BODY_FLOOR && large >= card::LARGE_FLOOR
}

fn report(
    mode: &str,
    bg: (u8, u8, u8),
    body: f32,
    large: f32,
    min_body: &mut f32,
    min_large: &mut f32,
) {
    let verdict = if passes(body, large) { "PASS" } else { "FAIL" };
    println!(
        "contrast: mode={mode} bg=#{:02X}{:02X}{:02X} body={body:.2}:1 large={large:.2}:1 {verdict}",
        bg.0, bg.1, bg.2
    );
    *min_body = min_body.min(body);
    *min_large = min_large.min(large);
}

pub fn run() -> Result<()> {
    let mut min_body = f32::MAX;
    let mut min_large = f32::MAX;
    for bg in BACKGROUNDS {
        let (body, large) = expanded_line(bg)?;
        report("expanded", bg, body, large, &mut min_body, &mut min_large);
        let (body, large) = island_line(bg)?;
        report("island", bg, body, large, &mut min_body, &mut min_large);
    }
    println!("contrast-min body={min_body:.2} large={min_large:.2}");
    if !passes(min_body, min_large) {
        return Err(Error::new(
            E_FAIL,
            format!("contrast below floor: body={min_body:.2} large={min_large:.2}"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplied_pixels_composite_over_the_backdrop() {
        assert_eq!(over_backdrop((0, 0, 0, 0), (12, 34, 56)), (12, 34, 56));
        assert_eq!(
            over_backdrop((255, 255, 255, 255), (12, 34, 56)),
            (255, 255, 255)
        );
        assert_eq!(over_backdrop((0, 0, 128, 128), (0, 0, 0)), (128, 0, 0));
    }

    #[test]
    fn every_background_and_mode_clears_the_floors() {
        let mut min_body = f32::MAX;
        let mut min_large = f32::MAX;
        for bg in BACKGROUNDS {
            let (body, large) = expanded_line(bg).expect("expanded render");
            min_body = min_body.min(body);
            min_large = min_large.min(large);
            let (body, large) = island_line(bg).expect("island render");
            min_body = min_body.min(body);
            min_large = min_large.min(large);
        }
        assert!(min_body >= card::BODY_FLOOR, "body={min_body}");
        assert!(min_large >= card::LARGE_FLOOR, "large={min_large}");
    }

    #[test]
    fn floor_check_rejects_a_dim_line() {
        assert!(passes(4.5, 3.0));
        assert!(passes(12.0, 7.4));
        assert!(!passes(4.49, 13.0));
        assert!(!passes(5.0, 2.99));
    }

    #[test]
    fn run_reports_the_min_after_every_row() {
        assert!(run().is_ok());
    }
}
