//! Multi-speaker mixer with per-speaker volume and a look-ahead-free limiter.
//!
//! Mixing and per-speaker jitter buffers run on the playback worker thread, not
//! in audio callbacks. Per-speaker state is allocated/freed on the worker; a
//! mix tick does not allocate.

use std::collections::HashMap;

use crate::audio_format::FRAME_SAMPLES;
use crate::error::EngineError;
use crate::jitter::{JitterBuffer, JitterConfig, PushResult};

/// Mixer and limiter configuration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixerConfig {
    pub jitter: JitterConfig,
    pub limiter_threshold: f32,
    pub limiter_release_ms: f32,
}

impl Default for MixerConfig {
    fn default() -> Self {
        Self {
            jitter: JitterConfig::default(),
            limiter_threshold: 0.95,
            limiter_release_ms: 200.0,
        }
    }
}

impl MixerConfig {
    fn validate(&self) -> Result<(), EngineError> {
        if !self.limiter_threshold.is_finite()
            || self.limiter_threshold <= 0.0
            || self.limiter_threshold > 1.0
        {
            return Err(EngineError::Configuration(
                "mixer limiter_threshold must be finite and in (0, 1]".to_owned(),
            ));
        }
        if !self.limiter_release_ms.is_finite() || self.limiter_release_ms <= 0.0 {
            return Err(EngineError::Configuration(
                "mixer limiter_release_ms must be finite and positive".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Peak limiter with instant attack and smooth release.
///
/// The instantaneous gain is chosen so that the current sample never exceeds
/// `threshold`; gain recovers exponentially toward 1.0 at `release_ms` when
/// peaks stop. It is deterministic and allocation-free.
#[derive(Debug, Clone, Copy)]
pub struct Limiter {
    threshold: f32,
    release_coeff: f32,
    gain: f32,
}

impl Limiter {
    pub fn new(threshold: f32, release_ms: f32) -> Self {
        let release_coeff = 1.0 - (-1.0 / ((release_ms / 1000.0) * 48_000.0)).exp();
        Self {
            threshold,
            release_coeff,
            gain: 1.0,
        }
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    pub fn current_gain(&self) -> f32 {
        self.gain
    }

    pub fn process_sample(&mut self, sample: f32) -> f32 {
        if !sample.is_finite() {
            return 0.0;
        }
        let peak = sample.abs();
        let desired = if peak > self.threshold {
            self.threshold / peak
        } else {
            1.0
        };
        if desired < self.gain {
            self.gain = desired;
        } else {
            self.gain += self.release_coeff * (desired - self.gain);
        }
        sample * self.gain
    }

    pub fn process_frame(&mut self, samples: &mut [f32; FRAME_SAMPLES]) {
        for sample in samples.iter_mut() {
            *sample = self.process_sample(*sample);
        }
    }
}

struct Speaker {
    jitter: JitterBuffer,
    volume: f32,
}

/// Mixes all active speaker jitter buffers into one 48 kHz mono frame.
pub struct Mixer {
    config: MixerConfig,
    speakers: HashMap<u64, Speaker>,
    limiter: Limiter,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self::with_config(MixerConfig::default()).expect("default mixer config is valid")
    }

    pub fn with_config(config: MixerConfig) -> Result<Self, EngineError> {
        config.validate()?;
        Ok(Self {
            config,
            speakers: HashMap::new(),
            limiter: Limiter::new(config.limiter_threshold, config.limiter_release_ms),
        })
    }

    pub fn config(&self) -> MixerConfig {
        self.config
    }

    pub fn speaker_count(&self) -> usize {
        self.speakers.len()
    }

    pub fn has_speaker(&self, stream_id: u64) -> bool {
        self.speakers.contains_key(&stream_id)
    }

    /// Allocate per-speaker state for a stream. Returns `true` if added, or
    /// `false` if the stream was already present.
    pub fn add_speaker(&mut self, stream_id: u64) -> Result<bool, EngineError> {
        if self.speakers.contains_key(&stream_id) {
            return Ok(false);
        }
        let jitter = JitterBuffer::new(self.config.jitter)?;
        self.speakers.insert(
            stream_id,
            Speaker {
                jitter,
                volume: 1.0,
            },
        );
        Ok(true)
    }

    /// Free per-speaker state. Returns `true` if the speaker existed.
    pub fn remove_speaker(&mut self, stream_id: u64) -> bool {
        self.speakers.remove(&stream_id).is_some()
    }

    /// Set per-user volume in `[0.0, 4.0]`. Returns `false` for unknown stream
    /// or non-finite values.
    pub fn set_volume(&mut self, stream_id: u64, volume: f32) -> bool {
        if !volume.is_finite() {
            return false;
        }
        let Some(speaker) = self.speakers.get_mut(&stream_id) else {
            return false;
        };
        speaker.volume = volume.clamp(0.0, 4.0);
        true
    }

    pub fn volume(&self, stream_id: u64) -> Option<f32> {
        self.speakers.get(&stream_id).map(|speaker| speaker.volume)
    }

    /// Push an Opus frame for a speaker. Returns `None` if the stream is not
    /// registered.
    pub fn push_packet(
        &mut self,
        stream_id: u64,
        media_seq: u64,
        eos: bool,
        frame: &[u8],
    ) -> Option<PushResult> {
        let speaker = self.speakers.get_mut(&stream_id)?;
        Some(speaker.jitter.push(media_seq, eos, frame))
    }

    /// Produce one 20 ms mixed frame. Call once per playback tick on the
    /// worker thread.
    pub fn mix_tick(&mut self) -> [f32; FRAME_SAMPLES] {
        let mut mixed = [0.0_f32; FRAME_SAMPLES];
        for speaker in self.speakers.values_mut() {
            let frame = speaker.jitter.pull_frame();
            if speaker.volume == 0.0 {
                continue;
            }
            let volume = speaker.volume;
            for (out, sample) in mixed.iter_mut().zip(frame.samples.iter()) {
                *out += *sample * volume;
            }
        }
        self.limiter.process_frame(&mut mixed);
        mixed
    }

    pub fn target_delay_frames(&self, stream_id: u64) -> Option<usize> {
        self.speakers
            .get(&stream_id)
            .map(|speaker| speaker.jitter.target_delay_frames())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_format::{MAX_OPUS_FRAME_BYTES, SAMPLE_RATE};
    use crate::opus_codec::OpusEncoder;
    use std::f32::consts::TAU;

    fn encode_seq(encoder: &mut OpusEncoder, seq: u64) -> Vec<u8> {
        let mut samples = [0.0_f32; FRAME_SAMPLES];
        let freq = 300.0 + (seq % 5) as f32 * 150.0;
        for (i, sample) in samples.iter_mut().enumerate() {
            *sample = (TAU * freq * i as f32 / SAMPLE_RATE as f32).sin() * 0.8;
        }
        let mut out = [0_u8; MAX_OPUS_FRAME_BYTES];
        let len = encoder.encode(&samples, &mut out).expect("encode");
        out[..len].to_vec()
    }

    #[test]
    fn limiter_bounds_peaks_and_releases() {
        let mut limiter = Limiter::new(0.95, 200.0);
        for _ in 0..(SAMPLE_RATE / 10) {
            let out = limiter.process_sample(4.0);
            assert!(out.abs() <= 0.95 + 1e-6);
        }
        let low_gain = limiter.current_gain();
        assert!(low_gain < 0.25);
        for _ in 0..(SAMPLE_RATE / 5) {
            let out = limiter.process_sample(0.1);
            assert!(out.abs() <= 0.1 + 1e-6);
        }
        assert!(limiter.current_gain() > low_gain);
        assert!(limiter.process_sample(f32::NAN).abs() < 1e-9);
    }

    #[test]
    fn mixer_adds_speakers_applies_volume_and_limiter() {
        let cfg = MixerConfig {
            jitter: JitterConfig {
                initial_delay_frames: 1,
                ..JitterConfig::default()
            },
            ..MixerConfig::default()
        };
        let mut mixer = Mixer::with_config(cfg).expect("mixer");
        assert!(mixer.add_speaker(10).expect("add"));
        assert!(!mixer.add_speaker(10).expect("dup"));
        assert!(mixer.add_speaker(20).expect("add"));
        assert_eq!(mixer.speaker_count(), 2);
        assert!(mixer.set_volume(10, 4.0));
        assert!(mixer.set_volume(20, 4.0));
        assert!(!mixer.set_volume(99, 1.0));
        assert!(!mixer.set_volume(10, f32::NAN));

        let mut enc10 = OpusEncoder::new().expect("enc");
        let mut enc20 = OpusEncoder::new().expect("enc");
        for seq in 0..4 {
            let p10 = encode_seq(&mut enc10, seq);
            let p20 = encode_seq(&mut enc20, seq);
            assert_eq!(
                mixer.push_packet(10, seq, false, &p10),
                Some(PushResult::Accepted)
            );
            assert_eq!(
                mixer.push_packet(20, seq, false, &p20),
                Some(PushResult::Accepted)
            );
        }
        assert!(mixer.push_packet(99, 0, false, &[0]).is_none());
        // First tick is prebuffer silence (1 frame).
        let pre = mixer.mix_tick();
        assert!(pre.iter().all(|s| s.abs() < 1e-9));
        let mut saw_audio = false;
        let mut peak = 0.0_f32;
        for _ in 0..6 {
            let frame = mixer.mix_tick();
            let frame_peak = frame.iter().map(|s| s.abs()).fold(0.0, f32::max);
            peak = peak.max(frame_peak);
            if frame_peak > 1e-4 {
                saw_audio = true;
            }
        }
        assert!(saw_audio);
        assert!(
            peak <= 0.95 + 1e-4,
            "limiter peak exceeded threshold: {peak}"
        );

        assert!(mixer.set_volume(10, 0.0));
        assert!(mixer.set_volume(20, 0.0));
        let muted = mixer.mix_tick();
        assert!(muted.iter().all(|s| s.abs() < 1e-9));
        assert!(mixer.remove_speaker(10));
        assert!(!mixer.remove_speaker(10));
        assert_eq!(mixer.speaker_count(), 1);
    }

    #[test]
    fn invalid_mixer_configuration_is_rejected() {
        let cfg = MixerConfig {
            limiter_threshold: 0.0,
            ..MixerConfig::default()
        };
        assert!(Mixer::with_config(cfg).is_err());
        let cfg = MixerConfig {
            limiter_release_ms: f32::INFINITY,
            ..MixerConfig::default()
        };
        assert!(Mixer::with_config(cfg).is_err());
    }
}
