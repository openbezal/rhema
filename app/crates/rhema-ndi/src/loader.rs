//! Run-time discovery and one-time loading of the NDI runtime (OUT-36, OUT-37, OUT-38).
//!
//! Search order: explicit path → `RHEMA_NDI_RUNTIME` (a file, for development) → bundled resource
//! dirs given by the app → `NDI_RUNTIME_DIR_V6` / `NDI_RUNTIME_DIR_V5` → standard system
//! locations. No compile-time path is ever used. A failure lists every path tried.
//!
//! The library is loaded at most once per process and never unloaded: a successful load is kept
//! in a `OnceLock` until exit, so no output's teardown can race another output's initialise.

use std::ffi::{CStr, OsString};
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use libloading::Library;
use sha2::{Digest, Sha256};

use crate::ffi::{self, Api};

/// Checks a candidate library before it is loaded (e.g. a pinned SHA-256, OUT-38).
pub type Verifier = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// How to find the runtime.
#[derive(Clone, Default)]
pub struct LoadOptions {
    /// A specific library file to try first (settings override or tests).
    pub explicit: Option<PathBuf>,
    /// Directories bundled with the app (resource dir, exe dir), tried before system locations.
    pub bundled_dirs: Vec<PathBuf>,
    /// Run on each existing candidate before `dlopen`; an error skips that candidate.
    pub verify: Option<Verifier>,
}

impl fmt::Debug for LoadOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoadOptions")
            .field("explicit", &self.explicit)
            .field("bundled_dirs", &self.bundled_dirs)
            .field("verify", &self.verify.is_some())
            .finish()
    }
}

impl LoadOptions {
    /// Bundled dirs derived from the running executable: its dir, and on macOS
    /// `../Resources` and `../Frameworks` inside the `.app`, on Linux `../share/rhema`.
    pub fn with_exe_dirs(mut self) -> Self {
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            if cfg!(target_os = "macos") {
                self.bundled_dirs.push(dir.join("../Resources"));
                self.bundled_dirs.push(dir.join("../Frameworks"));
            } else if cfg!(target_os = "linux") {
                self.bundled_dirs.push(dir.join("../share/rhema"));
            }
            self.bundled_dirs.push(dir);
        }
        self
    }

    /// Require the library to hash to `hex` (64 hex digits, case-insensitive).
    pub fn pin_sha256(mut self, hex: &str) -> Self {
        let want = hex.trim().to_ascii_lowercase();
        self.verify = Some(Arc::new(move |p: &Path| {
            let got = sha256_hex(p).map_err(|e| format!("cannot hash: {e}"))?;
            if got == want { Ok(()) } else { Err(format!("SHA-256 {got} does not match pinned {want}")) }
        }));
        self
    }
}

/// Lower-case hex SHA-256 of a file.
pub fn sha256_hex(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(buf.get(..n).unwrap_or_default());
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Why the runtime could not be loaded. Every candidate path is listed with its outcome.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoadError {
    #[error("NDI runtime not found. Tried:\n{}", list(.tried))]
    NotFound { tried: Vec<(PathBuf, String)> },
    #[error("NDI runtime at {path:?} failed to initialise (unsupported CPU?)")]
    InitFailed { path: PathBuf },
}

fn list(tried: &[(PathBuf, String)]) -> String {
    tried.iter().map(|(p, why)| format!("  {} — {why}", p.display())).collect::<Vec<_>>().join("\n")
}

/// The loaded runtime: library handle (never dropped) plus resolved entry points.
pub struct NdiRuntime {
    pub(crate) api: Api,
    path: PathBuf,
    version: String,
    _lib: Library,
}

impl fmt::Debug for NdiRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NdiRuntime").field("path", &self.path).field("version", &self.version).finish()
    }
}

impl NdiRuntime {
    /// Where the library was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// `NDIlib_version()`.
    pub fn version(&self) -> &str {
        &self.version
    }
}

static RUNTIME: OnceLock<NdiRuntime> = OnceLock::new();
static LOADING: Mutex<()> = Mutex::new(());

/// The runtime if it has been loaded.
pub fn get() -> Option<&'static NdiRuntime> {
    RUNTIME.get()
}

/// Load the runtime once per process. Later calls return the same instance regardless of
/// `opts`; a failed load is not cached, so the operator can install NDI and retry.
pub fn load(opts: &LoadOptions) -> Result<&'static NdiRuntime, LoadError> {
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    // Serialise first-time loads only; never touched again once loaded.
    let _guard = LOADING.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    let rt = load_uncached(opts, &|k| std::env::var_os(k))?;
    Ok(RUNTIME.get_or_init(|| rt))
}

/// Library file names for this platform, most specific first.
pub fn library_names() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        &["Processing.NDI.Lib.x64.dll"]
    } else if cfg!(target_os = "macos") {
        &["libndi.dylib", "libndi_advanced.dylib"]
    } else {
        &["libndi.so.6", "libndi.so.5", "libndi.so"]
    }
}

fn system_dirs() -> Vec<PathBuf> {
    let dirs: &[&str] = if cfg!(target_os = "windows") {
        &[r"C:\Program Files\NDI\NDI 6 Runtime\v6", r"C:\Program Files\NDI\NDI 5 Runtime\v5"]
    } else if cfg!(target_os = "macos") {
        &["/usr/local/lib", "/opt/homebrew/lib", "/Library/NDI SDK for Apple/lib/macOS", "/Library/NDI Advanced SDK for Apple/lib/macOS"]
    } else {
        &["/usr/lib", "/usr/local/lib", "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/opt/ndi/lib"]
    };
    dirs.iter().map(PathBuf::from).collect()
}

/// Every path that will be tried, in order (deduplicated). `env` is injectable for tests.
pub fn candidate_paths(opts: &LoadOptions, env: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    if let Some(p) = &opts.explicit {
        push(p.clone());
    }
    if let Some(p) = env("RHEMA_NDI_RUNTIME") {
        push(PathBuf::from(p));
    }
    let mut dirs: Vec<PathBuf> = opts.bundled_dirs.clone();
    for key in ["NDI_RUNTIME_DIR_V6", "NDI_RUNTIME_DIR_V5"] {
        if let Some(d) = env(key) {
            dirs.push(PathBuf::from(d));
        }
    }
    dirs.extend(system_dirs());
    for d in dirs {
        for name in library_names() {
            push(d.join(name));
        }
    }
    out
}

fn load_uncached(opts: &LoadOptions, env: &dyn Fn(&str) -> Option<OsString>) -> Result<NdiRuntime, LoadError> {
    let mut tried = Vec::new();
    for path in candidate_paths(opts, env) {
        if !path.is_file() {
            tried.push((path, "not found".to_owned()));
            continue;
        }
        if let Some(v) = &opts.verify
            && let Err(why) = v(&path)
        {
            tried.push((path, format!("rejected: {why}")));
            continue;
        }
        match open(&path) {
            Ok(Some(rt)) => return Ok(rt),
            Ok(None) => return Err(LoadError::InitFailed { path }),
            Err(why) => tried.push((path, why)),
        }
    }
    Err(LoadError::NotFound { tried })
}

/// `Ok(None)` when the library loaded but `NDIlib_initialize` returned false.
#[allow(unsafe_code)]
fn open(path: &Path) -> Result<Option<NdiRuntime>, String> {
    // SAFETY: loading a shared library runs its initialisers; the candidate is the official NDI
    // runtime found on a documented path (optionally checksum-verified above). Every symbol is
    // read with the exact signature declared in the NDI 6 headers (see `ffi`).
    unsafe {
        let lib = Library::new(path).map_err(|e| format!("dlopen failed: {e}"))?;
        macro_rules! sym {
            ($name:literal) => {
                *lib.get($name).map_err(|e| format!("missing symbol {}: {e}", String::from_utf8_lossy($name)))?
            };
        }
        let initialize: ffi::FnInitialize = sym!(b"NDIlib_initialize\0");
        let api = Api {
            version: sym!(b"NDIlib_version\0"),
            send_create: sym!(b"NDIlib_send_create\0"),
            send_destroy: sym!(b"NDIlib_send_destroy\0"),
            send_video: sym!(b"NDIlib_send_send_video_v2\0"),
            send_connections: sym!(b"NDIlib_send_get_no_connections\0"),
            find_create: sym!(b"NDIlib_find_create_v2\0"),
            find_wait: sym!(b"NDIlib_find_wait_for_sources\0"),
            find_sources: sym!(b"NDIlib_find_get_current_sources\0"),
            find_destroy: sym!(b"NDIlib_find_destroy\0"),
            recv_create: sym!(b"NDIlib_recv_create_v3\0"),
            recv_capture: sym!(b"NDIlib_recv_capture_v2\0"),
            recv_free_video: sym!(b"NDIlib_recv_free_video_v2\0"),
            recv_destroy: sym!(b"NDIlib_recv_destroy\0"),
        };
        if !initialize() {
            return Ok(None);
        }
        let v = (api.version)();
        let version = if v.is_null() { String::new() } else { CStr::from_ptr(v).to_string_lossy().into_owned() };
        Ok(Some(NdiRuntime { api, path: path.to_path_buf(), version, _lib: lib }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_follow_the_documented_order() {
        let opts = LoadOptions {
            explicit: Some("/x/explicit.dylib".into()),
            bundled_dirs: vec!["/app/res".into()],
            verify: None,
        };
        let env = |k: &str| match k {
            "RHEMA_NDI_RUNTIME" => Some(OsString::from("/dev/libndi.dylib")),
            "NDI_RUNTIME_DIR_V6" => Some(OsString::from("/ndi6")),
            _ => None,
        };
        let c = candidate_paths(&opts, &env);
        let name = library_names()[0];
        assert_eq!(c[0], PathBuf::from("/x/explicit.dylib"));
        assert_eq!(c[1], PathBuf::from("/dev/libndi.dylib"));
        assert_eq!(c[2], PathBuf::from("/app/res").join(name));
        let v6 = c.iter().position(|p| p == &PathBuf::from("/ndi6").join(name)).unwrap();
        let sys = c.iter().position(|p| p.starts_with(&system_dirs()[0])).unwrap();
        assert!(v6 < sys, "env dir before system dirs");
        assert!(!c.iter().any(|p| p.to_string_lossy().contains("CARGO_MANIFEST_DIR")));
    }

    #[test]
    fn missing_runtime_lists_every_path() {
        let opts = LoadOptions { explicit: Some("/definitely/not/here.dylib".into()), bundled_dirs: vec![], verify: None };
        // Point every env var at nothing, and system dirs may or may not hold NDI: only assert
        // when nothing loads.
        match load_uncached(&opts, &|_| None) {
            Err(LoadError::NotFound { tried }) => {
                assert_eq!(tried[0].0, PathBuf::from("/definitely/not/here.dylib"));
                assert_eq!(tried[0].1, "not found");
                let msg = LoadError::NotFound { tried: tried.clone() }.to_string();
                assert!(msg.contains("/definitely/not/here.dylib"));
            }
            Err(LoadError::InitFailed { .. }) | Ok(_) => {} // NDI installed system-wide on this machine
        }
    }

    #[test]
    fn verifier_rejection_is_reported() {
        let dir = std::env::temp_dir().join(format!("rhema-ndi-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake.dylib");
        std::fs::write(&fake, b"not a library").unwrap();
        let opts = LoadOptions { explicit: Some(fake.clone()), bundled_dirs: vec![], verify: None }.pin_sha256(&"0".repeat(64));
        if let Err(LoadError::NotFound { tried }) = load_uncached(&opts, &|_| None) {
            assert!(tried[0].1.starts_with("rejected: SHA-256"), "{:?}", tried[0]);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sha256_of_known_bytes() {
        let p = std::env::temp_dir().join(format!("rhema-ndi-sha-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_hex(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(p);
    }
}
