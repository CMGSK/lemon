use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{App, Global, WindowAppearance};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, task::JoinHandle};

const SAVE_DEBOUNCE: Duration = Duration::from_millis(250);

use crate::design::{
    self,
    tokens::{AvatarShape, CustomTheme, DarkTheme, LightTheme, Look, Mode, Palette, Radius},
};
use crate::logging::{LogLevel, Logger};
use crate::voice::{NoiseSuppression, StreamQuality, UserAudio, denoise};
use crate::{link_rewrite::LinkSettings, runtime::RUNTIME, store::Store};

/// Which family of themes shows: one the user picked, or whichever the
/// desktop prefers. Saves as the same `"light"` and `"dark"` as before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThemeChoice {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) theme: ThemeChoice,
    /// What the desktop prefers, followed while `theme` is `System`. Read
    /// from the platform, never saved.
    #[serde(skip)]
    pub(crate) system: Mode,
    pub(crate) dark_theme: DarkTheme,
    pub(crate) light_theme: LightTheme,
    /// User-imported themes from Open VSX or JSON/VSIX files.
    pub(crate) custom_themes: Vec<CustomTheme>,
    /// Selected custom theme ID when the dark themes show.
    pub(crate) active_dark_custom: Option<String>,
    /// Selected custom theme ID when the light themes show.
    pub(crate) active_light_custom: Option<String>,
    /// Lets the compositor's blur through the window. Off, every surface is
    /// opaque, for compositors that don't blur or for legibility.
    pub(crate) glass: bool,
    /// The joke theme, poured in by saying "when life gives you lemons" in the
    /// composer. It wins over the themes above and glass until a theme is
    /// picked again or "make lemonade" pours it out.
    pub(crate) lemon: bool,
    /// Scales every box corner, in percent of the designed radius: 0 is
    /// square, 100 the default. See [`Radius`](crate::design::tokens::Radius).
    pub(crate) corner_radius: u8,
    /// Masks user avatars as square, squircle, or circle, independent of `corner_radius`.
    pub(crate) avatar_shape: AvatarShape,
    /// Glides smoothly on discrete mouse-wheel ticks. Off, scrolling snaps immediately.
    pub(crate) smooth_scroll: bool,
    /// Plays UI transitions and spring animations. Off, elements snap immediately.
    pub(crate) animations: bool,
    /// How wide the channel list is dragged, in pixels. Kept within
    /// [`sidebar_resize`](crate::components::sidebar_resize)'s bounds when read.
    pub(crate) sidebar_width: u16,
    /// Whether the chat member list drawer is open.
    pub(crate) members_open: bool,
    /// Shows the live FPS and frame-time metrics HUD.
    pub(crate) metrics: bool,
    pub(crate) log_level: LogLevel,
    pub(crate) audio: AudioSettings,
    /// How screen shares look, lowered per call to what its server allows.
    pub(crate) stream: StreamQuality,
    pub(crate) links: LinkSettings,
    /// The chat open when the user last left, restored on the next launch.
    pub(crate) last_chat: Option<LastChat>,
    /// Emoji this account reacted with, most recent first, which the quick
    /// reactions and the picker's first section offer.
    pub(crate) recent_emoji: Vec<String>,
    /// The skin tone the emoji picker offers, as `emojis::SkinTone` numbers it.
    pub(crate) emoji_skin_tone: u8,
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
    pub(crate) noise_suppression: NoiseSuppression,
    /// Per-user local volume and mute overrides, keyed by user ID.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub(crate) users: HashMap<String, UserAudio>,
}

impl AudioSettings {
    pub(crate) fn user_audio(&self, user_id: &str) -> UserAudio {
        let mut audio = self.users.get(user_id).copied().unwrap_or_default();
        audio.volume = audio.volume.min(UserAudio::MAX_VOLUME);
        audio
    }

    pub(crate) fn set_user_volume(&mut self, user_id: &str, volume: u8) {
        let volume = volume.min(UserAudio::MAX_VOLUME);
        let mut audio = self.user_audio(user_id);
        audio.volume = volume;
        self.store_user_audio(user_id, audio);
    }

    pub(crate) fn toggle_user_mute(&mut self, user_id: &str) {
        let mut audio = self.user_audio(user_id);
        audio.muted = !audio.muted;
        self.store_user_audio(user_id, audio);
    }

    fn store_user_audio(&mut self, user_id: &str, audio: UserAudio) {
        if audio.is_default() {
            self.users.remove(user_id);
        } else {
            self.users.insert(user_id.to_owned(), audio);
        }
    }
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
    /// Light or dark, with `System` resolved against the desktop.
    pub(crate) fn mode(&self) -> Mode {
        match self.theme {
            ThemeChoice::System => self.system,
            ThemeChoice::Light => Mode::Light,
            ThemeChoice::Dark => Mode::Dark,
        }
    }

    /// Brings the `mode` themes forward, for picking one of them. Following
    /// the desktop stays on when the desktop already asks for `mode`.
    pub(crate) fn show(&mut self, mode: Mode) {
        self.lemon = false;
        if self.mode() != mode {
            self.theme = match mode {
                Mode::Dark => ThemeChoice::Dark,
                Mode::Light => ThemeChoice::Light,
            };
        }
    }

    pub(crate) fn look(&self) -> Look {
        let palette = match self.mode() {
            _ if self.lemon => Palette::Lemon,
            Mode::Dark => self
                .active_dark_custom
                .as_deref()
                .and_then(|id| {
                    self.custom_themes
                        .iter()
                        .find(|t| t.id == id && t.appearance == Mode::Dark)
                })
                .map_or(Palette::Dark(self.dark_theme), |t| Palette::Custom {
                    mode: Mode::Dark,
                    palette: t.palette,
                }),
            Mode::Light => self
                .active_light_custom
                .as_deref()
                .and_then(|id| {
                    self.custom_themes
                        .iter()
                        .find(|t| t.id == id && t.appearance == Mode::Light)
                })
                .map_or(Palette::Light(self.light_theme), |t| Palette::Custom {
                    mode: Mode::Light,
                    palette: t.palette,
                }),
        };
        Look {
            palette,
            glass: self.glass && !self.lemon,
            corner_radius: self.corner_radius.min(Radius::MAX_SCALE),
            avatar_shape: self.avatar_shape,
        }
    }

    /// Inserts or updates a custom theme by id, optionally switching to it.
    pub(crate) fn upsert_custom_theme(&mut self, theme: CustomTheme, activate: bool) {
        let id = theme.id.clone();
        let appearance = theme.appearance;
        if let Some(existing) = self.custom_themes.iter_mut().find(|t| t.id == id) {
            *existing = theme;
        } else {
            self.custom_themes.push(theme);
        }
        if activate {
            self.show(appearance);
            match appearance {
                Mode::Dark => self.active_dark_custom = Some(id),
                Mode::Light => self.active_light_custom = Some(id),
            }
        }
    }

    pub(crate) fn remove_custom_theme(&mut self, id: &str) {
        self.custom_themes.retain(|t| t.id != id);
        if self.active_dark_custom.as_deref() == Some(id) {
            self.active_dark_custom = None;
        }
        if self.active_light_custom.as_deref() == Some(id) {
            self.active_light_custom = None;
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            system: Mode::default(),
            dark_theme: DarkTheme::default(),
            light_theme: LightTheme::default(),
            custom_themes: Vec::new(),
            active_dark_custom: None,
            active_light_custom: None,
            lemon: false,
            glass: true,
            corner_radius: Radius::DEFAULT_SCALE,
            avatar_shape: AvatarShape::default(),
            smooth_scroll: true,
            animations: true,
            sidebar_width: crate::components::sidebar_resize::DEFAULT_WIDTH,
            members_open: true,
            metrics: false,
            log_level: LogLevel::default(),
            audio: AudioSettings::default(),
            stream: StreamQuality::default(),
            links: LinkSettings::default(),
            last_chat: None,
            recent_emoji: Vec::new(),
            emoji_skin_tone: 0,
        }
    }
}

#[derive(Default)]
pub(crate) struct AppSettings {
    current: Settings,
    writer: Option<(watch::Sender<Settings>, JoinHandle<()>)>,
    logger: Option<Logger>,
    log_override: Option<LogLevel>,
}

impl Global for AppSettings {}

impl AppSettings {
    pub(crate) fn init(cx: &mut App) {
        Self::default().install(cx);
        cx.on_app_quit(|cx| {
            let settings = cx.global_mut::<Self>();
            let writer = settings.writer.take();
            let logger = settings.logger.take();
            async move {
                if let Some((pending, task)) = writer {
                    drop(pending);
                    let _ = task.await;
                }
                tracing::info!("Lemon shutting down");
                if let Some(logger) = logger {
                    let _ = RUNTIME.spawn_blocking(move || drop(logger)).await;
                }
            }
        })
        .detach();
    }

    pub(crate) async fn load(store: Option<Store>, log_override: Option<LogLevel>) -> Self {
        let mut logger = None;
        let Some(store) = store else {
            Logger::set_level(&mut logger, log_override.unwrap_or_default());
            return Self {
                logger,
                log_override,
                ..Self::default()
            };
        };
        let (current, read_error) = match store.settings().await {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(error)),
        };
        Logger::set_level(&mut logger, log_override.unwrap_or(current.log_level));
        if let Some(error) = read_error {
            tracing::warn!(%error, "couldn't load settings");
        }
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
                    tracing::error!("lemon: couldn't save settings: {error}");
                }
            }
        });
        Self {
            current,
            writer: Some((sender, task)),
            logger,
            log_override,
        }
    }

    pub(crate) fn install(mut self, cx: &mut App) {
        self.current.system = mode_of(cx.window_appearance());
        cx.set_reduce_motion(!self.current.animations);
        denoise::set_mode(self.current.audio.noise_suppression);
        design::install(self.current.look(), cx);
        cx.set_global(self);
    }

    pub(crate) fn get(cx: &App) -> &Settings {
        &cx.global::<Self>().current
    }

    pub(crate) fn try_get(cx: &App) -> Option<&Settings> {
        cx.try_global::<Self>().map(|settings| &settings.current)
    }

    pub(crate) fn log_level(cx: &App) -> LogLevel {
        let settings = cx.global::<Self>();
        settings.log_override.unwrap_or(settings.current.log_level)
    }

    pub(crate) fn set_log_level(cx: &mut App, level: LogLevel) {
        let previous = Self::log_level(cx);
        Self::update(cx, |settings| settings.log_level = level);
        let settings = cx.global_mut::<Self>();
        settings.log_override = None;
        if level != previous {
            Logger::set_level(&mut settings.logger, level);
        }
    }

    /// Saves and applies a change. A running call follows it too.
    pub(crate) fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let settings = cx.global_mut::<Self>();
        let old_look = settings.current.look();
        let old_animations = settings.current.animations;
        let old_denoise = settings.current.audio.noise_suppression;
        change(&mut settings.current);
        let look = settings.current.look();
        let animations = settings.current.animations;
        let denoise_mode = settings.current.audio.noise_suppression;
        if let Some((pending, _)) = &settings.writer {
            pending.send_replace(settings.current.clone());
        }
        if denoise_mode != old_denoise {
            denoise::set_mode(denoise_mode);
        }
        if animations != old_animations {
            cx.set_reduce_motion(!animations);
        }
        if look != old_look {
            design::install(look, cx);
        }
    }

    /// Follows the desktop switching between light and dark. Only shows while
    /// the theme is `System`, and nothing is saved.
    pub(crate) fn follow_system(cx: &mut App, appearance: WindowAppearance) {
        let settings = cx.global_mut::<Self>();
        let old_look = settings.current.look();
        settings.current.system = mode_of(appearance);
        let look = settings.current.look();
        if look != old_look {
            design::install(look, cx);
        }
    }
}

fn mode_of(appearance: WindowAppearance) -> Mode {
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Mode::Dark,
        WindowAppearance::Light | WindowAppearance::VibrantLight => Mode::Light,
    }
}

#[cfg(test)]
mod tests {
    use super::{Settings, ThemeChoice};
    use crate::design::tokens::Mode;

    #[test]
    fn reads_themes_saved_before_system_existed() {
        let saved: Settings = serde_json::from_str(r#"{"theme":"light"}"#).expect("parse");
        assert_eq!(saved.theme, ThemeChoice::Light);
        assert_eq!(Settings::default().theme, ThemeChoice::System);
    }

    #[test]
    fn picking_a_theme_keeps_following_a_desktop_that_matches() {
        let mut settings = Settings {
            system: Mode::Dark,
            ..Settings::default()
        };
        settings.show(Mode::Dark);
        assert_eq!(settings.theme, ThemeChoice::System);
        settings.show(Mode::Light);
        assert_eq!(settings.theme, ThemeChoice::Light);
        assert_eq!(settings.mode(), Mode::Light);
    }

    #[test]
    fn per_user_mute_keeps_volume_and_prunes_default_overrides() {
        let mut audio = super::AudioSettings::default();
        audio.toggle_user_mute("u1");
        assert!(audio.user_audio("u1").muted);
        audio.set_user_volume("u1", 150);
        assert_eq!(audio.user_audio("u1").volume, 150);
        assert!(audio.user_audio("u1").muted);
        audio.toggle_user_mute("u1");
        assert!(!audio.user_audio("u1").muted);
        assert_eq!(audio.user_audio("u1").volume, 150);
        audio.set_user_volume("u1", 100);
        assert!(audio.users.is_empty());
    }
}
