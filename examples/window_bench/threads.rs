//! CPU time per thread, so the UI thread's share can be told apart from
//! the decoder's and the presenter's.

use std::collections::BTreeMap;
use std::time::Instant;

/// Nanoseconds on the CPU so far for each of our threads, by id.
pub struct Threads {
    at: Instant,
    cpu: BTreeMap<u32, (String, u64)>,
}

pub struct ThreadUsage {
    /// The thread GPUI runs on, in percent of one core.
    pub main: f64,
    /// Percent of one core for each thread name, ids and numbers dropped.
    by_name: BTreeMap<String, f64>,
}

pub fn sample() -> Threads {
    let mut cpu = BTreeMap::new();
    let at = Instant::now();
    for task in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        let Some(tid) = task.file_name().to_str().and_then(|id| id.parse().ok()) else {
            continue;
        };
        let read = |file: &str| std::fs::read_to_string(task.path().join(file)).unwrap_or_default();
        let nanos = read("schedstat")
            .split_whitespace()
            .next()
            .and_then(|nanos| nanos.parse().ok())
            .unwrap_or(0);
        cpu.insert(tid, (read("comm").trim().to_owned(), nanos));
    }
    Threads { at, cpu }
}

impl Threads {
    pub fn usage_since(&self, before: &Self) -> ThreadUsage {
        self.usage_on(before, std::process::id())
    }

    /// As [`Self::usage_since`], with GPUI on the thread `main_id` instead of the
    /// process's first thread, as in a test.
    pub fn usage_on(&self, before: &Self, main_id: u32) -> ThreadUsage {
        let wall = (self.at - before.at).as_nanos() as f64;
        let percent = |tid: &u32, nanos: u64| {
            let was = before.cpu.get(tid).map_or(0, |(_, nanos)| *nanos);
            nanos.saturating_sub(was) as f64 / wall * 100.0
        };
        let mut main = 0.0;
        let mut by_name = BTreeMap::new();
        for (tid, (name, nanos)) in &self.cpu {
            let busy = percent(tid, *nanos);
            if *tid == main_id {
                main = busy;
                continue;
            }
            let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-' || c == ':');
            *by_name.entry(name.to_owned()).or_default() += busy;
        }
        ThreadUsage { main, by_name }
    }
}

impl ThreadUsage {
    /// The `count` busiest thread names, busiest first.
    pub fn busiest(&self, count: usize) -> Vec<(String, f64)> {
        let mut names: Vec<_> = self
            .by_name
            .iter()
            .map(|(name, &busy)| (name.clone(), busy))
            .collect();
        names.sort_by(|a, b| b.1.total_cmp(&a.1));
        names.truncate(count);
        names
    }
}
