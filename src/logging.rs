use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::BufWriter;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::prelude::*;
use tracing_subscriber::{Registry, reload};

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
    fs::create_dir_all(&directory).with_context(|| format!("creating {}", directory.display()))?;
    let path = directory.join("lemon.log");
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;

    // Drop records during bursts instead of blocking UI and media threads.
    let (writer, guard) = tracing_appender::non_blocking(BufWriter::new(file));
    let (filter, handle) = reload::Layer::new(level.targets());
    let format = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .log_internal_errors(false)
        .with_filter(filter);
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(format))
        .context("installing the logging subscriber")?;
    Ok(Logger {
        filter: handle,
        _guard: guard,
    })
}
