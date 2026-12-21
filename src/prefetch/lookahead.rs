use std::sync::Arc;
use std::time::Duration;

use crate::chat::{NewestPage, newest_page};
use crate::prefetch::{self, Pending, Prefetch};
use fluxer_client::Session;
use fluxer_model::{ChannelChange, ChannelId, ChannelTree, GuildId, Profile, UserId};

const PAGES: (usize, Duration) = (2, Duration::from_secs(30));
const TREES: (usize, Duration) = (4, Duration::from_secs(60));
const PROFILES: (usize, Duration) = (8, Duration::from_secs(120));

pub struct Lookahead {
    session: Session,
    pages: Prefetch<ChannelId, Vec<fluxer_model::Message>>,
    trees: Prefetch<GuildId, Arc<ChannelTree>>,
    profiles: Prefetch<(Option<GuildId>, UserId), Arc<Profile>>,
}

impl Lookahead {
    pub fn new(session: Session) -> Self {
        Self {
            session,
            pages: Prefetch::new(PAGES.0, PAGES.1),
            trees: Prefetch::new(TREES.0, TREES.1),
            profiles: Prefetch::new(PROFILES.0, PROFILES.1),
        }
    }

    pub fn newest(&mut self, channel: &ChannelId) -> NewestPage {
        let session = &self.session;
        self.pages.get(*channel, || newest_page(session, channel))
    }

    pub fn channel_changed(&mut self, channel: &ChannelId) {
        self.pages.forget(channel);
    }

    pub fn forget_pages(&mut self) {
        self.pages = Prefetch::new(PAGES.0, PAGES.1);
    }

    pub fn tree(
        &mut self,
        guild: &GuildId,
    ) -> (Pending<Arc<ChannelTree>>, Option<Arc<ChannelTree>>) {
        let session = self.session.clone();
        let id = *guild;
        let tree = self.trees.get(*guild, move || {
            prefetch::request(async move { session.channels(&id).await.map(Arc::new) })
        });
        let stale = tree.peek().is_none().then(|| self.trees.last(guild));
        (tree, stale.flatten())
    }

    pub fn guild_channels_changed(&mut self, guild: &GuildId, change: &ChannelChange) {
        self.trees
            .revise(guild, |tree| Arc::make_mut(tree).apply(change));
    }

    pub fn outdate_trees(&mut self) {
        self.trees.outdate();
    }

    pub fn profile(&mut self, guild: Option<&GuildId>, user: &UserId) -> Pending<Arc<Profile>> {
        let session = self.session.clone();
        let (guild, user) = (guild.cloned(), *user);
        self.profiles.get((guild, user), move || {
            prefetch::request(
                async move { session.profile(guild.as_ref(), &user).await.map(Arc::new) },
            )
        })
    }
}
