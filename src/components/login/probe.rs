//! Whether the chosen server answers, checked as soon as it's picked so
//! the form can say so, and show the server as itself, before anyone types
//! a password.

use std::time::Duration;

use gpui_kit::SharedString;

use fluxer_client::Client;

use fluxer_model::Identity;

pub(super) enum Probe {
    Checking,
    /// It answered, and this client is ready to sign in through.
    Online {
        client: Client,
        latency: Duration,
    },
    Unreachable,
}

/// How the server's status dot reads.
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

    /// The client the check connected, to sign in through without
    /// connecting again.
    pub(super) fn client(&self) -> Option<Client> {
        match self {
            Self::Online { client, .. } => Some(client.clone()),
            _ => None,
        }
    }

    /// The server's own name and icon, once it has answered with them.
    pub(super) fn identity(&self) -> Option<&Identity> {
        match self {
            Self::Online { client, .. } => Some(client.identity()),
            _ => None,
        }
    }
}
