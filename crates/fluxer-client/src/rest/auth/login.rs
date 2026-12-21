use serde::{Deserialize, Serialize};

use fluxer_model::User;

#[derive(Debug, Serialize)]
pub(super) struct LoginRequest<'a> {
    pub login: &'a str,
    pub password: &'a str,
}

#[derive(Debug, Serialize)]
pub(super) struct TotpRequest<'a> {
    pub code: &'a str,
    pub ticket: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum LoginResponse {
    Mfa(MfaRequired),
    Token(TokenResponse),
}

#[derive(Debug, Deserialize)]
pub(super) struct MfaRequired {
    pub ticket: String,
    pub totp: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct TokenResponse {
    pub token: String,
    pub user: User,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn login_response_tells_mfa_from_token() {
        let mfa: LoginResponse = serde_json::from_value(json!({
            "mfa": true, "ticket": "t", "allowed_methods": ["totp"],
            "totp": true, "webauthn": false, "backup_codes": true,
        }))
        .expect("mfa response");
        assert!(matches!(
            mfa,
            LoginResponse::Mfa(MfaRequired { totp: true, .. })
        ));

        let token: LoginResponse = serde_json::from_value(json!({
            "token": "flx_x", "user_id": "1", "user": {"id": "1", "username": "ame"},
        }))
        .expect("token response");
        assert!(matches!(token, LoginResponse::Token(_)));
    }
}
