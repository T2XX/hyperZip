//! Windows DPAPI encryption/decryption for the local HyperZip Password Vault.

use crate::{WinError, WinResult};
use zeroize::Zeroizing;

/// Encrypt raw bytes bound to the current Windows user account via DPAPI (`CryptProtectData`).
pub fn dpapi_protect(plaintext: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Cryptography::{
            CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };

        unsafe {
            let in_blob = CRYPT_INTEGER_BLOB {
                cbData: plaintext.len() as u32,
                pbData: plaintext.as_ptr() as *mut u8,
            };
            let entropy_blob = CRYPT_INTEGER_BLOB {
                cbData: entropy.len() as u32,
                pbData: entropy.as_ptr() as *mut u8,
            };
            let mut out_blob = CRYPT_INTEGER_BLOB::default();

            let desc: Vec<u16> = "HyperZip V2 Password Vault\0".encode_utf16().collect();

            CryptProtectData(
                &in_blob,
                PCWSTR(desc.as_ptr()),
                if entropy.is_empty() {
                    None
                } else {
                    Some(&entropy_blob)
                },
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
            .map_err(|e| WinError::Api(format!("CryptProtectData failed: {e}")))?;

            let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
            let result = slice.to_vec();
            let _ = LocalFree(HLOCAL(out_blob.pbData as *mut core::ffi::c_void));
            Ok(result)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (plaintext, entropy);
        Err(WinError::Unsupported)
    }
}

/// Decrypt bytes previously protected by `dpapi_protect` (`CryptUnprotectData`).
pub fn dpapi_unprotect(ciphertext: &[u8], entropy: &[u8]) -> WinResult<Zeroizing<Vec<u8>>> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Cryptography::{
            CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };

        unsafe {
            let in_blob = CRYPT_INTEGER_BLOB {
                cbData: ciphertext.len() as u32,
                pbData: ciphertext.as_ptr() as *mut u8,
            };
            let entropy_blob = CRYPT_INTEGER_BLOB {
                cbData: entropy.len() as u32,
                pbData: entropy.as_ptr() as *mut u8,
            };
            let mut out_blob = CRYPT_INTEGER_BLOB::default();

            CryptUnprotectData(
                &in_blob,
                None,
                if entropy.is_empty() {
                    None
                } else {
                    Some(&entropy_blob)
                },
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
            .map_err(|e| WinError::Api(format!("CryptUnprotectData failed: {e}")))?;

            let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
            let mut plain = Zeroizing::new(slice.to_vec());
            // Zero Windows-allocated plaintext memory before freeing
            std::ptr::write_bytes(out_blob.pbData, 0, out_blob.cbData as usize);
            let _ = LocalFree(HLOCAL(out_blob.pbData as *mut core::ffi::c_void));
            let _ = &mut plain;
            Ok(plain)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (ciphertext, entropy);
        Err(WinError::Unsupported)
    }
}
