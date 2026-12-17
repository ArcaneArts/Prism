//! Smart Playlist evaluation: compiles a [`SmartRuleGroup`] into a parameterized PostgreSQL query
//! over the caller's accessible libraries and runs it server-side. User values are only ever
//! bound as parameters; field names / operators come from closed enums.
//!
//! Base set: Listen-tab playable items (`track`, `audiobook`, `podcast_episode`). When no rule
//! mentions `kind`, the playlist is implicitly restricted to music tracks.

use prism_core::smart::{
    SmartField, SmartMatch, SmartOperator, SmartRule, SmartRuleGroup, SmartSort, SmartValue,
    MAX_SMART_LIMIT,
};
use prism_core::Result;
use sqlx::PgPool;
use uuid::Uuid;

use super::db_err;
use super::profiles::{ContentRestrictions, ProfileScope};

/// Parameters `$1..$5` are reserved: user id, library ids, max rating rank (nullable), allow
/// unrated, and the profile key ratings are read from.
const FIRST_RULE_PARAM: usize = 6;

#[derive(Debug, Clone, PartialEq)]
pub enum SmartBind {
    Text(String),
    Number(f64),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledSmart {
    pub where_sql: String,
    pub order_sql: &'static str,
    pub binds: Vec<SmartBind>,
}

const ARTIST_EXPR: &str = "COALESCE(NULLIF(mt.artist_name, ''), NULLIF(mt.album_artist, ''), NULLIF(ab.author, ''), NULLIF(pe.show_name, ''), '')";

fn field_expr(field: SmartField) -> &'static str {
    match field {
        SmartField::Title => "mi.title",
        SmartField::Artist => ARTIST_EXPR,
        SmartField::Album => "COALESCE(mt.album_name, p.title, '')",
        SmartField::Year => "COALESCE(mi.year, p.year)",
        SmartField::AddedDaysAgo => "(EXTRACT(EPOCH FROM (NOW() - mi.added_at)) / 86400.0)",
        SmartField::LastPlayedDaysAgo => "(EXTRACT(EPOCH FROM (NOW() - ph.last_played)) / 86400.0)",
        SmartField::PlayCount => "COALESCE(ph.plays, 0)",
        SmartField::Rating => "COALESCE(r.rating, 0)",
        SmartField::Favorite => "COALESCE(r.favorite, FALSE)",
        SmartField::DurationMs => "COALESCE(mi.duration_ms, 0)",
        SmartField::Kind => "mi.item_kind",
        // Genre is matched through media_tags on the item or its parent (album / show).
        SmartField::Genre => "g.name",
    }
}

fn sort_sql(sort: SmartSort) -> &'static str {
    match sort {
        SmartSort::TitleAsc => "lower(mi.sort_title) ASC, mi.id",
        SmartSort::ArtistAsc => "lower(COALESCE(NULLIF(mt.artist_name, ''), NULLIF(mt.album_artist, ''), NULLIF(ab.author, ''), NULLIF(pe.show_name, ''), '')) ASC, lower(COALESCE(mt.album_name, '')), mt.disc_number NULLS LAST, mt.track_number NULLS LAST, lower(mi.sort_title), mi.id",
        SmartSort::YearDesc => "COALESCE(mi.year, p.year) DESC NULLS LAST, lower(mi.sort_title), mi.id",
        SmartSort::YearAsc => "COALESCE(mi.year, p.year) ASC NULLS LAST, lower(mi.sort_title), mi.id",
        SmartSort::AddedDesc => "mi.added_at DESC, mi.id",
        SmartSort::PlayCountDesc => "COALESCE(ph.plays, 0) DESC, lower(mi.sort_title), mi.id",
        SmartSort::LastPlayedDesc => "ph.last_played DESC NULLS LAST, lower(mi.sort_title), mi.id",
        SmartSort::RatingDesc => "COALESCE(r.rating, 0) DESC, lower(mi.sort_title), mi.id",
        SmartSort::DurationAsc => "COALESCE(mi.duration_ms, 0) ASC, lower(mi.sort_title), mi.id",
        SmartSort::Random => "random()",
    }
}

struct Compiler {
    binds: Vec<SmartBind>,
}

impl Compiler {
    fn param(&mut self, b: SmartBind) -> String {
        self.binds.push(b);
        let n = FIRST_RULE_PARAM + self.binds.len() - 1;
        match self.binds.last() {
            Some(SmartBind::Number(_)) => format!("${n}::float8"),
            Some(SmartBind::Bool(_)) => format!("${n}::boolean"),
            _ => format!("${n}::text"),
        }
    }

    fn text_cmp(&mut self, expr: &str, op: SmartOperator, value: &str) -> (String, bool) {
        let p = self.param(SmartBind::Text(value.trim().to_string()));
        // (positive predicate, negate?)
        match op {
            SmartOperator::Is => (format!("lower({expr}) = lower({p})"), false),
            SmartOperator::IsNot => (format!("lower({expr}) = lower({p})"), true),
            SmartOperator::Contains => (format!("strpos(lower({expr}), lower({p})) > 0"), false),
            SmartOperator::NotContains => (format!("strpos(lower({expr}), lower({p})) > 0"), true),
            _ => (format!("starts_with(lower({expr}), lower({p}))"), false),
        }
    }

    fn rule(&mut self, rule: &SmartRule) -> String {
        let field = rule.field;
        if field == SmartField::Genre {
            let SmartValue::Text(t) = &rule.value else {
                return "FALSE".into();
            };
            let (pred, negate) = self.text_cmp("g.name", rule.operator, t);
            let exists = format!(
                "EXISTS (SELECT 1 FROM media_tags tg JOIN genres g ON g.id = tg.genre_id \
                 WHERE (tg.item_id = mi.id OR tg.item_id = mi.parent_id) AND {pred})"
            );
            return if negate {
                format!("NOT {exists}")
            } else {
                exists
            };
        }
        let expr = field_expr(field);
        match &rule.value {
            SmartValue::Text(t) => {
                let (pred, negate) = self.text_cmp(expr, rule.operator, t);
                if negate {
                    format!("NOT ({pred})")
                } else {
                    pred
                }
            }
            SmartValue::Bool(b) => {
                let p = self.param(SmartBind::Bool(*b));
                match rule.operator {
                    SmartOperator::IsNot => format!("{expr} <> {p}"),
                    _ => format!("{expr} = {p}"),
                }
            }
            SmartValue::Number(n) => {
                let p = self.param(SmartBind::Number(*n));
                let op = match rule.operator {
                    SmartOperator::Is => "=",
                    SmartOperator::IsNot => "<>",
                    SmartOperator::Gt => ">",
                    SmartOperator::Gte => ">=",
                    SmartOperator::Lt => "<",
                    _ => "<=",
                };
                format!("{expr}::float8 {op} {p}")
            }
            SmartValue::Range(r) => {
                let a = self.param(SmartBind::Number(r.min));
                let b = self.param(SmartBind::Number(r.max));
                format!("{expr}::float8 BETWEEN {a} AND {b}")
            }
        }
    }

    fn group(&mut self, group: &SmartRuleGroup) -> String {
        let mut parts: Vec<String> = group.rules.iter().map(|r| self.rule(r)).collect();
        parts.extend(group.groups.iter().map(|g| self.group(g)));
        if parts.is_empty() {
            return "TRUE".into();
        }
        let joiner = match group.match_mode {
            SmartMatch::All => " AND ",
            SmartMatch::Any => " OR ",
        };
        format!("({})", parts.join(joiner))
    }
}

fn mentions_kind(group: &SmartRuleGroup) -> bool {
    group.rules.iter().any(|r| r.field == SmartField::Kind)
        || group.groups.iter().any(mentions_kind)
}

/// Validates and compiles rules into a WHERE fragment + ORDER BY with bound values.
pub fn compile(rules: &SmartRuleGroup, sort: SmartSort) -> Result<CompiledSmart> {
    rules.validate()?;
    let mut c = Compiler { binds: Vec::new() };
    let mut where_sql = c.group(rules);
    if !mentions_kind(rules) {
        where_sql = format!("mi.item_kind = 'track' AND {where_sql}");
    }
    Ok(CompiledSmart {
        where_sql,
        order_sql: sort_sql(sort),
        binds: c.binds,
    })
}

/// Full SQL text for a compiled playlist (exposed for tests / EXPLAIN).
pub fn build_sql(compiled: &CompiledSmart) -> String {
    format!(
        "SELECT mi.id
         FROM media_items mi
         LEFT JOIN media_items p ON p.id = mi.parent_id
         LEFT JOIN music_track_details mt ON mt.item_id = mi.id
         LEFT JOIN audiobook_details ab ON ab.item_id = mi.id
         LEFT JOIN podcast_episode_details pe ON pe.item_id = mi.id
         LEFT JOIN user_item_ratings r ON r.profile_key = $5 AND r.item_id = mi.id
         LEFT JOIN LATERAL (
             SELECT COUNT(*)::BIGINT AS plays, MAX(h.ended_at) AS last_played
             FROM play_history h WHERE h.user_id = $1 AND h.item_id = mi.id
         ) ph ON TRUE
         LEFT JOIN media_item_effective_ratings er ON er.item_id = mi.id
         WHERE mi.library_id = ANY($2)
           AND mi.item_kind IN ('track', 'audiobook', 'podcast_episode')
           AND ($3::int IS NULL OR CASE WHEN prism_rating_rank(er.effective_rating) >= 1000 THEN $4::boolean
                                        ELSE prism_rating_rank(er.effective_rating) <= $3::int END)
           AND {unique_track}
           AND {where_sql}
         ORDER BY {order_sql}
         LIMIT $LIMIT",
        where_sql = compiled.where_sql,
        order_sql = compiled.order_sql,
        unique_track = super::profiles::not_duplicate_track("mi.id"),
    )
}

/// Evaluates a smart playlist for a profile over `library_ids`, returning ordered item ids. Ratings
/// are the profile's own; play counts are the account's.
pub async fn evaluate(
    pool: &PgPool,
    scope: ProfileScope,
    library_ids: &[Uuid],
    restrictions: &ContentRestrictions,
    rules: &SmartRuleGroup,
    sort: SmartSort,
    limit: Option<u32>,
) -> Result<Vec<Uuid>> {
    if library_ids.is_empty() {
        return Ok(Vec::new());
    }
    let compiled = compile(rules, sort)?;
    let limit = limit.unwrap_or(MAX_SMART_LIMIT).clamp(1, MAX_SMART_LIMIT) as i64;
    let limit_param = FIRST_RULE_PARAM + compiled.binds.len();
    let sql = build_sql(&compiled).replace("$LIMIT", &format!("${limit_param}"));
    let mut q = sqlx::query_scalar::<_, Uuid>(&sql)
        .bind(scope.user_id)
        .bind(library_ids)
        .bind(restrictions.max_rank())
        .bind(restrictions.allow_unrated)
        .bind(scope.key());
    for b in &compiled.binds {
        q = match b {
            SmartBind::Text(s) => q.bind(s.clone()),
            SmartBind::Number(n) => q.bind(*n),
            SmartBind::Bool(v) => q.bind(*v),
        };
    }
    q.bind(limit)
        .fetch_all(pool)
        .await
        .map_err(db_err("evaluate_smart_playlist"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::smart::SmartRange;

    fn rule(field: SmartField, operator: SmartOperator, value: SmartValue) -> SmartRule {
        SmartRule {
            field,
            operator,
            value,
        }
    }

    #[test]
    fn compiles_nested_groups_with_bound_values_only() {
        let g = SmartRuleGroup {
            match_mode: SmartMatch::All,
            rules: vec![
                rule(
                    SmartField::Genre,
                    SmartOperator::Is,
                    SmartValue::Text("Jazz'; DROP TABLE users;--".into()),
                ),
                rule(
                    SmartField::Year,
                    SmartOperator::Between,
                    SmartValue::Range(SmartRange {
                        min: 1960.0,
                        max: 1969.0,
                    }),
                ),
            ],
            groups: vec![SmartRuleGroup {
                match_mode: SmartMatch::Any,
                rules: vec![
                    rule(
                        SmartField::Favorite,
                        SmartOperator::Is,
                        SmartValue::Bool(true),
                    ),
                    rule(
                        SmartField::PlayCount,
                        SmartOperator::Gte,
                        SmartValue::Number(3.0),
                    ),
                ],
                groups: vec![],
            }],
        };
        let c = compile(&g, SmartSort::YearDesc).unwrap();
        assert!(
            !c.where_sql.contains("DROP"),
            "values must never be inlined: {}",
            c.where_sql
        );
        assert!(c.where_sql.starts_with("mi.item_kind = 'track' AND ("));
        assert!(c.where_sql.contains(" OR "));
        assert_eq!(c.binds.len(), 5);
        assert!(c.where_sql.contains("$6::text") && c.where_sql.contains("$10::float8"));
        let sql = build_sql(&c);
        assert!(sql.contains("ORDER BY COALESCE(mi.year, p.year) DESC"));
    }

    #[test]
    fn kind_rule_lifts_the_implicit_track_filter_and_rejects_invalid_rules() {
        let g = SmartRuleGroup {
            rules: vec![rule(
                SmartField::Kind,
                SmartOperator::Is,
                SmartValue::Text("audiobook".into()),
            )],
            ..Default::default()
        };
        let c = compile(&g, SmartSort::TitleAsc).unwrap();
        assert!(!c.where_sql.contains("mi.item_kind = 'track'"));
        let bad = SmartRuleGroup {
            rules: vec![rule(
                SmartField::Year,
                SmartOperator::Contains,
                SmartValue::Text("19".into()),
            )],
            ..Default::default()
        };
        assert!(compile(&bad, SmartSort::TitleAsc).is_err());
    }
}
