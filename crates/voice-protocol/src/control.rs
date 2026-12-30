//! Private backend <-> voice-server TCP control protocol (v1).
//!
//! Transport: private TCP, fixed 24-byte clear handshake exchanging random
//! prefixes, then length-prefixed ChaCha20-Poly1305 frames. The 128-hex-char
//! `VOICE_CONTROL_TOKEN` is split into independent client->server and
//! server->client 32-byte keys; each connection uses
//! `nonce = prefix(8) || counter_be_u32(4)` with a strict per-direction counter.

use std::fmt;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

use crate::{CryptoError, Role, SessionKeys, TAG_BYTES};

pub const CONTROL_PROTOCOL_VERSION: u8 = 1;
pub const CONTROL_MAGIC: [u8; 4] = *b"ROGC";
pub const CONTROL_HELLO_BYTES: usize = 24;
pub const CONTROL_RANDOM_BYTES: usize = 16;
pub const CONTROL_PREFIX_BYTES: usize = 8;
pub const CONTROL_HEADER_BYTES: usize = 10;
pub const CONTROL_LENGTH_BYTES: usize = 2;
pub const CONTROL_MAX_PLAINTEXT_BYTES: usize = 1024;
pub const CONTROL_MAX_BODY_BYTES: usize =
    CONTROL_HEADER_BYTES + CONTROL_MAX_PLAINTEXT_BYTES + TAG_BYTES;

pub const REGISTER_MESSAGE_BYTES: usize = 101;
pub const REGISTER_RESULT_BYTES: usize = 7;
pub const REVOKE_MESSAGE_BYTES: usize = 21;
pub const REVOKE_RESULT_BYTES: usize = 6;
pub const PING_MESSAGE_BYTES: usize = 9;

const MSG_REGISTER: u8 = 1;
const MSG_REGISTER_RESULT: u8 = 2;
const MSG_REVOKE: u8 = 3;
const MSG_REVOKE_RESULT: u8 = 4;
const MSG_PING: u8 = 5;
const MSG_PONG: u8 = 6;
const MSG_ERROR: u8 = 7;

/// Reason code for a rejected registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RegisterRejectReason {
    None = 0,
    DuplicateSessionId = 1,
    InvalidRegistration = 2,
    StreamIdInUse = 3,
    InternalError = 4,
}

impl RegisterRejectReason {
    fn from_u8(value: u8) -> Result<Self, CryptoError> {
        match value {
            0 => Ok(Self::None),
            1 => Ok(Self::DuplicateSessionId),
            2 => Ok(Self::InvalidRegistration),
            3 => Ok(Self::StreamIdInUse),
            4 => Ok(Self::InternalError),
            _ => Err(CryptoError::ControlMessageInvalid),
        }
    }
}

/// Control-channel application messages.
#[derive(Clone, PartialEq, Eq)]
pub enum ControlMessage {
    Register {
        request_id: u32,
        session_id: [u8; 16],
        stream_id: u64,
        user_id: u64,
        c2s_key: [u8; 32],
        s2c_key: [u8; 32],
    },
    RegisterResult {
        request_id: u32,
        accepted: bool,
        reason: RegisterRejectReason,
    },
    Revoke {
        request_id: u32,
        session_id: [u8; 16],
    },
    RevokeResult {
        request_id: u32,
        removed: bool,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
    },
    Error {
        code: u8,
    },
}

impl fmt::Debug for ControlMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Register {
                request_id,
                session_id: _,
                stream_id,
                user_id,
                ..
            } => f
                .debug_struct("Register")
                .field("request_id", request_id)
                .field("session_id", &"<redacted>")
                .field("stream_id", stream_id)
                .field("user_id", user_id)
                .field("keys", &"<redacted>")
                .finish(),
            Self::RegisterResult {
                request_id,
                accepted,
                reason,
            } => f
                .debug_struct("RegisterResult")
                .field("request_id", request_id)
                .field("accepted", accepted)
                .field("reason", reason)
                .finish(),
            Self::Revoke {
                request_id,
                session_id: _,
            } => f
                .debug_struct("Revoke")
                .field("request_id", request_id)
                .field("session_id", &"<redacted>")
                .finish(),
            Self::RevokeResult {
                request_id,
                removed,
            } => f
                .debug_struct("RevokeResult")
                .field("request_id", request_id)
                .field("removed", removed)
                .finish(),
            Self::Ping { nonce } => f.debug_struct("Ping").field("nonce", nonce).finish(),
            Self::Pong { nonce } => f.debug_struct("Pong").field("nonce", nonce).finish(),
            Self::Error { code } => f.debug_struct("Error").field("code", code).finish(),
        }
    }
}

/// Encode an application message into `out`; returns bytes written.
pub fn encode_control_message(
    message: &ControlMessage,
    out: &mut [u8],
) -> Result<usize, CryptoError> {
    let needed = message_encoded_len(message);
    if out.len() < needed {
        return Err(CryptoError::BufferTooSmall);
    }
    match message {
        ControlMessage::Register {
            request_id,
            session_id,
            stream_id,
            user_id,
            c2s_key,
            s2c_key,
        } => {
            out[0] = MSG_REGISTER;
            out[1..5].copy_from_slice(&request_id.to_be_bytes());
            out[5..21].copy_from_slice(session_id);
            out[21..29].copy_from_slice(&stream_id.to_be_bytes());
            out[29..37].copy_from_slice(&user_id.to_be_bytes());
            out[37..69].copy_from_slice(c2s_key);
            out[69..101].copy_from_slice(s2c_key);
        }
        ControlMessage::RegisterResult {
            request_id,
            accepted,
            reason,
        } => {
            out[0] = MSG_REGISTER_RESULT;
            out[1..5].copy_from_slice(&request_id.to_be_bytes());
            out[5] = u8::from(*accepted);
            out[6] = *reason as u8;
        }
        ControlMessage::Revoke {
            request_id,
            session_id,
        } => {
            out[0] = MSG_REVOKE;
            out[1..5].copy_from_slice(&request_id.to_be_bytes());
            out[5..21].copy_from_slice(session_id);
        }
        ControlMessage::RevokeResult {
            request_id,
            removed,
        } => {
            out[0] = MSG_REVOKE_RESULT;
            out[1..5].copy_from_slice(&request_id.to_be_bytes());
            out[5] = u8::from(*removed);
        }
        ControlMessage::Ping { nonce } => {
            out[0] = MSG_PING;
            out[1..9].copy_from_slice(&nonce.to_be_bytes());
        }
        ControlMessage::Pong { nonce } => {
            out[0] = MSG_PONG;
            out[1..9].copy_from_slice(&nonce.to_be_bytes());
        }
        ControlMessage::Error { code } => {
            out[0] = MSG_ERROR;
            out[1] = *code;
        }
    }
    Ok(needed)
}

pub fn message_encoded_len(message: &ControlMessage) -> usize {
    match message {
        ControlMessage::Register { .. } => REGISTER_MESSAGE_BYTES,
        ControlMessage::RegisterResult { .. } => REGISTER_RESULT_BYTES,
        ControlMessage::Revoke { .. } => REVOKE_MESSAGE_BYTES,
        ControlMessage::RevokeResult { .. } => REVOKE_RESULT_BYTES,
        ControlMessage::Ping { .. } | ControlMessage::Pong { .. } => PING_MESSAGE_BYTES,
        ControlMessage::Error { .. } => 2,
    }
}

/// Parse an application message; rejects non-canonical trailing bytes.
pub fn parse_control_message(bytes: &[u8]) -> Result<ControlMessage, CryptoError> {
    let Some(&tag) = bytes.first() else {
        return Err(CryptoError::ControlMessageInvalid);
    };
    match tag {
        MSG_REGISTER if bytes.len() == REGISTER_MESSAGE_BYTES => {
            let mut session_id = [0_u8; 16];
            session_id.copy_from_slice(&bytes[5..21]);
            let mut stream_bytes = [0_u8; 8];
            stream_bytes.copy_from_slice(&bytes[21..29]);
            let mut user_bytes = [0_u8; 8];
            user_bytes.copy_from_slice(&bytes[29..37]);
            let mut c2s_key = [0_u8; 32];
            let mut s2c_key = [0_u8; 32];
            c2s_key.copy_from_slice(&bytes[37..69]);
            s2c_key.copy_from_slice(&bytes[69..101]);
            Ok(ControlMessage::Register {
                request_id: read_u32(&bytes[1..5])?,
                session_id,
                stream_id: u64::from_be_bytes(stream_bytes),
                user_id: u64::from_be_bytes(user_bytes),
                c2s_key,
                s2c_key,
            })
        }
        MSG_REGISTER_RESULT if bytes.len() == REGISTER_RESULT_BYTES => {
            let accepted = read_bool(bytes[5])?;
            let reason = RegisterRejectReason::from_u8(bytes[6])?;
            Ok(ControlMessage::RegisterResult {
                request_id: read_u32(&bytes[1..5])?,
                accepted,
                reason,
            })
        }
        MSG_REVOKE if bytes.len() == REVOKE_MESSAGE_BYTES => {
            let mut session_id = [0_u8; 16];
            session_id.copy_from_slice(&bytes[5..21]);
            Ok(ControlMessage::Revoke {
                request_id: read_u32(&bytes[1..5])?,
                session_id,
            })
        }
        MSG_REVOKE_RESULT if bytes.len() == REVOKE_RESULT_BYTES => {
            Ok(ControlMessage::RevokeResult {
                request_id: read_u32(&bytes[1..5])?,
                removed: read_bool(bytes[5])?,
            })
        }
        MSG_PING if bytes.len() == PING_MESSAGE_BYTES => Ok(ControlMessage::Ping {
            nonce: read_u64(&bytes[1..9])?,
        }),
        MSG_PONG if bytes.len() == PING_MESSAGE_BYTES => Ok(ControlMessage::Pong {
            nonce: read_u64(&bytes[1..9])?,
        }),
        MSG_ERROR if bytes.len() == 2 => Ok(ControlMessage::Error { code: bytes[1] }),
        _ => Err(CryptoError::ControlMessageInvalid),
    }
}

fn read_bool(byte: u8) -> Result<bool, CryptoError> {
    match byte {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(CryptoError::ControlMessageInvalid),
    }
}

fn read_u32(bytes: &[u8]) -> Result<u32, CryptoError> {
    let bytes: [u8; 4] = bytes
        .try_into()
        .map_err(|_| CryptoError::ControlMessageInvalid)?;
    Ok(u32::from_be_bytes(bytes))
}

fn read_u64(bytes: &[u8]) -> Result<u64, CryptoError> {
    let bytes: [u8; 8] = bytes
        .try_into()
        .map_err(|_| CryptoError::ControlMessageInvalid)?;
    Ok(u64::from_be_bytes(bytes))
}

fn hello_random(hello: &[u8]) -> Result<[u8; CONTROL_RANDOM_BYTES], CryptoError> {
    if hello.len() != CONTROL_HELLO_BYTES {
        return Err(CryptoError::ControlHandshake);
    }
    if hello[0..4] != CONTROL_MAGIC
        || hello[4] != CONTROL_PROTOCOL_VERSION
        || hello[5..8] != [0, 0, 0]
    {
        return Err(CryptoError::ControlHandshake);
    }
    let mut random = [0_u8; CONTROL_RANDOM_BYTES];
    random.copy_from_slice(&hello[8..24]);
    Ok(random)
}

fn build_hello(random: [u8; CONTROL_RANDOM_BYTES]) -> [u8; CONTROL_HELLO_BYTES] {
    let mut out = [0_u8; CONTROL_HELLO_BYTES];
    out[0..4].copy_from_slice(&CONTROL_MAGIC);
    out[4] = CONTROL_PROTOCOL_VERSION;
    out[8..24].copy_from_slice(&random);
    out
}

/// Client/backend initiates: send 24-byte client hello (magic/version + 16 random bytes).
pub fn encode_client_hello() -> Result<[u8; CONTROL_HELLO_BYTES], CryptoError> {
    let mut random = [0_u8; CONTROL_RANDOM_BYTES];
    getrandom::fill(&mut random).map_err(|_| CryptoError::RandomSource)?;
    Ok(build_hello(random))
}

/// Voice server replies with 24-byte server hello after validating client hello.
pub fn encode_server_hello(client_hello: &[u8]) -> Result<[u8; CONTROL_HELLO_BYTES], CryptoError> {
    let _ = hello_random(client_hello)?;
    let mut random = [0_u8; CONTROL_RANDOM_BYTES];
    getrandom::fill(&mut random).map_err(|_| CryptoError::RandomSource)?;
    Ok(build_hello(random))
}

/// Derive per-connection nonce prefix from both handshake randoms.
pub fn connection_prefix(
    client_hello: &[u8],
    server_hello: &[u8],
) -> Result<[u8; CONTROL_PREFIX_BYTES], CryptoError> {
    let client = hello_random(client_hello)?;
    let server = hello_random(server_hello)?;
    let mut prefix = [0_u8; CONTROL_PREFIX_BYTES];
    for i in 0..CONTROL_PREFIX_BYTES {
        prefix[i] = client[i] ^ server[i];
    }
    Ok(prefix)
}

/// Symmetric control-channel AEAD framing state.
pub struct ControlCipher {
    send: ChaCha20Poly1305,
    recv: ChaCha20Poly1305,
    prefix: [u8; CONTROL_PREFIX_BYTES],
    send_counter: u32,
    send_exhausted: bool,
    recv_expected: u32,
    recv_exhausted: bool,
}

impl ControlCipher {
    pub fn new(role: Role, prefix: [u8; CONTROL_PREFIX_BYTES], keys: &SessionKeys) -> Self {
        let (send_key, recv_key) = match role {
            Role::Client => (&keys.c2s_key, &keys.s2c_key),
            Role::Server => (&keys.s2c_key, &keys.c2s_key),
        };
        Self {
            send: ChaCha20Poly1305::new(&Key::from(*send_key)),
            recv: ChaCha20Poly1305::new(&Key::from(*recv_key)),
            prefix,
            send_counter: 1,
            send_exhausted: false,
            recv_expected: 1,
            recv_exhausted: false,
        }
    }

    fn take_send_counter(&mut self) -> Result<u32, CryptoError> {
        if self.send_exhausted {
            return Err(CryptoError::CounterExhausted);
        }
        let counter = self.send_counter;
        if counter == u32::MAX {
            self.send_exhausted = true;
        } else {
            self.send_counter += 1;
        }
        Ok(counter)
    }

    fn nonce(prefix: [u8; CONTROL_PREFIX_BYTES], counter: u32) -> [u8; 12] {
        let mut nonce = [0_u8; 12];
        nonce[..CONTROL_PREFIX_BYTES].copy_from_slice(&prefix);
        nonce[CONTROL_PREFIX_BYTES..].copy_from_slice(&counter.to_be_bytes());
        nonce
    }

    /// Encrypt one control message, returning a complete TCP frame:
    /// `u16 body_len || 10-byte header || ciphertext || 16-byte tag`.
    pub fn encode_frame(&mut self, message: &ControlMessage) -> Result<Vec<u8>, CryptoError> {
        let mut plaintext = [0_u8; CONTROL_MAX_PLAINTEXT_BYTES];
        let plaintext_len = encode_control_message(message, &mut plaintext)?;
        if plaintext_len > u16::MAX as usize {
            return Err(CryptoError::ControlMessageTooLarge);
        }
        let counter = self.take_send_counter()?;
        let mut header = [0_u8; CONTROL_HEADER_BYTES];
        header[0] = CONTROL_PROTOCOL_VERSION;
        header[4..8].copy_from_slice(&counter.to_be_bytes());
        header[8..10].copy_from_slice(&(plaintext_len as u16).to_be_bytes());
        let nonce = Nonce::from(Self::nonce(self.prefix, counter));
        let ciphertext = self
            .send
            .encrypt(
                &nonce,
                Payload {
                    msg: &plaintext[..plaintext_len],
                    aad: &header,
                },
            )
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let body_len = CONTROL_HEADER_BYTES + ciphertext.len();
        if body_len > CONTROL_MAX_BODY_BYTES || body_len > u16::MAX as usize {
            return Err(CryptoError::ControlFrameTooLarge);
        }
        let mut out = Vec::with_capacity(CONTROL_LENGTH_BYTES + body_len);
        out.extend_from_slice(&(body_len as u16).to_be_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Decrypt and parse one complete control frame (including 2-byte length).
    pub fn decode_frame(&mut self, frame: &[u8]) -> Result<ControlMessage, CryptoError> {
        if frame.len() < CONTROL_LENGTH_BYTES + CONTROL_HEADER_BYTES + TAG_BYTES {
            return Err(CryptoError::ControlMessageInvalid);
        }
        let body_len = usize::from(u16::from_be_bytes([frame[0], frame[1]]));
        if frame.len() != CONTROL_LENGTH_BYTES + body_len {
            return Err(CryptoError::ControlMessageInvalid);
        }
        let body = &frame[CONTROL_LENGTH_BYTES..];
        if body.len() < CONTROL_HEADER_BYTES + TAG_BYTES || body.len() > CONTROL_MAX_BODY_BYTES {
            return Err(CryptoError::ControlFrameTooLarge);
        }
        let header = &body[..CONTROL_HEADER_BYTES];
        if header[0] != CONTROL_PROTOCOL_VERSION || header[1..4] != [0, 0, 0] {
            return Err(CryptoError::ControlHandshake);
        }
        let counter = read_u32(&header[4..8])?;
        let plaintext_len = usize::from(u16::from_be_bytes([header[8], header[9]]));
        if plaintext_len > CONTROL_MAX_PLAINTEXT_BYTES
            || body.len() != CONTROL_HEADER_BYTES + plaintext_len + TAG_BYTES
        {
            return Err(CryptoError::ControlMessageInvalid);
        }
        if self.recv_exhausted || counter != self.recv_expected {
            return Err(CryptoError::ControlSequence);
        }
        let nonce = Nonce::from(Self::nonce(self.prefix, counter));
        let plaintext = self
            .recv
            .decrypt(
                &nonce,
                Payload {
                    msg: &body[CONTROL_HEADER_BYTES..],
                    aad: header,
                },
            )
            .map_err(|_| CryptoError::AuthenticationFailed)?;
        let message = parse_control_message(&plaintext)?;
        if counter == u32::MAX {
            self.recv_exhausted = true;
        } else {
            self.recv_expected += 1;
        }
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> SessionKeys {
        let mut token = String::new();
        for i in 0..64 {
            token.push_str(&format!("{i:02x}"));
        }
        SessionKeys::from_control_token(&token).expect("token")
    }

    fn pair() -> (ControlCipher, ControlCipher) {
        let keys = keys();
        let ch = encode_client_hello().expect("client hello");
        let sh = encode_server_hello(&ch).expect("server hello");
        let prefix = connection_prefix(&ch, &sh).expect("prefix");
        (
            ControlCipher::new(Role::Client, prefix, &keys),
            ControlCipher::new(Role::Server, prefix, &keys),
        )
    }

    fn sample_register() -> ControlMessage {
        ControlMessage::Register {
            request_id: 7,
            session_id: [1_u8; 16],
            stream_id: 0x1122_3344_5566_7788,
            user_id: 42,
            c2s_key: [2_u8; 32],
            s2c_key: [3_u8; 32],
        }
    }

    #[test]
    fn handshake_validates_magic_version_and_derives_prefix() {
        let ch = encode_client_hello().expect("hello");
        let sh = encode_server_hello(&ch).expect("hello");
        let p1 = connection_prefix(&ch, &sh).expect("prefix");
        let p2 = connection_prefix(&ch, &sh).expect("prefix");
        assert_eq!(p1, p2);
        let mut bad = ch;
        bad[0] = b'X';
        assert_eq!(
            encode_server_hello(&bad).err(),
            Some(CryptoError::ControlHandshake)
        );
        bad = ch;
        bad[4] = 2;
        assert_eq!(
            encode_server_hello(&bad).err(),
            Some(CryptoError::ControlHandshake)
        );
        assert_eq!(
            connection_prefix(&ch, &ch[..23]).err(),
            Some(CryptoError::ControlHandshake)
        );
    }

    #[test]
    fn control_messages_roundtrip_all_variants() {
        let messages = [
            sample_register(),
            ControlMessage::RegisterResult {
                request_id: 7,
                accepted: true,
                reason: RegisterRejectReason::None,
            },
            ControlMessage::RegisterResult {
                request_id: 8,
                accepted: false,
                reason: RegisterRejectReason::DuplicateSessionId,
            },
            ControlMessage::Revoke {
                request_id: 9,
                session_id: [4_u8; 16],
            },
            ControlMessage::RevokeResult {
                request_id: 9,
                removed: true,
            },
            ControlMessage::Ping { nonce: 5 },
            ControlMessage::Pong { nonce: 5 },
            ControlMessage::Error { code: 3 },
        ];
        let mut buf = [0_u8; CONTROL_MAX_PLAINTEXT_BYTES];
        for msg in messages {
            let len = encode_control_message(&msg, &mut buf).expect("encode");
            let parsed = parse_control_message(&buf[..len]).expect("parse");
            assert_eq!(parsed, msg);
        }
        assert!(format!("{:?}", sample_register()).contains("<redacted>"));
        assert!(!format!("{:?}", sample_register()).contains("c2s_key"));
    }

    #[test]
    fn malformed_control_messages_are_rejected() {
        assert!(parse_control_message(&[]).is_err());
        assert!(parse_control_message(&[MSG_REGISTER]).is_err());
        assert!(parse_control_message(&[99_u8; PING_MESSAGE_BYTES]).is_err());
        let mut msg = [0_u8; PING_MESSAGE_BYTES];
        msg[0] = MSG_PING;
        let mut extra = Vec::from(msg);
        extra.push(0);
        assert!(parse_control_message(&extra).is_err());
        let mut bad_bool = [0_u8; REVOKE_RESULT_BYTES];
        bad_bool[0] = MSG_REVOKE_RESULT;
        bad_bool[5] = 2;
        assert_eq!(
            parse_control_message(&bad_bool),
            Err(CryptoError::ControlMessageInvalid)
        );
        let mut bad_reason = [0_u8; REGISTER_RESULT_BYTES];
        bad_reason[0] = MSG_REGISTER_RESULT;
        bad_reason[5] = 0;
        bad_reason[6] = 99;
        assert_eq!(
            parse_control_message(&bad_reason),
            Err(CryptoError::ControlMessageInvalid)
        );
    }

    #[test]
    fn frames_roundtrip_and_enforce_direction_counter_and_auth() {
        let (mut client, mut server) = pair();
        let msg = sample_register();
        let frame = client.encode_frame(&msg).expect("frame");
        assert_eq!(frame.len(), 2 + 10 + REGISTER_MESSAGE_BYTES + TAG_BYTES);
        let decoded = server.decode_frame(&frame).expect("decode");
        assert_eq!(decoded, msg);
        // Same frame replay is sequence rejected.
        assert_eq!(
            server.decode_frame(&frame).err(),
            Some(CryptoError::ControlSequence)
        );
        // Next frame uses counter 2 and works; server response uses its own key/counter.
        let ping = ControlMessage::Ping { nonce: 99 };
        let p2 = client.encode_frame(&ping).expect("p2");
        assert_eq!(p2[6..10], 2_u32.to_be_bytes());
        assert_eq!(server.decode_frame(&p2).expect("pong"), ping);
        let reply = server
            .encode_frame(&ControlMessage::Pong { nonce: 99 })
            .expect("reply");
        assert_eq!(
            client.decode_frame(&reply).expect("decode reply"),
            ControlMessage::Pong { nonce: 99 }
        );
        // Tampered tag fails auth.
        let mut tampered = client.encode_frame(&ping).expect("frame");
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert_eq!(
            server.decode_frame(&tampered).err(),
            Some(CryptoError::AuthenticationFailed)
        );
        // Wrong role key (client trying to decode own client->server frame).
        let mut client2_frames = client.encode_frame(&ping).expect("frame");
        client2_frames.truncate(client2_frames.len());
        let (mut client_side, _) = pair();
        assert!(client_side.decode_frame(&frame).is_err());
    }

    #[test]
    fn oversized_and_truncated_frames_are_rejected() {
        let (mut client, mut server) = pair();
        let frame = client
            .encode_frame(&ControlMessage::Ping { nonce: 1 })
            .expect("frame");
        assert_eq!(
            server.decode_frame(&frame[..frame.len() - 1]).err(),
            Some(CryptoError::ControlMessageInvalid)
        );
        let mut huge = vec![0_u8; CONTROL_MAX_BODY_BYTES + 3 + CONTROL_LENGTH_BYTES];
        let len = (CONTROL_MAX_BODY_BYTES + 3) as u16;
        huge[0..2].copy_from_slice(&len.to_be_bytes());
        assert!(server.decode_frame(&huge).is_err());
        let mut too_small = vec![0_u8; 2 + 10 + 16];
        too_small[0..2].copy_from_slice(&(26_u16).to_be_bytes());
        assert!(server.decode_frame(&too_small).is_err());
    }
}
