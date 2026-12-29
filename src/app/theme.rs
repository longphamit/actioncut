//! Colors, corners and spacing of the window, taken from the logo: warm yellow on dark tiles.

use eframe::egui::{self, Align, Button, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Shadow, Stroke, vec2};

pub const YELLOW: Color32 = Color32::from_rgb(255, 200, 60);
/// Behind the panels.
pub const BASE: Color32 = Color32::from_rgb(14, 15, 20);
pub const PANEL: Color32 = Color32::from_rgb(25, 27, 34);
/// Behind a small picture on a panel.
pub const CARD: Color32 = Color32::from_rgb(34, 36, 46);
const TEXT: Color32 = Color32::from_rgb(218, 221, 230);

pub fn apply(s: &mut egui::Style) {
    s.spacing.item_spacing = vec2(8.0, 7.0);
    s.spacing.button_padding = vec2(9.0, 5.0);
    s.spacing.slider_width = 130.0;
    let v = &mut s.visuals;
    v.panel_fill = PANEL;
    v.window_fill = Color32::from_rgb(31, 33, 42);
    v.window_stroke = Stroke::new(1.0, Color32::from_rgb(62, 66, 82));
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) };
    v.extreme_bg_color = Color32::from_rgb(16, 17, 22);
    v.faint_bg_color = Color32::from_rgb(32, 34, 43);
    v.selection.bg_fill = Color32::from_rgb(134, 92, 22);
    v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(255, 240, 210));
    v.hyperlink_color = YELLOW;
    v.slider_trailing_fill = true;
    // Grey, yet readable on a small laptop screen.
    v.disabled_alpha = 0.62;
    let w = &mut v.widgets;
    let round = CornerRadius::same(7);
    for (state, fill, line, text) in [
        (&mut w.noninteractive, PANEL, Color32::from_rgb(48, 51, 64), TEXT),
        (&mut w.inactive, Color32::from_rgb(46, 49, 61), Color32::from_rgb(60, 64, 79), TEXT),
        (&mut w.hovered, Color32::from_rgb(60, 64, 80), Color32::from_rgb(196, 154, 52), Color32::WHITE),
        (&mut w.active, Color32::from_rgb(82, 68, 36), YELLOW, Color32::WHITE),
        (&mut w.open, Color32::from_rgb(52, 55, 69), Color32::from_rgb(90, 95, 116), TEXT),
    ] {
        (state.bg_fill, state.weak_bg_fill) = (fill, fill);
        state.bg_stroke = Stroke::new(1.0, line);
        state.fg_stroke = Stroke::new(1.0, text);
        state.corner_radius = round;
    }
}

/// A panel as a rounded tile with a little air around it.
pub fn tile() -> Frame {
    Frame::NONE.fill(PANEL).corner_radius(10.0).inner_margin(Margin::symmetric(10, 6)).outer_margin(Margin::same(3))
}

/// A cross that closes something.
pub fn cross(ui: &mut egui::Ui) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let look = ui.style().interact(&r);
    if r.hovered() {
        ui.painter().rect_filled(rect, 7.0, look.bg_fill);
    }
    let (c, line) = (rect.shrink(8.0), Stroke::new(1.8, look.fg_stroke.color));
    ui.painter().line_segment([c.left_top(), c.right_bottom()], line);
    ui.painter().line_segment([c.right_top(), c.left_bottom()], line);
    r.on_hover_text("Đóng").clicked()
}

/// The top of a dialog, with a cross in its corner. True when that is clicked.
pub fn title(ui: &mut egui::Ui, text: &str) -> bool {
    ui.horizontal(|ui| {
        ui.heading(text);
        ui.with_layout(Layout::right_to_left(Align::Center), cross).inner
    })
    .inner
}

/// The button for the most important step on a screen.
pub fn main_button(text: &str) -> Button<'static> {
    Button::new(RichText::new(text).strong().color(Color32::from_rgb(32, 24, 6))).fill(YELLOW)
}
