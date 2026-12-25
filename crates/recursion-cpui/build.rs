//! The release this window is of, and what it speaks with its daemon: read from where they are said,
//! this being a workspace of its own.
fn main() {
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let between = |file: &str, a: &str, b: &str| {
        let p = root.join(file);
        println!("cargo::rerun-if-changed={}", p.display());
        let t = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let from = t.find(a).unwrap_or_else(|| panic!("no {a} in {file}")) + a.len();
        t[from..].split(b).next().unwrap().trim().to_string()
    };
    println!("cargo::rustc-env=RELEASE={}", between("Cargo.toml", "\nversion = \"", "\""));
    println!("cargo::rustc-env=PROTOCOL={}", between("crates/recursiond/src/main.rs", "const PROTOCOL: u32 =", ";"));
}
