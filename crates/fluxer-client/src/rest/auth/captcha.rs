use altcha::{Challenge, Payload, SolveChallengeOptions};
use base64::{Engine as _, engine::general_purpose::STANDARD};

#[derive(Debug, thiserror::Error)]
pub enum CaptchaError {
    #[error(transparent)]
    Altcha(#[from] altcha::Error),
    #[error("no solution found before the time limit")]
    TimedOut,
    #[error("the solver stopped unexpectedly: {0}")]
    Interrupted(#[from] tokio::task::JoinError),
}

pub(super) async fn solve(challenge: Challenge) -> Result<String, CaptchaError> {
    tokio::task::spawn_blocking(move || solve_blocking(challenge)).await?
}

fn solve_blocking(challenge: Challenge) -> Result<String, CaptchaError> {
    let solution = altcha::solve_challenge(SolveChallengeOptions::new(&challenge))?
        .ok_or(CaptchaError::TimedOut)?;
    let payload = serde_json::to_string(&Payload {
        challenge,
        solution,
    })
    .map_err(altcha::Error::from)?;
    Ok(STANDARD.encode(payload))
}

#[cfg(test)]
mod tests {
    use altcha::{CreateChallengeOptions, VerifySolutionOptions};

    use super::*;

    const SECRET: &str = "test-secret";

    #[test]
    fn token_carries_a_solution_the_server_accepts() {
        let challenge = altcha::create_challenge(CreateChallengeOptions {
            cost: 100,
            counter: Some(7),
            hmac_signature_secret: Some(SECRET.into()),
            ..Default::default()
        })
        .expect("challenge");

        let token = solve_blocking(challenge).expect("solved");

        let json = STANDARD.decode(token).expect("base64");
        let payload: Payload = serde_json::from_slice(&json).expect("payload");
        let verdict = altcha::verify_solution(VerifySolutionOptions::new(
            &payload.challenge,
            &payload.solution,
            SECRET,
        ))
        .expect("verify");
        assert!(verdict.verified);
    }
}
