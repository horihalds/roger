//! Voice UDP forwarder binary.

use std::env;
use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::time::Duration;

use voice_protocol::TokenBucketConfig;
use voice_server::{
    DEFAULT_CONTROL_TIMEOUT_MS, DEFAULT_RATE_LIMIT_BURST, DEFAULT_RATE_LIMIT_PPS,
    DEFAULT_SESSION_IDLE_MS, ServerConfig, ServerError, VoiceServer, parse_duration_ms, parse_port,
    parse_positive_u32,
};

fn run() -> Result<(), ServerError> {
    let udp_port = parse_port(env::var("VOICE_PORT").ok(), "VOICE_PORT", 40000)?;
    let control_port = parse_port(
        env::var("VOICE_CONTROL_PORT").ok(),
        "VOICE_CONTROL_PORT",
        40001,
    )?;
    let token = env::var("VOICE_CONTROL_TOKEN").map_err(|_| {
        ServerError::Configuration(
            "VOICE_CONTROL_TOKEN is required (128 hex characters / 64 random bytes)".to_owned(),
        )
    })?;
    let udp_bind = SocketAddr::from((Ipv4Addr::UNSPECIFIED, udp_port));
    let control_bind = SocketAddr::from((Ipv4Addr::UNSPECIFIED, control_port));
    let mut config = ServerConfig::new(udp_bind, control_bind, &token)?;
    config.session_idle_timeout = parse_duration_ms(
        env::var("VOICE_SESSION_IDLE_MS").ok(),
        "VOICE_SESSION_IDLE_MS",
        DEFAULT_SESSION_IDLE_MS,
    )?;
    config.control_timeout = parse_duration_ms(
        env::var("VOICE_CONTROL_TIMEOUT_MS").ok(),
        "VOICE_CONTROL_TIMEOUT_MS",
        DEFAULT_CONTROL_TIMEOUT_MS,
    )?;
    config.rate_limit = TokenBucketConfig {
        packets_per_second: parse_positive_u32(
            env::var("VOICE_RATE_LIMIT_PPS").ok(),
            "VOICE_RATE_LIMIT_PPS",
            DEFAULT_RATE_LIMIT_PPS,
        )?,
        burst_packets: parse_positive_u32(
            env::var("VOICE_RATE_LIMIT_BURST").ok(),
            "VOICE_RATE_LIMIT_BURST",
            DEFAULT_RATE_LIMIT_BURST,
        )?,
    };
    let server = VoiceServer::start(config)?;
    let addrs = server.addrs();
    eprintln!(
        "voice-server: listening on udp {}, private control tcp {}",
        addrs.udp, addrs.control
    );
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("voice-server: {err}");
            ExitCode::FAILURE
        }
    }
}
