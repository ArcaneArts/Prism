//! What the background job queue is doing right now, beyond what the `jobs` table records: which
//! claimed jobs are still waiting for the job gate, which are waiting on a rate-limited service,
//! and the step a running job is on ("Downloading from the cloud", "Fetching artwork").
//!
//! Job code reports through [`step`], [`waiting`] and [`resume`]; they find the job they run in
//! through a task-local set by [`scope`], so deep helpers need no job id. Outside a job they do
//! nothing. Changes mark the registry dirty and [`spawn_notifier`] turns that into at most a few
//! `jobs_changed` events a second.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use prism_protocol::{ServerEvent, WaitReason};
use tokio::sync::watch;
use uuid::Uuid;

use crate::state::WorkerState;

/// A claimed job's live state.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub step: Option<String>,
    pub waiting: Option<(WaitReason, Option<String>)>,
}

#[derive(Default)]
pub struct Activity {
    live: Mutex<HashMap<Uuid, Live>>,
    dirty: AtomicBool,
}

tokio::task_local! {
    static CURRENT: (Arc<Activity>, Uuid);
}

impl Activity {
    pub fn new() -> Arc<Self> {
        let activity = Arc::new(Self::default());
        prism_media::polite::set_wait_observer(on_provider_wait);
        activity
    }

    fn with(&self, id: Uuid, f: impl FnOnce(&mut Live)) {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = live.get_mut(&id) {
            f(entry);
        }
        drop(live);
        self.touch();
    }

    /// A job was claimed.
    pub fn begin(&self, id: Uuid) {
        self.live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, Live::default());
        self.touch();
    }

    /// A job finished (or went back in the queue).
    pub fn end(&self, id: Uuid) {
        self.live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        self.touch();
    }

    pub fn set_waiting(&self, id: Uuid, reason: WaitReason, detail: Option<String>) {
        self.with(id, |l| l.waiting = Some((reason, detail)));
    }

    pub fn clear_waiting(&self, id: Uuid) {
        self.with(id, |l| l.waiting = None);
    }

    pub fn set_step(&self, id: Uuid, step: Option<String>) {
        self.with(id, |l| l.step = step);
    }

    pub fn snapshot(&self) -> HashMap<Uuid, Live> {
        self.live.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Something about the queue changed that the `jobs` table alone won't show.
    pub fn touch(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::Relaxed)
    }
}

/// Runs `f` as job `id`, so [`step`], [`waiting`] and [`resume`] inside it report on that job.
pub async fn scope<F: Future>(activity: Arc<Activity>, id: Uuid, f: F) -> F::Output {
    CURRENT.scope((activity, id), f).await
}

fn current(f: impl FnOnce(&Activity, Uuid)) {
    let _ = CURRENT.try_with(|(activity, id)| f(activity, *id));
}

/// The step the current job is on; `None` clears it.
pub fn step(text: Option<&str>) {
    current(|a, id| a.set_step(id, text.map(str::to_string)));
}

/// The current job is waiting on something.
pub fn waiting(reason: WaitReason, detail: Option<&str>) {
    current(|a, id| a.set_waiting(id, reason, detail.map(str::to_string)));
}

/// The current job stopped waiting.
pub fn resume() {
    current(|a, id| a.clear_waiting(id));
}

/// Marks the current job's queue as changed (progress written straight to the table).
pub fn touch() {
    current(|a, _| a.touch());
}

fn on_provider_wait(service: &'static str, is_waiting: bool) {
    if is_waiting {
        waiting(WaitReason::Provider, Some(service_name(service)));
    } else {
        resume();
    }
}

/// A metadata service's name as people know it.
pub fn service_name(service: &str) -> &str {
    match service {
        "musicbrainz" => "MusicBrainz",
        "coverart" => "Cover Art Archive",
        "openlibrary" => "Open Library",
        "audnexus" => "Audnexus",
        "audible" => "Audible",
        "lrclib" => "LRCLIB",
        "itunes" => "iTunes",
        "deezer" => "Deezer",
        "tvmaze" => "TVmaze",
        "tmdb" => "TMDB",
        "acoustid" => "AcoustID",
        other => other,
    }
}

/// A job type in plain words.
pub fn job_label(job_type: &str) -> &'static str {
    match job_type {
        "scan_source" => "Scanning",
        "probe_object" => "Reading the file",
        "identify_item" => "Identifying",
        "enrich_metadata" => "Looking up details online",
        "generate_trickplay" => "Making scrub previews",
        "cleanup_uploads" => "Cleaning up uploads",
        "analyze_loudness" => "Measuring loudness",
        "detect_intro_credits" => "Finding intros and credits",
        "fingerprint_audio" => "Fingerprinting",
        "hash_keyframes" => "Hashing keyframes",
        "group_collections" => "Grouping collections",
        "reidentify_library" => "Rescanning library",
        "fetch_lyrics" => "Finding lyrics",
        _ => "Working",
    }
}

/// Sends `jobs_changed` at most every 750 ms while the queue keeps changing.
pub fn spawn_notifier(
    state: WorkerState,
    mut shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(750)) => {}
                r = shutdown_rx.changed() => if r.is_err() || *shutdown_rx.borrow() { break },
            }
            if state.activity.take_dirty() {
                state.emit(ServerEvent::JobsChanged);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn steps_and_waits_land_on_the_job_they_run_in() {
        let activity = Activity::new();
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        activity.begin(a);
        activity.begin(b);
        scope(activity.clone(), a, async {
            step(Some("Fetching artwork"));
            waiting(WaitReason::Provider, Some("MusicBrainz"));
        })
        .await;
        let live = activity.snapshot();
        assert_eq!(live[&a].step.as_deref(), Some("Fetching artwork"));
        assert_eq!(
            live[&a].waiting,
            Some((WaitReason::Provider, Some("MusicBrainz".into())))
        );
        assert!(live[&b].step.is_none() && live[&b].waiting.is_none());
        scope(activity.clone(), a, async { resume() }).await;
        assert!(activity.snapshot()[&a].waiting.is_none());
        activity.end(a);
        assert!(!activity.snapshot().contains_key(&a));
        // Outside a job these do nothing.
        step(Some("nowhere"));
        assert!(activity.take_dirty());
    }
}
