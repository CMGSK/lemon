//! Other people: their profiles, our DMs with them, and friends.

use reqwest::Method;
use serde_json::json;

use fluxer_model::{Channel, ChannelId, GuildId, Profile, Relationship, UserId};

use super::Session;
use crate::Result;

impl Session {
    pub async fn profile(&self, guild: Option<&GuildId>, user: &UserId) -> Result<Profile> {
        let mut request = self.request(Method::GET, &format!("/users/{}/profile", user));
        if let Some(guild) = guild {
            request = request.query(&[("guild_id", guild)]);
        }
        self.send(request).await
    }

    pub async fn open_direct_message(&self, user: &UserId) -> Result<Channel> {
        self.send(
            self.request(Method::POST, "/users/@me/channels")
                .json(&json!({"recipient_id": user})),
        )
        .await
    }

    pub async fn close_direct_message(&self, channel: &ChannelId) -> Result<()> {
        self.send_expecting_nothing(self.request(Method::DELETE, &format!("/channels/{}", channel)))
            .await
    }

    pub async fn relationships(&self) -> Result<Vec<Relationship>> {
        self.get("/users/@me/relationships").await
    }

    pub async fn add_friend(
        &self,
        username: &str,
        discriminator: Option<&str>,
    ) -> Result<Relationship> {
        let mut body = json!({"username": username});
        if let Some(discriminator) = discriminator {
            body["discriminator"] = json!(discriminator);
        }
        self.send(
            self.request(Method::POST, "/users/@me/relationships")
                .json(&body),
        )
        .await
    }

    pub async fn accept_friend(&self, user: &UserId) -> Result<Relationship> {
        let path = format!("/users/@me/relationships/{}", user);
        self.send(self.request(Method::PUT, &path).json(&json!({"type": 1})))
            .await
    }

    pub async fn send_friend_request(&self, user: &UserId) -> Result<Relationship> {
        let path = format!("/users/@me/relationships/{}", user);
        self.send(self.request(Method::POST, &path).json(&json!({})))
            .await
    }

    pub async fn remove_relationship(&self, user: &UserId) -> Result<()> {
        let path = format!("/users/@me/relationships/{}", user);
        self.send_expecting_nothing(self.request(Method::DELETE, &path))
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    use super::super::Client;
    use super::*;

    #[test]
    fn user_menu_requests_target_the_selected_user_id() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let responses = [
            (
                "GET /.well-known/fluxer HTTP/1.1",
                None,
                json!({
                    "api_code_version": 1,
                    "endpoints": {"api": origin, "media": origin, "gateway": origin},
                }),
            ),
            (
                "POST /v1/users/@me/relationships/42 HTTP/1.1",
                Some("{}"),
                json!({"id": "42", "type": 4, "user": {"id": "42", "username": "aria"}}),
            ),
            (
                "POST /v1/users/@me/channels HTTP/1.1",
                Some(r#"{"recipient_id":"42"}"#),
                json!({
                    "id": "43",
                    "type": 1,
                    "recipients": [{"id": "42", "username": "aria"}],
                    "last_message_id": null
                }),
            ),
            ("DELETE /v1/channels/43 HTTP/1.1", Some(""), json!(null)),
        ];
        let server = std::thread::spawn(move || {
            for (request, payload, body) in responses {
                let (mut socket, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&socket);
                let mut lines = (&mut reader).lines().map(|line| line.unwrap());
                assert_eq!(lines.next().unwrap(), request);
                let headers: Vec<_> = lines.take_while(|line| !line.is_empty()).collect();
                let authenticated = headers
                    .iter()
                    .any(|line| line.eq_ignore_ascii_case("authorization: local-test"));
                assert_eq!(authenticated, payload.is_some());
                if let Some(payload) = payload {
                    let mut request_body = vec![0; payload.len()];
                    reader.read_exact(&mut request_body).unwrap();
                    assert_eq!(request_body, payload.as_bytes());
                }
                if body.is_null() {
                    write!(
                        socket,
                        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    continue;
                }
                let body = body.to_string();
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let client = Client::connect(&origin).await.unwrap();
            let session = client.session("local-test").unwrap();
            let target = UserId::new(42);
            let relationship = session.send_friend_request(&target).await.unwrap();
            assert_eq!(relationship.id, target);
            assert!(matches!(
                relationship.kind,
                fluxer_model::RelationshipKind::Outgoing
            ));
            let channel = session.open_direct_message(&target).await.unwrap();
            assert_eq!(channel.id, ChannelId::new(43));
            assert_eq!(channel.kind, fluxer_model::ChannelKind::DirectMessage);
            assert_eq!(channel.recipients[0].id, target);
            session.close_direct_message(&channel.id).await.unwrap();
        });
        server.join().unwrap();
    }
}
