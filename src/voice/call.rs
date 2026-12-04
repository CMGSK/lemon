use gpui_kit::*;

use super::connection::{VoiceConnection, VoiceError};
use crate::api::{ChannelId, GuildId, VoiceEvent, VoiceGrant, VoiceStateSender, VoiceStateUpdate};
use crate::runtime::RUNTIME;

/// The voice channel this session is in, if any: join through the gateway,
/// connect with its grant, leave by telling the gateway and dropping the
/// connection.
pub struct VoiceCall {
    voice_states: VoiceStateSender,
    current: Option<Call>,
}

struct Call {
    guild: GuildId,
    channel: ChannelId,
    /// Known once the grant arrives.
    connection_id: Option<String>,
    connection: Option<VoiceConnection>,
    _connecting: Option<Task<()>>,
}

impl VoiceCall {
    pub fn new(voice_states: VoiceStateSender) -> Self {
        Self {
            voice_states,
            current: None,
        }
    }

    /// Joins `channel`, or leaves it when already in it.
    pub fn toggle(&mut self, guild: GuildId, channel: ChannelId) {
        let was_here = self
            .current
            .as_ref()
            .is_some_and(|call| call.channel == channel);
        self.leave();
        if was_here {
            return;
        }
        self.voice_states.send(VoiceStateUpdate {
            guild_id: Some(guild.clone()),
            channel_id: Some(channel.clone()),
            connection_id: None,
        });
        self.current = Some(Call {
            guild,
            channel,
            connection_id: None,
            connection: None,
            _connecting: None,
        });
    }

    pub fn apply(&mut self, event: VoiceEvent, cx: &mut Context<Self>) {
        match event {
            VoiceEvent::Grant(grant) => self.connect(grant, cx),
            VoiceEvent::Refused { code, message } => {
                eprintln!("voice: refused with {code}: {message}");
                self.current = None;
            }
        }
    }

    fn leave(&mut self) {
        let Some(call) = self.current.take() else {
            return;
        };
        if let Some(connection_id) = call.connection_id {
            self.voice_states.send(leave(call.guild, connection_id));
        }
    }

    fn connect(&mut self, grant: VoiceGrant, cx: &mut Context<Self>) {
        let Some(call) = self
            .current
            .as_mut()
            .filter(|call| call.channel == grant.channel_id)
        else {
            // A channel left before its grant came: the server still counts
            // us in it.
            if let Some(guild) = grant.guild_id {
                self.voice_states.send(leave(guild, grant.connection_id));
            }
            return;
        };
        call.connection_id = Some(grant.connection_id.clone());
        let connecting = RUNTIME.spawn(VoiceConnection::connect(grant));
        call._connecting = Some(cx.spawn(async move |this, cx| {
            let result = connecting.await.map_err(VoiceError::from).flatten();
            this.update(cx, |this, _| this.connected(result)).ok();
        }));
    }

    fn connected(&mut self, result: Result<VoiceConnection, VoiceError>) {
        match result {
            Ok(connection) => {
                if let Some(call) = &mut self.current {
                    call.connection = Some(connection);
                }
            }
            Err(error) => {
                eprintln!("voice: {error}");
                self.leave();
            }
        }
    }
}

fn leave(guild: GuildId, connection_id: String) -> VoiceStateUpdate {
    VoiceStateUpdate {
        guild_id: Some(guild),
        channel_id: None,
        connection_id: Some(connection_id),
    }
}
