//! Declarative automation returns proposals to the application coordinator.
//! It never starts transfers, invokes external actions, or opens network sockets.
#![forbid(unsafe_code)]
pub mod calendar;
pub mod feed;
pub mod watch;

use burstpeer_protocol_v2::hash::sha256;
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AutomationError {
    InvalidRule(&'static str),
    ClockWentBackwards,
    RevisionConflict,
    EventConflict,
    UnknownRule,
    DuplicateRule,
    Capacity,
    AlreadyApplied,
    StalePreview,
    InvalidCheckpoint,
}
impl std::fmt::Display for AutomationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for AutomationError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventKind {
    FeedItem,
    WatchFile,
    TorrentCompleted,
    CalendarTick,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub id: u128,
    pub kind: EventKind,
    pub name: String,
    /// Opaque app-owned source ID, not cookies, passkeys or raw secret feed URLs.
    pub source_id: String,
    pub ancestor_rules: Vec<u128>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    ProposeAdd,
    ApplyProfile { profile_id: u128 },
    Notify { template: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
    pub id: u128,
    pub enabled: bool,
    pub trigger: EventKind,
    pub name_contains: String,
    pub source_id: Option<String>,
    pub action: Action,
    pub minimum_interval_nanoseconds: u64,
    pub maximum_actions_per_window: u32,
    pub window_nanoseconds: u64,
}

impl Rule {
    fn validate(&self) -> Result<(), AutomationError> {
        if self.name_contains.len() > 1024
            || self.source_id.as_ref().is_some_and(|id| id.len() > 256)
        {
            return Err(AutomationError::InvalidRule("text length"));
        }
        if self.maximum_actions_per_window == 0
            || self.maximum_actions_per_window > 10_000
            || self.window_nanoseconds == 0
        {
            return Err(AutomationError::InvalidRule("rate window"));
        }
        match &self.action {
            Action::Notify { template } if template.len() > 4096 => {
                return Err(AutomationError::InvalidRule("notification length"));
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SkipReason {
    Disabled,
    WrongTrigger,
    Filter,
    Cycle,
    AlreadyApplied,
    Cooldown,
    WindowLimit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Proposal {
    pub rule_id: u128,
    pub event_id: u128,
    pub action: Action,
    pub revision: u64,
    pub event_digest: [u8; 32],
    pub ancestor_rules: Vec<u128>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preview {
    pub proposals: Vec<Proposal>,
    pub skipped: Vec<(u128, SkipReason)>,
}

#[derive(Clone, Debug, Default)]
struct RuleState {
    last_action: Option<u64>,
    actions: VecDeque<u64>,
}

/// A bounded deduplication/cooldown ledger. Persist `checkpoint` after application
/// acceptance; in-memory state alone cannot guarantee exactly-once after crashes.
pub struct RuleEngine {
    rules: BTreeMap<u128, Rule>,
    states: BTreeMap<u128, RuleState>,
    applied: VecDeque<(u128, u128, [u8; 32])>,
    applied_index: BTreeMap<(u128, u128), [u8; 32]>,
    event_index: BTreeMap<u128, ([u8; 32], usize)>,
    maximum_rules: usize,
    maximum_history: usize,
    maximum_ancestry: usize,
    revision: u64,
    now: u64,
}

impl RuleEngine {
    pub fn new(
        maximum_rules: usize,
        maximum_history: usize,
        maximum_ancestry: usize,
        now_nanoseconds: u64,
    ) -> Result<Self, AutomationError> {
        if maximum_rules == 0
            || maximum_rules > 1000
            || maximum_history == 0
            || maximum_history > 100_000
            || maximum_ancestry == 0
            || maximum_ancestry > 64
        {
            return Err(AutomationError::Capacity);
        }
        Ok(Self {
            rules: BTreeMap::new(),
            states: BTreeMap::new(),
            applied: VecDeque::new(),
            applied_index: BTreeMap::new(),
            event_index: BTreeMap::new(),
            maximum_rules,
            maximum_history,
            maximum_ancestry,
            revision: 0,
            now: now_nanoseconds,
        })
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn upsert(&mut self, rule: Rule, expected_revision: u64) -> Result<u64, AutomationError> {
        if expected_revision != self.revision {
            return Err(AutomationError::RevisionConflict);
        }
        rule.validate()?;
        if !self.rules.contains_key(&rule.id) && self.rules.len() >= self.maximum_rules {
            return Err(AutomationError::Capacity);
        }
        let next = self
            .revision
            .checked_add(1)
            .ok_or(AutomationError::Capacity)?;
        self.rules.insert(rule.id, rule);
        self.revision = next;
        Ok(next)
    }
    pub fn remove(
        &mut self,
        rule_id: u128,
        expected_revision: u64,
    ) -> Result<u64, AutomationError> {
        if expected_revision != self.revision {
            return Err(AutomationError::RevisionConflict);
        }
        let next = self
            .revision
            .checked_add(1)
            .ok_or(AutomationError::Capacity)?;
        if self.rules.remove(&rule_id).is_none() {
            return Err(AutomationError::UnknownRule);
        }
        self.states.remove(&rule_id);
        self.revision = next;
        Ok(next)
    }
    fn advance(&mut self, now_nanoseconds: u64) -> Result<(), AutomationError> {
        if now_nanoseconds < self.now {
            return Err(AutomationError::ClockWentBackwards);
        }
        self.now = now_nanoseconds;
        Ok(())
    }
    pub fn preview(
        &mut self,
        event: &Event,
        now_nanoseconds: u64,
    ) -> Result<Preview, AutomationError> {
        self.advance(now_nanoseconds)?;
        if event.name.len() > 4096
            || event.source_id.len() > 256
            || event.ancestor_rules.len() > self.maximum_ancestry
        {
            return Err(AutomationError::Capacity);
        }
        let digest = event_digest(event);
        if self
            .event_index
            .get(&event.id)
            .is_some_and(|(previous, _)| *previous != digest)
        {
            return Err(AutomationError::EventConflict);
        }
        let mut preview = Preview {
            proposals: Vec::new(),
            skipped: Vec::new(),
        };
        for rule in self.rules.values() {
            let reason = self.skip(rule, event, now_nanoseconds);
            if let Some(reason) = reason {
                preview.skipped.push((rule.id, reason));
            } else {
                let mut ancestors = event.ancestor_rules.clone();
                ancestors.push(rule.id);
                preview.proposals.push(Proposal {
                    rule_id: rule.id,
                    event_id: event.id,
                    action: rule.action.clone(),
                    revision: self.revision,
                    event_digest: digest,
                    ancestor_rules: ancestors,
                });
            }
        }
        Ok(preview)
    }
    fn skip(&self, rule: &Rule, event: &Event, now: u64) -> Option<SkipReason> {
        if !rule.enabled {
            return Some(SkipReason::Disabled);
        }
        if rule.trigger != event.kind {
            return Some(SkipReason::WrongTrigger);
        }
        if !event
            .name
            .to_lowercase()
            .contains(&rule.name_contains.to_lowercase())
            || rule
                .source_id
                .as_ref()
                .is_some_and(|id| id != &event.source_id)
        {
            return Some(SkipReason::Filter);
        }
        if event.ancestor_rules.contains(&rule.id)
            || event.ancestor_rules.len() >= self.maximum_ancestry
        {
            return Some(SkipReason::Cycle);
        }
        if self.applied_index.contains_key(&(rule.id, event.id)) {
            return Some(SkipReason::AlreadyApplied);
        }
        if let Some(state) = self.states.get(&rule.id) {
            if state
                .last_action
                .is_some_and(|last| now - last < rule.minimum_interval_nanoseconds)
            {
                return Some(SkipReason::Cooldown);
            }
            if state
                .actions
                .iter()
                .filter(|time| now - **time < rule.window_nanoseconds)
                .count()
                >= rule.maximum_actions_per_window as usize
            {
                return Some(SkipReason::WindowLimit);
            }
        }
        None
    }
    /// Call only after coordinator acceptance. A forged/stale preview is rejected
    /// by reevaluating its event and comparing the exact generated proposal.
    pub fn commit(
        &mut self,
        proposal: &Proposal,
        event: &Event,
        now_nanoseconds: u64,
    ) -> Result<(), AutomationError> {
        if proposal.revision != self.revision {
            return Err(AutomationError::RevisionConflict);
        }
        let preview = self.preview(event, now_nanoseconds)?;
        if !preview.proposals.contains(proposal) {
            if preview.skipped.iter().any(|(id, reason)| {
                *id == proposal.rule_id && *reason == SkipReason::AlreadyApplied
            }) {
                return Err(AutomationError::AlreadyApplied);
            }
            return Err(AutomationError::StalePreview);
        }
        let rule = self
            .rules
            .get(&proposal.rule_id)
            .ok_or(AutomationError::UnknownRule)?;
        let state = self.states.entry(proposal.rule_id).or_default();
        while state
            .actions
            .front()
            .is_some_and(|time| now_nanoseconds - *time >= rule.window_nanoseconds)
        {
            state.actions.pop_front();
        }
        state.actions.push_back(now_nanoseconds);
        state.last_action = Some(now_nanoseconds);
        self.applied
            .push_back((proposal.rule_id, event.id, proposal.event_digest));
        self.applied_index
            .insert((proposal.rule_id, event.id), proposal.event_digest);
        self.event_index
            .entry(event.id)
            .and_modify(|(_, count)| *count += 1)
            .or_insert((proposal.event_digest, 1));
        while self.applied.len() > self.maximum_history {
            if let Some((rule, event, _)) = self.applied.pop_front() {
                self.applied_index.remove(&(rule, event));
                if let Some((_, count)) = self.event_index.get_mut(&event) {
                    *count -= 1;
                    if *count == 0 {
                        self.event_index.remove(&event);
                    }
                }
            }
        }
        Ok(())
    }
    /// Durable-friendly binary checkpoint with checksum. Monotonic offsets are
    /// restored conservatively relative to the new process clock, never UTC.
    pub fn checkpoint(&self) -> Vec<u8> {
        let mut out = b"BPRA\x01".to_vec();
        out.extend_from_slice(&self.revision.to_le_bytes());
        out.extend_from_slice(&sha256(format!("{:?}", self.rules).as_bytes()));
        out.extend_from_slice(&(self.applied.len() as u64).to_le_bytes());
        for (rule, event, digest) in &self.applied {
            out.extend_from_slice(&rule.to_le_bytes());
            out.extend_from_slice(&event.to_le_bytes());
            out.extend_from_slice(digest);
        }
        let active: Vec<_> = self
            .states
            .iter()
            .filter_map(|(id, state)| state.last_action.map(|last| (*id, self.now - last, state)))
            .collect();
        out.extend_from_slice(&(active.len() as u64).to_le_bytes());
        for (id, age, state) in active {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&age.to_le_bytes());
            out.extend_from_slice(&(state.actions.len() as u64).to_le_bytes());
            for time in &state.actions {
                out.extend_from_slice(&(self.now - *time).to_le_bytes());
            }
        }
        let digest = sha256(&out);
        out.extend_from_slice(&digest);
        out
    }

    /// Rules must first be loaded from application configuration. The exact
    /// rule-set checksum/revision must match; clocks restart conservatively.
    pub fn restore_checkpoint(
        &mut self,
        input: &[u8],
        now_nanoseconds: u64,
    ) -> Result<(), AutomationError> {
        if input.len() < 5 + 8 + 32 + 8 + 8 + 32
            || input.len() > 128 * 1024 * 1024
            || !input.starts_with(b"BPRA\x01")
        {
            return Err(AutomationError::InvalidCheckpoint);
        }
        let body = &input[..input.len() - 32];
        if sha256(body).as_slice() != &input[input.len() - 32..] {
            return Err(AutomationError::InvalidCheckpoint);
        }
        let mut reader = CheckpointReader { input: body, at: 5 };
        let revision = reader.u64()?;
        let rules_hash = reader.take(32)?;
        if revision != self.revision || rules_hash != sha256(format!("{:?}", self.rules).as_bytes())
        {
            return Err(AutomationError::RevisionConflict);
        }
        let history_count =
            usize::try_from(reader.u64()?).map_err(|_| AutomationError::InvalidCheckpoint)?;
        if history_count > self.maximum_history {
            return Err(AutomationError::Capacity);
        }
        let mut applied = VecDeque::new();
        let mut applied_index = BTreeMap::new();
        let mut event_index = BTreeMap::new();
        for _ in 0..history_count {
            let rule = reader.u128()?;
            let event = reader.u128()?;
            let digest: [u8; 32] = reader
                .take(32)?
                .try_into()
                .map_err(|_| AutomationError::InvalidCheckpoint)?;
            if applied_index.insert((rule, event), digest).is_some() {
                return Err(AutomationError::InvalidCheckpoint);
            }
            let entry = event_index.entry(event).or_insert((digest, 0usize));
            if entry.0 != digest {
                return Err(AutomationError::InvalidCheckpoint);
            }
            entry.1 += 1;
            applied.push_back((rule, event, digest));
        }
        let state_count =
            usize::try_from(reader.u64()?).map_err(|_| AutomationError::InvalidCheckpoint)?;
        if state_count > self.maximum_rules {
            return Err(AutomationError::Capacity);
        }
        let mut states = BTreeMap::new();
        for _ in 0..state_count {
            let id = reader.u128()?;
            let age = reader.u64()?;
            if !self.rules.contains_key(&id) || states.contains_key(&id) {
                return Err(AutomationError::InvalidCheckpoint);
            }
            let count =
                usize::try_from(reader.u64()?).map_err(|_| AutomationError::InvalidCheckpoint)?;
            if count > 10_000 {
                return Err(AutomationError::Capacity);
            }
            let mut actions = VecDeque::new();
            for _ in 0..count {
                let at = now_nanoseconds.saturating_sub(reader.u64()?);
                if actions.back().is_some_and(|previous| *previous > at) {
                    return Err(AutomationError::InvalidCheckpoint);
                }
                actions.push_back(at);
            }
            states.insert(
                id,
                RuleState {
                    last_action: Some(now_nanoseconds.saturating_sub(age)),
                    actions,
                },
            );
        }
        if reader.at != body.len() {
            return Err(AutomationError::InvalidCheckpoint);
        }
        self.advance(now_nanoseconds)?;
        self.applied = applied;
        self.applied_index = applied_index;
        self.event_index = event_index;
        self.states = states;
        Ok(())
    }
}

struct CheckpointReader<'a> {
    input: &'a [u8],
    at: usize,
}
impl<'a> CheckpointReader<'a> {
    fn take(&mut self, bytes: usize) -> Result<&'a [u8], AutomationError> {
        let end = self
            .at
            .checked_add(bytes)
            .ok_or(AutomationError::InvalidCheckpoint)?;
        let result = self
            .input
            .get(self.at..end)
            .ok_or(AutomationError::InvalidCheckpoint)?;
        self.at = end;
        Ok(result)
    }
    fn u64(&mut self) -> Result<u64, AutomationError> {
        Ok(u64::from_le_bytes(
            self.take(8)?
                .try_into()
                .map_err(|_| AutomationError::InvalidCheckpoint)?,
        ))
    }
    fn u128(&mut self) -> Result<u128, AutomationError> {
        Ok(u128::from_le_bytes(
            self.take(16)?
                .try_into()
                .map_err(|_| AutomationError::InvalidCheckpoint)?,
        ))
    }
}

fn event_digest(event: &Event) -> [u8; 32] {
    sha256(format!("{event:?}").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rule() -> Rule {
        Rule {
            id: 1,
            enabled: true,
            trigger: EventKind::FeedItem,
            name_contains: "linux".into(),
            source_id: Some("feed1".into()),
            action: Action::ProposeAdd,
            minimum_interval_nanoseconds: 10,
            maximum_actions_per_window: 2,
            window_nanoseconds: 100,
        }
    }
    fn event(id: u128) -> Event {
        Event {
            id,
            kind: EventKind::FeedItem,
            name: "Linux ISO".into(),
            source_id: "feed1".into(),
            ancestor_rules: vec![],
        }
    }
    #[test]
    fn previews_are_side_effect_free_and_commit_is_idempotent() {
        let mut engine = RuleEngine::new(10, 100, 8, 0).unwrap();
        engine.upsert(rule(), 0).unwrap();
        let first = engine.preview(&event(1), 0).unwrap();
        assert_eq!(first, engine.preview(&event(1), 0).unwrap());
        engine.commit(&first.proposals[0], &event(1), 0).unwrap();
        assert_eq!(
            engine.commit(&first.proposals[0], &event(1), 0),
            Err(AutomationError::AlreadyApplied)
        );
        let mut changed = event(1);
        changed.name = "different".into();
        assert_eq!(
            engine.preview(&changed, 0),
            Err(AutomationError::EventConflict)
        );
    }
    #[test]
    fn cooldown_window_limits_and_rule_cycles_are_enforced() {
        let mut engine = RuleEngine::new(10, 100, 8, 0).unwrap();
        engine.upsert(rule(), 0).unwrap();
        for (id, now) in [(1, 0), (2, 10)] {
            let event = event(id);
            let plan = engine.preview(&event, now).unwrap().proposals.remove(0);
            engine.commit(&plan, &event, now).unwrap();
        }
        assert_eq!(
            engine.preview(&event(3), 15).unwrap().skipped[0].1,
            SkipReason::Cooldown
        );
        assert_eq!(
            engine.preview(&event(3), 20).unwrap().skipped[0].1,
            SkipReason::WindowLimit
        );
        assert_eq!(engine.preview(&event(3), 100).unwrap().proposals.len(), 1);
        let mut cyclic = event(4);
        cyclic.ancestor_rules.push(1);
        assert_eq!(
            engine.preview(&cyclic, 100).unwrap().skipped[0].1,
            SkipReason::Cycle
        );
    }
    #[test]
    fn configuration_change_invalidates_preview() {
        let mut engine = RuleEngine::new(10, 100, 8, 0).unwrap();
        engine.upsert(rule(), 0).unwrap();
        let plan = engine.preview(&event(1), 0).unwrap().proposals.remove(0);
        let mut replacement = rule();
        replacement.enabled = false;
        engine.upsert(replacement, 1).unwrap();
        assert_eq!(
            engine.commit(&plan, &event(1), 0),
            Err(AutomationError::RevisionConflict)
        );
        assert_eq!(
            engine.preview(&event(1), 0).unwrap().skipped[0].1,
            SkipReason::Disabled
        );
    }

    #[test]
    fn checkpoint_preserves_dedup_and_restarts_cooldown_conservatively() {
        let mut engine = RuleEngine::new(10, 100, 8, 0).unwrap();
        engine.upsert(rule(), 0).unwrap();
        let original = event(1);
        let plan = engine.preview(&original, 0).unwrap().proposals.remove(0);
        engine.commit(&plan, &original, 0).unwrap();
        let bytes = engine.checkpoint();
        let mut restored = RuleEngine::new(10, 100, 8, 0).unwrap();
        restored.upsert(rule(), 0).unwrap();
        restored.restore_checkpoint(&bytes, 0).unwrap();
        assert_eq!(
            restored.preview(&original, 0).unwrap().skipped[0].1,
            SkipReason::AlreadyApplied
        );
        assert_eq!(
            restored.preview(&event(2), 0).unwrap().skipped[0].1,
            SkipReason::Cooldown
        );
        assert_eq!(restored.preview(&event(2), 10).unwrap().proposals.len(), 1);
        let mut damaged = bytes.clone();
        damaged[30] ^= 1;
        assert_eq!(
            restored.restore_checkpoint(&damaged, 10),
            Err(AutomationError::InvalidCheckpoint)
        );
        let mut another = rule();
        another.name_contains = "other".into();
        let mut wrong = RuleEngine::new(10, 100, 8, 0).unwrap();
        wrong.upsert(another, 0).unwrap();
        assert_eq!(
            wrong.restore_checkpoint(&bytes, 0),
            Err(AutomationError::RevisionConflict)
        );
    }
}
