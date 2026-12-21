use std::error::Error as _;
use std::fmt;
use std::sync::Arc;

use serde::Deserialize;

use super::CaptchaError;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    EmojiImport(String),
    #[error("Couldn't reach the server: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Couldn't read attachment {filename}: {source}")]
    AttachmentRead {
        filename: String,
        source: Arc<std::io::Error>,
    },
    #[error("Attachment {filename} changed since it was selected. Remove and attach it again.")]
    AttachmentChanged { filename: String },
    #[error("{origin} doesn't look like a Fluxer instance")]
    NotAnInstance { origin: String },
    #[error("The server answered {0}")]
    Status(reqwest::StatusCode),
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error("Couldn't solve the captcha: {0}")]
    Captcha(#[from] CaptchaError),
    #[error("Your session has expired. Sign in again.")]
    SessionExpired,
    #[error("The server sent an unusable session token")]
    InvalidToken(#[from] reqwest::header::InvalidHeaderValue),
    #[error(
        "This account only allows security keys for two-factor sign-in, which lemon doesn't support yet."
    )]
    WebAuthnOnly,
    #[error("The request stopped unexpectedly: {0}")]
    Interrupted(#[from] tokio::task::JoinError),
}

impl Error {
    /// Recover local attachment errors that reqwest wraps while streaming a
    /// multipart request, without changing how other requests handle errors.
    pub(super) fn from_upload_request(error: Self) -> Self {
        let Self::Network(request) = &error else {
            return error;
        };
        let mut source = request.source();
        while let Some(cause) = source {
            match cause.downcast_ref::<Self>() {
                Some(Self::AttachmentRead { filename, source }) => {
                    return Self::AttachmentRead {
                        filename: filename.clone(),
                        source: source.clone(),
                    };
                }
                Some(Self::AttachmentChanged { filename }) => {
                    return Self::AttachmentChanged {
                        filename: filename.clone(),
                    };
                }
                _ => {}
            }
            source = cause.source();
        }
        error
    }
}

#[derive(Debug, Deserialize, thiserror::Error)]
pub struct ApiError {
    code: Option<String>,
    pub message: String,
    #[serde(default)]
    pub errors: Vec<FieldError>,
    pub(crate) altcha_challenge: Option<Box<altcha::Challenge>>,
}

#[derive(Debug, Deserialize)]
pub struct FieldError {
    pub path: String,
    pub message: String,
    pub code: Option<String>,
}

impl ApiError {
    fn has_field_code(&self, code: &str) -> bool {
        self.errors
            .iter()
            .any(|error| error.code.as_deref() == Some(code))
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.has_field_code("INVALID_LOGIN_OR_PASSWORD") {
            return f.write_str("Wrong username or password.");
        }
        // Thank you, Fluxer, not misleading at all (ref. https://docs.fluxer.com/http-api/errors/)
        if self.code.as_deref() == Some("NO_USERS_WITH_FLUXERTAG_EXIST") {
            return f.write_str("No user found with that username or tag.");
        }
        match self.errors.as_slice() {
            [] => f.write_str(&self.message),
            errors => {
                for (index, error) in errors.iter().enumerate() {
                    if index > 0 {
                        f.write_str("\n")?;
                    }
                    write!(f, "{}: {}", error.path, error.message)?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn api_error(body: serde_json::Value) -> ApiError {
        serde_json::from_value(body).expect("valid error body")
    }

    #[test]
    fn wrong_credentials_read_as_one_sentence() {
        let error = api_error(json!({
            "code": "INVALID_FORM_BODY",
            "message": "Input Validation Error",
            "errors": [
                {"path": "login", "message": "Invalid login or password", "code": "INVALID_LOGIN_OR_PASSWORD"},
                {"path": "password", "message": "Invalid login or password", "code": "INVALID_LOGIN_OR_PASSWORD"},
            ],
        }));
        assert_eq!(error.to_string(), "Wrong username or password.");
    }

    #[test]
    fn a_missing_friend_target_does_not_report_too_many_users() {
        let error = api_error(json!({
            "code": "NO_USERS_WITH_FLUXERTAG_EXIST",
            "message": "There are too many users with this username",
        }));
        assert_eq!(
            error.to_string(),
            "No user found with that username or tag."
        );
    }

    #[test]
    fn other_errors_show_the_server_message() {
        let error = api_error(json!({"code": "RATE_LIMITED", "message": "Slow down."}));
        assert_eq!(error.to_string(), "Slow down.");
    }
}
