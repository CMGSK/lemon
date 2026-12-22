mod auth;
mod guilds;
mod media;
mod messages;
mod streams;
mod upload;
mod users;

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, HeaderValue};
use reqwest::{Method, RequestBuilder, Response, StatusCode, Url};
use serde::de::DeserializeOwned;

use fluxer_model::{Identity, LimitConfig, WellKnown};

use crate::base_url::{BaseUrl, Path};
use crate::{ApiError, Error, Result};

pub use auth::{Authenticated, CaptchaError, LoginOutcome, TotpChallenge};
pub use media::{ImageUrls, Media};
pub use messages::MessagePage;
pub use upload::AttachmentUpload;

const USER_AGENT: &str = concat!("lemon/", env!("CARGO_PKG_VERSION"));

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    instance: Arc<str>,
    api: BaseUrl,
    gateway: BaseUrl,
    media: Media,
    static_cdn: Option<Arc<str>>,
    limits: Arc<LimitConfig>,
    self_hosted: bool,
    identity: Arc<Identity>,
}

#[derive(Clone)]
pub struct Session {
    client: Client,
    token: Arc<str>,
    authorization: HeaderValue,
}

async fn discover(http: &reqwest::Client, origin: &str) -> Result<WellKnown> {
    let base = BaseUrl::parse(origin).ok_or_else(|| not_an_instance(origin))?;
    let response = http
        .get(base.join(path![".well-known", "fluxer"]))
        .timeout(Duration::from_secs(15))
        .send()
        .await?;
    if let Ok(response) = response.error_for_status()
        && let Ok(document) = response.json().await
    {
        return Ok(document);
    }
    Err(not_an_instance(origin))
}

fn not_an_instance(origin: &str) -> Error {
    Error::NotAnInstance {
        origin: origin.to_owned(),
    }
}

fn origin(instance: &str) -> String {
    let instance = instance.trim().trim_end_matches('/');
    if instance.contains("://") {
        instance.to_owned()
    } else {
        format!("https://{instance}")
    }
}

pub fn login_page(instance: &str) -> Option<Url> {
    let base = BaseUrl::parse(&origin(instance))?;
    Some(base.join(path!["login"]))
}

impl Client {
    pub async fn connect(instance: &str) -> Result<Self> {
        let origin = origin(instance);
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()?;
        let well_known = discover(&http, &origin).await?;
        let endpoints = well_known.endpoints;
        let base = |raw: &str| BaseUrl::parse(raw).ok_or_else(|| not_an_instance(&origin));
        let version = format!("v{}", well_known.api_code_version);
        Ok(Self {
            http,
            api: base(&endpoints.api)?.child(path![version]),
            gateway: base(&endpoints.gateway)?,
            media: Media::new(&endpoints.media).ok_or_else(|| not_an_instance(&origin))?,
            instance: origin.into(),
            limits: Arc::new(well_known.limits.unwrap_or_default()),
            self_hosted: well_known.features.self_hosted,
            identity: Arc::new(well_known.app_public.branding.into()),
            static_cdn: endpoints
                .static_cdn
                .map(|cdn| cdn.trim_end_matches('/').into()),
        })
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    fn request(&self, method: Method, path: Path<'_>) -> RequestBuilder {
        self.http
            .request(method, self.api.join(path))
            .timeout(REQUEST_TIMEOUT)
    }

    fn session(&self, token: &str) -> Result<Session> {
        let mut authorization = HeaderValue::from_str(token)?;
        authorization.set_sensitive(true);
        Ok(Session {
            client: self.clone(),
            token: token.into(),
            authorization,
        })
    }
}

impl Session {
    pub fn discovered_limits(&self) -> Arc<LimitConfig> {
        self.client.limits.clone()
    }

    pub fn self_hosted(&self) -> bool {
        self.client.self_hosted
    }

    pub async fn refresh_limits(&self) -> Result<Arc<LimitConfig>> {
        let document = discover(&self.client.http, self.instance()).await?;
        Ok(Arc::new(document.limits.unwrap_or_default()))
    }

    pub fn media(&self) -> &Media {
        &self.client.media
    }

    pub fn static_cdn(&self) -> Option<&str> {
        self.client.static_cdn.as_deref()
    }

    pub(crate) fn gateway_url(&self) -> Url {
        let mut url = self.client.gateway.join(path![]);
        url.query_pairs_mut()
            .append_pair("v", "1")
            .append_pair("encoding", "json");
        url
    }

    pub fn instance(&self) -> &str {
        &self.client.instance
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    fn request(&self, method: Method, path: Path<'_>) -> RequestBuilder {
        // No "Bearer " prefix for session tokens.
        self.client
            .request(method, path)
            .header(AUTHORIZATION, &self.authorization)
    }

    async fn get<T: DeserializeOwned>(&self, path: Path<'_>) -> Result<T> {
        self.send(self.request(Method::GET, path)).await
    }

    async fn send<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T> {
        let response = request.send().await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(Error::SessionExpired);
        }
        parse(response).await
    }

    async fn send_expecting_nothing(&self, request: RequestBuilder) -> Result<()> {
        let response = request.send().await?;
        match response.status() {
            StatusCode::UNAUTHORIZED => Err(Error::SessionExpired),
            status if status.is_success() => Ok(()),
            _ => parse(response).await,
        }
    }

    pub async fn logout(&self) -> Result<()> {
        let response = self
            .request(Method::POST, path!["auth", "logout"])
            .timeout(Duration::from_secs(5))
            .send()
            .await?;
        if response.status().is_success() || response.status() == StatusCode::UNAUTHORIZED {
            return Ok(());
        }
        parse(response).await
    }
}

async fn parse<T: DeserializeOwned>(response: Response) -> Result<T> {
    let status = response.status();
    if status.is_success() {
        return Ok(response.json().await?);
    }
    let body = response.bytes().await?;
    match serde_json::from_slice::<ApiError>(&body) {
        Ok(error) => Err(error.into()),
        Err(_) => Err(Error::Status(status)),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use serde_json::json;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    pub(super) fn session() -> Session {
        Client {
            http: reqwest::Client::new(),
            instance: "https://a.test".into(),
            api: BaseUrl::parse("https://a.test/api/v1").unwrap(),
            gateway: BaseUrl::parse("wss://a.test/gateway").unwrap(),
            media: Media::new("https://media.test").unwrap(),
            static_cdn: None,
            limits: Arc::default(),
            self_hosted: false,
            identity: Arc::default(),
        }
        .session("local-test")
        .unwrap()
    }

    #[test]
    fn the_login_page_is_on_the_typed_server() {
        for typed in ["a.test", " https://a.test/ ", "https://a.test"] {
            let page = login_page(typed).map(String::from);
            assert_eq!(page.as_deref(), Some("https://a.test/login"), "{typed}");
        }
        assert!(login_page("").is_none());
    }

    #[test]
    fn the_gateway_is_asked_for_json() {
        assert_eq!(
            session().gateway_url().as_str(),
            "wss://a.test/gateway?v=1&encoding=json"
        );
    }

    #[test]
    fn resumed_session_uses_its_own_instances_limits_and_can_refresh_them() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let discovery = |cap| {
            json!({
                "api_code_version":1,
                "endpoints":{"api":origin, "media":origin, "gateway":origin},
                "limits":{"version":2, "rules":[
                    {"filters":{"traits":["custom"]}, "overrides":{"max_screen_share_bitrate":cap}}
                ]}
            })
        };
        let responses = [
            ("/.well-known/fluxer", discovery(22_000_000)),
            (
                "/v1/users/@me",
                json!({"id":"1","username":"fixture","traits":["custom"]}),
            ),
            ("/.well-known/fluxer", discovery(12_000_000)),
        ];
        let server = std::thread::spawn(move || {
            for (path, body) in responses {
                let (mut socket, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(&socket).lines().map(|line| line.unwrap());
                assert_eq!(lines.next().unwrap(), format!("GET {path} HTTP/1.1"));
                let has_token = lines
                    .take_while(|line| !line.is_empty())
                    .any(|line| line.eq_ignore_ascii_case("authorization: local-test"));
                assert_eq!(has_token, path == "/v1/users/@me");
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
            let auth = client.resume("local-test").await.unwrap();
            let resolve = |config: Arc<LimitConfig>| {
                fluxer_model::AccountLimits::new(config, auth.user.traits.clone())
                    .for_call(&fluxer_model::GuildId::new(1), None)
                    .share
                    .bitrate
            };
            assert_eq!(resolve(auth.session.discovered_limits()), 22_000_000);
            assert_eq!(
                resolve(auth.session.refresh_limits().await.unwrap()),
                12_000_000
            );
        });
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_request_the_server_never_answers_fails() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let discovery = json!({
            "api_code_version":1,
            "endpoints":{"api":origin, "media":origin, "gateway":origin},
        })
        .to_string();
        let answer = format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{discovery}",
            discovery.len()
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert_ne!(socket.read(&mut [0; 4096]).await.unwrap(), 0);
            socket.write_all(answer.as_bytes()).await.unwrap();
            let mut silent = Vec::new();
            loop {
                silent.push(listener.accept().await.unwrap());
            }
        });
        let client = Client::connect(&origin).await.unwrap();

        tokio::time::pause();
        let hour = Duration::from_secs(3600);
        let answer = tokio::time::timeout(hour, client.resume("local-test"))
            .await
            .expect("the request never gave up");
        assert!(matches!(answer, Err(Error::Network(error)) if error.is_timeout()));
        server.abort();
    }
}
