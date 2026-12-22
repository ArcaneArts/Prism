use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{TimeDelta, Utc};
use prism_core::{PrismError, Result};
use prism_db::repos::{playback::PlayerSource, profiles::ProfileScope};
use prism_protocol::{
    ControlPlayerRequest, PausedQueue, PlayerAction, PlayerCommand, PlayerCommandStatus,
    PlayerControls, PlayerSnapshot, PlayerState, PlayerTransport, ReportPlayerRequest,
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
            PlayerAction::Play
            | PlayerAction::Pause
            | PlayerAction::Seek { .. }
            | PlayerAction::Release { .. } => true,
        }
    }

    fn snapshot(self, now: Instant, can_move: bool) -> PlayerControls {
        PlayerControls {
            revision: self.revision,
            observed_at_ms: Utc::now().timestamp_millis(),
            transport: self.transport,
            status: self.status(now),
            can_move,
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
    paused_queue: Option<Arc<PausedQueue>>,
}

pub(crate) struct QueueOffer {
    pub source: PlayerSource,
    pub revision: Uuid,
    pub position_ms: u64,
    pub queue: Arc<PausedQueue>,
}

impl Default for PlayerPresence {
    fn default() -> Self {
        Self {
            id: prism_core::new_id(),
            sequence: 0,
            latest: None,
            controls: None,
            paused_queue: None,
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
        Ok(controls.snapshot(now, self.paused_queue.is_some()))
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
        let previous = self.active(now);
        let queue_changed = self.paused_queue.as_deref() != update.paused_queue.as_ref();
        let playback_changed = self.paused_queue.is_some()
            && match (previous, update.playback) {
                (Some(previous), Some(current))
                    if update.paused_queue.is_some()
                        && previous.state == PlayerState::Paused
                        && current.state == PlayerState::Paused =>
                {
                    previous.position_ms.abs_diff(current.position_ms) > 50
                }
                (Some(previous), Some(current)) => previous != current,
                (None, None) => false,
                _ => true,
            };
        let changed = queue_changed || playback_changed;
        if changed {
            self.paused_queue = update.paused_queue.map(Arc::new);
            if let Some(controls) = &mut self.controls {
                match controls.state {
                    CommandState::Pending {
                        action: PlayerAction::Release { .. },
                        ..
                    } => {
                        controls.state = CommandState::Rejected;
                    }
                    CommandState::Pending { .. } => {}
                    _ => controls.revision = prism_core::new_id(),
                }
            }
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
    pub(crate) fn queue_offer(&self, scope: ProfileScope, player_id: Uuid) -> Option<QueueOffer> {
        let opened = self
            .opened
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Instant::now();
        opened.values().find_map(|row| {
            let player = row.player.as_ref()?;
            if player.id != player_id || row.failure().is_some() {
                return None;
            }
            Some(QueueOffer {
                source: row.player_source(scope)?,
                revision: player.controls?.revision,
                position_ms: player.active(now)?.position_ms,
                queue: player.paused_queue.clone()?,
            })
        })
    }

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
                    player
                        .controls
                        .map(|controls| controls.snapshot(now, player.paused_queue.is_some())),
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
            paused_queue: None,
        };
        player.report(sample.clone(), now, None);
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
                    ..sample.clone()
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
                    ..sample.clone()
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
                ..sample.clone()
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
            paused_queue: None,
        };
        assert_eq!(player.active(now), None);
        player.report(update.clone(), now, None);
        player.report(update.clone(), now + Duration::from_secs(20), None);
        assert_eq!(player.active(now + Duration::from_secs(29)), playback);
        assert_eq!(player.active(now + PLAYER_TTL), None);
        player.report(
            ReportPlayerRequest {
                sequence: 4,
                playback: None,
                ..update.clone()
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

    #[test]
    fn paused_release_survives_small_position_drift_but_not_a_real_change() {
        let now = Instant::now();
        let sender = prism_core::new_id();
        let destination = prism_core::new_id();
        let queue_item = prism_core::new_id();
        let paused_queue = PausedQueue {
            item_ids: vec![queue_item],
            current_index: 0,
            shuffle: false,
            repeat: prism_protocol::QueueRepeat::Off,
            rate_percent: 100,
            skip_silence: false,
        };
        let report = |sequence, position_ms| ReportPlayerRequest {
            sequence,
            playback: Some(PlayerSnapshot {
                state: PlayerState::Paused,
                position_ms,
            }),
            transport: Some(PlayerTransport::Queue {
                previous: false,
                next: false,
            }),
            acknowledgement: None,
            paused_queue: Some(paused_queue.clone()),
        };
        let mut player = PlayerPresence::default();
        player.report(report(1, 1000), now, None);
        let queued = player
            .queue(
                ControlPlayerRequest {
                    revision: player.controls.unwrap().revision,
                    observed_at_ms: Utc::now().timestamp_millis(),
                    action: PlayerAction::Release {
                        destination_player_id: destination,
                    },
                },
                sender,
                now,
            )
            .unwrap();
        let checked = || {
            Some(SenderCheck {
                revision: queued.revision,
                allowed: true,
            })
        };
        let command = player.report(report(2, 1049), now, checked());
        assert!(matches!(
            command,
            Some(PlayerCommand {
                action: PlayerAction::Release { .. },
                ..
            })
        ));
        assert_eq!(
            player.controls.unwrap().status(now),
            PlayerCommandStatus::Pending
        );

        player.report(report(3, 1100), now, checked());
        assert_eq!(
            player.controls.unwrap().status(now),
            PlayerCommandStatus::Rejected
        );
    }
}
