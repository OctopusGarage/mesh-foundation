use mesh_e2ee::ratchet::{RatchetError, ReceiveError};
use std::{error::Error, io};

#[test]
fn receive_errors_preserve_diagnostics_and_the_original_cause() {
    for (error, expected) in [
        (RatchetError::Decrypt, "ratchet authentication failed"),
        (RatchetError::TooManySkipped, "ratchet skip limit exceeded"),
        (
            RatchetError::NotInitializedForSend,
            "ratchet sending chain is not initialized",
        ),
        (
            RatchetError::Malformed,
            "malformed ratchet state or message",
        ),
    ] {
        let error = ReceiveError::<io::Error>::Ratchet(error);
        assert_eq!(error.to_string(), expected);
        assert!(error.source().unwrap().is::<RatchetError>());
    }

    let error = ReceiveError::Commit(io::Error::other("transaction rolled back"));
    assert_eq!(
        error.to_string(),
        "ratchet receive commit failed: transaction rolled back"
    );
    assert!(error.source().unwrap().is::<io::Error>());
}
