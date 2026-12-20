use crate::api::GuildMember;

/// Whether someone is around, from the status Fluxer reports for them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Online,
    Mobile,
    Idle,
    Busy,
    Offline,
}

impl Presence {
    /// A member with no presence is offline.
    pub fn of(member: &GuildMember) -> Self {
        let presence = member.presence.as_ref();
        let status = presence.and_then(|presence| presence.status.as_deref());
        let mobile = presence.is_some_and(|p| p.mobile);
        Self::from_status(status, mobile)
    }

    pub fn from_status(status: Option<&str>, mobile: bool) -> Self {
        match (status, mobile) {
            (Some("online"), false) => Self::Online,
            (Some("online"), true) => Self::Mobile,
            (Some("idle"), _) => Self::Idle,
            (Some("dnd"), _) => Self::Busy,
            _ => Self::Offline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Mobile => "Online on Mobile",
            Self::Idle => "Idle",
            Self::Busy => "Do Not Disturb",
            Self::Offline => "Offline",
        }
    }
}
