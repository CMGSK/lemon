mod hyprland;
mod niri;
mod sway;
mod umbriel;
mod x11;

use std::collections::{HashMap, HashSet};

use anyhow::{Context as _, bail};

use super::compositor::Compositor;

pub type Owners = HashMap<String, u32>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowApp {
    pub process: u32,
    pub others: HashSet<u32>,
}

pub fn window_app(id: &str) -> anyhow::Result<WindowApp> {
    let owners = owners()?;
    let process = *owners
        .get(id)
        .context("the window doesn't say whose it is")?;
    let others = owners
        .into_values()
        .filter(|other| *other != process)
        .collect();
    Ok(WindowApp { process, others })
}

pub fn owners() -> anyhow::Result<Owners> {
    if Compositor::current() == Some(Compositor::Niri) {
        niri::owners()
    } else if let Some(socket) = std::env::var_os("UMBRIEL_SOCKET") {
        umbriel::owners(socket.as_ref())
    } else if let Some(instance) = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE") {
        hyprland::owners(&instance)
    } else if let Some(socket) = std::env::var_os("SWAYSOCK") {
        sway::owners(socket.as_ref())
    } else {
        bail!("this desktop doesn't say whose windows they are")
    }
}
