use jiff::Timestamp;
use sha1::{Digest, Sha1};

/// The SAPISIDHASH authentication value.
#[derive(Debug)]
#[repr(transparent)]
pub struct Browser {
    auth: String,
}

impl Browser {
    /// Takes a "__Secure-3PAPISID" cookie value and converts into the corresponding authorization header value.
    ///
    /// <https://github.com/sigma67/ytmusicapi/blob/21445ca6f3bff83fc4f4f4546fc316710f517731/ytmusicapi/helpers.py#L60>
    #[must_use]
    pub fn new(sapisid: &str) -> Self {
        let timestamp = Timestamp::now().as_second();

        let hash = Sha1::digest(format!("{timestamp} {sapisid} https://music.youtube.com"));
        let hash = hex::encode(hash);

        Self {
            auth: format!("SAPISIDHASH {timestamp}_{hash}"),
        }
    }
}

impl AsRef<str> for Browser {
    fn as_ref(&self) -> &str {
        &self.auth
    }
}

impl From<Browser> for String {
    fn from(val: Browser) -> Self {
        val.auth
    }
}

/// Takes a list of headers (or just the Cookie header) and finds the "__Secure-3PAPISID" cookie.
#[must_use]
pub fn parse_cookie(input: &str) -> Option<&str> {
    let cookie = if input.starts_with("Cookie: ") {
        input
    } else {
        input.lines().find(|l| l.starts_with("Cookie: "))?
    };
    let cookie = cookie
        .split(';')
        .find(|cookie| cookie.trim_ascii_start().starts_with("__Secure-3PAPISID"))?;

    cookie.split('=').nth(1)
}
