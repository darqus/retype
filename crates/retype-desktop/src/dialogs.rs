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

/// Apply the common Retype visual theme (dark, readable sizes and spacing).
pub fn apply_style(ctx: &egui::Context) {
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

/// A prominent action button (accent fill, comfortable minimum width).
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let accent = ui.visuals().selection.bg_fill;
    ui.add(
        egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
            .fill(accent)
            .min_size(egui::vec2(100.0, 30.0)),
    )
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
