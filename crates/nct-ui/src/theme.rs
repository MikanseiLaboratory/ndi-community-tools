//! Shared palette, spacing, and control styles for the native tools.

use egui::{
    Color32, Context, CornerRadius, CursorIcon, FontFamily, FontId, Margin, Response, RichText,
    Stroke, Style, TextStyle, Theme, Ui, Vec2, Visuals,
};
use nct_core::ThemePreference;

/// Semantic colours shared by every native tool.
///
/// The launcher uses the same neutral surfaces and one accent colour. Keeping
/// the values here means a change to the palette reaches every native window
/// without copying colour literals into each application.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub background: Color32,
    pub panel: Color32,
    pub surface: Color32,
    pub surface_2: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_fill: Color32,
    pub accent_text: Color32,
    pub danger: Color32,
    pub danger_fill: Color32,
    pub danger_text: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub success: Color32,
    pub program: Color32,
    pub preview: Color32,
    pub notice_warning_bg: Color32,
    pub notice_warning_text: Color32,
    pub notice_caution_bg: Color32,
    pub notice_caution_text: Color32,
    pub notice_error_bg: Color32,
    pub notice_error_text: Color32,
}

/// The palette for the active egui theme.
pub fn palette(ctx: &Context) -> Palette {
    palette_for_dark(ctx.theme() == Theme::Dark)
}

/// The palette for a given theme, used while building both theme variants.
fn palette_for_dark(dark: bool) -> Palette {
    if dark {
        Palette {
            dark: true,
            background: Color32::from_rgb(17, 17, 19),
            panel: Color32::from_rgb(25, 27, 32),
            surface: Color32::from_rgb(25, 27, 32),
            surface_2: Color32::from_rgb(33, 36, 43),
            hover: Color32::from_rgb(42, 45, 53),
            border: Color32::from_rgb(42, 45, 53),
            border_strong: Color32::from_rgb(58, 61, 70),
            text: Color32::from_rgb(244, 244, 245),
            muted: Color32::from_rgb(161, 161, 170),
            accent: Color32::from_rgb(122, 167, 255),
            accent_fill: Color32::from_rgb(122, 167, 255),
            accent_text: Color32::from_rgb(11, 18, 32),
            danger: Color32::from_rgb(252, 165, 165),
            danger_fill: Color32::from_rgb(185, 28, 28),
            danger_text: Color32::WHITE,
            warning: Color32::from_rgb(252, 211, 77),
            warning_bg: Color32::from_rgb(42, 34, 16),
            success: Color32::from_rgb(74, 222, 128),
            program: Color32::from_rgb(225, 48, 52),
            preview: Color32::from_rgb(38, 172, 92),
            notice_warning_bg: Color32::from_rgb(140, 54, 16),
            notice_warning_text: Color32::WHITE,
            notice_caution_bg: Color32::from_rgb(176, 84, 10),
            notice_caution_text: Color32::WHITE,
            notice_error_bg: Color32::from_rgb(70, 22, 22),
            notice_error_text: Color32::WHITE,
        }
    } else {
        Palette {
            dark: false,
            background: Color32::from_rgb(245, 245, 243),
            panel: Color32::WHITE,
            surface: Color32::WHITE,
            surface_2: Color32::from_rgb(241, 241, 239),
            hover: Color32::from_rgb(228, 228, 231),
            border: Color32::from_rgb(228, 228, 231),
            border_strong: Color32::from_rgb(212, 212, 216),
            text: Color32::from_rgb(24, 24, 27),
            muted: Color32::from_rgb(107, 114, 128),
            accent: Color32::from_rgb(37, 99, 235),
            accent_fill: Color32::from_rgb(37, 99, 235),
            accent_text: Color32::WHITE,
            danger: Color32::from_rgb(185, 28, 28),
            danger_fill: Color32::from_rgb(185, 28, 28),
            danger_text: Color32::WHITE,
            warning: Color32::from_rgb(146, 64, 14),
            warning_bg: Color32::from_rgb(255, 251, 235),
            success: Color32::from_rgb(22, 163, 74),
            program: Color32::from_rgb(225, 48, 52),
            preview: Color32::from_rgb(38, 172, 92),
            notice_warning_bg: Color32::from_rgb(140, 54, 16),
            notice_warning_text: Color32::WHITE,
            notice_caution_bg: Color32::from_rgb(176, 84, 10),
            notice_caution_text: Color32::WHITE,
            notice_error_bg: Color32::from_rgb(70, 22, 22),
            notice_error_text: Color32::WHITE,
        }
    }
}

/// Apply the palette, spacing, and typography to both theme variants.
pub fn apply_theme(ctx: &Context, preference: ThemePreference) {
    let dark = palette_for_dark(true);
    let light = palette_for_dark(false);
    ctx.set_visuals_of(Theme::Dark, visuals(dark));
    ctx.set_visuals_of(Theme::Light, visuals(light));
    ctx.style_mut_of(Theme::Dark, style);
    ctx.style_mut_of(Theme::Light, style);

    match preference {
        ThemePreference::Light => ctx.set_theme(Theme::Light),
        ThemePreference::Dark => ctx.set_theme(Theme::Dark),
        ThemePreference::System => ctx.set_theme(egui::ThemePreference::System),
    }
}

/// A filled primary action in the shared accent colour.
pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    let p = palette(ui.ctx());
    ui.add(egui::Button::new(RichText::new(text).strong().color(p.accent_text)).fill(p.accent_fill))
}

/// A filled destructive action in the shared danger colour.
pub fn danger_button(ui: &mut Ui, text: &str) -> Response {
    let p = palette(ui.ctx());
    ui.add(egui::Button::new(RichText::new(text).strong().color(p.danger_text)).fill(p.danger_fill))
}

fn visuals(p: Palette) -> Visuals {
    let mut v = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.dark_mode = p.dark;
    v.panel_fill = p.background;
    v.window_fill = p.panel;
    v.faint_bg_color = p.surface_2;
    v.extreme_bg_color = p.surface_2;
    v.text_edit_bg_color = Some(p.surface_2);
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.weak_text_color = Some(p.muted);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.selection.bg_fill =
        Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 80);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.interact_cursor = Some(CursorIcon::PointingHand);

    v.widgets.noninteractive.bg_fill = p.panel;
    v.widgets.noninteractive.weak_bg_fill = p.panel;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    v.widgets.inactive.bg_fill = p.surface_2;
    v.widgets.inactive.weak_bg_fill = p.surface_2;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.inactive.corner_radius = CornerRadius::same(6);

    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.hovered.corner_radius = CornerRadius::same(6);

    v.widgets.active.bg_fill = p.hover;
    v.widgets.active.weak_bg_fill = p.hover;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.active.corner_radius = CornerRadius::same(6);

    v.widgets.open = v.widgets.hovered;
    v
}

fn style(style: &mut Style) {
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.interact_size = Vec2::new(40.0, 28.0);
    style.spacing.window_margin = Margin::same(12);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.indent = 18.0;
    style.spacing.combo_width = 120.0;
    style.spacing.slider_width = 120.0;
    style.spacing.icon_spacing = 6.0;
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(18.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(13.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(13.0, FontFamily::Monospace),
    );
}
