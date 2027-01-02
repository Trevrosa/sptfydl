/// Searching for albums.
pub mod album;
/// Searching for artists.
pub mod artist;
/// Searching for playlists.
pub mod playlist;
/// Searching for tracks.
pub mod track;

/// This module provides the `bulk...` functions and functions that depend on them that return [`Send`] futures.
///
/// [`itertools::Itertools::chunks`] is used for the `bulk_..` functions to
/// remove the need for an extra allocation, but this is makes the resulting future non-[`Send`].
/// Therefore, the provided functions here are less efficient than those functions, and those should be
/// preferred if a [`Send`] future is not needed.
pub mod owned;

pub use album::find_album_tracks;
pub use playlist::find_playlist_tracks;
pub use track::find_track;

use std::fmt::Debug;

use reqwest::IntoUrl;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    client::{self, Client, RequestBuilder},
    spotify::{AccessToken, SpotifyArtist, SpotifyTrack},
};

/// Errors that may occur during bulk promotion.
#[derive(Error, Debug)]
pub enum BulkPromotionError {
    #[error("did not receive all data")]
    MissingData,
    #[error("request failed")]
    Request(#[from] client::Error),
}

/// Errors that may occur from a Spotify search.
#[derive(Error, Debug)]
pub enum Error {
    #[error("url is not a spotify url")]
    NonSpotify,
    #[error("could not parse spotify url")]
    Parse,
    #[error("spotify url was not a track, playlist, or album")]
    BadType,
    #[error("request failed")]
    Request(#[from] client::Error),
    #[error("object required promotion which failed")]
    BulkPromotion(#[from] BulkPromotionError),
}

/// Represents a container of tracks (e.g, album/playlist), or just one track.
#[derive(Serialize, Deserialize, Debug)]
pub struct SpotifyObject {
    pub name: Option<String>,
    pub tracks: Vec<SpotifyTrack>,
}

impl SpotifyObject {
    fn new(tracks: Vec<SpotifyTrack>, name: Option<String>) -> Self {
        Self { name, tracks }
    }
}

/// Parse the spotify id from `url` and get a list of [`SpotifyTrack`]s and the name (of the playlist or album, if `url` is one.)
///
/// Detects, from the url, what kind of Spotify object to search for. If you have a specific Spotify playlist/album/track ID,
/// prefer to use functions from [`playlist`], [`album`], [`track`].
///
/// # Errors
///
/// This function fails if:
/// - `url` was not a spotify url.
/// - We failed to find an id from `url`.
/// - We failed to run [`find_track`], [`find_playlist_tracks`], or [`find_album_tracks`].
pub async fn get_from_url(
    url: impl IntoUrl,
    access_token: &AccessToken,
    client: impl Client,
) -> Result<SpotifyObject, Error> {
    let url = url.into_url().map_err(client::Error::Reqwest)?;

    // check if url is spotify track url
    if url.domain().is_none_or(|d| !d.ends_with("spotify.com")) {
        return Err(Error::NonSpotify);
    }

    let Some(id) = url.path().split('/').nth(2) else {
        return Err(Error::Parse);
    };

    if url.path().starts_with("/track") {
        Ok(SpotifyObject::new(
            vec![find_track(id, access_token, client).await?],
            None,
        ))
    } else if url.path().starts_with("/playlist") {
        let (tracks, name) = find_playlist_tracks(id, access_token, client).await?;
        Ok(SpotifyObject::new(tracks, Some(name)))
    } else if url.path().starts_with("/album") {
        let (tracks, name) = find_album_tracks(id, access_token, client).await?;
        Ok(SpotifyObject::new(tracks, Some(name)))
    } else {
        Err(Error::BadType)
    }
}

/// Select fields from [`SpotifyAlbum`](super::SpotifyAlbum).
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SimplifiedAlbum {
    pub name: String,
    #[serde(default)]
    pub total_tracks: u32,
    pub release_date: Option<String>,
    pub images: Vec<Image>,
}

impl SimplifiedAlbum {
    /// Get the fields from an album that may not exist. Used to fill
    /// [`super::Metadata`] fields in [`SpotifyTrack::into_metadata_with`].
    #[must_use]
    pub fn extract(
        album: Option<Self>,
    ) -> (Option<String>, Option<String>, Option<String>, Option<u32>) {
        let Some(album) = album else {
            return Default::default();
        };

        let SimplifiedAlbum {
            total_tracks,
            release_date,
            mut images,
            name,
        } = album;

        (
            Some(name),
            Some(images.swap_remove(0).url),
            release_date,
            Some(total_tracks),
        )
    }
}

/// Spotify's structure for an image
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Image {
    url: String,
}

/// External IDs of a spotify object.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ExternalIds {
    #[serde(default)]
    pub isrc: Option<String>,
    // pub ean: String,
    // pub upc: String,
}

/// Spotify doesn't provide the artist's genres initially, so this struct represents the initial
/// artist of a track.
///
/// The fields are [`Option`]s because episodes/shows/custom tracks from playlists
/// don't always have names or ids.
///
/// This can be turned into a [`SpotifyArtist`] by the [`bulk_promote_artists`](artist::bulk_promote_artists) function.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SimplifiedArtist {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
}

impl Debug for SpotifyTrack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let url = format_args!("https://open.spotify.com/track/{}", self.id);
        f.debug_struct("SpotifyTrack")
            .field("name", &self.name)
            .field("url", &url)
            .field("artists", &self.artists)
            .field("album_info", &self.album)
            .finish_non_exhaustive()
    }
}

/// Get `url`, parsing as json to `T`, using `access_token` for authorization.
async fn get_resp<T: for<'a> Deserialize<'a>>(
    url: &str,
    access_token: &AccessToken,
    client: impl Client,
) -> client::Result<T> {
    let resp = client
        .get(url)
        .bearer_auth(access_token.as_ref())
        .send()
        .await?;

    #[cfg(feature = "debug")]
    {
        let string = resp.text().await?;
        let _ = tokio::fs::write("debug_resp", &string).await;
        let jd = &mut serde_json::Deserializer::from_str(&string);
        return Ok(serde_path_to_error::deserialize(jd).unwrap());
    }

    #[cfg(not(feature = "debug"))]
    resp.json::<T>().await.map_err(client::Error::Reqwest)
}
