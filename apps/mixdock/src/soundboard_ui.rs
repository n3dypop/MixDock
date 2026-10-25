use crate::{
    audio::DeviceInfo,
    i18n::Locale,
    soundboard::{self, ALT, CTRL, Clip, Phase, PushToTalk, SHIFT, Soundboard},
    theme,
};
use eframe::egui;

macro_rules! messages {
    ($($key:ident => ($en:literal,$ja:literal)),* $(,)?) => {
        #[derive(Clone,Copy)] enum Text { $($key),* }
        fn text(locale:Locale,key:Text)->&'static str {match (locale,key){$((Locale::English,Text::$key)=>$en,(Locale::Japanese,Text::$key)=>$ja),*}}
        #[cfg(test)] pub const JAPANESE_TEXT:&[&str]=&[$($ja),*];
    }
}
messages! {
    Title => ("Soundboard", "サウンドボード"),
    Description => ("Play an audio file on a chosen output, with optional push-to-talk.", "音源を指定した出力へ再生し、必要に応じてプッシュトゥートークのキーを押し続けます。"),
    Add => ("Add sound", "音源を追加"),
    Save => ("Save sounds", "音源の設定を保存"),
    Saved => ("Sound settings saved", "音源の設定を保存しました"),
    Unsaved => ("Unsaved changes", "未保存の変更があります"),
    Enable => ("Enable global shortcuts", "グローバルショートカットを有効化"),
    Disable => ("Disable shortcuts", "ショートカットを無効化"),
    On => ("Shortcuts enabled", "ショートカット有効"),
    Off => ("Shortcuts disabled", "ショートカット無効"),
    EnableHint => ("Editing a sound disables shortcuts. Enable them again to apply the new bindings.", "編集するとショートカットは無効になります。変更後に再度有効化してください。"),
    Stop => ("Stop playback / release PTT", "再生を停止・PTT を解放"),
    Empty => ("Add a sound, choose its file and output device, then assign a shortcut.", "音源を追加し、ファイル・出力先・ショートカットを選びます。"),
    Name => ("Name", "名前"),
    File => ("Audio file", "音源ファイル"),
    Browse => ("Browse…", "参照…"),
    Output => ("Output", "出力先"),
    MissingDevice => ("Choose an available output", "利用できる出力先を選択"),
    Shortcut => ("Shortcut", "ショートカット"),
    Play => ("Play", "再生"),
    Remove => ("Remove", "削除"),
    Volume => ("Volume", "音量"),
    Ptt => ("Hold push-to-talk key while playing", "再生中にプッシュトゥートークのキーを長押し"),
    PttKey => ("PTT key", "PTT キー"),
    Lead => ("Before playback", "再生前の待ち時間"),
    Tail => ("After playback", "再生後の待ち時間"),
    Format => ("WAV / MP3 / FLAC / OGG · mono or stereo", "WAV / MP3 / FLAC / OGG · モノラル・ステレオ"),
    Routing => ("Select the playback endpoint that feeds your VC input. Playing to headphones alone does not send audio to the game's microphone.", "VC の入力へつながる再生デバイスを選んでください。ヘッドホンへの再生だけではゲームのマイク入力へ送られません。"),
    PttHint => ("Bind the same PTT key in the game. Some games block simulated keys; a game running as administrator may reject this input.", "ゲーム側にも同じ PTT キーを設定します。ゲームによっては疑似入力を受け付けず、管理者として実行中のゲームでは入力が届かない場合があります。"),
    Single => ("One sound plays at a time. Starting another stops the previous sound and releases its PTT key first.", "再生は一度に 1 件です。別の音源を開始すると、前の再生を停止して PTT キーを解放します。"),
    Idle => ("Ready", "待機中"),
    Loading => ("Preparing audio", "音源を準備中"),
    Playing => ("Playing", "再生中"),
    Complete => ("Playback complete", "再生完了"),
    Stopped => ("Stopped", "停止しました"),
    Failed => ("Playback failed", "再生できませんでした"),
    Details => ("Details", "詳細"),
    LoadFailed => ("Could not load sound settings", "音源の設定を読み込めませんでした"),
    SaveFailed => ("Could not save sound settings", "音源の設定を保存できませんでした"),
    BrowseFailed => ("Could not open file picker", "ファイル選択を開けませんでした"),
    Invalid => ("Check the file, device and key settings", "ファイル・出力先・キー設定を確認してください"),
}

pub struct SoundboardUi {
    clips: Vec<Clip>,
    engine: Soundboard,
    next_id: u64,
    dirty: bool,
    notice: Option<(Text, String)>,
}
impl SoundboardUi {
    pub fn new() -> Self {
        let (clips, notice) = match soundboard::load_settings(&soundboard::settings_path()) {
            Ok(clips) => (clips, None),
            Err(e) => (Vec::new(), Some((Text::LoadFailed, format!("{e:#}")))),
        };
        let next_id = clips
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        Self {
            clips,
            engine: Soundboard::new(),
            next_id,
            dirty: false,
            notice,
        }
    }
    pub fn add_sound(&mut self, device_id: &str) -> &mut Clip {
        let mut clip = Clip::new(self.next_id);
        clip.device_id = device_id.to_owned();
        self.next_id = self.next_id.saturating_add(1);
        self.clips.push(clip);
        self.dirty = true;
        self.engine.disable();
        self.clips.last_mut().expect("sound was just added")
    }
    pub fn show(&mut self, ui: &mut egui::Ui, locale: Locale, devices: &[DeviceInfo]) {
        let t = |key| text(locale, key);
        let before = self.clips.clone();
        let status = self.engine.status();
        theme::card(ui, |ui| {
            theme::title(ui, t(Text::Title), t(Text::Description));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(self.clips.len() < 128, egui::Button::new(t(Text::Add)))
                    .clicked()
                {
                    self.add_sound(devices.first().map(|d| d.id.as_str()).unwrap_or_default());
                }
                if ui.button(t(Text::Save)).clicked() {
                    match soundboard::save_settings(&soundboard::settings_path(), &self.clips) {
                        Ok(()) => {
                            self.dirty = false;
                            self.notice = Some((Text::Saved, String::new()));
                        }
                        Err(e) => self.notice = Some((Text::SaveFailed, format!("{e:#}"))),
                    }
                }
                if self.dirty {
                    ui.weak(t(Text::Unsaved));
                }
            });
            ui.horizontal_wrapped(|ui| {
                if status.hotkeys_enabled {
                    if ui.button(t(Text::Disable)).clicked() {
                        self.engine.disable();
                    }
                } else if ui
                    .add_enabled(!self.clips.is_empty(), egui::Button::new(t(Text::Enable)))
                    .clicked()
                {
                    match soundboard::validate_set(&self.clips) {
                        Ok(()) => self.engine.enable(self.clips.clone()),
                        Err(e) => self.notice = Some((Text::Invalid, format!("{e:#}"))),
                    }
                }
                ui.weak(t(if status.hotkeys_enabled {
                    Text::On
                } else {
                    Text::Off
                }));
                if ui.button(t(Text::Stop)).clicked() {
                    self.engine.stop();
                }
            });
            ui.weak(t(Text::EnableHint));
            ui.label(format!(
                "{}{}{}",
                t(match status.phase {
                    Phase::Idle => Text::Idle,
                    Phase::Loading => Text::Loading,
                    Phase::Playing => Text::Playing,
                    Phase::Complete => Text::Complete,
                    Phase::Stopped => Text::Stopped,
                    Phase::Failed => Text::Failed,
                }),
                if status.name.is_empty() { "" } else { " · " },
                status.name
            ));
            if !status.detail.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, t(Text::Invalid));
                ui.collapsing(t(Text::Details), |ui| {
                    ui.label(&status.detail);
                });
            }
            if let Some((message, detail)) = &self.notice {
                ui.label(t(*message));
                if !detail.is_empty() {
                    ui.push_id("notice", |ui| {
                        ui.collapsing(t(Text::Details), |ui| {
                            ui.label(detail);
                        });
                    });
                }
            }
        });
        ui.add_space(8.0);
        theme::card(ui, |ui| {
            ui.weak(t(Text::Format));
            ui.weak(t(Text::Single));
            ui.weak(t(Text::Routing));
            if self.clips.is_empty() {
                ui.label(t(Text::Empty));
            }
            let mut remove = None;
            for (index, clip) in self.clips.iter_mut().enumerate() {
                ui.push_id(clip.id, |ui| {
                    egui::CollapsingHeader::new(format!("{}. {}", index + 1, clip.name))
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t(Text::Name));
                                ui.add(
                                    egui::TextEdit::singleline(&mut clip.name).desired_width(240.0),
                                );
                                if ui.button(t(Text::Play)).clicked() {
                                    self.engine.play(clip.clone());
                                }
                                if ui.small_button(t(Text::Remove)).clicked() {
                                    remove = Some(index);
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t(Text::File));
                                ui.add(egui::TextEdit::singleline(&mut clip.path).desired_width(
                                    (ui.available_width() - 210.0).clamp(180.0, 650.0),
                                ));
                                if ui.button(t(Text::Browse)).clicked() {
                                    match choose_file() {
                                        Ok(Some(path)) => {
                                            clip.path = path.clone();
                                            if let Some(name) = std::path::Path::new(&path)
                                                .file_stem()
                                                .and_then(|n| n.to_str())
                                            {
                                                clip.name = name.to_owned();
                                            }
                                        }
                                        Ok(None) => {}
                                        Err(e) => {
                                            self.notice = Some((Text::BrowseFailed, e.to_string()))
                                        }
                                    }
                                }
                            });
                            let selected = devices
                                .iter()
                                .find(|d| d.id == clip.device_id)
                                .map(|d| d.name.as_str())
                                .unwrap_or(t(Text::MissingDevice));
                            egui::ComboBox::from_label(t(Text::Output))
                                .selected_text(selected)
                                .width((ui.available_width() - 100.0).clamp(200.0, 680.0))
                                .show_ui(ui, |ui| {
                                    for device in devices {
                                        ui.selectable_value(
                                            &mut clip.device_id,
                                            device.id.clone(),
                                            &device.name,
                                        );
                                    }
                                });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(t(Text::Shortcut));
                                for (label, bit) in [("Ctrl", CTRL), ("Alt", ALT), ("Shift", SHIFT)]
                                {
                                    let mut on = clip.shortcut.modifiers & bit != 0;
                                    if ui.checkbox(&mut on, label).changed() {
                                        if on {
                                            clip.shortcut.modifiers |= bit
                                        } else {
                                            clip.shortcut.modifiers &= !bit
                                        }
                                    }
                                }
                                key_combo(ui, "trigger-key", &mut clip.shortcut.key);
                            });
                            ui.add(
                                egui::Slider::new(&mut clip.volume, 0.0..=1.0)
                                    .text(t(Text::Volume))
                                    .max_decimals(2),
                            );
                            let mut ptt = clip.ptt.is_some();
                            if ui.checkbox(&mut ptt, t(Text::Ptt)).changed() {
                                clip.ptt = ptt.then_some(PushToTalk {
                                    key: 0x7c,
                                    lead_ms: 120,
                                    tail_ms: 150,
                                });
                            }
                            if let Some(ptt) = &mut clip.ptt {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(t(Text::PttKey));
                                    key_combo(ui, "ptt-key", &mut ptt.key);
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(t(Text::Lead));
                                    ui.add(
                                        egui::DragValue::new(&mut ptt.lead_ms)
                                            .range(0..=3000)
                                            .suffix(" ms"),
                                    );
                                    ui.label(t(Text::Tail));
                                    ui.add(
                                        egui::DragValue::new(&mut ptt.tail_ms)
                                            .range(0..=3000)
                                            .suffix(" ms"),
                                    );
                                });
                                ui.weak(t(Text::PttHint));
                            }
                        });
                });
            }
            if let Some(index) = remove {
                self.clips.remove(index);
            }
        });
        if before != self.clips {
            self.dirty = true;
            self.engine.disable();
        }
    }
    pub fn shutdown(&mut self) {
        self.engine.shutdown();
    }
}
impl Drop for SoundboardUi {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn key_combo(ui: &mut egui::Ui, id: &str, key: &mut u16) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(soundboard::key_name(*key))
        .width(85.0)
        .show_ui(ui, |ui| {
            for candidate in std::iter::once(0x20)
                .chain(0x30..=0x39)
                .chain(0x41..=0x5a)
                .chain(0x70..=0x87)
                .filter(|&k| soundboard::allowed_key(k))
            {
                ui.selectable_value(key, candidate, soundboard::key_name(candidate));
            }
        });
}

fn choose_file() -> anyhow::Result<Option<String>> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut path = vec![0u16; 32768];
    let filter = "Audio (WAV, MP3, FLAC, OGG)\0*.wav;*.mp3;*.flac;*.ogg\0All files\0*.*\0\0"
        .encode_utf16()
        .collect::<Vec<_>>();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } != 0 {
        let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        return Ok(Some(String::from_utf16(&path[..end])?));
    }
    let error = unsafe { CommDlgExtendedError() };
    if error != 0 {
        anyhow::bail!("Windows file picker error 0x{error:08X}");
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_soundboard_messages_have_japanese_text() {
        assert!(
            JAPANESE_TEXT
                .iter()
                .all(|s| !s.is_empty() && !s.contains('\u{fffd}'))
        );
    }
}
