use std::{collections::HashMap, fmt::Write, path::Path, process::Stdio, sync::Arc};

use indicatif::ProgressStyle;
use sptfydl_lib::{
    Track,
    spotify::Metadata,
    tag::{Warning as TagWarn, tag_file},
};
use tokio::{
    fs::File,
    io::{self, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStderr, Command},
    sync::mpsc,
};
use tracing::{Instrument, Span, debug, info, info_span, instrument, warn};
use tracing_indicatif::span_ext::IndicatifSpanExt;

use crate::CLIENT;

/// we dont need random lookups so use vec
#[derive(Debug, Default)]
pub struct DownloadResult {
    pub failures: Vec<(usize, Track)>,
    pub tag_warns: Vec<(usize, Vec<TagWarn>)>,
}

impl DownloadResult {
    fn ok() -> Self {
        Self::default()
    }

    fn one_failure(track: Track) -> Self {
        Self {
            failures: vec![(1, track)],
            ..Default::default()
        }
    }

    fn warnings(tag_warns: Vec<(usize, Vec<TagWarn>)>) -> Self {
        Self {
            tag_warns,
            ..Default::default()
        }
    }

    pub async fn generate_report(&self, name: &str) -> io::Result<()> {
        let failures = &self.failures;
        let warns = &self.tag_warns;

        if !failures.is_empty() {
            let name = format!("failed(download)-{name}.txt");
            let mut report = File::create(name).await?;

            let mut buf = String::new();
            for (n, t) in failures {
                buf.clear();
                writeln!(buf, "track #{n}: {t:#?}").expect("write to string");
                report.write_all(buf.as_bytes()).await?;
            }
        }

        if !warns.is_empty() {
            let name = format!("failed(tagging)-{name}.txt");
            let mut report = File::create(name).await?;

            let mut buf = String::new();
            for (n, warns) in warns {
                buf.clear();
                writeln!(buf, "track #{n}: {warns:#?}").expect("write to string");
                report.write_all(buf.as_bytes()).await?;
            }
        }

        Ok(())
    }
}

#[derive(Debug)]
pub struct DownloadOptions {
    pub tracks: HashMap<usize, Track>,
    pub ytdlp_args: Vec<String>,
    pub downloaders: usize,
    pub retry_limit: usize,
    pub show_ytdlp: bool,
    pub should_tag: bool,
    pub mp3: bool,
    /// for if `tracks` has excluded tracks that changes track number padding
    pub max_track_digits: usize,
}

pub async fn download_many(options: DownloadOptions) -> DownloadResult {
    let DownloadOptions {
        tracks,
        ytdlp_args,
        downloaders,
        retry_limit,
        show_ytdlp,
        should_tag,
        mp3,
        max_track_digits: track_padding,
    } = options;

    let tracks_len = tracks.len();

    let (tracks_tx, tracks_rx) = async_channel::bounded(downloaders);
    // we dont want this channel to block on `send`s
    let (retry_tx, retry_rx) = async_channel::bounded(tracks_len);
    // err with failed tracks, ok with tag warns
    let (results_tx, mut results_rx) = mpsc::channel(tracks_len);

    tokio::spawn(async move {
        for track in tracks {
            tracks_tx.send(track).await.expect("channel should be open");
        }
    });

    let pb_span = info_span!("pb");

    pb_span.pb_set_style(
        &ProgressStyle::with_template("{wide_bar} {pos}/{len} ({elapsed}) (eta: {eta})")
            .expect("valid template"),
    );
    pb_span.pb_set_length(tracks_len as u64);

    pb_span.pb_start();

    let ytdlp_args: Arc<[String]> = Arc::from(ytdlp_args);

    let mut downloader_handles = Vec::with_capacity(downloaders);
    for task in 0..downloaders {
        let retry_tx = retry_tx.clone();
        let retry_rx = retry_rx.clone();
        let tracks = tracks_rx.clone();
        let results = results_tx.clone();
        let args = ytdlp_args.clone();

        let handle = tokio::spawn(
            async move {
                loop {
                    debug!("waiting for url");

                    // `urls_tx` will be dropped once all urls are sent,
                    // closing the channel, meaning that eventually
                    // `recv()` will return an error, letting the task end.
                    //
                    // conversely, the `failed` channel has multiple cloned senders,
                    // meaning the channel will not close until all tasks end:
                    // using `try_recv()` ensures that the task will end instead of waiting forever.
                    let result = match tracks.recv().await {
                        Ok((i, url)) => Ok((0, i, url)),
                        Err(_) => retry_rx.try_recv(),
                    };

                    let Ok((retry, track_num, track)) = result else {
                        debug!("no more urls");
                        return;
                    };

                    if retry > retry_limit.saturating_sub(1) {
                        let url = track.url.as_ref();
                        warn!(
                            "track {track_num}: {} reached retry limit",
                            url.expect("we retried so there must be an url")
                        );
                        let result = (track_num, Err(track));
                        results.send(result).await.expect("shouldnt be closed");
                        continue;
                    }

                    let Some(url) = track.url else {
                        warn!("track {track_num}: had no url");
                        let result = (track_num, Err(track));
                        results.send(result).await.expect("shouldnt be closed");
                        continue;
                    };

                    info!("track {track_num}: {url}");
                    let (output_file, url) = ytdlp(
                        url,
                        Some(track_num),
                        retry,
                        track_padding,
                        show_ytdlp,
                        &args,
                    )
                    .await;

                    if let Some(path) = output_file {
                        let warns =
                            run_tagger(path.as_ref(), track.metadata, &url, should_tag, mp3).await;
                        let result = (track_num, Ok(warns));
                        results.send(result).await.expect("shouldnt be closed");
                    } else {
                        retry_tx
                            .send((retry + 1, track_num, Track::new(Some(url), track.metadata)))
                            .await
                            .expect("channel should be open");
                    }
                }
            }
            .instrument(info_span!("downloader", id = task + 1)),
        );
        downloader_handles.push(handle);
    }

    drop(results_tx);

    let mut tag_warns = Vec::new();
    let mut failures = Vec::new();
    async {
        while let Some((track_num, result)) = results_rx.recv().await {
            match result {
                Ok(warns) => {
                    if let Some(warns) = warns {
                        tag_warns.push((track_num, warns));
                    }
                    Span::current().pb_inc(1);
                }
                Err(error) => {
                    failures.push((track_num, error));
                }
            }
        }
    }
    .instrument(pb_span)
    .await;

    for handle in downloader_handles {
        if let Err(err) = handle.await {
            warn!("a downloader failed: {err}");
        }
    }

    DownloadResult {
        failures,
        tag_warns,
    }
}

pub async fn download_one(options: DownloadOptions) -> DownloadResult {
    let DownloadOptions {
        tracks,
        ref ytdlp_args,
        downloaders: _,
        retry_limit,
        show_ytdlp,
        should_tag,
        mp3,
        max_track_digits: padding,
    } = options;

    let tracks_len = tracks.len();

    let (num, track) = tracks.into_iter().next().unwrap();
    let failure = track.clone();

    let Track { url, metadata } = track;
    let Some(mut url) = url else {
        warn!("no url to download");
        return DownloadResult::one_failure(failure);
    };

    let num = (tracks_len > 1).then_some(num);

    info!("downloading {url}");
    for attempt in 0..=retry_limit {
        let (output_file, new_url) =
            ytdlp(url, num, attempt, padding, show_ytdlp, ytdlp_args).await;

        url = new_url;

        if let Some(path) = output_file {
            let warnings = run_tagger(path.as_ref(), metadata, &url, should_tag, mp3).await;
            if let Some(warnings) = warnings {
                let warnings = [(1, warnings)].into_iter().collect();
                return DownloadResult::warnings(warnings);
            }
            return DownloadResult::ok();
        }
    }

    DownloadResult::one_failure(failure)
}

/// returns a (`output_file`, `url`). `output_file` will always be `Some` on success.
#[inline]
#[instrument(skip(url, args, retry, track_padding, show_output), fields(try = retry + 1))]
async fn ytdlp(
    url: String,
    track: Option<usize>,
    retry: usize,
    track_padding: usize,
    show_output: bool,
    args: &[String],
) -> (Option<String>, String) {
    let mut ytdlp = Command::new("yt-dlp");
    ytdlp.arg(&url);
    if let Some(track) = track {
        // yt-dlp output template
        ytdlp.args([
            "-o",
            &format!("{track:0>track_padding$} - %(title)s [%(id)s].%(ext)s"),
        ]);
    }
    if show_output {
        ytdlp.arg("--verbose");
    }
    let ytdlp = ytdlp
        .args(["-f", "ba"])
        .args(["--quiet", "--print", "after_move:filepath"])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut ytdlp) = ytdlp else {
        warn!("failed to spawn yt-dlp");
        return (None, url);
    };

    redir_output(
        Span::current(),
        ytdlp.stderr.take().expect("stderr is always captured"),
        !show_output,
    );

    let result = ytdlp.wait_with_output().await;

    if let Ok(result) = result {
        let status = result.status;

        if status.success() {
            let path = String::from_utf8(result.stdout[0..result.stdout.len() - 1].to_vec())
                .expect("should be utf8");
            return (Some(path), url);
        }

        warn!("yt-dlp terminated with {status}");
    }

    (None, url)
}

/// only warns if user set --mp3, but still tag in case user converts file to a different but supported format.
async fn run_tagger(
    path: &Path,
    metadata: Metadata,
    url: &str,
    should_tag: bool,
    mp3: bool,
) -> Option<Vec<TagWarn>> {
    if !should_tag {
        return None;
    }
    match tag_file(path, metadata, Some(url), &*CLIENT).await {
        Ok(fails) => fails,
        Err(err) => {
            if mp3 {
                warn!("failed to tag file {path:?}: {err}");
            }
            None
        }
    }
}

fn redir_output(span: Span, stderr: ChildStderr, warn: bool) {
    let mut stderr = BufReader::new(stderr).lines();

    tokio::spawn(
        async move {
            while let Ok(Some(line)) = stderr.next_line().await {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if warn {
                    warn!("{line}");
                } else {
                    info!("{line}");
                }
            }
        }
        .instrument(span),
    );
}
