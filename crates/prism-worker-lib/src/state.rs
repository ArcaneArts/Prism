use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use prism_core::{PrismError, RelPath, Result, WorkerRuntimeConfig};
use prism_crypto::{KeyWrapper, WorkerIdentity};
use prism_db::repos::{storage as storage_repo, users as users_repo, worker as worker_repo};
use prism_db::PrismDb;
use prism_protocol::ServerEvent;
use prism_storage::{LocalFsDriver, S3Config, S3Credentials, S3Driver};
use prism_transcode::TranscodeManager;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProviderSecrets {
    pub tmdb_api_key: Option<String>,
}

pub enum ResolvedDriver {
    Local(LocalFsDriver),
    S3(S3Driver),
}

impl ResolvedDriver {
    pub fn as_driver(&self) -> &dyn prism_storage::StorageDriver {
        match self {
            Self::Local(driver) => driver,
            Self::S3(driver) => driver,
        }
    }
}

#[derive(Clone)]
pub struct WorkerState {
    pub db: PrismDb,
    pub identity: WorkerIdentity,
    pub kek: KeyWrapper,
    pub config: Arc<WorkerRuntimeConfig>,
    /// Events with their audience, for the event sockets (see [`crate::events`]).
    pub events: broadcast::Sender<Arc<crate::events::RoutedEvent>>,
    event_inbox: crate::events::EventInbox,
    pub transcoder: Arc<TranscodeManager>,
    pub(crate) embedded_subs: Arc<crate::embedded_subs::EmbeddedSubtitles>,
    pub artifacts_dir: PathBuf,
    pub transcode_dir: PathBuf,
    pub setup_token: Option<String>,
    pub relay_connected: Arc<AtomicBool>,
    pub(crate) relay_changed: Arc<tokio::sync::Notify>,
    pub watch_parties: Arc<crate::watch_party::WatchPartyHub>,
    /// While set, the job loops claim no new jobs (running jobs finish). Toggled by the desktop
    /// app's tray menu.
    pub jobs_paused: Arc<AtomicBool>,
    pub(crate) upload_finishes: Arc<crate::job_gate::JobGate>,
    /// What claimed jobs are doing right now (see [`crate::activity`]).
    pub activity: Arc<crate::activity::Activity>,
    /// Bytes served, counted for the admin dashboard (see [`crate::dashboard`]).
    pub traffic: Arc<crate::dashboard::TrafficMeter>,
    /// Playback sessions opened and heartbeats received, for "now playing".
    pub live: Arc<crate::dashboard::LivePlayback>,
    /// Prometheus counters (see [`crate::metrics`]).
    pub metrics: Arc<crate::metrics::Metrics>,
}

impl WorkerState {
    pub async fn initialize(
        config: WorkerRuntimeConfig,
        setup_token: Option<String>,
    ) -> Result<Self> {
        std::fs::create_dir_all(&config.data_dir)
            .map_err(|e| PrismError::Internal(format!("failed to create data_dir: {e}")))?;
        let artifacts_dir = config
            .artifacts_dir
            .clone()
            .unwrap_or_else(|| config.data_dir.join("artifacts"));
        let transcode_dir = config
            .transcode_temp_dir
            .clone()
            .unwrap_or_else(|| config.data_dir.join("transcode"));
        std::fs::create_dir_all(&artifacts_dir)
            .map_err(|e| PrismError::Internal(format!("failed to create artifacts_dir: {e}")))?;

        let kek = KeyWrapper::load_or_create(&config.data_dir, config.master_key_hex.as_deref())?;
        let db = PrismDb::connect(&config.data_dir, config.database_url.as_deref()).await?;

        let identity = if let Some(row) = worker_repo::get_worker_config(db.pool()).await? {
            let secret = kek.unwrap(&row.encrypted_private_key)?;
            WorkerIdentity::from_secret_bytes(&secret)?
        } else {
            let generated = WorkerIdentity::generate();
            let wrapped_priv = kek.wrap(&generated.secret_key_bytes())?;
            worker_repo::init_worker_config(
                db.pool(),
                generated.worker_id(),
                &config.display_name,
                &generated.public_key_bytes(),
                &wrapped_priv,
            )
            .await?;
            generated
        };

        crate::analysis::recover_copies(&config.data_dir, identity.worker_id()).await;
        let (events, _) = broadcast::channel(512);
        let (event_inbox, inbox_rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(crate::events::run_router(
            db.pool().clone(),
            inbox_rx,
            events.clone(),
        ));
        let transcoder = Arc::new(
            TranscodeManager::for_worker(transcode_dir.clone(), identity.worker_id()).await,
        );
        let embedded_subs = crate::embedded_subs::EmbeddedSubtitles::new(&config.data_dir).await;
        let metrics = crate::metrics::Metrics::new();

        Ok(Self {
            db,
            identity,
            kek,
            config: Arc::new(config),
            events,
            event_inbox,
            transcoder,
            embedded_subs,
            artifacts_dir,
            transcode_dir,
            setup_token,
            relay_connected: Arc::new(AtomicBool::new(false)),
            relay_changed: Arc::default(),
            watch_parties: Arc::new(crate::watch_party::WatchPartyHub::default()),
            jobs_paused: Arc::new(AtomicBool::new(false)),
            upload_finishes: crate::job_gate::JobGate::new(),
            activity: crate::activity::Activity::new(),
            traffic: crate::dashboard::TrafficMeter::with_metrics(metrics.clone()),
            live: crate::dashboard::LivePlayback::new(),
            metrics,
        })
    }

    /// Sends an event to whoever it concerns, worked out from the event itself.
    pub fn emit(&self, event: ServerEvent) {
        self.emit_to(event, crate::events::Audience::FromEvent);
    }

    /// Sends an event to the given audience.
    pub fn emit_to(&self, event: ServerEvent, audience: crate::events::Audience) {
        let _ = self.event_inbox.send((event, audience));
    }

    pub async fn load_provider_secrets(&self) -> Result<ProviderSecrets> {
        let Some(cfg) = worker_repo::get_worker_config(self.db.pool()).await? else {
            return Ok(ProviderSecrets::default());
        };
        let Some(blob) = cfg.provider_secrets_encrypted else {
            return Ok(ProviderSecrets::default());
        };
        let raw = self.kek.unwrap(&blob)?;
        serde_json::from_slice(&raw)
            .map_err(|e| PrismError::Internal(format!("corrupt provider secrets: {e}")))
    }

    pub async fn save_provider_secrets(&self, secrets: &ProviderSecrets) -> Result<()> {
        let raw = serde_json::to_vec(secrets)
            .map_err(|e| PrismError::Internal(format!("serialize provider secrets failed: {e}")))?;
        let blob = self.kek.wrap(&raw)?;
        worker_repo::update_provider_secrets(self.db.pool(), Some(&blob)).await
    }

    pub async fn resolve_s3_connection_driver(
        &self,
        conn_id: Uuid,
        root_prefix: &str,
    ) -> Result<S3Driver> {
        let conn = storage_repo::get_storage_connection(self.db.pool(), conn_id)
            .await?
            .ok_or_else(|| {
                PrismError::NotFound(format!("storage connection {conn_id} not found"))
            })?;
        let creds_bytes = self.kek.unwrap(&conn.encrypted_credentials_blob)?;
        let credentials: S3Credentials = serde_json::from_slice(&creds_bytes)
            .map_err(|e| PrismError::Crypto(format!("invalid S3 credentials blob: {e}")))?;
        let prefix = RelPath::parse(root_prefix)?;
        Ok(S3Driver::new(S3Config {
            endpoint_url: conn.endpoint_url,
            presign_public_endpoint_url: conn.presign_public_endpoint_url,
            region: conn.region,
            bucket: conn.bucket,
            root_prefix: prefix,
            path_style: conn.path_style,
            credentials,
        }))
    }

    pub async fn resolve_source_driver(
        &self,
        source: &storage_repo::SourceRow,
    ) -> Result<ResolvedDriver> {
        match source.driver_kind.as_str() {
            "local_fs" => Ok(ResolvedDriver::Local(LocalFsDriver::new(
                &source.root_path_or_prefix,
            )?)),
            "s3" => {
                let conn_id = source.storage_connection_id.ok_or_else(|| {
                    PrismError::Internal(format!(
                        "S3 source {} missing storage_connection_id",
                        source.id
                    ))
                })?;
                let driver = self
                    .resolve_s3_connection_driver(conn_id, &source.root_path_or_prefix)
                    .await?;
                Ok(ResolvedDriver::S3(driver))
            }
            other => Err(PrismError::Internal(format!(
                "unsupported source driver_kind: {other}"
            ))),
        }
    }

    pub async fn accessible_library_ids(&self, user: &users_repo::UserRow) -> Result<Vec<Uuid>> {
        self.library_ids_matching(user, |_| true).await
    }

    pub(crate) async fn downloadable_library_ids(
        &self,
        user: &users_repo::UserRow,
    ) -> Result<Vec<Uuid>> {
        self.library_ids_matching(user, |grant| grant.can_download)
            .await
    }

    async fn library_ids_matching(
        &self,
        user: &users_repo::UserRow,
        include: impl Fn(&users_repo::UserLibraryPermissionRow) -> bool,
    ) -> Result<Vec<Uuid>> {
        if user.is_admin || user.is_owner {
            let libs = storage_repo::list_all_libraries(self.db.pool()).await?;
            Ok(libs.into_iter().map(|l| l.id).collect())
        } else {
            let perms = users_repo::list_user_library_permissions(self.db.pool(), user.id).await?;
            Ok(perms
                .into_iter()
                .filter(include)
                .map(|grant| grant.library_id)
                .collect())
        }
    }
}
