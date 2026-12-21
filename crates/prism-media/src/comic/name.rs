use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::ComicInfo;
use crate::ebook::EbookScanResult;

pub(crate) fn comic_metadata(filename: &Path, info: &ComicInfo) -> EbookScanResult {
    let stem = filename.file_stem().map(|name| name.to_string_lossy());
    let (series, issue) = stem.as_deref().map(series_from_name).unwrap_or_default();
    let series = info.series.clone().or(series);
    let number = info
        .number
        .as_ref()
        .or(info.volume.as_ref())
        .or(issue.as_ref());
    let title = match (&info.title, &series, number) {
        (Some(title), Some(series), Some(number)) => Some(format!("{series} #{number}: {title}")),
        (Some(title), _, _) => Some(title.clone()),
        (None, Some(series), Some(number)) => Some(format!("{series} #{number}")),
        _ => stem.map(|name| name.into_owned()),
    };
    EbookScanResult {
        title,
        series_name: series,
        series_index: number.and_then(|value| value.parse().ok()),
        ..Default::default()
    }
}

fn series_from_name(stem: &str) -> (Option<String>, Option<String>) {
    static NOTES: OnceLock<Regex> = OnceLock::new();
    static ISSUE: OnceLock<Regex> = OnceLock::new();
    let notes = NOTES.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(?:\s*[\[(]\s*(?:(?:19|20)[0-9]{2}|of\s+[0-9]+|digital|retail)\s*[\])])+",
            r"(?:\s*[\[(]\w+(?:-\w+)+[\])])?$",
        ))
        .expect("comic release notes")
    });
    let issue = ISSUE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(?:^|[\s.-]+(?<volume>v(?:ol(?:ume)?)?[\s.]*)?|(?<hash>#)\s*)",
            r"(?<number>[0-9]{1,4})(?<fraction>\.[0-9]{1,2})?$",
        ))
        .expect("comic issue number")
    });
    let clean = stem.replace('_', " ");
    let clean = clean.trim();
    let candidate = notes.replace(clean, "");
    let Some(parts) = issue.captures(&candidate) else {
        return (Some(clean.replace('.', " ")), None);
    };
    let head = candidate[..parts.get(0).unwrap().start()].trim_end_matches(['-', ' ', '.']);
    let digits = &parts["number"];
    if parts.name("volume").is_none()
        && parts.name("hash").is_none()
        && digits.len() == 4
        && (digits.starts_with("19") || digits.starts_with("20"))
    {
        return ((!head.is_empty()).then(|| clean.replace('.', " ")), None);
    }
    let number = digits.trim_start_matches('0');
    let number = if number.is_empty() { "0" } else { number };
    let fraction = parts.name("fraction").map_or("", |value| value.as_str());
    (
        (!head.is_empty()).then(|| head.replace('.', " ")),
        Some(format!("{number}{fraction}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (stem, series, number) in [
            ("Starfall Rangers 002", "Starfall Rangers", "2"),
            ("Moon Garden v01", "Moon Garden", "1"),
            ("Saga #54", "Saga", "54"),
            ("East Vol. 2 (2023)", "East", "2"),
            ("South 000 (of 4)", "South", "0"),
            ("West#1984 [Digital]", "West", "1984"),
            ("North 2099 013 (2020)", "North 2099", "13"),
            ("North #012.5 (2019)", "North", "12.5"),
            ("South 000.5 (Digital)", "South", "0.5"),
            ("West.Vol.002", "West", "2"),
            ("Été (Noir) 03 [OF 15]", "Été (Noir)", "3"),
        ] {
            assert_eq!(
                series_from_name(stem),
                (Some(series.into()), Some(number.into())),
                "{stem}"
            );
        }
        assert_eq!(series_from_name("002"), (None, Some("2".into())));
        assert_eq!(series_from_name("1984"), (None, None));
    }

    #[test]
    fn standalone_titles_and_editions_are_not_issues() {
        for stem in [
            "Oneshot",
            "Spring 1999",
            "Area51",
            "West (2016)",
            "North 2 (Deluxe Edition)",
            "North 2 (2019) (Deluxe Edition)",
            "Series 09 (of 12) Notes",
        ] {
            let book = comic_metadata(Path::new(stem), &ComicInfo::default());
            assert_eq!(book.title.as_deref(), Some(stem));
            assert_eq!(book.series_name.as_deref(), Some(stem));
            assert_eq!(book.series_index, None);
        }
    }
}
