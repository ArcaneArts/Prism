//! Who receives each [`ServerEvent`].
//!
//! Code that changes something calls [`WorkerState::emit`] (the audience follows from the event)
//! or [`WorkerState::emit_to`] (the caller names it). One router task works out each event's
//! audience once, looking up libraries, item ratings and playlist members, and broadcasts the
//! event with its [`Route`]. Every event socket keeps a [`Viewer`]: who is signed in, on which
//! profile, with which libraries and content limits. It forwards only the events whose route
//! allows that viewer, so nobody hears about files, items or progress they couldn't list.
//!
//! [`WorkerState::emit`]: crate::state::WorkerState::emit
//! [`WorkerState::emit_to`]: crate::state::WorkerState::emit_to

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use prism_core::{PrismError, Result};
use prism_db::repos::profiles::{self as profiles_repo, ContentRestrictions};
use prism_db::repos::users as users_repo;
use prism_protocol::ServerEvent;
use sqlx::PgPool;
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

use crate::state::WorkerState;

/// Who an emitter says an event is for.
#[derive(Debug, Clone)]
pub enum Audience {
    /// Worked out from the event.
    FromEvent,
    /// One user's sessions on one profile (`None` = the account's main profile).
    Profile {
        user_id: Uuid,
        profile_id: Option<Uuid>,
    },
    AdminsAnd(Vec<Uuid>),
    /// Already resolved, e.g. a playlist's members read before it was deleted.
    Route(Route),
}

/// The resolved audience of one event.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    Nobody,
    /// Every signed-in user (public playlists).
    Everyone,
    Profile {
        user_id: Uuid,
        profile_id: Option<Uuid>,
    },
    /// These users, on any of their profiles.
    Users(Arc<[Uuid]>),
    Admins { also: Arc<[Uuid]> },
    /// Users with access to one of these libraries. `item` carries the item's effective content
    /// rating when the event is about one item, so content limits apply as they do to lists.
    /// Events about files with no item yet (names and paths) go only to viewers without limits.
    Library {
        libraries: Arc<[Uuid]>,
        item: Option<ItemRating>,
    },
}

/// An item's effective content rating (`None` = unrated).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemRating(pub Option<String>);

/// An event on its way to the sockets.
#[derive(Debug, Clone)]
pub struct RoutedEvent {
    pub event: ServerEvent,
    pub route: Route,
}

pub type EventInbox = mpsc::UnboundedSender<(ServerEvent, Audience)>;

/// Resolves each event's audience in the order they were emitted and broadcasts it. Runs until
/// every [`EventInbox`] is dropped.
pub async fn run_router(
    pool: PgPool,
    mut inbox: mpsc::UnboundedReceiver<(ServerEvent, Audience)>,
    out: broadcast::Sender<Arc<RoutedEvent>>,
) {
    let mut sources = SourceLibraries::default();
    while let Some((event, audience)) = inbox.recv().await {
        let route = match audience {
            Audience::FromEvent => match route_for(&pool, &mut sources, &event).await {
                Ok(route) => route,
                Err(e) => {
                    tracing::warn!(error = %e, "could not work out who an event is for; dropped");
                    Route::Nobody
                }
            },
            Audience::Profile {
                user_id,
                profile_id,
            } => Route::Profile {
                user_id,
                profile_id,
            },
            Audience::AdminsAnd(users) => Route::Admins {
                also: users.into(),
            },
            Audience::Route(route) => route,
        };
        if route != Route::Nobody {
            // No subscribers is fine: nobody is listening right now.
            let _ = out.send(Arc::new(RoutedEvent { event, route }));
        }
    }
}

async fn route_for(
    pool: &PgPool,
    sources: &mut SourceLibraries,
    event: &ServerEvent,
) -> Result<Route> {
    Ok(match event {
        ServerEvent::PlayerCommandPending => Route::Nobody,
        ServerEvent::SourceFileDiscovered { source_id, .. }
        | ServerEvent::ScanProgress { source_id, .. } => Route::Library {
            libraries: sources.get(pool, *source_id).await?,
            item: None,
        },
        ServerEvent::ItemProcessingUpdated {
            source_object_id,
            item_id,
            ..
        } => {
            let by_item = match item_id {
                Some(id) => item_route(pool, *id).await?,
                None => Route::Nobody,
            };
            if by_item != Route::Nobody {
                by_item
            } else {
                match object_source(pool, *source_object_id).await? {
                    Some(source_id) => Route::Library {
                        libraries: sources.get(pool, source_id).await?,
                        item: None,
                    },
                    None => Route::Nobody,
                }
            }
        }
        ServerEvent::ItemIdentified { item_id, .. } | ServerEvent::MarkersUpdated { item_id } => {
            item_route(pool, *item_id).await?
        }
        ServerEvent::PlaylistChanged { playlist_id } => playlist_route(pool, *playlist_id).await?,
        // Emitters name the profile; the account's main profile is the safe default.
        ServerEvent::ProgressSynced { user_id, .. }
        | ServerEvent::AnnotationsChanged { user_id, .. } => Route::Profile {
            user_id: *user_id,
            profile_id: None,
        },
        ServerEvent::UploadProgress { .. }
        | ServerEvent::TranscodeStatus { .. }
        | ServerEvent::RelayStatus { .. }
        | ServerEvent::JobsChanged => Route::Admins {
            also: Arc::from([]),
        },
    })
}

fn db_err(what: &'static str) -> impl FnOnce(sqlx::Error) -> PrismError {
    move |e| PrismError::Database(format!("{what}: {e}"))
}

/// The item's library and effective rating; [`Route::Nobody`] when it's gone.
async fn item_route(pool: &PgPool, item_id: Uuid) -> Result<Route> {
    let row: Option<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT mi.library_id, r.effective_rating
         FROM media_items mi LEFT JOIN media_item_effective_ratings r ON r.item_id = mi.id
         WHERE mi.id = $1",
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(db_err("event item route"))?;
    Ok(match row {
        Some((library_id, rating)) => Route::Library {
            libraries: Arc::from([library_id]),
            item: Some(ItemRating(rating)),
        },
        None => Route::Nobody,
    })
}

async fn object_source(pool: &PgPool, source_object_id: Uuid) -> Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT source_id FROM source_objects WHERE id = $1")
        .bind(source_object_id)
        .fetch_optional(pool)
        .await
        .map_err(db_err("event object source"))
}

/// The owner and collaborators of a playlist, or everyone when it's public.
pub async fn playlist_route(pool: &PgPool, playlist_id: Uuid) -> Result<Route> {
    let row: Option<(Uuid, String)> =
        sqlx::query_as("SELECT owner_user_id, visibility FROM playlists WHERE id = $1")
            .bind(playlist_id)
            .fetch_optional(pool)
            .await
            .map_err(db_err("event playlist route"))?;
    let Some((owner, visibility)) = row else {
        return Ok(Route::Nobody);
    };
    if visibility == "public" {
        return Ok(Route::Everyone);
    }
    let mut users: Vec<Uuid> =
        sqlx::query_scalar("SELECT user_id FROM playlist_collaborators WHERE playlist_id = $1")
            .bind(playlist_id)
            .fetch_all(pool)
            .await
            .map_err(db_err("event playlist members"))?;
    users.push(owner);
    Ok(Route::Users(users.into()))
}

/// Libraries per source, remembered briefly: a scan announces thousands of files from one source.
#[derive(Default)]
struct SourceLibraries {
    cache: HashMap<Uuid, (Instant, Arc<[Uuid]>)>,
}

impl SourceLibraries {
    const TTL: Duration = Duration::from_secs(10);

    async fn get(&mut self, pool: &PgPool, source_id: Uuid) -> Result<Arc<[Uuid]>> {
        if let Some((at, libs)) = self.cache.get(&source_id) {
            if at.elapsed() < Self::TTL {
                return Ok(libs.clone());
            }
        }
        let libs: Vec<Uuid> =
            sqlx::query_scalar("SELECT library_id FROM library_sources WHERE source_id = $1")
                .bind(source_id)
                .fetch_all(pool)
                .await
                .map_err(db_err("event source libraries"))?;
        let libs: Arc<[Uuid]> = libs.into();
        self.cache.insert(source_id, (Instant::now(), libs.clone()));
        Ok(libs)
    }
}

/// What one event socket's session may see.
#[derive(Debug, Clone)]
pub struct Viewer {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub profile_id: Option<Uuid>,
    /// An admin or the owner, on the account's main profile.
    pub admin: bool,
    pub restrictions: ContentRestrictions,
    pub libraries: Libraries,
}

/// The libraries a viewer can open.
#[derive(Debug, Clone)]
pub enum Libraries {
    /// Admins and the owner open every library, including ones created after the socket opened.
    All,
    Some(HashSet<Uuid>),
}

impl Libraries {
    pub fn contains(&self, library_id: &Uuid) -> bool {
        match self {
            Libraries::All => true,
            Libraries::Some(ids) => ids.contains(library_id),
        }
    }
}

impl Viewer {
    /// Reads the session's current state: `None` once the session has ended or the account is
    /// disabled, so the socket closes.
    pub async fn load(state: &WorkerState, user_id: Uuid, session_id: Uuid) -> Result<Option<Self>> {
        let pool = state.db.pool();
        let profile_id = match profiles_repo::get_session_profile(pool, session_id).await {
            Ok(profile) => profile,
            Err(PrismError::Unauthorized(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let Some(user) = users_repo::get_user_by_id(pool, user_id).await? else {
            return Ok(None);
        };
        if user.is_disabled {
            return Ok(None);
        }
        let restrictions = profiles_repo::resolve_restrictions(pool, user.id, profile_id).await?;
        let libraries = if user.is_admin || user.is_owner {
            Libraries::All
        } else {
            Libraries::Some(state.accessible_library_ids(&user).await?.into_iter().collect())
        };
        Ok(Some(Self {
            user_id,
            session_id,
            profile_id,
            admin: (user.is_admin || user.is_owner) && profile_id.is_none(),
            restrictions,
            libraries,
        }))
    }

    pub fn may_see(&self, route: &Route) -> bool {
        match route {
            Route::Nobody => false,
            Route::Everyone => true,
            Route::Profile {
                user_id,
                profile_id,
            } => *user_id == self.user_id && *profile_id == self.profile_id,
            Route::Users(users) => users.contains(&self.user_id),
            Route::Admins { also } => {
                self.profile_id.is_none() && (self.admin || also.contains(&self.user_id))
            }
            Route::Library { libraries, item } => {
                libraries.iter().any(|l| self.libraries.contains(l))
                    && match item {
                        Some(ItemRating(rating)) => self.restrictions.allows(rating.as_deref()),
                        None => !self.restrictions.is_restricted(),
                    }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewer(admin: bool, profile: Option<Uuid>, limit: Option<&str>, libs: &[Uuid]) -> Viewer {
        Viewer {
            user_id: Uuid::from_u128(1),
            session_id: Uuid::from_u128(2),
            profile_id: profile,
            admin,
            restrictions: ContentRestrictions {
                max_content_rating: limit.map(str::to_string),
                allow_unrated: false,
                max_bitrate_bps: None,
                profile_id: profile,
            },
            libraries: if admin {
                Libraries::All
            } else {
                Libraries::Some(libs.iter().copied().collect())
            },
        }
    }

    #[test]
    fn routes() {
        let lib = Uuid::from_u128(10);
        let other = Uuid::from_u128(11);
        let kids = Uuid::from_u128(20);
        let me = Uuid::from_u128(1);
        let main = viewer(false, None, None, &[lib]);
        let child = viewer(false, Some(kids), Some("PG"), &[lib]);
        let admin = viewer(true, None, None, &[]);

        let in_lib = |rating: Option<&str>| Route::Library {
            libraries: Arc::from([lib]),
            item: Some(ItemRating(rating.map(str::to_string))),
        };
        assert!(main.may_see(&in_lib(Some("R"))));
        assert!(!child.may_see(&in_lib(Some("R"))));
        assert!(child.may_see(&in_lib(Some("G"))));
        assert!(!child.may_see(&in_lib(None)), "unrated is hidden when not allowed");
        let elsewhere = Route::Library {
            libraries: Arc::from([other]),
            item: Some(ItemRating(Some("G".into()))),
        };
        assert!(!main.may_see(&elsewhere));
        assert!(admin.may_see(&elsewhere));

        let file = Route::Library {
            libraries: Arc::from([lib]),
            item: None,
        };
        assert!(main.may_see(&file));
        assert!(!child.may_see(&file), "file names stay away from limited profiles");

        let mine = Route::Profile {
            user_id: me,
            profile_id: None,
        };
        assert!(main.may_see(&mine));
        assert!(!child.may_see(&mine), "another profile's progress");
        assert!(child.may_see(&Route::Profile {
            user_id: me,
            profile_id: Some(kids)
        }));

        let admins = Route::Admins {
            also: Arc::from([]),
        };
        assert!(admin.may_see(&admins));
        assert!(!main.may_see(&admins));
        assert!(main.may_see(&Route::Admins {
            also: Arc::from([me])
        }));
        assert!(!child.may_see(&Route::Admins {
            also: Arc::from([me])
        }));
        assert!(main.may_see(&Route::Users(Arc::from([me]))));
        assert!(!main.may_see(&Route::Users(Arc::from([Uuid::from_u128(99)]))));
        assert!(main.may_see(&Route::Everyone));
        assert!(!admin.may_see(&Route::Nobody));
    }
}
