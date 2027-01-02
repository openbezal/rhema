//! Global logging setup: one `rhema.log` in the log dir, written off-thread, rotated by size,
//! filtered by target, plus a panic hook (ARCH §9, REL-50–54).

use std::path::PathBuf;

use tracing::Level;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::{ErrorCounter, NonBlocking, NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;

use crate::format::RhemaFormat;
use crate::lat::LAT_TARGET;
use crate::rotate::{DEFAULT_KEEP, DEFAULT_MAX_BYTES, RotatingFile};

/// Noisy dependency targets capped at Warn (REL-52).
pub const NOISY_TARGETS: &[&str] = &[
    "ort",
    "wgpu",
    "wgpu_core",
    "wgpu_hal",
    "naga",
    "rhema::memstats",
    "tiny_http",
    "rustls",
    "tungstenite",
    "tokio_tungstenite",
];

/// Lines that may wait for the disk. Room for all of them is set aside at the start; the usual
/// 128,000 take 4 MB.
const QUEUE: usize = 8_000;

/// Log file stem: the live file is `rhema.log`.
pub const LOG_STEM: &str = "rhema";

#[derive(Clone, Debug)]
pub struct LogConfig {
    pub dir: PathBuf,
    pub level: Level,
    /// Also log to stdout (development).
    pub stdout: bool,
    pub max_bytes: u64,
    pub keep: usize,
}

impl LogConfig {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            level: Level::INFO,
            stdout: false,
            max_bytes: DEFAULT_MAX_BYTES,
            keep: DEFAULT_KEEP,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum InitError {
    #[error("could not open the log file: {0}")]
    Io(#[from] std::io::Error),
    #[error("a global logger is already installed")]
    AlreadySet,
}

/// Keep this alive for the life of the process; dropping it flushes the log thread.
pub struct LogGuard {
    _worker: WorkerGuard,
    dropped: ErrorCounter,
}

impl LogGuard {
    /// Log records dropped because the writer queue was full (ARCH-21 overflow count).
    pub fn dropped(&self) -> usize {
        self.dropped.dropped_lines()
    }
}

/// The target filter used by [`init`]: `level` by default, noisy targets at Warn, `[LAT]` at Info.
pub fn targets(level: Level) -> Targets {
    let mut t = Targets::new().with_default(LevelFilter::from_level(level));
    for n in NOISY_TARGETS {
        t = t.with_target(*n, LevelFilter::WARN);
    }
    t.with_target(LAT_TARGET, LevelFilter::INFO)
}

/// A subscriber writing the Rhema format to `writer`. Used by [`init`] and by tests (with
/// `tracing::subscriber::with_default`) so formatting is checked without a global logger.
pub fn subscriber<W>(
    writer: W,
    level: Level,
    stdout: bool,
) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let file = tracing_subscriber::fmt::layer()
        .event_format(RhemaFormat)
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(targets(level));
    let stdout = stdout.then(|| {
        tracing_subscriber::fmt::layer()
            .event_format(RhemaFormat)
            .with_writer(std::io::stdout)
            .with_filter(targets(level))
    });
    tracing_subscriber::registry().with(file).with(stdout)
}

/// Installs the global logger and panic hook. Call once, first thing in `main`.
pub fn init(cfg: &LogConfig) -> Result<LogGuard, InitError> {
    let file = RotatingFile::open(&cfg.dir, LOG_STEM, cfg.max_bytes, cfg.keep)?;
    let (writer, guard): (NonBlocking, WorkerGuard) = NonBlockingBuilder::default().buffered_lines_limit(QUEUE).finish(file);
    let dropped = writer.error_counter();
    tracing::subscriber::set_global_default(subscriber(writer, cfg.level, cfg.stdout))
        .map_err(|_| InitError::AlreadySet)?;
    install_panic_hook();
    tracing::info!(target: "rhema", "logging started, version {}", env!("CARGO_PKG_VERSION"));
    Ok(LogGuard {
        _worker: guard,
        dropped,
    })
}

/// Routes panics into the log with a backtrace (bundled apps have no stderr), then runs the
/// previous hook.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string panic payload".to_owned());
        let at = info.location().map_or_else(
            || "unknown location".to_owned(),
            |l| format!("{}:{}", l.file(), l.line()),
        );
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        let bt = std::backtrace::Backtrace::force_capture();
        tracing::error!(target: "rhema::panic", "panic in thread '{thread}' at {at}: {msg}\n{bt}");
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::stamp::parse_log_stamp;

    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);
    impl Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> MakeWriter<'a> for Buf {
        type Writer = Buf;
        fn make_writer(&'a self) -> Buf {
            self.clone()
        }
    }

    #[test]
    fn lines_use_the_rhema_format_and_filters_apply() {
        let buf = Buf::default();
        tracing::subscriber::with_default(subscriber(buf.clone(), Level::INFO, false), || {
            tracing::info!(target: "rhema::remote", port = 8080, "server up");
            tracing::debug!(target: "rhema", "hidden");
            tracing::info!(target: "ort", "noisy info hidden");
            tracing::warn!(target: "ort", "noisy warn shown");
            crate::lat::lat(crate::lat::TraceId(7), "present");
        });
        let out = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 3, "{out}");
        assert!(parse_log_stamp(lines[0]).is_some());
        assert!(
            lines[0].ends_with("[rhema::remote][INFO] server up port=8080"),
            "{}",
            lines[0]
        );
        assert!(lines[1].contains("[ort][WARN] noisy warn shown"));
        assert!(
            lines[2].contains("[rhema::lat][INFO] [LAT] present trace=7 t="),
            "{}",
            lines[2]
        );
    }
}
