use std::io::Read as _;
use std::path::Path;

use serde::Deserialize;

use super::Owners;
use crate::capture::ipc;

const MAGIC: &[u8] = b"i3-ipc";
const GET_TREE: u32 = 4;

#[derive(Deserialize)]
struct Node {
    #[serde(rename = "foreign_toplevel_identifier")]
    id: Option<String>,
    pid: Option<u32>,
    #[serde(default)]
    nodes: Vec<Self>,
    #[serde(default)]
    floating_nodes: Vec<Self>,
}

pub fn owners(socket: &Path) -> anyhow::Result<Owners> {
    let request = [MAGIC, &0_u32.to_ne_bytes(), &GET_TREE.to_ne_bytes()].concat();
    let mut stream = ipc::send(socket, &request)?;
    let mut header = [0; 14];
    stream.read_exact(&mut header)?;
    let length = u32::from_ne_bytes([header[6], header[7], header[8], header[9]]);
    let mut tree = Vec::new();
    stream.take(length.into()).read_to_end(&mut tree)?;
    let mut owners = Owners::new();
    collect(serde_json::from_slice(&tree)?, &mut owners);
    Ok(owners)
}

fn collect(node: Node, owners: &mut Owners) {
    if let (Some(id), Some(pid)) = (node.id, node.pid) {
        owners.insert(id, pid);
    }
    for child in node.nodes.into_iter().chain(node.floating_nodes) {
        collect(child, owners);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiled_and_floating_windows_are_found_at_any_depth() {
        let tree = r#"{"nodes":[{"nodes":[
            {"foreign_toplevel_identifier":"e7f5","pid":42,"nodes":[]}],
            "floating_nodes":[{"foreign_toplevel_identifier":"68d7","pid":43}]}]}"#;
        let mut owners = Owners::new();

        collect(serde_json::from_str(tree).unwrap(), &mut owners);

        assert_eq!(
            owners,
            Owners::from([("e7f5".into(), 42), ("68d7".into(), 43)])
        );
    }
}
