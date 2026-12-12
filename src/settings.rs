use std::time::Duration;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, task::JoinHandle};

const SAVE_DEBOUNCE: Duration = Duration::from_millis(250);

use crate::{link_rewrite::LinkSettings, runtime::RUNTIME, store::Store};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) theme: ThemeMode,
    pub(crate) audio: AudioSettings,
    pub(crate) links: LinkSettings,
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

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            audio: AudioSettings::default(),
            links: LinkSettings::default(),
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
        Theme::global_mut(cx).focus_ring = false;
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
        Theme::change(self.current.theme, None, cx);
        cx.set_global(self);
    }

    pub(crate) fn get(cx: &App) -> &Settings {
        &cx.global::<Self>().current
    }

    /// Saves and applies a change. A running call follows it too.
    pub(crate) fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let settings = cx.global_mut::<Self>();
        let old_theme = settings.current.theme;
        change(&mut settings.current);
        let theme = settings.current.theme;
        if let Some((pending, _)) = &settings.writer {
            pending.send_replace(settings.current.clone());
        }
        if theme != old_theme {
            Theme::change(theme, None, cx);
        }
    }
}
