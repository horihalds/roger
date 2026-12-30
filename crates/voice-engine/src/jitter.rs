//! Per-speaker adaptive jitter buffer with Opus PLC/FEC and talkspurt handling.
//!
//! The buffer is driven by the 20 ms playback clock: call [`JitterBuffer::push`]
//! as authenticated media arrives and [`JitterBuffer::pull_frame`] once per
//! 20 ms output tick. Packets are ordered by `media_seq`; short gaps use Opus
//! in-band FEC when the next packet is already available, otherwise Opus PLC.
//! Gaps of about 200 ms (10 frames) end the talkspurt and reset decoder state.

use crate::audio_format::{FRAME_SAMPLES, MAX_OPUS_FRAME_BYTES};
use crate::error::EngineError;
use crate::opus_codec::OpusDecoder;

/// Number of 20 ms frames in the talkspurt silence boundary.
pub const DEFAULT_TALKSPURT_GAP_FRAMES: usize = 10;
/// Default fade length (5 ms) applied at talkspurt edges.
pub const DEFAULT_FADE_SAMPLES: usize = 240;
/// Default maximum number of buffered packets per speaker.
pub const DEFAULT_MAX_PACKETS: usize = 64;

/// Configuration for a per-speaker jitter buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JitterConfig {
    /// Minimum adaptive playout delay in 20 ms frames.
    pub min_delay_frames: usize,
    /// Initial playout delay in 20 ms frames.
    pub initial_delay_frames: usize,
    /// Maximum adaptive playout delay in 20 ms frames.
    pub max_delay_frames: usize,
    /// Maximum number of buffered packets (fixed allocation at construction).
    pub max_packets: usize,
    /// A gap of this many 20 ms frames ends the talkspurt (~200 ms at 10).
    pub talkspurt_gap_frames: usize,
    /// Number of samples used for edge fades.
    pub fade_samples: usize,
    /// Stable frames required before reducing adaptive delay by one frame.
    pub adapt_stable_frames: usize,
}

impl Default for JitterConfig {
    fn default() -> Self {
        Self {
            min_delay_frames: 1,
            initial_delay_frames: 2,
            max_delay_frames: 12,
            max_packets: DEFAULT_MAX_PACKETS,
            talkspurt_gap_frames: DEFAULT_TALKSPURT_GAP_FRAMES,
            fade_samples: DEFAULT_FADE_SAMPLES,
            adapt_stable_frames: 100,
        }
    }
}

impl JitterConfig {
    fn validate(&self) -> Result<(), EngineError> {
        if self.initial_delay_frames < self.min_delay_frames
            || self.initial_delay_frames > self.max_delay_frames
            || self.min_delay_frames > self.max_delay_frames
        {
            return Err(EngineError::Configuration(
                "jitter delay bounds must satisfy min <= initial <= max".to_owned(),
            ));
        }
        if self.max_packets < 2 {
            return Err(EngineError::Configuration(
                "jitter max_packets must be at least 2".to_owned(),
            ));
        }
        if self.talkspurt_gap_frames == 0 {
            return Err(EngineError::Configuration(
                "jitter talkspurt_gap_frames must be greater than zero".to_owned(),
            ));
        }
        if self.fade_samples > FRAME_SAMPLES {
            return Err(EngineError::Configuration(
                "jitter fade_samples cannot exceed one frame".to_owned(),
            ));
        }
        if self.adapt_stable_frames == 0 {
            return Err(EngineError::Configuration(
                "jitter adapt_stable_frames must be greater than zero".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Outcome of inserting a packet into the jitter buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushResult {
    Accepted,
    Duplicate,
    DroppedLate,
    DroppedFull,
    InvalidFrame,
}

/// How a pulled frame was produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameSource {
    Silence,
    Opus,
    Plc,
    Fec,
}

/// One 20 ms output frame and metadata for tests/mixer diagnostics.
#[derive(Debug, Clone, Copy)]
pub struct JitterFrame {
    pub samples: [f32; FRAME_SAMPLES],
    pub source: FrameSource,
    pub media_seq: Option<u64>,
    pub talkspurt_started: bool,
    pub talkspurt_ended: bool,
}

impl JitterFrame {
    pub fn silence() -> Self {
        Self {
            samples: [0.0; FRAME_SAMPLES],
            source: FrameSource::Silence,
            media_seq: None,
            talkspurt_started: false,
            talkspurt_ended: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PacketData {
    eos: bool,
    len: usize,
    bytes: [u8; MAX_OPUS_FRAME_BYTES],
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    seq: u64,
    data: Option<PacketData>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Buffering { remaining: usize },
    Playing,
}

/// Adaptive per-speaker jitter buffer backed by one Opus decoder.
pub struct JitterBuffer {
    config: JitterConfig,
    decoder: OpusDecoder,
    slots: Vec<Slot>,
    state: State,
    next_play_seq: Option<u64>,
    target_delay_frames: usize,
    missing_frames: usize,
    stable_frames: usize,
    talkspurt_started_pending: bool,
}

impl JitterBuffer {
    pub fn new(config: JitterConfig) -> Result<Self, EngineError> {
        config.validate()?;
        Ok(Self {
            config,
            decoder: OpusDecoder::new()?,
            slots: vec![Slot { seq: 0, data: None }; config.max_packets],
            state: State::Idle,
            next_play_seq: None,
            target_delay_frames: config.initial_delay_frames,
            missing_frames: 0,
            stable_frames: 0,
            talkspurt_started_pending: false,
        })
    }

    pub fn config(&self) -> JitterConfig {
        self.config
    }

    /// Current adaptive playout target delay in 20 ms frames.
    pub fn target_delay_frames(&self) -> usize {
        self.target_delay_frames
    }

    pub fn buffered_packets(&self) -> usize {
        self.slots.iter().filter(|s| s.data.is_some()).count()
    }

    pub fn is_idle(&self) -> bool {
        self.state == State::Idle
    }

    fn slot_index(&self, seq: u64) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.data.is_some() && s.seq == seq)
    }

    fn take_slot(&mut self, seq: u64) -> Option<PacketData> {
        let idx = self.slot_index(seq)?;
        self.slots[idx].data.take()
    }

    fn peek_slot(&self, seq: u64) -> Option<&PacketData> {
        let idx = self.slot_index(seq)?;
        self.slots[idx].data.as_ref()
    }

    fn earliest_buffered_seq(&self) -> Option<u64> {
        self.slots
            .iter()
            .filter_map(|s| s.data.as_ref().map(|_| s.seq))
            .min()
    }

    fn insert_slot(&mut self, seq: u64, eos: bool, frame: &[u8]) -> bool {
        let Some(idx) = self.slots.iter().position(|s| s.data.is_none()) else {
            return false;
        };
        let mut bytes = [0_u8; MAX_OPUS_FRAME_BYTES];
        bytes[..frame.len()].copy_from_slice(frame);
        self.slots[idx] = Slot {
            seq,
            data: Some(PacketData {
                eos,
                len: frame.len(),
                bytes,
            }),
        };
        true
    }

    fn buffered_ahead(&self, from_seq: u64) -> usize {
        self.slots
            .iter()
            .filter(|s| s.data.is_some() && s.seq >= from_seq)
            .count()
    }

    fn increase_delay(&mut self) {
        self.target_delay_frames = (self.target_delay_frames + 1).min(self.config.max_delay_frames);
        self.stable_frames = 0;
    }

    fn maybe_decrease_delay(&mut self) {
        if self.target_delay_frames <= self.config.min_delay_frames {
            self.stable_frames = 0;
            return;
        }
        let next = self.next_play_seq.unwrap_or(0);
        if self.buffered_ahead(next) >= self.target_delay_frames + 2 {
            self.stable_frames += 1;
            if self.stable_frames >= self.config.adapt_stable_frames {
                self.target_delay_frames -= 1;
                self.stable_frames = 0;
            }
        } else {
            self.stable_frames = 0;
        }
    }

    fn begin_talkspurt(&mut self, seq: u64) {
        self.next_play_seq = Some(seq);
        self.missing_frames = 0;
        self.stable_frames = 0;
        self.talkspurt_started_pending = true;
        self.state = State::Buffering {
            remaining: self.target_delay_frames,
        };
    }

    fn end_talkspurt(&mut self) {
        // Reset decoder state at the talkspurt boundary. Failure here should
        // not panic; Opus reset is expected to succeed.
        let _ = self.decoder.reset();
        self.missing_frames = 0;
        self.stable_frames = 0;
        if let Some(seq) = self.earliest_buffered_seq() {
            self.next_play_seq = Some(seq);
            self.talkspurt_started_pending = true;
            self.state = State::Buffering {
                remaining: self.target_delay_frames,
            };
        } else {
            self.next_play_seq = None;
            self.state = State::Idle;
        }
    }

    fn decode_plc_or_silence(&mut self, frame: &mut JitterFrame) {
        if self.decoder.decode_plc(&mut frame.samples).is_ok() {
            frame.source = FrameSource::Plc;
        } else {
            frame.samples.fill(0.0);
            frame.source = FrameSource::Silence;
        }
    }

    /// Insert one decoded-order media packet. Call on packet arrival, never from
    /// an audio data callback.
    pub fn push(&mut self, seq: u64, eos: bool, frame: &[u8]) -> PushResult {
        if frame.is_empty() || frame.len() > MAX_OPUS_FRAME_BYTES {
            return PushResult::InvalidFrame;
        }
        if self.slot_index(seq).is_some() {
            return PushResult::Duplicate;
        }
        if self.state == State::Playing
            && let Some(next) = self.next_play_seq
            && seq < next
        {
            self.increase_delay();
            return PushResult::DroppedLate;
        }
        if !self.insert_slot(seq, eos, frame) {
            return PushResult::DroppedFull;
        }
        match self.state {
            State::Idle => {
                if let Some(seq) = self.earliest_buffered_seq() {
                    self.begin_talkspurt(seq);
                }
            }
            State::Buffering { .. } => {
                if let Some(next) = self.next_play_seq
                    && seq < next
                {
                    self.next_play_seq = Some(seq);
                }
            }
            State::Playing => {}
        }
        PushResult::Accepted
    }

    /// Pull the next 20 ms output frame. Call once per playback tick.
    pub fn pull_frame(&mut self) -> JitterFrame {
        match self.state {
            State::Idle => JitterFrame::silence(),
            State::Buffering { remaining } => {
                if remaining == 0 {
                    self.state = State::Playing;
                    self.pull_playing()
                } else if remaining == 1 {
                    self.state = State::Playing;
                    JitterFrame::silence()
                } else {
                    self.state = State::Buffering {
                        remaining: remaining - 1,
                    };
                    JitterFrame::silence()
                }
            }
            State::Playing => self.pull_playing(),
        }
    }

    fn pull_playing(&mut self) -> JitterFrame {
        let Some(expected) = self.next_play_seq else {
            self.state = State::Idle;
            return JitterFrame::silence();
        };

        if let Some(packet) = self.take_slot(expected) {
            self.missing_frames = 0;
            let mut frame = JitterFrame::silence();
            frame.media_seq = Some(expected);
            if self
                .decoder
                .decode(&packet.bytes[..packet.len], &mut frame.samples)
                .is_ok()
            {
                frame.source = FrameSource::Opus;
            } else {
                self.decode_plc_or_silence(&mut frame);
            }
            if self.talkspurt_started_pending {
                apply_fade_in(&mut frame.samples, self.config.fade_samples);
                frame.talkspurt_started = true;
                self.talkspurt_started_pending = false;
            }
            if packet.eos {
                apply_fade_out(&mut frame.samples, self.config.fade_samples);
                frame.talkspurt_ended = true;
                self.next_play_seq = expected.checked_add(1);
                self.end_talkspurt();
                return frame;
            }
            self.next_play_seq = expected.checked_add(1);
            if self.next_play_seq.is_none() {
                frame.talkspurt_ended = true;
                self.end_talkspurt();
                return frame;
            }
            self.maybe_decrease_delay();
            return frame;
        }

        self.pull_missing(expected)
    }

    fn pull_missing(&mut self, expected: u64) -> JitterFrame {
        // A sequence gap of about 200 ms or more is silence/talkspurt end, not
        // PLC. If the next talkspurt packet is already buffered, start it after
        // a boundary frame rather than filling the gap with concealment.
        if let Some(next_seq) = self.earliest_buffered_seq() {
            let gap = next_seq.saturating_sub(expected);
            if gap >= self.config.talkspurt_gap_frames as u64 {
                let mut frame = JitterFrame::silence();
                frame.talkspurt_ended = true;
                self.end_talkspurt();
                return frame;
            }
        }

        self.missing_frames += 1;
        if self.missing_frames >= self.config.talkspurt_gap_frames {
            let mut frame = JitterFrame::silence();
            frame.talkspurt_ended = true;
            self.end_talkspurt();
            return frame;
        }

        if self.missing_frames == 1 {
            self.increase_delay();
        }
        self.stable_frames = 0;

        let mut frame = JitterFrame::silence();
        frame.media_seq = Some(expected);

        let mut decoded_fec = false;
        if let Some(next_seq) = self.earliest_buffered_seq()
            && next_seq == expected.saturating_add(1)
            && let Some(packet) = self.peek_slot(next_seq).copied()
            && self
                .decoder
                .decode_fec(&packet.bytes[..packet.len], &mut frame.samples)
                .is_ok()
        {
            frame.source = FrameSource::Fec;
            decoded_fec = true;
        }
        if !decoded_fec {
            self.decode_plc_or_silence(&mut frame);
        }

        if self.missing_frames + 1 >= self.config.talkspurt_gap_frames {
            apply_fade_out(&mut frame.samples, self.config.fade_samples);
        }

        self.next_play_seq = expected.checked_add(1);
        if self.next_play_seq.is_none() {
            frame.talkspurt_ended = true;
            self.end_talkspurt();
        }
        frame
    }
}

fn apply_fade_in(samples: &mut [f32; FRAME_SAMPLES], fade_samples: usize) {
    let n = fade_samples.min(samples.len());
    if n == 0 {
        return;
    }
    for (i, sample) in samples[..n].iter_mut().enumerate() {
        let gain = (i + 1) as f32 / (n + 1) as f32;
        *sample *= gain;
    }
}

fn apply_fade_out(samples: &mut [f32; FRAME_SAMPLES], fade_samples: usize) {
    let n = fade_samples.min(samples.len());
    if n == 0 {
        return;
    }
    let start = samples.len() - n;
    for i in 0..n {
        let gain = 1.0 - (i + 1) as f32 / n as f32;
        samples[start + i] *= gain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_format::SAMPLE_RATE;
    use crate::opus_codec::OpusEncoder;
    use std::f32::consts::TAU;

    fn tone_frame(freq: f32) -> [f32; FRAME_SAMPLES] {
        let mut frame = [0.0; FRAME_SAMPLES];
        for (i, sample) in frame.iter_mut().enumerate() {
            *sample = (TAU * freq * i as f32 / SAMPLE_RATE as f32).sin() * 0.4;
        }
        frame
    }

    fn encode_frame(encoder: &mut OpusEncoder, seq: u64, eos: bool) -> Vec<u8> {
        let samples = tone_frame(440.0 + (seq % 7) as f32 * 80.0);
        let mut out = [0_u8; MAX_OPUS_FRAME_BYTES];
        let len = encoder.encode(&samples, &mut out).expect("encode");
        let _ = eos;
        out[..len].to_vec()
    }

    fn config(initial: usize) -> JitterConfig {
        JitterConfig {
            initial_delay_frames: initial,
            ..JitterConfig::default()
        }
    }

    #[test]
    fn prebuffer_then_in_order_playback() {
        let mut jb = JitterBuffer::new(config(2)).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        for seq in 0..4 {
            let frame = encode_frame(&mut encoder, seq, false);
            assert_eq!(jb.push(seq, false, &frame), PushResult::Accepted);
        }
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        for seq in 0..4 {
            let frame = jb.pull_frame();
            assert_eq!(frame.source, FrameSource::Opus);
            assert_eq!(frame.media_seq, Some(seq));
            assert_eq!(frame.talkspurt_started, seq == 0);
        }
    }

    #[test]
    fn reordered_packets_within_buffer_are_ordered() {
        let mut jb = JitterBuffer::new(config(3)).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        let packets: Vec<Vec<u8>> = (0..4)
            .map(|seq| encode_frame(&mut encoder, seq, false))
            .collect();
        for idx in [2, 0, 3, 1] {
            assert_eq!(
                jb.push(idx as u64, false, &packets[idx]),
                PushResult::Accepted
            );
        }
        for _ in 0..3 {
            assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        }
        let played: Vec<_> = (0..4)
            .map(|_| {
                let f = jb.pull_frame();
                (f.source, f.media_seq)
            })
            .collect();
        for (i, item) in played.iter().enumerate() {
            assert_eq!(item.1, Some(i as u64));
            assert!(matches!(item.0, FrameSource::Opus));
        }
    }

    #[test]
    fn short_loss_uses_plc_or_fec_and_continues() {
        let mut jb = JitterBuffer::new(config(2)).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        let p0 = encode_frame(&mut encoder, 0, false);
        let p2 = encode_frame(&mut encoder, 2, false);
        assert_eq!(jb.push(0, false, &p0), PushResult::Accepted);
        assert_eq!(jb.push(2, false, &p2), PushResult::Accepted);
        // Prebuffer.
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        let seq0 = jb.pull_frame();
        assert_eq!(seq0.media_seq, Some(0));
        let loss = jb.pull_frame();
        assert_eq!(loss.media_seq, Some(1));
        assert!(matches!(loss.source, FrameSource::Plc | FrameSource::Fec));
        let seq2 = jb.pull_frame();
        assert_eq!(seq2.media_seq, Some(2));
        assert_eq!(seq2.source, FrameSource::Opus);
    }

    #[test]
    fn long_sequence_gap_ends_talkspurt_without_plc_fill() {
        let mut jb = JitterBuffer::new(config(1)).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        let p0 = encode_frame(&mut encoder, 0, false);
        let p12 = encode_frame(&mut encoder, 12, false);
        assert_eq!(jb.push(0, false, &p0), PushResult::Accepted);
        assert_eq!(jb.push(12, false, &p12), PushResult::Accepted);
        assert_eq!(jb.pull_frame().source, FrameSource::Silence); // 1 frame prebuffer
        let first = jb.pull_frame();
        assert_eq!(first.media_seq, Some(0));
        let boundary = jb.pull_frame();
        assert!(boundary.talkspurt_ended);
        assert_eq!(boundary.source, FrameSource::Silence);
        // New talkspurt starts after boundary + prebuffer (1 silence tick).
        let _prebuffer = jb.pull_frame();
        let next = jb.pull_frame();
        assert_eq!(next.media_seq, Some(12));
        assert_eq!(next.source, FrameSource::Opus);
        assert!(next.talkspurt_started);
    }

    #[test]
    fn lost_eos_ends_after_ten_missing_frames() {
        let mut jb = JitterBuffer::new(config(1)).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        let p0 = encode_frame(&mut encoder, 0, false);
        assert_eq!(jb.push(0, false, &p0), PushResult::Accepted);
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        assert_eq!(jb.pull_frame().media_seq, Some(0));
        for i in 1..10 {
            let f = jb.pull_frame();
            assert_eq!(f.media_seq, Some(i));
            assert!(matches!(f.source, FrameSource::Plc | FrameSource::Fec));
            assert!(!f.talkspurt_ended);
        }
        let end = jb.pull_frame();
        assert!(end.talkspurt_ended);
        assert_eq!(end.source, FrameSource::Silence);
        assert!(jb.is_idle());
    }

    #[test]
    fn eos_ends_talkspurt_and_applies_edge_fades() {
        let mut jb = JitterBuffer::new(config(1)).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        let p0 = encode_frame(&mut encoder, 0, true);
        assert_eq!(jb.push(0, true, &p0), PushResult::Accepted);
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        let frame = jb.pull_frame();
        assert!(frame.talkspurt_started);
        assert!(frame.talkspurt_ended);
        assert_eq!(frame.media_seq, Some(0));
        assert!(frame.samples[0].abs() < 1e-6);
        assert!(frame.samples[FRAME_SAMPLES - 1].abs() < 1e-6);
        assert!(jb.is_idle());
    }

    #[test]
    fn duplicate_late_and_invalid_packets_are_rejected() {
        let mut jb = JitterBuffer::new(config(1)).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        let p0 = encode_frame(&mut encoder, 0, false);
        assert_eq!(jb.push(0, false, &p0), PushResult::Accepted);
        assert_eq!(jb.push(0, false, &p0), PushResult::Duplicate);
        assert_eq!(jb.push(1, false, &[]), PushResult::InvalidFrame);
        assert_eq!(
            jb.push(1, false, &vec![0_u8; MAX_OPUS_FRAME_BYTES + 1]),
            PushResult::InvalidFrame
        );
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        assert_eq!(jb.pull_frame().media_seq, Some(0));
        assert_eq!(jb.push(0, false, &p0), PushResult::DroppedLate);
        assert!(jb.target_delay_frames() >= 2);
    }

    #[test]
    fn buffer_is_bounded() {
        let mut cfg = config(1);
        cfg.max_packets = 2;
        let mut jb = JitterBuffer::new(cfg).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        for seq in 0..3 {
            let p = encode_frame(&mut encoder, seq, false);
            let result = jb.push(seq, false, &p);
            if seq == 2 {
                assert_eq!(result, PushResult::DroppedFull);
            } else {
                assert_eq!(result, PushResult::Accepted);
            }
        }
        assert_eq!(jb.buffered_packets(), 2);
    }

    #[test]
    fn adaptive_delay_increases_after_underrun_and_decays_when_stable() {
        let mut cfg = config(2);
        cfg.min_delay_frames = 1;
        cfg.max_delay_frames = 6;
        cfg.adapt_stable_frames = 10;
        cfg.max_packets = 128;
        let mut jb = JitterBuffer::new(cfg).expect("jitter");
        let mut encoder = OpusEncoder::new().expect("encoder");
        let p0 = encode_frame(&mut encoder, 0, false);
        assert_eq!(jb.push(0, false, &p0), PushResult::Accepted);
        // Trigger one missing frame -> increase target.
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        assert_eq!(jb.pull_frame().source, FrameSource::Silence);
        assert_eq!(jb.pull_frame().media_seq, Some(0));
        let missing = jb.pull_frame();
        assert_eq!(missing.media_seq, Some(1));
        assert_eq!(jb.target_delay_frames(), 3);

        // End this talkspurt and start again with plenty of buffered packets.
        let p2 = encode_frame(&mut encoder, 2, true);
        assert_eq!(jb.push(2, false, &p2), PushResult::Accepted);
        // Gap of 1 (expected 2) actually decodes 2 after missing 1? push 2 existed
        // as next; consume it then end.
        let _ = jb.pull_frame();
        let _ = jb.pull_frame();
        // Start a fresh talkspurt with a deep buffer.
        for seq in 100_u64..140 {
            let p = encode_frame(&mut encoder, seq, false);
            assert_eq!(jb.push(seq, false, &p), PushResult::Accepted);
        }
        let before = jb.target_delay_frames();
        for _ in 0..25 {
            let _ = jb.pull_frame();
        }
        assert!(jb.target_delay_frames() < before);
    }

    #[test]
    fn invalid_config_is_rejected() {
        let cfg = JitterConfig {
            min_delay_frames: 5,
            initial_delay_frames: 1,
            ..JitterConfig::default()
        };
        assert!(JitterBuffer::new(cfg).is_err());
    }
}
