use std::{env, path::Path};

#[path = "config/generate.rs"]
mod generate;

fn main() {
    generate::numeric_defaults("config/defaults.json");
    let product = "XiLink";
    let version = concat!("V", env!("CARGO_PKG_VERSION"));
    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        println!("cargo:rerun-if-changed=src/static/XiLink.ico");
        let mut res = winres::WindowsResource::new();
        res.set("ProductName", product)
            .set("ProductVersion", version)
            .set("FileVersion", version)
            .set("FileDescription", product)
            .set("InternalName", env!("CARGO_PKG_NAME"))
            .set("OriginalFilename", &format!("{product}.exe"))
            .set_language(0x0409)
            .set_icon("src/static/XiLink.ico")
            .set_manifest(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges>
      <requestedExecutionLevel level="asInvoker" uiAccess="false" />
    </requestedPrivileges></security>
  </trustInfo>
</assembly>"#,
            );
        res.compile().unwrap();
        if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "gnu" {
            let output = env::var_os("OUT_DIR").unwrap();
            let resource = Path::new(&output).join("resource.o");
            println!(
                "cargo:rustc-link-arg-bin={}={}",
                product,
                resource.display()
            );
        }
    }
}
