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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredPasswordItem {
    id: u64,
    label: String,
    /// Hex-encoded DPAPI-protected UTF-8 password bytes.
    cipher_hex: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultEntrySummary {
    pub id: u64,
    pub label: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct VaultFile {
    version: u32,
    next_id: u64,
    items: Vec<StoredPasswordItem>,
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
    pub fn open_at(path: PathBuf) -> HyperResult<Self> {
        let data = if path.exists() {
            let text = std::fs::read_to_string(&path)?;
            serde_json::from_str::<VaultFile>(&text).unwrap_or_else(|_| VaultFile {
                version: 2,
                next_id: 1,
                items: Vec::new(),
            })
        } else {
            VaultFile {
                version: 2,
                next_id: 1,
                items: Vec::new(),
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
                if let Ok(plain) = hyperzip_win::dpapi::dpapi_unprotect(&cipher, VAULT_ENTROPY) {
                    if let Ok(s) = String::from_utf8(plain.to_vec()) {
                        out.push(Zeroizing::new(s));
                    }
                }
            }
        }
        out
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
