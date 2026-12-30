//! Device enumeration, selection and CPAL stream I/O.
//!
//! Audio callbacks only convert samples/mix channels and push/pop the bounded
//! lock-free ring; they never allocate, lock, block, log or do I/O.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, FromSample, Sample, SampleFormat, SizedSample, StreamConfig, SupportedBufferSize,
    SupportedStreamConfig,
};

use crate::error::{EngineError, StreamFailure};
use crate::ring::{AudioConsumer, AudioProducer, audio_ring};

/// Direction for device listing/resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceDirection {
    Input,
    Output,
}

/// User-facing selector for an audio device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceSelector {
    Default,
    Index(usize),
    Auto(String),
}

/// Parse a CLI device selector: empty/"default", non-negative index, or
/// device ID/name (ID matched first, then exact name).
pub fn parse_selector(raw: &str) -> DeviceSelector {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return DeviceSelector::Default;
    }
    if trimmed.chars().all(|c| c.is_ascii_digit())
        && let Ok(index) = trimmed.parse::<usize>()
    {
        return DeviceSelector::Index(index);
    }
    DeviceSelector::Auto(trimmed.to_owned())
}

/// Information about one enumerated audio device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub index: usize,
    pub host: String,
    pub id: String,
    pub name: String,
    pub supports_input: bool,
    pub supports_output: bool,
    pub is_default_input: bool,
    pub is_default_output: bool,
    pub default_input_rate: Option<u32>,
    pub default_input_channels: Option<u16>,
    pub default_input_format: Option<String>,
    pub default_output_rate: Option<u32>,
    pub default_output_channels: Option<u16>,
    pub default_output_format: Option<String>,
}

/// Fatal stream error flag shared with the audio error callback.
#[derive(Default)]
pub struct StreamStatus {
    code: AtomicU8,
    active: AtomicBool,
}

impl StreamStatus {
    pub(crate) fn mark_active(&self) {
        self.active.store(true, Ordering::Relaxed);
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    pub(crate) fn record(&self, error: &cpal::Error) {
        let failure = match error.kind() {
            cpal::ErrorKind::DeviceChanged
            | cpal::ErrorKind::Xrun
            | cpal::ErrorKind::RealtimeDenied => return,
            cpal::ErrorKind::DeviceBusy => StreamFailure::DeviceBusy,
            cpal::ErrorKind::DeviceNotAvailable => StreamFailure::DeviceNotAvailable,
            cpal::ErrorKind::HostUnavailable => StreamFailure::HostUnavailable,
            cpal::ErrorKind::InvalidInput => StreamFailure::InvalidInput,
            cpal::ErrorKind::PermissionDenied => StreamFailure::PermissionDenied,
            cpal::ErrorKind::ResourceExhausted => StreamFailure::ResourceExhausted,
            cpal::ErrorKind::StreamInvalidated => StreamFailure::StreamInvalidated,
            cpal::ErrorKind::UnsupportedConfig => StreamFailure::UnsupportedConfig,
            cpal::ErrorKind::UnsupportedOperation => StreamFailure::UnsupportedOperation,
            cpal::ErrorKind::BackendError => StreamFailure::BackendError,
            _ => StreamFailure::Other,
        };
        let _ = self
            .code
            .compare_exchange(0, failure.code(), Ordering::Relaxed, Ordering::Relaxed);
    }

    pub fn failure(&self) -> Option<StreamFailure> {
        StreamFailure::from_code(self.code.load(Ordering::Relaxed))
    }
}

/// Open capture device handle (keeps the CPAL stream alive).
pub struct CaptureDevice {
    pub(crate) _stream: cpal::Stream,
    pub(crate) consumer: AudioConsumer,
    pub(crate) status: Arc<StreamStatus>,
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: SampleFormat,
}

/// Open playback device handle (keeps the CPAL stream alive).
pub struct PlaybackDevice {
    pub(crate) _stream: cpal::Stream,
    pub(crate) producer: AudioProducer,
    pub(crate) status: Arc<StreamStatus>,
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: SampleFormat,
}

fn device_id(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

/// Enumerate all devices across available hosts, preferring the first host in
/// CPAL's host order for default selection (PipeWire, PulseAudio, ALSA on
/// Linux; WASAPI on Windows).
pub fn list_devices() -> Result<Vec<DeviceInfo>, EngineError> {
    let host_ids = cpal::available_hosts();
    if host_ids.is_empty() {
        return Err(EngineError::NoAudioHost);
    }

    struct HostEntry {
        name: String,
        default_input: Option<String>,
        default_output: Option<String>,
        devices: Vec<cpal::Device>,
    }

    let mut hosts = Vec::new();
    let mut last_error: Option<String> = None;

    for host_id in host_ids {
        let host = match cpal::host_from_id(host_id) {
            Ok(host) => host,
            Err(err) => {
                last_error = Some(err.to_string());
                continue;
            }
        };
        let default_input = host.default_input_device().and_then(|d| device_id(&d));
        let default_output = host.default_output_device().and_then(|d| device_id(&d));
        let devices = match host.devices() {
            Ok(iter) => iter.collect::<Vec<_>>(),
            Err(err) => {
                last_error = Some(err.to_string());
                continue;
            }
        };
        hosts.push(HostEntry {
            name: host_id.to_string(),
            default_input,
            default_output,
            devices,
        });
    }

    if hosts.is_empty() {
        return match last_error {
            Some(message) => Err(EngineError::DeviceEnumeration(message)),
            None => Err(EngineError::NoAudioHost),
        };
    }

    let preferred_input = hosts.iter().find_map(|host| {
        host.default_input
            .as_ref()
            .map(|id| (host.name.clone(), id.clone()))
    });
    let preferred_output = hosts.iter().find_map(|host| {
        host.default_output
            .as_ref()
            .map(|id| (host.name.clone(), id.clone()))
    });

    let mut infos = Vec::new();
    for host in &hosts {
        for device in &host.devices {
            let Some(id) = device_id(device) else {
                continue;
            };
            let supports_input = device.supports_input();
            let supports_output = device.supports_output();
            if !supports_input && !supports_output {
                continue;
            }
            let name = device.to_string();
            let input_config = if supports_input {
                device.default_input_config().ok()
            } else {
                None
            };
            let output_config = if supports_output {
                device.default_output_config().ok()
            } else {
                None
            };
            let is_default_input =
                preferred_input
                    .as_ref()
                    .is_some_and(|(host_name, default_id)| {
                        host_name == &host.name && default_id == &id
                    });
            let is_default_output =
                preferred_output
                    .as_ref()
                    .is_some_and(|(host_name, default_id)| {
                        host_name == &host.name && default_id == &id
                    });

            infos.push(DeviceInfo {
                index: infos.len(),
                host: host.name.clone(),
                id: id.clone(),
                name,
                supports_input,
                supports_output,
                is_default_input,
                is_default_output,
                default_input_rate: input_config.as_ref().map(|c| c.sample_rate()),
                default_input_channels: input_config.as_ref().map(|c| c.channels()),
                default_input_format: input_config
                    .as_ref()
                    .map(|c| format!("{:?}", c.sample_format())),
                default_output_rate: output_config.as_ref().map(|c| c.sample_rate()),
                default_output_channels: output_config.as_ref().map(|c| c.channels()),
                default_output_format: output_config
                    .as_ref()
                    .map(|c| format!("{:?}", c.sample_format())),
            });
        }
    }
    Ok(infos)
}

fn resolve_in<'a>(
    devices: &'a [DeviceInfo],
    selector: &DeviceSelector,
    direction: DeviceDirection,
) -> Result<&'a DeviceInfo, EngineError> {
    let supports = |device: &DeviceInfo| match direction {
        DeviceDirection::Input => device.supports_input,
        DeviceDirection::Output => device.supports_output,
    };
    let label = match direction {
        DeviceDirection::Input => "input",
        DeviceDirection::Output => "output",
    };

    match selector {
        DeviceSelector::Default => devices
            .iter()
            .find(|device| {
                supports(device) && {
                    match direction {
                        DeviceDirection::Input => device.is_default_input,
                        DeviceDirection::Output => device.is_default_output,
                    }
                }
            })
            .ok_or_else(|| EngineError::DeviceNotFound(format!("default {label} device"))),
        DeviceSelector::Index(index) => {
            let device = devices
                .get(*index)
                .ok_or_else(|| EngineError::DeviceNotFound(format!("device index {index}")))?;
            if !supports(device) {
                return Err(EngineError::DeviceNotFound(format!(
                    "device index {index} has no {label}"
                )));
            }
            Ok(device)
        }
        DeviceSelector::Auto(query) => {
            let by_id: Vec<&DeviceInfo> = devices
                .iter()
                .filter(|device| supports(device) && device.id == *query)
                .collect();
            if by_id.len() == 1 {
                return Ok(by_id[0]);
            }
            if by_id.len() > 1 {
                return Err(EngineError::AmbiguousDevice(format!(
                    "multiple {label} devices share id {query}"
                )));
            }
            let by_name: Vec<&DeviceInfo> = devices
                .iter()
                .filter(|device| supports(device) && device.name == *query)
                .collect();
            match by_name.len() {
                1 => Ok(by_name[0]),
                0 => Err(EngineError::DeviceNotFound(format!(
                    "{label} device {query:?}"
                ))),
                _ => Err(EngineError::AmbiguousDevice(format!(
                    "multiple {label} devices match name {query:?}; use an index or exact id"
                ))),
            }
        }
    }
}

/// Resolve a selector to device info using the current enumeration.
pub fn resolve_device(
    selector: &DeviceSelector,
    direction: DeviceDirection,
) -> Result<DeviceInfo, EngineError> {
    let devices = list_devices()?;
    resolve_in(&devices, selector, direction).cloned()
}

fn find_cpal_device(info: &DeviceInfo) -> Result<cpal::Device, EngineError> {
    for host_id in cpal::available_hosts() {
        if host_id.to_string() != info.host {
            continue;
        }
        let host = cpal::host_from_id(host_id)
            .map_err(|err| EngineError::DeviceEnumeration(err.to_string()))?;
        let devices = host
            .devices()
            .map_err(|err| EngineError::DeviceEnumeration(err.to_string()))?;
        for device in devices {
            if device_id(&device).as_deref() == Some(info.id.as_str()) {
                return Ok(device);
            }
        }
    }
    Err(EngineError::DeviceNotFound(info.id.clone()))
}

fn ring_capacity(sample_rate: u32) -> usize {
    // Bounded backlog: target about 50 ms, rounded up to a power of two
    // (4096 samples at 48 kHz = ~85 ms). This caps latency if one side of the
    // pipeline is briefly slow to start or runs with a different clock.
    ((sample_rate as usize) / 20).max(1024).next_power_of_two()
}

fn buffer_candidates(base: StreamConfig, supported: SupportedBufferSize) -> Vec<BufferSize> {
    let SupportedBufferSize::Range { min, max } = supported else {
        return vec![BufferSize::Default];
    };
    if max == 0 {
        return vec![BufferSize::Default];
    }
    let lower = min.max(1);
    let mut candidates = Vec::with_capacity(3);
    // Prefer ~5 ms, then ~10 ms, then the backend default. Each candidate is
    // clamped to the device's advertised range and deduplicated.
    for divisor in [200u32, 100u32] {
        let desired = (base.sample_rate / divisor).max(1);
        let chosen = if lower <= max {
            desired.clamp(lower, max)
        } else {
            max
        };
        let candidate = BufferSize::Fixed(chosen);
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    if !candidates.contains(&BufferSize::Default) {
        candidates.push(BufferSize::Default);
    }
    candidates
}

fn with_buffer_size(base: StreamConfig, buffer_size: BufferSize) -> StreamConfig {
    StreamConfig {
        buffer_size,
        ..base
    }
}

fn build_capture_device(
    device: &cpal::Device,
    stream_config: StreamConfig,
    supported: SupportedStreamConfig,
) -> Result<CaptureDevice, EngineError> {
    let sample_format = supported.sample_format();
    let channels = supported.channels().max(1);
    let sample_rate = supported.sample_rate();
    let (producer, consumer) = audio_ring(ring_capacity(sample_rate));
    let status = Arc::new(StreamStatus::default());
    let error_status = Arc::clone(&status);

    let stream = match sample_format {
        SampleFormat::F32 => {
            build_input_stream::<f32>(device, stream_config, channels, producer, error_status)?
        }
        SampleFormat::I16 => {
            build_input_stream::<i16>(device, stream_config, channels, producer, error_status)?
        }
        SampleFormat::U16 => {
            build_input_stream::<u16>(device, stream_config, channels, producer, error_status)?
        }
        SampleFormat::I32 => {
            build_input_stream::<i32>(device, stream_config, channels, producer, error_status)?
        }
        SampleFormat::U32 => {
            build_input_stream::<u32>(device, stream_config, channels, producer, error_status)?
        }
        other => {
            return Err(EngineError::UnsupportedSampleFormat(format!("{other:?}")));
        }
    };

    stream
        .play()
        .map_err(|err| EngineError::StreamOpen(format!("failed to start input stream: {err}")))?;
    Ok(CaptureDevice {
        _stream: stream,
        consumer,
        status,
        sample_rate,
        channels,
        sample_format,
    })
}

pub(crate) fn open_input(selector: &DeviceSelector) -> Result<CaptureDevice, EngineError> {
    open_input_with_info(selector).map(|(device, _info)| device)
}

pub fn open_input_with_info(
    selector: &DeviceSelector,
) -> Result<(CaptureDevice, DeviceInfo), EngineError> {
    let info = resolve_device(selector, DeviceDirection::Input)?;
    let device = find_cpal_device(&info)?;
    let supported = device
        .default_input_config()
        .map_err(|err| EngineError::StreamOpen(format!("input {}: {err}", info.name)))?;
    let base_config: StreamConfig = supported.into();
    let candidates = buffer_candidates(base_config, *supported.buffer_size());
    let mut last_error = None;
    for buffer_size in candidates {
        let config = with_buffer_size(base_config, buffer_size);
        match build_capture_device(&device, config, supported) {
            Ok(device) => return Ok((device, info)),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        EngineError::StreamOpen("no supported input stream configuration".to_owned())
    }))
}

fn build_playback_device(
    device: &cpal::Device,
    stream_config: StreamConfig,
    supported: SupportedStreamConfig,
) -> Result<PlaybackDevice, EngineError> {
    let sample_format = supported.sample_format();
    let channels = supported.channels().max(1);
    let sample_rate = supported.sample_rate();
    let (producer, consumer) = audio_ring(ring_capacity(sample_rate));
    let status = Arc::new(StreamStatus::default());
    let error_status = Arc::clone(&status);

    let stream = match sample_format {
        SampleFormat::F32 => {
            build_output_stream::<f32>(device, stream_config, channels, consumer, error_status)?
        }
        SampleFormat::I16 => {
            build_output_stream::<i16>(device, stream_config, channels, consumer, error_status)?
        }
        SampleFormat::U16 => {
            build_output_stream::<u16>(device, stream_config, channels, consumer, error_status)?
        }
        SampleFormat::I32 => {
            build_output_stream::<i32>(device, stream_config, channels, consumer, error_status)?
        }
        SampleFormat::U32 => {
            build_output_stream::<u32>(device, stream_config, channels, consumer, error_status)?
        }
        other => {
            return Err(EngineError::UnsupportedSampleFormat(format!("{other:?}")));
        }
    };

    stream
        .play()
        .map_err(|err| EngineError::StreamOpen(format!("failed to start output stream: {err}")))?;
    Ok(PlaybackDevice {
        _stream: stream,
        producer,
        status,
        sample_rate,
        channels,
        sample_format,
    })
}

pub(crate) fn open_output(selector: &DeviceSelector) -> Result<PlaybackDevice, EngineError> {
    open_output_with_info(selector).map(|(device, _info)| device)
}

pub fn open_output_with_info(
    selector: &DeviceSelector,
) -> Result<(PlaybackDevice, DeviceInfo), EngineError> {
    let info = resolve_device(selector, DeviceDirection::Output)?;
    let device = find_cpal_device(&info)?;
    let supported = device
        .default_output_config()
        .map_err(|err| EngineError::StreamOpen(format!("output {}: {err}", info.name)))?;
    let base_config: StreamConfig = supported.into();
    let candidates = buffer_candidates(base_config, *supported.buffer_size());
    let mut last_error = None;
    for buffer_size in candidates {
        let config = with_buffer_size(base_config, buffer_size);
        match build_playback_device(&device, config, supported) {
            Ok(device) => return Ok((device, info)),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        EngineError::StreamOpen("no supported output stream configuration".to_owned())
    }))
}

fn build_input_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    channels: u16,
    producer: AudioProducer,
    status: Arc<StreamStatus>,
) -> Result<cpal::Stream, EngineError>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let channel_count = usize::from(channels.max(1));
    let active_status = Arc::clone(&status);
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _info: &cpal::InputCallbackInfo| {
                active_status.mark_active();
                let inverse = 1.0 / channel_count as f32;
                let mut index = 0;
                while index + channel_count <= data.len() {
                    let mut sum = 0.0f32;
                    for &sample in &data[index..index + channel_count] {
                        sum += f32::from_sample(sample);
                    }
                    let _ = producer.push(sum * inverse);
                    index += channel_count;
                }
            },
            move |error: cpal::Error| status.record(&error),
            None,
        )
        .map_err(|err| EngineError::StreamOpen(format!("failed to build input stream: {err}")))
}

fn build_output_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    channels: u16,
    consumer: AudioConsumer,
    status: Arc<StreamStatus>,
) -> Result<cpal::Stream, EngineError>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channel_count = usize::from(channels.max(1));
    let active_status = Arc::clone(&status);
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
                active_status.mark_active();
                let mut chunks = data.chunks_exact_mut(channel_count);
                for frame in &mut chunks {
                    let sample = T::from_sample(consumer.pop().unwrap_or(0.0));
                    for slot in frame {
                        *slot = sample;
                    }
                }
                let silence = T::from_sample(0.0);
                for slot in chunks.into_remainder() {
                    *slot = silence;
                }
            },
            move |error: cpal::Error| status.record(&error),
            None,
        )
        .map_err(|err| EngineError::StreamOpen(format!("failed to build output stream: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(index: usize, name: &str, id: &str, input: bool, output: bool) -> DeviceInfo {
        DeviceInfo {
            index,
            host: "ALSA".to_owned(),
            id: id.to_owned(),
            name: name.to_owned(),
            supports_input: input,
            supports_output: output,
            is_default_input: false,
            is_default_output: false,
            default_input_rate: None,
            default_input_channels: None,
            default_input_format: None,
            default_output_rate: None,
            default_output_channels: None,
            default_output_format: None,
        }
    }

    #[test]
    fn low_latency_buffer_candidates_clamp_and_fall_back() {
        let base = StreamConfig {
            channels: 2,
            sample_rate: 48_000,
            buffer_size: BufferSize::Default,
        };
        let candidates = buffer_candidates(base, SupportedBufferSize::Range { min: 32, max: 8192 });
        assert_eq!(
            candidates,
            vec![
                BufferSize::Fixed(240),
                BufferSize::Fixed(480),
                BufferSize::Default,
            ]
        );

        let clamped = buffer_candidates(
            base,
            SupportedBufferSize::Range {
                min: 1024,
                max: 2048,
            },
        );
        assert_eq!(clamped, vec![BufferSize::Fixed(1024), BufferSize::Default]);

        let unknown = buffer_candidates(base, SupportedBufferSize::Unknown);
        assert_eq!(unknown, vec![BufferSize::Default]);
        let zero_range = buffer_candidates(base, SupportedBufferSize::Range { min: 0, max: 0 });
        assert_eq!(zero_range, vec![BufferSize::Default]);
    }

    #[test]
    fn ring_capacity_is_bounded() {
        assert_eq!(ring_capacity(48_000), 4096);
        assert_eq!(ring_capacity(44_100), 4096);
        assert_eq!(ring_capacity(8_000), 1024);
    }

    #[test]
    fn parses_selectors() {
        assert_eq!(parse_selector(""), DeviceSelector::Default);
        assert_eq!(parse_selector("default"), DeviceSelector::Default);
        assert_eq!(parse_selector(" 2 "), DeviceSelector::Index(2));
        assert_eq!(
            parse_selector("usb-mic"),
            DeviceSelector::Auto("usb-mic".to_owned())
        );
    }

    #[test]
    fn resolves_default_index_id_and_name() {
        let mut devices = vec![
            device(0, "Speakers", "out-1", false, true),
            device(1, "USB Mic", "in-1", true, false),
            device(2, "USB Mic", "in-2", true, false),
        ];
        devices[0].is_default_output = true;
        devices[1].is_default_input = true;

        assert_eq!(
            resolve_in(&devices, &DeviceSelector::Default, DeviceDirection::Output)
                .expect("default output")
                .index,
            0
        );
        assert_eq!(
            resolve_in(&devices, &DeviceSelector::Index(1), DeviceDirection::Input)
                .expect("index input")
                .index,
            1
        );
        assert_eq!(
            resolve_in(
                &devices,
                &DeviceSelector::Auto("in-2".to_owned()),
                DeviceDirection::Input
            )
            .expect("id input")
            .index,
            2
        );
        assert!(matches!(
            resolve_in(
                &devices,
                &DeviceSelector::Auto("USB Mic".to_owned()),
                DeviceDirection::Input
            ),
            Err(EngineError::AmbiguousDevice(_))
        ));
        assert!(matches!(
            resolve_in(&devices, &DeviceSelector::Index(0), DeviceDirection::Input),
            Err(EngineError::DeviceNotFound(_))
        ));
    }
}
