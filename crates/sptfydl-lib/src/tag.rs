//! Contains utilities to tag a songfile with [`Metadata`] using [`lofty`](https://github.com/Serial-ATA/lofty-rs).

use std::{fmt::Debug, io, path::Path, time::Instant};

use lofty::{
    config::WriteOptions,
    error::{FileEncodingError, FileParseError},
    file::{AudioFile, TaggedFile, TaggedFileExt},
    picture::{MimeType, Picture, PictureType},
    probe::Probe,
    tag::{Accessor, ItemKey, Tag, items::Timestamp},
};
use thiserror::Error;
use tokio::task::{JoinError, spawn_blocking};
use tracing::{debug, instrument};

use crate::{
    client::{self, Client, RequestBuilder},
    spotify::Metadata,
};

/// Warnings of metadata that will be missing due to some failure.
#[derive(Debug)]
pub enum Warning {
    AlbumName,
    AlbumCover,
    AlbumTracks,
    Isrc,
    ReleaseDate,
}

/// Unrecoverable errors that may happen while trying to tag a file.
#[derive(Error, Debug)]
pub enum Error {
    #[error("failed to send request")]
    Request(#[from] client::Error),
    #[error("failed to parse songfile: {0}")]
    FileParse(#[from] FileParseError),
    #[error("failed to encode songfile: {0}")]
    FileEncoding(#[from] FileEncodingError),
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("failed to join task")]
    Task(#[from] JoinError),
}

// TODO: maybe this should be changed to specific tag impls because different tags have different ways of representing multi-value tags
/// Tag a songfile with its `metadata`. This function requires a `client` in order to fetch the cover images from their urls.
///
/// # Errors
///
/// See [`enum@Error`].
#[instrument(skip(metadata, source_url, client))]
pub async fn tag_file(
    path: &Path,
    metadata: Metadata,
    source_url: Option<&str>,
    client: impl Client,
) -> Result<Option<Vec<Warning>>, Error> {
    let path = path.to_owned();
    let path_ = path.clone();
    let mut file: TaggedFile = spawn_blocking(move || -> Result<_, Error> {
        Ok(Probe::open(path_)?.guess_file_type()?.read()?)
    })
    .await??;

    debug!("tagging file");

    let mut tag = Tag::new(file.primary_tag_type());

    let mut warns = Vec::new();

    // album & cover
    if let Some(album_name) = metadata.album_name {
        tag.set_album(album_name);
    } else {
        warns.push(Warning::AlbumName);
    }

    if let Some(cover_url) = metadata.cover_url {
        let cover = client.get(cover_url).send().await?;
        let mime_type: Option<MimeType> = cover
            .headers()
            .get("content-type")
            .iter()
            .find_map(|h| h.to_str().map(MimeType::from_str).ok());
        let image = cover.bytes().await.map_err(client::Error::Reqwest)?;

        let mut picture = Picture::unchecked(image.to_vec()).pic_type(PictureType::CoverFront);
        if let Some(mime_type) = mime_type {
            picture = picture.mime_type(mime_type);
        }
        tag.push_picture(picture.build());
    } else {
        warns.push(Warning::AlbumCover);
    }

    // artists & genres
    let (artists, genres) = Metadata::to_tag_values(metadata.artists, "; ");
    tag.set_artist(artists);
    tag.set_genre(genres);

    // all other
    tag.set_title(metadata.name);
    tag.set_disk(metadata.disc_number);

    if metadata.explicit {
        // 1 is explicit
        tag.insert_text(ItemKey::ParentalAdvisory, "1".to_string());
    }

    if let Some(isrc) = metadata.external_ids.isrc {
        tag.insert_text(ItemKey::Isrc, isrc);
    } else {
        warns.push(Warning::Isrc);
    }

    if let Some(date) = metadata.release_date.as_deref() {
        // note y-m-d
        let components: Vec<u16> = date.split('-').flat_map(str::parse::<u16>).collect();
        if components.len() == 3 {
            tag.set_date(Timestamp {
                year: components[0],
                month: u8::try_from(components[1]).ok(),
                day: u8::try_from(components[2]).ok(),
                ..Default::default()
            });
        } else if components.len() == 1 {
            let year = components[0];
            if year > 1500 && year < 3000 {
                tag.set_date(Timestamp {
                    year,
                    ..Default::default()
                });
            }
        } else {
            warns.push(Warning::ReleaseDate);
        }
    } else {
        warns.push(Warning::ReleaseDate);
    }

    tag.set_track(metadata.track_number);
    if let Some(album_tracks) = metadata.album_tracks {
        tag.set_track_total(album_tracks);
    } else {
        warns.push(Warning::AlbumTracks);
    }

    if let Some(url) = source_url {
        tag.set_comment(format!(
            r"
    original spotify url: https://open.spotify.com/track/{}
    downloaded from: {url}

    by sptydl!",
            metadata.spotify_id
        ));
    } else {
        tag.set_comment(format!(
            r"
    original spotify url: https://open.spotify.com/track/{}

    by sptydl!",
            metadata.spotify_id
        ));
    }

    file.insert_tag(tag);

    let start = Instant::now();
    spawn_blocking(move || file.save_to_path(path, WriteOptions::default())).await??;
    debug!("save took {:?}", start.elapsed());

    if warns.is_empty() {
        Ok(None)
    } else {
        Ok(Some(warns))
    }
}
