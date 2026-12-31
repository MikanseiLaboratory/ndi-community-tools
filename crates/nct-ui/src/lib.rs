//! Shared egui setup and tally rendering.

use std::path::Path;
use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, RichText, Sense, Ui, Vec2,
};
use nct_core::{Language, ThemePreference, tr};

mod theme;

pub use theme::{Palette, apply_theme, danger_button, palette, primary_button};

/// Install a platform UI font plus a Japanese fallback when available.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    if let Some((bytes, index)) = load_japanese_font() {
        let mut data = FontData::from_owned(bytes);
        data.index = index;
        fonts.font_data.insert("nct_jp".into(), Arc::new(data));
        if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
            family.push("nct_jp".into());
        }
        if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
            family.push("nct_jp".into());
        }
    }
    ctx.set_fonts(fonts);
}

/// Initial setup shared by all native tools.
pub fn setup(ctx: &egui::Context, preference: ThemePreference) {
    install_fonts(ctx);
    apply_theme(ctx, preference);
}

fn load_japanese_font() -> Option<(Vec<u8>, u32)> {
    #[cfg(windows)]
    let candidates: &[(&str, u32)] = &[
        (r"C:\Windows\Fonts\BIZ-UDGothicR.ttc", 1),
        (r"C:\Windows\Fonts\YuGothR.ttc", 0),
        (r"C:\Windows\Fonts\meiryo.ttc", 0),
        (r"C:\Windows\Fonts\NotoSansJP-VF.ttf", 0),
    ];
    #[cfg(target_os = "macos")]
    let candidates: &[(&str, u32)] = &[
        ("/System/Library/Fonts/Hiragino Sans W3.ttc", 0),
        ("/System/Library/Fonts/Supplemental/Arial Unicode.ttf", 0),
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    let candidates: &[(&str, u32)] = &[
        ("/usr/share/fonts/opentype/noto/NotoSansJP-Regular.otf", 0),
        ("/usr/share/fonts/truetype/fonts-japanese-gothic.ttf", 0),
        ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 0),
    ];
    for (path, index) in candidates {
        if let Ok(bytes) = std::fs::read(Path::new(path))
            && !bytes.is_empty()
        {
            return Some((bytes, *index));
        }
    }
    None
}

/// Draw large program/preview lamps. Colors are always accompanied by text.
pub fn tally_lamps(ui: &mut Ui, language: Language, program: bool, preview: bool, compact: bool) {
    let height = if compact { 48.0 } else { 96.0 };
    let p = palette(ui.ctx());
    ui.horizontal(|ui| {
        lamp(
            ui,
            "PROGRAM",
            program,
            p.program,
            p.surface_2,
            p.muted,
            height,
        );
        lamp(
            ui,
            "PREVIEW",
            preview,
            p.preview,
            p.surface_2,
            p.muted,
            height,
        );
    });
    let status = match (program, preview) {
        (true, true) => tr(language, "Program + Preview", "番組 + プレビュー"),
        (true, false) => tr(language, "Program", "番組"),
        (false, true) => tr(language, "Preview", "プレビュー"),
        (false, false) => tr(language, "No tally", "タリーなし"),
    };
    ui.label(RichText::new(status).strong());
}

fn lamp(
    ui: &mut Ui,
    name: &str,
    lit: bool,
    lit_color: Color32,
    unlit_fill: Color32,
    muted: Color32,
    height: f32,
) {
    let width = if height > 64.0 { 220.0 } else { 140.0 };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let fill = if lit { lit_color } else { unlit_fill };
    ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
    let text_color = if lit { Color32::WHITE } else { muted };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("{name}  {}", if lit { "ON" } else { "OFF" }),
        egui::FontId::proportional(if height > 64.0 { 20.0 } else { 13.0 }),
        text_color,
    );
}
