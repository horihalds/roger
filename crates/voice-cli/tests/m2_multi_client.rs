use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use voice_engine::client::{
    KeepaliveConfig, PacketTransport, ReceivedEvent, UdpTransport, VoiceClient,
};
use voice_engine::error::EngineError;
use voice_engine::mixer::MixerConfig;
use voice_engine::opus_codec::OpusEncoder;
use voice_protocol::control::{
    CONTROL_HELLO_BYTES, CONTROL_LENGTH_BYTES, ControlCipher, ControlMessage, RegisterRejectReason,
    connection_prefix, encode_client_hello,
};
use voice_protocol::crypto::SessionKeys;
use voice_protocol::{Role, TokenBucketConfig};
use voice_server::{ServerAddrs, ServerConfig, VoiceServer};

fn token() -> String {
    let mut token = String::new();
    for i in 0..64u8 {
        token.push_str(&format!("{i:02x}"));
    }
    token
}

fn start_server(rate: TokenBucketConfig) -> (VoiceServer, ServerAddrs, String) {
    let token = token();
    let mut config = ServerConfig::new(
        "127.0.0.1:0".parse().expect("udp bind"),
        "127.0.0.1:0".parse().expect("control bind"),
        &token,
    )
    .expect("config");
    config.rate_limit = rate;
    config.session_idle_timeout = Duration::from_secs(30);
    config.control_timeout = Duration::from_secs(10);
    let server = VoiceServer::start(config).expect("start server");
    let addrs = server.addrs();
    (server, addrs, token)
}

struct TestControl {
    stream: TcpStream,
    cipher: ControlCipher,
}

impl TestControl {
    fn connect(addr: SocketAddr, token: &str) -> Self {
        let keys = SessionKeys::from_control_token(token).expect("keys");
        let mut stream = TcpStream::connect(addr).expect("connect control");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .expect("timeout");
        let client_hello = encode_client_hello().expect("client hello");
        stream.write_all(&client_hello).expect("write hello");
        let mut server_hello = [0_u8; CONTROL_HELLO_BYTES];
        stream.read_exact(&mut server_hello).expect("read hello");
        let prefix = connection_prefix(&client_hello, &server_hello).expect("prefix");
        Self {
            stream,
            cipher: ControlCipher::new(Role::Client, prefix, &keys),
        }
    }

    fn send(&mut self, message: &ControlMessage) {
        let frame = self.cipher.encode_frame(message).expect("encode frame");
        self.stream.write_all(&frame).expect("write frame");
    }

    fn recv(&mut self) -> ControlMessage {
        let mut len_bytes = [0_u8; CONTROL_LENGTH_BYTES];
        self.stream
            .read_exact(&mut len_bytes)
            .expect("read frame length");
        let body_len = usize::from(u16::from_be_bytes(len_bytes));
        let mut frame = vec![0_u8; CONTROL_LENGTH_BYTES + body_len];
        frame[..CONTROL_LENGTH_BYTES].copy_from_slice(&len_bytes);
        self.stream
            .read_exact(&mut frame[CONTROL_LENGTH_BYTES..])
            .expect("read frame body");
        self.cipher.decode_frame(&frame).expect("decode frame")
    }
}

struct ClientCreds {
    session_id: [u8; 16],
    stream_id: u64,
    keys: SessionKeys,
}

fn register_client(
    control: &mut TestControl,
    session_byte: u8,
    stream_id: u64,
    user_id: u64,
) -> ClientCreds {
    let keys = SessionKeys::generate().expect("keys");
    let mut session_id = [0_u8; 16];
    session_id[0] = session_byte;
    control.send(&ControlMessage::Register {
        request_id: user_id as u32,
        session_id,
        stream_id,
        user_id,
        c2s_key: keys.c2s_key,
        s2c_key: keys.s2c_key,
    });
    match control.recv() {
        ControlMessage::RegisterResult {
            accepted, reason, ..
        } => {
            assert!(accepted, "register rejected: {reason:?}");
            assert_eq!(reason, RegisterRejectReason::None);
        }
        other => panic!("unexpected control reply: {other:?}"),
    }
    ClientCreds {
        session_id,
        stream_id,
        keys,
    }
}

fn make_client(addrs: ServerAddrs, creds: ClientCreds) -> VoiceClient<UdpTransport> {
    let transport = UdpTransport::connect(addrs.udp).expect("udp transport");
    VoiceClient::new(
        transport,
        creds.session_id,
        creds.stream_id,
        &creds.keys,
        MixerConfig::default(),
        KeepaliveConfig::default(),
    )
    .expect("client")
}

fn establish_keepalive(client: &mut VoiceClient<UdpTransport>, now: Instant) {
    assert_eq!(
        client.poll_keepalive(now).expect("poll keepalive"),
        voice_engine::client::KeepaliveAction::SendKeepalive
    );
    loop {
        match client
            .receive(now, Duration::from_secs(2))
            .expect("receive keepalive")
        {
            Some(ReceivedEvent::Keepalive) => break,
            Some(other) => panic!("unexpected event during keepalive: {other:?}"),
            None => {}
        }
    }
    assert!(client.keepalive().first_reply_received());
}

fn wav_pcm_frames() -> Vec<[f32; 960]> {
    let bytes = include_bytes!("../../voice-engine/tests/fixtures/tone_1k_48k_mono.wav");
    let data_pos = bytes
        .windows(4)
        .position(|w| w == b"data")
        .expect("wav data chunk");
    let data_len =
        u32::from_le_bytes(bytes[data_pos + 4..data_pos + 8].try_into().expect("len")) as usize;
    let pcm = &bytes[data_pos + 8..data_pos + 8 + data_len];
    let samples: Vec<f32> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| f32::from(i16::from_le_bytes(*chunk)) / 32768.0)
        .collect();
    samples.as_chunks::<960>().0.to_vec()
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

fn encode_frames(frames: &[[f32; 960]]) -> Vec<Vec<u8>> {
    let mut encoder = OpusEncoder::new().expect("encoder");
    let mut out = [0_u8; 400];
    frames
        .iter()
        .map(|frame| {
            let len = encoder.encode(frame, &mut out).expect("encode");
            out[..len].to_vec()
        })
        .collect()
}

fn drain_media<T: PacketTransport>(
    client: &mut VoiceClient<T>,
    now: Instant,
    expected_packets: usize,
) {
    let mut received = 0;
    while received < expected_packets {
        match client
            .receive(now, Duration::from_millis(100))
            .expect("receive")
        {
            Some(ReceivedEvent::Media { .. }) => received += 1,
            Some(ReceivedEvent::Keepalive) => {}
            None => break,
        }
    }
}

#[test]
fn several_clients_talk_through_encrypted_voice_server_with_wav_fixture() {
    let (server, addrs, token) = start_server(TokenBucketConfig {
        packets_per_second: 200,
        burst_packets: 200,
    });
    let mut control = TestControl::connect(addrs.control, &token);
    let a_creds = register_client(&mut control, 1, 1001, 1);
    let b_creds = register_client(&mut control, 2, 2002, 2);
    let c_creds = register_client(&mut control, 3, 3003, 3);
    let now = Instant::now();
    let mut a = make_client(addrs, a_creds);
    let mut b = make_client(addrs, b_creds);
    let mut c = make_client(addrs, c_creds);
    establish_keepalive(&mut a, now);
    establish_keepalive(&mut b, now);
    establish_keepalive(&mut c, now);

    let frames = wav_pcm_frames();
    assert!(!frames.is_empty());
    let encoded = encode_frames(&frames);
    for (i, frame) in encoded.iter().enumerate() {
        let eos = i + 1 == encoded.len();
        a.send_opus_frame(eos, frame).expect("a send");
        b.send_opus_frame(eos, frame).expect("b send");
    }
    // Listener C receives both speakers' frames; A/B receive each other too.
    drain_media(&mut c, now, encoded.len() * 2);
    drain_media(&mut a, now, encoded.len());
    assert_eq!(c.speaker_count(), 2);
    assert_eq!(a.speaker_count(), 1);
    let mut output = Vec::new();
    for _ in 0..(frames.len() + 8) {
        let mixed = c.mix_tick();
        output.extend_from_slice(&mixed);
    }
    assert!(
        rms(&output) > 0.02,
        "mixed listener output rms too low: {}",
        rms(&output)
    );
    assert!(output.iter().all(|s| s.is_finite()));
    assert!(output.iter().all(|s| s.abs() <= 1.0));
    server.stop().expect("stop");
}

struct ImpairedTransport {
    inner: UdpTransport,
    sent_media: usize,
    held: Option<Vec<u8>>,
    received_media: usize,
    drop_every_send: usize,
    hold_every_send: usize,
    drop_every_recv: usize,
}

impl PacketTransport for ImpairedTransport {
    fn send(&mut self, packet: &[u8]) -> Result<(), EngineError> {
        // Keepalives are exactly 42 bytes; media packets vary/are larger in this test.
        let is_media = packet.len() > 42;
        if is_media {
            self.sent_media += 1;
            if self.drop_every_send != 0 && self.sent_media.is_multiple_of(self.drop_every_send) {
                return Ok(());
            }
            if self.hold_every_send != 0 && self.sent_media.is_multiple_of(self.hold_every_send) {
                self.held = Some(packet.to_vec());
                return Ok(());
            }
            if let Some(held) = self.held.take() {
                self.inner.send(packet)?;
                self.inner.send(&held)?;
                return Ok(());
            }
        }
        self.inner.send(packet)
    }

    fn recv(&mut self, buf: &mut [u8], timeout: Duration) -> Result<Option<usize>, EngineError> {
        loop {
            let Some(len) = self.inner.recv(buf, timeout)? else {
                return Ok(None);
            };
            // Check if this is a media packet by header type (offset 1):
            // S2C_MEDIA = 2. Drop some inbound media to exercise PLC/FEC.
            if len > 42 && buf[1] == 2 {
                self.received_media += 1;
                if self.drop_every_recv != 0
                    && self.received_media.is_multiple_of(self.drop_every_recv)
                {
                    continue;
                }
            }
            return Ok(Some(len));
        }
    }
}

impl ImpairedTransport {
    fn flush(&mut self) -> Result<(), EngineError> {
        if let Some(held) = self.held.take() {
            self.inner.send(&held)?;
        }
        Ok(())
    }
}

#[test]
fn impairment_loss_reordering_and_receiver_loss_keep_audio_flowing() {
    let (server, addrs, token) = start_server(TokenBucketConfig {
        packets_per_second: 200,
        burst_packets: 200,
    });
    let mut control = TestControl::connect(addrs.control, &token);
    let a_creds = register_client(&mut control, 11, 1111, 11);
    let b_creds = register_client(&mut control, 12, 2222, 12);
    let now = Instant::now();
    let sender_transport = ImpairedTransport {
        inner: UdpTransport::connect(addrs.udp).expect("udp"),
        sent_media: 0,
        held: None,
        received_media: 0,
        drop_every_send: 11,
        hold_every_send: 5,
        drop_every_recv: 0,
    };
    let receiver_transport = ImpairedTransport {
        inner: UdpTransport::connect(addrs.udp).expect("udp"),
        sent_media: 0,
        held: None,
        received_media: 0,
        drop_every_send: 0,
        hold_every_send: 0,
        drop_every_recv: 9,
    };
    let mut sender = VoiceClient::new(
        sender_transport,
        a_creds.session_id,
        a_creds.stream_id,
        &a_creds.keys,
        MixerConfig::default(),
        KeepaliveConfig::default(),
    )
    .expect("sender");
    let mut receiver = VoiceClient::new(
        receiver_transport,
        b_creds.session_id,
        b_creds.stream_id,
        &b_creds.keys,
        MixerConfig::default(),
        KeepaliveConfig::default(),
    )
    .expect("receiver");

    // Establish path using keepalives (not impaired).
    for client in [&mut sender, &mut receiver] {
        assert_eq!(
            client.poll_keepalive(now).expect("keepalive"),
            voice_engine::client::KeepaliveAction::SendKeepalive
        );
        loop {
            if let Some(ReceivedEvent::Keepalive) = client
                .receive(now, Duration::from_secs(2))
                .expect("receive keepalive")
            {
                break;
            }
        }
    }

    let frames = wav_pcm_frames();
    let encoded = encode_frames(&frames);
    for (i, frame) in encoded.iter().enumerate() {
        sender
            .send_opus_frame(i + 1 == encoded.len(), frame)
            .expect("send frame");
    }
    sender.transport_mut().flush().expect("flush held packet");

    drain_media(&mut receiver, now, encoded.len());
    let mut output = Vec::new();
    for _ in 0..(frames.len() + 16) {
        output.extend_from_slice(&receiver.mix_tick());
    }
    assert!(
        rms(&output) > 0.02,
        "impaired receiver rms too low: {}",
        rms(&output)
    );
    assert!(output.iter().all(|s| s.is_finite()));
    server.stop().expect("stop");
}
