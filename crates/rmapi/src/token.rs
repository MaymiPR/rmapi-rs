//! Reading the claims of a user token. The signature is not checked: the token is only used to see who it belongs to
//! and when it expires, and the cloud checks it on every request.

use base64::Engine;
use serde::Deserialize;

/// The claims rmapi uses.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Claims {
    /// Expiry time, in seconds since the Unix epoch.
    #[serde(default)]
    pub exp: Option<i64>,
    /// The account profile (`auth0-profile`).
    #[serde(default, rename = "auth0-profile")]
    pub profile: Option<Profile>,
    /// The token's scopes, as one string.
    #[serde(default)]
    pub scopes: Option<String>,
}

/// The account profile inside a user token.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Profile {
    /// The account's user id.
    #[serde(default, rename = "UserID")]
    pub user_id: Option<String>,
    /// The account's e-mail address.
    #[serde(default, rename = "Email")]
    pub email: Option<String>,
}

impl Claims {
    /// Parses the payload of a JWT.
    pub fn parse(token: &str) -> Option<Claims> {
        let payload = token.split('.').nth(1)?;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// True when the token has an expiry that is less than `margin` seconds away from `now`.
    pub fn expired(&self, now: i64, margin: i64) -> bool {
        self.exp.is_some_and(|exp| exp - margin <= now)
    }

    /// The account's e-mail address, when the token has one.
    pub fn email(&self) -> Option<&str> {
        self.profile.as_ref().and_then(|p| p.email.as_deref())
    }
}

/// Seconds since the Unix epoch.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(claims: &str) -> String {
        let e = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        format!("{}.{}.sig", e.encode(r#"{"alg":"HS256"}"#), e.encode(claims))
    }

    #[test]
    fn reads_expiry_and_email() {
        let c =
            Claims::parse(&jwt(r#"{"exp":100,"auth0-profile":{"Email":"a@example.com"},"scopes":"sync:tortoise"}"#))
                .unwrap();
        assert_eq!(c.email(), Some("a@example.com"));
        assert!(!c.expired(10, 60));
        assert!(c.expired(50, 60));
        assert!(c.expired(100, 0));
    }

    #[test]
    fn no_expiry_never_expires() {
        let c = Claims::parse(&jwt("{}")).unwrap();
        assert!(!c.expired(i64::MAX - 1, 0));
    }

    #[test]
    fn garbage_is_none() {
        assert!(Claims::parse("not a token").is_none());
        assert!(Claims::parse("a.!!!.c").is_none());
    }
}
