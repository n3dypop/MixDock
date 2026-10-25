#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Locale {
    English,
    Japanese,
}

impl Locale {
    pub fn system() -> Self {
        #[cfg(windows)]
        {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn GetUserDefaultUILanguage() -> u16;
            }
            // This Windows API takes no pointers and returns a LANGID value.
            if unsafe { GetUserDefaultUILanguage() } & 0x03ff == 0x11 {
                return Self::Japanese;
            }
        }
        Self::English
    }

    pub fn text(self, key: Key) -> &'static str {
        key.text(self)
    }

    pub fn format(self, key: Key, values: &[String]) -> String {
        let mut text = self.text(key).to_owned();
        for (index, value) in values.iter().enumerate() {
            text = text.replace(&format!("{{{index}}}"), value);
        }
        text
    }
}

#[derive(Clone, Debug)]
pub struct Message {
    key: Key,
    values: Vec<String>,
}

impl Message {
    pub fn new(key: Key, values: Vec<String>) -> Self {
        Self { key, values }
    }

    pub fn text(&self, locale: Locale) -> String {
        locale.format(self.key, &self.values)
    }
}

macro_rules! messages {
    ($($key:ident => ($english:literal, $japanese:literal)),* $(,)?) => {
        #[derive(Clone, Copy, Debug)]
        pub enum Key { $($key),* }

        impl Key {
            fn text(self, locale: Locale) -> &'static str {
                match (self, locale) {
                    $((Self::$key, Locale::English) => $english,
                      (Self::$key, Locale::Japanese) => $japanese),*
                }
            }
        }

        #[cfg(test)]
        pub(crate) const ALL_KEYS: &[Key] = &[$(Key::$key),*];
    }
}

messages! {
    Disconnect => ("Disconnect", "切断"),
    LivePreviewHint => ("Changes preview on the device immediately. Save accepts them; Revert or normal app exit restores unsaved values.", "変更はすぐに実機で試せます。保存で確定し、取り消し・通常終了で未保存の変更を戻します。"),
    SaveDevice => ("Save changes", "変更を保存"),
    RevertDevice => ("Revert changes", "変更を取り消す"),
    UnsavedCount => ("{0} unsaved parameters", "未保存の項目: {0}"),
    Synchronizing => ("Synchronizing", "反映中"),
    DeviceSaved => ("Changes saved and verified on the device.", "変更を保存し、実機の値を確認しました。"),
    DeviceReverted => ("Unsaved changes reverted on the device.", "未保存の変更を実機で元に戻しました。"),
    SaveFailed => ("Could not save changes: {0}", "変更を保存できませんでした: {0}"),
    RevertFailed => ("Could not restore changes: {0}", "変更を元に戻せませんでした: {0}"),
    DeviceDisconnected => ("Device disconnected", "デバイスが切断されました"),
    DeviceOperationFailed => ("Device operation failed; retry or revert the preview.", "実機への反映に失敗しました。再試行または取り消しを行ってください。"),
    Bank => ("Preset bank", "プリセットバンク"),
    BankNumber => ("Bank {0}", "バンク {0}"),
    ReadWaiting => ("Waiting for the actual device value", "実機の値を読み取っています"),
    RetryPreview => ("Retry preview", "反映を再試行"),
    PreviewFailed => ("Could not preview the change: {0}", "変更を実機に反映できませんでした: {0}"),
    UncertainPreview => ("Some changes are unconfirmed. Retry the affected preview or revert before saving.", "反映を確認できていない変更があります。該当項目で再試行するか、変更を取り消すと保存できます。"),
    MicSettings => ("Mic settings", "マイク設定"),
    MicEffects => ("Mic effects", "マイクエフェクト"),
    GameEffects => ("Game effects", "ゲームエフェクト"),
    MonitorSettings => ("Headphone monitor", "ヘッドホンモニター"),
    StreamingMixer => ("Streaming mixer", "配信ミキサー"),
    DeviceSettings => ("Device", "デバイス設定"),
    AdvancedSettings => ("Advanced", "詳細カタログ"),
    InputSettings => ("Input & level", "入力・音量"),
    FourBandEq => ("4-band EQ", "4 バンド EQ"),
    EqBand => ("Band {0}", "バンド {0}"),
    Shape => ("Shape", "フィルター形状"),
    TenBandEq => ("10-band EQ", "10 バンド EQ"),
    EffectButtons => ("Effect buttons", "エフェクトボタン"),
    VoiceChanger => ("Voice changer", "ボイスチェンジャー"),
    RadioTremolo => ("Radio / tremolo", "ラジオ・トレモロ"),
    Reverb => ("Reverb", "リバーブ"),
    ToneControl => ("Tone control", "トーン調整"),
    SoundEffect => ("Sound effect", "効果音"),
    Echo => ("Echo", "エコー"),
    ChatSpace => ("3D chat space", "3D チャット空間"),
    Surround => ("ZG surround", "ZG サラウンド"),
    FocusMode => ("Focus mode", "フォーカスモード"),
    MonitorMix => ("Monitor mix", "モニターミックス"),
    OutputSettings => ("Output & preview", "出力・試聴"),
    HdmiSettings => ("HDMI", "HDMI"),
    Lighting => ("LED brightness", "LED の明るさ"),
    LegacyEq => ("Legacy EQ", "旧 EQ"),
    InternalDsp => ("Internal DSP", "内部 DSP"),
    StateParameters => ("Names & state", "名称・内部状態"),
    BackupParameters => ("Backup storage", "バックアップ領域"),
    BackupOf => ("{0} (backup)", "{0}（バックアップ）"),
    OtherParameters => ("Other raw values", "その他の生値"),
    AllSections => ("All sections", "すべての項目"),
    StructureHint => ("Organized from the original ZG Controller screens. Search covers every category.", "元の ZG Controller の画面構成に沿って整理しています。検索は全カテゴリが対象です。"),
    CatalogueSource => ("Catalogue source", "カタログの読み込み元"),
    Category => ("Category", "カテゴリ"),
    Section => ("Section", "項目"),
    AdvancedHint => ("Legacy controls and internal storage from the DLL catalogue; public controls are in the other categories.", "DLL に含まれる旧設定・内部保存領域です。通常の操作項目は各カテゴリにあります。"),
    AudioTab => ("Audio & VST", "オーディオ・VST"),
    Soundboard => ("Soundboard", "サウンドボード"),
    Language => ("Language", "言語"),
    Licenses => ("Licenses", "ライセンス"),
    SignalPath => ("SIGNAL PATH", "シグナルパス"),
    Exclusive => ("WASAPI EXCLUSIVE", "WASAPI 排他"),
    Shared => ("SHARED PLAYBACK", "共有再生"),
    ShareOutput => ("Share devices with the soundboard and other playback", "サウンドボードや他の再生とデバイスを共有する"),
    ShareOutputHint => ("Enable when using the same output for the audio route and soundboard. Takes effect on restart; Windows mixing adds buffering.", "ルートとサウンドボードで同じ出力先を使う場合に有効にします。次の開始時に反映され、Windows のミキサーによるバッファが加わります。"),
    HeroTitle => ("Your sound, in focus.", "あなたの音を、思いのままに。"),
    HeroDescription => ("Shape the signal. Keep the shortest path one click away.", "音を整え、ワンクリックで最短の経路へ。"),
    Start => ("Start route", "ルートを開始"),
    Stop => ("Stop", "停止"),
    Active => ("Route active", "ルート稼働中"),
    Inactive => ("Route stopped", "ルート停止中"),
    AudioRoute => ("Audio route", "オーディオルート"),
    RouteDescription => ("Choose the input, output, and processing path.", "入力・出力と処理経路を選びます。"),
    Refresh => ("Refresh devices", "デバイスを更新"),
    DevicesFound => ("{0} capture / {1} render endpoints", "入力 {0} 件 / 出力 {1} 件"),
    DiscoveryFailed => ("Device discovery failed: capture={0}; render={1}", "デバイスを検出できませんでした。入力: {0} / 出力: {1}"),
    Capture => ("Capture", "入力"),
    Render => ("Render", "出力"),
    NotSelected => ("Not selected", "未選択"),
    SampleRate => ("Sample rate", "サンプルレート"),
    Quantum => ("Worker quantum", "処理ブロック"),
    HardBypass => ("Hard bypass", "ハードバイパス"),
    Compensated => ("Compensated bypass", "遅延補償バイパス"),
    Filtered => ("Filtered", "フィルター処理"),
    RestartHint => ("Route changes take effect the next time the route starts.", "経路の変更は、次にルートを開始したときに反映されます。"),
    FilterChain => ("Filter chain", "フィルターチェーン"),
    FilterDescription => ("Built-in filters and VST plugins process audio from top to bottom.", "内蔵フィルターと VST を上から順に適用します。"),
    AddBuiltin => ("Add built-in filter", "内蔵フィルターを追加"),
    Builtin => ("Built-in", "内蔵"),
    FilterSettings => ("Parameters", "パラメータ"),
    NoiseGate => ("Noise gate", "ノイズゲート"),
    ThreeBandEq => ("3-band EQ", "3 バンド EQ"),
    Polarity => ("Invert polarity", "極性反転"),
    OpenThreshold => ("Open threshold", "開くしきい値"),
    CloseThreshold => ("Close threshold", "閉じるしきい値"),
    GateThresholdHint => ("Thresholds move together if they cross, keeping close at or below open.", "しきい値が交差すると連動し、閉じる値が開く値を超えないように調整します。"),
    MakeupGain => ("Output gain", "出力ゲイン"),
    LowBand => ("Low · 200 Hz", "低域 · 200 Hz"),
    MidBand => ("Mid · 1 kHz", "中域 · 1 kHz"),
    HighBand => ("High · 5 kHz", "高域 · 5 kHz"),
    PolarityHint => ("Reverses the sign of every channel. No parameters.", "全チャンネルの信号の符号を反転します。調整項目はありません。"),
    LimiterHint => ("Sample-peak limiter without lookahead. No added buffering latency.", "先読みを使わないサンプルピーク・リミッターです。追加のバッファ遅延はありません。"),
    EqHint => ("Low/high shelves and a mid bell (Q 0.707). Flat at 0 dB.", "低域・高域はシェルフ、中域はベル型（Q 0.707）。0 dB ではフラットです。"),
    PluginPath => ("Path to a VST plugin", "VST プラグインのパス"),
    AddPlugin => ("Add plugin", "プラグインを追加"),
    EmptyChain => ("A clean starting point.", "ここから、音づくりを。"),
    EmptyChainHint => ("Add a built-in filter or VST2/VST3 effect, or start with hard bypass.", "内蔵フィルターや VST2 / VST3 を追加するか、ハードバイパスで開始できます。"),
    Up => ("Up", "上へ"),
    Down => ("Down", "下へ"),
    Probe => ("Scan", "スキャン"),
    Remove => ("Remove", "削除"),
    ScanSuccess => ("Plugin scanned successfully", "プラグインのスキャンが完了しました"),
    Classes => ("Classes: {0}", "クラス: {0}"),
    ScanFailed => ("Scan failed: {0}", "スキャン失敗: {0}"),
    Technical => ("Technical details", "技術情報"),
    Worker => ("Worker: {0}", "ワーカー: {0}"),
    Health => ("Signal health", "シグナルの状態"),
    HealthDescription => ("Live counters for the current route.", "現在のルートの計測値を表示します。"),
    State => ("State", "状態"),
    Starting => ("Starting", "開始中"),
    Running => ("Running", "稼働中"),
    Stopped => ("Stopped", "停止中"),
    Failed => ("Failed", "エラー"),
    Callbacks => ("Callbacks", "コールバック数"),
    Frames => ("Frames", "フレーム数"),
    PipelineLatency => ("Pipeline latency", "処理経路の遅延"),
    FrameCount => ("{0} frames", "{0} フレーム"),
    Fallbacks => ("Plugin fallbacks", "プラグイン代替処理数"),
    InvalidSamples => ("Invalid plugin samples", "無効サンプル数"),
    ClippedSamples => ("Clipped plugin samples", "クリップしたサンプル数"),
    Xruns => ("XRuns / discontinuities", "欠落・不連続回数"),
    RouteError => ("The audio route could not continue.", "オーディオルートを継続できませんでした。"),
    DeviceControl => ("DEVICE CONTROL", "デバイスコントロール"),
    Management => ("ZG01 management", "ZG01 の管理"),
    ManagementDescription => ("Explore your device and fine-tune its parameters.", "デバイスの設定を確認し、細かく調整します。"),
    Inspect => ("Inspect", "解析"),
    Connect => ("Connect", "接続"),
    SupportedApi => ("Supported hardware API", "対応するハードウェア API"),
    SupportedApiHint => ("MemAPI_ZG01.dll 2.0.0.21; complete binary fingerprint is verified before loading.", "MemAPI_ZG01.dll 2.0.0.21 に対応。読み込み前にファイル全体のハッシュを検証します。"),
    CatalogueReady => ("Supported binary; {0} named parameters", "対応バイナリを確認: {0} 個のパラメータ"),
    InspectFailed => ("Inspection failed: {0}", "解析失敗: {0}"),
    Connected => ("Connected; live ZG01 state is ready", "接続済み: ZG01 の状態を取得できます"),
    ConnectionFailed => ("Connection failed: {0}", "接続失敗: {0}"),
    NotReady => ("Device state is not ready. Catalogue editing is available; live reads and writes remain unavailable.", "デバイスの状態を取得できません。カタログの編集は利用できますが、実機への読み書きは利用できません。"),
    GetToKnow => ("Get to know your ZG01", "ZG01 の設定を確認しましょう"),
    InspectHint => ("Inspect a supported DLL to load its typed parameter catalogue.", "対応 DLL を解析すると、パラメータ一覧を表示できます。"),
    ParameterLibrary => ("Parameter library", "パラメータライブラリ"),
    Search => ("Search", "検索"),
    Read => ("Read", "読み取り"),
    ReadFailed => ("Read failed: {0}", "読み取り失敗: {0}"),
    Mic => ("Microphone", "マイク"),
    Game => ("Game", "ゲーム"),
    Voice => ("Voice", "ボイス"),
    Monitor => ("Monitor", "モニター"),
    Streaming => ("Streaming", "配信"),
    System => ("System", "システム"),
    Gate => ("Gate", "ゲート"),
    Compressor => ("Compressor", "コンプレッサー"),
    Limiter => ("Limiter", "リミッター"),
    Level => ("Level", "レベル"),
    Threshold => ("Threshold", "しきい値"),
    Attack => ("Attack", "アタック"),
    Release => ("Release", "リリース"),
    Hold => ("Hold", "ホールド"),
    Decay => ("Decay", "ディケイ"),
    Ratio => ("Ratio", "比率"),
    Knee => ("Knee", "ニー"),
    Gain => ("Gain", "ゲイン"),
    Frequency => ("Frequency", "周波数"),
    Quality => ("Q", "Q"),
    Mute => ("Mute", "ミュート"),
    OnOff => ("On / Off", "ON / OFF"),
    Phantom => ("48 V phantom power", "48 V ファンタム電源"),
    Draft => ("Draft value", "編集値"),
    On => ("On", "ON"),
    Off => ("Off", "OFF"),
    Reset => ("Reset to default", "既定値に戻す"),
    Increment => ("Increase by 1; hold Shift for 10", "1 増やす（Shift を押しながらで 10）"),
    Decrement => ("Decrease by 1; hold Shift for 10", "1 減らす（Shift を押しながらで 10）"),
    ModifiedOnly => ("Edited only", "編集した項目のみ"),
    Modified => ("Edited", "編集済み"),
    Results => ("{0} parameters", "{0} 個のパラメータ"),
    NoResults => ("No matching parameters. Clear search or choose another group.", "該当する項目がありません。検索を消去するか、グループを変更してください。"),
    ChooseParameter => ("Select a parameter", "パラメータを選択"),
    ChooseParameterHint => ("Choose an item in the library to open its controls.", "一覧から項目を選ぶと、調整用のコントロールが表示されます。"),
    Offline => ("Offline catalogue", "オフラインカタログ"),
    OfflineHint => ("Connect to preview changes on the device. Offline edits stay local.", "接続すると実機で変更を試せます。オフラインでの編集は実機に反映されません。"),
    RawValues => ("Raw range {0} to {1} · default {2}", "内部値 {0} ～ {1} ・ 既定値 {2}"),
    LastRead => ("Last read: {0}", "最後に読み取った値: {0}"),
    NoRead => ("No value read from hardware yet", "実機からの値はまだ読み取っていません"),
    Clear => ("Clear", "クリア"),
    SearchHint => ("ID, vendor name, or parameter name", "ID・内部名・日本語名で検索"),
    FaderHint => ("Drag the fader. Arrow keys adjust by 1; Page Up/Down by 10. Home/End select the limits.", "フェーダーをドラッグして調整。矢印キーで 1、Page Up/Down で 10、Home/End で最小・最大に移動します。"),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_has_both_locales_and_matching_placeholders() {
        for &key in ALL_KEYS {
            let english = Locale::English.text(key);
            let japanese = Locale::Japanese.text(key);
            assert!(!english.is_empty() && !japanese.is_empty());
            assert!(!english.contains('\u{fffd}') && !japanese.contains('\u{fffd}'));
            for index in 0..4 {
                let placeholder = format!("{{{index}}}");
                assert_eq!(
                    english.contains(&placeholder),
                    japanese.contains(&placeholder),
                    "{key:?}"
                );
            }
        }
    }

    #[test]
    fn stored_status_changes_language_without_being_recreated() {
        let status = Message::new(Key::DevicesFound, vec!["7".into(), "6".into()]);
        assert_eq!(
            status.text(Locale::English),
            "7 capture / 6 render endpoints"
        );
        assert_eq!(status.text(Locale::Japanese), "入力 7 件 / 出力 6 件");
    }
}
