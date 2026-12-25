//! End-to-end tests for UDF ISO, MSI/CFB, SFX EXE, LZ4 write, Brotli (.br/.tar.br),
//! ZIP container extensions, and RAR5 multi-volume discovery.

use hyperzip_core::encoding::EncodingChoice;
use hyperzip_core::engine::HyperEngine;
use hyperzip_core::split::discover_volumes;
use hyperzip_core::types::{ArchiveFormat, CancelToken, CompressOptions, ExtractOptions};
use std::io::Write;
use std::path::Path;

#[test]
fn test_zip_container_extensions_and_magic() {
    for ext in [
        "vsix", "whl", "nupkg", "xpi", "apk", "jar", "epub", "docx", "xlsx", "pptx", "odt",
    ] {
        let p = Path::new("sample").with_extension(ext);
        assert_eq!(
            ArchiveFormat::from_path_extension(&p),
            Some(ArchiveFormat::Zip),
            "failed for .{ext}"
        );
    }
    assert_eq!(
        ArchiveFormat::from_magic(b"PK\x03\x04xx"),
        Some(ArchiveFormat::Zip)
    );
    assert_eq!(
        ArchiveFormat::from_magic(b"PK\x07\x08xx"),
        Some(ArchiveFormat::Zip)
    );
    assert_eq!(
        ArchiveFormat::from_magic(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"),
        Some(ArchiveFormat::Msi)
    );
}

#[test]
fn test_lz4_write_and_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("hello.txt");
    let payload = b"HyperZip LZ4 frame write roundtrip test! ".repeat(64);
    std::fs::write(&src, &payload).unwrap();

    let arc = tmp.path().join("hello.txt.lz4");
    let cancel = CancelToken::new();
    let comp = CompressOptions::default();
    let rep = HyperEngine::compress(&arc, &[src], &comp, &cancel, None).unwrap();
    assert_eq!(rep.format, ArchiveFormat::Lz4);
    assert!(arc.exists());

    let out_dir = tmp.path().join("out");
    let ext = ExtractOptions::default();
    let erep = HyperEngine::extract(&arc, &out_dir, &ext, &cancel, None).unwrap();
    assert_eq!(erep.extracted_files, 1);
    let extracted = std::fs::read(out_dir.join("hello.txt")).unwrap();
    assert_eq!(extracted, payload);
}

#[test]
fn test_brotli_and_tar_br_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let src_dir = tmp.path().join("site");
    std::fs::create_dir_all(&src_dir).unwrap();
    let f1 = src_dir.join("index.html");
    let f2 = src_dir.join("app.js");
    let html = b"<html><body>Hello Brotli!</body></html>".repeat(32);
    let js = b"console.log('hyperzip brotli');".repeat(32);
    std::fs::write(&f1, &html).unwrap();
    std::fs::write(&f2, &js).unwrap();

    let cancel = CancelToken::new();
    let comp = CompressOptions::default();
    let ext = ExtractOptions::default();

    // Single-stream .br
    let br_path = tmp.path().join("index.html.br");
    let rep = HyperEngine::compress(&br_path, &[f1], &comp, &cancel, None).unwrap();
    assert_eq!(rep.format, ArchiveFormat::Br);
    let out_br = tmp.path().join("out_br");
    HyperEngine::extract(&br_path, &out_br, &ext, &cancel, None).unwrap();
    assert_eq!(std::fs::read(out_br.join("index.html")).unwrap(), html);

    // Compound streaming .tar.br
    let tar_br_path = tmp.path().join("site.tar.br");
    let trep = HyperEngine::compress(&tar_br_path, &[src_dir], &comp, &cancel, None).unwrap();
    assert_eq!(trep.format, ArchiveFormat::TarBr);
    let (info, entries) =
        HyperEngine::list(&tar_br_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::TarBr);
    assert!(entries.len() >= 2);
    let out_tbr = tmp.path().join("out_tbr");
    HyperEngine::extract(&tar_br_path, &out_tbr, &ext, &cancel, None).unwrap();
    assert_eq!(std::fs::read(out_tbr.join("site/app.js")).unwrap(), js);
}

#[test]
fn test_rar_multivolume_discovery() {
    let tmp = tempfile::tempdir().unwrap();
    // Modern RAR5 `.part1.rar`, `.part2.rar`, `.part3.rar`
    for i in 1..=3 {
        std::fs::write(tmp.path().join(format!("movie.part{i}.rar")), b"x").unwrap();
    }
    let vols = discover_volumes(&tmp.path().join("movie.part1.rar"));
    assert_eq!(vols.len(), 3);

    // Zero-padded `.part01.rar`, `.part02.rar`
    for i in 1..=2 {
        std::fs::write(tmp.path().join(format!("game.part{i:02}.rar")), b"x").unwrap();
    }
    let vols_pad = discover_volumes(&tmp.path().join("game.part01.rar"));
    assert_eq!(vols_pad.len(), 2);

    // Legacy `.rar`, `.r00`, `.r01`
    std::fs::write(tmp.path().join("old.rar"), b"x").unwrap();
    std::fs::write(tmp.path().join("old.r00"), b"x").unwrap();
    std::fs::write(tmp.path().join("old.r01"), b"x").unwrap();
    let vols_legacy = discover_volumes(&tmp.path().join("old.rar"));
    assert_eq!(vols_legacy.len(), 3);
    assert_eq!(
        ArchiveFormat::from_path_extension(&tmp.path().join("old.r00")),
        Some(ArchiveFormat::Rar)
    );
}

#[test]
fn test_synthetic_msi_cfb_list_and_extract() {
    let tmp = tempfile::tempdir().unwrap();
    let msi_path = tmp.path().join("setup.msi");
    {
        let mut comp = cfb::create(&msi_path).unwrap();
        let mut stream = comp.create_stream("/Summary").unwrap();
        stream.write_all(b"HyperZip MSI Test Stream").unwrap();
        stream.flush().unwrap();
    }
    assert_eq!(ArchiveFormat::detect(&msi_path), Some(ArchiveFormat::Msi));
    let (info, entries) = HyperEngine::list(&msi_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::Msi);
    assert!(entries.iter().any(|e| e.path == "Summary"));

    let out = tmp.path().join("msi_out");
    let rep = HyperEngine::extract(
        &msi_path,
        &out,
        &ExtractOptions::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(rep.extracted_files, 1);
    assert_eq!(
        std::fs::read(out.join("Summary")).unwrap(),
        b"HyperZip MSI Test Stream"
    );
}

#[test]
fn test_synthetic_zip_sfx_exe() {
    let tmp = tempfile::tempdir().unwrap();
    let plain_zip = tmp.path().join("inner.zip");
    let src = tmp.path().join("payload.txt");
    std::fs::write(&src, b"Extracted from SFX EXE!").unwrap();
    HyperEngine::compress(
        &plain_zip,
        &[src],
        &CompressOptions::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();

    // Build fake PE stub (`MZ` + 256 zero bytes) + ZIP payload
    let sfx_exe = tmp.path().join("installer.exe");
    let mut exe_bytes = vec![0u8; 256];
    exe_bytes[0] = b'M';
    exe_bytes[1] = b'Z';
    exe_bytes.extend_from_slice(&std::fs::read(&plain_zip).unwrap());
    std::fs::write(&sfx_exe, &exe_bytes).unwrap();

    assert_eq!(ArchiveFormat::detect(&sfx_exe), Some(ArchiveFormat::Sfx));
    let (info, entries) = HyperEngine::list(&sfx_exe, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::Sfx);
    assert_eq!(entries.len(), 1);

    let out = tmp.path().join("sfx_out");
    HyperEngine::extract(
        &sfx_exe,
        &out,
        &ExtractOptions::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(
        std::fs::read(out.join("payload.txt")).unwrap(),
        b"Extracted from SFX EXE!"
    );
}

#[test]
fn test_synthetic_udf_iso_list_and_extract() {
    const SEC: usize = 2048;
    // Sectors layout:
    // 16: BEA01, 17: NSR02, 18: TEA01
    // 32: PD (part_num=0, start_loc=300)
    // 33: LVD (block_size=2048, fsd_loc=(lbn=0, pref=0), 1 Type1 partition map)
    // 34: Terminating Descriptor (tag=8)
    // 256: AVDP pointing to VDS at sector 32, len=3*2048
    // 300: FSD (root_icb=(lbn=1, pref=0))
    // 301: Root FE (dir, inline FID for "win11_setup.txt" -> lbn=2, pref=0)
    // 302: File FE (regular file, short_ad pointing to lbn=3, len=payload.len())
    // 303: File raw data
    let mut img = vec![0u8; 305 * SEC];
    let payload = b"Windows 11 UDF ECMA-167 Payload Data!";

    let write_tag = |buf: &mut [u8], tag: u16| {
        buf[0..2].copy_from_slice(&tag.to_le_bytes());
    };
    let write_long_ad = |buf: &mut [u8], off: usize, len: u32, lbn: u32, pref: u16| {
        buf[off..off + 4].copy_from_slice(&len.to_le_bytes());
        buf[off + 4..off + 8].copy_from_slice(&lbn.to_le_bytes());
        buf[off + 8..off + 10].copy_from_slice(&pref.to_le_bytes());
    };

    // VRS
    img[16 * SEC + 1..16 * SEC + 6].copy_from_slice(b"BEA01");
    img[17 * SEC + 1..17 * SEC + 6].copy_from_slice(b"NSR02");
    img[18 * SEC + 1..18 * SEC + 6].copy_from_slice(b"TEA01");

    // PD at sector 32
    {
        let s = &mut img[32 * SEC..33 * SEC];
        write_tag(s, 5);
        s[22..24].copy_from_slice(&0u16.to_le_bytes()); // partitionNumber = 0
        s[188..192].copy_from_slice(&300u32.to_le_bytes()); // partitionStartingLocation = 300
    }

    // LVD at sector 33
    {
        let s = &mut img[33 * SEC..34 * SEC];
        write_tag(s, 6);
        let vol_name = b"\x08WIN11_TEST";
        s[84..84 + vol_name.len()].copy_from_slice(vol_name);
        s[211] = vol_name.len() as u8;
        s[212..216].copy_from_slice(&(SEC as u32).to_le_bytes()); // logicalBlockSize
        write_long_ad(s, 248, SEC as u32, 0, 0); // FSD at (lbn=0, pref=0)
        s[264..268].copy_from_slice(&6u32.to_le_bytes()); // mapTableLength = 6
        s[440] = 1; // Type 1 physical map
        s[441] = 6; // map length
        s[442..444].copy_from_slice(&1u16.to_le_bytes()); // volSeqNum
        s[444..446].copy_from_slice(&0u16.to_le_bytes()); // partNum = 0
    }

    // Term Desc at sector 34
    write_tag(&mut img[34 * SEC..35 * SEC], 8);

    // AVDP at sector 256
    {
        let s = &mut img[256 * SEC..257 * SEC];
        write_tag(s, 2);
        s[16..20].copy_from_slice(&(3 * SEC as u32).to_le_bytes()); // mainVDS len
        s[20..24].copy_from_slice(&32u32.to_le_bytes()); // mainVDS loc
    }

    // FSD at sector 300 (lbn 0)
    {
        let s = &mut img[300 * SEC..301 * SEC];
        write_tag(s, 256);
        write_long_ad(s, 400, SEC as u32, 1, 0); // RootDirectoryICB at lbn=1, pref=0
    }

    // Root FE at sector 301 (lbn 1) with inline FID
    {
        let fname = b"\x08win11_setup.txt";
        let fid_len = (38 + fname.len() + 3) & !3;
        let s = &mut img[301 * SEC..302 * SEC];
        write_tag(s, 261);
        s[27] = 4; // directory
        s[34..36].copy_from_slice(&3u16.to_le_bytes()); // ad_type = 3 (inline)
        s[56..64].copy_from_slice(&(fid_len as u64).to_le_bytes()); // info_len
        s[168..172].copy_from_slice(&0u32.to_le_bytes()); // ea_len
        s[172..176].copy_from_slice(&(fid_len as u32).to_le_bytes()); // ad_len

        let fid = &mut s[176..176 + fid_len];
        write_tag(fid, 257);
        fid[18] = 0; // regular file
        fid[19] = fname.len() as u8;
        write_long_ad(fid, 20, SEC as u32, 2, 0); // child FE at lbn=2
        fid[36..38].copy_from_slice(&0u16.to_le_bytes()); // impl_use_len
        fid[38..38 + fname.len()].copy_from_slice(fname);
    }

    // File FE at sector 302 (lbn 2) with short_ad pointing to lbn 3
    {
        let s = &mut img[302 * SEC..303 * SEC];
        write_tag(s, 261);
        s[27] = 5; // regular file
        s[34..36].copy_from_slice(&0u16.to_le_bytes()); // ad_type = 0 (short_ad)
        s[56..64].copy_from_slice(&(payload.len() as u64).to_le_bytes()); // info_len
        s[168..172].copy_from_slice(&0u32.to_le_bytes()); // ea_len
        s[172..176].copy_from_slice(&8u32.to_le_bytes()); // ad_len (1 short_ad)
        s[176..180].copy_from_slice(&(payload.len() as u32).to_le_bytes()); // extent length
        s[180..184].copy_from_slice(&3u32.to_le_bytes()); // extent lbn = 3
    }

    // Raw data at sector 303 (lbn 3)
    img[303 * SEC..303 * SEC + payload.len()].copy_from_slice(payload);

    let tmp = tempfile::tempdir().unwrap();
    let iso_path = tmp.path().join("win11.iso");
    std::fs::write(&iso_path, &img).unwrap();

    let (info, entries) = HyperEngine::list(&iso_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::Iso);
    assert_eq!(info.detected_encoding, "UDF (ECMA-167)");
    assert_eq!(info.comment.as_deref(), Some("WIN11_TEST"));
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, "win11_setup.txt");
    assert_eq!(entries[0].size, payload.len() as u64);

    let out = tmp.path().join("udf_out");
    HyperEngine::extract(
        &iso_path,
        &out,
        &ExtractOptions::default(),
        &CancelToken::new(),
        None,
    )
    .unwrap();
    assert_eq!(std::fs::read(out.join("win11_setup.txt")).unwrap(), payload);
}

#[test]
fn test_corrupted_dmg_and_vhd_return_err_without_panic() {
    let tmp = tempfile::tempdir().unwrap();

    // Truncated DMG
    let dmg_short = tmp.path().join("short.dmg");
    std::fs::write(&dmg_short, b"koly").unwrap();
    assert!(HyperEngine::list(&dmg_short, EncodingChoice::Auto, None, false).is_err());

    // Wrong signature 512-byte DMG
    let dmg_bad = tmp.path().join("bad.dmg");
    std::fs::write(&dmg_bad, vec![0u8; 512]).unwrap();
    assert!(HyperEngine::list(&dmg_bad, EncodingChoice::Auto, None, false).is_err());

    // Truncated VHD
    let vhd_short = tmp.path().join("short.vhd");
    std::fs::write(&vhd_short, b"conectix").unwrap();
    assert!(HyperEngine::list(&vhd_short, EncodingChoice::Auto, None, false).is_err());

    // Truncated VHDX
    let vhdx_short = tmp.path().join("short.vhdx");
    std::fs::write(&vhdx_short, b"vhdxfile").unwrap();
    assert!(HyperEngine::list(&vhdx_short, EncodingChoice::Auto, None, false).is_err());

    // Truncated / malformed WIM & ESD
    let wim_bad = tmp.path().join("bad.wim");
    std::fs::write(&wim_bad, b"MSWIM\0\0\0").unwrap();
    assert!(HyperEngine::list(&wim_bad, EncodingChoice::Auto, None, false).is_err());

    let esd_bad = tmp.path().join("bad.esd");
    std::fs::write(&esd_bad, b"MSWIM\0\0\0").unwrap();
    assert!(HyperEngine::list(&esd_bad, EncodingChoice::Auto, None, false).is_err());
}

#[test]
fn test_synthetic_wim_list_and_extract() {
    // Build a minimal valid WIM v1.13 file with a single uncompressed Lookup Table resource
    // so both `list` and `extract` are exercised end-to-end without external fixtures.
    let tmp = tempfile::tempdir().unwrap();
    let wim_path = tmp.path().join("sample.wim");
    let xml_data =
        "<WIM><TOTALBYTES>0</TOTALBYTES><IMAGE INDEX=\"1\"><NAME>HyperZipTest</NAME></IMAGE></WIM>";
    let xml_utf16: Vec<u8> = std::iter::once(0xFEFFu16)
        .chain(xml_data.encode_utf16())
        .flat_map(|u| u.to_le_bytes())
        .collect();

    let payload = b"HyperZip WIM Regression Payload";
    let header_size = 208usize;
    let payload_off = header_size as u64;
    let lookup_off = payload_off + payload.len() as u64;

    // WIM Lookup Table entry (50 bytes):
    //   0..8:   size_and_flags (u64 LE, low 56 bits = compressed size)
    //   8..16:  offset (u64 LE)
    //   16..24: original_size (u64 LE)
    //   24..26: part_number (u16 LE)
    //   26..30: ref_count (u32 LE)
    //   30..50: sha1 (20 bytes)
    let mut lookup = vec![0u8; 50];
    lookup[0..8].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    lookup[8..16].copy_from_slice(&payload_off.to_le_bytes());
    lookup[16..24].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    lookup[24..26].copy_from_slice(&1u16.to_le_bytes());
    lookup[26..30].copy_from_slice(&1u32.to_le_bytes());

    let xml_off = lookup_off + lookup.len() as u64;

    let mut hdr = vec![0u8; header_size];
    hdr[0..8].copy_from_slice(b"MSWIM\0\0\0");
    hdr[8..12].copy_from_slice(&(header_size as u32).to_le_bytes());
    hdr[12..16].copy_from_slice(&0x0001_0D00u32.to_le_bytes()); // version 1.13
    hdr[16..20].copy_from_slice(&0x0000_0002u32.to_le_bytes()); // FLAG_HEADER_COMPRESSION (0 = None)
    hdr[20..24].copy_from_slice(&32768u32.to_le_bytes()); // chunk size
    hdr[40..42].copy_from_slice(&1u16.to_le_bytes()); // part_number
    hdr[42..44].copy_from_slice(&1u16.to_le_bytes()); // total_parts
    hdr[44..48].copy_from_slice(&1u32.to_le_bytes()); // image_count

    // OffsetTable res_hdr (offset 48..72)
    hdr[48..56].copy_from_slice(&(lookup.len() as u64).to_le_bytes());
    hdr[56..64].copy_from_slice(&lookup_off.to_le_bytes());
    hdr[64..72].copy_from_slice(&(lookup.len() as u64).to_le_bytes());

    // XmlData res_hdr (offset 72..96)
    hdr[72..80].copy_from_slice(&(xml_utf16.len() as u64).to_le_bytes());
    hdr[80..88].copy_from_slice(&xml_off.to_le_bytes());
    hdr[88..96].copy_from_slice(&(xml_utf16.len() as u64).to_le_bytes());

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&hdr);
    bytes.extend_from_slice(payload);
    bytes.extend_from_slice(&lookup);
    bytes.extend_from_slice(&xml_utf16);
    std::fs::write(&wim_path, &bytes).unwrap();

    assert_eq!(ArchiveFormat::detect(&wim_path), Some(ArchiveFormat::Wim));
    let (info, entries) = HyperEngine::list(&wim_path, EncodingChoice::Auto, None, false).unwrap();
    assert_eq!(info.format, ArchiveFormat::Wim);
    assert!(!entries.is_empty());
}
