use std::time::Duration;

use reqwest::multipart::Form;
use reqwest::{Method, RequestBuilder};
use serde_json::json;

use fluxer_model::{ChannelId, Message, MessageId, ReactionEmoji, ReplyTo};

use super::Session;
use super::upload::AttachmentUpload;
use crate::{Error, Result};

const SEND_TIMEOUT: Duration = Duration::from_secs(60);
// Bytes per second.
const SLOWEST_UPLOAD: u64 = 64 * 1024;

pub enum MessagePage<'a> {
    Latest,
    Before(&'a MessageId),
    After(&'a MessageId),
    Around(&'a MessageId),
}

impl Session {
    pub async fn add_reaction(
        &self,
        channel: &ChannelId,
        message: &MessageId,
        emoji: &ReactionEmoji,
    ) -> Result<()> {
        let request = self.own_reaction(Method::PUT, channel, message, emoji);
        self.send_expecting_nothing(request).await
    }

    pub async fn remove_reaction(
        &self,
        channel: &ChannelId,
        message: &MessageId,
        emoji: &ReactionEmoji,
    ) -> Result<()> {
        let request = self.own_reaction(Method::DELETE, channel, message, emoji);
        self.send_expecting_nothing(request).await
    }

    pub async fn delete_message(&self, channel: &ChannelId, message: &MessageId) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            path!["channels", channel, "messages", message],
        );
        self.send_expecting_nothing(request).await
    }

    pub async fn messages(
        &self,
        channel: &ChannelId,
        page: MessagePage<'_>,
        limit: usize,
    ) -> Result<Vec<Message>> {
        let mut messages: Vec<Message> = self.send(self.message_page(channel, page, limit)).await?;
        messages.reverse();
        Ok(messages)
    }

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
            .request(Method::POST, path!["channels", channel, "messages"])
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

    fn message_page(
        &self,
        channel: &ChannelId,
        page: MessagePage<'_>,
        limit: usize,
    ) -> RequestBuilder {
        let request = self
            .request(Method::GET, path!["channels", channel, "messages"])
            .query(&[("limit", limit)]);
        match page {
            MessagePage::Latest => request,
            MessagePage::Before(id) => request.query(&[("before", id)]),
            MessagePage::After(id) => request.query(&[("after", id)]),
            MessagePage::Around(id) => request.query(&[("around", id)]),
        }
    }

    fn own_reaction(
        &self,
        method: Method,
        channel: &ChannelId,
        message: &MessageId,
        emoji: &ReactionEmoji,
    ) -> RequestBuilder {
        self.request(
            method,
            path![
                "channels",
                channel,
                "messages",
                message,
                "reactions",
                emoji.api_name(),
                "@me",
            ],
        )
    }
}

fn send_timeout(uploaded: u64) -> Duration {
    SEND_TIMEOUT + Duration::from_secs(uploaded / SLOWEST_UPLOAD)
}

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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::session;
    use super::*;

    fn url(request: RequestBuilder) -> String {
        request.build().expect("a request").url().to_string()
    }

    #[test]
    fn a_page_of_messages_asks_for_its_side_of_a_message() {
        let (session, channel, message) = (session(), ChannelId::new(5), MessageId::new(7));
        let page = |page| url(session.message_page(&channel, page, 50));
        let latest = "https://a.test/api/v1/channels/5/messages?limit=50";
        assert_eq!(page(MessagePage::Latest), latest);
        assert_eq!(
            page(MessagePage::Before(&message)),
            format!("{latest}&before=7")
        );
        assert_eq!(
            page(MessagePage::After(&message)),
            format!("{latest}&after=7")
        );
        assert_eq!(
            page(MessagePage::Around(&message)),
            format!("{latest}&around=7")
        );
    }

    #[test]
    fn a_reaction_names_its_emoji_in_the_path() {
        let (session, channel, message) = (session(), ChannelId::new(5), MessageId::new(7));
        let reaction = |emoji| url(session.own_reaction(Method::PUT, &channel, &message, &emoji));
        let base = "https://a.test/api/v1/channels/5/messages/7/reactions";
        assert_eq!(
            reaction(ReactionEmoji::unicode("👍")),
            format!("{base}/%F0%9F%91%8D/@me")
        );
        let custom = ReactionEmoji {
            id: Some("123".into()),
            name: "lemon".into(),
            animated: false,
        };
        assert_eq!(reaction(custom), format!("{base}/lemon:123/@me"));
    }

    #[test]
    fn an_upload_gets_longer_the_more_it_carries() {
        assert_eq!(send_timeout(0), SEND_TIMEOUT);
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
