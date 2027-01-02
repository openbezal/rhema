//! Run-time discovery and one-time loading of the OMT runtime, on the pattern of `rhema-ndi`.
//!
//! OMT is two libraries that must sit in one folder: `libomt` (protocol) and `libvmx` (codec,
//! which `libomt` opens by name on its first frame). Search order: explicit path →
//! `RHEMA_OMT_RUNTIME` (a file, for development) → bundled dirs given by the app → its checked
//! dirs, where only the official files are accepted (OUT-43). There is no standard system
//! location. A failure lists every path tried.
//!
//! Loaded at most once per process and never unloaded: the library is .NET compiled to native
//! code, which cannot be unloaded.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use libloading::Library;
use sha2::{Digest, Sha256};

use crate::OmtError;
use crate::ffi::{self, Api};

/// How to find the runtime.
#[derive(Clone, Debug, Default)]
pub struct LoadOptions {
    /// A specific `libomt` file to try first (settings override or tests).
    pub explicit: Option<PathBuf>,
    /// Directories bundled with the app, protected by its own signature.
    pub bundled_dirs: Vec<PathBuf>,
    /// Directories other programs can write to, such as the app's data folder. Files there are
    /// loaded only if they are exactly the official ones.
    pub checked_dirs: Vec<PathBuf>,
}

impl LoadOptions {
    /// The folders beside the running program: its own, and on macOS `../Resources` and
    /// `../Frameworks` inside the `.app`.
    pub fn with_exe_dirs(mut self) -> Self {
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            if cfg!(target_os = "macos") {
                self.bundled_dirs.extend([dir.join("../Resources"), dir.join("../Frameworks")]);
            }
            self.bundled_dirs.push(dir);
        }
        self
    }
}

/// SHA-256 of `(libomt, libvmx)` in the official 1.0.0.19 release for this platform.
const OFFICIAL: Option<(&str, &str)> = if cfg!(target_os = "macos") {
    Some((
        "3b215b01f354da1132c6c48870530a36b814c9149b6cbb92d114faacac9a25fc",
        "8a69beac08f040851a88dfd1127b8a4d0141ce3864c56d66e4c08cd287883f37",
    ))
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some((
        "673b1d33222295f1c9190c54cefc89d5e322301702532e2c8fe78a16e8aa28da",
        "effd2eb33a85689da940ab6744cf8931448445144c5d7991ac50908800af19be",
    ))
} else if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
    Some((
        "a4d51dbc2434f54cf9bcb5fa6ac85bb3d1580374ae686a113187481549d59425",
        "ac0720078b8ff6e10eb5a6aaddc8956eb1a7720f985ed917727378a55b36c2f2",
    ))
} else {
    None
};

fn is_file_with(path: &Path, sha256: &str) -> bool {
    let hash = |b: Vec<u8>| Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect::<String>();
    std::fs::read(path).is_ok_and(|b| hash(b) == sha256)
}

fn is_official(omt: &Path, vmx: &Path) -> bool {
    OFFICIAL.is_some_and(|(o, v)| is_file_with(omt, o) && is_file_with(vmx, v))
}

/// Why the runtime could not be loaded. Every candidate path is listed with its outcome.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("OMT runtime not found. Tried:\n{}", list(.tried))]
pub struct LoadError {
    pub tried: Vec<(PathBuf, String)>,
}

fn list(tried: &[(PathBuf, String)]) -> String {
    tried.iter().map(|(p, why)| format!("  {} — {why}", p.display())).collect::<Vec<_>>().join("\n")
}

/// Live senders and receivers, and whether the library has been shut down.
#[derive(Default)]
struct Users {
    live: usize,
    closed: bool,
}

/// The loaded runtime: library handles (never dropped) plus resolved entry points.
pub struct OmtRuntime {
    pub(crate) api: Api,
    path: PathBuf,
    users: Mutex<Users>,
    _omt: Library,
    _vmx: Library,
}

impl fmt::Debug for OmtRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OmtRuntime").field("path", &self.path).finish()
    }
}

/// Proof that the library may be called: [`OmtRuntime::shutdown`] refuses while one is held.
pub(crate) struct Lease(&'static OmtRuntime);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.users().live -= 1;
    }
}

impl OmtRuntime {
    /// Where the library was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn users(&self) -> MutexGuard<'_, Users> {
        self.users.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn lease(&'static self) -> Result<Lease, OmtError> {
        let mut u = self.users();
        if u.closed {
            return Err(OmtError::ShutDown);
        }
        u.live += 1;
        Ok(Lease(self))
    }

    /// Stop the library's own threads. Call once, just before the process exits and after every
    /// sender and receiver is dropped: without it those threads race the exit, which can crash
    /// (libomt issue 10). OMT cannot be used again in this process afterwards.
    pub fn shutdown(&self) -> Result<(), OmtError> {
        let mut u = self.users();
        if u.live > 0 {
            return Err(OmtError::InUse(u.live));
        }
        if !u.closed {
            u.closed = true;
            // SAFETY: no instance is alive and none can be created any more (`closed`), as the
            // header requires; `closed` also makes this the only call. The library stops its
            // discovery only if someone has asked it for the source list, so ask first; the
            // list is not read.
            #[allow(unsafe_code)]
            unsafe {
                let mut n = 0;
                (self.api.getaddresses)(&mut n);
                (self.api.shutdown)()
            };
        }
        Ok(())
    }
}

static RUNTIME: OnceLock<OmtRuntime> = OnceLock::new();
static LOADING: Mutex<()> = Mutex::new(());

/// The runtime if it has been loaded.
pub fn get() -> Option<&'static OmtRuntime> {
    RUNTIME.get()
}

/// Load the runtime once per process. Later calls return the same instance regardless of
/// `opts`; a failed load is not cached.
pub fn load(opts: &LoadOptions) -> Result<&'static OmtRuntime, LoadError> {
    let _guard = LOADING.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    let rt = load_uncached(opts, &|k| std::env::var_os(k))?;
    Ok(RUNTIME.get_or_init(|| rt))
}

/// `(libomt, libvmx)` file names for this platform.
pub const fn library_names() -> (&'static str, &'static str) {
    if cfg!(target_os = "windows") {
        ("libomt.dll", "libvmx.dll")
    } else if cfg!(target_os = "macos") {
        ("libomt.dylib", "libvmx.dylib")
    } else {
        ("libomt.so", "libvmx.so")
    }
}

/// Every path that will be tried, in order, and whether it must be the official file. `env` is
/// injectable for tests.
fn candidate_paths(opts: &LoadOptions, env: &dyn Fn(&str) -> Option<OsString>) -> Vec<(PathBuf, bool)> {
    let files = opts.explicit.clone().into_iter().chain(env("RHEMA_OMT_RUNTIME").map(PathBuf::from));
    let inside = |d: &PathBuf| d.join(library_names().0);
    let trusted = files.chain(opts.bundled_dirs.iter().map(inside)).map(|p| (p, false));
    trusted.chain(opts.checked_dirs.iter().map(inside).map(|p| (p, true))).collect()
}

fn load_uncached(opts: &LoadOptions, env: &dyn Fn(&str) -> Option<OsString>) -> Result<OmtRuntime, LoadError> {
    let mut tried = Vec::new();
    for (path, check) in candidate_paths(opts, env) {
        let vmx = path.with_file_name(library_names().1);
        let result = if !path.is_file() {
            Err("not found".to_owned())
        } else if !vmx.is_file() {
            // Without it the library loads, then every frame is silently lost.
            Err(format!("{} is missing beside it", library_names().1))
        } else if check && !is_official(&path, &vmx) {
            Err("not the official files".to_owned())
        } else {
            open(&path, &vmx)
        };
        match result {
            Ok(rt) => return Ok(rt),
            Err(why) => tried.push((path, why)),
        }
    }
    Err(LoadError { tried })
}

#[allow(unsafe_code)]
fn open(path: &Path, vmx: &Path) -> Result<OmtRuntime, String> {
    // SAFETY: loading a shared library runs its initialisers; the candidates are the official
    // OMT libraries, named by the app or the developer. Every symbol is read with the exact
    // signature declared in `libomt.h` (see `ffi`).
    unsafe {
        let vmx = Library::new(vmx).map_err(|e| format!("codec: dlopen failed: {e}"))?;
        let omt = Library::new(path).map_err(|e| format!("dlopen failed: {e}"))?;
        macro_rules! sym {
            ($name:literal) => {
                *omt.get($name).map_err(|e| format!("missing symbol {}: {e}", String::from_utf8_lossy($name)))?
            };
        }
        let set_log: ffi::FnSetLoggingFilename = sym!(b"omt_setloggingfilename\0");
        let api = Api {
            send_create: sym!(b"omt_send_create\0"),
            send_destroy: sym!(b"omt_send_destroy\0"),
            send: sym!(b"omt_send\0"),
            send_connections: sym!(b"omt_send_connections\0"),
            send_getaddress: sym!(b"omt_send_getaddress\0"),
            receive_create: sym!(b"omt_receive_create\0"),
            receive_destroy: sym!(b"omt_receive_destroy\0"),
            receive: sym!(b"omt_receive\0"),
            getaddresses: sym!(b"omt_discovery_getaddresses\0"),
            // Since 1.0.0.19; an older library is refused, because it can crash at exit.
            shutdown: sym!(b"omt_shutdown\0"),
        };
        // Otherwise it writes a log file per process under the user's home folder.
        set_log(std::ptr::null());
        Ok(OmtRuntime { api, path: path.to_path_buf(), users: Mutex::default(), _omt: omt, _vmx: vmx })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(explicit: &Path) -> LoadOptions {
        LoadOptions { explicit: Some(explicit.into()), bundled_dirs: vec!["/app/res".into()], checked_dirs: vec!["/data".into()] }
    }

    #[test]
    fn candidates_follow_the_documented_order() {
        let env = |k: &str| (k == "RHEMA_OMT_RUNTIME").then(|| OsString::from("/dev/omt.dylib"));
        let inside = |d: &str| Path::new(d).join(library_names().0);
        let want = [("/x/omt.dylib".into(), false), ("/dev/omt.dylib".into(), false), (inside("/app/res"), false), (inside("/data"), true)];
        assert_eq!(candidate_paths(&opts(Path::new("/x/omt.dylib")), &env), want);
    }

    #[test]
    fn the_files_kept_in_the_repo_are_the_official_ones() {
        let folder = match (cfg!(target_os = "macos"), cfg!(target_arch = "aarch64")) {
            (true, _) => "macos",
            (false, true) => "windows-arm64",
            (false, false) => "windows",
        };
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/omt").join(folder);
        assert!(OFFICIAL.is_none() || is_official(&dir.join(library_names().0), &dir.join(library_names().1)));
    }

    #[test]
    fn a_missing_runtime_is_an_error_that_lists_every_path() {
        let e = load_uncached(&opts(Path::new("/definitely/not/here")), &|_| None).unwrap_err();
        assert_eq!(e.tried.len(), 3);
        assert!(e.to_string().contains("/definitely/not/here — not found"), "{e}");
    }

    #[test]
    fn a_runtime_without_its_codec_or_that_is_not_a_library_is_refused() {
        let dir = std::env::temp_dir().join(format!("rhema-omt-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (omt, vmx) = (dir.join(library_names().0), dir.join(library_names().1));
        std::fs::write(&omt, b"not a library").unwrap();
        let e = load_uncached(&opts(&omt), &|_| None).unwrap_err();
        assert!(e.tried[0].1.contains("missing beside it"), "{e}");
        std::fs::write(&vmx, b"not a library").unwrap();
        let e = load_uncached(&opts(&omt), &|_| None).unwrap_err();
        assert!(e.tried[0].1.contains("dlopen failed"), "{e}");
        let e = load_uncached(&LoadOptions { checked_dirs: vec![dir.clone()], ..Default::default() }, &|_| None).unwrap_err();
        assert_eq!(e.tried[0].1, "not the official files", "never opened");
        let _ = std::fs::remove_dir_all(dir);
    }
}
