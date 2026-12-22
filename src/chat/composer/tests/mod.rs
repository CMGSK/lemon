mod motion;
mod quote;

use gpui_kit::{Context, Window};

use super::Composer;
use crate::chat::draft_attachment::DraftAttachment;
use std::path::Path;

impl Composer {
    pub(in crate::chat) fn focus_for_test(&self, cx: &gpui_kit::App) -> gpui_kit::FocusHandle {
        gpui_kit::Focusable::focus_handle(self.input.read(cx), cx)
    }

    pub(in crate::chat) fn submit_for_test(
        &mut self,
        text: &str,
        path: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        if let Some(path) = path {
            self.attachments.push(DraftAttachment::load(
                self.next_attachment_id,
                path,
                self.limits.max_file_size,
            )?);
            let id = self.next_attachment_id;
            self.tray.update(cx, |tray, cx| {
                tray.tray.drop_in(id);
                cx.notify();
            });
            self.next_attachment_id += 1;
        }
        self.input.update(cx, |input, cx| {
            input.set_value(text.to_owned(), window, cx);
        });
        self.submit(window, cx);
        Ok(())
    }
}
