use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{App, Global, WindowAppearance};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, task::JoinHandle};

const SAVE_DEBOUNCE: Duration = Duration::from_millis(250);

use crate::voice::{NoiseSuppression, StreamQuality, UserAudio, denoise};
use crate::{link_rewrite::LinkSettings, runtime::RUNTIME};
use fluxer_model::{ChannelId, GuildId, UserId};
use lemon_components::smooth_scroll;
use lemon_storage::Store;
use lemon_theme::tokens::{
    AvatarShape, CustomTheme, DarkTheme, LightTheme, Look, Mode, Palette, Radius,
};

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
    /// square, 100 the default. See [`Radius`](lemon_theme::tokens::Radius).
    pub(crate) corner_radius: u8,
    /// Masks user avatars as square, squircle, or circle, independent of `corner_radius`.
    pub(crate) avatar_shape: AvatarShape,
    /// Glides smoothly on discrete mouse-wheel ticks. Off, scrolling snaps immediately.
    pub(crate) smooth_scroll: bool,
    /// Plays UI transitions and spring animations. Off, elements snap immediately.
    pub(crate) animations: bool,
    /// How wide the channel list is dragged, in pixels. Kept within
    /// the theme's sidebar bounds when read.
    pub(crate) sidebar_width: u16,
    /// Whether the chat member list drawer is open.
    pub(crate) members_open: bool,
    /// Shows the live FPS and frame-time metrics HUD.
    pub(crate) metrics: bool,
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
    pub(crate) user_id: UserId,
    pub(crate) guild_id: GuildId,
    pub(crate) channel_id: ChannelId,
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
    pub(crate) users: HashMap<UserId, UserAudio>,
}

impl AudioSettings {
    pub(crate) fn user_audio(&self, user_id: UserId) -> UserAudio {
        let mut audio = self.users.get(&user_id).copied().unwrap_or_default();
        audio.volume = audio.volume.min(UserAudio::MAX_VOLUME);
        audio
    }

    pub(crate) fn set_user_volume(&mut self, user_id: UserId, volume: u8) {
        let volume = volume.min(UserAudio::MAX_VOLUME);
        let mut audio = self.user_audio(user_id);
        audio.volume = volume;
        self.store_user_audio(user_id, audio);
    }

    pub(crate) fn toggle_user_mute(&mut self, user_id: UserId) {
        let mut audio = self.user_audio(user_id);
        audio.muted = !audio.muted;
        self.store_user_audio(user_id, audio);
    }

    fn store_user_audio(&mut self, user_id: UserId, audio: UserAudio) {
        if audio.is_default() {
            self.users.remove(&user_id);
        } else {
            self.users.insert(user_id, audio);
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
            sidebar_width: lemon_theme::tokens::SIDEBAR_WIDTH,
            members_open: true,
            metrics: false,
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
            .settings::<Settings>()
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

    pub(crate) fn install(mut self, cx: &mut App) {
        self.current.system = mode_of(cx.window_appearance());
        cx.set_reduce_motion(!self.current.animations);
        smooth_scroll::set_enabled(self.current.smooth_scroll, cx);
        denoise::set_mode(self.current.audio.noise_suppression);
        lemon_theme::install(self.current.look(), cx);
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
        let old_animations = settings.current.animations;
        let old_smooth = settings.current.smooth_scroll;
        let old_denoise = settings.current.audio.noise_suppression;
        change(&mut settings.current);
        let look = settings.current.look();
        let animations = settings.current.animations;
        let smooth = settings.current.smooth_scroll;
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
        if smooth != old_smooth {
            smooth_scroll::set_enabled(smooth, cx);
        }
        if look != old_look {
            lemon_theme::install(look, cx);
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
            lemon_theme::install(look, cx);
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
    use fluxer_model::{ChannelId, GuildId, UserId};
    use lemon_theme::tokens::Mode;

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
        audio.toggle_user_mute(UserId::new(1));
        assert!(audio.user_audio(UserId::new(1)).muted);
        audio.set_user_volume(UserId::new(1), 150);
        assert_eq!(audio.user_audio(UserId::new(1)).volume, 150);
        assert!(audio.user_audio(UserId::new(1)).muted);
        audio.toggle_user_mute(UserId::new(1));
        assert!(!audio.user_audio(UserId::new(1)).muted);
        assert_eq!(audio.user_audio(UserId::new(1)).volume, 150);
        audio.set_user_volume(UserId::new(1), 100);
        assert!(audio.users.is_empty());
    }

    #[test]
    fn ids_saved_as_strings_still_load_and_save_the_same() {
        let saved = r#"{"last_chat":{"instance":"https://x.test","user_id":"7","guild_id":"8","channel_id":"9"},"audio":{"users":{"7":{"volume":150,"muted":true}}}}"#;
        let settings: super::Settings = serde_json::from_str(saved).expect("parse");
        let last = settings.last_chat.as_ref().expect("last chat");
        assert_eq!(
            (last.user_id, last.guild_id, last.channel_id),
            (UserId::new(7), GuildId::new(8), ChannelId::new(9))
        );
        assert!(settings.audio.user_audio(UserId::new(7)).muted);
        let resaved = serde_json::to_value(&settings).expect("save");
        assert_eq!(resaved["last_chat"]["guild_id"], "8");
        assert_eq!(resaved["audio"]["users"]["7"]["volume"], 150);
    }

    #[test]
    fn every_setting_survives_the_database_and_a_sign_out() {
        use super::{AudioSettings, DeviceSettings, LastChat};
        use crate::link_rewrite::{LinkSettings, Replacement};
        use crate::voice::{Encoder, FrameRate, Resolution, StreamQuality};
        use lemon_theme::tokens::{AvatarShape, CustomPalette, CustomTheme, DarkTheme, LightTheme};

        let settings = Settings {
            theme: ThemeChoice::Light,
            system: Mode::default(),
            dark_theme: DarkTheme::GruvboxHard,
            light_theme: LightTheme::GruvboxSoft,
            custom_themes: vec![CustomTheme {
                id: "catppuccin-mocha".into(),
                name: "Catppuccin Mocha".into(),
                appearance: Mode::Dark,
                source: Some("Catppuccin.catppuccin-vsc".into()),
                palette: CustomPalette {
                    window: 0x11111b,
                    sheet: 0x1e1e2e,
                    raised: 0x181825,
                    well: 0x11111b,
                    capsule: 0x313244,
                    ink: 0xcdd6f4,
                    ink_muted: 0xa6adc8,
                    ink_faint: 0x6c7086,
                    accent: 0xcba6f7,
                    online: 0xa6e3a1,
                    idle: 0xf9e2af,
                    danger: 0xf38ba8,
                    link: 0x89b4fa,
                },
            }],
            active_dark_custom: Some("catppuccin-mocha".into()),
            active_light_custom: None,
            lemon: true,
            glass: false,
            corner_radius: 0,
            avatar_shape: AvatarShape::Circle,
            smooth_scroll: false,
            animations: false,
            sidebar_width: 320,
            members_open: false,
            metrics: true,
            audio: AudioSettings {
                input: DeviceSettings {
                    device: Some("Headset".into()),
                    volume: 150,
                },
                output: DeviceSettings::default(),
                noise_suppression: crate::voice::NoiseSuppression::Strong,
                users: [(
                    fluxer_model::UserId::new(2),
                    crate::voice::UserAudio {
                        volume: 140,
                        muted: false,
                    },
                )]
                .into_iter()
                .collect(),
            },
            stream: StreamQuality {
                resolution: Resolution::P1440,
                frame_rate: FrameRate::Fps120,
                encoder: Encoder::Av1,
            },
            links: LinkSettings {
                twitter: Replacement::Preset("fxtwitter.com".into()),
                tiktok: Replacement::Custom("tnktok.com".into()),
            },
            last_chat: Some(LastChat {
                instance: "https://chat.example".into(),
                user_id: fluxer_model::UserId::new(1),
                guild_id: fluxer_model::GuildId::new(1),
                channel_id: fluxer_model::ChannelId::new(1),
            }),
            recent_emoji: vec!["🍋".into(), "👍".into()],
            emoji_skin_tone: 3,
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("lemon.db");
        crate::runtime::RUNTIME.block_on(async {
            let store = lemon_storage::Store::open_at(&path).await.expect("open");
            store.save_settings(&settings).await.expect("save settings");
            let saved = lemon_storage::SavedSession {
                instance: "https://chat.example".into(),
                token: "flx_a".into(),
            };
            store.save_session(&saved).await.expect("save session");
            store
                .forget_session(&saved.instance, &saved.token)
                .await
                .expect("forget session");
            drop(store);
            let reopened = lemon_storage::Store::open_at(&path).await.expect("reopen");
            assert_eq!(
                reopened.settings::<Settings>().await.expect("read"),
                settings
            );
        });
    }
}

#[cfg(test)]
mod bench {
    use std::time::Instant;

    use super::Settings;

    /// Saves default settings 50 times to an on-disk database.
    #[test]
    #[ignore]
    fn settings_save_benchmark() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("bench.db");
        let settings = Settings::default();
        let sqlite_50_ms = tokio::runtime::Runtime::new().unwrap().block_on(async {
            let store = lemon_storage::Store::open_at(&db_path).await.unwrap();
            let t = Instant::now();
            for _ in 0..50 {
                store.save_settings(&settings).await.unwrap();
            }
            t.elapsed().as_secs_f64() * 1e3
        });
        println!("BENCH {{\"sqlite_50_ms\":{sqlite_50_ms:.3}}}");
    }
}
