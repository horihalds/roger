//! Voice client transport, keepalive state, and encrypted media session glue.
//!
//! Network I/O sits behind [`PacketTransport`] so tests can inject loss,
//! jitter, and reordering headlessly while production uses [`UdpTransport`].
//! Audio callbacks never run through this module; workers call it off the
//! audio callback threads.

use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use voice_protocol::Role;
use voice_protocol::crypto::{SessionCrypto, SessionKeys, VerifiedBody};

use crate::audio_format::FRAME_SAMPLES;
use crate::error::EngineError;
use crate::mixer::{Mixer, MixerConfig};

/// Default keepalive retry interval until the first authenticated reply.
pub const DEFAULT_KEEPALIVE_RETRY: Duration = Duration::from_millis(250);
/// Default keepalive send interval after path establishment.
pub const DEFAULT_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);
/// Default timeout waiting for the first authenticated keepalive reply.
pub const DEFAULT_FIRST_REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// Default timeout after path establishment without an authenticated reply.
pub const DEFAULT_ESTABLISHED_TIMEOUT: Duration = Duration::from_secs(15);

/// Datagram transport abstraction for voice UDP traffic.
pub trait PacketTransport {
    fn send(&mut self, packet: &[u8]) -> Result<(), EngineError>;
    fn recv(&mut self, buf: &mut [u8], timeout: Duration) -> Result<Option<usize>, EngineError>;
}

/// Connected UDP transport for the voice server address.
pub struct UdpTransport {
    socket: UdpSocket,
}

impl UdpTransport {
    pub fn connect(server: SocketAddr) -> Result<Self, EngineError> {
        let bind: SocketAddr = if server.is_ipv4() {
            "0.0.0.0:0".parse().expect("valid ipv4 bind")
        } else {
            "[::]:0".parse().expect("valid ipv6 bind")
        };
        let socket = UdpSocket::bind(bind)
            .map_err(|err| EngineError::Transport(format!("UDP bind: {err}")))?;
        socket
            .connect(server)
            .map_err(|err| EngineError::Transport(format!("UDP connect: {err}")))?;
        Ok(Self { socket })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, EngineError> {
        self.socket
            .local_addr()
            .map_err(|err| EngineError::Transport(format!("UDP local addr: {err}")))
    }
}

impl PacketTransport for UdpTransport {
    fn send(&mut self, packet: &[u8]) -> Result<(), EngineError> {
        self.socket
            .send(packet)
            .map(|_| ())
            .map_err(|err| EngineError::Transport(format!("UDP send: {err}")))
    }

    fn recv(&mut self, buf: &mut [u8], timeout: Duration) -> Result<Option<usize>, EngineError> {
        self.socket
            .set_read_timeout(Some(timeout))
            .map_err(|err| EngineError::Transport(format!("UDP timeout: {err}")))?;
        match self.socket.recv(buf) {
            Ok(len) => Ok(Some(len)),
            Err(err)
                if err.kind() == std::io::ErrorKind::WouldBlock
                    || err.kind() == std::io::ErrorKind::TimedOut
                    || err.kind() == std::io::ErrorKind::Interrupted =>
            {
                Ok(None)
            }
            Err(err) => Err(EngineError::Transport(format!("UDP receive: {err}"))),
        }
    }
}

/// Keepalive configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepaliveConfig {
    pub retry_interval: Duration,
    pub established_interval: Duration,
    pub first_reply_timeout: Duration,
    pub established_timeout: Duration,
}

impl Default for KeepaliveConfig {
    fn default() -> Self {
        Self {
            retry_interval: DEFAULT_KEEPALIVE_RETRY,
            established_interval: DEFAULT_KEEPALIVE_INTERVAL,
            first_reply_timeout: DEFAULT_FIRST_REPLY_TIMEOUT,
            established_timeout: DEFAULT_ESTABLISHED_TIMEOUT,
        }
    }
}

/// Result of polling keepalive timers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepaliveAction {
    SendKeepalive,
    Wait,
    FailedFirstReply,
    FailedEstablished,
}

/// Deterministic keepalive/liveness state machine.
#[derive(Debug, Clone)]
pub struct KeepaliveState {
    config: KeepaliveConfig,
    started_at: Option<Instant>,
    first_reply: bool,
    last_reply: Option<Instant>,
    next_send: Option<Instant>,
    failed: Option<KeepaliveAction>,
}

impl KeepaliveState {
    pub fn new(config: KeepaliveConfig) -> Self {
        Self {
            config,
            started_at: None,
            first_reply: false,
            last_reply: None,
            next_send: None,
            failed: None,
        }
    }

    pub fn config(&self) -> KeepaliveConfig {
        self.config
    }

    pub fn first_reply_received(&self) -> bool {
        self.first_reply
    }

    pub fn is_failed(&self) -> bool {
        self.failed.is_some()
    }

    /// Process an authenticated keepalive reply.
    pub fn on_reply(&mut self, now: Instant) {
        if !self.first_reply {
            self.first_reply = true;
            self.last_reply = Some(now);
            self.next_send = Some(now + self.config.established_interval);
        } else {
            self.last_reply = Some(now);
        }
    }

    /// Poll timers at `now`; returns whether to send a keepalive or report a
    /// failed path. First call sends immediately.
    pub fn poll(&mut self, now: Instant) -> KeepaliveAction {
        if let Some(action) = self.failed {
            return action;
        }
        let started = *self.started_at.get_or_insert(now);
        if !self.first_reply {
            if now.saturating_duration_since(started) >= self.config.first_reply_timeout {
                self.failed = Some(KeepaliveAction::FailedFirstReply);
                return KeepaliveAction::FailedFirstReply;
            }
            if self.next_send.is_none_or(|next| now >= next) {
                self.next_send = Some(now + self.config.retry_interval);
                return KeepaliveAction::SendKeepalive;
            }
            return KeepaliveAction::Wait;
        }
        let last_reply = self.last_reply.unwrap_or(started);
        if now.saturating_duration_since(last_reply) >= self.config.established_timeout {
            self.failed = Some(KeepaliveAction::FailedEstablished);
            return KeepaliveAction::FailedEstablished;
        }
        if self.next_send.is_none_or(|next| now >= next) {
            self.next_send = Some(now + self.config.established_interval);
            return KeepaliveAction::SendKeepalive;
        }
        KeepaliveAction::Wait
    }
}

/// Events returned from an authenticated incoming server packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceivedEvent {
    Keepalive,
    Media {
        stream_id: u64,
        media_seq: u64,
        eos: bool,
    },
}

/// Encrypted client session with mixer/jitter buffers for remote speakers.
pub struct VoiceClient<T: PacketTransport> {
    transport: T,
    crypto: SessionCrypto,
    own_stream_id: u64,
    mixer: Mixer,
    keepalive: KeepaliveState,
    next_media_seq: u64,
    recv_buf: [u8; voice_protocol::ABSOLUTE_PACKET_CEILING],
}

impl<T: PacketTransport> VoiceClient<T> {
    pub fn new(
        transport: T,
        session_id: [u8; 16],
        own_stream_id: u64,
        keys: &SessionKeys,
        mixer_config: MixerConfig,
        keepalive_config: KeepaliveConfig,
    ) -> Result<Self, EngineError> {
        Ok(Self {
            transport,
            crypto: SessionCrypto::new(Role::Client, session_id, keys),
            own_stream_id,
            mixer: Mixer::with_config(mixer_config)?,
            keepalive: KeepaliveState::new(keepalive_config),
            next_media_seq: 0,
            recv_buf: [0_u8; voice_protocol::ABSOLUTE_PACKET_CEILING],
        })
    }

    pub fn own_stream_id(&self) -> u64 {
        self.own_stream_id
    }

    pub fn next_media_seq(&self) -> u64 {
        self.next_media_seq
    }

    pub fn keepalive(&self) -> &KeepaliveState {
        &self.keepalive
    }

    pub fn speaker_count(&self) -> usize {
        self.mixer.speaker_count()
    }

    pub fn set_volume(&mut self, stream_id: u64, volume: f32) -> bool {
        self.mixer.set_volume(stream_id, volume)
    }

    /// Poll keepalive timers and send a C2S_KEEPALIVE when due.
    pub fn poll_keepalive(&mut self, now: Instant) -> Result<KeepaliveAction, EngineError> {
        let action = self.keepalive.poll(now);
        if action == KeepaliveAction::SendKeepalive {
            let packet = self
                .crypto
                .encrypt_keepalive()
                .map_err(|err| EngineError::Transport(err.to_string()))?;
            self.transport.send(&packet)?;
        }
        Ok(action)
    }

    /// Encrypt and send the next 20 ms Opus frame, advancing `media_seq`.
    pub fn send_opus_frame(&mut self, eos: bool, opus_frame: &[u8]) -> Result<u64, EngineError> {
        let media_seq = self.next_media_seq;
        let packet = self
            .crypto
            .encrypt_media(media_seq, 0, eos, opus_frame)
            .map_err(|err| EngineError::Transport(err.to_string()))?;
        self.transport.send(&packet)?;
        self.next_media_seq = media_seq
            .checked_add(1)
            .ok_or_else(|| EngineError::Transport("media_seq exhausted".to_owned()))?;
        Ok(media_seq)
    }

    /// Advance the capture-clock sequence number for a non-transmitted
    /// (silence/VAD-gated) frame.
    pub fn advance_media_sequence(&mut self) -> Result<u64, EngineError> {
        let seq = self.next_media_seq;
        self.next_media_seq = seq
            .checked_add(1)
            .ok_or_else(|| EngineError::Transport("media_seq exhausted".to_owned()))?;
        Ok(seq)
    }

    /// Receive and process at most one packet. Invalid/unauthenticated packets
    /// are dropped silently (`Ok(None)`). Valid media packets are pushed into
    /// the per-speaker jitter buffer.
    pub fn receive(
        &mut self,
        now: Instant,
        timeout: Duration,
    ) -> Result<Option<ReceivedEvent>, EngineError> {
        let mut buf = self.recv_buf;
        let Some(len) = self.transport.recv(&mut buf, timeout)? else {
            return Ok(None);
        };
        let opened = match self.crypto.open_packet(&buf[..len], Role::Client) {
            Ok(opened) => opened,
            Err(_) => return Ok(None),
        };
        if self.crypto.accept_counter(opened.header.counter).is_err() {
            return Ok(None);
        }
        match opened.body {
            VerifiedBody::Keepalive => {
                self.keepalive.on_reply(now);
                Ok(Some(ReceivedEvent::Keepalive))
            }
            VerifiedBody::Media {
                media_seq,
                stream_id,
                eos,
                opus_frame,
            } => {
                if stream_id == self.own_stream_id {
                    return Ok(None);
                }
                if !self.mixer.has_speaker(stream_id) && !self.mixer.add_speaker(stream_id)? {
                    return Ok(None);
                }
                let _ = self
                    .mixer
                    .push_packet(stream_id, media_seq, eos, &opus_frame);
                Ok(Some(ReceivedEvent::Media {
                    stream_id,
                    media_seq,
                    eos,
                }))
            }
        }
    }

    /// Mix one 20 ms output frame at 48 kHz.
    pub fn mix_tick(&mut self) -> [f32; FRAME_SAMPLES] {
        self.mixer.mix_tick()
    }

    /// Access the underlying transport (mainly for tests).
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keepalive_retries_until_first_reply_then_established_interval() {
        let mut state = KeepaliveState::new(KeepaliveConfig::default());
        let t0 = Instant::now();
        assert_eq!(state.poll(t0), KeepaliveAction::SendKeepalive);
        assert_eq!(state.poll(t0), KeepaliveAction::Wait);
        assert_eq!(
            state.poll(t0 + Duration::from_millis(249)),
            KeepaliveAction::Wait
        );
        assert_eq!(
            state.poll(t0 + Duration::from_millis(250)),
            KeepaliveAction::SendKeepalive
        );
        state.on_reply(t0 + Duration::from_millis(400));
        assert!(state.first_reply_received());
        assert_eq!(
            state.poll(t0 + Duration::from_millis(500)),
            KeepaliveAction::Wait
        );
        assert_eq!(
            state.poll(t0 + Duration::from_millis(5401)),
            KeepaliveAction::SendKeepalive
        );
    }

    #[test]
    fn keepalive_fails_after_established_reply_timeout() {
        let mut state = KeepaliveState::new(KeepaliveConfig {
            established_interval: Duration::from_secs(30),
            ..KeepaliveConfig::default()
        });
        let t0 = Instant::now();
        assert_eq!(state.poll(t0), KeepaliveAction::SendKeepalive);
        state.on_reply(t0 + Duration::from_secs(1));
        assert_eq!(
            state.poll(t0 + Duration::from_millis(15_999)),
            KeepaliveAction::Wait
        );
        assert_eq!(
            state.poll(t0 + Duration::from_secs(16)),
            KeepaliveAction::FailedEstablished
        );
        assert!(state.is_failed());
    }

    #[test]
    fn keepalive_fails_if_first_reply_never_arrives() {
        let mut state = KeepaliveState::new(KeepaliveConfig::default());
        let t0 = Instant::now();
        for i in 0..20 {
            let _ = state.poll(t0 + Duration::from_millis(i * 250));
        }
        assert_eq!(
            state.poll(t0 + Duration::from_secs(5)),
            KeepaliveAction::FailedFirstReply
        );
    }

    #[test]
    fn keepalive_first_timeout_wins_before_retry_at_exact_boundary() {
        let mut state = KeepaliveState::new(KeepaliveConfig {
            retry_interval: Duration::from_secs(10),
            ..KeepaliveConfig::default()
        });
        let t0 = Instant::now();
        assert_eq!(state.poll(t0), KeepaliveAction::SendKeepalive);
        assert_eq!(
            state.poll(t0 + Duration::from_secs(5)),
            KeepaliveAction::FailedFirstReply
        );
    }
}
