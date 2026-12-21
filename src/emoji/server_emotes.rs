//! A community's custom emoji, kept current from the API and the gateway.

use gpui_kit::*;

use crate::runtime::spawn_request;
use fluxer_client::Session;
use fluxer_model::{GuildEmoji, GuildId};

pub(crate) struct GuildEmotes {
    pub id: GuildId,
    pub emojis: Vec<GuildEmoji>,
    pub error: Option<String>,
    load: Option<Task<()>>,
    live: bool,
}

impl GuildEmotes {
    pub fn new(id: GuildId, session: Session, window: &Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            id,
            emojis: Vec::new(),
            error: None,
            load: None,
            live: false,
        };
        this.reload(session, window, cx);
        this
    }

    pub(crate) fn reload(&mut self, session: Session, window: &Window, cx: &mut Context<Self>) {
        let id = self.id;
        self.live = false;
        self.error = None;
        self.load = Some(spawn_request(
            window,
            cx,
            async move { session.guild_emojis(&id).await },
            |this, result, _, cx| match result {
                Ok(emojis) if this.live => {
                    for emoji in &mut this.emojis {
                        if emoji.user.is_none() {
                            emoji.user = emojis
                                .iter()
                                .find(|fetched| fetched.id == emoji.id)
                                .and_then(|fetched| fetched.user.clone());
                        }
                    }
                    this.load = None;
                    cx.notify();
                }
                Ok(emojis) => this.replace(emojis, cx),
                Err(error) => {
                    this.load = None;
                    this.error = Some(error.to_string());
                    cx.notify();
                }
            },
        ));
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.load.is_some()
    }

    pub fn replace_live(&mut self, mut emojis: Vec<GuildEmoji>, cx: &mut Context<Self>) {
        for emoji in &mut emojis {
            if emoji.user.is_none() {
                emoji.user = self
                    .emojis
                    .iter()
                    .find(|previous| previous.id == emoji.id)
                    .and_then(|previous| previous.user.clone());
            }
        }
        // Keep a pending REST read for uploader metadata, but never let its
        // older snapshot replace a gateway list.
        let load = self.load.take();
        self.replace(emojis, cx);
        self.load = load;
        self.live = true;
    }

    fn replace(&mut self, mut emojis: Vec<GuildEmoji>, cx: &mut Context<Self>) {
        self.load = None;
        self.error = None;
        emojis.sort_by_cached_key(|emoji| emoji.name.to_ascii_lowercase());
        self.emojis = emojis;
        cx.notify();
    }
}
