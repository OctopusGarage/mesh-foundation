//! Opaque store-and-forward mechanisms with host-owned authentication and policy.
//! Models and typed operations are independent from the optional network/storage profiles.
//! Content hashes establish integrity, never permission or authorship.
pub mod admission;
pub mod model;
pub mod outbox;
pub use model::{MailboxCursor, MailboxDeltaPage, Record, RecordId, ScopeId};
pub mod capacity;
pub mod client;
pub mod delta;
pub mod ports;
#[cfg(feature = "wire")]
pub mod rpc;
#[cfg(feature = "wire")]
pub mod service;
#[cfg(feature = "spool")]
pub mod spool;
#[cfg(feature = "wire")]
pub mod wire;

#[cfg(test)]
mod tests {
    #[test]
    fn public_decision_modules_are_available() {
        assert!(crate::admission::receipt_live(1, 2));
        assert_eq!(
            crate::outbox::retry_action(false, false, crate::outbox::Trigger::Explicit,),
            crate::outbox::RetryAction::Submit,
        );
    }
}
