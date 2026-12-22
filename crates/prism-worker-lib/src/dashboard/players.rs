use std::time::{Duration, Instant};

use chrono::{TimeDelta, Utc};
use prism_core::{PrismError, Result};
use prism_db::repos::{playback::PlayerSource, profiles::ProfileScope};
use prism_protocol::{
    ControlPlayerRequest, PlayerAction, PlayerCommand, PlayerCommandStatus, PlayerControls,
    PlayerSnapshot, PlayerTransport, ReportPlayerRequest,
};
use uuid::Uuid;

use super::{LivePlayback, OpenedPlayback, FORGET_AFTER_HOURS};

const PLAYER_TTL: Duration = Duration::from_secs(30);
const COMMAND_TTL: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy)]
enum CommandState {
    Ready,
    Pending {
        sender: Uuid,
        action: PlayerAction,
        deadline: Instant,
    },
    Rejected,
}

#[derive(Debug, Clone, Copy)]
struct Controls {
    revision: Uuid,
    transport: PlayerTransport,
    state: CommandState,
}

impl Controls {
    fn status(self, now: Instant) -> PlayerCommandStatus {
        match self.state {
            CommandState::Ready => PlayerCommandStatus::Ready,
            CommandState::Rejected => PlayerCommandStatus::Rejected,
            CommandState::Pending { deadline, .. } if deadline <= now => {
                PlayerCommandStatus::Expired
            }
            CommandState::Pending { .. } => PlayerCommandStatus::Pending,
        }
    }

    fn supports(self, action: PlayerAction) -> bool {
        match action {
            PlayerAction::Next => {
                matches!(self.transport, PlayerTransport::Queue { next: true, .. })
            }
            PlayerAction::Previous => matches!(
                self.transport,
                PlayerTransport::Queue { previous: true, .. }
            ),
            PlayerAction::Play | PlayerAction::Pause | PlayerAction::Seek { .. } => true,
        }
    }

    fn snapshot(self, now: Instant) -> PlayerControls {
        PlayerControls {
            revision: self.revision,
            observed_at_ms: Utc::now().timestamp_millis(),
            transport: self.transport,
            status: self.status(now),
        }
    }
}

pub(crate) struct SenderCheck {
    pub revision: Uuid,
    pub allowed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PlayerPresence {
    id: Uuid,
    sequence: u32,
    latest: Option<(Instant, PlayerSnapshot)>,
    controls: Option<Controls>,
}

impl Default for PlayerPresence {
    fn default() -> Self {
        Self {
            id: prism_core::new_id(),
            sequence: 0,
            latest: None,
            controls: None,
        }
    }
}

impl PlayerPresence {
    pub(crate) fn pending(&self) -> Option<(Uuid, Uuid, PlayerAction)> {
        let controls = self.controls?;
        if let CommandState::Pending {
            sender,
            deadline,
            action,
        } = controls.state
        {
            if deadline > Instant::now() {
                return Some((controls.revision, sender, action));
            }
        }
        None
    }

    pub(crate) fn revoke_sender(&mut self, sessions: &[Uuid]) {
        if let Some(controls) = &mut self.controls {
            if matches!(controls.state, CommandState::Pending { sender, .. } if sessions.contains(&sender))
            {
                controls.state = CommandState::Rejected;
            }
        }
    }

    fn queue(
        &mut self,
        request: ControlPlayerRequest,
        sender: Uuid,
        now: Instant,
    ) -> Result<PlayerControls> {
        if self.active(now).is_none() {
            return Err(PrismError::NotFound("Player unavailable".into()));
        }
        let controls = self
            .controls
            .as_mut()
            .ok_or_else(|| PrismError::NotFound("Player unavailable".into()))?;
        if controls.revision != request.revision
            || controls.status(now) == PlayerCommandStatus::Pending
            || !(0..=10_000).contains(
                &Utc::now()
                    .timestamp_millis()
                    .saturating_sub(request.observed_at_ms),
            )
        {
            return Err(PrismError::Conflict(
                "Refresh the player before trying again".into(),
            ));
        }
        if !controls.supports(request.action) {
            return Err(PrismError::BadRequest("Unavailable queue action".into()));
        }
        controls.revision = prism_core::new_id();
        controls.state = CommandState::Pending {
            sender,
            action: request.action,
            deadline: now + COMMAND_TTL,
        };
        Ok(controls.snapshot(now))
    }

    fn report(
        &mut self,
        update: ReportPlayerRequest,
        now: Instant,
        checked: Option<SenderCheck>,
    ) -> Option<PlayerCommand> {
        if update.sequence <= self.sequence {
            return None;
        }
        if self.active(now).is_none() || update.playback.is_none() || update.transport.is_none() {
            self.controls = None;
        }
        self.sequence = update.sequence;
        self.latest = update.playback.map(|snapshot| (now, snapshot));
        update.playback?;
        let transport = update.transport?;
        let controls = self.controls.get_or_insert_with(|| Controls {
            revision: prism_core::new_id(),
            transport,
            state: CommandState::Ready,
        });
        controls.transport = transport;
        let CommandState::Pending {
            action, deadline, ..
        } = controls.state
        else {
            return None;
        };
        let remaining = deadline
            .checked_duration_since(now)
            .filter(|time| !time.is_zero())?;
        let check = checked.filter(|check| check.revision == controls.revision)?;
        if !check.allowed || !controls.supports(action) {
            controls.state = CommandState::Rejected;
            return None;
        }
        if let Some(ack) = update
            .acknowledgement
            .filter(|ack| ack.revision == controls.revision)
        {
            controls.state = if ack.applied {
                CommandState::Ready
            } else {
                CommandState::Rejected
            };
            return None;
        }
        Some(PlayerCommand {
            revision: controls.revision,
            action,
            expires_in_ms: remaining.as_millis() as u32,
        })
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
    pub(crate) fn queue_command(
        &self,
        player_id: Uuid,
        request: ControlPlayerRequest,
        sender: Uuid,
    ) -> Result<PlayerControls> {
        self.opened
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values_mut()
            .filter_map(|row| row.player.as_mut())
            .find(|player| player.id == player_id)
            .ok_or_else(|| PrismError::NotFound("Player unavailable".into()))?
            .queue(request, sender, Instant::now())
    }

    pub(crate) fn report_player(
        &self,
        session_id: Uuid,
        update: ReportPlayerRequest,
        checked: Option<SenderCheck>,
    ) -> Result<Option<PlayerCommand>> {
        let mut opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(player) = opened
            .get_mut(&session_id)
            .and_then(|row| row.player.as_mut())
        else {
            return Err(PrismError::NotFound("Player unavailable".into()));
        };
        Ok(player.report(update, Instant::now(), checked))
    }

    pub(crate) fn active_players(
        &self,
        scope: ProfileScope,
        active_transcodes: &std::collections::HashSet<Uuid>,
    ) -> Vec<(PlayerSource, PlayerSnapshot, Option<PlayerControls>)> {
        let opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let cutoff = Utc::now() - TimeDelta::hours(FORGET_AFTER_HOURS);
        let now = Instant::now();
        opened
            .values()
            .filter_map(|row| {
                let player = row.player.as_ref()?;
                let snapshot = player.active(now)?;
                if row.last_used() <= cutoff
                    || row.failure().is_some()
                    || (row.delivery == "transcode" && !active_transcodes.contains(&row.session_id))
                {
                    return None;
                }
                Some((
                    row.player_source(scope)?,
                    snapshot,
                    player.controls.map(|controls| controls.snapshot(now)),
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_protocol::PlayerState;

    #[test]
    fn expired_commands_and_withdrawn_revisions_do_not_follow_reconnected_players() {
        let now = Instant::now();
        let sender = prism_core::new_id();
        let mut player = PlayerPresence::default();
        let sample = ReportPlayerRequest {
            sequence: 1,
            playback: Some(PlayerSnapshot {
                state: PlayerState::Playing,
                position_ms: 1000,
            }),
            transport: Some(PlayerTransport::Queue {
                previous: false,
                next: true,
            }),
            acknowledgement: None,
        };
        player.report(sample, now, None);
        let request = |revision| ControlPlayerRequest {
            revision,
            observed_at_ms: Utc::now().timestamp_millis(),
            action: PlayerAction::Next,
        };
        let queued = player
            .queue(request(player.controls.unwrap().revision), sender, now)
            .unwrap();
        let check = || {
            Some(SenderCheck {
                revision: queued.revision,
                allowed: true,
            })
        };
        let later = now + COMMAND_TTL;
        assert!(player
            .report(
                ReportPlayerRequest {
                    sequence: 2,
                    ..sample
                },
                later,
                check()
            )
            .is_none());
        assert_eq!(
            player.controls.unwrap().status(later),
            PlayerCommandStatus::Expired
        );
        let second = player
            .queue(request(queued.revision), sender, later)
            .unwrap();
        assert!(player
            .report(
                ReportPlayerRequest {
                    sequence: 3,
                    ..sample
                },
                later,
                check()
            )
            .is_none());
        player.revoke_sender(&[sender]);
        assert_eq!(
            player.controls.unwrap().status(later),
            PlayerCommandStatus::Rejected
        );
        player.report(
            ReportPlayerRequest {
                sequence: 4,
                playback: None,
                ..sample
            },
            later,
            None,
        );
        player.report(
            ReportPlayerRequest {
                sequence: 5,
                ..sample
            },
            later,
            None,
        );
        assert!(player
            .queue(request(second.revision), sender, later)
            .is_err());
    }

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
            transport: None,
            acknowledgement: None,
        };
        assert_eq!(player.active(now), None);
        player.report(update, now, None);
        player.report(update, now + Duration::from_secs(20), None);
        assert_eq!(player.active(now + Duration::from_secs(29)), playback);
        assert_eq!(player.active(now + PLAYER_TTL), None);
        player.report(
            ReportPlayerRequest {
                sequence: 4,
                playback: None,
                ..update
            },
            now,
            None,
        );
        player.report(
            ReportPlayerRequest {
                sequence: 3,
                ..update
            },
            now,
            None,
        );
        assert_eq!(player.active(now), None);
    }
}
