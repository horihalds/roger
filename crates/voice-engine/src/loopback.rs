//! Local capture -> Opus -> playback pipeline (M1 loopback).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio_format::{FRAME_SAMPLES, MAX_OPUS_FRAME_BYTES, SAMPLE_RATE};
use crate::device::{
    CaptureDevice, DeviceSelector, PlaybackDevice, StreamStatus, open_input, open_output,
};
use crate::error::EngineError;
use crate::opus_codec::{OpusDecoder, OpusEncoder};
use crate::resample::StreamResampler;
use crate::ring::{AudioConsumer, AudioProducer};

/// Processes captured device-rate mono samples into decoded 48 kHz loopback.
pub struct LoopbackProcessor {
    encoder: OpusEncoder,
    decoder: OpusDecoder,
    input_resampler: StreamResampler,
    output_resampler: StreamResampler,
    input_48k: Vec<f32>,
    frame_buf: [f32; FRAME_SAMPLES],
    frame_len: usize,
    packet_buf: [u8; MAX_OPUS_FRAME_BYTES],
    decoded_buf: [f32; FRAME_SAMPLES],
}

impl LoopbackProcessor {
    pub fn new(input_rate: u32, output_rate: u32) -> Result<Self, EngineError> {
        Ok(Self {
            encoder: OpusEncoder::new()?,
            decoder: OpusDecoder::new()?,
            input_resampler: StreamResampler::new(input_rate, SAMPLE_RATE)?,
            output_resampler: StreamResampler::new(SAMPLE_RATE, output_rate)?,
            input_48k: Vec::with_capacity(4096),
            frame_buf: [0.0; FRAME_SAMPLES],
            frame_len: 0,
            packet_buf: [0u8; MAX_OPUS_FRAME_BYTES],
            decoded_buf: [0.0; FRAME_SAMPLES],
        })
    }

    /// Feed captured device-rate mono samples; append decoded 48 kHz mono
    /// samples to `decoded_48k`.
    pub fn feed_capture(
        &mut self,
        input: &[f32],
        decoded_48k: &mut Vec<f32>,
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
                let encoded = self.encoder.encode(&self.frame_buf, &mut self.packet_buf)?;
                let decoded = self
                    .decoder
                    .decode(&self.packet_buf[..encoded], &mut self.decoded_buf)?;
                decoded_48k.extend_from_slice(&self.decoded_buf[..decoded]);
                self.frame_len = 0;
            }
        }
        Ok(())
    }

    /// Resample decoded 48 kHz samples back to the output device rate.
    pub fn resample_playback(
        &mut self,
        decoded_48k: &[f32],
        output: &mut Vec<f32>,
    ) -> Result<(), EngineError> {
        output.clear();
        self.output_resampler.process_into(decoded_48k, output)
    }

    pub fn frames_buffered(&self) -> usize {
        self.frame_len
    }
}

/// Worker loop operating on bounded rings; also used headlessly in tests.
pub fn run_loopback_worker(
    input: AudioConsumer,
    output: AudioProducer,
    input_rate: u32,
    output_rate: u32,
    stop: Arc<AtomicBool>,
    input_status: Arc<StreamStatus>,
    output_status: Arc<StreamStatus>,
) -> Result<(), EngineError> {
    let mut processor = LoopbackProcessor::new(input_rate, output_rate)?;
    let mut capture_buf = [0.0f32; 1024];
    let mut decoded = Vec::with_capacity(FRAME_SAMPLES * 4);
    let mut playback = Vec::with_capacity(FRAME_SAMPLES * 4);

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

        let read = input.pop_slice(&mut capture_buf);
        if read == 0 {
            thread::sleep(Duration::from_millis(1));
            continue;
        }

        decoded.clear();
        processor.feed_capture(&capture_buf[..read], &mut decoded)?;
        if decoded.is_empty() {
            continue;
        }
        processor.resample_playback(&decoded, &mut playback)?;
        if !playback.is_empty() {
            let _ = output.push_slice(&playback);
        }
    }
    Ok(())
}

/// Open selected input/output devices and run local Opus loopback until the
/// optional duration expires (or the process is interrupted).
pub fn run_loopback(
    input_selector: &DeviceSelector,
    output_selector: &DeviceSelector,
    duration: Option<Duration>,
) -> Result<(), EngineError> {
    let input = open_input(input_selector)?;
    let output = open_output(output_selector)?;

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

    // Wait for both callbacks to run once so the output path is actively
    // consuming before the worker starts producing; otherwise startup link
    // negotiation can accumulate hundreds of ms of buffered audio.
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
    // Discard any capture accumulated during stream startup.
    while consumer.pop().is_some() {}

    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let (result_tx, result_rx) = mpsc::channel();

    let worker = thread::Builder::new()
        .name("voice-loopback".to_owned())
        .spawn(move || {
            let result = run_loopback_worker(
                consumer,
                producer,
                input_rate,
                output_rate,
                worker_stop,
                input_status,
                output_status,
            );
            let _ = result_tx.send(result);
        })
        .map_err(|err| EngineError::Worker(err.to_string()))?;

    let start = Instant::now();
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
                            "loopback worker did not stop within 2 seconds".to_owned(),
                        )),
                    };
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                break Err(EngineError::Worker(
                    "loopback worker exited unexpectedly".to_owned(),
                ));
            }
        }
    };

    if worker.join().is_err() {
        return Err(EngineError::Worker("loopback worker panicked".to_owned()));
    }
    drop(input_stream);
    drop(output_stream);
    result
}
