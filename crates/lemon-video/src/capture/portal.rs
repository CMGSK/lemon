use std::os::fd::OwnedFd;
use std::sync::Arc;

use ashpd::desktop::screencast::{
    CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType,
    StartCastOptions,
};
use ashpd::desktop::{CreateSessionOptions, PersistMode, ResponseError, Session};
use futures::StreamExt as _;
use tokio::task::JoinHandle;

pub struct Cast {
    pub remote: OwnedFd,
    pub node: u32,
    _session: CastSession,
}

struct CastSession {
    session: Arc<Session<Screencast>>,
    watcher: JoinHandle<()>,
    runtime: tokio::runtime::Handle,
}

impl Drop for CastSession {
    fn drop(&mut self) {
        self.watcher.abort();
        // Otherwise the compositor keeps casting until we leave the session bus.
        let session = self.session.clone();
        self.runtime.spawn(async move {
            if let Err(error) = session.close().await {
                eprintln!("voice: could not end the screen cast: {error}");
            }
        });
    }
}

pub async fn ask(closed: impl FnOnce() + Send + 'static) -> ashpd::Result<Option<Cast>> {
    let portal = Screencast::new().await?;
    let session = Arc::new(
        portal
            .create_session(CreateSessionOptions::default())
            .await?,
    );
    let watcher = tokio::spawn({
        let session = session.clone();
        async move {
            if let Ok(mut signal) = session.receive_closed().await
                && signal.next().await.is_some()
            {
                closed();
            }
        }
    });
    let guard = CastSession {
        session: session.clone(),
        watcher,
        runtime: tokio::runtime::Handle::current(),
    };
    let cursor = portal
        .available_cursor_modes()
        .await
        .unwrap_or_default()
        .contains(CursorMode::Embedded)
        .then_some(CursorMode::Embedded);
    let sources = portal.available_source_types().await.unwrap_or_default()
        & (SourceType::Monitor | SourceType::Window);
    let options = SelectSourcesOptions::default()
        .set_cursor_mode(cursor)
        .set_sources((!sources.is_empty()).then_some(sources))
        .set_multiple(false)
        .set_persist_mode(PersistMode::DoNot);
    let picked = async {
        portal.select_sources(&session, options).await?.response()?;
        let streams = portal
            .start(&session, None, StartCastOptions::default())
            .await?
            .response()?;
        let node = streams
            .streams()
            .first()
            .ok_or(ashpd::Error::NoResponse)?
            .pipe_wire_node_id();
        let remote = portal
            .open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default())
            .await?;
        Ok((remote, node))
    };
    match picked.await {
        Ok((remote, node)) => Ok(Some(Cast {
            remote,
            node,
            _session: guard,
        })),
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => Ok(None),
        Err(error) => Err(error),
    }
}
