//! Real audio-device client talk pipeline for `voice-cli talk` (M2).
//!
//! Capture/devices remain lock-free rings; resampling, Opus encoding,
//! encryption, decryption, jitter buffering, and mixing run on a worker thread.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use voice_protocol::crypto::SessionKeys;

use crate::audio_format::{FRAME_DURATION_MS, FRAME_SAMPLES, MAX_OPUS_FRAME_BYTES, SAMPLE_RATE};
use crate::client::KeepaliveConfig;
use crate::client::{KeepaliveAction, UdpTransport, VoiceClient};
use crate::device::{
    CaptureDevice, DeviceSelector, PlaybackDevice, StreamStatus, open_input, open_output,
};
use crate::error::EngineError;
use crate::mixer::MixerConfig;
use crate::opus_codec::OpusEncoder;
use crate::resample::StreamResampler;
use crate::ring::{AudioConsumer, AudioProducer};

/// Runtime configuration for one encrypted voice client session.
pub struct TalkConfig {
    pub server: SocketAddr,
    pub session_id: [u8; 16],
    pub stream_id: u64,
    pub keys: SessionKeys,
    pub input: DeviceSelector,
    pub output: DeviceSelector,
    pub duration: Option<Duration>,
}

struct TalkProcessor {
    input_resampler: StreamResampler,
    output_resampler: StreamResampler,
    encoder: OpusEncoder,
    input_48k: Vec<f32>,
    frame_buf: [f32; FRAME_SAMPLES],
    frame_len: usize,
    packet_buf: [u8; MAX_OPUS_FRAME_BYTES],
    playback: Vec<f32>,
}

impl TalkProcessor {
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

    fn process_capture<T: crate::client::PacketTransport>(
        &mut self,
        client: &mut VoiceClient<T>,
        input: &[f32],
        sent_any: &mut bool,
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
                let len = self.encoder.encode(&self.frame_buf, &mut self.packet_buf)?;
                client.send_opus_frame(false, &self.packet_buf[..len])?;
                *sent_any = true;
                self.frame_len = 0;
            }
        }
        Ok(())
    }

    fn render_mix<T: crate::client::PacketTransport>(
        &mut self,
        client: &mut VoiceClient<T>,
        output: &mut AudioProducer,
    ) -> Result<(), EngineError> {
        let mixed = client.mix_tick();
        self.playback.clear();
        self.output_resampler
            .process_into(&mixed, &mut self.playback)?;
        if !self.playback.is_empty() {
            let _ = output.push_slice(&self.playback);
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn run_talk_worker(
    input: AudioConsumer,
    mut output: AudioProducer,
    input_rate: u32,
    output_rate: u32,
    stop: Arc<AtomicBool>,
    input_status: Arc<StreamStatus>,
    output_status: Arc<StreamStatus>,
    config: TalkConfig,
) -> Result<(), EngineError> {
    let transport = UdpTransport::connect(config.server)?;
    let mut client = VoiceClient::new(
        transport,
        config.session_id,
        config.stream_id,
        &config.keys,
        MixerConfig::default(),
        KeepaliveConfig::default(),
    )?;
    let mut processor = TalkProcessor::new(input_rate, output_rate)?;
    let mut capture_buf = [0.0_f32; 1024];
    let mut play_tick = Instant::now();
    let mut sent_since_tick = false;

    while !stop.load(Ordering::Relaxed) {
        if let Some(failure) = input_status.failure() {
            return Err(EngineError::AudioStream {
                direction: "input",
                failure,
            });
        }
        if let Some(failure) = output_status.failure() {
            return Err(EngineError::AudioStream {
                direction: "output",
                failure,
            });
        }
        let now = Instant::now();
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
        // Nonblocking-ish receive slot (1 ms) also paces capture polling.
        let _ = client.receive(now, Duration::from_millis(1))?;

        let read = input.pop_slice(&mut capture_buf);
        if read > 0 {
            processor.process_capture(&mut client, &capture_buf[..read], &mut sent_since_tick)?;
        }

        let now = Instant::now();
        if now >= play_tick {
            processor.render_mix(&mut client, &mut output)?;
            if !sent_since_tick {
                let _ = client.advance_media_sequence();
            }
            sent_since_tick = false;
            play_tick += Duration::from_millis(u64::from(FRAME_DURATION_MS));
            if now.saturating_duration_since(play_tick) > Duration::from_millis(200) {
                play_tick = now;
            }
        }
    }
    Ok(())
}

/// Open audio devices, start an encrypted voice client session, and run until
/// the duration expires or a stream/path error occurs.
pub fn run_talk(config: TalkConfig) -> Result<(), EngineError> {
    let config_duration = config.duration;
    let input = open_input(&config.input)?;
    let output = open_output(&config.output)?;
    let input_rate = input.sample_rate;
    let output_rate = output.sample_rate;
    let CaptureDevice {
        _stream: input_stream,
        consumer,
        status: input_status,
        ..
    } = input;
    let PlaybackDevice {
        _stream: output_stream,
        producer,
        status: output_status,
        ..
    } = output;

    let start_wait = Instant::now();
    while !(input_status.is_active() && output_status.is_active()) {
        if let Some(failure) = input_status.failure() {
            return Err(EngineError::AudioStream {
                direction: "input",
                failure,
            });
        }
        if let Some(failure) = output_status.failure() {
            return Err(EngineError::AudioStream {
                direction: "output",
                failure,
            });
        }
        if start_wait.elapsed() >= Duration::from_secs(2) {
            return Err(EngineError::StreamOpen(
                "timed out waiting for audio streams to start".to_owned(),
            ));
        }
        thread::sleep(Duration::from_millis(1));
    }
    while consumer.pop().is_some() {}

    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let (result_tx, result_rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("voice-talk".to_owned())
        .spawn(move || {
            let result = run_talk_worker(
                consumer,
                producer,
                input_rate,
                output_rate,
                worker_stop,
                input_status,
                output_status,
                config,
            );
            let _ = result_tx.send(result);
        })
        .map_err(|err| EngineError::Worker(err.to_string()))?;

    let start = Instant::now();
    let duration = config_duration;
    let result = loop {
        if let Some(limit) = duration
            && start.elapsed() >= limit
        {
            stop.store(true, Ordering::Relaxed);
        }
        match result_rx.recv_timeout(Duration::from_millis(25)) {
            Ok(result) => break result,
            Err(RecvTimeoutError::Timeout) => {
                if stop.load(Ordering::Relaxed) {
                    break match result_rx.recv_timeout(Duration::from_secs(2)) {
                        Ok(result) => result,
                        Err(_) => Err(EngineError::Worker(
                            "talk worker did not stop within 2 seconds".to_owned(),
                        )),
                    };
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                break Err(EngineError::Worker(
                    "talk worker exited unexpectedly".to_owned(),
                ));
            }
        }
    };
    if worker.join().is_err() {
        return Err(EngineError::Worker("talk worker panicked".to_owned()));
    }
    drop(input_stream);
    drop(output_stream);
    result
}
