use anyhow::{Context, Result, anyhow, bail};
use mixdock_core::{
    AudioProcessor, BuiltinProcessor, ChainRuntime, FilterSlot, FilterSource, PluginKind,
    ProcessStatus, RouteMode,
};
use parking_lot::Mutex;
use smallvec::SmallVec;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
    },
    thread,
};
use vst_audio::{
    AudioEndpoint, AudioStatus, Configuration, Fallback, Host, Instance, PluginDescriptor,
    PluginFormat, RecoveryPolicy,
};
use wasapi::{
    DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat, calculate_period_100ns,
    deinitialize, initialize_mta,
};

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub name: String,
    pub id: String,
}

#[derive(Clone, Debug)]
pub struct RouteConfig {
    pub capture_id: String,
    pub render_id: String,
    pub worker: PathBuf,
    pub sample_rate: u32,
    pub quantum: u32,
    pub channels: usize,
    pub mode: RouteMode,
    /// Shared mode permits soundboard/other app playback on the same endpoint.
    /// Exclusive mode remains the default chosen by the UI for shortest routing.
    pub shared: bool,
    pub filters: Vec<FilterSlot>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum RouteState {
    Stopped = 0,
    Starting = 1,
    Running = 2,
    Failed = 3,
}

#[derive(Clone, Debug)]
pub struct Telemetry {
    pub state: RouteState,
    pub callbacks: u64,
    pub frames: u64,
    pub xruns: u64,
    pub plugin_fallbacks: u64,
    pub invalid_samples: u64,
    pub clipped_samples: u64,
    pub latency_frames: u32,
    pub error: String,
}

struct Shared {
    stop: AtomicBool,
    state: AtomicU8,
    callbacks: AtomicU64,
    frames: AtomicU64,
    xruns: AtomicU64,
    plugin_fallbacks: AtomicU64,
    invalid_samples: AtomicU64,
    clipped_samples: AtomicU64,
    latency_frames: AtomicU32,
    error: Mutex<String>,
}

pub struct RouteController {
    shared: Arc<Shared>,
    handle: Option<thread::JoinHandle<()>>,
}

impl RouteController {
    pub fn start(config: RouteConfig) -> Self {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            state: AtomicU8::new(RouteState::Starting as u8),
            callbacks: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            xruns: AtomicU64::new(0),
            plugin_fallbacks: AtomicU64::new(0),
            invalid_samples: AtomicU64::new(0),
            clipped_samples: AtomicU64::new(0),
            latency_frames: AtomicU32::new(0),
            error: Mutex::new(String::new()),
        });
        let state = shared.clone();
        let handle = thread::Builder::new()
            .name("mixdock-audio".into())
            .spawn(move || {
                if let Err(error) = route(config, &state) {
                    *state.error.lock() = format!("{error:#}");
                    state
                        .state
                        .store(RouteState::Failed as u8, Ordering::Release);
                } else {
                    state
                        .state
                        .store(RouteState::Stopped as u8, Ordering::Release);
                }
            })
            .expect("failed to spawn audio thread");
        Self {
            shared,
            handle: Some(handle),
        }
    }

    pub fn telemetry(&self) -> Telemetry {
        let state = match self.shared.state.load(Ordering::Acquire) {
            1 => RouteState::Starting,
            2 => RouteState::Running,
            3 => RouteState::Failed,
            _ => RouteState::Stopped,
        };
        Telemetry {
            state,
            callbacks: self.shared.callbacks.load(Ordering::Relaxed),
            frames: self.shared.frames.load(Ordering::Relaxed),
            xruns: self.shared.xruns.load(Ordering::Relaxed),
            plugin_fallbacks: self.shared.plugin_fallbacks.load(Ordering::Relaxed),
            invalid_samples: self.shared.invalid_samples.load(Ordering::Relaxed),
            clipped_samples: self.shared.clipped_samples.load(Ordering::Relaxed),
            latency_frames: self.shared.latency_frames.load(Ordering::Relaxed),
            error: self.shared.error.lock().clone(),
        }
    }

    pub fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RouteController {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn enumerate_devices(direction: Direction) -> Result<Vec<DeviceInfo>> {
    thread::Builder::new()
        .name("mixdock-device-enumeration".into())
        .spawn(move || -> Result<Vec<DeviceInfo>> {
            initialize_mta().ok().context("initialize COM")?;
            let result = (|| {
                let enumerator = DeviceEnumerator::new().context("create WASAPI enumerator")?;
                let collection = enumerator
                    .get_device_collection(&direction)
                    .context("enumerate WASAPI devices")?;
                let mut devices = Vec::new();
                for item in &collection {
                    let device = item.context("read WASAPI device")?;
                    devices.push(DeviceInfo {
                        name: device.get_friendlyname().context("read device name")?,
                        id: device.get_id().context("read device id")?,
                    });
                }
                Ok(devices)
            })();
            deinitialize();
            result
        })
        .context("spawn device enumerator")?
        .join()
        .map_err(|_| anyhow!("device enumeration thread panicked"))?
}

fn route(config: RouteConfig, shared: &Arc<Shared>) -> Result<()> {
    if config.capture_id.is_empty() || config.render_id.is_empty() {
        bail!("select both capture and render devices");
    }
    if config.channels == 0 || config.quantum == 0 {
        bail!("channels and quantum must be nonzero");
    }

    initialize_mta()
        .ok()
        .context("initialize COM for audio route")?;
    let result = route_initialized(config, shared);
    deinitialize();
    result
}

fn route_initialized(config: RouteConfig, shared: &Arc<Shared>) -> Result<()> {
    let enumerator = DeviceEnumerator::new().context("create WASAPI enumerator")?;
    let capture_device = enumerator
        .get_device(&config.capture_id)
        .context("open capture device")?;
    let render_device = enumerator
        .get_device(&config.render_id)
        .context("open render device")?;
    let mut capture_client = capture_device
        .get_iaudioclient()
        .context("create capture client")?;
    let mut render_client = render_device
        .get_iaudioclient()
        .context("create render client")?;

    let desired = WaveFormat::new(
        32,
        32,
        &SampleType::Float,
        config.sample_rate as usize,
        config.channels,
        None,
    );
    let (capture_format, render_format) = if config.shared {
        // The Windows audio engine converts device formats at the boundary.
        // The application's buffers remain float32 with the selected channels
        // and rate, including when a device's native mix format differs.
        (desired.clone(), desired.clone())
    } else {
        (
            capture_client
                .is_supported_exclusive_with_quirks(&desired)
                .context("capture device does not support 32-bit float exclusive mode")?,
            render_client
                .is_supported_exclusive_with_quirks(&desired)
                .context("render device does not support 32-bit float exclusive mode")?,
        )
    };
    let expected_align = config.channels * std::mem::size_of::<f32>();
    if capture_format.get_blockalign() as usize != expected_align
        || render_format.get_blockalign() as usize != expected_align
    {
        bail!("format negotiation did not preserve 32-bit float channels");
    }

    let desired_period = calculate_period_100ns(config.quantum as i64, config.sample_rate as i64);
    let (capture_mode, render_mode) = if config.shared {
        // Shared engine cadence is controlled by Windows. Request at least a
        // 20 ms buffer to tolerate independent capture/render device clocks.
        let mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: desired_period.max(200_000),
        };
        (mode, mode)
    } else {
        let capture_period = capture_client
            .calculate_aligned_period_near(desired_period, Some(128), &capture_format)
            .context("calculate capture period")?;
        let render_period = render_client
            .calculate_aligned_period_near(desired_period, Some(128), &render_format)
            .context("calculate render period")?;
        (
            StreamMode::EventsExclusive {
                period_hns: capture_period,
            },
            StreamMode::EventsExclusive {
                period_hns: render_period,
            },
        )
    };
    capture_client
        .initialize_client(&capture_format, &Direction::Capture, &capture_mode)
        .context("initialize event-driven capture in the selected sharing mode")?;
    render_client
        .initialize_client(&render_format, &Direction::Render, &render_mode)
        .context("initialize event-driven render in the selected sharing mode")?;

    let capture_event = capture_client
        .set_get_eventhandle()
        .context("create capture event")?;
    let _render_event = render_client
        .set_get_eventhandle()
        .context("create render event")?;
    let capture_buffer_frames = capture_client.get_buffer_size()? as usize;
    let render_buffer_frames = render_client.get_buffer_size()? as usize;
    let max_callback_frames = capture_buffer_frames
        .max(render_buffer_frames)
        .max(config.quantum as usize);

    let (processors, instances, latency_frames) = if config.mode == RouteMode::HardBypass {
        (Vec::new(), Vec::new(), 0)
    } else {
        load_processors(&config, max_callback_frames)?
    };
    shared
        .latency_frames
        .store(latency_frames as u32, Ordering::Relaxed);
    let mut chain = ChainRuntime::with_compensation(
        processors,
        max_callback_frames * config.channels,
        latency_frames * config.channels,
    );
    let _instances = instances;

    let capture = capture_client
        .get_audiocaptureclient()
        .context("create capture service")?;
    let render = render_client
        .get_audiorenderclient()
        .context("create render service")?;
    let mut capture_bytes = vec![0_u8; capture_buffer_frames * expected_align];
    let initial_frames = render_client.get_available_space_in_frames()? as usize;
    render
        .write_to_device(
            initial_frames,
            &vec![0_u8; initial_frames * expected_align],
            None,
        )
        .context("prime render buffer")?;

    render_client.start_stream().context("start render")?;
    capture_client.start_stream().context("start capture")?;
    shared
        .state
        .store(RouteState::Running as u8, Ordering::Release);

    let maximum_queue = config.sample_rate as usize * config.channels;
    let mut queue = VecDeque::<f32>::with_capacity(maximum_queue);
    let mut captured = vec![0.0_f32; capture_buffer_frames * config.channels];
    let mut processed = vec![0.0_f32; capture_buffer_frames * config.channels];
    let mut output_bytes = vec![0_u8; render_buffer_frames * expected_align];

    while !shared.stop.load(Ordering::Acquire) {
        if capture_event.wait_for_event(100).is_err() {
            continue;
        }
        // Shared capture can queue several packets behind one event. Drain the
        // available packets so a delayed callback does not add permanent lag.
        loop {
            if shared.stop.load(Ordering::Acquire)
                || (config.shared && capture.get_next_packet_size()?.unwrap_or(0) == 0)
            {
                break;
            }
            let (frames, info) = capture
                .read_from_device(&mut capture_bytes)
                .context("capture audio")?;
            let frames = frames as usize;
            if frames == 0 {
                break;
            }
            let sample_count = frames * config.channels;
            let input = &capture_bytes[..sample_count * 4];
            if info.flags.silent {
                captured[..sample_count].fill(0.0);
            } else {
                let (samples, remainder) = input.as_chunks::<4>();
                debug_assert!(remainder.is_empty());
                for (target, sample) in captured[..sample_count].iter_mut().zip(samples) {
                    *target = f32::from_le_bytes(*sample);
                }
            }
            if info.flags.data_discontinuity {
                shared.xruns.fetch_add(1, Ordering::Relaxed);
            }
            let status = chain.process(
                config.mode,
                &captured[..sample_count],
                &mut processed[..sample_count],
            );
            if status == ProcessStatus::Fallback {
                shared.plugin_fallbacks.fetch_add(1, Ordering::Relaxed);
            }
            let chain_telemetry = chain.telemetry();
            shared.invalid_samples.store(
                chain_telemetry
                    .slots
                    .iter()
                    .map(|slot| slot.invalid_samples)
                    .sum(),
                Ordering::Relaxed,
            );
            shared.clipped_samples.store(
                chain_telemetry
                    .slots
                    .iter()
                    .map(|slot| slot.clipped_samples)
                    .sum(),
                Ordering::Relaxed,
            );
            if queue.len() + sample_count > maximum_queue {
                let discard = (queue.len() + sample_count - maximum_queue).min(queue.len());
                queue.drain(..discard);
                shared.xruns.fetch_add(1, Ordering::Relaxed);
            }
            queue.extend(&processed[..sample_count]);

            let available = render_client.get_available_space_in_frames()? as usize;
            if available > 0 {
                let needed = available * config.channels;
                output_bytes.resize(needed * 4, 0);
                let mut underflow = false;
                let (samples, remainder) = output_bytes.as_chunks_mut::<4>();
                debug_assert!(remainder.is_empty());
                for (index, bytes) in samples.iter_mut().enumerate() {
                    let sample = queue.pop_front().unwrap_or_else(|| {
                        underflow = true;
                        0.0
                    });
                    bytes.copy_from_slice(&sample.to_le_bytes());
                    debug_assert!(index < needed);
                }
                if underflow {
                    shared.xruns.fetch_add(1, Ordering::Relaxed);
                }
                render
                    .write_to_device(available, &output_bytes, None)
                    .context("render audio")?;
            }
            shared.callbacks.fetch_add(1, Ordering::Relaxed);
            shared.frames.fetch_add(frames as u64, Ordering::Relaxed);
            if !config.shared {
                break;
            }
        }
    }

    let _ = capture_client.stop_stream();
    let _ = render_client.stop_stream();
    Ok(())
}

fn load_processors(
    config: &RouteConfig,
    max_callback_frames: usize,
) -> Result<(Vec<RouteProcessor>, Vec<Instance>, usize)> {
    let host = Host::new(&config.worker);
    let mut processors = Vec::new();
    let mut instances = Vec::new();
    let mut total_latency = 0;

    for slot in config.filters.iter().filter(|slot| slot.enabled) {
        let FilterSource::Plugin {
            path,
            kind,
            class_id,
        } = &slot.source
        else {
            if let FilterSource::Builtin(settings) = &slot.source {
                processors.push(RouteProcessor::Builtin(Box::new(
                    BuiltinProcessor::new(settings, config.sample_rate, config.channels)
                        .map_err(|error| anyhow!(error))?,
                )));
            }
            continue;
        };
        let format = match kind {
            PluginKind::Vst2 => PluginFormat::Vst2,
            PluginKind::Vst3 => PluginFormat::Vst3,
        };
        let plugin_path = absolute_path(path);
        let mut descriptor = PluginDescriptor::new(&plugin_path, format);
        descriptor.class_id = *class_id;
        if descriptor.class_id.is_none() && format == PluginFormat::Vst3 {
            descriptor.class_id = host
                .scan(&descriptor)
                .with_context(|| format!("scan {path}"))?
                .first()
                .map(|class| class.id);
        }
        let settings = Configuration {
            sample_rate: config.sample_rate,
            quantum: config.quantum,
            max_callback_frames: Some(max_callback_frames as u32),
            fallback: Fallback::DelayedInput,
            recovery: RecoveryPolicy::Watch,
            ..Configuration::default()
        };
        let mut instance = host
            .spawn(&descriptor, &settings, None)
            .with_context(|| format!("start {path}"))?;
        let endpoint = instance
            .take_audio()
            .ok_or_else(|| anyhow!("plugin did not provide an audio endpoint"))?;
        let processor = VstProcessor::new(endpoint, config.channels, max_callback_frames)?;
        total_latency += processor.latency_frames;
        processors.push(RouteProcessor::Vst(Box::new(processor)));
        instances.push(instance);
    }
    Ok((processors, instances, total_latency))
}

enum RouteProcessor {
    Builtin(Box<BuiltinProcessor>),
    Vst(Box<VstProcessor>),
}

impl AudioProcessor for RouteProcessor {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> ProcessStatus {
        match self {
            Self::Builtin(processor) => processor.process(input, output),
            Self::Vst(processor) => processor.process(input, output),
        }
    }
}

fn absolute_path(path: impl AsRef<std::path::Path>) -> PathBuf {
    let path = path.as_ref();
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|directory| directory.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

struct VstProcessor {
    endpoint: AudioEndpoint,
    route_channels: usize,
    inputs: Vec<Vec<f32>>,
    outputs: Vec<Vec<f32>>,
    latency_frames: usize,
}

impl VstProcessor {
    fn new(endpoint: AudioEndpoint, route_channels: usize, max_frames: usize) -> Result<Self> {
        let geometry = endpoint.geometry();
        if geometry.input_channels == 0 || geometry.output_channels == 0 {
            bail!("instrument-only plugins are not valid audio filters");
        }
        if geometry.input_channels > 8 || geometry.output_channels > 8 {
            bail!("plugins with more than eight main-bus channels are not supported");
        }
        let latency_frames = endpoint.latency_frames();
        Ok(Self {
            endpoint,
            route_channels,
            inputs: vec![vec![0.0; max_frames]; geometry.input_channels as usize],
            outputs: vec![vec![0.0; max_frames]; geometry.output_channels as usize],
            latency_frames,
        })
    }
}

impl AudioProcessor for VstProcessor {
    fn process(&mut self, input: &[f32], output: &mut [f32]) -> ProcessStatus {
        let frames = input.len() / self.route_channels;
        for plane in &mut self.inputs {
            plane[..frames].fill(0.0);
        }
        for frame in 0..frames {
            for channel in 0..self.inputs.len().min(self.route_channels) {
                self.inputs[channel][frame] = input[frame * self.route_channels + channel];
            }
        }
        let inputs = self
            .inputs
            .iter()
            .map(|plane| &plane[..frames])
            .collect::<SmallVec<[&[f32]; 8]>>();
        let mut outputs = self
            .outputs
            .iter_mut()
            .map(|plane| &mut plane[..frames])
            .collect::<SmallVec<[&mut [f32]; 8]>>();
        let status = self.endpoint.process(&inputs, &mut outputs);
        drop(outputs);
        for frame in 0..frames {
            for channel in 0..self.route_channels {
                output[frame * self.route_channels + channel] =
                    self.outputs[channel.min(self.outputs.len() - 1)][frame];
            }
        }
        match status {
            AudioStatus::Processed => ProcessStatus::Processed,
            AudioStatus::Fallback => ProcessStatus::Fallback,
            AudioStatus::InvalidBuffer | AudioStatus::InvalidEvents => {
                output.copy_from_slice(input);
                ProcessStatus::Fallback
            }
        }
    }
}

#[cfg(test)]
mod builtin_route_tests {
    use super::*;
    use mixdock_core::{BuiltinConfig, BuiltinKind};

    #[test]
    fn native_chain_runs_without_worker_and_honors_order_and_bypass() {
        let config = RouteConfig {
            capture_id: String::new(),
            render_id: String::new(),
            worker: PathBuf::from("does-not-exist.exe"),
            sample_rate: 48000,
            quantum: 128,
            channels: 2,
            mode: RouteMode::Filtered,
            shared: false,
            filters: vec![
                FilterSlot {
                    id: 1,
                    name: String::new(),
                    enabled: true,
                    source: FilterSource::Builtin(BuiltinConfig::Gain { gain_db: 6.0206 }),
                },
                FilterSlot {
                    id: 2,
                    name: String::new(),
                    enabled: true,
                    source: FilterSource::Builtin(BuiltinConfig::Limiter {
                        threshold_db: -6.0206,
                        release_ms: 60.0,
                    }),
                },
                FilterSlot {
                    id: 3,
                    name: String::new(),
                    enabled: false,
                    source: FilterSource::Plugin {
                        path: "does-not-exist.vst3".into(),
                        kind: PluginKind::Vst3,
                        class_id: None,
                    },
                },
            ],
        };
        let (processors, instances, latency) = load_processors(&config, 128).unwrap();
        assert!(instances.is_empty());
        assert_eq!(latency, 0);
        let mut chain = ChainRuntime::new(processors, 256);
        let input = [0.4, -0.2];
        let mut output = [0.0; 2];
        chain.process(RouteMode::Filtered, &input, &mut output);
        assert!((output[0] - 0.5).abs() < 1e-5);
        assert!((output[1] + 0.25).abs() < 1e-5);
        chain.process(RouteMode::HardBypass, &input, &mut output);
        assert_eq!(input, output);
        assert!(chain.telemetry().slots.iter().all(|slot| slot.calls == 1));

        let mut reversed = config.clone();
        reversed.filters.swap(0, 1);
        let (processors, _, _) = load_processors(&reversed, 128).unwrap();
        ChainRuntime::new(processors, 256).process(RouteMode::Filtered, &input, &mut output);
        assert!((output[0] - 0.8).abs() < 1e-5);

        // Every offered kind can be constructed through the production factory.
        let mut offered = config;
        offered.filters = BuiltinKind::ALL
            .into_iter()
            .enumerate()
            .map(|(id, kind)| FilterSlot {
                id: id as u64,
                name: String::new(),
                enabled: true,
                source: FilterSource::Builtin(kind.default_config()),
            })
            .collect();
        assert_eq!(load_processors(&offered, 128).unwrap().0.len(), 6);
    }
}
