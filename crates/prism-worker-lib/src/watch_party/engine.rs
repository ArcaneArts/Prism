//! Pure, I/O-free Watch Together room state machine.
//!
//! The worker owns the room clock. All times are server wall-clock Unix milliseconds passed in by
//! the caller (`now`), which keeps the engine deterministic and property-testable.
//!
//! * **Buffer barriers:** play (from idle/paused/ended), every seek, and any member stall open a
//!   new barrier epoch. Members seek to the barrier position paused and answer
//!   `buffer_state { epoch, ready: true }`. Only when **every connected member** is ready does the
//!   room (re)start, at a common anchor instant `start_lead_ms` in the future so the `state`
//!   broadcast reaches everyone before playback begins.
//! * **Drift correction:** members report `(position, sampled_server_time)`. The engine compares
//!   against the authoritative projection and answers with a gentle `playbackRate` nudge
//!   (bounded by `max_nudge`) that absorbs the drift over `correction_horizon_ms`; only when the
//!   drift exceeds `hard_seek_ms` does it ask for a hard seek.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use prism_protocol::{
    WatchPartyClientMessage, WatchPartyControlMode, WatchPartyMemberDto, WatchPartyRole,
    WatchPartyStateDto, WatchPartyStatus,
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncConfig {
    /// Delay between barrier completion and the shared playback start instant.
    pub start_lead_ms: i64,
    /// Drift magnitude treated as "in sync" (rate 1.0).
    pub deadband_ms: i64,
    /// Maximum relative playback-rate change (0.05 = ±5%).
    pub max_nudge: f32,
    /// Time over which a nudge aims to absorb the measured drift.
    pub correction_horizon_ms: f64,
    /// Drift beyond which members hard-seek instead of nudging.
    pub hard_seek_ms: i64,
    /// A barrier that has waited this long proceeds without the members still not ready.
    pub barrier_timeout_ms: i64,
    /// How close to the end an `ended` report must be to end the room.
    pub end_tolerance_ms: i64,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            start_lead_ms: 400,
            deadband_ms: 40,
            max_nudge: 0.05,
            correction_horizon_ms: 1500.0,
            hard_seek_ms: 2500,
            barrier_timeout_ms: 30_000,
            end_tolerance_ms: 2_000,
        }
    }
}

/// Result of a drift computation for one member.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Correction {
    pub drift_ms: i64,
    pub playback_rate: f32,
    pub hard_seek: bool,
}

/// Rate nudge for a member that is `drift_ms` ahead (positive) or behind (negative).
pub fn compute_correction(drift_ms: i64, cfg: &SyncConfig) -> Correction {
    if drift_ms.abs() > cfg.hard_seek_ms {
        return Correction {
            drift_ms,
            playback_rate: 1.0,
            hard_seek: true,
        };
    }
    if drift_ms.abs() <= cfg.deadband_ms {
        return Correction {
            drift_ms,
            playback_rate: 1.0,
            hard_seek: false,
        };
    }
    let nudge = (drift_ms as f64 / cfg.correction_horizon_ms)
        .clamp(-cfg.max_nudge as f64, cfg.max_nudge as f64);
    Correction {
        drift_ms,
        playback_rate: (1.0 - nudge) as f32,
        hard_seek: false,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    BroadcastState,
    BroadcastMembers,
    Correct {
        user: Uuid,
        drift_ms: i64,
        playback_rate: f32,
        hard_seek_to_ms: Option<i64>,
    },
    Error {
        user: Uuid,
        code: &'static str,
        message: String,
    },
    /// The authoritative snapshot changed; persist it.
    Persist,
    /// Append to the room event log.
    Log {
        user: Option<Uuid>,
        event_type: &'static str,
        position_ms: Option<i64>,
    },
    /// Everyone left; the room should be closed.
    Close,
}

#[derive(Debug, Clone)]
struct Member {
    display_name: String,
    joined_seq: u64,
    joined_at: DateTime<Utc>,
    connections: u32,
    ready_epoch: Option<u64>,
    last_position_ms: Option<i64>,
    drift_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct RoomEngine {
    cfg: SyncConfig,
    host: Uuid,
    control_mode: WatchPartyControlMode,
    status: WatchPartyStatus,
    position_ms: i64,
    anchor_ms: i64,
    rate: f32,
    epoch: u64,
    resume_after_barrier: bool,
    barrier_started_ms: i64,
    version: u64,
    duration_ms: Option<i64>,
    members: BTreeMap<Uuid, Member>,
    next_seq: u64,
    closed: bool,
}

impl RoomEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cfg: SyncConfig,
        host: Uuid,
        host_name: &str,
        control_mode: WatchPartyControlMode,
        start_position_ms: i64,
        duration_ms: Option<i64>,
        now_ms: i64,
    ) -> Self {
        let mut engine = Self {
            cfg,
            host,
            control_mode,
            status: WatchPartyStatus::Idle,
            position_ms: 0,
            anchor_ms: now_ms,
            rate: 1.0,
            epoch: 0,
            resume_after_barrier: false,
            barrier_started_ms: now_ms,
            version: 1,
            duration_ms: duration_ms.filter(|d| *d > 0),
            members: BTreeMap::new(),
            next_seq: 0,
            closed: false,
        };
        engine.position_ms = engine.clamp_position(start_position_ms);
        engine.insert_member(host, host_name, Utc::now());
        engine
    }

    /// Rebuilds a room from its persisted snapshot after a worker restart. A room that was
    /// playing or buffering resumes *paused* at the stored position (nobody is connected yet).
    #[allow(clippy::too_many_arguments)]
    pub fn restore(
        cfg: SyncConfig,
        host: Uuid,
        control_mode: WatchPartyControlMode,
        status: WatchPartyStatus,
        position_ms: i64,
        version: u64,
        duration_ms: Option<i64>,
        members: &[(Uuid, String, DateTime<Utc>)],
        now_ms: i64,
    ) -> Self {
        let status = match status {
            WatchPartyStatus::Playing | WatchPartyStatus::Buffering => WatchPartyStatus::Paused,
            other => other,
        };
        let mut engine = Self {
            cfg,
            host,
            control_mode,
            status,
            position_ms: 0,
            anchor_ms: now_ms,
            rate: 1.0,
            epoch: 0,
            resume_after_barrier: false,
            barrier_started_ms: now_ms,
            version: version.max(1),
            duration_ms: duration_ms.filter(|d| *d > 0),
            members: BTreeMap::new(),
            next_seq: 0,
            closed: status == WatchPartyStatus::Closed,
        };
        engine.position_ms = engine.clamp_position(position_ms);
        for (user, name, joined_at) in members {
            engine.insert_member(*user, name, *joined_at);
        }
        if !engine.members.contains_key(&engine.host) {
            if let Some(first) = engine.earliest_member() {
                engine.host = first;
            }
        }
        engine
    }

    fn insert_member(&mut self, user: Uuid, name: &str, joined_at: DateTime<Utc>) {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.members.entry(user).or_insert(Member {
            display_name: name.to_string(),
            joined_seq: seq,
            joined_at,
            connections: 0,
            ready_epoch: None,
            last_position_ms: None,
            drift_ms: None,
        });
    }

    fn earliest_member(&self) -> Option<Uuid> {
        self.members
            .iter()
            .min_by_key(|(_, m)| m.joined_seq)
            .map(|(id, _)| *id)
    }

    fn clamp_position(&self, pos: i64) -> i64 {
        let pos = pos.max(0);
        match self.duration_ms {
            Some(d) => pos.min(d),
            None => pos,
        }
    }

    // ---- Accessors -------------------------------------------------------------------------

    pub fn config(&self) -> &SyncConfig {
        &self.cfg
    }
    pub fn status(&self) -> WatchPartyStatus {
        self.status
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub fn host(&self) -> Uuid {
        self.host
    }
    pub fn control_mode(&self) -> WatchPartyControlMode {
        self.control_mode
    }
    pub fn is_closed(&self) -> bool {
        self.closed
    }
    pub fn anchor_ms(&self) -> i64 {
        self.anchor_ms
    }
    pub fn is_member(&self, user: Uuid) -> bool {
        self.members.contains_key(&user)
    }
    pub fn membership_sequence(&self, user: Uuid) -> Option<u64> {
        self.members.get(&user).map(|member| member.joined_seq)
    }
    pub fn member_count(&self) -> usize {
        self.members.len()
    }
    pub fn connected_members(&self) -> Vec<Uuid> {
        self.members
            .iter()
            .filter(|(_, m)| m.connections > 0)
            .map(|(id, _)| *id)
            .collect()
    }
    pub fn is_ready(&self, user: Uuid) -> bool {
        self.members
            .get(&user)
            .is_some_and(|m| m.ready_epoch == Some(self.epoch))
    }

    /// Authoritative media position at server time `at`.
    pub fn projected_position(&self, at_ms: i64) -> i64 {
        if self.status != WatchPartyStatus::Playing {
            return self.position_ms;
        }
        let elapsed = (at_ms - self.anchor_ms).max(0) as f64 * self.rate as f64;
        self.clamp_position(self.position_ms + elapsed.round() as i64)
    }

    pub fn waiting_for(&self) -> Vec<Uuid> {
        if self.status != WatchPartyStatus::Buffering {
            return Vec::new();
        }
        self.members
            .iter()
            .filter(|(_, m)| m.connections > 0 && m.ready_epoch != Some(self.epoch))
            .map(|(id, _)| *id)
            .collect()
    }

    pub fn state(&self) -> WatchPartyStateDto {
        WatchPartyStateDto {
            status: self.status,
            position_ms: self.position_ms,
            anchor_server_time_ms: self.anchor_ms,
            playback_rate: self.rate,
            barrier_epoch: self.epoch,
            resume_after_barrier: self.resume_after_barrier,
            waiting_for: self.waiting_for(),
            version: self.version,
            control_mode: self.control_mode,
            host_user_id: self.host,
        }
    }

    pub fn members(&self) -> Vec<WatchPartyMemberDto> {
        let mut out: Vec<_> = self
            .members
            .iter()
            .map(|(id, m)| WatchPartyMemberDto {
                user_id: *id,
                display_name: m.display_name.clone(),
                role: if *id == self.host {
                    WatchPartyRole::Host
                } else {
                    WatchPartyRole::Member
                },
                connected: m.connections > 0,
                ready: m.ready_epoch == Some(self.epoch),
                last_position_ms: m.last_position_ms,
                drift_ms: m.drift_ms,
                joined_at: m.joined_at,
            })
            .collect();
        out.sort_by_key(|m| self.members[&m.user_id].joined_seq);
        out
    }

    fn can_control(&self, user: Uuid) -> bool {
        self.members.contains_key(&user)
            && (user == self.host || self.control_mode == WatchPartyControlMode::Open)
    }

    fn bump(&mut self, fx: &mut Vec<Effect>) {
        self.version += 1;
        fx.push(Effect::BroadcastState);
        fx.push(Effect::Persist);
    }

    fn open_barrier(&mut self, position_ms: i64, resume: bool, now_ms: i64, fx: &mut Vec<Effect>) {
        self.position_ms = self.clamp_position(position_ms);
        self.anchor_ms = now_ms;
        self.status = WatchPartyStatus::Buffering;
        self.resume_after_barrier = resume;
        self.epoch += 1;
        self.barrier_started_ms = now_ms;
        for m in self.members.values_mut() {
            m.drift_ms = None;
        }
        self.bump(fx);
        fx.push(Effect::BroadcastMembers);
        // A room with nobody connected cannot complete a barrier until someone connects.
        self.try_complete_barrier(now_ms, false, fx);
    }

    /// Completes the barrier when every connected member is ready (or, when `force`, when at
    /// least one is ready and the timeout elapsed).
    fn try_complete_barrier(&mut self, now_ms: i64, force: bool, fx: &mut Vec<Effect>) {
        if self.status != WatchPartyStatus::Buffering {
            return;
        }
        let connected: Vec<&Member> = self
            .members
            .values()
            .filter(|m| m.connections > 0)
            .collect();
        if connected.is_empty() {
            return;
        }
        let ready = connected
            .iter()
            .filter(|m| m.ready_epoch == Some(self.epoch))
            .count();
        let complete = ready == connected.len() || (force && ready > 0);
        if !complete {
            return;
        }
        if self.resume_after_barrier {
            self.status = WatchPartyStatus::Playing;
            self.anchor_ms = now_ms + self.cfg.start_lead_ms;
            fx.push(Effect::Log {
                user: None,
                event_type: "play",
                position_ms: Some(self.position_ms),
            });
        } else {
            self.status = WatchPartyStatus::Paused;
            self.anchor_ms = now_ms;
        }
        self.resume_after_barrier = false;
        self.bump(fx);
        fx.push(Effect::BroadcastMembers);
    }

    // ---- Membership & presence --------------------------------------------------------------

    pub fn add_member(&mut self, user: Uuid, name: &str, now_ms: i64) -> Vec<Effect> {
        let _ = now_ms;
        let mut fx = Vec::new();
        if self.closed {
            return fx;
        }
        if let Some(m) = self.members.get_mut(&user) {
            m.display_name = name.to_string();
        } else {
            self.insert_member(user, name, Utc::now());
        }
        fx.push(Effect::BroadcastMembers);
        fx
    }

    pub fn remove_member(&mut self, user: Uuid, now_ms: i64) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.members.remove(&user).is_none() {
            return fx;
        }
        fx.push(Effect::Log {
            user: Some(user),
            event_type: "leave",
            position_ms: None,
        });
        if self.members.is_empty() {
            self.closed = true;
            self.status = WatchPartyStatus::Closed;
            self.bump(&mut fx);
            fx.push(Effect::Close);
            return fx;
        }
        if user == self.host {
            self.host = self.earliest_member().expect("non-empty");
            self.bump(&mut fx);
        }
        fx.push(Effect::BroadcastMembers);
        self.try_complete_barrier(now_ms, false, &mut fx);
        if self.status == WatchPartyStatus::Buffering {
            fx.push(Effect::BroadcastState);
        }
        fx
    }

    pub fn connect(&mut self, user: Uuid, now_ms: i64) -> Vec<Effect> {
        let _ = now_ms;
        let mut fx = Vec::new();
        let Some(m) = self.members.get_mut(&user) else {
            return fx;
        };
        m.connections += 1;
        fx.push(Effect::BroadcastMembers);
        if self.status == WatchPartyStatus::Buffering {
            // A new participant joins the in-progress barrier; others learn whom we wait for.
            fx.push(Effect::BroadcastState);
        }
        fx
    }

    pub fn disconnect(&mut self, user: Uuid, now_ms: i64) -> Vec<Effect> {
        let mut fx = Vec::new();
        let Some(m) = self.members.get_mut(&user) else {
            return fx;
        };
        m.connections = m.connections.saturating_sub(1);
        if m.connections == 0 {
            m.drift_ms = None;
            m.ready_epoch = None;
        }
        fx.push(Effect::BroadcastMembers);
        self.try_complete_barrier(now_ms, false, &mut fx);
        if self.status == WatchPartyStatus::Buffering {
            fx.push(Effect::BroadcastState);
        }
        fx
    }

    // ---- Client messages --------------------------------------------------------------------

    pub fn handle(
        &mut self,
        user: Uuid,
        msg: &WatchPartyClientMessage,
        now_ms: i64,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.closed || !self.members.contains_key(&user) {
            fx.push(Effect::Error {
                user,
                code: "not_member",
                message: "you are not in this watch party".into(),
            });
            return fx;
        }
        use WatchPartyClientMessage as M;
        let denied = |fx: &mut Vec<Effect>| {
            fx.push(Effect::Error {
                user,
                code: "forbidden",
                message: "only the host controls playback in this watch party".into(),
            })
        };
        match msg {
            M::Play => {
                if !self.can_control(user) {
                    denied(&mut fx);
                    return fx;
                }
                match self.status {
                    WatchPartyStatus::Playing => {}
                    WatchPartyStatus::Buffering => {
                        if !self.resume_after_barrier {
                            self.resume_after_barrier = true;
                            self.bump(&mut fx);
                        }
                    }
                    WatchPartyStatus::Ended => self.open_barrier(0, true, now_ms, &mut fx),
                    _ => self.open_barrier(self.position_ms, true, now_ms, &mut fx),
                }
                fx.push(Effect::Log {
                    user: Some(user),
                    event_type: "play_requested",
                    position_ms: Some(self.position_ms),
                });
            }
            M::Pause { .. } => {
                if !self.can_control(user) {
                    denied(&mut fx);
                    return fx;
                }
                match self.status {
                    WatchPartyStatus::Playing => {
                        self.position_ms = self.projected_position(now_ms);
                        self.anchor_ms = now_ms;
                        self.status = WatchPartyStatus::Paused;
                        self.bump(&mut fx);
                    }
                    WatchPartyStatus::Buffering if self.resume_after_barrier => {
                        self.resume_after_barrier = false;
                        self.bump(&mut fx);
                    }
                    _ => {}
                }
                fx.push(Effect::Log {
                    user: Some(user),
                    event_type: "pause",
                    position_ms: Some(self.position_ms),
                });
            }
            M::Seek { position_ms } => {
                if !self.can_control(user) {
                    denied(&mut fx);
                    return fx;
                }
                let resume = match self.status {
                    WatchPartyStatus::Playing => true,
                    WatchPartyStatus::Buffering => self.resume_after_barrier,
                    _ => false,
                };
                self.open_barrier(*position_ms, resume, now_ms, &mut fx);
                fx.push(Effect::Log {
                    user: Some(user),
                    event_type: "seek",
                    position_ms: Some(self.position_ms),
                });
            }
            M::BufferState {
                epoch,
                ready,
                position_ms,
            } => {
                if let Some(m) = self.members.get_mut(&user) {
                    m.last_position_ms = Some(*position_ms);
                }
                if *epoch != self.epoch {
                    return fx; // stale ack for an older barrier
                }
                if *ready {
                    let changed = self
                        .members
                        .get(&user)
                        .is_some_and(|m| m.ready_epoch != Some(self.epoch));
                    if let Some(m) = self.members.get_mut(&user) {
                        m.ready_epoch = Some(self.epoch);
                    }
                    if changed && self.status == WatchPartyStatus::Buffering {
                        fx.push(Effect::BroadcastMembers);
                        let before = self.version;
                        self.try_complete_barrier(now_ms, false, &mut fx);
                        if self.version == before {
                            // Still waiting: refresh `waiting_for` for everyone.
                            fx.push(Effect::BroadcastState);
                        }
                    }
                } else {
                    if let Some(m) = self.members.get_mut(&user) {
                        m.ready_epoch = None;
                    }
                    if self.status == WatchPartyStatus::Playing && now_ms >= self.anchor_ms {
                        // Member stalled mid-playback: everyone waits for them at the current point.
                        let pos = self.projected_position(now_ms);
                        fx.push(Effect::Log {
                            user: Some(user),
                            event_type: "stall",
                            position_ms: Some(pos),
                        });
                        self.open_barrier(pos, true, now_ms, &mut fx);
                    } else if self.status == WatchPartyStatus::Buffering {
                        fx.push(Effect::BroadcastMembers);
                        fx.push(Effect::BroadcastState);
                    }
                }
            }
            M::Report {
                position_ms,
                playing,
                sampled_server_time_ms,
                ..
            } => {
                let sampled = (*sampled_server_time_ms).min(now_ms);
                if let Some(m) = self.members.get_mut(&user) {
                    m.last_position_ms = Some(*position_ms);
                }
                if self.status != WatchPartyStatus::Playing || sampled < self.anchor_ms {
                    if let Some(m) = self.members.get_mut(&user) {
                        m.drift_ms = None;
                    }
                    return fx;
                }
                let expected = self.projected_position(sampled);
                let drift = position_ms - expected;
                if let Some(m) = self.members.get_mut(&user) {
                    m.drift_ms = Some(drift);
                }
                let c = compute_correction(drift, &self.cfg);
                if !*playing && drift.abs() <= self.cfg.hard_seek_ms {
                    // Paused locally while the room plays (e.g. autoplay blocked): nudging cannot
                    // help; snap to the live position.
                    fx.push(Effect::Correct {
                        user,
                        drift_ms: drift,
                        playback_rate: 1.0,
                        hard_seek_to_ms: Some(self.projected_position(now_ms)),
                    });
                    return fx;
                }
                fx.push(Effect::Correct {
                    user,
                    drift_ms: drift,
                    playback_rate: c.playback_rate,
                    hard_seek_to_ms: c.hard_seek.then(|| self.projected_position(now_ms)),
                });
            }
            M::SetControlMode { mode } => {
                if user != self.host {
                    fx.push(Effect::Error {
                        user,
                        code: "forbidden",
                        message: "only the host can change controls".into(),
                    });
                    return fx;
                }
                if self.control_mode != *mode {
                    self.control_mode = *mode;
                    self.bump(&mut fx);
                    fx.push(Effect::Log {
                        user: Some(user),
                        event_type: "control_mode",
                        position_ms: None,
                    });
                }
            }
            M::TransferHost { user_id } => {
                if user != self.host {
                    fx.push(Effect::Error {
                        user,
                        code: "forbidden",
                        message: "only the host can transfer hosting".into(),
                    });
                    return fx;
                }
                if !self.members.contains_key(user_id) {
                    fx.push(Effect::Error {
                        user,
                        code: "not_member",
                        message: "that user is not in this watch party".into(),
                    });
                    return fx;
                }
                if *user_id != self.host {
                    self.host = *user_id;
                    self.bump(&mut fx);
                    fx.push(Effect::BroadcastMembers);
                    fx.push(Effect::Log {
                        user: Some(user),
                        event_type: "transfer_host",
                        position_ms: None,
                    });
                }
            }
            M::Ended => {
                if self.status == WatchPartyStatus::Playing {
                    let pos = self.projected_position(now_ms);
                    let near_end = self
                        .duration_ms
                        .map(|d| pos >= d - self.cfg.end_tolerance_ms)
                        .unwrap_or(true);
                    if near_end {
                        self.position_ms = self.duration_ms.unwrap_or(pos);
                        self.anchor_ms = now_ms;
                        self.status = WatchPartyStatus::Ended;
                        self.bump(&mut fx);
                        fx.push(Effect::Log {
                            user: Some(user),
                            event_type: "ended",
                            position_ms: Some(self.position_ms),
                        });
                    }
                }
            }
            M::Ping { .. } | M::Chat { .. } | M::Reaction { .. } => {}
        }
        fx
    }

    /// Periodic housekeeping: barrier timeouts.
    pub fn tick(&mut self, now_ms: i64) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.status == WatchPartyStatus::Buffering
            && now_ms - self.barrier_started_ms >= self.cfg.barrier_timeout_ms
        {
            let before = self.version;
            self.try_complete_barrier(now_ms, true, &mut fx);
            if self.version != before {
                fx.push(Effect::Log {
                    user: None,
                    event_type: "barrier_timeout",
                    position_ms: Some(self.position_ms),
                });
            }
        }
        if self.status == WatchPartyStatus::Playing {
            if let Some(d) = self.duration_ms {
                if self.projected_position(now_ms) >= d {
                    self.position_ms = d;
                    self.anchor_ms = now_ms;
                    self.status = WatchPartyStatus::Ended;
                    self.bump(&mut fx);
                }
            }
        }
        fx
    }

    pub fn close(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        if !self.closed {
            self.closed = true;
            self.status = WatchPartyStatus::Closed;
            self.bump(&mut fx);
            fx.push(Effect::Close);
        }
        fx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use WatchPartyClientMessage as M;

    const T0: i64 = 1_700_000_000_000;

    fn uid(n: u8) -> Uuid {
        Uuid::from_bytes([n; 16])
    }

    fn room_with(members: u8, mode: WatchPartyControlMode) -> RoomEngine {
        let mut e = RoomEngine::new(
            SyncConfig::default(),
            uid(1),
            "host",
            mode,
            0,
            Some(3_600_000),
            T0,
        );
        for i in 2..=members {
            e.add_member(uid(i), &format!("m{i}"), T0);
        }
        for i in 1..=members {
            e.connect(uid(i), T0);
        }
        e
    }

    fn ready(e: &mut RoomEngine, user: Uuid, now: i64) -> Vec<Effect> {
        let epoch = e.epoch();
        e.handle(
            user,
            &M::BufferState {
                epoch,
                ready: true,
                position_ms: 0,
            },
            now,
        )
    }

    #[test]
    fn reconnect_during_a_barrier_requires_fresh_readiness() {
        let mut room = room_with(2, WatchPartyControlMode::HostOnly);
        room.handle(uid(1), &M::Play, T0);
        room.connect(uid(2), T0 + 1);
        ready(&mut room, uid(2), T0 + 2);
        room.disconnect(uid(2), T0 + 3);
        assert!(room.is_ready(uid(2)));
        room.disconnect(uid(2), T0 + 4);
        room.connect(uid(2), T0 + 5);
        ready(&mut room, uid(1), T0 + 6);
        assert_eq!(room.status(), WatchPartyStatus::Buffering);
        assert_eq!(room.state().waiting_for, vec![uid(2)]);
        ready(&mut room, uid(2), T0 + 7);
        assert_eq!(room.status(), WatchPartyStatus::Playing);
    }

    #[test]
    fn play_waits_for_every_member_then_starts_at_common_anchor() {
        let mut e = room_with(3, WatchPartyControlMode::HostOnly);
        e.handle(uid(1), &M::Play, T0);
        assert_eq!(e.status(), WatchPartyStatus::Buffering);
        assert_eq!(e.waiting_for().len(), 3);
        ready(&mut e, uid(1), T0 + 10);
        ready(&mut e, uid(2), T0 + 20);
        assert_eq!(
            e.status(),
            WatchPartyStatus::Buffering,
            "member 3 is not ready yet"
        );
        assert_eq!(e.waiting_for(), vec![uid(3)]);
        ready(&mut e, uid(3), T0 + 5_000);
        assert_eq!(e.status(), WatchPartyStatus::Playing);
        assert_eq!(e.anchor_ms(), T0 + 5_000 + e.config().start_lead_ms);
        assert_eq!(
            e.projected_position(T0 + 5_000),
            0,
            "nobody starts before the anchor"
        );
        assert_eq!(e.projected_position(e.anchor_ms() + 1_000), 1_000);
    }

    #[test]
    fn seek_while_playing_re_barriers_and_resumes() {
        let mut e = room_with(2, WatchPartyControlMode::Open);
        e.handle(uid(2), &M::Play, T0);
        ready(&mut e, uid(1), T0);
        ready(&mut e, uid(2), T0);
        assert_eq!(e.status(), WatchPartyStatus::Playing);
        let epoch = e.epoch();
        e.handle(
            uid(2),
            &M::Seek {
                position_ms: 600_000,
            },
            T0 + 10_000,
        );
        assert_eq!(e.status(), WatchPartyStatus::Buffering);
        assert_eq!(e.epoch(), epoch + 1);
        assert_eq!(e.projected_position(T0 + 20_000), 600_000);
        // A stale ack for the previous epoch does not count.
        e.handle(
            uid(1),
            &M::BufferState {
                epoch,
                ready: true,
                position_ms: 0,
            },
            T0 + 10_100,
        );
        assert!(!e.is_ready(uid(1)));
        ready(&mut e, uid(1), T0 + 10_200);
        ready(&mut e, uid(2), T0 + 10_300);
        assert_eq!(e.status(), WatchPartyStatus::Playing);
        assert_eq!(e.projected_position(e.anchor_ms() + 500), 600_500);
    }

    #[test]
    fn host_only_rejects_member_control_and_open_allows_it() {
        let mut e = room_with(2, WatchPartyControlMode::HostOnly);
        let fx = e.handle(uid(2), &M::Play, T0);
        assert!(matches!(
            fx[0],
            Effect::Error {
                code: "forbidden",
                ..
            }
        ));
        assert_eq!(e.status(), WatchPartyStatus::Idle);
        let fx = e.handle(
            uid(2),
            &M::SetControlMode {
                mode: WatchPartyControlMode::Open,
            },
            T0,
        );
        assert!(matches!(
            fx[0],
            Effect::Error {
                code: "forbidden",
                ..
            }
        ));
        e.handle(
            uid(1),
            &M::SetControlMode {
                mode: WatchPartyControlMode::Open,
            },
            T0,
        );
        e.handle(uid(2), &M::Play, T0);
        assert_eq!(e.status(), WatchPartyStatus::Buffering);
        let fx = e.handle(uid(9), &M::Play, T0);
        assert!(matches!(
            fx[0],
            Effect::Error {
                code: "not_member",
                ..
            }
        ));
    }

    #[test]
    fn pause_freezes_projected_position() {
        let mut e = room_with(1, WatchPartyControlMode::HostOnly);
        e.handle(uid(1), &M::Play, T0);
        ready(&mut e, uid(1), T0);
        let start = e.anchor_ms();
        e.handle(uid(1), &M::Pause { position_ms: None }, start + 12_345);
        assert_eq!(e.status(), WatchPartyStatus::Paused);
        assert_eq!(e.projected_position(start + 99_999), 12_345);
        // Resuming goes through a barrier again.
        e.handle(uid(1), &M::Play, start + 20_000);
        assert_eq!(e.status(), WatchPartyStatus::Buffering);
    }

    #[test]
    fn stall_reopens_barrier_and_disconnect_releases_it() {
        let mut e = room_with(3, WatchPartyControlMode::HostOnly);
        e.handle(uid(1), &M::Play, T0);
        for u in 1..=3 {
            ready(&mut e, uid(u), T0);
        }
        let anchor = e.anchor_ms();
        let epoch = e.epoch();
        e.handle(
            uid(3),
            &M::BufferState {
                epoch,
                ready: false,
                position_ms: 4_000,
            },
            anchor + 4_000,
        );
        assert_eq!(e.status(), WatchPartyStatus::Buffering);
        assert_eq!(e.projected_position(anchor + 9_000), 4_000);
        ready(&mut e, uid(1), anchor + 4_100);
        ready(&mut e, uid(2), anchor + 4_100);
        assert_eq!(e.waiting_for(), vec![uid(3)]);
        // The stalled member drops off: the others proceed.
        e.disconnect(uid(3), anchor + 4_500);
        assert_eq!(e.status(), WatchPartyStatus::Playing);
    }

    #[test]
    fn barrier_timeout_proceeds_without_stragglers() {
        let mut e = room_with(2, WatchPartyControlMode::HostOnly);
        e.handle(uid(1), &M::Play, T0);
        ready(&mut e, uid(1), T0 + 100);
        assert!(e.tick(T0 + 1_000).is_empty());
        let fx = e.tick(T0 + e.config().barrier_timeout_ms + 1);
        assert_eq!(e.status(), WatchPartyStatus::Playing);
        assert!(fx.iter().any(|f| matches!(
            f,
            Effect::Log {
                event_type: "barrier_timeout",
                ..
            }
        )));
    }

    #[test]
    fn host_leaving_transfers_host_and_last_leave_closes() {
        let mut e = room_with(3, WatchPartyControlMode::HostOnly);
        e.remove_member(uid(1), T0);
        assert_eq!(e.host(), uid(2));
        e.remove_member(uid(2), T0);
        assert_eq!(e.host(), uid(3));
        let fx = e.remove_member(uid(3), T0);
        assert!(fx.contains(&Effect::Close));
        assert!(e.is_closed());
    }

    #[test]
    fn report_drift_produces_nudges_and_hard_seeks() {
        let mut e = room_with(2, WatchPartyControlMode::HostOnly);
        e.handle(uid(1), &M::Play, T0);
        ready(&mut e, uid(1), T0);
        ready(&mut e, uid(2), T0);
        let a = e.anchor_ms();
        let report = |pos: i64, at: i64| M::Report {
            position_ms: pos,
            playing: true,
            playback_rate: 1.0,
            sampled_server_time_ms: at,
        };
        let fx = e.handle(uid(2), &report(10_200, a + 10_000), a + 10_050);
        let Effect::Correct {
            drift_ms,
            playback_rate,
            hard_seek_to_ms,
            ..
        } = fx[0]
        else {
            panic!("{fx:?}")
        };
        assert_eq!(drift_ms, 200);
        assert!((0.95..1.0).contains(&playback_rate));
        assert_eq!(hard_seek_to_ms, None);
        let fx = e.handle(uid(2), &report(10_000 - 9_000, a + 10_000), a + 10_050);
        let Effect::Correct {
            hard_seek_to_ms, ..
        } = fx[0]
        else {
            panic!()
        };
        assert_eq!(hard_seek_to_ms, Some(10_050));
        // Reports before the shared start instant never produce corrections.
        assert!(e.handle(uid(2), &report(0, a - 100), a - 50).is_empty());
    }

    #[test]
    fn restore_resumes_paused_and_keeps_members() {
        let joined = Utc::now();
        let e = RoomEngine::restore(
            SyncConfig::default(),
            uid(5),
            WatchPartyControlMode::Open,
            WatchPartyStatus::Playing,
            42_000,
            7,
            Some(100_000),
            &[(uid(1), "a".into(), joined), (uid(2), "b".into(), joined)],
            T0,
        );
        assert_eq!(e.status(), WatchPartyStatus::Paused);
        assert_eq!(e.projected_position(T0 + 50_000), 42_000);
        assert_eq!(
            e.host(),
            uid(1),
            "missing host falls back to the earliest member"
        );
        assert_eq!(e.version(), 7);
    }

    // ---- Property tests ----------------------------------------------------------------------

    #[derive(Debug, Clone)]
    enum Op {
        Play(u8),
        Pause(u8),
        Seek(u8, i64),
        Ready(u8),
        Unready(u8),
        Connect(u8),
        Disconnect(u8),
        Join(u8),
        Leave(u8),
        Tick,
        Mode(u8, bool),
        Transfer(u8, u8),
        Report(u8, i64),
        Advance(i64),
    }

    fn op() -> impl Strategy<Value = Op> {
        let u = 1u8..=5;
        prop_oneof![
            u.clone().prop_map(Op::Play),
            u.clone().prop_map(Op::Pause),
            (u.clone(), -1_000i64..4_000_000).prop_map(|(a, b)| Op::Seek(a, b)),
            u.clone().prop_map(Op::Ready),
            u.clone().prop_map(Op::Ready),
            u.clone().prop_map(Op::Ready),
            u.clone().prop_map(Op::Unready),
            u.clone().prop_map(Op::Connect),
            u.clone().prop_map(Op::Disconnect),
            u.clone().prop_map(Op::Join),
            u.clone().prop_map(Op::Leave),
            Just(Op::Tick),
            (u.clone(), any::<bool>()).prop_map(|(a, b)| Op::Mode(a, b)),
            (u.clone(), u.clone()).prop_map(|(a, b)| Op::Transfer(a, b)),
            (u.clone(), -5_000i64..5_000).prop_map(|(a, b)| Op::Report(a, b)),
            (0i64..40_000).prop_map(Op::Advance),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// Core safety invariants under arbitrary interleavings of joins, disconnects, control
        /// messages, readiness acks, timeouts and time.
        #[test]
        fn room_invariants_hold(ops in proptest::collection::vec(op(), 1..120)) {
            let mut now = T0;
            let mut e = RoomEngine::new(SyncConfig::default(), uid(1), "host", WatchPartyControlMode::HostOnly, 0, Some(3_600_000), now);
            e.connect(uid(1), now);
            for op in ops {
                if e.is_closed() { break; }
                let status_before = e.status();
                let version_before = e.version();
                let epoch_before = e.epoch();
                let host_before = e.host();
                let mode_before = e.control_mode();
                let fx = match op.clone() {
                    Op::Play(u) => e.handle(uid(u), &M::Play, now),
                    Op::Pause(u) => e.handle(uid(u), &M::Pause { position_ms: None }, now),
                    Op::Seek(u, p) => e.handle(uid(u), &M::Seek { position_ms: p }, now),
                    Op::Ready(u) => { let ep = e.epoch(); e.handle(uid(u), &M::BufferState { epoch: ep, ready: true, position_ms: 0 }, now) }
                    Op::Unready(u) => { let ep = e.epoch(); e.handle(uid(u), &M::BufferState { epoch: ep, ready: false, position_ms: 0 }, now) }
                    Op::Connect(u) => e.connect(uid(u), now),
                    Op::Disconnect(u) => e.disconnect(uid(u), now),
                    Op::Join(u) => e.add_member(uid(u), "x", now),
                    Op::Leave(u) => e.remove_member(uid(u), now),
                    Op::Tick => e.tick(now),
                    Op::Mode(u, open) => e.handle(uid(u), &M::SetControlMode { mode: if open { WatchPartyControlMode::Open } else { WatchPartyControlMode::HostOnly } }, now),
                    Op::Transfer(a, b) => e.handle(uid(a), &M::TransferHost { user_id: uid(b) }, now),
                    Op::Report(u, d) => { let p = e.projected_position(now) + d; e.handle(uid(u), &M::Report { position_ms: p, playing: true, playback_rate: 1.0, sampled_server_time_ms: now }, now) }
                    Op::Advance(ms) => { now += ms; e.tick(now) }
                };

                // Versions are monotonic and change exactly when a state broadcast is emitted.
                prop_assert!(e.version() >= version_before);
                if e.version() != version_before {
                    prop_assert!(fx.contains(&Effect::BroadcastState));
                    prop_assert!(fx.contains(&Effect::Persist));
                }
                prop_assert!(e.epoch() >= epoch_before);

                // Entering Playing from a barrier requires every connected member to be ready
                // (unless a barrier timeout forced it, which needs at least one ready member).
                if status_before == WatchPartyStatus::Buffering && e.status() == WatchPartyStatus::Playing {
                    let connected = e.connected_members();
                    prop_assert!(!connected.is_empty());
                    let forced = fx.iter().any(|f| matches!(f, Effect::Log { event_type: "barrier_timeout", .. }));
                    if forced {
                        prop_assert!(connected.iter().any(|u| e.is_ready(*u)));
                    } else {
                        prop_assert!(connected.iter().all(|u| e.is_ready(*u)), "started before everyone was buffered");
                    }
                    prop_assert!(e.anchor_ms() >= now, "playback anchor never in the past");
                }
                // Playing is only ever entered through a barrier.
                if status_before != WatchPartyStatus::Playing && status_before != WatchPartyStatus::Buffering {
                    prop_assert!(e.status() != WatchPartyStatus::Playing);
                }
                // Positions stay inside the media.
                let p = e.projected_position(now + 1_000_000);
                prop_assert!((0..=3_600_000).contains(&p));
                // The host is always a member of a non-empty room.
                if !e.is_closed() {
                    prop_assert!(e.is_member(e.host()));
                }
                // Only the host (or anyone in open mode) changes playback; only the host changes
                // control mode or transfers hosting.
                let actor = match op {
                    Op::Play(u) | Op::Pause(u) | Op::Seek(u, _) => Some(u),
                    _ => None,
                };
                if let Some(u) = actor {
                    if uid(u) != host_before && mode_before == WatchPartyControlMode::HostOnly {
                        prop_assert_eq!(e.version(), version_before);
                    }
                }
                if let Op::Mode(u, _) | Op::Transfer(u, _) = op {
                    if uid(u) != host_before {
                        prop_assert_eq!(e.version(), version_before);
                    }
                }
                // `waiting_for` lists only connected, unready members.
                for w in e.state().waiting_for {
                    prop_assert!(e.connected_members().contains(&w) && !e.is_ready(w));
                }
            }
        }

        /// Drift convergence: a member starting up to ±2 s off, reporting every 250–600 ms with
        /// 0–250 ms of one-way latency and ±10 ms clock-sampling jitter, applying each nudge when
        /// it arrives, ends within 300 ms quickly and settles near the deadband without hard
        /// seeks or oscillation.
        #[test]
        fn drift_correction_converges_under_latency(
            initial in -2_000i64..2_000,
            interval in 250i64..600,
            latency in 0i64..250,
            jitter in proptest::collection::vec(-10i64..10, 220),
        ) {
            let cfg = SyncConfig::default();
            let mut e = room_with(2, WatchPartyControlMode::HostOnly);
            e.handle(uid(1), &M::Play, T0);
            ready(&mut e, uid(1), T0);
            ready(&mut e, uid(2), T0);
            let anchor = e.anchor_ms();

            // Simulated member clock: local media position advances at `rate`.
            let mut t = anchor;
            let mut pos = initial as f64;
            let mut rate = 1.0f64;
            let mut pending: Vec<(i64, f32, Option<i64>)> = Vec::new();
            let mut within_300_at: Option<i64> = None;
            let mut worst_after = 0i64;
            for (i, j) in jitter.iter().enumerate() {
                let next = t + interval;
                // Advance time in 10 ms steps, applying corrections when they "arrive".
                while t < next {
                    pending.retain(|(at, r, seek)| {
                        if *at <= t {
                            rate = *r as f64;
                            if let Some(s) = seek { pos = *s as f64 + (t - *at) as f64; }
                            false
                        } else { true }
                    });
                    t += 10;
                    pos += 10.0 * rate;
                }
                let drift_true = pos.round() as i64 - e.projected_position(t);
                if drift_true.abs() < 300 && within_300_at.is_none() { within_300_at = Some(t - anchor); }
                if within_300_at.is_some() && t - anchor > 15_000 { worst_after = worst_after.max(drift_true.abs()); }
                let fx = e.handle(uid(2), &M::Report { position_ms: pos.round() as i64, playing: true, playback_rate: rate as f32, sampled_server_time_ms: t + j }, t + latency);
                for f in fx {
                    if let Effect::Correct { playback_rate, hard_seek_to_ms, .. } = f {
                        prop_assert!((playback_rate - 1.0).abs() <= cfg.max_nudge + 1e-6);
                        pending.push((t + 2 * latency, playback_rate, hard_seek_to_ms));
                        if initial.abs() <= cfg.hard_seek_ms { prop_assert!(hard_seek_to_ms.is_none() || i == 0); }
                    }
                }
            }
            let reached = within_300_at.expect("never got within 300 ms");
            // With ±5 % nudges, 2 s of drift is absorbed in ≤ ~40 s; anything already near is fast.
            prop_assert!(reached <= 45_000, "took {reached} ms to get within 300 ms");
            if initial.abs() < 300 { prop_assert!(reached <= interval * 2); }
            prop_assert!(worst_after < 300, "drifted back out to {worst_after} ms after converging");
        }
    }

    #[test]
    fn compute_correction_bounds() {
        let cfg = SyncConfig::default();
        assert_eq!(compute_correction(0, &cfg).playback_rate, 1.0);
        assert_eq!(compute_correction(cfg.deadband_ms, &cfg).playback_rate, 1.0);
        assert!(compute_correction(150, &cfg).playback_rate < 1.0);
        assert!(compute_correction(-150, &cfg).playback_rate > 1.0);
        assert!((compute_correction(2_000, &cfg).playback_rate - 0.95).abs() < 1e-6);
        assert!(compute_correction(cfg.hard_seek_ms + 1, &cfg).hard_seek);
    }
}
