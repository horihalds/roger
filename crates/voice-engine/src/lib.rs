//! Voice engine: device I/O, resampling, Opus codec, loopback pipeline.
//!
//! Must stay free of desktop/UI/Tauri dependencies. Audio callbacks only touch
//! bounded lock-free rings and sample conversion; all allocation, resampling
//! and encoding/decoding happens on worker threads.

pub mod audio_format;
pub mod client;
pub mod device;
pub mod error;
pub mod jitter;
pub mod loopback;
pub mod mixer;
pub mod opus_codec;
pub mod resample;
pub mod ring;
pub mod session;
pub mod talk;

pub use audio_format::{
    CHANNELS, FRAME_DURATION_MS, FRAME_SAMPLES, MAX_OPUS_FRAME_BYTES, SAMPLE_RATE,
};
pub use error::{EngineError, StreamFailure};
