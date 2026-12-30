use std::net::ToSocketAddrs;
use std::sync::Mutex;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use voice_engine::device::DeviceSelector;
use voice_engine::session::{
    DeviceSummary, SessionCommand, SessionEvent, VoiceSessionConfig, spawn_voice_session,
};
use voice_protocol::crypto::SessionKeys;

use crate::util::decode_hex_exact;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInUse {
    pub id: String,
    pub name: String,
    pub host: String,
}

impl From<DeviceSummary> for DeviceInUse {
    fn from(summary: DeviceSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            host: summary.host,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum VoiceEventPayload {
    PathState {
        established: bool,
    },
    Levels {
        local_level: f32,
        local_speaking: bool,
        remote_speaking: Vec<String>,
    },
    DeviceChanged {
        direction: String,
        device: DeviceInUse,
    },
    DeviceRecovering {
        direction: String,
        message: String,
    },
    Stopped {
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStarted {
    pub input: DeviceInUse,
    pub output: DeviceInUse,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VoiceStartArgs {
    pub host: String,
    pub port: u16,
    pub session_id: String,
    pub stream_id: String,
    pub c2s_key: String,
    pub s2c_key: String,
    pub input_device_id: Option<String>,
    pub output_device_id: Option<String>,
}

pub struct ActiveVoice {
    commands: Sender<SessionCommand>,
    worker: JoinHandle<()>,
    events: JoinHandle<()>,
}

#[derive(Default)]
pub struct AppState {
    voice: Mutex<Option<ActiveVoice>>,
}

fn direction_name(direction: voice_engine::device::DeviceDirection) -> &'static str {
    match direction {
        voice_engine::device::DeviceDirection::Input => "input",
        voice_engine::device::DeviceDirection::Output => "output",
    }
}

fn event_payload(event: SessionEvent) -> (VoiceEventPayload, bool) {
    match event {
        SessionEvent::PathState { established } => {
            (VoiceEventPayload::PathState { established }, false)
        }
        SessionEvent::Levels {
            local_level,
            local_speaking,
            remote_speaking,
        } => (
            VoiceEventPayload::Levels {
                local_level,
                local_speaking,
                remote_speaking: remote_speaking
                    .into_iter()
                    .map(|id| id.to_string())
                    .collect(),
            },
            false,
        ),
        SessionEvent::DeviceChanged { direction, device } => (
            VoiceEventPayload::DeviceChanged {
                direction: direction_name(direction).to_owned(),
                device: DeviceInUse::from(device),
            },
            false,
        ),
        SessionEvent::DeviceRecovering { direction, message } => (
            VoiceEventPayload::DeviceRecovering {
                direction: direction_name(direction).to_owned(),
                message,
            },
            false,
        ),
        SessionEvent::Stopped { reason } => (VoiceEventPayload::Stopped { reason }, true),
    }
}

pub fn stop_voice(state: &AppState) {
    let active = match state.voice.lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    };
    if let Some(active) = active {
        let _ = active.commands.send(SessionCommand::Stop);
        let _ = active.worker.join();
        let _ = active.events.join();
    }
}

fn validate_device_id(raw: Option<String>) -> Result<DeviceSelector, String> {
    match raw {
        None => Ok(DeviceSelector::Default),
        Some(value) => {
            let trimmed = value.trim().to_owned();
            if trimmed.is_empty() || trimmed.len() > 512 || trimmed.chars().any(|c| c.is_control())
            {
                return Err("invalid audio device id".to_owned());
            }
            if trimmed == "default" {
                Ok(DeviceSelector::Default)
            } else {
                Ok(DeviceSelector::Auto(trimmed))
            }
        }
    }
}

fn decode_nonzero_key(raw: &str, field: &str) -> Result<[u8; 32], String> {
    let bytes = decode_hex_exact(raw.trim(), 32, field)?;
    if bytes.iter().all(|byte| *byte == 0) {
        return Err(format!("{field} must not be all zero"));
    }
    let mut out = [0_u8; 32];
    out.copy_from_slice(&bytes);
    Ok(out)
}

pub fn start_voice(app: &AppHandle, args: VoiceStartArgs) -> Result<VoiceStarted, String> {
    let host = args.host.trim();
    if host.is_empty()
        || host.len() > 255
        || host.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("invalid voice host".to_owned());
    }
    if args.port == 0 {
        return Err("invalid voice port".to_owned());
    }
    let server = (host, args.port)
        .to_socket_addrs()
        .map_err(|err| format!("failed to resolve voice host: {err}"))?
        .next()
        .ok_or_else(|| "voice host did not resolve to an address".to_owned())?;

    let session_bytes = decode_hex_exact(args.session_id.trim(), 16, "sessionId")?;
    let mut session_id = [0_u8; 16];
    session_id.copy_from_slice(&session_bytes);
    if session_id.iter().all(|byte| *byte == 0) {
        return Err("sessionId must not be all zero".to_owned());
    }
    let stream_id: u64 = args
        .stream_id
        .trim()
        .parse()
        .map_err(|_| "streamId is invalid".to_owned())?;
    if stream_id == 0 {
        return Err("streamId must not be zero".to_owned());
    }
    let c2s_key = decode_nonzero_key(&args.c2s_key, "c2sKey")?;
    let s2c_key = decode_nonzero_key(&args.s2c_key, "s2cKey")?;
    let input = validate_device_id(args.input_device_id)?;
    let output = validate_device_id(args.output_device_id)?;

    let state = app.state::<AppState>();
    stop_voice(&state);

    let (command_tx, command_rx) = mpsc::channel();
    let (event_tx, event_rx) = mpsc::channel();
    let started = spawn_voice_session(
        VoiceSessionConfig {
            server,
            session_id,
            stream_id,
            keys: SessionKeys { c2s_key, s2c_key },
            input,
            output,
        },
        command_rx,
        event_tx,
    )
    .map_err(|err| err.to_string())?;

    let event_app = app.clone();
    let event_thread = match thread::Builder::new()
        .name("voice-events".to_owned())
        .spawn(move || {
            let mut stopped_emitted = false;
            while let Ok(event) = event_rx.recv() {
                let (payload, is_stopped) = event_payload(event);
                if is_stopped {
                    stopped_emitted = true;
                }
                let _ = event_app.emit("voice-event", payload);
                if is_stopped {
                    break;
                }
            }
            if !stopped_emitted {
                let _ = event_app.emit(
                    "voice-event",
                    VoiceEventPayload::Stopped {
                        reason: Some("voice session ended unexpectedly".to_owned()),
                    },
                );
            }
        }) {
        Ok(handle) => handle,
        Err(err) => {
            let _ = command_tx.send(SessionCommand::Stop);
            let _ = started.handle.join();
            return Err(format!("failed to start voice event thread: {err}"));
        }
    };

    let mut guard = state
        .voice
        .lock()
        .map_err(|_| "voice state lock poisoned".to_owned())?;
    *guard = Some(ActiveVoice {
        commands: command_tx,
        worker: started.handle,
        events: event_thread,
    });
    Ok(VoiceStarted {
        input: DeviceInUse::from(started.input),
        output: DeviceInUse::from(started.output),
    })
}

fn active_sender(state: &AppState) -> Result<Sender<SessionCommand>, String> {
    let guard = match state.voice.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    guard
        .as_ref()
        .map(|active| active.commands.clone())
        .ok_or_else(|| "not connected to voice".to_owned())
}

pub fn set_muted(state: &AppState, muted: bool) -> Result<(), String> {
    active_sender(state)?
        .send(SessionCommand::SetMuted(muted))
        .map_err(|_| "voice session is no longer running".to_owned())
}

pub fn set_deafened(state: &AppState, deafened: bool) -> Result<(), String> {
    active_sender(state)?
        .send(SessionCommand::SetDeafened(deafened))
        .map_err(|_| "voice session is no longer running".to_owned())
}

pub fn set_stream_volume(state: &AppState, stream_id: &str, volume: f64) -> Result<(), String> {
    let parsed: u64 = stream_id
        .trim()
        .parse()
        .map_err(|_| "streamId is invalid".to_owned())?;
    if parsed == 0 {
        return Err("streamId must not be zero".to_owned());
    }
    if !volume.is_finite() || !(0.0..=4.0).contains(&volume) {
        return Err("volume must be between 0 and 4".to_owned());
    }
    active_sender(state)?
        .send(SessionCommand::SetStreamVolume {
            stream_id: parsed,
            volume: volume as f32,
        })
        .map_err(|_| "voice session is no longer running".to_owned())
}

fn set_device(state: &AppState, device_id: String, input: bool) -> Result<DeviceInUse, String> {
    let selector = validate_device_id(Some(device_id))?;
    let sender = active_sender(state)?;
    let (reply_tx, reply_rx) = mpsc::channel();
    let command = if input {
        SessionCommand::SetInputDevice {
            selector,
            reply: reply_tx,
        }
    } else {
        SessionCommand::SetOutputDevice {
            selector,
            reply: reply_tx,
        }
    };
    sender
        .send(command)
        .map_err(|_| "voice session is no longer running".to_owned())?;
    match reply_rx.recv_timeout(Duration::from_secs(3)) {
        Ok(Ok(summary)) => Ok(DeviceInUse::from(summary)),
        Ok(Err(message)) => Err(message),
        Err(_) => Err("timed out switching audio device".to_owned()),
    }
}

pub fn set_input_device(state: &AppState, device_id: String) -> Result<DeviceInUse, String> {
    set_device(state, device_id, true)
}

pub fn set_output_device(state: &AppState, device_id: String) -> Result<DeviceInUse, String> {
    set_device(state, device_id, false)
}
