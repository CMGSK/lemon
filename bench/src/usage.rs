use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct Sample {
    at: Instant,
    cpu: Duration,
    engines: BTreeMap<String, u64>,
}

#[derive(Debug, Clone)]
pub struct Usage {
    cpu_percent: f64,
    engines: BTreeMap<String, f64>,
    rss_mib: f64,
    peak_rss_mib: f64,
    vram_mib: f64,
    gtt_mib: f64,
}

impl Usage {
    pub fn report(&self) -> Value {
        json!({
            "cpu_percent": self.cpu_percent,
            "gpu_engine_percent": self.engines,
            "rss_mib": self.rss_mib,
            "peak_rss_mib": self.peak_rss_mib,
            "vram_mib": self.vram_mib,
            "gtt_mib": self.gtt_mib,
        })
    }
}

impl Sample {
    pub fn now() -> Self {
        Self {
            at: Instant::now(),
            cpu: cpu_time(),
            engines: gpu().engines,
        }
    }

    pub fn at(&self) -> Instant {
        self.at
    }

    pub fn usage_since(&self, before: &Self) -> Usage {
        let wall = (self.at - before.at).as_secs_f64();
        let engines = self
            .engines
            .iter()
            .map(|(engine, &busy)| {
                let was = before.engines.get(engine).copied().unwrap_or(0);
                let percent = busy.saturating_sub(was) as f64 / 1e9 / wall * 100.0;
                (engine.clone(), percent)
            })
            .collect();
        let gpu = gpu();
        Usage {
            cpu_percent: (self.cpu - before.cpu).as_secs_f64() / wall * 100.0,
            engines,
            rss_mib: rss_bytes() as f64 / MIB,
            peak_rss_mib: peak_rss_kib() as f64 / 1024.0,
            vram_mib: gpu.vram_kib as f64 / 1024.0,
            gtt_mib: gpu.gtt_kib as f64 / 1024.0,
        }
    }
}

const MIB: f64 = 1024.0 * 1024.0;

fn rusage() -> libc::rusage {
    // SAFETY: getrusage fills the struct it is given.
    unsafe {
        let mut usage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    }
}

pub fn process_cpu_ms() -> f64 {
    cpu_time().as_secs_f64() * 1e3
}

pub fn thread_count() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |tasks| tasks.count())
}

fn cpu_time() -> Duration {
    let usage = rusage();
    let time = |t: libc::timeval| {
        Duration::from_secs(t.tv_sec as u64) + Duration::from_micros(t.tv_usec as u64)
    };
    time(usage.ru_utime) + time(usage.ru_stime)
}

fn peak_rss_kib() -> u64 {
    rusage().ru_maxrss as u64
}

fn rss_bytes() -> u64 {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let pages: u64 = statm
        .split_whitespace()
        .nth(1)
        .and_then(|pages| pages.parse().ok())
        .unwrap_or(0);
    // SAFETY: sysconf has no preconditions.
    pages * unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64
}

#[derive(Default)]
struct Gpu {
    engines: BTreeMap<String, u64>,
    vram_kib: u64,
    gtt_kib: u64,
}

fn gpu() -> Gpu {
    let mut clients = BTreeMap::new();
    let Ok(fds) = std::fs::read_dir("/proc/self/fdinfo") else {
        return Gpu::default();
    };
    for fd in fds.flatten() {
        let Ok(info) = std::fs::read_to_string(fd.path()) else {
            continue;
        };
        let mut client = None;
        let mut gpu = Gpu::default();
        for line in info.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            let number = || {
                value
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
                    .unwrap_or(0)
            };
            match key {
                "drm-client-id" => client = Some(value.to_owned()),
                "drm-memory-vram" => gpu.vram_kib = number(),
                "drm-memory-gtt" => gpu.gtt_kib = number(),
                _ => {
                    if let Some(engine) = key.strip_prefix("drm-engine-") {
                        gpu.engines.insert(engine.to_owned(), number());
                    }
                }
            }
        }
        if let Some(client) = client {
            clients.insert(client, gpu);
        }
    }
    clients
        .into_values()
        .fold(Gpu::default(), |mut total, gpu| {
            for (engine, busy) in gpu.engines {
                *total.engines.entry(engine).or_default() += busy;
            }
            total.vram_kib += gpu.vram_kib;
            total.gtt_kib += gpu.gtt_kib;
            total
        })
}
