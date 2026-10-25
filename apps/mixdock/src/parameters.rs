use crate::{
    i18n::{Key, Locale},
    theme,
};
use eframe::egui;
use mixdock_zg::{Parameter, ValueKind};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Draft {
    pub value: u32,
    pub last_read: Option<u32>,
    baseline: u32,
}

impl Draft {
    pub fn modified(&self) -> bool {
        self.value != self.baseline
    }
}

#[derive(Default)]
pub struct Drafts(HashMap<u16, Draft>);

impl Drafts {
    pub fn get(&mut self, parameter: &Parameter) -> &mut Draft {
        self.0.entry(parameter.id).or_insert_with(|| {
            let value = parameter
                .default
                .clamp(parameter.minimum, parameter.maximum);
            Draft {
                value,
                baseline: value,
                last_read: None,
            }
        })
    }

    pub fn modified(&self, id: u16) -> bool {
        self.0.get(&id).is_some_and(Draft::modified)
    }

    pub fn record_read(&mut self, parameter: &Parameter, value: u32) {
        let draft = self.get(parameter);
        draft.value = value.clamp(parameter.minimum, parameter.maximum);
        draft.baseline = draft.value;
        draft.last_read = Some(value);
    }

    /// Acknowledged device state and the last saved value are separate during
    /// a preview. Only a verified save/revert may advance this baseline.
    pub fn record_live(&mut self, parameter: &Parameter, value: u32, baseline: u32) {
        if value == baseline {
            self.record_read(parameter, value);
            return;
        }
        let draft = self.get(parameter);
        draft.value = value.clamp(parameter.minimum, parameter.maximum);
        draft.baseline = baseline.clamp(parameter.minimum, parameter.maximum);
        draft.last_read = Some(value);
    }

    pub fn remove(&mut self, id: u16) {
        self.0.remove(&id);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

pub fn can_preview(parameter: &Parameter, value: u32, connected: bool, known: bool) -> bool {
    connected && known && value >= parameter.minimum && value <= parameter.maximum
}

pub fn group_name(locale: Locale, group: &str) -> &str {
    match group {
        "Mic" => locale.text(Key::Mic),
        "Game" => locale.text(Key::Game),
        "Voice" => locale.text(Key::Voice),
        "Monitor" => locale.text(Key::Monitor),
        "Streaming" => locale.text(Key::Streaming),
        "System" => locale.text(Key::System),
        _ => group,
    }
}

pub fn friendly_name(locale: Locale, parameter: &Parameter) -> String {
    if parameter.name == "LedBrightness" {
        return locale.text(Key::Lighting).into();
    }
    if let Some(name) = parameter.name.strip_suffix("_ForBackup") {
        let mut original = parameter.clone();
        original.name = name.to_owned();
        return locale.format(Key::BackupOf, &[friendly_name(locale, &original)]);
    }
    for prefix in ["MicEqV2", "GameEqV2", "MonitorEqV2"] {
        if let Some(tail) = parameter.name.strip_prefix(prefix) {
            let digits = tail.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 {
                let field = match &tail[digits..] {
                    "Onf" => Some(Key::OnOff),
                    "Shape" => Some(Key::Shape),
                    "G" => Some(Key::Gain),
                    "F" => Some(Key::Frequency),
                    "Q" => Some(Key::Quality),
                    _ => None,
                };
                if let Some(field) = field {
                    return format!(
                        "{} / {}",
                        locale.format(Key::EqBand, &[tail[..digits].into()]),
                        locale.text(field)
                    );
                }
            }
        }
    }
    if parameter.name == "MicP48V" {
        return format!("{} / {}", locale.text(Key::Mic), locale.text(Key::Phantom));
    }
    let mut words = Vec::new();
    let mut start = 0;
    let characters = parameter.name.char_indices().collect::<Vec<_>>();
    for (position, &(index, character)) in characters.iter().enumerate().skip(1) {
        let previous = characters[position - 1].1;
        let next_is_lower = characters
            .get(position + 1)
            .is_some_and(|(_, next)| next.is_ascii_lowercase());
        if character.is_ascii_uppercase()
            && (previous.is_ascii_lowercase() || previous.is_ascii_digit() || next_is_lower)
        {
            words.push(&parameter.name[start..index]);
            start = index;
        }
    }
    words.push(&parameter.name[start..]);
    words
        .into_iter()
        .map(|word| {
            let key = match word {
                "Mic" => Some(Key::Mic),
                "Game" => Some(Key::Game),
                "Voice" => Some(Key::Voice),
                "Monitor" => Some(Key::Monitor),
                "Streaming" => Some(Key::Streaming),
                "Gate" => Some(Key::Gate),
                "Comp" => Some(Key::Compressor),
                "Limiter" => Some(Key::Limiter),
                "Level" => Some(Key::Level),
                "Threshold" => Some(Key::Threshold),
                "Attack" => Some(Key::Attack),
                "Release" => Some(Key::Release),
                "Hold" => Some(Key::Hold),
                "Decay" => Some(Key::Decay),
                "Ratio" => Some(Key::Ratio),
                "Knee" => Some(Key::Knee),
                "Gain" | "Outgain" => Some(Key::Gain),
                "Freq" => Some(Key::Frequency),
                "Qual" => Some(Key::Quality),
                "Mute" => Some(Key::Mute),
                "Onf" => Some(Key::OnOff),
                _ => None,
            };
            key.map(|key| locale.text(key)).unwrap_or(word)
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

pub fn matches(parameter: &Parameter, query: &str, group: &str) -> bool {
    if !group.is_empty() && parameter.group != group {
        return false;
    }
    let query = query.trim().to_lowercase();
    query.is_empty()
        || parameter.id.to_string() == query
        || parameter.name.to_lowercase().contains(&query)
        || parameter.group.to_lowercase().contains(&query)
        || friendly_name(Locale::English, parameter)
            .to_lowercase()
            .contains(&query)
        || friendly_name(Locale::Japanese, parameter).contains(&query)
        || group_name(Locale::Japanese, &parameter.group).contains(&query)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlKind {
    Switch,
    Segmented,
    Slider,
    Fader,
}

pub fn control_kind(parameter: &Parameter) -> ControlKind {
    if parameter.kind == ValueKind::Boolean && parameter.minimum == 0 && parameter.maximum == 1 {
        ControlKind::Switch
    } else if parameter.maximum.saturating_sub(parameter.minimum) <= 4 {
        ControlKind::Segmented
    } else if parameter.name.ends_with("Level") {
        ControlKind::Fader
    } else {
        ControlKind::Slider
    }
}

pub fn controls(ui: &mut egui::Ui, parameter: &Parameter, draft: &mut Draft, locale: Locale) {
    let t = |key| locale.text(key);
    let kind = control_kind(parameter);
    if kind == ControlKind::Fader {
        ui.horizontal(|ui| {
            ui.push_id((parameter.id, "level-fader"), |ui| {
                level_fader(ui, parameter, &mut draft.value, locale);
            });
            ui.add_space(8.0);
            ui.vertical(|ui| {
                readout(ui, draft, locale);
                ui.weak(t(Key::FaderHint));
            });
        });
    } else {
        readout(ui, draft, locale);
    }
    ui.push_id(parameter.id, |ui| {
        match kind {
            ControlKind::Fader => {}
            ControlKind::Switch => {
                ui.horizontal(|ui| {
                    let mut on = draft.value != 0;
                    let (rect, mut response) =
                        ui.allocate_exact_size(egui::vec2(56.0, 36.0), egui::Sense::click());
                    if response.clicked()
                        || (response.has_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Space)))
                    {
                        on = !on;
                        draft.value = u32::from(on);
                        response.mark_changed();
                    }
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::CheckBox,
                            ui.is_enabled(),
                            on,
                            t(Key::Draft),
                        )
                    });
                    theme::paint_glass(ui, rect, 18.0, on);
                    let center = egui::pos2(
                        if on {
                            rect.right() - 16.0
                        } else {
                            rect.left() + 16.0
                        },
                        rect.center().y,
                    );
                    ui.painter().circle_filled(center, 12.0, theme::TEXT);
                    if response.has_focus() {
                        ui.painter().rect_stroke(
                            rect.expand(3.0),
                            18,
                            egui::Stroke::new(1.0, theme::SILVER),
                            egui::StrokeKind::Outside,
                        );
                    }
                    ui.label(if on { t(Key::On) } else { t(Key::Off) });
                });
            }
            ControlKind::Segmented => {
                ui.horizontal_wrapped(|ui| {
                    for value in parameter.minimum..=parameter.maximum {
                        if theme::pill(ui, draft.value == value, &value.to_string()).clicked() {
                            draft.value = value;
                        }
                    }
                });
            }
            ControlKind::Slider => {
                ui.spacing_mut().slider_width = ui.available_width().clamp(120.0, 500.0);
                ui.add(
                    egui::Slider::new(&mut draft.value, parameter.minimum..=parameter.maximum)
                        .show_value(false)
                        .integer(),
                );
            }
        }
        ui.horizontal_wrapped(|ui| {
            let step = if ui.input(|input| input.modifiers.shift) {
                10
            } else {
                1
            };
            if ui.button("−").on_hover_text(t(Key::Decrement)).clicked() {
                draft.value = draft.value.saturating_sub(step).max(parameter.minimum);
            }
            ui.add(
                egui::DragValue::new(&mut draft.value)
                    .range(parameter.minimum..=parameter.maximum)
                    .speed(1.0),
            );
            if ui.button("+").on_hover_text(t(Key::Increment)).clicked() {
                draft.value = draft.value.saturating_add(step).min(parameter.maximum);
            }
            if ui.button(t(Key::Reset)).clicked() {
                draft.value = parameter
                    .default
                    .clamp(parameter.minimum, parameter.maximum);
            }
        });
    });
    ui.weak(locale.format(
        Key::RawValues,
        &[
            parameter.minimum.to_string(),
            parameter.maximum.to_string(),
            parameter.default.to_string(),
        ],
    ));
    ui.weak(match draft.last_read {
        Some(value) => locale.format(Key::LastRead, &[value.to_string()]),
        None => t(Key::NoRead).to_owned(),
    });
}

fn readout(ui: &mut egui::Ui, draft: &Draft, locale: Locale) {
    ui.label(egui::RichText::new(locale.text(Key::Draft)).color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new(draft.value.to_string())
                .size(38.0)
                .strong()
                .color(theme::TEXT),
        );
        if draft.modified() {
            theme::badge(ui, locale.text(Key::Modified), theme::SECONDARY);
        }
    });
}

fn level_fader(
    ui: &mut egui::Ui,
    parameter: &Parameter,
    value: &mut u32,
    locale: Locale,
) -> egui::Response {
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(52.0, 132.0), egui::Sense::click_and_drag());
    let previous = *value;
    if (response.dragged() || response.clicked())
        && let Some(position) = response.interact_pointer_pos()
    {
        let fraction = ((rect.bottom() - position.y) / rect.height()).clamp(0.0, 1.0) as f64;
        *value = parameter.minimum
            + (fraction * f64::from(parameter.maximum - parameter.minimum)).round() as u32;
    }
    if response.has_focus() && ui.is_enabled() {
        let step = if ui.input(|input| input.modifiers.shift) {
            10
        } else {
            1
        };
        ui.input(|input| {
            if input.key_pressed(egui::Key::ArrowUp) || input.key_pressed(egui::Key::ArrowRight) {
                *value = value.saturating_add(step);
            }
            if input.key_pressed(egui::Key::ArrowDown) || input.key_pressed(egui::Key::ArrowLeft) {
                *value = value.saturating_sub(step);
            }
            if input.key_pressed(egui::Key::PageUp) {
                *value = value.saturating_add(10);
            }
            if input.key_pressed(egui::Key::PageDown) {
                *value = value.saturating_sub(10);
            }
            if input.key_pressed(egui::Key::Home) {
                *value = parameter.minimum;
            }
            if input.key_pressed(egui::Key::End) {
                *value = parameter.maximum;
            }
        });
    }
    *value = (*value).clamp(parameter.minimum, parameter.maximum);
    if *value != previous {
        response.mark_changed();
    }
    theme::paint_glass(ui, rect, 26.0, response.hovered() || response.has_focus());
    let range = parameter.maximum.saturating_sub(parameter.minimum);
    let fraction = if range == 0 {
        0.0
    } else {
        (*value - parameter.minimum) as f32 / range as f32
    };
    let fill_clip = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.bottom() - rect.height() * fraction),
        rect.right_bottom(),
    );
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(fill_clip))
        .rect_filled(rect.shrink(1.0), 25, egui::Color32::WHITE);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(3.0),
            28,
            egui::Stroke::new(1.0, theme::SILVER),
            egui::StrokeKind::Outside,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*value), locale.text(Key::Draft))
    });
    response.on_hover_text(locale.text(Key::FaderHint))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameter(id: u16, name: &str, maximum: u32) -> Parameter {
        Parameter {
            id,
            name: name.into(),
            group: "Mic".into(),
            minimum: 0,
            maximum,
            default: 50.min(maximum),
            kind: if maximum == 1 {
                ValueKind::Boolean
            } else {
                ValueKind::Scalar
            },
        }
    }

    #[test]
    fn drafts_survive_selection_changes_and_read_sets_the_baseline() {
        let level = parameter(3, "MicGateLevel", 100);
        let mute = parameter(1, "MicMute", 1);
        let mut drafts = Drafts::default();
        drafts.get(&level).value = 63;
        drafts.get(&mute).value = 0;
        assert_eq!(drafts.get(&level).value, 63);
        assert!(drafts.modified(3));
        drafts.record_read(&level, 42);
        assert_eq!(drafts.get(&level).last_read, Some(42));
        assert!(!drafts.modified(3));
    }

    #[test]
    fn acknowledged_live_preview_keeps_the_saved_baseline_until_save_or_revert() {
        let level = parameter(3, "MicGateLevel", 100);
        let mut drafts = Drafts::default();
        drafts.record_live(&level, 63, 42);
        assert_eq!(drafts.get(&level).value, 63);
        assert_eq!(drafts.get(&level).last_read, Some(63));
        assert!(drafts.modified(3));
        drafts.record_live(&level, 63, 63);
        assert!(!drafts.modified(3));
        drafts.record_live(&level, 70, 63);
        drafts.record_live(&level, 63, 63);
        assert_eq!(drafts.get(&level).value, 63);
        assert!(!drafts.modified(3));
    }

    #[test]
    fn preview_requires_a_verified_baseline_connection_and_valid_range() {
        let parameter = parameter(3, "MicGateLevel", 100);
        assert!(!can_preview(&parameter, 50, false, true));
        assert!(!can_preview(&parameter, 50, true, false));
        assert!(!can_preview(&parameter, 101, true, true));
        assert!(can_preview(&parameter, 0, true, true));
        assert!(can_preview(&parameter, 100, true, true));
    }

    #[test]
    fn parameter_search_handles_both_languages_vendor_ids_and_late_results() {
        let parameter = parameter(700, "MicGateLevel", 100);
        for query in ["700", "micgatelevel", "ゲート", "microphone", "マイク"] {
            assert!(matches(&parameter, query, ""), "{query}");
        }
        assert!(!matches(&parameter, "", "Game"));
    }

    #[test]
    fn controls_follow_verified_ranges_without_inventing_units() {
        assert_eq!(
            control_kind(&parameter(1, "MicMute", 1)),
            ControlKind::Switch
        );
        assert_eq!(
            control_kind(&parameter(15, "MicCompKnee", 2)),
            ControlKind::Segmented
        );
        assert_eq!(
            control_kind(&parameter(3, "MicGateLevel", 100)),
            ControlKind::Fader
        );
        assert_eq!(
            control_kind(&parameter(4, "MicGateThreshold", 73)),
            ControlKind::Slider
        );
    }

    fn draw(
        context: &egui::Context,
        parameter: &Parameter,
        draft: &mut Draft,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 500.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                controls(ui, parameter, draft, Locale::English);
            },
        )
    }

    fn text_position(shapes: &[egui::epaint::ClippedShape], text: &str) -> egui::Pos2 {
        fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.pos + shape.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text)),
                _ => None,
            }
        }
        shapes
            .iter()
            .find_map(|shape| find(&shape.shape, text))
            .expect("visible button text")
    }

    fn click(context: &egui::Context, parameter: &Parameter, draft: &mut Draft, text: &str) {
        let mut frame = draw(context, parameter, draft, vec![]);
        let position = text_position(&frame.shapes, text);
        frame.textures_delta.clear();
        for pressed in [true, false] {
            let mut frame = draw(
                context,
                parameter,
                draft,
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
            frame.textures_delta.clear();
        }
    }

    #[test]
    fn rendered_buttons_clamp_at_boundaries_and_reset_only_the_draft() {
        let context = egui::Context::default();
        theme::configure(&context);
        let parameter = parameter(3, "MicGateLevel", 100);
        let mut drafts = Drafts::default();
        let draft = drafts.get(&parameter);
        draft.value = 99;
        click(&context, &parameter, draft, "+");
        click(&context, &parameter, draft, "+");
        assert_eq!(draft.value, 100);
        draft.value = 0;
        click(&context, &parameter, draft, "−");
        assert_eq!(draft.value, 0);
        click(&context, &parameter, draft, "Reset to default");
        assert_eq!(draft.value, 50);
        assert_eq!(draft.last_read, None);
    }

    #[test]
    fn rendered_segmented_choice_changes_the_raw_value() {
        let context = egui::Context::default();
        theme::configure(&context);
        let parameter = parameter(15, "MicCompKnee", 2);
        let mut drafts = Drafts::default();
        let draft = drafts.get(&parameter);
        draft.value = 0;
        click(&context, &parameter, draft, "2");
        assert_eq!(draft.value, 2);
    }

    #[test]
    fn switch_is_operable_with_keyboard_focus() {
        let context = egui::Context::default();
        theme::configure(&context);
        let parameter = parameter(1, "MicMute", 1);
        let mut drafts = Drafts::default();
        let draft = drafts.get(&parameter);
        draft.value = 0;
        let mut first = draw(&context, &parameter, draft, vec![]);
        first.textures_delta.clear();
        for (key, pressed) in [
            (egui::Key::Tab, true),
            (egui::Key::Tab, false),
            (egui::Key::Space, true),
            (egui::Key::Space, false),
        ] {
            let mut frame = draw(
                &context,
                &parameter,
                draft,
                vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                }],
            );
            frame.textures_delta.clear();
        }
        assert_eq!(draft.value, 1);
        assert_eq!(draft.last_read, None);
    }

    fn fader_frame(
        context: &egui::Context,
        parameter: &Parameter,
        value: &mut u32,
        mut events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::Rect {
        let mut rect = egui::Rect::NOTHING;
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let mut frame = context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 500.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                rect = level_fader(ui, parameter, value, Locale::English).rect;
            },
        );
        frame.textures_delta.clear();
        rect
    }

    #[test]
    fn fader_pointer_moves_up_to_maximum_and_down_to_nonzero_minimum() {
        let context = egui::Context::default();
        theme::configure(&context);
        let mut parameter = parameter(40, "MicLevel", 127);
        parameter.minimum = 7;
        let mut value = 63;
        let rect = fader_frame(&context, &parameter, &mut value, vec![], Default::default());
        for (position, expected) in [
            (egui::pos2(rect.center().x, rect.top() + 0.1), 127),
            (egui::pos2(rect.center().x, rect.bottom() - 0.1), 7),
        ] {
            for pressed in [true, false] {
                fader_frame(
                    &context,
                    &parameter,
                    &mut value,
                    vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    Default::default(),
                );
            }
            assert_eq!(value, expected);
        }
        let bottom = egui::pos2(rect.center().x, rect.bottom() - 1.0);
        for events in [
            vec![
                egui::Event::PointerMoved(bottom),
                egui::Event::PointerButton {
                    pos: bottom,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
            vec![egui::Event::PointerMoved(rect.center())],
            vec![egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        ] {
            fader_frame(&context, &parameter, &mut value, events, Default::default());
        }
        assert_eq!(
            value, 67,
            "dragging to the midpoint preserves the raw range offset"
        );
    }

    #[test]
    fn fader_keyboard_supports_limits_large_steps_and_range_clamping() {
        let context = egui::Context::default();
        theme::configure(&context);
        let mut parameter = parameter(40, "MicLevel", 127);
        parameter.minimum = 7;
        let mut value = 63;
        fader_frame(&context, &parameter, &mut value, vec![], Default::default());
        for (key, expected) in [
            (egui::Key::Tab, 63),
            (egui::Key::End, 127),
            (egui::Key::ArrowUp, 127),
            (egui::Key::Home, 7),
            (egui::Key::PageDown, 7),
            (egui::Key::PageUp, 17),
            (egui::Key::ArrowDown, 16),
        ] {
            for pressed in [true, false] {
                fader_frame(
                    &context,
                    &parameter,
                    &mut value,
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                    Default::default(),
                );
            }
            assert_eq!(value, expected, "{key:?}");
        }
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        for pressed in [true, false] {
            fader_frame(
                &context,
                &parameter,
                &mut value,
                vec![egui::Event::Key {
                    key: egui::Key::ArrowUp,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: shift,
                }],
                shift,
            );
        }
        assert_eq!(value, 26, "Shift uses a ten-step adjustment");
    }
}
