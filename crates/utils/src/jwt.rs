use chrono::{DateTime, Utc};
use jsonwebtoken::dangerous::insecure_decode;
use serde::Deserialize;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum TokenClaimsError {
    #[error("failed to decode JWT: {0}")]
    Decode(#[from] jsonwebtoken::errors::Error),
    #[error("missing `exp` claim in token")]
    MissingExpiration,
    #[error("invalid `exp` value `{0}`")]
    InvalidExpiration(i64),
    #[error("missing `sub` claim in token")]
    MissingSubject,
    #[error("invalid `sub` value: {0}")]
    InvalidSubject(String),
}

#[derive(Debug, Deserialize)]
struct ExpClaim {
    exp: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct SubClaim {
    sub: Option<String>,
}

/// Extract the expiration timestamp from a JWT without verifying its signature.
pub fn extract_expiration(token: &str) -> Result<DateTime<Utc>, TokenClaimsError> {
    let data = insecure_decode::<ExpClaim>(token)?;
    let exp = data.claims.exp.ok_or(TokenClaimsError::MissingExpiration)?;
    DateTime::from_timestamp(exp, 0).ok_or(TokenClaimsError::InvalidExpiration(exp))
}

/// Extract the subject (user ID) from a JWT without verifying its signature.
pub fn extract_subject(token: &str) -> Result<Uuid, TokenClaimsError> {
    let data = insecure_decode::<SubClaim>(token)?;
    let sub = data.claims.sub.ok_or(TokenClaimsError::MissingSubject)?;
    Uuid::parse_str(&sub).map_err(|_| TokenClaimsError::InvalidSubject(sub))
}

#[cfg(test)]
mod tests {
    use chrono::{Datelike, Timelike};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::{TokenClaimsError, extract_expiration, extract_subject};

    const USER: &str = "11111111-1111-4111-8111-111111111111";

    /// Build a token whose signature cannot verify. Callers read IdP tokens
    /// they did not sign, so a check against this test key would be a regression.
    fn token_with_signature(claims: &Value, signature: &str) -> String {
        let signed = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
            claims,
            &jsonwebtoken::EncodingKey::from_secret(b"test-only"),
        )
        .expect("encode claims");
        let (message, _) = signed.rsplit_once('.').expect("jwt has a signature part");
        format!("{message}.{signature}")
    }

    fn token(claims: &Value) -> String {
        token_with_signature(claims, "not-a-signature")
    }

    #[test]
    fn expiration_is_unix_seconds_and_ignores_the_signature() {
        let claims = json!({
            "sub": USER,
            "iss": "https://idp.example",
            "exp": 1_700_000_000_i64,
        });
        let exp = extract_expiration(&token(&claims)).unwrap();
        assert_eq!(exp.timestamp(), 1_700_000_000);
        assert_eq!(
            (
                exp.year(),
                exp.month(),
                exp.day(),
                exp.hour(),
                exp.minute(),
                exp.second()
            ),
            (2023, 11, 14, 22, 13, 20)
        );

        let epoch = extract_expiration(&token(&json!({"exp": 0}))).unwrap();
        assert_eq!(epoch.timestamp(), 0);
        assert_eq!((epoch.year(), epoch.month(), epoch.day()), (1970, 1, 1));

        let unsigned = token_with_signature(&claims, "");
        assert_eq!(
            extract_expiration(&unsigned).unwrap().timestamp(),
            1_700_000_000
        );
        assert_eq!(
            extract_subject(&unsigned).unwrap(),
            Uuid::parse_str(USER).unwrap()
        );
    }

    #[test]
    fn missing_mistyped_or_unrepresentable_exp_is_rejected() {
        assert!(matches!(
            extract_expiration(&token(&json!({"sub": USER}))),
            Err(TokenClaimsError::MissingExpiration)
        ));
        assert!(matches!(
            extract_expiration(&token(&json!({"exp": null}))),
            Err(TokenClaimsError::MissingExpiration)
        ));
        assert!(matches!(
            extract_expiration(&token(&json!({"exp": "1700000000"}))),
            Err(TokenClaimsError::Decode(_))
        ));
        assert!(matches!(
            extract_expiration(&token(&json!({"exp": 1.5}))),
            Err(TokenClaimsError::Decode(_))
        ));

        match extract_expiration(&token(&json!({"exp": i64::MAX}))) {
            Err(TokenClaimsError::InvalidExpiration(value)) => assert_eq!(value, i64::MAX),
            other => panic!("expected an exp chrono cannot represent, got {other:?}"),
        }
    }

    #[test]
    fn subject_must_be_a_uuid_and_is_not_trimmed() {
        let parsed = Uuid::parse_str(USER).unwrap();
        assert_eq!(
            extract_subject(&token(&json!({"sub": USER, "exp": 1_700_000_000_i64}))).unwrap(),
            parsed
        );
        assert_eq!(
            extract_subject(&token(&json!({"sub": USER.to_ascii_uppercase()}))).unwrap(),
            parsed
        );

        for raw in [
            "",
            "user-123",
            " 11111111-1111-4111-8111-111111111111",
            "11111111-1111-4111-8111-111111111111 ",
        ] {
            match extract_subject(&token(&json!({"sub": raw}))) {
                Err(TokenClaimsError::InvalidSubject(got)) => assert_eq!(got, raw),
                other => panic!("expected invalid sub {raw:?}, got {other:?}"),
            }
        }

        assert!(matches!(
            extract_subject(&token(&json!({"exp": 1}))),
            Err(TokenClaimsError::MissingSubject)
        ));
        assert!(matches!(
            extract_subject(&token(&json!({"sub": null}))),
            Err(TokenClaimsError::MissingSubject)
        ));
        assert!(matches!(
            extract_subject(&token(&json!({"sub": 11111111}))),
            Err(TokenClaimsError::Decode(_))
        ));
    }

    #[test]
    fn a_value_that_is_not_a_jwt_does_not_yield_claims() {
        for raw in ["", "abc", "a.b", "a.b.c.d"] {
            assert!(
                matches!(extract_expiration(raw), Err(TokenClaimsError::Decode(_))),
                "{raw:?}"
            );
            assert!(
                matches!(extract_subject(raw), Err(TokenClaimsError::Decode(_))),
                "{raw:?}"
            );
        }

        let list = token(&json!(["not", "claims"]));
        assert!(matches!(
            extract_expiration(&list),
            Err(TokenClaimsError::Decode(_))
        ));
        assert!(matches!(
            extract_subject(&list),
            Err(TokenClaimsError::Decode(_))
        ));
    }
}
