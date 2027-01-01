// Embeds every `locales/*.json` (shared with the UI) so a new language is one new file, and the built
// UI (`dist/`, when there is one) so another computer's browser can open this daemon's Recursion.
use std::{env, fs, path::{Path, PathBuf}};

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir).expect("locales/").filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    let mut out = String::from("pub const LOCALES: &[(&str, &str)] = &[\n");
    for p in &files {
        println!("cargo:rerun-if-changed={}", p.display());
        let code = p.file_stem().unwrap().to_string_lossy();
        out += &format!("    ({code:?}, include_str!({:?})),\n", p.canonicalize().unwrap());
    }
    out += "];\n";
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("locales.rs"), out).unwrap();
    ui("dist", "UI_FILES", "ui.rs", false);
    ui("target/web", "WINDOW_FILES", "window.rs", true);
}

fn ui(folder: &str, name: &str, file: &str, gzip: bool) {
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(folder);
    println!("cargo:rerun-if-changed={}", dist.display());
    println!("cargo:rerun-if-changed={}", dist.join("index.html").display());
    let mut files = Vec::new();
    if dist.join("index.html").is_file() {
        walk(&dist, &mut files);
    }
    files.sort();
    let dest = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut out = format!("pub const {name}: &[(&str, &[u8])] = &[\n");
    for (i, p) in files.iter().enumerate() {
        let rel = p.strip_prefix(&dist).unwrap().to_string_lossy().replace('\\', "/");
        let asset = if gzip {
            use flate2::{write::GzEncoder, Compression};
            let path = dest.join(format!("window-{i}.gz"));
            let mut encoder = GzEncoder::new(fs::File::create(&path).unwrap(), Compression::best());
            std::io::copy(&mut fs::File::open(p).unwrap(), &mut encoder).unwrap();
            encoder.finish().unwrap();
            path
        } else {
            p.canonicalize().unwrap()
        };
        out += &format!("    ({rel:?}, include_bytes!({asset:?})),\n");
    }
    out += "];\n";
    fs::write(dest.join(file), out).unwrap();
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}
