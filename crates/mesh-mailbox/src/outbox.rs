//! Pure decisions for replaying durable submissions. Hosts authenticate receipts
//! and recheck the current intent in the transaction that records an attempt.

/// A submission with an uncertain result stays pinned across restarts.
/// The caller supplies an authenticated receipt for this intent only when
/// it has authorized a transfer. Endpoint identifiers must be canonical.
#[derive(Debug, PartialEq, Eq)]
pub enum Route<T> {
    Unattempted {
        preferred: T,
        allow_alternate: bool,
    },
    Pinned {
        owner: T,
        transfer_receipt: Option<T>,
    },
}

impl<T: Eq> Route<T> {
    pub fn permits(&self, destination: &T) -> bool {
        match self {
            Self::Unattempted {
                preferred,
                allow_alternate,
            } => preferred == destination || *allow_alternate,
            Self::Pinned {
                owner,
                transfer_receipt,
            } => owner == destination || transfer_receipt.as_ref() == Some(owner),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Automatic,
    Recovery,
    Explicit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryAction {
    Skip,
    StopRecovery,
    RequireRetry,
    Submit,
}

/// Existing custody suppresses a duplicate even for explicit requests.
/// An authorized transfer is a new submission, still subject to pauses.
pub fn retry_action(covered: bool, paused: bool, trigger: Trigger) -> RetryAction {
    match (covered, paused, trigger) {
        (true, _, _) => RetryAction::Skip,
        (_, true, Trigger::Recovery) => RetryAction::StopRecovery,
        (_, true, Trigger::Automatic) => RetryAction::RequireRetry,
        _ => RetryAction::Submit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_current_receipt_releases_a_pin() {
        for proof in [None, Some(1), Some(2)] {
            let route = Route::Pinned {
                owner: 2,
                transfer_receipt: proof,
            };
            assert!(route.permits(&2));
            assert_eq!(route.permits(&3), proof == Some(2));
        }
    }

    #[test]
    fn custody_precedes_pause_and_trigger() {
        for trigger in [Trigger::Automatic, Trigger::Recovery, Trigger::Explicit] {
            assert_eq!(retry_action(true, true, trigger), RetryAction::Skip);
            assert_eq!(retry_action(false, false, trigger), RetryAction::Submit);
        }
        assert_eq!(
            retry_action(false, true, Trigger::Explicit),
            RetryAction::Submit
        );
        assert_eq!(
            retry_action(false, true, Trigger::Automatic),
            RetryAction::RequireRetry
        );
        assert_eq!(
            retry_action(false, true, Trigger::Recovery),
            RetryAction::StopRecovery
        );
    }
}
