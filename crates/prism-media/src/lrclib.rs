//! LRCLIB (no key): synced lyrics for a track by its artist, title, album and length. Paced like
//! the other public catalogs ([`crate::polite`]).

use prism_core::{PrismError, Result};
use serde::Deserialize;

use crate::metadata_match::normalize_for_match;
use crate::web;

pub const DEFAULT_LRCLIB_BASE: &str = "https://lrclib.net";
const SERVICE: &str = "lrclib";

/// Lyrics LRCLIB holds for a track.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundLyrics {
    /// LRC text with `[mm:ss.xx]` timestamps.
    pub synced: Option<String>,
    pub plain: Option<String>,
    /// LRCLIB marks the track as having no words.
    pub instrumental: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

impl Record {
    fn into_found(self) -> FoundLyrics {
        let keep = |s: Option<String>| s.filter(|t| !t.trim().is_empty());
        FoundLyrics {
            synced: keep(self.synced_lyrics),
            plain: keep(self.plain_lyrics),
            instrumental: self.instrumental,
        }
    }
}

#[derive(Clone)]
pub struct LrclibClient {
    http: reqwest::Client,
    base: String,
}

impl LrclibClient {
    pub fn new(base_override: Option<String>) -> Self {
        Self {
            http: web::client(),
            base: base_override
                .unwrap_or_else(|| DEFAULT_LRCLIB_BASE.into())
                .trim_end_matches('/')
                .to_string(),
        }
    }

    fn url(&self, path: &str, pairs: &[(&str, String)]) -> Result<reqwest::Url> {
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| PrismError::Internal(format!("invalid LRCLIB URL: {e}")))?;
        url.query_pairs_mut().extend_pairs(pairs);
        Ok(url)
    }

    /// Lyrics for the track, or `None` when LRCLIB has none. The exact lookup needs the album
    /// and length; without them, or when it misses, a search by artist and title is taken only
    /// when the names agree and the length is within two seconds.
    pub async fn find(
        &self,
        artist: &str,
        title: &str,
        album: Option<&str>,
        duration_ms: Option<i64>,
    ) -> Result<Option<FoundLyrics>> {
        let secs = duration_ms.map(|d| (d as f64 / 1000.0).round() as i64);
        if let (Some(album), Some(secs)) = (album.filter(|a| !a.trim().is_empty()), secs) {
            let url = self.url(
                "/api/get",
                &[
                    ("artist_name", artist.to_string()),
                    ("track_name", title.to_string()),
                    ("album_name", album.to_string()),
                    ("duration", secs.to_string()),
                ],
            )?;
            let resp = crate::polite::get(SERVICE, &self.http, url)
                .await
                .map_err(|e| PrismError::Provider(format!("lrclib request failed: {e}")))?;
            if resp.status() != reqwest::StatusCode::NOT_FOUND {
                let record: Record = resp
                    .error_for_status()
                    .map_err(|e| PrismError::Provider(format!("lrclib HTTP error: {e}")))?
                    .json()
                    .await
                    .map_err(|e| PrismError::Provider(format!("lrclib JSON error: {e}")))?;
                return Ok(Some(record.into_found()));
            }
        }
        let url = self.url(
            "/api/search",
            &[
                ("artist_name", artist.to_string()),
                ("track_name", title.to_string()),
            ],
        )?;
        let resp = crate::polite::get(SERVICE, &self.http, url)
            .await
            .map_err(|e| PrismError::Provider(format!("lrclib request failed: {e}")))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let records: Vec<Record> = resp
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("lrclib HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("lrclib JSON error: {e}")))?;
        let (want_artist, want_title) = (normalize_for_match(artist), normalize_for_match(title));
        Ok(records
            .into_iter()
            .filter(|r| {
                r.track_name.as_deref().map(normalize_for_match).as_deref()
                    == Some(want_title.as_str())
                    && r.artist_name
                        .as_deref()
                        .map(normalize_for_match)
                        .is_some_and(|a| a.contains(&want_artist) || want_artist.contains(&a))
            })
            .filter(|r| match (secs, r.duration) {
                (Some(s), Some(d)) => (s as f64 - d).abs() <= 2.0,
                _ => false,
            })
            .max_by_key(|r| (r.synced_lyrics.is_some(), r.plain_lyrics.is_some()))
            .map(Record::into_found))
    }
}
