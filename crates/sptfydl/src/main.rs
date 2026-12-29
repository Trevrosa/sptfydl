use std::{collections::HashMap, path::PathBuf, process::exit, sync::LazyLock, time::Instant};

use anyhow::{Context, anyhow};
use clap::{ArgAction, Parser, ValueEnum};
use console::Term;
use dialoguer::{Input, Password};
use indicatif::{HumanDuration, ProgressStyle};
use reqwest::Client;
use reqwest_middleware::{ClientBuilder, ClientWithMiddleware};
use serde::{Deserialize, Serialize};
use tracing::{Level, debug, info, warn};
use tracing_indicatif::IndicatifLayer;
use tracing_subscriber::{filter::Targets, fmt, layer::SubscriberExt, util::SubscriberInitExt};

use sptfydl_lib::{
    spotify::AccessToken,
    ytmusic::auth::{Browser, parse_cookie},
};

use crate::{
    config::{get_cookies, load, request_token_and_save, save},
    download::{DownloadOptions, download_many, download_one},
    existing::{detect_existing, fix_padding, get_max_track_digits},
    search::extract_spotify,
    tracker::{REQUESTS, SpotifyApiTracker},
};

mod config;
mod download;
mod existing;
mod search;
mod tracker;

pub static CLIENT: LazyLock<ClientWithMiddleware> = LazyLock::new(|| {
    let client = Client::new();
    ClientBuilder::new(client).with(SpotifyApiTracker).build()
});

const SPOTIFY_CONFIG_NAME: &str = "spotify_oauth.yaml";
const SPOTIFY_TOKEN_CONFIG_NAME: &str = "spotify_token.yaml";
const YTM_DATA_CONFIG_NAME: &str = "ytm_browser_data";

#[allow(unused)]
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
enum Format {
    Mp3,
    Flac,
    Original,
}

#[allow(clippy::struct_excessive_bools, clippy::struct_field_names)]
#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    /// The Spotify url to download.
    url: String,

    /// The format to download songs to.
    #[arg(short, long, value_enum, default_value_t = Format::Mp3)]
    format: Format,

    /// The path to output to.
    #[arg(short = 'P', long)]
    path: Option<PathBuf>,

    /// The number of concurrent downloads.
    #[arg(short, long, default_value_t = 5)]
    downloaders: usize,

    /// The number of concurrent searches.
    #[arg(short, long, default_value_t = 3)]
    searchers: usize,

    /// Prefer isrc for searches. Useful for when you want a specific recording of a song.
    #[arg(long)]
    isrc: bool,

    /// Don't skip existing files.
    #[arg(long)]
    no_skip: bool,

    /// Disable tagging of mp3 files.
    #[arg(long)]
    no_metadata: bool,

    /// Skip prompts; always choose the default or first available option. Only applies to single-track downloads.
    #[arg(short, long)]
    no_interaction: bool,

    /// The number of retries allowed for downloads.
    #[arg(long, default_value_t = 5)]
    download_retries: usize,

    /// The number of retries allowed for searches.
    #[arg(long, default_value_t = 3)]
    search_retries: usize,

    /// Show the output of ytdlp commands.
    #[arg(long)]
    show_ytdlp: bool,

    /// Be a bit more verbose. Can be applied more than once (-v, -vv)
    #[arg(short, long, action = ArgAction::Count)]
    verbose: u8,

    /// Additional args for yt-dlp.
    #[arg(last = true)]
    ytdlp_args: Vec<String>,
}

// TODO: generate structured reports with json

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let filter = match args.verbose {
        0 => Level::INFO,
        1 => Level::DEBUG,
        2..=u8::MAX => Level::TRACE,
    };

    let indicatif_layer = IndicatifLayer::new().with_max_progress_bars(
        11, // 5 downloaders default, + 5 for each ytdlp subspan, + 1 for progress bar
        Some(
            ProgressStyle::with_template("...and {pending_progress_bars} more not shown above.")
                .expect("valid template"),
        ),
    );

    tracing_subscriber::registry()
        .with(
            fmt::layer()
                .without_time()
                .compact()
                .with_writer(indicatif_layer.get_stderr_writer()),
        )
        .with(Targets::new().with_target("sptfydl", filter))
        .with(indicatif_layer)
        .init();

    ctrlc::set_handler(handle_exit)?;

    let mut ytdlp_args = args.ytdlp_args;

    ytdlp_args.push("--no-playlist".to_string());
    ytdlp_args.push("--restrict-filenames".to_string());

    match args.format {
        Format::Mp3 | Format::Flac => ytdlp_args.push("--extract-audio".to_string()),
        Format::Original => (),
    }

    match args.format {
        Format::Mp3 => ytdlp_args.extend(["--audio-format", "mp3"].map(ToString::to_string)),
        Format::Flac => ytdlp_args.extend(["--audio-format", "flac"].map(ToString::to_string)),
        Format::Original => (),
    }

    let (token, yt_auth) = get_auth(args.no_interaction).await?;

    let start = Instant::now();
    let extraction = extract_spotify(
        token,
        yt_auth,
        &args.url,
        args.searchers,
        args.no_interaction,
        args.search_retries,
        args.isrc,
    )
    .await
    .context("extracting youtube urls from spotify")?;
    let search_time = start.elapsed();

    extraction.generate_report().await?;

    let path = args
        .path
        .as_ref()
        .map(|p| p.to_string_lossy())
        .or_else(|| extraction.name().map(Into::into));

    let existing = if let Some(ref path) = path {
        let path = path.replace('/', "");
        let existing = detect_existing(args.format, args.no_skip, path.as_ref()).await;
        ytdlp_args.extend(["-P".to_string(), path]);
        existing.unwrap_or_default()
    } else {
        HashMap::new()
    };

    let max_track_digits = get_max_track_digits(extraction.tracks());

    let mut tracks = extraction.tracks().clone();
    for n in existing.keys() {
        tracks.remove(n);
    }

    let start = Instant::now();
    let options = DownloadOptions {
        tracks,
        ytdlp_args,
        downloaders: args.downloaders,
        retry_limit: args.download_retries,
        show_ytdlp: args.show_ytdlp,
        should_tag: !args.no_metadata,
        mp3: args.format == Format::Mp3,
    };
    let download = if options.tracks.is_empty() {
        warn!("no tracks to download");
        download::DownloadResult::default()
    } else if options.tracks.len() == 1 {
        // for if we exclude all the other tracks of a playlist
        // and also pad correctly
        download_one(options, extraction.tracks().len() > 1, max_track_digits).await
    } else {
        download_many(options).await
    };
    let download_time = start.elapsed();

    info!(
        "took {} to download {} tracks ({search_time:?} to search, {download_time:?} to download)",
        HumanDuration(search_time + download_time),
        extraction.tracks().len()
    );

    info!("used {REQUESTS:?} spotify api calls in total");

    if !existing.is_empty() {
        fix_padding(&existing, max_track_digits).await?;
        existing::generate_report(&existing, extraction.name_or()).await?;
        warn!(
            "skipped {} tracks because they already existed, check report named `skipped-...txt`",
            existing.len()
        );
        warn!("if you want to redownload those tracks, run again after deleting those files");
        warn!("or, to redownload all of them, run again with the --no-skip flag");
    }

    if !extraction.warnings.is_empty() {
        warn!(
            "these tracks could be incorrect: {:#?}",
            extraction.warnings()
        );
    }

    let failed = extraction.failures.len();
    if failed > 0 {
        warn!("{failed} songs failed to search, check report named `failed(search)-...txt`",);
    }

    download.generate_report(extraction.name_or()).await?;

    let failed = download.failures.len();
    if failed > 0 {
        warn!("{failed} songs failed to download, check report named `failed(download)-...txt`");
    }

    let warns = download.tag_warns.len();
    if warns > 0 {
        warn!("{warns} songs have missing metadata, check report named `failed(tagging)-...txt`");
    }

    Ok(())
}

fn handle_exit() {
    let term = Term::stdout();
    if let Err(err) = term.show_cursor() {
        warn!("failed to show cursor: {err}");
    }
    exit(1);
}

#[derive(Serialize, Deserialize)]
struct SpotifyOauth {
    client_id: String,
    client_secret: String,
}

#[inline]
pub async fn get_auth(no_interaction: bool) -> anyhow::Result<(AccessToken, Browser)> {
    let oauth = get_spotify_oauth().await?;

    let token = load::<AccessToken>(SPOTIFY_TOKEN_CONFIG_NAME).await;
    let token = if let Ok(token) = token
        && !token.expired()
    {
        debug!("got non-expired spotify token from cache");
        token
    } else {
        request_token_and_save(oauth).await?
    };

    let yt_auth = {
        let raw_cookie = get_cookies(no_interaction).await?;
        let cookie = parse_cookie(&raw_cookie).ok_or(anyhow!("failed to parse cookie"))?;
        Browser::new(cookie)
    };

    Ok((token, yt_auth))
}

#[inline]
async fn get_spotify_oauth() -> anyhow::Result<SpotifyOauth> {
    if let Ok(oauth) = load(SPOTIFY_CONFIG_NAME).await {
        Ok(oauth)
    } else {
        let client_id = Input::new()
            .with_prompt("spotify client_id?")
            .interact_text()?;
        let client_secret = Password::new()
            .with_prompt("spotify client_secret?")
            .interact()?;

        let oauth = SpotifyOauth {
            client_id,
            client_secret,
        };
        save(&oauth, SPOTIFY_CONFIG_NAME).await?;

        Ok(oauth)
    }
}
