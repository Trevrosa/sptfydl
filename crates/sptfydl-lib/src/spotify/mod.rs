//! This module contains code for authentication and searching with the [spotify web api](https://developer.spotify.com/personal/documentation/web-api).
//!
//! Note that this API is incomplete.

/// Allows you to get an access token with oauth client credentials.
pub mod access_token;
pub use access_token::AccessToken;

/// Allows you to use the spotify api to search for tracks, albums, playlists.
///
/// Structs/enums within this module are defined primarily to deserialize spotify api responses.
pub mod search;
pub use search::{
    SimplifiedArtist, album::SpotifyAlbum, artist::SpotifyArtist, find_album_tracks,
    find_playlist_tracks, find_track, get_from_url, track::SpotifyTrack,
};

/// High level types
pub mod types;
pub use types::Metadata;
