//! Windows DPAPI encryption/decryption for the local HyperZip Password Vault.

use crate::{WinError, WinResult};
use zeroize::{Zeroize, Zeroizing};

/// Encrypt raw bytes bound to the current Windows user account via DPAPI (`CryptProtectData`).
pub fn dpapi_protect(plaintext: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Cryptography::{
            CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };

        let in_len = u32::try_from(plaintext.len())
            .map_err(|_| WinError::Api("DPAPI plaintext exceeds u32::MAX bytes".into()))?;
        let entropy_len = u32::try_from(entropy.len())
            .map_err(|_| WinError::Api("DPAPI entropy exceeds u32::MAX bytes".into()))?;

        unsafe {
            let in_blob = CRYPT_INTEGER_BLOB {
                cbData: in_len,
                pbData: plaintext.as_ptr() as *mut u8,
            };
            let entropy_blob = CRYPT_INTEGER_BLOB {
                cbData: entropy_len,
                pbData: entropy.as_ptr() as *mut u8,
            };
            let mut out_blob = CRYPT_INTEGER_BLOB::default();

            let desc: Vec<u16> = "HyperZip Password Vault\0".encode_utf16().collect();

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

        let in_len = u32::try_from(ciphertext.len())
            .map_err(|_| WinError::Api("DPAPI ciphertext exceeds u32::MAX bytes".into()))?;
        let entropy_len = u32::try_from(entropy.len())
            .map_err(|_| WinError::Api("DPAPI entropy exceeds u32::MAX bytes".into()))?;

        unsafe {
            let in_blob = CRYPT_INTEGER_BLOB {
                cbData: in_len,
                pbData: ciphertext.as_ptr() as *mut u8,
            };
            let entropy_blob = CRYPT_INTEGER_BLOB {
                cbData: entropy_len,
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

            let slice = std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize);
            let plain = Zeroizing::new(slice.to_vec());
            // Volatile zeroization of Windows-allocated plaintext memory before freeing
            slice.zeroize();
            let _ = LocalFree(HLOCAL(out_blob.pbData as *mut core::ffi::c_void));
            Ok(plain)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (ciphertext, entropy);
        Err(WinError::Unsupported)
    }
}
