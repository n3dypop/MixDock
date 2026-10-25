//! One control-thread session. Only device replies establish live values.
use super::{
    bulk::BulkTransport,
    protocol::{DecodedEvent, Protocol},
    transaction::{Device, EditSession, ParameterKey, PendingChange},
    *,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default)]
pub struct SessionState {
    pub connected: bool,
    pub device_name: String,
    pub values: BTreeMap<ParameterKey, u32>,
    pub pending: BTreeMap<ParameterKey, PendingChange>,
    pub requested: BTreeMap<ParameterKey, u32>,
    pub inflight: BTreeSet<ParameterKey>,
    pub banks: BTreeMap<u16, u16>,
    pub generation: u64,
    pub error: Option<String>,
    pub busy: bool,
}
#[derive(Default)]
struct Shared {
    state: SessionState,
    revisions: BTreeMap<ParameterKey, u64>,
    next: u64,
    barriers: u32,
}
enum Command {
    Read(ParameterKey, u64),
    Preview(ParameterKey, u32, u64),
    Save,
    Revert,
    Close(mpsc::Sender<Result<(), String>>),
}

pub struct Session {
    parameters: Vec<Parameter>,
    shared: Arc<Mutex<Shared>>,
    sender: mpsc::Sender<Command>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Session {
    pub fn connect(path: impl AsRef<Path>) -> Result<Self, ZgError> {
        let inspection = inspect(path.as_ref())?;
        let path = inspection.path.clone();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let state = Arc::clone(&shared);
        let (sender, receiver) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("MixDock ZG01 control".into())
            .spawn(move || {
                let opened = Backend::open(&path);
                match opened {
                    Ok(backend) => {
                        let mut edit = EditSession::new(backend);
                        {
                            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                            s.state.connected = true;
                            s.state.device_name = edit.device().transport.name.clone();
                            s.state.values = edit.device().values.clone();
                            s.state.banks = edit.device().banks.clone();
                        }
                        let _ = ready_tx.send(Ok(()));
                        run(&mut edit, receiver, &state);
                        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                        s.state.connected = false;
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.to_string()));
                    }
                }
            })
            .map_err(|error| ZgError::Transport(error.to_string()))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                parameters: inspection.parameters,
                shared,
                sender,
                worker: Some(worker),
            }),
            result => {
                let _ = worker.join();
                Err(ZgError::Transport(match result {
                    Ok(Err(error)) => error,
                    _ => "device initialization thread stopped".into(),
                }))
            }
        }
    }
    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }
    pub fn state(&self) -> SessionState {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .clone()
    }
    fn submit(&self, key: ParameterKey, value: Option<u32>) -> Result<(), ZgError> {
        let mut state = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if !state.state.connected {
            return Err(ZgError::NotReady);
        }
        let parameter = self
            .parameters
            .iter()
            .find(|p| p.id == key.id)
            .ok_or(ZgError::UnknownParameter(key.id))?;
        if key.index >= *state.state.banks.get(&key.id).unwrap_or(&1) {
            return Err(ZgError::Protocol("invalid bank".into()));
        }
        if let Some(value) = value
            && !(parameter.minimum..=parameter.maximum).contains(&value)
        {
            return Err(ZgError::ValueOutOfRange {
                id: key.id,
                value,
                minimum: parameter.minimum,
                maximum: parameter.maximum,
            });
        }
        state.next = state.next.wrapping_add(1);
        let revision = state.next;
        state.revisions.insert(key, revision);
        state.state.inflight.insert(key);
        if let Some(value) = value {
            state.state.requested.insert(key, value);
        }
        let command = match value {
            Some(value) => Command::Preview(key, value, revision),
            None => Command::Read(key, revision),
        };
        if self.sender.send(command).is_err() {
            state.state.inflight.remove(&key);
            state.state.connected = false;
            return Err(ZgError::NotReady);
        }
        Ok(())
    }
    pub fn request_read(&self, id: u16, index: u16) -> Result<(), ZgError> {
        self.submit(ParameterKey::new(id, index), None)
    }
    pub fn preview(&self, id: u16, index: u16, value: u32) -> Result<(), ZgError> {
        self.submit(ParameterKey::new(id, index), Some(value))
    }
    pub fn read(&self, id: u16) -> Result<u32, ZgError> {
        self.state()
            .values
            .get(&ParameterKey::new(id, 0))
            .copied()
            .ok_or(ZgError::NotReady)
    }
    pub fn write(&self, id: u16, value: u32) -> Result<(), ZgError> {
        self.preview(id, 0, value)
    }
    fn barrier(&self, command: Command) -> Result<(), ZgError> {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if !s.state.connected {
            return Err(ZgError::NotReady);
        }
        s.state.busy = true;
        s.barriers = s.barriers.saturating_add(1);
        if self.sender.send(command).is_err() {
            s.barriers = s.barriers.saturating_sub(1);
            s.state.busy = s.barriers > 0;
            return Err(ZgError::NotReady);
        }
        Ok(())
    }
    pub fn save(&self) -> Result<(), ZgError> {
        self.barrier(Command::Save)
    }
    pub fn revert(&self) -> Result<(), ZgError> {
        self.barrier(Command::Revert)
    }
    pub fn shutdown(&mut self) -> Result<(), ZgError> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        let (reply, answer) = mpsc::channel();
        let sent = self.sender.send(Command::Close(reply));
        let result = if sent.is_ok() {
            answer
                .recv()
                .unwrap_or_else(|_| Err("control thread stopped before rollback".into()))
        } else {
            Err("control thread already stopped".into())
        };
        let _ = worker.join();
        result.map_err(ZgError::Transport)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn run(
    edit: &mut EditSession<Backend>,
    receiver: mpsc::Receiver<Command>,
    shared: &Arc<Mutex<Shared>>,
) {
    let mut deferred = None;
    loop {
        let first = match deferred.take() {
            Some(command) => command,
            None => match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(command) => command,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Err(error) = edit.device_mut().poll(Duration::ZERO) {
                        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                        s.state.error = Some(error.to_string());
                    }
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    s.state.connected = edit.device().transport.is_connected();
                    s.state.values = edit.device().values.clone();
                    continue;
                }
            },
        };
        let is_barrier = matches!(&first, Command::Save | Command::Revert);
        let mut completed = Vec::new();
        let result = match first {
            Command::Preview(key, value, revision) => {
                // Coalesce consecutive edits, but never cross a Save/Revert barrier.
                let (newest, barrier) = coalesce_previews(key, value, revision, &receiver);
                deferred = barrier;
                let mut errors = Vec::new();
                for (key, (value, revision)) in newest {
                    if let Err(error) = edit.preview(key, value) {
                        errors.push(error);
                    }
                    completed.push((key, revision));
                }
                if errors.is_empty() {
                    Ok(())
                } else {
                    Err(errors.join("; "))
                }
            }
            Command::Read(key, revision) => {
                completed.push((key, revision));
                edit.device_mut()
                    .query(key)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
            Command::Save => edit.save(),
            Command::Revert => {
                let result = edit.revert();
                if result.is_ok() {
                    edit.device_mut().finish_edit().map_err(|e| e.to_string())
                } else {
                    result
                }
            }
            Command::Close(reply) => {
                let result = edit
                    .revert()
                    .and_then(|()| edit.device_mut().finish_edit().map_err(|e| e.to_string()));
                let _ = reply.send(result);
                break;
            }
        };
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        for (key, revision) in completed {
            if s.revisions.get(&key) == Some(&revision) {
                s.state.inflight.remove(&key);
                s.revisions.remove(&key);
            }
        }
        s.state.values = edit.device().values.clone();
        s.state.pending = edit.pending().clone();
        if is_barrier && result.is_ok() {
            s.state.requested.clear();
        }
        s.state.connected = edit.device().transport.is_connected();
        s.state.error = result.err();
        s.state.generation = s.state.generation.wrapping_add(1);
        if is_barrier {
            s.barriers = s.barriers.saturating_sub(1);
        }
        s.state.busy = s.barriers > 0;
    }
}

type PreviewBatch = BTreeMap<ParameterKey, (u32, u64)>;
fn coalesce_previews(
    key: ParameterKey,
    value: u32,
    revision: u64,
    receiver: &mpsc::Receiver<Command>,
) -> (PreviewBatch, Option<Command>) {
    let mut newest = BTreeMap::from([(key, (value, revision))]);
    for _ in 0..512 {
        match receiver.try_recv() {
            Ok(Command::Preview(key, value, revision)) => {
                newest.insert(key, (value, revision));
            }
            Ok(barrier) => return (newest, Some(barrier)),
            Err(_) => break,
        }
    }
    (newest, None)
}

struct Backend {
    protocol: Protocol,
    transport: BulkTransport,
    frames: Vec<u8>,
    values: BTreeMap<ParameterKey, u32>,
    banks: BTreeMap<u16, u16>,
    originals: BTreeMap<ParameterKey, u32>,
    staged: BTreeMap<ParameterKey, u32>,
    journal: PathBuf,
}
impl Backend {
    fn open(path: &Path) -> Result<Self, ZgError> {
        let protocol = Protocol::open(path)?;
        let transport = BulkTransport::open()?;
        let mut banks = BTreeMap::new();
        for parameter in protocol.parameters() {
            banks.insert(parameter.id, protocol.bank_count(parameter.id)?);
        }
        let journal = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("MixDock")
            .join(format!("zg01-preview-{}.json", transport.identity));
        let mut backend = Self {
            protocol,
            transport,
            frames: Vec::new(),
            values: BTreeMap::new(),
            banks,
            originals: BTreeMap::new(),
            staged: BTreeMap::new(),
            journal,
        };
        // A fresh parameter reply, not a DLL default, establishes readiness.
        backend.query(ParameterKey::new(260, 0))?;
        backend.recover()?;
        Ok(backend)
    }
    fn poll(&mut self, timeout: Duration) -> Result<(), ZgError> {
        for packet in self.transport.receive(timeout)? {
            for byte in packet {
                if byte == 0xf0 {
                    self.frames.clear();
                }
                if self.frames.is_empty() && byte != 0xf0 {
                    continue;
                }
                self.frames.push(byte);
                if self.frames.len() > 2 * 1024 * 1024 {
                    self.frames.clear();
                    return Err(ZgError::Protocol("oversized SysEx stream".into()));
                }
                if byte == 0xf7 {
                    let decoded = self.protocol.parse(&self.frames);
                    self.frames.clear();
                    if let Ok(DecodedEvent::Parameter {
                        id,
                        index,
                        element: 0,
                        value,
                        ..
                    }) = decoded
                    {
                        let key = ParameterKey::new(id, index);
                        if self.protocol.write_local_indexed(id, index, value).is_ok() {
                            self.values.insert(key, value);
                        }
                    }
                }
            }
        }
        Ok(())
    }
    fn query(&mut self, key: ParameterKey) -> Result<u32, ZgError> {
        if !self.transport.is_connected() {
            return Err(ZgError::NotReady);
        }
        self.poll(Duration::ZERO)?;
        self.values.remove(&key);
        let frame = self.protocol.parameter_request(key.id, key.index)?;
        self.transport.send(&frame)?;
        let deadline = Instant::now() + Duration::from_millis(1200);
        while Instant::now() < deadline {
            self.poll(Duration::from_millis(20))?;
            if let Some(value) = self.values.get(&key) {
                return Ok(*value);
            }
            if !self.transport.is_connected() {
                return Err(ZgError::NotReady);
            }
        }
        Err(ZgError::Transport(format!(
            "device did not reply to parameter {} bank {}",
            key.id, key.index
        )))
    }
    fn finish_edit(&mut self) -> Result<(), ZgError> {
        match fs::remove_file(&self.journal) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(ZgError::Transport(error.to_string())),
        }
        self.originals.clear();
        self.staged.clear();
        Ok(())
    }
    fn record(&self) -> Result<(), ZgError> {
        let records = self
            .originals
            .iter()
            .map(|(key, value)| JournalEntry {
                id: key.id,
                index: key.index,
                original: *value,
            })
            .collect::<Vec<_>>();
        let bytes =
            serde_json::to_vec(&records).map_err(|error| ZgError::Transport(error.to_string()))?;
        let parent = self
            .journal
            .parent()
            .ok_or_else(|| ZgError::Transport("invalid recovery path".into()))?;
        fs::create_dir_all(parent).map_err(|error| ZgError::Transport(error.to_string()))?;
        let temporary = self
            .journal
            .with_extension(format!("{}.tmp", std::process::id()));
        {
            use std::io::Write;
            let mut file =
                fs::File::create(&temporary).map_err(|e| ZgError::Transport(e.to_string()))?;
            file.write_all(&bytes)
                .and_then(|()| file.sync_all())
                .map_err(|e| ZgError::Transport(e.to_string()))?;
        }
        replace_file(&temporary, &self.journal)
    }
    fn recover(&mut self) -> Result<(), ZgError> {
        let bytes = match fs::read(&self.journal) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(ZgError::Transport(error.to_string())),
        };
        if bytes.len() > 256 * 1024 {
            return Err(ZgError::Protocol("oversized recovery record".into()));
        }
        let records: Vec<JournalEntry> = serde_json::from_slice(&bytes)
            .map_err(|e| ZgError::Protocol(format!("invalid recovery record: {e}")))?;
        if records.len() > 4096 {
            return Err(ZgError::Protocol("too many recovery entries".into()));
        }
        for entry in records {
            let frame = self
                .protocol
                .parameter_write(entry.id, entry.index, entry.original)?;
            self.transport.send(&frame)?;
            if self.query(ParameterKey::new(entry.id, entry.index))? != entry.original {
                return Err(ZgError::Protocol("recovery readback mismatch".into()));
            }
        }
        self.finish_edit()
    }
}
impl Device for Backend {
    fn read(&mut self, key: ParameterKey) -> Result<u32, String> {
        self.query(key).map_err(|e| e.to_string())
    }
    fn write(&mut self, key: ParameterKey, value: u32) -> Result<(), String> {
        let frame = self
            .protocol
            .parameter_write(key.id, key.index, value)
            .map_err(|e| e.to_string())?;
        if !self.originals.contains_key(&key) {
            let original = match self.values.get(&key).copied() {
                Some(value) => value,
                None => self.query(key).map_err(|e| e.to_string())?,
            };
            self.originals.insert(key, original);
        }
        // Persist the rollback baseline before touching the device.
        self.record().map_err(|e| e.to_string())?;
        self.transport.send(&frame).map_err(|e| e.to_string())?;
        let actual = self.query(key).map_err(|e| e.to_string())?;
        if actual != value {
            return Err(format!(
                "preview readback mismatch: requested {value}, device {actual}"
            ));
        }
        self.staged.insert(key, value);
        Ok(())
    }
    fn commit(&mut self) -> Result<(), String> {
        let expected = self.staged.clone();
        for (key, value) in expected {
            if self.query(key).map_err(|e| e.to_string())? != value {
                return Err("save readback mismatch".into());
            }
        }
        // Save accepts the actual device values as the next edit baseline. It
        // does not invent a separate undocumented flash-write command.
        self.finish_edit().map_err(|e| e.to_string())
    }
}
#[derive(Serialize, Deserialize)]
struct JournalEntry {
    id: u16,
    index: u16,
    original: u32,
}

fn replace_file(from: &Path, to: &Path) -> Result<(), ZgError> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let from = from
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let to = to
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 1 | 8) } == 0 {
        Err(ZgError::Transport(
            std::io::Error::last_os_error().to_string(),
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_coalescing_preserves_save_and_read_boundaries() {
        let key = ParameterKey::new(3, 0);
        let (tx, rx) = mpsc::channel();
        tx.send(Command::Preview(key, 60, 2)).unwrap();
        tx.send(Command::Save).unwrap();
        tx.send(Command::Preview(key, 70, 3)).unwrap();
        let (batch, barrier) = coalesce_previews(key, 50, 1, &rx);
        assert_eq!(batch[&key], (60, 2));
        assert!(matches!(barrier, Some(Command::Save)));
        assert!(matches!(rx.try_recv().unwrap(), Command::Preview(_, 70, 3)));
        tx.send(Command::Read(key, 4)).unwrap();
        let (_, barrier) = coalesce_previews(key, 80, 5, &rx);
        assert!(matches!(barrier, Some(Command::Read(_, 4))));
    }
    #[test]
    fn submitting_marks_inflight_before_the_ui_can_read_the_snapshot() {
        let (sender, receiver) = mpsc::channel();
        let key = ParameterKey::new(3, 0);
        let state = SessionState {
            connected: true,
            banks: BTreeMap::from([(3, 1)]),
            ..SessionState::default()
        };
        let session = Session {
            parameters: vec![Parameter {
                id: 3,
                name: "MicGateLevel".into(),
                group: "Mic".into(),
                minimum: 0,
                maximum: 100,
                default: 50,
                kind: ValueKind::Scalar,
            }],
            shared: Arc::new(Mutex::new(Shared {
                state,
                ..Shared::default()
            })),
            sender,
            worker: None,
        };
        session.preview(3, 0, 60).unwrap();
        assert!(session.state().inflight.contains(&key));
        assert_eq!(session.state().requested[&key], 60);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Command::Preview(_, 60, _)
        ));
        assert!(session.preview(3, 1, 60).is_err());
        assert!(session.preview(3, 0, 101).is_err());
        assert!(receiver.try_recv().is_err());
        session.save().unwrap();
        session.revert().unwrap();
        assert!(session.state().busy);
        assert_eq!(session.shared.lock().unwrap().barriers, 2);
        assert!(matches!(receiver.try_recv().unwrap(), Command::Save));
        assert!(matches!(receiver.try_recv().unwrap(), Command::Revert));
    }
}
