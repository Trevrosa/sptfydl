use const_format::formatcp;
use serde::Deserialize;
use thiserror::Error;
use tracing::{debug, info};

use crate::{
    client::{self, Client},
    spotify::{
        AccessToken,
        search::{Image, SimplifiedAlbum},
    },
};

use super::{ExternalIds, SimplifiedArtist, SpotifyTrack, get_resp};

#[derive(Deserialize, Debug)]
pub struct SpotifyPlaylist {
    pub name: String,
    pub owner: PlaylistOwner,
    images: Vec<Image>,
    items: PlaylistItems,
}

#[derive(Debug, Error)]
pub enum GetTracksError {
    #[error("no tracks")]
    Empty,
    #[error(transparent)]
    Request(#[from] client::Error),
}

impl SpotifyPlaylist {
    /// Get the playlist's tracks.
    ///
    /// Can only be run once; subsequent runs will return [`GetTracksError::Empty`].
    ///
    // # Errors
    ///
    /// This function fails if:
    /// - This playlist had no tracks.
    /// - We could not send the request to `url`.
    /// - The request was not successful.
    /// - We could not deserialize the response as json to `T`.
    pub async fn tracks(
        &mut self,
        access_token: &AccessToken,
        client: impl Client,
    ) -> Result<Vec<SpotifyTrack>, GetTracksError> {
        let tracks = std::mem::take(&mut self.items);
        if tracks.items.is_empty() && tracks.next.is_none() {
            return Err(GetTracksError::Empty);
        }
        Ok(get_tracks(tracks, access_token, client).await?)
    }

    /// Get the cover url of this playlist. Can only be run once; subsequent runs will return [`None`].
    #[must_use]
    pub fn cover_url_owned(&mut self) -> Option<String> {
        Some(self.images.try_remove(0)?.url)
    }

    /// Get the cover url of this playlist.
    #[must_use]
    pub fn cover_url(&self) -> Option<&str> {
        Some(self.images.first()?.url.as_str())
    }
}

#[derive(Deserialize, Debug, Default)]
struct PlaylistItems {
    total: u32,
    next: Option<String>,
    items: Vec<PlaylistItem>,
}

#[derive(Deserialize, Debug)]
struct PlaylistItem {
    item: Option<PlaylistTrack>,
}

/// A track found within a playlist.
///
/// Note that playlists may contain custom tracks that have less metadata, hence most fields are [`Option`]s.
#[derive(Deserialize, Debug)]
struct PlaylistTrack {
    pub name: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    /// used to find its image
    #[serde(default)]
    pub album: Option<SimplifiedAlbum>,
    /// use [`super::artist::bulk_artists`] to get the actual artist info
    #[serde(default)]
    pub artists: Option<Vec<SimplifiedArtist>>,
    #[serde(default)]
    pub disc_number: Option<u32>,
    #[serde(default)]
    pub explicit: Option<bool>,
    #[serde(default)]
    pub external_ids: Option<ExternalIds>,
    #[serde(default)]
    pub track_number: Option<u32>,
}

impl From<PlaylistTrack> for Option<SpotifyTrack> {
    fn from(value: PlaylistTrack) -> Self {
        Some(SpotifyTrack {
            name: value.name?,
            id: value.id?,
            album: value.album,
            artists: value.artists?,
            disc_number: value.disc_number?,
            explicit: value.explicit?,
            external_ids: value.external_ids,
            track_number: value.track_number?,
        })
    }
}

#[derive(Deserialize, Debug)]
pub struct PlaylistOwner {
    pub display_name: Option<String>,
}

#[derive(Deserialize, Debug)]
struct PlaylistPagination {
    next: Option<String>,
    items: Vec<PlaylistItem>,
}

const ARTISTS_FIELDS: &str = "artists(name, id)";
const ALBUM_FIELDS: &str = "album(total_tracks,release_date,images(url),name)";
const ITEMS_FIELDS: &str = formatcp!(
    "items(item(name,id,{ALBUM_FIELDS},{ARTISTS_FIELDS},disc_number,explicit,external_ids,track_number))"
);
const PAGINATION_FIELDS: &str = formatcp!("total,next,{ITEMS_FIELDS}");
const PLAYLIST_FIELDS: &str =
    formatcp!("name,owner.display_name,items({PAGINATION_FIELDS}),images(url)");

pub async fn find_playlist(
    id: impl AsRef<str>,
    access_token: &AccessToken,
    client: impl Client,
) -> client::Result<SpotifyPlaylist> {
    const PLAYLIST_API: &str = "https://api.spotify.com/v1/playlists";

    let id = id.as_ref();

    info!("finding playlist id `{id}`");

    get_resp(
        &format!("{PLAYLIST_API}/{id}?fields={PLAYLIST_FIELDS}"),
        access_token,
        client,
    )
    .await
}

/// Find a playlist's tracks by its `id` using `access_token` for authorization.
/// If you want the playlist's metadata as well, use [`find_playlist`].
///
/// # Errors
///
/// This function fails if:
/// - We could not send the request to `url`.
/// - The request was not successful.
/// - We could not deserialize the response as json to `T`.
pub async fn find_playlist_tracks(
    id: impl AsRef<str>,
    access_token: &AccessToken,
    client: impl Client,
) -> client::Result<(Vec<SpotifyTrack>, String)> {
    let playlist = find_playlist(id, access_token, client).await?;
    let tracks = get_tracks(playlist.items, access_token, client).await?;
    let owner = playlist.owner.display_name.as_deref().unwrap_or("NO OWNER");
    Ok((tracks, format!("{} - {}", playlist.name, owner)))
}

async fn get_tracks(
    tracks: PlaylistItems,
    access_token: &AccessToken,
    client: impl Client,
) -> client::Result<Vec<SpotifyTrack>> {
    let mut results: Vec<SpotifyTrack> = Vec::with_capacity(tracks.total as usize);

    results.extend(tracks.items.into_iter().filter_map(|a| a.item?.into()));

    // if `next_page` is set, we need to go to next pagination
    let mut next_page = tracks.next;
    while let Some(cur_page) = next_page {
        info!("getting next page of tracks");

        let url = format!("{cur_page}?fields={PAGINATION_FIELDS}");
        let cur_page: PlaylistPagination = get_resp(&url, access_token, client).await?;
        debug!("got {} tracks", cur_page.items.len());
        results.extend(cur_page.items.into_iter().filter_map(|p| p.item?.into()));
        next_page = cur_page.next;
    }

    Ok(results)
}
