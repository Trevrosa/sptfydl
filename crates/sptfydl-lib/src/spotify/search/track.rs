use itertools::Itertools;
use serde::{Deserialize, Serialize};
use tracing::info;

use super::{BulkPromotionError, ExternalIds, SimplifiedAlbum, SpotifyArtist, artist, get_resp};
use crate::{
    client::{self, Client},
    spotify::{AccessToken, SimplifiedArtist},
};

/// Only some of the fields.
///
/// This can be turned into [`Metadata`](crate::spotify::Metadata) by
/// calling [`Self::into_metadata`] or [`Self::into_metadata_with`].
/// See each function for more information.
///
/// <https://developer.spotify.com/documentation/web-api/reference/get-track>
#[derive(Serialize, Deserialize)]
pub struct SpotifyTrack {
    pub name: String,
    pub id: String,
    /// used to find its image
    pub album: Option<SimplifiedAlbum>,
    /// use [`Self::full_artists`] or [`bulk_promote_artists`](super::artist::bulk_promote_artists) to get [`SpotifyArtist`]s.
    pub artists: Vec<SimplifiedArtist>,
    pub disc_number: u32,
    pub explicit: bool,
    pub external_ids: Option<ExternalIds>,
    pub track_number: u32,
}
/// Find a track by its `id` using `access_token` for authorization.
///
/// # Errors
///
/// This function fails if:
/// - We could not send the request to `url`.
/// - The request was not successful.
/// - We could not deserialize the response as json to `T`.
pub async fn find_track(
    id: impl AsRef<str>,
    access_token: &AccessToken,
    client: impl Client,
) -> client::Result<SpotifyTrack> {
    const TRACK_API: &str = "https://api.spotify.com/v1/tracks";

    let track_id = id.as_ref();

    info!("finding track id `{track_id}`");

    let resp: SpotifyTrack =
        get_resp(&format!("{TRACK_API}/{track_id}"), access_token, client).await?;

    Ok(resp)
}

/// Gets tracks in bulk. Maximum `chunk_size` is 100.
///
/// This can be used for getting full track information from partial information from the album api.
///
/// # Errors
///
/// See [`client::Error`].
pub async fn bulk_tracks(
    ids: impl IntoIterator<Item = &str> + ExactSizeIterator,
    chunk_size: usize,
    access_token: &AccessToken,
    client: impl Client,
) -> client::Result<Vec<Option<SpotifyTrack>>> {
    const TRACK_API: &str = "https://api.spotify.com/v1/tracks";

    debug_assert!(chunk_size <= 100);

    #[expect(clippy::items_after_statements)]
    #[derive(Deserialize)]
    struct Tracks {
        tracks: Vec<Option<SpotifyTrack>>,
    }

    let mut full_tracks = Vec::with_capacity(ids.len());
    for track in &ids.into_iter().chunks(chunk_size) {
        let ids = track.into_iter().join(",");
        let resp: Tracks =
            get_resp(&format!("{TRACK_API}/?ids={ids}"), access_token, client).await?;
        full_tracks.extend(resp.tracks);
    }

    Ok(full_tracks)
}

/// Gets tracks in bulk, appending extra information to each track. Max `chunk_size` is 100.
///
/// Meant for use on tracks received from Spotify's Album api.
///
/// # Errors
///
/// See [`BulkPromotionError`].
pub async fn bulk_promote_tracks(
    tracks: &mut [SpotifyTrack],
    album_data: impl Into<SimplifiedAlbum>,
    chunk_size: usize,
    access_token: &AccessToken,
    client: impl Client,
) -> Result<(), BulkPromotionError> {
    let ids = tracks.iter().map(|t| t.id.as_str());
    let promoted: Option<Vec<SpotifyTrack>> = bulk_tracks(ids, chunk_size, access_token, client)
        .await?
        .into_iter()
        .collect();
    let promoted = promoted.ok_or(BulkPromotionError::MissingData)?;

    let album_data = album_data.into();
    for (track, full) in tracks.iter_mut().zip(promoted) {
        track.album = Some(album_data.clone());
        track.external_ids = full.external_ids;
    }

    Ok(())
}

impl SpotifyTrack {
    /// Convenience function for calling [`bulk_promote_artists`](super::artist::bulk_promote_artists) with this track's simplified artists, chunking by 50.
    ///
    /// # Errors
    ///
    /// See [`client::Error`].
    #[inline]
    pub async fn full_artists(
        &self,
        access_token: &AccessToken,
        client: impl Client,
    ) -> Result<Vec<SpotifyArtist>, BulkPromotionError> {
        artist::bulk_promote_artists(&self.artists, 50, access_token, client).await
    }

    /// Turns this track into a query to search for in, e.g, youtube music.
    #[must_use]
    pub fn to_query(&self) -> String {
        let artists = self
            .artists
            .iter()
            .filter_map(|a| a.name.as_ref())
            .join(" ");
        format!("{} {artists}", self.name)
    }
}
