//! Movie series without TMDB: obvious numbered sequels ("Name 2", "Name II", "Name: Part Two",
//! "Name Chapter 3") grouped under their base title, and the `collection_name` a movie already
//! carries. Conservative on purpose: a wrong collection is worse than a missing one.
//!
//! A title's sequel number only counts when it ends the title (optionally followed by a
//! `: subtitle`), is 1–12, and the group it would form starts at the first or second film with no
//! gap wider than one missing film. So "Apollo 13" and "Apollo 18" stay apart, "Se7en" and
//! "2001: A Space Odyssey" have no number, and "Alien" and "Aliens" are different titles.

use std::collections::BTreeMap;

use prism_core::{JobType, PrismError, Result};
use prism_db::repos::{collections as collections_repo, jobs as jobs_repo};
use uuid::Uuid;

use crate::state::WorkerState;

/// A movie the heuristic may group.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: Uuid,
    pub title: String,
    pub year: Option<i32>,
}

/// A series found among the candidates: two or more movies, in release order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    /// Stable across scans: `series:<normalized base title>`.
    pub key: String,
    /// "Toy Story Collection".
    pub name: String,
    pub members: Vec<Uuid>,
}

/// Highest sequel number the heuristic believes.
const MAX_PART: u32 = 12;

const WORDS: [&str; 12] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
    "twelve",
];
const ROMAN: [&str; 12] = [
    "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii",
];

/// Lowercase words, punctuation dropped ("Mission: Impossible" → "mission impossible").
fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn digits(tok: &str) -> Option<u32> {
    if tok.is_empty() || tok.len() > 2 || !tok.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    tok.parse().ok().filter(|n| (1..=MAX_PART).contains(n))
}

fn word(tok: &str) -> Option<u32> {
    WORDS.iter().position(|w| *w == tok).map(|i| i as u32 + 1)
}

fn roman(tok: &str) -> Option<u32> {
    ROMAN.iter().position(|r| *r == tok).map(|i| i as u32 + 1)
}

/// The base title and sequel number of a title, when it ends in one: `("Toy Story", 2)`.
/// A bare trailing number or numeral must be 2 or more ("Rocky II", "Shrek 2"); after "Part",
/// "Chapter" or "Vol." it may be 1 and may be spelled out ("Part One").
pub fn sequel(title: &str) -> Option<(String, u32)> {
    // "Name 2: Subtitle" → look at "Name 2".
    let head = match title.split_once(": ") {
        Some((h, _)) if sequel_tail(h).is_some() => h,
        _ => title,
    };
    sequel_tail(head)
}

fn sequel_tail(title: &str) -> Option<(String, u32)> {
    let trimmed = title.trim();
    let (before, last) = trimmed.rsplit_once(' ')?;
    let last_lc = last.to_lowercase();
    let before = before.trim_end_matches([':', '-', ',', ' ']);
    // "Part Two", "Chapter 3", "Vol. 2", "Volume II".
    if let Some((stem, marker)) = before.rsplit_once(' ') {
        let m = marker.to_lowercase();
        let m = m.trim_end_matches('.');
        if matches!(m, "part" | "chapter" | "vol" | "volume") {
            let n = digits(&last_lc)
                .or_else(|| word(&last_lc))
                .or_else(|| roman(&last_lc))?;
            let stem = stem.trim_end_matches([':', '-', ',', ' ']);
            return (!normalize(stem).is_empty()).then(|| (stem.to_string(), n));
        }
    } else if matches!(
        before.to_lowercase().trim_end_matches('.'),
        "part" | "chapter" | "vol" | "volume"
    ) {
        return None;
    }
    // "Shrek 2", "Rocky II": a bare number (not spelled out, not 1).
    let n = digits(&last_lc).or_else(|| {
        // Roman numerals in capitals and two letters or more: "Rocky II", not "Malcolm X".
        (last.len() >= 2 && last.chars().all(|c| c.is_ascii_uppercase()))
            .then(|| roman(&last_lc))
            .flatten()
    })?;
    if n < 2 {
        return None;
    }
    let base = normalize(before);
    // A base of only digits or a single letter isn't a title ("2 2", "X 2").
    if base.len() < 2 || base.chars().all(|c| c.is_ascii_digit() || c == ' ') {
        return None;
    }
    Some((before.to_string(), n))
}

/// Groups candidates into numbered series. Each movie is either a sequel of a base title or
/// itself a base title (part 1); a series needs two or more movies, a film numbered 1 or 2, and
/// no gap of more than one missing film.
pub fn find_series(movies: &[Candidate]) -> Vec<Series> {
    struct Member {
        id: Uuid,
        part: u32,
        year: Option<i32>,
        title: String,
    }
    let mut sequels: BTreeMap<String, (String, Vec<Member>)> = BTreeMap::new();
    for m in movies {
        if let Some((base, part)) = sequel(&m.title) {
            let key = normalize(&base);
            sequels
                .entry(key)
                .or_insert_with(|| (base.clone(), Vec::new()))
                .1
                .push(Member {
                    id: m.id,
                    part,
                    year: m.year,
                    title: m.title.clone(),
                });
        }
    }
    // A movie whose whole title is a series' base is its first film.
    for m in movies {
        if let Some((_, members)) = sequels.get_mut(&normalize(&m.title)) {
            if sequel(&m.title).is_none() {
                members.push(Member {
                    id: m.id,
                    part: 1,
                    year: m.year,
                    title: m.title.clone(),
                });
            }
        }
    }
    let mut out = Vec::new();
    for (key, (base, mut members)) in sequels {
        if members.len() < 2 {
            continue;
        }
        let mut parts: Vec<u32> = members.iter().map(|m| m.part).collect();
        parts.sort_unstable();
        parts.dedup();
        if parts.len() < 2 && parts[0] != 1 {
            // Two films both numbered 3, say: not evidence of a series.
            continue;
        }
        if parts[0] > 2 || parts.windows(2).any(|w| w[1] - w[0] > 2) {
            continue;
        }
        members.sort_by(|a, b| {
            (a.year.unwrap_or(i32::MAX), a.part, &a.title).cmp(&(
                b.year.unwrap_or(i32::MAX),
                b.part,
                &b.title,
            ))
        });
        // The base film's own spelling names it when it is there.
        let name = members
            .iter()
            .find(|m| m.part == 1 && normalize(&m.title) == key)
            .map(|m| m.title.clone())
            .unwrap_or(base);
        out.push(Series {
            key: format!("series:{key}"),
            name: format!("{name} Collection"),
            members: members.into_iter().map(|m| m.id).collect(),
        });
    }
    out
}

/// Queues a `group_collections` run, folded into one already waiting (identifications in a scan
/// arrive in bursts; the run waits for them to settle).
pub async fn queue_grouping(state: &WorkerState, delay_secs: i64) -> Result<()> {
    jobs_repo::enqueue_debounced_job(
        state.db.pool(),
        JobType::GroupCollections,
        serde_json::json!({ "scope": "movies" }),
        "scope",
        delay_secs,
    )
    .await?;
    Ok(())
}

fn db(what: &'static str) -> impl FnOnce(sqlx::Error) -> PrismError {
    move |e| PrismError::Database(format!("{what}: {e}"))
}

/// The `group_collections` job: asks TMDB about movies identified before it was configured (or
/// before grouping existed), then groups what TMDB doesn't: movies sharing a `collection_name`,
/// and numbered sequels. Collections someone deleted stay deleted.
pub async fn run_job(state: &WorkerState) -> Result<()> {
    if !crate::collections::tmdb_grouping_enabled(state).await? {
        return Ok(());
    }
    backfill_tmdb(state).await?;
    crate::activity::step(Some("Grouping movie series"));
    group_by_collection_name(state).await?;
    group_sequels(state).await?;
    Ok(())
}

/// Movies matched on TMDB whose box set was never asked about.
async fn backfill_tmdb(state: &WorkerState) -> Result<()> {
    let Some(tmdb) = crate::identifier::build_tmdb_client(state).await? else {
        return Ok(());
    };
    let pool = state.db.pool();
    let todo: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT i.id, i.title, i.external_ids ->> 'tmdb'
         FROM media_items i LEFT JOIN movie_details d ON d.item_id = i.id
         WHERE i.item_kind = 'movie' AND i.identification_state = 'matched'
           AND i.external_ids ->> 'tmdb' IS NOT NULL AND d.collection_checked_at IS NULL
         ORDER BY i.added_at",
    )
    .fetch_all(pool)
    .await
    .map_err(db("list movies to backfill"))?;
    let total = todo.len();
    let mut failures = 0;
    for (n, (item_id, title, tmdb_id)) in todo.into_iter().enumerate() {
        crate::activity::step(Some(&format!(
            "Asking TMDB about {title} ({}/{total})",
            n + 1
        )));
        let details = match tmdb.get_movie_details(&tmdb_id).await {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(%item_id, error = %e, "TMDB box set lookup failed");
                failures += 1;
                // TMDB is down or the key is bad: stop now, the next run picks up from here.
                if failures >= 5 {
                    return Err(e);
                }
                continue;
            }
        };
        record_tmdb_collection(state, item_id, details.collection.as_ref()).await?;
        if let Some(c) = &details.collection {
            crate::collections::group_into_tmdb_collection(state, item_id, c).await?;
        }
    }
    Ok(())
}

/// What TMDB said about a movie's box set (none is an answer too).
pub async fn record_tmdb_collection(
    state: &WorkerState,
    item_id: Uuid,
    collection: Option<&prism_media::tmdb::TmdbCollectionRef>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO movie_details (item_id, collection_name, tmdb_collection_id, collection_checked_at)
         VALUES ($1, $2, $3, NOW())
         ON CONFLICT (item_id) DO UPDATE SET collection_name = COALESCE(EXCLUDED.collection_name, movie_details.collection_name),
             tmdb_collection_id = EXCLUDED.tmdb_collection_id, collection_checked_at = NOW()",
    )
    .bind(item_id)
    .bind(collection.map(|c| c.name.as_str()))
    .bind(collection.map(|c| c.tmdb_id.as_str()))
    .execute(state.db.pool())
    .await
    .map_err(db("record TMDB collection"))?;
    Ok(())
}

/// Movies TMDB doesn't group, by the `collection_name` they carry.
async fn group_by_collection_name(state: &WorkerState) -> Result<()> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT i.id, d.collection_name FROM media_items i JOIN movie_details d ON d.item_id = i.id
         WHERE i.item_kind = 'movie' AND d.tmdb_collection_id IS NULL
           AND COALESCE(trim(d.collection_name), '') <> ''",
    )
    .fetch_all(state.db.pool())
    .await
    .map_err(db("list collection names"))?;
    let mut groups: BTreeMap<String, (String, Vec<Uuid>)> = BTreeMap::new();
    for (id, name) in rows {
        let name = name.trim().to_string();
        groups
            .entry(normalize(&name))
            .or_insert_with(|| (name, Vec::new()))
            .1
            .push(id);
    }
    for (key, (name, members)) in groups {
        if members.len() >= 2 {
            fill(state, &format!("name:{key}"), &name, &members).await?;
        }
    }
    Ok(())
}

/// Numbered sequels among movies no TMDB box set holds.
async fn group_sequels(state: &WorkerState) -> Result<()> {
    let rows: Vec<(Uuid, String, Option<i32>)> = sqlx::query_as(
        "SELECT i.id, i.title, i.year FROM media_items i LEFT JOIN movie_details d ON d.item_id = i.id
         WHERE i.item_kind = 'movie' AND d.tmdb_collection_id IS NULL
           AND COALESCE(trim(d.collection_name), '') = ''",
    )
    .fetch_all(state.db.pool())
    .await
    .map_err(db("list movies for series"))?;
    let candidates: Vec<Candidate> = rows
        .into_iter()
        .map(|(id, title, year)| Candidate { id, title, year })
        .collect();
    for series in find_series(&candidates) {
        fill(state, &series.key, &series.name, &series.members).await?;
    }
    Ok(())
}

/// Adds a series' movies to its automatic collection (made the first time), in release order.
/// A deleted one isn't made again.
async fn fill(state: &WorkerState, key: &str, name: &str, members: &[Uuid]) -> Result<()> {
    let pool = state.db.pool();
    let Some(row) = collections_repo::upsert_auto_collection(pool, key, name).await? else {
        return Ok(());
    };
    let have = collections_repo::list_collection_item_ids(pool, row.id).await?;
    let new: Vec<Uuid> = members
        .iter()
        .copied()
        .filter(|m| !have.contains(m))
        .collect();
    if new.is_empty() {
        return Ok(());
    }
    for m in &new {
        collections_repo::add_collection_item(pool, row.id, *m, None).await?;
    }
    collections_repo::order_by_release(pool, row.id).await?;
    tracing::info!(collection = %row.name, added = new.len(), "grouped a movie series");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movies(titles: &[(&str, i32)]) -> Vec<Candidate> {
        titles
            .iter()
            .map(|(t, y)| Candidate {
                id: Uuid::now_v7(),
                title: t.to_string(),
                year: Some(*y),
            })
            .collect()
    }

    fn names(found: &[Series], all: &[Candidate]) -> Vec<(String, Vec<String>)> {
        found
            .iter()
            .map(|s| {
                let titles = s
                    .members
                    .iter()
                    .map(|id| all.iter().find(|m| m.id == *id).unwrap().title.clone())
                    .collect();
                (s.name.clone(), titles)
            })
            .collect()
    }

    #[test]
    fn reads_sequel_numbers() {
        assert_eq!(sequel("Toy Story 2"), Some(("Toy Story".into(), 2)));
        assert_eq!(sequel("Rocky II"), Some(("Rocky".into(), 2)));
        assert_eq!(sequel("Dune: Part Two"), Some(("Dune".into(), 2)));
        assert_eq!(
            sequel("John Wick: Chapter 3"),
            Some(("John Wick".into(), 3))
        );
        assert_eq!(sequel("John Wick Chapter 4"), Some(("John Wick".into(), 4)));
        assert_eq!(sequel("Kill Bill: Vol. 1"), Some(("Kill Bill".into(), 1)));
        assert_eq!(
            sequel("The Hangover Part II"),
            Some(("The Hangover".into(), 2))
        );
        assert_eq!(
            sequel("Mad Max 2: The Road Warrior"),
            Some(("Mad Max".into(), 2))
        );
        assert_eq!(
            sequel("Harry Potter and the Deathly Hallows: Part 1"),
            Some(("Harry Potter and the Deathly Hallows".into(), 1))
        );
    }

    #[test]
    fn ignores_numbers_that_are_not_sequels() {
        for t in [
            "Se7en",
            "2001: A Space Odyssey",
            "300",
            "Apollo 13",
            "Blade Runner 2049",
            "Friday the 13th",
            "Ocean's Eleven",
            "Malcolm X",
            "Super 8",
            "District 9",
            "The Number 23",
            "Part 2",
            "Alien",
            "Aliens",
            "Rocky I",
            "Toy Story 1",
        ] {
            let found = sequel(t);
            assert!(
                found.is_none() || found.as_ref().is_some_and(|(_, n)| *n >= 2 && *n <= 12),
                "{t} read as {found:?}"
            );
        }
        // Not sequels by themselves: one with no base film, or numbered beyond 12.
        assert_eq!(sequel("Apollo 13"), None);
        assert_eq!(sequel("Blade Runner 2049"), None);
        assert_eq!(sequel("Se7en"), None);
        assert_eq!(sequel("2001: A Space Odyssey"), None);
        assert_eq!(sequel("Malcolm X"), None, "a lone X is ten, not a sequel");
        assert_eq!(sequel("Part 2"), None, "no title before Part");
    }

    #[test]
    fn groups_an_obvious_series_in_release_order() {
        let all = movies(&[
            ("Toy Story 3", 2010),
            ("Toy Story", 1995),
            ("Toy Story 2", 1999),
            ("Rocky", 1976),
            ("Rocky II", 1979),
            ("Dune", 2021),
            ("Dune: Part Two", 2024),
            ("Unrelated", 2000),
        ]);
        let found = names(&find_series(&all), &all);
        assert_eq!(
            found,
            vec![
                (
                    "Dune Collection".into(),
                    vec!["Dune".into(), "Dune: Part Two".into()]
                ),
                (
                    "Rocky Collection".into(),
                    vec!["Rocky".into(), "Rocky II".into()]
                ),
                (
                    "Toy Story Collection".into(),
                    vec![
                        "Toy Story".into(),
                        "Toy Story 2".into(),
                        "Toy Story 3".into()
                    ]
                ),
            ]
        );
        assert_eq!(find_series(&all)[2].key, "series:toy story");
    }

    #[test]
    fn has_no_false_positives() {
        let all = movies(&[
            ("Alien", 1979),
            ("Aliens", 1986),
            ("Se7en", 1995),
            ("Seven", 1979),
            ("Apollo 13", 1995),
            ("Apollo 18", 2011),
            ("Super", 2010),
            ("Super 8", 2011),
            ("2001: A Space Odyssey", 1968),
            ("2010: The Year We Make Contact", 1984),
            ("Ocean's Eleven", 2001),
            ("Ocean's Twelve", 2004),
            ("Blade Runner", 1982),
            ("Blade Runner 2049", 2017),
            ("District 9", 2009),
            ("Henry IV", 1985),
            ("Henry V", 1989),
            ("Friday the 13th", 1980),
            ("Shrek 2", 2004),
        ]);
        let found = find_series(&all);
        assert!(found.is_empty(), "grouped: {:?}", names(&found, &all));
    }

    #[test]
    fn a_missing_middle_film_still_groups_but_a_wide_gap_does_not() {
        let all = movies(&[("Taken", 2008), ("Taken 3", 2014)]);
        assert_eq!(find_series(&all).len(), 1);
        let all = movies(&[("Saw", 2004), ("Saw 6", 2009)]);
        assert!(find_series(&all).is_empty());
        let all = movies(&[
            ("Halloween", 1978),
            ("Halloween II", 1981),
            ("Halloween", 2018),
        ]);
        assert_eq!(find_series(&all)[0].members.len(), 3);
    }
}
