//! Integration secrets (tokens) are stored encrypted (AES-256-GCM) with a key
//! generated once and kept in the data directory, next to the session key.

use aes_gcm::aead::{Aead, KeyInit, OsRng, rand_core::RngCore};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, bail};
use std::io::Write;
use std::path::Path;

pub const FILE: &str = "secrets.key";
const NONCE: usize = 12;

#[derive(Clone)]
pub struct Secrets {
    cipher: Aes256Gcm,
}

impl Secrets {
    pub fn load_or_create(data_dir: &Path) -> anyhow::Result<Self> {
        let path = data_dir.join(FILE);
        let key = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(data_dir)?;
                let mut key = vec![0u8; 32];
                OsRng.fill_bytes(&mut key);
                let mut opts = std::fs::OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
                opts.open(&path)?.write_all(&key)?;
                tracing::info!(path = %path.display(), "generated secrets key");
                key
            }
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        if key.len() != 32 {
            bail!("{} must hold 32 bytes", path.display());
        }
        Ok(Self::from_key(&key))
    }

    /// A key that lives only as long as the process (tests).
    pub fn ephemeral() -> Self {
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);
        Self::from_key(&key)
    }

    fn from_key(key: &[u8]) -> Self {
        Self { cipher: Aes256Gcm::new_from_slice(key).expect("a 32 byte key") }
    }

    /// hex(nonce ‖ ciphertext)
    pub fn encrypt(&self, plain: &str) -> String {
        let mut nonce = [0u8; NONCE];
        OsRng.fill_bytes(&mut nonce);
        let ct = self.cipher.encrypt(&Nonce::from(nonce), plain.as_bytes()).expect("encryption");
        let mut out = nonce.to_vec();
        out.extend(ct);
        hex::encode(out)
    }

    pub fn decrypt(&self, stored: &str) -> anyhow::Result<String> {
        let bytes = hex::decode(stored).context("stored secret is not hex")?;
        if bytes.len() <= NONCE {
            bail!("stored secret is too short");
        }
        let (nonce, ct) = bytes.split_at(NONCE);
        let nonce: [u8; NONCE] = nonce.try_into()?;
        let plain = self
            .cipher
            .decrypt(&Nonce::from(nonce), ct)
            .map_err(|_| anyhow::anyhow!("cannot decrypt a stored secret (was the secrets key replaced?)"))?;
        Ok(String::from_utf8(plain)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = Secrets::ephemeral();
        let a = s.encrypt("ghp_secret");
        let b = s.encrypt("ghp_secret");
        assert_ne!(a, b, "a fresh nonce each time");
        assert!(!a.contains("secret"));
        assert_eq!(s.decrypt(&a).unwrap(), "ghp_secret");
        assert!(Secrets::ephemeral().decrypt(&a).is_err(), "another key");
        assert!(s.decrypt("00").is_err());
    }

    #[test]
    fn key_file_is_kept() {
        let dir = std::env::temp_dir().join(format!("nomd-secrets-{}", std::process::id()));
        let a = Secrets::load_or_create(&dir).unwrap();
        let b = Secrets::load_or_create(&dir).unwrap();
        assert_eq!(b.decrypt(&a.encrypt("x")).unwrap(), "x");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
