//! What lets background jobs run side by side safely.
//!
//! - [`JobGate`] (in process): two jobs for one file never run at once, and a library-wide job
//!   (`reidentify_library`) runs alone.
//! - [`CreateLock`] (in PostgreSQL): finding-or-creating a shared parent (album, series, season,
//!   folder audiobook) is serialized per key, so parallel jobs never create it twice.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use prism_core::{PrismError, Result};
use sqlx::{Postgres, Transaction};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, OwnedRwLockReadGuard, RwLock};
use uuid::Uuid;

use crate::state::WorkerState;

/// Job types that need the whole queue to themselves.
const EXCLUSIVE_JOBS: &[&str] = &["reidentify_library"];

/// Held while a job runs; dropping it lets the next job for the same file start.
#[allow(dead_code)]
pub enum JobPermit {
    Shared(OwnedRwLockReadGuard<()>, Option<ObjectPermit>),
    Exclusive(tokio::sync::OwnedRwLockWriteGuard<()>),
}

pub struct ObjectPermit {
    gate: Arc<JobGate>,
    id: Uuid,
    _guard: Option<OwnedMutexGuard<()>>,
}

impl Drop for ObjectPermit {
    fn drop(&mut self) {
        // Release the file's lock first, then forget it once nobody else is waiting on it.
        self._guard.take();
        let mut map = self.gate.objects.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(&self.id).is_some_and(|m| Arc::strong_count(m) == 1) {
            map.remove(&self.id);
        }
    }
}

#[derive(Default)]
pub struct JobGate {
    queue: Arc<RwLock<()>>,
    objects: Mutex<HashMap<Uuid, Arc<AsyncMutex<()>>>>,
}

impl JobGate {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Waits until `job_type` may run for this file (`source_object_id`, when the job has one).
    pub async fn enter(
        self: &Arc<Self>,
        job_type: &str,
        source_object_id: Option<Uuid>,
    ) -> JobPermit {
        if EXCLUSIVE_JOBS.contains(&job_type) {
            return JobPermit::Exclusive(self.queue.clone().write_owned().await);
        }
        let shared = self.queue.clone().read_owned().await;
        let object = match source_object_id {
            Some(id) => {
                let lock = {
                    let mut map = self.objects.lock().unwrap_or_else(|e| e.into_inner());
                    map.entry(id).or_default().clone()
                };
                Some(ObjectPermit {
                    gate: self.clone(),
                    id,
                    _guard: Some(lock.lock_owned().await),
                })
            }
            None => None,
        };
        JobPermit::Shared(shared, object)
    }

    #[cfg(test)]
    fn tracked_objects(&self) -> usize {
        self.objects.lock().unwrap().len()
    }
}

/// A PostgreSQL advisory lock on `key`, held until [`CreateLock::release`] (or drop, which rolls
/// the holding transaction back and releases it too).
pub struct CreateLock(Transaction<'static, Postgres>);

impl CreateLock {
    pub async fn take(state: &WorkerState, key: &str) -> Result<Self> {
        let mut tx = state
            .db
            .pool()
            .begin()
            .await
            .map_err(|e| PrismError::Database(format!("begin create lock failed: {e}")))?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(key)
            .execute(&mut *tx)
            .await
            .map_err(|e| PrismError::Database(format!("take create lock failed: {e}")))?;
        Ok(Self(tx))
    }

    pub async fn release(self) -> Result<()> {
        self.0
            .commit()
            .await
            .map_err(|e| PrismError::Database(format!("release create lock failed: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[tokio::test]
    async fn same_file_jobs_take_turns_and_other_files_overlap() {
        let gate = JobGate::new();
        let file = Uuid::now_v7();
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for _ in 0..4 {
            let (gate, running, peak) = (gate.clone(), running.clone(), peak.clone());
            tasks.push(tokio::spawn(async move {
                let _p = gate.enter("probe_object", Some(file)).await;
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(10)).await;
                running.fetch_sub(1, Ordering::SeqCst);
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(
            peak.load(Ordering::SeqCst),
            1,
            "one file's jobs never overlap"
        );
        assert_eq!(gate.tracked_objects(), 0, "finished files are forgotten");

        let a = gate.enter("probe_object", Some(Uuid::now_v7())).await;
        let b = tokio::time::timeout(
            Duration::from_millis(100),
            gate.enter("probe_object", Some(Uuid::now_v7())),
        )
        .await;
        assert!(b.is_ok(), "different files run side by side");
        drop((a, b));
    }

    #[tokio::test]
    async fn reidentify_waits_for_running_jobs_and_runs_alone() {
        let gate = JobGate::new();
        let probe = gate.enter("probe_object", Some(Uuid::now_v7())).await;
        let blocked = tokio::time::timeout(
            Duration::from_millis(50),
            gate.enter("reidentify_library", None),
        )
        .await;
        assert!(blocked.is_err(), "re-identify waits for running jobs");
        drop(probe);
        let exclusive = gate.enter("reidentify_library", None).await;
        let other =
            tokio::time::timeout(Duration::from_millis(50), gate.enter("scan_source", None)).await;
        assert!(other.is_err(), "nothing else starts while re-identify runs");
        drop(exclusive);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), gate.enter("scan_source", None))
                .await
                .is_ok()
        );
    }
}
