//! Thin safe wrappers around libopus for 48 kHz mono 20 ms frames.

use opus::{Application, Bitrate, Channels, Decoder, Encoder, Signal};

use crate::audio_format::{FRAME_SAMPLES, MAX_OPUS_FRAME_BYTES, SAMPLE_RATE};
use crate::error::EngineError;

/// 48 kHz mono Opus encoder configured for voice.
pub struct OpusEncoder {
    inner: Encoder,
}

/// 48 kHz mono Opus decoder.
pub struct OpusDecoder {
    inner: Decoder,
}

fn opus_error(operation: &'static str, err: opus::Error) -> EngineError {
    EngineError::Opus {
        operation,
        message: format!(
            "{}: {} ({:?})",
            err.function(),
            err.description(),
            err.code()
        ),
    }
}

impl OpusEncoder {
    pub fn new() -> Result<Self, EngineError> {
        let mut inner = Encoder::new(SAMPLE_RATE, Channels::Mono, Application::Voip)
            .map_err(|err| opus_error("encoder_create", err))?;
        inner
            .set_bitrate(Bitrate::Bits(64_000))
            .map_err(|err| opus_error("set_bitrate", err))?;
        inner
            .set_signal(Signal::Voice)
            .map_err(|err| opus_error("set_signal", err))?;
        Ok(Self { inner })
    }

    /// Encode one 20 ms 48 kHz mono frame.
    pub fn encode(&mut self, input: &[f32], output: &mut [u8]) -> Result<usize, EngineError> {
        if input.len() != FRAME_SAMPLES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus encode expected {FRAME_SAMPLES} samples, got {}",
                input.len()
            )));
        }
        if output.len() < MAX_OPUS_FRAME_BYTES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus output buffer must hold at least {MAX_OPUS_FRAME_BYTES} bytes"
            )));
        }
        let bytes = self
            .inner
            .encode_float(input, &mut output[..MAX_OPUS_FRAME_BYTES])
            .map_err(|err| opus_error("encode", err))?;
        if bytes == 0 || bytes > MAX_OPUS_FRAME_BYTES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus encoded frame has invalid size {bytes}"
            )));
        }
        Ok(bytes)
    }
}

impl OpusDecoder {
    pub fn new() -> Result<Self, EngineError> {
        let inner = Decoder::new(SAMPLE_RATE, Channels::Mono)
            .map_err(|err| opus_error("decoder_create", err))?;
        Ok(Self { inner })
    }

    /// Decode one packet into a 20 ms 48 kHz mono frame.
    pub fn decode(&mut self, packet: &[u8], output: &mut [f32]) -> Result<usize, EngineError> {
        if output.len() != FRAME_SAMPLES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus decode expected {FRAME_SAMPLES} output samples, got {}",
                output.len()
            )));
        }
        if packet.is_empty() || packet.len() > MAX_OPUS_FRAME_BYTES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus packet size {} is invalid",
                packet.len()
            )));
        }
        let samples = self
            .inner
            .decode_float(packet, output, false)
            .map_err(|err| opus_error("decode", err))?;
        if samples != FRAME_SAMPLES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus decoded {samples} samples, expected {FRAME_SAMPLES}"
            )));
        }
        Ok(samples)
    }

    /// Decode in-band FEC data for a lost previous frame from `packet`.
    pub fn decode_fec(&mut self, packet: &[u8], output: &mut [f32]) -> Result<usize, EngineError> {
        if output.len() != FRAME_SAMPLES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus FEC expected {FRAME_SAMPLES} output samples, got {}",
                output.len()
            )));
        }
        if packet.is_empty() || packet.len() > MAX_OPUS_FRAME_BYTES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus FEC packet size {} is invalid",
                packet.len()
            )));
        }
        let samples = self
            .inner
            .decode_float(packet, output, true)
            .map_err(|err| opus_error("decode_fec", err))?;
        if samples != FRAME_SAMPLES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus FEC produced {samples} samples, expected {FRAME_SAMPLES}"
            )));
        }
        Ok(samples)
    }

    /// Reset decoder state at a talkspurt boundary.
    pub fn reset(&mut self) -> Result<(), EngineError> {
        self.inner
            .reset_state()
            .map_err(|err| opus_error("reset_state", err))
    }

    /// Conceal a lost packet using Opus PLC (empty input).
    pub fn decode_plc(&mut self, output: &mut [f32]) -> Result<usize, EngineError> {
        if output.len() != FRAME_SAMPLES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus PLC expected {FRAME_SAMPLES} output samples, got {}",
                output.len()
            )));
        }
        let samples = self
            .inner
            .decode_float(&[], output, false)
            .map_err(|err| opus_error("decode_plc", err))?;
        if samples != FRAME_SAMPLES {
            return Err(EngineError::InvalidFrame(format!(
                "Opus PLC produced {samples} samples, expected {FRAME_SAMPLES}"
            )));
        }
        Ok(samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn roundtrip_sine_frame() {
        let mut encoder = OpusEncoder::new().expect("encoder");
        let mut decoder = OpusDecoder::new().expect("decoder");
        let frame: Vec<f32> = (0..FRAME_SAMPLES)
            .map(|i| (TAU * 1000.0 * i as f32 / SAMPLE_RATE as f32).sin() * 0.5)
            .collect();
        let mut packet = [0u8; MAX_OPUS_FRAME_BYTES];
        let len = encoder.encode(&frame, &mut packet).expect("encode");
        assert!(len > 0 && len <= MAX_OPUS_FRAME_BYTES, "len={len}");
        let mut decoded = [0.0f32; FRAME_SAMPLES];
        let samples = decoder
            .decode(&packet[..len], &mut decoded)
            .expect("decode");
        assert_eq!(samples, FRAME_SAMPLES);
        assert!(rms(&decoded) > 0.1, "rms={}", rms(&decoded));
    }

    #[test]
    fn plc_produces_a_frame() {
        let mut decoder = OpusDecoder::new().expect("decoder");
        let mut out = [0.0f32; FRAME_SAMPLES];
        assert_eq!(decoder.decode_plc(&mut out).expect("plc"), FRAME_SAMPLES);
    }

    #[test]
    fn rejects_wrong_frame_size() {
        let mut encoder = OpusEncoder::new().expect("encoder");
        let mut packet = [0u8; MAX_OPUS_FRAME_BYTES];
        assert!(matches!(
            encoder.encode(&[0.0; 10], &mut packet),
            Err(EngineError::InvalidFrame(_))
        ));
    }
}
