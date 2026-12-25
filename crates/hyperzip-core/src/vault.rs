//! Local Secure Password Vault backed by Windows DPAPI (PRD Section 4.5).
//!
//! Stores commonly used archive passwords encrypted with the current Windows user's
//! DPAPI credentials, enabling silent auto-unlock when opening encrypted `.zip`/`.7z`/`.rar` files.

use crate::config::data_dir;
use crate::error::HyperResult;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const VAULT_ENTROPY: &[u8] = b"HyperZip-V2-DPAPI-PasswordVault-Entropy-2026";
const VAULT_SM2_ENTROPY: &[u8] = b"HyperZip-V2-DPAPI-SM2Key-Entropy-2026";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredPasswordItem {
    id: u64,
    label: String,
    /// Hex-encoded DPAPI-protected UTF-8 password bytes.
    cipher_hex: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSm2KeyItem {
    id: u64,
    label: String,
    dist_id: String,
    public_key_hex: String,
    /// Hex-encoded DPAPI-protected UTF-8 SM2 secret key hex bytes.
    cipher_hex: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultEntrySummary {
    pub id: u64,
    pub label: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sm2KeySummary {
    pub id: u64,
    pub label: String,
    pub dist_id: String,
    pub public_key_hex: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct VaultFile {
    version: u32,
    next_id: u64,
    #[serde(default)]
    items: Vec<StoredPasswordItem>,
    #[serde(default)]
    sm2_keys: Vec<StoredSm2KeyItem>,
}

fn dpapi_unprotect_string(
    cipher: &[u8],
    entropy: &[u8],
    label: &str,
) -> HyperResult<Zeroizing<String>> {
    let plain = hyperzip_win::dpapi::dpapi_unprotect(cipher, entropy)?;
    let s = std::str::from_utf8(&plain).map_err(|e| {
        crate::error::HyperError::InvalidArgument(format!("Invalid {label} UTF-8: {e}"))
    })?;
    Ok(Zeroizing::new(s.to_owned()))
}

/// DPAPI-encrypted local password vault.
pub struct PasswordVault {
    path: PathBuf,
    data: VaultFile,
}

impl PasswordVault {
    /// Open the default password vault (respects Portable Mode automatically).
    pub fn open_default() -> HyperResult<Self> {
        Self::open_at(data_dir().join("vault.dpapi.json"))
    }

    /// Open or initialize a vault at a custom file path.
    ///
    /// Returns an error rather than silently replacing the vault if the existing
    /// file cannot be parsed, preventing permanent loss of stored secrets.
    pub fn open_at(path: PathBuf) -> HyperResult<Self> {
        let data = if path.exists() {
            let text = std::fs::read_to_string(&path)?;
            serde_json::from_str::<VaultFile>(&text).map_err(|e| {
                crate::error::HyperError::CorruptedArchive(format!(
                    "Password vault '{}' is corrupted and cannot be parsed ({e}). Refusing to overwrite existing data.",
                    path.display()
                ))
            })?
        } else {
            VaultFile {
                version: 2,
                next_id: 1,
                items: Vec::new(),
                sm2_keys: Vec::new(),
            }
        };
        Ok(Self { path, data })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Encrypt and add a password to the vault.
    pub fn add(&mut self, label: impl Into<String>, password: &str) -> HyperResult<u64> {
        let cipher = hyperzip_win::dpapi::dpapi_protect(password.as_bytes(), VAULT_ENTROPY)?;
        let id = self.data.next_id.max(1);
        self.data.next_id = id + 1;
        self.data.version = 2;
        self.data.items.push(StoredPasswordItem {
            id,
            label: label.into(),
            cipher_hex: hex::encode(cipher),
            created_at: Utc::now().to_rfc3339(),
        });
        self.save()?;
        Ok(id)
    }

    /// Update an entry's label and optionally replace its encrypted password.
    /// When `new_password` is `None` or empty, the existing encrypted password is kept.
    pub fn update(
        &mut self,
        id: u64,
        label: impl Into<String>,
        new_password: Option<&str>,
    ) -> HyperResult<bool> {
        let Some(item) = self.data.items.iter_mut().find(|i| i.id == id) else {
            return Ok(false);
        };
        item.label = label.into();
        if let Some(pw) = new_password.filter(|s| !s.is_empty()) {
            let cipher = hyperzip_win::dpapi::dpapi_protect(pw.as_bytes(), VAULT_ENTROPY)?;
            item.cipher_hex = hex::encode(cipher);
        }
        self.save()?;
        Ok(true)
    }

    /// Decrypt and return a single stored password by ID wrapped in `Zeroizing<String>`.
    pub fn get_password(&self, id: u64) -> HyperResult<Option<Zeroizing<String>>> {
        let Some(item) = self.data.items.iter().find(|i| i.id == id) else {
            return Ok(None);
        };
        let cipher = hex::decode(&item.cipher_hex).map_err(|e| {
            crate::error::HyperError::InvalidArgument(format!("Invalid vault cipher hex: {e}"))
        })?;
        let plain = dpapi_unprotect_string(&cipher, VAULT_ENTROPY, "vault password")?;
        Ok(Some(plain))
    }

    /// Remove a password entry by its numeric ID.
    pub fn remove(&mut self, id: u64) -> HyperResult<bool> {
        let before = self.data.items.len();
        self.data.items.retain(|item| item.id != id);
        let removed = self.data.items.len() != before;
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// List stored entries (labels & timestamps only; never exposes plaintext secrets).
    pub fn list(&self) -> Vec<VaultEntrySummary> {
        self.data
            .items
            .iter()
            .map(|i| VaultEntrySummary {
                id: i.id,
                label: i.label.clone(),
                created_at: i.created_at.clone(),
            })
            .collect()
    }

    /// Decrypt and return all candidate passwords wrapped in `Zeroizing<String>`
    /// for silent auto-unlock attempts.
    pub fn candidate_passwords(&self) -> Vec<Zeroizing<String>> {
        let mut out = Vec::with_capacity(self.data.items.len());
        for item in &self.data.items {
            if let Ok(cipher) = hex::decode(&item.cipher_hex) {
                if let Ok(s) = dpapi_unprotect_string(&cipher, VAULT_ENTROPY, "vault password") {
                    out.push(s);
                }
            }
        }
        out
    }

    /// Encrypt and store an SM2 private key inside the DPAPI vault.
    ///
    /// Stored separately from archive unlock passwords so it is never tried
    /// during silent archive unlocking.
    pub fn add_sm2_key(
        &mut self,
        label: impl Into<String>,
        dist_id: impl Into<String>,
        public_key_hex: impl Into<String>,
        secret_key_hex: &str,
    ) -> HyperResult<u64> {
        let cipher = hyperzip_win::dpapi::dpapi_protect(
            secret_key_hex.trim().as_bytes(),
            VAULT_SM2_ENTROPY,
        )?;
        let id = self.data.next_id.max(1);
        self.data.next_id = id + 1;
        self.data.version = 2;
        self.data.sm2_keys.push(StoredSm2KeyItem {
            id,
            label: label.into(),
            dist_id: dist_id.into(),
            public_key_hex: public_key_hex.into(),
            cipher_hex: hex::encode(cipher),
            created_at: Utc::now().to_rfc3339(),
        });
        self.save()?;
        Ok(id)
    }

    /// Decrypt and return a stored SM2 private key wrapped in `Zeroizing<String>`.
    pub fn get_sm2_secret_key(&self, id: u64) -> HyperResult<Option<Zeroizing<String>>> {
        let Some(item) = self.data.sm2_keys.iter().find(|i| i.id == id) else {
            return Ok(None);
        };
        let cipher = hex::decode(&item.cipher_hex).map_err(|e| {
            crate::error::HyperError::InvalidArgument(format!("Invalid SM2 key cipher hex: {e}"))
        })?;
        let plain = dpapi_unprotect_string(&cipher, VAULT_SM2_ENTROPY, "SM2 key")?;
        Ok(Some(plain))
    }

    /// List stored SM2 keys (metadata only; never exposes plaintext private keys).
    pub fn list_sm2_keys(&self) -> Vec<Sm2KeySummary> {
        self.data
            .sm2_keys
            .iter()
            .map(|i| Sm2KeySummary {
                id: i.id,
                label: i.label.clone(),
                dist_id: i.dist_id.clone(),
                public_key_hex: i.public_key_hex.clone(),
                created_at: i.created_at.clone(),
            })
            .collect()
    }

    /// Remove a stored SM2 key entry by its numeric ID.
    pub fn remove_sm2_key(&mut self, id: u64) -> HyperResult<bool> {
        let before = self.data.sm2_keys.len();
        self.data.sm2_keys.retain(|item| item.id != id);
        let removed = self.data.sm2_keys.len() != before;
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// Verify user identity via Windows Hello (fingerprint / face / PIN) before accessing vault secrets.
    pub fn verify_with_windows_hello(reason: &str) -> HyperResult<()> {
        match hyperzip_win::hello::verify_windows_hello(reason)? {
            hyperzip_win::hello::HelloStatus::Verified => Ok(()),
            hyperzip_win::hello::HelloStatus::Cancelled => {
                Err(crate::error::HyperError::WindowsHelloRequired)
            }
            hyperzip_win::hello::HelloStatus::Unavailable(msg)
            | hyperzip_win::hello::HelloStatus::Failed(msg) => {
                Err(crate::error::HyperError::WindowsHelloFailed(msg))
            }
        }
    }

    /// Check whether Windows Hello / native credential verification is available.
    pub fn is_windows_hello_available() -> bool {
        hyperzip_win::hello::is_windows_hello_available()
    }

    fn save(&self) -> HyperResult<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(&self.data)?;
        std::fs::write(&self.path, json)?;
        Ok(())
    }
}
