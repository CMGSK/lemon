//! Recovery decisions are independent of sockets, timers and the room driver.
use super::{Terminated, leave_action, proto};
use proto::leave_request::Action;
use std::time::Duration;

#[derive(Default)]
pub(super) struct ReconnectPolicy {
    failed_restorations: u32,
}

impl ReconnectPolicy {
    pub(super) fn leave(&self, leave: &proto::LeaveRequest, restoring: bool) -> Action {
        match leave_action(leave) {
            // A partially restored peer may have an unanswered offer.
            Action::Resume if restoring => Action::Reconnect,
            action => action,
        }
    }

    pub(super) fn terminal(error: &anyhow::Error) -> bool {
        error.is::<Terminated>()
    }

    pub(super) fn restored(&mut self) {
        self.failed_restorations = 0;
    }

    /// A failed restoration consumes a separate budget from dial failures.
    pub(super) fn rejoin(&mut self, restoring: bool) -> Option<impl Iterator<Item = Duration>> {
        self.failed_restorations += u32::from(restoring);
        let failures = self.failed_restorations;
        (failures < 3).then(|| {
            (0..8).map(move |attempt| {
                Duration::from_millis(250 * (1u64 << (attempt + failures).min(4)))
            })
        })
    }
}

#[test]
fn retry_budgets_are_bounded_and_reset_after_restoration() {
    let mut policy = ReconnectPolicy::default();
    let delays = policy
        .rejoin(false)
        .unwrap()
        .map(|d| d.as_millis())
        .collect::<Vec<_>>();
    assert_eq!(delays, [250, 500, 1000, 2000, 4000, 4000, 4000, 4000]);
    assert_eq!(
        policy.rejoin(true).unwrap().next(),
        Some(Duration::from_millis(500))
    );
    assert!(policy.rejoin(true).is_some());
    assert!(policy.rejoin(true).is_none());
    policy.restored();
    assert_eq!(
        policy.rejoin(false).unwrap().next(),
        Some(Duration::from_millis(250))
    );
}

#[test]
fn incomplete_sessions_must_rejoin_instead_of_resuming() {
    let policy = ReconnectPolicy::default();
    let leave = proto::LeaveRequest {
        action: Action::Resume as i32,
        ..Default::default()
    };
    assert_eq!(policy.leave(&leave, false), Action::Resume);
    assert_eq!(policy.leave(&leave, true), Action::Reconnect);
}
