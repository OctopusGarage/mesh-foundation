use mesh_replication::{
    driver::{DriverError, DriverProgress, FetchError},
    range::RemoteError,
    reader::PrepareError,
};
use std::{error::Error, io};
fn cause() -> io::Error {
    io::Error::other("disk offline")
}
#[test]
fn errors_compose_without_losing_causes_or_progress() {
    let prepare: PrepareError<io::Error, io::Error> = PrepareError::Read(cause());
    assert!(prepare.to_string().contains("read"));
    assert_eq!(prepare.source().unwrap().to_string(), "disk offline");
    let allowance: PrepareError<io::Error, io::Error> = PrepareError::RecordAllowance {
        required: 12,
        allowance: 3,
    };
    assert!(allowance.to_string().contains("12"));
    assert!(allowance.to_string().contains("3"));
    assert!(allowance.source().is_none());
    let driver: DriverError<io::Error, io::Error, io::Error> = DriverError::Query {
        progress: DriverProgress {
            committed: 7,
            ..Default::default()
        },
        error: RemoteError::Exchange(cause()),
    };
    assert!(driver.to_string().contains("query"));
    assert_eq!(
        driver.source().unwrap().source().unwrap().to_string(),
        "disk offline"
    );
    assert!(matches!(
        driver,
        DriverError::Query {
            progress: DriverProgress { committed: 7, .. },
            ..
        }
    ));
    let fetch = FetchError::Exchange(cause());
    assert_eq!(fetch.to_string(), "body exchange failed: disk offline");
    assert_eq!(fetch.source().unwrap().to_string(), "disk offline");
    let revoked: FetchError<io::Error> = FetchError::Invalidated;
    assert!(revoked.to_string().contains("restart synchronization"));
    assert!(revoked.source().is_none());
    let invalid: RemoteError<io::Error> = RemoteError::InvalidFrame;
    assert!(invalid.to_string().contains("frame"));
    assert!(invalid.source().is_none());
}

#[test]
fn history_errors_distinguish_rejected_input_and_failed_callbacks() {
    use mesh_replication::history::HistoryError as Fault;

    let cases = [
        (Fault::InvalidLimits, "limits", None),
        (Fault::InvalidCursor, "cursor", None),
        (Fault::InvalidPage, "over-budget", None),
        (Fault::Unauthorized, "authorization revoked", None),
        (Fault::Fetch(cause()), "fetch failed", Some("disk offline")),
        (
            Fault::Commit(cause()),
            "commit failed",
            Some("disk offline"),
        ),
    ];
    for (error, diagnostic, source) in cases {
        assert!(error.to_string().contains(diagnostic));
        assert_eq!(error.source().map(ToString::to_string).as_deref(), source);
    }
}

#[test]
fn pull_errors_report_acknowledged_progress_and_preserve_callback_causes() {
    use mesh_replication::pull::{PullError, PullErrorKind as Fault};

    let cases = [
        (Fault::InvalidLimits, "invalid batch limits", None),
        (Fault::Fetch(cause()), "fetch failed", Some("disk offline")),
        (Fault::UnexpectedRecords, "requested IDs", None),
        (Fault::BodyLimit, "body byte budget", None),
        (
            Fault::Commit(cause()),
            "commit failed",
            Some("disk offline"),
        ),
    ];
    for (kind, diagnostic, source) in cases {
        let error = PullError { committed: 3, kind };
        let message = error.to_string();
        assert!(message.contains("3 committed records"));
        assert!(message.contains(diagnostic));
        assert_eq!(error.source().map(ToString::to_string).as_deref(), source);
    }
}

#[test]
fn inventory_errors_distinguish_transfer_and_admission_failures() {
    use mesh_replication::{
        InventoryError, inventory_session::InventoryFrameError, session::HaveError,
    };

    for (error, diagnostic) in [
        (
            InventoryError::PageLimit,
            "inventory page exceeds its ID budget",
        ),
        (
            InventoryError::TotalLimit,
            "inventory exceeds its total ID budget",
        ),
        (
            InventoryError::Allocation,
            "unable to allocate bounded inventory",
        ),
        (
            InventoryError::Duplicate,
            "inventory contains duplicate event IDs",
        ),
    ] {
        assert_eq!(error.to_string(), diagnostic);
    }

    for (error, diagnostic, source) in [
        (
            HaveError::Exchange(InventoryFrameError::Transport(cause())),
            "inventory exchange failed: inventory session failed: disk offline",
            Some("disk offline"),
        ),
        (
            HaveError::Exchange(InventoryFrameError::InvalidFrame),
            "inventory exchange failed: invalid inventory frame",
            None,
        ),
        (
            HaveError::Exchange(InventoryFrameError::WrongScopeOrSender),
            "inventory exchange failed: inventory scope or sender does not match",
            None,
        ),
        (
            HaveError::Limit,
            "inventory transfer exceeds its limits",
            None,
        ),
        (
            HaveError::Allocation,
            "unable to allocate bounded inventory",
            None,
        ),
        (
            HaveError::CountMismatch,
            "inventory count differs from the captured view",
            None,
        ),
    ] {
        assert_eq!(error.to_string(), diagnostic);
        let underlying = error
            .source()
            .and_then(Error::source)
            .map(ToString::to_string);
        assert_eq!(underlying.as_deref(), source);
    }
}

#[test]
fn record_exchange_errors_preserve_the_transport_or_loader_cause() {
    use mesh_replication::pull::RecordExchangeError as Fault;

    for (error, diagnostic, source) in [
        (
            Fault::Transport(cause()),
            "record session failed: disk offline",
            Some("disk offline"),
        ),
        (
            Fault::Store(cause()),
            "record loader failed: disk offline",
            Some("disk offline"),
        ),
        (Fault::InvalidFrame, "invalid record exchange frame", None),
        (Fault::ScopeMismatch, "record exchange scope mismatch", None),
    ] {
        assert_eq!(error.to_string(), diagnostic);
        assert_eq!(error.source().map(ToString::to_string).as_deref(), source);
    }
}

#[test]
fn receiving_an_inventory_preserves_the_failed_stage_in_its_error_chain() {
    use mesh_replication::{
        InventoryError,
        session::{HaveError, ReceiveInventoryError},
    };

    let transfer: ReceiveInventoryError<io::Error> =
        ReceiveInventoryError::Transfer(HaveError::Exchange(cause()));
    assert_eq!(
        transfer.to_string(),
        "inventory exchange failed: disk offline"
    );
    let underlying = transfer.source().unwrap().source().unwrap();
    assert_eq!(underlying.to_string(), "disk offline");

    let admission: ReceiveInventoryError<io::Error> =
        ReceiveInventoryError::Inventory(InventoryError::Duplicate);
    assert_eq!(
        admission.to_string(),
        "inventory contains duplicate event IDs"
    );
    assert!(admission.source().unwrap().is::<InventoryError>());
}
