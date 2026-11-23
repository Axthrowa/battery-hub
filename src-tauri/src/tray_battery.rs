//! Small, live battery icon for the Windows taskbar and notification area.
// Copyright (c) 2026 AxthrowA. All rights reserved.
//
// Layout: a dark rounded tile so the number reads on any taskbar, digits
// across the top, and a level bar along the bottom. While charging, the bar
// shortens and a bolt sits at its right end.
//
// The icon is drawn at the size the shell shows it (16 px at 100% scaling,
// 20, 24, 32 above that) rather than drawn at 32 and left to Windows to
// shrink: halving a 3-pixel stroke blurs the digits into a smudge, which is
// exactly what the small-size notes in scripts/make-icons.py warn about.

use crate::devices::DeviceSnapshot;

pub fn any_charging(snapshot: &DeviceSnapshot) -> bool {
    snapshot
        .devices
        .iter()
        .any(|device| device.ok && device.charging && !device.full)
}

/// Below this many points above its own warning level, a device turns the
/// tray number amber: the approach to the line rather than a mid charge.
const NEAR_LOW_MARGIN: u8 = 20;

/// What the tray shows: the lowest level of any device, coloured by the most
/// urgent device — red when any is below its own warning level, amber when
/// any is closing in on it. The number alone would miss a mouse at 18% (its
/// line is 20) beside a headset at 12% (its line is 10).
pub fn tray_tone(snapshot: &DeviceSnapshot) -> Option<(u8, Tone)> {
    let levels: Vec<(u8, u8)> = snapshot
        .online
        .iter()
        .filter(|device| !device.unverified)
        .filter_map(|device| Some((device.percent?, device.low_threshold.unwrap_or(20))))
        .collect();
    let lowest = levels.iter().map(|(percent, _)| *percent).min()?;
    Some((lowest, tone_among(lowest, &levels)))
}

/// One device's own icon: the same colours as the app icon, for it alone.
pub fn device_tone(percent: u8, low_line: u8) -> Tone {
    tone_among(percent, &[(percent, low_line)])
}

fn tone_among(lowest: u8, levels: &[(u8, u8)]) -> Tone {
    if lowest >= 100 {
        Tone::Full
    } else if levels.iter().any(|(percent, line)| percent < line) {
        Tone::Low
    } else if levels.iter().any(|(percent, line)| *percent < line.saturating_add(NEAR_LOW_MARGIN)) {
        Tone::NearLow
    } else {
        Tone::Steady
    }
}

pub fn lowest_percent(snapshot: &DeviceSnapshot) -> Option<u8> {
    snapshot
        .online
        .iter()
        .filter(|device| !device.unverified)
        .filter_map(|device| device.percent)
        .min()
}

/// How the tray number should read. Full is only a completed gauge; the
/// yellow band is the approach to the low-battery line, not a mid charge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Low,
    NearLow,
    Steady,
    Full,
}

/// The tone by level alone, for a level with no device behind it (tests).
#[cfg(test)]
fn tone(percent: u8) -> Tone {
    if percent >= 100 {
        Tone::Full
    } else if percent < 20 {
        Tone::Low
    } else if percent < 40 {
        Tone::NearLow
    } else {
        Tone::Steady
    }
}

/// Pixel layout for one icon size: where the digits go and how big their
/// strokes are, where the bar sits, and whether glyphs get a black outline
/// (only where there is room for it).
#[derive(Clone, Copy, Debug)]
struct Layout {
    size: isize,
    /// Horizontal stroke and gap for two digits, then for three ("100").
    two: (isize, isize),
    three: (isize, isize),
    scale_y: isize,
    digits_y: isize,
    bar: (isize, isize, isize),
    outline: bool,
}

/// The sizes the notification area asks for, from 100% to 200% scaling.
pub const SIZES: [u32; 4] = [16, 20, 24, 32];

fn layout(size: u32) -> Layout {
    match size {
        16 => Layout { size: 16, two: (2, 1), three: (1, 1), scale_y: 1, digits_y: 2, bar: (1, 12, 3), outline: false },
        20 => Layout { size: 20, two: (2, 2), three: (1, 2), scale_y: 2, digits_y: 1, bar: (1, 16, 3), outline: false },
        24 => Layout { size: 24, two: (3, 2), three: (2, 1), scale_y: 2, digits_y: 2, bar: (2, 19, 4), outline: true },
        _ => Layout { size: 32, two: (4, 2), three: (3, 1), scale_y: 3, digits_y: 1, bar: (2, 25, 5), outline: true },
    }
}

/// The small-icon size Windows uses right now, rounded to one drawn here.
pub fn shell_icon_size() -> u32 {
    #[cfg(windows)]
    let wanted = {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
        // SAFETY: no preconditions.
        u32::try_from(unsafe { GetSystemMetrics(SM_CXSMICON) }).unwrap_or(32)
    };
    #[cfg(not(windows))]
    let wanted = 32;
    SIZES.into_iter().find(|size| *size >= wanted).unwrap_or(32)
}

fn ink(tone: Tone) -> [u8; 4] {
    match tone {
        Tone::Low => [255, 84, 96, 255],
        Tone::NearLow => [255, 196, 64, 255],
        Tone::Full => [64, 214, 132, 255],
        Tone::Steady => [255, 255, 255, 255],
    }
}

/// Level bar colour: white digits stay neutral, but the bar keeps a hue.
fn bar_ink(tone: Tone) -> [u8; 4] {
    match tone {
        Tone::Steady => [96, 196, 255, 255],
        other => ink(other),
    }
}

const TILE: [u8; 4] = [18, 23, 32, 255];
const OUTLINE: [u8; 4] = [0, 0, 0, 255];
const TRACK: [u8; 4] = [58, 68, 84, 255];
const BOLT: [u8; 4] = [255, 214, 51, 255];

fn digit_rows(digit: char) -> [u8; 7] {
    match digit {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b001, 0b111, 0b100, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b001, 0b111, 0b001, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b101, 0b111, 0b001, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b100, 0b111, 0b001, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b100, 0b111, 0b101, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b010, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b101, 0b111, 0b101, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b101, 0b111, 0b001, 0b001, 0b111],
        _ => [0; 7],
    }
}

const BOLT_ROWS: [u8; 8] = [
    0b0000_1110,
    0b0001_1100,
    0b0011_1000,
    0b0111_1110,
    0b0001_1100,
    0b0011_1000,
    0b0011_0000,
    0b0010_0000,
];

/// A square RGBA canvas of one icon size.
struct Canvas {
    size: isize,
    rgba: Vec<u8>,
}

impl Canvas {
    fn new(size: isize) -> Self {
        Self { size, rgba: vec![0; (size * size * 4) as usize] }
    }
}

/// The bolt for small icons, beside the bar: an 8-pixel one would sit on the digits.
const MINI_BOLT_ROWS: [u8; 5] = [0b011, 0b110, 0b111, 0b011, 0b110];

fn pixel(canvas: &mut Canvas, x: isize, y: isize, color: [u8; 4]) {
    let size = canvas.size;
    if (0..size).contains(&x) && (0..size).contains(&y) {
        let index = ((y * size + x) * 4) as usize;
        canvas.rgba[index..index + 4].copy_from_slice(&color);
    }
}

fn rect(canvas: &mut Canvas, x: isize, y: isize, width: isize, height: isize, color: [u8; 4]) {
    for row in y..y + height {
        for column in x..x + width {
            pixel(canvas, column, row, color);
        }
    }
}

/// Dark rounded square behind everything, so light and dark taskbars both
/// give the digits full contrast.
fn tile(canvas: &mut Canvas) {
    let last = canvas.size - 1;
    rect(canvas, 0, 0, canvas.size, canvas.size, TILE);
    for (x, y) in [(0, 0), (1, 0), (0, 1)] {
        for (px, py) in [(x, y), (last - x, y), (x, last - y), (last - x, last - y)] {
            pixel(canvas, px, py, [0; 4]);
        }
    }
}

/// Paints a bitmap glyph; `outline` first grows it by one pixel in black.
fn blit(
    canvas: &mut Canvas,
    rows: &[u8],
    width: isize,
    origin: (isize, isize),
    scale: (isize, isize),
    color: [u8; 4],
    outline: bool,
) {
    for (row, bits) in rows.iter().enumerate() {
        for column in 0..width {
            if bits & (1 << (width - 1 - column)) == 0 {
                continue;
            }
            let x = origin.0 + column * scale.0;
            let y = origin.1 + row as isize * scale.1;
            if outline {
                rect(canvas, x - 1, y - 1, scale.0 + 2, scale.1 + 2, OUTLINE);
            } else {
                rect(canvas, x, y, scale.0, scale.1, color);
            }
        }
    }
}

fn paint_digits(canvas: &mut Canvas, layout: Layout, percent: u8, color: [u8; 4]) {
    let digits = percent.to_string();
    // Two digits get extra-wide strokes; "100" narrows to fit the tile.
    let (scale_x, gap) = if digits.len() >= 3 { layout.three } else { layout.two };
    let glyph = 3 * scale_x;
    let text_width = digits.len() as isize * glyph + (digits.len() as isize - 1) * gap;
    let start_x = (layout.size - text_width) / 2;
    let passes: &[bool] = if layout.outline { &[true, false] } else { &[false] };

    for &outline in passes {
        for (index, digit) in digits.chars().enumerate() {
            let origin_x = start_x + index as isize * (glyph + gap);
            blit(
                canvas,
                &digit_rows(digit),
                3,
                (origin_x, layout.digits_y),
                (scale_x, layout.scale_y),
                color,
                outline,
            );
        }
    }
}

fn paint_bar(canvas: &mut Canvas, layout: Layout, percent: u8, charging: bool, color: [u8; 4]) {
    let (x, y, height) = layout.bar;
    let full_width = layout.size - 2 * x;
    // Room for the bolt at the right end while charging.
    let width = if charging { full_width - layout.size / 4 } else { full_width };
    rect(canvas, x, y, width, height, TRACK);
    let fill = (width * percent as isize / 100).max(if percent > 0 { 2 } else { 0 });
    rect(canvas, x, y, fill, height, color);
}

pub fn charging_icon_rgba(size: u32) -> Vec<u8> {
    let layout = layout(size);
    let mut canvas = Canvas::new(layout.size);
    tile(&mut canvas);
    let scale = (layout.size / 10).max(1);
    let offset = (layout.size - 8 * scale) / 2;
    blit(&mut canvas, &BOLT_ROWS, 8, (offset, offset), (scale, scale), BOLT, false);
    canvas.rgba
}

pub fn charging_icon(size: u32) -> tauri::image::Image<'static> {
    let size = layout(size).size as u32;
    tauri::image::Image::new_owned(charging_icon_rgba(size), size, size)
}

pub fn icon_rgba(percent: u8, tone: Tone, charging: bool, size: u32) -> Vec<u8> {
    let percent = percent.min(100);
    let layout = layout(size);
    let mut canvas = Canvas::new(layout.size);
    tile(&mut canvas);
    paint_digits(&mut canvas, layout, percent, ink(tone));
    paint_bar(&mut canvas, layout, percent, charging, bar_ink(tone));
    if charging {
        let (_, bar_y, bar_height) = layout.bar;
        if layout.size >= 32 {
            blit(&mut canvas, &BOLT_ROWS, 8, (23, bar_y - 1), (1, 1), BOLT, false);
        } else {
            let x = layout.size - 2 - 3;
            let y = (bar_y + bar_height - 5).min(layout.size - 6);
            blit(&mut canvas, &MINI_BOLT_ROWS, 3, (x, y), (1, 1), BOLT, false);
        }
    }
    canvas.rgba
}

pub fn icon(percent: u8, tone: Tone, charging: bool, size: u32) -> tauri::image::Image<'static> {
    let size = layout(size).size as u32;
    tauri::image::Image::new_owned(icon_rgba(percent, tone, charging, size), size, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(rgba: &[u8], color: [u8; 4]) -> usize {
        rgba.chunks(4).filter(|pixel| *pixel == color).count()
    }

    fn at32(percent: u8, charging: bool) -> Vec<u8> {
        icon_rgba(percent, tone(percent), charging, 32)
    }

    #[test]
    fn low_near_and_full_use_distinct_number_colors() {
        let low = at32(12, false);
        let near = at32(32, false);
        let steady = at32(70, false);
        let full = at32(100, false);
        assert!(count(&low, ink(Tone::Low)) > 40);
        assert!(count(&near, ink(Tone::NearLow)) > 40);
        assert!(count(&steady, ink(Tone::Steady)) > 40);
        assert!(count(&full, ink(Tone::Full)) > 20);
        assert_eq!(count(&low, ink(Tone::Full)), 0);
        assert_eq!(count(&full, ink(Tone::Low)), 0);
        assert_eq!(count(&near, ink(Tone::Low)), 0);
    }

    #[test]
    fn charging_icon_uses_the_bolt_color() {
        for size in SIZES {
            let icon = charging_icon_rgba(size);
            assert_eq!(icon.len(), (size * size * 4) as usize);
            assert!(count(&icon, BOLT) > 15, "{size}");
        }
    }

    #[test]
    fn charging_keeps_the_percent_and_adds_a_bolt() {
        let plain = at32(55, false);
        let charging = at32(55, true);
        assert_eq!(count(&plain, BOLT), 0);
        assert!(count(&charging, BOLT) > 10);
        assert!(count(&charging, ink(Tone::Steady)) > 40);
    }

    /// The columns a colour occupies, for checking digits stay apart.
    fn columns(rgba: &[u8], size: usize, color: [u8; 4]) -> Vec<bool> {
        (0..size)
            .map(|x| (0..size).any(|y| rgba[(y * size + x) * 4..(y * size + x) * 4 + 4] == color))
            .collect()
    }

    /// Every size keeps every number inside the tile, above the bar, with a
    /// clear column between digits: what makes "100" or "88" readable at 16 px.
    #[test]
    fn every_size_draws_legible_separate_digits() {
        for size in SIZES {
            let s = size as usize;
            for percent in [5u8, 47, 88, 100] {
                let rgba = icon_rgba(percent, Tone::Steady, false, size);
                assert_eq!(rgba.len(), s * s * 4);
                let ink = ink(Tone::Steady);
                let lit = columns(&rgba, s, ink);
                // Inside the tile, with a margin on both sides.
                assert!(!lit[0] && !lit[s - 1], "{percent} touches the edge at {size}px");
                // As many separate runs of lit columns as there are digits.
                let runs = lit.windows(2).filter(|w| !w[0] && w[1]).count() + usize::from(lit[0]);
                assert_eq!(runs, percent.to_string().len(), "{percent} at {size}px");
                // No digit pixel inside the bar rows.
                let (_, bar_y, _) = layout(size).bar;
                for y in bar_y as usize..s {
                    for x in 0..s {
                        assert_ne!(&rgba[(y * s + x) * 4..(y * s + x) * 4 + 4], &ink, "{percent} at {size}px");
                    }
                }
            }
        }
    }

    /// `BATTERY_HUB_ICON_DUMP=<dir> cargo test dump_tray_icons -- --ignored`
    /// writes every size and a few levels as PNG, to look at by eye.
    #[test]
    #[ignore]
    fn dump_tray_icons() {
        let dir = std::path::PathBuf::from(std::env::var("BATTERY_HUB_ICON_DUMP").unwrap());
        for size in SIZES {
            for (percent, tone, charging) in [(5, Tone::Low, false), (47, Tone::NearLow, true), (88, Tone::Steady, false), (100, Tone::Full, false)] {
                let rgba = icon_rgba(percent, tone, charging, size);
                let image = image::RgbaImage::from_raw(size, size, rgba).unwrap();
                image.save(dir.join(format!("tray-{size}-{percent}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn the_charging_bolt_never_covers_a_digit() {
        for size in SIZES {
            for percent in [7u8, 47, 77, 100] {
                let plain = icon_rgba(percent, Tone::NearLow, false, size);
                let charging = icon_rgba(percent, Tone::NearLow, true, size);
                let digits = ink(Tone::NearLow);
                // The bar shortens while charging, so compare above the bar only.
                let (_, bar_y, _) = layout(size).bar;
                let above = (bar_y as usize) * size as usize * 4;
                assert_eq!(count(&plain[..above], digits), count(&charging[..above], digits), "{percent} at {size}px");
                assert!(count(&charging, BOLT) >= 8, "{size}px has a bolt");
            }
        }
    }

    #[test]
    fn the_shell_size_is_one_of_the_drawn_ones() {
        assert!(SIZES.contains(&shell_icon_size()));
    }

    fn device(percent: u8, line: u8) -> crate::devices::DeviceReading {
        let mut d = crate::devices::DeviceReading::ok(crate::devices::Brand::new("X"), "x", "2.4 GHz", percent, false);
        d.low_threshold = Some(line);
        d
    }

    fn snapshot(devices: Vec<crate::devices::DeviceReading>) -> DeviceSnapshot {
        let primary = (&device(0, 20)).into();
        DeviceSnapshot {
            devices: devices.clone(),
            online: devices,
            updated_at_ms: 0,
            primary,
        }
    }

    #[test]
    fn the_tray_turns_red_for_any_device_below_its_own_line() {
        // A headset at 12% (line 10) beside a mouse at 18% (line 20): the
        // number is the headset's, the red is the mouse's.
        let both = snapshot(vec![device(12, 10), device(18, 20)]);
        assert_eq!(tray_tone(&both), Some((12, Tone::Low)));
        let fine = snapshot(vec![device(12, 10), device(60, 20)]);
        assert_eq!(tray_tone(&fine), Some((12, Tone::NearLow)));
        let steady = snapshot(vec![device(70, 20)]);
        assert_eq!(tray_tone(&steady), Some((70, Tone::Steady)));
        assert_eq!(tray_tone(&snapshot(vec![device(100, 20)])), Some((100, Tone::Full)));
        assert_eq!(tray_tone(&snapshot(vec![])), None);
    }
}
