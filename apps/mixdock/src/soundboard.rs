//! User-configured file playback, global shortcuts and scoped push-to-talk.
//! Audio/device/keyboard work stays off the UI and realtime filter threads.
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error as DecodeError,
    formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        MOD_NOREPEAT, RegisterHotKey, SendInput, UnregisterHotKey,
    },
    WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY},
};

const MAX_SAMPLES: usize = 64 * 1024 * 1024;
pub const CTRL: u32 = 2;
pub const ALT: u32 = 1;
pub const SHIFT: u32 = 4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub modifiers: u32,
    pub key: u16,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PushToTalk {
    pub key: u16,
    pub lead_ms: u32,
    pub tail_ms: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub device_id: String,
    pub shortcut: Shortcut,
    pub ptt: Option<PushToTalk>,
    pub volume: f32,
}

impl Clip {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            name: format!("Sound {id}"),
            path: String::new(),
            device_id: String::new(),
            shortcut: Shortcut {
                modifiers: CTRL | ALT,
                key: 0x74 + (id.saturating_sub(1) % 7) as u16,
            },
            ptt: None,
            volume: 0.7,
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.path.trim().is_empty() {
            bail!("Choose an audio file");
        }
        if self.device_id.is_empty() {
            bail!("Choose an output device");
        }
        if !self.volume.is_finite() || !(0.0..=1.0).contains(&self.volume) {
            bail!("Volume must be in 0..=1");
        }
        if self.shortcut.modifiers & !(CTRL | ALT | SHIFT) != 0 || !allowed_key(self.shortcut.key) {
            bail!("Invalid shortcut key");
        }
        if let Some(ptt) = &self.ptt {
            if !allowed_key(ptt.key) || ptt.key == self.shortcut.key {
                bail!("PTT must use a different non-modifier key");
            }
            if ptt.lead_ms > 3000 || ptt.tail_ms > 3000 {
                bail!("PTT timing must be in 0..=3000 ms");
            }
        }
        Ok(())
    }
}

pub fn allowed_key(key: u16) -> bool {
    key == 0x20
        || (0x30..=0x39).contains(&key)
        || (0x41..=0x5a).contains(&key)
        || ((0x70..=0x87).contains(&key) && key != 0x7b)
}

pub fn key_name(key: u16) -> String {
    match key {
        0x20 => "Space".into(),
        0x30..=0x39 | 0x41..=0x5a => char::from_u32(key as u32).unwrap().to_string(),
        0x70..=0x87 => format!("F{}", key - 0x6f),
        _ => format!("0x{key:02X}"),
    }
}

pub fn validate_set(clips: &[Clip]) -> Result<()> {
    let mut ids = HashSet::new();
    let mut shortcuts = HashSet::new();
    for clip in clips {
        clip.validate().with_context(|| clip.name.clone())?;
        if !ids.insert(clip.id) {
            bail!("Duplicate sound identifier");
        }
        if !shortcuts.insert((clip.shortcut.modifiers, clip.shortcut.key)) {
            bail!("Duplicate global shortcut");
        }
    }
    for clip in clips {
        if let Some(ptt) = &clip.ptt
            && clips.iter().any(|c| c.shortcut.key == ptt.key)
        {
            bail!("A PTT key conflicts with a sound shortcut");
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Settings {
    version: u32,
    clips: Vec<Clip>,
}

pub fn settings_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("MixDock")
        .join("soundboard.json")
}

pub fn load_settings(path: &Path) -> Result<Vec<Clip>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    if bytes.len() > 1024 * 1024 {
        bail!("Sound settings exceed 1 MiB");
    }
    let settings: Settings = serde_json::from_slice(&bytes)?;
    if settings.version != 1 || settings.clips.len() > 128 {
        bail!("Unsupported sound settings");
    }
    // Incomplete drafts may be saved. Validate bounded fields before they run.
    Ok(settings.clips)
}

pub fn save_settings(path: &Path, clips: &[Clip]) -> Result<()> {
    if clips.len() > 128 {
        bail!("A maximum of 128 sounds is supported");
    }
    let directory = path.parent().context("Invalid settings directory")?;
    fs::create_dir_all(directory)?;
    let bytes = serde_json::to_vec_pretty(&Settings {
        version: 1,
        clips: clips.to_vec(),
    })?;
    if bytes.len() > 1024 * 1024 {
        bail!("Sound settings exceed 1 MiB");
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes)?;
    // MoveFileEx replaces the destination atomically on Windows, including
    // on a second save. A failed replacement leaves the previous file intact.
    use std::os::windows::ffi::OsStrExt;
    let from = temporary
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let to = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    Loading,
    Playing,
    Complete,
    Stopped,
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub phase: Phase,
    pub name: String,
    pub detail: String,
    pub hotkeys_enabled: bool,
}

enum Command {
    Play(Clip),
    Stop,
    Register(Vec<Clip>),
    Disable,
    Shutdown,
}
struct Active {
    cancel: Arc<AtomicBool>,
    handle: thread::JoinHandle<()>,
}
impl Active {
    fn stop(self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.handle.join();
    }
}

pub struct Soundboard {
    commands: mpsc::Sender<Command>,
    status: Arc<Mutex<Status>>,
    manager: Option<thread::JoinHandle<()>>,
}

impl Soundboard {
    pub fn new() -> Self {
        let (commands, receiver) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        let manager = thread::Builder::new()
            .name("mixdock-sounds".into())
            .spawn(move || manager(receiver, shared))
            .expect("start soundboard controller");
        Self {
            commands,
            status,
            manager: Some(manager),
        }
    }
    pub fn status(&self) -> Status {
        self.status.lock().clone()
    }
    pub fn play(&self, clip: Clip) {
        let _ = self.commands.send(Command::Play(clip));
    }
    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }
    pub fn enable(&self, clips: Vec<Clip>) {
        let _ = self.commands.send(Command::Register(clips));
    }
    pub fn disable(&self) {
        let _ = self.commands.send(Command::Disable);
    }
    pub fn shutdown(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(manager) = self.manager.take() {
            let _ = manager.join();
        }
    }
}
impl Drop for Soundboard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn manager(receiver: mpsc::Receiver<Command>, status: Arc<Mutex<Status>>) {
    let mut active: Option<Active> = None;
    let mut registered: Vec<(i32, Clip)> = Vec::new();
    loop {
        let mut command = match receiver.recv_timeout(Duration::from_millis(10)) {
            Ok(c) => Some(c),
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Command::Shutdown),
            Err(_) => None,
        };
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if message.message == WM_HOTKEY
                && command.is_none()
                && let Some((_, clip)) = registered
                    .iter()
                    .find(|(id, _)| *id as usize == message.wParam)
            {
                command = Some(Command::Play(clip.clone()));
            }
        }
        if active.as_ref().is_some_and(|job| job.handle.is_finished())
            && let Some(job) = active.take()
        {
            let _ = job.handle.join();
        }
        match command {
            Some(Command::Shutdown) => {
                if let Some(job) = active.take() {
                    job.stop();
                }
                unregister(&mut registered);
                break;
            }
            Some(Command::Stop) => {
                if let Some(job) = active.take() {
                    job.stop();
                }
                status.lock().phase = Phase::Stopped;
            }
            Some(Command::Disable) => {
                unregister(&mut registered);
                status.lock().hotkeys_enabled = false;
            }
            Some(Command::Register(clips)) => {
                unregister(&mut registered);
                status.lock().hotkeys_enabled = false;
                let result = (|| -> Result<()> {
                    validate_set(&clips)?;
                    for (index, clip) in clips.into_iter().enumerate() {
                        let id = 0x1000 + index as i32;
                        if unsafe {
                            RegisterHotKey(
                                std::ptr::null_mut(),
                                id,
                                clip.shortcut.modifiers | MOD_NOREPEAT,
                                clip.shortcut.key as u32,
                            )
                        } == 0
                        {
                            bail!(
                                "{}: {} ({})",
                                clip.name,
                                "Shortcut is in use or unavailable",
                                std::io::Error::last_os_error()
                            );
                        }
                        registered.push((id, clip));
                    }
                    Ok(())
                })();
                match result {
                    Ok(()) => {
                        let mut s = status.lock();
                        s.hotkeys_enabled = !registered.is_empty();
                        s.detail.clear();
                    }
                    Err(e) => {
                        unregister(&mut registered);
                        status.lock().detail = format!("{e:#}");
                    }
                }
            }
            Some(Command::Play(clip)) => {
                if let Some(job) = active.take() {
                    job.stop();
                }
                let cancel = Arc::new(AtomicBool::new(false));
                let stop = cancel.clone();
                let state = status.clone();
                {
                    let mut s = state.lock();
                    s.phase = Phase::Loading;
                    s.name = clip.name.clone();
                    s.detail.clear();
                }
                match thread::Builder::new()
                    .name("mixdock-clip".into())
                    .spawn(move || {
                        let outcome =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                play_clip(&clip, &stop, &state)
                            }));
                        let mut s = state.lock();
                        match outcome {
                            Ok(Ok(())) => {
                                s.phase = if stop.load(Ordering::Acquire) {
                                    Phase::Stopped
                                } else {
                                    Phase::Complete
                                }
                            }
                            Ok(Err(e)) => {
                                s.phase = Phase::Failed;
                                s.detail = format!("{e:#}");
                            }
                            Err(_) => {
                                s.phase = Phase::Failed;
                                s.detail = "Playback thread failed".into();
                            }
                        }
                    }) {
                    Ok(handle) => active = Some(Active { cancel, handle }),
                    Err(e) => {
                        let mut s = status.lock();
                        s.phase = Phase::Failed;
                        s.detail = e.to_string();
                    }
                }
            }
            None => {}
        }
    }
}

fn unregister(registered: &mut Vec<(i32, Clip)>) {
    for (id, _) in registered.drain(..) {
        unsafe { UnregisterHotKey(std::ptr::null_mut(), id) };
    }
}

struct Decoded {
    samples: Vec<f32>,
    rate: u32,
    channels: usize,
}
fn decode(stream: MediaSourceStream, hint: &Hint, cancel: &AtomicBool) -> Result<Decoded> {
    let mut format = symphonia::default::get_probe()
        .format(
            hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )?
        .format;
    let track = format
        .default_track()
        .context("No audio track in this file")?;
    let id = track.id;
    let mut decoder =
        symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;
    let mut samples = Vec::new();
    let mut shape = None;
    loop {
        if cancel.load(Ordering::Acquire) {
            bail!("Playback canceled");
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(DecodeError::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id() != id {
            continue;
        }
        let audio = decoder.decode(&packet)?;
        let spec = *audio.spec();
        let channels = spec.channels.count();
        if !(1..=2).contains(&channels) || !(8000..=384000).contains(&spec.rate) {
            bail!("Only mono/stereo audio at 8–384 kHz is supported");
        }
        if shape.is_some_and(|s| s != (spec.rate, channels)) {
            bail!("Audio format changes mid-file");
        }
        shape = Some((spec.rate, channels));
        let mut buffer = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
        buffer.copy_interleaved_ref(audio);
        if samples.len() + buffer.len() > MAX_SAMPLES {
            bail!("Decoded audio exceeds the 256 MiB clip limit");
        }
        samples.extend(buffer.samples().iter().map(|s| {
            if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        }));
    }
    let (rate, channels) = shape.context("Audio file is empty")?;
    if samples.is_empty() {
        bail!("Audio file is empty");
    }
    Ok(Decoded {
        samples,
        rate,
        channels,
    })
}

trait KeyIo {
    fn is_down(&self, key: u16) -> bool;
    fn send(&self, key: u16, down: bool) -> Result<()>;
}
struct WindowsKeys;
impl KeyIo for WindowsKeys {
    fn is_down(&self, key: u16) -> bool {
        (unsafe { GetAsyncKeyState(key as i32) }) < 0
    }
    fn send(&self, key: u16, down: bool) -> Result<()> {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    wScan: 0,
                    dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        if unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) } != 1 {
            bail!(
                "PTT key input failed (the game may run with higher privileges): {}",
                std::io::Error::last_os_error()
            );
        }
        Ok(())
    }
}
struct HeldKey<'a, K: KeyIo> {
    io: &'a K,
    key: u16,
    owned: bool,
}
impl<'a, K: KeyIo> HeldKey<'a, K> {
    fn acquire(io: &'a K, key: u16) -> Result<Self> {
        let owned = !io.is_down(key);
        if owned {
            io.send(key, true)?;
        }
        Ok(Self { io, key, owned })
    }
    fn release(&mut self) -> Result<()> {
        if self.owned {
            self.io.send(self.key, false)?;
            self.owned = false;
        }
        Ok(())
    }
}
impl<K: KeyIo> Drop for HeldKey<'_, K> {
    fn drop(&mut self) {
        if self.owned {
            for _ in 0..3 {
                if self.release().is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

fn pause(ms: u32, cancel: &AtomicBool) -> bool {
    let deadline = Instant::now() + Duration::from_millis(ms.into());
    while Instant::now() < deadline {
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        thread::sleep(Duration::from_millis(3));
    }
    !cancel.load(Ordering::Acquire)
}

fn play_clip(clip: &Clip, cancel: &AtomicBool, status: &Mutex<Status>) -> Result<()> {
    clip.validate()?;
    let mut hint = Hint::new();
    if let Some(extension) = Path::new(&clip.path).extension().and_then(|x| x.to_str()) {
        hint.with_extension(extension);
    }
    let audio = decode(
        MediaSourceStream::new(
            Box::new(fs::File::open(&clip.path).context("Open audio file")?),
            Default::default(),
        ),
        &hint,
        cancel,
    )?;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    wasapi::initialize_mta()
        .ok()
        .context("Initialize audio COM")?;
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            wasapi::deinitialize();
        }
    }
    let _com = Com;
    let device = DeviceEnumerator::new()?
        .get_device(&clip.device_id)
        .context("Open selected output device")?;
    let mut client = device.get_iaudioclient()?;
    let format = WaveFormat::new(
        32,
        32,
        &SampleType::Float,
        audio.rate as usize,
        audio.channels,
        None,
    );
    client
        .initialize_client(
            &format,
            &Direction::Render,
            &StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: 200_000,
            },
        )
        .context("Open shared playback (an exclusive route may occupy this device)")?;
    let render = client.get_audiorenderclient()?;
    let mut bytes = Vec::with_capacity(audio.samples.len() * 4);
    for sample in audio.samples {
        bytes.extend_from_slice(&(sample * clip.volume).to_le_bytes());
    }
    let keys = WindowsKeys;
    let mut held = clip
        .ptt
        .as_ref()
        .map(|ptt| HeldKey::acquire(&keys, ptt.key))
        .transpose()?;
    let outcome = (|| -> Result<()> {
        if let Some(ptt) = &clip.ptt
            && !pause(ptt.lead_ms, cancel)
        {
            return Ok(());
        }
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let frame_bytes = audio.channels * 4;
        let frames = bytes.len() / frame_bytes;
        let mut at = 0;
        let available = client.get_available_space_in_frames()? as usize;
        let first = available.min(frames);
        render.write_to_device(first, &bytes[..first * frame_bytes], None)?;
        at += first;
        client.start_stream()?;
        // Stopping the stream on every exit also discards queued audio before PTT
        // is released, including on cancel/device loss/unwind.
        struct Stream<'a>(&'a wasapi::AudioClient);
        impl Drop for Stream<'_> {
            fn drop(&mut self) {
                let _ = self.0.stop_stream();
                let _ = self.0.reset_stream();
            }
        }
        let stream = Stream(&client);
        status.lock().phase = Phase::Playing;
        while at < frames && !cancel.load(Ordering::Acquire) {
            let count = (client.get_available_space_in_frames()? as usize).min(frames - at);
            if count > 0 {
                render.write_to_device(
                    count,
                    &bytes[at * frame_bytes..(at + count) * frame_bytes],
                    None,
                )?;
                at += count;
            }
            thread::sleep(Duration::from_millis(3));
        }
        while !cancel.load(Ordering::Acquire) && client.get_current_padding()? > 0 {
            thread::sleep(Duration::from_millis(3));
        }
        drop(stream);
        if let Some(ptt) = &clip.ptt
            && !cancel.load(Ordering::Acquire)
        {
            pause(ptt.tail_ms, cancel);
        }
        Ok(())
    })();
    let release = held.as_mut().map(HeldKey::release).transpose();
    match (outcome, release) {
        (Err(audio), Err(key)) => bail!("{audio:#}; PTT release also failed: {key:#}"),
        (Err(error), _) | (_, Err(error)) => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    struct Keys {
        down: bool,
        events: RefCell<Vec<bool>>,
    }
    impl KeyIo for Keys {
        fn is_down(&self, _: u16) -> bool {
            self.down
        }
        fn send(&self, _: u16, down: bool) -> Result<()> {
            self.events.borrow_mut().push(down);
            Ok(())
        }
    }
    #[test]
    fn ptt_releases_on_error_unwind_and_preserves_already_held_keys() {
        let keys = Keys {
            down: false,
            events: RefCell::new(Vec::new()),
        };
        let result = (|| -> Result<()> {
            let _held = HeldKey::acquire(&keys, 0x7c)?;
            bail!("Audio failed")
        })();
        assert!(result.is_err());
        assert_eq!(*keys.events.borrow(), [true, false]);
        let keys = Keys {
            down: false,
            events: RefCell::new(Vec::new()),
        };
        let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = HeldKey::acquire(&keys, 0x7c).unwrap();
            panic!("playback panic");
        }));
        assert!(unwind.is_err());
        assert_eq!(*keys.events.borrow(), [true, false]);
        let keys = Keys {
            down: true,
            events: RefCell::new(Vec::new()),
        };
        {
            let _held = HeldKey::acquire(&keys, 0x7c).unwrap();
        }
        assert!(keys.events.borrow().is_empty());
    }
    #[test]
    fn rejected_shortcuts_and_ptt_conflicts_cannot_be_enabled() {
        let mut clip = Clip::new(1);
        clip.path = "voice.wav".into();
        clip.device_id = "device".into();
        assert!(validate_set(&[clip.clone()]).is_ok());
        assert!(validate_set(&[clip.clone(), clip.clone()]).is_err());
        clip.ptt = Some(PushToTalk {
            key: clip.shortcut.key,
            lead_ms: 100,
            tail_ms: 150,
        });
        assert!(clip.validate().is_err());
        clip.ptt.as_mut().unwrap().key = 0x11;
        assert!(clip.validate().is_err());
    }
    #[test]
    fn pcm_wav_decodes_exact_samples_and_cancellation_is_bounded() {
        let values = [0i16, 16384, -16384, 32767];
        let size = values.len() * 2;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + size as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&96000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(size as u32).to_le_bytes());
        for x in values {
            wav.extend_from_slice(&x.to_le_bytes());
        }
        let stream = || {
            MediaSourceStream::new(
                Box::new(std::io::Cursor::new(wav.clone())),
                Default::default(),
            )
        };
        let audio = decode(stream(), &Hint::new(), &AtomicBool::new(false)).unwrap();
        assert_eq!(audio.channels, 1);
        assert_eq!(audio.rate, 48000);
        assert_eq!(&audio.samples[..3], &[0., 0.5, -0.5]);
        assert!(decode(stream(), &Hint::new(), &AtomicBool::new(true)).is_err());
    }
    #[test]
    fn cancellation_interrupts_ptt_lead_or_tail_without_waiting_for_full_delay() {
        let cancel = AtomicBool::new(true);
        let start = Instant::now();
        assert!(!pause(3000, &cancel));
        assert!(start.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn explicit_save_can_replace_settings_without_losing_unicode_paths() {
        let directory = std::env::temp_dir().join(format!(
            "mixdock-soundboard-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = directory.join("sounds.json");
        let mut clip = Clip::new(1);
        clip.name = "効果音".into();
        clip.path = "D:\\音源\\声.wav".into();
        clip.device_id = "endpoint".into();
        save_settings(&path, &[clip.clone()]).unwrap();
        clip.volume = 0.25;
        clip.ptt = Some(PushToTalk {
            key: 0x7c,
            lead_ms: 120,
            tail_ms: 200,
        });
        save_settings(&path, &[clip.clone()]).unwrap();
        assert_eq!(load_settings(&path).unwrap(), [clip]);
        assert!(!path.with_extension("json.tmp").exists());
        fs::remove_file(path).unwrap();
        fs::remove_dir(directory).unwrap();
    }
}
