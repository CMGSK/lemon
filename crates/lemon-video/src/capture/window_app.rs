use std::collections::HashSet;

use anyhow::Context as _;

use super::niri::{self, Window};
use super::x11::{self, XWindow};

const X11_BRIDGE: &str = "xwayland-satellite";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowApp {
    pub process: u32,
    pub others: HashSet<u32>,
}

pub fn window_app(id: u64) -> anyhow::Result<WindowApp> {
    let windows = niri::windows()?;
    let shared = windows
        .iter()
        .find(|window| window.id == id)
        .context("the window is gone")?;
    let x11 = if windows.iter().any(through_bridge) {
        x11::windows().unwrap_or_else(|error| {
            eprintln!("voice: couldn't ask X11 for its windows: {error:#}");
            Vec::new()
        })
    } else {
        Vec::new()
    };
    let process = process(shared, &x11).context("the window doesn't say whose it is")?;
    let mut others: HashSet<_> = windows
        .iter()
        .filter_map(|window| self::process(window, &x11))
        .collect();
    others.remove(&process);
    Ok(WindowApp { process, others })
}

fn process(window: &Window, x11: &[XWindow]) -> Option<u32> {
    if !through_bridge(window) {
        return window.pid;
    }
    let same_app = || {
        x11.iter()
            .filter(|other| Some(&other.class) == window.app_id.as_ref())
    };
    same_app()
        .find(|other| other.title == window.title)
        .or_else(|| same_app().next())
        .map(|found| found.process)
}

fn through_bridge(window: &Window) -> bool {
    window
        .pid
        .and_then(|pid| std::fs::read(format!("/proc/{pid}/cmdline")).ok())
        .is_some_and(|line| {
            let program = line.split(|&byte| byte == 0).next().unwrap_or_default();
            program.ends_with(X11_BRIDGE.as_bytes())
        })
}
