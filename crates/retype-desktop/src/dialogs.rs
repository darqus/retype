//! Shared graphical helpers for Retype's built-in egui windows.
//!
//! Every dialog and viewer is drawn by Retype itself (eframe/egui); no
//! external dialog program such as `zenity` is spawned.

use eframe::egui;

/// Whether a graphical display is available for windows.
///
/// Without one, winit can fail or hang instead of failing, so callers check
/// first and fall back to terminal output.
pub fn has_display() -> bool {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        return true;
    }
    fn present(key: &str) -> bool {
        std::env::var_os(key).is_some_and(|value| !value.is_empty())
    }
    present("DISPLAY") || present("WAYLAND_DISPLAY")
}

/// Apply the common Retype visual theme, following the Windows system
/// light/dark theme, accent color, and font when available.
pub fn apply_style(ctx: &egui::Context) {
    install_system_font(ctx);
    let appearance = system_appearance();
    let accent = egui::Color32::from_rgb(
        appearance.accent[0],
        appearance.accent[1],
        appearance.accent[2],
    );
    let accent_text = contrast_for(accent);
    let theme = if appearance.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(theme);
    let mut visuals = if appearance.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.selection.bg_fill = accent;
    visuals.selection.stroke = egui::Stroke::new(1.0, accent_text);
    visuals.hyperlink_color = accent;
    visuals.text_cursor.stroke = egui::Stroke::new(2.0, accent);
    let inactive_fill = visuals.widgets.inactive.weak_bg_fill;
    let inactive_text = visuals.widgets.inactive.fg_stroke;
    let hover_tint = if appearance.dark { 0.12 } else { 0.10 };
    let active_tint = if appearance.dark { 0.22 } else { 0.18 };
    let hovered_fill = inactive_fill.lerp_to_gamma(accent, hover_tint);
    let active_fill = inactive_fill.lerp_to_gamma(accent, active_tint);
    visuals.widgets.hovered.weak_bg_fill = hovered_fill;
    visuals.widgets.hovered.bg_fill = hovered_fill;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = inactive_text;
    visuals.widgets.active.weak_bg_fill = active_fill;
    visuals.widgets.active.bg_fill = active_fill;
    visuals.widgets.active.bg_stroke = egui::Stroke::NONE;
    visuals.widgets.active.fg_stroke = inactive_text;
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(4);
    visuals.window_corner_radius = egui::CornerRadius::same(8);
    visuals.menu_corner_radius = egui::CornerRadius::same(8);
    ctx.set_visuals_of(theme, visuals);

    ctx.all_styles_mut(|style| {
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(20.0));
        style
            .text_styles
            .insert(egui::TextStyle::Monospace, egui::FontId::monospace(13.5));
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(13.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.window_margin = egui::Margin::same(14);
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        style.spacing.scroll.bar_width = 10.0;
    });
}

/// Readable text color on top of an accent fill.
fn contrast_for(color: egui::Color32) -> egui::Color32 {
    let [red, green, blue, _] = color.to_array();
    let luminance = 0.299 * f32::from(red) + 0.587 * f32::from(green) + 0.114 * f32::from(blue);
    if luminance > 150.0 {
        egui::Color32::BLACK
    } else {
        egui::Color32::WHITE
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SystemAppearance {
    dark: bool,
    accent: [u8; 3],
}

fn system_appearance() -> SystemAppearance {
    #[cfg(target_os = "windows")]
    {
        let light = windows_dword(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            "AppsUseLightTheme",
        )
        .unwrap_or(1);
        let accent_raw = windows_dword("Software\\Microsoft\\Windows\\DWM", "AccentColor")
            .unwrap_or(0xFFD7_7800);
        // AccentColor is stored as 0xAABBGGRR (COLORREF byte order).
        let accent = [
            (accent_raw & 0xff) as u8,
            ((accent_raw >> 8) & 0xff) as u8,
            ((accent_raw >> 16) & 0xff) as u8,
        ];
        SystemAppearance {
            dark: light == 0,
            accent,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        SystemAppearance {
            dark: true,
            accent: [0, 120, 215],
        }
    }
}

#[cfg(target_os = "windows")]
fn windows_dword(subkey: &str, value: &str) -> Option<u32> {
    use std::ffi::c_void;

    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let subkey = wide(subkey);
    let value = wide(value);
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: both names are NUL-terminated UTF-16 strings, and `data`/`size`
    // are valid out parameters of the expected DWORD size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    (status == 0).then_some(data)
}

fn install_system_font(ctx: &egui::Context) {
    #[cfg(target_os = "windows")]
    {
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "Segoe UI".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "Segoe UI".to_owned());
            ctx.set_fonts(fonts);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = ctx;
    }
}

/// A prominent action button (accent fill, comfortable minimum width).
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let visuals = ui.visuals().clone();
    let accent = visuals.selection.bg_fill;
    let text_color = contrast_for(accent);
    let hover_fill = accent.lerp_to_gamma(egui::Color32::WHITE, 0.12);
    let active_fill = accent.lerp_to_gamma(egui::Color32::BLACK, 0.12);
    ui.scope(|ui| {
        let widgets = &mut ui.style_mut().visuals.widgets;
        widgets.inactive.weak_bg_fill = accent;
        widgets.hovered.weak_bg_fill = hover_fill;
        widgets.hovered.bg_stroke = egui::Stroke::NONE;
        widgets.active.weak_bg_fill = active_fill;
        widgets.active.bg_stroke = egui::Stroke::NONE;
        ui.add(
            egui::Button::new(egui::RichText::new(label).color(text_color))
                .min_size(egui::vec2(100.0, 30.0)),
        )
    })
    .inner
}

/// An ordinary action button with a comfortable minimum width.
pub fn action_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(label).min_size(egui::vec2(100.0, 30.0)))
}

/// Soft card frame for grouping a block of related content.
pub fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(8.0)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// A single-row group of dialog/footer buttons aligned to the right edge.
/// The outer horizontal row keeps the group compact in height instead of
/// letting the inner layout fill the remaining vertical space.
pub fn right_buttons(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_picks_dark_text_on_light_accents() {
        assert_eq!(
            contrast_for(egui::Color32::from_rgb(255, 230, 0)),
            egui::Color32::BLACK
        );
        assert_eq!(
            contrast_for(egui::Color32::from_rgb(0, 120, 215)),
            egui::Color32::WHITE
        );
    }

    #[test]
    fn apply_style_uses_the_system_theme_and_accent() {
        let ctx = egui::Context::default();
        apply_style(&ctx);
        let appearance = system_appearance();
        let accent = egui::Color32::from_rgb(
            appearance.accent[0],
            appearance.accent[1],
            appearance.accent[2],
        );
        let visuals = ctx.global_style().visuals.clone();
        assert_eq!(visuals.dark_mode, appearance.dark);
        assert_eq!(visuals.selection.bg_fill, accent);
        assert_eq!(visuals.widgets.hovered.bg_stroke.width, 0.0);
        assert_eq!(visuals.widgets.active.bg_stroke.width, 0.0);
        assert_ne!(
            visuals.widgets.hovered.weak_bg_fill,
            visuals.widgets.inactive.weak_bg_fill
        );
        assert_ne!(
            visuals.widgets.active.weak_bg_fill,
            visuals.widgets.hovered.weak_bg_fill
        );
        assert_eq!(
            visuals.widgets.active.fg_stroke.color,
            visuals.widgets.inactive.fg_stroke.color
        );
    }
}
