//! Independently implemented, zero-lookahead audio filters.
//!
//! Settings are validated and coefficients/state are prepared on the control
//! thread. Processing interleaved frames performs no allocation or locking.
//! Dynamics share one peak detector across all channels to preserve their
//! relative levels. These are sample-peak processors, not true-peak processors.
//!
//! The EQ uses standard RBJ biquad equations: a 200 Hz low shelf, a 1 kHz
//! peaking band (Q = 0.707), and a 5 kHz high shelf, both shelves with S = 1.
//! Frequencies are capped at 45% of the sample rate for low-rate streams.
//! This has its own response and is not a port of OBS's crossover EQ.

use crate::{AudioProcessor, ProcessStatus};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum BuiltinKind {
    Gain,
    NoiseGate,
    Compressor,
    Limiter,
    ThreeBandEq,
    Polarity,
}

impl BuiltinKind {
    pub const ALL: [Self; 6] = [
        Self::Gain,
        Self::NoiseGate,
        Self::Compressor,
        Self::Limiter,
        Self::ThreeBandEq,
        Self::Polarity,
    ];

    pub fn default_config(self) -> BuiltinConfig {
        match self {
            Self::Gain => BuiltinConfig::Gain { gain_db: 0.0 },
            Self::NoiseGate => BuiltinConfig::NoiseGate {
                open_db: -26.0,
                close_db: -32.0,
                attack_ms: 25.0,
                hold_ms: 200.0,
                release_ms: 150.0,
            },
            Self::Compressor => BuiltinConfig::Compressor {
                threshold_db: -18.0,
                ratio: 10.0,
                attack_ms: 6.0,
                release_ms: 60.0,
                makeup_db: 0.0,
            },
            Self::Limiter => BuiltinConfig::Limiter {
                threshold_db: -6.0,
                release_ms: 60.0,
            },
            Self::ThreeBandEq => BuiltinConfig::ThreeBandEq {
                low_db: 0.0,
                mid_db: 0.0,
                high_db: 0.0,
            },
            Self::Polarity => BuiltinConfig::Polarity,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BuiltinConfig {
    Gain {
        gain_db: f32,
    },
    NoiseGate {
        open_db: f32,
        close_db: f32,
        attack_ms: f32,
        hold_ms: f32,
        release_ms: f32,
    },
    Compressor {
        threshold_db: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_db: f32,
    },
    Limiter {
        threshold_db: f32,
        release_ms: f32,
    },
    ThreeBandEq {
        low_db: f32,
        mid_db: f32,
        high_db: f32,
    },
    Polarity,
}

impl BuiltinConfig {
    pub fn kind(&self) -> BuiltinKind {
        match self {
            Self::Gain { .. } => BuiltinKind::Gain,
            Self::NoiseGate { .. } => BuiltinKind::NoiseGate,
            Self::Compressor { .. } => BuiltinKind::Compressor,
            Self::Limiter { .. } => BuiltinKind::Limiter,
            Self::ThreeBandEq { .. } => BuiltinKind::ThreeBandEq,
            Self::Polarity => BuiltinKind::Polarity,
        }
    }

    /// Validate persisted or UI-provided values before starting the route.
    pub fn validate(&self) -> Result<(), String> {
        match *self {
            Self::Gain { gain_db } => range("gain_db", gain_db, -30.0, 30.0),
            Self::NoiseGate {
                open_db,
                close_db,
                attack_ms,
                hold_ms,
                release_ms,
            } => {
                range("open_db", open_db, -96.0, 0.0)?;
                range("close_db", close_db, -96.0, 0.0)?;
                if close_db > open_db {
                    return Err("close_db must be less than or equal to open_db".into());
                }
                range("attack_ms", attack_ms, 0.0, 10_000.0)?;
                range("hold_ms", hold_ms, 0.0, 10_000.0)?;
                range("release_ms", release_ms, 0.0, 10_000.0)
            }
            Self::Compressor {
                threshold_db,
                ratio,
                attack_ms,
                release_ms,
                makeup_db,
            } => {
                range("threshold_db", threshold_db, -60.0, 0.0)?;
                range("ratio", ratio, 1.0, 32.0)?;
                range("attack_ms", attack_ms, 1.0, 500.0)?;
                range("release_ms", release_ms, 1.0, 1000.0)?;
                range("makeup_db", makeup_db, -32.0, 32.0)
            }
            Self::Limiter {
                threshold_db,
                release_ms,
            } => {
                range("threshold_db", threshold_db, -60.0, 0.0)?;
                range("release_ms", release_ms, 1.0, 1000.0)
            }
            Self::ThreeBandEq {
                low_db,
                mid_db,
                high_db,
            } => {
                range("low_db", low_db, -20.0, 20.0)?;
                range("mid_db", mid_db, -20.0, 20.0)?;
                range("high_db", high_db, -20.0, 20.0)
            }
            Self::Polarity => Ok(()),
        }
    }
}

fn range(name: &str, value: f32, min: f32, max: f32) -> Result<(), String> {
    if !value.is_finite() || !(min..=max).contains(&value) {
        Err(format!("{name} must be finite and in {min}..={max}"))
    } else {
        Ok(())
    }
}

pub struct BuiltinProcessor {
    channels: usize,
    effect: Effect,
}

enum Effect {
    Gain(f64),
    NoiseGate(Gate),
    Compressor(Compressor),
    Limiter(Limiter),
    ThreeBandEq(Equalizer),
    Polarity,
}

impl BuiltinProcessor {
    pub fn new(config: &BuiltinConfig, sample_rate: u32, channels: usize) -> Result<Self, String> {
        config.validate()?;
        if !(8000..=384_000).contains(&sample_rate) {
            return Err("sample_rate must be in 8000..=384000 Hz".into());
        }
        if !(1..=32).contains(&channels) {
            return Err("channels must be in 1..=32".into());
        }
        let rate = f64::from(sample_rate);
        let effect = match *config {
            BuiltinConfig::Gain { gain_db } => Effect::Gain(db_gain(gain_db)),
            BuiltinConfig::NoiseGate {
                open_db,
                close_db,
                attack_ms,
                hold_ms,
                release_ms,
            } => Effect::NoiseGate(Gate {
                open_peak: db_gain(open_db),
                close_peak: db_gain(close_db),
                attack_step: ramp_step(attack_ms, rate),
                release_step: ramp_step(release_ms, rate),
                hold_frames: (f64::from(hold_ms) * rate / 1000.0).ceil() as u64,
                below_frames: 0,
                open: false,
                gain: 0.0,
            }),
            BuiltinConfig::Compressor {
                threshold_db,
                ratio,
                attack_ms,
                release_ms,
                makeup_db,
            } => Effect::Compressor(Compressor {
                threshold_db: f64::from(threshold_db),
                slope: 1.0 - 1.0 / f64::from(ratio),
                attack: time_coefficient(attack_ms, rate),
                release: time_coefficient(release_ms, rate),
                makeup: db_gain(makeup_db),
                gain: 1.0,
            }),
            BuiltinConfig::Limiter {
                threshold_db,
                release_ms,
            } => Effect::Limiter(Limiter {
                // A representable f32 ceiling also bounds rounding on output.
                ceiling: f64::from(db_gain(threshold_db) as f32),
                release: time_coefficient(release_ms, rate),
                gain: 1.0,
            }),
            BuiltinConfig::ThreeBandEq {
                low_db,
                mid_db,
                high_db,
            } => Effect::ThreeBandEq(Equalizer {
                neutral: low_db == 0.0 && mid_db == 0.0 && high_db == 0.0,
                coefficients: [
                    Biquad::shelf(low_db, 200.0_f64.min(rate * 0.45), rate, false),
                    Biquad::peak(mid_db, 1000.0_f64.min(rate * 0.45), rate),
                    Biquad::shelf(high_db, 5000.0_f64.min(rate * 0.45), rate, true),
                ],
                states: vec![[BiquadState::default(); 3]; channels],
            }),
            BuiltinConfig::Polarity => Effect::Polarity,
        };
        Ok(Self { channels, effect })
    }
}

impl AudioProcessor for BuiltinProcessor {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> ProcessStatus {
        // Bad buffer shapes never panic or advance partially through a frame.
        if input.len() != output.len() || !input.len().is_multiple_of(self.channels) {
            output.fill(0.0);
            for (target, source) in output.iter_mut().zip(input) {
                *target = finite_sample(*source) as f32;
            }
            return ProcessStatus::Fallback;
        }
        let invalid_input = input.iter().any(|sample| !sample.is_finite());
        match &mut self.effect {
            Effect::Gain(gain) => {
                for (target, source) in output.iter_mut().zip(input) {
                    *target = output_sample(finite_sample(*source) * *gain);
                }
            }
            Effect::Polarity => {
                for (target, source) in output.iter_mut().zip(input) {
                    *target = -finite_sample(*source) as f32;
                }
            }
            Effect::NoiseGate(gate) => {
                for (source, target) in input
                    .chunks_exact(self.channels)
                    .zip(output.chunks_exact_mut(self.channels))
                {
                    let gain = gate.next_gain(frame_peak(source));
                    apply_gain(source, target, gain);
                }
            }
            Effect::Compressor(compressor) => {
                for (source, target) in input
                    .chunks_exact(self.channels)
                    .zip(output.chunks_exact_mut(self.channels))
                {
                    let gain = compressor.next_gain(frame_peak(source));
                    apply_gain(source, target, gain);
                }
            }
            Effect::Limiter(limiter) => {
                for (source, target) in input
                    .chunks_exact(self.channels)
                    .zip(output.chunks_exact_mut(self.channels))
                {
                    let gain = limiter.next_gain(frame_peak(source));
                    for (to, from) in target.iter_mut().zip(source) {
                        *to = (finite_sample(*from) * gain).clamp(-limiter.ceiling, limiter.ceiling)
                            as f32;
                    }
                }
            }
            Effect::ThreeBandEq(eq) => {
                if eq.neutral {
                    for (target, source) in output.iter_mut().zip(input) {
                        *target = finite_sample(*source) as f32;
                    }
                } else {
                    for (source, target) in input
                        .chunks_exact(self.channels)
                        .zip(output.chunks_exact_mut(self.channels))
                    {
                        for (channel, (from, to)) in source.iter().zip(target).enumerate() {
                            let mut value = finite_sample(*from);
                            for (coefficients, state) in
                                eq.coefficients.iter().zip(&mut eq.states[channel])
                            {
                                value = state.process(coefficients, value);
                            }
                            *to = output_sample(value);
                        }
                    }
                }
            }
        }
        if invalid_input {
            ProcessStatus::Fallback
        } else {
            ProcessStatus::Processed
        }
    }
}

fn finite_sample(sample: f32) -> f64 {
    if sample.is_finite() {
        f64::from(sample)
    } else {
        0.0
    }
}

fn output_sample(sample: f64) -> f32 {
    // Preserve intermediate headroom; final full-scale protection is the
    // chain's responsibility. This only prevents an f64 -> f32 overflow.
    sample.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32
}

fn frame_peak(frame: &[f32]) -> f64 {
    frame.iter().fold(0.0_f64, |peak, sample| {
        peak.max(finite_sample(*sample).abs())
    })
}

fn apply_gain(input: &[f32], output: &mut [f32], gain: f64) {
    for (to, from) in output.iter_mut().zip(input) {
        *to = output_sample(finite_sample(*from) * gain);
    }
}

fn db_gain(db: f32) -> f64 {
    10.0_f64.powf(f64::from(db) / 20.0)
}

fn time_coefficient(ms: f32, sample_rate: f64) -> f64 {
    (-1000.0 / (f64::from(ms) * sample_rate)).exp()
}

fn ramp_step(ms: f32, sample_rate: f64) -> f64 {
    if ms == 0.0 {
        1.0
    } else {
        1.0 / (f64::from(ms) * sample_rate / 1000.0).ceil().max(1.0)
    }
}

struct Gate {
    open_peak: f64,
    close_peak: f64,
    attack_step: f64,
    release_step: f64,
    hold_frames: u64,
    below_frames: u64,
    open: bool,
    gain: f64,
}

impl Gate {
    fn next_gain(&mut self, peak: f64) -> f64 {
        if peak >= self.open_peak {
            self.open = true;
            self.below_frames = 0;
        } else if self.open && peak < self.close_peak {
            self.below_frames = self.below_frames.saturating_add(1);
            if self.below_frames >= self.hold_frames {
                self.open = false;
            }
        } else {
            self.below_frames = 0;
        }
        self.gain = if self.open {
            (self.gain + self.attack_step).min(1.0)
        } else {
            (self.gain - self.release_step).max(0.0)
        };
        self.gain
    }
}

struct Compressor {
    threshold_db: f64,
    slope: f64,
    attack: f64,
    release: f64,
    makeup: f64,
    gain: f64,
}

impl Compressor {
    fn next_gain(&mut self, peak: f64) -> f64 {
        let above_db = if peak > 0.0 {
            (20.0 * peak.log10() - self.threshold_db).max(0.0)
        } else {
            0.0
        };
        let target = 10.0_f64.powf(-above_db * self.slope / 20.0);
        let coefficient = if target < self.gain {
            self.attack
        } else {
            self.release
        };
        self.gain = target + coefficient * (self.gain - target);
        self.gain * self.makeup
    }
}

struct Limiter {
    ceiling: f64,
    release: f64,
    gain: f64,
}

impl Limiter {
    fn next_gain(&mut self, peak: f64) -> f64 {
        let target = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };
        self.gain = if target < self.gain {
            target
        } else {
            target + self.release * (self.gain - target)
        };
        self.gain
    }
}

struct Equalizer {
    neutral: bool,
    coefficients: [Biquad; 3],
    states: Vec<[BiquadState; 3]>,
}

struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Biquad {
    fn normalized(b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b0: b[0] / a[0],
            b1: b[1] / a[0],
            b2: b[2] / a[0],
            a1: a[1] / a[0],
            a2: a[2] / a[0],
        }
    }

    fn peak(gain_db: f32, frequency: f64, sample_rate: f64) -> Self {
        let amplitude = 10.0_f64.powf(f64::from(gain_db) / 40.0);
        let omega = std::f64::consts::TAU * frequency / sample_rate;
        let alpha = omega.sin() / (2.0 * 0.707);
        let cosine = omega.cos();
        Self::normalized(
            [
                1.0 + alpha * amplitude,
                -2.0 * cosine,
                1.0 - alpha * amplitude,
            ],
            [
                1.0 + alpha / amplitude,
                -2.0 * cosine,
                1.0 - alpha / amplitude,
            ],
        )
    }

    fn shelf(gain_db: f32, frequency: f64, sample_rate: f64, high: bool) -> Self {
        let amplitude = 10.0_f64.powf(f64::from(gain_db) / 40.0);
        let omega = std::f64::consts::TAU * frequency / sample_rate;
        let cosine = omega.cos();
        // RBJ shelf slope S = 1, hence alpha = sin(omega) / sqrt(2).
        let beta = 2.0 * amplitude.sqrt() * omega.sin() / 2.0_f64.sqrt();
        let sum = amplitude + 1.0;
        let difference = amplitude - 1.0;
        if high {
            Self::normalized(
                [
                    amplitude * (sum + difference * cosine + beta),
                    -2.0 * amplitude * (difference + sum * cosine),
                    amplitude * (sum + difference * cosine - beta),
                ],
                [
                    sum - difference * cosine + beta,
                    2.0 * (difference - sum * cosine),
                    sum - difference * cosine - beta,
                ],
            )
        } else {
            Self::normalized(
                [
                    amplitude * (sum - difference * cosine + beta),
                    2.0 * amplitude * (difference - sum * cosine),
                    amplitude * (sum - difference * cosine - beta),
                ],
                [
                    sum + difference * cosine + beta,
                    -2.0 * (difference + sum * cosine),
                    sum + difference * cosine - beta,
                ],
            )
        }
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    fn process(&mut self, coefficients: &Biquad, input: f64) -> f64 {
        let output = coefficients.b0 * input + self.z1;
        self.z1 = flush_tiny(coefficients.b1 * input - coefficients.a1 * output + self.z2);
        self.z2 = flush_tiny(coefficients.b2 * input - coefficients.a2 * output);
        output
    }
}

fn flush_tiny(value: f64) -> f64 {
    if value.abs() < 1.0e-30 { 0.0 } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(config: &BuiltinConfig, rate: u32, channels: usize, input: &[f32]) -> Vec<f32> {
        let mut processor = BuiltinProcessor::new(config, rate, channels).unwrap();
        let mut output = vec![0.0; input.len()];
        assert_eq!(
            processor.process(input, &mut output),
            ProcessStatus::Processed
        );
        output
    }

    fn close(actual: f32, expected: f32, tolerance: f32) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "actual {actual}, expected {expected}, tolerance {tolerance}"
        );
    }

    #[test]
    fn defaults_validate_and_runtime_shapes_are_bounded() {
        for kind in BuiltinKind::ALL {
            let config = kind.default_config();
            assert_eq!(config.kind(), kind);
            assert!(config.validate().is_ok());
            assert!(BuiltinProcessor::new(&config, 48_000, 2).is_ok());
            assert!(BuiltinProcessor::new(&config, 0, 2).is_err());
            assert!(BuiltinProcessor::new(&config, 48_000, 0).is_err());
            assert!(BuiltinProcessor::new(&config, 48_000, 33).is_err());
        }
    }

    #[test]
    fn validation_rejects_nonfinite_out_of_range_and_inverted_hysteresis() {
        for gain_db in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -30.1, 30.1] {
            assert!(BuiltinConfig::Gain { gain_db }.validate().is_err());
        }
        for config in [
            BuiltinConfig::NoiseGate {
                open_db: -40.0,
                close_db: -30.0,
                attack_ms: 1.0,
                hold_ms: 1.0,
                release_ms: 1.0,
            },
            BuiltinConfig::Compressor {
                threshold_db: -18.0,
                ratio: 0.5,
                attack_ms: 1.0,
                release_ms: 1.0,
                makeup_db: 0.0,
            },
            BuiltinConfig::Limiter {
                threshold_db: -6.0,
                release_ms: 0.0,
            },
            BuiltinConfig::ThreeBandEq {
                low_db: 0.0,
                mid_db: f32::NAN,
                high_db: 0.0,
            },
        ] {
            assert!(config.validate().is_err());
        }
    }

    #[test]
    fn neutral_filters_are_bit_exact_and_gain_preserves_headroom() {
        let input = [0.0, -0.0, f32::MIN_POSITIVE, f32::MAX, -0.75, 0.125];
        for kind in [BuiltinKind::Gain, BuiltinKind::ThreeBandEq] {
            let output = render(&kind.default_config(), 48_000, 2, &input);
            assert_eq!(
                output.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                input.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
        }
        let output = render(
            &BuiltinConfig::Gain { gain_db: 6.0206 },
            48_000,
            1,
            &[0.75, -0.5],
        );
        close(output[0], 1.5, 1.0e-6);
        close(output[1], -1.0, 1.0e-6);
        let reduced = render(
            &BuiltinConfig::Gain { gain_db: -6.0206 },
            48_000,
            1,
            &[0.75],
        );
        close(reduced[0], 0.375, 1.0e-6);
    }

    #[test]
    fn polarity_twice_restores_samples_including_signed_zero() {
        let input = [0.0, -0.0, 0.25, -0.75, f32::MAX, f32::MIN_POSITIVE];
        let inverted = render(&BuiltinConfig::Polarity, 48_000, 2, &input);
        let restored = render(&BuiltinConfig::Polarity, 48_000, 2, &inverted);
        for (actual, expected) in restored.iter().zip(input) {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }

    #[test]
    fn gate_has_attack_hold_release_hysteresis_and_linked_channels() {
        let config = BuiltinConfig::NoiseGate {
            open_db: -20.0,
            close_db: -40.0,
            attack_ms: 1.0,
            hold_ms: 1.0,
            release_ms: 1.0,
        };
        let mut processor = BuiltinProcessor::new(&config, 8000, 2).unwrap();
        let mut output = [0.0; 16];
        processor.process(&[0.005; 16], &mut output);
        assert!(output.iter().all(|sample| *sample == 0.0));
        let loud = [0.2, 0.05].repeat(8);
        processor.process(&loud, &mut output);
        close(output[0], 0.025, 1.0e-6);
        close(output[14], 0.2, 1.0e-6);
        for frame in output.as_chunks::<2>().0 {
            close(frame[0], frame[1] * 4.0, 1.0e-6);
        }
        processor.process(&[0.05; 16], &mut output);
        assert!(output.iter().all(|sample| *sample == 0.05));
        processor.process(&[0.005; 16], &mut output);
        close(output[0], 0.005, 1.0e-6);
        close(output[14], 0.005 * 0.875, 1.0e-6);
        processor.process(&[0.005; 16], &mut output);
        assert_eq!(output[14], 0.0);
    }

    #[test]
    fn zero_time_gate_opens_and_closes_immediately() {
        let config = BuiltinConfig::NoiseGate {
            open_db: -20.0,
            close_db: -40.0,
            attack_ms: 0.0,
            hold_ms: 0.0,
            release_ms: 0.0,
        };
        assert_eq!(
            render(&config, 48_000, 1, &[0.2, 0.05, 0.005, 0.05, 0.2]),
            [0.2, 0.05, 0.0, 0.0, 0.2]
        );
    }

    #[test]
    fn compressor_reaches_ratio_and_releases_without_changing_channel_balance() {
        let config = BuiltinConfig::Compressor {
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 1.0,
            release_ms: 10.0,
            makeup_db: 0.0,
        };
        let mut processor = BuiltinProcessor::new(&config, 48_000, 2).unwrap();
        let loud = [1.0, 0.25].repeat(4800);
        let mut output = vec![0.0; loud.len()];
        processor.process(&loud, &mut output);
        let expected = 10.0_f32.powf(-15.0 / 20.0);
        close(output[output.len() - 2], expected, 1.0e-5);
        assert!(output[0] > expected && output[0] < 1.0);
        for frame in output.as_chunks::<2>().0 {
            close(frame[0], frame[1] * 4.0, 1.0e-6);
        }
        let quiet = vec![0.01; 9600];
        processor.process(&quiet, &mut output);
        assert!(output[0] < 0.009);
        close(*output.last().unwrap(), 0.01, 1.0e-5);
        let quiet_only = render(&config, 48_000, 1, &[0.01; 32]);
        assert!(quiet_only.iter().all(|sample| *sample == 0.01));
    }

    #[test]
    fn limiter_caps_the_first_sample_without_lookahead_and_recovers() {
        let config = BuiltinConfig::Limiter {
            threshold_db: -6.0,
            release_ms: 10.0,
        };
        let ceiling = db_gain(-6.0) as f32;
        let mut processor = BuiltinProcessor::new(&config, 48_000, 2).unwrap();
        let mut output = [0.0; 6];
        processor.process(&[4.0, -1.0, 0.0, 0.0, -8.0, 2.0], &mut output);
        close(output[0], ceiling, 0.0);
        close(output[1], -ceiling / 4.0, 1.0e-7);
        close(output[4], -ceiling, 0.0);
        assert!(output.iter().all(|sample| sample.abs() <= ceiling));
        assert_eq!(&output[2..4], &[0.0, 0.0]);
        let mut recovery = vec![0.0; 9600];
        processor.process(&vec![0.1; 9600], &mut recovery);
        assert!(recovery[0] < 0.02);
        close(*recovery.last().unwrap(), 0.1, 1.0e-5);
    }

    fn sine_gain(config: &BuiltinConfig, frequency: f64) -> f64 {
        let rate = 48_000;
        let input: Vec<_> = (0..rate)
            .map(|frame| {
                (0.1 * (std::f64::consts::TAU * frequency * f64::from(frame) / f64::from(rate))
                    .sin()) as f32
            })
            .collect();
        let output = render(config, rate, 1, &input);
        let input_energy: f64 = input[24_000..]
            .iter()
            .map(|value| f64::from(*value).powi(2))
            .sum();
        let output_energy: f64 = output[24_000..]
            .iter()
            .map(|value| f64::from(*value).powi(2))
            .sum();
        10.0 * (output_energy / input_energy).log10()
    }

    #[test]
    fn equalizer_has_expected_low_mid_and_high_band_response() {
        for (config, boosted, unaffected) in [
            (
                BuiltinConfig::ThreeBandEq {
                    low_db: 12.0,
                    mid_db: 0.0,
                    high_db: 0.0,
                },
                20.0,
                10_000.0,
            ),
            (
                BuiltinConfig::ThreeBandEq {
                    low_db: 0.0,
                    mid_db: 12.0,
                    high_db: 0.0,
                },
                1000.0,
                20.0,
            ),
            (
                BuiltinConfig::ThreeBandEq {
                    low_db: 0.0,
                    mid_db: 0.0,
                    high_db: 12.0,
                },
                20_000.0,
                20.0,
            ),
        ] {
            assert!((sine_gain(&config, boosted) - 12.0).abs() < 0.05);
            assert!(sine_gain(&config, unaffected).abs() < 0.05);
        }
    }

    #[test]
    fn equalizer_remains_finite_at_rate_and_gain_extremes_with_independent_channels() {
        for rate in [8000, 44_100, 48_000, 96_000, 192_000, 384_000] {
            for gain in [-20.0, 20.0] {
                let config = BuiltinConfig::ThreeBandEq {
                    low_db: gain,
                    mid_db: gain,
                    high_db: gain,
                };
                let mut input = vec![0.0; 32_768];
                input[0] = 1.0;
                let output = render(&config, rate, 2, &input);
                assert!(output.iter().all(|value| value.is_finite()));
                assert!(output.iter().skip(1).step_by(2).all(|value| *value == 0.0));
                assert!(
                    output[output.len() - 64..]
                        .iter()
                        .all(|value| value.abs() < 1.0e-10)
                );
            }
        }
    }

    #[test]
    fn processing_is_independent_of_callback_boundaries() {
        let input: Vec<_> = (0..8192)
            .flat_map(|frame| {
                let amplitude = if frame % 1000 < 600 { 0.8 } else { 0.0001 };
                let sample = amplitude * (frame as f32 * 0.137).sin();
                [sample, sample * 0.25]
            })
            .collect();
        for kind in BuiltinKind::ALL {
            let config = if kind == BuiltinKind::ThreeBandEq {
                BuiltinConfig::ThreeBandEq {
                    low_db: 4.0,
                    mid_db: -3.0,
                    high_db: 6.0,
                }
            } else {
                kind.default_config()
            };
            let whole = render(&config, 48_000, 2, &input);
            let mut processor = BuiltinProcessor::new(&config, 48_000, 2).unwrap();
            let mut chunked = vec![0.0; input.len()];
            let mut at = 0;
            for frames in [1, 7, 511, 3, 1024].into_iter().cycle() {
                let end = (at + frames * 2).min(input.len());
                processor.process(&input[at..end], &mut chunked[at..end]);
                at = end;
                if at == input.len() {
                    break;
                }
            }
            assert_eq!(whole, chunked, "{kind:?}");
        }
    }

    #[test]
    fn nonfinite_input_does_not_poison_state_and_bad_shapes_fall_back() {
        for kind in BuiltinKind::ALL {
            let mut processor = BuiltinProcessor::new(&kind.default_config(), 48_000, 2).unwrap();
            let mut output = [0.0; 4];
            assert_eq!(
                processor.process(
                    &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25],
                    &mut output
                ),
                ProcessStatus::Fallback
            );
            assert!(output.iter().all(|sample| sample.is_finite()));
            processor.process(&[0.25; 4], &mut output);
            assert!(output.iter().all(|sample| sample.is_finite()));
            assert_eq!(processor.process(&[], &mut []), ProcessStatus::Processed);
            assert_eq!(
                processor.process(&[0.5], &mut output),
                ProcessStatus::Fallback
            );
            assert_eq!(output, [0.5, 0.0, 0.0, 0.0]);
            assert_eq!(
                processor.process(&[0.5; 3], &mut [0.0; 3]),
                ProcessStatus::Fallback
            );
        }
    }
}
