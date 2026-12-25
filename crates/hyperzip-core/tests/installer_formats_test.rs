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
    let (info, entries) = HyperEngine::list(&exe, EncodingChoice::Auto, None, false).unwrap();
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
    let (info, entries) = HyperEngine::list(&exe, EncodingChoice::Auto, None, false).unwrap();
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
        let cab_reader =
            cab::Cabinet::new(std::io::Cursor::new(&cab_buf)).expect("test CAB not readable");
        let files: Vec<String> = cab_reader
            .folder_entries()
            .flat_map(|fl| {
                fl.file_entries()
                    .map(|fe| fe.name().to_string())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            files,
            vec!["bin/app.exe".to_string(), "doc/readme.txt".to_string()]
        );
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
    let (info, entries) = HyperEngine::list(&msi_path, EncodingChoice::Auto, None, false).unwrap();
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

#[cfg(windows)]
mod native_msi_fixture {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    type Handle = u32;
    const ERROR_SUCCESS: u32 = 0;

    #[link(name = "msi")]
    extern "system" {
        fn MsiOpenDatabaseW(path: *const u16, persist: *const u16, db: *mut Handle) -> u32;
        fn MsiDatabaseOpenViewW(db: Handle, query: *const u16, view: *mut Handle) -> u32;
        fn MsiViewExecute(view: Handle, record: Handle) -> u32;
        fn MsiDatabaseCommit(db: Handle) -> u32;
        fn MsiCloseHandle(handle: Handle) -> u32;
    }

    struct CloseHandle(Handle);
    impl Drop for CloseHandle {
        fn drop(&mut self) {
            unsafe {
                MsiCloseHandle(self.0);
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn sql_literal(s: &str) -> String {
        format!("'{}'", s.replace('\'', "''"))
    }

    fn exec(db: Handle, sql: &str) {
        let sql_w = wide(sql);
        let mut view = 0u32;
        let open_rc = unsafe { MsiDatabaseOpenViewW(db, sql_w.as_ptr(), &mut view) };
        assert_eq!(
            open_rc, ERROR_SUCCESS,
            "OpenView failed ({open_rc}) for: {sql}"
        );
        let view_guard = CloseHandle(view);
        let exec_rc = unsafe { MsiViewExecute(view_guard.0, 0) };
        assert_eq!(
            exec_rc, ERROR_SUCCESS,
            "Execute failed ({exec_rc}) for: {sql}"
        );
    }

    pub fn build_msi_fixture(
        path: &Path,
        media1_cabinet: &str,
        media2_cabinet: &str,
        embedded_cabs: Option<(&[u8], &[u8])>,
    ) {
        let path_w: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut db = 0u32;
        // MSIDBOPEN_CREATE = (LPCWSTR)3
        let rc = unsafe { MsiOpenDatabaseW(path_w.as_ptr(), 3usize as *const u16, &mut db) };
        assert_eq!(rc, ERROR_SUCCESS, "MsiOpenDatabaseW(create) failed: {rc}");
        let db_guard = CloseHandle(db);

        let statements = [
            "CREATE TABLE `Directory` (`Directory` CHAR(72) NOT NULL, `Directory_Parent` CHAR(72), `DefaultDir` CHAR(255) NOT NULL PRIMARY KEY `Directory`)".to_string(),
            "CREATE TABLE `Component` (`Component` CHAR(72) NOT NULL, `ComponentId` CHAR(38), `Directory_` CHAR(72) NOT NULL, `KeyPath` CHAR(72) PRIMARY KEY `Component`)".to_string(),
            "CREATE TABLE `File` (`File` CHAR(72) NOT NULL, `Component_` CHAR(72) NOT NULL, `FileName` CHAR(255) NOT NULL, `FileSize` LONG NOT NULL, `Sequence` LONG NOT NULL PRIMARY KEY `File`)".to_string(),
            "CREATE TABLE `Media` (`DiskId` INT NOT NULL, `LastSequence` LONG NOT NULL, `Cabinet` CHAR(255) PRIMARY KEY `DiskId`)".to_string(),
            "INSERT INTO `Directory` (`Directory`, `Directory_Parent`, `DefaultDir`) VALUES ('TARGETDIR', '', 'SourceDir')".to_string(),
            "INSERT INTO `Directory` (`Directory`, `Directory_Parent`, `DefaultDir`) VALUES ('ProgramFilesFolder', 'TARGETDIR', '.')".to_string(),
            "INSERT INTO `Directory` (`Directory`, `Directory_Parent`, `DefaultDir`) VALUES ('INSTALLDIR', 'ProgramFilesFolder', 'APP~1|DemoApp')".to_string(),
            "INSERT INTO `Directory` (`Directory`, `Directory_Parent`, `DefaultDir`) VALUES ('DOCDIR', 'INSTALLDIR', 'docs|Reference')".to_string(),
            "INSERT INTO `Component` (`Component`, `ComponentId`, `Directory_`, `KeyPath`) VALUES ('cmpExe', '{00000000-0000-0000-0000-000000000001}', 'INSTALLDIR', '')".to_string(),
            "INSERT INTO `Component` (`Component`, `ComponentId`, `Directory_`, `KeyPath`) VALUES ('cmpDoc', '{00000000-0000-0000-0000-000000000002}', 'DOCDIR', '')".to_string(),
            "INSERT INTO `File` (`File`, `Component_`, `FileName`, `FileSize`, `Sequence`) VALUES ('fileApp', 'cmpExe', 'DEMO~1.EXE|Demo.exe', 18, 1)".to_string(),
            "INSERT INTO `File` (`File`, `Component_`, `FileName`, `FileSize`, `Sequence`) VALUES ('fileDoc', 'cmpDoc', 'README.TXT|User Guide.txt', 15, 2)".to_string(),
            format!(
                "INSERT INTO `Media` (`DiskId`, `LastSequence`, `Cabinet`) VALUES (1, 2, {})",
                sql_literal(media1_cabinet)
            ),
        ];
        for sql in &statements {
            exec(db_guard.0, sql);
        }
        exec(
            db_guard.0,
            &format!(
                "INSERT INTO `File` (`File`, `Component_`, `FileName`, `FileSize`, `Sequence`) VALUES ({}, 'cmpDoc', 'extra.bin', 10, 3)",
                sql_literal("fileThird")
            ),
        );
        exec(
            db_guard.0,
            &format!(
                "INSERT INTO `Media` (`DiskId`, `LastSequence`, `Cabinet`) VALUES (2, 4, {})",
                sql_literal(media2_cabinet)
            ),
        );
        assert_eq!(unsafe { MsiDatabaseCommit(db_guard.0) }, ERROR_SUCCESS);
        drop(db_guard);

        if let Some((cab1, cab2)) = embedded_cabs {
            let mut comp = cfb::open_rw(path).expect("open MSI CFB read-write");
            for (stream_name, data) in [("/cab_one.cab", cab1), ("/cab_two.cab", cab2)] {
                let mut s = comp
                    .create_stream(stream_name)
                    .expect("create embedded CAB stream");
                std::io::Write::write_all(&mut s, data).unwrap();
                std::io::Write::flush(&mut s).unwrap();
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn test_msi_exact_install_layout_from_tables() {
    fn make_cab(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = cab::CabinetBuilder::new();
        let folder = builder.add_folder(cab::CompressionType::MsZip);
        for (name, _) in files {
            folder.add_file(*name);
        }
        let mut writer = builder.build(std::io::Cursor::new(Vec::new())).unwrap();
        for (_, content) in files {
            let mut fw = writer.next_file().unwrap().unwrap();
            fw.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    let app_bytes = b"REAL-MSI-APP-BINARY";
    let doc_bytes = b"USER-GUIDE-DOC-BODY";
    let cab1 = make_cab(&[("fileApp", app_bytes), ("raw_unmapped_payload", b"ignore")]);
    let cab2 = make_cab(&[("fileDoc", doc_bytes), ("fileThird", b"third")]);

    let tmp = tempfile::tempdir().unwrap();
    let msi_path = tmp.path().join("layout_demo.msi");
    native_msi_fixture::build_msi_fixture(
        &msi_path,
        "#cab_one.cab",
        "#cab_two.cab",
        Some((&cab1, &cab2)),
    );

    let (info, entries) =
        HyperEngine::list(&msi_path, EncodingChoice::Auto, None, false).expect("list MSI");
    assert_eq!(info.format, ArchiveFormat::Msi);
    assert!(entries.iter().any(|e| e.is_dir && e.path == "DemoApp"));
    assert!(entries
        .iter()
        .any(|e| e.is_dir && e.path == "DemoApp/Reference"));
    assert!(!entries.iter().any(|e| e.path.starts_with("[MSI-Contents]")));

    let app_entry = entries
        .iter()
        .find(|e| !e.is_dir && e.path == "DemoApp/Demo.exe")
        .expect("exact install path for Demo.exe missing");
    let doc_entry = entries
        .iter()
        .find(|e| !e.is_dir && e.path == "DemoApp/Reference/User Guide.txt")
        .expect("exact install path for User Guide.txt missing");
    assert_eq!(app_entry.method, "MSI-Directory-Reconstructed");
    assert_eq!(app_entry.size, app_bytes.len() as u64);

    // File `fileThird` is in CAB2 (sequence 3 -> second Media CAB), mapped to DOCDIR.
    assert!(entries
        .iter()
        .any(|e| !e.is_dir && e.path == "DemoApp/Reference/extra.bin"));
    assert!(!entries
        .iter()
        .any(|e| e.path.contains("raw_unmapped_payload")));

    let bytes = HyperEngine::read_entry_bytes(
        &msi_path,
        doc_entry,
        EncodingChoice::Auto,
        None,
        false,
        1024,
    )
    .expect("preview mapped MSI file");
    assert_eq!(bytes, doc_bytes);

    let out = tmp.path().join("out");
    let rep = HyperEngine::extract(
        &msi_path,
        &out,
        &ExtractOptions::default(),
        &CancelToken::new(),
        None,
    )
    .expect("extract MSI install tree");
    assert_eq!(rep.extracted_files, 3, "warnings: {:?}", rep.warnings);
    assert!(
        rep.skipped_corrupt.is_empty(),
        "warnings: {:?}",
        rep.warnings
    );
    assert_eq!(
        std::fs::read(out.join("DemoApp/Demo.exe")).unwrap(),
        app_bytes
    );
    assert_eq!(
        std::fs::read(out.join("DemoApp/Reference/User Guide.txt")).unwrap(),
        doc_bytes
    );
    assert!(!out.join("cab_one.cab").exists());

    // Selecting a directory restores only its subtree.
    let selected_opts = ExtractOptions {
        selected_entries: vec!["DemoApp/Reference".to_string()],
        ..ExtractOptions::default()
    };
    let sel_out = tmp.path().join("selected_out");
    let sel_rep = HyperEngine::extract(
        &msi_path,
        &sel_out,
        &selected_opts,
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(sel_rep.extracted_files, 2);
    assert!(!sel_out.join("DemoApp/Demo.exe").exists());
    assert!(sel_out.join("DemoApp/Reference/User Guide.txt").exists());
    assert!(sel_out.join("DemoApp/Reference/extra.bin").exists());
}

#[cfg(windows)]
#[test]
fn test_msi_exact_install_layout_from_external_cabs() {
    fn make_cab(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = cab::CabinetBuilder::new();
        let folder = builder.add_folder(cab::CompressionType::None);
        for (name, _) in files {
            folder.add_file(*name);
        }
        let mut writer = builder.build(std::io::Cursor::new(Vec::new())).unwrap();
        for (_, content) in files {
            let mut fw = writer.next_file().unwrap().unwrap();
            fw.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    let tmp = tempfile::tempdir().unwrap();
    let msi_path = tmp.path().join("external_demo.msi");
    let cab1 = make_cab(&[("fileApp", b"external-app")]);
    let cab2 = make_cab(&[("fileDoc", b"external-doc")]);
    std::fs::write(tmp.path().join("external_one.cab"), &cab1).unwrap();
    std::fs::write(tmp.path().join("external_two.cab"), &cab2).unwrap();
    native_msi_fixture::build_msi_fixture(&msi_path, "external_one.cab", "external_two.cab", None);

    let (_, entries) =
        HyperEngine::list(&msi_path, EncodingChoice::Auto, None, false).expect("list external MSI");
    assert!(entries.iter().any(|e| e.path == "DemoApp/Demo.exe"));
    assert!(entries
        .iter()
        .any(|e| e.path == "DemoApp/Reference/User Guide.txt"));

    let out = tmp.path().join("external_out");
    let rep = HyperEngine::extract(
        &msi_path,
        &out,
        &ExtractOptions::default(),
        &CancelToken::new(),
        None,
    )
    .expect("extract external MSI");
    assert_eq!(rep.extracted_files, 2, "warnings: {:?}", rep.warnings);
    assert_eq!(
        std::fs::read(out.join("DemoApp/Demo.exe")).unwrap(),
        b"external-app"
    );
    assert_eq!(
        std::fs::read(out.join("DemoApp/Reference/User Guide.txt")).unwrap(),
        b"external-doc"
    );
}

// ==================== Real binary-format reconstruction fixtures ====================

fn put_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn put_u16(buf: &mut [u8], off: usize, val: u16) {
    buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, val: u32) {
    out.extend_from_slice(&val.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, val: u64) {
    out.extend_from_slice(&val.to_le_bytes());
}

fn deflate_raw(data: &[u8]) -> Vec<u8> {
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    let mut e = DeflateEncoder::new(Vec::new(), Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// Build a minimal valid PE32 header whose single `.text` section ends at 0x400,
/// so the NSIS overlay (and FirstHeader) starts at 0x400.
fn nsis_pe_stub_with_overlay() -> Vec<u8> {
    let mut exe = vec![0u8; 0x400];
    exe[0] = b'M';
    exe[1] = b'Z';
    put_u32(&mut exe, 0x3c, 0x80);
    exe[0x80..0x84].copy_from_slice(b"PE\0\0");
    put_u16(&mut exe, 0x84, 0x14c);
    put_u16(&mut exe, 0x86, 1); // sections
    put_u16(&mut exe, 0x94, 0xE0); // optional header size
    put_u16(&mut exe, 0x96, 0x0102);
    put_u16(&mut exe, 0x98, 0x10B); // PE32 magic
    put_u32(&mut exe, 0x98 + 32, 0x1000); // SectionAlignment
    put_u32(&mut exe, 0x98 + 36, 0x200); // FileAlignment
    put_u32(&mut exe, 0x98 + 56, 0x2000); // SizeOfImage
    put_u32(&mut exe, 0x98 + 60, 0x200); // SizeOfHeaders
    let sh = 0x98 + 0xE0;
    exe[sh..sh + 8].copy_from_slice(b".text\0\0\0");
    put_u32(&mut exe, sh + 8, 0x200);
    put_u32(&mut exe, sh + 12, 0x1000);
    put_u32(&mut exe, sh + 16, 0x200);
    put_u32(&mut exe, sh + 20, 0x200);
    exe
}

/// Build a real-layout NSIS installer with SetOutPath instructions, EW_EXTRACTFILE
/// entries, a CreateDirectory entry, and an NSIS string table (ANSI or UTF-16LE).
fn build_nsis_tree_exe(solid: bool, compress_chunks: bool, unicode: bool) -> Vec<u8> {
    // Files: (out_dir, file_name, contents)
    let mut files: Vec<(&str, &str, Vec<u8>)> = vec![
        ("bin", "app.exe", b"MZ-NSIS-APP-BINARY".to_vec()),
        ("docs\\guide", "readme.txt", b"README IN GUIDE".to_vec()),
        ("docs", "readme.txt", b"ROOT DOCS README".to_vec()),
        ("docs", "readme.txt", b"DUPLICATE TARGET".to_vec()),
        ("empty_parent", "deep.txt", b"DEEP".to_vec()),
    ];
    if unicode {
        files.push((
            "说明目录",
            "安装指南.txt",
            b"CHINESE-UNICODE-PAYLOAD".to_vec(),
        ));
    }

    let mut str_tab: Vec<u8> = if unicode { vec![0, 0] } else { vec![0] };
    let mut str_off = |s: &str| -> u32 {
        let off = if unicode {
            str_tab.len() / 2
        } else {
            str_tab.len()
        };
        if unicode {
            for u in s.encode_utf16() {
                str_tab.extend_from_slice(&u.to_le_bytes());
            }
            str_tab.extend_from_slice(&0u16.to_le_bytes());
        } else {
            str_tab.extend_from_slice(s.as_bytes());
            str_tab.push(0);
        }
        off as u32
    };

    let mut entries: Vec<[i32; 7]> = Vec::new();
    let mut last_dir = "";
    for (dir, name, _) in &files {
        if *dir != last_dir {
            let so = str_off(dir);
            entries.push([11, so as i32, 1, 0, 0, 0, 0]);
            last_dir = dir;
        }
        let no = str_off(name);
        entries.push([20, 0, no as i32, 0, 0, 0, 0]); // data offset patched below
    }
    let empty_dir_off = str_off("explicit_empty_dir");
    entries.push([11, empty_dir_off as i32, 0, 0, 0, 0, 0]);

    // Data chunks (length-prefixed).
    let mut chunk_offsets = Vec::new();
    let mut data_blob = Vec::new();
    for (_, _, content) in &files {
        chunk_offsets.push(data_blob.len() as u32);
        if compress_chunks {
            let comp = deflate_raw(content);
            push_u32(&mut data_blob, 0x8000_0000 | comp.len() as u32);
            data_blob.extend_from_slice(&comp);
        } else {
            push_u32(&mut data_blob, content.len() as u32);
            data_blob.extend_from_slice(content);
        }
    }

    // Patch data offsets in EW_EXTRACTFILE entries.
    let mut file_idx = 0usize;
    for e in &mut entries {
        if e[0] == 20 {
            e[3] = chunk_offsets[file_idx] as i32;
            file_idx += 1;
        }
    }

    // Assemble decompressed header: 300-byte CommonHeader + entries + strings.
    let common_size = 300usize;
    let ent_bytes: Vec<u8> = entries
        .iter()
        .flat_map(|e| e.iter().flat_map(|v| v.to_le_bytes()))
        .collect();
    let str_offset = common_size + ent_bytes.len();
    let mut header = vec![0u8; common_size];
    let set_block = |hdr: &mut [u8], idx: usize, off: u32, num: i32| {
        put_u32(hdr, 4 + idx * 8, off);
        put_u32(hdr, 8 + idx * 8, num as u32);
    };
    set_block(&mut header, 2, common_size as u32, entries.len() as i32);
    set_block(&mut header, 3, str_offset as u32, str_tab.len() as i32);
    // langtable_size at offset 100 stays 0; install_dir_ptr at 280 stays 0 (valid).
    header.extend_from_slice(&ent_bytes);
    header.extend_from_slice(&str_tab);

    let mut exe = nsis_pe_stub_with_overlay();
    // FirstHeader starts at 0x400; `NullsoftInst` sits at fh+8.
    push_u32(&mut exe, 4); // flags: FH_FLAGS_NO_CRC
    push_u32(&mut exe, 0xDEAD_BEEF);
    exe.extend_from_slice(b"NullsoftInst");
    if solid {
        push_u32(&mut exe, header.len() as u32);
        // Solid plaintext: [u32 header_len][header][chunks...]
        let mut plain = Vec::new();
        push_u32(&mut plain, header.len() as u32);
        plain.extend_from_slice(&header);
        plain.extend_from_slice(&data_blob);
        let comp_stream = deflate_raw(&plain);
        push_u32(&mut exe, (28 + comp_stream.len()) as u32);
        exe.extend_from_slice(&comp_stream);
        exe
    } else {
        let mut out = nsis_pe_stub_with_overlay();
        push_u32(&mut out, 4);
        push_u32(&mut out, 0xDEAD_BEEF);
        out.extend_from_slice(b"NullsoftInst");
        push_u32(&mut out, header.len() as u32);
        let hdr_payload: Vec<u8> = if compress_chunks {
            deflate_raw(&header)
        } else {
            header.clone()
        };
        push_u32(
            &mut out,
            (28 + 4 + hdr_payload.len() + data_blob.len()) as u32,
        );
        if compress_chunks {
            push_u32(&mut out, 0x8000_0000 | hdr_payload.len() as u32);
        } else {
            push_u32(&mut out, hdr_payload.len() as u32);
        }
        out.extend_from_slice(&hdr_payload);
        out.extend_from_slice(&data_blob);
        out
    }
}

fn inno_pascal(out: &mut Vec<u8>, s: &str) {
    if s.is_empty() {
        push_u32(out, 0);
    } else {
        push_u32(out, s.len() as u32);
        out.extend_from_slice(s.as_bytes());
    }
}

fn inno_winver_range(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0u8; 20]);
}

/// Inno header stream wrapper (version >= 4.0.9, uncompressed block-CRC layer).
fn inno_wrap_stream(payload: &[u8]) -> Vec<u8> {
    let mut blocks = Vec::new();
    for chunk in payload.chunks(4096) {
        push_u32(&mut blocks, crc32fast::hash(chunk));
        blocks.extend_from_slice(chunk);
    }
    let mut body = Vec::new();
    push_u32(&mut body, blocks.len() as u32);
    body.push(0); // compressed = false
    body.extend_from_slice(&blocks);
    let mut out = Vec::new();
    push_u32(&mut out, crc32fast::hash(&body[..5]));
    out.extend_from_slice(&body);
    out
}

fn lzma2_compress(data: &[u8]) -> Vec<u8> {
    use lzma_rust2::Lzma2Options;
    let opts = Lzma2Options::with_preset(6);
    let mut w = lzma_rust2::Lzma2Writer::new(Vec::new(), opts);
    w.write_all(data).unwrap();
    w.finish().unwrap()
}

fn lzma2_dict_prop(dict_size: u32) -> u8 {
    for prop in 0..=40u8 {
        let size = if prop == 40 {
            u32::MAX
        } else {
            (2 | u32::from(prop & 1)) << (u32::from(prop) / 2 + 11)
        };
        if size >= dict_size {
            return prop;
        }
    }
    40
}

/// Build a minimal real-layout Inno Setup 4.2.6 (ANSI) installer with legacy
/// SetupLoaderOffset table discovery, one solid data chunk with N files, and an
/// explicit `[Dirs]` entry.
fn build_inno_tree_exe(chunk_method: &str) -> Vec<u8> {
    use md5::Digest;
    let files: Vec<(&str, Vec<u8>)> = vec![
        (r"{app}\bin\app.exe", b"INNO-APP-EXE-CONTENT".to_vec()),
        (r"{app}\docs\guide.txt", b"INNO-GUIDE-DOCUMENT".to_vec()),
        (r"{tmp}\guide.txt", b"TEMP-GUIDE-CONTENT".to_vec()),
        (r"{app}\docs\guide.txt", b"SECOND-GUIDE-CONTENT".to_vec()),
    ];

    // Compress the single solid chunk.
    let mut chunk_plain = Vec::new();
    let mut offsets = Vec::new();
    for (_, content) in &files {
        offsets.push(chunk_plain.len() as u64);
        chunk_plain.extend_from_slice(content);
    }
    let (comp_code, stored_chunk, original_size) = match chunk_method {
        "Stored" => (0u8, chunk_plain.clone(), chunk_plain.len() as u64),
        "Zlib" => {
            let comp = zlib_compress(&chunk_plain);
            (1u8, comp.clone(), comp.len() as u64)
        }
        "BZip2" => {
            use bzip2::write::BzEncoder;
            use bzip2::Compression;
            let mut e = BzEncoder::new(Vec::new(), Compression::default());
            e.write_all(&chunk_plain).unwrap();
            let comp = e.finish().unwrap();
            (2u8, comp.clone(), comp.len() as u64)
        }
        "LZMA2" => {
            let mut comp = vec![lzma2_dict_prop(1 << 20)];
            comp.extend_from_slice(&lzma2_compress(&chunk_plain));
            let len = comp.len() as u64;
            (4u8, comp, len)
        }
        other => panic!("unknown method {other}"),
    };

    // Primary header stream.
    let mut primary = Vec::new();
    for i in 0..27 {
        inno_pascal(&mut primary, if i == 0 { "DemoInnoApp" } else { "" });
    }
    primary.extend_from_slice(&[0u8; 32]); // lead_bytes
    let mut counts = [0u32; 16];
    counts[6] = 1; // directory count
    counts[7] = files.len() as u32;
    counts[8] = files.len() as u32;
    for c in counts {
        push_u32(&mut primary, c);
    }
    inno_winver_range(&mut primary); // 20 bytes
    primary.extend_from_slice(&[0u8; 8]); // background colors
    primary.extend_from_slice(&[0u8; 8]); // wizard image colors
    primary.extend_from_slice(&[0u8; 24]); // md5 password hash + salt
    push_u64(&mut primary, 0); // extra_disk_space_required
    push_u32(&mut primary, 1); // slices_per_disk = 1
                               // install_verbosity, uninstall_log_mode, uninstall_style, dir_exists_warning,
                               // privileges_required, show_language_dialog, language_detection = 7 u8s.
    primary.extend_from_slice(&[0u8; 7]);
    primary.push(comp_code); // header.compression

    // HeaderFlags: 42 bits -> 6 bytes (0 flags set).
    primary.extend_from_slice(&[0u8; 6]);

    // [Dirs] entry: 1 entry.
    inno_pascal(&mut primary, r"{app}\emptydir"); // name
    for _ in 0..6 {
        inno_pascal(&mut primary, ""); // Condition strings
    }
    push_u32(&mut primary, 0); // attributes
    inno_winver_range(&mut primary);
    primary.extend_from_slice(&(-1i16).to_le_bytes()); // permission
    primary.push(0); // DirectoryFlags

    // File entries.
    for (i, (dest, content)) in files.iter().enumerate() {
        inno_pascal(&mut primary, &format!("source_{i}.dat"));
        inno_pascal(&mut primary, dest);
        inno_pascal(&mut primary, ""); // install_font_name
        for _ in 0..6 {
            inno_pascal(&mut primary, ""); // Condition strings
        }
        inno_winver_range(&mut primary);
        push_u32(&mut primary, i as u32); // location index
        push_u32(&mut primary, 0x80); // attributes
        push_u64(&mut primary, content.len() as u64); // external_size
        primary.extend_from_slice(&(-1i16).to_le_bytes()); // permission
        primary.extend_from_slice(&[0u8; 4]); // FileFlags (24 bits padded to 4)
        primary.push(0); // FileType::UserFile
    }

    // Wizard::read: 1 image + 1 small image (empty), plus decompressor dll string.
    push_u32(&mut primary, 0);
    push_u32(&mut primary, 0);
    if comp_code == 1 || comp_code == 2 {
        push_u32(&mut primary, 0); // wizard.decompressor_dll
    }

    // Secondary header stream: FileLocation records.
    let mut secondary = Vec::new();
    for (i, (_, content)) in files.iter().enumerate() {
        push_u32(&mut secondary, 0); // first_slice
        push_u32(&mut secondary, 0); // last_slice
        push_u32(&mut secondary, 0); // sub_offset (chunk start_offset)
        push_u64(&mut secondary, offsets[i]); // file.offset in chunk
        push_u64(&mut secondary, content.len() as u64); // file.size
        push_u64(&mut secondary, original_size); // chunk.original_size
        let digest = md5::Md5::digest(content);
        secondary.extend_from_slice(&digest); // MD5 checksum (16 bytes)
        push_u64(&mut secondary, 0); // file_time
        push_u32(&mut secondary, 0); // file_version_ms
        push_u32(&mut secondary, 0); // file_version_ls
                                     // FileLocation options (8 bits for 4.2.6 -> 1 byte):
                                     // CHUNK_COMPRESSED is bit 7 for version 4.2.6.
        secondary.push(if comp_code != 0 { 0x80 } else { 0 });
    }

    let primary_wrapped = inno_wrap_stream(&primary);
    let secondary_wrapped = inno_wrap_stream(&secondary);
    let header_offset = 0x1000u32;
    let table_offset = 0x100u32;
    let data_offset = header_offset as usize + 64 + primary_wrapped.len() + secondary_wrapped.len();

    let mut out = vec![0u8; 0x400];
    out[0] = b'M';
    out[1] = b'Z';
    // SetupLoaderOffset at 0x30: "Inno" + table_offset + !table_offset.
    out[0x30..0x34].copy_from_slice(b"Inno");
    put_u32(&mut out, 0x34, table_offset);
    put_u32(&mut out, 0x38, !table_offset);

    // SetupLoader table at 0x100 (signature rDlPtS07\x87eVx -> loader 4.1.6).
    let mut table = Vec::new();
    table.extend_from_slice(b"rDlPtS07\x87eVx");
    push_u32(&mut table, 0); // minimum_setup_exe_size
    push_u32(&mut table, 0); // exe_offset
    push_u32(&mut table, 0); // exe_uncompressed_size
    push_u32(&mut table, 0); // exe_checksum
    push_u32(&mut table, header_offset); // header_offset
    push_u32(&mut table, data_offset as u32); // data_offset
    let t_crc = crc32fast::hash(&table);
    push_u32(&mut table, t_crc); // table checksum
    out[table_offset as usize..table_offset as usize + table.len()].copy_from_slice(&table);

    out.resize(header_offset as usize, 0);
    let mut ver = b"Inno Setup Setup Data (4.2.6)".to_vec();
    ver.resize(64, 0);
    out.extend_from_slice(&ver);
    out.extend_from_slice(&primary_wrapped);
    out.extend_from_slice(&secondary_wrapped);
    out.extend_from_slice(b"zlb\x1a");
    out.extend_from_slice(&stored_chunk);
    out
}

#[test]
fn test_nsis_real_layout_nonsolid_unicode_and_compression() {
    for (compress, unicode) in [(false, false), (true, false), (true, true)] {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("real_nsis.exe");
        std::fs::write(&exe, build_nsis_tree_exe(false, compress, unicode)).unwrap();

        assert_eq!(ArchiveFormat::detect(&exe), Some(ArchiveFormat::Nsis));
        let (info, entries) = HyperEngine::list(&exe, EncodingChoice::Auto, None, false).unwrap();
        assert_eq!(info.format, ArchiveFormat::Nsis);
        assert!(!entries.iter().any(|e| e.path == "nsis_payload.bin"));
        assert!(entries.iter().any(|e| e.is_dir && e.path == "docs/guide"));
        assert!(entries
            .iter()
            .any(|e| e.is_dir && e.path == "explicit_empty_dir"));

        let app = entries
            .iter()
            .find(|e| !e.is_dir && e.path == "bin/app.exe")
            .unwrap();
        let bytes =
            HyperEngine::read_entry_bytes(&exe, app, EncodingChoice::Auto, None, false, 1024)
                .unwrap();
        assert_eq!(bytes, b"MZ-NSIS-APP-BINARY");

        // Same filename in two directories, plus collision suffix for duplicate target.
        assert!(entries.iter().any(|e| e.path == "docs/guide/readme.txt"));
        assert!(entries.iter().any(|e| e.path == "docs/readme.txt"));
        assert!(entries.iter().any(|e| e.path == "docs/readme (2).txt"));

        if unicode {
            let cn = entries
                .iter()
                .find(|e| e.path == "说明目录/安装指南.txt")
                .expect("UTF-16 Chinese path reconstructed");
            let cn_bytes =
                HyperEngine::read_entry_bytes(&exe, cn, EncodingChoice::Auto, None, false, 1024)
                    .unwrap();
            assert_eq!(cn_bytes, b"CHINESE-UNICODE-PAYLOAD");
        }

        // Full extraction restores contents for every file.
        let expected_count = if unicode { 6 } else { 5 };
        let out = tmp.path().join("out");
        let rep = HyperEngine::extract(
            &exe,
            &out,
            &ExtractOptions::default(),
            &CancelToken::new(),
            None,
        )
        .unwrap();
        assert_eq!(
            rep.extracted_files, expected_count,
            "warnings: {:?}",
            rep.warnings
        );
        if unicode {
            assert_eq!(
                std::fs::read(out.join("说明目录/安装指南.txt")).unwrap(),
                b"CHINESE-UNICODE-PAYLOAD"
            );
        }
        assert_eq!(
            std::fs::read(out.join("bin/app.exe")).unwrap(),
            b"MZ-NSIS-APP-BINARY"
        );
        assert_eq!(
            std::fs::read(out.join("docs/guide/readme.txt")).unwrap(),
            b"README IN GUIDE"
        );
        assert_eq!(
            std::fs::read(out.join("docs/readme.txt")).unwrap(),
            b"ROOT DOCS README"
        );
        assert_eq!(
            std::fs::read(out.join("docs/readme (2).txt")).unwrap(),
            b"DUPLICATE TARGET"
        );
        assert_eq!(
            std::fs::read(out.join("empty_parent/deep.txt")).unwrap(),
            b"DEEP"
        );
        assert!(out.join("explicit_empty_dir").is_dir());

        // Selective subtree extraction by directory name.
        let sel_out = tmp.path().join("sel_out");
        let sel_opts = ExtractOptions {
            selected_entries: vec!["docs/guide".to_string()],
            ..ExtractOptions::default()
        };
        let sel =
            HyperEngine::extract(&exe, &sel_out, &sel_opts, &CancelToken::new(), None).unwrap();
        assert_eq!(sel.extracted_files, 1);
        assert!(sel_out.join("docs/guide/readme.txt").exists());
        assert!(!sel_out.join("bin/app.exe").exists());
    }
}

#[test]
fn test_nsis_real_layout_solid_stream() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = tmp.path().join("solid_nsis.exe");
    std::fs::write(&exe, build_nsis_tree_exe(true, false, true)).unwrap();

    let (_, entries) = HyperEngine::list(&exe, EncodingChoice::Auto, None, false).unwrap();
    let target = entries
        .iter()
        .find(|e| e.path == "docs/readme (2).txt")
        .unwrap();
    let bytes =
        HyperEngine::read_entry_bytes(&exe, target, EncodingChoice::Auto, None, false, 64).unwrap();
    assert_eq!(bytes, b"DUPLICATE TARGET");
    let cn = entries
        .iter()
        .find(|e| e.path == "说明目录/安装指南.txt")
        .unwrap();
    assert_eq!(
        HyperEngine::read_entry_bytes(&exe, cn, EncodingChoice::Auto, None, false, 1024).unwrap(),
        b"CHINESE-UNICODE-PAYLOAD"
    );

    let out = tmp.path().join("out");
    let rep = HyperEngine::extract(
        &exe,
        &out,
        &ExtractOptions::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(rep.extracted_files, 6, "warnings: {:?}", rep.warnings);
    assert_eq!(
        std::fs::read(out.join("docs/readme (2).txt")).unwrap(),
        b"DUPLICATE TARGET"
    );
    assert_eq!(
        std::fs::read(out.join("empty_parent/deep.txt")).unwrap(),
        b"DEEP"
    );
    assert!(out.join("explicit_empty_dir").is_dir());
}

#[test]
fn test_inno_real_layout_all_chunk_codecs() {
    for method in ["Stored", "Zlib", "LZMA2", "BZip2"] {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("real_inno.exe");
        std::fs::write(&exe, build_inno_tree_exe(method)).unwrap();

        assert_eq!(
            ArchiveFormat::detect(&exe),
            Some(ArchiveFormat::Inno),
            "method {method}"
        );
        let (info, entries) = HyperEngine::list(&exe, EncodingChoice::Auto, None, false).unwrap();
        assert_eq!(info.format, ArchiveFormat::Inno);
        assert!(
            !entries.iter().any(|e| e.path == "inno_payload.bin"),
            "method {method} fell back"
        );
        assert!(
            entries.iter().any(|e| e.is_dir && e.path == "emptydir"),
            "method {method} missing emptydir: {entries:?}"
        );

        let guide = entries.iter().find(|e| e.path == "docs/guide.txt").unwrap();
        assert_eq!(guide.size, b"INNO-GUIDE-DOCUMENT".len() as u64);
        let bytes =
            HyperEngine::read_entry_bytes(&exe, guide, EncodingChoice::Auto, None, false, 1024)
                .unwrap();
        assert_eq!(bytes, b"INNO-GUIDE-DOCUMENT", "method {method}");

        assert!(entries.iter().any(|e| e.path == "_tmp/guide.txt"));
        assert!(entries.iter().any(|e| e.path == "docs/guide (2).txt"));

        let out = tmp.path().join("out");
        let rep = HyperEngine::extract(
            &exe,
            &out,
            &ExtractOptions::default(),
            &CancelToken::new(),
            None,
        )
        .unwrap();
        assert_eq!(
            rep.extracted_files, 4,
            "method {method} warnings: {:?}",
            rep.warnings
        );
        assert!(
            rep.skipped_corrupt.is_empty(),
            "method {method}: {:?}",
            rep.skipped_corrupt
        );
        assert_eq!(
            std::fs::read(out.join("bin/app.exe")).unwrap(),
            b"INNO-APP-EXE-CONTENT"
        );
        assert_eq!(
            std::fs::read(out.join("docs/guide.txt")).unwrap(),
            b"INNO-GUIDE-DOCUMENT"
        );
        assert_eq!(
            std::fs::read(out.join("_tmp/guide.txt")).unwrap(),
            b"TEMP-GUIDE-CONTENT"
        );
        assert_eq!(
            std::fs::read(out.join("docs/guide (2).txt")).unwrap(),
            b"SECOND-GUIDE-CONTENT"
        );

        // Selective extraction of a single file.
        let sel_out = tmp.path().join("sel");
        let sel_opts = ExtractOptions {
            selected_entries: vec!["bin/app.exe".to_string()],
            ..ExtractOptions::default()
        };
        let sel =
            HyperEngine::extract(&exe, &sel_out, &sel_opts, &CancelToken::new(), None).unwrap();
        assert_eq!(sel.extracted_files, 1, "method {method}");
        assert!(sel_out.join("bin/app.exe").exists());
        assert!(!sel_out.join("docs/guide.txt").exists());
    }
}
