//! Native Windows LZMS decompression (and test compression) via `cabinet.dll`
//! (`compressapi.h`, available on Windows 8 / 10 / 11+).
//!
//! Replaces the LGPL-2.1 `ms-compress` crate so HyperZip has zero LGPL static linking.

use crate::{WinError, WinResult};

#[cfg(windows)]
mod ffi {
    use std::ffi::c_void;

    pub const COMPRESS_ALGORITHM_LZMS: u32 = 5;
    pub const COMPRESS_RAW: u32 = 1 << 29;
    pub const COMPRESS_INFORMATION_CLASS_BLOCK_SIZE: u32 = 1;

    #[cfg(test)]
    pub type CompressorHandle = *mut c_void;
    pub type DecompressorHandle = *mut c_void;

    #[link(name = "cabinet")]
    extern "system" {
        pub fn CreateDecompressor(
            algorithm: u32,
            allocation_routines: *const c_void,
            decompressor_handle: *mut DecompressorHandle,
        ) -> i32;

        pub fn SetDecompressorInformation(
            decompressor_handle: DecompressorHandle,
            information_class: u32,
            information: *const c_void,
            information_size: usize,
        ) -> i32;

        pub fn Decompress(
            decompressor_handle: DecompressorHandle,
            compressed_data: *const c_void,
            compressed_data_size: usize,
            uncompressed_buffer: *mut c_void,
            uncompressed_buffer_size: usize,
            uncompressed_data_size: *mut usize,
        ) -> i32;

        pub fn CloseDecompressor(decompressor_handle: DecompressorHandle) -> i32;

        #[cfg(test)]
        pub fn CreateCompressor(
            algorithm: u32,
            allocation_routines: *const c_void,
            compressor_handle: *mut CompressorHandle,
        ) -> i32;

        #[cfg(test)]
        pub fn Compress(
            compressor_handle: CompressorHandle,
            uncompressed_data: *const c_void,
            uncompressed_data_size: usize,
            compressed_buffer: *mut c_void,
            compressed_buffer_size: usize,
            compressed_data_size: *mut usize,
        ) -> i32;

        #[cfg(test)]
        pub fn CloseCompressor(compressor_handle: CompressorHandle) -> i32;
    }
}

/// Decompress a single raw LZMS chunk using Windows' native Compression API (`cabinet.dll`).
///
/// `expected_len` is the uncompressed chunk size. If the caller knows the stream's block size
/// (e.g. from a WIM/ESD `alt_chunk_table_header`), pass it as `Some(block_size)`.
#[cfg(windows)]
pub fn decompress_lzms_raw(
    input: &[u8],
    expected_len: usize,
    block_size: Option<u32>,
) -> WinResult<Vec<u8>> {
    if expected_len == 0 {
        return Ok(Vec::new());
    }
    let mut handle: ffi::DecompressorHandle = std::ptr::null_mut();
    let ok = unsafe {
        ffi::CreateDecompressor(
            ffi::COMPRESS_ALGORITHM_LZMS | ffi::COMPRESS_RAW,
            std::ptr::null(),
            &mut handle,
        )
    };
    if ok == 0 || handle.is_null() {
        return Err(WinError::Api(format!(
            "CreateDecompressor(LZMS|RAW) failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    struct HandleGuard(ffi::DecompressorHandle);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = ffi::CloseDecompressor(self.0);
            }
        }
    }
    let _guard = HandleGuard(handle);

    if let Some(bs) = block_size {
        let bs_val: u32 = bs;
        let ok = unsafe {
            ffi::SetDecompressorInformation(
                handle,
                ffi::COMPRESS_INFORMATION_CLASS_BLOCK_SIZE,
                (&bs_val as *const u32).cast(),
                std::mem::size_of::<u32>(),
            )
        };
        if ok == 0 {
            return Err(WinError::Api(format!(
                "SetDecompressorInformation(BLOCK_SIZE={bs_val}) failed: {}",
                std::io::Error::last_os_error()
            )));
        }
    }

    let mut out = vec![0u8; expected_len];
    let mut actual_len: usize = 0;
    let ok = unsafe {
        ffi::Decompress(
            handle,
            input.as_ptr().cast(),
            input.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            &mut actual_len,
        )
    };
    if ok == 0 {
        return Err(WinError::Api(format!(
            "Decompress(LZMS|RAW) failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    out.truncate(actual_len);
    Ok(out)
}

#[cfg(not(windows))]
pub fn decompress_lzms_raw(
    _input: &[u8],
    _expected_len: usize,
    _block_size: Option<u32>,
) -> WinResult<Vec<u8>> {
    Err(WinError::Unsupported)
}

/// Compress a buffer with Windows' native raw LZMS compressor (used for regression tests).
#[cfg(all(windows, test))]
pub fn compress_lzms_raw_for_test(input: &[u8]) -> WinResult<Vec<u8>> {
    let mut handle: ffi::CompressorHandle = std::ptr::null_mut();
    let ok = unsafe {
        ffi::CreateCompressor(
            ffi::COMPRESS_ALGORITHM_LZMS | ffi::COMPRESS_RAW,
            std::ptr::null(),
            &mut handle,
        )
    };
    if ok == 0 || handle.is_null() {
        return Err(WinError::Api(format!(
            "CreateCompressor(LZMS|RAW) failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    struct Guard(ffi::CompressorHandle);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                let _ = ffi::CloseCompressor(self.0);
            }
        }
    }
    let _guard = Guard(handle);

    let mut needed: usize = 0;
    unsafe {
        let _ = ffi::Compress(
            handle,
            input.as_ptr().cast(),
            input.len(),
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    let mut out = vec![0u8; needed.max(input.len() + 4096)];
    let mut written: usize = 0;
    let ok = unsafe {
        ffi::Compress(
            handle,
            input.as_ptr().cast(),
            input.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            &mut written,
        )
    };
    if ok == 0 {
        return Err(WinError::Api(format!(
            "Compress(LZMS|RAW) failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    out.truncate(written);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn test_windows_lzms_raw_roundtrip() {
        let payload = b"HyperZip native Windows LZMS Compression API roundtrip! ".repeat(256);
        let compressed = compress_lzms_raw_for_test(&payload).expect("compress lzms");
        assert!(compressed.len() < payload.len());
        let restored =
            decompress_lzms_raw(&compressed, payload.len(), None).expect("decompress lzms");
        assert_eq!(restored, payload);
    }
}
