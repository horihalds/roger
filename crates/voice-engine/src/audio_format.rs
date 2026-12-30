/// Canonical engine audio format: 48 kHz, mono, 20 ms frames.
pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAME_DURATION_MS: u32 = 20;
pub const FRAME_SAMPLES: usize = (SAMPLE_RATE as usize * FRAME_DURATION_MS as usize) / 1000;
pub const CHANNELS: u16 = 1;

/// Maximum Opus frame size allowed by the voice protocol draft.
pub const MAX_OPUS_FRAME_BYTES: usize = 400;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_is_20ms_at_48k() {
        assert_eq!(FRAME_SAMPLES, 960);
        assert_eq!(CHANNELS, 1);
        assert_eq!(MAX_OPUS_FRAME_BYTES, 400);
    }
}
