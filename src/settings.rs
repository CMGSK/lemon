use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, task::JoinHandle};

use crate::{runtime::RUNTIME, store::Store};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) theme: ThemeMode,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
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
        let (sender, mut pending) = watch::channel(current);
        // One writer serializes saves and skips superseded snapshots.
        let task = RUNTIME.spawn(async move {
            while pending.changed().await.is_ok() {
                let settings = *pending.borrow_and_update();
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

    pub(crate) fn theme(cx: &App) -> ThemeMode {
        cx.global::<Self>().current.theme
    }

    pub(crate) fn set_theme(theme: ThemeMode, cx: &mut App) {
        let settings = cx.global_mut::<Self>();
        if settings.current.theme == theme {
            return;
        }
        settings.current.theme = theme;
        if let Some((pending, _)) = &settings.writer {
            pending.send_replace(settings.current);
        }
        Theme::change(theme, None, cx);
    }
}
