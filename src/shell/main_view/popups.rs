use std::time::Duration;

use gpui_kit::*;

use super::MainView;
use super::fetch_ahead::Aim;
use crate::call::VoiceCall;
use crate::chat::delete_confirm::DeleteConfirm;
use crate::chat::{ChannelView, DeleteRequested, ImagePreview, ReactionPickRequested};
use crate::emoji::picker::{EmojiPicker, Server};
use crate::media::image_preview::ImagePreviewOverlay;
use crate::members::profile_card::ProfileCard;
use crate::members::profile_trigger::{Gesture, ProfileRequested};
use crate::stream::share_picker::{SharePicker, SourcePicked};
use fluxer_model::ReactionEmoji;
use lemon_components::overlay::Appear;
use lemon_state::Presence;
use lemon_theme::motion;

impl MainView {
    pub(super) fn open_image_preview(
        &mut self,
        _: &Entity<ChannelView>,
        image: &ImagePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let images = self.images.clone();
        self.show_overlay(window, cx, |focus, _, cx| {
            ImagePreviewOverlay::new(image.clone(), images, focus, cx)
        });
    }

    pub(super) fn pick_share(
        &mut self,
        call: &Entity<VoiceCall>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let quality = call.read(cx).share_settings().quality();
        let appear = Appear::new(motion::STANDARD, cx);
        let picker = self.show_popup(appear, window, cx, |popup, _, cx| {
            SharePicker::new(quality, popup, cx)
        });
        if let Some(picker) = picker {
            let call = call.downgrade();
            cx.subscribe(&picker, move |_, _, picked: &SourcePicked, cx| {
                call.update(cx, |call, cx| call.share(picked.0.clone(), cx))
                    .ok();
            })
            .detach();
        }
    }

    pub(super) fn confirm_delete(
        &mut self,
        chat: &Entity<ChannelView>,
        request: &DeleteRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = chat.downgrade();
        let appear = Appear::new(motion::STANDARD, cx);
        self.show_popup(appear, window, cx, |popup, _, _| {
            DeleteConfirm::new(chat, request, popup)
        });
    }

    pub(super) fn open_reaction_picker(
        &mut self,
        chat: &Entity<ChannelView>,
        request: &ReactionPickRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((beside, at)) = self.suppressed_picker.take()
            && beside == request.beside
            && at.elapsed() < Duration::from_millis(600)
        {
            return;
        }
        let server = chat
            .read(cx)
            .emotes()
            .zip(self.guild.as_ref())
            .map(|(emotes, guild)| Server {
                emotes,
                name: guild.name.clone(),
                icon: guild.icon.clone(),
            });
        let media = self.session.media().clone();
        let (chat, message) = (chat.downgrade(), request.message);
        let on_pick = Box::new(
            move |emoji: ReactionEmoji, window: &mut Window, cx: &mut App| {
                chat.update(cx, |chat, cx| match &message {
                    Some(message) => chat.react(message, emoji, true, window, cx),
                    None => chat.insert_emoji(emoji, window, cx),
                })
                .ok();
            },
        );
        let appear = Appear::new(motion::STANDARD, cx);
        if let Some(picker) = self.show_popup(appear, window, cx, |popup, window, cx| {
            EmojiPicker::new(request.beside, on_pick, popup, server, media, window, cx)
        }) {
            self.active_picker = Some((picker, request.beside));
        }
    }

    pub(super) fn open_profile<T>(
        &mut self,
        _: &Entity<T>,
        request: &ProfileRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Gesture::Pointed { entered } = request.gesture {
            return self.point(Aim::Profile(request.user.id), entered, cx);
        }
        if let Some((user_id, beside, at)) = self.suppressed_profile.take()
            && user_id == request.user.id
            && beside == request.beside
            && at.elapsed() < Duration::from_millis(600)
        {
            return;
        }
        let guild = self
            .guild
            .as_ref()
            .map(|guild| guild.id)
            .zip(self.roles.clone());
        let profile = self
            .lookahead
            .profile(guild.as_ref().map(|(id, _)| id), &request.user.id);
        let media = self.session.media().clone();
        let presence = self
            .members
            .as_ref()
            .and_then(|members| members.view.read(cx).presence(&request.user.id))
            .or_else(|| self.friends.read(cx).presence(&request.user.id))
            .or_else(|| (request.user.id == self.me.id).then_some(Presence::Online));
        let appear = Appear::shown(motion::STANDARD, cx);
        if let Some(card) = self.show_popup(appear, window, cx, |popup, _, cx| {
            let request = request.clone();
            ProfileCard::new(request, profile, media, guild, popup, cx).presence(presence)
        }) {
            self.active_profile = Some((card, request.user.id, request.beside));
        }
    }
}
