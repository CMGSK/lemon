use std::time::Duration;

use gpui_kit::component::ThemeMode;
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, task::JoinHandle};

const SAVE_DEBOUNCE: Duration = Duration::from_millis(250);

use crate::design::{
    self,
    tokens::{DarkTheme, LightTheme, Look, Palette},
};
use crate::{link_rewrite::LinkSettings, runtime::RUNTIME, store::Store};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) theme: ThemeMode,
    pub(crate) dark_theme: DarkTheme,
    pub(crate) light_theme: LightTheme,
    /// Lets the compositor's blur through the window. Off, every surface is
    /// opaque, for compositors that don't blur or for legibility.
    pub(crate) glass: bool,
    /// Rounds the window's outer corners. Off, edges are square.
    pub(crate) rounded_edges: bool,
    /// Glides smoothly on discrete mouse-wheel ticks. Off, scrolling snaps immediately.
    pub(crate) smooth_scroll: bool,
    /// Shows the live FPS and frame-time metrics HUD.
    pub(crate) metrics: bool,
    pub(crate) audio: AudioSettings,
    pub(crate) links: LinkSettings,
    /// The chat open when the user last left, restored on the next launch.
    pub(crate) last_chat: Option<LastChat>,
}

/// Which server and chat channel to reopen when the app starts again.
/// Scoped to the instance and user so another account won't inherit it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct LastChat {
    pub(crate) instance: String,
    pub(crate) user_id: String,
    pub(crate) guild_id: String,
    pub(crate) channel_id: String,
}

/// What calls record from and play on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct AudioSettings {
    pub(crate) input: DeviceSettings,
    pub(crate) output: DeviceSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct DeviceSettings {
    /// The name the system gives it. `None` follows the system's default.
    pub(crate) device: Option<String>,
    /// Percent, up to [`MAX_VOLUME`](Self::MAX_VOLUME).
    pub(crate) volume: u8,
}

impl DeviceSettings {
    pub(crate) const MAX_VOLUME: u8 = 200;
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            device: None,
            volume: 100,
        }
    }
}

impl Settings {
    pub(crate) fn look(&self) -> Look {
        Look {
            palette: match self.theme {
                ThemeMode::Dark => Palette::Dark(self.dark_theme),
                ThemeMode::Light => Palette::Light(self.light_theme),
            },
            glass: self.glass,
            rounded_edges: self.rounded_edges,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            dark_theme: DarkTheme::default(),
            light_theme: LightTheme::default(),
            glass: true,
            rounded_edges: true,
            smooth_scroll: true,
            metrics: false,
            audio: AudioSettings::default(),
            links: LinkSettings::default(),
            last_chat: None,
        }
    }
}

#[derive(Default)]
pub(crate) struct AppSettings {
    current: Settings,
    writer: Option<(watch::Sender<Settings>, JoinHandle<()>)>,
}

impl Global for AppSettings {}

impl AppSettings {
    pub(crate) fn init(cx: &mut App) {
        Self::default().install(cx);
        cx.on_app_quit(|cx| {
            let writer = cx.global_mut::<Self>().writer.take();
            async move {
                if let Some((pending, task)) = writer {
                    drop(pending);
                    let _ = task.await;
                }
            }
        })
        .detach();
    }

    pub(crate) async fn load(store: Option<Store>) -> Self {
        let Some(store) = store else {
            return Self::default();
        };
        let current = store
            .settings()
            .await
            .inspect_err(|error| eprintln!("lemon: couldn't load settings: {error}"))
            .unwrap_or_default();
        let (sender, mut pending) = watch::channel(current.clone());
        // Coalesce rapid updates (e.g. volume slider drags) into a single
        // SQLite transaction while flushing immediately on shutdown.
        let task = RUNTIME.spawn(async move {
            while pending.changed().await.is_ok() {
                let deadline = tokio::time::Instant::now() + SAVE_DEBOUNCE;
                // Keep coalescing until the debounce window expires or shutdown drops the sender.
                while let Ok(Ok(())) = tokio::time::timeout_at(deadline, pending.changed()).await {}
                let settings = pending.borrow_and_update().clone();
                if let Err(error) = store.save_settings(&settings).await {
                    eprintln!("lemon: couldn't save settings: {error}");
                }
            }
        });
        Self {
            current,
            writer: Some((sender, task)),
        }
    }

    pub(crate) fn install(self, cx: &mut App) {
        design::install(self.current.look(), cx);
        cx.set_global(self);
    }

    pub(crate) fn get(cx: &App) -> &Settings {
        &cx.global::<Self>().current
    }

    pub(crate) fn try_get(cx: &App) -> Option<&Settings> {
        cx.try_global::<Self>().map(|settings| &settings.current)
    }

    /// Saves and applies a change. A running call follows it too.
    pub(crate) fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let settings = cx.global_mut::<Self>();
        let old_look = settings.current.look();
        change(&mut settings.current);
        let look = settings.current.look();
        if let Some((pending, _)) = &settings.writer {
            pending.send_replace(settings.current.clone());
        }
        if look != old_look {
            design::install(look, cx);
        }
    }
}
