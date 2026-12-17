//! Who is in a call: overlapping faces, ringed while they talk, then a count
//! of the rest.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::user_avatar::{UserAvatar, corner};
use crate::components::voice_members::VoiceMember;
use crate::design::tokens::Tokens;
use crate::voice::SpeakingState;

/// The most faces shown before counting the rest.
const FACES: usize = 5;
const SIZE: f32 = 20.;

pub fn call_faces(members: &[VoiceMember], speaking: &SpeakingState, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let faces = members.iter().take(FACES).enumerate().map(|(i, member)| {
        let lit = speaking.contains(&member.connection_id);
        div()
            .when(i > 0, |face| face.ml(px(-5.)))
            .rounded(corner(px(SIZE + 3.), cx))
            .border(px(1.5))
            .border_color(if lit { t.online } else { t.raised })
            .child(
                UserAvatar::new(member.author.name.clone(), member.author.avatar.clone())
                    .playing(lit)
                    .size(px(SIZE)),
            )
    });
    let more = members.len().saturating_sub(FACES);
    div()
        .flex()
        .items_center()
        .children(faces)
        .when(more > 0, |stack| {
            stack.child(
                div()
                    .ml(px(4.))
                    .text_size(px(11.))
                    .text_color(t.ink_faint)
                    .child(format!("+{more}")),
            )
        })
}
