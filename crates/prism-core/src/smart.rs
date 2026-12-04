//! Smart Playlist rule model. Rules are stored as JSONB on `playlists.smart_rules` and compiled to
//! parameterized PostgreSQL by `prism_db::repos::smart` (evaluated server-side, never in clients).

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{PrismError, Result};

/// Maximum nesting depth of AND/OR groups and maximum rules per playlist (abuse guard for the
/// generated SQL; real-world smart playlists use a handful of rules).
pub const MAX_SMART_DEPTH: usize = 4;
pub const MAX_SMART_RULES: usize = 64;
pub const MAX_SMART_LIMIT: u32 = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartField {
    Title,
    Genre,
    Artist,
    Album,
    Year,
    /// Days since the item was added to the library.
    AddedDaysAgo,
    /// Days since the user last played the item (never played = no match for numeric comparisons).
    LastPlayedDaysAgo,
    PlayCount,
    /// The current user's 0–5 star rating.
    Rating,
    Favorite,
    DurationMs,
    /// `item_kind` (track, audiobook, podcast_episode, ...).
    Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartOperator {
    Is,
    IsNot,
    Contains,
    NotContains,
    StartsWith,
    Gt,
    Gte,
    Lt,
    Lte,
    Between,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SmartRange {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum SmartValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Range(SmartRange),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SmartRule {
    pub field: SmartField,
    pub operator: SmartOperator,
    pub value: SmartValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum SmartMatch {
    #[default]
    All,
    Any,
}

/// An AND (`all`) / OR (`any`) group of rules and nested groups.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, Default)]
pub struct SmartRuleGroup {
    #[serde(default)]
    pub match_mode: SmartMatch,
    #[serde(default)]
    pub rules: Vec<SmartRule>,
    #[serde(default)]
    #[schema(no_recursion)]
    pub groups: Vec<SmartRuleGroup>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum SmartSort {
    #[default]
    TitleAsc,
    ArtistAsc,
    YearDesc,
    YearAsc,
    AddedDesc,
    PlayCountDesc,
    LastPlayedDesc,
    RatingDesc,
    DurationAsc,
    Random,
}

impl SmartSort {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TitleAsc => "title_asc",
            Self::ArtistAsc => "artist_asc",
            Self::YearDesc => "year_desc",
            Self::YearAsc => "year_asc",
            Self::AddedDesc => "added_desc",
            Self::PlayCountDesc => "play_count_desc",
            Self::LastPlayedDesc => "last_played_desc",
            Self::RatingDesc => "rating_desc",
            Self::DurationAsc => "duration_asc",
            Self::Random => "random",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "title_asc" => Self::TitleAsc,
            "artist_asc" => Self::ArtistAsc,
            "year_desc" => Self::YearDesc,
            "year_asc" => Self::YearAsc,
            "added_desc" => Self::AddedDesc,
            "play_count_desc" => Self::PlayCountDesc,
            "last_played_desc" => Self::LastPlayedDesc,
            "rating_desc" => Self::RatingDesc,
            "duration_asc" => Self::DurationAsc,
            "random" => Self::Random,
            _ => return None,
        })
    }
}

impl SmartField {
    pub fn is_text(&self) -> bool {
        matches!(
            self,
            Self::Title | Self::Genre | Self::Artist | Self::Album | Self::Kind
        )
    }

    pub fn is_bool(&self) -> bool {
        matches!(self, Self::Favorite)
    }

    pub fn is_numeric(&self) -> bool {
        !self.is_text() && !self.is_bool()
    }
}

impl SmartRule {
    /// Checks the operator/value combination is meaningful for the field.
    pub fn validate(&self) -> Result<()> {
        use SmartOperator::*;
        let bad = |msg: &str| {
            Err(PrismError::BadRequest(format!(
                "smart rule {:?}: {msg}",
                self.field
            )))
        };
        if self.field.is_bool() {
            return match (&self.operator, &self.value) {
                (Is | IsNot, SmartValue::Bool(_)) => Ok(()),
                _ => bad("boolean fields support is/is_not with a true/false value"),
            };
        }
        if self.field.is_text() {
            return match (&self.operator, &self.value) {
                (Is | IsNot | Contains | NotContains | StartsWith, SmartValue::Text(t)) if !t.trim().is_empty() => Ok(()),
                (Is | IsNot | Contains | NotContains | StartsWith, SmartValue::Text(_)) => bad("text value must not be empty"),
                _ => bad("text fields support is/is_not/contains/not_contains/starts_with with a text value"),
            };
        }
        match (&self.operator, &self.value) {
            (Between, SmartValue::Range(r)) if r.min.is_finite() && r.max.is_finite() && r.min <= r.max => Ok(()),
            (Between, _) => bad("between needs a {min, max} range with min <= max"),
            (Is | IsNot | Gt | Gte | Lt | Lte, SmartValue::Number(n)) if n.is_finite() => Ok(()),
            _ => bad("numeric fields support is/is_not/gt/gte/lt/lte with a number, or between with a range"),
        }
    }
}

impl SmartRuleGroup {
    pub fn rule_count(&self) -> usize {
        self.rules.len() + self.groups.iter().map(|g| g.rule_count()).sum::<usize>()
    }

    fn depth(&self) -> usize {
        1 + self.groups.iter().map(|g| g.depth()).max().unwrap_or(0)
    }

    pub fn validate(&self) -> Result<()> {
        if self.depth() > MAX_SMART_DEPTH {
            return Err(PrismError::BadRequest(format!(
                "smart playlist groups may nest at most {MAX_SMART_DEPTH} levels"
            )));
        }
        if self.rule_count() > MAX_SMART_RULES {
            return Err(PrismError::BadRequest(format!(
                "smart playlists may contain at most {MAX_SMART_RULES} rules"
            )));
        }
        self.validate_inner()
    }

    fn validate_inner(&self) -> Result<()> {
        for rule in &self.rules {
            rule.validate()?;
        }
        for group in &self.groups {
            group.validate_inner()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trip_and_validation() {
        let json = serde_json::json!({
            "match_mode": "any",
            "rules": [
                {"field": "genre", "operator": "is", "value": "Jazz"},
                {"field": "year", "operator": "between", "value": {"min": 1960, "max": 1969}},
                {"field": "favorite", "operator": "is", "value": true}
            ],
            "groups": [{"match_mode": "all", "rules": [{"field": "play_count", "operator": "gte", "value": 3}]}]
        });
        let group: SmartRuleGroup = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(group.match_mode, SmartMatch::Any);
        assert_eq!(group.rule_count(), 4);
        assert!(matches!(group.rules[1].value, SmartValue::Range(_)));
        group.validate().unwrap();
        let reparsed: SmartRuleGroup =
            serde_json::from_value(serde_json::to_value(&group).unwrap()).unwrap();
        assert_eq!(reparsed, group);
    }

    #[test]
    fn rejects_mismatched_values() {
        let rule = SmartRule {
            field: SmartField::Year,
            operator: SmartOperator::Contains,
            value: SmartValue::Text("19".into()),
        };
        assert!(rule.validate().is_err());
        let rule = SmartRule {
            field: SmartField::Genre,
            operator: SmartOperator::Gt,
            value: SmartValue::Number(1.0),
        };
        assert!(rule.validate().is_err());
        let rule = SmartRule {
            field: SmartField::DurationMs,
            operator: SmartOperator::Between,
            value: SmartValue::Range(SmartRange {
                min: 10.0,
                max: 1.0,
            }),
        };
        assert!(rule.validate().is_err());
        let mut deep = SmartRuleGroup::default();
        for _ in 0..MAX_SMART_DEPTH {
            deep = SmartRuleGroup {
                groups: vec![deep],
                ..Default::default()
            };
        }
        assert!(deep.validate().is_err());
    }
}
