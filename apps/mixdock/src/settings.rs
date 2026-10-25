//! Original information architecture, derived from Controller 2.0.0.32 QML
//! and the supported MemAPI catalogue. IDs apply only to its verified hash.
use crate::i18n::{Key, Locale};
use mixdock_zg::Parameter;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Category {
    #[default]
    Mic,
    MicEffects,
    Game,
    Monitor,
    Streaming,
    Device,
    Advanced,
}

impl Category {
    pub const ALL: [Self; 7] = [
        Self::Mic,
        Self::MicEffects,
        Self::Game,
        Self::Monitor,
        Self::Streaming,
        Self::Device,
        Self::Advanced,
    ];
    pub fn label(self, locale: Locale) -> &'static str {
        locale.text(match self {
            Self::Mic => Key::MicSettings,
            Self::MicEffects => Key::MicEffects,
            Self::Game => Key::GameEffects,
            Self::Monitor => Key::MonitorSettings,
            Self::Streaming => Key::StreamingMixer,
            Self::Device => Key::DeviceSettings,
            Self::Advanced => Key::AdvancedSettings,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Input,
    Gate,
    Compressor,
    MicEq,
    Limiter,
    MicButtons,
    VoiceChanger,
    RadioTremolo,
    Reverb,
    Tone,
    SoundEffect,
    Echo,
    GameButtons,
    ChatSpace,
    Surround,
    Focus,
    GameEq,
    MonitorMix,
    MonitorEq,
    StreamMic,
    StreamVoice,
    StreamGame,
    Outputs,
    Hdmi,
    Lighting,
    LegacyEq,
    InternalDsp,
    State,
    Backup,
    Other,
}

impl Section {
    pub const ALL: [Self; 30] = [
        Self::Input,
        Self::Gate,
        Self::Compressor,
        Self::MicEq,
        Self::Limiter,
        Self::MicButtons,
        Self::VoiceChanger,
        Self::RadioTremolo,
        Self::Reverb,
        Self::Tone,
        Self::SoundEffect,
        Self::Echo,
        Self::GameButtons,
        Self::ChatSpace,
        Self::Surround,
        Self::Focus,
        Self::GameEq,
        Self::MonitorMix,
        Self::MonitorEq,
        Self::StreamMic,
        Self::StreamVoice,
        Self::StreamGame,
        Self::Outputs,
        Self::Hdmi,
        Self::Lighting,
        Self::LegacyEq,
        Self::InternalDsp,
        Self::State,
        Self::Backup,
        Self::Other,
    ];

    pub fn category(self) -> Category {
        match self {
            Self::Input | Self::Gate | Self::Compressor | Self::MicEq | Self::Limiter => {
                Category::Mic
            }
            Self::MicButtons
            | Self::VoiceChanger
            | Self::RadioTremolo
            | Self::Reverb
            | Self::Tone
            | Self::SoundEffect
            | Self::Echo => Category::MicEffects,
            Self::GameButtons | Self::ChatSpace | Self::Surround | Self::Focus | Self::GameEq => {
                Category::Game
            }
            Self::MonitorMix | Self::MonitorEq => Category::Monitor,
            Self::StreamMic | Self::StreamVoice | Self::StreamGame | Self::Outputs => {
                Category::Streaming
            }
            Self::Hdmi | Self::Lighting => Category::Device,
            _ => Category::Advanced,
        }
    }

    pub fn label(self, locale: Locale) -> &'static str {
        locale.text(match self {
            Self::Input => Key::InputSettings,
            Self::Gate => Key::Gate,
            Self::Compressor => Key::Compressor,
            Self::MicEq | Self::MonitorEq => Key::FourBandEq,
            Self::Limiter => Key::Limiter,
            Self::MicButtons | Self::GameButtons => Key::EffectButtons,
            Self::VoiceChanger => Key::VoiceChanger,
            Self::RadioTremolo => Key::RadioTremolo,
            Self::Reverb => Key::Reverb,
            Self::Tone => Key::ToneControl,
            Self::SoundEffect => Key::SoundEffect,
            Self::Echo => Key::Echo,
            Self::ChatSpace => Key::ChatSpace,
            Self::Surround => Key::Surround,
            Self::Focus => Key::FocusMode,
            Self::GameEq => Key::TenBandEq,
            Self::MonitorMix => Key::MonitorMix,
            Self::StreamMic => Key::Mic,
            Self::StreamVoice => Key::Voice,
            Self::StreamGame => Key::Game,
            Self::Outputs => Key::OutputSettings,
            Self::Hdmi => Key::HdmiSettings,
            Self::Lighting => Key::Lighting,
            Self::LegacyEq => Key::LegacyEq,
            Self::InternalDsp => Key::InternalDsp,
            Self::State => Key::StateParameters,
            Self::Backup => Key::BackupParameters,
            Self::Other => Key::OtherParameters,
        })
    }

    pub fn breadcrumb(self, locale: Locale) -> String {
        format!("{} / {}", self.category().label(locale), self.label(locale))
    }
}

pub fn section(id: u16) -> Section {
    match id {
        0 | 1 | 40 => Section::Input,
        2..=8 => Section::Gate,
        9..=16 => Section::Compressor,
        17 | 288..=307 => Section::MicEq,
        33..=39 => Section::Limiter,
        41..=45 => Section::MicButtons,
        47..=58 | 284..=285 => Section::VoiceChanger,
        59..=65 | 286..=287 => Section::RadioTremolo,
        66..=75 => Section::Reverb,
        76..=90 => Section::Tone,
        91..=95 => Section::SoundEffect,
        96..=111 => Section::Echo,
        112..=114 | 372 => Section::GameButtons,
        116..=119 => Section::ChatSpace,
        137..=139 => Section::Surround,
        157..=158 => Section::Focus,
        213 | 308..=347 => Section::GameEq,
        232..=237 | 368 => Section::MonitorMix,
        238 | 348..=367 => Section::MonitorEq,
        271 | 274 | 371 => Section::StreamMic,
        270 | 273 | 277 | 370 => Section::StreamVoice,
        269 | 272 | 276 | 369 => Section::StreamGame,
        275 | 278..=281 | 373..=374 => Section::Outputs,
        258..=259 | 261..=263 | 282..=283 => Section::Hdmi,
        260 => Section::Lighting,
        19..=32 | 214..=231 | 240..=257 => Section::LegacyEq,
        120..=136 | 140..=156 | 159..=212 => Section::InternalDsp,
        18 | 46 | 115 | 239 | 264..=268 => Section::State,
        512..=853 => Section::Backup,
        _ => Section::Other,
    }
}

/// V2 descriptors are stored by field; show one complete band at a time.
pub fn order(parameter: &Parameter) -> (usize, u16, u16) {
    let section = section(parameter.id);
    let ordinal = Section::ALL
        .iter()
        .position(|s| *s == section)
        .unwrap_or(29);
    let (base, bands) = match parameter.id {
        288..=307 => (288, 4),
        308..=347 => (308, 10),
        348..=367 => (348, 4),
        _ => return (ordinal, 0, parameter.id),
    };
    (
        ordinal,
        1 + (parameter.id - base) % bands,
        (parameter.id - base) / bands,
    )
}

pub fn matches(parameter: &Parameter, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    crate::parameters::matches(parameter, &query, "")
        || [Locale::English, Locale::Japanese].iter().any(|&locale| {
            section(parameter.id)
                .breadcrumb(locale)
                .to_lowercase()
                .contains(&query)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_views_and_v2_bands_are_distinct_from_internal_storage() {
        for (id, expected) in [
            (3, Section::Gate),
            (284, Section::VoiceChanger),
            (117, Section::ChatSpace),
            (158, Section::Focus),
            (369, Section::StreamGame),
            (292, Section::MicEq),
            (347, Section::GameEq),
            (367, Section::MonitorEq),
            (24, Section::LegacyEq),
            (159, Section::InternalDsp),
            (264, Section::State),
        ] {
            assert_eq!(section(id), expected, "ID {id}");
        }
        for id in 512..=853 {
            assert_eq!(section(id), Section::Backup);
        }
        for id in 0..=374 {
            assert_ne!(section(id), Section::Other, "unclassified ID {id}");
        }
        for category in Category::ALL {
            assert!(Section::ALL.iter().any(|s| s.category() == category));
        }
    }

    #[test]
    fn band_order_and_bilingual_breadcrumb_search() {
        let parameter = |id| Parameter {
            id,
            name: format!("MicEqV2{id}"),
            group: "Mic".into(),
            minimum: 0,
            maximum: 100,
            default: 50,
            kind: mixdock_zg::ValueKind::Scalar,
        };
        let mut bands = (288..=307).map(parameter).collect::<Vec<_>>();
        bands.sort_by_key(order);
        assert_eq!(
            bands[..5].iter().map(|p| p.id).collect::<Vec<_>>(),
            [288, 292, 296, 300, 304]
        );
        assert!(matches(&parameter(288), "4-band"));
        assert!(matches(&parameter(288), "マイク設定"));
        assert!(!matches(&parameter(288), "バックアップ"));
    }
}
