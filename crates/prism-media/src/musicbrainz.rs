use prism_core::{ItemKind, PrismError, Result};
use prism_protocol::IdentifyCandidateDto;
use serde::Deserialize;

const DEFAULT_MB_BASE: &str = "https://musicbrainz.org/ws/2";
const DEFAULT_CAA_BASE: &str = "https://coverartarchive.org";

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

        let resp: MbReleaseSearchResponse = self
            .http
            .get(url)
            .send()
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
                    overview: artist_credit.map(|a| format!("Artist: {a}")),
                    poster_url,
                    backdrop_url: None,
                    confidence: score.clamp(0.1, 1.0),
                    season_number: None,
                    episode_number: None,
                    episode_title: None,
                }
            })
            .collect())
    }

    pub async fn search_recordings(
        &self,
        query: &str,
        artist: Option<&str>,
    ) -> Result<Vec<IdentifyCandidateDto>> {
        let mut lucene = format!("recording:\"{}\"", escape_lucene(query));
        if let Some(a) = artist.filter(|s| !s.trim().is_empty()) {
            lucene.push_str(&format!(" AND artist:\"{}\"", escape_lucene(a)));
        }
        let mut url = url::Url::parse(&format!("{}/recording", self.mb_base))
            .map_err(|e| PrismError::Internal(format!("invalid MusicBrainz URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("query", &lucene)
            .append_pair("fmt", "json")
            .append_pair("limit", "10");

        let resp: MbRecordingSearchResponse = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| {
                PrismError::Internal(format!("MusicBrainz recording request failed: {e}"))
            })?
            .error_for_status()
            .map_err(|e| PrismError::Internal(format!("MusicBrainz HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Internal(format!("MusicBrainz JSON error: {e}")))?;

        Ok(resp
            .recordings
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
                    overview: artist_name.map(|a| format!("Artist: {a}")),
                    poster_url,
                    backdrop_url: None,
                    confidence: score.clamp(0.1, 1.0),
                    season_number: None,
                    episode_number: None,
                    episode_title: None,
                }
            })
            .collect())
    }
}

fn escape_lucene(input: &str) -> String {
    input.replace('"', "\\\"")
}

#[derive(Debug, Deserialize)]
struct MbArtistCredit {
    name: String,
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
    date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MbRecordingSummary {
    id: String,
    title: String,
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
