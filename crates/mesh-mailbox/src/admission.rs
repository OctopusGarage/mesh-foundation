//! Pure decisions for expiring opaque records and temporary registrations.
//! The host authorizes the scope, resolves the exact record or slot, and
//! rechecks these inputs in its write transaction before reporting success.

use crate::capacity::{Admission, CapacityLimits, CapacityOverflow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepositDecision {
    /// Return the original commitment without refreshing it or charging twice.
    Reuse,
    /// Read retained count and bytes in the same transaction and retry.
    CheckUsage,
    New(Admission),
}

/// All timestamps must use the same unit and clock. Expiry is exclusive.
pub fn receipt_live(now: i64, expires: i64) -> bool {
    now < expires
}

/// Only supply an expiry for the same authorized record. A fresh admission
/// counts live records only. The caller owns persistence and acknowledgment.
pub fn deposit(
    limits: CapacityLimits,
    now: i64,
    expires: Option<i64>,
    usage: Option<(u64, u64)>,
    cost: u64,
) -> Result<DepositDecision, CapacityOverflow> {
    if expires.is_some_and(|end| receipt_live(now, end)) {
        return Ok(DepositDecision::Reuse);
    }
    match usage {
        None => Ok(DepositDecision::CheckUsage),
        Some((count, bytes)) => limits.admit(count, bytes, cost).map(DepositDecision::New),
    }
}

/// Validate a short-lived deadline without adding a duration to a clock.
pub fn within_window(now: u64, expires: u64, max_lifetime: u64) -> bool {
    expires
        .checked_sub(now)
        .is_some_and(|ttl| ttl > 0 && ttl <= max_lifetime)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseUpdate {
    Reject,
    Full,
    Keep,
    Replace,
}

/// Admit a temporary registration. Only live slots count against capacity.
/// An equal deadline permits refreshing the associated endpoint.
pub fn lease_update(
    now: u64,
    expires: u64,
    current: Option<u64>,
    active: u32,
    max_active: u32,
    max_lifetime: u64,
) -> LeaseUpdate {
    if !within_window(now, expires, max_lifetime) {
        return LeaseUpdate::Reject;
    }
    match current.filter(|&end| end > now) {
        None if active >= max_active => LeaseUpdate::Full,
        Some(end) if end > expires => LeaseUpdate::Keep,
        _ => LeaseUpdate::Replace,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_precedes_capacity_and_expiry_requires_new_admission() {
        let limits = CapacityLimits::new(1, 0, 4, 0).unwrap();
        let decide = |now, usage| deposit(limits, now, Some(10), usage, 4).unwrap();
        assert_eq!(
            decide(9, Some((u64::MAX, u64::MAX))),
            DepositDecision::Reuse
        );
        assert_eq!(decide(10, None), DepositDecision::CheckUsage);
        assert_eq!(
            decide(10, Some((1, 4))),
            DepositDecision::New(Admission::Backpressure)
        );
        assert_eq!(
            decide(11, Some((0, 0))),
            DepositDecision::New(Admission::Accept)
        );
        assert!(deposit(limits, 10, None, Some((u64::MAX, 0)), 1).is_err());
    }

    #[test]
    fn full_leases_allow_only_live_replacements_and_never_shorten() {
        use LeaseUpdate::*;
        let update = |expires, old| lease_update(10, expires, old, 1, 1, 5);
        assert_eq!(update(10, Some(11)), Reject);
        assert_eq!(update(16, Some(11)), Reject);
        assert_eq!(update(15, Some(10)), Full);
        assert_eq!(update(14, Some(15)), Keep);
        assert_eq!(update(15, Some(15)), Replace);
        assert!(within_window(u64::MAX - 1, u64::MAX, 1));
        assert!(!within_window(u64::MAX, 0, 1));
    }
}
