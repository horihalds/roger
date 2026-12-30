use std::process::{Command, Stdio};

const MAX_URL_LEN: usize = 2048;

pub fn validate_external_url(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty() || value.len() > MAX_URL_LEN {
        return Err("link is empty or too long".to_owned());
    }
    if value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("link contains whitespace or control characters".to_owned());
    }
    let allowed = value.starts_with("https://") || value.starts_with("http://");
    if !allowed {
        return Err("only http and https links can be opened".to_owned());
    }
    let rest = value
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    if rest.is_empty() || rest.starts_with('/') {
        return Err("link has no host".to_owned());
    }
    Ok(value.to_owned())
}

pub fn open_external_url(raw: &str) -> Result<(), String> {
    let url = validate_external_url(raw)?;
    let mut command;
    #[cfg(target_os = "windows")]
    {
        command = Command::new("rundll32.exe");
        command.args(["url.dll,FileProtocolHandler", &url]);
    }
    #[cfg(target_os = "macos")]
    {
        command = Command::new("open");
        command.arg(&url);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        command = Command::new("xdg-open");
        command.arg(&url);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to open link in system browser: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_scheme_is_restricted_to_http_https() {
        assert!(validate_external_url("https://example.com/a?b=c").is_ok());
        assert!(validate_external_url("http://127.0.0.1:8080/").is_ok());
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///etc/passwd").is_err());
        assert!(validate_external_url("https://example.com/\nfoo").is_err());
        assert!(validate_external_url("https://").is_err());
        assert!(validate_external_url("HTTPS://example.com").is_err());
    }
}
