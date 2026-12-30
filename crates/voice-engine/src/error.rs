use std::fmt;

/// Fatal stream failure reported by the audio backend error callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamFailure {
    DeviceBusy,
    DeviceNotAvailable,
    HostUnavailable,
    InvalidInput,
    PermissionDenied,
    ResourceExhausted,
    StreamInvalidated,
    UnsupportedConfig,
    UnsupportedOperation,
    BackendError,
    Other,
}

impl StreamFailure {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::DeviceBusy => 1,
            Self::DeviceNotAvailable => 2,
            Self::HostUnavailable => 3,
            Self::InvalidInput => 4,
            Self::PermissionDenied => 5,
            Self::ResourceExhausted => 6,
            Self::StreamInvalidated => 7,
            Self::UnsupportedConfig => 8,
            Self::UnsupportedOperation => 9,
            Self::BackendError => 10,
            Self::Other => 11,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::DeviceBusy),
            2 => Some(Self::DeviceNotAvailable),
            3 => Some(Self::HostUnavailable),
            4 => Some(Self::InvalidInput),
            5 => Some(Self::PermissionDenied),
            6 => Some(Self::ResourceExhausted),
            7 => Some(Self::StreamInvalidated),
            8 => Some(Self::UnsupportedConfig),
            9 => Some(Self::UnsupportedOperation),
            10 => Some(Self::BackendError),
            11 => Some(Self::Other),
            _ => None,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::DeviceBusy => "device is busy",
            Self::DeviceNotAvailable => "device is not available",
            Self::HostUnavailable => "audio host is unavailable",
            Self::InvalidInput => "invalid audio input",
            Self::PermissionDenied => "audio access permission denied",
            Self::ResourceExhausted => "audio resource exhausted",
            Self::StreamInvalidated => "audio stream was invalidated",
            Self::UnsupportedConfig => "unsupported audio configuration",
            Self::UnsupportedOperation => "unsupported audio operation",
            Self::BackendError => "audio backend error",
            Self::Other => "unknown audio stream error",
        }
    }
}

impl fmt::Display for StreamFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.description())
    }
}

/// Errors returned by the voice engine.
#[derive(Debug)]
pub enum EngineError {
    Usage(String),
    NoAudioHost,
    DeviceEnumeration(String),
    DeviceNotFound(String),
    AmbiguousDevice(String),
    StreamOpen(String),
    UnsupportedSampleFormat(String),
    AudioStream {
        direction: &'static str,
        failure: StreamFailure,
    },
    Opus {
        operation: &'static str,
        message: String,
    },
    Resample(String),
    InvalidFrame(String),
    Configuration(String),
    Transport(String),
    Worker(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) => write!(f, "{message}"),
            Self::NoAudioHost => f.write_str("no audio host is available"),
            Self::DeviceEnumeration(message) => {
                write!(f, "failed to enumerate audio devices: {message}")
            }
            Self::DeviceNotFound(message) => write!(f, "audio device not found: {message}"),
            Self::AmbiguousDevice(message) => write!(f, "ambiguous audio device: {message}"),
            Self::StreamOpen(message) => write!(f, "failed to open audio stream: {message}"),
            Self::UnsupportedSampleFormat(format) => {
                write!(f, "unsupported audio sample format: {format}")
            }
            Self::AudioStream { direction, failure } => {
                write!(f, "{direction} audio stream failed: {failure}")
            }
            Self::Opus { operation, message } => {
                write!(f, "Opus {operation} failed: {message}")
            }
            Self::Resample(message) => write!(f, "resampling failed: {message}"),
            Self::InvalidFrame(message) => write!(f, "invalid audio frame: {message}"),
            Self::Configuration(message) => write!(f, "invalid configuration: {message}"),
            Self::Transport(message) => write!(f, "voice transport error: {message}"),
            Self::Worker(message) => write!(f, "audio worker error: {message}"),
        }
    }
}

impl std::error::Error for EngineError {}
