//! What a browser hasn't, by the names the standard library gives it. Elsewhere these are its own.
//!
//! In a browser the window is as one of another computer (remote.rs): its files are fetched from the
//! daemon and kept in memory, by the path of their copy. What is under [`HOME`] (how the window was
//! left, drafts) is kept in the browser's own storage. Nothing there may wait: no thread runs beside
//! the page, so `spawn` runs the closure on the page after this frame: never one that loops or blocks.

/// Whether the window is in a browser's page.
pub const WEB: bool = cfg!(target_arch = "wasm32");

#[cfg(not(target_arch = "wasm32"))]
pub use std::{env::temp_dir, fs, process::id, thread, time};

/// Whether there is a file, a fetched copy too.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_file(p: &std::path::Path) -> bool {
    p.is_file()
}

/// How large a file is, a fetched copy too.
#[cfg(not(target_arch = "wasm32"))]
pub fn len(p: &std::path::Path) -> Option<u64> {
    std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// What is in a folder, by their paths.
#[cfg(not(target_arch = "wasm32"))]
pub fn files_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).collect()
}

#[cfg(target_arch = "wasm32")]
pub use page::*;

#[cfg(target_arch = "wasm32")]
mod page {
    use std::path::{Path, PathBuf};
    pub use web_time as time;

    /// The folder whose files the browser keeps (`localStorage`); others last as long as the page.
    pub const HOME: &str = "/recursion";

    pub fn id() -> u32 {
        1
    }

    pub fn temp_dir() -> PathBuf {
        "/tmp".into()
    }

    /// Runs on the page, a piece each time it waits for something.
    pub fn later(f: impl std::future::Future<Output = ()> + 'static) {
        wasm_bindgen_futures::spawn_local(f);
    }

    /// Waits without holding the page.
    pub async fn pause(ms: i32) {
        let p = js_sys::Promise::new(&mut |ok, _| {
            let _ = web_sys::window().unwrap().set_timeout_with_callback_and_timeout_and_arguments_0(&ok, ms);
        });
        let _ = wasm_bindgen_futures::JsFuture::from(p).await;
    }

    pub fn is_file(p: &Path) -> bool {
        fs::read(p).is_ok()
    }

    pub fn len(p: &Path) -> Option<u64> {
        fs::read(p).ok().map(|b| b.len() as u64)
    }

    /// What the browser keeps in a folder under [`HOME`], by their paths.
    pub fn files_in(dir: &Path) -> Vec<PathBuf> {
        let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok()?) else { return vec![] };
        let all = (0..s.length().unwrap_or(0)).filter_map(|i| s.key(i).ok()?.map(PathBuf::from));
        all.filter(|p| p.parent() == Some(dir)).collect()
    }

    /// The system clipboard's text. The browser may ask first; none if it says no, or has none to give
    /// (a page neither of this computer nor over https).
    pub async fn clipboard() -> Option<String> {
        let c = web_sys::window()?.navigator().clipboard();
        if c.is_undefined() {
            return None;
        }
        wasm_bindgen_futures::JsFuture::from(c.read_text()).await.ok()?.as_string()
    }

    /// Files by name, as `std::fs` has them: only what is here, the rest answers that it can't.
    pub mod fs {
        use base64::{engine::general_purpose::STANDARD, Engine};
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::io::{Error, ErrorKind, Result};
        use std::path::{Path, PathBuf};
        pub use std::fs::*;

        thread_local! {
            static KEPT: RefCell<HashMap<PathBuf, std::rc::Rc<Vec<u8>>>> = RefCell::default();
        }

        fn own(p: &Path) -> Option<(web_sys::Storage, String)> {
            p.starts_with(super::HOME).then(|| Some((web_sys::window()?.local_storage().ok()??, p.to_string_lossy().into_owned())))?
        }

        pub fn read(p: impl AsRef<Path>) -> Result<Vec<u8>> {
            let p = p.as_ref();
            let got = match own(p) {
                Some((s, k)) => s.get_item(&k).ok().flatten().and_then(|v| STANDARD.decode(v).ok()),
                None => KEPT.with_borrow(|k| k.get(p).map(|b| b.to_vec())),
            };
            got.ok_or_else(|| Error::from(ErrorKind::NotFound))
        }

        pub fn read_to_string(p: impl AsRef<Path>) -> Result<String> {
            String::from_utf8(read(p)?).map_err(|e| Error::new(ErrorKind::InvalidData, e))
        }

        pub fn write(p: impl AsRef<Path>, data: impl AsRef<[u8]>) -> Result<()> {
            let (p, data) = (p.as_ref(), data.as_ref());
            match own(p) {
                // The browser says no when its room is used up.
                Some((s, k)) => s.set_item(&k, &STANDARD.encode(data)).map_err(|_| Error::from(ErrorKind::StorageFull)),
                None => {
                    KEPT.with_borrow_mut(|k| k.insert(p.into(), std::rc::Rc::new(data.to_vec())));
                    Ok(())
                }
            }
        }

        pub fn remove_file(p: impl AsRef<Path>) -> Result<()> {
            let p = p.as_ref();
            match own(p) {
                Some((s, k)) => drop(s.remove_item(&k)),
                None => drop(KEPT.with_borrow_mut(|k| k.remove(p))),
            }
            Ok(())
        }

        pub fn rename(a: impl AsRef<Path>, b: impl AsRef<Path>) -> Result<()> {
            write(b, read(&a)?)?;
            remove_file(a)
        }

        /// A folder is only part of a name here.
        pub fn create_dir_all(_: impl AsRef<Path>) -> Result<()> {
            Ok(())
        }
    }

    pub mod thread {
        pub use std::thread::Result;
        /// Nobody waits for it: it could never end meanwhile.
        pub struct JoinHandle;

        pub fn spawn<T: 'static>(f: impl FnOnce() -> T + 'static) -> JoinHandle {
            super::later(async move { drop(f()) });
            JoinHandle
        }

        pub fn sleep(_: std::time::Duration) {
            panic!("a page can't wait: use sys::pause");
        }

        #[derive(Default)]
        pub struct Builder;
        impl Builder {
            pub fn new() -> Builder {
                Builder
            }
            pub fn name(self, _: String) -> Builder {
                self
            }
            pub fn spawn<T: 'static>(self, f: impl FnOnce() -> T + 'static) -> std::io::Result<JoinHandle> {
                Ok(spawn(f))
            }
        }
    }
}
