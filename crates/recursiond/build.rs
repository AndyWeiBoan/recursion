// Embeds every `locales/*.json` so a new language is one new file, and the window built
// for a browser (`target/web/`, when there is one: scripts/build-web.sh) so another computer's can open this daemon's Recursion.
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
    window();
}

fn window() {
    use flate2::{write::GzEncoder, Compression};
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/web");
    println!("cargo:rerun-if-changed={}", dist.display());
    println!("cargo:rerun-if-changed={}", dist.join("index.html").display());
    let mut files = Vec::new();
    if dist.join("index.html").is_file() {
        walk(&dist, &mut files);
    }
    files.sort();
    let dest = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut out = String::from("pub const WINDOW_FILES: &[(&str, &[u8])] = &[\n");
    for (i, p) in files.iter().enumerate() {
        let rel = p.strip_prefix(&dist).unwrap().to_string_lossy().replace('\\', "/");
        let asset = dest.join(format!("window-{i}.gz"));
        let mut encoder = GzEncoder::new(fs::File::create(&asset).unwrap(), Compression::best());
        std::io::copy(&mut fs::File::open(p).unwrap(), &mut encoder).unwrap();
        encoder.finish().unwrap();
        out += &format!("    ({rel:?}, include_bytes!({asset:?})),\n");
    }
    out += "];\n";
    fs::write(dest.join("window.rs"), out).unwrap();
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
