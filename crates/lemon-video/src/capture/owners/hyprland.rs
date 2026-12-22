use std::ffi::OsStr;
use std::io::Read as _;
use std::path::PathBuf;

use anyhow::Context as _;
use serde::Deserialize;

use super::Owners;
use crate::capture::ipc;

#[derive(Deserialize)]
struct Window {
    #[serde(rename = "stableId")]
    id: String,
    pid: i64,
}

pub fn owners(instance: &OsStr) -> anyhow::Result<Owners> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("no runtime folder")?;
    let socket = PathBuf::from(runtime)
        .join("hypr")
        .join(instance)
        .join(".socket.sock");
    let mut reply = String::new();
    ipc::send(&socket, b"j/clients")?.read_to_string(&mut reply)?;
    parse(&reply)
}

fn parse(reply: &str) -> anyhow::Result<Owners> {
    let windows: Vec<Window> = serde_json::from_str(reply)?;
    Ok(windows
        .into_iter()
        .filter_map(|window| Some((window.id, window.pid.try_into().ok()?)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_go_by_the_id_the_desktop_lists_them_with() {
        let owners = parse(
            r#"[{"address":"0x55d1","stableId":"18000001","pid":42},
                {"address":"0x55d2","stableId":"18000002","pid":-1}]"#,
        )
        .unwrap();

        assert_eq!(owners, Owners::from([("18000001".into(), 42)]));
    }
}
