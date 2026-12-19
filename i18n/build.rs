use std::collections::BTreeMap;
use std::fmt::Write;
use std::{env, fs, path::PathBuf};

fn main() {
    const LANGUAGE: &str = "zh-CN.json";
    println!("cargo:rerun-if-changed={LANGUAGE}");
    let catalog: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_slice(&fs::read(LANGUAGE).expect("read language file"))
            .expect("invalid language file");
    let mut source = String::from("#[macro_export]\nmacro_rules! tr {\n");
    for (group, messages) in catalog {
        for (key, text) in messages {
            for part in [&group, &key] {
                assert!(
                    part.starts_with(|c: char| c.is_ascii_lowercase())
                        && part
                            .bytes()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'),
                    "invalid translation key: {part}"
                );
            }
            assert!(!text.trim().is_empty(), "empty translation: {group}.{key}");
            if text.contains('{') {
                writeln!(
                    source,
                    "({group}.{key}, $($args:tt)+) => {{ ::std::format!({text:?}, $($args)+) }};"
                )
                .unwrap();
            } else {
                writeln!(source, "({group}.{key}) => {{ {text:?} }};").unwrap();
            }
        }
    }
    source.push_str("}\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("messages.rs"), source).expect("write translations");
}
