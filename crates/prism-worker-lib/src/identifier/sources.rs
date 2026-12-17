//! Where video metadata comes from: TMDB when a key is configured, else TVmaze for TV (no key
//! needed). Both answer in the same detail shapes, so applying an identification doesn't care.

use prism_core::ItemKind;
use prism_media::tvmaze::TvMazeClient;
use prism_media::{
    ExternalIdSource, TmdbClient, TmdbEpisodeDetails, TmdbMovieDetails, TmdbTvDetails,
};
use prism_protocol::IdentifyCandidateDto;

use super::build_tmdb_client;
use crate::routes::identify::build_tvmaze_client;
use crate::state::WorkerState;

pub(crate) enum VideoSource {
    Tmdb(TmdbClient),
    TvMaze(TvMazeClient),
}

impl VideoSource {
    /// The source behind an identification's `provider`, when it can be asked.
    pub async fn for_provider(state: &WorkerState, provider: &str) -> Option<Self> {
        match provider {
            "tmdb" => build_tmdb_client(state)
                .await
                .ok()
                .flatten()
                .map(Self::Tmdb),
            "tvmaze" => Some(Self::TvMaze(build_tvmaze_client(state))),
            _ => None,
        }
    }

    pub fn tmdb(&self) -> Option<&TmdbClient> {
        match self {
            Self::Tmdb(t) => Some(t),
            Self::TvMaze(_) => None,
        }
    }

    pub async fn search_tv(
        &self,
        query: &str,
        year: Option<i32>,
        season: Option<i32>,
        episode: Option<i32>,
    ) -> Vec<IdentifyCandidateDto> {
        let found = match self {
            Self::Tmdb(t) => t.search_tv(query, year, season, episode).await,
            Self::TvMaze(t) => t.search_tv(query, year, season, episode).await,
        };
        found.unwrap_or_default()
    }

    /// Movies matching `query` (TMDB only; TVmaze knows no films).
    pub async fn search_movie(&self, query: &str, year: Option<i32>) -> Vec<IdentifyCandidateDto> {
        match self {
            Self::Tmdb(t) => t.search_movie(query, year).await.unwrap_or_default(),
            Self::TvMaze(_) => Vec::new(),
        }
    }

    /// The other names a movie or show goes by.
    pub async fn alternative_titles(&self, kind: ItemKind, id: &str) -> Vec<String> {
        match self {
            Self::Tmdb(t) => t.alternative_titles(kind, id).await.unwrap_or_default(),
            Self::TvMaze(t) if kind != ItemKind::Movie => t.akas(id).await.unwrap_or_default(),
            Self::TvMaze(_) => Vec::new(),
        }
    }

    /// The movie or show an IMDb or TVDB id belongs to; a show first when `kind` is an episode.
    pub async fn find_by_ids(
        &self,
        imdb: Option<&str>,
        tvdb: Option<&str>,
        kind: ItemKind,
    ) -> Option<IdentifyCandidateDto> {
        match self {
            Self::Tmdb(t) => {
                for (id, source) in [
                    (imdb, ExternalIdSource::Imdb),
                    (tvdb, ExternalIdSource::Tvdb),
                ] {
                    let Some(id) = id else { continue };
                    let Ok((movies, shows)) = t.find_by_external_id(id, source).await else {
                        continue;
                    };
                    let (first, second) = if kind == ItemKind::Episode {
                        (shows, movies)
                    } else {
                        (movies, shows)
                    };
                    if let Some(c) = first
                        .into_iter()
                        .next()
                        .or_else(|| second.into_iter().next())
                    {
                        return Some(c);
                    }
                }
                None
            }
            Self::TvMaze(t) if kind == ItemKind::Episode => {
                t.lookup_show(imdb, tvdb).await.ok().flatten()
            }
            Self::TvMaze(_) => None,
        }
    }

    /// The `(season, episode)` of an absolute episode number, counted through the show's regular
    /// seasons in order.
    pub async fn episode_for_absolute(&self, show_id: &str, absolute: i32) -> Option<(i32, i32)> {
        if absolute < 1 {
            return None;
        }
        match self {
            Self::Tmdb(t) => {
                let mut seasons = t.get_tv_details(show_id).await.ok()?.seasons;
                seasons.retain(|s| s.season_number > 0 && s.episode_count > 0);
                seasons.sort_by_key(|s| s.season_number);
                let mut left = absolute;
                for s in seasons {
                    if left <= s.episode_count {
                        return Some((s.season_number, left));
                    }
                    left -= s.episode_count;
                }
                None
            }
            Self::TvMaze(t) => {
                let episodes = t.episode_numbers(show_id).await.ok()?;
                episodes.get(usize::try_from(absolute - 1).ok()?).copied()
            }
        }
    }

    /// The `(season, episode)` that aired on `date` (`YYYY-MM-DD`).
    pub async fn episode_on_date(&self, show_id: &str, date: &str) -> Option<(i32, i32)> {
        match self {
            Self::Tmdb(t) => {
                let mut seasons = t.get_tv_details(show_id).await.ok()?.seasons;
                seasons.retain(|s| s.season_number > 0);
                seasons.sort_by_key(|s| std::cmp::Reverse(s.season_number));
                // With premiere dates, only the season running on that date (or the one before,
                // for a premiere date that is a little off) can hold it.
                if seasons.iter().all(|s| s.air_date.is_some()) {
                    seasons.retain(|s| s.air_date.as_deref().is_some_and(|d| d <= date));
                    seasons.truncate(2);
                }
                for s in seasons.iter().take(60) {
                    let Ok(episodes) = t.get_season_episodes(show_id, s.season_number).await else {
                        continue;
                    };
                    let on_date: Vec<&TmdbEpisodeDetails> = episodes
                        .iter()
                        .filter(|e| e.air_date.as_deref() == Some(date))
                        .collect();
                    // Two episodes that day: the file could be either, so it waits for a person.
                    match on_date.as_slice() {
                        [e] => return Some((e.season_number, e.episode_number)),
                        [] => {}
                        _ => return None,
                    }
                    // Seasons run newest first: one that ended before the date means no match.
                    if episodes
                        .iter()
                        .filter_map(|e| e.air_date.as_deref())
                        .max()
                        .is_some_and(|last| last < date)
                    {
                        return None;
                    }
                }
                None
            }
            Self::TvMaze(t) => t.episode_on_date(show_id, date).await.ok().flatten(),
        }
    }

    /// Whether the show has `season` episode `episode`, when the provider can say.
    pub async fn has_episode(&self, show_id: &str, season: i32, episode: i32) -> Option<bool> {
        match self {
            Self::Tmdb(t) => {
                let seasons = t.get_tv_details(show_id).await.ok()?.seasons;
                if seasons.is_empty() {
                    return None;
                }
                Some(
                    seasons.iter().any(|s| {
                        s.season_number == season && (1..=s.episode_count).contains(&episode)
                    }),
                )
            }
            Self::TvMaze(t) => Some(
                t.episode_numbers(show_id)
                    .await
                    .ok()?
                    .contains(&(season, episode)),
            ),
        }
    }

    /// Episode lists by season: `season` on TMDB, every season on TVmaze (one request either
    /// way).
    pub async fn season_lists(
        &self,
        show_id: &str,
        season: i32,
    ) -> Option<Vec<(i32, Vec<TmdbEpisodeDetails>)>> {
        match self {
            Self::Tmdb(t) => Some(vec![(
                season,
                t.get_season_episodes(show_id, season).await.ok()?,
            )]),
            Self::TvMaze(t) => {
                let mut by_season: std::collections::BTreeMap<i32, Vec<TmdbEpisodeDetails>> =
                    std::collections::BTreeMap::new();
                for e in t.episodes(show_id).await.ok()? {
                    by_season.entry(e.season_number).or_default().push(e);
                }
                Some(by_season.into_iter().collect())
            }
        }
    }

    pub async fn movie_details(&self, id: &str) -> Option<TmdbMovieDetails> {
        match self {
            Self::Tmdb(t) => t.get_movie_details(id).await.ok(),
            Self::TvMaze(_) => None,
        }
    }

    pub async fn tv_details(&self, id: &str) -> Option<TmdbTvDetails> {
        match self {
            Self::Tmdb(t) => t.get_tv_details(id).await.ok(),
            Self::TvMaze(t) => t.get_tv_details(id).await.ok(),
        }
    }

    pub async fn episode_details(
        &self,
        id: &str,
        season: i32,
        episode: i32,
    ) -> Option<TmdbEpisodeDetails> {
        match self {
            Self::Tmdb(t) => t.get_tv_episode_details(id, season, episode).await.ok(),
            Self::TvMaze(t) => t.get_tv_episode_details(id, season, episode).await.ok(),
        }
    }
}
