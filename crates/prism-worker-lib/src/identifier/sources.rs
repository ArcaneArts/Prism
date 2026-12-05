//! Where video metadata comes from: TMDB when a key is configured, else TVmaze for TV (no key
//! needed). Both answer in the same detail shapes, so applying an identification doesn't care.

use prism_media::tvmaze::TvMazeClient;
use prism_media::{TmdbClient, TmdbEpisodeDetails, TmdbMovieDetails, TmdbTvDetails};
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
