//! What the admin dashboard watches: bytes served and streams playing.
//!
//! **Traffic.** Media handlers tag their responses with a [`TrafficTag`] (who asked, which
//! library, what kind). The [`count_traffic`] layer wraps tagged bodies so every byte that
//! actually goes out is counted, in memory, under the current hour. [`TrafficMeter::flush`] adds
//! the counts to `traffic_hourly` every half minute (and before the dashboard reads them), and
//! drops hours older than 90 days. Requests the relay tunnel forwards carry [`ViaRelay`], which
//! only the tunnel sets, so a client can't claim either way.
//!
//! **Live playback.** Opening a playback session records how it's delivered (direct, from S3, or
//! a transcode with its target bitrate), and each progress heartbeat records which device sent
//! it. Together with `playback_progress` and the transcoder's live sessions, that's "now playing".

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use chrono::{DateTime, DurationRound, TimeDelta, Utc};
use futures::StreamExt;
use prism_core::{PrismError, Result};
use sqlx::PgPool;
use uuid::Uuid;

use crate::state::WorkerState;

mod players;
pub(crate) use players::{PlayerPresence, QueueOffer, SenderCheck};

/// Set on requests the relay tunnel forwards.
#[derive(Debug, Clone, Copy)]
pub struct ViaRelay;

/// Marks a response whose bytes count as traffic.
#[derive(Debug, Clone, Copy)]
pub struct TrafficTag {
    pub user_id: Option<Uuid>,
    pub library_id: Option<Uuid>,
    /// `stream`, `transcode`, `artwork` or `download`.
    pub kind: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TrafficKey {
    bucket: DateTime<Utc>,
    user_id: Uuid,
    library_id: Uuid,
    kind: &'static str,
    via_relay: bool,
}

/// A player that has buffered its film saves its position but asks for nothing for a while.
const IN_USE_FOR: Duration = Duration::from_secs(5 * 60);
/// Hourly buckets are kept this long.
const RETENTION_DAYS: i64 = 90;
/// Bytes a body counts before it reports them, so long streams show up while they play.
const REPORT_EVERY: u64 = 4 * 1024 * 1024;

/// Bytes served, counted in memory until the next flush.
#[derive(Default)]
pub struct TrafficMeter {
    pending: Mutex<HashMap<TrafficKey, (i64, i64)>>,
    /// Prometheus gets the same bytes as they're counted.
    metrics: Option<Arc<crate::metrics::Metrics>>,
    media_served: Mutex<Option<Instant>>,
}

fn hour_of(t: DateTime<Utc>) -> DateTime<Utc> {
    t.duration_trunc(TimeDelta::hours(1)).unwrap_or(t)
}

impl TrafficMeter {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn with_metrics(metrics: Arc<crate::metrics::Metrics>) -> Arc<Self> {
        Arc::new(Self {
            metrics: Some(metrics),
            ..Self::default()
        })
    }

    fn add(&self, tag: &TrafficTag, via_relay: bool, bytes: u64, requests: i64) {
        if bytes == 0 && requests == 0 {
            return;
        }
        if let Some(m) = &self.metrics {
            m.record_bytes(tag.kind, via_relay, bytes);
        }
        if bytes > 0 && tag.kind != "artwork" {
            *self.media_served.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
        let key = TrafficKey {
            bucket: hour_of(Utc::now()),
            user_id: tag.user_id.unwrap_or(Uuid::nil()),
            library_id: tag.library_id.unwrap_or(Uuid::nil()),
            kind: tag.kind,
            via_relay,
        };
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let e = pending.entry(key).or_insert((0, 0));
        e.0 += bytes as i64;
        e.1 += requests;
    }

    /// Adds what's been counted to `traffic_hourly` and drops hours past retention.
    pub async fn flush(&self, pool: &PgPool) -> Result<()> {
        let drained: Vec<(TrafficKey, (i64, i64))> = {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            pending.drain().collect()
        };
        if !drained.is_empty() {
            let mut buckets = Vec::with_capacity(drained.len());
            let (mut users, mut libs, mut kinds, mut relays, mut bytes, mut reqs) =
                (vec![], vec![], vec![], vec![], vec![], vec![]);
            for (k, (b, r)) in &drained {
                buckets.push(k.bucket);
                users.push(k.user_id);
                libs.push(k.library_id);
                kinds.push(k.kind.to_string());
                relays.push(k.via_relay);
                bytes.push(*b);
                reqs.push(*r);
            }
            let res = sqlx::query(
                "INSERT INTO traffic_hourly (bucket, user_id, library_id, kind, via_relay, bytes, requests)
                 SELECT * FROM UNNEST($1::timestamptz[], $2::uuid[], $3::uuid[], $4::text[], $5::bool[], $6::bigint[], $7::bigint[])
                 ON CONFLICT (bucket, user_id, library_id, kind, via_relay) DO UPDATE
                 SET bytes = traffic_hourly.bytes + EXCLUDED.bytes,
                     requests = traffic_hourly.requests + EXCLUDED.requests",
            )
            .bind(&buckets)
            .bind(&users)
            .bind(&libs)
            .bind(&kinds)
            .bind(&relays)
            .bind(&bytes)
            .bind(&reqs)
            .execute(pool)
            .await;
            if let Err(e) = res {
                // Keep the counts for the next try rather than losing them.
                let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                for (k, (b, r)) in drained {
                    let e = pending.entry(k).or_insert((0, 0));
                    e.0 += b;
                    e.1 += r;
                }
                return Err(PrismError::Database(format!("flush traffic: {e}")));
            }
        }
        sqlx::query("DELETE FROM traffic_hourly WHERE bucket < NOW() - make_interval(days => $1)")
            .bind(RETENTION_DAYS as i32)
            .execute(pool)
            .await
            .map_err(|e| PrismError::Database(format!("trim traffic: {e}")))?;
        Ok(())
    }

    /// Flushes every half minute until the worker stops.
    pub fn spawn_flusher(self: &Arc<Self>, pool: PgPool) -> tokio::task::JoinHandle<()> {
        let meter = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(30));
            tick.tick().await;
            loop {
                tick.tick().await;
                if let Err(e) = meter.flush(&pool).await {
                    tracing::warn!("traffic flush failed: {e}");
                }
            }
        })
    }
}

/// Counts a body's bytes as it goes out, reporting every few MB and when it ends (or the client
/// goes away).
struct BodyCounter {
    meter: Arc<TrafficMeter>,
    tag: TrafficTag,
    via_relay: bool,
    unreported: AtomicU64,
}

impl BodyCounter {
    fn count(&self, n: u64) {
        let total = self.unreported.fetch_add(n, Ordering::Relaxed) + n;
        if total >= REPORT_EVERY {
            let taken = self.unreported.swap(0, Ordering::Relaxed);
            self.meter.add(&self.tag, self.via_relay, taken, 0);
        }
    }
}

impl Drop for BodyCounter {
    fn drop(&mut self) {
        let rest = self.unreported.swap(0, Ordering::Relaxed);
        self.meter.add(&self.tag, self.via_relay, rest, 1);
    }
}

/// Middleware: wraps the body of every response a handler tagged with [`TrafficTag`].
pub async fn count_traffic(State(state): State<WorkerState>, req: Request, next: Next) -> Response {
    let via_relay = req.extensions().get::<ViaRelay>().is_some();
    let res = next.run(req).await;
    let Some(tag) = res.extensions().get::<TrafficTag>().copied() else {
        return res;
    };
    let counter = Arc::new(BodyCounter {
        meter: state.traffic.clone(),
        tag,
        via_relay,
        unreported: AtomicU64::new(0),
    });
    let (parts, body) = res.into_parts();
    let stream = body.into_data_stream().map(move |chunk| {
        if let Ok(bytes) = &chunk {
            counter.count(bytes.len() as u64);
        }
        chunk
    });
    Response::from_parts(parts, Body::from_stream(stream))
}

// ---- Live playback ---------------------------------------------------------------------------

/// A playback session as opened.
#[derive(Debug, Clone)]
pub struct OpenedPlayback {
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub profile_id: Option<Uuid>,
    /// The sign-in that opened it (for the device).
    pub auth_session_id: Uuid,
    pub(crate) player: Option<PlayerPresence>,
    pub(crate) native_link_hash: Option<Vec<u8>>,
    pub(crate) subtitle_link_hash: Option<Vec<u8>>,
    pub item_id: Uuid,
    pub library_id: Uuid,
    /// The file the session streams, for renewing its link.
    pub media_file_id: Uuid,
    pub delivery: &'static str,
    pub decision_reason: String,
    pub transcode_mode: Option<&'static str>,
    pub(crate) transcode_status: Option<prism_transcode::session::TranscodeStatus>,
    pub bitrate_bps: Option<i64>,
    pub via_relay: bool,
    pub opened_at: DateTime<Utc>,
    pub renewed_at: Option<DateTime<Utc>>,
}

impl OpenedPlayback {
    pub(crate) fn failure(&self) -> Option<(&str, Duration)> {
        self.transcode_status.as_ref()?.failure()
    }

    fn last_used(&self) -> DateTime<Utc> {
        self.renewed_at
            .map_or(self.opened_at, |r| r.max(self.opened_at))
    }
}

/// The latest heartbeat for a user's title.
#[derive(Debug, Clone, Copy)]
pub struct Heartbeat {
    pub auth_session_id: Uuid,
    pub via_relay: bool,
    pub at: DateTime<Utc>,
}

/// Sessions are forgotten this long after they were opened or last renewed.
pub(crate) const FORGET_AFTER_HOURS: i64 = 12;

#[derive(Clone, Copy)]
pub(crate) struct ConversionReceipt {
    pub session_id: Uuid,
    pub requested_start_ms: Option<i64>,
    pub stream_start_ms: i64,
}

struct ConversionAttempt {
    created: Instant,
    receipt: Arc<tokio::sync::Mutex<Option<ConversionReceipt>>>,
}

pub(crate) struct RelayPlaybackGrant {
    pub session_id: Uuid,
    pub sign_in: Uuid,
    pub file: Option<Vec<u8>>,
    pub hls: Option<Vec<u8>>,
    pub subtitles: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct LivePlayback {
    opened: Mutex<HashMap<Uuid, OpenedPlayback>>,
    attempts: Mutex<HashMap<(Uuid, Uuid), ConversionAttempt>>,
    heartbeats: Mutex<HashMap<(Uuid, Uuid), Heartbeat>>,
}

impl LivePlayback {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn opened(&self, p: OpenedPlayback) {
        let mut opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        let cutoff = Utc::now() - TimeDelta::hours(FORGET_AFTER_HOURS);
        opened.retain(|_, o| o.last_used() > cutoff);
        opened.insert(p.session_id, p);
    }

    pub(crate) async fn conversion_attempt(
        &self,
        sign_in: Uuid,
        request: Uuid,
    ) -> tokio::sync::OwnedMutexGuard<Option<ConversionReceipt>> {
        let receipt = {
            let mut attempts = self.attempts.lock().unwrap_or_else(|err| err.into_inner());
            attempts.retain(|_, attempt| {
                attempt.created.elapsed() < Duration::from_secs(60)
                    || Arc::strong_count(&attempt.receipt) > 1
            });
            attempts
                .entry((sign_in, request))
                .or_insert_with(|| ConversionAttempt {
                    created: Instant::now(),
                    receipt: Arc::default(),
                })
                .receipt
                .clone()
        };
        receipt.lock_owned().await
    }

    pub(crate) fn move_conversion_to_relay(&self, retry: OpenedPlayback) -> Result<String> {
        let mut opened = self.opened.lock().unwrap_or_else(|err| err.into_inner());
        let original = opened
            .get_mut(&retry.session_id)
            .filter(|original| {
                retry.via_relay
                    && !original.via_relay
                    && original.auth_session_id == retry.auth_session_id
                    && original.user_id == retry.user_id
                    && original.profile_id == retry.profile_id
                    && original.library_id == retry.library_id
                    && original.item_id == retry.item_id
                    && original.media_file_id == retry.media_file_id
                    && original.native_link_hash.is_some()
            })
            .ok_or_else(|| {
                PrismError::Conflict("Reopen playback to start a new conversion.".into())
            })?;
        original.native_link_hash = retry.native_link_hash;
        original.subtitle_link_hash = retry.subtitle_link_hash;
        original.via_relay = true;
        Ok(original.decision_reason.clone())
    }

    pub fn remove_profile(&self, profile_id: Uuid) -> Vec<Uuid> {
        let mut opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut transcodes = Vec::new();
        opened.retain(|session_id, playback| {
            if playback.profile_id != Some(profile_id) {
                return true;
            }
            if playback.delivery == "transcode" {
                transcodes.push(*session_id);
            }
            false
        });
        transcodes
    }

    pub(crate) fn revoke_previous_profile_streams(
        &self,
        sessions: &[Uuid],
        profile_id: Option<Uuid>,
    ) -> Vec<Uuid> {
        let mut opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        opened
            .values_mut()
            .filter_map(|playback| {
                if let Some(player) = &mut playback.player {
                    player.revoke_sender(sessions);
                }
                if playback.profile_id == profile_id
                    || !sessions.contains(&playback.auth_session_id)
                {
                    return None;
                }
                playback.player = None;
                playback.subtitle_link_hash = None;
                playback.native_link_hash.take()?;
                (playback.delivery == "transcode").then_some(playback.session_id)
            })
            .collect()
    }

    pub(crate) fn relay_grants(
        &self,
        conversions: &std::collections::HashSet<Uuid>,
    ) -> Vec<RelayPlaybackGrant> {
        let opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let cutoff = Utc::now() - TimeDelta::hours(FORGET_AFTER_HOURS);
        opened
            .values()
            .filter_map(|playback| {
                if !playback.via_relay || playback.opened_at <= cutoff {
                    return None;
                }
                let (file, hls) = match playback.delivery {
                    "direct" => (Some(playback.native_link_hash.clone()?), None),
                    "transcode" if conversions.contains(&playback.session_id) => {
                        (None, Some(playback.native_link_hash.clone()?))
                    }
                    "s3_direct" if playback.subtitle_link_hash.is_some() => (None, None),
                    _ => return None,
                };
                Some(RelayPlaybackGrant {
                    session_id: playback.session_id,
                    sign_in: playback.auth_session_id,
                    file,
                    hls,
                    subtitles: playback.subtitle_link_hash.clone(),
                })
            })
            .collect()
    }

    pub(crate) fn native_session(&self, session_id: Uuid, token: &str) -> Option<OpenedPlayback> {
        self.unexpired_link(session_id).filter(|opened| {
            opened.native_link_hash.as_ref() == Some(&prism_crypto::hash_token(token))
        })
    }

    pub(crate) fn subtitle_session(&self, session_id: Uuid, token: &str) -> Option<OpenedPlayback> {
        self.unexpired_link(session_id).filter(|opened| {
            opened.subtitle_link_hash.as_ref() == Some(&prism_crypto::hash_token(token))
        })
    }

    fn unexpired_link(&self, session_id: Uuid) -> Option<OpenedPlayback> {
        self.live_session(session_id)
            .filter(|opened| opened.opened_at + TimeDelta::hours(FORGET_AFTER_HOURS) > Utc::now())
    }

    /// A session still known (opened or renewed within the last 12 hours).
    pub fn live_session(&self, session_id: Uuid) -> Option<OpenedPlayback> {
        let opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        let cutoff = Utc::now() - TimeDelta::hours(FORGET_AFTER_HOURS);
        opened
            .get(&session_id)
            .filter(|o| o.last_used() > cutoff)
            .cloned()
    }

    pub fn renewed(&self, session_id: Uuid) {
        let mut opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(o) = opened.get_mut(&session_id) {
            o.renewed_at = Some(Utc::now());
        }
    }

    pub fn heartbeat(&self, user_id: Uuid, item_id: Uuid, auth_session_id: Uuid, via_relay: bool) {
        let mut beats = self.heartbeats.lock().unwrap_or_else(|e| e.into_inner());
        let cutoff = Utc::now() - TimeDelta::hours(1);
        if beats.len() > 1024 {
            beats.retain(|_, b| b.at > cutoff);
        }
        beats.insert(
            (user_id, item_id),
            Heartbeat {
                auth_session_id,
                via_relay,
                at: Utc::now(),
            },
        );
    }

    fn played_since(&self, cutoff: DateTime<Utc>) -> bool {
        let beats = self.heartbeats.lock().unwrap_or_else(|e| e.into_inner());
        beats.values().any(|beat| beat.at > cutoff)
    }

    /// The newest session a user opened for a title.
    pub fn latest_for(&self, user_id: Uuid, item_id: Uuid) -> Option<OpenedPlayback> {
        let opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        opened
            .values()
            .filter(|o| o.user_id == user_id && o.item_id == item_id)
            .max_by_key(|o| o.opened_at)
            .cloned()
    }

    pub fn last_heartbeat(&self, user_id: Uuid, item_id: Uuid) -> Option<Heartbeat> {
        let beats = self.heartbeats.lock().unwrap_or_else(|e| e.into_inner());
        beats.get(&(user_id, item_id)).copied()
    }

    pub(crate) fn latest_by_title(
        &self,
        include: impl Fn(&OpenedPlayback) -> bool,
    ) -> HashMap<(Uuid, Uuid), OpenedPlayback> {
        let opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut latest = HashMap::new();
        for session in opened.values() {
            let key = (session.user_id, session.item_id);
            let current = latest.entry(key).or_insert(session);
            if session.opened_at > current.opened_at {
                *current = session;
            }
        }
        latest
            .into_iter()
            .filter(|(_, session)| include(session))
            .map(|(key, session)| (key, session.clone()))
            .collect()
    }

    /// Sessions opened as transcodes, newest first.
    pub fn transcodes(&self) -> Vec<OpenedPlayback> {
        let opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<_> = opened
            .values()
            .filter(|o| o.delivery == "transcode")
            .cloned()
            .collect();
        v.sort_by_key(|o| std::cmp::Reverse(o.opened_at));
        v
    }
}

/// Whether someone is playing, downloading or uploading, or was a few minutes ago. The desktop app
/// keeps the computer awake for that. Background jobs don't count: they go on after a sleep.
pub async fn in_use(state: &WorkerState) -> Result<bool> {
    let served = *state
        .traffic
        .media_served
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let cutoff = Utc::now() - IN_USE_FOR;
    if served.is_some_and(|at| at.elapsed() < IN_USE_FOR) || state.live.played_since(cutoff) {
        return Ok(true);
    }
    prism_db::repos::catalog::uploading_since(state.db.pool(), cutoff).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn conversion_retries_share_only_the_same_unexpired_sign_in_and_request() {
        let live = LivePlayback::default();
        let sign_in = Uuid::now_v7();
        let request = Uuid::now_v7();
        let session_id = Uuid::now_v7();
        let mut opening = live.conversion_attempt(sign_in, request).await;
        live.attempts
            .lock()
            .unwrap()
            .get_mut(&(sign_in, request))
            .unwrap()
            .created -= Duration::from_secs(61);
        let retry = live.conversion_attempt(sign_in, request);
        tokio::pin!(retry);
        assert!(futures::poll!(&mut retry).is_pending());
        assert!(live
            .conversion_attempt(Uuid::now_v7(), request)
            .await
            .is_none());
        assert!(live
            .conversion_attempt(sign_in, Uuid::now_v7())
            .await
            .is_none());
        *opening = Some(ConversionReceipt {
            session_id,
            requested_start_ms: Some(4100),
            stream_start_ms: 4000,
        });
        drop(opening);
        let recovered = retry.await;
        assert_eq!(recovered.unwrap().session_id, session_id);
        drop(recovered);
        let expired = live.conversion_attempt(sign_in, request).await;
        assert!(expired.is_none());
        drop(expired);
        assert!(live.conversion_attempt(sign_in, request).await.is_none());
    }

    #[test]
    fn counts_land_in_the_current_hour_and_bodies_report_on_drop() {
        let meter = TrafficMeter::new();
        let tag = TrafficTag {
            user_id: Some(Uuid::now_v7()),
            library_id: None,
            kind: "stream",
        };
        {
            let c = BodyCounter {
                meter: meter.clone(),
                tag,
                via_relay: true,
                unreported: AtomicU64::new(0),
            };
            c.count(REPORT_EVERY + 10);
            assert_eq!(
                meter.pending.lock().unwrap().values().next(),
                Some(&(REPORT_EVERY as i64 + 10, 0))
            );
            c.count(5);
        }
        let pending = meter.pending.lock().unwrap();
        let (key, value) = pending.iter().next().unwrap();
        assert_eq!(
            *value,
            (REPORT_EVERY as i64 + 15, 1),
            "the rest and one request on drop"
        );
        assert!(key.via_relay && key.library_id.is_nil());
        assert_eq!(key.bucket, hour_of(key.bucket));
    }
}
