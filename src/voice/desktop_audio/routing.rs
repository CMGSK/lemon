//! Picks the PipeWire links that carry other apps' audio into the share, never
//! lemon's own, so viewers don't hear the call echoed back.

use std::collections::{HashMap, HashSet};

pub type Props = HashMap<String, String>;

const PLAYBACK_STREAM: &str = "Stream/Output/Audio";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Link {
    pub output_node: u32,
    pub output_port: u32,
    pub input_node: u32,
    pub input_port: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub node: u32,
    pub output: bool,
    /// The `audio.channel`, such as `FL`, or empty when the port has none.
    pub channel: String,
}

#[derive(Default)]
pub struct Graph {
    nodes: HashMap<u32, Props>,
    ports: HashMap<u32, Port>,
}

impl Graph {
    pub fn add_node(&mut self, id: u32, props: Props) {
        self.nodes.insert(id, props);
    }

    /// Monitor ports copy a sink's output, so they never feed the share.
    pub fn add_port(&mut self, id: u32, props: &Props) {
        let get = |key: &str| props.get(key).map(String::as_str);
        let Some(node) = get("node.id").and_then(|node| node.parse().ok()) else {
            return;
        };
        if get("port.monitor") == Some("true") {
            return;
        }
        let output = match get("port.direction") {
            Some("out") => true,
            Some("in") => false,
            _ => return,
        };
        let channel = get("audio.channel")
            .unwrap_or_default()
            .to_ascii_uppercase();
        self.ports.insert(
            id,
            Port {
                node,
                output,
                channel,
            },
        );
    }

    pub fn remove(&mut self, id: u32) {
        self.nodes.remove(&id);
        self.ports.remove(&id);
    }

    /// Links every playback stream not owned by `own_pid` into the left and
    /// right inputs of the node named `capture`.
    pub fn links(&self, capture: &str, own_pid: u32) -> HashSet<Link> {
        let Some((&capture_id, _)) = self
            .nodes
            .iter()
            .find(|(_, props)| props.get("node.name").is_some_and(|name| name == capture))
        else {
            return HashSet::new();
        };
        let Some((left_in, right_in)) = self.stereo_ports(capture_id, false) else {
            return HashSet::new();
        };
        self.nodes
            .iter()
            .filter(|(_, props)| {
                props.get("media.class").map(String::as_str) == Some(PLAYBACK_STREAM)
            })
            .filter(|(_, props)| process_id(props) != Some(own_pid))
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
    /// lowest ids, else one mono port for both.
    fn stereo_ports(&self, node: u32, output: bool) -> Option<(u32, u32)> {
        let mut ports: Vec<(u32, &str)> = self
            .ports
            .iter()
            .filter(|(_, port)| port.node == node && port.output == output)
            .map(|(&id, port)| (id, port.channel.as_str()))
            .collect();
        ports.sort_unstable();
        let named = |channel: &str| ports.iter().find(|(_, c)| *c == channel).map(|(id, _)| *id);
        match (named("FL"), named("FR"), ports.as_slice()) {
            (Some(left), Some(right), _) => Some((left, right)),
            (_, _, [(left, _), (right, _), ..]) => Some((*left, *right)),
            (_, _, [(mono, _)]) => Some((*mono, *mono)),
            _ => None,
        }
    }
}

fn process_id(node: &Props) -> Option<u32> {
    node.get("application.process.id")?.parse().ok()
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
