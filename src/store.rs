//! What lemon keeps on disk between launches.

use std::path::Path;

use sqlx::FromRow;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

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
            .create_if_missing(true);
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

    pub async fn forget_session(&self) -> Result<()> {
        sqlx::query("DELETE FROM session")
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

            store.save_session(&session("flx_a")).await.expect("save");
            store.save_session(&session("flx_b")).await.expect("save");
            assert_eq!(store.session().await.expect("read"), Some(session("flx_b")));

            store.forget_session().await.expect("forget");
            assert_eq!(store.session().await.expect("read"), None);
        });
    }
}
