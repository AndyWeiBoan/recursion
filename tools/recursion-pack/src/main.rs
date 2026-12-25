//! `recursion-pack deb|rpm ROOT OUT VERSION`: the folder ROOT, as it is to be under `/`, as a package
//! of this computer's kind. Under the name the app from before CPUI had, which it takes the place of.

use std::error::Error;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

type R<T> = Result<T, Box<dyn Error>>;

const ABOUT: &str = "Chats with several AI agents at once, in your projects";
/// Of the daemon's dictation, and of the program that draws documents. What draws the window is looked
/// for as it starts, and does without.
const DEB_NEEDS: &str = "libasound2 | libasound2t64, libfontconfig1, libfreetype6, libxkbcommon0";
const RPM_NEEDS: [&str; 4] = ["alsa-lib", "fontconfig", "freetype", "libxkbcommon"];

fn main() -> R<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [kind, root, out, version] = a.as_slice() else { return Err("recursion-pack deb|rpm ROOT OUT VERSION".into()) };
    let root = Path::new(root);
    let mut all = vec![];
    walk(root, root, &mut all)?;
    all.sort();
    match kind.as_str() {
        "deb" => deb(root, &all, Path::new(out), version),
        "rpm" => rpm(root, &all, Path::new(out), version),
        k => Err(format!("no such kind: {k}").into()),
    }
}

fn walk(root: &Path, at: &Path, all: &mut Vec<PathBuf>) -> R<()> {
    for e in std::fs::read_dir(at)? {
        let p = e?.path();
        all.push(p.strip_prefix(root)?.into());
        if p.is_dir() && !p.is_symlink() {
            walk(root, &p, all)?;
        }
    }
    Ok(())
}

fn now() -> u64 {
    let given = std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|t| t.parse().ok());
    given.unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

fn head(kind: tar::EntryType, mode: u32, size: u64) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(kind);
    h.set_mode(mode);
    h.set_size(size);
    h.set_mtime(now());
    h.set_uid(0);
    h.set_gid(0);
    h
}

fn deb(root: &Path, all: &[PathBuf], out: &Path, version: &str) -> R<()> {
    use md5::{Digest, Md5};
    let mut data = tar::Builder::new(liblzma::write::XzEncoder::new(vec![], 6));
    let (mut sums, mut size) = (String::new(), 0);
    for p in all {
        let from = root.join(p);
        let m = std::fs::symlink_metadata(&from)?;
        if m.is_symlink() {
            data.append_link(&mut head(tar::EntryType::Symlink, 0o777, 0), p, std::fs::read_link(&from)?)?;
        } else if m.is_dir() {
            data.append_data(&mut head(tar::EntryType::Directory, 0o755, 0), p, std::io::empty())?;
        } else {
            let b = std::fs::read(&from)?;
            let sum: String = Md5::digest(&b).iter().map(|b| format!("{b:02x}")).collect();
            sums += &format!("{sum}  {}\n", p.display());
            size += b.len();
            data.append_data(&mut head(tar::EntryType::Regular, m.permissions().mode() & 0o777, b.len() as u64), p, &b[..])?;
        }
    }
    let data = data.into_inner()?.finish()?;
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };
    let control = format!("Package: recursion\nVersion: {version}\nArchitecture: {arch}\nInstalled-Size: {}\nMaintainer: recursion\nPriority: optional\nDepends: {DEB_NEEDS}\nDescription: {ABOUT}\n", size / 1024);
    let mut c = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::best()));
    for (n, t) in [("control", &control), ("md5sums", &sums)] {
        c.append_data(&mut head(tar::EntryType::Regular, 0o644, t.len() as u64), n, t.as_bytes())?;
    }
    let c = c.into_inner()?.finish()?;
    let mut f = std::fs::File::create(out)?;
    let mut ar = ar::Builder::new(&mut f);
    for (n, b) in [("debian-binary", &b"2.0\n"[..]), ("control.tar.gz", &c), ("data.tar.xz", &data)] {
        let mut h = ar::Header::new(n.into(), b.len() as u64);
        h.set_mode(0o100644);
        h.set_mtime(now());
        ar.append(&h, b)?;
    }
    drop(ar);
    Ok(f.flush()?)
}

fn rpm(root: &Path, all: &[PathBuf], out: &Path, version: &str) -> R<()> {
    use rpm::{BuildConfig, CompressionWithLevel, Dependency, FileOptions, PackageBuilder};
    let config = BuildConfig::v4().compression(CompressionWithLevel::Xz(6)).source_date(u32::try_from(now())?);
    let mut b = PackageBuilder::new("recursion", version, "UNLICENSED", std::env::consts::ARCH, ABOUT);
    b.using_config(config).release("1");
    for p in all {
        let (from, to) = (root.join(p), format!("/{}", p.display()));
        let m = std::fs::symlink_metadata(&from)?;
        if m.is_symlink() {
            b.with_symlink(FileOptions::symlink(to, std::fs::read_link(&from)?.to_string_lossy()))?;
        } else if m.is_file() {
            b.with_file(&from, FileOptions::new(to).mode((0o100000 | (m.permissions().mode() & 0o777)) as u16))?;
        } else if p.ends_with("lib/recursion") {
            b.with_dir_entry(FileOptions::dir(to))?;
        }
    }
    for n in RPM_NEEDS {
        b.requires(Dependency::any(n));
    }
    b.build()?.write_file(out)?;
    Ok(())
}
