use anyhow::Context as _;
use x11rb::connection::Connection as _;
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

pub struct XWindow {
    pub class: String,
    pub title: Option<String>,
    pub process: u32,
}

pub fn windows() -> anyhow::Result<Vec<XWindow>> {
    let (connection, screen) = x11rb::connect(None)?;
    let root = connection.setup().roots[screen].root;
    let title = connection.intern_atom(false, b"_NET_WM_NAME")?.reply()?;
    let children = connection.query_tree(root)?.reply()?.children;
    Ok(children
        .into_iter()
        .filter_map(|window| describe(&connection, window, title.atom).ok())
        .collect())
}

fn describe(connection: &RustConnection, window: u32, title: Atom) -> anyhow::Result<XWindow> {
    let class = text(connection, window, AtomEnum::WM_CLASS.into())?;
    let class = class.trim_end_matches('\0').rsplit('\0').next();
    let class = class
        .filter(|class| !class.is_empty())
        .context("no class")?;
    let owner = ClientIdSpec {
        client: window,
        mask: ClientIdMask::LOCAL_CLIENT_PID,
    };
    let ids = connection.res_query_client_ids(&[owner])?.reply()?.ids;
    let process = ids.iter().find_map(|id| id.value.first());
    let title = text(connection, window, title)
        .ok()
        .filter(|title| !title.is_empty())
        .or_else(|| text(connection, window, AtomEnum::WM_NAME.into()).ok());
    Ok(XWindow {
        class: class.to_owned(),
        title,
        process: *process.context("no process")?,
    })
}

fn text(connection: &RustConnection, window: u32, property: Atom) -> anyhow::Result<String> {
    let value = connection
        .get_property(false, window, property, AtomEnum::ANY, 0, 1024)?
        .reply()?
        .value;
    Ok(String::from_utf8_lossy(&value).into_owned())
}
