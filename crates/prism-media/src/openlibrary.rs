use prism_core::{ItemKind, PrismError, Result};
use prism_protocol::IdentifyCandidateDto;
use serde::Deserialize;

use crate::metadata_match::BookCandidate;

const DEFAULT_OPENLIBRARY_BASE: &str = "https://openlibrary.org";
const DEFAULT_OPENLIBRARY_COVERS: &str = "https://covers.openlibrary.org";
const DEFAULT_AUDNEXUS_BASE: &str = "https://api.audnex.us";
/// Pacing key for [`crate::polite::wait_turn`].
const SERVICE: &str = "openlibrary";

#[derive(Debug, Clone, Deserialize)]
pub struct AudnexusAuthor {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AudnexusBook {
    pub asin: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub summary: Option<String>,
    pub image: Option<String>,
    #[serde(default)]
    pub authors: Vec<AudnexusAuthor>,
    #[serde(default)]
    pub narrators: Vec<AudnexusAuthor>,
    #[serde(rename = "releaseDate")]
    pub release_date: Option<String>,
    #[serde(rename = "publisherName")]
    pub publisher_name: Option<String>,
}

#[derive(Clone)]
pub struct OpenLibraryClient {
    http: reqwest::Client,
    ol_base: String,
    covers_base: String,
    audnexus_base: String,
}

impl OpenLibraryClient {
    pub fn new(ol_base_override: Option<String>, audnexus_base_override: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("PrismMediaServer/0.2 (https://github.com/ArcaneArts/Prism)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let covers_base = ol_base_override
            .as_ref()
            .map(|u| u.trim_end_matches('/').to_string())
            .unwrap_or_else(|| DEFAULT_OPENLIBRARY_COVERS.to_string());
        Self {
            http,
            ol_base: ol_base_override
                .unwrap_or_else(|| DEFAULT_OPENLIBRARY_BASE.to_string())
                .trim_end_matches('/')
                .to_string(),
            covers_base,
            audnexus_base: audnexus_base_override
                .unwrap_or_else(|| DEFAULT_AUDNEXUS_BASE.to_string())
                .trim_end_matches('/')
                .to_string(),
        }
    }

    pub async fn search_books(
        &self,
        query: &str,
        item_kind: ItemKind,
    ) -> Result<Vec<IdentifyCandidateDto>> {
        let mut url = url::Url::parse(&format!("{}/search.json", self.ol_base))
            .map_err(|e| PrismError::Internal(format!("invalid OpenLibrary URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("limit", "10");

        let resp = self.search(url).await?;

        Ok(resp
            .docs
            .into_iter()
            .enumerate()
            .map(|(idx, d)| {
                let author = d.author_name.as_ref().and_then(|a| a.first()).cloned();
                let poster_url = d
                    .cover_i
                    .map(|cid| format!("{}/b/id/{cid}-L.jpg", self.covers_base));
                let external_id = d.key.trim_start_matches("/works/").to_string();
                let confidence = (0.92 - (idx as f32 * 0.05)).clamp(0.4, 0.95);
                IdentifyCandidateDto {
                    provider: "openlibrary".into(),
                    external_id,
                    item_kind,
                    title: d.title,
                    year: d.first_publish_year,
                    overview: author.map(|a| format!("Author: {a}")),
                    poster_url,
                    backdrop_url: None,
                    confidence,
                    season_number: None,
                    episode_number: None,
                    episode_title: None,
                    origin_country: Vec::new(),
                }
            })
            .collect())
    }

    async fn search(&self, url: url::Url) -> Result<OlSearchResponse> {
        crate::polite::get(SERVICE, &self.http, url)
            .await
            .map_err(|e| PrismError::Internal(format!("OpenLibrary request failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Internal(format!("OpenLibrary HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Internal(format!("OpenLibrary JSON error: {e}")))
    }

    /// A cover image found by [`Self::find_books`], with its content type.
    pub async fn download_cover(&self, url: &str) -> Result<(Vec<u8>, String)> {
        let url = url::Url::parse(url)
            .map_err(|e| PrismError::Internal(format!("invalid cover URL: {e}")))?;
        let resp = crate::polite::get(SERVICE, &self.http, url)
            .await
            .map_err(|e| PrismError::Internal(format!("OpenLibrary cover request failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Internal(format!("OpenLibrary cover HTTP error: {e}")))?;
        let mime = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .to_string();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| PrismError::Internal(format!("OpenLibrary cover read failed: {e}")))?;
        Ok((bytes.to_vec(), mime))
    }

    pub async fn lookup_audnexus_by_asin(&self, asin: &str) -> Result<Option<AudnexusBook>> {
        let url = format!("{}/books/{}", self.audnexus_base, asin.trim());
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| PrismError::Internal(format!("Audnexus request failed: {e}")))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let book = resp
            .error_for_status()
            .map_err(|e| PrismError::Internal(format!("Audnexus HTTP error: {e}")))?
            .json::<AudnexusBook>()
            .await
            .map_err(|e| PrismError::Internal(format!("Audnexus JSON error: {e}")))?;
        Ok(Some(book))
    }

    /// Works for an ISBN, or else for a title (and author when known), as typed candidates for
    /// [`crate::metadata_match::judge_books`].
    pub async fn find_books(
        &self,
        isbn: Option<&str>,
        title: &str,
        author: Option<&str>,
    ) -> Result<Vec<BookCandidate>> {
        let mut url = url::Url::parse(&format!("{}/search.json", self.ol_base))
            .map_err(|e| PrismError::Internal(format!("invalid OpenLibrary URL: {e}")))?;
        let isbn = isbn
            .map(|i| i.replace(['-', ' '], ""))
            .filter(|i| !i.is_empty());
        {
            let mut q = url.query_pairs_mut();
            match &isbn {
                Some(i) => {
                    q.append_pair("q", &format!("isbn:{i}"));
                }
                None => {
                    q.append_pair("q", title);
                    q.append_pair("title", title);
                    if let Some(a) = author.filter(|a| !a.trim().is_empty()) {
                        q.append_pair("author", a);
                    }
                }
            }
            q.append_pair("limit", "10");
        }
        let resp = self.search(url).await?;
        Ok(resp
            .docs
            .into_iter()
            .map(|d| BookCandidate {
                work_id: d.key.trim_start_matches("/works/").to_string(),
                title: d.title,
                authors: d.author_name.unwrap_or_default(),
                year: d.first_publish_year,
                cover_url: d
                    .cover_i
                    .map(|cid| format!("{}/b/id/{cid}-L.jpg", self.covers_base)),
                by_isbn: isbn.is_some(),
            })
            .collect())
    }
}

#[derive(Debug, Deserialize)]
struct OlSearchDoc {
    key: String,
    title: String,
    author_name: Option<Vec<String>>,
    first_publish_year: Option<i32>,
    cover_i: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct OlSearchResponse {
    #[serde(default)]
    docs: Vec<OlSearchDoc>,
}
