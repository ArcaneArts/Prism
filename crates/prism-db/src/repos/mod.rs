pub mod cast;
pub mod catalog;
pub mod collections;
pub mod device_auth;
pub mod fingerprints;
pub mod jobs;
pub mod launch;
pub mod markers;
pub mod offline;
pub mod phase2;
pub mod playback;
pub mod playlists;
pub mod profiles;
pub mod reading;
pub mod sessions;
pub mod smart;
pub mod storage;
pub mod users;
pub mod watch_party;
pub mod worker;

use prism_core::PrismError;

/// Maps a sqlx error to a [`PrismError`], turning constraint violations into client errors
/// (unique → Conflict, foreign key → NotFound, check → BadRequest).
pub(crate) fn db_err(op: &'static str) -> impl FnOnce(sqlx::Error) -> PrismError {
    move |e| {
        if let sqlx::Error::Database(ref db) = e {
            match db.code().as_deref() {
                Some("23505") => return PrismError::Conflict(format!("{op}: already exists")),
                Some("23503") => {
                    return PrismError::NotFound(format!("{op}: referenced record does not exist"));
                }
                Some("23514") | Some("22P02") => {
                    return PrismError::BadRequest(format!(
                        "{op}: invalid value ({})",
                        db.message()
                    ));
                }
                _ => {}
            }
        }
        PrismError::Database(format!("{op} failed: {e}"))
    }
}
