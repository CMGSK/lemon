use std::path::Path;

use serde::Deserialize;

use super::Owners;
use crate::capture::ipc;

#[derive(Deserialize)]
struct Reply {
    ok: Vec<Window>,
}

#[derive(Deserialize)]
struct Window {
    id: String,
    pid: i64,
}

pub fn owners(socket: &Path) -> anyhow::Result<Owners> {
    parse(&ipc::ask_line(socket, r#"{"cmd":"windows"}"#)?)
}

fn parse(reply: &str) -> anyhow::Result<Owners> {
    let reply: Reply = serde_json::from_str(reply)?;
    Ok(reply
        .ok
        .into_iter()
        .filter_map(|window| Some((window.id, window.pid.try_into().ok()?)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_without_a_known_process_are_left_out() {
        let owners =
            parse(r#"{"ok":[{"id":"f19f","pid":42,"title":"a"},{"id":"98fa","pid":-1}]}"#).unwrap();

        assert_eq!(owners, Owners::from([("f19f".into(), 42)]));
    }
}
