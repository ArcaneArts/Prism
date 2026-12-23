//! Highlights / bookmarks / notes (with incremental cross-device sync and Markdown export),
//! bookshelves, reading goals, series progress and reading-session logging.

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use prism_core::PrismError;
use prism_db::repos::profiles::ProfileScope;
use prism_db::repos::{catalog as catalog_repo, playlists as pl_repo, reading as reading_repo};
use prism_protocol::annotations_md::{self, AnnotatedTitle};
use prism_protocol::{
    AnnotationDto, AnnotationKind, AnnotationListResponse, AnnotationLocatorDto,
    BookshelfDetailResponse, BookshelfDto, BookshelfItemRequest, CreateAnnotationRequest,
    GoalMetric, GoalPeriod, PdfRectDto, ReadingGoalDto, RecordReadingSessionRequest,
    SeriesProgressDto, ServerEvent, UpdateAnnotationRequest, UpsertBookshelfRequest,
    UpsertReadingGoalRequest,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::routes::catalog::{enrich_summaries, enrich_summary};
use crate::routes::playlists::{in_order, summaries, Viewer};
use crate::state::WorkerState;

const READABLE_KINDS: [&str; 2] = ["ebook", "unclassified_ebook"];
const TIMED_KINDS: [&str; 7] = [
    "audiobook",
    "podcast_episode",
    "track",
    "unclassified_audio",
    "movie",
    "episode",
    "unclassified_video",
];
const SHELF_KINDS: [&str; 3] = ["ebook", "unclassified_ebook", "audiobook"];
const MAX_NOTE_CHARS: usize = 20_000;
const MAX_SELECTED_CHARS: usize = 10_000;
const MAX_PDF_RECTS: usize = 256;
/// Overlap applied to the incremental-sync cursor so rows committed by transactions that
/// started just before a listing are never skipped (clients merge idempotently by id).
const SYNC_OVERLAP_SECS: i64 = 2;

fn bad(msg: impl Into<String>) -> crate::error::AppError {
    PrismError::BadRequest(msg.into()).into()
}

// ---- Annotations ------------------------------------------------------------------------------

fn annotation_dto(row: &reading_repo::AnnotationRow) -> AnnotationDto {
    let locator = match row.locator_type.as_str() {
        "pdf_page" => AnnotationLocatorDto::PdfPage {
            page_number: row.page_number.unwrap_or(1),
            rects: serde_json::from_value::<Vec<PdfRectDto>>(row.rects.clone()).unwrap_or_default(),
        },
        "audio_time" => AnnotationLocatorDto::AudioTime {
            position_ms: row.position_ms.unwrap_or(0),
            end_position_ms: row.end_position_ms,
        },
        _ => AnnotationLocatorDto::EpubCfi {
            cfi_range: row.cfi_range.clone().unwrap_or_default(),
        },
    };
    AnnotationDto {
        id: row.id,
        item_id: row.item_id,
        kind: AnnotationKind::parse(&row.kind),
        locator,
        chapter_title: row.chapter_title.clone(),
        selected_text: row.selected_text.clone(),
        note_markdown: row.note_markdown.clone(),
        color: row.color.clone(),
        created_at: row.created_at,
        updated_at: row.updated_at,
        deleted_at: row.deleted_at,
    }
}

fn validate_color(color: Option<&str>) -> AppResult<()> {
    if let Some(c) = color {
        if c.len() > 32
            || !c
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '#' || ch == '-')
        {
            return Err(bad("color must be a short name or hex value"));
        }
    }
    Ok(())
}

fn validate_note(note: Option<&str>) -> AppResult<()> {
    if note.is_some_and(|n| n.chars().count() > MAX_NOTE_CHARS) {
        return Err(bad(format!("note exceeds {MAX_NOTE_CHARS} characters")));
    }
    Ok(())
}

/// Structural check of an EPUB CFI: `epubcfi(...)` with a spine step, an indirection and only
/// path/offset/range/assertion characters.
fn validate_cfi(cfi: &str) -> AppResult<()> {
    let inner = cfi
        .strip_prefix("epubcfi(")
        .and_then(|s| s.strip_suffix(')'))
        .ok_or_else(|| bad("cfi_range must look like epubcfi(...)"))?;
    let unbracketed: String = {
        let mut depth = 0i32;
        inner
            .chars()
            .filter(|c| {
                match c {
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    _ => return depth == 0,
                }
                false
            })
            .collect()
    };
    if cfi.len() > 2048
        || !inner.starts_with('/')
        || !unbracketed.contains('!')
        || unbracketed.matches(',').count() > 2
        || !unbracketed
            .chars()
            .all(|c| c.is_ascii_digit() || "/!:,.~@".contains(c))
        || annotations_md::cfi_sort_key(cfi).len() < 2
    {
        return Err(bad("cfi_range is not a valid EPUB CFI"));
    }
    Ok(())
}

fn validate_locator(
    item: &catalog_repo::MediaItemRow,
    locator: &AnnotationLocatorDto,
) -> AppResult<()> {
    match locator {
        AnnotationLocatorDto::EpubCfi { cfi_range } => {
            if !READABLE_KINDS.contains(&item.item_kind.as_str()) {
                return Err(bad("EPUB locators are only valid on books"));
            }
            validate_cfi(cfi_range)
        }
        AnnotationLocatorDto::PdfPage { page_number, rects } => {
            if !READABLE_KINDS.contains(&item.item_kind.as_str()) {
                return Err(bad("PDF locators are only valid on books"));
            }
            if *page_number < 1 {
                return Err(bad("page_number must be >= 1"));
            }
            if rects.len() > MAX_PDF_RECTS {
                return Err(bad("too many rects"));
            }
            let in_unit = |v: f32| (0.0..=1.0).contains(&v);
            if !rects.iter().all(|r| {
                in_unit(r.x)
                    && in_unit(r.y)
                    && r.width > 0.0
                    && r.height > 0.0
                    && r.x + r.width <= 1.001
                    && r.y + r.height <= 1.001
            }) {
                return Err(bad("rects must be normalized 0..1 page coordinates"));
            }
            Ok(())
        }
        AnnotationLocatorDto::AudioTime {
            position_ms,
            end_position_ms,
        } => {
            if !TIMED_KINDS.contains(&item.item_kind.as_str()) {
                return Err(bad("timestamp locators are only valid on audio/video"));
            }
            if *position_ms < 0 || end_position_ms.is_some_and(|e| e < *position_ms) {
                return Err(bad("invalid timestamp range"));
            }
            Ok(())
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SinceQuery {
    pub since: Option<DateTime<Utc>>,
}

pub async fn list_annotations(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
    Query(q): Query<SinceQuery>,
) -> AppResult<Json<AnnotationListResponse>> {
    let viewer = Viewer::load(&state, &auth).await?;
    viewer.item(&state, item_id).await?;
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("clock: {e}")))?;
    let rows =
        reading_repo::list_annotations(state.db.pool(), viewer.scope, item_id, q.since).await?;
    let mut annotations: Vec<AnnotationDto> = rows.iter().map(annotation_dto).collect();
    annotations.sort_by(annotations_md::compare_annotations);
    Ok(Json(AnnotationListResponse {
        annotations,
        server_time: now - Duration::seconds(SYNC_OVERLAP_SECS),
    }))
}

pub async fn create_annotation(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
    Json(req): Json<CreateAnnotationRequest>,
) -> AppResult<(StatusCode, Json<AnnotationDto>)> {
    let viewer = Viewer::load(&state, &auth).await?;
    let item = viewer.item(&state, item_id).await?;
    if req
        .expected_profile_key
        .is_some_and(|key| key != viewer.scope.key())
    {
        return Err(PrismError::Conflict("annotation profile changed".into()).into());
    }
    validate_locator(&item, &req.locator)?;
    validate_color(req.color.as_deref())?;
    validate_note(req.note_markdown.as_deref())?;
    if req
        .selected_text
        .as_ref()
        .is_some_and(|t| t.chars().count() > MAX_SELECTED_CHARS)
    {
        return Err(bad("selected_text is too long"));
    }
    if req
        .chapter_title
        .as_ref()
        .is_some_and(|t| t.chars().count() > 500)
    {
        return Err(bad("chapter_title is too long"));
    }
    let (locator_type, cfi, page, rects, pos, end) = match &req.locator {
        AnnotationLocatorDto::EpubCfi { cfi_range } => {
            ("epub_cfi", Some(cfi_range.as_str()), None, None, None, None)
        }
        AnnotationLocatorDto::PdfPage { page_number, rects } => (
            "pdf_page",
            None,
            Some(*page_number),
            Some(serde_json::to_value(rects).unwrap_or_default()),
            None,
            None,
        ),
        AnnotationLocatorDto::AudioTime {
            position_ms,
            end_position_ms,
        } => (
            "audio_time",
            None,
            None,
            None,
            Some(*position_ms),
            *end_position_ms,
        ),
    };
    let (row, inserted) = reading_repo::create_annotation(
        state.db.pool(),
        viewer.scope,
        item_id,
        &reading_repo::AnnotationInput {
            client_id: req.client_id,
            kind: req.kind.as_str(),
            locator_type,
            cfi_range: cfi,
            page_number: page,
            rects: rects.as_ref(),
            position_ms: pos,
            end_position_ms: end,
            chapter_title: req.chapter_title.as_deref(),
            selected_text: req.selected_text.as_deref(),
            note_markdown: req.note_markdown.as_deref(),
            color: req.color.as_deref(),
        },
    )
    .await?;
    if inserted {
        annotations_changed(&state, viewer.scope, item_id);
    }
    let status = if inserted {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(annotation_dto(&row))))
}

fn annotations_changed(state: &WorkerState, scope: ProfileScope, item_id: Uuid) {
    state.emit_to(
        ServerEvent::AnnotationsChanged {
            user_id: scope.user_id,
            item_id,
        },
        crate::events::Audience::Profile {
            user_id: scope.user_id,
            profile_id: scope.profile_id,
        },
    );
}

async fn annotation_target(
    state: &WorkerState,
    auth: &AuthUser,
    annotation_id: Uuid,
) -> AppResult<(ProfileScope, Uuid)> {
    let viewer = Viewer::load(state, auth).await?;
    let item_id =
        reading_repo::annotation_item(state.db.pool(), viewer.scope, annotation_id).await?;
    viewer.item(state, item_id).await?;
    Ok((viewer.scope, item_id))
}

pub async fn update_annotation(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(annotation_id): Path<Uuid>,
    Json(req): Json<UpdateAnnotationRequest>,
) -> AppResult<Json<AnnotationDto>> {
    validate_color(req.color.as_deref())?;
    validate_note(req.note_markdown.as_deref())?;
    let (scope, item_id) = annotation_target(&state, &auth, annotation_id).await?;
    let row = reading_repo::update_annotation(
        state.db.pool(),
        scope,
        annotation_id,
        req.kind.map(|k| k.as_str()),
        req.note_markdown.as_deref(),
        req.color.as_deref(),
        req.expected_updated_at,
    )
    .await?;
    annotations_changed(&state, scope, item_id);
    Ok(Json(annotation_dto(&row)))
}

#[derive(Debug, Deserialize)]
pub struct DeleteAnnotationQuery {
    pub expected_updated_at: Option<DateTime<Utc>>,
}

pub async fn delete_annotation(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(annotation_id): Path<Uuid>,
    Query(query): Query<DeleteAnnotationQuery>,
) -> AppResult<StatusCode> {
    let (scope, item_id) = annotation_target(&state, &auth, annotation_id).await?;
    reading_repo::delete_annotation(
        state.db.pool(),
        scope,
        annotation_id,
        query.expected_updated_at,
    )
    .await?;
    annotations_changed(&state, scope, item_id);
    Ok(StatusCode::NO_CONTENT)
}

fn markdown_response(filename_stem: &str, body: String) -> Response {
    let slug: String = filename_stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug = if slug.is_empty() {
        "annotations".to_string()
    } else {
        slug
    };
    let mut res = (
        [
            (
                header::CONTENT_TYPE,
                "text/markdown; charset=utf-8".to_string(),
            ),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{slug}-annotations.md\""),
            ),
        ],
        body,
    )
        .into_response();
    res.extensions_mut().insert(crate::dashboard::TrafficTag {
        user_id: None,
        library_id: None,
        kind: "download",
    });
    res
}

pub async fn export_item_annotations(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(item_id): Path<Uuid>,
) -> AppResult<Response> {
    let viewer = Viewer::load(&state, &auth).await?;
    let item = viewer.item(&state, item_id).await?;
    let summary = enrich_summary(&state, viewer.scope, &item).await?;
    let rows = reading_repo::list_annotations(state.db.pool(), viewer.scope, item_id, None).await?;
    let dtos: Vec<AnnotationDto> = rows.iter().map(annotation_dto).collect();
    let md = annotations_md::render_item_markdown(
        &item.title,
        summary.author_or_artist.as_deref(),
        &dtos,
        1,
    );
    Ok(markdown_response(&item.title, md))
}

pub async fn export_all_annotations(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Response> {
    let viewer = Viewer::load(&state, &auth).await?;
    let rows = reading_repo::list_all_annotations(state.db.pool(), viewer.scope).await?;
    // Group (rows arrive grouped by item, most recently annotated first).
    let mut groups: Vec<(Uuid, Vec<AnnotationDto>)> = Vec::new();
    for row in &rows {
        match groups.last_mut() {
            Some((id, list)) if *id == row.item_id => list.push(annotation_dto(row)),
            _ => groups.push((row.item_id, vec![annotation_dto(row)])),
        }
    }
    let ids: Vec<Uuid> = groups.iter().map(|(id, _)| *id).collect();
    let visible = viewer.visible_items(&state, &ids).await?;
    let groups: Vec<_> = groups
        .into_iter()
        .filter(|(id, _)| visible.contains_key(id))
        .collect();
    let items = in_order(groups.iter().map(|(id, _)| *id), &visible);
    let summaries = enrich_summaries(&state, viewer.scope, &items).await?;
    let titled: Vec<(String, Option<String>, Vec<AnnotationDto>)> = groups
        .into_iter()
        .zip(summaries)
        .map(|((_, list), summary)| (summary.title, summary.author_or_artist, list))
        .collect();
    let titles: Vec<AnnotatedTitle<'_>> = titled
        .iter()
        .map(|(t, a, list)| AnnotatedTitle {
            title: t,
            author: a.as_deref(),
            annotations: list,
        })
        .collect();
    Ok(markdown_response(
        "prism-library",
        annotations_md::render_library_markdown(&titles),
    ))
}

// ---- Bookshelves ------------------------------------------------------------------------------

fn shelf_dto(row: &reading_repo::BookshelfRow) -> BookshelfDto {
    BookshelfDto {
        id: row.id,
        name: row.name.clone(),
        description: row.description.clone(),
        item_count: row.item_count,
        updated_at: row.updated_at,
    }
}

async fn own_shelf(
    state: &WorkerState,
    viewer: &Viewer,
    shelf_id: Uuid,
) -> AppResult<reading_repo::BookshelfRow> {
    reading_repo::list_bookshelves(
        state.db.pool(),
        viewer.scope,
        &viewer.libraries,
        &viewer.restrictions,
        Some(shelf_id),
    )
    .await?
    .pop()
    .ok_or_else(|| PrismError::NotFound("bookshelf not found".into()).into())
}

fn validate_shelf_name(name: &str) -> AppResult<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(bad("bookshelf name must be 1-120 characters"));
    }
    Ok(())
}

pub async fn list_bookshelves(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<BookshelfDto>>> {
    let viewer = Viewer::load(&state, &auth).await?;
    let rows = reading_repo::list_bookshelves(
        state.db.pool(),
        viewer.scope,
        &viewer.libraries,
        &viewer.restrictions,
        None,
    )
    .await?;
    Ok(Json(rows.iter().map(shelf_dto).collect()))
}

pub async fn create_bookshelf(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<UpsertBookshelfRequest>,
) -> AppResult<(StatusCode, Json<BookshelfDto>)> {
    validate_shelf_name(&req.name)?;
    let row = reading_repo::create_bookshelf(
        state.db.pool(),
        auth.scope(&state).await?,
        &req.name,
        req.description.as_deref(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(shelf_dto(&row))))
}

pub async fn get_bookshelf(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(shelf_id): Path<Uuid>,
) -> AppResult<Json<BookshelfDetailResponse>> {
    let viewer = Viewer::load(&state, &auth).await?;
    let row = own_shelf(&state, &viewer, shelf_id).await?;
    let ids =
        reading_repo::list_bookshelf_item_ids(state.db.pool(), viewer.scope, shelf_id).await?;
    let items = summaries(&state, &viewer, &ids)
        .await?
        .into_iter()
        .map(|(_, s)| s)
        .collect();
    Ok(Json(BookshelfDetailResponse {
        shelf: shelf_dto(&row),
        items,
    }))
}

pub async fn update_bookshelf(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(shelf_id): Path<Uuid>,
    Json(req): Json<UpsertBookshelfRequest>,
) -> AppResult<Json<BookshelfDto>> {
    validate_shelf_name(&req.name)?;
    let viewer = Viewer::load(&state, &auth).await?;
    reading_repo::rename_bookshelf(
        state.db.pool(),
        viewer.scope,
        shelf_id,
        &req.name,
        req.description.as_deref(),
    )
    .await?;
    let row = own_shelf(&state, &viewer, shelf_id).await?;
    Ok(Json(shelf_dto(&row)))
}

pub async fn delete_bookshelf(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(shelf_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    reading_repo::delete_bookshelf(state.db.pool(), auth.scope(&state).await?, shelf_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn add_bookshelf_item(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(shelf_id): Path<Uuid>,
    Json(req): Json<BookshelfItemRequest>,
) -> AppResult<Json<BookshelfDto>> {
    let viewer = Viewer::load(&state, &auth).await?;
    let item = viewer.item(&state, req.item_id).await?;
    if !SHELF_KINDS.contains(&item.item_kind.as_str()) {
        return Err(bad("only books and audiobooks can be shelved"));
    }
    reading_repo::add_to_bookshelf(state.db.pool(), viewer.scope, shelf_id, req.item_id).await?;
    Ok(Json(shelf_dto(
        &own_shelf(&state, &viewer, shelf_id).await?,
    )))
}

pub async fn remove_bookshelf_item(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((shelf_id, item_id)): Path<(Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    let viewer = Viewer::load(&state, &auth).await?;
    own_shelf(&state, &viewer, shelf_id).await?;
    viewer.item(&state, item_id).await?;
    reading_repo::remove_from_bookshelf(state.db.pool(), viewer.scope, shelf_id, item_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Goals, series & reading sessions ---------------------------------------------------------

fn metric_str(m: GoalMetric) -> &'static str {
    match m {
        GoalMetric::Books => "books",
        GoalMetric::Pages => "pages",
        GoalMetric::Minutes => "minutes",
    }
}

fn period_str(p: GoalPeriod) -> &'static str {
    match p {
        GoalPeriod::Day => "day",
        GoalPeriod::Week => "week",
        GoalPeriod::Month => "month",
        GoalPeriod::Year => "year",
    }
}

fn parse_metric(s: &str) -> GoalMetric {
    match s {
        "pages" => GoalMetric::Pages,
        "minutes" => GoalMetric::Minutes,
        _ => GoalMetric::Books,
    }
}

fn parse_period(s: &str) -> GoalPeriod {
    match s {
        "day" => GoalPeriod::Day,
        "week" => GoalPeriod::Week,
        "month" => GoalPeriod::Month,
        _ => GoalPeriod::Year,
    }
}

async fn goal_dto(
    state: &WorkerState,
    viewer: &Viewer,
    row: &reading_repo::ReadingGoalRow,
) -> AppResult<ReadingGoalDto> {
    let (current, period_start) =
        reading_repo::goal_progress(state.db.pool(), viewer.history(), &row.metric, &row.period)
            .await?;
    Ok(ReadingGoalDto {
        id: row.id,
        metric: parse_metric(&row.metric),
        period: parse_period(&row.period),
        target: row.target,
        current,
        period_start,
    })
}

pub async fn list_goals(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<ReadingGoalDto>>> {
    let viewer = Viewer::load(&state, &auth).await?;
    let rows = reading_repo::list_goals(state.db.pool(), viewer.user_id).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.push(goal_dto(&state, &viewer, row).await?);
    }
    Ok(Json(out))
}

pub async fn upsert_goal(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<UpsertReadingGoalRequest>,
) -> AppResult<Json<ReadingGoalDto>> {
    if !(1..=1_000_000).contains(&req.target) {
        return Err(bad("target must be between 1 and 1000000"));
    }
    let viewer = Viewer::load(&state, &auth).await?;
    let row = reading_repo::upsert_goal(
        state.db.pool(),
        viewer.user_id,
        metric_str(req.metric),
        period_str(req.period),
        req.target,
    )
    .await?;
    Ok(Json(goal_dto(&state, &viewer, &row).await?))
}

pub async fn delete_goal(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(goal_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    reading_repo::delete_goal(state.db.pool(), auth.user.id, goal_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn series_progress(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<SeriesProgressDto>>> {
    let viewer = Viewer::load(&state, &auth).await?;
    let rows = reading_repo::series_progress(
        state.db.pool(),
        viewer.scope,
        &viewer.libraries,
        &viewer.restrictions,
    )
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| SeriesProgressDto {
                series_name: r.series_name,
                kind: r.kind,
                total_items: r.total_items,
                completed_items: r.completed_items,
                in_progress_items: r.in_progress_items,
                next_item_id: r.next_item_id,
                next_item_title: r.next_item_title,
                next_series_index: r.next_series_index,
            })
            .collect(),
    ))
}

/// Readers report time spent and pages turned periodically; consecutive reports merge into one
/// reading session in play history, which drives reading goals and stats.
pub async fn record_reading_session(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<RecordReadingSessionRequest>,
) -> AppResult<StatusCode> {
    let viewer = Viewer::load(&state, &auth).await?;
    let item = viewer.item(&state, req.item_id).await?;
    if !SHELF_KINDS.contains(&item.item_kind.as_str()) {
        return Err(bad(
            "reading sessions are only recorded for books and audiobooks",
        ));
    }
    // One report covers at most 15 minutes / 500 pages of reading.
    if !(0..=15 * 60_000).contains(&req.played_ms) || !(0..=500).contains(&req.pages_read) {
        return Err(bad(
            "played_ms must be 0..=900000 and pages_read 0..=500 per report",
        ));
    }
    pl_repo::accumulate_play(
        state.db.pool(),
        viewer.user_id,
        viewer.scope.profile_id,
        item.id,
        &item.item_kind,
        "reader",
        req.played_ms,
        req.pages_read,
        req.completed,
        600,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
