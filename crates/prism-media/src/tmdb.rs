use std::collections::HashSet;

use prism_core::{ItemKind, PrismError, Result};
use prism_protocol::{ArtworkCandidateDto, ArtworkSlot, IdentifyCandidateDto};
use serde::Deserialize;

use crate::parser::ParsedVideoName;

const DEFAULT_TMDB_API_BASE: &str = "https://api.themoviedb.org/3";
const DEFAULT_TMDB_IMAGE_BASE: &str = "https://image.tmdb.org/t/p/w500";

#[derive(Debug, Clone)]
pub struct TmdbClient {
    http: reqwest::Client,
    api_key: String,
    api_base: String,
    image_base: String,
}

/// Which id [`TmdbClient::find_by_external_id`] looks up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalIdSource {
    Imdb,
    Tvdb,
}

impl ExternalIdSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Imdb => "imdb_id",
            Self::Tvdb => "tvdb_id",
        }
    }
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
    /// The show's seasons (specials as season 0), when the provider lists them.
    pub seasons: Vec<TmdbSeasonSummary>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TmdbSeasonSummary {
    pub season_number: i32,
    #[serde(default)]
    pub episode_count: i32,
    /// The season's first air date, `YYYY-MM-DD`.
    #[serde(default)]
    pub air_date: Option<String>,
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
    /// Shows only: ISO 3166-1 codes.
    #[serde(default)]
    origin_country: Vec<String>,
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
    #[serde(default)]
    seasons: Vec<TmdbSeasonSummary>,
}

#[derive(Debug, Deserialize)]
struct TmdbSeasonJson {
    #[serde(default)]
    episodes: Vec<TmdbEpisodeDetailJson>,
}

#[derive(Debug, Deserialize)]
struct TmdbAltTitle {
    title: String,
}

/// `/movie/{id}/alternative_titles` answers `titles`, `/tv/{id}/alternative_titles` `results`.
#[derive(Debug, Deserialize)]
struct TmdbAltTitlesJson {
    #[serde(default)]
    titles: Vec<TmdbAltTitle>,
    #[serde(default)]
    results: Vec<TmdbAltTitle>,
}

#[derive(Debug, Deserialize)]
struct TmdbFindJson {
    #[serde(default)]
    movie_results: Vec<TmdbSearchEntry>,
    #[serde(default)]
    tv_results: Vec<TmdbSearchEntry>,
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

#[derive(Deserialize)]
struct TmdbImagesJson {
    #[serde(default)]
    posters: Vec<TmdbImageJson>,
    #[serde(default)]
    backdrops: Vec<TmdbImageJson>,
}

#[derive(Deserialize)]
struct TmdbImageJson {
    file_path: String,
    #[serde(default)]
    width: Option<i32>,
    #[serde(default)]
    height: Option<i32>,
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

        let mut candidates: Vec<IdentifyCandidateDto> = resp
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
                    origin_country: Vec::new(),
                    person: None,
                }
            })
            .collect();
        candidates.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        Ok(candidates)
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

        let mut candidates: Vec<IdentifyCandidateDto> = resp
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
                    origin_country: r.origin_country,
                    person: None,
                }
            })
            .collect();
        candidates.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        Ok(candidates)
    }

    /// A film's or show's posters and backdrops (English or textless first, as TMDB orders them),
    /// at most 20 of each.
    pub async fn images(&self, kind: ItemKind, tmdb_id: &str) -> Result<Vec<ArtworkCandidateDto>> {
        let path = if kind == ItemKind::Movie { "movie" } else { "tv" };
        let d: TmdbImagesJson = self
            .build_request(format!("{}/{path}/{tmdb_id}/images", self.api_base))
            .query(&[("include_image_language", "en,null")])
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB images failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB images HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB images decode failed: {e}")))?;
        // Backdrops are wide: ask for a larger rendition than the posters' w500.
        let wide = self.image_base.replace("/w500", "/w1280");
        let mut out = Vec::new();
        for (slot, list, base) in [
            (ArtworkSlot::Poster, d.posters, self.image_base.as_str()),
            (ArtworkSlot::Backdrop, d.backdrops, wide.as_str()),
        ] {
            for img in list.into_iter().take(20) {
                let url = if img.file_path.starts_with("http") {
                    img.file_path
                } else {
                    format!("{base}{}", img.file_path)
                };
                out.push(ArtworkCandidateDto {
                    slot,
                    url,
                    source: "TMDB".into(),
                    width: img.width,
                    height: img.height,
                });
            }
        }
        Ok(out)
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
            seasons: d.seasons,
        })
    }

    /// Every episode of one season, in order.
    pub async fn get_season_episodes(
        &self,
        tv_tmdb_id: &str,
        season: i32,
    ) -> Result<Vec<TmdbEpisodeDetails>> {
        let d: TmdbSeasonJson = self
            .build_request(format!("{}/tv/{tv_tmdb_id}/season/{season}", self.api_base))
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB season failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB season HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB season decode failed: {e}")))?;
        Ok(d.episodes
            .into_iter()
            .map(|e| TmdbEpisodeDetails {
                tmdb_id: e.id.to_string(),
                title: e.name,
                overview: e.overview,
                air_date: e.air_date,
                season_number: e.season_number,
                episode_number: e.episode_number,
                runtime_ms: e.runtime.map(|m| m * 60_000),
                still_url: self.full_image(e.still_path),
            })
            .collect())
    }

    /// The other names a movie or show goes by (regional and original titles).
    pub async fn alternative_titles(&self, kind: ItemKind, tmdb_id: &str) -> Result<Vec<String>> {
        let path = if kind == ItemKind::Movie {
            "movie"
        } else {
            "tv"
        };
        let d: TmdbAltTitlesJson = self
            .build_request(format!(
                "{}/{path}/{tmdb_id}/alternative_titles",
                self.api_base
            ))
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB alternative titles failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB alternative titles HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| {
                PrismError::Provider(format!("TMDB alternative titles decode failed: {e}"))
            })?;
        Ok(d.titles
            .into_iter()
            .chain(d.results)
            .map(|t| t.title)
            .filter(|t| !t.trim().is_empty())
            .collect())
    }

    /// The movie or show an IMDb (`tt…`) or TVDB id belongs to: `(movies, shows)`.
    pub async fn find_by_external_id(
        &self,
        external_id: &str,
        source: ExternalIdSource,
    ) -> Result<(Vec<IdentifyCandidateDto>, Vec<IdentifyCandidateDto>)> {
        let d: TmdbFindJson = self
            .build_request(format!("{}/find/{external_id}", self.api_base))
            .query(&[("external_source", source.as_str())])
            .send()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB find failed: {e}")))?
            .error_for_status()
            .map_err(|e| PrismError::Provider(format!("TMDB find HTTP error: {e}")))?
            .json()
            .await
            .map_err(|e| PrismError::Provider(format!("TMDB find decode failed: {e}")))?;
        let to_candidate = |r: TmdbSearchEntry, kind: ItemKind| {
            let (title, date) = if kind == ItemKind::Movie {
                (r.title.or(r.name), r.release_date)
            } else {
                (r.name.or(r.title), r.first_air_date)
            };
            IdentifyCandidateDto {
                provider: "tmdb".into(),
                external_id: r.id.to_string(),
                item_kind: kind,
                title: title.unwrap_or_default(),
                year: extract_year(date.as_deref()),
                overview: r.overview,
                poster_url: self.full_image(r.poster_path),
                backdrop_url: self.full_image(r.backdrop_path),
                confidence: 0.95,
                season_number: None,
                episode_number: None,
                episode_title: None,
                origin_country: r.origin_country,
                person: None,
            }
        };
        Ok((
            d.movie_results
                .into_iter()
                .map(|r| to_candidate(r, ItemKind::Movie))
                .collect(),
            d.tv_results
                .into_iter()
                .map(|r| to_candidate(r, ItemKind::Series))
                .collect(),
        ))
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

pub use crate::parser::{comparable_title, normalize_title};

fn token_jaccard(a: &str, b: &str) -> f32 {
    let sa: HashSet<&str> = a.split_whitespace().collect();
    let sb: HashSet<&str> = b.split_whitespace().collect();
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let inter = sa.intersection(&sb).count() as f32;
    let union = sa.union(&sb).count() as f32;
    inter / union
}

/// How well a search result fits the query's title and year, from 0.05 to 1.0: an exact title
/// scores 0.90, a matching year adds 0.10, a year more than one off takes 0.35.
pub fn score_candidate(
    query: &str,
    query_year: Option<i32>,
    candidate_title: &str,
    candidate_year: Option<i32>,
    rank: usize,
    _popularity: Option<f32>,
) -> f32 {
    let q = comparable_title(query);
    let t = comparable_title(candidate_title);
    let mut score: f32 = if !q.is_empty() && q == t {
        0.90
    } else {
        let jaccard = token_jaccard(&q, &t);
        if jaccard >= 0.85 {
            0.78
        } else if jaccard >= 0.65 {
            0.64
        } else if !q.is_empty() && (t.contains(&q) || q.contains(&t)) {
            // Loose substring match: useful in manual search results, never strong enough for auto-match.
            0.55
        } else {
            0.35
        }
    };
    if let (Some(qy), Some(cy)) = (query_year, candidate_year) {
        let diff = (qy - cy).abs();
        if diff == 0 {
            score = (score + 0.10).min(1.0);
        } else if diff == 1 {
            score = (score + 0.04).min(1.0);
        } else {
            score -= 0.35;
        }
    }
    score -= (rank as f32) * 0.02;
    score.clamp(0.05, 1.0)
}

/// Conservatively picks an automatic TMDB match. Prefers leaving a file unidentified in Pending
/// over guessing the wrong film (e.g. a behind-the-scenes clip or an ambiguous bare title).
pub fn select_confident_match<'a>(
    parsed: &ParsedVideoName,
    candidates: &'a [IdentifyCandidateDto],
) -> Option<&'a IdentifyCandidateDto> {
    select_confident_match_for(parsed, &parsed.clean_title, candidates)
}

/// [`select_confident_match`] for results searched under `query`, one of the parsed name's
/// [title queries](ParsedVideoName::title_queries).
pub fn select_confident_match_for<'a>(
    parsed: &ParsedVideoName,
    query: &str,
    candidates: &'a [IdentifyCandidateDto],
) -> Option<&'a IdentifyCandidateDto> {
    if parsed.looks_ambiguous || parsed.looks_like_extra {
        return None;
    }
    let best = candidates.first()?;
    let norm_query = comparable_title(query);
    let norm_best = comparable_title(&best.title);

    // Reject explicit year conflicts (> 1 year off).
    if let (Some(qy), Some(cy)) = (parsed.year, best.year) {
        if (qy - cy).abs() > 1 {
            return None;
        }
    }

    if parsed.inferred_kind == ItemKind::Episode {
        return (best.confidence >= 0.80).then_some(best);
    }

    // Movies: stricter rules, especially when no year was present in the filename/folder.
    if parsed.year.is_some() {
        if best.confidence < 0.85 {
            return None;
        }
        // If another candidate has nearly the same high score, don't guess.
        if let Some(second) = candidates.get(1) {
            if second.confidence >= 0.85
                && (best.confidence - second.confidence) < 0.04
                && comparable_title(&second.title) == norm_best
                && second.year == best.year
            {
                return None;
            }
        }
        return Some(best);
    }

    // No year in filename/folder: require exact normalized title AND zero competing exact-title movies.
    if norm_query.is_empty() || norm_query != norm_best || best.confidence < 0.88 {
        return None;
    }
    let exact_title_matches = candidates
        .iter()
        .filter(|c| comparable_title(&c.title) == norm_query)
        .count();
    if exact_title_matches > 1 {
        return None;
    }
    // Single-word bare filenames with no year (like "Interrogation.mkv") are too risky if TMDB
    // returned multiple close results.
    let word_count = norm_query.split_whitespace().count();
    if word_count <= 1 && candidates.len() > 1 {
        return None;
    }
    Some(best)
}

/// Checks whether a local video's probed duration is plausible for an automatically matched movie.
/// Catches short behind-the-scenes clips / featurettes / trailers being matched to feature films.
pub fn movie_runtime_plausible(
    probe_duration_ms: Option<i64>,
    tmdb_runtime_ms: Option<i64>,
    has_explicit_year: bool,
) -> bool {
    let (Some(probe_ms), Some(tmdb_ms)) = (probe_duration_ms, tmdb_runtime_ms) else {
        return true;
    };
    if probe_ms <= 0 || tmdb_ms <= 0 {
        return true;
    }
    // Short films (< 40 min) and short synthetic fixtures are exempt.
    if tmdb_ms < 40 * 60_000 {
        return true;
    }
    let ratio = (probe_ms as f64) / (tmdb_ms as f64);
    if !has_explicit_year {
        // Without a year in the filename, a < 20 min clip or huge mismatch is never a feature film.
        return probe_ms >= 20 * 60_000 && (0.45..=2.0).contains(&ratio);
    }
    // Even with a year, any real clip >= 2 min long (featurettes, behind-the-scenes, deleted scenes)
    // must be reasonably close to the film's runtime.
    if probe_ms >= 120_000 {
        return (0.40..=2.0).contains(&ratio);
    }
    true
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

    fn cand(id: &str, title: &str, year: Option<i32>, confidence: f32) -> IdentifyCandidateDto {
        IdentifyCandidateDto {
            provider: "tmdb".into(),
            external_id: id.into(),
            item_kind: ItemKind::Movie,
            title: title.into(),
            year,
            overview: None,
            poster_url: None,
            backdrop_url: None,
            confidence,
            season_number: None,
            episode_number: None,
            episode_title: None,
            origin_country: Vec::new(),
            person: None,
        }
    }

    #[test]
    fn conservative_matching_rejects_ambiguous_bare_titles_and_substrings() {
        // Substring like "True Blood Interrogation" vs movie "Interrogation" must score too low.
        let s = score_candidate(
            "True Blood Interrogation",
            None,
            "Interrogation",
            Some(2016),
            0,
            None,
        );
        assert!(s < 0.70, "loose substring should never auto-match, got {s}");

        // Multiple movies named "Interrogation" with no year in filename -> leave unidentified!
        let parsed = crate::parser::parse_video_filename("Interrogation.mkv", None);
        let cands = vec![
            cand(
                "1",
                "Interrogation",
                Some(2016),
                score_candidate("Interrogation", None, "Interrogation", Some(2016), 0, None),
            ),
            cand(
                "2",
                "Interrogation",
                Some(1982),
                score_candidate("Interrogation", None, "Interrogation", Some(1982), 1, None),
            ),
        ];
        assert!(select_confident_match(&parsed, &cands).is_none());

        // Single-word bare filename with multiple TMDB results -> leave unidentified!
        let cands_mixed = vec![
            cand("1", "Interrogation", Some(2016), 0.90),
            cand("2", "The Interrogation", Some(2015), 0.64),
        ];
        assert!(select_confident_match(&parsed, &cands_mixed).is_none());

        // Explicit year + exact title -> confident match!
        let parsed_year =
            crate::parser::parse_video_filename("Big.Buck.Bunny.2008.1080p.mp4", None);
        let cands_year = vec![cand(
            "10378",
            "Big Buck Bunny",
            Some(2008),
            score_candidate(
                "Big Buck Bunny",
                Some(2008),
                "Big Buck Bunny",
                Some(2008),
                0,
                None,
            ),
        )];
        assert_eq!(
            select_confident_match(&parsed_year, &cands_year).map(|c| c.external_id.as_str()),
            Some("10378")
        );

        // Explicit year conflict (file says 2008, TMDB says 2016) -> reject!
        let cands_wrong_year = vec![cand("99", "Big Buck Bunny", Some(2016), 0.65)];
        assert!(select_confident_match(&parsed_year, &cands_wrong_year).is_none());
    }

    #[test]
    fn runtime_sanity_blocks_short_extras_matching_feature_films() {
        // 4-minute behind-the-scenes clip vs 95-minute movie (no year) -> rejected!
        assert!(!movie_runtime_plausible(
            Some(4 * 60_000),
            Some(95 * 60_000),
            false
        ));
        // 15-minute featurette vs 110-minute movie (even with year) -> rejected!
        assert!(!movie_runtime_plausible(
            Some(15 * 60_000),
            Some(110 * 60_000),
            true
        ));
        // 92-minute rip vs 95-minute movie -> accepted!
        assert!(movie_runtime_plausible(
            Some(92 * 60_000),
            Some(95 * 60_000),
            false
        ));
        assert!(movie_runtime_plausible(
            Some(92 * 60_000),
            Some(95 * 60_000),
            true
        ));
        // Short synthetic fixture (< 2 min) with explicit year -> allowed!
        assert!(movie_runtime_plausible(
            Some(3_000),
            Some(96 * 60_000),
            true
        ));
    }
}
