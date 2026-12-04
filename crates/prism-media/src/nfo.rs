use prism_core::ItemKind;

#[derive(Debug, Clone, Default)]
pub struct NfoMetadata {
    pub kind: Option<ItemKind>,
    pub title: Option<String>,
    /// `<showtitle>` of an `<episodedetails>` NFO (the series name; `title` is the episode's).
    pub show_title: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub tmdb_id: Option<String>,
    pub imdb_id: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub rating: Option<f32>,
    pub genres: Vec<String>,
    /// `<mpaa>` certification, normalized (`Rated PG-13` / `US:PG-13` → `PG-13`).
    pub content_rating: Option<String>,
}

/// Lightweight Kodi/Jellyfin `.nfo` XML extractor (zero heavy XML DOM overhead).
pub fn parse_nfo_xml(xml: &str) -> Option<NfoMetadata> {
    let kind = if xml.contains("<movie") {
        Some(ItemKind::Movie)
    } else if xml.contains("<episodedetails") {
        Some(ItemKind::Episode)
    } else if xml.contains("<tvshow") {
        Some(ItemKind::Series)
    } else {
        None
    };
    kind?;

    Some(NfoMetadata {
        kind,
        title: extract_tag(xml, "title"),
        show_title: extract_tag(xml, "showtitle"),
        original_title: extract_tag(xml, "originaltitle"),
        year: extract_tag(xml, "year").and_then(|s| s.parse().ok()),
        overview: extract_tag(xml, "plot").or_else(|| extract_tag(xml, "outline")),
        tmdb_id: extract_tag(xml, "tmdbid"),
        imdb_id: extract_tag(xml, "imdbid"),
        season_number: extract_tag(xml, "season").and_then(|s| s.parse().ok()),
        episode_number: extract_tag(xml, "episode").and_then(|s| s.parse().ok()),
        rating: extract_tag(xml, "rating").and_then(|s| s.parse().ok()),
        genres: extract_all_tags(xml, "genre"),
        content_rating: extract_tag(xml, "mpaa").and_then(|r| normalize_certification(&r)),
    })
}

fn normalize_certification(raw: &str) -> Option<String> {
    let mut r = raw.trim();
    if let Some((_, rest)) = r.split_once(':') {
        r = rest.trim();
    }
    if r.len() > 6 && r[..6].eq_ignore_ascii_case("rated ") {
        r = r[6..].trim();
    }
    (!r.is_empty()).then(|| r.to_string())
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let val = xml[start..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn extract_all_tags(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(idx) = rest.find(&open) {
        let after = &rest[idx + open.len()..];
        let Some(end) = after.find(&close) else {
            break;
        };
        let val = after[..end].trim();
        if !val.is_empty() {
            out.push(val.to_string());
        }
        rest = &after[end + close.len()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episode_nfo_show_title_and_certification() {
        let m = parse_nfo_xml(
            "<episodedetails><title>Pilot</title><showtitle>Show</showtitle><mpaa>US:TV-14</mpaa><season>1</season><episode>2</episode></episodedetails>",
        )
        .unwrap();
        assert_eq!(m.title.as_deref(), Some("Pilot"));
        assert_eq!(m.show_title.as_deref(), Some("Show"));
        assert_eq!(m.content_rating.as_deref(), Some("TV-14"));
        let movie =
            parse_nfo_xml("<movie><title>M</title><mpaa>Rated PG-13</mpaa></movie>").unwrap();
        assert_eq!(movie.content_rating.as_deref(), Some("PG-13"));
        assert!(parse_nfo_xml("<movie><mpaa> </mpaa></movie>")
            .unwrap()
            .content_rating
            .is_none());
    }
}
