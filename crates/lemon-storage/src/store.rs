//! The account and settings lemon keeps in SQLite.

use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::FromRow;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::types::Json;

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
        Self::open_at(&dir.join("lemon.db")).await
    }

    /// Opens the database at `path`, creating it and applying any
    /// migrations it hasn't had yet.
    pub async fn open_at(path: &Path) -> Result<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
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

    /// The saved settings, or `T::default()` when none were saved yet.
    pub async fn settings<T>(&self) -> Result<T>
    where
        T: DeserializeOwned + Default + Send + Unpin + 'static,
    {
        let settings = sqlx::query_scalar("SELECT data FROM settings WHERE id = 1")
            .fetch_optional(&self.pool)
            .await?;
        Ok(settings.map(|Json(settings)| settings).unwrap_or_default())
    }

    pub async fn save_settings(&self, settings: &impl Serialize) -> Result<()> {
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
