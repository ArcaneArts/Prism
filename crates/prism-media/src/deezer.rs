//! Deezer's public catalog API (no key): tracks with their album and 1000px cover, and artist
//! pictures. Strong on electronic and independent releases that MusicBrainz lacks.

use prism_core::Result;
use serde::Deserialize;

use crate::metadata_match::{normalize_for_match, split_genres, RecordingCandidate};
use crate::web;

pub const DEFAULT_DEEZER_BASE: &str = "https://api.deezer.com";
const SERVICE: &str = "deezer";

#[derive(Clone)]
pub struct DeezerClient {
    http: reqwest::Client,
    base: String,
}

#[derive(Deserialize)]
struct Page<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
}

#[derive(Deserialize)]
struct DzArtist {
    name: String,
    #[serde(default)]
    picture_xl: Option<String>,
}

#[derive(Deserialize)]
struct DzAlbum {
    id: u64,
    title: String,
    #[serde(default)]
    cover_xl: Option<String>,
}

#[derive(Deserialize)]
struct DzTrack {
    id: u64,
    title: String,
    /// Length in seconds.
    #[serde(default)]
    duration: Option<i64>,
    artist: DzArtist,
    album: DzAlbum,
}

#[derive(Deserialize)]
struct DzAlbumCover {
    #[serde(default)]
    cover_xl: Option<String>,
}

#[derive(Deserialize)]
struct DzAlbumDetail {
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    record_type: Option<String>,
    #[serde(default)]
    artist: Option<DzArtist>,
    #[serde(default)]
    genres: Option<Page<DzGenre>>,
}

#[derive(Deserialize)]
struct DzGenre {
    name: String,
}

impl DeezerClient {
    pub fn new(base_override: Option<String>) -> Self {
        Self {
            http: web::client(),
            base: base_override
                .unwrap_or_else(|| DEFAULT_DEEZER_BASE.into())
                .trim_end_matches('/')
                .to_string(),
        }
    }

    fn url(&self, path: &str, q: &str) -> Result<reqwest::Url> {
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| prism_core::PrismError::Internal(format!("invalid Deezer URL: {e}")))?;
        url.query_pairs_mut()
            .append_pair("q", q)
            .append_pair("limit", "10");
        Ok(url)
    }

    /// Tracks titled `title` by `artist`: an exact field search first, then a looser one.
    pub async fn find_tracks(
        &self,
        title: &str,
        artist: Option<&str>,
    ) -> Result<Vec<RecordingCandidate>> {
        let mut queries = Vec::new();
        if let Some(a) = artist {
            queries.push(format!(
                "artist:\"{}\" track:\"{}\"",
                quote(a),
                quote(title)
            ));
            queries.push(format!("{a} {title}"));
        } else {
            queries.push(title.to_string());
        }
        for q in queries {
            let page: Page<DzTrack> =
                web::get_json(SERVICE, &self.http, self.url("/search", &q)?).await?;
            if !page.data.is_empty() {
                return Ok(page.data.into_iter().map(to_candidate).collect());
            }
        }
        Ok(Vec::new())
    }

    /// Fills a matched track's year and, for an album credited to someone else (a compilation),
    /// its album artist. One request, made only for the track being applied.
    pub async fn complete(&self, c: &mut RecordingCandidate) -> Result<()> {
        let Some(album_id) = &c.release_id else {
            return Ok(());
        };
        let url = reqwest::Url::parse(&format!("{}/album/{album_id}", self.base))
            .map_err(|e| prism_core::PrismError::Internal(format!("invalid Deezer URL: {e}")))?;
        let album: DzAlbumDetail = web::get_json(SERVICE, &self.http, url).await?;
        c.year = c.year.or(web::year_of(album.release_date.as_deref()));
        for g in album.genres.map(|p| p.data).unwrap_or_default() {
            for name in split_genres(&g.name) {
                if !c.genres.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
                    c.genres.push(name);
                }
            }
        }
        let album_artist = album.artist.map(|a| a.name);
        if album.record_type.as_deref() == Some("compile")
            || album_artist
                .as_deref()
                .is_some_and(|a| normalize_for_match(a) != normalize_for_match(&c.artist_credit))
        {
            c.album_artist = album_artist;
        }
        Ok(())
    }

    /// An album's cover at its largest size.
    pub async fn album_cover(&self, album_id: &str) -> Result<Option<String>> {
        let url = reqwest::Url::parse(&format!("{}/album/{album_id}", self.base))
            .map_err(|e| prism_core::PrismError::Internal(format!("invalid Deezer URL: {e}")))?;
        let album: DzAlbumCover = web::get_json(SERVICE, &self.http, url).await?;
        Ok(album.cover_xl.filter(|u| !u.is_empty()))
    }

    /// The artist's picture, when Deezer knows an artist by exactly this name.
    pub async fn artist_picture(&self, name: &str) -> Result<Option<String>> {
        let page: Page<DzArtist> =
            web::get_json(SERVICE, &self.http, self.url("/search/artist", name)?).await?;
        let wanted = normalize_for_match(name);
        Ok(page
            .data
            .into_iter()
            .find(|a| normalize_for_match(&a.name) == wanted)
            .and_then(|a| a.picture_xl)
            .filter(|u| !u.contains("/artist//")))
    }
}

fn quote(s: &str) -> String {
    s.replace('"', "")
}

fn to_candidate(t: DzTrack) -> RecordingCandidate {
    RecordingCandidate {
        provider: SERVICE.into(),
        recording_id: t.id.to_string(),
        title: t.title,
        artists: vec![t.artist.name.clone()],
        artist_credit: t.artist.name,
        length_ms: t.duration.map(|s| s * 1000),
        release_id: Some(t.album.id.to_string()),
        release_title: Some(t.album.title),
        cover_url: t.album.cover_xl,
        score: 100,
        ..Default::default()
    }
}
