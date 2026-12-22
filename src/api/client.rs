use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures::stream;
use reqwest::header::{AUTHORIZATION, HeaderValue};
use reqwest::multipart::{Form, Part};
use reqwest::{Body, Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio::fs::File;
use tokio::io::AsyncReadExt as _;

use super::captcha;
use super::limits::LimitConfig;
use super::models::{
    AttachmentFileMetadata, AttachmentSource, AttachmentUpload, Channel, ChannelId, ChannelTree,
    Guild, GuildId, LoginRequest, LoginResponse, Message, MessageId, ReplyTo, StreamKey,
    TokenResponse, TotpRequest, User, UserId, WellKnown,
};
use super::{
    ApiError, Error, GuildEmoji, GuildRole, Identity, Profile, ProfileBanner, ReactionEmoji,
    Relationship, Result,
};

const USER_AGENT: &str = concat!("lemon/", env!("CARGO_PKG_VERSION"));
const CAPTCHA_HEADER: &str = "x-captcha-token";
/// The server sends a new challenge when it rejects a token. Stop after
/// solving this many.
const MAX_CAPTCHAS: usize = 2;
const UPLOAD_CHUNK_BYTES: u64 = 64 * 1024;

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    instance: Arc<str>,
    api: Arc<str>,
    gateway: Arc<str>,
    media: Media,
    static_cdn: Option<Arc<str>>,
    limits: Arc<LimitConfig>,
    self_hosted: bool,
    identity: Arc<Identity>,
}

#[derive(Clone)]
pub struct Media(Arc<str>);

/// An uploaded image as a still, and as a GIF too when it was uploaded
/// animated.
pub struct ImageUrls {
    pub still: String,
    pub animated: Option<String>,
}

impl ImageUrls {
    /// The image at `base`, named by `hash`, sized to `pixels`.
    fn of(base: &str, hash: &str, pixels: u32) -> Self {
        Self {
            still: format!("{base}.webp?size={pixels}&animated=false"),
            // An `a_` hash marks an animated upload.
            animated: hash
                .starts_with("a_")
                .then(|| format!("{base}.gif?size={pixels}")),
        }
    }
}

const AVATAR_PIXELS: u32 = 80;
const GUILD_ICON_PIXELS: u32 = 96;
const EMOJI_PIXELS: u32 = 64;
const GUILD_BANNER_PIXELS: u32 = 640;
const PROFILE_BANNER_PIXELS: u32 = 600;

impl Media {
    pub fn new(base: &str) -> Self {
        Self(base.trim_end_matches('/').into())
    }

    pub fn avatar(&self, user: &User) -> Option<ImageUrls> {
        Some(self.avatar_for(&user.id, user.avatar.as_deref()?))
    }

    pub fn avatar_for(&self, id: &UserId, hash: &str) -> ImageUrls {
        let base = format!("{}/avatars/{}/{hash}", self.0, id.as_str());
        ImageUrls::of(&base, hash, AVATAR_PIXELS)
    }

    pub fn guild_icon(&self, guild: &Guild) -> Option<String> {
        let hash = guild.icon.as_deref()?;
        Some(format!(
            "{}/icons/{}/{hash}.webp?size={GUILD_ICON_PIXELS}&animated=false",
            self.0,
            guild.id.as_str()
        ))
    }

    pub fn emoji(&self, emoji: &ReactionEmoji) -> Option<String> {
        Some(self.emoji_image(emoji.id.as_deref()?, emoji.animated, EMOJI_PIXELS))
    }

    pub fn emoji_image(&self, id: &str, animated: bool, pixels: u32) -> String {
        format!(
            "{}/emojis/{id}.webp?size={pixels}&animated={animated}",
            self.0
        )
    }

    pub fn guild_banner(&self, guild: &Guild) -> Option<String> {
        let hash = guild.banner.as_deref()?;
        Some(format!(
            "{}/banners/{}/{hash}.webp?size={GUILD_BANNER_PIXELS}&animated=false",
            self.0,
            guild.id.as_str()
        ))
    }

    pub fn profile_banner(&self, profile: &Profile, guild: Option<&GuildId>) -> Option<ImageUrls> {
        let (media, user) = (&self.0, profile.user.id.as_str());
        let (path, hash) = match profile.banner()? {
            ProfileBanner::User(hash) => (format!("{media}/banners/{user}/{hash}"), hash),
            ProfileBanner::Guild(hash) => {
                let guild = guild?.as_str();
                let path = format!("{media}/guilds/{guild}/users/{user}/banners/{hash}");
                (path, hash)
            }
        };
        Some(ImageUrls::of(&path, hash, PROFILE_BANNER_PIXELS))
    }
}

pub enum MessagePage<'a> {
    Latest,
    Before(&'a MessageId),
    After(&'a MessageId),
    /// The message itself with about as many on either side.
    Around(&'a MessageId),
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

async fn discover(http: &reqwest::Client, origin: &str) -> Result<WellKnown> {
    let response = http
        .get(format!("{origin}/.well-known/fluxer"))
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await?;
    if let Ok(response) = response.error_for_status()
        && let Ok(document) = response.json().await
    {
        return Ok(document);
    }
    Err(Error::NotAnInstance {
        origin: origin.to_owned(),
    })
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
        let well_known = discover(&http, &origin).await?;
        let api = format!(
            "{}/v{}",
            well_known.endpoints.api.trim_end_matches('/'),
            well_known.api_code_version
        );
        Ok(Self {
            http,
            instance: origin.into(),
            limits: Arc::new(well_known.limits.unwrap_or_default()),
            self_hosted: well_known.features.self_hosted,
            identity: Arc::new(well_known.app_public.branding.into()),
            api: api.into(),
            gateway: well_known.endpoints.gateway.trim_end_matches('/').into(),
            media: Media::new(&well_known.endpoints.media),
            static_cdn: well_known
                .endpoints
                .static_cdn
                .map(|cdn| cdn.trim_end_matches('/').into()),
        })
    }

    /// The server's own name and image, as its admins branded it.
    pub fn identity(&self) -> &Identity {
        &self.identity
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
    pub fn discovered_limits(&self) -> Arc<LimitConfig> {
        self.client.limits.clone()
    }

    /// Self-hosted admins can change the rules at any time; Fluxer's own
    /// instances change them only with a release.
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

    pub async fn guild_emojis(&self, guild: &GuildId) -> Result<Vec<GuildEmoji>> {
        self.get(&format!("/guilds/{}/emojis", guild.as_str()))
            .await
    }

    pub async fn create_guild_emoji(
        &self,
        guild: &GuildId,
        name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<GuildEmoji> {
        let path = format!("/guilds/{}/emojis", guild.as_str());
        let image = format!("data:{mime};base64,{}", STANDARD.encode(bytes));
        self.send(
            self.request(Method::POST, &path)
                .json(&json!({ "name": name, "image": image })),
        )
        .await
    }

    pub async fn rename_guild_emoji(
        &self,
        guild: &GuildId,
        id: &str,
        name: &str,
    ) -> Result<GuildEmoji> {
        let path = format!("/guilds/{}/emojis/{id}", guild.as_str());
        self.send(
            self.request(Method::PATCH, &path)
                .json(&json!({ "name": name })),
        )
        .await
    }

    pub async fn delete_guild_emoji(&self, guild: &GuildId, id: &str) -> Result<()> {
        let path = format!("/guilds/{}/emojis/{id}", guild.as_str());
        self.send_expecting_nothing(self.request(Method::DELETE, &path))
            .await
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

    pub async fn profile(&self, guild: Option<&GuildId>, user: &UserId) -> Result<Profile> {
        let mut request = self.request(Method::GET, &format!("/users/{}/profile", user.as_str()));
        if let Some(guild) = guild {
            request = request.query(&[("guild_id", guild.as_str())]);
        }
        self.send(request).await
    }

    pub async fn open_direct_message(&self, user: &UserId) -> Result<Channel> {
        self.send(
            self.request(Method::POST, "/users/@me/channels")
                .json(&json!({"recipient_id": user.as_str()})),
        )
        .await
    }

    pub async fn close_direct_message(&self, channel: &ChannelId) -> Result<()> {
        self.send_expecting_nothing(
            self.request(Method::DELETE, &format!("/channels/{}", channel.as_str())),
        )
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
        let path = format!("/users/@me/relationships/{}", user.as_str());
        self.send(self.request(Method::PUT, &path).json(&json!({"type": 1})))
            .await
    }

    pub async fn send_friend_request(&self, user: &UserId) -> Result<Relationship> {
        let path = format!("/users/@me/relationships/{}", user.as_str());
        self.send(self.request(Method::POST, &path).json(&json!({})))
            .await
    }

    pub async fn remove_relationship(&self, user: &UserId) -> Result<()> {
        let path = format!("/users/@me/relationships/{}", user.as_str());
        self.send_expecting_nothing(self.request(Method::DELETE, &path))
            .await
    }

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
                "channel_id": channel.as_str(),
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

    /// Replaces the text of `message`, which must be ours.
    pub async fn edit_message(
        &self,
        channel: &ChannelId,
        message: &MessageId,
        content: &str,
    ) -> Result<Message> {
        let request = self
            .request(Method::PATCH, &message_path(channel, message))
            .json(&json!({ "content": content }));
        self.send(request).await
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
        let request = self
            .request(
                Method::POST,
                &format!("/channels/{}/messages", channel.as_str()),
            )
            .timeout(Duration::from_secs(60));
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
            "channel_id": channel.as_str(),
            "message_id": reply.message.as_str(),
            "type": 0,
        });
        payload["allowed_mentions"] = json!({ "replied_user": reply.mention });
    }
    payload
}

impl AttachmentUpload {
    pub(crate) async fn validate_for_upload(&self) -> Result<()> {
        if let AttachmentSource::File(path, metadata) = &self.source {
            self.open_for_upload(path, metadata).await?;
        }
        Ok(())
    }

    async fn open_for_upload(
        &self,
        path: &Path,
        metadata: &AttachmentFileMetadata,
    ) -> Result<File> {
        let file = File::open(path)
            .await
            .map_err(|error| self.read_error(error))?;
        self.verify_file(&file, metadata).await?;
        Ok(file)
    }

    async fn multipart_part(&self) -> Result<Part> {
        let part = match &self.source {
            AttachmentSource::File(path, metadata) => {
                let file = self.open_for_upload(path, metadata).await?;
                self.file_part(file, metadata.clone())
            }
            AttachmentSource::Bytes(bytes) => Part::stream(bytes.clone()),
        };
        Ok(part
            .file_name(self.filename.clone())
            .mime_str(self.content_type)?)
    }

    fn file_part(&self, file: File, metadata: AttachmentFileMetadata) -> Part {
        let chunks = stream::try_unfold(
            (file, self.clone(), metadata, self.size()),
            |(mut file, upload, metadata, remaining)| async move {
                if remaining == 0 {
                    // Recheck before reqwest writes the closing multipart boundary.
                    upload.verify_file(&file, &metadata).await?;
                    return Ok::<_, Error>(None);
                }
                let chunk_size = remaining.min(UPLOAD_CHUNK_BYTES);
                let mut chunk = vec![0; chunk_size as usize];
                file.read_exact(&mut chunk)
                    .await
                    .map_err(|error| upload.read_error(error))?;
                Ok(Some((
                    chunk,
                    (file, upload, metadata, remaining - chunk_size),
                )))
            },
        );
        Part::stream_with_length(Body::wrap_stream(chunks), self.size())
    }

    async fn verify_file(&self, file: &File, expected: &AttachmentFileMetadata) -> Result<()> {
        let metadata = file
            .metadata()
            .await
            .map_err(|error| self.read_error(error))?;
        if *expected != AttachmentFileMetadata::from(&metadata) {
            return Err(Error::AttachmentChanged {
                filename: self.filename.clone(),
            });
        }
        Ok(())
    }

    fn read_error(&self, source: std::io::Error) -> Error {
        Error::AttachmentRead {
            filename: self.filename.clone(),
            source: source.into(),
        }
    }
}

fn message_path(channel: &ChannelId, message: &MessageId) -> String {
    format!(
        "/channels/{}/messages/{}",
        channel.as_str(),
        message.as_str()
    )
}

/// Where this account's reaction of `emoji` on `message` lives.
fn reaction_path(channel: &ChannelId, message: &MessageId, emoji: &ReactionEmoji) -> String {
    format!(
        "/channels/{}/messages/{}/reactions/{}/@me",
        channel.as_str(),
        message.as_str(),
        emoji.path_segment()
    )
}

fn messages_path(channel: &ChannelId, page: MessagePage<'_>, limit: usize) -> String {
    let mut path = format!("/channels/{}/messages?limit={limit}", channel.as_str());
    let (key, id) = match page {
        MessagePage::Latest => return path,
        MessagePage::Before(id) => ("before", id),
        MessagePage::After(id) => ("after", id),
        MessagePage::Around(id) => ("around", id),
    };
    path.push_str(&format!("&{key}={}", id.as_str()));
    path
}

fn preview_path(stream: &StreamKey) -> String {
    format!("/streams/{}/preview", stream.as_str())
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
    use futures::TryStreamExt as _;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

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
    fn animated_banners_come_as_a_still_and_a_gif() {
        let profile: Profile = serde_json::from_value(json!({
            "user": {"id": "1", "username": "aria"},
            "user_profile": {"bio": null, "pronouns": null, "banner": "a_moves", "accent_color": null},
            "guild_member": null, "guild_member_profile": null,
        }))
        .expect("profile");
        let guild = serde_json::from_value(json!("9")).expect("guild");
        let banner = Media::new("https://media.test/")
            .profile_banner(&profile, Some(&guild))
            .expect("a banner");
        assert_eq!(
            banner.still,
            "https://media.test/banners/1/a_moves.webp?size=600&animated=false"
        );
        assert_eq!(
            banner.animated.as_deref(),
            Some("https://media.test/banners/1/a_moves.gif?size=600")
        );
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

    #[tokio::test]
    async fn multipart_upload_streams_the_file_from_the_start_on_each_attempt() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clip.mp4");
        let data = vec![0xA5; UPLOAD_CHUNK_BYTES as usize + 1];
        std::fs::write(&path, &data).unwrap();
        let metadata = path.metadata().unwrap();
        let upload = AttachmentUpload::new("clip.mp4".into(), "video/mp4", path, &metadata);

        for _ in 0..2 {
            let part = upload.multipart_part().await.unwrap();
            let chunks: Vec<_> = Form::new()
                .part("files[0]", part)
                .into_stream()
                .try_collect()
                .await
                .unwrap();
            assert!(
                chunks
                    .iter()
                    .all(|chunk| chunk.len() <= UPLOAD_CHUNK_BYTES as usize)
            );
            let body: Vec<_> = chunks.into_iter().flatten().collect();
            assert!(body.windows(data.len()).any(|window| window == data));
        }
    }

    #[tokio::test]
    async fn multipart_upload_refuses_a_replaced_or_missing_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        std::fs::write(&path, b"old").unwrap();
        let metadata = path.metadata().unwrap();
        let upload =
            AttachmentUpload::new("notes.txt".into(), "text/plain", path.clone(), &metadata);

        let replacement = directory.path().join("replacement.txt");
        std::fs::write(&replacement, b"new").unwrap();
        std::fs::rename(replacement, &path).unwrap();
        assert!(matches!(
            upload.multipart_part().await,
            Err(Error::AttachmentChanged { .. })
        ));

        std::fs::remove_file(path).unwrap();
        assert!(matches!(
            upload.multipart_part().await,
            Err(Error::AttachmentRead { source, .. }) if source.kind() == std::io::ErrorKind::NotFound
        ));
    }

    #[tokio::test]
    async fn multipart_upload_reports_changes_after_opening() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        std::fs::write(&path, b"old").unwrap();
        let metadata = path.metadata().unwrap();
        let upload =
            AttachmentUpload::new("notes.txt".into(), "text/plain", path.clone(), &metadata);
        let part = upload.multipart_part().await.unwrap();

        std::fs::write(path, b"now longer").unwrap();
        let result = Form::new()
            .part("files[0]", part)
            .into_stream()
            .try_collect::<Vec<_>>()
            .await;
        let error = Error::from(result.unwrap_err());
        assert!(matches!(error, Error::Network(_)));
        let error = Error::from_upload_request(error);
        assert!(matches!(error, Error::AttachmentChanged { .. }));
        assert_eq!(
            error.to_string(),
            "Attachment notes.txt changed since it was selected. Remove and attach it again."
        );
    }

    #[tokio::test]
    async fn multipart_upload_reuses_clipboard_bytes_on_retry() {
        let bytes = b"\x89PNG\r\n\x1a\n";
        let upload =
            AttachmentUpload::from_bytes("clipboard.png".into(), "image/png", bytes.to_vec());
        upload.validate_for_upload().await.unwrap();
        for _ in 0..2 {
            let part = upload.multipart_part().await.unwrap();
            let body = Form::new()
                .part("files[0]", part)
                .into_stream()
                .try_collect::<Vec<_>>()
                .await
                .unwrap()
                .concat();
            assert!(body.windows(bytes.len()).any(|part| part == bytes));
            assert!(
                body.windows(b"image/png".len())
                    .any(|part| part == b"image/png")
            );
        }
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
        crate::runtime::RUNTIME.block_on(async {
            let client = Client::connect(&origin).await.unwrap();
            let auth = client.resume("local-test").await.unwrap();
            let resolve = |config: Arc<LimitConfig>| {
                crate::api::ShareLimits::from_rules(&config.matching(&auth.user.traits, &[]))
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
        crate::runtime::RUNTIME.block_on(async {
            let client = Client::connect(&origin).await.unwrap();
            let session = client.session("local-test").unwrap();
            let target = UserId::new("42");
            let relationship = session.send_friend_request(&target).await.unwrap();
            assert_eq!(relationship.id, target);
            assert!(matches!(
                relationship.kind,
                crate::api::RelationshipKind::Outgoing
            ));
            let channel = session.open_direct_message(&target).await.unwrap();
            assert_eq!(channel.id.as_str(), "43");
            assert_eq!(channel.kind, crate::api::ChannelKind::DirectMessage);
            assert_eq!(channel.recipients[0].id, target);
            session.close_direct_message(&channel.id).await.unwrap();
        });
        server.join().unwrap();
    }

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
        crate::runtime::RUNTIME.block_on(async {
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
