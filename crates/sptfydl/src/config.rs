use std::{
    env,
    io::{Write, stdin, stdout},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use anyhow::anyhow;
use serde::{Deserialize, Serialize};
use sptfydl_lib::spotify::AccessToken;
use tokio::{fs, io};
use tracing::{debug, info, warn};

use crate::{CLIENT, SPOTIFY_TOKEN_CONFIG_NAME, SpotifyOauth, YTM_DATA_CONFIG_NAME};

/// Find the config directory, creating it if it doesn't exist. If all env vars are not found, defaults to `./`
///
/// # Linux/Unix
///
/// defaults to `XDG_CONFIG_HOME`, falling back to `HOME/.config`
///
/// # Windows
///
/// defaults to `USERPROFILE/.config`
async fn save_dir<'a>() -> &'a Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();

    let config_dir = if let Ok(config) = env::var("XDG_CONFIG_HOME") {
        Path::new(&config).to_path_buf()
    } else if let Ok(home) = env::var("HOME") {
        Path::new(&home).join(".config")
    } else if let Ok(userprofile) = env::var("USERPROFILE") {
        Path::new(&userprofile).join(".config")
    } else {
        warn!("could not find home directory, using cwd");
        Path::new("./").to_path_buf()
    };

    let config_dir = config_dir.join("sptfydl");

    if !config_dir.exists() {
        fs::create_dir_all(&config_dir)
            .await
            .expect("failed to create config dir");
    }

    DIR.get_or_init(|| config_dir)
}

/// Save `T` to file `name` at the config dir found by [`save_dir`].
///
/// # Errors
///
/// - See [`fs::write`].
/// - [`serde_yaml`] serialization failed.
pub async fn save<T: Serialize>(obj: &T, name: &str) -> anyhow::Result<()> {
    fs::write(save_dir().await.join(name), yaml_serde::to_string(obj)?).await?;
    Ok(())
}

/// Load file `name` as `T` from the config dir found by [`save_dir`].
///
/// # Errors
///
/// - See [`fs::write`].
/// - [`yaml_serde`] deserialization failed.
pub async fn load<T: for<'a> Deserialize<'a>>(name: &str) -> anyhow::Result<T> {
    let file = fs::read_to_string(save_dir().await.join(name)).await?;
    Ok(yaml_serde::from_str(&file)?)
}

/// Save `contents` to file `name` at the config dir found by [`save_dir`].
///
/// # Errors
///
/// See [`fs::write`].
pub async fn save_str(contents: &str, name: &str) -> io::Result<()> {
    fs::write(save_dir().await.join(name), contents).await
}

/// Load `file` as a string from the config dir found by [`save_dir`].
///
/// # Errors
///
/// See [`fs::write`].
pub async fn load_str(name: &str) -> io::Result<String> {
    let file = fs::read_to_string(save_dir().await.join(name)).await?;
    Ok(file)
}

#[inline]
pub async fn get_cookies(no_interaction: bool) -> anyhow::Result<String> {
    if let Ok(cookie) = load_str(YTM_DATA_CONFIG_NAME).await {
        return Ok(cookie);
    }

    info!("no saved ytm cookie, need input.");
    info!(
        "please go to https://music.youtube.com and copy-paste your headers to an authenticatied POST request. (https://ytmusicapi.readthedocs.io/en/stable/setup/browser.html#copy-authentication-headers)"
    );

    if no_interaction {
        return Err(anyhow!(
            "required interaction to set cookie but --no-interaction was set."
        ));
    }

    print!("input: ");
    let _ = stdout().flush();
    let cookie = stdin()
        .lines()
        .find(|l| {
            l.as_ref().is_ok_and(|l| {
                l.starts_with("Cookie: ") || l.trim_ascii_start().starts_with("\"cookie:")
            })
        })
        .expect("waiting forever for line")?;

    if let Err(err) = save_str(&cookie, YTM_DATA_CONFIG_NAME).await {
        warn!("failed to save yt cookie: {err}");
    }

    Ok(cookie)
}

/// # Errors
///
/// This function fails if we could not get a new [`AccessToken`].
#[inline]
pub async fn request_token_and_save(oauth: SpotifyOauth) -> anyhow::Result<AccessToken> {
    debug!("requesting new spotify access token");
    let Some(access_token) =
        AccessToken::get(&oauth.client_id, &oauth.client_secret, &*CLIENT).await
    else {
        return Err(anyhow!("could not get access token"));
    };

    if let Err(err) = save(&access_token, SPOTIFY_TOKEN_CONFIG_NAME).await {
        warn!("failed to save new access token: {err}");
    } else {
        debug!("saved new access token");
    }

    Ok(access_token)
}
