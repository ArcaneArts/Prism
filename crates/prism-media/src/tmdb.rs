use prism_core::{ItemKind, PrismError, Result};
use prism_protocol::IdentifyCandidateDto;
use serde::Deserialize;

const DEFAULT_TMDB_API_BASE: &str = "https://api.themoviedb.org/3";
const DEFAULT_TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p/w500";

#[derive(Debug, Clone)]
pub struct TmdbClient {
    http: reqwest::Client,
    api_key: String,
    api_base: String,
    image_base: String,
}

#[derive(Debug, Clone)]
pub struct TmdbMovieDetails {
    pub tmdb_id: String,
    pub title: String,
    pub original_title: Option<String>,
    pub overview: Option<String>,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub runtime_ms: Option<i64>,
    pub rating: Option<f32>,
    pub tagline: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub genres: Vec<String>,
    /// US certification (else the first non-empty one), e.g. `PG-13`.
    pub content_rating: Option<String>,
    /// TMDB collection ("box set") this movie belongs to.
    pub collection: Option<TmdbCollectionRef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TmdbCollectionRef {
    pub tmdb_id: String,
    pub name: String,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TmdbTvDetails {
    pub tmdb_id: String,
    pub title: String,
    pub original_title: Option<String>,
    pub overview: Option<String>,
    pub first_air_date: Option<String>,
    pub year: Option<i32>,
    pub rating: Option<f32>,
    pub status: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub genres: Vec<String>,
    /// US content rating (else the first non-empty one), e.g. `TV-MA`.
    pub content_rating: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TmdbEpisodeDetails {
    pub tmdb_id: String,
    pub title: String,
    pub overview: Option<String>,
    pub air_date: Option<String>,
    pub season_number: i32,
    pub episode_number: i32,
    pub runtime_ms: Option<i64>,
    pub still_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TmdbSearchResponse {
    results: Vec<TmdbSearchEntry>,
}

#[derive(Debug, Deserialize)]
struct TmdbSearchEntry {
    id: i64,
    title: Option<String>,
    name: Option<String>,
    overview: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    popularity: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct TmdbGenre {
    name: String,
}

#[derive(Debug, Deserialize)]
struct TmdbMovieDetailJson {
    id: i64,
    title: String,
    original_title: Option<String>,
    overview: Option<String>,
    release_date: Option<String>,
    runtime: Option<i64>,
    vote_average: Option<f32>,
    tagline: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    #[serde(default)]
    release_dates: Option<TmdbResults<TmdbCountryReleases>>,
    #[serde(default)]
    belongs_to_collection: Option<TmdbCollectionJson>,
}

#[derive(Debug, Deserialize)]
struct TmdbResults<T> {
    #[serde(default = "Vec::new")]
    results: Vec<T>,
}

#[derive(Debug, Deserialize)]
struct TmdbCountryReleases {
    iso_3166_1: String,
    #[serde(default)]
    release_dates: Vec<TmdbReleaseDate>,
}

#[derive(Debug, Deserialize)]
struct TmdbReleaseDate {
    #[serde(default)]
    certification: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TmdbCountryRating {
    iso_3166_1: String,
    #[serde(default)]
    rating: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TmdbCollectionJson {
    id: i64,
    name: String,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
}

/// Picks the US value, else the first non-empty one.
fn pick_country_rating(entries: impl Iterator<Item = (String, Option<String>)>) -> Option<String> {
    let mut first = None;
    for (country, rating) in entries {
        let Some(r) = rating
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
        else {
            continue;
        };
        if country.eq_ignore_ascii_case("US") {
            return Some(r);
        }
        first.get_or_insert(r);
    }
    first
}

#[derive(Debug, Deserialize)]
struct TmdbTvDetailJson {
    id: i64,
    name: String,
    original_name: Option<String>,
    overview: Option<String>,
    first_air_date: Option<String>,
    vote_average: Option<f32>,
    status: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    #[serde(default)]
    genres: Vec<TmdbGenre>,
    #[serde(default)]
    content_ratings: Option<TmdbResults<TmdbCountryRating>>,
}

#[derive(Debug, Deserialize)]
struct TmdbEpisodeDetailJson {
    id: i64,
    name: String,
    overview: Option<String>,
    air_date: Option<String>,
    season_number: i32,
    episode_number: i32,
    runtime: Option<i64>,
    still_path: Option<String>,
}

impl TmdbClient {
    pub fn new(api_key: String, custom_api_base: Option<String>) -> Self {
        let api_base = custom_api_base
            .unwrap_or_else(|| DEFAULT_TMDB_API_BASE.to_string())
            .trim_end_matches('/')
            .to_string();
        Self {
            http: reqwest::Client::new(),
            api_key,
            api_base,
            image_base: DEFAULT_TMDB_IMAGE_BASE.to_string(),
        }
    }

    fn full_image(&self, path: Option<String>) -> Option<String> {
        let p = path?;
        if p.starts_with("http://") || p.starts_with("https://") {
            Some(p)
        } else {
            Some(format!("{}{}", self.image_base, p))
        }
    }

    fn build_request(&self, url: String) -> reqwest::RequestBuilder {
        // Support both TMDB v3 API keys (query param) and v4 Bearer tokens seamlessly!
        if self.api_key.len() > 64 {
            self.http.get(url).bearer_auth(&self.api_key)
        } else {
            self.http
                .get(url)
                .query(&[("api_key", self.api_key.as_str())])
        }
    }

    pub async fn search_movie(
        &self,
        query: &str,
        year: Option<i32>,
    ) -> Result<Vec<IdentifyCandidateDto>> {
        let mut req = self
            .build_request(format!("{}/search/movie", self.api_base))
            .query(&[("query", query)]);
        if let Some(y) = year {
            req = req.query(&[("year", y.to_string())]);
        }
        let resp: TmdbSearchResponse = req
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB movie search failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB movie search HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB movie search decode failed: {e}")))?;

        Ok(resp
            .results
            .into_iter()
            .take(10)
            .enumerate()
            .map(|(idx, r)| {
                let title = r.title.unwrap_or_default();
                let res_year = extract_year(r.release_date.as_deref());
                let confidence = score_candidate(query, year, &title, res_year, idx, r.popularity);
                IdentifyCandidateDto {
                    provider: "tmdb".into(),
                    external_id: r.id.to_string(),
                    item_kind: ItemKind::Movie,
                    title,
                    year: res_year,
                    overview: r.overview,
                    poster_url: self.full_image(r.poster_path),
                    backdrop_url: self.full_image(r.backdrop_path),
                    confidence,
                    season_number: None,
                    episode_number: None,
                    episode_title: None,
                }
            })
            .collect())
    }

    pub async fn search_tv(
        &self,
        query: &str,
        year: Option<i32>,
        season_number: Option<i32>,
        episode_number: Option<i32>,
    ) -> Result<Vec<IdentifyCandidateDto>> {
        let mut req = self
            .build_request(format!("{}/search/tv", self.api_base))
            .query(&[("query", query)]);
        if let Some(y) = year {
            req = req.query(&[("first_air_date_year", y.to_string())]);
        }
        let resp: TmdbSearchResponse = req
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB tv search failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB tv search HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB tv search decode failed: {e}")))?;

        let kind = if season_number.is_some() && episode_number.is_some() {
            ItemKind::Episode
        } else {
            ItemKind::Series
        };

        Ok(resp
            .results
            .into_iter()
            .take(10)
            .enumerate()
            .map(|(idx, r)| {
                let title = r.name.unwrap_or_default();
                let res_year = extract_year(r.first_air_date.as_deref());
                let confidence = score_candidate(query, year, &title, res_year, idx, r.popularity);
                IdentifyCandidateDto {
                    provider: "tmdb".into(),
                    external_id: r.id.to_string(),
                    item_kind: kind,
                    title,
                    year: res_year,
                    overview: r.overview,
                    poster_url: self.full_image(r.poster_path),
                    backdrop_url: self.full_image(r.backdrop_path),
                    confidence,
                    season_number,
                    episode_number,
                    episode_title: None,
                }
            })
            .collect())
    }

    pub async fn get_movie_details(&self, tmdb_id: &str) -> Result<TmdbMovieDetails> {
        let d: TmdbMovieDetailJson = self
            .build_request(format!("{}/movie/{tmdb_id}", self.api_base))
            .query(&[("append_to_response", "release_dates")])
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB movie detail failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB movie detail HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB movie detail decode failed: {e}")))?;

        let content_rating = pick_country_rating(
            d.release_dates
                .into_iter()
                .flat_map(|r| r.results)
                .flat_map(|c| {
                    let country = c.iso_3166_1;
                    c.release_dates
                        .into_iter()
                        .map(move |r| (country.clone(), r.certification))
                }),
        );
        let collection = d.belongs_to_collection.map(|c| TmdbCollectionRef {
            tmdb_id: c.id.to_string(),
            name: c.name,
            poster_url: self.full_image(c.poster_path),
            backdrop_url: self.full_image(c.backdrop_path),
        });
        Ok(TmdbMovieDetails {
            content_rating,
            collection,
            tmdb_id: d.id.to_string(),
            title: d.title,
            original_title: d.original_title,
            overview: d.overview,
            year: extract_year(d.release_date.as_deref()),
            release_date: d.release_date,
            runtime_ms: d.runtime.map(|m| m * 60_000),
            rating: d.vote_average,
            tagline: d.tagline,
            poster_url: self.full_image(d.poster_path),
            backdrop_url: self.full_image(d.backdrop_path),
            genres: d.genres.into_iter().map(|g| g.name).collect(),
        })
    }

    pub async fn get_tv_details(&self, tmdb_id: &str) -> Result<TmdbTvDetails> {
        let d: TmdbTvDetailJson = self
            .build_request(format!("{}/tv/{tmdb_id}", self.api_base))
            .query(&[("append_to_response", "content_ratings")])
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB tv detail failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB tv detail HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB tv detail decode failed: {e}")))?;

        let content_rating = pick_country_rating(
            d.content_ratings
                .into_iter()
                .flat_map(|r| r.results)
                .map(|c| (c.iso_3166_1, c.rating)),
        );
        Ok(TmdbTvDetails {
            content_rating,
            tmdb_id: d.id.to_string(),
            title: d.name,
            original_title: d.original_name,
            overview: d.overview,
            year: extract_year(d.first_air_date.as_deref()),
            first_air_date: d.first_air_date,
            rating: d.vote_average,
            status: d.status,
            poster_url: self.full_image(d.poster_path),
            backdrop_url: self.full_image(d.backdrop_path),
            genres: d.genres.into_iter().map(|g| g.name).collect(),
        })
    }

    pub async fn get_tv_episode_details(
        &self,
        tv_tmdb_id: &str,
        season: i32,
        episode: i32,
    ) -> Result<TmdbEpisodeDetails> {
        let d: TmdbEpisodeDetailJson = self
            .build_request(format!(
                "{}/tv/{tv_tmdb_id}/season/{season}/episode/{episode}",
                self.api_base
            ))
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB episode detail failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB episode detail HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB episode detail decode failed: {e}")))?;

        Ok(TmdbEpisodeDetails {
            tmdb_id: d.id.to_string(),
            title: d.name,
            overview: d.overview,
            air_date: d.air_date,
            season_number: d.season_number,
            episode_number: d.episode_number,
            runtime_ms: d.runtime.map(|m| m * 60_000),
            still_url: self.full_image(d.still_path),
        })
    }

    pub async fn download_image(&self, url: &str) -> Result<(Vec<u8>, String)> {
        let resp = self
            .http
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
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| PrismError::Provider(format!("read artwork bytes failed: {e}")))?;
        Ok((bytes.to_vec(), mime))
    }
}

fn extract_year(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.get(0..4)).and_then(|y| y.parse().ok())
}

fn score_candidate(
    query: &str,
    query_year: Option<i32>,
    candidate_title: &str,
    candidate_year: Option<i32>,
    rank: usize,
    _popularity: Option<f32>,
) -> f32 {
    let q = query.trim().to_ascii_lowercase();
    let t = candidate_title.trim().to_ascii_lowercase();
    let mut score: f32 = if q == t {
        0.92
    } else if t.contains(&q) || q.contains(&t) {
        0.78
    } else {
        0.55
    };
    if let (Some(qy), Some(cy)) = (query_year, candidate_year) {
        if qy == cy {
            score = (score + 0.08).min(1.0);
        } else if (qy - cy).abs() > 2 {
            score -= 0.25;
        }
    }
    score -= (rank as f32) * 0.04;
    score.clamp(0.05, 1.0)
}

#[cfg(test)]
mod rating_tests {
    use super::*;

    #[test]
    fn movie_certification_prefers_us_and_collection_is_parsed() {
        let json = r#"{"id": 5, "title": "T", "genres": [],
            "release_dates": {"results": [
                {"iso_3166_1": "DE", "release_dates": [{"certification": "12"}]},
                {"iso_3166_1": "US", "release_dates": [{"certification": ""}, {"certification": "PG-13"}]}]},
            "belongs_to_collection": {"id": 88, "name": "Box", "poster_path": null, "backdrop_path": null}}"#;
        let d: TmdbMovieDetailJson = serde_json::from_str(json).unwrap();
        let rating = pick_country_rating(
            d.release_dates
                .into_iter()
                .flat_map(|r| r.results)
                .flat_map(|c| {
                    let country = c.iso_3166_1;
                    c.release_dates
                        .into_iter()
                        .map(move |r| (country.clone(), r.certification))
                }),
        );
        assert_eq!(rating.as_deref(), Some("PG-13"));
        assert_eq!(d.belongs_to_collection.unwrap().id, 88);
        assert_eq!(
            pick_country_rating([("GB".to_string(), Some("15".to_string()))].into_iter())
                .as_deref(),
            Some("15")
        );
        let bare: TmdbMovieDetailJson = serde_json::from_str(r#"{"id": 1, "title": "x"}"#).unwrap();
        assert!(bare.release_dates.is_none() && bare.belongs_to_collection.is_none());
    }
}
