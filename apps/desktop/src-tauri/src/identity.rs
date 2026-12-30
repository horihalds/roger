use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signer, SigningKey};
use serde::Serialize;

use crate::util::{decode_hex_exact, encode_hex};

const LOGIN_CONTEXT: &[u8] = b"roger-auth-v1\0login\0";
const REGISTER_CONTEXT: &[u8] = b"roger-auth-v1\0register\0";
const IDENTITY_FILE: &str = "identity.key";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IdentityStatus {
    pub exists: bool,
    pub public_key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityExport {
    pub public_key: String,
    pub private_key: String,
}

fn identity_path(data_dir: &Path) -> PathBuf {
    data_dir.join(IDENTITY_FILE)
}

fn ensure_data_dir(data_dir: &Path) -> Result<(), String> {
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

fn write_new_secret(path: &Path, secret: &[u8; 32]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "invalid identity path".to_owned())?;
    ensure_data_dir(parent)?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            "an identity already exists on this machine".to_owned()
        } else {
            format!("failed to write identity file: {err}")
        }
    })?;
    file.write_all(secret)
        .map_err(|err| format!("failed to write identity file: {err}"))?;
    file.sync_all()
        .map_err(|err| format!("failed to sync identity file: {err}"))?;
    Ok(())
}

fn read_secret(path: &Path) -> Result<[u8; 32], String> {
    let bytes = fs::read(path).map_err(|err| format!("failed to read identity file: {err}"))?;
    if bytes.len() != 32 {
        return Err("identity file is corrupt (expected 32 bytes)".to_owned());
    }
    let mut secret = [0_u8; 32];
    secret.copy_from_slice(&bytes);
    Ok(secret)
}

fn load_signing_key(data_dir: &Path) -> Result<SigningKey, String> {
    let path = identity_path(data_dir);
    if !path.is_file() {
        return Err("no Ed25519 identity exists on this machine".to_owned());
    }
    let mut secret = read_secret(&path)?;
    let key = SigningKey::from_bytes(&secret);
    secret.fill(0);
    Ok(key)
}

pub fn identity_status(data_dir: &Path) -> Result<IdentityStatus, String> {
    let path = identity_path(data_dir);
    if !path.exists() {
        return Ok(IdentityStatus {
            exists: false,
            public_key: None,
        });
    }
    let key = load_signing_key(data_dir)?;
    Ok(IdentityStatus {
        exists: true,
        public_key: Some(encode_hex(&key.verifying_key().to_bytes())),
    })
}

pub fn generate_identity(data_dir: &Path) -> Result<IdentityStatus, String> {
    let path = identity_path(data_dir);
    if path.exists() {
        return Err("an identity already exists on this machine".to_owned());
    }
    let mut secret = [0_u8; 32];
    getrandom::fill(&mut secret).map_err(|err| format!("random source failed: {err}"))?;
    let key = SigningKey::from_bytes(&secret);
    let public_key = encode_hex(&key.verifying_key().to_bytes());
    let result = write_new_secret(&path, &secret);
    secret.fill(0);
    result?;
    Ok(IdentityStatus {
        exists: true,
        public_key: Some(public_key),
    })
}

pub fn import_identity(data_dir: &Path, private_key_hex: &str) -> Result<IdentityStatus, String> {
    let mut bytes = decode_hex_exact(private_key_hex.trim(), 32, "privateKey")?;
    let mut secret = [0_u8; 32];
    secret.copy_from_slice(&bytes);
    bytes.fill(0);
    let key = SigningKey::from_bytes(&secret);
    let public_key = encode_hex(&key.verifying_key().to_bytes());
    let result = write_new_secret(&identity_path(data_dir), &secret);
    secret.fill(0);
    result?;
    Ok(IdentityStatus {
        exists: true,
        public_key: Some(public_key),
    })
}

pub fn export_identity(data_dir: &Path) -> Result<IdentityExport, String> {
    let key = load_signing_key(data_dir)?;
    let public_key = encode_hex(&key.verifying_key().to_bytes());
    let mut secret = key.to_bytes();
    let private_key = encode_hex(&secret);
    secret.fill(0);
    Ok(IdentityExport {
        public_key,
        private_key,
    })
}

pub fn sign_challenge(
    data_dir: &Path,
    purpose: &str,
    challenge_hex: &str,
) -> Result<String, String> {
    let context: &[u8] = match purpose {
        "login" => LOGIN_CONTEXT,
        "register" => REGISTER_CONTEXT,
        _ => return Err("purpose must be login or register".to_owned()),
    };
    let challenge = decode_hex_exact(challenge_hex, 32, "challenge")?;
    let key = load_signing_key(data_dir)?;
    let mut payload = Vec::with_capacity(context.len() + challenge.len());
    payload.extend_from_slice(context);
    payload.extend_from_slice(&challenge);
    let signature = key.sign(&payload);
    Ok(encode_hex(&signature.to_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir() -> PathBuf {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("roger-identity-test-{}-{id}", std::process::id()))
    }

    #[test]
    fn generate_sign_and_export_roundtrip() {
        let dir = temp_dir();
        assert!(!identity_status(&dir).expect("status").exists);
        let status = generate_identity(&dir).expect("generate");
        assert!(status.exists);
        let public_key = status.public_key.expect("public key");
        assert_eq!(public_key.len(), 64);
        assert!(generate_identity(&dir).is_err());

        let challenge = "ab".repeat(32);
        let signature_hex = sign_challenge(&dir, "login", &challenge).expect("sign");
        let signature_bytes = decode_hex_exact(&signature_hex, 64, "signature").expect("sig hex");
        let mut signature_array = [0_u8; 64];
        signature_array.copy_from_slice(&signature_bytes);
        let signature = Signature::from_bytes(&signature_array);
        let pub_bytes = decode_hex_exact(&public_key, 32, "public key").expect("pub hex");
        let mut pub_array = [0_u8; 32];
        pub_array.copy_from_slice(&pub_bytes);
        let verifying_key = VerifyingKey::from_bytes(&pub_array).expect("verifying key");
        let mut payload = Vec::from(LOGIN_CONTEXT);
        payload
            .extend_from_slice(&decode_hex_exact(&challenge, 32, "challenge").expect("challenge"));
        assert!(verifying_key.verify(&payload, &signature).is_ok());
        assert!(sign_challenge(&dir, "other", &challenge).is_err());

        let exported = export_identity(&dir).expect("export");
        let other_dir = temp_dir();
        let imported = import_identity(&other_dir, &exported.private_key).expect("import");
        assert_eq!(imported.public_key.as_deref(), Some(public_key.as_str()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join(IDENTITY_FILE))
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        for d in [dir, other_dir] {
            let _ = fs::remove_dir_all(d);
        }
    }
}
