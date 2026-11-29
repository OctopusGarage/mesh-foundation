use mesh_mailbox::delta::{DeltaCursor, DeltaError, DeltaPosition, WindowSelection};
use mesh_mailbox::{MailboxCursor, MailboxDeltaPage, ScopeId};

#[test]
fn stored_window_must_fit_source_bounds_and_incomplete_pages_must_advance() {
    let current = MailboxCursor {
        store_uuid: [1; 16],
        scope: ScopeId::new([2; 32]),
        epoch: 0,
        revision: 4,
        after: 8,
        window: None,
    };
    let mut prior = MailboxCursor {
        revision: 2,
        after: 3,
        ..current.clone()
    };
    for window in [(3, 2), (8, 4)] {
        prior.window = Some(window);
        assert!(prior.accepts(&current));
    }
    for window in [(2, 3), (9, 3), (5, 1), (5, 5)] {
        prior.window = Some(window);
        assert!(!prior.accepts(&current));
    }
    for (window, valid) in [((3, 2), false), ((4, 1), false), ((4, 2), true)] {
        prior.window = Some(window);
        let page = MailboxDeltaPage {
            cursor: prior.clone(),
            ids: vec![],
            complete: false,
            reset: false,
        };
        assert_eq!(page.is_well_formed(current.scope, 1), valid);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Cursor {
    generation: u64,
    position: DeltaPosition,
}
impl DeltaCursor for Cursor {
    fn accepts(&self, current: &Self) -> bool {
        self.generation == current.generation
            && self.position.after <= current.position.after
            && self.position.revision <= current.position.revision
    }
    fn position(&self) -> DeltaPosition {
        self.position
    }
    fn set_position(&mut self, position: DeltaPosition) {
        self.position = position;
    }
}
fn cursor(generation: u64, after: i64, revision: i64) -> Cursor {
    Cursor {
        generation,
        position: DeltaPosition {
            after,
            revision,
            window: None,
        },
    }
}
#[test]
fn host_binding_and_id_types_share_one_finite_window_engine() {
    let current = cursor(1, 20, 4);
    let WindowSelection::Scan(mut scan) =
        WindowSelection::<_, u32>::open(&current, None, 1).unwrap()
    else {
        panic!()
    };
    assert_eq!(scan.lower(), 0);
    assert_eq!(scan.query_limit(), 2);
    scan.push(0, 6).unwrap();
    assert!(!scan.accept_row());
    let first = scan.finish();
    assert_eq!(first.ids, [6]);
    assert_eq!(first.cursor.position.window, Some((20, 4)));
    let WindowSelection::Scan(mut next) =
        WindowSelection::open(&cursor(1, 30, 5), Some(&first.cursor), 1).unwrap()
    else {
        panic!()
    };
    assert_eq!(next.lower(), 1);
    next.push(12, 8u32).unwrap();
    let end = next.finish();
    assert_eq!(end.cursor, current);
    assert!(end.complete);
    assert_eq!(end.ids, [8]);
    let WindowSelection::Scan(mut reset) =
        WindowSelection::<_, u32>::open(&cursor(2, 30, 5), Some(&first.cursor), 1).unwrap()
    else {
        panic!()
    };
    assert_eq!(reset.lower(), 0);
    reset.push(0, 9).unwrap();
    let page = reset.finish();
    assert!(page.reset);
    assert_eq!(page.cursor.generation, 2);
    assert_eq!(page.ids, [9]);
}
#[test]
fn lookahead_and_budget_deferral_never_acknowledge_unconsumed_rows() {
    let current = cursor(1, 20, 4);
    let WindowSelection::Scan(mut scan) =
        WindowSelection::<_, u32>::open(&current, None, 2).unwrap()
    else {
        panic!()
    };
    assert!(scan.push(-1, 1).is_err());
    scan.push(10, 7).unwrap();
    scan.defer_remaining();
    let page = scan.finish();
    assert!(!page.complete);
    assert_eq!(page.cursor.position.after, 11);
    assert_eq!(page.cursor.position.window, Some((20, 4)));
    assert!(WindowSelection::<_, u32>::open(&current, None, usize::MAX).is_err());
    assert!(matches!(
        WindowSelection::<_, u32>::open(&current, None, 0),
        Err(DeltaError::InvalidLimit)
    ));
    if let Ok(limit) = usize::try_from(i64::MAX) {
        assert!(matches!(
            WindowSelection::<_, ()>::open(&current, None, limit),
            Err(DeltaError::InvalidLimit)
        ));
    }
}

#[test]
fn finite_window_matches_reference_over_small_sparse_histories() {
    const WIDTH: i64 = 6;
    for occupied in 0..(1 << WIDTH) {
        let expected: Vec<_> = (0..WIDTH)
            .filter(|ordinal| occupied & (1 << ordinal) != 0)
            .collect();
        for limit in 1..=WIDTH as usize {
            let initial = cursor(1, WIDTH, 1);
            let appended = cursor(1, WIDTH + 1, 2);
            let mut prior = None;
            let mut observed = Vec::new();
            for step in 0..=WIDTH {
                let current = if step == 0 { &initial } else { &appended };
                let WindowSelection::Scan(mut scan) =
                    WindowSelection::open(current, prior.as_ref(), limit).unwrap()
                else {
                    panic!("a fresh or incomplete window must scan");
                };
                let lower = scan.lower();
                let upper = scan.upper();
                assert_eq!(upper, WIDTH);
                for &ordinal in expected.iter().filter(|&&n| lower <= n && n < upper) {
                    if !scan.accept_row() {
                        break;
                    }
                    scan.push(ordinal, ordinal).unwrap();
                }
                let page = scan.finish();
                assert!(!page.reset);
                assert!(page.ids.len() <= limit);
                assert_eq!(page.cursor.position.revision, i64::from(page.complete));
                observed.extend(page.ids);
                prior = Some(page.cursor);
                if page.complete {
                    break;
                }
            }
            assert_eq!(observed, expected);
            assert_eq!(prior.as_ref(), Some(&initial));

            let WindowSelection::Scan(mut scan) =
                WindowSelection::open(&appended, prior.as_ref(), limit).unwrap()
            else {
                panic!("the appended row needs a new window");
            };
            assert_eq!((scan.lower(), scan.upper()), (WIDTH, WIDTH + 1));
            scan.push(WIDTH, WIDTH).unwrap();
            let page = scan.finish();
            assert_eq!(page.ids, [WIDTH]);
            assert!(page.complete);
            assert_eq!(page.cursor, appended);
        }
    }
}
