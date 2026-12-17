use prism_core::{ItemKind, PrismError, Result};
use prism_protocol::{ArtworkCandidateDto, ArtworkSlot, IdentifyCandidateDto};
use serde::Deserialize;

use crate::metadata_match::RecordingCandidate;

const DEFAULT_MB_BASE: &str = "https://musicbrainz.org/ws/2";
const DEFAULT_CAA_BASE: &str = "https://coverartarchive.org";
/// Pacing key for [`crate::polite::wait_turn`].
const SERVICE: &str = "musicbrainz";

#[derive(Clone)]
pub struct MusicBrainzClient {
    http: reqwest::Client,
    mb_base: String,
    caa_base: String,
}

impl MusicBrainzClient {
    pub fn new(mb_base_override: Option<String>, caa_base_override: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("PrismMediaServer/0.2 (https://github.com/ArcaneArts/Prism)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            mb_base: mb_base_override
                .unwrap_or_else(|| DEFAULT_MB_BASE.to_string())
                .trim_end_matches('/')
                .to_string(),
            caa_base: caa_base_override
                .unwrap_or_else(|| DEFAULT_CAA_BASE.to_string())
                .trim_end_matches('/')
                .to_string(),
        }
    }

    /// A release's front covers from the Cover Art Archive (none when it has no art).
    pub async fn release_art(&self, mbid: &str) -> Result<Vec<ArtworkCandidateDto>> {
        let url = reqwest::Url::parse(&format!("{}/release/{mbid}", self.caa_base))
            .map_err(|e| PrismError::Internal(format!("invalid Cover Art Archive URL: {e}")))?;
        let resp = crate::polite::get(SERVICE, &self.http, url)
            .await
            .map_err(|e| PrismError::Provider(format!("Cover Art Archive failed: {e}")))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        let art: CaaRelease = resp
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("Cover Art Archive HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("Cover Art Archive decode failed: {e}")))?;
        Ok(art
            .images
            .into_iter()
            .filter(|i| i.front || i.types.iter().any(|t| t == "Front"))
            .map(|i| ArtworkCandidateDto {
                slot: ArtworkSlot::Poster,
                url: i.thumbnails.large.unwrap_or(i.image),
                source: "Cover Art Archive".into(),
                width: None,
                height: None,
            })
            .collect())
    }

    pub async fn search_releases(
        &self,
        query: &str,
        artist: Option<&str>,
    ) -> Result<Vec<IdentifyCandidateDto>> {
        let mut lucene = format!("release:\"{}\"", escape_lucene(query));
        if let Some(a) = artist.filter(|s| !s.trim().is_empty()) {
            lucene.push_str(&format!(" AND artist:\"{}\"", escape_lucene(a)));
        }
        let mut url = url::Url::parse(&format!("{}/release", self.mb_base))
            .map_err(|e| PrismError::Internal(format!("invalid MusicBrainz URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("query", &lucene)
            .append_pair("fmt", "json")
            .append_pair("limit", "10");

        let resp: MbReleaseSearchResponse = crate::polite::get(SERVICE, &self.http, url)
            .await
            .map_err(|e| PrismError::Internal(format!("MusicBrainz request failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Internal(format!("MusicBrainz HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Internal(format!("MusicBrainz JSON error: {e}")))?;

        Ok(resp
            .releases
            .into_iter()
            .map(|r| {
                let year = r
                    .date
                    .as_deref()
                    .and_then(|d| d.get(0..4))
                    .and_then(|s| s.parse::<i32>().ok());
                let artist_credit = r
                    .artist_credit
                    .as_ref()
                    .and_then(|ac| ac.first())
                    .map(|c| c.name.clone());
                let poster_url = Some(format!("{}/release/{}/front-500", self.caa_base, r.id));
                let score = r.score.unwrap_or(75) as f32 / 100.0;
                IdentifyCandidateDto {
                    provider: "musicbrainz".into(),
                    external_id: r.id,
                    item_kind: ItemKind::Album,
                    title: r.title,
                    year,
                    overview: artist_credit.as_ref().map(|a| format!("Artist: {a}")),
                    poster_url,
                    backdrop_url: None,
                    confidence: score.clamp(0.1, 1.0),
                    season_number: None,
                    episode_number: None,
                    episode_title: None,
                    origin_country: Vec::new(),
                    person: artist_credit,
                }
            })
            .collect())
    }

    pub async fn search_recordings(
        &self,
        query: &str,
        artist: Option<&str>,
    ) -> Result<Vec<IdentifyCandidateDto>> {
        let recordings = self.fetch_recordings(query, artist).await?;
        Ok(recordings
            .into_iter()
            .map(|r| {
                let first_rel = r.releases.as_ref().and_then(|rels| rels.first());
                let poster_url =
                    first_rel.map(|rel| format!("{}/release/{}/front-500", self.caa_base, rel.id));
                let year = first_rel
                    .and_then(|rel| rel.date.as_deref())
                    .and_then(|d| d.get(0..4))
                    .and_then(|s| s.parse::<i32>().ok());
                let artist_name = r
                    .artist_credit
                    .as_ref()
                    .and_then(|ac| ac.first())
                    .map(|c| c.name.clone());
                let score = r.score.unwrap_or(75) as f32 / 100.0;
                IdentifyCandidateDto {
                    provider: "musicbrainz".into(),
                    external_id: r.id,
                    item_kind: ItemKind::Track,
                    title: r.title,
                    year,
                    overview: artist_name.as_ref().map(|a| format!("Artist: {a}")),
                    poster_url,
                    backdrop_url: None,
                    confidence: score.clamp(0.1, 1.0),
                    season_number: None,
                    episode_number: None,
                    episode_title: None,
                    origin_country: Vec::new(),
                    person: artist_name,
                }
            })
            .collect())
    }

    /// Recordings titled `title` (by `artist` when known), as typed candidates for
    /// [`crate::metadata_match::judge_recordings`].
    pub async fn find_recordings(
        &self,
        title: &str,
        artist: Option<&str>,
    ) -> Result<Vec<RecordingCandidate>> {
        let recordings = self.fetch_recordings(title, artist).await?;
        Ok(recordings
            .into_iter()
            .map(|r| {
                let credits = r.artist_credit.unwrap_or_default();
                let artist_credit = credits
                    .iter()
                    .map(|c| format!("{}{}", c.name, c.joinphrase.as_deref().unwrap_or("")))
                    .collect::<String>()
                    .trim()
                    .to_string();
                let release = r.releases.as_ref().and_then(|rels| rels.first());
                RecordingCandidate {
                    provider: "musicbrainz".into(),
                    cover_url: release.map(|rel| self.release_cover_url(&rel.id)),
                    recording_id: r.id,
                    title: r.title,
                    artist_credit,
                    artists: credits.into_iter().map(|c| c.name).collect(),
                    length_ms: r.length,
                    release_id: release.map(|rel| rel.id.clone()),
                    release_title: release.and_then(|rel| rel.title.clone()),
                    year: release
                        .and_then(|rel| rel.date.as_deref())
                        .and_then(|d| d.get(0..4))
                        .and_then(|y| y.parse().ok()),
                    score: r.score.unwrap_or(0),
                    ..Default::default()
                }
            })
            .collect())
    }

    /// Up to ten recordings titled `title`, by `artist` when given.
    async fn fetch_recordings(
        &self,
        title: &str,
        artist: Option<&str>,
    ) -> Result<Vec<MbRecordingSummary>> {
        let mut lucene = format!("recording:\"{}\"", escape_lucene(title));
        if let Some(a) = artist.filter(|s| !s.trim().is_empty()) {
            lucene.push_str(&format!(" AND artist:\"{}\"", escape_lucene(a)));
        }
        let mut url = url::Url::parse(&format!("{}/recording", self.mb_base))
            .map_err(|e| PrismError::Internal(format!("invalid MusicBrainz URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("query", &lucene)
            .append_pair("fmt", "json")
            .append_pair("limit", "10");
        let resp: MbRecordingSearchResponse = crate::polite::get(SERVICE, &self.http, url)
            .await
            .map_err(|e| {
                PrismError::Internal(format!("MusicBrainz recording request failed: {e}"))
            })?
            .error_for_status()
            .map_err(|e| PrismError::Internal(format!("MusicBrainz HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Internal(format!("MusicBrainz JSON error: {e}")))?;
        Ok(resp.recordings)
    }

    /// Cover Art Archive front image of a release.
    pub fn release_cover_url(&self, release_id: &str) -> String {
        format!("{}/release/{release_id}/front-500", self.caa_base)
    }
}

fn escape_lucene(input: &str) -> String {
    input.replace('"', "\\\"")
}

#[derive(Debug, Deserialize)]
struct MbArtistCredit {
    name: String,
    #[serde(default)]
    joinphrase: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MbReleaseSummary {
    id: String,
    title: String,
    date: Option<String>,
    score: Option<u32>,
    #[serde(rename = "artist-credit")]
    artist_credit: Option<Vec<MbArtistCredit>>,
}

#[derive(Debug, Deserialize)]
struct MbReleaseSearchResponse {
    #[serde(default)]
    releases: Vec<MbReleaseSummary>,
}

#[derive(Debug, Deserialize)]
struct MbRecordingRelease {
    id: String,
    #[serde(default)]
    title: Option<String>,
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MbRecordingSummary {
    id: String,
    title: String,
    #[serde(default)]
    length: Option<i64>,
    score: Option<u32>,
    #[serde(rename = "artist-credit")]
    artist_credit: Option<Vec<MbArtistCredit>>,
    releases: Option<Vec<MbRecordingRelease>>,
}

#[derive(Debug, Deserialize)]
struct MbRecordingSearchResponse {
    #[serde(default)]
    recordings: Vec<MbRecordingSummary>,
}

#[derive(Deserialize)]
struct CaaRelease {
    #[serde(default)]
    images: Vec<CaaImage>,
}

#[derive(Deserialize)]
struct CaaImage {
    image: String,
    #[serde(default)]
    front: bool,
    #[serde(default)]
    types: Vec<String>,
    #[serde(default)]
    thumbnails: CaaThumbnails,
}

#[derive(Deserialize, Default)]
struct CaaThumbnails {
    #[serde(default)]
    large: Option<String>,
}
