//! What lemon keeps on disk between launches.

use std::path::Path;

use sqlx::FromRow;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::types::Json;

use crate::settings::Settings;

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("There's no data directory to keep lemon's database in")]
    NoConfigDir,
    #[error("Couldn't create lemon's data directory: {0}")]
    Io(#[from] std::io::Error),
    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("Couldn't set up the database: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct SavedSession {
    pub instance: String,
    pub token: String,
}

impl Store {
    /// Opens the database in the user's data directory, creating it if needed.
    pub async fn open() -> Result<Self> {
        let dir = dirs::config_dir()
            .ok_or(StoreError::NoConfigDir)?
            .join("lemon");
        create_private_dir(&dir)?;
        let options = SqliteConnectOptions::new()
            .filename(dir.join("lemon.db"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
        Self::connect(options).await
    }

    #[cfg(test)]
    pub(crate) async fn open_at(path: &Path) -> Result<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
        Self::connect(options).await
    }

    async fn connect(options: SqliteConnectOptions) -> Result<Self> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        sqlx::migrate!().run(&pool).await?;
        Ok(Self { pool })
    }

    pub async fn session(&self) -> Result<Option<SavedSession>> {
        // TODO handle multiple ID's
        let session = sqlx::query_as("SELECT instance, token FROM session WHERE id = 1")
            .fetch_optional(&self.pool)
            .await?;
        Ok(session)
    }

    pub async fn save_session(&self, session: &SavedSession) -> Result<()> {
        sqlx::query(
            "INSERT INTO session (id, instance, token) VALUES (1, ?, ?)
             ON CONFLICT (id) DO UPDATE SET instance = excluded.instance, token = excluded.token",
        )
        .bind(&session.instance)
        .bind(&session.token)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn forget_session(&self, instance: &str, token: &str) -> Result<()> {
        sqlx::query("DELETE FROM session WHERE instance = ? AND token = ?")
            .bind(instance)
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn settings(&self) -> Result<Settings> {
        let settings = sqlx::query_scalar("SELECT data FROM settings WHERE id = 1")
            .fetch_optional(&self.pool)
            .await?;
        Ok(settings.map(|Json(settings)| settings).unwrap_or_default())
    }

    pub async fn save_settings(&self, settings: &Settings) -> Result<()> {
        sqlx::query(
            "INSERT INTO settings (id, data) VALUES (1, ?)
             ON CONFLICT (id) DO UPDATE SET data = excluded.data",
        )
        .bind(Json(settings))
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr as _;

    use super::*;
    use crate::design::tokens::{
        AvatarShape, CustomPalette, CustomTheme, DarkTheme, LightTheme, Mode,
    };
    use crate::link_rewrite::{LinkSettings, Replacement};
    use crate::settings::{AudioSettings, DeviceSettings, LastChat, ThemeChoice};
    use crate::voice::{Encoder, FrameRate, Resolution, StreamQuality};

    fn run<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(future)
    }

    async fn store() -> Store {
        let options = SqliteConnectOptions::from_str("sqlite::memory:").expect("options");
        Store::connect(options).await.expect("in-memory store")
    }

    fn session(token: &str) -> SavedSession {
        SavedSession {
            instance: "https://chat.example".into(),
            token: token.into(),
        }
    }

    #[test]
    fn keeps_only_the_latest_session() {
        run(async {
            let store = store().await;
            assert_eq!(store.session().await.expect("read"), None);

            let first = session("flx_a");
            let latest = session("flx_b");
            store.save_session(&first).await.expect("save");
            store.save_session(&latest).await.expect("save");
            assert_eq!(store.session().await.expect("read"), Some(latest.clone()));

            store
                .forget_session(&first.instance, &first.token)
                .await
                .expect("forget old token");
            store
                .forget_session("https://other.example", &latest.token)
                .await
                .expect("forget different instance");
            assert_eq!(store.session().await.expect("read"), Some(latest.clone()));

            store
                .forget_session(&latest.instance, &latest.token)
                .await
                .expect("forget matching session");
            assert_eq!(store.session().await.expect("read"), None);
        });
    }

    #[test]
    fn settings_default_and_survive_sign_out() {
        run(async {
            let store = store().await;
            assert_eq!(store.settings().await.expect("read"), Settings::default());
            sqlx::query("INSERT INTO settings (id, data) VALUES (1, ?)")
                .bind("{}")
                .execute(&store.pool)
                .await
                .expect("save settings without a theme");
            assert_eq!(store.settings().await.expect("read"), Settings::default());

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
                        fluxer_client::UserId::new(2),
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
                    user_id: fluxer_client::UserId::new(1),
                    guild_id: fluxer_client::GuildId::new(1),
                    channel_id: fluxer_client::ChannelId::new(1),
                }),
                recent_emoji: vec!["🍋".into(), "👍".into()],
                emoji_skin_tone: 3,
            };
            store.save_settings(&settings).await.expect("save settings");
            let saved = session("flx_a");
            store.save_session(&saved).await.expect("save session");
            store
                .forget_session(&saved.instance, &saved.token)
                .await
                .expect("forget session");
            assert_eq!(store.settings().await.expect("read"), settings);
        });
    }
}

#[cfg(test)]
mod bench {
    use std::time::Instant;

    use super::Store;
    use crate::settings::Settings;

    /// Saves default settings 50 times to an on-disk database.
    #[test]
    #[ignore]
    fn settings_save_benchmark() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("bench.db");
        let settings = Settings::default();
        let sqlite_50_ms = tokio::runtime::Runtime::new().unwrap().block_on(async {
            let store = Store::open_at(&db_path).await.unwrap();
            let t = Instant::now();
            for _ in 0..50 {
                store.save_settings(&settings).await.unwrap();
            }
            t.elapsed().as_secs_f64() * 1e3
        });
        println!("BENCH {{\"sqlite_50_ms\":{sqlite_50_ms:.3}}}");
    }
}
