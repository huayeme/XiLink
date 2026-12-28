use std::{env, path::Path};

// Make numeric defaults available in const contexts, including array lengths.
// Each use site checks the literal against the type required by the consumer.
pub fn numeric_defaults(path: &str) {
    println!("cargo:rerun-if-changed={path}");
    let config: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut source = String::from("macro_rules! setting {\n");
    for (section, fields) in config.as_object().unwrap() {
        for (key, value) in fields.as_object().unwrap() {
            let valid = |s: &str| s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
            assert!(
                valid(section) && valid(key),
                "invalid setting {section}.{key}"
            );
            let number = value
                .as_u64()
                .filter(|n| *n > 0)
                .unwrap_or_else(|| panic!("{section}.{key} must be a positive integer"));
            source.push_str(&format!("({section}.{key}) => {{ {number} }};\n"));
        }
    }
    source.push_str("}\n");
    let output = env::var_os("OUT_DIR").unwrap();
    std::fs::write(Path::new(&output).join("defaults.rs"), source).unwrap();
}
