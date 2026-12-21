//! Reading, sending and deleting messages, and reacting to them.

use std::time::Duration;

use reqwest::Method;
use reqwest::multipart::Form;
use serde_json::json;

use fluxer_model::{ChannelId, Message, MessageId, ReactionEmoji, ReplyTo};

use super::Session;
use super::upload::AttachmentUpload;
use crate::{Error, Result};

/// How long the server may take to answer a sent message.
const SEND_TIMEOUT: Duration = Duration::from_secs(60);
/// The slowest upload worth waiting for, in bytes per second.
const SLOWEST_UPLOAD: u64 = 64 * 1024;

pub enum MessagePage<'a> {
    Latest,
    Before(&'a MessageId),
    After(&'a MessageId),
    /// The message itself with about as many on either side.
    Around(&'a MessageId),
}

impl Session {
    pub async fn add_reaction(
        &self,
        channel: &ChannelId,
        message: &MessageId,
        emoji: &ReactionEmoji,
    ) -> Result<()> {
        let path = reaction_path(channel, message, emoji);
        self.send_expecting_nothing(self.request(Method::PUT, &path))
            .await
    }

    pub async fn remove_reaction(
        &self,
        channel: &ChannelId,
        message: &MessageId,
        emoji: &ReactionEmoji,
    ) -> Result<()> {
        let path = reaction_path(channel, message, emoji);
        self.send_expecting_nothing(self.request(Method::DELETE, &path))
            .await
    }

    /// Deletes `message`: ours, or anyone's with Manage Messages.
    pub async fn delete_message(&self, channel: &ChannelId, message: &MessageId) -> Result<()> {
        let request = self.request(Method::DELETE, &message_path(channel, message));
        self.send_expecting_nothing(request).await
    }

    /// Up to `limit` messages of `page`, oldest first.
    pub async fn messages(
        &self,
        channel: &ChannelId,
        page: MessagePage<'_>,
        limit: usize,
    ) -> Result<Vec<Message>> {
        let mut messages: Vec<Message> = self.get(&messages_path(channel, page, limit)).await?;
        // The server answers newest first.
        messages.reverse();
        Ok(messages)
    }

    /// The server remembers `nonce` for a few minutes and answers a resend
    /// with the message it already created, so retrying is safe.
    pub async fn send_message(
        &self,
        channel: &ChannelId,
        content: &str,
        nonce: &str,
        reply: Option<&ReplyTo>,
        uploads: &[AttachmentUpload],
    ) -> Result<Message> {
        let uploaded = uploads.iter().map(AttachmentUpload::size).sum();
        let request = self
            .request(Method::POST, &format!("/channels/{}/messages", channel))
            .timeout(send_timeout(uploaded));
        let mut payload = message_payload(channel, content, nonce, reply);
        if uploads.is_empty() {
            return self.send(request.json(&payload)).await;
        }

        let attachments: Vec<_> = uploads
            .iter()
            .enumerate()
            .map(|(index, upload)| json!({ "id": index, "filename": upload.filename }))
            .collect();
        payload["attachments"] = json!(attachments);
        let mut form = Form::new().text("payload_json", payload.to_string());
        for (index, upload) in uploads.iter().enumerate() {
            form = form.part(format!("files[{index}]"), upload.multipart_part().await?);
        }
        self.send(request.multipart(form))
            .await
            .map_err(Error::from_upload_request)
    }
}

/// How long sending a message with `uploaded` bytes of attachments may take.
fn send_timeout(uploaded: u64) -> Duration {
    SEND_TIMEOUT + Duration::from_secs(uploaded / SLOWEST_UPLOAD)
}

/// A new message's JSON. Allowed mentions only say whether a reply pings its
/// author; the server still pings every other mention as usual.
fn message_payload(
    channel: &ChannelId,
    content: &str,
    nonce: &str,
    reply: Option<&ReplyTo>,
) -> serde_json::Value {
    let mut payload = json!({ "nonce": nonce });
    if !content.is_empty() {
        payload["content"] = json!(content);
    }
    if let Some(reply) = reply {
        payload["message_reference"] = json!({
            "channel_id": channel,
            "message_id": reply.message,
            "type": 0,
        });
        payload["allowed_mentions"] = json!({ "replied_user": reply.mention });
    }
    payload
}

fn message_path(channel: &ChannelId, message: &MessageId) -> String {
    format!("/channels/{}/messages/{}", channel, message)
}

/// Where this account's reaction of `emoji` on `message` lives.
fn reaction_path(channel: &ChannelId, message: &MessageId, emoji: &ReactionEmoji) -> String {
    format!(
        "/channels/{}/messages/{}/reactions/{}/@me",
        channel,
        message,
        emoji.path_segment()
    )
}

fn messages_path(channel: &ChannelId, page: MessagePage<'_>, limit: usize) -> String {
    let mut path = format!("/channels/{}/messages?limit={limit}", channel);
    let (key, id) = match page {
        MessagePage::Latest => return path,
        MessagePage::Before(id) => ("before", id),
        MessagePage::After(id) => ("after", id),
        MessagePage::Around(id) => ("around", id),
    };
    path.push_str(&format!("&{key}={}", id));
    path
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_page_of_messages_asks_for_its_side_of_a_message() {
        let channel: ChannelId = serde_json::from_value(json!("5")).expect("channel");
        let message: MessageId = serde_json::from_value(json!("7")).expect("message");
        let path = |page| messages_path(&channel, page, 50);
        assert_eq!(path(MessagePage::Latest), "/channels/5/messages?limit=50");
        assert_eq!(
            path(MessagePage::Before(&message)),
            "/channels/5/messages?limit=50&before=7"
        );
        assert_eq!(
            path(MessagePage::After(&message)),
            "/channels/5/messages?limit=50&after=7"
        );
        assert_eq!(
            path(MessagePage::Around(&message)),
            "/channels/5/messages?limit=50&around=7"
        );
    }

    #[test]
    fn an_upload_gets_longer_the_more_it_carries() {
        assert_eq!(send_timeout(0), SEND_TIMEOUT);
        // 100 MB at 1 Mbit/s takes over 13 minutes.
        let needed = Duration::from_secs(100_000_000 * 8 / 1_000_000);
        assert!(send_timeout(100_000_000) > needed);
    }

    #[test]
    fn a_reply_points_at_its_message_and_says_whether_to_ping() {
        let channel: ChannelId = serde_json::from_value(json!("5")).unwrap();
        assert_eq!(
            message_payload(&channel, "hi", "n1", None),
            json!({"nonce": "n1", "content": "hi"})
        );
        let reply = ReplyTo {
            message: serde_json::from_value(json!("9")).unwrap(),
            mention: false,
        };
        assert_eq!(
            message_payload(&channel, "", "n2", Some(&reply)),
            json!({
                "nonce": "n2",
                "message_reference": {"channel_id": "5", "message_id": "9", "type": 0},
                "allowed_mentions": {"replied_user": false},
            })
        );
    }
}
