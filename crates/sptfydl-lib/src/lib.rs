//! sptfydl-lib exposes an API that allows you to to go from a Spotify URL to a list of Youtube URLs to download.
//!
//! # Overview
//!
//! The top-level functions provide a high-level interface for translating spotify objects into URLs, while
//! the [`spotify`] and [`ytmusic`] modules provide lower-level access to the objects and searching mechanisms.
//!
//! The internals of parsing Youtube Music API responses are hidden, but can be accessed by enabling the
//! `parsing-internals` feature flag.
//!
//! The library requires [`tokio`] and a [`reqwest`]-like HTTP client (e.g, [`reqwest_middleware`]).
//!
//! The library uses [`tracing`] by default for logging.
//!
//! [`tracing`]: https://docs.rs/tracing/
//! [`tokio`]: https://docs.rs/tokio/
//! [`reqwest`]: https://docs.rs/reqwest/
//!
//! # Examples
//!
//! Below are simple examples on how to use this library. See the library's corresponding CLI tool
//! [`sptfydl`](https://github.com/Trevrosa/sptfydl/tree/main/crates/sptfydl) for a fuller example of how
//! to use the library.
//!
//! ## Album/Playlist to Youtube URLs
//!
//! ```no_run
//! # use std::error::Error;
//! # use sptfydl_lib::{spotify, ytmusic};
//! # async fn album_urls() -> Result<(), Box<dyn Error>> {
//! use spotify::AccessToken;
//!
//! let url = "https://open.spotify.com/playlist/...";
//!
//! let client = reqwest::Client::new();
//!
//! // don't actually put it in your source code
//! let (oauth_id, oauth_secret) = ("...", "...");
//! let access_token = AccessToken::get(oauth_id, oauth_secret, &client)
//!     .await
//!     .expect("valid credentials");
//!
//! // the Cookie header, also don't put in source code
//! let cookies = "...";
//! let sapsid = ytmusic::auth::parse_cookie(cookies).expect("sapsid present");
//! let yt_auth = ytmusic::auth::Browser::new(sapsid);
//!
//! let extraction = sptfydl_lib::extract(url, &yt_auth, &access_token, &client).await?;
//! dbg!(extraction.name, extraction.tracks);
//! # Ok(())
//! # }
//! ```
//!
//! ## Get Album Metadata
//!
//! ```no_run
//! # use std::{path::Path, error::Error};
//! # use sptfydl_lib::spotify::{search::album, self};
//! # async fn album() -> Result<(), Box<dyn Error>> {
//! use spotify::AccessToken;
//!
//! let url = "https://open.spotify.com/album/...";
//!
//! let client = reqwest::Client::new();
//!
//! // don't actually put it in your source code
//! let (oauth_id, oauth_secret) = ("...", "...");
//! let access_token = AccessToken::get(oauth_id, oauth_secret, &client)
//!     .await
//!     .expect("valid credentials");
//!
//! // note that tracks in `album.tracks()` won't have the album metadata
//! // embedded or external ids,
//! // requiring `spotify::search::track::bulk_promote_tracks`.
//! let album = album::find_album(url, &access_token, &client).await?;
//! dbg!(
//!     &album.name,
//!     album.tracks(),
//!     &album.artists,
//!     album.total_tracks,
//!     &album.release_date,
//!     &album.images,
//! );
//! # Ok(())
//! # }
//! ```
//!
//! ## Get Album Track Metadata
//!
//! ```no_run
//! # use std::{path::Path, error::Error};
//! # use sptfydl_lib::spotify::{search::album::find_album_tracks, self};
//! # async fn album() -> Result<(), Box<dyn Error>> {
//! use spotify::AccessToken;
//!
//! let url = "https://open.spotify.com/album/...";
//!
//! let client = reqwest::Client::new();
//!
//! // don't actually put it in your source code
//! let (oauth_id, oauth_secret) = ("...", "...");
//! let access_token = AccessToken::get(oauth_id, oauth_secret, &client)
//!     .await
//!     .expect("valid credentials");
//!
//! let (tracks, album_name) = find_album_tracks(url, &access_token, &client).await?;
//! dbg!(tracks, album_name);
//! # Ok(())
//! # }
//! ```
//!
//! ## Get Playlist Track Metadata
//!
//! ```no_run
//! # use std::{path::Path, error::Error};
//! # use sptfydl_lib::spotify::{search::playlist::find_playlist_tracks, self};
//! # async fn album() -> Result<(), Box<dyn Error>> {
//! use spotify::AccessToken;
//!
//! let url = "https://open.spotify.com/playlist/...";
//!
//! let client = reqwest::Client::new();
//!
//! // don't actually put it in your source code
//! let (oauth_id, oauth_secret) = ("...", "...");
//! let access_token = AccessToken::get(oauth_id, oauth_secret, &client)
//!     .await
//!     .expect("valid credentials");
//!
//! let (tracks, playlist_name) = find_playlist_tracks(url, &access_token, &client).await?;
//! dbg!(tracks, playlist_name);
//! # Ok(())
//! # }
//! ```
//!
//! ## Tag an existing songfile with Spotify metadata (requires `tagging` feature)
//!
//! ```no_run
//! # use std::{path::Path, error::Error};
//! # use sptfydl_lib::{tag, spotify};
//! # use reqwest::Client;
//! # async fn tag() -> Result<(), Box<dyn Error>> {
//! use spotify::AccessToken;
//!
//! let file = Path::new("song.mp3");
//!
//! let client = Client::new();
//!
//! // don't actually put it in your source code
//! let (oauth_id, oauth_secret) = ("...", "...");
//! let access_token = AccessToken::get(oauth_id, oauth_secret, &client)
//!     .await
//!     .expect("valid credentials");
//!
//! let track = spotify::find_track("ID", &access_token, &client).await?;
//! // `spotify::bulk_artists` + `track.into_metadata_with(artists)` is available
//! // if you also want access to the full artists
//! let metadata = track.into_metadata(&access_token, &client).await?;
//!
//! sptfydl_lib::tag::tag_file(file, metadata, None, &client).await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Crate features
//!
//! - **parsing-internals** - gives access to [`ytmusic::search::parsing`] internals.
//! - **tagging** - adds a dependency on [`lofty`] to provide the [`tag::tag_file`] function.
//! - **reqwest-middleware** - adds a dependency on [`reqwest_middleware`] to allow the use of `ClientWithMiddleware`.
//!
//! [`lofty`]: (https://github.com/Serial-ATA/lofty-rs)
//! [`reqwest_middleware`]: https://docs.rs/reqwest_middleware/

#![cfg_attr(docsrs, feature(doc_cfg))]

use reqwest::IntoUrl;
use thiserror::Error;

use crate::{
    client::Client,
    spotify::{AccessToken, Metadata, SpotifyTrack, search::artist::bulk_promote_many_artists},
    ytmusic::{auth::Browser, search::SearchFilter},
};
use std::{collections::HashMap, fmt::Debug};

pub mod client;
pub mod spotify;
#[cfg(feature = "tagging")]
pub mod tag;
pub mod ytmusic;

/// A track, with its `url` and `metadata`.
#[derive(Clone)]
pub struct Track {
    pub url: Option<String>,
    pub metadata: Metadata,
}

impl Track {
    /// Create a new track.
    #[must_use]
    pub fn new(url: Option<String>, metadata: Metadata) -> Self {
        Self { url, metadata }
    }

    /// Converts a map of <`track_num`, (`url`, `spotify_track`)> into a `HashMap<usize, Track>`
    /// by requesting for full [`SpotifyArtist`](spotify::SpotifyArtist)s in bulk.
    ///
    /// # Panics
    ///
    /// Panics if not all artists could be found from the `urls`.
    #[must_use]
    pub async fn from_spotify_tracks(
        urls: HashMap<usize, (Option<String>, SpotifyTrack)>,
        access_token: &AccessToken,
        client: impl Client,
    ) -> HashMap<usize, Track> {
        let artists = urls.iter().map(|(_i, (_u, t))| t.artists.as_slice());
        let artists = bulk_promote_many_artists(artists, 50, access_token, client)
            .await
            .expect("failed to get artists");

        assert_eq!(urls.len(), artists.len());

        let mut tracks = HashMap::with_capacity(urls.len());
        for ((track_num, (url, track)), artists) in urls.into_iter().zip(artists) {
            let metadata = track.into_metadata_with(artists);
            tracks.insert(track_num, Track::new(url, metadata));
        }

        tracks
    }
}

impl Debug for Track {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Track")
            .field("url", &self.url)
            .field("name", &self.metadata.name)
            .field("artists", &self.metadata.artists)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct Extraction {
    /// the name of the playlist/album/track/etc.
    pub name: Option<String>,
    pub tracks: HashMap<usize, Track>,
}

impl Extraction {
    /// Create a new extraction with a name.
    #[must_use]
    pub fn new(name: Option<String>) -> Self {
        Self {
            name,
            tracks: HashMap::new(),
        }
    }
}

#[derive(Error, Debug)]
pub enum ExtractionError {
    #[error("failed to spotify search")]
    Spotify(#[from] spotify::search::Error),
    #[error("failed to youtube music search")]
    YtMusic(#[from] ytmusic::search::Error),
    #[error("failed to promote to a full spotify object")]
    BulkPromotion(#[from] spotify::search::BulkPromotionError),
}

/// Get a list of Youtube URLs from a Spotify object.
///
/// Note this function is not the most efficient in terms of Spotify API requests.
/// A more sophisticated version of this function can be found in [`sptfydl`](https://github.com/Trevrosa/sptfydl/tree/main/crates/sptfydl).
///
/// # Errors
///
/// See [`ExtractionError`].
pub async fn extract(
    url: impl IntoUrl,
    yt_auth: &Browser,
    access_token: &AccessToken,
    client: impl Client,
) -> Result<Extraction, ExtractionError> {
    let spotify = spotify::get_from_url(url, access_token, client).await?;
    let mut result = Extraction::new(spotify.name);
    for (i, track) in spotify.tracks.into_iter().enumerate() {
        let search =
            ytmusic::search(track.to_query(), Some(SearchFilter::Songs), yt_auth, client).await?;

        let track = Track::new(
            search[0].link(),
            track.into_metadata(access_token, client).await?,
        );
        result.tracks.insert(i, track);
    }
    todo!()
}
