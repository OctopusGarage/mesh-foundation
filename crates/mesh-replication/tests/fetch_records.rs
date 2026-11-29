use mesh_replication::{
    pull::{PullLimits, RecordExchangeError, fetch_records},
    session::ReconciliationSession,
};

#[derive(Default)]
struct Session {
    response: Vec<u8>,
    sent: Vec<Vec<u8>>,
}
impl ReconciliationSession for Session {
    type Peer = ();
    type Error = ();
    fn peer_identity(&self) -> &() {
        &()
    }
    async fn send(&mut self, bytes: &[u8]) -> Result<(), ()> {
        self.sent.push(bytes.to_vec());
        Ok(())
    }
    async fn recv(&mut self) -> Result<Vec<u8>, ()> {
        Ok(self.response.clone())
    }
}
fn response(ids: &[u8]) -> Vec<u8> {
    let mut bytes = b"MRS1\0".to_vec();
    bytes.extend_from_slice(&[7; 32]);
    for id in ids {
        bytes.extend_from_slice(&[*id; 32]);
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.push(*id);
    }
    bytes
}
fn limits() -> PullLimits {
    PullLimits {
        records_per_batch: 2,
        bytes_per_batch: 2,
    }
}
#[tokio::test]
async fn fetches_selected_bodies_with_exact_request() {
    let mut session = Session {
        response: response(&[2, 1]),
        ..Default::default()
    };
    let records = fetch_records(&mut session, [7; 32], &[[1; 32], [2; 32]], limits())
        .await
        .unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].body, vec![2]);
    let mut expected = b"MRQ1\0".to_vec();
    expected.extend_from_slice(&[7; 32]);
    expected.extend_from_slice(&2u32.to_be_bytes());
    expected.extend_from_slice(&[1; 32]);
    expected.extend_from_slice(&[2; 32]);
    assert_eq!(session.sent, vec![expected]);
}
#[tokio::test]
async fn record_response_can_fill_the_wire_budget_exactly() {
    use mesh_replication::pull::MAX_RECORD_FRAME;

    let ids = [[1; 32]];
    let mut frame = response(&[]);
    let body_len = MAX_RECORD_FRAME - frame.len() - ids[0].len() - 4;
    frame.extend_from_slice(&ids[0]);
    frame.extend_from_slice(&(body_len as u32).to_be_bytes());
    frame.resize(MAX_RECORD_FRAME, 42);
    let mut session = Session {
        response: frame,
        ..Default::default()
    };
    let limits = PullLimits {
        records_per_batch: 1,
        bytes_per_batch: body_len,
    };
    let records = fetch_records(&mut session, [7; 32], &ids, limits)
        .await
        .unwrap();
    assert_eq!(records[0].body, vec![42; body_len]);

    session.sent.clear();
    let oversized = PullLimits {
        bytes_per_batch: body_len + 1,
        ..limits
    };
    assert_eq!(
        fetch_records(&mut session, [7; 32], &ids, oversized).await,
        Err(RecordExchangeError::InvalidFrame)
    );
    assert!(session.sent.is_empty());
}

#[tokio::test]
async fn rejects_mismatched_and_oversized_responses() {
    for ids in [&[1, 1][..], &[1, 3], &[1], &[1, 2, 3]] {
        let mut session = Session {
            response: response(ids),
            ..Default::default()
        };
        assert_eq!(
            fetch_records(&mut session, [7; 32], &[[1; 32], [2; 32]], limits()).await,
            Err(RecordExchangeError::InvalidFrame)
        );
    }
}
#[tokio::test]
async fn validates_selection_and_limits_without_io() {
    let mut session = Session::default();
    for (ids, limits) in [
        (vec![[1; 32], [1; 32]], limits()),
        (vec![[1; 32]; 3], limits()),
        (
            vec![[1; 32]],
            PullLimits {
                records_per_batch: usize::MAX,
                bytes_per_batch: 1,
            },
        ),
        (
            vec![[1; 32]],
            PullLimits {
                records_per_batch: 1,
                bytes_per_batch: usize::MAX,
            },
        ),
        (
            vec![],
            PullLimits {
                records_per_batch: 0,
                ..limits()
            },
        ),
        (
            vec![],
            PullLimits {
                bytes_per_batch: 0,
                ..limits()
            },
        ),
    ] {
        assert_eq!(
            fetch_records(&mut session, [7; 32], &ids, limits).await,
            Err(RecordExchangeError::InvalidFrame)
        );
    }
    assert!(
        fetch_records(&mut session, [7; 32], &[], limits())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(session.sent.is_empty());
}

#[tokio::test]
async fn serving_validates_each_request_budget_before_accessing_storage() {
    use mesh_replication::pull::{MAX_RECORD_FRAME, Record, serve_record_request};

    let scope = [7; 32];
    let request = |budget: usize, ids: &[u8]| {
        let mut bytes = b"MRQ1\0".to_vec();
        bytes.extend_from_slice(&scope);
        bytes.extend_from_slice(&(budget as u32).to_be_bytes());
        for id in ids {
            bytes.extend_from_slice(&[*id; 32]);
        }
        bytes
    };
    let exact_budget = MAX_RECORD_FRAME - response(&[]).len() - 32 - 4;
    let mut trailing = request(1, &[1]);
    trailing.push(0);
    for frame in [
        request(0, &[1]),
        trailing,
        request(1, &[]),
        request(1, &[1, 2, 3]),
        request(exact_budget + 1, &[1]),
        request(1, &[1, 1]),
    ] {
        let mut session = Session {
            response: frame,
            ..Default::default()
        };
        let result = serve_record_request(
            &mut session,
            scope,
            limits(),
            async |_, _, _| -> Result<Vec<Record>, ()> {
                panic!("an invalid request must not read records")
            },
        )
        .await;
        assert_eq!(result, Err(RecordExchangeError::InvalidFrame));
        assert!(session.sent.is_empty());
    }

    let mut session = Session {
        response: request(exact_budget, &[1]),
        ..Default::default()
    };
    let exact_limits = PullLimits {
        records_per_batch: 1,
        ..limits()
    };
    serve_record_request(&mut session, scope, exact_limits, async |_, ids, budget| {
        assert_eq!(ids, [[1; 32]]);
        assert_eq!(budget, 2);
        Ok::<_, ()>(vec![Record {
            id: ids[0],
            body: vec![1],
        }])
    })
    .await
    .unwrap();
    assert_eq!(session.sent, [response(&[1])]);
}

#[tokio::test]
async fn both_session_pull_entry_points_reject_invalid_wire_allowances_before_io() {
    use mesh_replication::{
        CompleteInventory,
        pull::{
            MAX_RECORD_FRAME, PullErrorKind, PullTurnLimits, pull_over_session,
            pull_over_session_bounded,
        },
    };
    let remote = CompleteInventory::from_ids(&[[1; 32]], 1).unwrap();
    let local = CompleteInventory::from_ids(&[], 1).unwrap();
    for limits in [
        PullLimits {
            records_per_batch: 0,
            ..limits()
        },
        PullLimits {
            bytes_per_batch: MAX_RECORD_FRAME,
            ..limits()
        },
        PullLimits {
            bytes_per_batch: 0,
            ..limits()
        },
    ] {
        let mut session = Session::default();
        let direct = pull_over_session(
            &mut session,
            [7; 32],
            &remote,
            &local,
            limits,
            |_| -> Result<(), ()> { panic!("invalid wire limits must not commit") },
        )
        .await
        .unwrap_err();
        let bounded = pull_over_session_bounded(
            &mut session,
            [7; 32],
            &remote,
            &local,
            limits,
            PullTurnLimits::default(),
            |_| -> Result<(), ()> { panic!("invalid wire limits must not commit") },
        )
        .await
        .unwrap_err();
        for error in [direct, bounded] {
            assert_eq!(error.kind, PullErrorKind::InvalidLimits);
            assert_eq!(error.committed, 0);
        }
        assert!(session.sent.is_empty());
    }
}

#[tokio::test]
async fn existing_session_pull_preserves_typed_record_rejection() {
    use mesh_replication::{
        CompleteInventory,
        pull::{PullErrorKind, pull_over_session},
    };
    let remote = CompleteInventory::from_ids(&[[1; 32], [2; 32]], 2).unwrap();
    let local = CompleteInventory::from_ids(&[], 2).unwrap();
    let mut session = Session {
        response: response(&[1, 3]),
        ..Default::default()
    };
    let error = pull_over_session(&mut session, [7; 32], &remote, &local, limits(), |_| {
        Ok::<_, ()>(())
    })
    .await
    .unwrap_err();
    assert_eq!(error.committed, 0);
    assert_eq!(error.kind, PullErrorKind::UnexpectedRecords);
}
