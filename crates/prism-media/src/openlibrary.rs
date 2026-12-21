use prism_core::{ItemKind, PrismError, Result};
use prism_protocol::{ArtworkCandidateDto, ArtworkSlot, IdentifyCandidateDto, IdentifyProbeResponse};
use serde::Deserialize;

use crate::isbn::normalize_isbn;
use crate::metadata_match::BookCandidate;

const DEFAULT_OPENLIBRARY_BASE: &str = "https://openlibrary.org";
const DEFAULT_OPENLIBRARY_COVERS: &str = "https://covers.openlibrary.org";
/// Pacing key for [`crate::polite::wait_turn`].
const SERVICE: &str = "openlibrary";
const SEARCH_LIMIT: usize = 10;

#[derive(Clone)]
pub struct OpenLibraryClient {
    http: reqwest::Client,
    ol_base: String,
    covers_base: String,
}

impl OpenLibraryClient {
    pub fn new(ol_base_override: Option<String>) -> Self {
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
        }
    }

    pub async fn search_books(
        &self,
        query: &str,
        item_kind: ItemKind,
    ) -> Result<Vec<IdentifyCandidateDto>> {
        let response = self.search_titles(query, None).await?;
        Ok(self.candidates(response, item_kind))
    }

    pub async fn probe_ebook(
        &self,
        title: &str,
        author: Option<&str>,
    ) -> Result<IdentifyProbeResponse> {
        let response = self.search_titles(title, author).await?;
        let complete = response
            .num_found
            .map_or(response.docs.len() < SEARCH_LIMIT, |total| {
                total == response.docs.len()
            });
        let candidates = self.candidates(response, ItemKind::Ebook);
        let title = crate::normalize_title(title);
        let author = author.map(crate::normalize_title);
        let mut exact = candidates.iter().filter(|work| {
            !work.external_id.trim().is_empty()
                && !title.is_empty()
                && crate::normalize_title(&work.title) == title
                && author.as_ref().is_none_or(|expected| {
                    work.person
                        .as_deref()
                        .is_some_and(|name| crate::normalize_title(name) == *expected)
                })
        });
        let confident_match = match (complete, exact.next(), exact.next()) {
            (true, Some(work), None) => Some(work.clone()),
            _ => None,
        };
        Ok(IdentifyProbeResponse {
            confident_match,
            candidates,
        })
    }

    async fn search_titles(&self, query: &str, author: Option<&str>) -> Result<OlSearchResponse> {
        let mut url = url::Url::parse(&format!("{}/search.json", self.ol_base))
            .map_err(|e| PrismError::Internal(format!("invalid OpenLibrary URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("limit", &SEARCH_LIMIT.to_string());
        if let Some(author) = author {
            url.query_pairs_mut().append_pair("author", author);
        }
        self.search(url).await
    }

    fn candidates(&self, resp: OlSearchResponse, item_kind: ItemKind) -> Vec<IdentifyCandidateDto> {
        resp.docs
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
                    overview: author.as_ref().map(|a| format!("Author: {a}")),
                    poster_url,
                    backdrop_url: None,
                    confidence,
                    season_number: None,
                    episode_number: None,
                    episode_title: None,
                    origin_country: Vec::new(),
                    person: author,
                }
            })
            .collect()
    }

    /// A work's covers (its editions' covers, as Open Library lists them on the work).
    pub async fn work_covers(&self, work_id: &str) -> Result<Vec<ArtworkCandidateDto>> {
        let id = work_id.trim_start_matches("/works/");
        let url = url::Url::parse(&format!("{}/works/{id}.json", self.ol_base))
            .map_err(|e| PrismError::Internal(format!("invalid OpenLibrary URL: {e}")))?;
        let work: OlWork = crate::polite::get(SERVICE, &self.http, url)
            .await
            .map_err(|e| PrismError::Internal(format!("OpenLibrary request failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Internal(format!("OpenLibrary HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Internal(format!("OpenLibrary JSON error: {e}")))?;
        Ok(work
            .covers
            .into_iter()
            .filter(|c| *c > 0)
            .take(20)
            .map(|c| ArtworkCandidateDto {
                slot: ArtworkSlot::Poster,
                url: format!("{}/b/id/{c}-L.jpg", self.covers_base),
                source: "Open Library".into(),
                width: None,
                height: None,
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
        let isbn = match isbn {
            Some(value) => match normalize_isbn(value) {
                Some(valid) => Some(valid),
                None => return Ok(Vec::new()),
            },
            None => None,
        };
        {
            let mut q = url.query_pairs_mut();
            match &isbn {
                Some(number) => {
                    q.append_pair("q", &format!("isbn:{number}")).append_pair(
                        "fields",
                        "key,title,author_name,first_publish_year,cover_i,isbn",
                    );
                }
                None => {
                    q.append_pair("q", title);
                    q.append_pair("title", title);
                    if let Some(a) = author.filter(|a| !a.trim().is_empty()) {
                        q.append_pair("author", a);
                    }
                }
            }
            q.append_pair("limit", &SEARCH_LIMIT.to_string());
        }
        let mut resp = self.search(url).await?;
        if let Some(number) = &isbn {
            if resp.num_found.is_some_and(|total| total > resp.docs.len()) {
                return Ok(Vec::new());
            }
            resp.docs.retain(|doc| {
                doc.isbn
                    .iter()
                    .flatten()
                    .any(|edition| normalize_isbn(edition).as_ref() == Some(number))
            });
            let [work] = resp.docs.as_slice() else {
                return Ok(Vec::new());
            };
            if work.key.trim_start_matches("/works/").trim().is_empty()
                || crate::is_opaque_name(&work.title)
                || work.title.trim().eq_ignore_ascii_case("unknown")
            {
                return Ok(Vec::new());
            }
        }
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
    isbn: Option<Vec<String>>,
    author_name: Option<Vec<String>>,
    first_publish_year: Option<i32>,
    cover_i: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct OlSearchResponse {
    #[serde(rename = "numFound")]
    num_found: Option<usize>,
    #[serde(default)]
    docs: Vec<OlSearchDoc>,
}

#[derive(Deserialize)]
struct OlWork {
    #[serde(default)]
    covers: Vec<i64>,
}
