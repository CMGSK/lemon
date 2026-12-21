use std::time::Duration;

use gpui_kit::SharedString;

use fluxer_client::Client;

use fluxer_model::Identity;

pub(super) enum Probe {
    Checking,
    Online { client: Client, latency: Duration },
    Unreachable,
}

#[derive(Debug, PartialEq)]
pub(super) enum Signal {
    Waiting,
    Up,
    Down,
}

impl Probe {
    pub(super) fn signal(&self) -> Signal {
        match self {
            Self::Checking => Signal::Waiting,
            Self::Online { .. } => Signal::Up,
            Self::Unreachable => Signal::Down,
        }
    }

    pub(super) fn label(&self) -> SharedString {
        match self {
            Self::Checking => "checking…".into(),
            Self::Online { latency, .. } => format!("{} ms", latency.as_millis()).into(),
            Self::Unreachable => "not answering".into(),
        }
    }

    pub(super) fn client(&self) -> Option<Client> {
        match self {
            Self::Online { client, .. } => Some(client.clone()),
            _ => None,
        }
    }

    pub(super) fn identity(&self) -> Option<&Identity> {
        match self {
            Self::Online { client, .. } => Some(client.identity()),
            _ => None,
        }
    }
}
