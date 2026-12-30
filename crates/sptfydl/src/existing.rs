use std::{
    collections::HashMap,
    fmt::Write,
    path::{Path, PathBuf},
};

use anyhow::anyhow;
use lofty::{file::TaggedFileExt, probe::Probe, tag::Accessor};
use sptfydl_lib::Track;
use tokio::{fs, io::AsyncWriteExt, task::spawn_blocking};
use tracing::{debug, info, warn};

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

/// check if file has metadata since we only tag after successful download
async fn validate(path: PathBuf) -> bool {
    let file = spawn_blocking(|| -> anyhow::Result<_> {
        Ok(Probe::open(path)?.guess_file_type()?.read()?)
    })
    .await;

    let Ok(Ok(file)) = file else {
        return false;
    };

    file.primary_tag().is_some_and(|t| t.title().is_some())
}

pub async fn detect_existing(
    dont_detect: bool,
    path: &Path,
) -> anyhow::Result<HashMap<usize, PathBuf>> {
    if dont_detect {
        return Err(anyhow!("disabled"));
    }

    if !fs::try_exists(&path).await.is_ok_and(|e| e) {
        return Err(anyhow!("path didnt exist"));
    }

    let mut existing = HashMap::new();

    let mut dir = fs::read_dir(&path).await?;
    while let Ok(Some(file)) = dir.next_entry().await {
        if !file.file_type().await.is_ok_and(|f| f.is_file()) {
            debug!("found non-file in download path");
            continue;
        }

        if !validate(file.path()).await {
            warn!(
                "file {:?} was invalid, deleting & not skipping",
                file.file_name()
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
