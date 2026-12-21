//! Signing in with a password, a captcha when the server asks for one, and
//! a TOTP code when the account has one.

mod captcha;
mod login;

use std::sync::Arc;

use reqwest::Method;

use fluxer_model::User;

use super::{Client, Session, parse};
use crate::{ApiError, Error, Result};
pub use captcha::CaptchaError;
use login::{LoginRequest, LoginResponse, TokenResponse, TotpRequest};

const CAPTCHA_HEADER: &str = "x-captcha-token";
/// The server sends a new challenge when it rejects a token. Stop after
/// solving this many.
const MAX_CAPTCHAS: usize = 2;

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

impl Client {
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
