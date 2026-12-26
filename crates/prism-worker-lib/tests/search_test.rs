//! Search finds titles by the people and shows behind them, puts the best match first, and never
//! tells a restricted profile or account that a hidden title exists.

mod common;

use common::{get, Harness};
use prism_protocol::{AuthResponse, LibraryDto, MediaItemSummaryDto};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

/// Adds catalog rows straight to the database; `age` is minutes since the item was added.
struct Shelf<'a> {
    pool: &'a PgPool,
    library: Uuid,
}

impl Shelf<'_> {
    async fn add(&self, kind: &str, title: &str, age: i32) -> Uuid {
        self.add_under(None, kind, title, age, None).await
    }

    async fn add_under(
        &self,
        parent: Option<Uuid>,
        kind: &str,
        title: &str,
        age: i32,
        rating: Option<&str>,
    ) -> Uuid {
        let tab = match kind {
            "album" | "track" | "audiobook" | "podcast_episode" => "listen",
            "ebook" => "read",
            _ => "watch",
        };
        sqlx::query_scalar(
            "INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state,
                                      title, sort_title, content_rating, added_at)
             VALUES (gen_random_uuid(), $1, $2, $3, $4, 'matched', $5, lower($5), $6, NOW() - make_interval(mins => $7))
             RETURNING id",
        )
        .bind(self.library)
        .bind(parent)
        .bind(kind)
        .bind(tab)
        .bind(title)
        .bind(rating)
        .bind(age)
        .fetch_one(self.pool)
        .await
        .unwrap()
    }

    /// Runs `sql` with the item as `$1` and `text` from `$2` on.
    async fn detail(&self, sql: &str, item: Uuid, text: &[&str]) {
        let mut query = sqlx::query(sql).bind(item);
        for value in text {
            query = query.bind(*value);
        }
        query.execute(self.pool).await.unwrap();
    }
}

const ALBUM: &str = "INSERT INTO music_album_details (item_id, artist_name) VALUES ($1, $2)";
const TRACK: &str =
    "INSERT INTO music_track_details (item_id, artist_name, album_artist) VALUES ($1, $2, $3)";
const AUDIOBOOK: &str =
    "INSERT INTO audiobook_details (item_id, author, narrator) VALUES ($1, $2, $3)";
const EBOOK: &str = "INSERT INTO ebook_details (item_id, format, author) VALUES ($1, 'epub', $2)";
const PODCAST: &str = "INSERT INTO podcast_episode_details (item_id, show_name) VALUES ($1, $2)";
const EPISODE: &str =
    "INSERT INTO episode_details (item_id, season_number, episode_number) VALUES ($1, 1, 1)";

async fn search(h: &Harness, token: &str, query: &[(&str, &str)]) -> Vec<MediaItemSummaryDto> {
    let url = reqwest::Url::parse_with_params(&format!("{}/api/v1/search", h.base), query).unwrap();
    get(&h.http, url.to_string(), token).await
}

async fn titles(h: &Harness, token: &str, q: &str) -> Vec<String> {
    let found = search(h, token, &[("q", q)]).await;
    found.into_iter().map(|item| item.title).collect()
}

#[tokio::test]
async fn people_and_shows_are_found_and_the_best_match_comes_first() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let shelf = Shelf {
        pool: h.worker.state.db.pool(),
        library: h.library.id,
    };
    let find = |q: &'static str| titles(&h, &h.token, q);

    // Every kind of name, typed whole or partway.
    let album = shelf.add("album", "Night Drive", 30).await;
    shelf.detail(ALBUM, album, &["Neon Fields"]).await;
    let track = shelf
        .add_under(Some(album), "track", "Overpass", 1, None)
        .await;
    shelf
        .detail(TRACK, track, &["Mira Holt", "Neon Fields"])
        .await;
    let book = shelf.add("audiobook", "The Long Winter", 20).await;
    shelf
        .detail(AUDIOBOOK, book, &["Ada Quill", "Tomas Reed"])
        .await;
    let novel = shelf.add("ebook", "Paper Boats", 20).await;
    shelf.detail(EBOOK, novel, &["Zoë Ångström"]).await;
    let talk = shelf.add("podcast_episode", "Pilot Light", 20).await;
    shelf.detail(PODCAST, talk, &["Kitchen Radio"]).await;
    // The album comes before its songs, however much newer they are.
    assert_eq!(find("neon fields").await, ["Night Drive", "Overpass"]);
    assert_eq!(find("neon fi").await, ["Night Drive", "Overpass"]);
    assert_eq!(find("mira").await, ["Overpass"]);
    assert_eq!(find("quill").await, ["The Long Winter"]);
    assert_eq!(find("tomas reed").await, ["The Long Winter"]);
    assert_eq!(find("kitchen").await, ["Pilot Light"]);

    // Accents, case and curly quotes don't have to match, either way round.
    assert_eq!(find("zoe angstrom").await, ["Paper Boats"]);
    assert_eq!(find("ZOË ÅNG").await, ["Paper Boats"]);
    shelf.add("movie", "Amélie’s Été", 20).await;
    assert_eq!(find("amelie's ete").await, ["Amélie’s Été"]);
    assert_eq!(find("AMÉLIE").await, ["Amélie’s Été"]);
    shelf.add("movie", "Royksopp Live", 20).await;
    assert_eq!(find("Røyksopp").await, ["Royksopp Live"]);

    // An episode is found by its show, under a season or directly, and says which show it is.
    let show = shelf.add("series", "Harbor Lights", 20).await;
    let season = shelf
        .add_under(Some(show), "season", "Season 1", 20, None)
        .await;
    let first = shelf
        .add_under(Some(season), "episode", "Low Tide", 5, None)
        .await;
    let second = shelf
        .add_under(Some(show), "episode", "Undertow", 6, None)
        .await;
    for episode in [first, second] {
        shelf.detail(EPISODE, episode, &[]).await;
    }
    let found = search(&h, &h.token, &[("q", "harbor li")]).await;
    let shown: Vec<_> = found
        .iter()
        .map(|item| (item.title.as_str(), item.subtitle.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Harbor Lights", None),
            ("Low Tide", Some("Harbor Lights")),
            ("Undertow", Some("Harbor Lights")),
        ]
    );

    // A renamed artist is found by the new name only.
    sqlx::query("UPDATE music_track_details SET artist_name = 'Ivo Lund' WHERE item_id = $1")
        .bind(track)
        .execute(shelf.pool)
        .await
        .unwrap();
    assert_eq!(find("ivo lund").await, ["Overpass"]);
    assert!(find("mira holt").await.is_empty());

    // The oldest item in the library is the exact title; sixty newer ones only contain it.
    shelf.add("movie", "Ember", 9000).await;
    shelf.add("movie", "Embers of Autumn", 8000).await;
    shelf.add("movie", "Embertown", 7000).await;
    let by_ember = shelf.add("ebook", "Glass Rivers", 8500).await;
    shelf.detail(EBOOK, by_ember, &["June Ember"]).await;
    for n in 0..60 {
        shelf
            .add("movie", &format!("The Last Ember {n:02}"), n)
            .await;
    }
    let overview = shelf.add("movie", "Ash", 0).await;
    sqlx::query("UPDATE media_items SET overview = 'One ember is left.' WHERE id = $1")
        .bind(overview)
        .execute(shelf.pool)
        .await
        .unwrap();
    let ranked = find("ember").await;
    assert_eq!(ranked.len(), 50);
    assert_eq!(
        ranked[..6],
        [
            "Ember",
            "Embertown",
            "Embers of Autumn",
            "Glass Rivers",
            "The Last Ember 00",
            "The Last Ember 01"
        ]
    );
    assert_eq!(find("  EMBER ").await, ranked);
    assert_eq!(find("ember is left").await, ["Ash"]);
    let read = search(&h, &h.token, &[("q", "ember"), ("tab", "read")]).await;
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].id, by_ember);

    // Signs that mean something to the database are only text here.
    shelf.add("movie", "100% Wolf", 20).await;
    assert_eq!(find("100%").await, ["100% Wolf"]);
    assert!(find("_").await.is_empty());
    assert!(find("E%r").await.is_empty());
    assert!(find("\\").await.is_empty());
    h.worker.shutdown().await;
}

#[tokio::test]
async fn a_name_never_reveals_a_title_the_viewer_cannot_open() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool();
    let shelf = Shelf {
        pool,
        library: h.library.id,
    };
    let grown_up = shelf
        .add_under(None, "audiobook", "Cold Cellar", 1, Some("R"))
        .await;
    shelf
        .detail(AUDIOBOOK, grown_up, &["Vera Stone", "Hugh Marsh"])
        .await;
    // Sixty hidden books by the author would fill the list on their own.
    for n in 0..60 {
        let hidden = shelf
            .add_under(None, "ebook", &format!("Cellar {n}"), 2, Some("R"))
            .await;
        shelf.detail(EBOOK, hidden, &["Vera Stone"]).await;
    }
    let gentle = shelf
        .add_under(None, "ebook", "Garden Days", 500, Some("G"))
        .await;
    shelf.detail(EBOOK, gentle, &["Vera Stone"]).await;
    let show = shelf
        .add_under(None, "series", "Night Ward", 5, Some("TV-MA"))
        .await;
    let episode = shelf
        .add_under(Some(show), "episode", "Bank Holiday", 5, Some("G"))
        .await;
    shelf.detail(EPISODE, episode, &[]).await;
    assert_eq!(titles(&h, &h.token, "vera stone").await.len(), 50);
    assert_eq!(titles(&h, &h.token, "hugh marsh").await, ["Cold Cellar"]);
    assert_eq!(
        titles(&h, &h.token, "night ward").await,
        ["Night Ward", "Bank Holiday"]
    );

    // Another account sees nothing of a library it can't open.
    let other = h
        .post(
            "/api/v1/admin/libraries",
            json!({"name": "Guests", "content_type": "mixed", "sources": []}),
        )
        .await;
    let other: LibraryDto = serde_json::from_value(other).unwrap();
    let guest = h
        .post(
            "/api/v1/admin/users",
            json!({"username": "guest", "display_name": "Guest", "password": "guest-password", "is_admin": false}),
        )
        .await;
    let user = Uuid::parse_str(guest["id"].as_str().unwrap()).unwrap();
    sqlx::query("DELETE FROM user_library_permissions WHERE user_id = $1")
        .bind(user)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_library_permissions (user_id, library_id) VALUES ($1, $2)")
        .bind(user)
        .bind(other.id)
        .execute(pool)
        .await
        .unwrap();
    let signed_in: AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(
            &json!({"username": "guest", "password": "guest-password", "device_id": "guest",
                      "device_name": "Guest", "platform": "web"}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    for q in ["vera", "hugh marsh", "night ward", "garden", "bank"] {
        assert!(
            titles(&h, &signed_in.access_token, q).await.is_empty(),
            "{q}"
        );
    }

    // A kids profile gets the author's one suitable book, and no hint of the rest.
    let kids: Value = h
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "is_kids": true, "max_content_rating": "PG", "allow_unrated": false}),
        )
        .await;
    h.post(
        "/api/v1/me/profiles/select",
        json!({"profile_id": kids["id"]}),
    )
    .await;
    assert_eq!(titles(&h, &h.token, "vera stone").await, ["Garden Days"]);
    assert!(titles(&h, &h.token, "hugh marsh").await.is_empty());
    assert!(titles(&h, &h.token, "cold cellar").await.is_empty());
    // The episode may be opened, but its show may not, so the show's name says nothing.
    assert!(titles(&h, &h.token, "night ward").await.is_empty());
    let found = search(&h, &h.token, &[("q", "bank holiday")]).await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subtitle, None);
    h.worker.shutdown().await;
}
