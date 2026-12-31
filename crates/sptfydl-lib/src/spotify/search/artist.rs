use std::fmt::Debug;

use itertools::Itertools;
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::{
    client::{self, Client},
    spotify::{AccessToken, search::BulkPromotionError},
};

use super::{SimplifiedArtist, get_resp};

/// A full artist with their name and genres.
#[derive(Serialize, Deserialize, Clone)]
pub struct SpotifyArtist {
    pub name: String,
    pub genres: Vec<String>,
    pub id: String,
}

impl PartialEq<SimplifiedArtist> for SpotifyArtist {
    fn eq(&self, other: &SimplifiedArtist) -> bool {
        Some(&self.id) == other.id.as_ref()
    }
}

impl Debug for SpotifyArtist {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// Turn a list of artist IDs into [`SpotifyArtist`]s. Max `chunk_size` is 50.
///
/// Order is preserved.
///
/// # Errors
///
/// See [`Error`](client::Error).
pub async fn bulk_artists(
    ids: impl IntoIterator<Item = &str> + ExactSizeIterator,
    chunk_size: usize,
    access_token: &AccessToken,
    client: impl Client,
) -> client::Result<Vec<Option<SpotifyArtist>>> {
    const ARTIST_API: &str = "https://api.spotify.com/v1/artists";

    debug_assert!(chunk_size <= 50);

    #[expect(clippy::items_after_statements)]
    #[derive(Deserialize)]
    struct SpotifyArtists {
        artists: Vec<Option<SpotifyArtist>>,
    }

    let mut artists = Vec::with_capacity(ids.len());
    for ids in &ids.into_iter().chunks(chunk_size) {
        let ids = ids.into_iter().join(",");
        // api keeps the order
        let resp: SpotifyArtists =
            get_resp(&format!("{ARTIST_API}/?ids={ids}"), access_token, client).await?;
        artists.extend(resp.artists);
    }

    Ok(artists)
}

/// Turn [`SimplifiedArtist`]s into [`SpotifyArtist`]s. Maximum `chunk_size` is 50.
///
/// Order is preserved.
///
/// # Errors
///
/// Will fail if any artist could not be found, or if any request fails to be sent.
///
/// # Panics
///
/// Panics if no artist could be found.
#[allow(clippy::missing_panics_doc, reason = "pop on nonempty vec")]
pub async fn bulk_promote_artists(
    artists: &[SimplifiedArtist],
    chunk_size: usize,
    access_token: &AccessToken,
    client: impl Client,
) -> Result<Vec<SpotifyArtist>, BulkPromotionError> {
    let mut artists =
        bulk_promote_many_artists([artists].into_iter(), chunk_size, access_token, client).await?;
    Ok(artists.pop().unwrap())
}

/// Turn multiple [`SimplifiedArtist`]s into [`SpotifyArtist`]s. Maximum `chunk_size` is 50.
///
/// This function is meant to turn a list of lists of simplified artists to full artists,
/// like from tracks received from the album/playlist apis, while chunking maximally.
///
/// Order is preserved.
///
/// Ensure all passed [`SimplifiedArtist`]s have an id.
///
/// # Errors
///
/// Will fail if any artist could not be found, or if any request fails to be sent.
pub async fn bulk_promote_many_artists(
    artist_arrays: impl IntoIterator<Item = &[SimplifiedArtist]> + ExactSizeIterator + Clone,
    chunk_size: usize,
    access_token: &AccessToken,
    client: impl Client,
) -> Result<Vec<Vec<SpotifyArtist>>, BulkPromotionError> {
    let mut full_artists = Vec::with_capacity(artist_arrays.len());

    {
        let artists = artist_arrays.clone().into_iter().flatten();
        for chunk in &artists.into_iter().chunks(chunk_size) {
            let ids: Vec<&str> = chunk.into_iter().filter_map(|a| a.id.as_deref()).collect();
            let artists: Option<Vec<SpotifyArtist>> =
                bulk_artists(ids.into_iter(), chunk_size, access_token, client)
                    .await?
                    .into_iter()
                    .collect();
            full_artists.extend(artists.ok_or(BulkPromotionError::MissingData)?);
        }
    }

    debug!("got {} total artists", full_artists.len());

    let mut result = Vec::with_capacity(artist_arrays.len());
    let mut start = 0;
    for artists in artist_arrays {
        let end = start + artists.len();
        let artists = full_artists[start..end].to_vec();
        result.push(artists);
        start = end;
    }

    Ok(result)
}
