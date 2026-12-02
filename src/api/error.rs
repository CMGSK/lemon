use std::fmt;

use serde::Deserialize;

use super::CaptchaError;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Couldn't reach the server: {0}")]
    Network(#[from] reqwest::Error),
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

#[derive(Debug, Deserialize, thiserror::Error)]
pub struct ApiError {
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
    fn other_errors_show_the_server_message() {
        let error = api_error(json!({"code": "RATE_LIMITED", "message": "Slow down."}));
        assert_eq!(error.to_string(), "Slow down.");
    }
}
