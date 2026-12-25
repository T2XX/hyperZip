use super::layout::{
    deduplicate_target_path, find_media_source, msi_dir_segment, msi_long_name,
    resolve_dir_segments,
};
use std::collections::{HashMap, HashSet};

#[test]
fn msi_short_long_parsing_and_dir_resolution() {
    assert_eq!(msi_long_name("APP1~1.EXE|Demo.exe"), "Demo.exe");
    assert_eq!(msi_long_name("plain.txt"), "plain.txt");
    assert_eq!(msi_long_name("SHORT~1.TXT|"), "SHORT~1.TXT");
    assert_eq!(msi_dir_segment("Sys|System"), Some("System".to_string()));
    assert_eq!(msi_dir_segment("."), None);
    assert_eq!(msi_dir_segment("APP|MyApp"), Some("MyApp".to_string()));

    let mut raw_dirs: HashMap<String, (String, String)> = HashMap::new();
    raw_dirs.insert("TARGETDIR".into(), ("".into(), "SourceDir".into()));
    raw_dirs.insert(
        "ProgramFilesFolder".into(),
        ("TARGETDIR".into(), ".".into()),
    );
    raw_dirs.insert(
        "INSTALLDIR".into(),
        ("ProgramFilesFolder".into(), "APP~1|MyApp".into()),
    );
    raw_dirs.insert("DOCDIR".into(), ("INSTALLDIR".into(), "docs|Docs".into()));
    raw_dirs.insert("LOOP_A".into(), ("LOOP_B".into(), "A".into()));
    raw_dirs.insert("LOOP_B".into(), ("LOOP_A".into(), "B".into()));

    let mut memo = HashMap::new();
    for id in raw_dirs.keys() {
        resolve_dir_segments(id, &raw_dirs, &mut memo, &mut HashSet::new());
    }
    assert_eq!(memo["TARGETDIR"], Vec::<String>::new());
    assert_eq!(memo["INSTALLDIR"], vec!["MyApp".to_string()]);
    assert_eq!(
        memo["DOCDIR"],
        vec!["MyApp".to_string(), "Docs".to_string()]
    );
    assert!(memo.contains_key("LOOP_A"));

    assert_eq!(find_media_source(1, &[(2, 0), (4, 1)]), Some(0));
    assert_eq!(find_media_source(4, &[(2, 0), (4, 1)]), Some(1));
    assert_eq!(find_media_source(9, &[(2, 0), (4, 1)]), None);

    let mut used = HashSet::new();
    assert_eq!(
        deduplicate_target_path("Demo/App.exe", &mut used),
        "Demo/App.exe"
    );
    assert_eq!(
        deduplicate_target_path("demo/app.exe", &mut used),
        "demo/app (2).exe"
    );
}
