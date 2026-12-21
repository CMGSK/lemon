//! The account's servers as they load, and as they are joined, changed and lost.

use gpui_kit::Context;

use super::{GuildChanged, GuildRail, GuildSelected, Open, pick_initial_guild};
use crate::runtime::spawn_cancellable;
use crate::widgets::loadable::Loadable;
use fluxer_client as api;
use fluxer_model::{Guild, GuildId};

impl GuildRail {
    /// Asks for the servers again. The ones shown stay until the answer lands,
    /// and stay over an error.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        self.announced = Some(Vec::new());
        self.load = cx.spawn(async move |rail, cx| {
            let answer = spawn_cancellable(async move { session.guilds().await }).await;
            let answer = answer.unwrap_or_else(|error| Err(error.into()));
            rail.update(cx, |rail, cx| rail.landed(answer, cx)).ok();
        });
    }

    /// A new session began, so servers may have come and gone unseen. A first
    /// load still on its way is recent enough.
    pub fn catch_up(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.guilds, Loadable::Loading) {
            self.refresh(cx);
        }
    }

    /// The gateway described `guild`, which is new here if it was just joined.
    pub fn announce(&mut self, guild: GuildId, cx: &mut Context<Self>) {
        if self.find(&guild).is_some() {
            return;
        }
        match &mut self.announced {
            Some(announced) => announced.push(guild),
            None => self.refresh(cx),
        }
    }

    /// The account is no longer in `guild`.
    pub fn remove(&mut self, guild: &GuildId, cx: &mut Context<Self>) {
        if self.announced.is_some() {
            // The answer on its way may still have it.
            self.refresh(cx);
        }
        if let Loadable::Loaded(guilds) = &mut self.guilds {
            guilds.retain(|known| known.id != *guild);
            cx.notify();
        }
        if self.open == Some(Open::Guild(*guild)) {
            self.select_home(cx);
        }
    }

    fn landed(&mut self, answer: api::Result<Vec<Guild>>, cx: &mut Context<Self>) {
        let announced = self.announced.take().unwrap_or_default();
        let guilds = match answer {
            Ok(guilds) => guilds,
            Err(error) => {
                if !matches!(self.guilds, Loadable::Loaded(_)) {
                    self.guilds = Loadable::Failed(error.to_string().into());
                    cx.notify();
                }
                return;
            }
        };
        let media = self.session.media();
        let guilds: Vec<_> = guilds
            .iter()
            .map(|guild| GuildSelected::new(guild, media))
            .collect();
        let shown = self.opened().cloned();
        self.guilds = Loadable::Loaded(guilds);
        match (&self.open, self.opened().cloned()) {
            (Some(Open::Guild(_)), None) => self.select_home(cx),
            (Some(Open::Guild(_)), Some(open)) if shown.as_ref() != Some(&open) => {
                cx.emit(GuildChanged(open));
            }
            (None, _) => self.open_initial(cx),
            _ => {}
        }
        // The answer may have left before these were joined.
        if announced.iter().any(|guild| self.find(guild).is_none()) {
            self.refresh(cx);
        }
        cx.notify();
    }

    fn open_initial(&mut self, cx: &mut Context<Self>) {
        if let Loadable::Loaded(guilds) = &self.guilds
            && let Some(initial) = pick_initial_guild(guilds, self.preferred.as_ref()).cloned()
        {
            self.select(initial, cx);
        }
    }

    fn opened(&self) -> Option<&GuildSelected> {
        match &self.open {
            Some(Open::Guild(guild)) => self.find(guild),
            _ => None,
        }
    }

    fn find(&self, guild: &GuildId) -> Option<&GuildSelected> {
        match &self.guilds {
            Loadable::Loaded(guilds) => guilds.iter().find(|known| known.id == *guild),
            _ => None,
        }
    }
}
