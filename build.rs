//! The toolchain in `rust-toolchain.toml` has no link files for two Windows libraries that the camera reader needs.
//! The linker can read the libraries themselves instead. Copies are used, so that it finds these two and nothing else.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("TARGET").is_ok_and(|t| t.ends_with("windows-gnullvm")) {
        let (Ok(windows), Ok(out)) = (std::env::var("SystemRoot"), std::env::var("OUT_DIR")) else { return };
        for name in ["bcrypt.dll", "advapi32.dll"] {
            let from = std::path::Path::new(&windows).join("System32").join(name);
            if let Err(e) = std::fs::copy(&from, std::path::Path::new(&out).join(name)) { println!("cargo:warning={} can't be read: {e}", from.display()); }
        }
        println!("cargo:rustc-link-search=native={out}");
    }
}
