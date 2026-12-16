//! Request pacing for public metadata services. MusicBrainz allows one request per second per
//! client and OpenLibrary asks for the same courtesy; the iTunes Search API allows about 20 a
//! minute and TVmaze 20 every 10 seconds. Every request to one of them waits its turn here,
//! process-wide. A busy service answers 503 (or 429); [`get`] then backs off and tries
//! again a few times instead of failing the lookup.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::Instant;

/// Gap between two requests to the same service: a little over a second, so clock jitter never
/// puts two requests inside one second.
pub const MIN_GAP: Duration = Duration::from_millis(1100);

fn last_request() -> &'static Mutex<HashMap<&'static str, Instant>> {
    static LAST: OnceLock<Mutex<HashMap<&'static str, Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Milliseconds that replace every service's gap, or `u64::MAX` for the real gaps.
static GAP_OVERRIDE_MS: AtomicU64 = AtomicU64::new(u64::MAX);

/// Replaces every service's gap, process-wide. Only for tests that point every provider at a
/// local mock catalog, where the real services' courtesy limits don't apply. `None` restores the
/// real gaps.
pub fn set_gap_override(gap: Option<Duration>) {
    let ms = gap.map_or(u64::MAX, |g| g.as_millis().min(u64::MAX as u128 - 1) as u64);
    GAP_OVERRIDE_MS.store(ms, Ordering::Relaxed);
}

/// Gap between two requests to `service`.
pub fn gap_for(service: &str) -> Duration {
    let overridden = GAP_OVERRIDE_MS.load(Ordering::Relaxed);
    if overridden != u64::MAX {
        return Duration::from_millis(overridden);
    }
    match service {
        "itunes" => Duration::from_millis(3100),
        "tvmaze" => Duration::from_millis(550),
        "deezer" => Duration::from_millis(250),
        _ => MIN_GAP,
    }
}

/// Told when a request to a service has to wait (`true`, with the service) and when it goes ahead
/// (`false`). It runs on the waiting task, so it can tell which job is waiting.
pub type WaitObserver = fn(&'static str, bool);

static WAIT_OBSERVER: OnceLock<WaitObserver> = OnceLock::new();

/// Installs the process-wide [`WaitObserver`] (the first call wins).
pub fn set_wait_observer(observer: WaitObserver) {
    let _ = WAIT_OBSERVER.set(observer);
}

fn observe(service: &'static str, waiting: bool) {
    if let Some(observer) = WAIT_OBSERVER.get() {
        observer(service, waiting);
    }
}

/// Waits until a request to `service` is allowed, then books the slot. Callers take turns in
/// arrival order because the lock is held while waiting.
pub async fn wait_turn(service: &'static str) {
    let mut waited = false;
    let mut last = match last_request().try_lock() {
        Ok(last) => last,
        Err(_) => {
            observe(service, true);
            waited = true;
            last_request().lock().await
        }
    };
    if let Some(prev) = last.get(service) {
        let ready = *prev + gap_for(service);
        if ready > Instant::now() {
            if !waited {
                observe(service, true);
                waited = true;
            }
            tokio::time::sleep_until(ready).await;
        }
    }
    last.insert(service, Instant::now());
    if waited {
        observe(service, false);
    }
}

/// Retries after a 503 / 429 before giving up.
pub const MAX_RETRIES: u32 = 3;

/// How long to back off before retry `attempt` (0-based): the service's `Retry-After` when it
/// sends one (capped at a minute), else 2 s, 4 s, 8 s.
pub fn backoff(attempt: u32, retry_after: Option<&str>) -> Duration {
    retry_after
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|secs| Duration::from_secs(secs.clamp(1, 60)))
        .unwrap_or_else(|| Duration::from_secs(2u64 << attempt.min(4)))
}

/// A paced GET to `service`, retried with backoff while the service says it is busy. Any other
/// response, including another error status, is returned as is.
pub async fn get(
    service: &'static str,
    http: &reqwest::Client,
    url: reqwest::Url,
) -> reqwest::Result<reqwest::Response> {
    let mut attempt = 0;
    loop {
        wait_turn(service).await;
        let resp = http.get(url.clone()).send().await?;
        let busy = matches!(resp.status().as_u16(), 429 | 503);
        if !busy || attempt >= MAX_RETRIES {
            return Ok(resp);
        }
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        observe(service, true);
        tokio::time::sleep(backoff(attempt, retry_after.as_deref())).await;
        observe(service, false);
        attempt += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn requests_to_one_service_are_spaced_and_others_are_not() {
        let start = Instant::now();
        wait_turn("test-a").await;
        wait_turn("test-b").await;
        assert!(start.elapsed() < Duration::from_millis(100));
        wait_turn("test-a").await;
        assert!(start.elapsed() >= MIN_GAP);
    }

    #[test]
    fn backoff_honours_retry_after_and_doubles_otherwise() {
        assert_eq!(backoff(0, Some("5")), Duration::from_secs(5));
        assert_eq!(backoff(0, Some("3600")), Duration::from_secs(60));
        assert_eq!(backoff(0, None), Duration::from_secs(2));
        assert_eq!(backoff(2, Some("soon")), Duration::from_secs(8));
    }
}
