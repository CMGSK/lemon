use std::collections::HashMap;
use std::fs;
use std::time::Instant;

const TICKS_PER_SECOND: f64 = 100.;

pub(in crate::shell::perf_hud) struct Counters {
    pub at: Instant,
    pub cpu_seconds: Option<f64>,
    pub memory_kib: Option<u64>,
    pub gpu: Option<Gpu>,
}

#[derive(Default)]
pub(in crate::shell::perf_hud) struct Gpu {
    pub drawing_ns: u64,
    pub compute_ns: u64,
    pub video_ns: u64,
    pub memory_kib: u64,
    pub card_percent: Option<f64>,
    device: String,
}

impl Counters {
    pub fn read() -> Self {
        Self {
            at: Instant::now(),
            cpu_seconds: cpu_seconds(),
            memory_kib: memory_kib(),
            gpu: Gpu::read(),
        }
    }
}

impl Gpu {
    fn read() -> Option<Self> {
        let mut clients = HashMap::new();
        for file in fs::read_dir("/proc/self/fdinfo").ok()?.flatten() {
            let info = fs::read_to_string(file.path()).unwrap_or_default();
            if let Some((client, gpu)) = Self::parse(&info) {
                clients.insert(client, gpu);
            }
        }
        let mut clients = clients.into_values();
        let mut total = clients.next()?;
        for client in clients {
            if client.memory_kib > total.memory_kib {
                total.device = client.device;
            }
            total.drawing_ns += client.drawing_ns;
            total.compute_ns += client.compute_ns;
            total.video_ns += client.video_ns;
            total.memory_kib += client.memory_kib;
        }
        let busy = format!("/sys/bus/pci/devices/{}/gpu_busy_percent", total.device);
        total.card_percent = fs::read_to_string(busy)
            .ok()
            .and_then(|percent| percent.trim().parse().ok());
        Some(total)
    }

    fn parse(info: &str) -> Option<(String, Self)> {
        let mut client = None;
        let mut gpu = Self::default();
        for line in info.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match key {
                "drm-client-id" => client = Some(value.to_owned()),
                "drm-pdev" => value.clone_into(&mut gpu.device),
                "drm-memory-vram" => gpu.memory_kib = number(value),
                _ => match key.strip_prefix("drm-engine-") {
                    Some("gfx" | "render") => gpu.drawing_ns += number(value),
                    Some("compute") => gpu.compute_ns += number(value),
                    Some(engine) if is_video(engine) => gpu.video_ns += number(value),
                    _ => {}
                },
            }
        }
        Some((format!("{} {}", gpu.device, client?), gpu))
    }
}

fn is_video(engine: &str) -> bool {
    ["enc", "dec", "vcn", "jpeg", "video"]
        .iter()
        .any(|name| engine.starts_with(name))
}

fn number(value: &str) -> u64 {
    let digits = value.split_whitespace().next();
    digits.and_then(|n| n.parse().ok()).unwrap_or(0)
}

fn cpu_seconds() -> Option<f64> {
    let stat = fs::read_to_string("/proc/self/stat").ok()?;
    let mut after_name = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let user: f64 = after_name.next()?.parse().ok()?;
    let system: f64 = after_name.next()?.parse().ok()?;
    Some((user + system) / TICKS_PER_SECOND)
}

fn memory_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    line.map(number)
}
