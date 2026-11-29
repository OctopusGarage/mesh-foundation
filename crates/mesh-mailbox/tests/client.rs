use mesh_mailbox::{
    Record, RecordId, ScopeId,
    client::{MailboxTurnErrorKind, MailboxTurnLimits, sync_turn},
    model::{MailboxCursor, MailboxDeltaPage},
    ports::MailboxTransport,
};
use mesh_replication::pull::PullTurnLimits;
use std::{collections::VecDeque, time::Duration};
struct Queue {
    pages: VecDeque<MailboxDeltaPage>,
    bodies: VecDeque<Vec<Record>>,
    pending_body: bool,
    calls: usize,
}
impl Queue {
    fn new(pages: Vec<MailboxDeltaPage>, bodies: Vec<Vec<Record>>) -> Self {
        Self {
            pages: pages.into(),
            bodies: bodies.into(),
            pending_body: false,
            calls: 0,
        }
    }
}
impl MailboxTransport for Queue {
    type Error = &'static str;
    async fn delta(
        &mut self,
        _: ScopeId,
        _: Option<&MailboxCursor>,
        _: usize,
        _: usize,
    ) -> Result<MailboxDeltaPage, Self::Error> {
        self.calls += 1;
        self.pages.pop_front().ok_or("closed")
    }
    async fn bodies(
        &mut self,
        _: ScopeId,
        _: &MailboxCursor,
        _: &[RecordId],
        _: usize,
    ) -> Result<Vec<Record>, Self::Error> {
        self.calls += 1;
        if self.pending_body {
            std::future::pending().await
        } else {
            self.bodies.pop_front().ok_or("closed")
        }
    }
}
fn scope() -> ScopeId {
    ScopeId::new([1; 32])
}
fn cursor(after: i64) -> MailboxCursor {
    MailboxCursor {
        store_uuid: [1; 16],
        scope: scope(),
        epoch: 0,
        revision: 3,
        after,
        window: None,
    }
}
fn page(after: i64, ids: Vec<RecordId>, complete: bool) -> MailboxDeltaPage {
    let mut c = cursor(after);
    if !complete {
        c.window = Some((3, 3));
    }
    MailboxDeltaPage {
        cursor: c,
        ids,
        complete,
        reset: false,
    }
}
fn record(byte: u8) -> Record {
    Record::new(scope(), vec![byte])
}
#[tokio::test]
async fn empty_completion_is_committed_and_failed_commit_keeps_prior() {
    let prior = cursor(0);
    let p = page(3, vec![], true);
    let mut q = Queue::new(vec![p.clone()], vec![]);
    let mut saved = None;
    let result = sync_turn(
        &mut q,
        scope(),
        Some(prior.clone()),
        MailboxTurnLimits::default(),
        |r, c| {
            assert!(r.is_empty());
            saved = Some(c.clone());
            Ok::<_, ()>(())
        },
    )
    .await
    .unwrap();
    assert!(result.work.complete);
    assert_eq!(saved, Some(p.cursor.clone()));
    let mut q = Queue::new(vec![p], vec![]);
    let err = sync_turn(
        &mut q,
        scope(),
        Some(prior.clone()),
        MailboxTurnLimits::default(),
        |_, _| Err::<(), _>("disk full"),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err.kind,
        MailboxTurnErrorKind::Commit("disk full")
    ));
    assert_eq!(err.progress.cursor, Some(prior));
}
#[tokio::test]
async fn initial_and_resumed_nonadvancing_pages_never_acknowledge() {
    for prior in [None, Some(cursor(0))] {
        let mut q = Queue::new(vec![page(0, vec![], false)], vec![]);
        let mut saved = false;
        let err = sync_turn(
            &mut q,
            scope(),
            prior.clone(),
            MailboxTurnLimits::default(),
            |_, _| {
                saved = true;
                Ok::<_, ()>(())
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err.kind, MailboxTurnErrorKind::InvalidPage));
        assert!(!saved);
        assert_eq!(err.progress.cursor, prior);
    }
}
#[tokio::test]
async fn source_reset_cannot_acknowledge_a_new_identity() {
    let mut p = page(0, vec![], true);
    p.reset = true;
    p.cursor.store_uuid = [9; 16];
    let mut q = Queue::new(vec![p], vec![]);
    let err = sync_turn(
        &mut q,
        scope(),
        Some(cursor(0)),
        MailboxTurnLimits::default(),
        |_, _| Ok::<_, ()>(()),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err.kind,
        MailboxTurnErrorKind::CheckpointInvalidated
    ));
    assert_eq!(err.progress.cursor, Some(cursor(0)));
}
#[tokio::test]
async fn unfinished_window_cannot_move_or_finish_before_its_upper() {
    let mut prior = cursor(1);
    prior.window = Some((3, 3));
    for (after, window) in [(2, Some((4, 4))), (2, None)] {
        let mut p = page(after, vec![], window.is_none());
        p.cursor.window = window;
        let mut q = Queue::new(vec![p], vec![]);
        let err = sync_turn(
            &mut q,
            scope(),
            Some(prior.clone()),
            MailboxTurnLimits::default(),
            |_, _| Ok::<_, ()>(()),
        )
        .await
        .unwrap_err();
        assert!(matches!(err.kind, MailboxTurnErrorKind::InvalidPage));
        assert_eq!(err.progress.cursor, Some(prior.clone()));
    }
}
#[tokio::test]
async fn resumed_completion_must_keep_source_and_revision_and_account_for_each_id() {
    let prior = cursor(2);
    let same_cursor = page(2, vec![], true);
    let mut q = Queue::new(vec![same_cursor.clone()], vec![]);
    let progress = sync_turn(
        &mut q,
        scope(),
        Some(prior.clone()),
        MailboxTurnLimits::default(),
        |records, cursor| {
            assert!(records.is_empty());
            assert_eq!(cursor, &prior);
            Ok::<_, ()>(())
        },
    )
    .await
    .unwrap();
    assert!(progress.work.complete);

    let mut different_source = same_cursor.clone();
    different_source.cursor.store_uuid = [9; 16];
    let mut lower_revision = same_cursor;
    lower_revision.cursor.revision -= 1;
    for candidate in [
        different_source,
        lower_revision,
        page(1, vec![], true),
        page(2, vec![record(1).id], true),
    ] {
        let mut q = Queue::new(vec![candidate], vec![]);
        let error = sync_turn(
            &mut q,
            scope(),
            Some(prior.clone()),
            MailboxTurnLimits::default(),
            |_, _| -> Result<(), ()> { panic!("invalid page must not commit") },
        )
        .await
        .unwrap_err();
        assert!(matches!(error.kind, MailboxTurnErrorKind::InvalidPage));
        assert_eq!(error.progress.cursor.as_ref(), Some(&prior));
        assert_eq!(q.calls, 1);
    }
}

#[tokio::test]
async fn duplicate_ids_wrong_scope_and_oversized_pages_fail_before_body_fetch() {
    let r = record(1);
    let mut wrong = page(1, vec![r.id], true);
    wrong.cursor.scope = ScopeId::new([8; 32]);
    for p in [
        page(3, vec![r.id, r.id], true),
        wrong,
        page(3, vec![record(1).id, record(2).id], true),
    ] {
        let mut q = Queue::new(vec![p], vec![]);
        let limits = MailboxTurnLimits {
            page_records: 1,
            ..Default::default()
        };
        let err = sync_turn(&mut q, scope(), None, limits, |_, _| Ok::<_, ()>(()))
            .await
            .unwrap_err();
        assert!(matches!(err.kind, MailboxTurnErrorKind::InvalidPage));
        assert_eq!(q.calls, 1);
    }
}
#[tokio::test]
async fn hash_scope_order_and_byte_validation_precede_commit() {
    let r = record(1);
    let mut bad_hash = r.clone();
    bad_hash.body[0] = 2;
    let mut bad_scope = r.clone();
    bad_scope.scope = ScopeId::new([7; 32]);
    for body in [
        bad_hash,
        bad_scope,
        record(2),
        Record::new(scope(), vec![0; 2048]),
    ] {
        let mut q = Queue::new(vec![page(3, vec![r.id], true)], vec![vec![body]]);
        let mut saved = false;
        let mut limits = MailboxTurnLimits::default();
        limits.work.bytes = 1024;
        let err = sync_turn(&mut q, scope(), None, limits, |_, _| {
            saved = true;
            Ok::<_, ()>(())
        })
        .await
        .unwrap_err();
        assert!(matches!(
            err.kind,
            MailboxTurnErrorKind::InvalidRecords | MailboxTurnErrorKind::BodyLimit
        ));
        assert!(!saved);
        assert!(err.progress.cursor.is_none());
    }
}
#[tokio::test]
async fn a_one_byte_payload_budget_and_one_request_probe_are_valid() {
    let r = record(1);
    let limits = MailboxTurnLimits {
        work: PullTurnLimits {
            records: 1,
            bytes: 1,
            requests: 2,
        },
        pages: 1,
        page_records: 1,
    };
    let mut q = Queue::new(vec![page(3, vec![r.id], true)], vec![vec![r.clone()]]);
    let p = sync_turn(&mut q, scope(), None, limits, |_, _| Ok::<_, ()>(()))
        .await
        .unwrap();
    assert_eq!(p.work.bytes, 1);
    assert!(p.work.complete);
    let mut q = Queue::new(vec![page(3, vec![r.id], true)], vec![]);
    let mut limits = limits;
    limits.work.requests = 1;
    let p = sync_turn(&mut q, scope(), None, limits, |_, _| -> Result<(), ()> {
        panic!("no body commit")
    })
    .await;
    assert!(p.is_ok());
    assert_eq!(q.calls, 1);
}
#[tokio::test]
async fn invalid_budget_or_cursor_stops_before_transport() {
    let valid = MailboxTurnLimits::default();
    let mut no_requests = valid;
    no_requests.work.requests = 0;
    for (limits, prior) in [(no_requests, Some(cursor(0))), (valid, Some(cursor(-1)))] {
        let mut q = Queue::new(vec![], vec![]);
        let error = sync_turn(&mut q, scope(), prior.clone(), limits, |_, _| {
            panic!("invalid turn must not commit")
        })
        .await
        .unwrap_err();
        assert!(matches!(
            error.kind,
            MailboxTurnErrorKind::<_, ()>::InvalidLimits
        ));
        assert_eq!(error.progress.cursor, prior);
        assert_eq!(q.calls, 0);
    }
}

#[tokio::test]
async fn reaching_any_turn_budget_saves_progress_without_requesting_another_page() {
    let one_page = page(1, vec![record(1).id], false);
    let generous = MailboxTurnLimits::default();
    for limits in [
        MailboxTurnLimits {
            pages: 1,
            ..generous
        },
        MailboxTurnLimits {
            work: PullTurnLimits {
                requests: 2,
                ..generous.work
            },
            ..generous
        },
        MailboxTurnLimits {
            work: PullTurnLimits {
                records: 1,
                ..generous.work
            },
            ..generous
        },
        MailboxTurnLimits {
            work: PullTurnLimits {
                bytes: 1,
                ..generous.work
            },
            ..generous
        },
    ] {
        let body = record(1);
        let mut q = Queue::new(vec![one_page.clone()], vec![vec![body.clone()]]);
        let mut commits = 0;
        let progress = sync_turn(&mut q, scope(), None, limits, |records, cursor| {
            assert_eq!(records, std::slice::from_ref(&body));
            assert_eq!(cursor, &one_page.cursor);
            commits += 1;
            Ok::<_, ()>(())
        })
        .await
        .unwrap();
        assert_eq!(commits, 1);
        assert_eq!(q.calls, 2);
        assert_eq!(progress.pages, 1);
        assert_eq!(progress.cursor.as_ref(), Some(&one_page.cursor));
        assert!(!progress.work.complete);
    }
}

#[tokio::test]
async fn later_pages_use_only_the_remaining_record_and_byte_budgets() {
    let first = record(1);
    let large = Record::new(scope(), vec![2; 2]);
    let extra = record(3);
    let initial = page(1, vec![first.id], false);
    let limits = MailboxTurnLimits {
        work: PullTurnLimits {
            records: 2,
            bytes: 2,
            requests: 4,
        },
        ..MailboxTurnLimits::default()
    };
    for (candidate, failure, calls) in [
        (
            page(3, vec![large.id, extra.id], true),
            MailboxTurnErrorKind::InvalidPage,
            3,
        ),
        (
            page(3, vec![large.id], true),
            MailboxTurnErrorKind::BodyLimit,
            4,
        ),
    ] {
        let mut q = Queue::new(
            vec![initial.clone(), candidate],
            vec![vec![first.clone()], vec![large.clone()]],
        );
        let result = sync_turn(&mut q, scope(), None, limits, |records, cursor| {
            assert_eq!(records, std::slice::from_ref(&first));
            assert_eq!(cursor, &initial.cursor);
            Ok::<_, ()>(())
        })
        .await
        .unwrap_err();
        assert_eq!(
            std::mem::discriminant(&result.kind),
            std::mem::discriminant(&failure)
        );
        assert_eq!(q.calls, calls);
        assert_eq!(result.progress.work.committed, 1);
        assert_eq!(result.progress.work.bytes, 1);
        assert_eq!(result.progress.cursor.as_ref(), Some(&initial.cursor));
    }
}

#[tokio::test]
async fn cancellation_while_loading_a_body_keeps_the_cursor_unacknowledged() {
    let r = record(1);
    let mut q = Queue::new(vec![page(3, vec![r.id], true)], vec![]);
    q.pending_body = true;
    let mut committed = false;
    let result = tokio::time::timeout(
        Duration::from_millis(10),
        sync_turn(
            &mut q,
            scope(),
            Some(cursor(0)),
            MailboxTurnLimits::default(),
            |_, _| {
                committed = true;
                Ok::<_, ()>(())
            },
        ),
    )
    .await;
    assert!(result.is_err());
    assert!(!committed);
}
#[tokio::test]
async fn later_failure_preserves_only_earlier_atomic_page_progress() {
    let first = record(1);
    let second = record(2);
    let mut bad = second.clone();
    bad.body[0] = 3;
    let mut q = Queue::new(
        vec![
            page(1, vec![first.id], false),
            page(3, vec![second.id], true),
        ],
        vec![vec![first], vec![bad]],
    );
    let mut committed = 0;
    let err = sync_turn(
        &mut q,
        scope(),
        None,
        MailboxTurnLimits::default(),
        |r, _| {
            committed += r.len();
            Ok::<_, ()>(())
        },
    )
    .await
    .unwrap_err();
    assert_eq!(committed, 1);
    assert_eq!(err.progress.work.committed, 1);
    assert_eq!(err.progress.cursor.unwrap().after, 1);
}

#[test]
fn turn_errors_report_committed_progress_and_preserve_underlying_causes() {
    use mesh_mailbox::client::{MailboxProgress, MailboxTurnError};
    use std::{error::Error, io};

    let cases = [
        (MailboxTurnErrorKind::InvalidLimits, "invalid limits", None),
        (
            MailboxTurnErrorKind::Transport(io::Error::other("offline")),
            "transport: offline",
            Some("offline"),
        ),
        (MailboxTurnErrorKind::InvalidPage, "invalid page", None),
        (
            MailboxTurnErrorKind::InvalidRecords,
            "invalid records",
            None,
        ),
        (MailboxTurnErrorKind::BodyLimit, "payload byte limit", None),
        (
            MailboxTurnErrorKind::Commit(io::Error::other("disk full")),
            "commit: disk full",
            Some("disk full"),
        ),
        (
            MailboxTurnErrorKind::CheckpointInvalidated,
            "checkpoint invalidated",
            None,
        ),
    ];

    for (kind, detail, source) in cases {
        let mut progress = MailboxProgress::default();
        progress.work.committed = 3;
        let error = MailboxTurnError {
            progress: Box::new(progress),
            kind,
        };
        assert_eq!(
            error.to_string(),
            format!("mailbox turn stopped after 3 committed records: {detail}")
        );
        assert_eq!(error.source().map(ToString::to_string).as_deref(), source);
    }
}
