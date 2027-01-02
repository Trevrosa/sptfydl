use itertools::Itertools;
use serde::Deserialize;
use tracing::info;

use crate::{
    client::{self, Client},
    spotify::{
        AccessToken,
        search::{BulkPromotionError, SimplifiedAlbum, track::bulk_promote_tracks},
    },
};

use super::{Image, SimplifiedArtist, SpotifyTrack, get_resp};

/// A Spotify album.
#[derive(Deserialize, Debug)]
pub struct SpotifyAlbum {
    pub name: String,
    pub artists: Vec<SimplifiedArtist>,
    pub(crate) tracks: AlbumTracks,
    pub total_tracks: u32,
    pub release_date: String,
    pub images: Vec<Image>,
}

impl SpotifyAlbum {
    /// Get the album's tracks.
    #[must_use]
    pub fn tracks(&self) -> &[SpotifyTrack] {
        &self.tracks.items
    }
}

impl From<&SpotifyAlbum> for SimplifiedAlbum {
    fn from(value: &SpotifyAlbum) -> Self {
        Self {
            total_tracks: value.total_tracks,
            release_date: Some(value.release_date.clone()),
            images: value.images.clone(),
            name: value.name.clone(),
        }
    }
}

#[derive(Deserialize, Debug)]
pub(crate) struct AlbumTracks {
    pub(crate) items: Vec<SpotifyTrack>,
}

/// Get an album.
///
/// **Note**: The individual tracks within the found album will not have the album metadata.
/// Use [`bulk_promote_tracks`] with [`SpotifyAlbum::tracks`] to find the full metadata.
///
/// # Errors
///
/// See [`Error`](client::Error).
pub async fn find_album(
    id: impl AsRef<str>,
    access_token: &AccessToken,
    client: impl Client,
) -> client::Result<SpotifyAlbum> {
    const ALBUM_API: &str = "https://api.spotify.com/v1/albums";

    let id = id.as_ref();

    info!("finding album id `{id}`");

    get_resp(&format!("{ALBUM_API}/{id}"), access_token, client).await
}

/// Find an album's tracks by its `id` using `access_token` for authorization.
///
/// Spotify doesn't provide track external IDs, so we [`bulk_promote_tracks`].
/// The API also doesn't include album metadata for each track, so we append it manually.
///
/// # Errors
///
/// This function fails if:
/// - We could not send the request to `url`.
/// - The request was not successful.
/// - We could not deserialize the response as json to `T`.
///
/// # Panics
///
/// Will panic if the `external_id` of any track could not be found.
pub async fn find_album_tracks(
    id: impl AsRef<str>,
    access_token: &AccessToken,
    client: impl Client,
) -> Result<(Vec<SpotifyTrack>, String), BulkPromotionError> {
    let resp = find_album(id, access_token, client).await?;
    let album_data = SimplifiedAlbum::from(&resp);

    let mut tracks = resp.tracks.items;
    bulk_promote_tracks(&mut tracks, album_data, 50, access_token, client).await?;

    let artists = resp
        .artists
        .iter()
        .filter_map(|a| a.name.as_deref())
        .join(", ");

    Ok((tracks, format!("{} - {artists}", resp.name)))
}
