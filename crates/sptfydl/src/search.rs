use std::{
    collections::HashMap,
    fmt::Write,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::anyhow;
use dialoguer::Select;
use indicatif::ProgressStyle;
use sptfydl_lib::{
    Track,
    spotify::{
        AccessToken, SpotifyTrack, get_from_url,
        search::{SpotifyObject, artist::bulk_promote_artists},
    },
    ytmusic::{auth::Browser, search_retrying},
};
use tokio::{fs, io, sync::mpsc};
use tracing::{Instrument, Span, debug, info, info_span, trace, warn};
use tracing_indicatif::span_ext::IndicatifSpanExt;

use crate::CLIENT;

#[derive(Debug)]
pub struct SearchOptions {
    tracks: Vec<SpotifyTrack>,
    yt_auth: Browser,
    spotify_auth: AccessToken,
    searchers: usize,
    retries: usize,
    isrc: bool,
    no_interaction: bool,
}

#[derive(Debug)]
pub struct Extraction {
    pub inner: sptfydl_lib::Extraction,
    /// must be in range of `urls`
    pub warnings: Vec<usize>,
    /// we dont need random lookups so use vec
    pub failures: Vec<(usize, SpotifyTrack)>,
}

impl Extraction {
    pub fn name(&self) -> Option<&str> {
        self.inner.name.as_deref()
    }

    pub fn tracks(&self) -> &HashMap<usize, Track> {
        &self.inner.tracks
    }

    #[must_use]
    pub fn warnings(&self) -> Vec<(usize, &Track)> {
        let tracks = self.tracks();
        self.warnings
            .iter()
            .map(|idx| (*idx, &tracks[idx]))
            .collect()
    }

    /// the name of the extraction, or the first track
    ///
    /// # Panics
    ///
    /// When there are no tracks.
    #[must_use]
    pub fn name_or(&self) -> &str {
        self.name()
            .unwrap_or_else(|| self.tracks()[&1].metadata.name.as_str())
    }

    /// does nothing if there are no failures
    pub async fn generate_report(&self) -> io::Result<()> {
        let failures = &self.failures;

        if failures.is_empty() {
            return Ok(());
        }

        let mut report = String::new();
        for (n, t) in failures {
            writeln!(report, "track #{n}: {t:#?}").expect("writing to string");
        }

        let name = format!("failed(search)-{}.txt", self.name_or());
        fs::write(name, report).await?;

        Ok(())
    }
}

/// Turns a `spotify_url` into an [`Extraction`]: a list of tracks, its name, etc.
///
/// # Errors
///
/// This function fails if we got no urls from ytmusic.
pub async fn extract_spotify(
    token: AccessToken,
    yt_auth: Browser,
    spotify_url: &str,
    searchers: usize,
    no_interaction: bool,
    retries: usize,
    isrc: bool,
) -> anyhow::Result<Extraction> {
    let SpotifyObject { tracks, name } = get_from_url(spotify_url, &token, &*CLIENT).await?;

    info!("got {} tracks", tracks.len());

    let options = SearchOptions {
        tracks,
        isrc,
        retries,
        no_interaction,
        searchers,
        spotify_auth: token,
        yt_auth,
    };

    let (tracks, warnings, failures) = if options.tracks.len() == 1 {
        search_one(options).await
    } else {
        search_many(options).await
    };

    if tracks.is_empty() {
        Err(anyhow!("got no urls"))
    } else {
        Ok(Extraction {
            inner: sptfydl_lib::Extraction { tracks, name },
            warnings,
            failures,
        })
    }
}

const RETRY_DELAY: Duration = Duration::from_secs(3);

/// (`urls`, `warns`, `fails`)
type SearchResult = (
    HashMap<usize, Track>,
    Vec<usize>,
    Vec<(usize, SpotifyTrack)>,
);

/// search ytmusic for the `spotify_tracks`
///
/// # Panics
///
/// Will panic if any internal `Arc` or `Mutex` poisons, or any internal `channel` closes prematurely.
#[inline]
async fn search_many(options: SearchOptions) -> SearchResult {
    let SearchOptions {
        tracks,
        yt_auth,
        spotify_auth,
        searchers,
        retries,
        isrc,
        no_interaction: _,
    } = options;

    let start = Instant::now();
    let expected_tracks = tracks.len();

    let (tracks_tx, tracks_rx) = async_channel::bounded(searchers);

    let (results_tx, mut results_rx) = mpsc::channel(expected_tracks);
    let (warns_tx, mut warns_rx) = mpsc::channel(expected_tracks);
    let (fails_tx, mut failed_rx) = mpsc::channel(expected_tracks);

    debug!("channel setup took {:?}", start.elapsed());

    tokio::spawn(async move {
        for (i, track) in tracks.into_iter().enumerate() {
            tracks_tx
                .send((i + 1, track))
                .await
                .expect("channel should be open");
        }
    });

    let pb_span = info_span!("pb");

    pb_span.pb_set_style(
        &ProgressStyle::with_template("{wide_bar} {pos}/{len} ({elapsed}) (eta: {eta})")
            .expect("valid template"),
    );

    pb_span.pb_set_length(expected_tracks as u64);
    pb_span.pb_start();

    let yt_auth: Arc<Browser> = Arc::new(yt_auth);

    let mut searcher_handles = Vec::with_capacity(searchers);
    for task in 0..searchers {
        let output = results_tx.clone();
        let tracks = tracks_rx.clone();
        let warns = warns_tx.clone();
        let failed = fails_tx.clone();
        let yt_auth = yt_auth.clone();

        let handle = tokio::spawn(
            async move {
                loop {
                    trace!("waiting for tracks");

                    let Ok((i, track)) = tracks.recv().await else {
                        debug!("no more tracks");
                        return;
                    };

                    debug!("metadata: {track:#?}");
                    info!("{:?}", track.name);

                    let query = preferred_query(&track, isrc);
                    let Some(results) =
                        search_retrying(&query, &yt_auth, retries, &*CLIENT, RETRY_DELAY).await
                    else {
                        failed
                            .send((i + 1, track))
                            .await
                            .expect("shouldnt be closed");
                        continue;
                    };

                    debug!("got {} results", results.len());

                    let choice = {
                        let choice = results.iter().position(|r| r.video_id.is_some());
                        debug!("default choice was {choice:?}");
                        choice.unwrap_or(0)
                    };

                    if choice != 0 {
                        warn!("the best result was not available");
                        warns.send(i).await.expect("shouldnt be closed");
                    }

                    let url = results[choice].link();
                    output
                        .send((i, (url, track)))
                        .await
                        .expect("shouldnt be closed");
                }
            }
            .instrument(info_span!("searcher", id = task + 1)),
        );

        searcher_handles.push(handle);
    }

    // ensure channels close so `recv_many()` doesn't poll forever
    drop((results_tx, warns_tx, fails_tx));

    debug!("total setup took {:?}", start.elapsed());

    let mut tracks = HashMap::with_capacity(expected_tracks);
    async {
        while let Some((i, track)) = results_rx.recv().await {
            Span::current().pb_inc(1);
            tracks.insert(i, track);
        }
    }
    .instrument(pb_span)
    .await;

    debug!("tracks: {tracks:#?}");

    info!("getting artist data");

    let tracks = Track::from_spotify_tracks(tracks, &spotify_auth, &*CLIENT).await;

    for handle in searcher_handles {
        if let Err(err) = handle.await {
            warn!("a searcher failed: {err}");
        }
    }

    debug!("collecting fails / warns from channels");

    let mut warnings = Vec::new();
    warns_rx.recv_many(&mut warnings, expected_tracks).await;
    let mut failed = Vec::new();
    failed_rx.recv_many(&mut failed, expected_tracks).await;

    (tracks, warnings, failed)
}

#[inline]
async fn search_one(options: SearchOptions) -> SearchResult {
    let SearchOptions {
        mut tracks,
        yt_auth,
        spotify_auth,
        searchers: _,
        retries,
        isrc,
        no_interaction,
    } = options;

    let track = tracks.remove(0);

    debug!("metadata: {track:#?}");
    info!("searching for {}", track.name);

    let artists = bulk_promote_artists(&track.artists, 50, &spotify_auth, &*CLIENT)
        .await
        .unwrap();
    let query = preferred_query(&track, isrc);

    if let Some(mut results) =
        search_retrying(&query, &yt_auth, retries, &*CLIENT, RETRY_DELAY).await
    {
        results[0].title.push_str("Best Result");

        debug!("got {} results", results.len());

        let choice = if no_interaction || results.len() == 1 {
            let choice = results.iter().position(|r| r.video_id.is_some());
            debug!("default choice was {choice:?}");
            choice
        } else {
            Select::new()
                .with_prompt("Choose link to download")
                .default(0)
                .items(&results)
                .interact()
                .ok()
        }
        .unwrap_or(0);

        let mut warnings = Vec::with_capacity(1);
        if choice != 0 {
            warn!("the best result was not available");
            warnings.push(0);
        }

        let url = results[choice].link();
        let metadata = track.into_metadata_with(artists);

        ([(1, Track::new(url, metadata))].into(), warnings, vec![])
    } else {
        (HashMap::new(), vec![], vec![(1, track)])
    }
}

#[inline]
fn preferred_query(track: &SpotifyTrack, isrc: bool) -> String {
    if isrc && let Some(isrc) = track.external_ids.as_ref().and_then(|ids| ids.isrc.clone()) {
        isrc
    } else {
        track.to_query()
    }
}
