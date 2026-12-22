use std::time::{Duration, Instant};

use chrono::{TimeDelta, Utc};
use prism_db::repos::{playback::PlayerSource, profiles::ProfileScope};
use prism_protocol::{PlayerSnapshot, ReportPlayerRequest};
use uuid::Uuid;

use super::{LivePlayback, OpenedPlayback, FORGET_AFTER_HOURS};

const PLAYER_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub(crate) struct PlayerPresence {
    id: Uuid,
    sequence: u32,
    latest: Option<(Instant, PlayerSnapshot)>,
}

impl Default for PlayerPresence {
    fn default() -> Self {
        Self {
            id: prism_core::new_id(),
            sequence: 0,
            latest: None,
        }
    }
}

impl PlayerPresence {
    fn report(&mut self, update: ReportPlayerRequest, now: Instant) {
        if update.sequence > self.sequence {
            self.sequence = update.sequence;
            self.latest = update.playback.map(|snapshot| (now, snapshot));
        }
    }

    fn active(&self, now: Instant) -> Option<PlayerSnapshot> {
        let (at, snapshot) = self.latest?;
        (now.duration_since(at) < PLAYER_TTL).then_some(snapshot)
    }
}

impl OpenedPlayback {
    pub(crate) fn player_source(&self, scope: ProfileScope) -> Option<PlayerSource> {
        if self.user_id != scope.user_id || self.profile_id != scope.profile_id {
            return None;
        }
        Some(PlayerSource {
            player_id: self.player.as_ref()?.id,
            opening_session_id: self.auth_session_id,
            library_id: self.library_id,
            item_id: self.item_id,
            file_id: self.media_file_id,
        })
    }
}

impl LivePlayback {
    pub(crate) fn report_player(&self, session_id: Uuid, update: ReportPlayerRequest) -> bool {
        let mut opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(player) = opened
            .get_mut(&session_id)
            .and_then(|row| row.player.as_mut())
        else {
            return false;
        };
        player.report(update, Instant::now());
        true
    }

    pub(crate) fn active_players(
        &self,
        scope: ProfileScope,
        active_transcodes: &std::collections::HashSet<Uuid>,
    ) -> Vec<(PlayerSource, PlayerSnapshot)> {
        let opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let cutoff = Utc::now() - TimeDelta::hours(FORGET_AFTER_HOURS);
        let now = Instant::now();
        opened
            .values()
            .filter_map(|row| {
                let snapshot = row.player.as_ref()?.active(now)?;
                if row.last_used() <= cutoff
                    || row.failure().is_some()
                    || (row.delivery == "transcode" && !active_transcodes.contains(&row.session_id))
                {
                    return None;
                }
                Some((row.player_source(scope)?, snapshot))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_protocol::PlayerState;

    #[test]
    fn disconnected_players_expire_and_late_reports_cannot_refresh_or_reopen_them() {
        let mut player = PlayerPresence::default();
        let now = Instant::now();
        let playback = Some(PlayerSnapshot {
            state: PlayerState::Playing,
            position_ms: 1234,
        });
        let update = ReportPlayerRequest {
            sequence: 2,
            playback,
        };
        assert_eq!(player.active(now), None);
        player.report(update, now);
        player.report(update, now + Duration::from_secs(20));
        assert_eq!(player.active(now + Duration::from_secs(29)), playback);
        assert_eq!(player.active(now + PLAYER_TTL), None);
        player.report(
            ReportPlayerRequest {
                sequence: 4,
                playback: None,
            },
            now,
        );
        player.report(
            ReportPlayerRequest {
                sequence: 3,
                playback,
            },
            now,
        );
        assert_eq!(player.active(now), None);
    }
}
