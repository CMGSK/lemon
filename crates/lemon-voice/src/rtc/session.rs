//! Signaling state that survives a socket resume, but not a fresh ICE session.
use livekit_protocol as proto;
use proto::leave_request::Action;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Session {
    pub sid: String,
    pub token: String,
    pub offer: Option<proto::SessionDescription>,
    pub answer: Option<proto::SessionDescription>,
    pub exceptions: HashSet<String>,
    pub disabled: HashSet<String>,
}

impl Session {
    pub fn joined(join: &proto::JoinResponse, token: String) -> Self {
        Self {
            sid: join
                .participant
                .as_ref()
                .map(|p| p.sid.clone())
                .unwrap_or_default(),
            token,
            ..Default::default()
        }
    }

    pub fn refresh(&mut self, token: String) {
        if !token.is_empty() {
            self.token = token;
        }
    }

    pub fn sync(
        &self,
        auto: bool,
        publish_tracks: Vec<proto::TrackPublishedResponse>,
    ) -> proto::SyncState {
        proto::SyncState {
            offer: self.offer.clone(),
            answer: self.answer.clone(),
            subscription: Some(proto::UpdateSubscription {
                subscribe: !auto,
                track_sids: self.exceptions.iter().cloned().collect(),
                ..Default::default()
            }),
            track_sids_disabled: self.disabled.iter().cloned().collect(),
            publish_tracks,
            ..Default::default()
        }
    }
}

pub(super) fn leave_action(leave: &proto::LeaveRequest) -> Action {
    Action::try_from(leave.action).unwrap_or(Action::Disconnect)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_server_instructions_retry() {
        for action in [Action::Disconnect, Action::Resume, Action::Reconnect] {
            let leave = proto::LeaveRequest {
                action: action as i32,
                can_reconnect: true,
                ..Default::default()
            };
            assert_eq!(leave_action(&leave), action);
        }
        assert_eq!(
            leave_action(&proto::LeaveRequest {
                action: 99,
                ..Default::default()
            }),
            Action::Disconnect
        );
    }
    #[test]
    fn resume_keeps_rotated_token_and_desired_subscriptions() {
        let mut session = Session::joined(&Default::default(), "old".into());
        session.refresh("new".into());
        session.refresh(String::new());
        session.exceptions.insert("video".into());
        session.disabled.insert("video".into());
        let sync = session.sync(false, vec![]);
        assert_eq!(sync.track_sids_disabled, ["video"]);
        let subscription = sync.subscription.unwrap();
        assert!(subscription.subscribe);
        assert_eq!(subscription.track_sids, ["video"]);
        assert_eq!(session.token, "new");
    }
}
