//! Cookies kept between runs, encrypted at rest.
//!
//! A cookie jar is a login, so it never sits on disk in the clear: each
//! jar is one file sealed with ChaCha20-Poly1305 under a random 256-bit key
//! that lives in the OS credential store (Windows Credential Manager, Linux
//! keyutils), not next to the files. Each file is also bound to its
//! workspace and environment, so a file copied over another one is refused,
//! not loaded into the wrong session. Without the key (another user, another
//! machine, a wiped credential store) the files are unreadable and simply
//! start empty.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use base64::Engine;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 4] = b"QCK1";
const NONCE_LEN: usize = 12;
/// A jar file bigger than this is not ours (or not sane): ignored.
const MAX_FILE: u64 = 4 * 1024 * 1024;
const KEY_SERVICE: &str = "qurir";
const KEY_NAME: &str = "cookie-key";

pub struct CookieVault {
    dir: PathBuf,
    cipher: ChaCha20Poly1305,
}

impl CookieVault {
    /// The vault in `dir`, with the key from the OS credential store
    /// (made on first use).
    pub fn open(dir: PathBuf) -> Result<Self> {
        let entry = keyring::Entry::new(KEY_SERVICE, KEY_NAME)?;
        let b64 = base64::engine::general_purpose::STANDARD;
        let key = match entry.get_password() {
            Ok(stored) => {
                let bytes = b64.decode(stored.trim()).context("the stored cookie key is damaged")?;
                anyhow::ensure!(bytes.len() == 32, "the stored cookie key is damaged");
                *Key::from_slice(&bytes)
            }
            Err(keyring::Error::NoEntry) => {
                let key = ChaCha20Poly1305::generate_key(&mut OsRng);
                entry.set_password(&b64.encode(key)).context("saving the cookie key in the credential store")?;
                key
            }
            Err(e) => return Err(e).context("reading the cookie key from the credential store"),
        };
        Ok(Self::with_key(dir, key.into()))
    }

    /// A vault with a given key (tests; never touches the credential store).
    pub fn with_key(dir: PathBuf, key: [u8; 32]) -> Self {
        Self { dir, cipher: ChaCha20Poly1305::new(Key::from_slice(&key)) }
    }

    /// The jar saved for `scope` (workspace + environment). `Ok(None)` when
    /// there is none; an error for a file that can't be read (another key,
    /// changed on disk), which the caller logs and starts empty.
    pub fn load(&self, scope: &str) -> Result<Option<Vec<u8>>> {
        let path = self.path(scope);
        let Ok(meta) = fs::metadata(&path) else { return Ok(None) };
        anyhow::ensure!(meta.len() <= MAX_FILE, "{} is too big to be a cookie file", path.display());
        let data = fs::read(&path)?;
        self.unseal(scope, &data).map(Some).with_context(|| format!("saved cookies {}", path.display()))
    }

    /// Save a jar; an empty one removes the file.
    pub fn save(&self, scope: &str, plain: &[u8]) -> Result<()> {
        let path = self.path(scope);
        if plain.is_empty() {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        fs::create_dir_all(&self.dir)?;
        let sealed = self.seal(scope, plain)?;
        // Write next to it, then rename: a crash never leaves half a file.
        // The temp file is private to this user (0600 on Unix).
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        tmp.write_all(&sealed)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&path).map_err(|e| e.error).with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }

    /// One file per scope; the name gives nothing away.
    fn path(&self, scope: &str) -> PathBuf {
        let digest = Sha256::digest(scope.as_bytes());
        self.dir.join(format!("{}.jar", hex::encode(&digest[..16])))
    }

    fn seal(&self, scope: &str, plain: &[u8]) -> Result<Vec<u8>> {
        let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
        let sealed = self
            .cipher
            .encrypt(&nonce, Payload { msg: plain, aad: scope.as_bytes() })
            .map_err(|_| anyhow::anyhow!("encrypting cookies"))?;
        let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + sealed.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    fn unseal(&self, scope: &str, data: &[u8]) -> Result<Vec<u8>> {
        let Some(rest) = data.strip_prefix(MAGIC) else { bail!("not a cookie file") };
        if rest.len() < NONCE_LEN {
            bail!("cut short");
        }
        let (nonce, sealed) = rest.split_at(NONCE_LEN);
        self.cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad: scope.as_bytes() })
            .map_err(|_| anyhow::anyhow!("another key, another session's file, or changed on disk"))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// The scope of a jar: which workspace, which environment.
pub fn scope(workspace_root: &Path, environment: Option<&str>) -> String {
    format!("{}\n{}", workspace_root.display(), environment.unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_on_disk_and_bound_to_its_scope() {
        let dir = tempfile::tempdir().unwrap();
        let vault = CookieVault::with_key(dir.path().to_path_buf(), [7; 32]);
        let (dev, prod) = (scope(Path::new("/w"), Some("dev")), scope(Path::new("/w"), Some("prod")));

        vault.save(&dev, b"[{\"name\":\"sid\",\"value\":\"secret-123\"}]").unwrap();
        assert_eq!(vault.load(&dev).unwrap().as_deref(), Some(&b"[{\"name\":\"sid\",\"value\":\"secret-123\"}]"[..]));
        assert_eq!(vault.load(&prod).unwrap(), None, "nothing saved for prod");

        // Not readable on disk, not even the name.
        let files: Vec<_> = fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(files.len(), 1);
        let raw = fs::read(&files[0]).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("secret-123"));
        assert!(!files[0].to_string_lossy().contains("dev"));

        // Copied over another environment's file: refused. Changed: refused.
        fs::copy(&files[0], vault.path(&prod)).unwrap();
        assert!(vault.load(&prod).is_err());
        let mut tampered = raw.clone();
        *tampered.last_mut().unwrap() ^= 1;
        fs::write(&files[0], &tampered).unwrap();
        assert!(vault.load(&dev).is_err());
        // Another key can't read it.
        vault.save(&dev, b"x").unwrap();
        assert!(CookieVault::with_key(dir.path().to_path_buf(), [8; 32]).load(&dev).is_err());

        // Saving an empty jar removes the file.
        vault.save(&dev, b"").unwrap();
        vault.save(&prod, b"").unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
