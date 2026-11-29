use mesh_replication::{
    CompleteInventory,
    pull::{
        PullCommitProgress, PullErrorKind, PullLimits, Record, pull_missing, pull_missing_observed,
    },
};

fn inventory(ids: &[u8]) -> CompleteInventory {
    let ids: Vec<_> = ids.iter().map(|id| [*id; 32]).collect();
    CompleteInventory::from_ids(&ids, 4).unwrap()
}

#[tokio::test]
async fn reports_committed_prefix_when_the_next_batch_is_invalid() {
    let remote = inventory(&[1, 2, 3]);
    let local = inventory(&[1]);
    let mut committed = Vec::new();
    let mut progress = Vec::new();
    let error = pull_missing_observed(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 4,
        },
        async |ids, bytes| {
            assert_eq!(bytes, 4);
            let [id] = ids else {
                panic!("expected one requested record")
            };
            let reply = if *id == [3; 32] { [4; 32] } else { *id };
            Ok::<_, ()>(vec![Record {
                id: reply,
                body: vec![1],
            }])
        },
        |records| {
            committed.push(records[0].id);
            Ok::<_, ()>(())
        },
        |event| progress.push(event),
    )
    .await
    .unwrap_err();
    assert_eq!(committed, [[2; 32]]);
    assert_eq!(error.committed, 1);
    assert_eq!(
        progress,
        [PullCommitProgress {
            batch_records: 1,
            committed_records: 1
        }]
    );
    assert_eq!(error.kind, PullErrorKind::UnexpectedRecords);
}

#[tokio::test]
async fn rejects_duplicate_and_oversized_responses_before_commit() {
    let remote = inventory(&[1, 2]);
    let local = inventory(&[]);
    for (second, expected) in [
        (1, PullErrorKind::UnexpectedRecords),
        (2, PullErrorKind::BodyLimit),
    ] {
        let error = pull_missing(
            &remote,
            &local,
            PullLimits {
                records_per_batch: 2,
                bytes_per_batch: 1,
            },
            async |_: &[[u8; 32]], _| {
                Ok::<_, ()>(vec![
                    Record {
                        id: [1; 32],
                        body: vec![],
                    },
                    Record {
                        id: [second; 32],
                        body: if second == 2 { vec![0, 1] } else { vec![] },
                    },
                ])
            },
            |_| -> Result<(), ()> { panic!("invalid response was committed") },
        )
        .await
        .unwrap_err();
        assert_eq!(error.committed, 0);
        assert_eq!(error.kind, expected);
    }
}

#[tokio::test]
async fn equal_inventory_does_not_fetch_or_commit() {
    let local = inventory(&[1]);
    let committed = pull_missing(
        &local,
        &local,
        PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 1,
        },
        async |_: &[[u8; 32]], _| -> Result<Vec<Record>, ()> { panic!("nothing is missing") },
        |_| -> Result<(), ()> { panic!("nothing was fetched") },
    )
    .await
    .unwrap();
    assert_eq!(committed, 0);
}

#[tokio::test]
async fn bounded_turn_reports_more_and_resumes_from_committed_inventory() {
    use mesh_replication::pull::{PullTurnLimits, pull_missing_bounded};
    let ids: Vec<_> = (0..201)
        .map(|n: u16| {
            let mut id = [0; 32];
            id[..2].copy_from_slice(&n.to_be_bytes());
            id
        })
        .collect();
    let remote = CompleteInventory::from_ids(&ids, 201).unwrap();
    let local = CompleteInventory::from_ids(&[], 201).unwrap();
    let mut stored = Vec::new();
    let first = pull_missing_bounded(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 50,
            bytes_per_batch: 1024,
        },
        PullTurnLimits::default(),
        async |ids, _| {
            Ok::<_, ()>(
                ids.iter()
                    .map(|id| Record {
                        id: *id,
                        body: vec![1],
                    })
                    .collect(),
            )
        },
        |records| {
            stored.extend(records.iter().map(|r| r.id));
            Ok::<_, ()>(())
        },
    )
    .await
    .unwrap();
    assert_eq!(first.committed, 200);
    assert!(!first.complete);
    let local = CompleteInventory::from_ids(&stored, 201).unwrap();
    let second = pull_missing_bounded(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 50,
            bytes_per_batch: 1024,
        },
        PullTurnLimits {
            records: 1,
            bytes: 1,
            requests: 1,
        },
        async |ids, _| {
            Ok::<_, ()>(
                ids.iter()
                    .map(|id| Record {
                        id: *id,
                        body: vec![1],
                    })
                    .collect(),
            )
        },
        |_| Ok::<_, ()>(()),
    )
    .await
    .unwrap();
    assert_eq!(second.committed, 1);
    assert!(second.complete);
}

#[tokio::test]
async fn observed_pull_rejects_invalid_limits_without_reporting_progress() {
    let remote = inventory(&[1]);
    let local = inventory(&[]);
    let error = pull_missing_observed(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 0,
        },
        async |_, _| -> Result<Vec<Record>, ()> { panic!("invalid limits must not fetch") },
        |_| -> Result<(), ()> { panic!("invalid limits must not commit") },
        |_| panic!("invalid limits must not report progress"),
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind, PullErrorKind::InvalidLimits);
    assert_eq!(error.committed, 0);
}

#[tokio::test]
async fn bounded_pull_rejects_zero_allowances_before_fetching() {
    use mesh_replication::pull::{PullTurnLimits, pull_missing_bounded};

    let remote = inventory(&[1]);
    let local = inventory(&[]);
    let batch = PullLimits {
        records_per_batch: 1,
        bytes_per_batch: 1,
    };
    let turn = PullTurnLimits {
        records: 1,
        bytes: 1,
        requests: 1,
    };
    for (batch, turn) in [
        (
            PullLimits {
                records_per_batch: 0,
                ..batch
            },
            turn,
        ),
        (
            PullLimits {
                bytes_per_batch: 0,
                ..batch
            },
            turn,
        ),
        (batch, PullTurnLimits { records: 0, ..turn }),
        (batch, PullTurnLimits { bytes: 0, ..turn }),
        (
            batch,
            PullTurnLimits {
                requests: 0,
                ..turn
            },
        ),
    ] {
        let error = pull_missing_bounded(
            &remote,
            &local,
            batch,
            turn,
            async |_, _| -> Result<Vec<Record>, ()> { panic!("invalid limits must not fetch") },
            |_| -> Result<(), ()> { panic!("invalid limits must not commit") },
        )
        .await
        .unwrap_err();
        assert_eq!(error.kind, PullErrorKind::InvalidLimits);
        assert_eq!(error.committed, 0);
    }
}

#[tokio::test]
async fn bounded_pull_only_offers_remaining_records_and_bytes_to_a_later_batch() {
    use mesh_replication::pull::{PullTurnLimits, pull_missing_bounded};

    let remote = inventory(&[1, 2, 3, 4]);
    let local = inventory(&[]);
    let mut fetches = Vec::new();
    let progress = pull_missing_bounded(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 2,
            bytes_per_batch: 8,
        },
        PullTurnLimits {
            records: 3,
            bytes: 3,
            requests: 4,
        },
        async |ids, budget| {
            fetches.push((ids.to_vec(), budget));
            Ok::<_, ()>(
                ids.iter()
                    .map(|id| Record {
                        id: *id,
                        body: vec![1],
                    })
                    .collect(),
            )
        },
        |_| Ok::<_, ()>(()),
    )
    .await
    .unwrap();
    assert_eq!(fetches, [(vec![[1; 32], [2; 32]], 3), (vec![[3; 32]], 1)]);
    assert_eq!(progress.committed, 3);
    assert_eq!(progress.bytes, 3);
    assert_eq!(progress.requests, 2);
    assert!(!progress.complete);
}

#[tokio::test]
async fn bounded_bytes_requests_and_failed_commit_do_not_acknowledge_uncommitted_data() {
    use mesh_replication::pull::{PullTurnLimits, pull_missing_bounded};
    let remote = inventory(&[1, 2, 3]);
    let local = inventory(&[]);
    for (bytes, requests) in [(2, 8), (8, 2)] {
        let result = pull_missing_bounded(
            &remote,
            &local,
            PullLimits {
                records_per_batch: 1,
                bytes_per_batch: 8,
            },
            PullTurnLimits {
                records: 200,
                bytes,
                requests,
            },
            async |ids, _| {
                Ok::<_, ()>(vec![Record {
                    id: ids[0],
                    body: vec![1],
                }])
            },
            |_| Ok::<_, ()>(()),
        )
        .await
        .unwrap();
        assert_eq!(result.committed, 2);
        assert_eq!(result.bytes, 2);
        assert!(!result.complete);
    }
    let mut calls = 0;
    let error = pull_missing_bounded(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 8,
        },
        PullTurnLimits::default(),
        async |ids, _| {
            Ok::<_, ()>(vec![Record {
                id: ids[0],
                body: vec![1],
            }])
        },
        |_| {
            calls += 1;
            if calls == 2 { Err(()) } else { Ok(()) }
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error.committed, 1);
    assert_eq!(error.kind, PullErrorKind::Commit(()));
    let error = pull_missing_bounded(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 8,
        },
        PullTurnLimits {
            records: 200,
            bytes: 1,
            requests: 8,
        },
        async |ids, _| {
            Ok::<_, ()>(vec![Record {
                id: ids[0],
                body: vec![1; 2],
            }])
        },
        |_| -> Result<(), ()> { panic!("oversize must not commit") },
    )
    .await
    .unwrap_err();
    assert_eq!(error.committed, 0);
    assert_eq!(error.kind, PullErrorKind::BodyLimit);
}

#[tokio::test]
async fn cancelled_turn_resumes_using_durably_committed_ids() {
    use mesh_replication::pull::{PullTurnLimits, pull_missing_bounded};
    use std::sync::{Arc, Mutex};
    let remote = inventory(&[1, 2]);
    let local = inventory(&[]);
    let stored = Arc::new(Mutex::new(Vec::new()));
    let commits = stored.clone();
    let mut calls = 0;
    let mut future = Box::pin(pull_missing_bounded(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 8,
        },
        PullTurnLimits::default(),
        async |ids, _| {
            calls += 1;
            if calls == 2 {
                std::future::pending::<()>().await;
            }
            Ok::<_, ()>(vec![Record {
                id: ids[0],
                body: vec![1],
            }])
        },
        move |records| {
            commits.lock().unwrap().extend(records.iter().map(|r| r.id));
            Ok::<_, ()>(())
        },
    ));
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    assert!(std::future::Future::poll(future.as_mut(), &mut context).is_pending());
    drop(future);
    let local = CompleteInventory::from_ids(&stored.lock().unwrap(), 4).unwrap();
    let result = pull_missing_bounded(
        &remote,
        &local,
        PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 8,
        },
        PullTurnLimits::default(),
        async |ids, _| {
            assert_eq!(ids, &[[2; 32]]);
            Ok::<_, ()>(vec![Record {
                id: ids[0],
                body: vec![1],
            }])
        },
        |_| Ok::<_, ()>(()),
    )
    .await
    .unwrap();
    assert_eq!(result.committed, 1);
    assert!(result.complete);
}

#[tokio::test]
async fn observed_drain_keeps_per_batch_budgets_past_the_default_turn() {
    let ids: Vec<_> = (0..9).map(|id| [id; 32]).collect();
    let remote = CompleteInventory::from_ids(&ids, ids.len()).unwrap();
    let mut committed = Vec::new();
    let mut observed = Vec::new();
    let count = pull_missing_observed(
        &remote,
        &inventory(&[]),
        PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 1024 * 1024,
        },
        async |ids, budget| {
            assert_eq!(budget, 1024 * 1024);
            Ok::<_, ()>(vec![Record {
                id: ids[0],
                body: vec![0; budget],
            }])
        },
        |records| {
            committed.push(records[0].id);
            Ok::<_, ()>(())
        },
        |event| observed.push(event),
    )
    .await
    .unwrap();

    assert_eq!(count, ids.len());
    assert_eq!(committed, ids);
    assert_eq!(
        observed,
        (1..=ids.len())
            .map(|committed_records| PullCommitProgress {
                batch_records: 1,
                committed_records
            })
            .collect::<Vec<_>>()
    );
}
