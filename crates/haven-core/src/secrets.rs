use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;
use std::path::PathBuf;

use crate::error::{HavenError, Result};
use crate::model::{AppSettings, BackupJob, StorageTarget};
use crate::{default_data_dir, is_portable_mode};

const PREFIX_DPAPI: &str = "dpapi:";
const PREFIX_SEALED: &str = "sealed:";
const NONCE_LEN: usize = 24;

/// Seal a sensitive credential for local SQLite storage.
/// - On installed Windows systems: protected via Win32 DPAPI (`CryptProtectData`).
/// - On Linux or in Portable Mode: encrypted with XChaCha20-Poly1305 using a machine-bound key.
///
/// Empty or already-sealed strings are returned unchanged.
pub fn seal_secret(plain: &str) -> Result<String> {
    if plain.is_empty() || plain.starts_with(PREFIX_DPAPI) || plain.starts_with(PREFIX_SEALED) {
        return Ok(plain.to_string());
    }

    #[cfg(target_os = "windows")]
    if !is_portable_mode() {
        return dpapi_protect(plain.as_bytes());
    }

    local_xchacha_seal(plain.as_bytes())
}

/// Unseal a credential read from SQLite. Legacy plaintext values (without prefix)
/// are returned unchanged so upgrades from v0.1/v0.2 migrate transparently.
pub fn unseal_secret(stored: &str) -> Result<String> {
    if stored.is_empty() {
        return Ok(String::new());
    }
    if let Some(b64) = stored.strip_prefix(PREFIX_DPAPI) {
        #[cfg(target_os = "windows")]
        {
            let plain = dpapi_unprotect(b64)?;
            return String::from_utf8(plain)
                .map_err(|e| HavenError::Crypto(format!("Invalid UTF-8 in DPAPI secret: {e}")));
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = b64;
            return Err(HavenError::Crypto(
                "Cannot decrypt Windows DPAPI secret on non-Windows host".into(),
            ));
        }
    }
    if let Some(b64) = stored.strip_prefix(PREFIX_SEALED) {
        let plain = local_xchacha_unseal(b64)?;
        return String::from_utf8(plain)
            .map_err(|e| HavenError::Crypto(format!("Invalid UTF-8 in sealed secret: {e}")));
    }
    // Legacy plaintext value from v0.1/v0.2
    Ok(stored.to_string())
}

fn machine_key_path() -> PathBuf {
    default_data_dir().join(".haven-machine-key")
}

fn derive_machine_key() -> Result<[u8; 32]> {
    let mut seed = Vec::with_capacity(64);
    seed.extend_from_slice(b"haven-local-secrets-v1:");
    if let Ok(mid) = std::fs::read_to_string("/etc/machine-id") {
        let mid = mid.trim();
        if !mid.is_empty() {
            seed.extend_from_slice(mid.as_bytes());
        }
    }
    if is_portable_mode() || seed.len() == b"haven-local-secrets-v1:".len() {
        let key_file = machine_key_path();
        if let Ok(bytes) = std::fs::read(&key_file) {
            if bytes.len() == 32 {
                seed.extend_from_slice(&bytes);
            }
        } else {
            if let Some(parent) = key_file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let mut rnd = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut rnd);
            std::fs::write(&key_file, rnd)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600));
            }
            seed.extend_from_slice(&rnd);
        }
    }
    Ok(*blake3::hash(&seed).as_bytes())
}

fn local_xchacha_seal(plain: &[u8]) -> Result<String> {
    let key = derive_machine_key()?;
    let cipher = XChaCha20Poly1305::new((&key).into());
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = XNonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(nonce, plain)
        .map_err(|_| HavenError::Crypto("Failed to seal local secret".into()))?;
    let mut combined = Vec::with_capacity(NONCE_LEN + ct.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&ct);
    Ok(format!("{PREFIX_SEALED}{}", B64.encode(combined)))
}

fn local_xchacha_unseal(b64: &str) -> Result<Vec<u8>> {
    let raw = B64
        .decode(b64)
        .map_err(|e| HavenError::Crypto(format!("Invalid sealed secret base64: {e}")))?;
    if raw.len() <= NONCE_LEN {
        return Err(HavenError::Crypto("Sealed secret payload truncated".into()));
    }
    let (nonce_bytes, ct) = raw.split_at(NONCE_LEN);
    let key = derive_machine_key()?;
    let cipher = XChaCha20Poly1305::new((&key).into());
    cipher
        .decrypt(XNonce::from_slice(nonce_bytes), ct)
        .map_err(|_| HavenError::Crypto("Failed to unseal local secret".into()))
}

#[cfg(target_os = "windows")]
fn dpapi_protect(plain: &[u8]) -> Result<String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err(HavenError::Crypto("Windows DPAPI CryptProtectData failed".into()));
    }
    let bytes = unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let owned = slice.to_vec();
        LocalFree(out_blob.pbData as _);
        owned
    };
    Ok(format!("{PREFIX_DPAPI}{}", B64.encode(bytes)))
}

#[cfg(target_os = "windows")]
fn dpapi_unprotect(b64: &str) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let raw = B64
        .decode(b64)
        .map_err(|e| HavenError::Crypto(format!("Invalid DPAPI base64: {e}")))?;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: raw.len() as u32,
        pbData: raw.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err(HavenError::Crypto("Windows DPAPI CryptUnprotectData failed".into()));
    }
    let bytes = unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let owned = slice.to_vec();
        LocalFree(out_blob.pbData as _);
        owned
    };
    Ok(bytes)
}

fn transform_target_secrets(target: &mut StorageTarget, f: impl Fn(&str) -> Result<String>) {
    match target {
        StorageTarget::Local { .. } | StorageTarget::Rclone { .. } => {}
        StorageTarget::Smb { password, .. }
        | StorageTarget::Sftp { password, .. }
        | StorageTarget::WebDav { password, .. } => {
            if let Some(ref mut p) = password {
                if let Ok(next) = f(p) {
                    *p = next;
                }
            }
        }
        StorageTarget::S3 {
            secret_access_key, ..
        } => {
            if let Ok(next) = f(secret_access_key) {
                *secret_access_key = next;
            }
        }
        StorageTarget::AzureBlob {
            sas_token,
            shared_key,
            ..
        } => {
            if let Some(ref mut s) = sas_token {
                if let Ok(next) = f(s) {
                    *s = next;
                }
            }
            if let Some(ref mut k) = shared_key {
                if let Ok(next) = f(k) {
                    *k = next;
                }
            }
        }
    }
}

pub fn seal_job(job: &BackupJob) -> BackupJob {
    let mut out = job.clone();
    if let Some(ref mut p) = out.passphrase {
        if let Ok(sealed) = seal_secret(p) {
            *p = sealed;
        }
    }
    transform_target_secrets(&mut out.target, seal_secret);
    if let Some(ref mut rep) = out.replication_target {
        transform_target_secrets(rep, seal_secret);
    }
    out
}

pub fn unseal_job(job: &BackupJob) -> BackupJob {
    let mut out = job.clone();
    if let Some(ref mut p) = out.passphrase {
        if let Ok(plain) = unseal_secret(p) {
            *p = plain;
        }
    }
    transform_target_secrets(&mut out.target, unseal_secret);
    if let Some(ref mut rep) = out.replication_target {
        transform_target_secrets(rep, unseal_secret);
    }
    out
}

pub fn seal_settings(settings: &AppSettings) -> AppSettings {
    let mut out = settings.clone();
    if let Some(ref mut p) = out.smtp.password {
        if let Ok(sealed) = seal_secret(p) {
            *p = sealed;
        }
    }
    out
}

pub fn unseal_settings(settings: &AppSettings) -> AppSettings {
    let mut out = settings.clone();
    if let Some(ref mut p) = out.smtp.password {
        if let Ok(plain) = unseal_secret(p) {
            *p = plain;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_unseal_roundtrip_and_legacy_plaintext() {
        let original = "s3cr3t-passphrase!§$%&";
        let sealed = seal_secret(original).unwrap();
        assert_ne!(sealed, original);
        assert!(sealed.starts_with(PREFIX_SEALED) || sealed.starts_with(PREFIX_DPAPI));
        assert_eq!(seal_secret(&sealed).unwrap(), sealed);
        assert_eq!(unseal_secret(&sealed).unwrap(), original);
        assert_eq!(unseal_secret("legacy-plaintext-pw").unwrap(), "legacy-plaintext-pw");
        assert_eq!(seal_secret("").unwrap(), "");
    }
}
