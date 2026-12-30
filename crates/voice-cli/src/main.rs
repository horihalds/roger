use std::env;
use std::net::ToSocketAddrs;
use std::process::ExitCode;
use std::time::Duration;

use voice_engine::EngineError;
use voice_engine::device::{
    DeviceDirection, DeviceInfo, DeviceSelector, list_devices, parse_selector, resolve_device,
};
use voice_engine::loopback::run_loopback;
use voice_engine::talk::{TalkConfig, run_talk};
use voice_protocol::crypto::SessionKeys;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("voice-cli: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), EngineError> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("help") | Some("--help") | Some("-h") => {
            print_help();
            Ok(())
        }
        Some("devices") | Some("list") => list(),
        Some("loopback") => loopback(&args[1..]),
        Some("talk") => talk(&args[1..]),
        Some(other) => Err(EngineError::Usage(format!(
            "unknown command {other:?}; run `voice-cli --help`"
        ))),
    }
}

fn print_help() {
    println!(
        "voice-cli — headless audio/voice test client\n\
         \n\
         Commands:\n\
           devices                     List input/output audio devices\n\
           loopback [options]          Capture -> Opus -> playback loopback\n\
           talk [options]              Encrypted voice client session (backend-issued credentials)\n\
         \n\
         Loopback options:\n\
           --input <selector>          Input device (default, index, id, or name)\n\
           --output <selector>         Output device (default, index, id, or name)\n\
           --duration <seconds>        Stop after N seconds (default: run until Ctrl-C)\n\
         \n\
         Talk options:\n\
           --host <host>               Voice server host/IP (required)\n\
           --port <port>               Voice UDP port (default: 40000)\n\
           --session-id <32 hex>       Session ID issued by backend (required)\n\
           --stream-id <u64>           Per-join stream ID issued by backend (required)\n\
           --c2s-key <64 hex>          Client-to-server key issued by backend (required)\n\
           --s2c-key <64 hex>          Server-to-client key issued by backend (required)\n\
           --input <selector>          Input device (default, index, id, or name)\n\
           --output <selector>         Output device (default, index, id, or name)\n\
           --duration <seconds>        Stop after N seconds (default: run until Ctrl-C)"
    );
}

fn print_device(device: &DeviceInfo) {
    let mut flags = String::new();
    if device.supports_input {
        flags.push('I');
    }
    if device.supports_output {
        flags.push('O');
    }
    if device.is_default_input {
        flags.push_str(" default-in");
    }
    if device.is_default_output {
        flags.push_str(" default-out");
    }
    println!(
        "[{}] host={} id={} name={} ({})",
        device.index, device.host, device.id, device.name, flags
    );
    if let (Some(rate), Some(channels), Some(format)) = (
        device.default_input_rate,
        device.default_input_channels,
        &device.default_input_format,
    ) {
        println!("    default input:  {rate} Hz, {channels} ch, {format}");
    }
    if let (Some(rate), Some(channels), Some(format)) = (
        device.default_output_rate,
        device.default_output_channels,
        &device.default_output_format,
    ) {
        println!("    default output: {rate} Hz, {channels} ch, {format}");
    }
}

fn list() -> Result<(), EngineError> {
    let devices = list_devices()?;
    if devices.is_empty() {
        println!("No audio devices found.");
        return Ok(());
    }
    for device in &devices {
        print_device(device);
    }
    Ok(())
}

fn loopback(args: &[String]) -> Result<(), EngineError> {
    let mut input: Option<String> = None;
    let mut output: Option<String> = None;
    let mut duration: Option<Duration> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--help" | "-h" => {
                print_help();
                return Ok(());
            }
            "--input" => {
                index += 1;
                let value = args.get(index).ok_or_else(|| {
                    EngineError::Usage("--input requires a device selector".into())
                })?;
                input = Some(value.clone());
            }
            "--output" => {
                index += 1;
                let value = args.get(index).ok_or_else(|| {
                    EngineError::Usage("--output requires a device selector".into())
                })?;
                output = Some(value.clone());
            }
            "--duration" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| EngineError::Usage("--duration requires seconds".into()))?;
                let seconds: f64 = value
                    .parse()
                    .map_err(|_| EngineError::Usage(format!("invalid duration {value:?}")))?;
                if !seconds.is_finite() || seconds <= 0.0 {
                    return Err(EngineError::Usage(
                        "--duration must be a positive number of seconds".into(),
                    ));
                }
                duration = Some(Duration::from_secs_f64(seconds));
            }
            other => {
                return Err(EngineError::Usage(format!(
                    "unknown loopback option {other:?}"
                )));
            }
        }
        index += 1;
    }

    let input_selector: DeviceSelector = parse_selector(input.as_deref().unwrap_or("default"));
    let output_selector: DeviceSelector = parse_selector(output.as_deref().unwrap_or("default"));
    let input_info = resolve_device(&input_selector, DeviceDirection::Input)?;
    let output_info = resolve_device(&output_selector, DeviceDirection::Output)?;
    println!("Input device:");
    print_device(&input_info);
    println!("Output device:");
    print_device(&output_info);
    println!("Starting local Opus loopback (Ctrl-C to stop)...");

    run_loopback(&input_selector, &output_selector, duration)
}

fn parse_hex_array<const N: usize>(value: &str, name: &str) -> Result<[u8; N], EngineError> {
    let trimmed = value.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != N * 2 {
        return Err(EngineError::Usage(format!(
            "{name} must be {} hex characters",
            N * 2
        )));
    }
    let mut out = [0_u8; N];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[i * 2])
            .ok_or_else(|| EngineError::Usage(format!("{name} contains non-hex characters")))?;
        let lo = hex_nibble(bytes[i * 2 + 1])
            .ok_or_else(|| EngineError::Usage(format!("{name} contains non-hex characters")))?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn parse_stream_id(value: &str) -> Result<u64, EngineError> {
    let trimmed = value.trim();
    let parsed = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16)
    } else {
        trimmed.parse::<u64>()
    };
    match parsed {
        Ok(id) if id != 0 => Ok(id),
        _ => Err(EngineError::Usage(
            "--stream-id must be a non-zero u64 (decimal or 0x hex)".into(),
        )),
    }
}

fn talk(args: &[String]) -> Result<(), EngineError> {
    let mut host: Option<String> = None;
    let mut port: u16 = 40000;
    let mut session_id: Option<String> = None;
    let mut stream_id: Option<String> = None;
    let mut c2s_key: Option<String> = None;
    let mut s2c_key: Option<String> = None;
    let mut input: Option<String> = None;
    let mut output: Option<String> = None;
    let mut duration: Option<Duration> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let next_value = |index: &mut usize, option: &str| -> Result<String, EngineError> {
            *index += 1;
            args.get(*index)
                .cloned()
                .ok_or_else(|| EngineError::Usage(format!("{option} requires a value")))
        };
        match arg {
            "--help" | "-h" => {
                print_help();
                return Ok(());
            }
            "--host" => host = Some(next_value(&mut index, "--host")?),
            "--port" => {
                let value = next_value(&mut index, "--port")?;
                port = value
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p != 0)
                    .ok_or_else(|| EngineError::Usage(format!("invalid --port {value:?}")))?;
            }
            "--session-id" => session_id = Some(next_value(&mut index, "--session-id")?),
            "--stream-id" => stream_id = Some(next_value(&mut index, "--stream-id")?),
            "--c2s-key" => c2s_key = Some(next_value(&mut index, "--c2s-key")?),
            "--s2c-key" => s2c_key = Some(next_value(&mut index, "--s2c-key")?),
            "--input" => input = Some(next_value(&mut index, "--input")?),
            "--output" => output = Some(next_value(&mut index, "--output")?),
            "--duration" => {
                let value = next_value(&mut index, "--duration")?;
                let seconds: f64 = value
                    .parse()
                    .map_err(|_| EngineError::Usage(format!("invalid duration {value:?}")))?;
                if !seconds.is_finite() || seconds <= 0.0 {
                    return Err(EngineError::Usage(
                        "--duration must be a positive number of seconds".into(),
                    ));
                }
                duration = Some(Duration::from_secs_f64(seconds));
            }
            other => {
                return Err(EngineError::Usage(format!("unknown talk option {other:?}")));
            }
        }
        index += 1;
    }

    let host = host.ok_or_else(|| EngineError::Usage("--host is required".into()))?;
    let session_id_text =
        session_id.ok_or_else(|| EngineError::Usage("--session-id is required".into()))?;
    let stream_id_text =
        stream_id.ok_or_else(|| EngineError::Usage("--stream-id is required".into()))?;
    let c2s_text = c2s_key.ok_or_else(|| EngineError::Usage("--c2s-key is required".into()))?;
    let s2c_text = s2c_key.ok_or_else(|| EngineError::Usage("--s2c-key is required".into()))?;

    let session_id = parse_hex_array::<16>(&session_id_text, "--session-id")?;
    let stream_id = parse_stream_id(&stream_id_text)?;
    let c2s_key = parse_hex_array::<32>(&c2s_text, "--c2s-key")?;
    let s2c_key = parse_hex_array::<32>(&s2c_text, "--s2c-key")?;
    let keys = SessionKeys { c2s_key, s2c_key };

    let mut resolved = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|err| EngineError::Usage(format!("failed to resolve voice server: {err}")))?;
    let server = resolved
        .next()
        .ok_or_else(|| EngineError::Usage("voice server resolved to no address".into()))?;

    let input_selector = parse_selector(input.as_deref().unwrap_or("default"));
    let output_selector = parse_selector(output.as_deref().unwrap_or("default"));
    let input_info = resolve_device(&input_selector, DeviceDirection::Input)?;
    let output_info = resolve_device(&output_selector, DeviceDirection::Output)?;
    println!("Voice server: {server}");
    println!("Input device:");
    print_device(&input_info);
    println!("Output device:");
    print_device(&output_info);
    println!("Starting voice talk session (Ctrl-C to stop)...");

    run_talk(TalkConfig {
        server,
        session_id,
        stream_id,
        keys,
        input: input_selector,
        output: output_selector,
        duration,
    })
}
