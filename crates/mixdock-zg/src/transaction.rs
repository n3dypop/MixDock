//! Device-backed previews with an explicit save boundary.
//!
//! Every first preview snapshots the value read from the device, not a catalogue
//! default. A successful save accepts the previews as the next baseline; revert
//! and normal destruction restore the earlier values. The backend defines what
//! commit means. This layer does not promise atomic hardware writes or control
//! over the device's own nonvolatile storage policy.

use std::collections::BTreeMap;

/// A parameter and its preset/group index. Different banks have independent
/// baselines even when their parameter identifiers are the same.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ParameterKey {
    pub id: u16,
    pub index: u16,
}

impl ParameterKey {
    pub const fn new(id: u16, index: u16) -> Self {
        Self { id, index }
    }
}

/// Reads must reflect synchronized device state. Writes return success only
/// once the backend has accepted/acknowledged the requested preview. Backends
/// remain responsible for parameter validation and communication timeouts.
pub trait Device {
    fn read(&mut self, key: ParameterKey) -> Result<u32, String>;
    fn write(&mut self, key: ParameterKey, value: u32) -> Result<(), String>;
    fn commit(&mut self) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PendingChange {
    pub original: u32,
    /// The last acknowledged preview, or the original value if no preview has
    /// yet been acknowledged. It may differ from actual state when uncertain.
    pub last_value: u32,
    /// A write failed and may have partially applied. Retry the preview or
    /// revert before saving; unknown state cannot silently become a baseline.
    pub uncertain: bool,
}

pub struct EditSession<D: Device> {
    device: D,
    pending: BTreeMap<ParameterKey, PendingChange>,
}

impl<D: Device> EditSession<D> {
    pub fn new(device: D) -> Self {
        Self {
            device,
            pending: BTreeMap::new(),
        }
    }

    pub fn device(&self) -> &D {
        &self.device
    }

    /// Allows the caller to service incoming transport messages or inspect the
    /// backend. Parameter changes should go through preview to retain baselines.
    pub fn device_mut(&mut self) -> &mut D {
        &mut self.device
    }

    pub fn pending(&self) -> &BTreeMap<ParameterKey, PendingChange> {
        &self.pending
    }

    pub fn dirty_count(&self) -> usize {
        self.pending.len()
    }

    pub fn original(&self, key: ParameterKey) -> Option<u32> {
        self.pending.get(&key).map(|change| change.original)
    }

    pub fn last_value(&self, key: ParameterKey) -> Option<u32> {
        self.pending.get(&key).map(|change| change.last_value)
    }

    pub fn preview(&mut self, key: ParameterKey, value: u32) -> Result<(), String> {
        if let Some(change) = self.pending.get(&key) {
            if change.last_value == value && !change.uncertain {
                match self.device.read(key) {
                    Ok(actual) if actual == value => return Ok(()),
                    Ok(_) => {}
                    Err(error) => {
                        if let Some(change) = self.pending.get_mut(&key) {
                            change.uncertain = true;
                        }
                        return Err(format!(
                            "verify parameter {} index {}: {error}",
                            key.id, key.index
                        ));
                    }
                }
            }
        } else {
            let original = self.device.read(key).map_err(|error| {
                format!("read parameter {} index {}: {error}", key.id, key.index)
            })?;
            if original == value {
                return Ok(());
            }
            // Keep this recovery record before attempting the write: an error
            // may mean the acknowledgement was lost after the device applied it.
            self.pending.insert(
                key,
                PendingChange {
                    original,
                    last_value: original,
                    uncertain: true,
                },
            );
        }

        match self.device.write(key, value) {
            Ok(()) => {
                if let Some(change) = self.pending.get_mut(&key) {
                    change.last_value = value;
                    change.uncertain = false;
                }
                Ok(())
            }
            Err(error) => {
                if let Some(change) = self.pending.get_mut(&key) {
                    change.uncertain = true;
                }
                Err(format!(
                    "preview parameter {} index {}: {error}",
                    key.id, key.index
                ))
            }
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        if let Some((key, _)) = self.pending.iter().find(|(_, change)| change.uncertain) {
            return Err(format!(
                "parameter {} index {} has an uncertain preview; retry or revert before saving",
                key.id, key.index
            ));
        }
        self.device.commit()?;
        self.pending.clear();
        Ok(())
    }

    /// Attempts every pending restoration, including after one restoration
    /// fails. Only acknowledged restorations are removed; failures can be
    /// retried and are reported with the relevant parameter and bank.
    pub fn revert(&mut self) -> Result<(), String> {
        let device = &mut self.device;
        let mut errors = Vec::new();
        self.pending
            .retain(|key, change| match device.write(*key, change.original) {
                Ok(()) => false,
                Err(error) => {
                    change.uncertain = true;
                    errors.push(format!(
                        "restore parameter {} index {}: {error}",
                        key.id, key.index
                    ));
                    true
                }
            });
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

impl<D: Device> Drop for EditSession<D> {
    fn drop(&mut self) {
        // Explicit shutdown should call revert so failures can be shown to the
        // user. Destruction provides a final best-effort restoration only.
        let _ = self.revert();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeSet,
        sync::{Arc, Mutex},
    };

    const FIRST: ParameterKey = ParameterKey::new(3, 0);
    const SECOND: ParameterKey = ParameterKey::new(47, 1);

    #[derive(Default)]
    struct State {
        values: BTreeMap<ParameterKey, u32>,
        reads: Vec<ParameterKey>,
        writes: Vec<(ParameterKey, u32)>,
        commits: usize,
        fail_read: BTreeSet<ParameterKey>,
        fail_write_once: BTreeSet<ParameterKey>,
        partial_apply: BTreeSet<ParameterKey>,
        fail_commit: bool,
    }

    struct Mock(Arc<Mutex<State>>);

    impl Device for Mock {
        fn read(&mut self, key: ParameterKey) -> Result<u32, String> {
            let mut state = self.0.lock().unwrap();
            state.reads.push(key);
            if state.fail_read.contains(&key) {
                return Err("read unavailable".into());
            }
            state.values.get(&key).copied().ok_or("missing key".into())
        }

        fn write(&mut self, key: ParameterKey, value: u32) -> Result<(), String> {
            let mut state = self.0.lock().unwrap();
            state.writes.push((key, value));
            if state.fail_write_once.remove(&key) {
                if state.partial_apply.contains(&key) {
                    state.values.insert(key, value);
                }
                return Err("acknowledgement unavailable".into());
            }
            state.values.insert(key, value);
            Ok(())
        }

        fn commit(&mut self) -> Result<(), String> {
            let mut state = self.0.lock().unwrap();
            state.commits += 1;
            if state.fail_commit {
                Err("commit unavailable".into())
            } else {
                Ok(())
            }
        }
    }

    fn setup() -> (EditSession<Mock>, Arc<Mutex<State>>) {
        let state = Arc::new(Mutex::new(State {
            values: [(FIRST, 10), (SECOND, 20)].into(),
            ..State::default()
        }));
        (EditSession::new(Mock(state.clone())), state)
    }

    #[test]
    fn repeated_previews_keep_the_actual_initial_baseline_and_skip_duplicate_writes() {
        let (mut session, state) = setup();
        session.preview(FIRST, 15).unwrap();
        session.preview(FIRST, 18).unwrap();
        session.preview(FIRST, 18).unwrap();
        assert_eq!(session.original(FIRST), Some(10));
        assert_eq!(session.last_value(FIRST), Some(18));
        assert_eq!(state.lock().unwrap().reads, [FIRST, FIRST]);
        assert_eq!(state.lock().unwrap().writes, [(FIRST, 15), (FIRST, 18)]);
        session.revert().unwrap();
        assert_eq!(session.dirty_count(), 0);
        assert_eq!(state.lock().unwrap().values[&FIRST], 10);
        drop(session);
        assert_eq!(state.lock().unwrap().writes.len(), 3);
    }

    #[test]
    fn successful_save_becomes_the_baseline_for_the_next_preview() {
        let (mut session, state) = setup();
        session.preview(FIRST, 15).unwrap();
        session.save().unwrap();
        assert_eq!(session.dirty_count(), 0);
        assert_eq!(state.lock().unwrap().commits, 1);
        session.preview(FIRST, 18).unwrap();
        assert_eq!(session.original(FIRST), Some(15));
        drop(session);
        assert_eq!(state.lock().unwrap().values[&FIRST], 15);
    }

    #[test]
    fn an_external_device_change_does_not_turn_a_repeated_preview_into_a_false_ack() {
        let (mut session, state) = setup();
        session.preview(FIRST, 15).unwrap();
        state.lock().unwrap().values.insert(FIRST, 21);
        session.preview(FIRST, 15).unwrap();
        assert_eq!(state.lock().unwrap().values[&FIRST], 15);
        assert_eq!(state.lock().unwrap().writes, [(FIRST, 15), (FIRST, 15)]);
        assert_eq!(session.original(FIRST), Some(10));
        session.revert().unwrap();
        assert_eq!(state.lock().unwrap().values[&FIRST], 10);
    }

    #[test]
    fn failed_save_keeps_the_original_value_available_for_revert() {
        let (mut session, state) = setup();
        session.preview(FIRST, 15).unwrap();
        state.lock().unwrap().fail_commit = true;
        assert!(session.save().is_err());
        assert_eq!(session.original(FIRST), Some(10));
        session.revert().unwrap();
        assert_eq!(state.lock().unwrap().values[&FIRST], 10);
    }

    #[test]
    fn partial_revert_attempts_all_parameters_and_can_retry_the_failed_one() {
        let (mut session, state) = setup();
        session.preview(FIRST, 15).unwrap();
        session.preview(SECOND, 25).unwrap();
        state.lock().unwrap().fail_write_once.insert(FIRST);
        let error = session.revert().unwrap_err();
        assert!(error.contains("parameter 3 index 0"));
        assert_eq!(state.lock().unwrap().values[&SECOND], 20);
        assert_eq!(session.dirty_count(), 1);
        assert!(session.pending()[&FIRST].uncertain);
        assert_eq!(session.original(FIRST), Some(10));
        session.revert().unwrap();
        assert_eq!(state.lock().unwrap().values[&FIRST], 10);
        assert_eq!(session.dirty_count(), 0);
    }

    #[test]
    fn drop_restores_every_possible_value_even_if_one_restoration_fails() {
        let (mut session, state) = setup();
        session.preview(FIRST, 15).unwrap();
        session.preview(SECOND, 25).unwrap();
        state.lock().unwrap().fail_write_once.insert(FIRST);
        drop(session);
        let state = state.lock().unwrap();
        assert_eq!(state.values[&FIRST], 15);
        assert_eq!(state.values[&SECOND], 20);
        assert_eq!(
            state.writes,
            [(FIRST, 15), (SECOND, 25), (FIRST, 10), (SECOND, 20)]
        );
    }

    #[test]
    fn failed_preview_with_partial_application_retains_recovery_and_blocks_save() {
        let (mut session, state) = setup();
        {
            let mut state = state.lock().unwrap();
            state.fail_write_once.insert(FIRST);
            state.partial_apply.insert(FIRST);
        }
        assert!(session.preview(FIRST, 15).is_err());
        assert_eq!(state.lock().unwrap().values[&FIRST], 15);
        assert_eq!(session.original(FIRST), Some(10));
        assert_eq!(session.last_value(FIRST), Some(10));
        assert!(session.pending()[&FIRST].uncertain);
        assert!(session.save().is_err());
        assert_eq!(state.lock().unwrap().commits, 0);
        session.preview(FIRST, 15).unwrap();
        assert!(!session.pending()[&FIRST].uncertain);
        session.revert().unwrap();
        assert_eq!(state.lock().unwrap().values[&FIRST], 10);
    }

    #[test]
    fn missing_baseline_prevents_writes_and_unchanged_values_do_not_open_a_transaction() {
        let (mut session, state) = setup();
        session.preview(FIRST, 10).unwrap();
        assert_eq!(session.dirty_count(), 0);
        state.lock().unwrap().fail_read.insert(SECOND);
        assert!(session.preview(SECOND, 25).is_err());
        assert_eq!(session.dirty_count(), 0);
        assert!(state.lock().unwrap().writes.is_empty());
    }

    #[test]
    fn preset_banks_with_the_same_id_have_separate_recovery_values() {
        let (mut session, state) = setup();
        let other_bank = ParameterKey::new(SECOND.id, 0);
        state.lock().unwrap().values.insert(other_bank, 30);
        session.preview(SECOND, 25).unwrap();
        session.preview(other_bank, 35).unwrap();
        assert_eq!(session.original(SECOND), Some(20));
        assert_eq!(session.original(other_bank), Some(30));
        session.revert().unwrap();
        let state = state.lock().unwrap();
        assert_eq!(state.values[&SECOND], 20);
        assert_eq!(state.values[&other_bank], 30);
    }
}
