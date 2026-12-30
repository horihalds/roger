//! Voice UDP forwarder with private authenticated control channel (M2).
//!
//! The server decrypts each authenticated media packet, injects the sender's
//! server-assigned stream ID, and re-encrypts independently for every other
//! active session. It never decodes, mixes, or records audio.

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use voice_protocol::control::{
    CONTROL_HEADER_BYTES, CONTROL_HELLO_BYTES, CONTROL_LENGTH_BYTES, CONTROL_MAX_BODY_BYTES,
    ControlCipher, ControlMessage, RegisterRejectReason, connection_prefix, encode_server_hello,
};
use voice_protocol::crypto::{SessionCrypto, SessionKeys, VerifiedBody};
use voice_protocol::{
    ABSOLUTE_PACKET_CEILING, Role, TAG_BYTES, TokenBucket, TokenBucketConfig, validate_wire_packet,
};

pub const DEFAULT_SESSION_IDLE_MS: u64 = 30_000;
pub const DEFAULT_CONTROL_TIMEOUT_MS: u64 = 10_000;
pub const DEFAULT_RATE_LIMIT_PPS: u32 = 60;
pub const DEFAULT_RATE_LIMIT_BURST: u32 = 60;
const MAX_HANDSHAKE_CONNECTIONS: usize = 8;
const THREAD_POLL: Duration = Duration::from_millis(200);

/// Server configuration.
pub struct ServerConfig {
    pub udp_bind: SocketAddr,
    pub control_bind: SocketAddr,
    pub control_keys: SessionKeys,
    pub session_idle_timeout: Duration,
    pub control_timeout: Duration,
    pub rate_limit: TokenBucketConfig,
}

impl ServerConfig {
    pub fn new(
        udp_bind: SocketAddr,
        control_bind: SocketAddr,
        control_token: &str,
    ) -> Result<Self, ServerError> {
        let control_keys = SessionKeys::from_control_token(control_token).map_err(|_| {
            ServerError::Configuration(
                "VOICE_CONTROL_TOKEN must be 128 hex characters (64 random bytes)".to_owned(),
            )
        })?;
        Ok(Self {
            udp_bind,
            control_bind,
            control_keys,
            session_idle_timeout: Duration::from_millis(DEFAULT_SESSION_IDLE_MS),
            control_timeout: Duration::from_millis(DEFAULT_CONTROL_TIMEOUT_MS),
            rate_limit: TokenBucketConfig::default(),
        })
    }
}

/// Bound addresses for tests and callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerAddrs {
    pub udp: SocketAddr,
    pub control: SocketAddr,
}

#[derive(Debug)]
pub enum ServerError {
    Io(io::Error),
    Configuration(String),
    Thread(String),
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "server I/O error: {err}"),
            Self::Configuration(msg) => write!(f, "server configuration error: {msg}"),
            Self::Thread(msg) => write!(f, "server thread error: {msg}"),
        }
    }
}

impl std::error::Error for ServerError {}

impl From<io::Error> for ServerError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

struct Session {
    stream_id: u64,
    #[allow(dead_code)]
    user_id: u64,
    crypto: SessionCrypto,
    rate: TokenBucket,
    addr: Option<SocketAddr>,
    newest_counter: u64,
    last_authenticated: Instant,
}

struct ServerState {
    sessions: HashMap<[u8; 16], Session>,
    control_generation: u64,
    control_active: bool,
    control_last_valid: Option<Instant>,
    clock_epoch: Instant,
}

struct Outbound {
    addr: SocketAddr,
    bytes: Vec<u8>,
}

/// Running voice server; call [`VoiceServer::stop`] or drop to shut down.
pub struct VoiceServer {
    stop: Arc<AtomicBool>,
    addrs: ServerAddrs,
    udp_thread: Option<JoinHandle<()>>,
    control_thread: Option<JoinHandle<()>>,
    janitor_thread: Option<JoinHandle<()>>,
    handlers: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl VoiceServer {
    pub fn start(config: ServerConfig) -> Result<Self, ServerError> {
        if config.session_idle_timeout.is_zero() {
            return Err(ServerError::Configuration(
                "session idle timeout must be greater than zero".to_owned(),
            ));
        }
        if config.control_timeout.is_zero() {
            return Err(ServerError::Configuration(
                "control timeout must be greater than zero".to_owned(),
            ));
        }
        if config.rate_limit.packets_per_second == 0 || config.rate_limit.burst_packets == 0 {
            return Err(ServerError::Configuration(
                "rate limit rate and burst must be greater than zero".to_owned(),
            ));
        }
        let ServerConfig {
            udp_bind,
            control_bind,
            control_keys,
            session_idle_timeout,
            control_timeout,
            rate_limit,
        } = config;
        let control_keys = Arc::new(control_keys);
        let stop = Arc::new(AtomicBool::new(false));
        let socket = UdpSocket::bind(udp_bind)?;
        socket.set_read_timeout(Some(THREAD_POLL))?;
        let udp_addr = socket.local_addr()?;
        let listener = TcpListener::bind(control_bind)?;
        listener.set_nonblocking(true)?;
        let control_addr = listener.local_addr()?;
        let state = Arc::new(Mutex::new(ServerState {
            sessions: HashMap::new(),
            control_generation: 0,
            control_active: false,
            control_last_valid: None,
            clock_epoch: Instant::now(),
        }));
        let handlers = Arc::new(Mutex::new(Vec::new()));

        let udp_thread = {
            let stop = Arc::clone(&stop);
            let state = Arc::clone(&state);
            thread::Builder::new()
                .name("voice-udp".to_owned())
                .spawn(move || run_udp_loop(socket, state, stop))
                .map_err(|err| ServerError::Thread(err.to_string()))?
        };

        let control_thread = {
            let stop = Arc::clone(&stop);
            let state = Arc::clone(&state);
            let keys = Arc::clone(&control_keys);
            let handlers = Arc::clone(&handlers);
            thread::Builder::new()
                .name("voice-control".to_owned())
                .spawn(move || {
                    listeners::run_control_loop(
                        listener,
                        listeners::HandlerContext {
                            state,
                            keys,
                            handler_threads: handlers,
                            stop,
                            rate_limit,
                        },
                    )
                })
                .map_err(|err| ServerError::Thread(err.to_string()))?
        };

        let janitor_thread = {
            let stop = Arc::clone(&stop);
            let state = Arc::clone(&state);
            thread::Builder::new()
                .name("voice-janitor".to_owned())
                .spawn(move || run_janitor(state, stop, session_idle_timeout, control_timeout))
                .map_err(|err| ServerError::Thread(err.to_string()))?
        };

        Ok(Self {
            stop,
            addrs: ServerAddrs {
                udp: udp_addr,
                control: control_addr,
            },
            udp_thread: Some(udp_thread),
            control_thread: Some(control_thread),
            janitor_thread: Some(janitor_thread),
            handlers,
        })
    }

    pub fn addrs(&self) -> ServerAddrs {
        self.addrs
    }

    pub fn stop(mut self) -> Result<(), ServerError> {
        self.shutdown();
        Ok(())
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.control_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.janitor_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.udp_thread.take() {
            let _ = handle.join();
        }
        let handles: Vec<JoinHandle<()>> = match self.handlers.lock() {
            Ok(mut guard) => guard.drain(..).collect(),
            Err(poisoned) => poisoned.into_inner().drain(..).collect(),
        };
        for handle in handles {
            let _ = handle.join();
        }
    }
}

impl Drop for VoiceServer {
    fn drop(&mut self) {
        if !self.stop.load(Ordering::SeqCst) {
            self.shutdown();
        }
    }
}

mod listeners {
    use super::*;

    pub(super) struct HandlerContext {
        pub state: Arc<Mutex<ServerState>>,
        pub keys: Arc<SessionKeys>,
        pub handler_threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
        pub stop: Arc<AtomicBool>,
        pub rate_limit: TokenBucketConfig,
    }

    pub(super) fn run_control_loop(listener: TcpListener, ctx: HandlerContext) {
        let pending = Arc::new(AtomicUsize::new(0));
        while !ctx.stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _peer)) => {
                    if pending.fetch_add(1, Ordering::SeqCst) >= MAX_HANDSHAKE_CONNECTIONS {
                        pending.fetch_sub(1, Ordering::SeqCst);
                        drop(stream);
                        continue;
                    }
                    let state = Arc::clone(&ctx.state);
                    let keys = Arc::clone(&ctx.keys);
                    let stop = Arc::clone(&ctx.stop);
                    let pending_guard = PendingGuard(Arc::clone(&pending));
                    let rate_limit = ctx.rate_limit;
                    let spawned = thread::Builder::new()
                        .name("voice-control-conn".to_owned())
                        .spawn(move || {
                            let _guard = pending_guard;
                            let _ =
                                handle_control_connection(stream, state, keys, stop, rate_limit);
                        });
                    if let Ok(handle) = spawned
                        && let Ok(mut threads) = ctx.handler_threads.lock()
                    {
                        threads.retain(|h| !h.is_finished());
                        threads.push(handle);
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => thread::sleep(Duration::from_millis(50)),
            }
        }
        // Allow spawned connection threads to observe stop.
    }

    struct PendingGuard(Arc<AtomicUsize>);
    impl Drop for PendingGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_control_connection(
    mut stream: TcpStream,
    state: Arc<Mutex<ServerState>>,
    keys: Arc<SessionKeys>,
    stop: Arc<AtomicBool>,
    rate_limit: TokenBucketConfig,
) -> io::Result<()> {
    stream.set_read_timeout(Some(THREAD_POLL))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let handshake_start = Instant::now();
    let handshake_deadline = Duration::from_secs(5);
    let handshake_valid = || handshake_start.elapsed() < handshake_deadline;
    let mut client_hello = [0_u8; CONTROL_HELLO_BYTES];
    if !read_exact_retry(&mut stream, &mut client_hello, &stop, handshake_valid)? {
        return Ok(());
    }
    let server_hello = match encode_server_hello(&client_hello) {
        Ok(hello) => hello,
        Err(_) => return Ok(()),
    };
    if !write_all_retry(&mut stream, &server_hello, &stop, handshake_valid)? {
        return Ok(());
    }
    let prefix = match connection_prefix(&client_hello, &server_hello) {
        Ok(prefix) => prefix,
        Err(_) => return Ok(()),
    };
    let mut cipher = ControlCipher::new(Role::Server, prefix, &keys);
    let mut generation: Option<u64> = None;

    loop {
        if stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Some(generation_id) = generation
            && !control_generation_active(&state, generation_id)
        {
            return Ok(());
        }
        let mut len_bytes = [0_u8; CONTROL_LENGTH_BYTES];
        if !read_exact_retry(&mut stream, &mut len_bytes, &stop, || {
            generation.is_none_or(|generation_id| control_generation_active(&state, generation_id))
        })? {
            return Ok(());
        }
        let body_len = usize::from(u16::from_be_bytes(len_bytes));
        if !(CONTROL_HEADER_BYTES + TAG_BYTES..=CONTROL_MAX_BODY_BYTES).contains(&body_len) {
            return Ok(());
        }
        let mut frame = vec![0_u8; CONTROL_LENGTH_BYTES + body_len];
        frame[..CONTROL_LENGTH_BYTES].copy_from_slice(&len_bytes);
        if !read_exact_retry(
            &mut stream,
            &mut frame[CONTROL_LENGTH_BYTES..],
            &stop,
            || true,
        )? {
            return Ok(());
        }
        let message = match cipher.decode_frame(&frame) {
            Ok(message) => message,
            Err(_) => return Ok(()),
        };
        let now = Instant::now();
        if generation.is_none() {
            // First authenticated control frame promotes this connection and
            // invalidates all prior control state/sessions.
            let generation_id = {
                let mut guard = lock_state(&state);
                guard.control_generation = guard.control_generation.wrapping_add(1);
                guard.sessions.clear();
                guard.control_active = true;
                guard.control_last_valid = Some(now);
                guard.control_generation
            };
            generation = Some(generation_id);
        } else {
            let mut guard = lock_state(&state);
            guard.control_last_valid = Some(now);
        }
        if let Some(response) = process_control_message(&state, message, rate_limit, now) {
            let encoded = match cipher.encode_frame(&response) {
                Ok(frame) => frame,
                Err(_) => return Ok(()),
            };
            if !write_all_retry(&mut stream, &encoded, &stop, || true)? {
                return Ok(());
            }
        }
    }
}

fn lock_state(state: &Arc<Mutex<ServerState>>) -> std::sync::MutexGuard<'_, ServerState> {
    match state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn control_generation_active(state: &Arc<Mutex<ServerState>>, generation: u64) -> bool {
    let guard = lock_state(state);
    guard.control_active && guard.control_generation == generation
}

fn process_control_message(
    state: &Arc<Mutex<ServerState>>,
    message: ControlMessage,
    rate_limit: TokenBucketConfig,
    now: Instant,
) -> Option<ControlMessage> {
    match message {
        ControlMessage::Register {
            request_id,
            session_id,
            stream_id,
            user_id,
            c2s_key,
            s2c_key,
        } => {
            let accepted = {
                let mut guard = lock_state(state);
                if guard.sessions.contains_key(&session_id) {
                    Err(RegisterRejectReason::DuplicateSessionId)
                } else if stream_id == 0
                    || session_id == [0_u8; 16]
                    || c2s_key == [0_u8; 32]
                    || s2c_key == [0_u8; 32]
                {
                    Err(RegisterRejectReason::InvalidRegistration)
                } else if guard.sessions.values().any(|s| s.stream_id == stream_id) {
                    Err(RegisterRejectReason::StreamIdInUse)
                } else {
                    let keys = SessionKeys { c2s_key, s2c_key };
                    let crypto = SessionCrypto::new(Role::Server, session_id, &keys);
                    let rate = match TokenBucket::new(rate_limit) {
                        Ok(rate) => rate,
                        Err(_) => {
                            return Some(ControlMessage::RegisterResult {
                                request_id,
                                accepted: false,
                                reason: RegisterRejectReason::InternalError,
                            });
                        }
                    };
                    guard.sessions.insert(
                        session_id,
                        Session {
                            stream_id,
                            user_id,
                            crypto,
                            rate,
                            addr: None,
                            newest_counter: 0,
                            last_authenticated: now,
                        },
                    );
                    Ok(())
                }
            };
            Some(match accepted {
                Ok(()) => ControlMessage::RegisterResult {
                    request_id,
                    accepted: true,
                    reason: RegisterRejectReason::None,
                },
                Err(reason) => ControlMessage::RegisterResult {
                    request_id,
                    accepted: false,
                    reason,
                },
            })
        }
        ControlMessage::Revoke {
            request_id,
            session_id,
        } => {
            let removed = lock_state(state).sessions.remove(&session_id).is_some();
            Some(ControlMessage::RevokeResult {
                request_id,
                removed,
            })
        }
        ControlMessage::Ping { nonce } => Some(ControlMessage::Pong { nonce }),
        ControlMessage::Pong { .. } => None,
        ControlMessage::RegisterResult { .. }
        | ControlMessage::RevokeResult { .. }
        | ControlMessage::Error { .. } => None,
    }
}

fn read_exact_retry<F: Fn() -> bool>(
    stream: &mut TcpStream,
    mut buf: &mut [u8],
    stop: &Arc<AtomicBool>,
    still_valid: F,
) -> io::Result<bool> {
    while !buf.is_empty() {
        if stop.load(Ordering::SeqCst) || !still_valid() {
            return Ok(false);
        }
        match stream.read(buf) {
            Ok(0) => return Ok(false),
            Ok(n) => buf = &mut buf[n..],
            Err(err)
                if err.kind() == io::ErrorKind::WouldBlock
                    || err.kind() == io::ErrorKind::TimedOut
                    || err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

fn write_all_retry<F: Fn() -> bool>(
    stream: &mut TcpStream,
    mut buf: &[u8],
    stop: &Arc<AtomicBool>,
    still_valid: F,
) -> io::Result<bool> {
    while !buf.is_empty() {
        if stop.load(Ordering::SeqCst) || !still_valid() {
            return Ok(false);
        }
        match stream.write(buf) {
            Ok(0) => return Ok(false),
            Ok(n) => buf = &buf[n..],
            Err(err)
                if err.kind() == io::ErrorKind::WouldBlock
                    || err.kind() == io::ErrorKind::TimedOut
                    || err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

fn run_janitor(
    state: Arc<Mutex<ServerState>>,
    stop: Arc<AtomicBool>,
    session_idle_timeout: Duration,
    control_timeout: Duration,
) {
    while !stop.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
        let now = Instant::now();
        let mut guard = lock_state(&state);
        if guard.control_active {
            let expired = guard
                .control_last_valid
                .is_some_and(|last| now.duration_since(last) >= control_timeout);
            if expired {
                guard.sessions.clear();
                guard.control_active = false;
                guard.control_generation = guard.control_generation.wrapping_add(1);
                guard.control_last_valid = None;
            }
        }
        guard.sessions.retain(|_, session| {
            now.duration_since(session.last_authenticated) < session_idle_timeout
        });
    }
}

fn run_udp_loop(socket: UdpSocket, state: Arc<Mutex<ServerState>>, stop: Arc<AtomicBool>) {
    let mut buf = vec![0_u8; ABSOLUTE_PACKET_CEILING];
    while !stop.load(Ordering::SeqCst) {
        match socket.recv_from(&mut buf) {
            Ok((len, src)) => {
                let now = Instant::now();
                let outbound = {
                    let mut guard = lock_state(&state);
                    handle_udp_packet(&mut guard, &buf[..len], src, now)
                };
                for packet in outbound {
                    let _ = socket.send_to(&packet.bytes, packet.addr);
                }
            }
            Err(err)
                if err.kind() == io::ErrorKind::WouldBlock
                    || err.kind() == io::ErrorKind::TimedOut
                    || err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => {}
        }
    }
}

fn handle_udp_packet(
    state: &mut ServerState,
    packet: &[u8],
    src: SocketAddr,
    now: Instant,
) -> Vec<Outbound> {
    if !state.control_active {
        return Vec::new();
    }
    let header = match validate_wire_packet(packet, Role::Server) {
        Ok(header) => header,
        Err(_) => return Vec::new(),
    };
    let session_id = header.session_id;
    let Some(session) = state.sessions.get_mut(&session_id) else {
        return Vec::new();
    };
    // Replay precondition is checked before decryption; rate limit and replay
    // commit happen after authentication/payload validation.
    let verified = match session.crypto.open_packet(packet, Role::Server) {
        Ok(verified) => verified,
        Err(_) => return Vec::new(),
    };
    let now_mono = now.duration_since(state.clock_epoch);
    if !session.rate.allow(now_mono) {
        return Vec::new();
    }
    if session
        .crypto
        .accept_counter(verified.header.counter)
        .is_err()
    {
        return Vec::new();
    }
    session.last_authenticated = now;
    if verified.header.counter > session.newest_counter {
        session.newest_counter = verified.header.counter;
        session.addr = Some(src);
    }

    match verified.body {
        VerifiedBody::Keepalive => match session.crypto.encrypt_keepalive() {
            Ok(bytes) => vec![Outbound { addr: src, bytes }],
            Err(_) => Vec::new(),
        },
        VerifiedBody::Media {
            media_seq,
            stream_id: _,
            eos,
            opus_frame,
        } => {
            let sender_stream_id = session.stream_id;
            let mut out = Vec::new();
            for (id, recipient) in state.sessions.iter_mut() {
                if *id == session_id {
                    continue;
                }
                let Some(addr) = recipient.addr else {
                    continue;
                };
                if let Ok(bytes) =
                    recipient
                        .crypto
                        .encrypt_media(media_seq, sender_stream_id, eos, &opus_frame)
                {
                    out.push(Outbound { addr, bytes });
                }
            }
            out
        }
    }
}

/// Parse a UDP port value usable in `VOICE_PORT` / `VOICE_CONTROL_PORT`.
pub fn parse_port(raw: Option<String>, name: &str, default: u16) -> Result<u16, ServerError> {
    let value = raw.unwrap_or_else(|| default.to_string());
    value
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .ok_or_else(|| ServerError::Configuration(format!("invalid {name}: {value:?}")))
}

/// Parse optional positive millisecond duration environment setting.
pub fn parse_duration_ms(
    raw: Option<String>,
    name: &str,
    default_ms: u64,
) -> Result<Duration, ServerError> {
    match raw {
        None => Ok(Duration::from_millis(default_ms)),
        Some(value) => value
            .parse::<u64>()
            .ok()
            .filter(|ms| *ms > 0)
            .map(Duration::from_millis)
            .ok_or_else(|| ServerError::Configuration(format!("invalid {name}: {value:?}"))),
    }
}

/// Parse optional positive u32 setting.
pub fn parse_positive_u32(
    raw: Option<String>,
    name: &str,
    default: u32,
) -> Result<u32, ServerError> {
    match raw {
        None => Ok(default),
        Some(value) => value
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| ServerError::Configuration(format!("invalid {name}: {value:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_and_setting_parsers_validate() {
        assert_eq!(parse_port(None, "PORT", 40000).expect("default"), 40000);
        assert_eq!(
            parse_port(Some("1234".into()), "PORT", 1).expect("port"),
            1234
        );
        assert!(parse_port(Some("0".into()), "PORT", 1).is_err());
        assert!(parse_port(Some("abc".into()), "PORT", 1).is_err());
        assert_eq!(
            parse_duration_ms(None, "MS", 1000).expect("default"),
            Duration::from_millis(1000)
        );
        assert!(parse_duration_ms(Some("0".into()), "MS", 1000).is_err());
        assert_eq!(
            parse_positive_u32(Some("60".into()), "PPS", 1).expect("pps"),
            60
        );
        assert!(parse_positive_u32(Some("0".into()), "PPS", 1).is_err());
    }
}
