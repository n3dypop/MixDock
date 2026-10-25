use crate::i18n::{Key, Locale};
use eframe::egui;
use mixdock_core::{BuiltinConfig, BuiltinKind};

pub fn name(kind: BuiltinKind, locale: Locale) -> &'static str {
    locale.text(match kind {
        BuiltinKind::Gain => Key::Gain,
        BuiltinKind::NoiseGate => Key::NoiseGate,
        BuiltinKind::Compressor => Key::Compressor,
        BuiltinKind::Limiter => Key::Limiter,
        BuiltinKind::ThreeBandEq => Key::ThreeBandEq,
        BuiltinKind::Polarity => Key::Polarity,
    })
}

pub fn controls(ui: &mut egui::Ui, config: &mut BuiltinConfig, locale: Locale) {
    let t = |key| locale.text(key);
    let kind = config.kind();
    let width = (ui.available_width() * 0.45).clamp(160.0, 350.0);
    ui.style_mut().spacing.slider_width = width;
    egui::Grid::new("builtin-parameters")
        .num_columns(2)
        .spacing([20.0, 12.0])
        .show(ui, |ui| match config {
            BuiltinConfig::Gain { gain_db } => {
                control(ui, t(Key::Gain), gain_db, -30.0..=30.0, " dB", false)
            }
            BuiltinConfig::NoiseGate {
                open_db,
                close_db,
                attack_ms,
                hold_ms,
                release_ms,
            } => {
                let previous_open = *open_db;
                control(
                    ui,
                    t(Key::OpenThreshold),
                    open_db,
                    -96.0..=0.0,
                    " dB",
                    false,
                );
                if *open_db != previous_open {
                    *close_db = close_db.min(*open_db);
                }
                control(
                    ui,
                    t(Key::CloseThreshold),
                    close_db,
                    -96.0..=0.0,
                    " dB",
                    false,
                );
                *open_db = open_db.max(*close_db);
                control(ui, t(Key::Attack), attack_ms, 0.0..=10000.0, " ms", true);
                control(ui, t(Key::Hold), hold_ms, 0.0..=10000.0, " ms", true);
                control(ui, t(Key::Release), release_ms, 0.0..=10000.0, " ms", true);
            }
            BuiltinConfig::Compressor {
                threshold_db,
                ratio,
                attack_ms,
                release_ms,
                makeup_db,
            } => {
                control(
                    ui,
                    t(Key::Threshold),
                    threshold_db,
                    -60.0..=0.0,
                    " dB",
                    false,
                );
                control(ui, t(Key::Ratio), ratio, 1.0..=32.0, " : 1", false);
                control(ui, t(Key::Attack), attack_ms, 1.0..=500.0, " ms", true);
                control(ui, t(Key::Release), release_ms, 1.0..=1000.0, " ms", true);
                control(
                    ui,
                    t(Key::MakeupGain),
                    makeup_db,
                    -32.0..=32.0,
                    " dB",
                    false,
                );
            }
            BuiltinConfig::Limiter {
                threshold_db,
                release_ms,
            } => {
                control(
                    ui,
                    t(Key::Threshold),
                    threshold_db,
                    -60.0..=0.0,
                    " dB",
                    false,
                );
                control(ui, t(Key::Release), release_ms, 1.0..=1000.0, " ms", true);
            }
            BuiltinConfig::ThreeBandEq {
                low_db,
                mid_db,
                high_db,
            } => {
                control(ui, t(Key::LowBand), low_db, -20.0..=20.0, " dB", false);
                control(ui, t(Key::MidBand), mid_db, -20.0..=20.0, " dB", false);
                control(ui, t(Key::HighBand), high_db, -20.0..=20.0, " dB", false);
            }
            BuiltinConfig::Polarity => {
                ui.label(t(Key::PolarityHint));
                ui.end_row();
            }
        });
    if kind == BuiltinKind::Limiter {
        ui.weak(t(Key::LimiterHint));
    }
    if kind == BuiltinKind::NoiseGate {
        ui.weak(t(Key::GateThresholdHint));
    }
    if kind == BuiltinKind::ThreeBandEq {
        ui.weak(t(Key::EqHint));
    }
    if ui.small_button(t(Key::Reset)).clicked() {
        *config = kind.default_config();
    }
}

fn control(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    suffix: &str,
    logarithmic: bool,
) {
    ui.label(label);
    ui.add(
        egui::Slider::new(value, range)
            .suffix(suffix)
            .logarithmic(logarithmic)
            .smallest_positive(0.1)
            .max_decimals(1),
    );
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_filters_render_in_both_languages_without_changing_defaults() {
        let context = egui::Context::default();
        for locale in [Locale::English, Locale::Japanese] {
            for kind in BuiltinKind::ALL {
                let mut config = kind.default_config();
                let mut output = context.run_ui(egui::RawInput::default(), |ui| {
                    ui.push_id(format!("{locale:?}/{kind:?}"), |ui| {
                        controls(ui, &mut config, locale)
                    });
                });
                output.textures_delta.clear();
                assert_eq!(config, kind.default_config());
                config.validate().unwrap();
            }
        }
    }
}
