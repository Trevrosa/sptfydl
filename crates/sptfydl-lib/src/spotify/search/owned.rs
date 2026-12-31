use itertools::Itertools;
use serde::Deserialize;
use tracing::debug;

use crate::{
    client::{self, Client},
    spotify::{
        AccessToken, SimplifiedArtist, SpotifyArtist, SpotifyTrack,
        search::{BulkPromotionError, SimplifiedAlbum, get_resp},
    },
};

/// Turn a list of artist IDs into [`SpotifyArtist`]s. Max `chunk_size` is 50.
///
/// Order is preserved.
///
/// # Errors
///
/// See [`Error`](client::Error).
pub async fn bulk_artists(
    ids: Vec<&str>,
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
    for ids in ids.chunks(chunk_size) {
        let ids = ids.iter().join(",");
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
        bulk_promote_many_artists(&[&artists.to_vec()], chunk_size, access_token, client).await?;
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
    artist_arrays: &[&Vec<SimplifiedArtist>],
    chunk_size: usize,
    access_token: &AccessToken,
    client: impl Client,
) -> Result<Vec<Vec<SpotifyArtist>>, BulkPromotionError> {
    let mut full_artists = Vec::with_capacity(artist_arrays.len());

    {
        let artists: Vec<&SimplifiedArtist> = artist_arrays.iter().copied().flatten().collect();
        for chunk in artists.chunks(chunk_size) {
            let ids: Vec<&str> = chunk.iter().filter_map(|a| a.id.as_deref()).collect();
            let artists: Option<Vec<SpotifyArtist>> =
                bulk_artists(ids, chunk_size, access_token, client)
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

/// Gets tracks in bulk. Maximum `chunk_size` is 100.
///
/// This can be used for getting full track information from partial information from the album api.
///
/// # Errors
///
/// See [`client::Error`].
pub async fn bulk_tracks(
    ids: Vec<&str>,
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
    for track in ids.chunks(chunk_size) {
        let ids = track.iter().join(",");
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
    let ids = tracks.iter().map(|t| t.id.as_str()).collect_vec();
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
