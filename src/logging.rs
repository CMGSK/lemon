//! Lemon uses `tracing` crate macros for regular logging. The subscriber
//! filters records at the active log level defined in the app
//! configuration, and queues enabled records for a background writer
//! to append to the log file. The queue drops new records when full to
//! keep producers responsive. The default level is Error and the launch
//! flag `--logs=<level>` overrides the saved level.
//!
//! The writer rotates `lemon.log` at 10 MiB. It keeps two backups,
//! `lemon.log.1` (newest) and `lemon.log.2`.
//!
//! Lemon registers a panic hook on startup. When a panic happens,
//! Rust calls it before unwinding the stack. If the main thread panics,
//! the hook records it as ERROR. Background-thread panics are WARN
//! in unwind builds and ERROR in abort builds.
//!
//! The hook checks the active log level and appends the diagnostic
//! directly to the log file synchronously, so a fatal error can
//! leave a record without the writer having to flush. The hook tries
//! the rotation lock once. Fatal diagnostics fall back to stderr if
//! file logging is off, the lock is busy, or the write fails. The
//! original Rust panic handler still runs afterward.

use std::ffi::OsString;
use std::fmt;
use std::io::{BufWriter, Write as _};
use std::sync::OnceLock;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use tracing::Level;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::prelude::*;
use tracing_subscriber::{Registry, reload};

mod rotation;

use rotation::LogFiles;

const LOG_SIZE_LIMIT: u64 = 10 * 1024 * 1024;
// Published after subscriber setup so the panic hook can find the rotating logs.
static LOG_FILES: OnceLock<LogFiles> = OnceLock::new();

pub(crate) fn install_panic_hook() {
    let main_thread = std::thread::current().id();
    // Rust existing panic handler
    let previous = std::panic::take_hook();

    // Inject logging before unwind
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let level = if thread.id() == main_thread || cfg!(panic = "abort") {
            Level::ERROR
        } else {
            Level::WARN
        };
        let name = thread.name().unwrap_or("unknown thread");
        let message = info
            .payload_as_str()
            .unwrap_or("panic payload is not a string");
        let location = info
            .location()
            .map_or_else(|| "unknown location".to_owned(), ToString::to_string);
        let diagnostic = format_args!("Lemon panicked: {message} (thread {name}, {location})");
        if level == Level::ERROR {
            fatal(diagnostic);
        } else {
            write_failure(level, diagnostic);
        }
        // Native panic handler call
        previous(info);
    }));
}

/// Try to write into log file, or else redirect to stderr
pub(crate) fn fatal(message: fmt::Arguments<'_>) {
    if !write_failure(Level::ERROR, message) {
        let _ = writeln!(std::io::stderr(), "ERROR lemon: {message}");
    }
}

fn write_failure(level: Level, message: fmt::Arguments<'_>) -> bool {
    if level > LevelFilter::current() {
        return false;
    }
    let Some(files) = LOG_FILES.get() else {
        return false;
    };
    let timestamp = jiff::Timestamp::now();
    let target = module_path!();
    let record = format!("{timestamp} {level} {target}: {message}\n");
    files.append_failure(record.as_bytes()).is_ok()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LogLevel {
    Off,
    #[default]
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

pub(crate) fn launch_level(args: impl IntoIterator<Item = OsString>) -> Result<Option<LogLevel>> {
    let mut level = None;
    for arg in args {
        let arg = arg.to_string_lossy();
        if arg == "--" {
            break;
        }
        let value = if arg == "--logs" {
            ""
        } else if let Some(value) = arg.strip_prefix("--logs=") {
            value
        } else {
            continue;
        };
        level = Some(match value {
            "off" => LogLevel::Off,
            "error" => LogLevel::Error,
            "warn" => LogLevel::Warn,
            "info" => LogLevel::Info,
            "debug" => LogLevel::Debug,
            "trace" => LogLevel::Trace,
            _ => anyhow::bail!("expected --logs=<off|error|warn|info|debug|trace>"),
        });
    }
    Ok(level)
}

impl LogLevel {
    pub(crate) const ALL: [Self; 6] = [
        Self::Off,
        Self::Error,
        Self::Warn,
        Self::Info,
        Self::Debug,
        Self::Trace,
    ];

    fn filter(self) -> LevelFilter {
        match self {
            Self::Off => LevelFilter::OFF,
            Self::Error => LevelFilter::ERROR,
            Self::Warn => LevelFilter::WARN,
            Self::Info => LevelFilter::INFO,
            Self::Debug => LevelFilter::DEBUG,
            Self::Trace => LevelFilter::TRACE,
        }
    }

    fn targets(self) -> Targets {
        Targets::new().with_target(env!("CARGO_CRATE_NAME"), self.filter())
    }
}

pub(crate) struct Logger {
    filter: reload::Handle<Targets, Registry>,
    _guard: WorkerGuard,
}

impl Logger {
    pub(crate) fn set_level(logger: &mut Option<Self>, level: LogLevel) {
        let result = match logger {
            Some(logger) => logger
                .filter
                .reload(level.targets())
                .context("updating the log filter"),
            None if level != LogLevel::Off => open(level).map(|opened| *logger = Some(opened)),
            None => Ok(()),
        };
        if let Err(error) = result {
            eprintln!("lemon: couldn't configure file logging: {error:#}");
        }
    }
}

impl Drop for Logger {
    fn drop(&mut self) {
        let _ = self.filter.reload(LogLevel::Off.targets());
    }
}

fn open(level: LogLevel) -> Result<Logger> {
    let directory = dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .context("couldn't locate a directory for logs")?
        .join("lemon");
    let files = LogFiles::open(directory.clone(), LOG_SIZE_LIMIT)
        .with_context(|| format!("opening logs in {}", directory.display()))?;

    // The background worker buffers ordinary records before writing to LogFiles.
    let buffered_files = BufWriter::new(files.clone());
    let (writer, guard) = tracing_appender::non_blocking(buffered_files);
    let (filter, handle) = reload::Layer::new(level.targets());
    let format = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .log_internal_errors(false)
        .with_filter(filter);
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(format))
        .context("installing the logging subscriber")?;
    let _ = LOG_FILES.set(files);
    Ok(Logger {
        filter: handle,
        _guard: guard,
    })
}

#[cfg(all(test, target_os = "linux", panic = "unwind"))]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn panic_logging() {
        const CHILD: &str = "LEMON_PANIC_LOG_TEST";
        const FATAL: &str = "owner thread panic";
        if let Some(directory) = std::env::var_os(CHILD) {
            let path = PathBuf::from(directory).join("lemon/lemon.log");
            install_panic_hook();
            fatal(format_args!("startup failure before logger initialization"));
            assert!(!path.exists());

            let mut logger = None;
            Logger::set_level(&mut logger, LogLevel::Warn);
            assert!(
                std::thread::spawn(|| panic!("worker panic"))
                    .join()
                    .is_err()
            );
            struct CheckDuringUnwind<'a> {
                path: &'a Path,
                recorded: &'a AtomicBool,
            }

            impl Drop for CheckDuringUnwind<'_> {
                fn drop(&mut self) {
                    let recorded = fs::read_to_string(self.path).is_ok_and(|log| {
                        log.contains("ERROR lemon::logging: Lemon panicked: owner thread panic")
                    });
                    self.recorded.store(recorded, Ordering::Relaxed);
                }
            }

            let recorded = AtomicBool::new(false);
            let result = std::panic::catch_unwind(|| {
                let _check = CheckDuringUnwind {
                    path: &path,
                    recorded: &recorded,
                };
                panic!("{FATAL}");
            });
            assert!(result.is_err());
            assert!(
                recorded.load(Ordering::Relaxed),
                "panic record must be visible during unwinding"
            );

            tracing::warn!("queued warning");
            Logger::set_level(&mut logger, LogLevel::Error);
            assert!(
                std::thread::spawn(|| panic!("filtered worker panic"))
                    .join()
                    .is_err()
            );
            Logger::set_level(&mut logger, LogLevel::Off);
            fatal(format_args!("failure with file logging off"));
            return;
        }

        // The panic hook and tracing subscriber are global to the process.
        let directory = tempfile::tempdir().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "logging::tests::panic_logging", "--nocapture"])
            .env(CHILD, directory.path())
            .env("XDG_STATE_HOME", directory.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        let log = fs::read_to_string(directory.path().join("lemon/lemon.log")).unwrap();
        assert!(log.contains("WARN lemon::logging: Lemon panicked: worker panic"));
        assert!(log.contains("queued warning"));
        assert!(!log.contains("filtered worker panic"));
        assert!(!log.contains("failure with file logging off"));
        assert!(stderr.contains("ERROR lemon: startup failure before logger initialization"));
        assert!(stderr.contains("ERROR lemon: failure with file logging off"));
        assert!(
            stderr.contains(FATAL),
            "the previous panic hook should still run"
        );
    }
}
