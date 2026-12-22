use crate::chat::timeline::{Delivery, Timeline};
use fluxer_model::MessageId;
use lemon_state::Nonce;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum RowKey {
    Sent(MessageId),
    Pending(Nonce),
}

impl RowKey {
    pub(super) fn of(delivery: &Delivery) -> Self {
        match delivery {
            Delivery::Sent(id) => Self::Sent(*id),
            Delivery::Sending(nonce) | Delivery::Failed { nonce, .. } => {
                Self::Pending(nonce.clone())
            }
        }
    }

    pub(super) fn index(&self, timeline: &Timeline) -> Option<usize> {
        match self {
            Self::Sent(id) => timeline.index_of(id),
            Self::Pending(nonce) => (0..timeline.len())
                .rev()
                .map_while(|index| Some((index, timeline.get(index)?.delivery.nonce()?)))
                .find_map(|(index, own)| (own == nonce).then_some(index)),
        }
    }
}
