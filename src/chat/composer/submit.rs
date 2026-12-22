use gpui_kit::*;

use super::reply::ReplyEvent;
use super::{Composer, LemonWish, Submit};
use crate::chat::lemon_phrase::wish;
use crate::chat::link_rewrite::rewrite;
use crate::chat::mention::Named;
use crate::runtime::spawn_request;
use crate::settings::AppSettings;
use fluxer_model::ReplyTo;

impl Composer {
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attachment_task_pending() {
            return;
        }
        if let Some(lemon) = wish(&self.input.read(cx).value(), AppSettings::get(cx).lemon) {
            cx.emit(LemonWish { lemon });
            self.input
                .update(cx, |input, cx| input.set_value("", window, cx));
            return;
        }
        if self.attachments.is_empty() {
            if !self.input.read(cx).value().trim().is_empty() {
                self.submit_draft(window, cx);
            }
            return;
        }

        let uploads: Vec<_> = self
            .attachments
            .iter()
            .map(|file| file.upload.clone())
            .collect();
        self.attachment_error = None;
        self.checking_attachments = Some(spawn_request(
            window,
            cx,
            async move {
                Ok(futures::future::join_all(
                    uploads
                        .iter()
                        .map(|upload| async move { upload.validate_for_upload().await.err() }),
                )
                .await)
            },
            |this, result, window, cx| {
                this.checking_attachments = None;
                match result {
                    Ok(errors) => {
                        for (file, error) in this.attachments.iter_mut().zip(errors) {
                            file.error = error.map(|error| error.to_string().into());
                        }
                        this.attachment_error =
                            this.attachments.iter().find_map(|file| file.error.clone());
                        if this.attachment_error.is_none() {
                            this.submit_draft(window, cx);
                        }
                    }
                    Err(error) => this.attachment_error = Some(error.to_string().into()),
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn submit_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let value = input.value();
        let mentioned = input
            .tokens()
            .iter()
            .filter_map(|pill| Named::pill(pill.token().text(), pill.token().label()))
            .collect();
        {
            let tray = &self.tray.read(cx).tray;
            self.attachments.sort_by_key(|file| tray.slot(file.id));
        }
        let uploads = self
            .attachments
            .iter()
            .map(|file| file.upload.clone())
            .collect();
        let leaving = std::mem::take(&mut self.attachments);
        self.tray.update(cx, |tray, cx| {
            tray.leaving.extend(leaving);
            tray.tray.throw_all();
            cx.notify();
        });
        let reply = self.reply.take().map(|reply| ReplyTo {
            message: reply.id,
            mention: reply.mention.unwrap_or(false),
        });
        if reply.is_some() {
            cx.emit(ReplyEvent::Changed);
        }
        cx.emit(Submit {
            text: rewrite(value.trim(), &AppSettings::get(cx).links).into(),
            uploads,
            mentioned,
            reply,
        });
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.attachment_error = None;
        cx.notify();
    }
}
