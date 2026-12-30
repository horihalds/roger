use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

use voice_protocol::control::{
    CONTROL_HELLO_BYTES, CONTROL_LENGTH_BYTES, ControlCipher, ControlMessage, RegisterRejectReason,
    connection_prefix, encode_client_hello,
};
use voice_protocol::crypto::{SessionCrypto, SessionKeys, VerifiedBody};
use voice_protocol::{Role, TokenBucketConfig};
use voice_server::{ServerAddrs, ServerConfig, VoiceServer};

fn token() -> String {
    let mut token = String::new();
    for i in 0..64u8 {
        token.push_str(&format!("{i:02x}"));
    }
    token
}

fn start_server(
    rate_limit: TokenBucketConfig,
    idle: Duration,
    control_timeout: Duration,
) -> (VoiceServer, ServerAddrs, String) {
    let token = token();
    let mut config = ServerConfig::new(
        "127.0.0.1:0".parse().expect("udp bind"),
        "127.0.0.1:0".parse().expect("control bind"),
        &token,
    )
    .expect("config");
    config.rate_limit = rate_limit;
    config.session_idle_timeout = idle;
    config.control_timeout = control_timeout;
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
        let cipher = ControlCipher::new(Role::Client, prefix, &keys);
        Self { stream, cipher }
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

struct Creds {
    session_id: [u8; 16],
    stream_id: u64,
    keys: SessionKeys,
    crypto: SessionCrypto,
}

fn make_creds(session_byte: u8, stream_id: u64) -> Creds {
    let keys = SessionKeys::generate().expect("keys");
    let mut session_id = [0_u8; 16];
    session_id[0] = session_byte;
    let crypto = SessionCrypto::new(Role::Client, session_id, &keys);
    Creds {
        session_id,
        stream_id,
        keys,
        crypto,
    }
}

fn register(control: &mut TestControl, request_id: u32, user_id: u64, creds: &Creds) {
    control.send(&ControlMessage::Register {
        request_id,
        session_id: creds.session_id,
        stream_id: creds.stream_id,
        user_id,
        c2s_key: creds.keys.c2s_key,
        s2c_key: creds.keys.s2c_key,
    });
    match control.recv() {
        ControlMessage::RegisterResult {
            request_id: got,
            accepted,
            reason,
        } => {
            assert_eq!(got, request_id);
            assert!(accepted, "registration rejected: {reason:?}");
            assert_eq!(reason, RegisterRejectReason::None);
        }
        other => panic!("unexpected control reply: {other:?}"),
    }
}

fn bind_udp() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").expect("bind udp")
}

fn send_keepalive(
    socket: &UdpSocket,
    server_udp: SocketAddr,
    crypto: &mut SessionCrypto,
) -> Vec<u8> {
    let packet = crypto.encrypt_keepalive().expect("keepalive");
    socket.send_to(&packet, server_udp).expect("send keepalive");
    packet
}

fn recv_keepalive_reply(socket: &UdpSocket, crypto: &mut SessionCrypto) {
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    let mut buf = [0_u8; 1200];
    let (len, _) = socket.recv_from(&mut buf).expect("keepalive reply");
    assert_eq!(len, 42);
    let opened = crypto
        .open_packet(&buf[..len], Role::Client)
        .expect("open keepalive reply");
    assert_eq!(opened.body, VerifiedBody::Keepalive);
    crypto
        .accept_counter(opened.header.counter)
        .expect("accept reply");
}

fn expect_no_packet(socket: &UdpSocket) {
    socket
        .set_read_timeout(Some(Duration::from_millis(160)))
        .expect("timeout");
    let mut buf = [0_u8; 1200];
    match socket.recv_from(&mut buf) {
        Ok((len, addr)) => panic!("unexpected packet of {len} bytes from {addr}"),
        Err(err)
            if err.kind() == std::io::ErrorKind::WouldBlock
                || err.kind() == std::io::ErrorKind::TimedOut => {}
        Err(err) => panic!("unexpected socket error: {err}"),
    }
}

#[test]
fn control_register_duplicate_keepalive_media_forward_and_revoke() {
    let (server, addrs, token) = start_server(
        TokenBucketConfig::default(),
        Duration::from_secs(30),
        Duration::from_secs(10),
    );
    let mut control = TestControl::connect(addrs.control, &token);
    let creds_a = make_creds(1, 101);
    let creds_b = make_creds(2, 202);
    register(&mut control, 1, 10, &creds_a);
    register(&mut control, 2, 20, &creds_b);

    control.send(&ControlMessage::Register {
        request_id: 3,
        session_id: creds_a.session_id,
        stream_id: 303,
        user_id: 30,
        c2s_key: creds_a.keys.c2s_key,
        s2c_key: creds_a.keys.s2c_key,
    });
    match control.recv() {
        ControlMessage::RegisterResult {
            request_id,
            accepted,
            reason,
        } => {
            assert_eq!(request_id, 3);
            assert!(!accepted);
            assert_eq!(reason, RegisterRejectReason::DuplicateSessionId);
        }
        other => panic!("unexpected: {other:?}"),
    }

    let socket_a = bind_udp();
    let socket_b = bind_udp();
    let mut crypto_a = creds_a.crypto;
    let mut crypto_b = creds_b.crypto;
    send_keepalive(&socket_a, addrs.udp, &mut crypto_a);
    recv_keepalive_reply(&socket_a, &mut crypto_a);
    send_keepalive(&socket_b, addrs.udp, &mut crypto_b);
    recv_keepalive_reply(&socket_b, &mut crypto_b);

    let frame = vec![0x11_u8, 0x22, 0x33, 0x44];
    let media_packet = crypto_a
        .encrypt_media(0, 0, false, &frame)
        .expect("encrypt media");
    socket_a
        .send_to(&media_packet, addrs.udp)
        .expect("send media");
    socket_b
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    let mut buf = [0_u8; 1200];
    let (len, _) = socket_b.recv_from(&mut buf).expect("forwarded media");
    let opened = crypto_b
        .open_packet(&buf[..len], Role::Client)
        .expect("open forwarded");
    crypto_b
        .accept_counter(opened.header.counter)
        .expect("accept feed");
    assert_eq!(
        opened.body,
        VerifiedBody::Media {
            media_seq: 0,
            stream_id: creds_a.stream_id,
            eos: false,
            opus_frame: frame.clone(),
        }
    );
    expect_no_packet(&socket_a);
    socket_a.send_to(&media_packet, addrs.udp).expect("replay");
    expect_no_packet(&socket_b);

    let eos_packet = crypto_a
        .encrypt_media(1, 0, true, &[0x55])
        .expect("encrypt eos");
    socket_a.send_to(&eos_packet, addrs.udp).expect("send eos");
    let (len, _) = socket_b.recv_from(&mut buf).expect("forwarded eos");
    let opened = crypto_b
        .open_packet(&buf[..len], Role::Client)
        .expect("open eos");
    crypto_b
        .accept_counter(opened.header.counter)
        .expect("accept");
    assert_eq!(
        opened.body,
        VerifiedBody::Media {
            media_seq: 1,
            stream_id: creds_a.stream_id,
            eos: true,
            opus_frame: vec![0x55],
        }
    );

    control.send(&ControlMessage::Revoke {
        request_id: 4,
        session_id: creds_b.session_id,
    });
    assert_eq!(
        control.recv(),
        ControlMessage::RevokeResult {
            request_id: 4,
            removed: true
        }
    );
    control.send(&ControlMessage::Revoke {
        request_id: 5,
        session_id: creds_b.session_id,
    });
    assert_eq!(
        control.recv(),
        ControlMessage::RevokeResult {
            request_id: 5,
            removed: false
        }
    );
    let after_revoke = crypto_a
        .encrypt_media(2, 0, false, &[0x66])
        .expect("media after revoke");
    socket_a
        .send_to(&after_revoke, addrs.udp)
        .expect("send after revoke");
    expect_no_packet(&socket_b);

    control.send(&ControlMessage::Ping { nonce: 42 });
    assert_eq!(control.recv(), ControlMessage::Pong { nonce: 42 });
    server.stop().expect("stop");
}

#[test]
fn rate_limit_drops_excess_messages_without_reply() {
    let (server, addrs, token) = start_server(
        TokenBucketConfig {
            packets_per_second: 2,
            burst_packets: 2,
        },
        Duration::from_secs(30),
        Duration::from_secs(10),
    );
    let mut control = TestControl::connect(addrs.control, &token);
    let mut creds = make_creds(3, 303);
    register(&mut control, 1, 1, &creds);
    let socket = bind_udp();
    for _ in 0..3 {
        send_keepalive(&socket, addrs.udp, &mut creds.crypto);
    }
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    let mut buf = [0_u8; 1200];
    for _ in 0..2 {
        let (len, _) = socket.recv_from(&mut buf).expect("allowed reply");
        let opened = creds
            .crypto
            .open_packet(&buf[..len], Role::Client)
            .expect("open allowed");
        assert_eq!(opened.body, VerifiedBody::Keepalive);
        creds
            .crypto
            .accept_counter(opened.header.counter)
            .expect("accept");
    }
    expect_no_packet(&socket);
    server.stop().expect("stop");
}

#[test]
fn control_reconnect_clears_sessions_and_requires_fresh_material() {
    let (server, addrs, token) = start_server(
        TokenBucketConfig::default(),
        Duration::from_secs(30),
        Duration::from_secs(10),
    );
    let mut control1 = TestControl::connect(addrs.control, &token);
    let mut creds = make_creds(4, 404);
    register(&mut control1, 1, 1, &creds);
    let socket = bind_udp();
    send_keepalive(&socket, addrs.udp, &mut creds.crypto);
    recv_keepalive_reply(&socket, &mut creds.crypto);

    let mut control2 = TestControl::connect(addrs.control, &token);
    control2.send(&ControlMessage::Ping { nonce: 7 });
    assert_eq!(control2.recv(), ControlMessage::Pong { nonce: 7 });

    send_keepalive(&socket, addrs.udp, &mut creds.crypto);
    expect_no_packet(&socket);

    let fresh = make_creds(5, 505);
    register(&mut control2, 2, 2, &fresh);
    let fresh_socket = bind_udp();
    let mut fresh_crypto = fresh.crypto;
    send_keepalive(&fresh_socket, addrs.udp, &mut fresh_crypto);
    recv_keepalive_reply(&fresh_socket, &mut fresh_crypto);
    server.stop().expect("stop");
}

#[test]
fn control_timeout_deletes_sessions_and_stops_forwarding() {
    let (server, addrs, token) = start_server(
        TokenBucketConfig::default(),
        Duration::from_secs(30),
        Duration::from_millis(300),
    );
    let mut control = TestControl::connect(addrs.control, &token);
    let mut a = make_creds(6, 606);
    let mut b = make_creds(7, 707);
    register(&mut control, 1, 1, &a);
    register(&mut control, 2, 2, &b);
    let socket_a = bind_udp();
    let socket_b = bind_udp();
    send_keepalive(&socket_a, addrs.udp, &mut a.crypto);
    recv_keepalive_reply(&socket_a, &mut a.crypto);
    send_keepalive(&socket_b, addrs.udp, &mut b.crypto);
    recv_keepalive_reply(&socket_b, &mut b.crypto);

    std::thread::sleep(Duration::from_millis(700));
    send_keepalive(&socket_a, addrs.udp, &mut a.crypto);
    expect_no_packet(&socket_a);

    let mut control2 = TestControl::connect(addrs.control, &token);
    let fresh = make_creds(8, 808);
    register(&mut control2, 3, 3, &fresh);
    let fresh_socket = bind_udp();
    let mut fresh_crypto = fresh.crypto;
    send_keepalive(&fresh_socket, addrs.udp, &mut fresh_crypto);
    recv_keepalive_reply(&fresh_socket, &mut fresh_crypto);
    server.stop().expect("stop");
}

#[test]
fn malformed_and_unauthenticated_packets_are_dropped_silently() {
    let (server, addrs, token) = start_server(
        TokenBucketConfig::default(),
        Duration::from_secs(30),
        Duration::from_secs(10),
    );
    let mut control = TestControl::connect(addrs.control, &token);
    let mut creds = make_creds(9, 909);
    register(&mut control, 1, 1, &creds);
    let socket = bind_udp();
    send_keepalive(&socket, addrs.udp, &mut creds.crypto);
    recv_keepalive_reply(&socket, &mut creds.crypto);

    socket.send_to(&[], addrs.udp).expect("empty");
    socket.send_to(&[0xff_u8; 32], addrs.udp).expect("garbage");
    socket
        .send_to(&vec![0_u8; 1500], addrs.udp)
        .expect("oversized");
    expect_no_packet(&socket);

    let mut packet = creds.crypto.encrypt_keepalive().expect("keepalive");
    let last = packet.len() - 1;
    packet[last] ^= 1;
    socket.send_to(&packet, addrs.udp).expect("tampered");
    expect_no_packet(&socket);

    send_keepalive(&socket, addrs.udp, &mut creds.crypto);
    recv_keepalive_reply(&socket, &mut creds.crypto);
    server.stop().expect("stop");
}

#[test]
fn address_updates_only_on_newer_authenticated_counter() {
    let (server, addrs, token) = start_server(
        TokenBucketConfig::default(),
        Duration::from_secs(30),
        Duration::from_secs(10),
    );
    let mut control = TestControl::connect(addrs.control, &token);
    let mut sender = make_creds(10, 1010);
    let mut recipient = make_creds(11, 1111);
    register(&mut control, 1, 1, &sender);
    register(&mut control, 2, 2, &recipient);
    let sender_socket = bind_udp();
    let recipient_socket1 = bind_udp();
    let recipient_socket2 = bind_udp();

    send_keepalive(&sender_socket, addrs.udp, &mut sender.crypto);
    recv_keepalive_reply(&sender_socket, &mut sender.crypto);
    send_keepalive(&recipient_socket1, addrs.udp, &mut recipient.crypto);
    recv_keepalive_reply(&recipient_socket1, &mut recipient.crypto);

    send_keepalive(&recipient_socket2, addrs.udp, &mut recipient.crypto);
    recv_keepalive_reply(&recipient_socket2, &mut recipient.crypto);

    let media = sender
        .crypto
        .encrypt_media(0, 0, false, &[0x77])
        .expect("media");
    sender_socket
        .send_to(&media, addrs.udp)
        .expect("send media");
    recipient_socket2
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");
    let mut buf = [0_u8; 1200];
    let (len, _) = recipient_socket2
        .recv_from(&mut buf)
        .expect("media to updated address");
    let opened = recipient
        .crypto
        .open_packet(&buf[..len], Role::Client)
        .expect("open media");
    assert_eq!(
        opened.body,
        VerifiedBody::Media {
            media_seq: 0,
            stream_id: sender.stream_id,
            eos: false,
            opus_frame: vec![0x77],
        }
    );
    expect_no_packet(&recipient_socket1);
    server.stop().expect("stop");
}
