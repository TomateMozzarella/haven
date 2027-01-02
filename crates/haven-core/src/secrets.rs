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

/// Sentinel returned to IPC UI clients in place of stored credentials so secrets
/// are never leaked over local IPC read endpoints.
pub const SECRET_REDACTED_SENTINEL: &str = "__HAVEN_SECRET_REDACTED__";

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
            } else {
                return Err(HavenError::Crypto(
                    "Corrupt local secret key file (.haven-machine-key)".into(),
                ));
            }
        } else {
            if let Some(parent) = key_file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut rnd = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut rnd);
            std::fs::write(&key_file, rnd)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&key_file, std::fs::Permissions::from_mode(0o600))?;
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

fn transform_target_secrets(
    target: &mut StorageTarget,
    f: &impl Fn(&str) -> Result<String>,
) -> Result<()> {
    match target {
        StorageTarget::Local { .. } | StorageTarget::Rclone { .. } => {}
        StorageTarget::Smb { password, .. }
        | StorageTarget::Sftp { password, .. }
        | StorageTarget::WebDav { password, .. } => {
            if let Some(ref mut p) = password {
                *p = f(p)?;
            }
        }
        StorageTarget::S3 {
            secret_access_key, ..
        } => {
            *secret_access_key = f(secret_access_key)?;
        }
        StorageTarget::AzureBlob {
            sas_token,
            shared_key,
            ..
        } => {
            if let Some(ref mut s) = sas_token {
                *s = f(s)?;
            }
            if let Some(ref mut k) = shared_key {
                *k = f(k)?;
            }
        }
    }
    Ok(())
}

/// Strictly seal all secrets in a backup job; propagates any sealing error instead of leaving plaintext.
pub fn seal_job(job: &BackupJob) -> Result<BackupJob> {
    let mut out = job.clone();
    if let Some(ref mut p) = out.passphrase {
        *p = seal_secret(p)?;
    }
    transform_target_secrets(&mut out.target, &seal_secret)?;
    if let Some(ref mut rep) = out.replication_target {
        transform_target_secrets(rep, &seal_secret)?;
    }
    Ok(out)
}

/// Unseal all secrets in a backup job loaded from local SQLite.
pub fn unseal_job(job: &BackupJob) -> Result<BackupJob> {
    let mut out = job.clone();
    if let Some(ref mut p) = out.passphrase {
        *p = unseal_secret(p)?;
    }
    transform_target_secrets(&mut out.target, &unseal_secret)?;
    if let Some(ref mut rep) = out.replication_target {
        transform_target_secrets(rep, &unseal_secret)?;
    }
    Ok(out)
}

/// Strictly seal all secrets in application settings (SMTP password, Gotify token, webhook URL).
pub fn seal_settings(settings: &AppSettings) -> Result<AppSettings> {
    let mut out = settings.clone();
    if let Some(ref mut p) = out.smtp.password {
        *p = seal_secret(p)?;
    }
    if let Some(ref mut t) = out.gotify_token {
        *t = seal_secret(t)?;
    }
    if let Some(ref mut w) = out.webhook_url {
        *w = seal_secret(w)?;
    }
    Ok(out)
}

/// Unseal all secrets in application settings loaded from local SQLite.
pub fn unseal_settings(settings: &AppSettings) -> Result<AppSettings> {
    let mut out = settings.clone();
    if let Some(ref mut p) = out.smtp.password {
        *p = unseal_secret(p)?;
    }
    if let Some(ref mut t) = out.gotify_token {
        *t = unseal_secret(t)?;
    }
    if let Some(ref mut w) = out.webhook_url {
        *w = unseal_secret(w)?;
    }
    Ok(out)
}

fn redact_opt(opt: &mut Option<String>) {
    if opt.as_deref().is_some_and(|s| !s.is_empty()) {
        *opt = Some(SECRET_REDACTED_SENTINEL.to_string());
    }
}

fn redact_target(target: &mut StorageTarget) {
    match target {
        StorageTarget::Local { .. } | StorageTarget::Rclone { .. } => {}
        StorageTarget::Smb { password, .. }
        | StorageTarget::Sftp { password, .. }
        | StorageTarget::WebDav { password, .. } => redact_opt(password),
        StorageTarget::S3 {
            secret_access_key, ..
        } => {
            if !secret_access_key.is_empty() {
                *secret_access_key = SECRET_REDACTED_SENTINEL.to_string();
            }
        }
        StorageTarget::AzureBlob {
            sas_token,
            shared_key,
            ..
        } => {
            redact_opt(sas_token);
            redact_opt(shared_key);
        }
    }
}

/// Replace stored secret values with a sentinel before returning jobs over IPC.
pub fn redact_job(job: &BackupJob) -> BackupJob {
    let mut out = job.clone();
    redact_opt(&mut out.passphrase);
    redact_target(&mut out.target);
    if let Some(ref mut rep) = out.replication_target {
        redact_target(rep);
    }
    out
}

/// Replace stored secret values with a sentinel before returning settings over IPC.
pub fn redact_settings(settings: &AppSettings) -> AppSettings {
    let mut out = settings.clone();
    redact_opt(&mut out.smtp.password);
    redact_opt(&mut out.gotify_token);
    redact_opt(&mut out.webhook_url);
    out
}

fn merge_opt(incoming: &mut Option<String>, existing: Option<&str>) {
    if incoming.as_deref() == Some(SECRET_REDACTED_SENTINEL) {
        *incoming = existing.map(|s| s.to_string());
    }
}

/// Check whether two storage targets refer to the exact same endpoint/account identity so
/// redacted credential sentinels are NEVER reused across different servers, buckets, or accounts (S03).
pub fn targets_same_identity(a: &StorageTarget, b: &StorageTarget) -> bool {
    match (a, b) {
        (
            StorageTarget::Local {
                path: p1,
                usb_volume_label: u1,
                ..
            },
            StorageTarget::Local {
                path: p2,
                usb_volume_label: u2,
                ..
            },
        ) => p1.trim().eq_ignore_ascii_case(p2.trim()) && u1 == u2,
        (
            StorageTarget::Smb {
                share_path: s1,
                username: u1,
                domain: d1,
                ..
            },
            StorageTarget::Smb {
                share_path: s2,
                username: u2,
                domain: d2,
                ..
            },
        ) => {
            s1.trim().eq_ignore_ascii_case(s2.trim())
                && u1 == u2
                && d1 == d2
        }
        (
            StorageTarget::Sftp {
                host: h1,
                port: p1,
                username: u1,
                host_key_fingerprint: fp1,
                ..
            },
            StorageTarget::Sftp {
                host: h2,
                port: p2,
                username: u2,
                host_key_fingerprint: fp2,
                ..
            },
        ) => {
            h1.trim().eq_ignore_ascii_case(h2.trim())
                && p1 == p2
                && u1.trim() == u2.trim()
                && fp1 == fp2
        }
        (
            StorageTarget::S3 {
                endpoint: e1,
                region: r1,
                bucket: b1,
                access_key_id: k1,
                ..
            },
            StorageTarget::S3 {
                endpoint: e2,
                region: r2,
                bucket: b2,
                access_key_id: k2,
                ..
            },
        ) => {
            e1.trim().eq_ignore_ascii_case(e2.trim())
                && r1.trim().eq_ignore_ascii_case(r2.trim())
                && b1.trim() == b2.trim()
                && k1.trim() == k2.trim()
        }
        (
            StorageTarget::WebDav {
                url: u1,
                username: n1,
                ..
            },
            StorageTarget::WebDav {
                url: u2,
                username: n2,
                ..
            },
        ) => u1.trim() == u2.trim() && n1 == n2,
        (
            StorageTarget::Rclone {
                remote: r1,
                path: p1,
                ..
            },
            StorageTarget::Rclone {
                remote: r2,
                path: p2,
                ..
            },
        ) => r1.trim() == r2.trim() && p1.trim() == p2.trim(),
        (
            StorageTarget::AzureBlob {
                account: a1,
                container: c1,
                ..
            },
            StorageTarget::AzureBlob {
                account: a2,
                container: c2,
                ..
            },
        ) => a1.trim().eq_ignore_ascii_case(a2.trim()) && c1.trim() == c2.trim(),
        _ => false,
    }
}

fn clear_sentinel_opt(opt: &mut Option<String>) {
    if opt.as_deref() == Some(SECRET_REDACTED_SENTINEL) {
        *opt = None;
    }
}

fn clear_target_sentinels(target: &mut StorageTarget) {
    match target {
        StorageTarget::Local { .. } | StorageTarget::Rclone { .. } => {}
        StorageTarget::Smb { password, .. }
        | StorageTarget::Sftp { password, .. }
        | StorageTarget::WebDav { password, .. } => clear_sentinel_opt(password),
        StorageTarget::S3 {
            secret_access_key, ..
        } => {
            if secret_access_key == SECRET_REDACTED_SENTINEL {
                secret_access_key.clear();
            }
        }
        StorageTarget::AzureBlob {
            sas_token,
            shared_key,
            ..
        } => {
            clear_sentinel_opt(sas_token);
            clear_sentinel_opt(shared_key);
        }
    }
}

pub fn merge_redacted_target(incoming: &mut StorageTarget, existing: Option<&StorageTarget>) {
    let Some(ex) = existing else {
        clear_target_sentinels(incoming);
        return;
    };
    // S03: Refuse to copy stored secrets if the endpoint, host, bucket, account, or username changed!
    if !targets_same_identity(incoming, ex) {
        clear_target_sentinels(incoming);
        return;
    }
    match (incoming, ex) {
        (
            StorageTarget::Smb { password: inc, .. },
            StorageTarget::Smb { password: old, .. },
        )
        | (
            StorageTarget::Sftp { password: inc, .. },
            StorageTarget::Sftp { password: old, .. },
        )
        | (
            StorageTarget::WebDav { password: inc, .. },
            StorageTarget::WebDav { password: old, .. },
        ) => merge_opt(inc, old.as_deref()),
        (
            StorageTarget::S3 {
                secret_access_key: inc,
                ..
            },
            StorageTarget::S3 {
                secret_access_key: old,
                ..
            },
        ) => {
            if inc == SECRET_REDACTED_SENTINEL {
                *inc = old.clone();
            }
        }
        (
            StorageTarget::AzureBlob {
                sas_token: inc_s,
                shared_key: inc_k,
                ..
            },
            StorageTarget::AzureBlob {
                sas_token: old_s,
                shared_key: old_k,
                ..
            },
        ) => {
            merge_opt(inc_s, old_s.as_deref());
            merge_opt(inc_k, old_k.as_deref());
        }
        _ => {}
    }
}

/// Restore sentinel-redacted secrets in an incoming job from the existing persisted job.
pub fn merge_redacted_job(incoming: &BackupJob, existing: Option<&BackupJob>) -> BackupJob {
    let mut out = incoming.clone();
    if let Some(ex) = existing {
        merge_opt(&mut out.passphrase, ex.passphrase.as_deref());
        merge_redacted_target(&mut out.target, Some(&ex.target));
        if let Some(ref mut rep) = out.replication_target {
            merge_redacted_target(rep, ex.replication_target.as_ref());
        }
    } else {
        clear_sentinel_opt(&mut out.passphrase);
        clear_target_sentinels(&mut out.target);
        if let Some(ref mut rep) = out.replication_target {
            clear_target_sentinels(rep);
        }
    }
    out
}

/// Restore sentinel-redacted secrets in incoming settings from existing persisted settings,
/// ONLY when the corresponding server/user identity still matches (K03).
pub fn merge_redacted_settings(
    incoming: &AppSettings,
    existing: Option<&AppSettings>,
) -> AppSettings {
    let mut out = incoming.clone();
    if let Some(ex) = existing {
        let same_smtp = out.smtp.host.trim().eq_ignore_ascii_case(ex.smtp.host.trim())
            && out.smtp.port == ex.smtp.port
            && out.smtp.username == ex.smtp.username;
        if same_smtp {
            merge_opt(&mut out.smtp.password, ex.smtp.password.as_deref());
        } else {
            clear_sentinel_opt(&mut out.smtp.password);
        }

        let same_gotify = out.gotify_url.as_deref().map(str::trim)
            == ex.gotify_url.as_deref().map(str::trim);
        if same_gotify {
            merge_opt(&mut out.gotify_token, ex.gotify_token.as_deref());
        } else {
            clear_sentinel_opt(&mut out.gotify_token);
        }

        merge_opt(&mut out.webhook_url, ex.webhook_url.as_deref());
    } else {
        clear_sentinel_opt(&mut out.smtp.password);
        clear_sentinel_opt(&mut out.gotify_token);
        clear_sentinel_opt(&mut out.webhook_url);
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
