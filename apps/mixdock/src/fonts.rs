use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId};
use egui::epaint::text::VariationCoords;

const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter.ttf");
const NOTO_JP: &[u8] = include_bytes!("../../../assets/fonts/NotoSansJP.ttf");
pub const INTER_LICENSE: &str = include_str!("../../../assets/fonts/Inter-OFL.txt");
pub const NOTO_LICENSE: &str = include_str!("../../../assets/fonts/NotoSansJP-OFL.txt");

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("UiMedium".into()))
}
pub fn heading(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("UiSemibold".into()))
}

pub fn configure(context: &egui::Context) {
    let mut definitions = FontDefinitions::default();
    let fallback = definitions.families[&FontFamily::Proportional].clone();
    for (family, weight) in [
        (FontFamily::Proportional, 400.0),
        (FontFamily::Name("UiMedium".into()), 500.0),
        (FontFamily::Name("UiSemibold".into()), 600.0),
    ] {
        let mut names = Vec::new();
        for (name, bytes) in [("Inter", INTER), ("NotoSansJP", NOTO_JP)] {
            let key = format!("{name}-{weight}");
            let mut data = FontData::from_static(bytes);
            data.tweak.coords = VariationCoords::new([(b"wght", weight)]);
            if name == "Inter" {
                data.tweak.coords.push(b"opsz", 18.0);
            }
            definitions.font_data.insert(key.clone(), data.into());
            names.push(key);
        }
        names.extend(fallback.iter().cloned());
        definitions.families.insert(family, names);
    }
    definitions
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("NotoSansJP-400".into());
    context.set_fonts(definitions);
}

pub fn licenses(ui: &mut egui::Ui) {
    ui.label("Inter / Noto Sans JP · SIL Open Font License 1.1");
    for (name, license) in [("Inter", INTER_LICENSE), ("Noto Sans JP", NOTO_LICENSE)] {
        ui.collapsing(name, |ui| {
            ui.label(license);
        });
    }
    ui.collapsing("Symphonia 0.5.5 · MPL 2.0", |ui| {
        ui.label("Copyright (c) 2019-2022 The Project Symphonia Developers.");
        ui.hyperlink_to(
            "Source · Symphonia 0.5.5",
            "https://crates.io/crates/symphonia/0.5.5",
        );
        ui.label(include_str!("../../../assets/licenses/MPL-2.0.txt"));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{ALL_KEYS, Locale};

    #[test]
    fn bundled_fonts_cover_both_locales_at_every_ui_weight() {
        let context = egui::Context::default();
        configure(&context);
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            ui.ctx().fonts_mut(|fonts| {
                for font in [FontId::proportional(15.0), medium(14.0), heading(21.0)] {
                    for locale in [Locale::Japanese, Locale::English] {
                        for &key in ALL_KEYS {
                            for character in locale.text(key).chars().filter(|c| !c.is_control()) {
                                assert!(
                                    fonts.has_glyph(&font, character),
                                    "missing glyph {character:?} in {key:?}"
                                );
                            }
                        }
                    }
                    for text in crate::soundboard_ui::JAPANESE_TEXT {
                        for character in text.chars().filter(|c| !c.is_control()) {
                            assert!(
                                fonts.has_glyph(&font, character),
                                "missing soundboard glyph {character:?}"
                            );
                        }
                    }
                    assert!(fonts.has_glyphs(&font, "マイク（Yamaha ZG01） / 音声テスト"));
                }
            });
        });
        // The headless glyph test has no GPU texture consumer.
        output.textures_delta.clear();
    }

    #[test]
    fn bundled_variable_fonts_have_weight_axes_and_license_notices() {
        for (bytes, license) in [(INTER, INTER_LICENSE), (NOTO_JP, NOTO_LICENSE)] {
            let data = FontData::from_static(bytes);
            assert!(
                data.variation_axes()
                    .iter()
                    .any(|axis| axis.tag == egui::epaint::text::Tag::new(b"wght")
                        && axis.range.min <= 400.0
                        && axis.range.max >= 600.0)
            );
            assert!(license.contains("Copyright"));
            assert!(license.contains("SIL OPEN FONT LICENSE Version 1.1"));
        }
    }
}
