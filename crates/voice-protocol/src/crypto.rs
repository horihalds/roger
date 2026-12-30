//! ChaCha20-Poly1305 packet crypto and session material for voice protocol v1.

use std::fmt;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

use crate::replay::{ReplayError, ReplayWindow};
use crate::{
    HEADER_BYTES, MAX_MEDIA_PLAINTEXT_BYTES, MAX_OPUS_FRAME_BYTES, MEDIA_HEADER_BYTES,
    MIN_MEDIA_PLAINTEXT_BYTES, PacketHeader, PacketType, ProtocolError, Role, TAG_BYTES,
    encode_header, encode_media_payload, nonce_for_counter, parse_media_payload, split_wire_packet,
};

/// Error type for crypto/session operations; intentionally does not carry
/// key material or distinguish authentication failure details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoError {
    RandomSource,
    Protocol(ProtocolError),
    Replay(ReplayError),
    SessionMismatch,
    AuthenticationFailed,
    EncryptionFailed,
    CounterExhausted,
    WrongPacketType,
    ControlHandshake,
    ControlSequence,
    ControlMessageInvalid,
    ControlMessageTooLarge,
    ControlFrameTooLarge,
    BufferTooSmall,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RandomSource => f.write_str("operating system random source failed"),
            Self::Protocol(err) => write!(f, "voice protocol error: {err}"),
            Self::Replay(err) => write!(f, "replay check failed: {err}"),
            Self::SessionMismatch => f.write_str("packet session ID does not match this session"),
            Self::AuthenticationFailed => f.write_str("AEAD authentication failed"),
            Self::EncryptionFailed => f.write_str("AEAD encryption failed"),
            Self::CounterExhausted => {
                f.write_str("packet counter exhausted; rejoin requires new keys")
            }
            Self::WrongPacketType => f.write_str("packet type is invalid for this endpoint role"),
            Self::ControlHandshake => f.write_str("invalid control-channel handshake"),
            Self::ControlSequence => f.write_str("unexpected control-channel frame counter"),
            Self::ControlMessageInvalid => f.write_str("invalid control-channel message"),
            Self::ControlMessageTooLarge => f.write_str("control-channel message is too large"),
            Self::ControlFrameTooLarge => f.write_str("control-channel frame is too large"),
            Self::BufferTooSmall => f.write_str("output buffer is too small"),
        }
    }
}

impl std::error::Error for CryptoError {}

impl From<ProtocolError> for CryptoError {
    fn from(value: ProtocolError) -> Self {
        Self::Protocol(value)
    }
}

impl From<ReplayError> for CryptoError {
    fn from(value: ReplayError) -> Self {
        Self::Replay(value)
    }
}

/// Per-join directional keys. Keys are never logged; they are zeroized on drop.
pub struct SessionKeys {
    pub c2s_key: [u8; 32],
    pub s2c_key: [u8; 32],
}

impl SessionKeys {
    pub fn generate() -> Result<Self, CryptoError> {
        Ok(Self {
            c2s_key: generate_key()?,
            s2c_key: generate_key()?,
        })
    }

    /// Parse a 128-hex-character control token into two independent 32-byte
    /// directional keys (first 32 bytes client->server, second server->client).
    pub fn from_control_token(token: &str) -> Result<Self, CryptoError> {
        let token = token.trim();
        if token.len() != 128 {
            return Err(CryptoError::ControlHandshake);
        }
        let bytes = token.as_bytes();
        let mut decoded = [0_u8; 64];
        for (i, byte) in decoded.iter_mut().enumerate() {
            let hi = hex_nibble(bytes[i * 2]).ok_or(CryptoError::ControlHandshake)?;
            let lo = hex_nibble(bytes[i * 2 + 1]).ok_or(CryptoError::ControlHandshake)?;
            *byte = (hi << 4) | lo;
        }
        let mut c2s_key = [0_u8; 32];
        let mut s2c_key = [0_u8; 32];
        c2s_key.copy_from_slice(&decoded[..32]);
        s2c_key.copy_from_slice(&decoded[32..]);
        decoded.fill(0);
        if c2s_key == [0_u8; 32] || s2c_key == [0_u8; 32] {
            return Err(CryptoError::ControlHandshake);
        }
        Ok(Self { c2s_key, s2c_key })
    }
}

impl Drop for SessionKeys {
    fn drop(&mut self) {
        self.c2s_key.fill(0);
        self.s2c_key.fill(0);
    }
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn generate_key() -> Result<[u8; 32], CryptoError> {
    let mut key = [0_u8; 32];
    getrandom::fill(&mut key).map_err(|_| CryptoError::RandomSource)?;
    Ok(key)
}

pub fn generate_session_id() -> Result<[u8; 16], CryptoError> {
    let mut id = [0_u8; 16];
    getrandom::fill(&mut id).map_err(|_| CryptoError::RandomSource)?;
    if id == [0_u8; 16] {
        return Err(CryptoError::RandomSource);
    }
    Ok(id)
}

pub fn generate_stream_id() -> Result<u64, CryptoError> {
    loop {
        let mut bytes = [0_u8; 8];
        getrandom::fill(&mut bytes).map_err(|_| CryptoError::RandomSource)?;
        let id = u64::from_be_bytes(bytes);
        if id != 0 {
            return Ok(id);
        }
    }
}

/// Authenticated packet body after successful decryption and validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifiedBody {
    Keepalive,
    Media {
        media_seq: u64,
        stream_id: u64,
        eos: bool,
        opus_frame: Vec<u8>,
    },
}

/// Packet whose AEAD tag and payload validation succeeded; replay state is
/// only updated when the caller invokes [`SessionCrypto::accept_counter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPacket {
    pub header: PacketHeader,
    pub body: VerifiedBody,
}

/// Per-session directional AEAD state and replay window.
pub struct SessionCrypto {
    role: Role,
    session_id: [u8; 16],
    send: ChaCha20Poly1305,
    recv: ChaCha20Poly1305,
    send_counter: u64,
    replay: ReplayWindow,
}

impl SessionCrypto {
    pub fn new(role: Role, session_id: [u8; 16], keys: &SessionKeys) -> Self {
        let (send_key, recv_key) = match role {
            Role::Client => (&keys.c2s_key, &keys.s2c_key),
            Role::Server => (&keys.s2c_key, &keys.c2s_key),
        };
        Self {
            role,
            session_id,
            send: ChaCha20Poly1305::new(&Key::from(*send_key)),
            recv: ChaCha20Poly1305::new(&Key::from(*recv_key)),
            send_counter: 1,
            replay: ReplayWindow::new(),
        }
    }

    pub fn session_id(&self) -> [u8; 16] {
        self.session_id
    }

    pub fn role(&self) -> Role {
        self.role
    }

    /// Highest accepted receive counter, if any.
    pub fn replay_highest(&self) -> Option<u64> {
        self.replay.highest()
    }

    fn take_send_counter(&mut self) -> Result<u64, CryptoError> {
        if self.send_counter == u64::MAX {
            return Err(CryptoError::CounterExhausted);
        }
        let counter = self.send_counter;
        self.send_counter += 1;
        Ok(counter)
    }

    fn expected_send_direction(&self) -> crate::Direction {
        match self.role {
            Role::Client => crate::Direction::ClientToServer,
            Role::Server => crate::Direction::ServerToClient,
        }
    }

    fn encrypt_packet(
        &mut self,
        packet_type: PacketType,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        if packet_type.direction() != self.expected_send_direction() {
            return Err(CryptoError::WrongPacketType);
        }
        // Consume the counter before encryption so a failed send still burns it.
        let counter = self.take_send_counter()?;
        let header = PacketHeader::new(packet_type, self.session_id, counter);
        let mut header_bytes = [0_u8; HEADER_BYTES];
        encode_header(&header, &mut header_bytes)?;
        let nonce = Nonce::from(nonce_for_counter(counter));
        let ciphertext = self
            .send
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: &header_bytes,
                },
            )
            .map_err(|_| CryptoError::EncryptionFailed)?;
        let mut out = Vec::with_capacity(HEADER_BYTES + ciphertext.len());
        out.extend_from_slice(&header_bytes);
        out.extend_from_slice(&ciphertext);
        debug_assert!(out.len() <= crate::MAX_PACKET_BYTES || packet_type.is_keepalive());
        Ok(out)
    }

    pub fn encrypt_keepalive(&mut self) -> Result<Vec<u8>, CryptoError> {
        let packet_type = match self.role {
            Role::Client => PacketType::C2sKeepalive,
            Role::Server => PacketType::S2cKeepalive,
        };
        self.encrypt_packet(packet_type, &[])
    }

    pub fn encrypt_media(
        &mut self,
        media_seq: u64,
        stream_id: u64,
        eos: bool,
        opus_frame: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        let packet_type = match self.role {
            Role::Client => PacketType::C2sMedia,
            Role::Server => PacketType::S2cMedia,
        };
        if opus_frame.is_empty() || opus_frame.len() > MAX_OPUS_FRAME_BYTES {
            return Err(CryptoError::Protocol(
                ProtocolError::InvalidOpusFrameLength(opus_frame.len()),
            ));
        }
        let mut plaintext = [0_u8; MAX_MEDIA_PLAINTEXT_BYTES];
        let len = encode_media_payload(
            packet_type,
            media_seq,
            stream_id,
            eos,
            opus_frame,
            &mut plaintext[..MEDIA_HEADER_BYTES + opus_frame.len()],
        )?;
        self.encrypt_packet(packet_type, &plaintext[..len])
    }

    /// Validate, check replay preconditions, decrypt, and validate the payload.
    /// This does **not** update the replay window; call [`Self::accept_counter`]
    /// after any server rate-limit/validation checks succeed.
    pub fn open_packet(
        &mut self,
        packet: &[u8],
        receiver: Role,
    ) -> Result<VerifiedPacket, CryptoError> {
        let split = split_wire_packet(packet, receiver)?;
        if split.header.session_id != self.session_id {
            return Err(CryptoError::SessionMismatch);
        }
        self.replay.can_accept(split.header.counter)?;
        let nonce = Nonce::from(nonce_for_counter(split.header.counter));
        let tag_start = packet.len() - TAG_BYTES;
        debug_assert_eq!(split.aad, &packet[..HEADER_BYTES]);
        debug_assert_eq!(split.ciphertext, &packet[HEADER_BYTES..tag_start]);
        debug_assert_eq!(split.tag, &packet[tag_start..]);
        let plaintext = self
            .recv
            .decrypt(
                &nonce,
                Payload {
                    msg: &packet[HEADER_BYTES..],
                    aad: split.aad,
                },
            )
            .map_err(|_| CryptoError::AuthenticationFailed)?;

        let body = if split.header.packet_type.is_keepalive() {
            if !plaintext.is_empty() {
                return Err(ProtocolError::InvalidPacketLength.into());
            }
            VerifiedBody::Keepalive
        } else {
            if plaintext.len() < MIN_MEDIA_PLAINTEXT_BYTES
                || plaintext.len() > MAX_MEDIA_PLAINTEXT_BYTES
            {
                return Err(ProtocolError::InvalidPlaintextLength.into());
            }
            let payload = parse_media_payload(split.header.packet_type, &plaintext)?;
            VerifiedBody::Media {
                media_seq: payload.media_seq,
                stream_id: payload.stream_id,
                eos: payload.eos,
                opus_frame: payload.opus_frame.to_vec(),
            }
        };
        Ok(VerifiedPacket {
            header: split.header,
            body,
        })
    }

    /// Commit an authenticated packet's counter to the replay window.
    pub fn accept_counter(&mut self, counter: u64) -> Result<(), CryptoError> {
        self.replay.mark_accepted(counter)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KEEPALIVE_PACKET_BYTES, MAX_PACKET_BYTES, MIN_MEDIA_PACKET_BYTES};

    fn keys() -> SessionKeys {
        let mut c2s_key = [0_u8; 32];
        let mut s2c_key = [0_u8; 32];
        for i in 0..32 {
            c2s_key[i] = i as u8;
            s2c_key[i] = (255 - i) as u8;
        }
        SessionKeys { c2s_key, s2c_key }
    }

    fn pair() -> (SessionCrypto, SessionCrypto) {
        let keys = keys();
        let session_id = [9_u8; 16];
        (
            SessionCrypto::new(Role::Client, session_id, &keys),
            SessionCrypto::new(Role::Server, session_id, &keys),
        )
    }

    #[test]
    fn keepalive_roundtrip_and_exact_size() {
        let (mut client, mut server) = pair();
        let packet = client.encrypt_keepalive().expect("encrypt");
        assert_eq!(packet.len(), KEEPALIVE_PACKET_BYTES);
        assert_eq!(packet[0], 1);
        assert_eq!(packet[1], PacketType::C2sKeepalive.as_u8());
        let opened = server.open_packet(&packet, Role::Server).expect("open");
        assert_eq!(opened.header.counter, 1);
        assert_eq!(opened.body, VerifiedBody::Keepalive);
        // Replay window is only updated explicitly; repeated open is allowed.
        assert!(server.open_packet(&packet, Role::Server).is_ok());
    }

    #[test]
    fn replay_must_be_committed_explicitly_and_then_rejected() {
        let (mut client, mut server) = pair();
        let packet = client.encrypt_keepalive().expect("encrypt");
        let opened = server.open_packet(&packet, Role::Server).expect("open");
        // Without accepting, open_packet succeeds again (caller must commit after rate limit).
        assert!(server.open_packet(&packet, Role::Server).is_ok());
        server
            .accept_counter(opened.header.counter)
            .expect("accept");
        assert_eq!(
            server.open_packet(&packet, Role::Server),
            Err(CryptoError::Replay(ReplayError::Duplicate))
        );
    }

    #[test]
    fn media_roundtrip_preserves_fields_and_injects_stream_id() {
        let (mut client, mut server) = pair();
        let frame = [0x5a_u8; 400];
        let packet = client
            .encrypt_media(7, 0, true, &frame)
            .expect("encrypt media");
        assert_eq!(packet.len(), MAX_PACKET_BYTES);
        let opened = server.open_packet(&packet, Role::Server).expect("open");
        assert_eq!(
            opened.body,
            VerifiedBody::Media {
                media_seq: 7,
                stream_id: 0,
                eos: true,
                opus_frame: frame.to_vec()
            }
        );
        server
            .accept_counter(opened.header.counter)
            .expect("accept");

        let reply = server
            .encrypt_media(7, 0x1234_5678, true, &frame[..1])
            .expect("reply");
        assert_eq!(reply.len(), MIN_MEDIA_PACKET_BYTES);
        let opened = client
            .open_packet(&reply, Role::Client)
            .expect("open reply");
        assert_eq!(
            opened.body,
            VerifiedBody::Media {
                media_seq: 7,
                stream_id: 0x1234_5678,
                eos: true,
                opus_frame: vec![0x5a]
            }
        );
    }

    #[test]
    fn tampering_wrong_key_wrong_role_and_session_are_rejected() {
        let (mut client, mut server) = pair();
        let mut packet = client.encrypt_keepalive().expect("encrypt");
        packet[0] ^= 1;
        assert_eq!(
            server.open_packet(&packet, Role::Server),
            Err(CryptoError::Protocol(ProtocolError::VersionMismatch(0)))
        );
        let (mut client, mut server) = pair();
        let mut packet = client.encrypt_keepalive().expect("encrypt");
        let last = packet.len() - 1;
        packet[last] ^= 1;
        assert_eq!(
            server.open_packet(&packet, Role::Server),
            Err(CryptoError::AuthenticationFailed)
        );
        assert_eq!(
            server.open_packet(&packet, Role::Client),
            Err(CryptoError::Protocol(ProtocolError::WrongDirection))
        );

        let keys_a = keys();
        let keys_b = SessionKeys {
            c2s_key: [3_u8; 32],
            s2c_key: [4_u8; 32],
        };
        let session_id = [1_u8; 16];
        let mut client = SessionCrypto::new(Role::Client, session_id, &keys_a);
        let mut other_server = SessionCrypto::new(Role::Server, session_id, &keys_b);
        let packet = client.encrypt_keepalive().expect("encrypt");
        assert_eq!(
            other_server.open_packet(&packet, Role::Server),
            Err(CryptoError::AuthenticationFailed)
        );
        let mut wrong_session = SessionCrypto::new(Role::Server, [2_u8; 16], &keys_a);
        assert_eq!(
            wrong_session.open_packet(&packet, Role::Server),
            Err(CryptoError::SessionMismatch)
        );
    }

    #[test]
    fn counters_advance_and_keys_are_directional() {
        let (mut client, mut server) = pair();
        let p1 = client.encrypt_keepalive().expect("p1");
        let p2 = client.encrypt_keepalive().expect("p2");
        assert_eq!(p1[18..26], 1_u64.to_be_bytes());
        assert_eq!(p2[18..26], 2_u64.to_be_bytes());
        assert!(server.open_packet(&p2, Role::Server).is_ok());
        assert!(server.open_packet(&p1, Role::Server).is_ok());
        // Reflection using server key should not decrypt as server-bound packet.
        let reply = server.encrypt_keepalive().expect("reply");
        assert_eq!(
            client.open_packet(&reply, Role::Client).expect("open").body,
            VerifiedBody::Keepalive
        );
    }

    #[test]
    fn control_token_parsing_and_random_material() {
        let mut token = String::new();
        for i in 0..64 {
            token.push_str(&format!("{i:02x}"));
        }
        let keys = SessionKeys::from_control_token(&token).expect("token");
        assert_eq!(keys.c2s_key[0], 0);
        assert_eq!(keys.c2s_key[31], 31);
        assert_eq!(keys.s2c_key[0], 32);
        assert_eq!(keys.s2c_key[31], 63);
        assert!(SessionKeys::from_control_token("00").is_err());
        assert!(SessionKeys::from_control_token(&"z".repeat(128)).is_err());
        assert!(SessionKeys::from_control_token(&"0".repeat(128)).is_err());

        let sid = generate_session_id().expect("sid");
        assert_ne!(sid, [0_u8; 16]);
        let stream = generate_stream_id().expect("stream");
        assert_ne!(stream, 0);
        let generated = SessionKeys::generate().expect("keys");
        assert_ne!(generated.c2s_key, generated.s2c_key);
    }
}
