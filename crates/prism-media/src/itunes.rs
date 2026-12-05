//! The iTunes Search API (no key): songs with album, release date, track number and cover art.
//! Paced to about 20 requests a minute ([`crate::polite`]).

use prism_core::Result;
use serde::Deserialize;

use crate::metadata_match::{split_genres, RecordingCandidate};
use crate::web;

pub const DEFAULT_ITUNES_BASE: &str = "https://itunes.apple.com";
const SERVICE: &str = "itunes";

#[derive(Clone)]
pub struct ITunesClient {
    http: reqwest::Client,
    base: String,
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    results: Vec<Song>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Song {
    #[serde(default)]
    track_id: Option<u64>,
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    collection_id: Option<u64>,
    #[serde(default)]
    collection_name: Option<String>,
    #[serde(default)]
    collection_artist_name: Option<String>,
    #[serde(default)]
    artwork_url100: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    track_time_millis: Option<i64>,
    #[serde(default)]
    track_number: Option<i32>,
    #[serde(default)]
    primary_genre_name: Option<String>,
}

impl ITunesClient {
    pub fn new(base_override: Option<String>) -> Self {
        Self {
            http: web::client(),
            base: base_override
                .unwrap_or_else(|| DEFAULT_ITUNES_BASE.into())
                .trim_end_matches('/')
                .to_string(),
        }
    }

    /// Songs matching `artist title`.
    pub async fn find_songs(
        &self,
        title: &str,
        artist: Option<&str>,
    ) -> Result<Vec<RecordingCandidate>> {
        let term = match artist {
            Some(a) => format!("{a} {title}"),
            None => title.to_string(),
        };
        let mut url = reqwest::Url::parse(&format!("{}/search", self.base))
            .map_err(|e| prism_core::PrismError::Internal(format!("invalid iTunes URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("term", &term)
            .append_pair("media", "music")
            .append_pair("entity", "song")
            .append_pair("limit", "10");
        let resp: SearchResponse = web::get_json(SERVICE, &self.http, url).await?;
        Ok(resp.results.into_iter().filter_map(to_candidate).collect())
    }
}

/// `Surface - Single` → `Surface`; `Pushing Through - EP` → `Pushing Through`.
pub fn album_title(collection: &str) -> String {
    let t = collection.trim();
    for suffix in [" - Single", " - EP"] {
        if let Some(stripped) = t.strip_suffix(suffix) {
            return stripped.trim().to_string();
        }
    }
    t.to_string()
}

/// The 100px artwork URL rewritten to ask for a 1000px image.
pub fn large_artwork(url: &str) -> String {
    url.replace("100x100bb", "1000x1000bb")
}

fn to_candidate(s: Song) -> Option<RecordingCandidate> {
    let title = s.track_name?;
    let artist = s.artist_name?;
    Some(RecordingCandidate {
        provider: SERVICE.into(),
        recording_id: s.track_id?.to_string(),
        title,
        artists: vec![artist.clone()],
        album_artist: s
            .collection_artist_name
            .filter(|a| !a.eq_ignore_ascii_case(&artist)),
        artist_credit: artist,
        length_ms: s.track_time_millis,
        release_id: s.collection_id.map(|id| id.to_string()),
        release_title: s.collection_name.as_deref().map(album_title),
        cover_url: s.artwork_url100.as_deref().map(large_artwork),
        track_number: s.track_number,
        year: web::year_of(s.release_date.as_deref()),
        score: 100,
        genres: s
            .primary_genre_name
            .as_deref()
            .map(split_genres)
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_ep_suffixes_are_dropped_and_artwork_enlarged() {
        assert_eq!(album_title("Surface - Single"), "Surface");
        assert_eq!(album_title("Pushing Through - EP"), "Pushing Through");
        assert_eq!(
            album_title("Monstercat 018 - Frontier"),
            "Monstercat 018 - Frontier"
        );
        assert_eq!(
            large_artwork("https://is1.mzstatic.com/x/cover.jpg/100x100bb.jpg"),
            "https://is1.mzstatic.com/x/cover.jpg/1000x1000bb.jpg"
        );
    }
}
