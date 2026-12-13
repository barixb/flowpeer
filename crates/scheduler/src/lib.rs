//! Bounded admission, cancellable payload permits and weighted scheduling.
//! The caller supplies monotonically increasing nanoseconds, never wall time.
use burstpeer_policy::RateLimit;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

const NANOS: u128 = 1_000_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct BudgetId(pub u64);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ReservationId(pub u64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BudgetError {
    InvalidLimit,
    UnknownBudget(BudgetId),
    DuplicateBudget(BudgetId),
    ClockWentBackwards { previous: u64, supplied: u64 },
    Blocked(BudgetId),
    BurstExceeded { budget: BudgetId, maximum: u64 },
    Wait { nanoseconds: u64 },
    UnknownReservation(ReservationId),
    ConsumedExceedsReserved,
    EmptyPayload,
    ReservationCapacity,
    IdentifierExhausted,
}
impl fmt::Display for BudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for BudgetError {}

#[derive(Clone, Debug)]
struct Bucket {
    limit: RateLimit,
    credit: u128,
    last_refilled: u64,
}

impl Bucket {
    fn new(limit: RateLimit, now: u64) -> Result<Self, BudgetError> {
        let credit = match limit {
            RateLimit::Limited { burst_bytes, .. } => u128::from(burst_bytes.get()) * NANOS,
            _ => 0,
        };
        Ok(Self {
            limit,
            credit,
            last_refilled: now,
        })
    }
    fn refill(&mut self, now: u64) {
        let elapsed = now - self.last_refilled;
        self.last_refilled = now;
        if let RateLimit::Limited {
            bytes_per_second,
            burst_bytes,
        } = self.limit
        {
            self.credit = self
                .credit
                .saturating_add(u128::from(bytes_per_second.get()) * u128::from(elapsed))
                .min(u128::from(burst_bytes.get()) * NANOS);
        }
    }
    fn refund(&mut self, bytes: u64) {
        if let RateLimit::Limited { burst_bytes, .. } = self.limit {
            self.credit = self
                .credit
                .saturating_add(u128::from(bytes) * NANOS)
                .min(u128::from(burst_bytes.get()) * NANOS);
        }
    }
}

#[derive(Clone, Debug)]
struct Reservation {
    budgets: Vec<BudgetId>,
    bytes: u64,
}

#[derive(Clone, Debug)]
pub struct BudgetManager {
    buckets: BTreeMap<BudgetId, Bucket>,
    reservations: BTreeMap<ReservationId, Reservation>,
    now: u64,
    next_id: u64,
    max_reservations: usize,
}

impl BudgetManager {
    pub fn new(now_nanoseconds: u64, max_reservations: usize) -> Self {
        Self {
            buckets: BTreeMap::new(),
            reservations: BTreeMap::new(),
            now: now_nanoseconds,
            next_id: 1,
            max_reservations,
        }
    }

    pub fn insert(&mut self, id: BudgetId, limit: RateLimit) -> Result<(), BudgetError> {
        if self.buckets.contains_key(&id) {
            return Err(BudgetError::DuplicateBudget(id));
        }
        self.buckets.insert(id, Bucket::new(limit, self.now)?);
        Ok(())
    }

    fn advance(&mut self, now: u64) -> Result<(), BudgetError> {
        let _elapsed = now
            .checked_sub(self.now)
            .ok_or(BudgetError::ClockWentBackwards {
                previous: self.now,
                supplied: now,
            })?;
        self.now = now;
        Ok(())
    }

    /// Acquires every level atomically. Duplicate IDs in a path count once.
    /// The caller must persist a quota reservation separately BEFORE sending;
    /// this manager deliberately does not pretend to be a durable quota ledger.
    pub fn reserve(
        &mut self,
        budgets: &[BudgetId],
        bytes: u64,
        now_nanoseconds: u64,
    ) -> Result<ReservationId, BudgetError> {
        if bytes == 0 {
            return Err(BudgetError::EmptyPayload);
        }
        self.advance(now_nanoseconds)?;
        let ids: Vec<_> = budgets
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut wait = 0u128;
        for id in &ids {
            let bucket = self
                .buckets
                .get_mut(id)
                .ok_or(BudgetError::UnknownBudget(*id))?;
            bucket.refill(now_nanoseconds);
            match bucket.limit {
                RateLimit::Blocked => return Err(BudgetError::Blocked(*id)),
                RateLimit::Unlimited => {}
                RateLimit::Limited {
                    bytes_per_second,
                    burst_bytes,
                } => {
                    if bytes > burst_bytes.get() {
                        return Err(BudgetError::BurstExceeded {
                            budget: *id,
                            maximum: burst_bytes.get(),
                        });
                    }
                    let needed = u128::from(bytes) * NANOS;
                    if needed > bucket.credit {
                        wait = wait.max(
                            (needed - bucket.credit).div_ceil(u128::from(bytes_per_second.get())),
                        );
                    }
                }
            }
        }
        if wait > 0 {
            return Err(BudgetError::Wait {
                nanoseconds: wait.min(u128::from(u64::MAX)) as u64,
            });
        }
        if self.reservations.len() >= self.max_reservations {
            return Err(BudgetError::ReservationCapacity); // No tokens taken.
        }
        let next = self
            .next_id
            .checked_add(1)
            .ok_or(BudgetError::IdentifierExhausted)?;
        let id = ReservationId(self.next_id);
        for budget_id in &ids {
            let bucket = self.buckets.get_mut(budget_id).expect("validated budget");
            if matches!(bucket.limit, RateLimit::Limited { .. }) {
                bucket.credit -= u128::from(bytes) * NANOS;
            }
        }
        self.next_id = next;
        self.reservations.insert(
            id,
            Reservation {
                budgets: ids,
                bytes,
            },
        );
        Ok(id)
    }

    /// Validity must be checked again when draining a transport queue. A profile
    /// update revokes affected permits rather than allowing a stale hard block.
    pub fn is_active(&self, id: ReservationId) -> bool {
        self.reservations.contains_key(&id)
    }
    pub fn reserved_bytes(&self, id: ReservationId) -> Option<u64> {
        self.reservations.get(&id).map(|r| r.bytes)
    }
    pub fn outstanding(&self) -> usize {
        self.reservations.len()
    }

    pub fn finish(&mut self, id: ReservationId, consumed: u64) -> Result<(), BudgetError> {
        let reservation = self
            .reservations
            .get(&id)
            .ok_or(BudgetError::UnknownReservation(id))?;
        if consumed > reservation.bytes {
            return Err(BudgetError::ConsumedExceedsReserved);
        }
        let reservation = self.reservations.remove(&id).expect("reservation checked");
        for budget in reservation.budgets {
            self.buckets
                .get_mut(&budget)
                .expect("budget retained")
                .refund(reservation.bytes - consumed);
        }
        Ok(())
    }

    pub fn cancel(&mut self, id: ReservationId) -> Result<(), BudgetError> {
        self.finish(id, 0)
    }

    /// Returns permits that the transport owner must cancel/drain. Already-sent
    /// payload cannot be recalled. No extra burst is minted during reconfiguration.
    pub fn update(
        &mut self,
        id: BudgetId,
        limit: RateLimit,
        now_nanoseconds: u64,
    ) -> Result<Vec<ReservationId>, BudgetError> {
        if !self.buckets.contains_key(&id) {
            return Err(BudgetError::UnknownBudget(id));
        }
        self.advance(now_nanoseconds)?;
        self.buckets
            .get_mut(&id)
            .expect("budget checked")
            .refill(now_nanoseconds);
        let revoked: Vec<_> = self
            .reservations
            .iter()
            .filter(|(_, r)| r.budgets.contains(&id))
            .map(|(key, _)| *key)
            .collect();
        for permit in &revoked {
            self.cancel(*permit)?;
        }
        let bucket = self.buckets.get_mut(&id).expect("budget checked");
        let was_limited = matches!(bucket.limit, RateLimit::Limited { .. });
        bucket.limit = limit;
        bucket.credit = match limit {
            RateLimit::Limited { burst_bytes, .. } if was_limited => {
                bucket.credit.min(u128::from(burst_bytes.get()) * NANOS)
            }
            _ => 0,
        };
        Ok(revoked)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueueStats {
    pub messages: usize,
    pub bytes: u64,
    pub rejected: u64,
    pub oldest_age_nanoseconds: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    MessageCapacity,
    ByteCapacity,
    ClockWentBackwards,
}

struct Queued<T> {
    value: T,
    bytes: u64,
    inserted_at: u64,
}

pub struct BoundedQueue<T> {
    entries: VecDeque<Queued<T>>,
    bytes: u64,
    max_bytes: u64,
    max_messages: usize,
    rejected: u64,
    last_now: u64,
}

impl<T> BoundedQueue<T> {
    pub fn new(max_messages: usize, max_bytes: u64) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            max_bytes,
            max_messages,
            rejected: 0,
            last_now: 0,
        }
    }
    pub fn push(
        &mut self,
        value: T,
        bytes: u64,
        now_nanoseconds: u64,
    ) -> Result<(), (QueueError, T)> {
        let error = if now_nanoseconds < self.last_now {
            Some(QueueError::ClockWentBackwards)
        } else if self.entries.len() >= self.max_messages {
            Some(QueueError::MessageCapacity)
        } else if bytes > self.max_bytes.saturating_sub(self.bytes) {
            Some(QueueError::ByteCapacity)
        } else {
            None
        };
        if let Some(error) = error {
            self.rejected = self.rejected.saturating_add(1);
            return Err((error, value));
        }
        self.last_now = now_nanoseconds;
        self.bytes += bytes;
        self.entries.push_back(Queued {
            value,
            bytes,
            inserted_at: now_nanoseconds,
        });
        Ok(())
    }
    pub fn pop(&mut self) -> Option<(T, u64)> {
        self.entries.pop_front().map(|item| {
            self.bytes -= item.bytes;
            (item.value, item.bytes)
        })
    }
    pub fn stats(&self, now_nanoseconds: u64) -> Result<QueueStats, QueueError> {
        if now_nanoseconds < self.last_now {
            return Err(QueueError::ClockWentBackwards);
        }
        Ok(QueueStats {
            messages: self.entries.len(),
            bytes: self.bytes,
            rejected: self.rejected,
            oldest_age_nanoseconds: self
                .entries
                .front()
                .map(|item| now_nanoseconds - item.inserted_at),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleError {
    InvalidWeight,
    InvalidQuantum,
    UnknownFlow,
    DuplicateFlow,
    PacketTooLarge,
    MessageCapacity,
    ByteCapacity,
}

struct Flow<T> {
    weight: u16,
    deficit: u128,
    turn_started: bool,
    queue: VecDeque<(T, u64)>,
}

/// Deficit round robin. Costs are payload bytes. Every enqueue is bounded by
/// message and byte ceilings before ownership is accepted.
pub struct DeficitScheduler<T> {
    flows: BTreeMap<u64, Flow<T>>,
    active: VecDeque<u64>,
    quantum: u64,
    max_packet: u64,
    max_messages: usize,
    max_bytes: u64,
    messages: usize,
    bytes: u64,
}

impl<T> DeficitScheduler<T> {
    pub fn new(
        quantum_bytes: u64,
        max_packet_bytes: u64,
        max_messages: usize,
        max_bytes: u64,
    ) -> Result<Self, ScheduleError> {
        if quantum_bytes == 0
            || max_packet_bytes == 0
            || u128::from(max_packet_bytes) > u128::from(quantum_bytes) * 1024
        {
            return Err(ScheduleError::InvalidQuantum);
        }
        Ok(Self {
            flows: BTreeMap::new(),
            active: VecDeque::new(),
            quantum: quantum_bytes,
            max_packet: max_packet_bytes,
            max_messages,
            max_bytes,
            messages: 0,
            bytes: 0,
        })
    }
    pub fn add_flow(&mut self, id: u64, weight: u16) -> Result<(), ScheduleError> {
        if !(1..=1024).contains(&weight) {
            return Err(ScheduleError::InvalidWeight);
        }
        if self.flows.contains_key(&id) {
            return Err(ScheduleError::DuplicateFlow);
        }
        self.flows.insert(
            id,
            Flow {
                weight,
                deficit: 0,
                turn_started: false,
                queue: VecDeque::new(),
            },
        );
        Ok(())
    }
    pub fn set_weight(&mut self, id: u64, weight: u16) -> Result<(), ScheduleError> {
        if !(1..=1024).contains(&weight) {
            return Err(ScheduleError::InvalidWeight);
        }
        self.flows
            .get_mut(&id)
            .ok_or(ScheduleError::UnknownFlow)?
            .weight = weight;
        Ok(())
    }
    pub fn enqueue(&mut self, id: u64, value: T, bytes: u64) -> Result<(), (ScheduleError, T)> {
        let error = if !self.flows.contains_key(&id) {
            Some(ScheduleError::UnknownFlow)
        } else if bytes == 0 || bytes > self.max_packet {
            Some(ScheduleError::PacketTooLarge)
        } else if self.messages >= self.max_messages {
            Some(ScheduleError::MessageCapacity)
        } else if bytes > self.max_bytes.saturating_sub(self.bytes) {
            Some(ScheduleError::ByteCapacity)
        } else {
            None
        };
        if let Some(error) = error {
            return Err((error, value));
        }
        let flow = self.flows.get_mut(&id).expect("flow checked");
        if flow.queue.is_empty() {
            self.active.push_back(id);
        }
        flow.queue.push_back((value, bytes));
        self.messages += 1;
        self.bytes += bytes;
        Ok(())
    }
    pub fn pop(&mut self) -> Option<(u64, T, u64)> {
        // Packet/quantum validation bounds the number of empty rounds to 1024.
        while let Some(&id) = self.active.front() {
            let flow = self.flows.get_mut(&id).expect("active flow retained");
            if !flow.turn_started {
                flow.deficit = flow
                    .deficit
                    .saturating_add(u128::from(self.quantum) * u128::from(flow.weight));
                flow.turn_started = true;
            }
            let cost = flow.queue.front().expect("only nonempty flows active").1;
            if u128::from(cost) <= flow.deficit {
                flow.deficit -= u128::from(cost);
                let (value, bytes) = flow.queue.pop_front().expect("queue checked");
                self.messages -= 1;
                self.bytes -= bytes;
                if flow.queue.is_empty() {
                    self.active.pop_front();
                    flow.deficit = 0;
                    flow.turn_started = false;
                }
                return Some((id, value, bytes));
            }
            flow.turn_started = false;
            self.active.rotate_left(1);
        }
        None
    }
    /// Removes pending messages with ownership returned for cancellation/refund.
    pub fn remove_flow(&mut self, id: u64) -> Result<Vec<T>, ScheduleError> {
        let flow = self.flows.remove(&id).ok_or(ScheduleError::UnknownFlow)?;
        self.active.retain(|active| *active != id);
        let mut values = Vec::with_capacity(flow.queue.len());
        for (value, bytes) in flow.queue {
            self.messages -= 1;
            self.bytes -= bytes;
            values.push(value);
        }
        Ok(values)
    }
    pub fn queued_messages(&self) -> usize {
        self.messages
    }
    pub fn queued_bytes(&self) -> u64 {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn limit(rate: u64, burst: u64) -> RateLimit {
        RateLimit::limited(rate, burst).unwrap()
    }

    #[test]
    fn hierarchical_reservations_are_atomic_and_refundable() {
        let mut manager = BudgetManager::new(0, 100);
        manager.insert(BudgetId(1), limit(10, 10)).unwrap();
        manager.insert(BudgetId(2), limit(3, 5)).unwrap();
        let a = manager
            .reserve(&[BudgetId(1), BudgetId(2), BudgetId(2)], 5, 0)
            .unwrap();
        assert_eq!(
            manager.reserve(&[BudgetId(1), BudgetId(2)], 1, 0),
            Err(BudgetError::Wait {
                nanoseconds: 333_333_334
            })
        );
        // Failure at the child did not consume the parent's remaining five.
        let b = manager.reserve(&[BudgetId(1)], 5, 0).unwrap();
        manager.cancel(a).unwrap();
        manager.finish(b, 3).unwrap();
        let c = manager.reserve(&[BudgetId(1), BudgetId(2)], 5, 0).unwrap();
        manager.finish(c, 5).unwrap();
        assert_eq!(manager.outstanding(), 0);
        assert!(manager.cancel(c).is_err());
    }

    #[test]
    fn fractional_refill_cannot_mint_tokens_or_rollback_time() {
        let mut manager = BudgetManager::new(0, 10);
        manager.insert(BudgetId(1), limit(3, 1)).unwrap();
        let a = manager.reserve(&[BudgetId(1)], 1, 0).unwrap();
        manager.finish(a, 1).unwrap();
        assert_eq!(
            manager.reserve(&[BudgetId(1)], 1, 333_333_333),
            Err(BudgetError::Wait { nanoseconds: 1 })
        );
        let b = manager.reserve(&[BudgetId(1)], 1, 333_333_334).unwrap();
        manager.finish(b, 1).unwrap();
        assert!(matches!(
            manager.reserve(&[BudgetId(1)], 1, 0),
            Err(BudgetError::ClockWentBackwards { .. })
        ));
        assert!(matches!(
            manager.reserve(&[BudgetId(1)], 2, 333_333_334),
            Err(BudgetError::BurstExceeded { .. })
        ));
    }

    #[test]
    fn hardblock_revokes_queued_permits_and_consumption_is_checked() {
        let mut manager = BudgetManager::new(0, 10);
        manager.insert(BudgetId(1), limit(20, 20)).unwrap();
        let permit = manager.reserve(&[BudgetId(1)], 10, 0).unwrap();
        assert_eq!(
            manager.finish(permit, 11),
            Err(BudgetError::ConsumedExceedsReserved)
        );
        assert!(manager.is_active(permit));
        assert_eq!(
            manager.update(BudgetId(1), RateLimit::Blocked, 0).unwrap(),
            vec![permit]
        );
        assert!(!manager.is_active(permit));
        assert_eq!(
            manager.reserve(&[BudgetId(1)], 1, 0),
            Err(BudgetError::Blocked(BudgetId(1)))
        );
        manager.update(BudgetId(1), limit(20, 20), 0).unwrap();
        assert_eq!(
            manager.reserve(&[BudgetId(1)], 1, 0),
            Err(BudgetError::Wait {
                nanoseconds: 50_000_000
            })
        );
    }

    #[test]
    fn sustained_rate_remains_within_burst_plus_elapsed_credit() {
        let mut manager = BudgetManager::new(0, 1);
        manager.insert(BudgetId(1), limit(100, 25)).unwrap();
        let mut granted = 0u64;
        for tick in 0..=10_000 {
            let now = tick * 1_000_000;
            while let Ok(permit) = manager.reserve(&[BudgetId(1)], 1, now) {
                manager.finish(permit, 1).unwrap();
                granted += 1;
            }
            assert!(u128::from(granted) * NANOS <= 25 * NANOS + 100 * u128::from(now));
        }
        assert_eq!(granted, 1025);
    }

    #[test]
    fn untouched_buckets_refill_lazily_and_capacity_never_consumes_tokens() {
        let mut manager = BudgetManager::new(0, 1);
        manager.insert(BudgetId(1), limit(10, 10)).unwrap();
        manager.insert(BudgetId(2), RateLimit::Unlimited).unwrap();
        let first = manager.reserve(&[BudgetId(1)], 10, 0).unwrap();
        assert_eq!(
            manager.reserve(&[BudgetId(2)], 1, 0),
            Err(BudgetError::ReservationCapacity)
        );
        manager.finish(first, 10).unwrap();
        let unrelated = manager.reserve(&[BudgetId(2)], 1, 1_000_000_000).unwrap();
        manager.finish(unrelated, 1).unwrap();
        let second = manager.reserve(&[BudgetId(1)], 10, 1_000_000_000).unwrap();
        manager.finish(second, 10).unwrap();
    }

    #[test]
    fn queue_bounds_preserve_rejected_ownership_and_measure_age() {
        let mut queue = BoundedQueue::new(2, 5);
        queue.push("a", 3, 10).unwrap();
        assert_eq!(
            queue.push("too large", 3, 11),
            Err((QueueError::ByteCapacity, "too large"))
        );
        queue.push("b", 2, 12).unwrap();
        assert_eq!(
            queue.push("full", 0, 12),
            Err((QueueError::MessageCapacity, "full"))
        );
        assert_eq!(
            queue.stats(20).unwrap(),
            QueueStats {
                messages: 2,
                bytes: 5,
                rejected: 2,
                oldest_age_nanoseconds: Some(10)
            }
        );
        assert_eq!(queue.pop(), Some(("a", 3)));
        assert_eq!(
            queue.push("rollback", 0, 0),
            Err((QueueError::ClockWentBackwards, "rollback"))
        );
    }

    #[test]
    fn weighted_scheduler_does_not_starve_small_weight() {
        let mut scheduler = DeficitScheduler::new(1, 1, 4000, 4000).unwrap();
        scheduler.add_flow(1, 1).unwrap();
        scheduler.add_flow(2, 3).unwrap();
        for i in 0..1000 {
            scheduler.enqueue(1, i, 1).unwrap();
            scheduler.enqueue(2, i, 1).unwrap();
        }
        let mut counts = [0; 2];
        for _ in 0..1000 {
            let (id, _, _) = scheduler.pop().unwrap();
            counts[(id - 1) as usize] += 1;
        }
        assert_eq!(counts, [250, 750]);
        assert_eq!(scheduler.remove_flow(2).unwrap().len(), 250);
        assert_eq!(scheduler.queued_messages(), 750);
        assert_eq!(scheduler.queued_bytes(), 750);
    }

    #[test]
    fn variable_packets_and_empty_rounds_eventually_progress() {
        let mut scheduler = DeficitScheduler::new(1, 1000, 10, 1001).unwrap();
        scheduler.add_flow(1, 1).unwrap();
        scheduler.add_flow(2, 1).unwrap();
        scheduler.enqueue(1, "large", 1000).unwrap();
        scheduler.enqueue(2, "small", 1).unwrap();
        assert_eq!(scheduler.pop(), Some((2, "small", 1)));
        assert_eq!(scheduler.pop(), Some((1, "large", 1000)));
        assert!(scheduler.pop().is_none());
    }
}
