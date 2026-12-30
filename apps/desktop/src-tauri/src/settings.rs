use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const SETTINGS_FILE: &str = "settings.json";
const MAX_DEVICE_ID_LEN: usize = 512;
const MAX_URL_LEN: usize = 512;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    #[serde(default)]
    pub server_url: Option<String>,
    #[serde(default)]
    pub last_channel_id: Option<String>,
    #[serde(default)]
    pub input_device_id: Option<String>,
    #[serde(default)]
    pub output_device_id: Option<String>,
    #[serde(default)]
    pub per_user_volumes: BTreeMap<String, f32>,
}

fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join(SETTINGS_FILE)
}

fn ensure_dir(data_dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(data_dir)
            .map_err(|err| format!("failed to create app data directory: {err}"))?;
        let _ = fs::set_permissions(data_dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(data_dir)
            .map_err(|err| format!("failed to create app data directory: {err}"))?;
    }
    Ok(())
}

fn valid_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 19
        && !raw.starts_with('0')
        && raw.bytes().all(|byte| byte.is_ascii_digit())
}

fn valid_device_id(raw: &str) -> bool {
    !raw.is_empty() && raw.len() <= MAX_DEVICE_ID_LEN && !raw.chars().any(|c| c.is_control())
}

pub fn validate_server_url(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_URL_LEN {
        return Err("server URL is required and must be at most 512 characters".to_owned());
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("server URL must not contain whitespace or control characters".to_owned());
    }
    let (scheme, rest) = if let Some(rest) = value.strip_prefix("https://") {
        ("https", rest)
    } else if let Some(rest) = value.strip_prefix("http://") {
        ("http", rest)
    } else {
        return Err("server URL must start with https:// (or http:// for localhost)".to_owned());
    };
    if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
        return Err(
            "server URL must be <scheme>://<host>[:port] without path, query or credentials"
                .to_owned(),
        );
    }
    let (host, port) = if let Some(inside) = rest.strip_prefix('[') {
        let end = inside
            .find(']')
            .ok_or_else(|| "server URL has an invalid IPv6 host".to_owned())?;
        let host = &inside[..end];
        if host.is_empty() {
            return Err("server URL has an invalid IPv6 host".to_owned());
        }
        let suffix = &inside[end + 1..];
        if suffix.is_empty() {
            (host, None)
        } else {
            let port = suffix
                .strip_prefix(':')
                .ok_or_else(|| "server URL has an invalid port".to_owned())?;
            (host, Some(port))
        }
    } else if let Some((host, port)) = rest.split_once(':') {
        if host.is_empty() || port.is_empty() {
            return Err("server URL has an invalid host or port".to_owned());
        }
        (host, Some(port))
    } else {
        (rest, None)
    };
    if let Some(port) = port {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err("server URL has an invalid port".to_owned());
        }
        let parsed: u32 = port
            .parse()
            .map_err(|_| "server URL has an invalid port".to_owned())?;
        if parsed == 0 || parsed > 65_535 {
            return Err("server URL port must be between 1 and 65535".to_owned());
        }
    }
    if scheme == "http"
        && !matches!(
            host.to_ascii_lowercase().as_str(),
            "localhost" | "127.0.0.1"
        )
    {
        return Err(
            "http:// is only allowed for localhost or 127.0.0.1; use https:// for remote servers"
                .to_owned(),
        );
    }
    Ok(value.to_owned())
}

pub fn validate_settings(settings: &Settings) -> Result<Settings, String> {
    let server_url = match &settings.server_url {
        Some(raw) => Some(validate_server_url(raw)?),
        None => None,
    };
    if let Some(channel_id) = &settings.last_channel_id
        && !valid_id(channel_id)
    {
        return Err("lastChannelId is invalid".to_owned());
    }
    for device in [&settings.input_device_id, &settings.output_device_id] {
        if let Some(id) = device
            && !valid_device_id(id)
        {
            return Err("device id is invalid".to_owned());
        }
    }
    if settings.per_user_volumes.len() > 5_000 {
        return Err("too many per-user volume entries".to_owned());
    }
    for (stream_id, volume) in &settings.per_user_volumes {
        if !valid_id(stream_id) {
            return Err("per-user volume stream id is invalid".to_owned());
        }
        if !volume.is_finite() || *volume < 0.0 || *volume > 4.0 {
            return Err("per-user volume must be between 0 and 4".to_owned());
        }
    }
    Ok(Settings {
        server_url,
        last_channel_id: settings.last_channel_id.clone(),
        input_device_id: settings.input_device_id.clone(),
        output_device_id: settings.output_device_id.clone(),
        per_user_volumes: settings.per_user_volumes.clone(),
    })
}

pub fn load_settings(data_dir: &Path) -> Result<Settings, String> {
    let path = settings_path(data_dir);
    if !path.exists() {
        return Ok(Settings::default());
    }
    let text =
        fs::read_to_string(&path).map_err(|err| format!("failed to read settings: {err}"))?;
    let parsed: Settings =
        serde_json::from_str(&text).map_err(|err| format!("settings file is invalid: {err}"))?;
    validate_settings(&parsed)
}

pub fn save_settings(data_dir: &Path, settings: &Settings) -> Result<Settings, String> {
    let valid = validate_settings(settings)?;
    ensure_dir(data_dir)?;
    let json = serde_json::to_vec_pretty(&valid)
        .map_err(|err| format!("failed to encode settings: {err}"))?;
    let path = settings_path(data_dir);
    let tmp = data_dir.join(format!(".settings.{}.tmp", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&tmp)
        .map_err(|err| format!("failed to write settings: {err}"))?;
    file.write_all(&json)
        .map_err(|err| format!("failed to write settings: {err}"))?;
    file.sync_all()
        .map_err(|err| format!("failed to sync settings: {err}"))?;
    drop(file);
    fs::rename(&tmp, &path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("failed to save settings: {err}")
    })?;
    Ok(valid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validation_requires_https_without_path() {
        assert_eq!(
            validate_server_url("https://chat.example.com").expect("valid"),
            "https://chat.example.com"
        );
        assert_eq!(
            validate_server_url("https://10.0.0.5:8443").expect("valid"),
            "https://10.0.0.5:8443"
        );
        assert_eq!(
            validate_server_url("http://localhost:8443").expect("local http valid"),
            "http://localhost:8443"
        );
        assert_eq!(
            validate_server_url("http://127.0.0.1:8443").expect("local http valid"),
            "http://127.0.0.1:8443"
        );
        assert!(validate_server_url("http://chat.example.com").is_err());
        assert!(validate_server_url("http://10.0.0.5:8443").is_err());
        assert!(validate_server_url("https://chat.example.com/path").is_err());
        assert!(validate_server_url("https://chat.example.com:99999").is_err());
        assert!(validate_server_url("https://user@chat.example.com").is_err());
    }

    #[test]
    fn settings_roundtrip_and_validation() {
        let dir = std::env::temp_dir().join(format!("roger-settings-test-{}", std::process::id()));
        let mut settings = Settings {
            server_url: Some("https://chat.example.com".to_owned()),
            last_channel_id: Some("12".to_owned()),
            input_device_id: Some("dev-in".to_owned()),
            output_device_id: Some("dev-out".to_owned()),
            ..Settings::default()
        };
        settings.per_user_volumes.insert("42".to_owned(), 1.5);
        save_settings(&dir, &settings).expect("save");
        assert_eq!(load_settings(&dir).expect("load"), settings);
        settings.per_user_volumes.insert("43".to_owned(), 9.0);
        assert!(validate_settings(&settings).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
