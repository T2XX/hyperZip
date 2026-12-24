//! End-to-end tests for the newly added NSIS / Inno Setup installer unpacking and the
//! MSI embedded-CAB file-tree reconstruction (`[MSI-Contents]/...`).

use hyperzip_core::encoding::EncodingChoice;
use hyperzip_core::engine::HyperEngine;
use hyperzip_core::types::{ArchiveFormat, CancelToken, ExtractOptions};
use std::io::Write;

/// Build a zlib-compressed payload the way NSIS/Inno header blocks are laid out.
fn zlib_compress(data: &[u8]) -> Vec<u8> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// Build a synthetic NSIS installer: PE stub (`MZ` + padding) + `NullsoftInst` magic +
/// a small zlib block (the NSIS header).
fn build_nsis_exe() -> Vec<u8> {
    let mut exe = vec![0u8; 256];
    exe[0] = b'M';
    exe[1] = b'Z';
    // Pad so the magic sits beyond offset 64 (mirrors real stubs).
    exe.extend_from_slice(b"NullsoftInst");
    // 4-byte flags/reserved
    exe.extend_from_slice(&[0u8; 4]);
    // zlib header block (NSIS archive header) containing a script string.
    let header = b"\\nsis\\script\\name=DemoApp.exe\\outpage";
    exe.extend_from_slice(&zlib_compress(header));
    // A little trailing raw payload so `nsis_payload.bin` is non-empty.
    exe.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
    exe
}

/// Build a synthetic Inno Setup installer: PE stub + `Inno Setup Setup Data (6.2.0)` marker +
/// a `zlb\x1a` compressed block.
fn build_inno_exe() -> Vec<u8> {
    let mut exe = vec![0u8; 256];
    exe[0] = b'M';
    exe[1] = b'Z';
    // Marker first, then the zlb block.
    exe.extend_from_slice(b"Inno Setup Setup Data (6.2.0)");
    exe.extend_from_slice(&[0u8; 8]);
    // zlb\x1a = Inno compressed block magic, followed by a raw zlib stream.
    exe.extend_from_slice(b"zlb\x1a");
    let header = b"[Setup]\r\nAppName=Demo\r\nDefaultDirName={app}\r\n";
    exe.extend_from_slice(&zlib_compress(header));
    exe.extend_from_slice(&[0xCA, 0xFE, 0xBA, 0xBE]);
    exe
}

#[test]
fn test_detect_and_list_nsis_installer() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("demo_setup.exe");
    std::fs::write(&exe, build_nsis_exe()).unwrap();

    assert_eq!(ArchiveFormat::detect(&exe), Some(ArchiveFormat::Nsis));
    let (info, entries) =
        HyperEngine::list(&exe, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::Nsis);
    assert!(entries.iter().any(|e| e.path == "nsis_payload.bin"));
    assert!(entries.iter().any(|e| e.method.contains("NSIS")));
}

#[test]
fn test_extract_nsis_installer() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("demo_setup.exe");
    std::fs::write(&exe, build_nsis_exe()).unwrap();

    let out = tmp.path().join("nsis_out");
    let rep = HyperEngine::extract(
        &exe,
        &out,
        &ExtractOptions::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert!(rep.extracted_files >= 1);
    // The raw payload blob should have been written.
    assert!(out.join("nsis_payload.bin").exists());
}

#[test]
fn test_detect_and_list_inno_installer() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("inno_setup.exe");
    std::fs::write(&exe, build_inno_exe()).unwrap();

    assert_eq!(ArchiveFormat::detect(&exe), Some(ArchiveFormat::Inno));
    let (info, entries) =
        HyperEngine::list(&exe, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::Inno);
    assert!(entries.iter().any(|e| e.path == "inno_payload.bin"));
}

#[test]
fn test_extract_inno_installer() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("inno_setup.exe");
    std::fs::write(&exe, build_inno_exe()).unwrap();

    let out = tmp.path().join("inno_out");
    let rep = HyperEngine::extract(
        &exe,
        &out,
        &ExtractOptions::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert!(rep.extracted_files >= 1);
    assert!(out.join("inno_payload.bin").exists());
}

/// Build a real (tiny) CAB in-memory using the `cab` crate, then wrap it as an embedded
/// stream inside a synthetic MSI (CFB). We assert that listing the MSI exposes the
/// reconstructed `[MSI-Contents]/...` virtual tree with the CAB's real file names.
#[test]
fn test_msi_reconstructed_file_tree_from_embedded_cab() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Build a CAB containing two files.
    let cab_buf: Vec<u8> = {
        let mut builder = cab::CabinetBuilder::new();
        let folder = builder.add_folder(cab::CompressionType::None);
        folder.add_file("bin/app.exe");
        folder.add_file("doc/readme.txt");
        let mut writer = builder.build(std::io::Cursor::new(Vec::new())).unwrap();
        // Write file 1 contents.
        {
            let mut fw = writer.next_file().unwrap().unwrap();
            fw.write_all(b"MZPE".repeat(8).as_slice()).unwrap();
        }
        // Write file 2 contents.
        {
            let mut fw = writer.next_file().unwrap().unwrap();
            fw.write_all(b"hello from MSI CAB").unwrap();
        }
        writer.finish().unwrap().into_inner()
    };
    assert!(cab_buf.starts_with(b"MSCF"), "fixture must be a real CAB");

    // Sanity: the CAB we built must be openable by the `cab` reader.
    {
        let cab_reader = cab::Cabinet::new(std::io::Cursor::new(&cab_buf)).expect("test CAB not readable");
        let files: Vec<String> = cab_reader
            .folder_entries()
            .flat_map(|fl| fl.file_entries().map(|fe| fe.name().to_string()).collect::<Vec<_>>())
            .collect();
        assert_eq!(files, vec!["bin/app.exe".to_string(), "doc/readme.txt".to_string()]);
    }

    // 2. Wrap the CAB as a stream inside a CFB/MSI file.
    let msi_path = tmp.path().join("product.msi");
    {
        let mut comp = cfb::create(&msi_path).unwrap();
        let mut stream = comp.create_stream("/newcab").unwrap();
        stream.write_all(&cab_buf).unwrap();
        stream.flush().unwrap();
    }

    assert_eq!(ArchiveFormat::detect(&msi_path), Some(ArchiveFormat::Msi));
    let (info, entries) =
        HyperEngine::list(&msi_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::Msi);

    // The reconstructed virtual tree must expose the CAB's real file names.
    let app_entry = entries
        .iter()
        .find(|e| e.path == "[MSI-Contents]/newcab/bin/app.exe")
        .expect("reconstructed app.exe entry missing");
    assert_eq!(app_entry.method, "MSI-Directory-Reconstructed");
    let readme = entries
        .iter()
        .find(|e| e.path == "[MSI-Contents]/newcab/doc/readme.txt")
        .expect("reconstructed readme.txt entry missing");
    assert_eq!(readme.size, b"hello from MSI CAB".len() as u64);

    // Preview the reconstructed entry by reading it through the engine.
    let bytes = HyperEngine::read_entry_bytes(
        &msi_path,
        readme,
        EncodingChoice::Auto,
        None,
        false,
        64 * 1024,
    )
    .expect("reading reconstructed MSI entry failed");
    assert_eq!(bytes, b"hello from MSI CAB");
}
