//! TVmaze (no key): TV shows, episodes and artwork, used when no TMDB key is configured. Results
//! come back in the TMDB detail shapes so identification applies them the same way. Responses are
//! cached in memory, since every episode of a show asks for the same show.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use prism_core::{ItemKind, PrismError, Result};
use prism_protocol::{ArtworkCandidateDto, ArtworkSlot, IdentifyCandidateDto};
use regex::Regex;
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::tmdb::{score_candidate, TmdbEpisodeDetails, TmdbTvDetails};
use crate::web;

pub const DEFAULT_TVMAZE_BASE: &str = "https://api.tvmaze.com";
const SERVICE: &str = "tvmaze";
const CACHE_LIMIT: usize = 2000;

#[derive(Clone)]
pub struct TvMazeClient {
    http: reqwest::Client,
    base: String,
}

#[derive(Deserialize, Clone)]
struct Image {
    #[serde(default)]
    original: Option<String>,
}

#[derive(Deserialize, Clone)]
struct Rating {
    #[serde(default)]
    average: Option<f32>,
}

#[derive(Deserialize, Clone)]
struct Show {
    id: u64,
    name: String,
    #[serde(default)]
    premiered: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    rating: Option<Rating>,
    #[serde(default)]
    image: Option<Image>,
    #[serde(default)]
    network: Option<Network>,
    #[serde(default, rename = "webChannel")]
    web_channel: Option<Network>,
}

/// A show's broadcaster or streaming service, with the country it is in.
#[derive(Deserialize, Clone)]
struct Network {
    #[serde(default)]
    country: Option<Country>,
}

#[derive(Deserialize, Clone)]
struct Country {
    code: String,
}

impl Show {
    /// The country of the show's network (or its streaming service).
    fn origin_country(&self) -> Vec<String> {
        [&self.network, &self.web_channel]
            .into_iter()
            .flatten()
            .find_map(|n| n.country.as_ref().map(|c| c.code.to_ascii_uppercase()))
            .into_iter()
            .collect()
    }
}

#[derive(Deserialize)]
struct SearchHit {
    show: Show,
}

#[derive(Deserialize)]
struct Episode {
    id: u64,
    name: String,
    season: i32,
    #[serde(default)]
    number: Option<i32>,
    #[serde(default)]
    airdate: Option<String>,
    /// Minutes.
    #[serde(default)]
    runtime: Option<i64>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    image: Option<Image>,
}

#[derive(Deserialize)]
struct ShowImage {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    main: bool,
    resolutions: HashMap<String, ImageUrl>,
}

#[derive(Deserialize)]
struct ImageUrl {
    url: String,
    #[serde(default)]
    width: Option<i32>,
    #[serde(default)]
    height: Option<i32>,
}

fn cache() -> &'static Mutex<HashMap<String, serde_json::Value>> {
    static CACHE: OnceLock<Mutex<HashMap<String, serde_json::Value>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Plain text from TVmaze's HTML summaries.
pub fn strip_html(s: &str) -> String {
    static TAG: OnceLock<Regex> = OnceLock::new();
    let tag = TAG.get_or_init(|| Regex::new(r"<[^>]+>").expect("regex"));
    tag.replace_all(s, "")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .trim()
        .to_string()
}

impl TvMazeClient {
    pub fn new(base_override: Option<String>) -> Self {
        Self {
            http: web::client(),
            base: base_override
                .unwrap_or_else(|| DEFAULT_TVMAZE_BASE.into())
                .trim_end_matches('/')
                .to_string(),
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| PrismError::Internal(format!("invalid TVmaze URL: {e}")))?;
        for (k, v) in query {
            url.query_pairs_mut().append_pair(k, v);
        }
        let key = url.to_string();
        let cached = cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned();
        let value = match cached {
            Some(v) => v,
            None => {
                let v: serde_json::Value = web::get_json(SERVICE, &self.http, url).await?;
                let mut map = cache().lock().unwrap_or_else(|e| e.into_inner());
                if map.len() >= CACHE_LIMIT {
                    map.clear();
                }
                map.insert(key, v.clone());
                v
            }
        };
        serde_json::from_value(value)
            .map_err(|e| PrismError::Provider(format!("TVmaze decode failed: {e}")))
    }

    /// The show's posters and backgrounds, largest rendition first.
    pub async fn images(&self, id: &str) -> Result<Vec<ArtworkCandidateDto>> {
        let mut list: Vec<ShowImage> = self.get(&format!("/shows/{id}/images"), &[]).await?;
        // The show's main poster and background first.
        list.sort_by_key(|i| !i.main);
        Ok(list
            .into_iter()
            .filter_map(|mut i| {
                let slot = match i.kind.as_deref()? {
                    "poster" => ArtworkSlot::Poster,
                    "background" => ArtworkSlot::Backdrop,
                    _ => return None,
                };
                let r = i
                    .resolutions
                    .remove("original")
                    .or_else(|| i.resolutions.remove("medium"))?;
                Some(ArtworkCandidateDto {
                    slot,
                    url: r.url,
                    source: "TVmaze".into(),
                    width: r.width,
                    height: r.height,
                })
            })
            .collect())
    }

    /// Shows matching `query`, scored like TMDB results so the same confidence rules apply.
    pub async fn search_tv(
        &self,
        query: &str,
        year: Option<i32>,
        season_number: Option<i32>,
        episode_number: Option<i32>,
    ) -> Result<Vec<IdentifyCandidateDto>> {
        let hits: Vec<SearchHit> = self.get("/search/shows", &[("q", query)]).await?;
        let kind = if season_number.is_some() && episode_number.is_some() {
            ItemKind::Episode
        } else {
            ItemKind::Series
        };
        let mut out: Vec<IdentifyCandidateDto> = hits
            .into_iter()
            .take(10)
            .enumerate()
            .map(|(idx, h)| {
                let s = h.show;
                let res_year = web::year_of(s.premiered.as_deref());
                let origin_country = s.origin_country();
                IdentifyCandidateDto {
                    provider: SERVICE.into(),
                    external_id: s.id.to_string(),
                    item_kind: kind,
                    confidence: score_candidate(query, year, &s.name, res_year, idx, None),
                    title: s.name,
                    year: res_year,
                    overview: s.summary.as_deref().map(strip_html),
                    poster_url: s.image.and_then(|i| i.original),
                    backdrop_url: None,
                    season_number,
                    episode_number,
                    episode_title: None,
                    origin_country,
                    person: None,
                }
            })
            .collect();
        out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        Ok(out)
    }

    pub async fn get_tv_details(&self, id: &str) -> Result<TmdbTvDetails> {
        let s: Show = self.get(&format!("/shows/{id}"), &[]).await?;
        let images: Vec<ShowImage> = self
            .get(&format!("/shows/{id}/images"), &[])
            .await
            .unwrap_or_default();
        let pick = |kind: &str| {
            let mut of_kind: Vec<&ShowImage> = images
                .iter()
                .filter(|i| i.kind.as_deref() == Some(kind))
                .collect();
            of_kind.sort_by_key(|i| !i.main);
            of_kind
                .first()
                .and_then(|i| i.resolutions.get("original"))
                .map(|r| r.url.clone())
        };
        Ok(TmdbTvDetails {
            tmdb_id: s.id.to_string(),
            original_title: None,
            overview: s.summary.as_deref().map(strip_html),
            year: web::year_of(s.premiered.as_deref()),
            first_air_date: s.premiered,
            rating: s.rating.and_then(|r| r.average),
            status: s.status,
            poster_url: s.image.and_then(|i| i.original).or_else(|| pick("poster")),
            backdrop_url: pick("background"),
            genres: s.genres,
            content_rating: None,
            title: s.name,
            seasons: Vec::new(),
        })
    }

    /// The show's regular episodes in airing order, as `(season, number)`.
    pub async fn episode_numbers(&self, id: &str) -> Result<Vec<(i32, i32)>> {
        Ok(self
            .episodes(id)
            .await?
            .into_iter()
            .map(|e| (e.season_number, e.episode_number))
            .collect())
    }

    /// The show's regular episodes (numbered, outside season 0) in airing order.
    pub async fn episodes(&self, id: &str) -> Result<Vec<TmdbEpisodeDetails>> {
        let episodes: Vec<Episode> = self.get(&format!("/shows/{id}/episodes"), &[]).await?;
        Ok(episodes
            .into_iter()
            .filter(|e| e.season > 0)
            .filter_map(|e| {
                Some(TmdbEpisodeDetails {
                    tmdb_id: e.id.to_string(),
                    episode_number: e.number?,
                    season_number: e.season,
                    title: e.name,
                    overview: e.summary.as_deref().map(strip_html),
                    air_date: e.airdate.filter(|d| !d.is_empty()),
                    runtime_ms: e.runtime.map(|m| m * 60_000),
                    still_url: e.image.and_then(|i| i.original),
                })
            })
            .collect())
    }

    /// The episode that aired on `date` (`YYYY-MM-DD`), as `(season, number)`. Two regular
    /// episodes that day give none: the file could be either.
    pub async fn episode_on_date(&self, id: &str, date: &str) -> Result<Option<(i32, i32)>> {
        let episodes: Vec<Episode> = self
            .get(&format!("/shows/{id}/episodesbydate"), &[("date", date)])
            .await?;
        let regular: Vec<(i32, i32)> = episodes
            .into_iter()
            .filter_map(|e| Some((e.season, e.number?)))
            .collect();
        Ok(match regular.as_slice() {
            [one] => Some(*one),
            _ => None,
        })
    }

    /// The other names the show goes by.
    pub async fn akas(&self, id: &str) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Aka {
            name: String,
        }
        let akas: Vec<Aka> = self.get(&format!("/shows/{id}/akas"), &[]).await?;
        Ok(akas.into_iter().map(|a| a.name).collect())
    }

    /// The show an IMDb (`tt…`) or TVDB id belongs to.
    pub async fn lookup_show(
        &self,
        imdb: Option<&str>,
        tvdb: Option<&str>,
    ) -> Result<Option<IdentifyCandidateDto>> {
        let query = match (imdb, tvdb) {
            (Some(id), _) => ("imdb", id),
            (None, Some(id)) => ("thetvdb", id),
            (None, None) => return Ok(None),
        };
        let s: Show = match self.get("/lookup/shows", &[query]).await {
            Ok(s) => s,
            Err(_) => return Ok(None),
        };
        let year = web::year_of(s.premiered.as_deref());
        let origin_country = s.origin_country();
        Ok(Some(IdentifyCandidateDto {
            provider: SERVICE.into(),
            external_id: s.id.to_string(),
            item_kind: ItemKind::Series,
            confidence: 0.95,
            title: s.name,
            year,
            overview: s.summary.as_deref().map(strip_html),
            poster_url: s.image.and_then(|i| i.original),
            backdrop_url: None,
            season_number: None,
            episode_number: None,
            episode_title: None,
            origin_country,
            person: None,
        }))
    }

    pub async fn get_tv_episode_details(
        &self,
        id: &str,
        season: i32,
        episode: i32,
    ) -> Result<TmdbEpisodeDetails> {
        let e: Episode = self
            .get(
                &format!("/shows/{id}/episodebynumber"),
                &[
                    ("season", &season.to_string()),
                    ("number", &episode.to_string()),
                ],
            )
            .await?;
        Ok(TmdbEpisodeDetails {
            tmdb_id: e.id.to_string(),
            title: e.name,
            overview: e
                .summary
                .as_deref()
                .map(strip_html)
                .filter(|s| !s.is_empty()),
            air_date: e.airdate.filter(|d| !d.is_empty()),
            season_number: e.season,
            episode_number: e.number.unwrap_or(episode),
            runtime_ms: e.runtime.map(|m| m * 60_000),
            still_url: e.image.and_then(|i| i.original),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_lose_their_markup() {
        assert_eq!(
            strip_html("<p>Sookie &amp; Bill's <b>night</b>.</p>"),
            "Sookie & Bill's night."
        );
    }
}
