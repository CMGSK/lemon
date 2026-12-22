#[macro_use]
mod base_url;
mod error;
mod gateway;
mod rest;

pub use error::{ApiError, Error, Result};
pub use gateway::{
    Gateway, GatewayEvent, GuildVoiceStates, MemberSearch, MessageEvent, VoiceServer, VoiceSession,
};
pub use rest::{
    AttachmentUpload, Authenticated, CaptchaError, Client, ImageUrls, LoginOutcome, Media,
    MessagePage, Session, TotpChallenge, login_page,
};
