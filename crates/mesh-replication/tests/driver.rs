use mesh_replication::{
    driver::{DriverError, DriverLimits, SyncDriver},
    pull::{PullLimits, PullTurnLimits, Record},
    range::{Prefix, RangeIndex, SummaryFrame},
};

#[tokio::test]
async fn invalid_turn_limits_are_rejected_before_any_work() {
    let valid = DriverLimits::default();
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, 0, [4; 32]);
    for limits in [
        DriverLimits {
            batch: PullLimits {
                records_per_batch: 0,
                ..valid.batch
            },
            ..valid
        },
        DriverLimits {
            pull: PullTurnLimits {
                requests: 0,
                ..valid.pull
            },
            ..valid
        },
        DriverLimits { nodes: 0, ..valid },
    ] {
        let result = driver
            .turn(
                &mut local,
                limits,
                || panic!("invalid turn must not authorize"),
                async |_| -> Result<SummaryFrame, ()> { panic!("invalid turn must not query") },
                async |_, _| -> Result<Vec<Record>, ()> { panic!("invalid turn must not fetch") },
                |_| -> Result<(), ()> { panic!("invalid turn must not commit") },
            )
            .await;
        assert!(matches!(result, Err(DriverError::InvalidLimits)));
    }
}

#[tokio::test]
async fn driver_only_reports_complete_after_discovered_records_commit() {
    let mut remote = RangeIndex::default();
    remote.insert([3; 32]);
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
    let limits = DriverLimits {
        pull: mesh_replication::pull::PullTurnLimits {
            requests: 1024,
            ..Default::default()
        },
        nodes: 1024,
        pages: 1024,
        scanned: 1024,
        ..DriverLimits::default()
    };
    let mut authorization_checks = 0;
    let result = driver
        .turn(
            &mut local,
            limits,
            || {
                authorization_checks += 1;
                assert!(
                    authorization_checks <= 1024,
                    "single-record turn did not return"
                );
                true
            },
            async |prefix| Ok::<_, ()>(remote.frame([1; 32], [4; 32], prefix)),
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
    assert!(result.complete);
    assert_eq!(result.committed, 1);
    assert_eq!(
        local.summary(mesh_replication::range::Prefix::root()),
        remote.summary(mesh_replication::range::Prefix::root())
    );

    let mut authorized = false;
    let repeated = driver
        .turn(
            &mut local,
            limits,
            || {
                assert!(
                    !authorized,
                    "completed turn must return after authorization"
                );
                authorized = true;
                true
            },
            async |_| -> Result<SummaryFrame, ()> { panic!("completed turn must not query") },
            async |_, _| -> Result<Vec<Record>, ()> { panic!("completed turn must not fetch") },
            |_| -> Result<(), ()> { panic!("completed turn must not commit") },
        )
        .await
        .unwrap();
    assert!(repeated.complete);
    assert_eq!(repeated.committed, 0);
}

#[tokio::test]
async fn a_discovery_only_turn_retains_pending_records_without_reporting_completion() {
    let mut remote = RangeIndex::default();
    let id = [3; 32];
    remote.insert(id);
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
    let limits = DriverLimits {
        pull: PullTurnLimits {
            requests: 1,
            ..PullTurnLimits::default()
        },
        ..DriverLimits::default()
    };
    let discovery = driver
        .turn(
            &mut local,
            limits,
            || true,
            async |prefix| Ok::<_, ()>(remote.frame([1; 32], [4; 32], prefix)),
            async |_, _| -> Result<Vec<Record>, ()> { panic!("no request remains to fetch") },
            |_| -> Result<(), ()> { panic!("discovery must not commit") },
        )
        .await
        .unwrap();
    assert!(!discovery.complete);
    assert_eq!(discovery.requests, 1);
    assert_eq!(discovery.committed, 0);

    let resumed = driver
        .turn(
            &mut local,
            limits,
            || true,
            async |_| -> Result<SummaryFrame, ()> { panic!("discovery is already finished") },
            async |ids, _| {
                assert_eq!(ids, [id]);
                Ok::<_, ()>(vec![Record { id, body: vec![1] }])
            },
            |_| Ok::<_, ()>(()),
        )
        .await
        .unwrap();
    assert!(resumed.complete);
    assert_eq!(resumed.requests, 1);
    assert_eq!(resumed.committed, 1);
}

#[tokio::test]
async fn finishing_discovery_budget_does_not_defer_already_discovered_records() {
    let mut remote = RangeIndex::default();
    let first = [1; 32];
    remote.insert(first);
    remote.insert([255; 32]);

    let valid = DriverLimits::default();
    for limits in [
        DriverLimits { nodes: 2, ..valid },
        DriverLimits { pages: 2, ..valid },
        DriverLimits {
            scanned: 2,
            ..valid
        },
        DriverLimits {
            pull: PullTurnLimits {
                requests: 3,
                ..valid.pull
            },
            ..valid
        },
    ] {
        let mut local = RangeIndex::default();
        let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
        let mut queries = 0;
        let result = driver
            .turn(
                &mut local,
                limits,
                || true,
                async |prefix| {
                    queries += 1;
                    assert!(
                        queries <= 2,
                        "reserve the next request for the discovered body"
                    );
                    let mut frame = remote.frame([1; 32], [4; 32], prefix);
                    if prefix == mesh_replication::range::Prefix::root() {
                        frame.leaves.clear();
                    }
                    Ok::<_, ()>(frame)
                },
                async |ids, _| {
                    assert_eq!(ids, [first]);
                    Ok::<_, ()>(vec![Record {
                        id: first,
                        body: vec![1],
                    }])
                },
                |records| {
                    assert_eq!(records[0].id, first);
                    Ok::<_, ()>(())
                },
            )
            .await
            .unwrap();
        assert_eq!(queries, 2);
        assert_eq!(result.requests, 3);
        assert_eq!(result.committed, 1);
        assert!(!result.complete);
    }
}

#[tokio::test]
async fn later_discovery_batches_use_only_remaining_turn_allowances() {
    let mut remote = RangeIndex::default();
    for id in [[1; 32], [2; 32], [128; 32], [192; 32]] {
        remote.insert(id);
    }
    let defaults = DriverLimits::default();
    let limits = DriverLimits {
        batch: PullLimits {
            records_per_batch: 2,
            ..defaults.batch
        },
        pull: PullTurnLimits {
            records: 3,
            bytes: 3,
            ..defaults.pull
        },
        ..defaults
    };
    let [_, right] = Prefix::root().children().unwrap();
    for (split_right, last_query) in [(false, 3), (true, 4)] {
        let mut local = RangeIndex::default();
        let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
        let mut fetches = Vec::new();
        let queries = std::cell::Cell::new(0);
        let result = driver
            .turn(
                &mut local,
                limits,
                || true,
                async |prefix| {
                    queries.set(queries.get() + 1);
                    assert!(
                        queries.get() <= last_query + 1,
                        "discovery must remain bounded"
                    );
                    let mut frame = remote.frame([1; 32], [4; 32], prefix);
                    if prefix == Prefix::root() || (split_right && prefix == right) {
                        frame.leaves.clear();
                    }
                    Ok::<_, ()>(frame)
                },
                async |ids, budget| {
                    fetches.push((ids.to_vec(), budget, queries.get()));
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
        assert_eq!(
            fetches,
            [
                (vec![[1; 32], [2; 32]], 3, 2),
                (vec![[128; 32]], 1, last_query)
            ]
        );
        assert_eq!(result.requests, queries.get() + 2);
        assert_eq!(result.committed, 3);
        assert_eq!(result.bytes, 3);
        assert!(!result.complete);
    }
}

#[tokio::test]
async fn discovery_requests_count_toward_the_fetch_budget() {
    let mut remote = RangeIndex::default();
    remote.insert([1; 32]);
    remote.insert([2; 32]);
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
    let valid = DriverLimits::default();
    let limits = DriverLimits {
        batch: PullLimits {
            records_per_batch: 1,
            ..valid.batch
        },
        pull: PullTurnLimits {
            requests: 2,
            ..valid.pull
        },
        ..valid
    };
    let mut fetches = 0;
    let mut authorization_checks = 0;
    let progress = driver
        .turn(
            &mut local,
            limits,
            || {
                authorization_checks += 1;
                assert!(authorization_checks <= 32, "turn did not make progress");
                true
            },
            async |prefix| Ok::<_, ()>(remote.frame([1; 32], [4; 32], prefix)),
            async |ids, _| {
                fetches += 1;
                assert_eq!(fetches, 1);
                assert_eq!(ids, [[1; 32]]);
                Ok::<_, ()>(vec![Record {
                    id: ids[0],
                    body: vec![1],
                }])
            },
            |_| Ok::<_, ()>(()),
        )
        .await
        .unwrap();
    assert_eq!(progress.requests, 2);
    assert_eq!(progress.committed, 1);
    assert!(!progress.complete);
}

#[tokio::test]
async fn driver_resumes_default_budget_and_invalidates_external_index_changes() {
    let mut remote = RangeIndex::default();
    for n in 0u8..201 {
        remote.insert([n; 32]);
    }
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
    let mut turns = 0;
    loop {
        let result = driver
            .turn(
                &mut local,
                DriverLimits::default(),
                || true,
                async |p| Ok::<_, ()>(remote.frame([1; 32], [4; 32], p)),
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
        assert!(result.requests <= 8);
        assert!(result.pages <= 8);
        assert!(result.committed <= 200);
        turns += 1;
        if result.complete {
            break;
        }
        assert!(turns < 100);
    }
    assert!(turns > 1);
    local.insert([255; 32]);
    assert!(matches!(
        driver
            .turn(
                &mut local,
                DriverLimits::default(),
                || true,
                async |p| Ok::<_, ()>(remote.frame([1; 32], [4; 32], p)),
                async |_, _| Ok::<_, ()>(vec![]),
                |_| Ok::<_, ()>(())
            )
            .await,
        Err(mesh_replication::driver::DriverError::Invalidated { .. })
    ));
}

#[tokio::test]
async fn revocation_during_fetch_prevents_commit_and_completion() {
    use std::cell::Cell;
    let authorized = Cell::new(true);
    let mut remote = RangeIndex::default();
    remote.insert([3; 32]);
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
    let result = driver
        .turn(
            &mut local,
            DriverLimits::default(),
            || authorized.get(),
            async |p| Ok::<_, ()>(remote.frame([1; 32], [4; 32], p)),
            async |ids, _| {
                authorized.set(false);
                Ok::<_, ()>(vec![Record {
                    id: ids[0],
                    body: vec![1],
                }])
            },
            |_| -> Result<(), ()> { panic!("revoked commit") },
        )
        .await;
    assert!(result.is_err());
    assert_eq!(local.revision(), 0);
}

#[tokio::test]
async fn revocation_at_a_commit_boundary_stops_the_next_fetch() {
    use mesh_replication::{driver::FetchError, pull::PullErrorKind};
    use std::cell::Cell;

    let authorized = Cell::new(true);
    let mut remote = RangeIndex::default();
    for id in [[1; 32], [2; 32]] {
        remote.insert(id);
    }
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
    let defaults = DriverLimits::default();
    let limits = DriverLimits {
        batch: PullLimits {
            records_per_batch: 1,
            ..defaults.batch
        },
        ..defaults
    };
    let error = driver
        .turn(
            &mut local,
            limits,
            || authorized.get(),
            async |p| Ok::<_, ()>(remote.frame([1; 32], [4; 32], p)),
            async |ids, _| {
                assert!(authorized.get(), "a revoked fetch must never start");
                Ok::<_, ()>(vec![Record {
                    id: ids[0],
                    body: vec![1],
                }])
            },
            |records| {
                assert_eq!(records[0].id, [1; 32]);
                authorized.set(false);
                Ok::<_, ()>(())
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        DriverError::Pull { progress, error }
            if progress.committed == 1 && matches!(error.kind, PullErrorKind::Fetch(FetchError::Invalidated))
    ));
    assert!(local.contains(&[1; 32]));
    assert!(!local.contains(&[2; 32]));
}

#[tokio::test]
async fn cancelled_fetch_retains_discovered_work_and_failed_commit_can_retry() {
    let mut remote = RangeIndex::default();
    remote.insert([3; 32]);
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
    let mut future = Box::pin(driver.turn(
        &mut local,
        DriverLimits::default(),
        || true,
        async |p| Ok::<_, ()>(remote.frame([1; 32], [4; 32], p)),
        async |_, _| std::future::pending::<Result<Vec<Record>, ()>>().await,
        |_| Ok::<_, ()>(()),
    ));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(std::future::Future::poll(future.as_mut(), &mut cx).is_pending());
    drop(future);
    let error = driver
        .turn(
            &mut local,
            DriverLimits::default(),
            || true,
            async |_| -> Result<_, ()> { panic!("discovered leaf should be retained") },
            async |ids, _| {
                Ok::<_, ()>(vec![Record {
                    id: ids[0],
                    body: vec![1],
                }])
            },
            |_| Err(()),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        mesh_replication::driver::DriverError::Pull {
            progress: mesh_replication::driver::DriverProgress { committed: 0, .. },
            ..
        }
    ));
    let result = driver
        .turn(
            &mut local,
            DriverLimits::default(),
            || true,
            async |_| -> Result<_, ()> { panic!("discovered leaf should be retained") },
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
    assert!(result.complete);
    assert_eq!(result.committed, 1);
}

#[tokio::test]
async fn cancellation_after_a_committed_batch_keeps_index_and_checkpoint_in_step() {
    use std::cell::Cell;
    let mut remote = RangeIndex::default();
    remote.insert([3; 32]);
    remote.insert([4; 32]);
    let mut local = RangeIndex::default();
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [4; 32]);
    let calls = Cell::new(0);
    let limits = DriverLimits {
        pull: mesh_replication::pull::PullTurnLimits {
            requests: 1024,
            ..Default::default()
        },
        nodes: 1024,
        pages: 1024,
        scanned: 1024,
        batch: mesh_replication::pull::PullLimits {
            records_per_batch: 1,
            bytes_per_batch: 100,
        },
    };
    let mut future = Box::pin(driver.turn(
        &mut local,
        limits,
        || true,
        async |p| Ok::<_, ()>(remote.frame([1; 32], [4; 32], p)),
        async |ids, _| {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                std::future::pending::<()>().await;
            }
            Ok::<_, ()>(vec![Record {
                id: ids[0],
                body: vec![1],
            }])
        },
        |_| Ok::<_, ()>(()),
    ));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(std::future::Future::poll(future.as_mut(), &mut cx).is_pending());
    drop(future);
    assert_eq!(
        local.summary(mesh_replication::range::Prefix::root()).count,
        1
    );
    let result = driver
        .turn(
            &mut local,
            limits,
            || true,
            async |p| Ok::<_, ()>(remote.frame([1; 32], [4; 32], p)),
            async |ids, _| {
                assert_eq!(ids, &[[4; 32]]);
                Ok::<_, ()>(vec![Record {
                    id: ids[0],
                    body: vec![1],
                }])
            },
            |_| Ok::<_, ()>(()),
        )
        .await
        .unwrap();
    assert!(result.complete);
    assert_eq!(result.committed, 1);
}

#[tokio::test]
async fn completed_driver_rejects_a_rebuilt_same_revision_different_set() {
    let mut remote = RangeIndex::default();
    remote.insert([1; 32]);
    let mut local = RangeIndex::default();
    local.insert([1; 32]);
    let mut driver = SyncDriver::new([1; 32], [2; 32], &local, remote.revision(), [3; 32]);
    let p = driver
        .turn(
            &mut local,
            DriverLimits::default(),
            || true,
            async |prefix| Ok::<_, ()>(remote.frame([1; 32], [3; 32], prefix)),
            async |_, _| -> Result<Vec<Record>, ()> { panic!("equal sets need no body") },
            |_| Ok::<_, ()>(()),
        )
        .await
        .unwrap();
    assert!(p.complete);
    let revision = local.revision();
    let mut replacement = RangeIndex::default();
    replacement.insert([2; 32]);
    assert_eq!(revision, replacement.revision());
    let p = driver
        .turn(
            &mut replacement,
            DriverLimits::default(),
            || true,
            async |_| -> Result<_, ()> { panic!("stale driver must fail before querying") },
            async |_, _| -> Result<Vec<Record>, ()> {
                panic!("stale driver must fail before fetching")
            },
            |_| Ok::<_, ()>(()),
        )
        .await;
    assert!(matches!(
        p,
        Err(mesh_replication::driver::DriverError::Invalidated { .. })
    ));
}
