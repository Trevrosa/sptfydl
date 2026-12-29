//! This module contains code for searching youtube music and parsing its responses.
//!
//! Most of the code is translated from [sigma67/ytmusicapi](https://github.com/sigma67/ytmusicapi).

#![allow(clippy::items_after_statements)]

/// Low-level parsing primitives.
pub mod parsing;

use std::{
    sync::{LazyLock, OnceLock},
    time::{Duration, Instant},
};

use jiff::Timestamp;
use regex::Regex;
use reqwest::{Response, StatusCode, header::HeaderMap};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::{sync::OnceCell, time::sleep};
use tracing::{debug, trace, warn};

use crate::{
    client::{self, Client, RequestBuilder},
    ytmusic::auth::Browser,
};

const SEARCH_API: &str = "https://music.youtube.com/youtubei/v1/search";
const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:88.0) Gecko/20100101 Firefox/88.0";

#[derive(Error, Debug)]
pub enum Error {
    #[error("failed to send request")]
    Request(#[from] client::Error),
    #[error("ytm search endpoint was not successful")]
    Response(Response),
    #[error("failed to deserialize response as json")]
    Json(reqwest::Error),
    #[error("failed to parse results")]
    Parse,
    #[error("got no results")]
    Empty,
}

/// Search `query` with `auth` with an optional filter. Parses using [`parsing::parse_results`].
///
/// # Errors
///
/// See [`search::Error`](enum@Error).
pub async fn search(
    query: impl AsRef<str>,
    filter: Option<SearchFilter>,
    auth: &Browser,
    client: impl Client,
) -> Result<Vec<parsing::SearchResult>, Error> {
    let resp = raw_search(query, filter, auth, client).await?;

    if !resp.status().is_success() {
        return Err(Error::Response(resp));
    }

    let results = resp.json().await.map_err(Error::Json)?;
    let mut results = parsing::parse_results(&results).ok_or(Error::Parse)?;
    if results.is_empty() {
        return Err(Error::Empty);
    }
    results[0].title.push_str("Best Result");

    Ok(results)
}

/// Search `query` with `auth` with an optional filter, retrying `retries` times. Parses using [`parsing::parse_results`].
///
/// Returns `None` if no results could be found after `retries` retries.
pub async fn search_retrying(
    query: &str,
    auth: &Browser,
    retries: usize,
    client: impl Client,
    retry_delay: Duration,
) -> Option<Vec<parsing::SearchResult>> {
    for attempt in 0..retries {
        if attempt > 0 {
            sleep(retry_delay).await;
        }

        let filter = if attempt > 0 {
            None
        } else {
            Some(SearchFilter::Songs)
        };

        let searched = search(query, filter, auth, client).await;

        let results = match searched {
            Ok(searched) => searched,
            Err(err) => match err {
                Error::Request(err) => {
                    if retries > 0 {
                        warn!("{err}, retrying in {retry_delay:?}");
                    }
                    continue;
                }
                Error::Response(resp) => {
                    warn!(
                        "ytm api search endpoint failed with {}: {:?}",
                        resp.status(),
                        resp.text().await
                    );
                    continue;
                }
                Error::Json(err) => {
                    if retries > 0 {
                        warn!(
                            "couldnt deserialize response as json, retrying in {retry_delay:?}: {err}"
                        );
                    }
                    continue;
                }
                Error::Parse => {
                    if retries > 0 {
                        warn!("couldnt parse search results, retrying in {retry_delay:?}");
                    }
                    continue;
                }
                Error::Empty => {
                    if retries > 0 {
                        warn!("search results were empty, retrying in {retry_delay:?}");
                    }
                    continue;
                }
            },
        };

        return Some(results);
    }

    None
}

// TODO: allow refreshing the oncecell values?
// TODO: can remove need for cloning headers by creating a client with default headers
/// Search youtube music by `query`, using authentication `auth`.
///
/// This returns a raw [`Response`]; you can either parse it yourself, or use the more friendly [`search`] that parses it for you.
///
/// # Errors
///
/// This function fails if we fail to send the request to ytmusic.
///
/// # Panics
///
/// This function panics if we fail to [`get_base`] or to [`parse_visitor_id`].
pub async fn raw_search(
    query: impl AsRef<str>,
    filter: Option<SearchFilter>,
    auth: &Browser,
    client: impl Client,
) -> client::Result<Response> {
    // queries with quotes in it don't seem to work
    let query = query.as_ref().replace('"', "");

    // the json payload
    let mut body: Value = BASE_CONTEXT.clone();

    if let Value::Object(ref mut map) = body {
        map.insert("query".to_string(), Value::String(query.clone()));
        if let Some(filter) = filter {
            map.insert(
                "filter".to_string(),
                Value::String(filter.param().to_string()),
            );
        }
    }

    static BASE_RESP: OnceCell<String> = OnceCell::const_new();
    let base_resp = BASE_RESP
        .get_or_init(async || get_base(client).await.unwrap().text().await.unwrap())
        .await;

    // we want to copy the cookies youtube music sends us and keep them.
    static COOKIES: OnceCell<String> = OnceCell::const_new();
    let cookies = COOKIES
        .get_or_init(async || {
            let mut cookies = "SOCS=CAI".to_string();

            for (_n, v) in get_base(client)
                .await
                .unwrap()
                .headers()
                .iter()
                .filter(|(n, _v)| n.as_str() == "set-cookie")
            {
                let cookie_str = v.to_str().unwrap().split(';').next().unwrap();
                cookies += "; ";
                cookies += cookie_str;
            }

            debug!("saved cookies");
            cookies
        })
        .await;

    static VISITOR_ID: OnceLock<String> = OnceLock::new();
    let visitor_id = VISITOR_ID.get_or_init(|| parse_visitor_id(base_resp).unwrap());

    let resp = client
        .post(SEARCH_API)
        .json(&body)
        // https://github.com/sigma67/ytmusicapi//blob/14a575e1685c21474e03461cbcccc1bdff44b47e/ytmusicapi/ytmusic.py#L169
        .header("Authentication", auth.as_ref())
        // https://github.com/sigma67/ytmusicapi//blob/fe95f5974efd7ba8b87ba030a1f528afe41a5a31/ytmusicapi/constants.py#L3
        .query(&[("alt", "json")])
        .headers(BASE_HEADERS.clone())
        .header("Cookie", cookies)
        // https://github.com/sigma67/ytmusicapi//blob/14a575e1685c21474e03461cbcccc1bdff44b47e/ytmusicapi/ytmusic.py#L164
        .header("X-Goog-Visitor-Id", visitor_id)
        // // https://github.com/sigma67/ytmusicapi//blob/14a575e1685c21474e03461cbcccc1bdff44b47e/ytmusicapi/ytmusic.py#L180
        // .header("X-Goog-Request-Time", Utc::now().timestamp().to_string())
        .send()
        .await?;

    Ok(resp)
}

// https://github.com/sigma67/ytmusicapi/blob/21445ca6f3bff83fc4f4f4546fc316710f517731/ytmusicapi/mixins/search.py#L146
#[derive(Debug, Clone, Copy)]
pub enum SearchFilter {
    Playlists,
    Songs,
    Videos,
    Albums,
}

impl SearchFilter {
    /// Get the filter param for `self`
    ///
    /// <https://github.com/sigma67/ytmusicapi/blob/21445ca6f3bff83fc4f4f4546fc316710f517731/ytmusicapi/parsers/search.py#L283>
    fn param(self) -> &'static str {
        match self {
            SearchFilter::Albums => "Ig",
            SearchFilter::Playlists => "Io",
            SearchFilter::Songs => "II",
            SearchFilter::Videos => "IQ",
        }
    }
}

/// The base context object that youtube music requires in order for api calls to work.
///
/// <https://github.com/sigma67/ytmusicapi//blob/a979691bb03c1cb5e7e39985bbd4014187940d68/ytmusicapi/helpers.py#L30>
static BASE_CONTEXT: LazyLock<Value> = LazyLock::new(|| {
    // time.strftime("%Y%m%d", time.gmtime())
    let now = Timestamp::now().strftime("%Y%m%d").to_string();
    let client_version = format!("1.{now}.01.00");

    json!({
        "context": {
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": client_version,
                "hl": "en"
            },
            "user": {}
        }
    })
});

/// The base headers that youtube music requires in order for api calls to work.
///
/// <https://github.com/sigma67/ytmusicapi//blob/a979691bb03c1cb5e7e39985bbd4014187940d68/ytmusicapi/helpers.py#L17>
static BASE_HEADERS: LazyLock<HeaderMap> = LazyLock::new(|| {
    let mut headers = HeaderMap::new();

    headers.insert("Accept", "*/*".parse().unwrap());
    headers.insert("Accept-Encoding", "gzip, deflate".parse().unwrap());
    // headers.insert("Content-Encoding", "gzip".parse().unwrap());
    headers.insert("Origin", "https://music.youtube.com".parse().unwrap());
    headers.insert("X-Origin", "https://music.youtube.com".parse().unwrap());
    headers.insert("Referer", "https://music.youtube.com".parse().unwrap());
    headers.insert("User-Agent", USER_AGENT.parse().unwrap());

    headers
});

/// Errors that may happen when getting the base request.
#[derive(Error, Debug)]
pub enum BaseRequestError {
    #[error("failed to send request")]
    Request(#[from] client::Error),
    #[error("music.youtube.com gave {status}: {text:#?}")]
    Response {
        status: StatusCode,
        text: client::Result<String>,
    },
}

/// Send a get request to the base youtube music url.
///
/// # Errors
///
/// See [`BaseRequestError`].
pub async fn get_base(client: impl Client) -> Result<Response, BaseRequestError> {
    trace!("sending normal req to ytm");

    let resp = client
        .get("https://music.youtube.com")
        .headers(BASE_HEADERS.clone())
        .header("Cookie", "SOCS=CAI")
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(BaseRequestError::Response {
            status: resp.status(),
            text: resp.text().await.map_err(client::Error::Reqwest),
        });
    }

    Ok(resp)
}

/// Errors that may happen when parsing a visitor id from a normal response from ytm
#[derive(Error, Debug)]
pub enum ParseVisitorIdError {
    #[error("failed to find cfg blob")]
    NoCfgBlob,
    #[error("failed to find VISITOR_DATA from cfg")]
    NoVisitorData,
    #[error("visitor data was not a string")]
    BadVisitorData,
    #[error("failed to parse cfg blob as json")]
    Json(#[from] serde_json::Error),
}

/// Extract the `X-Goog-Visitor-Id` from a normal response from youtube music.
///
/// # Errors
///
/// See [`ParseVisitorIdError`].
///
/// <https://github.com/sigma67/ytmusicapi//blob/a979691bb03c1cb5e7e39985bbd4014187940d68/ytmusicapi/helpers.py#L42>
#[allow(clippy::missing_panics_doc, reason = "regex valid")]
pub fn parse_visitor_id(resp: &str) -> Result<String, ParseVisitorIdError> {
    use ParseVisitorIdError::{BadVisitorData, NoCfgBlob, NoVisitorData};

    let start = Instant::now();

    // original: r"ytcfg\.set\s*\(\s*({.+?})\s*\)\s*;"
    // use (?s) to match across lines
    let re = Regex::new(r"ytcfg\.set\s*\(\s*(\{.+?\})\s*\)\s*;").unwrap();

    trace!("finding ytcfg blob");
    let cfg_blob = re
        .captures(resp)
        .and_then(|cap| cap.get(1))
        .map(|m| m.as_str())
        .ok_or(NoCfgBlob)?;

    trace!("parsing it as json");
    let cfg: Value = serde_json::from_str(cfg_blob)?;

    let Some(visitor_id) = cfg.get("VISITOR_DATA") else {
        return Err(NoVisitorData);
    };

    debug!("found visitor id! (took {:?})", start.elapsed());
    Ok(visitor_id.as_str().ok_or(BadVisitorData)?.to_string())
}
