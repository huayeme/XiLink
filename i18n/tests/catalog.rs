use serde_json::Value;
use std::fs;
use std::path::Path;
use xilink_i18n::tr;

#[test]
fn embedded_labels_and_named_fields_come_from_the_chinese_catalog() {
    let catalog: Value = serde_json::from_str(include_str!("../zh-CN.json")).unwrap();
    let open: &'static str = tr!(port.open);
    assert_eq!(open, catalog["port"]["open"]);
    let reason = "unavailable: {port}";
    let expected = catalog["serial"]["open_failed"]
        .as_str()
        .unwrap()
        .replace("{port}", "COM3")
        .replace("{error}", reason);
    assert_eq!(
        tr!(serial.open_failed, error = reason, port = "COM3"),
        expected
    );
}

#[test]
fn rust_sources_keep_chinese_in_the_catalog() {
    fn check(path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                if !entry.file_type().unwrap().is_symlink() {
                    check(&entry.path());
                }
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = fs::read_to_string(path).unwrap();
            for (index, line) in source.lines().enumerate() {
                assert!(
                    !line.chars().any(|c| matches!(c as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af)),
                    "move Chinese text to the catalog at {}:{}",
                    path.display(), index + 1
                );
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for name in ["build.rs", "src", "i18n"] {
        check(&root.join(name));
    }
}
