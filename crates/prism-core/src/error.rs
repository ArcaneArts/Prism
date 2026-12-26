use thiserror::Error;

pub type Result<T> = std::result::Result<T, PrismError>;

#[derive(Debug, Error)]
pub enum PrismError {
    #[error("invalid path: {0}")]
    InvalidPath(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("the active profile changed before progress was saved")]
    ProgressOwnerChanged,

    #[error("conflict: Finish or cancel upload {} before {action}", .upload.upload_id)]
    UploadBlocksRemoval {
        upload: Box<crate::BlockingUpload>,
        action: &'static str,
    },

    #[error("unauthorized: {0}")]
    Unauthorized(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("bad request: {0}")]
    BadRequest(String),

    #[error("rate limited: {0}")]
    RateLimited(String),

    #[error("storage error: {0}")]
    Storage(String),

    /// The storage service can't be reached or is overloaded. The same request can work later.
    #[error("storage unavailable: {0}")]
    StorageUnavailable(String),

    /// A client can try again once the worker is back.
    #[error("the worker is shutting down")]
    ShuttingDown,

    #[error("storage full: {0}")]
    StorageFull(String),

    #[error("crypto error: {0}")]
    Crypto(String),

    #[error("database error: {0}")]
    Database(String),

    #[error("media processing error: {0}")]
    Media(String),

    #[error("transcode error: {0}")]
    Transcode(String),

    #[error("external provider error: {0}")]
    Provider(String),

    #[error("internal error: {0}")]
    Internal(String),

    /// The work needs a file that is only in the cloud (a synced-folder placeholder); the job is
    /// handed to the worker's one-at-a-time cloud download lane instead of failing.
    #[error("needs a cloud download: {0}")]
    NeedsCloudDownload(String),
}

impl PrismError {
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::InvalidPath(_) => "invalid_path",
            Self::NotFound(_) => "not_found",
            Self::Conflict(_) | Self::UploadBlocksRemoval { .. } => "conflict",
            Self::ProgressOwnerChanged => "progress_owner_changed",
            Self::Unauthorized(_) => "unauthorized",
            Self::Forbidden(_) => "forbidden",
            Self::BadRequest(_) => "bad_request",
            Self::RateLimited(_) => "rate_limited",
            Self::Storage(_) => "storage_error",
            Self::StorageUnavailable(_) => "storage_unavailable",
            Self::ShuttingDown => "shutting_down",
            Self::StorageFull(_) => "storage_full",
            Self::Crypto(_) => "crypto_error",
            Self::Database(_) => "database_error",
            Self::Media(_) => "media_error",
            Self::Transcode(_) => "transcode_error",
            Self::Provider(_) => "provider_error",
            Self::Internal(_) => "internal_error",
            Self::NeedsCloudDownload(_) => "needs_cloud_download",
        }
    }

    pub fn http_status_code(&self) -> u16 {
        match self {
            Self::InvalidPath(_) | Self::BadRequest(_) => 400,
            Self::Unauthorized(_) => 401,
            Self::Forbidden(_) => 403,
            Self::NotFound(_) => 404,
            Self::Conflict(_) | Self::UploadBlocksRemoval { .. } | Self::ProgressOwnerChanged => {
                409
            }
            Self::RateLimited(_) => 429,
            Self::Provider(_) => 502,
            Self::NeedsCloudDownload(_) | Self::StorageUnavailable(_) | Self::ShuttingDown => 503,
            Self::StorageFull(_) => 507,
            Self::Storage(_)
            | Self::Crypto(_)
            | Self::Database(_)
            | Self::Media(_)
            | Self::Transcode(_)
            | Self::Internal(_) => 500,
        }
    }
}
