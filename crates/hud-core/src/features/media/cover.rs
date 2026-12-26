//! Album covers that a player names by their address.

use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);
pub const MOST: usize = 5 * 1024 * 1024;

/// Only covers on Spotify's image CDN are fetched.
pub fn allowed(url: &str) -> bool {
    url.starts_with("https://i.scdn.co/")
}

/// Fetches a cover, if it is there. Called from blocking threads, so it runs its own small runtime.
pub fn fetch(url: &str) -> Option<(String, Vec<u8>)> {
    if !allowed(url) {
        return None;
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .timeout(WAIT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()?;
        let res = client.get(url).send().await.ok()?.error_for_status().ok()?;
        let kind = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .filter(|k| k.starts_with("image/"))
            .unwrap_or("image/jpeg")
            .to_string();
        let bytes = res.bytes().await.ok()?;
        (!bytes.is_empty() && bytes.len() <= MOST).then(|| (kind, bytes.to_vec()))
    })
}
