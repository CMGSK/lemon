//! The still image of a screen share that others see before they watch it.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{Method, StatusCode};
use serde_json::json;

use fluxer_model::{ChannelId, StreamKey};

use super::{Session, parse};
use crate::{Error, Result};

impl Session {
    /// Shows `jpeg` to those in `channel` not watching our share `stream`.
    pub async fn upload_stream_preview(
        &self,
        stream: &StreamKey,
        channel: &ChannelId,
        jpeg: &[u8],
    ) -> Result<()> {
        let request = self
            .request(Method::POST, &preview_path(stream))
            .json(&json!({
                "channel_id": channel,
                "thumbnail": STANDARD.encode(jpeg),
                "content_type": "image/jpeg",
            }));
        self.send_expecting_nothing(request).await
    }

    /// The JPEG last uploaded for `stream`, `None` before its first.
    pub async fn stream_preview(&self, stream: &StreamKey) -> Result<Option<Vec<u8>>> {
        let response = self
            .request(Method::GET, &preview_path(stream))
            .send()
            .await?;
        match response.status() {
            StatusCode::UNAUTHORIZED => Err(Error::SessionExpired),
            StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => Ok(Some(response.bytes().await?.into())),
            _ => parse(response).await,
        }
    }

    pub async fn delete_stream_preview(&self, stream: &StreamKey) -> Result<()> {
        let request = self.request(Method::DELETE, &preview_path(stream));
        self.send_expecting_nothing(request).await
    }
}

fn preview_path(stream: &StreamKey) -> String {
    format!("/streams/{}/preview", stream.as_str())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use serde_json::json;

    use super::super::Client;
    use super::*;

    #[test]
    fn stream_preview_is_the_jpeg_none_before_one_and_expired_without_a_session() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let discovery = json!({
            "api_code_version":1,
            "endpoints":{"api":origin, "media":origin, "gateway":origin},
        });
        let responses = [
            ("200 OK", discovery.to_string().into_bytes()),
            ("200 OK", vec![0xFF, 0xD8, 0xFF, 0xD9]),
            (
                "404 Not Found",
                br#"{"code":"UNKNOWN_STREAM_PREVIEW"}"#.to_vec(),
            ),
            ("401 Unauthorized", Vec::new()),
        ];
        let server = std::thread::spawn(move || {
            for (index, (status, body)) in responses.into_iter().enumerate() {
                let (mut socket, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(&socket).lines().map(|line| line.unwrap());
                let request = lines.next().unwrap();
                if index > 0 {
                    assert_eq!(request, "GET /v1/streams/1:2:3/preview HTTP/1.1");
                }
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .unwrap();
                socket.write_all(&body).unwrap();
            }
        });
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let client = Client::connect(&origin).await.unwrap();
            let session = client.session("local-test").unwrap();
            let guild = serde_json::from_value(json!("1")).unwrap();
            let channel = serde_json::from_value(json!("2")).unwrap();
            let stream = StreamKey::new(&guild, &channel, "3");
            let preview = session.stream_preview(&stream).await.unwrap();
            assert_eq!(preview, Some(vec![0xFF, 0xD8, 0xFF, 0xD9]));
            assert_eq!(session.stream_preview(&stream).await.unwrap(), None);
            assert!(matches!(
                session.stream_preview(&stream).await,
                Err(Error::SessionExpired)
            ));
        });
        server.join().unwrap();
    }
}
