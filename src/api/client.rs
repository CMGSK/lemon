use std::sync::Arc;

use reqwest::header::{AUTHORIZATION, HeaderValue};
use reqwest::multipart::{Form, Part};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::json;

use super::captcha;
use super::models::{
    AttachmentUpload, ChannelId, ChannelTree, Guild, GuildId, LoginRequest, LoginResponse, Message,
    MessageId, SendMessageRequest, TokenResponse, TotpRequest, User, WellKnown,
};
use super::{ApiError, Error, GuildRole, Result};

const USER_AGENT: &str = concat!("lemon/", env!("CARGO_PKG_VERSION"));
const CAPTCHA_HEADER: &str = "x-captcha-token";
/// The server sends a new challenge when it rejects a token. Stop after
/// solving this many.
const MAX_CAPTCHAS: usize = 2;

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    instance: Arc<str>,
    api: Arc<str>,
    gateway: Arc<str>,
    media: Media,
    static_cdn: Option<Arc<str>>,
}

#[derive(Clone)]
pub struct Media(Arc<str>);

pub struct AvatarUrls {
    pub still: String,
    pub animated: Option<String>,
}

const AVATAR_PIXELS: u32 = 80;
const GUILD_ICON_PIXELS: u32 = 96;
const GUILD_BANNER_PIXELS: u32 = 640;

impl Media {
    pub fn new(base: &str) -> Self {
        Self(base.trim_end_matches('/').into())
    }

    pub fn avatar(&self, user: &User) -> Option<AvatarUrls> {
        let hash = user.avatar.as_deref()?;
        let base = format!("{}/avatars/{}/{hash}", self.0, user.id.as_str());
        Some(AvatarUrls {
            still: format!("{base}.webp?size={AVATAR_PIXELS}&animated=false"),
            // An `a_` hash marks an animated upload.
            animated: hash
                .starts_with("a_")
                .then(|| format!("{base}.gif?size={AVATAR_PIXELS}")),
        })
    }

    pub fn guild_icon(&self, guild: &Guild) -> Option<String> {
        let hash = guild.icon.as_deref()?;
        Some(format!(
            "{}/icons/{}/{hash}.webp?size={GUILD_ICON_PIXELS}&animated=false",
            self.0,
            guild.id.as_str()
        ))
    }

    pub fn guild_banner(&self, guild: &Guild) -> Option<String> {
        let hash = guild.banner.as_deref()?;
        Some(format!(
            "{}/banners/{}/{hash}.webp?size={GUILD_BANNER_PIXELS}&animated=false",
            self.0,
            guild.id.as_str()
        ))
    }
}

pub enum LoginOutcome {
    LoggedIn(Authenticated),
    TotpRequired(TotpChallenge),
}

pub struct Authenticated {
    pub session: Session,
    pub user: User,
}

#[derive(Clone)]
pub struct TotpChallenge {
    client: Client,
    ticket: Arc<str>,
}

#[derive(Clone)]
pub struct Session {
    client: Client,
    token: Arc<str>,
    authorization: HeaderValue,
}

impl Client {
    pub async fn connect(instance: &str) -> Result<Self> {
        let instance = instance.trim().trim_end_matches('/');
        let origin = if instance.contains("://") {
            instance.to_owned()
        } else {
            format!("https://{instance}")
        };
        let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
        let response = http
            .get(format!("{origin}/.well-known/fluxer"))
            .send()
            .await?;
        let Some(well_known) = (match response.error_for_status() {
            Ok(response) => response.json::<WellKnown>().await.ok(),
            Err(_) => None,
        }) else {
            return Err(Error::NotAnInstance { origin });
        };
        let api = format!(
            "{}/v{}",
            well_known.endpoints.api.trim_end_matches('/'),
            well_known.api_code_version
        );
        Ok(Self {
            http,
            instance: origin.into(),
            api: api.into(),
            gateway: well_known.endpoints.gateway.trim_end_matches('/').into(),
            media: Media::new(&well_known.endpoints.media),
            static_cdn: well_known
                .endpoints
                .static_cdn
                .map(|cdn| cdn.trim_end_matches('/').into()),
        })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http.request(method, format!("{}{path}", self.api))
    }

    pub async fn login(&self, login: &str, password: &str) -> Result<LoginOutcome> {
        let body = LoginRequest { login, password };
        let mut captcha_token = None;
        let mut captchas_solved = 0;
        loop {
            let mut request = self.request(Method::POST, "/auth/login").json(&body);
            if let Some(token) = &captcha_token {
                request = request.header(CAPTCHA_HEADER, token);
            }
            match parse(request.send().await?).await {
                Err(Error::Api(ApiError {
                    altcha_challenge: Some(challenge),
                    ..
                })) if captchas_solved < MAX_CAPTCHAS => {
                    captcha_token = Some(captcha::solve(*challenge).await?);
                    captchas_solved += 1;
                }
                Ok(LoginResponse::Token(token)) => {
                    return self.authenticate(token).map(LoginOutcome::LoggedIn);
                }
                Ok(LoginResponse::Mfa(mfa)) if mfa.totp => {
                    return Ok(LoginOutcome::TotpRequired(TotpChallenge {
                        client: self.clone(),
                        ticket: mfa.ticket.into(),
                    }));
                }
                Ok(LoginResponse::Mfa(_)) => return Err(Error::WebAuthnOnly),
                Err(error) => return Err(error),
            }
        }
    }

    pub async fn resume(&self, token: &str) -> Result<Authenticated> {
        let session = self.session(token)?;
        let user = session.get("/users/@me").await?;
        Ok(Authenticated { session, user })
    }

    fn authenticate(&self, response: TokenResponse) -> Result<Authenticated> {
        Ok(Authenticated {
            session: self.session(&response.token)?,
            user: response.user,
        })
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

impl TotpChallenge {
    pub async fn verify(&self, code: &str) -> Result<Authenticated> {
        let body = TotpRequest {
            code,
            ticket: &self.ticket,
        };
        let response = self
            .client
            .request(Method::POST, "/auth/login/mfa/totp")
            .json(&body)
            .send()
            .await?;
        self.client.authenticate(parse(response).await?)
    }
}

impl Session {
    pub fn media(&self) -> &Media {
        &self.client.media
    }

    pub fn static_cdn(&self) -> Option<&str> {
        self.client.static_cdn.as_deref()
    }

    pub(super) fn gateway_url(&self) -> &str {
        &self.client.gateway
    }

    pub fn instance(&self) -> &str {
        &self.client.instance
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        // Session tokens go in raw, with no "Bearer " prefix.
        self.client
            .request(method, path)
            .header(AUTHORIZATION, &self.authorization)
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.send(self.request(Method::GET, path)).await
    }

    async fn send<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T> {
        let response = request.send().await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(Error::SessionExpired);
        }
        parse(response).await
    }

    pub async fn logout(&self) -> Result<()> {
        let response = self
            .request(Method::POST, "/auth/logout")
            .timeout(std::time::Duration::from_secs(5))
            .send()
            .await?;
        if response.status().is_success() || response.status() == StatusCode::UNAUTHORIZED {
            return Ok(());
        }
        parse(response).await
    }

    pub async fn guilds(&self) -> Result<Vec<Guild>> {
        self.get("/users/@me/guilds?limit=200").await
    }

    pub async fn channels(&self, guild: &GuildId) -> Result<ChannelTree> {
        let channels = self
            .get(&format!("/guilds/{}/channels", guild.as_str()))
            .await?;
        Ok(ChannelTree::new(channels))
    }

    pub async fn roles(&self, guild: &GuildId) -> Result<Vec<GuildRole>> {
        self.get(&format!("/guilds/{}/roles", guild.as_str())).await
    }

    /// Up to `limit` messages sent before `before`, or the latest ones,
    /// oldest first.
    pub async fn messages(
        &self,
        channel: &ChannelId,
        before: Option<&MessageId>,
        limit: usize,
    ) -> Result<Vec<Message>> {
        let mut path = format!("/channels/{}/messages?limit={limit}", channel.as_str());
        if let Some(before) = before {
            path.push_str("&before=");
            path.push_str(before.as_str());
        }
        let mut messages: Vec<Message> = self.get(&path).await?;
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
        uploads: &[AttachmentUpload],
    ) -> Result<Message> {
        let request = self.request(
            Method::POST,
            &format!("/channels/{}/messages", channel.as_str()),
        );
        let request = if uploads.is_empty() {
            request.json(&SendMessageRequest { content, nonce })
        } else {
            let attachments: Vec<_> = uploads
                .iter()
                .enumerate()
                .map(|(index, upload)| json!({ "id": index, "filename": upload.filename }))
                .collect();
            let mut payload = json!({ "nonce": nonce, "attachments": attachments });
            if !content.is_empty() {
                payload["content"] = json!(content);
            }
            let mut form = Form::new().text("payload_json", payload.to_string());
            for (index, upload) in uploads.iter().enumerate() {
                let part = Part::stream(upload.bytes.clone())
                    .file_name(upload.filename.clone())
                    .mime_str(upload.content_type)?;
                form = form.part(format!("files[{index}]"), part);
            }
            request.multipart(form)
        };
        self.send(request).await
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
