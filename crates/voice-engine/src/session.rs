//! Controllable voice session used by desktop clients.
//!
//! Audio callbacks only touch bounded SPSC rings; device switching, resampling,
//! Opus, crypto, mixing, level calculation and event emission all run on the
//! session worker thread.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::Stream;
use voice_protocol::crypto::SessionKeys;

use crate::audio_format::{FRAME_DURATION_MS, FRAME_SAMPLES, MAX_OPUS_FRAME_BYTES, SAMPLE_RATE};
use crate::client::{KeepaliveAction, KeepaliveConfig, ReceivedEvent, UdpTransport, VoiceClient};
use crate::device::{
    CaptureDevice, DeviceDirection, DeviceInfo, DeviceSelector, PlaybackDevice, StreamStatus,
    open_input_with_info, open_output_with_info,
};
use crate::error::EngineError;
use crate::mixer::MixerConfig;
use crate::opus_codec::OpusEncoder;
use crate::resample::StreamResampler;
use crate::ring::{AudioConsumer, AudioProducer};

const SPEAKING_HANG: Duration = Duration::from_millis(300);
const REMOTE_SPEAKING_WINDOW: Duration = Duration::from_millis(350);
const SPEAKING_THRESHOLD: f32 = 0.06;
const LEVEL_EVENT_INTERVAL: Duration = Duration::from_millis(100);
const DEVICE_RECOVERY_RETRY: Duration = Duration::from_millis(500);

/// Configuration for one controllable voice session.
pub struct VoiceSessionConfig {
    pub server: SocketAddr,
    pub session_id: [u8; 16],
    pub stream_id: u64,
    pub keys: SessionKeys,
    pub input: DeviceSelector,
    pub output: DeviceSelector,
}

/// Serializable-in-shell summary of a device currently in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSummary {
    pub id: String,
    pub name: String,
    pub host: String,
}

impl From<&DeviceInfo> for DeviceSummary {
    fn from(info: &DeviceInfo) -> Self {
        Self {
            id: info.id.clone(),
            name: info.name.clone(),
            host: info.host.clone(),
        }
    }
}

/// Commands sent from the UI thread to the session worker.
pub enum SessionCommand {
    SetMuted(bool),
    SetDeafened(bool),
    SetInputDevice {
        selector: DeviceSelector,
        reply: Sender<Result<DeviceSummary, String>>,
    },
    SetOutputDevice {
        selector: DeviceSelector,
        reply: Sender<Result<DeviceSummary, String>>,
    },
    SetStreamVolume {
        stream_id: u64,
        volume: f32,
    },
    Stop,
}

/// Events emitted by a running session worker.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    PathState {
        established: bool,
    },
    Levels {
        local_level: f32,
        local_speaking: bool,
        remote_speaking: Vec<u64>,
    },
    DeviceChanged {
        direction: DeviceDirection,
        device: DeviceSummary,
    },
    DeviceRecovering {
        direction: DeviceDirection,
        message: String,
    },
    Stopped {
        reason: Option<String>,
    },
}

/// Handle returned after devices and transport are open.
pub struct SessionStart {
    pub handle: JoinHandle<()>,
    pub input: DeviceSummary,
    pub output: DeviceSummary,
}

struct ActiveInput {
    _stream: Stream,
    consumer: AudioConsumer,
    status: Arc<StreamStatus>,
    rate: u32,
}

struct ActiveOutput {
    _stream: Stream,
    producer: AudioProducer,
    status: Arc<StreamStatus>,
    rate: u32,
}

struct SessionProcessor {
    input_resampler: StreamResampler,
    output_resampler: StreamResampler,
    encoder: OpusEncoder,
    input_48k: Vec<f32>,
    frame_buf: [f32; FRAME_SAMPLES],
    frame_len: usize,
    packet_buf: [u8; MAX_OPUS_FRAME_BYTES],
    playback: Vec<f32>,
}

impl SessionProcessor {
    fn new(input_rate: u32, output_rate: u32) -> Result<Self, EngineError> {
        Ok(Self {
            input_resampler: StreamResampler::new(input_rate, SAMPLE_RATE)?,
            output_resampler: StreamResampler::new(SAMPLE_RATE, output_rate)?,
            encoder: OpusEncoder::new()?,
            input_48k: Vec::with_capacity(4096),
            frame_buf: [0.0; FRAME_SAMPLES],
            frame_len: 0,
            packet_buf: [0u8; MAX_OPUS_FRAME_BYTES],
            playback: Vec::with_capacity(4096),
        })
    }

    fn set_input_rate(&mut self, input_rate: u32) -> Result<(), EngineError> {
        self.input_resampler = StreamResampler::new(input_rate, SAMPLE_RATE)?;
        self.input_48k.clear();
        self.frame_buf = [0.0; FRAME_SAMPLES];
        self.frame_len = 0;
        Ok(())
    }

    fn set_output_rate(&mut self, output_rate: u32) -> Result<(), EngineError> {
        self.output_resampler = StreamResampler::new(SAMPLE_RATE, output_rate)?;
        self.playback.clear();
        Ok(())
    }

    fn process_capture(
        &mut self,
        client: &mut VoiceClient<UdpTransport>,
        input: &[f32],
        sent_any: &mut bool,
        meter: &mut LocalMeter,
        now: Instant,
    ) -> Result<(), EngineError> {
        self.input_48k.clear();
        self.input_resampler
            .process_into(input, &mut self.input_48k)?;
        let mut offset = 0;
        while offset < self.input_48k.len() {
            let take = (FRAME_SAMPLES - self.frame_len).min(self.input_48k.len() - offset);
            self.frame_buf[self.frame_len..self.frame_len + take]
                .copy_from_slice(&self.input_48k[offset..offset + take]);
            self.frame_len += take;
            offset += take;
            if self.frame_len == FRAME_SAMPLES {
                let sum_squares: f32 = self.frame_buf.iter().map(|sample| sample * sample).sum();
                let rms = (sum_squares / FRAME_SAMPLES as f32).sqrt();
                meter.update(rms, now);
                let len = self.encoder.encode(&self.frame_buf, &mut self.packet_buf)?;
                client.send_opus_frame(false, &self.packet_buf[..len])?;
                *sent_any = true;
                self.frame_len = 0;
            }
        }
        Ok(())
    }

    fn render_mix(
        &mut self,
        client: &mut VoiceClient<UdpTransport>,
        output: Option<&mut ActiveOutput>,
        deafened: bool,
    ) -> Result<(), EngineError> {
        let mixed = client.mix_tick();
        if let Some(active) = output
            && !deafened
        {
            self.playback.clear();
            self.output_resampler
                .process_into(&mixed, &mut self.playback)?;
            if !self.playback.is_empty() {
                let _ = active.producer.push_slice(&self.playback);
            }
        }
        Ok(())
    }
}

struct LocalMeter {
    level: f32,
    speaking: bool,
    last_loud: Option<Instant>,
}

impl LocalMeter {
    fn new() -> Self {
        Self {
            level: 0.0,
            speaking: false,
            last_loud: None,
        }
    }

    fn update(&mut self, rms: f32, now: Instant) {
        self.level = (rms * 4.0).clamp(0.0, 1.0);
        if rms >= SPEAKING_THRESHOLD {
            self.speaking = true;
            self.last_loud = Some(now);
        } else if self.speaking
            && self
                .last_loud
                .is_none_or(|last| now.saturating_duration_since(last) >= SPEAKING_HANG)
        {
            self.speaking = false;
        }
    }

    fn silence(&mut self) {
        self.level = 0.0;
        self.speaking = false;
        self.last_loud = None;
    }

    fn tick(&mut self, now: Instant) {
        if self.speaking
            && self
                .last_loud
                .is_none_or(|last| now.saturating_duration_since(last) >= SPEAKING_HANG)
        {
            self.speaking = false;
        }
    }
}

fn info_summary(info: &DeviceInfo) -> DeviceSummary {
    DeviceSummary::from(info)
}

fn into_active_input(device: CaptureDevice) -> ActiveInput {
    let CaptureDevice {
        _stream,
        consumer,
        status,
        sample_rate,
        ..
    } = device;
    ActiveInput {
        _stream,
        consumer,
        status,
        rate: sample_rate,
    }
}

fn into_active_output(device: PlaybackDevice) -> ActiveOutput {
    let PlaybackDevice {
        _stream,
        producer,
        status,
        sample_rate,
        ..
    } = device;
    ActiveOutput {
        _stream,
        producer,
        status,
        rate: sample_rate,
    }
}

fn open_input_with_fallback(
    selector: &DeviceSelector,
) -> Result<(ActiveInput, DeviceSummary), EngineError> {
    match open_input_with_info(selector) {
        Ok((device, info)) => Ok((into_active_input(device), info_summary(&info))),
        Err(first_error) if *selector != DeviceSelector::Default => {
            match open_input_with_info(&DeviceSelector::Default) {
                Ok((device, info)) => Ok((into_active_input(device), info_summary(&info))),
                Err(_) => Err(first_error),
            }
        }
        Err(error) => Err(error),
    }
}

fn open_output_with_fallback(
    selector: &DeviceSelector,
) -> Result<(ActiveOutput, DeviceSummary), EngineError> {
    match open_output_with_info(selector) {
        Ok((device, info)) => Ok((into_active_output(device), info_summary(&info))),
        Err(first_error) if *selector != DeviceSelector::Default => {
            match open_output_with_info(&DeviceSelector::Default) {
                Ok((device, info)) => Ok((into_active_output(device), info_summary(&info))),
                Err(_) => Err(first_error),
            }
        }
        Err(error) => Err(error),
    }
}

fn wait_until_active(
    input: &ActiveInput,
    output: &ActiveOutput,
    timeout: Duration,
) -> Result<(), EngineError> {
    let start = Instant::now();
    while !(input.status.is_active() && output.status.is_active()) {
        if let Some(failure) = input.status.failure() {
            return Err(EngineError::AudioStream {
                direction: "input",
                failure,
            });
        }
        if let Some(failure) = output.status.failure() {
            return Err(EngineError::AudioStream {
                direction: "output",
                failure,
            });
        }
        if start.elapsed() >= timeout {
            return Err(EngineError::StreamOpen(
                "timed out waiting for audio streams to start".to_owned(),
            ));
        }
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

fn drain_consumer(consumer: &mut AudioConsumer) {
    let mut scratch = [0.0_f32; 1024];
    while consumer.pop_slice(&mut scratch) > 0 {}
}

/// Open the selected (or default fallback) devices and transport, then start
/// the session worker. Commands are delivered over `command_rx`; events are
/// emitted on `event_tx`.
pub fn spawn_voice_session(
    config: VoiceSessionConfig,
    command_rx: Receiver<SessionCommand>,
    event_tx: Sender<SessionEvent>,
) -> Result<SessionStart, EngineError> {
    let (mut input, input_summary) = open_input_with_fallback(&config.input)?;
    let (output, output_summary) = open_output_with_fallback(&config.output)?;
    wait_until_active(&input, &output, Duration::from_secs(2))?;
    drain_consumer(&mut input.consumer);

    let transport = UdpTransport::connect(config.server)?;
    let client = VoiceClient::new(
        transport,
        config.session_id,
        config.stream_id,
        &config.keys,
        MixerConfig::default(),
        KeepaliveConfig::default(),
    )?;
    let processor = SessionProcessor::new(input.rate, output.rate)?;
    let input_selector = config.input;
    let output_selector = config.output;

    let handle = thread::Builder::new()
        .name("voice-session".to_owned())
        .spawn(move || {
            let result = run_session_worker(
                input,
                output,
                processor,
                client,
                input_selector,
                output_selector,
                command_rx,
                &event_tx,
            );
            let reason = result.err().map(|err| err.to_string());
            let _ = event_tx.send(SessionEvent::Stopped { reason });
        })
        .map_err(|err| EngineError::Worker(err.to_string()))?;

    Ok(SessionStart {
        handle,
        input: input_summary,
        output: output_summary,
    })
}

fn send_event(tx: &Sender<SessionEvent>, event: SessionEvent) {
    let _ = tx.send(event);
}

fn handle_device_command(
    command: SessionCommand,
    client: &mut VoiceClient<UdpTransport>,
    pending_volumes: &mut HashMap<u64, f32>,
) -> Option<DeviceAction> {
    match command {
        SessionCommand::SetStreamVolume { stream_id, volume } => {
            if volume.is_finite() {
                let clamped = volume.clamp(0.0, 4.0);
                pending_volumes.insert(stream_id, clamped);
                let _ = client.set_volume(stream_id, clamped);
            }
            None
        }
        SessionCommand::SetInputDevice { selector, reply } => {
            Some(DeviceAction::Input { selector, reply })
        }
        SessionCommand::SetOutputDevice { selector, reply } => {
            Some(DeviceAction::Output { selector, reply })
        }
        SessionCommand::SetMuted(_) | SessionCommand::SetDeafened(_) | SessionCommand::Stop => None,
    }
}

enum DeviceAction {
    Input {
        selector: DeviceSelector,
        reply: Sender<Result<DeviceSummary, String>>,
    },
    Output {
        selector: DeviceSelector,
        reply: Sender<Result<DeviceSummary, String>>,
    },
}

#[allow(clippy::too_many_arguments)]
fn run_session_worker(
    input: ActiveInput,
    output: ActiveOutput,
    mut processor: SessionProcessor,
    mut client: VoiceClient<UdpTransport>,
    mut input_selector: DeviceSelector,
    mut output_selector: DeviceSelector,
    command_rx: Receiver<SessionCommand>,
    event_tx: &Sender<SessionEvent>,
) -> Result<(), EngineError> {
    let mut input: Option<ActiveInput> = Some(input);
    let mut output: Option<ActiveOutput> = Some(output);
    let mut muted = false;
    let mut deafened = false;
    let mut pending_volumes: HashMap<u64, f32> = HashMap::new();
    let mut remote_last: HashMap<u64, Instant> = HashMap::new();
    let mut meter = LocalMeter::new();
    let mut last_levels_emit: Option<Instant> = None;
    let mut established_emitted = false;
    let mut capture_buf = [0.0_f32; 1024];
    let mut play_tick = Instant::now();
    let mut sent_since_tick = false;
    let mut input_retry_at: Option<Instant> = None;
    let mut output_retry_at: Option<Instant> = None;
    let mut input_issue_reported = false;
    let mut output_issue_reported = false;

    loop {
        // Commands.
        loop {
            match command_rx.try_recv() {
                Ok(SessionCommand::Stop) => return Ok(()),
                Ok(SessionCommand::SetMuted(value)) => {
                    muted = value;
                    if muted || deafened {
                        meter.silence();
                    }
                }
                Ok(SessionCommand::SetDeafened(value)) => {
                    deafened = value;
                    if deafened {
                        meter.silence();
                    }
                }
                Ok(command) => {
                    if let Some(action) =
                        handle_device_command(command, &mut client, &mut pending_volumes)
                    {
                        match action {
                            DeviceAction::Input { selector, reply } => {
                                match open_input_with_info(&selector) {
                                    Ok((device, info)) => {
                                        let summary = info_summary(&info);
                                        let new_input = into_active_input(device);
                                        let rate = new_input.rate;
                                        match processor.set_input_rate(rate) {
                                            Ok(()) => {
                                                let mut new_input = new_input;
                                                drain_consumer(&mut new_input.consumer);
                                                input = Some(new_input);
                                                input_selector = selector;
                                                input_retry_at = None;
                                                input_issue_reported = false;
                                                send_event(
                                                    event_tx,
                                                    SessionEvent::DeviceChanged {
                                                        direction: DeviceDirection::Input,
                                                        device: summary.clone(),
                                                    },
                                                );
                                                let _ = reply.send(Ok(summary));
                                            }
                                            Err(err) => {
                                                let _ = reply.send(Err(err.to_string()));
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        let _ = reply.send(Err(err.to_string()));
                                    }
                                }
                            }
                            DeviceAction::Output { selector, reply } => {
                                match open_output_with_info(&selector) {
                                    Ok((device, info)) => {
                                        let summary = info_summary(&info);
                                        let new_output = into_active_output(device);
                                        let rate = new_output.rate;
                                        match processor.set_output_rate(rate) {
                                            Ok(()) => {
                                                output = Some(new_output);
                                                output_selector = selector;
                                                output_retry_at = None;
                                                output_issue_reported = false;
                                                send_event(
                                                    event_tx,
                                                    SessionEvent::DeviceChanged {
                                                        direction: DeviceDirection::Output,
                                                        device: summary.clone(),
                                                    },
                                                );
                                                let _ = reply.send(Ok(summary));
                                            }
                                            Err(err) => {
                                                let _ = reply.send(Err(err.to_string()));
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        let _ = reply.send(Err(err.to_string()));
                                    }
                                }
                            }
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }

        let now = Instant::now();
        meter.tick(now);

        // Detect disappeared streams and attempt recovery.
        let input_failure = input.as_ref().and_then(|active| active.status.failure());
        if let Some(failure) = input_failure {
            input = None;
            input_retry_at = Some(now);
            meter.silence();
            if !input_issue_reported {
                input_issue_reported = true;
                send_event(
                    event_tx,
                    SessionEvent::DeviceRecovering {
                        direction: DeviceDirection::Input,
                        message: failure.description().to_owned(),
                    },
                );
            }
        }
        let output_failure = output.as_ref().and_then(|active| active.status.failure());
        if let Some(failure) = output_failure {
            output = None;
            output_retry_at = Some(now);
            if !output_issue_reported {
                output_issue_reported = true;
                send_event(
                    event_tx,
                    SessionEvent::DeviceRecovering {
                        direction: DeviceDirection::Output,
                        message: failure.description().to_owned(),
                    },
                );
            }
        }

        if input.is_none() && input_retry_at.is_some_and(|at| now >= at) {
            match open_input_with_fallback(&input_selector) {
                Ok((device, info)) => {
                    let rate = device.rate;
                    match processor.set_input_rate(rate) {
                        Ok(()) => {
                            let mut device = device;
                            drain_consumer(&mut device.consumer);
                            input = Some(device);
                            input_retry_at = None;
                            input_issue_reported = false;
                            meter.silence();
                            send_event(
                                event_tx,
                                SessionEvent::DeviceChanged {
                                    direction: DeviceDirection::Input,
                                    device: info,
                                },
                            );
                        }
                        Err(err) => {
                            input_retry_at = Some(now + DEVICE_RECOVERY_RETRY);
                            let _ = err;
                        }
                    }
                }
                Err(_) => {
                    input_retry_at = Some(now + DEVICE_RECOVERY_RETRY);
                }
            }
        }
        if output.is_none() && output_retry_at.is_some_and(|at| now >= at) {
            match open_output_with_fallback(&output_selector) {
                Ok((device, info)) => {
                    let rate = device.rate;
                    match processor.set_output_rate(rate) {
                        Ok(()) => {
                            output = Some(device);
                            output_retry_at = None;
                            output_issue_reported = false;
                            send_event(
                                event_tx,
                                SessionEvent::DeviceChanged {
                                    direction: DeviceDirection::Output,
                                    device: info,
                                },
                            );
                        }
                        Err(_) => {
                            output_retry_at = Some(now + DEVICE_RECOVERY_RETRY);
                        }
                    }
                }
                Err(_) => {
                    output_retry_at = Some(now + DEVICE_RECOVERY_RETRY);
                }
            }
        }

        // Keepalive timers and liveness.
        match client.poll_keepalive(now)? {
            KeepaliveAction::SendKeepalive | KeepaliveAction::Wait => {}
            KeepaliveAction::FailedFirstReply => {
                return Err(EngineError::Transport(
                    "no authenticated keepalive reply within 5 seconds; UDP path failed".to_owned(),
                ));
            }
            KeepaliveAction::FailedEstablished => {
                return Err(EngineError::Transport(
                    "no authenticated keepalive reply within 15 seconds; UDP path failed"
                        .to_owned(),
                ));
            }
        }
        if !established_emitted && client.keepalive().first_reply_received() {
            established_emitted = true;
            send_event(event_tx, SessionEvent::PathState { established: true });
        }

        // Receive at most one packet (also paces the loop at ~1 ms).
        if let Some(ReceivedEvent::Media { stream_id, .. }) =
            client.receive(now, Duration::from_millis(1))?
        {
            remote_last.insert(stream_id, now);
            if let Some(volume) = pending_volumes.get(&stream_id).copied() {
                let _ = client.set_volume(stream_id, volume);
            }
        }

        // Capture processing.
        if muted || deafened {
            if let Some(active) = input.as_mut() {
                let _ = active.consumer.pop_slice(&mut capture_buf);
            }
            meter.silence();
        } else if let Some(active) = input.as_mut() {
            let read = active.consumer.pop_slice(&mut capture_buf);
            if read > 0 {
                processor.process_capture(
                    &mut client,
                    &capture_buf[..read],
                    &mut sent_since_tick,
                    &mut meter,
                    now,
                )?;
            }
        } else {
            meter.silence();
        }

        // 20 ms playback/capture clock.
        let now = Instant::now();
        if now >= play_tick {
            processor.render_mix(&mut client, output.as_mut(), deafened)?;
            if !sent_since_tick {
                let _ = client.advance_media_sequence()?;
            }
            sent_since_tick = false;
            play_tick += Duration::from_millis(u64::from(FRAME_DURATION_MS));
            if now.saturating_duration_since(play_tick) > Duration::from_millis(200) {
                play_tick = now;
            }
        }

        // Throttled local and remote speaking levels.
        if last_levels_emit
            .is_none_or(|last| now.saturating_duration_since(last) >= LEVEL_EVENT_INTERVAL)
        {
            last_levels_emit = Some(now);
            remote_last
                .retain(|_, at| now.saturating_duration_since(*at) <= REMOTE_SPEAKING_WINDOW);
            let mut remote_speaking: Vec<u64> = remote_last.keys().copied().collect();
            remote_speaking.sort_unstable();
            send_event(
                event_tx,
                SessionEvent::Levels {
                    local_level: meter.level,
                    local_speaking: meter.speaking,
                    remote_speaking,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_meter_has_threshold_and_hang() {
        let start = Instant::now();
        let mut meter = LocalMeter::new();
        meter.update(0.01, start);
        assert!(!meter.speaking);
        meter.update(0.1, start);
        assert!(meter.speaking);
        assert!(meter.level > 0.3);
        meter.update(0.0, start + Duration::from_millis(100));
        assert!(meter.speaking);
        meter.tick(start + Duration::from_millis(250));
        assert!(meter.speaking);
        meter.tick(start + Duration::from_millis(450));
        assert!(!meter.speaking);
        meter.silence();
        assert_eq!(meter.level, 0.0);
        assert!(!meter.speaking);
    }
}
