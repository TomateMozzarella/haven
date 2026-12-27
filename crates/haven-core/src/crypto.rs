use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce as AesNonce,
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::{HavenError, Result};
use crate::model::CipherSuite;

const SALT_LEN: usize = 32;
const KEY_LEN: usize = 32;
const AES_NONCE_LEN: usize = 12;
const XCHACHA_NONCE_LEN: usize = 24;

/// Magic header for encrypted Haven blobs: "HVNC" + version byte (1) + cipher id (1=AES, 2=XChaCha)
const MAGIC: &[u8; 4] = b"HVNC";
const FORMAT_VERSION: u8 = 1;

/// Repository key material stored in `repo.json` (contains ONLY the salt & KDF params, never the key).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoKeyHeader {
    pub version: u32,
    pub cipher: CipherSuite,
    pub salt_b64: String,
    pub kdf_mem_kib: u32,
    pub kdf_iterations: u32,
    pub kdf_parallelism: u32,
    /// Encrypted verification canary so wrong passphrases fail fast.
    pub canary_b64: String,
}

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct MasterKey {
    bytes: [u8; KEY_LEN],
    #[zeroize(skip)]
    cipher: CipherSuite,
}

impl MasterKey {
    pub fn derive(
        passphrase: &str,
        salt: &[u8],
        cipher: CipherSuite,
        mem_kib: u32,
        iterations: u32,
        parallelism: u32,
    ) -> Result<Self> {
        let params = Params::new(mem_kib, iterations, parallelism, Some(KEY_LEN))
            .map_err(|e| HavenError::Crypto(format!("Invalid Argon2 params: {e}")))?;
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut bytes = [0u8; KEY_LEN];
        argon2
            .hash_password_into(passphrase.as_bytes(), salt, &mut bytes)
            .map_err(|e| HavenError::Crypto(format!("Argon2id derivation failed: {e}")))?;
        Ok(Self { bytes, cipher })
    }

    pub fn create_repo_header(passphrase: &str, cipher: CipherSuite) -> Result<(RepoKeyHeader, Self)> {
        let mut salt = [0u8; SALT_LEN];
        OsRng.fill_bytes(&mut salt);
        // Balanced strong Argon2id parameters (64 MiB, 3 iterations, 1 lane)
        let mem_kib = 65_536;
        let iterations = 3;
        let parallelism = 1;
        let key = Self::derive(passphrase, &salt, cipher, mem_kib, iterations, parallelism)?;
        let canary = key.encrypt(b"HAVEN-REPO-CANARY-V1")?;
        let header = RepoKeyHeader {
            version: 1,
            cipher,
            salt_b64: B64.encode(salt),
            kdf_mem_kib: mem_kib,
            kdf_iterations: iterations,
            kdf_parallelism: parallelism,
            canary_b64: B64.encode(canary),
        };
        Ok((header, key))
    }

    pub fn unlock_repo_header(passphrase: &str, header: &RepoKeyHeader) -> Result<Self> {
        let salt = B64
            .decode(&header.salt_b64)
            .map_err(|e| HavenError::Crypto(format!("Invalid salt encoding: {e}")))?;
        let key = Self::derive(
            passphrase,
            &salt,
            header.cipher,
            header.kdf_mem_kib,
            header.kdf_iterations,
            header.kdf_parallelism,
        )?;
        let canary_ct = B64
            .decode(&header.canary_b64)
            .map_err(|e| HavenError::Crypto(format!("Invalid canary encoding: {e}")))?;
        let plain = key
            .decrypt(&canary_ct)
            .map_err(|_| HavenError::Crypto("Incorrect repository passphrase".into()))?;
        if plain.as_slice() != b"HAVEN-REPO-CANARY-V1" {
            return Err(HavenError::Crypto("Repository canary mismatch".into()));
        }
        Ok(key)
    }

    pub fn cipher(&self) -> CipherSuite {
        self.cipher
    }

    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        match self.cipher {
            CipherSuite::Aes256Gcm => {
                let cipher = Aes256Gcm::new_from_slice(&self.bytes)
                    .map_err(|e| HavenError::Crypto(e.to_string()))?;
                let mut nonce_bytes = [0u8; AES_NONCE_LEN];
                OsRng.fill_bytes(&mut nonce_bytes);
                let nonce = AesNonce::from_slice(&nonce_bytes);
                let ct = cipher
                    .encrypt(nonce, plaintext)
                    .map_err(|e| HavenError::Crypto(format!("AES-256-GCM encrypt failed: {e}")))?;
                let mut out = Vec::with_capacity(6 + AES_NONCE_LEN + ct.len());
                out.extend_from_slice(MAGIC);
                out.push(FORMAT_VERSION);
                out.push(1);
                out.extend_from_slice(&nonce_bytes);
                out.extend_from_slice(&ct);
                Ok(out)
            }
            CipherSuite::XChaCha20Poly1305 => {
                let cipher = XChaCha20Poly1305::new_from_slice(&self.bytes)
                    .map_err(|e| HavenError::Crypto(e.to_string()))?;
                let mut nonce_bytes = [0u8; XCHACHA_NONCE_LEN];
                OsRng.fill_bytes(&mut nonce_bytes);
                let nonce = XNonce::from_slice(&nonce_bytes);
                let ct = cipher
                    .encrypt(nonce, plaintext)
                    .map_err(|e| HavenError::Crypto(format!("XChaCha20 encrypt failed: {e}")))?;
                let mut out = Vec::with_capacity(6 + XCHACHA_NONCE_LEN + ct.len());
                out.extend_from_slice(MAGIC);
                out.push(FORMAT_VERSION);
                out.push(2);
                out.extend_from_slice(&nonce_bytes);
                out.extend_from_slice(&ct);
                Ok(out)
            }
        }
    }

    pub fn decrypt(&self, blob: &[u8]) -> Result<Vec<u8>> {
        if blob.len() < 6 || &blob[..4] != MAGIC {
            return Err(HavenError::Crypto("Invalid Haven encrypted blob header".into()));
        }
        let version = blob[4];
        if version != FORMAT_VERSION {
            return Err(HavenError::Crypto(format!("Unsupported blob version: {version}")));
        }
        let cipher_id = blob[5];
        match cipher_id {
            1 => {
                if blob.len() < 6 + AES_NONCE_LEN + 16 {
                    return Err(HavenError::Crypto("Truncated AES-256-GCM payload".into()));
                }
                let cipher = Aes256Gcm::new_from_slice(&self.bytes)
                    .map_err(|e| HavenError::Crypto(e.to_string()))?;
                let nonce = AesNonce::from_slice(&blob[6..6 + AES_NONCE_LEN]);
                cipher
                    .decrypt(nonce, &blob[6 + AES_NONCE_LEN..])
                    .map_err(|_| HavenError::Crypto("Decryption failed (wrong key or tampered data)".into()))
            }
            2 => {
                if blob.len() < 6 + XCHACHA_NONCE_LEN + 16 {
                    return Err(HavenError::Crypto("Truncated XChaCha20 payload".into()));
                }
                let cipher = XChaCha20Poly1305::new_from_slice(&self.bytes)
                    .map_err(|e| HavenError::Crypto(e.to_string()))?;
                let nonce = XNonce::from_slice(&blob[6..6 + XCHACHA_NONCE_LEN]);
                cipher
                    .decrypt(nonce, &blob[6 + XCHACHA_NONCE_LEN..])
                    .map_err(|_| HavenError::Crypto("Decryption failed (wrong key or tampered data)".into()))
            }
            other => Err(HavenError::Crypto(format!("Unknown cipher id: {other}"))),
        }
    }
}

/// Encrypt an arbitrary JSON payload with a passphrase (used for encrypted settings export/import).
pub fn encrypt_with_passphrase(passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut salt = [0u8; SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let key = MasterKey::derive(passphrase, &salt, CipherSuite::XChaCha20Poly1305, 32_768, 2, 1)?;
    let ct = key.encrypt(plaintext)?;
    let mut out = Vec::with_capacity(SALT_LEN + ct.len());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn decrypt_with_passphrase(passphrase: &str, data: &[u8]) -> Result<Vec<u8>> {
    if data.len() <= SALT_LEN {
        return Err(HavenError::Crypto("Encrypted bundle too short".into()));
    }
    let salt = &data[..SALT_LEN];
    let key = MasterKey::derive(passphrase, salt, CipherSuite::XChaCha20Poly1305, 32_768, 2, 1)?;
    key.decrypt(&data[SALT_LEN..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_aes_and_xchacha() {
        for cipher in [CipherSuite::Aes256Gcm, CipherSuite::XChaCha20Poly1305] {
            let (header, key) = MasterKey::create_repo_header("super-secret-pass", cipher).unwrap();
            let unlocked = MasterKey::unlock_repo_header("super-secret-pass", &header).unwrap();
            let msg = b"Haven zero-knowledge backup block!";
            let enc = key.encrypt(msg).unwrap();
            let dec = unlocked.decrypt(&enc).unwrap();
            assert_eq!(dec, msg);
            assert!(MasterKey::unlock_repo_header("wrong-pass", &header).is_err());
        }
    }
}
