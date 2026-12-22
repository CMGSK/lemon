use super::Owners;
use super::x11::{self, XWindow};
use crate::capture::niri::{self, Window};

const X11_BRIDGE: &str = "xwayland-satellite";

pub fn owners() -> anyhow::Result<Owners> {
    let windows = niri::windows()?;
    let x11 = if windows.iter().any(through_bridge) {
        x11::windows().unwrap_or_else(|error| {
            eprintln!("voice: couldn't ask X11 for its windows: {error:#}");
            Vec::new()
        })
    } else {
        Vec::new()
    };
    Ok(windows
        .iter()
        .filter_map(|window| Some((window.id.to_string(), process(window, &x11)?)))
        .collect())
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
