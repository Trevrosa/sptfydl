use std::{
    collections::HashMap,
    fmt::Write,
    path::{Path, PathBuf},
};

use anyhow::anyhow;
use infer::{audio, video};
use sptfydl_lib::Track;
use tokio::{fs, io::AsyncWriteExt};
use tracing::{debug, info};

use crate::Format;

pub async fn generate_report(existing: &HashMap<usize, PathBuf>, name: &str) -> anyhow::Result<()> {
    let mut file = fs::File::create(&format!("skipped-{name}.txt")).await?;

    let mut buf = String::new();
    for (num, path) in existing {
        buf.clear();
        writeln!(buf, "track {num}: \"{}\"", path.display()).unwrap();
        file.write_all(buf.as_bytes()).await?;
    }
    Ok(())
}

#[inline]
pub fn get_max_track_digits(tracks: &HashMap<usize, Track>) -> usize {
    let max_track = tracks.keys().max().unwrap();
    max_track.ilog10() as usize + 1
}

/// Normalises padding for each `<track_num> - <filename>` to digits of `max_track`.
pub async fn fix_padding(
    existing: &HashMap<usize, PathBuf>,
    max_track_digits: usize,
) -> anyhow::Result<()> {
    let mut fixed_tracks = 0;
    for (num, path) in existing {
        let Some(name) = path.file_name() else {
            continue;
        };

        let name = name.to_string_lossy();
        let (written_num, rest) = name.split_once(' ').ok_or(anyhow!("bad filename"))?;

        let written_num_digits = written_num.len();
        if written_num_digits == max_track_digits {
            continue;
        }

        let fixed = format!("{num:0>max_track_digits$} {rest}");
        let fixed_path = path.parent().ok_or(anyhow!("bad path"))?.join(&fixed);

        fixed_tracks += 1;
        debug!("fixed from {name} to {fixed}");
        fs::rename(path, fixed_path).await?;
    }

    if fixed_tracks >= 1 {
        info!("fixed track number padding for {fixed_tracks} tracks!");
    }

    Ok(())
}

pub async fn detect_existing(
    format: Format,
    dont_detect: bool,
    path: &Path,
) -> anyhow::Result<HashMap<usize, PathBuf>> {
    if dont_detect {
        return Err(anyhow!("disabled"));
    }

    if !fs::try_exists(&path).await.is_ok_and(|e| e) {
        return Err(anyhow!("path didnt exist"));
    }

    let validate: fn(&[u8]) -> bool = match format {
        Format::Flac => audio::is_flac,
        Format::Mp3 => audio::is_mp3,
        Format::Original => |bytes| audio::is_m4a(bytes) || video::is_webm(bytes),
    };

    let mut existing = HashMap::new();

    let mut dir = fs::read_dir(&path).await?;
    while let Ok(Some(file)) = dir.next_entry().await {
        if !file.file_type().await.is_ok_and(|f| f.is_file()) {
            debug!("found non-file in download path");
            continue;
        }

        let bytes = fs::read(file.path()).await?;
        if !validate(&bytes) {
            debug!(
                "file {:?} was invalid, deleting & not skipping",
                file.path()
            );
            fs::remove_file(file.path()).await?;
            continue;
        }

        let name = file.file_name();
        let name = name.to_string_lossy();

        let Some(num) = name.split(' ').next() else {
            continue;
        };
        let Ok(num) = num.parse() else {
            continue;
        };

        existing.insert(num, file.path());
    }

    Ok(existing)
}
