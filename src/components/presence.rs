use fluxer_client::GuildMember;

/// Whether someone is around, from the status Fluxer reports for them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Online,
    Idle,
    Busy,
    Offline,
}

impl Presence {
    /// A member with no presence is offline.
    pub fn of(member: &GuildMember) -> Self {
        let status = member
            .presence
            .as_ref()
            .and_then(|presence| presence.status.as_deref());
        Self::from_status(status)
    }

    pub fn from_status(status: Option<&str>) -> Self {
        match status {
            Some("online") => Self::Online,
            Some("idle") => Self::Idle,
            Some("dnd") => Self::Busy,
            _ => Self::Offline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Idle => "Idle",
            Self::Busy => "Do Not Disturb",
            Self::Offline => "Offline",
        }
    }
}
