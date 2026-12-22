use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context as _, bail};
use futures::StreamExt as _;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::task::JoinHandle;
use zbus::{Connection, OwnedObjectPath, Variant};

use super::cast::Cast;
use super::target::{CaptureSource, CaptureSources, CaptureTarget};

const IPC_TIMEOUT: Duration = Duration::from_secs(1);
const START_TIMEOUT: Duration = Duration::from_secs(3);
const CURSOR_EMBEDDED: u32 = 1;

// niri keeps casting until it is told to stop, even once we are gone.
static OPEN: Mutex<Vec<CastSessionProxy<'static>>> = Mutex::new(Vec::new());

#[derive(Deserialize)]
enum Reply<T> {
    Ok(T),
    Err(String),
}

#[derive(Deserialize)]
enum Windows {
    Windows(Vec<Window>),
}

#[derive(Deserialize)]
pub struct Window {
    pub id: u64,
    pub title: Option<String>,
    pub app_id: Option<String>,
    pub pid: Option<u32>,
}

#[derive(Deserialize)]
enum Outputs {
    Outputs(HashMap<String, Output>),
}

#[derive(Deserialize)]
struct Output {
    name: String,
    make: String,
    model: String,
    logical: Option<Logical>,
}

#[derive(Deserialize)]
struct Logical {
    x: i32,
    y: i32,
}

pub fn windows() -> anyhow::Result<Vec<Window>> {
    let Windows::Windows(windows) = request("Windows")?;
    Ok(windows)
}

pub fn sources() -> anyhow::Result<CaptureSources> {
    let Outputs::Outputs(outputs) = request("Outputs")?;
    let own = std::process::id();
    let windows = windows()?
        .into_iter()
        .filter(|window| window.pid != Some(own))
        .map(|window| {
            let detail = window.app_id.unwrap_or_default();
            CaptureSource {
                target: CaptureTarget::Window(window.id),
                name: window
                    .title
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| detail.clone()),
                detail,
            }
        })
        .collect();
    let mut screens: Vec<_> = outputs
        .into_values()
        .filter_map(|output| {
            let logical = output.logical?;
            Some((
                (logical.x, logical.y),
                CaptureSource {
                    name: format!("{} {}", output.make, output.model),
                    detail: output.name.clone(),
                    target: CaptureTarget::Screen(output.name),
                },
            ))
        })
        .collect();
    screens.sort_unstable_by_key(|(position, _)| *position);
    Ok(CaptureSources {
        windows,
        screens: screens.into_iter().map(|(_, screen)| screen).collect(),
    })
}

fn request<T: DeserializeOwned>(name: &str) -> anyhow::Result<T> {
    let path = std::env::var_os("NIRI_SOCKET").context("niri isn't running")?;
    let mut socket = UnixStream::connect(path)?;
    socket.set_read_timeout(Some(IPC_TIMEOUT))?;
    socket.set_write_timeout(Some(IPC_TIMEOUT))?;
    socket.write_all(format!("\"{name}\"\n").as_bytes())?;
    let mut line = String::new();
    BufReader::new(socket).read_line(&mut line)?;
    match serde_json::from_str(&line)? {
        Reply::Ok(value) => Ok(value),
        Reply::Err(error) => bail!("niri refused {name}: {error}"),
    }
}

#[zbus::proxy(
    interface = "org.gnome.Mutter.ScreenCast",
    default_service = "org.gnome.Mutter.ScreenCast",
    default_path = "/org/gnome/Mutter/ScreenCast"
)]
trait ScreenCast {
    fn create_session(
        &self,
        properties: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
}

#[zbus::proxy(
    interface = "org.gnome.Mutter.ScreenCast.Session",
    default_service = "org.gnome.Mutter.ScreenCast"
)]
trait CastSession {
    fn start(&self) -> zbus::Result<()>;
    fn stop(&self) -> zbus::Result<()>;
    fn record_window(
        &self,
        properties: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
    fn record_monitor(
        &self,
        connector: &str,
        properties: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
    #[zbus(signal)]
    fn closed(&self) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.gnome.Mutter.ScreenCast.Stream",
    default_service = "org.gnome.Mutter.ScreenCast"
)]
trait CastStream {
    #[zbus(signal)]
    fn pipe_wire_stream_added(&self, node_id: u32) -> zbus::Result<()>;
}

struct Session {
    proxy: CastSessionProxy<'static>,
    watcher: Option<JoinHandle<()>>,
    runtime: tokio::runtime::Handle,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            watcher.abort();
        }
        let proxy = self.proxy.clone();
        forget(&proxy);
        self.runtime.spawn(async move {
            proxy.stop().await.ok();
        });
    }
}

fn forget(proxy: &CastSessionProxy<'static>) {
    if let Ok(mut open) = OPEN.lock() {
        open.retain(|other| other.inner().path() != proxy.inner().path());
    }
}

pub async fn end_all() {
    let open = OPEN.lock().map(|mut open| std::mem::take(&mut *open));
    futures::future::join_all(open.iter().flatten().map(CastSessionProxy::stop)).await;
}

pub async fn open(
    target: &CaptureTarget,
    closed: impl FnOnce() + Send + 'static,
) -> anyhow::Result<Cast> {
    let connection = Connection::session().await?;
    let path = ScreenCastProxy::new(&connection)
        .await?
        .create_session(HashMap::new())
        .await?;
    let proxy = CastSessionProxy::new(&connection, path).await?;
    if let Ok(mut open) = OPEN.lock() {
        open.push(proxy.clone());
    }
    let mut ended = proxy.receive_closed().await?;
    let mut session = Session {
        proxy: proxy.clone(),
        watcher: None,
        runtime: tokio::runtime::Handle::current(),
    };
    let mut properties = HashMap::from([("cursor-mode", Variant::from(CURSOR_EMBEDDED))]);
    let stream = match target {
        CaptureTarget::Window(id) => {
            properties.insert("window-id", Variant::from(*id));
            proxy.record_window(properties).await?
        }
        CaptureTarget::Screen(name) => proxy.record_monitor(name, properties).await?,
        CaptureTarget::Ask => bail!("nothing was picked"),
    };
    let stream = CastStreamProxy::new(&connection, stream).await?;
    let mut added = stream.receive_pipe_wire_stream_added().await?;
    proxy.start().await?;
    let node = tokio::time::timeout(START_TIMEOUT, added.next())
        .await
        .context("niri didn't start the cast")?
        .context("niri ended the cast")?
        .args()?
        .node_id;
    session.watcher = Some(tokio::spawn(async move {
        if ended.next().await.is_some() {
            closed();
        }
    }));
    Ok(Cast {
        remote: None,
        node,
        session: Box::new(session),
    })
}
