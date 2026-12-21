use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;

use fluxer_model::ChannelKind;

const VOICE_CHANNEL: &[u8] = include_bytes!("voice_channel.svg");

pub fn channel_icon(kind: ChannelKind) -> Icon {
    let name = match kind {
        ChannelKind::Voice => return Icon::empty().data(VOICE_CHANNEL),
        ChannelKind::Announcement => IconName::Megaphone,
        ChannelKind::Forum => IconName::MessagesSquare,
        ChannelKind::Media => IconName::Image,
        ChannelKind::Link => IconName::Link,
        ChannelKind::Category => IconName::Folder,
        ChannelKind::DirectMessage => IconName::MessageCircle,
        ChannelKind::Text | ChannelKind::Other(_) => IconName::Hash,
    };
    Icon::new(name)
}
