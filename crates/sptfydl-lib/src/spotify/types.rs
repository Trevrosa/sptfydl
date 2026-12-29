use itertools::Itertools;

use crate::{
    client::Client,
    spotify::{
        AccessToken, SpotifyArtist, SpotifyTrack,
        search::{BulkPromotionError, ExternalIds, SimplifiedAlbum},
    },
};

/// Contains select fields of [`SpotifyTrack`].
///
/// This is created by obtaining a [`SpotifyTrack`] and their [`SpotifyArtist`]s
/// and calling [`SpotifyTrack::into_metadata`].
#[derive(Clone)]
pub struct Metadata {
    pub cover_url: Option<String>,
    pub disc_number: u32,
    /// genres are found here
    pub artists: Vec<SpotifyArtist>,
    pub spotify_id: String,
    pub name: String,
    pub explicit: bool,
    pub external_ids: ExternalIds,
    pub track_number: u32,
    pub album_name: Option<String>,
    pub album_tracks: Option<u32>,
    /// y-m-d
    pub release_date: Option<String>,
}

impl Metadata {
    /// can turn `self.artists` into (`artists_tag_value`, `genres_tag_value`)
    #[inline]
    pub fn to_tag_values(artists: Vec<SpotifyArtist>, separator: &str) -> (String, String) {
        let (artists, genres): (Vec<_>, Vec<_>) =
            artists.into_iter().map(SpotifyArtist::into).unzip();

        let genres = genres.iter().flatten().join("; ");

        (artists.join(separator), genres)
    }
}

impl SpotifyTrack {
    /// Convenience function for calling [`Self::into_metadata_with`], passing in [`Self::full_artists`].
    ///
    /// If converting many spotify tracks, e.g, in a playlist, [`Self::into_metadata_with`] should be preferred,
    /// getting the full artists for all tracks through [`bulk_many_artists`](super::search::artist::bulk_promote_many_artists).
    ///
    /// # Errors
    ///
    /// Fails if there is a request error. See [`Error`](crate::client::Error).
    pub async fn into_metadata(
        self,
        access_token: &AccessToken,
        client: impl Client,
    ) -> Result<Metadata, BulkPromotionError> {
        let artists = self.full_artists(access_token, client).await?;
        Ok(self.into_metadata_with(artists))
    }

    /// Turns this track into [`Metadata`] with its `artists`, usually computed by [`Self::full_artists`].
    ///
    /// If you are only converting a few spotify tracks, you may prefer to use [`Self::into_metadata`].
    ///
    /// # Panics
    ///
    /// Will panic if `self.album` is `None`, or if `self.external_ids` is `None`.
    #[must_use]
    pub fn into_metadata_with(self, artists: Vec<SpotifyArtist>) -> Metadata {
        let (album_name, cover_url, release_date, album_tracks) =
            SimplifiedAlbum::extract(self.album);
        Metadata {
            artists,
            disc_number: self.disc_number,
            name: self.name,
            spotify_id: self.id,
            explicit: self.explicit,
            external_ids: self.external_ids.expect("must be some"),
            track_number: self.track_number,
            album_name,
            cover_url,
            release_date,
            album_tracks,
        }
    }
}

impl From<SpotifyArtist> for (String, Vec<String>) {
    #[inline]
    fn from(value: SpotifyArtist) -> Self {
        (value.name, value.genres)
    }
}
