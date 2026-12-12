//! Picks the PipeWire links that carry other apps' audio into the share, never
//! lemon's own, so viewers don't hear the call echoed back.

use std::collections::{HashMap, HashSet};

#[cfg(test)]
pub type Props = HashMap<String, String>;

pub(super) const PLAYBACK_STREAM: &str = "Stream/Output/Audio";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Link {
    pub output_node: u32,
    pub output_port: u32,
    pub input_node: u32,
    pub input_port: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Fl,
    Fr,
    Other,
}

impl Channel {
    fn from_str(value: Option<&str>) -> Self {
        match value {
            Some(v) if v.eq_ignore_ascii_case("FL") => Self::Fl,
            Some(v) if v.eq_ignore_ascii_case("FR") => Self::Fr,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    pub name: Option<String>,
    pub is_playback: bool,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PortEntry {
    id: u32,
    output: bool,
    channel: Channel,
}

#[derive(Default)]
pub struct Graph {
    nodes: HashMap<u32, NodeInfo>,
    /// Ports indexed by owning `node_id` so `stereo_ports` is O(ports_of_node)
    /// (~2 entries) instead of scanning every port in the PipeWire graph.
    ports_by_node: HashMap<u32, Vec<PortEntry>>,
    /// Reverse index (`port_id -> node_id`) for O(1) port removal.
    port_to_node: HashMap<u32, u32>,
}

impl Graph {
    /// Stores only the 3 fields needed for routing instead of cloning a whole
    /// PipeWire property dictionary.
    pub fn add_node_fields(
        &mut self,
        id: u32,
        name: Option<&str>,
        media_class: Option<&str>,
        pid: Option<&str>,
    ) {
        self.nodes.insert(
            id,
            NodeInfo {
                name: name.map(str::to_owned),
                is_playback: media_class == Some(PLAYBACK_STREAM),
                pid: pid.and_then(|p| p.parse().ok()),
            },
        );
    }

    /// Monitor ports copy a sink's output, so they never feed the share.
    pub fn add_port_fields(
        &mut self,
        id: u32,
        node_id: Option<&str>,
        monitor: Option<&str>,
        direction: Option<&str>,
        channel: Option<&str>,
    ) {
        let Some(node) = node_id.and_then(|node| node.parse().ok()) else {
            return;
        };
        if monitor == Some("true") {
            return;
        }
        let output = match direction {
            Some("out") => true,
            Some("in") => false,
            _ => return,
        };
        if let Some(prev_node) = self.port_to_node.insert(id, node)
            && prev_node != node
            && let Some(prev_ports) = self.ports_by_node.get_mut(&prev_node)
        {
            prev_ports.retain(|p| p.id != id);
        }
        let entry = PortEntry {
            id,
            output,
            channel: Channel::from_str(channel),
        };
        let list = self.ports_by_node.entry(node).or_default();
        if let Some(existing) = list.iter_mut().find(|p| p.id == id) {
            *existing = entry;
        } else {
            // Keep per-node port list sorted by port id so `stereo_ports`
            // never allocates or sorts.
            let pos = list
                .binary_search_by_key(&id, |p| p.id)
                .unwrap_or_else(|pos| pos);
            list.insert(pos, entry);
        }
    }

    #[cfg(test)]
    pub fn add_node(&mut self, id: u32, props: Props) {
        self.add_node_fields(
            id,
            props.get("node.name").map(String::as_str),
            props.get("media.class").map(String::as_str),
            props.get("application.process.id").map(String::as_str),
        );
    }

    #[cfg(test)]
    pub fn add_port(&mut self, id: u32, props: &Props) {
        let get = |key: &str| props.get(key).map(String::as_str);
        self.add_port_fields(
            id,
            get("node.id"),
            get("port.monitor"),
            get("port.direction"),
            get("audio.channel"),
        );
    }

    pub fn remove(&mut self, id: u32) {
        self.nodes.remove(&id);
        if let Some(ports) = self.ports_by_node.remove(&id) {
            for port in ports {
                self.port_to_node.remove(&port.id);
            }
        }
        if let Some(node) = self.port_to_node.remove(&id)
            && let Some(ports) = self.ports_by_node.get_mut(&node)
        {
            ports.retain(|p| p.id != id);
            if ports.is_empty() {
                self.ports_by_node.remove(&node);
            }
        }
    }

    /// Links every playback stream not owned by `own_pid` into the left and
    /// right inputs of the node named `capture`.
    pub fn links(&self, capture: &str, own_pid: u32) -> HashSet<Link> {
        let Some((&capture_id, _)) = self
            .nodes
            .iter()
            .find(|(_, info)| info.name.as_deref() == Some(capture))
        else {
            return HashSet::new();
        };
        let Some((left_in, right_in)) = self.stereo_ports(capture_id, false) else {
            return HashSet::new();
        };
        self.nodes
            .iter()
            .filter(|(_, info)| info.is_playback && info.pid != Some(own_pid))
            .filter_map(|(&node, _)| Some((node, self.stereo_ports(node, true)?)))
            .flat_map(|(node, (left, right))| {
                [(left, left_in), (right, right_in)].map(|(output_port, input_port)| Link {
                    output_node: node,
                    output_port,
                    input_node: capture_id,
                    input_port,
                })
            })
            .collect()
    }

    /// The left and right ports of a node: by channel name, else the two
    /// lowest ids, else one mono port for both. Zero allocations.
    fn stereo_ports(&self, node: u32, output: bool) -> Option<(u32, u32)> {
        let ports = self.ports_by_node.get(&node)?;
        let mut fl = None;
        let mut fr = None;
        let mut first = None;
        let mut second = None;
        for port in ports {
            if port.output != output {
                continue;
            }
            if first.is_none() {
                first = Some(port.id);
            } else if second.is_none() {
                second = Some(port.id);
            }
            match port.channel {
                Channel::Fl if fl.is_none() => fl = Some(port.id),
                Channel::Fr if fr.is_none() => fr = Some(port.id),
                _ => {}
            }
        }
        match (fl, fr, first, second) {
            (Some(left), Some(right), _, _) => Some((left, right)),
            (_, _, Some(left), Some(right)) => Some((left, right)),
            (_, _, Some(mono), None) => Some((mono, mono)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPTURE: &str = "lemon-screen-audio";
    const ME: u32 = 100;

    fn props(pairs: &[(&str, &str)]) -> Props {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn port(graph: &mut Graph, id: u32, node: u32, direction: &str, channel: &str) {
        let node = node.to_string();
        graph.add_port(
            id,
            &props(&[
                ("node.id", &node),
                ("port.direction", direction),
                ("audio.channel", channel),
            ]),
        );
    }

    /// The capture is node 1 with inputs 10 (FL) and 11 (FR).
    fn graph() -> Graph {
        let mut graph = Graph::default();
        graph.add_node(
            1,
            props(&[
                ("node.name", CAPTURE),
                ("media.class", "Stream/Input/Audio"),
            ]),
        );
        port(&mut graph, 10, 1, "in", "FL");
        port(&mut graph, 11, 1, "in", "FR");
        graph
    }

    fn playback(graph: &mut Graph, node: u32, pid: u32) {
        let pid = pid.to_string();
        graph.add_node(
            node,
            props(&[
                ("media.class", PLAYBACK_STREAM),
                ("application.process.id", &pid),
            ]),
        );
    }

    fn link(output_node: u32, output_port: u32, input_port: u32) -> Link {
        Link {
            output_node,
            output_port,
            input_node: 1,
            input_port,
        }
    }

    #[test]
    fn stereo_apps_feed_both_channels() {
        let mut graph = graph();
        playback(&mut graph, 2, 7);
        port(&mut graph, 21, 2, "out", "FR");
        port(&mut graph, 20, 2, "out", "FL");
        assert_eq!(
            graph.links(CAPTURE, ME),
            HashSet::from([link(2, 20, 10), link(2, 21, 11)])
        );
    }

    #[test]
    fn mono_apps_feed_both_channels() {
        let mut graph = graph();
        playback(&mut graph, 2, 7);
        port(&mut graph, 20, 2, "out", "MONO");
        assert_eq!(
            graph.links(CAPTURE, ME),
            HashSet::from([link(2, 20, 10), link(2, 20, 11)])
        );
    }

    #[test]
    fn unnamed_channels_pair_by_id() {
        let mut graph = graph();
        playback(&mut graph, 2, 7);
        port(&mut graph, 22, 2, "out", "AUX1");
        port(&mut graph, 21, 2, "out", "AUX0");
        port(&mut graph, 23, 2, "out", "AUX2");
        assert_eq!(
            graph.links(CAPTURE, ME),
            HashSet::from([link(2, 21, 10), link(2, 22, 11)])
        );
    }

    #[test]
    fn our_own_playback_stays_out() {
        let mut graph = graph();
        playback(&mut graph, 2, ME);
        port(&mut graph, 20, 2, "out", "FL");
        port(&mut graph, 21, 2, "out", "FR");
        assert!(graph.links(CAPTURE, ME).is_empty());
    }

    #[test]
    fn only_playback_streams_are_captured() {
        let mut graph = graph();
        graph.add_node(2, props(&[("media.class", "Stream/Input/Audio")]));
        port(&mut graph, 20, 2, "out", "FL");
        graph.add_node(3, props(&[("media.class", "Audio/Sink")]));
        graph.add_port(
            30,
            &props(&[
                ("node.id", "3"),
                ("port.direction", "out"),
                ("port.monitor", "true"),
            ]),
        );
        assert!(graph.links(CAPTURE, ME).is_empty());
    }

    #[test]
    fn removed_apps_lose_their_links() {
        let mut graph = graph();
        playback(&mut graph, 2, 7);
        port(&mut graph, 20, 2, "out", "MONO");
        graph.remove(2);
        assert!(graph.links(CAPTURE, ME).is_empty());
    }

    #[test]
    fn nothing_links_before_the_capture_appears() {
        let mut graph = Graph::default();
        playback(&mut graph, 2, 7);
        port(&mut graph, 20, 2, "out", "MONO");
        assert!(graph.links(CAPTURE, ME).is_empty());
    }
}
