//! Branded Retype icons embedded for the Windows tray and menu.
//!
//! Menu item icons are 16x16 monochrome outline SVGs in
//! `crates/retype-windows/assets/icons/` (no fill). They are rasterized at
//! menu-open time for the current light or dark system menu, so they stay
//! visible on both. The tray icon shows the active layout code (`EN`,
//! `RU`, ...) in a small bitmap font, rendered at 16 or 32 px depending on
//! `SM_CXSMICON` and colored for the current taskbar theme; it is faded while
//! automatic switching is off.

use std::ffi::c_void;
use std::ptr;

use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetSysColor, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, COLOR_MENUTEXT, DIB_RGB_COLORS, HBITMAP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON,
};

/// A menu item's branded icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuIcon {
    ToggleOn,
    ToggleOff,
    Undo,
    ConvertLast,
    ConvertClipboard,
    SwitchLayout,
    Search,
    Settings,
    History,
    Diary,
    Reload,
    Restart,
    Admin,
    Update,
    Quit,
}

impl MenuIcon {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 15] = [
        Self::ToggleOn,
        Self::ToggleOff,
        Self::Undo,
        Self::ConvertLast,
        Self::ConvertClipboard,
        Self::SwitchLayout,
        Self::Search,
        Self::Settings,
        Self::History,
        Self::Diary,
        Self::Reload,
        Self::Restart,
        Self::Admin,
        Self::Update,
        Self::Quit,
    ];

    fn svg(self) -> &'static str {
        match self {
            Self::ToggleOn => include_str!("../assets/icons/toggle_on.svg"),
            Self::ToggleOff => include_str!("../assets/icons/toggle_off.svg"),
            Self::Undo => include_str!("../assets/icons/undo.svg"),
            Self::ConvertLast => include_str!("../assets/icons/convert_last.svg"),
            Self::ConvertClipboard => include_str!("../assets/icons/convert_clipboard.svg"),
            Self::SwitchLayout => include_str!("../assets/icons/switch_layout.svg"),
            Self::Search => include_str!("../assets/icons/search.svg"),
            Self::Settings => include_str!("../assets/icons/settings.svg"),
            Self::History => include_str!("../assets/icons/history.svg"),
            Self::Diary => include_str!("../assets/icons/diary.svg"),
            Self::Reload => include_str!("../assets/icons/reload.svg"),
            Self::Restart => include_str!("../assets/icons/restart.svg"),
            Self::Admin => include_str!("../assets/icons/admin.svg"),
            Self::Update => include_str!("../assets/icons/update.svg"),
            Self::Quit => include_str!("../assets/icons/quit.svg"),
        }
    }
}

/// 16x16 monochrome outline bitmap for a menu item, ready for
/// `SetMenuItemBitmaps`.
pub(crate) fn menu_bitmap(icon: MenuIcon, dark_menu: bool) -> Option<HBITMAP> {
    let svg = parse_svg(icon.svg())?;
    let alpha = render_alpha(&svg, 16);
    let color = if dark_menu {
        [255, 255, 255]
    } else {
        // SAFETY: GetSysColor has no pointer arguments and only reads a system
        // color. The menu is a standard Win32 popup menu, so COLOR_MENUTEXT is
        // its text color.
        let colorref = unsafe { GetSysColor(COLOR_MENUTEXT) };
        [
            (colorref & 0xff) as u8,
            ((colorref >> 8) & 0xff) as u8,
            ((colorref >> 16) & 0xff) as u8,
        ]
    };
    color_bitmap(16, 16, &alpha, color)
}

/// Tray icon showing the active layout code, sized to match the system's
/// small icon metric and colored for the current taskbar theme.
///
/// `active` is false while automatic switching is off; the glyphs are then
/// drawn with reduced alpha.
pub(crate) fn tray_icon(label: &str, active: bool) -> Option<HICON> {
    // SAFETY: GetSystemMetrics has no pointer arguments and only reads a
    // system metric.
    let small = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let size = if small <= 16 { 16 } else { 32 };
    let mut alpha = layout_alpha(label, size);
    if !active {
        for value in &mut alpha {
            *value = (*value as f32 * 0.45) as u8;
        }
    }
    let color = if taskbar_uses_light_theme() {
        [0, 0, 0]
    } else {
        [255, 255, 255]
    };
    let color = color_bitmap(size, size, &alpha, color)?;
    let mask = mask_bitmap(size, size, &alpha);
    if mask.is_null() {
        // SAFETY: `color` is owned by this function and was not handed out.
        unsafe {
            DeleteObject(color);
        }
        return None;
    }
    let info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    // SAFETY: `info` references valid bitmaps for the call; the icon copies
    // the bitmap data and the bitmaps are released right after.
    let icon = unsafe { CreateIconIndirect(&info) };
    // SAFETY: CreateIconIndirect has copied the bitmap data and this function
    // still owns both bitmap handles.
    unsafe {
        DeleteObject(mask);
        DeleteObject(color);
    }
    (!icon.is_null()).then_some(icon)
}

const GLYPH_WIDTH: usize = 5;
const GLYPH_HEIGHT: usize = 7;

/// Rasterize a two-letter layout code with the bitmap font.
fn layout_alpha(label: &str, size: u32) -> Vec<u8> {
    let code: Vec<char> = label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(2)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let code = if code.is_empty() {
        vec!['R', 'T']
    } else {
        code
    };
    let scale = if size <= 16 { 1usize } else { 2usize };
    let gap = if size <= 16 { 1usize } else { 2usize };
    let glyph_width = GLYPH_WIDTH * scale;
    let glyph_height = GLYPH_HEIGHT * scale;
    let text_width = code.len() * glyph_width + code.len().saturating_sub(1) * gap;
    let origin_x = (size as usize).saturating_sub(text_width) / 2;
    let origin_y = (size as usize).saturating_sub(glyph_height) / 2;
    let mut alpha = vec![0u8; (size * size) as usize];
    for (index, character) in code.iter().enumerate() {
        let rows = glyph(*character);
        let glyph_x = origin_x + index * (glyph_width + gap);
        for (row, bits) in rows.iter().enumerate() {
            for column in 0..GLYPH_WIDTH {
                if bits & (1 << (GLYPH_WIDTH - 1 - column)) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = glyph_x + column * scale + dx;
                        let y = origin_y + row * scale + dy;
                        if x < size as usize && y < size as usize {
                            alpha[y * size as usize + x] = 255;
                        }
                    }
                }
            }
        }
    }
    alpha
}

/// A minimal 5x7 bitmap font for layout codes.
#[rustfmt::skip]
fn glyph(character: char) -> [u8; GLYPH_HEIGHT] {
    match character.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        _ => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100],
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn registry_dword(subkey: &str, value: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    let subkey = wide(subkey);
    let value = wide(value);
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: both names are NUL-terminated UTF-16 strings, `data` and `size`
    // are valid out parameters with the exact size of the requested DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    (status == 0).then_some(data)
}

fn taskbar_uses_light_theme() -> bool {
    registry_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "SystemUsesLightTheme",
    )
    .is_some_and(|value| value != 0)
}

/// Whether Windows is configured to use the dark app theme (which also
/// controls native popup menus). Missing values fall back to light, matching
/// the desktop settings window.
pub(crate) fn system_uses_dark_theme() -> bool {
    registry_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "AppsUseLightTheme",
    )
    .is_some_and(|value| value == 0)
}

#[derive(Clone, Copy, Debug)]
struct Segment {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
}

struct SvgIcon {
    view_size: f32,
    stroke_width: f32,
    segments: Vec<Segment>,
}

fn svg_attr<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn attr_f32(tag: &str, name: &str) -> Option<f32> {
    svg_attr(tag, name)?.trim().parse().ok()
}

fn parse_svg(data: &str) -> Option<SvgIcon> {
    let view_size = svg_attr(data, "viewBox")
        .map(|view| {
            let numbers: Vec<f32> = view
                .split([' ', ',', '\t'])
                .filter(|part| !part.is_empty())
                .filter_map(|part| part.parse().ok())
                .collect();
            if numbers.len() == 4 {
                numbers[2].max(1.0)
            } else {
                16.0
            }
        })
        .unwrap_or(16.0);
    let stroke_width = attr_f32(data, "stroke-width").unwrap_or(1.4);
    let mut segments = Vec::new();
    let mut position = 0usize;
    while let Some(open_rel) = data[position..].find('<') {
        let open = position + open_rel;
        let Some(close_rel) = data[open..].find('>') else {
            break;
        };
        let tag = &data[open + 1..open + close_rel];
        let name = tag.split_whitespace().next().unwrap_or("");
        match name {
            "path" => {
                if let Some(d) = svg_attr(tag, "d") {
                    parse_path(d, &mut segments);
                }
            }
            "circle" => {
                if let (Some(cx), Some(cy), Some(r)) =
                    (attr_f32(tag, "cx"), attr_f32(tag, "cy"), attr_f32(tag, "r"))
                {
                    add_circle(&mut segments, cx, cy, r);
                }
            }
            "line" => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                    attr_f32(tag, "x1"),
                    attr_f32(tag, "y1"),
                    attr_f32(tag, "x2"),
                    attr_f32(tag, "y2"),
                ) {
                    segments.push(Segment { x1, y1, x2, y2 });
                }
            }
            _ => {}
        }
        position = open + close_rel + 1;
    }
    (!segments.is_empty()).then_some(SvgIcon {
        view_size,
        stroke_width,
        segments,
    })
}

fn add_circle(segments: &mut Vec<Segment>, cx: f32, cy: f32, r: f32) {
    let steps = ((r * 8.0).ceil() as usize).max(16);
    let mut previous = (cx + r, cy);
    for step in 1..=steps {
        let angle = std::f32::consts::TAU * step as f32 / steps as f32;
        let next = (cx + r * angle.cos(), cy + r * angle.sin());
        segments.push(Segment {
            x1: previous.0,
            y1: previous.1,
            x2: next.0,
            y2: next.1,
        });
        previous = next;
    }
}

#[derive(Clone, Copy, Debug)]
enum PathToken {
    Command(char),
    Number(f32),
}

fn tokenize_path(d: &str) -> Vec<PathToken> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = d.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let c = chars[index];
        if c.is_ascii_alphabetic() {
            tokens.push(PathToken::Command(c));
            index += 1;
        } else if c.is_whitespace() || c == ',' {
            index += 1;
        } else {
            let start = index;
            if c == '-' || c == '+' {
                index += 1;
            }
            while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '.') {
                index += 1;
            }
            let text: String = chars[start..index].iter().collect();
            if let Ok(value) = text.parse::<f32>() {
                tokens.push(PathToken::Number(value));
            }
        }
    }
    tokens
}

fn parse_path(d: &str, segments: &mut Vec<Segment>) {
    let tokens = tokenize_path(d);
    let mut index = 0usize;
    let mut command = 'M';
    let mut current = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);

    fn take(tokens: &[PathToken], index: &mut usize) -> Option<f32> {
        match tokens.get(*index) {
            Some(PathToken::Number(value)) => {
                *index += 1;
                Some(*value)
            }
            _ => None,
        }
    }

    while index < tokens.len() {
        if let PathToken::Command(next) = tokens[index] {
            command = next;
            index += 1;
            if matches!(command, 'Z' | 'z') {
                if current != start {
                    segments.push(Segment {
                        x1: current.0,
                        y1: current.1,
                        x2: start.0,
                        y2: start.1,
                    });
                }
                current = start;
            }
            continue;
        }
        match command {
            'M' => {
                let (Some(x), Some(y)) = (take(&tokens, &mut index), take(&tokens, &mut index))
                else {
                    break;
                };
                current = (x, y);
                start = current;
                command = 'L';
            }
            'L' => {
                let (Some(x), Some(y)) = (take(&tokens, &mut index), take(&tokens, &mut index))
                else {
                    break;
                };
                segments.push(Segment {
                    x1: current.0,
                    y1: current.1,
                    x2: x,
                    y2: y,
                });
                current = (x, y);
            }
            'H' => {
                let Some(x) = take(&tokens, &mut index) else {
                    break;
                };
                segments.push(Segment {
                    x1: current.0,
                    y1: current.1,
                    x2: x,
                    y2: current.1,
                });
                current = (x, current.1);
            }
            'V' => {
                let Some(y) = take(&tokens, &mut index) else {
                    break;
                };
                segments.push(Segment {
                    x1: current.0,
                    y1: current.1,
                    x2: current.0,
                    y2: y,
                });
                current = (current.0, y);
            }
            'C' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                ) else {
                    break;
                };
                let p0 = current;
                let mut previous = p0;
                for step in 1..=8 {
                    let t = step as f32 / 8.0;
                    let mt = 1.0 - t;
                    let px = mt * mt * mt * p0.0
                        + 3.0 * mt * mt * t * x1
                        + 3.0 * mt * t * t * x2
                        + t * t * t * x;
                    let py = mt * mt * mt * p0.1
                        + 3.0 * mt * mt * t * y1
                        + 3.0 * mt * t * t * y2
                        + t * t * t * y;
                    segments.push(Segment {
                        x1: previous.0,
                        y1: previous.1,
                        x2: px,
                        y2: py,
                    });
                    previous = (px, py);
                }
                current = (x, y);
            }
            'Q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                ) else {
                    break;
                };
                let p0 = current;
                let mut previous = p0;
                for step in 1..=8 {
                    let t = step as f32 / 8.0;
                    let mt = 1.0 - t;
                    let px = mt * mt * p0.0 + 2.0 * mt * t * x1 + t * t * x;
                    let py = mt * mt * p0.1 + 2.0 * mt * t * y1 + t * t * y;
                    segments.push(Segment {
                        x1: previous.0,
                        y1: previous.1,
                        x2: px,
                        y2: py,
                    });
                    previous = (px, py);
                }
                current = (x, y);
            }
            'A' => {
                let [Some(rx), Some(ry), Some(_rotation), Some(large), Some(sweep), Some(x), Some(y)] = [
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                    take(&tokens, &mut index),
                ] else {
                    break;
                };
                let radius = ((rx + ry) * 0.5).max(0.0);
                add_arc(
                    segments,
                    current,
                    (x, y),
                    radius,
                    large != 0.0,
                    sweep != 0.0,
                );
                current = (x, y);
            }
            _ => {
                // Unknown command: skip one token to avoid an infinite loop.
                index += 1;
            }
        }
    }
}

fn add_arc(
    segments: &mut Vec<Segment>,
    start: (f32, f32),
    end: (f32, f32),
    radius: f32,
    large_arc: bool,
    sweep: bool,
) {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let distance = (dx * dx + dy * dy).sqrt();
    if distance < 1e-4 || radius < 1e-4 {
        segments.push(Segment {
            x1: start.0,
            y1: start.1,
            x2: end.0,
            y2: end.1,
        });
        return;
    }
    let radius = radius.max(distance / 2.0);
    let mx = (start.0 + end.0) / 2.0;
    let my = (start.1 + end.1) / 2.0;
    let h = ((radius * radius - (distance / 2.0) * (distance / 2.0)).max(0.0)).sqrt();
    let ux = -dy / distance;
    let uy = dx / distance;
    let candidates = [(mx + ux * h, my + uy * h), (mx - ux * h, my - uy * h)];
    for center in candidates {
        let a1 = (start.1 - center.1).atan2(start.0 - center.0);
        let a2 = (end.1 - center.1).atan2(end.0 - center.0);
        let mut delta = a2 - a1;
        if sweep {
            while delta <= 0.0 {
                delta += std::f32::consts::TAU;
            }
        } else {
            while delta >= 0.0 {
                delta -= std::f32::consts::TAU;
            }
        }
        if (delta.abs() > std::f32::consts::PI) == large_arc {
            let steps = ((delta.abs() * radius).ceil() as usize).max(8);
            let mut previous = start;
            for step in 1..=steps {
                let angle = a1 + delta * step as f32 / steps as f32;
                let point = (
                    center.0 + radius * angle.cos(),
                    center.1 + radius * angle.sin(),
                );
                segments.push(Segment {
                    x1: previous.0,
                    y1: previous.1,
                    x2: point.0,
                    y2: point.1,
                });
                previous = point;
            }
            return;
        }
    }
    segments.push(Segment {
        x1: start.0,
        y1: start.1,
        x2: end.0,
        y2: end.1,
    });
}

const SUPERSAMPLE: u32 = 4;

fn render_alpha(icon: &SvgIcon, size: u32) -> Vec<u8> {
    let scale = size as f32 / icon.view_size;
    let half = icon.stroke_width * 0.5;
    let half_sq = half * half;
    let mut alpha = vec![0u8; (size * size) as usize];
    let total = SUPERSAMPLE * SUPERSAMPLE;
    for y in 0..size {
        for x in 0..size {
            let mut hits = 0u32;
            for sy in 0..SUPERSAMPLE {
                for sx in 0..SUPERSAMPLE {
                    let px = (x as f32 + (sx as f32 + 0.5) / SUPERSAMPLE as f32) / scale;
                    let py = (y as f32 + (sy as f32 + 0.5) / SUPERSAMPLE as f32) / scale;
                    if distance_sq(px, py, &icon.segments) <= half_sq {
                        hits += 1;
                    }
                }
            }
            alpha[(y * size + x) as usize] = ((hits * 255) / total) as u8;
        }
    }
    alpha
}

fn distance_sq(x: f32, y: f32, segments: &[Segment]) -> f32 {
    let mut best = f32::INFINITY;
    for segment in segments {
        let dx = segment.x2 - segment.x1;
        let dy = segment.y2 - segment.y1;
        let len_sq = dx * dx + dy * dy;
        let t = if len_sq > 0.0 {
            ((x - segment.x1) * dx + (y - segment.y1) * dy) / len_sq
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let cx = segment.x1 + t * dx;
        let cy = segment.y1 + t * dy;
        let d = (x - cx) * (x - cx) + (y - cy) * (y - cy);
        if d < best {
            best = d;
        }
    }
    best
}

/// Create a 32bpp top-down DIB with premultiplied BGRA pixels.
fn color_bitmap(width: u32, height: u32, alpha: &[u8], color: [u8; 3]) -> Option<HBITMAP> {
    let header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
        },
        bmiColors: [Default::default()],
    };
    let mut bits: *mut c_void = ptr::null_mut();
    // SAFETY: `header` is a valid BITMAPINFO, `bits` is a valid out pointer,
    // and the returned bitmap is checked before use.
    let bitmap = unsafe {
        CreateDIBSection(
            ptr::null_mut(),
            &header,
            DIB_RGB_COLORS,
            &mut bits,
            ptr::null_mut(),
            0,
        )
    };
    if bitmap.is_null() || bits.is_null() {
        if !bitmap.is_null() {
            // SAFETY: the bitmap was just created and is not used elsewhere.
            unsafe {
                DeleteObject(bitmap);
            }
        }
        return None;
    }
    let byte_len = (width * height * 4) as usize;
    // SAFETY: CreateDIBSection returned a buffer of width*height*4 writable
    // bytes and `alpha` has one entry per pixel.
    let destination = unsafe { std::slice::from_raw_parts_mut(bits as *mut u8, byte_len) };
    for (&a, out) in alpha
        .iter()
        .zip(destination.as_chunks_mut::<4>().0.iter_mut())
    {
        let value = a as u32;
        out[0] = (color[2] as u32 * value / 255) as u8;
        out[1] = (color[1] as u32 * value / 255) as u8;
        out[2] = (color[0] as u32 * value / 255) as u8;
        out[3] = a;
    }
    Some(bitmap)
}

/// Monochrome AND mask for a color icon: 1 where the pixel is fully transparent.
fn mask_bitmap(width: u32, height: u32, alpha: &[u8]) -> HBITMAP {
    let stride = width.div_ceil(32) * 4;
    let mut bits = vec![0u8; (stride * height) as usize];
    for y in 0..height {
        for x in 0..width {
            if alpha[(y * width + x) as usize] == 0 {
                bits[(y * stride + x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
    }
    // SAFETY: the dimensions are small and `bits` holds at least one row of
    // 1bpp data; CreateBitmap copies the bits before returning.
    unsafe {
        CreateBitmap(
            width as i32,
            height as i32,
            1,
            1,
            bits.as_ptr() as *const c_void,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::{GetObjectW, BITMAP};
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

    #[test]
    fn every_menu_icon_svg_renders_as_a_16x16_bitmap() {
        for icon in MenuIcon::ALL {
            let svg = parse_svg(icon.svg()).unwrap_or_else(|| panic!("parse {icon:?}"));
            assert_eq!(svg.view_size, 16.0, "{icon:?}");
            let alpha = render_alpha(&svg, 16);
            assert!(
                alpha.iter().any(|&value| value > 0),
                "{icon:?} rendered empty"
            );
            for dark_menu in [false, true] {
                let bitmap = menu_bitmap(icon, dark_menu)
                    .unwrap_or_else(|| panic!("bitmap {icon:?} dark={dark_menu}"));
                // SAFETY: BITMAP is a plain C struct that is safe to zero.
                let mut info: BITMAP = unsafe { std::mem::zeroed() };
                // SAFETY: `info` is a valid local buffer of the size passed and
                // `bitmap` is a live HBITMAP created above.
                let ok = unsafe {
                    GetObjectW(
                        bitmap,
                        std::mem::size_of::<BITMAP>() as i32,
                        &mut info as *mut _ as *mut c_void,
                    )
                };
                assert_ne!(ok, 0, "GetObjectW failed for {icon:?}");
                assert_eq!((info.bmWidth, info.bmHeight), (16, 16), "{icon:?}");
                // SAFETY: the bitmap is owned by this test and is not used again.
                unsafe {
                    DeleteObject(bitmap);
                }
            }
        }
    }

    #[test]
    fn layout_icons_render_at_both_sizes() {
        for label in ["EN", "RU", "UK", "RT"] {
            for size in [16u32, 32] {
                let alpha = layout_alpha(label, size);
                assert!(
                    alpha.iter().any(|&value| value > 0),
                    "{label} rendered empty at {size}"
                );
            }
        }
        let active = tray_icon("EN", true).expect("active tray icon");
        let paused = tray_icon("RU", false).expect("paused tray icon");
        assert!(!active.is_null());
        assert!(!paused.is_null());
        // SAFETY: both icons are owned by this test and are not used again.
        unsafe {
            DestroyIcon(active);
            DestroyIcon(paused);
        }
    }

    #[test]
    fn paused_layout_is_faded() {
        let active = layout_alpha("EN", 32);
        let mut paused = active.clone();
        for value in &mut paused {
            *value = (*value as f32 * 0.45) as u8;
        }
        assert!(active.contains(&255));
        assert!(paused.iter().any(|&value| value > 0));
        assert!(paused.iter().all(|&value| value < 255));
    }

    #[test]
    fn parser_handles_arc_paths() {
        let svg = parse_svg(
            "<svg viewBox=\"0 0 16 16\" stroke-width=\"1.4\"><path d=\"M3 8 A5 5 0 0 1 13 8\"/></svg>",
        )
        .expect("parse arc");
        assert!(svg.segments.len() >= 8);
        assert_eq!(svg.view_size, 16.0);
        assert_eq!(svg.stroke_width, 1.4);
    }
}
