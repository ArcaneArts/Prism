//! Audnexus (no key): an audiobook's narrators, series, chapters, cover and summary by its
//! Audible ASIN. Paced like the other public catalogs ([`crate::polite`]).

use prism_core::{PrismError, Result};
use serde::Deserialize;

use crate::web;

pub const DEFAULT_AUDNEXUS_BASE: &str = "https://api.audnex.us";
const SERVICE: &str = "audnexus";

#[derive(Debug, Clone, Deserialize)]
pub struct AudnexusAuthor {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AudnexusSeries {
    pub name: String,
    /// `"1"`, `"2.5"`, sometimes words.
    #[serde(default)]
    pub position: Option<String>,
}

impl AudnexusSeries {
    pub fn index(&self) -> Option<f32> {
        self.position
            .as_deref()
            .and_then(|p| p.split_whitespace().next())
            .and_then(|p| p.parse().ok())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudnexusBook {
    pub asin: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    /// HTML.
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub authors: Vec<AudnexusAuthor>,
    #[serde(default)]
    pub narrators: Vec<AudnexusAuthor>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub publisher_name: Option<String>,
    #[serde(default)]
    pub runtime_length_min: Option<i64>,
    #[serde(default)]
    pub series_primary: Option<AudnexusSeries>,
}

impl AudnexusBook {
    pub fn year(&self) -> Option<i32> {
        web::year_of(self.release_date.as_deref())
    }

    /// The summary as plain text: paragraphs kept, tags dropped.
    pub fn plain_summary(&self) -> Option<String> {
        let html = self
            .summary
            .as_deref()
            .or(self.description.as_deref())?
            .replace("</p>", "\n\n")
            .replace("<br>", "\n")
            .replace("<br/>", "\n")
            .replace("<br />", "\n");
        let mut text = String::with_capacity(html.len());
        let mut in_tag = false;
        for c in html.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => text.push(c),
                _ => {}
            }
        }
        let text = text
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&nbsp;", " ");
        let text = text
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
        (!text.is_empty()).then_some(text)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudnexusChapter {
    pub title: String,
    pub start_offset_ms: i64,
    pub length_ms: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudnexusChapters {
    #[serde(default)]
    pub chapters: Vec<AudnexusChapter>,
    #[serde(default)]
    pub runtime_length_ms: Option<i64>,
    #[serde(default)]
    pub is_accurate: Option<bool>,
}

#[derive(Clone)]
pub struct AudnexusClient {
    http: reqwest::Client,
    base: String,
}

impl AudnexusClient {
    pub fn new(base_override: Option<String>) -> Self {
        Self {
            http: web::client(),
            base: base_override
                .unwrap_or_else(|| DEFAULT_AUDNEXUS_BASE.into())
                .trim_end_matches('/')
                .to_string(),
        }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<Option<T>> {
        let url = reqwest::Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| PrismError::Internal(format!("invalid Audnexus URL: {e}")))?;
        let resp = crate::polite::get(SERVICE, &self.http, url)
            .await
            .map_err(|e| PrismError::Provider(format!("audnexus request failed: {e}")))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        resp.error_for_status()
            .map_err(|e| PrismError::Provider(format!("audnexus HTTP error: {e}")))?
            .json()
            .await
            .map(Some)
            .map_err(|e| PrismError::Provider(format!("audnexus JSON error: {e}")))
    }

    /// The book with this ASIN, or `None` when Audnexus doesn't know it.
    pub async fn book(&self, asin: &str) -> Result<Option<AudnexusBook>> {
        self.get(&format!("/books/{}", asin.trim())).await
    }

    /// The book's chapters, or `None` when Audnexus has none for it.
    pub async fn chapters(&self, asin: &str) -> Result<Option<AudnexusChapters>> {
        self.get(&format!("/books/{}/chapters", asin.trim())).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_loses_its_markup_and_series_reads_its_position() {
        let book: AudnexusBook = serde_json::from_value(serde_json::json!({
            "asin": "B0", "title": "T",
            "summary": "<p>First &amp; best.</p><p>Second<br/>line.</p>",
            "seriesPrimary": {"name": "Mistborn", "position": "1"}
        }))
        .unwrap();
        assert_eq!(
            book.plain_summary().as_deref(),
            Some("First & best.\n\nSecond\nline.")
        );
        assert_eq!(book.series_primary.unwrap().index(), Some(1.0));
    }
}
