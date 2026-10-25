#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub mod builtin;
pub use builtin::{BuiltinConfig, BuiltinKind, BuiltinProcessor};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum RouteMode {
    HardBypass,
    CompensatedBypass,
    #[default]
    Filtered,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PluginKind {
    Vst2,
    Vst3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FilterSource {
    Plugin {
        path: String,
        kind: PluginKind,
        class_id: Option<[u8; 16]>,
    },
    Builtin(BuiltinConfig),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterSlot {
    pub id: u64,
    pub name: String,
    pub source: FilterSource,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlotTelemetry {
    pub calls: u64,
    pub fallbacks: u64,
    pub invalid_samples: u64,
    pub clipped_samples: u64,
    pub last_process: Duration,
    pub peak_process: Duration,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChainTelemetry {
    pub callbacks: u64,
    pub hard_bypass_callbacks: u64,
    pub compensated_bypass_callbacks: u64,
    pub xruns: u64,
    pub slots: Vec<SlotTelemetry>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessStatus {
    Processed,
    Bypassed,
    Fallback,
}

pub trait AudioProcessor {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> ProcessStatus;
}

/// An immutable control-plane snapshot consumed by an audio-thread-owned
/// runtime. Reordering or replacing slots creates a new snapshot.
#[derive(Clone, Debug, Default)]
pub struct ChainSnapshot {
    pub slots: Vec<FilterSlot>,
}

impl ChainSnapshot {
    pub fn enabled(&self) -> impl Iterator<Item = &FilterSlot> {
        self.slots.iter().filter(|slot| slot.enabled)
    }
}

pub struct ChainRuntime<P> {
    processors: Vec<P>,
    scratch_a: Vec<f32>,
    scratch_b: Vec<f32>,
    compensation: Vec<f32>,
    compensation_at: usize,
    telemetry: ChainTelemetry,
}

impl<P: AudioProcessor> ChainRuntime<P> {
    pub fn new(processors: Vec<P>, max_samples: usize) -> Self {
        Self::with_compensation(processors, max_samples, 0)
    }

    pub fn with_compensation(processors: Vec<P>, max_samples: usize, delay_samples: usize) -> Self {
        Self {
            telemetry: ChainTelemetry {
                slots: vec![SlotTelemetry::default(); processors.len()],
                ..ChainTelemetry::default()
            },
            processors,
            scratch_a: vec![0.0; max_samples],
            scratch_b: vec![0.0; max_samples],
            compensation: vec![0.0; delay_samples],
            compensation_at: 0,
        }
    }

    pub fn telemetry(&self) -> &ChainTelemetry {
        &self.telemetry
    }

    pub fn process(&mut self, mode: RouteMode, input: &[f32], output: &mut [f32]) -> ProcessStatus {
        assert_eq!(input.len(), output.len(), "input/output shape mismatch");
        self.telemetry.callbacks += 1;

        if mode == RouteMode::HardBypass {
            output.copy_from_slice(input);
            self.telemetry.hard_bypass_callbacks += 1;
            return ProcessStatus::Bypassed;
        }
        if mode == RouteMode::CompensatedBypass {
            if self.compensation.is_empty() {
                output.copy_from_slice(input);
            } else {
                for (source, target) in input.iter().zip(output.iter_mut()) {
                    *target = self.compensation[self.compensation_at];
                    self.compensation[self.compensation_at] = *source;
                    self.compensation_at = (self.compensation_at + 1) % self.compensation.len();
                }
            }
            self.telemetry.compensated_bypass_callbacks += 1;
            return ProcessStatus::Bypassed;
        }
        if self.processors.is_empty() {
            output.copy_from_slice(input);
            return ProcessStatus::Bypassed;
        }
        assert!(
            input.len() <= self.scratch_a.len(),
            "callback exceeds configured capacity"
        );

        self.scratch_a[..input.len()].copy_from_slice(input);
        let mut source_is_a = true;
        let mut aggregate = ProcessStatus::Processed;
        let last_processor = self.processors.len().saturating_sub(1);
        for (index, processor) in self.processors.iter_mut().enumerate() {
            let started = Instant::now();
            let status = if source_is_a {
                processor.process(
                    &self.scratch_a[..input.len()],
                    &mut self.scratch_b[..input.len()],
                )
            } else {
                processor.process(
                    &self.scratch_b[..input.len()],
                    &mut self.scratch_a[..input.len()],
                )
            };
            let elapsed = started.elapsed();
            let metric = &mut self.telemetry.slots[index];
            metric.calls += 1;
            metric.last_process = elapsed;
            metric.peak_process = metric.peak_process.max(elapsed);
            let processed = if source_is_a {
                &mut self.scratch_b[..input.len()]
            } else {
                &mut self.scratch_a[..input.len()]
            };
            for sample in processed {
                if !sample.is_finite() {
                    *sample = 0.0;
                    metric.invalid_samples += 1;
                } else if index == last_processor && *sample > 1.0 {
                    *sample = 1.0;
                    metric.clipped_samples += 1;
                } else if index == last_processor && *sample < -1.0 {
                    *sample = -1.0;
                    metric.clipped_samples += 1;
                }
            }
            if status == ProcessStatus::Fallback {
                metric.fallbacks += 1;
                aggregate = ProcessStatus::Fallback;
            }
            source_is_a = !source_is_a;
        }
        let final_buffer = if source_is_a {
            &self.scratch_a[..input.len()]
        } else {
            &self.scratch_b[..input.len()]
        };
        output.copy_from_slice(final_buffer);
        aggregate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Gain {
        value: f32,
        calls: usize,
    }
    impl AudioProcessor for Gain {
        fn process(&mut self, input: &[f32], output: &mut [f32]) -> ProcessStatus {
            self.calls += 1;
            for (to, from) in output.iter_mut().zip(input) {
                *to = *from * self.value;
            }
            ProcessStatus::Processed
        }
    }

    #[test]
    fn hard_bypass_never_invokes_a_processor() {
        let mut chain = ChainRuntime::new(
            vec![Gain {
                value: 0.0,
                calls: 0,
            }],
            4,
        );
        let mut output = [0.0; 4];
        chain.process(RouteMode::HardBypass, &[1.0, -1.0, 0.5, 0.0], &mut output);
        assert_eq!(output, [1.0, -1.0, 0.5, 0.0]);
        assert_eq!(chain.telemetry().slots[0].calls, 0);
    }

    #[test]
    fn processors_run_in_declared_order() {
        let mut chain = ChainRuntime::new(
            vec![
                Gain {
                    value: 2.0,
                    calls: 0,
                },
                Gain {
                    value: 0.25,
                    calls: 0,
                },
            ],
            2,
        );
        let mut output = [0.0; 2];
        let status = chain.process(RouteMode::Filtered, &[0.8, -0.4], &mut output);
        assert_eq!(status, ProcessStatus::Processed);
        assert_eq!(output, [0.4, -0.2]);
        assert_eq!(chain.telemetry().slots[0].calls, 1);
        assert_eq!(chain.telemetry().slots[1].calls, 1);
    }

    #[test]
    fn an_empty_filtered_chain_is_bit_exact_bypass() {
        let mut chain = ChainRuntime::<Gain>::new(vec![], 2);
        let mut output = [0.0; 2];
        assert_eq!(
            chain.process(RouteMode::Filtered, &[f32::MIN, f32::MAX], &mut output),
            ProcessStatus::Bypassed
        );
        assert_eq!(output, [f32::MIN, f32::MAX]);
    }

    #[test]
    fn compensated_bypass_delays_without_calling_processors() {
        let mut chain = ChainRuntime::with_compensation(
            vec![Gain {
                value: 0.0,
                calls: 0,
            }],
            2,
            2,
        );
        let mut output = [9.0; 2];
        chain.process(RouteMode::CompensatedBypass, &[1.0, 2.0], &mut output);
        assert_eq!(output, [0.0, 0.0]);
        chain.process(RouteMode::CompensatedBypass, &[3.0, 4.0], &mut output);
        assert_eq!(output, [1.0, 2.0]);
        assert_eq!(chain.telemetry().slots[0].calls, 0);
    }

    #[test]
    fn invalid_and_out_of_range_plugin_samples_are_contained() {
        let mut chain = ChainRuntime::new(
            vec![Gain {
                value: f32::INFINITY,
                calls: 0,
            }],
            3,
        );
        let mut output = [9.0; 3];
        chain.process(RouteMode::Filtered, &[1.0, -1.0, 0.0], &mut output);
        assert_eq!(output, [0.0, 0.0, 0.0]);
        assert_eq!(chain.telemetry().slots[0].invalid_samples, 3);

        let mut chain = ChainRuntime::new(
            vec![Gain {
                value: 4.0,
                calls: 0,
            }],
            2,
        );
        chain.process(RouteMode::Filtered, &[0.5, -0.5], &mut output[..2]);
        assert_eq!(output[..2], [1.0, -1.0]);
        assert_eq!(chain.telemetry().slots[0].clipped_samples, 2);
    }
}
