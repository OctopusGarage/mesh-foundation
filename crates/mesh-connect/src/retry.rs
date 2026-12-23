//! Runtime-local retry pacing. These hints never retire or confirm durable work.

use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    time::{Duration, Instant},
};

/// Host limits for one independent scheduling domain. No timers or workers
/// are created here. Use a separate instance per owner and retire it on logout.
pub trait RetryPolicy {
    const CAPACITY: usize;
    const FAILURE_CEILING: Duration;
    const PROGRESS_DELAY: Duration;
    const JITTER_MS: u32;
}

/// Read-only local observation. It cannot be used to complete a reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryStatus {
    pub failures: u32,
    pub next: Instant,
    pub reserved: bool,
}

struct Entry<R> {
    routes: R,
    failures: u32,
    // Valid only for a nonzero count. A reservation or local deferral can
    // update eviction recency without shifting this remote observation.
    last_failure: Instant,
    local_pause: Duration,
    next: Instant,
    touched: Instant,
    reservation: Option<u64>,
}

/// Route-qualified, bounded attempt history. A changed route may replace an
/// old reservation. Use the returned token for cancellable work. Unreserved
/// observations (finished, failed_with_ceiling, settled) require a separate
/// schedule or exclusive authority over the corresponding operation.
pub struct RetrySchedule<K, R, P> {
    policy: std::marker::PhantomData<P>,
    entries: HashMap<K, Entry<R>>,
    generation: u64,
    failure_floor: Duration,
    failure_ceiling: Duration,
}

impl<K, R, P: RetryPolicy> Default for RetrySchedule<K, R, P> {
    fn default() -> Self {
        assert!(P::CAPACITY > 0 && !P::FAILURE_CEILING.is_zero());
        Self {
            policy: std::marker::PhantomData,
            entries: HashMap::new(),
            generation: 0,
            failure_floor: Duration::ZERO,
            failure_ceiling: P::FAILURE_CEILING,
        }
    }
}

impl<K: Eq + Hash + Clone, R: Eq + Clone, P: RetryPolicy> RetrySchedule<K, R, P> {
    pub fn retained(&self) -> usize {
        self.entries.len()
    }

    pub fn status(&self, key: &K) -> Option<RetryStatus> {
        self.entries.get(key).map(|entry| RetryStatus {
            failures: entry.failures,
            next: entry.next,
            reserved: entry.reservation.is_some(),
        })
    }

    pub fn with_failure_ceiling(failure_ceiling: Duration) -> Self {
        assert!(!failure_ceiling.is_zero());
        Self {
            failure_ceiling,
            ..Self::default()
        }
    }
    /// A recovery floor applies only after an observed remote failure, never
    /// to a reservation or local admission/cancellation deferral.
    pub fn with_failure_bounds(floor: Duration, ceiling: Duration) -> Self {
        assert!(!floor.is_zero() && floor <= ceiling);
        Self {
            failure_floor: floor,
            ..Self::with_failure_ceiling(ceiling)
        }
    }
    /// With no future deadline, admission needs no route comparison.
    /// The worker still reserves against freshly observed routes.
    pub fn waiting(&self, key: &K, now: Instant) -> bool {
        self.entries.get(key).is_some_and(|entry| entry.next > now)
    }

    pub fn ready(&mut self, key: &K, routes: &R, now: Instant) -> bool {
        self.entries
            .get(key)
            .is_none_or(|e| e.routes != *routes || now >= e.next)
    }
    /// Advisory only. A route change or eviction starts a new observation.
    pub fn previously_failed(&self, key: &K, routes: &R) -> bool {
        self.entries
            .get(key)
            .is_some_and(|entry| entry.routes == *routes && entry.failures > 0)
    }

    pub fn routes_changed(&self, key: &K, routes: &R) -> bool {
        self.entries
            .get(key)
            .is_some_and(|entry| entry.routes != *routes)
    }

    pub fn failure_history(&self, key: &K, routes: &R) -> Option<(u32, Instant)> {
        self.entries
            .get(key)
            .filter(|entry| entry.routes == *routes && entry.failures > 0)
            .map(|entry| (entry.failures, entry.last_failure))
    }

    /// Remaining lifetime of a route-qualified hint; reading never renews it.
    pub fn remaining(&self, key: &K, routes: &R, now: Instant) -> Option<Duration> {
        self.entries
            .get(key)
            .filter(|entry| entry.routes == *routes && entry.next > now)
            .map(|entry| entry.next.duration_since(now))
    }
    pub fn finished(&mut self, key: K, routes: R, progress: bool, now: Instant) {
        if progress {
            self.settled(key, routes, P::PROGRESS_DELAY, now);
        } else {
            self.failed_with_ceiling(key, routes, self.failure_ceiling, now);
        }
    }

    pub fn failed_with_ceiling(&mut self, key: K, routes: R, ceiling: Duration, now: Instant) {
        let failures = self
            .entries
            .get(&key)
            .filter(|entry| entry.routes == routes)
            .map_or(1, |entry| entry.failures.saturating_add(1));
        let delay = Self::failure_delay(&key, failures, self.failure_floor, ceiling);
        self.record_completion(key, routes, failures, delay, now);
    }

    /// Successful absence of work is neither progress nor a failed attempt.
    /// Keep a finite repair deadline without turning a clean poll into a loop.
    pub fn settled(&mut self, key: K, routes: R, delay: Duration, now: Instant) {
        self.record_completion(key, routes, 0, delay, now);
    }

    fn record_completion(
        &mut self,
        key: K,
        routes: R,
        failures: u32,
        delay: Duration,
        now: Instant,
    ) {
        if !self.entries.contains_key(&key)
            && self.entries.len() >= P::CAPACITY
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.touched)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest);
        }
        self.entries.insert(
            key,
            Entry {
                routes,
                failures,
                last_failure: now,
                local_pause: Duration::ZERO,
                next: now + delay,
                touched: now,
                reservation: None,
            },
        );
    }
    /// Reserve before spawning cancellable work. Unexpired hints cannot be
    /// displaced by inventory churn; callers defer admission when full.
    pub fn reserve(&mut self, key: K, routes: R, now: Instant) -> Option<(u64, Option<K>)> {
        self.reserve_preferring(key, routes, now, P::CAPACITY, |_, _| false)
    }

    /// Prefer keeping advisory streaks only among otherwise reclaimable slots.
    pub fn reserve_preferring(
        &mut self,
        key: K,
        routes: R,
        now: Instant,
        retained_capacity: usize,
        keep: impl Fn(u32, Instant) -> bool,
    ) -> Option<(u64, Option<K>)> {
        if !self.ready(&key, &routes, now) {
            return None;
        }
        // Retain failure streaks across longer route rotations without raising
        // the number of simultaneous reservations and shared cooldowns. An
        // expired key coming back also needs a free active slot. Replacing a
        // live key on a new generation merely reuses its own slot.
        let active = |entry: &Entry<R>| entry.reservation.is_some() || entry.next > now;
        if retained_capacity > P::CAPACITY
            && self.entries.len() >= P::CAPACITY
            && !self.entries.get(&key).is_some_and(active)
            && self
                .entries
                .values()
                .filter(|entry| active(entry))
                .nth(P::CAPACITY - 1)
                .is_some()
        {
            return None;
        }
        let token = self.generation.checked_add(1)?;
        let mut evicted = None;
        if !self.entries.contains_key(&key) && self.entries.len() >= retained_capacity {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, entry)| entry.reservation.is_none() && entry.next <= now)
                .min_by_key(|(_, entry)| (keep(entry.failures, entry.last_failure), entry.touched))
                .map(|(key, _)| key.clone())?;
            self.entries.remove(&oldest);
            evicted = Some(oldest);
        }
        let (failures, last_failure) = self.failure_history(&key, &routes).unwrap_or((0, now));
        // This counter intentionally survives clear/eviction: a late completion
        // must never acquire a replacement reservation with the same key/routes.
        self.generation = token;
        self.entries.insert(
            key.clone(),
            Entry {
                routes,
                failures,
                last_failure,
                local_pause: Duration::ZERO,
                next: now
                    + Self::failure_delay(
                        &key,
                        failures.saturating_add(1),
                        Duration::ZERO,
                        self.failure_ceiling,
                    ),
                touched: now,
                reservation: Some(token),
            },
        );
        Some((token, evicted))
    }

    pub fn owns(&self, key: &K, token: u64) -> bool {
        self.entries
            .get(key)
            .is_some_and(|entry| entry.reservation == Some(token))
    }

    pub fn forget(&mut self, key: &K) {
        self.entries.remove(key);
    }

    /// A completed unreserved attempt met local contention. Preserve learned
    /// failures without applying another remote penalty or sliding an active wait.
    pub fn pause_ready(&mut self, key: K, routes: R, delay: Duration, now: Instant) {
        if self
            .entries
            .get(&key)
            .is_some_and(|entry| entry.reservation.is_some())
        {
            return;
        }
        // Use the bounded reservation admission so a full table cannot displace
        // live work. This entire transition holds the caller's exclusive borrow.
        // A busy route can wake every few seconds without observing a
        // remote outcome. Pace only consecutive local deferrals. A completed
        // round, replacement route or new schedule starts at the base delay.
        let pause = self
            .entries
            .get(&key)
            .filter(|entry| entry.routes == routes)
            .map_or(delay, |entry| {
                entry.local_pause.saturating_mul(2).max(delay)
            })
            .min(self.failure_ceiling.max(delay));
        if self.reserve(key.clone(), routes, now).is_some() {
            let entry = self.entries.get_mut(&key).expect("just reserved");
            entry.local_pause = pause;
            entry.next = now + pause;
            entry.reservation = None;
        }
    }

    /// Local admission pressure proves neither remote failure nor success.
    /// Retain learned failures and release only this attempt's reservation.
    pub fn defer(&mut self, key: &K, token: u64, delay: Duration, now: Instant) {
        let Some(entry) = self
            .entries
            .get_mut(key)
            .filter(|entry| entry.reservation == Some(token))
        else {
            return;
        };
        entry.next = entry.next.max(now + delay);
        entry.touched = now;
        entry.reservation = None;
    }

    /// Continue the same transfer without waiting. A successful dial or frame
    /// does not resolve failures at a later step on the same route set.
    pub fn continue_transfer(&mut self, key: &K, token: u64, now: Instant) {
        if let Some(entry) = self
            .entries
            .get_mut(key)
            .filter(|entry| entry.reservation == Some(token))
        {
            entry.next = now;
            entry.touched = now;
            entry.reservation = None;
        }
    }

    /// A clean protocol boundary clears pacing immediately, even if the phase
    /// did not change. Failed work gets a full deadline from actual completion.
    pub fn complete(&mut self, key: &K, token: u64, clean: bool, now: Instant) {
        let Some(entry) = self
            .entries
            .get_mut(key)
            .filter(|entry| entry.reservation == Some(token))
        else {
            return;
        };
        if clean {
            self.entries.remove(key);
        } else {
            entry.failures = entry.failures.saturating_add(1);
            entry.last_failure = now;
            entry.next = now
                + Self::failure_delay(
                    key,
                    entry.failures,
                    self.failure_floor,
                    self.failure_ceiling,
                );
            entry.touched = now;
            entry.reservation = None;
        }
    }

    pub fn failure_delay(key: &K, failures: u32, floor: Duration, ceiling: Duration) -> Duration {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        failures.hash(&mut hasher);
        let base = Duration::from_secs(1_u64 << failures.saturating_sub(1).min(63))
            .max(floor)
            .min(ceiling);
        // Slide the jitter window below the ceiling instead of clipping every
        // saturated key to the same instant. Fixed floor == ceiling stays exact.
        let window =
            Duration::from_millis(u64::from(P::JITTER_MS)).min(ceiling.saturating_sub(floor));
        let start = base.min(ceiling - window);
        start + Duration::from_millis(hasher.finish() % (window.as_millis() as u64 + 1))
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Pacing;
    impl RetryPolicy for Pacing {
        const CAPACITY: usize = 1;
        const FAILURE_CEILING: Duration = Duration::from_secs(4);
        const PROGRESS_DELAY: Duration = Duration::from_millis(20);
        const JITTER_MS: u32 = 0;
    }

    #[test]
    fn replacement_and_clear_fence_old_results_without_extending_deadlines() {
        let mut schedule = RetrySchedule::<u8, u8, Pacing>::default();
        let now = Instant::now();
        let first = schedule.reserve(1, 1, now).unwrap().0;
        assert!(schedule.reserve(2, 1, now).is_none());
        let second = schedule.reserve(1, 2, now).unwrap().0;
        schedule.complete(&1, first, true, now);
        assert!(schedule.owns(&1, second));
        schedule.clear();
        let third = schedule.reserve(1, 2, now).unwrap().0;
        schedule.defer(&1, second, Duration::from_secs(10), now);
        assert!(schedule.owns(&1, third));
        schedule.complete(&1, third, false, now);
        assert_eq!(
            schedule.remaining(&1, &2, now),
            Some(Duration::from_secs(1))
        );
        assert!(schedule.ready(&1, &2, now + Duration::from_secs(1)));
    }

    #[test]
    fn exhausted_generation_cannot_displace_recoverable_history() {
        let mut schedule = RetrySchedule::<u8, u8, Pacing>::default();
        let now = Instant::now();
        schedule.finished(1, 1, false, now);
        schedule.generation = u64::MAX;
        assert!(
            schedule
                .reserve(2, 2, now + Duration::from_secs(10))
                .is_none()
        );
        assert!(schedule.previously_failed(&1, &1));
    }
}
