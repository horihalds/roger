//! Shared wire protocol definitions for the voice client and server.
//!
//! The wire format is specified in `docs/VOICE_PROTOCOL.md`. This crate handles
//! header/plaintext parsing and validation; AEAD encryption is layered on top
//! using the approved cipher crate once added for M2.

use std::fmt;

pub mod control;
pub mod crypto;
pub mod rate_limit;
pub mod replay;

pub use control::{
    CONTROL_HELLO_BYTES, CONTROL_LENGTH_BYTES, CONTROL_MAGIC, CONTROL_PROTOCOL_VERSION,
    ControlCipher, ControlMessage, RegisterRejectReason, connection_prefix, encode_client_hello,
    encode_control_message, encode_server_hello, message_encoded_len, parse_control_message,
};
pub use crypto::{
    CryptoError, SessionCrypto, SessionKeys, VerifiedBody, VerifiedPacket, generate_key,
    generate_session_id, generate_stream_id,
};
pub use rate_limit::{TokenBucket, TokenBucketConfig, TokenBucketError};
pub use replay::{REPLAY_WINDOW_BITS, ReplayError, ReplayWindow};

/// UDP voice protocol version.
pub const VOICE_PROTOCOL_VERSION: u8 = 1;

/// Clear packet header size in bytes (version, type, session ID, counter).
pub const HEADER_BYTES: usize = 26;
/// AEAD authentication tag size in bytes.
pub const TAG_BYTES: usize = 16;
/// AEAD nonce size in bytes.
pub const NONCE_BYTES: usize = 12;
/// Per-direction session key size in bytes.
pub const KEY_BYTES: usize = 32;
/// Session ID size in bytes.
pub const SESSION_ID_BYTES: usize = 16;
/// Media plaintext header size in bytes (`media_seq` + `stream_id` + flags).
pub const MEDIA_HEADER_BYTES: usize = 17;
/// Minimum plaintext size for a media packet (header + 1-byte Opus frame).
pub const MIN_MEDIA_PLAINTEXT_BYTES: usize = MEDIA_HEADER_BYTES + 1;
/// Maximum plaintext size for a media packet (header + 400-byte Opus frame).
pub const MAX_MEDIA_PLAINTEXT_BYTES: usize = MEDIA_HEADER_BYTES + MAX_OPUS_FRAME_BYTES;

/// Maximum valid UDP voice packet in v1 (26 header + 17 media header + 400
/// Opus frame + 16 tag), well under the 1200-byte MTU budget.
pub const MAX_PACKET_BYTES: usize = 459;

/// Minimum valid media UDP packet (26 header + 17+1 plaintext + 16 tag).
pub const MIN_MEDIA_PACKET_BYTES: usize = HEADER_BYTES + MIN_MEDIA_PLAINTEXT_BYTES + TAG_BYTES;

/// Maximum Opus frame payload in bytes.
pub const MAX_OPUS_FRAME_BYTES: usize = 400;

/// Exact size of a keepalive packet in bytes.
pub const KEEPALIVE_PACKET_BYTES: usize = 42;

/// Absolute receive ceiling; receivers drop packets larger than this.
pub const ABSOLUTE_PACKET_CEILING: usize = 1200;

/// End-of-speech flag bit in the media plaintext flags byte.
pub const FLAG_EOS: u8 = 0x01;

/// Valid UDP packet types for voice protocol v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketType {
    C2sMedia = 0x01,
    S2cMedia = 0x02,
    C2sKeepalive = 0x03,
    S2cKeepalive = 0x04,
}

impl PacketType {
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(value: u8) -> Result<Self, ProtocolError> {
        match value {
            0x01 => Ok(Self::C2sMedia),
            0x02 => Ok(Self::S2cMedia),
            0x03 => Ok(Self::C2sKeepalive),
            0x04 => Ok(Self::S2cKeepalive),
            other => Err(ProtocolError::UnknownPacketType(other)),
        }
    }

    pub const fn direction(self) -> Direction {
        match self {
            Self::C2sMedia | Self::C2sKeepalive => Direction::ClientToServer,
            Self::S2cMedia | Self::S2cKeepalive => Direction::ServerToClient,
        }
    }

    pub const fn is_media(self) -> bool {
        matches!(self, Self::C2sMedia | Self::S2cMedia)
    }

    pub const fn is_keepalive(self) -> bool {
        matches!(self, Self::C2sKeepalive | Self::S2cKeepalive)
    }

    pub const fn is_valid_for_receiver(self, receiver: Role) -> bool {
        matches!(
            (self, receiver),
            (Self::C2sMedia | Self::C2sKeepalive, Role::Server)
                | (Self::S2cMedia | Self::S2cKeepalive, Role::Client)
        )
    }
}

/// Direction a packet travels on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    ClientToServer,
    ServerToClient,
}

/// Role of the endpoint receiving a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Client,
    Server,
}

/// Parsed 26-byte clear packet header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    pub version: u8,
    pub packet_type: PacketType,
    pub session_id: [u8; SESSION_ID_BYTES],
    pub counter: u64,
}

impl PacketHeader {
    pub const fn new(
        packet_type: PacketType,
        session_id: [u8; SESSION_ID_BYTES],
        counter: u64,
    ) -> Self {
        Self {
            version: VOICE_PROTOCOL_VERSION,
            packet_type,
            session_id,
            counter,
        }
    }
}

/// Parsed media plaintext payload borrowing the Opus frame bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaPayload<'a> {
    pub media_seq: u64,
    pub stream_id: u64,
    pub eos: bool,
    pub opus_frame: &'a [u8],
}

/// Wire packet split into authenticated header, ciphertext, and tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitPacket<'a> {
    pub header: PacketHeader,
    /// The 26-byte serialized header, used as AEAD associated data.
    pub aad: &'a [u8],
    /// Ciphertext only (empty for keepalive).
    pub ciphertext: &'a [u8],
    /// 16-byte AEAD tag.
    pub tag: &'a [u8],
}

/// Voice protocol parsing/validation errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    Truncated,
    VersionMismatch(u8),
    UnknownPacketType(u8),
    WrongDirection,
    InvalidPacketLength,
    PacketTooLarge,
    InvalidPlaintextLength,
    NotMediaPacket,
    InvalidFlags(u8),
    NonZeroClientStreamId,
    InvalidOpusFrameLength(usize),
    BufferTooSmall,
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("packet is shorter than the 26-byte header"),
            Self::VersionMismatch(v) => write!(f, "unsupported voice protocol version {v}"),
            Self::UnknownPacketType(t) => write!(f, "unknown voice packet type 0x{t:02x}"),
            Self::WrongDirection => f.write_str("packet type is invalid for receiver role"),
            Self::InvalidPacketLength => f.write_str("invalid packet length for packet type"),
            Self::PacketTooLarge => f.write_str("packet exceeds maximum v1 size"),
            Self::InvalidPlaintextLength => f.write_str("invalid media plaintext length"),
            Self::NotMediaPacket => f.write_str("packet type is not a media packet"),
            Self::InvalidFlags(flags) => write!(f, "unknown media flags set: 0x{flags:02x}"),
            Self::NonZeroClientStreamId => {
                f.write_str("client media packet must carry stream_id 0")
            }
            Self::InvalidOpusFrameLength(len) => {
                write!(f, "invalid Opus frame length {len}")
            }
            Self::BufferTooSmall => f.write_str("output buffer is too small"),
        }
    }
}

impl std::error::Error for ProtocolError {}

/// Serialize a packet header into `out`.
pub fn encode_header(
    header: &PacketHeader,
    out: &mut [u8; HEADER_BYTES],
) -> Result<(), ProtocolError> {
    if header.version != VOICE_PROTOCOL_VERSION {
        return Err(ProtocolError::VersionMismatch(header.version));
    }
    out[0] = header.version;
    out[1] = header.packet_type.as_u8();
    out[2..18].copy_from_slice(&header.session_id);
    out[18..26].copy_from_slice(&header.counter.to_be_bytes());
    Ok(())
}

/// Parse and validate the 26-byte clear header (without checking total length
/// or receiver direction).
pub fn decode_header(bytes: &[u8]) -> Result<PacketHeader, ProtocolError> {
    if bytes.len() < HEADER_BYTES {
        return Err(ProtocolError::Truncated);
    }
    let version = bytes[0];
    if version != VOICE_PROTOCOL_VERSION {
        return Err(ProtocolError::VersionMismatch(version));
    }
    let packet_type = PacketType::from_u8(bytes[1])?;
    let mut session_id = [0_u8; SESSION_ID_BYTES];
    session_id.copy_from_slice(&bytes[2..18]);
    let mut counter_bytes = [0_u8; 8];
    counter_bytes.copy_from_slice(&bytes[18..26]);
    let counter = u64::from_be_bytes(counter_bytes);
    Ok(PacketHeader {
        version,
        packet_type,
        session_id,
        counter,
    })
}

/// Validate size/type/direction rules for a complete wire packet (header +
/// ciphertext + tag), without decrypting it.
pub fn validate_wire_packet(packet: &[u8], receiver: Role) -> Result<PacketHeader, ProtocolError> {
    if packet.len() < HEADER_BYTES {
        return Err(ProtocolError::Truncated);
    }
    let header = decode_header(packet)?;
    if !header.packet_type.is_valid_for_receiver(receiver) {
        return Err(ProtocolError::WrongDirection);
    }
    if packet.len() > ABSOLUTE_PACKET_CEILING {
        return Err(ProtocolError::PacketTooLarge);
    }
    if header.packet_type.is_keepalive() {
        if packet.len() != KEEPALIVE_PACKET_BYTES {
            return Err(ProtocolError::InvalidPacketLength);
        }
    } else if packet.len() < MIN_MEDIA_PACKET_BYTES || packet.len() > MAX_PACKET_BYTES {
        return Err(ProtocolError::InvalidPacketLength);
    }
    Ok(header)
}

/// Validate a complete wire packet and split it into AAD, ciphertext and tag.
pub fn split_wire_packet<'a>(
    packet: &'a [u8],
    receiver: Role,
) -> Result<SplitPacket<'a>, ProtocolError> {
    let header = validate_wire_packet(packet, receiver)?;
    let tag_start = packet.len() - TAG_BYTES;
    Ok(SplitPacket {
        header,
        aad: &packet[..HEADER_BYTES],
        ciphertext: &packet[HEADER_BYTES..tag_start],
        tag: &packet[tag_start..],
    })
}

/// Serialize media plaintext into `out`; returns bytes written.
pub fn encode_media_payload(
    packet_type: PacketType,
    media_seq: u64,
    stream_id: u64,
    eos: bool,
    opus_frame: &[u8],
    out: &mut [u8],
) -> Result<usize, ProtocolError> {
    if !packet_type.is_media() {
        return Err(ProtocolError::NotMediaPacket);
    }
    if packet_type == PacketType::C2sMedia && stream_id != 0 {
        return Err(ProtocolError::NonZeroClientStreamId);
    }
    if opus_frame.is_empty() || opus_frame.len() > MAX_OPUS_FRAME_BYTES {
        return Err(ProtocolError::InvalidOpusFrameLength(opus_frame.len()));
    }
    let total = MEDIA_HEADER_BYTES + opus_frame.len();
    if out.len() < total {
        return Err(ProtocolError::BufferTooSmall);
    }
    out[..8].copy_from_slice(&media_seq.to_be_bytes());
    out[8..16].copy_from_slice(&stream_id.to_be_bytes());
    out[16] = if eos { FLAG_EOS } else { 0 };
    out[MEDIA_HEADER_BYTES..total].copy_from_slice(opus_frame);
    Ok(total)
}

/// Parse and validate media plaintext according to its packet type/direction.
pub fn parse_media_payload<'a>(
    packet_type: PacketType,
    plaintext: &'a [u8],
) -> Result<MediaPayload<'a>, ProtocolError> {
    if !packet_type.is_media() {
        return Err(ProtocolError::NotMediaPacket);
    }
    if plaintext.len() < MIN_MEDIA_PLAINTEXT_BYTES || plaintext.len() > MAX_MEDIA_PLAINTEXT_BYTES {
        return Err(ProtocolError::InvalidPlaintextLength);
    }
    let mut seq_bytes = [0_u8; 8];
    seq_bytes.copy_from_slice(&plaintext[..8]);
    let media_seq = u64::from_be_bytes(seq_bytes);
    let mut stream_bytes = [0_u8; 8];
    stream_bytes.copy_from_slice(&plaintext[8..16]);
    let stream_id = u64::from_be_bytes(stream_bytes);
    let flags = plaintext[16];
    if flags & !FLAG_EOS != 0 {
        return Err(ProtocolError::InvalidFlags(flags));
    }
    if packet_type == PacketType::C2sMedia && stream_id != 0 {
        return Err(ProtocolError::NonZeroClientStreamId);
    }
    let opus_frame = &plaintext[MEDIA_HEADER_BYTES..];
    if opus_frame.is_empty() || opus_frame.len() > MAX_OPUS_FRAME_BYTES {
        return Err(ProtocolError::InvalidOpusFrameLength(opus_frame.len()));
    }
    Ok(MediaPayload {
        media_seq,
        stream_id,
        eos: flags & FLAG_EOS != 0,
        opus_frame,
    })
}

/// Build the 12-byte AEAD nonce `00000000 || counter_be_u64`.
pub fn nonce_for_counter(counter: u64) -> [u8; NONCE_BYTES] {
    let mut nonce = [0_u8; NONCE_BYTES];
    nonce[4..].copy_from_slice(&counter.to_be_bytes());
    nonce
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header_for(packet_type: PacketType, counter: u64) -> PacketHeader {
        PacketHeader::new(packet_type, [7_u8; SESSION_ID_BYTES], counter)
    }

    #[test]
    fn protocol_constants_match_draft() {
        assert_eq!(VOICE_PROTOCOL_VERSION, 1);
        assert_eq!(HEADER_BYTES, 26);
        assert_eq!(TAG_BYTES, 16);
        assert_eq!(MEDIA_HEADER_BYTES, 17);
        assert_eq!(MAX_PACKET_BYTES, 459);
        assert_eq!(MIN_MEDIA_PACKET_BYTES, 60);
        assert_eq!(MAX_OPUS_FRAME_BYTES, 400);
        assert_eq!(KEEPALIVE_PACKET_BYTES, 42);
    }

    #[test]
    fn header_roundtrip_and_big_endian_layout() {
        let header = header_for(PacketType::C2sMedia, 0x0102_0304_0506_0708);
        let mut out = [0_u8; HEADER_BYTES];
        encode_header(&header, &mut out).expect("encode");
        assert_eq!(out[0], 1);
        assert_eq!(out[1], 1);
        assert_eq!(&out[2..18], &[7_u8; 16]);
        assert_eq!(&out[18..26], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(decode_header(&out).expect("decode"), header);
    }

    #[test]
    fn nonce_layout_is_counter_be_in_low_8_bytes() {
        let nonce = nonce_for_counter(0x0102_0304_0506_0708);
        assert_eq!(&nonce[..4], &[0, 0, 0, 0]);
        assert_eq!(&nonce[4..], &[1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn header_rejects_truncation_version_and_type() {
        assert_eq!(decode_header(&[0_u8; 25]), Err(ProtocolError::Truncated));
        let mut bytes = [0_u8; HEADER_BYTES];
        encode_header(&header_for(PacketType::C2sMedia, 1), &mut bytes).expect("encode");
        bytes[0] = 2;
        assert_eq!(
            decode_header(&bytes),
            Err(ProtocolError::VersionMismatch(2))
        );
        bytes[0] = 1;
        bytes[1] = 0;
        assert_eq!(
            decode_header(&bytes),
            Err(ProtocolError::UnknownPacketType(0))
        );
        bytes[1] = 5;
        assert_eq!(
            decode_header(&bytes),
            Err(ProtocolError::UnknownPacketType(5))
        );
        let mut bad_header = header_for(PacketType::C2sMedia, 1);
        bad_header.version = 0;
        let mut out = [0_u8; HEADER_BYTES];
        assert_eq!(
            encode_header(&bad_header, &mut out),
            Err(ProtocolError::VersionMismatch(0))
        );
    }

    #[test]
    fn wire_direction_and_length_validation() {
        let mut keepalive = [0_u8; KEEPALIVE_PACKET_BYTES];
        encode_header(
            &header_for(PacketType::C2sKeepalive, 1),
            (&mut keepalive[..HEADER_BYTES]).try_into().expect("array"),
        )
        .expect("encode");
        assert!(validate_wire_packet(&keepalive, Role::Server).is_ok());
        assert_eq!(
            validate_wire_packet(&keepalive, Role::Client),
            Err(ProtocolError::WrongDirection)
        );
        let mut wrong = [0_u8; KEEPALIVE_PACKET_BYTES - 1];
        wrong.copy_from_slice(&keepalive[..KEEPALIVE_PACKET_BYTES - 1]);
        assert_eq!(
            validate_wire_packet(&wrong, Role::Server),
            Err(ProtocolError::InvalidPacketLength)
        );
        let mut too_long_keepalive = [0_u8; KEEPALIVE_PACKET_BYTES + 1];
        too_long_keepalive[..KEEPALIVE_PACKET_BYTES].copy_from_slice(&keepalive);
        assert_eq!(
            validate_wire_packet(&too_long_keepalive, Role::Server),
            Err(ProtocolError::InvalidPacketLength)
        );

        // Media length boundaries: 60 bytes minimum, 459 bytes maximum.
        for len in [MIN_MEDIA_PACKET_BYTES, MAX_PACKET_BYTES] {
            let mut media = vec![0_u8; len];
            encode_header(
                &header_for(PacketType::C2sMedia, 1),
                (&mut media[..HEADER_BYTES]).try_into().expect("array"),
            )
            .expect("encode");
            assert!(validate_wire_packet(&media, Role::Server).is_ok());
        }
        let mut too_short_media = vec![0_u8; MIN_MEDIA_PACKET_BYTES - 1];
        encode_header(
            &header_for(PacketType::C2sMedia, 1),
            (&mut too_short_media[..HEADER_BYTES])
                .try_into()
                .expect("array"),
        )
        .expect("encode");
        assert_eq!(
            validate_wire_packet(&too_short_media, Role::Server),
            Err(ProtocolError::InvalidPacketLength)
        );
        let mut too_long_media = vec![0_u8; MAX_PACKET_BYTES + 1];
        encode_header(
            &header_for(PacketType::C2sMedia, 1),
            (&mut too_long_media[..HEADER_BYTES])
                .try_into()
                .expect("array"),
        )
        .expect("encode");
        assert_eq!(
            validate_wire_packet(&too_long_media, Role::Server),
            Err(ProtocolError::InvalidPacketLength)
        );
    }

    #[test]
    fn split_packet_slices_header_ciphertext_and_tag() {
        let mut keepalive = [0_u8; KEEPALIVE_PACKET_BYTES];
        encode_header(
            &header_for(PacketType::S2cKeepalive, 9),
            (&mut keepalive[..HEADER_BYTES]).try_into().expect("array"),
        )
        .expect("encode");
        let split = split_wire_packet(&keepalive, Role::Client).expect("split");
        assert_eq!(split.header.packet_type, PacketType::S2cKeepalive);
        assert_eq!(split.header.counter, 9);
        assert_eq!(split.aad.len(), HEADER_BYTES);
        assert_eq!(split.ciphertext.len(), 0);
        assert_eq!(split.tag.len(), TAG_BYTES);

        let mut media = vec![0_u8; MIN_MEDIA_PACKET_BYTES];
        encode_header(
            &header_for(PacketType::S2cMedia, 2),
            (&mut media[..HEADER_BYTES]).try_into().expect("array"),
        )
        .expect("encode");
        let split = split_wire_packet(&media, Role::Client).expect("split");
        assert_eq!(split.ciphertext.len(), MIN_MEDIA_PLAINTEXT_BYTES);
        assert_eq!(split.tag.len(), TAG_BYTES);
    }

    #[test]
    fn media_plaintext_roundtrip_and_direction_rule() {
        let frame = [0xaa_u8, 0xbb, 0xcc];
        let mut out = [0_u8; MAX_MEDIA_PLAINTEXT_BYTES];
        let len = encode_media_payload(PacketType::C2sMedia, 42, 0, true, &frame, &mut out)
            .expect("encode");
        assert_eq!(len, 20);
        let parsed = parse_media_payload(PacketType::C2sMedia, &out[..len]).expect("parse");
        assert_eq!(parsed.media_seq, 42);
        assert_eq!(parsed.stream_id, 0);
        assert!(parsed.eos);
        assert_eq!(parsed.opus_frame, &frame);

        // Server-to-client carries the server-assigned stream ID.
        let len = encode_media_payload(PacketType::S2cMedia, 0, 99, false, &frame, &mut out)
            .expect("encode");
        let parsed = parse_media_payload(PacketType::S2cMedia, &out[..len]).expect("parse");
        assert_eq!(parsed.stream_id, 99);
        assert!(!parsed.eos);

        // Client media must use stream ID zero.
        assert_eq!(
            encode_media_payload(PacketType::C2sMedia, 1, 99, false, &frame, &mut out),
            Err(ProtocolError::NonZeroClientStreamId)
        );
        let mut c2s = [0_u8; MEDIA_HEADER_BYTES + 1];
        c2s[..8].copy_from_slice(&1_u64.to_be_bytes());
        c2s[8..16].copy_from_slice(&99_u64.to_be_bytes());
        c2s[17] = 0;
        assert_eq!(
            parse_media_payload(PacketType::C2sMedia, &c2s),
            Err(ProtocolError::NonZeroClientStreamId)
        );
    }

    #[test]
    fn media_parser_rejects_malformed_lengths_flags_and_frames() {
        let frame = [1_u8; 4];
        let mut out = [0_u8; MAX_MEDIA_PLAINTEXT_BYTES];
        let len = encode_media_payload(PacketType::S2cMedia, 1, 2, false, &frame, &mut out)
            .expect("encode");
        assert_eq!(
            parse_media_payload(PacketType::C2sKeepalive, &out[..len]),
            Err(ProtocolError::NotMediaPacket)
        );
        assert_eq!(
            parse_media_payload(PacketType::C2sMedia, &out[..MEDIA_HEADER_BYTES - 1]),
            Err(ProtocolError::InvalidPlaintextLength)
        );
        assert_eq!(
            parse_media_payload(PacketType::S2cMedia, &[0_u8; MAX_MEDIA_PLAINTEXT_BYTES + 1]),
            Err(ProtocolError::InvalidPlaintextLength)
        );
        let mut bad_flags = out;
        bad_flags[16] = 0x02;
        assert_eq!(
            parse_media_payload(PacketType::S2cMedia, &bad_flags[..len]),
            Err(ProtocolError::InvalidFlags(0x02))
        );
        // No Opus bytes.
        let mut empty_frame = [0_u8; MEDIA_HEADER_BYTES];
        empty_frame[0..8].copy_from_slice(&0_u64.to_be_bytes());
        empty_frame[8..16].copy_from_slice(&1_u64.to_be_bytes());
        assert_eq!(
            parse_media_payload(PacketType::S2cMedia, &empty_frame),
            Err(ProtocolError::InvalidPlaintextLength)
        );
        assert_eq!(
            encode_media_payload(PacketType::S2cMedia, 0, 1, false, &[], &mut out),
            Err(ProtocolError::InvalidOpusFrameLength(0))
        );
        assert_eq!(
            encode_media_payload(
                PacketType::S2cMedia,
                0,
                1,
                false,
                &[0_u8; MAX_OPUS_FRAME_BYTES + 1],
                &mut out
            ),
            Err(ProtocolError::InvalidOpusFrameLength(
                MAX_OPUS_FRAME_BYTES + 1
            ))
        );
        assert_eq!(
            encode_media_payload(PacketType::S2cMedia, 0, 1, false, &frame, &mut out[..5]),
            Err(ProtocolError::BufferTooSmall)
        );
    }

    #[test]
    fn all_short_malformed_inputs_do_not_panic() {
        for len in 0..=(HEADER_BYTES + 2) {
            let bytes = vec![0xff_u8; len];
            let _ = decode_header(&bytes);
            let _ = validate_wire_packet(&bytes, Role::Server);
            let _ = validate_wire_packet(&bytes, Role::Client);
            let _ = parse_media_payload(PacketType::C2sMedia, &bytes);
            let _ = parse_media_payload(PacketType::S2cMedia, &bytes);
            let _ = parse_media_payload(PacketType::C2sKeepalive, &bytes);
        }
    }
}
