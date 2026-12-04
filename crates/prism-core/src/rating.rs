//! Content-rating ordering used by parental / kids profile enforcement.
//!
//! This is the Rust mirror of the `prism_rating_rank(text)` SQL function created by migration
//! `0003_phase3_social_polish.sql`; the prism-db integration suite asserts both agree.

/// Rank assigned to unknown / unrated content. Profiles that disallow unrated media hide it.
pub const UNRATED_RANK: i32 = 1000;

/// Normalizes a rating label the same way the SQL function does (`trim`, spaces/underscores → `-`,
/// upper-case).
pub fn normalize_rating(rating: &str) -> String {
    rating.trim().replace([' ', '_'], "-").to_ascii_uppercase()
}

/// Returns the restrictiveness rank of a US MPAA / US TV / UK-style rating label.
pub fn rating_rank(rating: Option<&str>) -> i32 {
    let Some(rating) = rating else {
        return UNRATED_RANK;
    };
    match normalize_rating(rating).as_str() {
        "TV-Y" => 0,
        "G" | "U" | "TV-G" | "TV-Y7" | "TV-Y7-FV" => 10,
        "PG" | "TV-PG" => 20,
        "PG-13" | "TV-14" | "12" | "12A" => 30,
        "R" | "TV-MA" | "15" | "16" => 40,
        "NC-17" | "18" | "X" => 50,
        _ => UNRATED_RANK,
    }
}

/// Every rating label understood by [`rating_rank`] (used for parity tests and profile editors).
pub const KNOWN_RATINGS: &[&str] = &[
    "TV-Y", "G", "U", "TV-G", "TV-Y7", "TV-Y7-FV", "PG", "TV-PG", "PG-13", "TV-14", "12", "12A",
    "R", "TV-MA", "15", "16", "NC-17", "18", "X",
];

/// Whether an item whose effective rating is `item_rating` may be shown to a profile limited to
/// `max_rating` (`None` = unrestricted). Unrated items are only allowed when `allow_unrated`.
pub fn rating_allowed(
    item_rating: Option<&str>,
    max_rating: Option<&str>,
    allow_unrated: bool,
) -> bool {
    let Some(max) = max_rating else {
        return true;
    };
    let item_rank = rating_rank(item_rating);
    if item_rank == UNRATED_RANK {
        return allow_unrated;
    }
    item_rank <= rating_rank(Some(max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_common_ratings() {
        assert!(rating_rank(Some("G")) < rating_rank(Some("PG")));
        assert!(rating_rank(Some("PG")) < rating_rank(Some("PG-13")));
        assert!(rating_rank(Some("PG-13")) < rating_rank(Some("R")));
        assert!(rating_rank(Some("R")) < rating_rank(Some("NC-17")));
        assert_eq!(rating_rank(Some(" tv_ma ")), rating_rank(Some("R")));
        assert_eq!(rating_rank(Some("tv 14")), rating_rank(Some("PG-13")));
        assert_eq!(rating_rank(Some("NR")), UNRATED_RANK);
        assert_eq!(rating_rank(None), UNRATED_RANK);
    }

    #[test]
    fn enforces_ceiling_and_unrated_policy() {
        assert!(rating_allowed(Some("PG"), Some("PG"), false));
        assert!(!rating_allowed(Some("R"), Some("PG-13"), true));
        assert!(rating_allowed(Some("R"), None, false));
        assert!(!rating_allowed(None, Some("PG"), false));
        assert!(rating_allowed(None, Some("PG"), true));
    }
}
