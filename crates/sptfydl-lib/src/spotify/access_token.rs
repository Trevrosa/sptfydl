use std::cmp::Ordering;

use base64::{Engine, engine::GeneralPurpose};
use jiff::{Timestamp, ToSpan, ZonedDateTime, tz::TimeZone};

use serde::{Deserialize, Serialize};
use tracing::{error, info};

use crate::client::{Client, RequestBuilder};

/// A [spotify access token](https://developer.spotify.com/personal/documentation/web-api/concepts/access-token).
///
/// Before use, always check for its validity with [`Self::expired`]. If it is expired,
/// you can get a new one using oauth client credentials with [`Self::get`].
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct AccessToken {
    #[allow(clippy::struct_field_names)]
    access_token: String,
    token_type: String,
    /// seconds
    expires_in: u64,
    granted: Option<ZonedDateTime>,
}

impl AsRef<str> for AccessToken {
    fn as_ref(&self) -> &str {
        &self.access_token
    }
}

impl From<AccessToken> for String {
    fn from(val: AccessToken) -> Self {
        val.access_token
    }
}

impl AccessToken {
    /// Get a new [`AccessToken`] with client credentials.
    ///
    /// <https://developer.spotify.com/documentation/web-api/tutorials/client-credentials-flow>
    pub async fn get(id: &str, secret: &str, client: impl Client) -> Option<Self> {
        const AUTH_REQ: &str = "https://accounts.spotify.com/api/token";
        const BASE64: GeneralPurpose = base64::engine::general_purpose::STANDARD;

        let auth = BASE64.encode(format!("{id}:{secret}"));

        let resp = client
            .post(AUTH_REQ)
            .header("Authorization", format!("Basic {auth}"))
            .form(&[("grant_type", "client_credentials")])
            .send()
            .await;
        let resp = match resp {
            Ok(resp) => resp,
            Err(err) => {
                error!("{err}");
                return None;
            }
        };

        if !resp.status().is_success() {
            error!(
                "failed to request access token: `{}`",
                resp.text()
                    .await
                    .as_deref()
                    .unwrap_or("failed to read body")
            );
            return None;
        }

        let Ok(mut resp) = resp.json::<AccessToken>().await else {
            return None;
        };
        resp.granted = Some(Timestamp::now().to_zoned_datetime(TimeZone::UTC));

        info!(
            "got access token `{}`, expiring in {} secs",
            resp.token_type, resp.expires_in
        );

        Some(resp)
    }

    /// Returns whether the access token is expired.
    #[must_use]
    #[allow(
        clippy::missing_panics_doc,
        reason = "see `ZonedDateTime::until`'s docs"
    )]
    pub fn expired(&self) -> bool {
        let now = Timestamp::now().to_zoned_datetime(TimeZone::UTC);
        self.granted.as_ref().is_none_or(|g| {
            let granted = g.until(&now).unwrap();
            let expires = self.expires_in.cast_signed().seconds();
            granted.compare(expires).is_ok_and(Ordering::is_gt)
        })
    }
}

#[cfg(test)]
mod test {
    use jiff::{ToSpan, ZonedDateTime};

    use super::AccessToken;

    #[test]
    fn expiry() {
        let granted = ZonedDateTime::now();

        let mut token = AccessToken {
            access_token: "d".to_string(),
            expires_in: 3600,
            granted: Some(granted.clone()),
            token_type: "Bearer".to_string(),
        };

        assert!(!token.expired());

        token.granted = Some(granted - (token.expires_in + 1).cast_signed().second());

        assert!(token.expired());
    }
}
