//! Shared HTTP for the keyless metadata catalogs (Deezer, iTunes, TVmaze) and artwork downloads.
//! The User-Agent is generic: it never names the user, their server or their library.

use prism_core::{PrismError, Result};
use serde::de::DeserializeOwned;

pub const USER_AGENT: &str = "PrismMediaServer/0.2 (https://github.com/ArcaneArts/Prism)";

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// A paced GET (see [`crate::polite`]) decoded as JSON.
pub async fn get_json<T: DeserializeOwned>(
    service: &'static str,
    http: &reqwest::Client,
    url: reqwest::Url,
) -> Result<T> {
    crate::polite::get(service, http, url)
        .await
        .map_err(|e| PrismError::Provider(format!("{service} request failed: {e}")))?
        .error_for_status()
        .map_err(|e| PrismError::Provider(format!("{service} HTTP error: {e}")))?
        .json()
        .await
        .map_err(|e| PrismError::Provider(format!("{service} JSON error: {e}")))
}

/// Downloads an image, returning its bytes and MIME type.
pub async fn download_image(http: &reqwest::Client, url: &str) -> Result<(Vec<u8>, String)> {
    let resp = http
        .get(url)
        .send()
        .await
        .map_err(|e| PrismError::Provider(format!("download artwork failed: {e}")))?
        .error_for_status()
        .map_err(|e| PrismError::Provider(format!("download artwork HTTP error: {e}")))?;
    let mime = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .to_string();
    if mime.starts_with("text/") {
        return Err(PrismError::Provider(format!(
            "artwork is {mime}, not an image"
        )));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| PrismError::Provider(format!("read artwork bytes failed: {e}")))?;
    Ok((bytes.to_vec(), mime))
}

/// The year of an ISO date (`2014-06-02`, `2014-06-02T07:00:00Z`).
pub fn year_of(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.get(0..4))
        .and_then(|y| y.parse().ok())
        .filter(|y| *y > 0)
}
