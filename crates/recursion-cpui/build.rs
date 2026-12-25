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
    // Where newer releases are asked for, and whose they are to be: the app's own, but in a trial of the
    // whole way with releases that aren't ones.
    for (name, a) in [("FEED", "\"endpoints\": ["), ("KEY", "\"pubkey\": \"")] {
        let var = format!("RECURSION_TRIAL_{name}");
        println!("cargo::rerun-if-env-changed={var}");
        let v = std::env::var(&var).unwrap_or_else(|_| between("src-tauri/tauri.conf.json", a, if name == "KEY" { "\"" } else { "]" }).trim_matches(['"', ' ', '\n']).to_string());
        println!("cargo::rustc-env={name}={v}");
    }
    println!("cargo::rustc-env=TRIAL={}", std::env::var("RECURSION_TRIAL_FEED").is_ok());
    println!("cargo::rustc-env=PROTOCOL={}", between("crates/recursiond/src/main.rs", "const PROTOCOL: u32 =", ";"));
}
