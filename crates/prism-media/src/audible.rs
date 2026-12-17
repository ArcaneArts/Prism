//! Audible's public catalog search (no key), used only to find a book's ASIN by title and author.
//! Everything else about the book comes from Audnexus ([`crate::audnexus`]). Paced like the other
//! public catalogs ([`crate::polite`]).

use prism_core::{PrismError, Result};
use serde::Deserialize;

use crate::web;

pub const DEFAULT_AUDIBLE_BASE: &str = "https://api.audible.com";
const SERVICE: &str = "audible";

/// One audiobook in Audible's catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct AudibleProduct {
    pub asin: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub authors: Vec<String>,
    pub narrators: Vec<String>,
    pub runtime_min: Option<i64>,
    pub year: Option<i32>,
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    products: Vec<Product>,
}

#[derive(Deserialize)]
struct Person {
    name: String,
}

#[derive(Deserialize)]
struct Product {
    asin: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    authors: Vec<Person>,
    #[serde(default)]
    narrators: Vec<Person>,
    #[serde(default)]
    runtime_length_min: Option<i64>,
    #[serde(default)]
    release_date: Option<String>,
}

#[derive(Clone)]
pub struct AudibleClient {
    http: reqwest::Client,
    base: String,
}

impl AudibleClient {
    pub fn new(base_override: Option<String>) -> Self {
        Self {
            http: web::client(),
            base: base_override
                .unwrap_or_else(|| DEFAULT_AUDIBLE_BASE.into())
                .trim_end_matches('/')
                .to_string(),
        }
    }

    /// Audiobooks matching a title, and an author when one is known.
    pub async fn search(&self, title: &str, author: Option<&str>) -> Result<Vec<AudibleProduct>> {
        let mut url = reqwest::Url::parse(&format!("{}/1.0/catalog/products", self.base))
            .map_err(|e| PrismError::Internal(format!("invalid Audible URL: {e}")))?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("title", title);
            if let Some(a) = author.filter(|a| !a.trim().is_empty()) {
                q.append_pair("author", a);
            }
            q.append_pair("num_results", "10")
                .append_pair("products_sort_by", "Relevance")
                .append_pair("response_groups", "contributors,product_attrs,product_desc");
        }
        let resp: SearchResponse = web::get_json(SERVICE, &self.http, url).await?;
        Ok(resp
            .products
            .into_iter()
            .filter_map(|p| {
                Some(AudibleProduct {
                    title: p.title.filter(|t| !t.trim().is_empty())?,
                    asin: p.asin,
                    subtitle: p.subtitle.filter(|s| !s.trim().is_empty()),
                    authors: p.authors.into_iter().map(|a| a.name).collect(),
                    narrators: p.narrators.into_iter().map(|a| a.name).collect(),
                    runtime_min: p.runtime_length_min,
                    year: web::year_of(p.release_date.as_deref()),
                })
            })
            .collect())
    }
}
