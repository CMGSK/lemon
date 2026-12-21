use std::path::Path;

use lemon_storage::{SavedSession, Store};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    theme: String,
    user_id: Option<String>,
}

fn session(token: &str) -> SavedSession {
    SavedSession {
        instance: "https://chat.example".into(),
        token: token.into(),
    }
}

fn dark() -> Settings {
    Settings {
        theme: "dark".into(),
        user_id: Some("7".into()),
    }
}

async fn fresh() -> (TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open_at(&dir.path().join("lemon.db"))
        .await
        .expect("open");
    (dir, store)
}

/// A second connection to the same file, to see what is really on disk.
async fn raw(path: &Path) -> SqlitePool {
    SqlitePool::connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .expect("raw connection")
}

#[tokio::test]
async fn keeps_only_the_latest_session() {
    let (_dir, store) = fresh().await;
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
}

#[tokio::test]
async fn settings_read_default_until_saved_and_survive_sign_out() {
    let (_dir, store) = fresh().await;
    assert_eq!(
        store.settings::<Settings>().await.expect("read"),
        Settings::default()
    );

    store.save_settings(&dark()).await.expect("save settings");
    let saved = session("flx_a");
    store.save_session(&saved).await.expect("save session");
    store
        .forget_session(&saved.instance, &saved.token)
        .await
        .expect("forget session");
    assert_eq!(store.settings::<Settings>().await.expect("read"), dark());
}

#[tokio::test]
async fn what_was_saved_is_there_after_a_restart_exactly_as_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("lemon.db");
    {
        let store = Store::open_at(&path).await.expect("open");
        store.save_session(&session("flx_a")).await.expect("save");
        store.save_settings(&dark()).await.expect("save");
    }

    let store = Store::open_at(&path).await.expect("reopen");
    assert_eq!(store.session().await.expect("read"), Some(session("flx_a")));
    assert_eq!(store.settings::<Settings>().await.expect("read"), dark());
    let data: String = sqlx::query_scalar("SELECT data FROM settings WHERE id = 1")
        .fetch_one(&raw(&path).await)
        .await
        .expect("raw settings");
    assert_eq!(data, r#"{"theme":"dark","user_id":"7"}"#);
}

#[tokio::test]
async fn a_database_from_before_settings_existed_keeps_its_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("lemon.db");
    let first = dir.path().join("first");
    std::fs::create_dir(&first).expect("migrations dir");
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    std::fs::copy(
        migrations.join("20261202120000_session.sql"),
        first.join("20261202120000_session.sql"),
    )
    .expect("copy the first migration");
    {
        let old = SqlitePool::connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .expect("old database");
        sqlx::migrate::Migrator::new(first.as_path())
            .await
            .expect("first migration")
            .run(&old)
            .await
            .expect("apply the first migration");
        sqlx::query("INSERT INTO session (id, instance, token) VALUES (1, ?, ?)")
            .bind("https://chat.example")
            .bind("flx_old")
            .execute(&old)
            .await
            .expect("old session");
        old.close().await;
    }

    let store = Store::open_at(&path).await.expect("migrate");
    assert_eq!(
        store.session().await.expect("read"),
        Some(session("flx_old"))
    );
    assert_eq!(
        store.settings::<Settings>().await.expect("read"),
        Settings::default()
    );
    store.save_settings(&dark()).await.expect("save settings");
    assert_eq!(store.settings::<Settings>().await.expect("read"), dark());
}

#[tokio::test]
async fn settings_that_do_not_parse_are_an_error_not_a_reset() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("lemon.db");
    let store = Store::open_at(&path).await.expect("open");
    sqlx::query("INSERT INTO settings (id, data) VALUES (1, ?)")
        .bind(r#"{"theme":7}"#)
        .execute(&raw(&path).await)
        .await
        .expect("write settings of the wrong shape");

    assert!(store.settings::<Settings>().await.is_err());
}
