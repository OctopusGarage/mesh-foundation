use mesh_replication::session::*;
use std::collections::VecDeque;

struct Session(VecDeque<Vec<u8>>);

impl ReconciliationSession for Session {
    type Peer = ();
    type Error = &'static str;

    fn peer_identity(&self) -> &Self::Peer {
        &()
    }

    async fn send(&mut self, _frame: &[u8]) -> Result<(), Self::Error> {
        unreachable!("the receiver never writes")
    }

    async fn recv(&mut self) -> Result<Vec<u8>, Self::Error> {
        self.0.pop_front().ok_or("closed")
    }
}

fn decode(frame: &[u8]) -> Result<HaveFrame<u8>, &'static str> {
    let (more, ids) = frame.split_first().ok_or("missing header")?;
    Ok(HaveFrame {
        ids: ids.to_vec(),
        more: *more != 0,
    })
}

fn limits() -> HaveLimits {
    HaveLimits {
        ids_per_frame: 2,
        frames: 3,
        total_ids: 3,
    }
}

#[tokio::test]
async fn preserves_duplicates_and_accepts_exact_terminal_boundary() {
    let mut session = Session([vec![1, 8, 8], vec![0, 9]].into());
    assert_eq!(
        receive_have(&mut session, limits(), decode).await.unwrap(),
        [8, 8, 9]
    );
}

#[tokio::test]
async fn rejects_per_frame_total_and_continuation_limits() {
    for chunks in [
        vec![vec![0, 1, 2, 3]],
        vec![vec![1, 1, 2], vec![0, 3, 4]],
        vec![vec![1], vec![1], vec![1]],
    ] {
        let mut session = Session(chunks.into());
        assert_eq!(
            receive_have(&mut session, limits(), decode).await,
            Err(HaveError::Limit)
        );
    }
}

#[tokio::test]
async fn preserves_decode_failure_and_premature_close() {
    for (chunks, expected) in [
        (vec![Vec::new()], "missing header"),
        (vec![vec![1, 1]], "closed"),
    ] {
        let mut session = Session(chunks.into());
        assert_eq!(
            receive_have(&mut session, limits(), decode).await,
            Err(HaveError::Exchange(expected))
        );
    }
}

struct Source(VecDeque<HavePage<u8, usize>>, bool);

impl HaveSource for Source {
    type Id = u8;
    type Cursor = usize;
    type Error = &'static str;

    fn page(
        &mut self,
        _: Option<&usize>,
        ids: usize,
        _: usize,
    ) -> Result<HavePage<u8, usize>, Self::Error> {
        let page = self.0.pop_front().ok_or("no page")?;
        assert!(page.ids.len() <= ids);
        Ok(page)
    }

    fn validate(&self) -> Result<(), Self::Error> {
        if self.1 {
            Err("authority retired")
        } else {
            Ok(())
        }
    }
}

struct Writer(Vec<Vec<u8>>);

impl ReconciliationSession for Writer {
    type Peer = ();
    type Error = &'static str;

    fn peer_identity(&self) -> &Self::Peer {
        &()
    }

    async fn send(&mut self, frame: &[u8]) -> Result<(), Self::Error> {
        self.0.push(frame.to_vec());
        Ok(())
    }

    async fn recv(&mut self) -> Result<Vec<u8>, Self::Error> {
        unreachable!()
    }
}

fn encode(frame: HaveFrame<u8>) -> Result<Vec<u8>, &'static str> {
    let mut bytes = vec![u8::from(frame.more)];
    bytes.extend(frame.ids);
    Ok(bytes)
}

#[tokio::test]
async fn inventory_limits_are_checked_before_authorization_or_transport() {
    use mesh_replication::{
        CompleteInventory,
        inventory_session::{InventorySender, receive_inventory, send_inventory},
        pull::MAX_RECORD_FRAME,
    };

    let ids = [[1; 32], [2; 32]];
    let inventory = CompleteInventory::from_ids(&ids, ids.len()).unwrap();
    let one_page = HaveLimits {
        ids_per_frame: 2,
        frames: 1,
        total_ids: 2,
    };
    let max_ids = (MAX_RECORD_FRAME - 38) / 32;
    let invalid_limits = [
        HaveLimits {
            frames: 0,
            ..one_page
        },
        HaveLimits {
            ids_per_frame: 0,
            ..one_page
        },
        HaveLimits {
            ids_per_frame: max_ids + 1,
            ..one_page
        },
    ];
    for limits in &invalid_limits {
        let mut reader = Session([vec![0]].into());
        assert!(matches!(
            receive_inventory(
                &mut reader,
                [1; 32],
                InventorySender::Requester,
                HaveLimits { ..*limits },
            )
            .await,
            Err(ReceiveInventoryError::Transfer(HaveError::Limit))
        ));
        assert_eq!(reader.0.len(), 1);
    }
    for limits in invalid_limits.into_iter().chain([
        HaveLimits {
            total_ids: 1,
            ..one_page
        },
        HaveLimits {
            ids_per_frame: 1,
            ..one_page
        },
    ]) {
        let mut writer = Writer(vec![]);
        let error = send_inventory(
            &mut writer,
            [1; 32],
            InventorySender::Requester,
            &inventory,
            limits,
            || panic!("invalid limits must fail before authorization"),
        )
        .await
        .unwrap_err();
        assert_eq!(error, HaveError::Limit);
        assert!(writer.0.is_empty());
    }

    let mut writer = Writer(vec![]);
    let exact = HaveLimits {
        ids_per_frame: max_ids,
        ..one_page
    };
    send_inventory(
        &mut writer,
        [1; 32],
        InventorySender::Requester,
        &inventory,
        exact,
        || Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(writer.0.len(), 1);
}

#[tokio::test]
async fn inventory_decoder_rejects_independent_frame_validation_failures() {
    use mesh_replication::{
        CompleteInventory,
        inventory_session::{
            InventoryFrameError, InventorySender, receive_inventory, send_inventory,
        },
    };

    let scope = [1; 32];
    let sender = InventorySender::Requester;
    let ids = [[2; 32], [3; 32]];
    let inventory = CompleteInventory::from_ids(&ids, ids.len()).unwrap();
    let limits = |ids_per_frame| HaveLimits {
        ids_per_frame,
        frames: 1,
        total_ids: ids.len(),
    };
    let mut writer = Writer(vec![]);
    send_inventory(&mut writer, scope, sender, &inventory, limits(2), || Ok(()))
        .await
        .unwrap();
    let frame = writer.0.pop().unwrap();
    let mut exact = Session([frame.clone()].into());
    let received = receive_inventory(&mut exact, scope, sender, limits(ids.len()))
        .await
        .unwrap();
    assert_eq!(received.fingerprint(), inventory.fingerprint());
    let mut wrong_prefix = frame.clone();
    wrong_prefix[0] ^= 1;
    let mut wrong_scope = frame.clone();
    wrong_scope[4] ^= 1;
    let mut wrong_sender = frame.clone();
    wrong_sender[36] = InventorySender::Responder as u8;
    let mut trailing = frame.clone();
    trailing.push(0);
    for (bytes, page_limit, expected) in [
        (frame[..4].to_vec(), 2, InventoryFrameError::InvalidFrame),
        (wrong_prefix, 2, InventoryFrameError::InvalidFrame),
        (wrong_scope, 2, InventoryFrameError::WrongScopeOrSender),
        (wrong_sender, 2, InventoryFrameError::WrongScopeOrSender),
        (trailing, 2, InventoryFrameError::InvalidFrame),
        (frame, 1, InventoryFrameError::InvalidFrame),
    ] {
        let mut session = Session([bytes].into());
        let result = receive_inventory(&mut session, scope, sender, limits(page_limit)).await;
        assert!(matches!(
            result,
            Err(ReceiveInventoryError::Transfer(HaveError::Exchange(error))) if error == expected
        ));
    }
}

#[tokio::test]
async fn sends_nonterminal_frames_only_after_lookahead_and_checks_exact_count() {
    let mut source = Source(
        [
            HavePage {
                ids: vec![1, 2],
                next: Some(1),
            },
            HavePage {
                ids: vec![],
                next: Some(2),
            },
            HavePage {
                ids: vec![3],
                next: None,
            },
        ]
        .into(),
        false,
    );
    let mut writer = Writer(Vec::new());
    send_have(&mut writer, &mut source, 3, limits(), encode, || {
        std::future::ready(())
    })
    .await
    .unwrap();
    assert_eq!(writer.0, [vec![1, 1, 2], vec![0, 3]]);

    let mut source = Source(
        [HavePage {
            ids: vec![],
            next: None,
        }]
        .into(),
        false,
    );
    let mut writer = Writer(Vec::new());
    assert_eq!(
        send_have(&mut writer, &mut source, 1, limits(), encode, || {
            std::future::ready(())
        })
        .await,
        Err(HaveError::CountMismatch)
    );
    assert!(writer.0.is_empty());
}

#[tokio::test]
async fn have_sender_checks_inventory_and_frame_limits_at_their_boundaries() {
    let valid = limits();
    for (count, limits) in [
        (
            0,
            HaveLimits {
                ids_per_frame: 0,
                ..valid
            },
        ),
        (valid.total_ids + 1, HaveLimits { ..valid }),
    ] {
        let mut source = Source(
            [HavePage {
                ids: vec![],
                next: None,
            }]
            .into(),
            false,
        );
        let mut writer = Writer(Vec::new());
        let result = send_have(&mut writer, &mut source, count, limits, encode, || {
            std::future::ready(())
        })
        .await;
        assert_eq!(result, Err(HaveError::Limit));
        assert_eq!(source.0.len(), 1);
        assert!(writer.0.is_empty());
    }

    for (frame_limit, expected) in [(1, Err(HaveError::Limit)), (2, Ok(()))] {
        let mut source = Source(
            [
                HavePage {
                    ids: vec![1],
                    next: Some(1),
                },
                HavePage {
                    ids: vec![2],
                    next: None,
                },
            ]
            .into(),
            false,
        );
        let mut writer = Writer(Vec::new());
        let limits = HaveLimits {
            ids_per_frame: 1,
            frames: frame_limit,
            ..valid
        };
        let result = send_have(&mut writer, &mut source, 2, limits, encode, || {
            std::future::ready(())
        })
        .await;
        assert_eq!(result, expected);
        assert_eq!(writer.0, [vec![1, 1], vec![0, 2]][..frame_limit]);
    }
}

#[tokio::test]
async fn rechecks_authority_before_sending_even_an_empty_terminal() {
    let mut source = Source(
        [HavePage {
            ids: vec![],
            next: None,
        }]
        .into(),
        true,
    );
    let mut writer = Writer(Vec::new());
    assert_eq!(
        send_have(&mut writer, &mut source, 0, limits(), encode, || {
            std::future::ready(())
        })
        .await,
        Err(HaveError::Exchange("authority retired"))
    );
    assert!(writer.0.is_empty());
}

struct ExportFixture(VecDeque<u8>);

impl ExportSource for ExportFixture {
    type Event = u8;
    type Cursor = usize;
    type Error = &'static str;

    fn page(
        &mut self,
        cursor: &mut Option<usize>,
        space: PageSpace,
    ) -> Result<EventPage<u8, usize>, ExportError<Self::Error>> {
        let Some(&event) = self.0.front() else {
            return Ok(EventPage {
                events: vec![],
                next: None,
                encoded_bytes: 0,
                allocated_bytes: 0,
                frame_finished: false,
            });
        };
        let charge = usize::from(event);
        if charge > space.encoded_bytes {
            return Err(ExportError::PageTooSmall("record does not fit"));
        }
        self.0.pop_front();
        Ok(EventPage {
            events: vec![event],
            next: (!self.0.is_empty()).then(|| cursor.unwrap_or(0) + 1),
            encoded_bytes: charge,
            allocated_bytes: charge,
            frame_finished: false,
        })
    }
}

fn export_limits() -> ExportLimits {
    ExportLimits {
        frames: 2,
        examined: 2,
        events_per_frame: 2,
        encoded_per_frame: 5,
        allocated_per_frame: 16,
    }
}

#[tokio::test]
async fn export_validates_budgets_before_reading_and_omits_empty_frames() {
    let valid = ExportLimits {
        frames: 1,
        examined: 1,
        events_per_frame: 1,
        encoded_per_frame: 1,
        allocated_per_frame: 1,
    };
    for limits in [
        ExportLimits { frames: 0, ..valid },
        ExportLimits {
            examined: 0,
            ..valid
        },
        ExportLimits {
            events_per_frame: 0,
            ..valid
        },
        ExportLimits {
            encoded_per_frame: 0,
            ..valid
        },
        ExportLimits {
            allocated_per_frame: 0,
            ..valid
        },
    ] {
        let mut source = ExportFixture([1].into());
        let result = select_export_frames(&mut source, limits, || std::future::ready(())).await;
        assert_eq!(result, Err(ExportError::Limit));
        assert_eq!(source.0.front(), Some(&1));
    }
    let mut source = ExportFixture(VecDeque::new());
    let frames = select_export_frames(&mut source, valid, || std::future::ready(()))
        .await
        .unwrap();
    assert!(frames.is_empty());
}

#[tokio::test]
async fn export_enforces_each_frame_budget_at_its_boundary() {
    struct SinglePage(Option<EventPage<u8, ()>>);

    impl ExportSource for SinglePage {
        type Event = u8;
        type Cursor = ();
        type Error = &'static str;

        fn page(
            &mut self,
            _: &mut Option<()>,
            space: PageSpace,
        ) -> Result<EventPage<u8, ()>, ExportError<Self::Error>> {
            assert_eq!(
                (space.events, space.encoded_bytes, space.allocated_bytes),
                (2, 5, 16)
            );
            Ok(self.0.take().expect("the source has one page"))
        }
    }

    for (events, encoded_bytes, allocated_bytes, expected) in [
        (2, 5, 16, Ok(vec![vec![7; 2]])),
        (3, 5, 16, Err(ExportError::Limit)),
        (2, 6, 16, Err(ExportError::Limit)),
        (2, 5, 17, Err(ExportError::Limit)),
    ] {
        let mut source = SinglePage(Some(EventPage {
            events: vec![7; events],
            next: None,
            encoded_bytes,
            allocated_bytes,
            frame_finished: false,
        }));
        let result =
            select_export_frames(&mut source, export_limits(), || std::future::ready(())).await;
        assert_eq!(result, expected);
    }
}

#[tokio::test]
async fn export_starts_a_new_frame_when_any_budget_is_exhausted() {
    for (events, limits, expected) in [
        (vec![1, 1, 1], export_limits(), vec![vec![1, 1], vec![1]]),
        (vec![5, 1], export_limits(), vec![vec![5], vec![1]]),
        (
            vec![2, 1],
            ExportLimits {
                allocated_per_frame: 2,
                ..export_limits()
            },
            vec![vec![2], vec![1]],
        ),
    ] {
        let mut source = ExportFixture(events.into());
        let mut yields = 0;
        let frames = select_export_frames(&mut source, limits, || {
            yields += 1;
            std::future::ready(())
        })
        .await
        .unwrap();
        assert_eq!(frames, expected);
        assert_eq!(yields, expected[0].len());
        assert!(source.0.is_empty());
    }
}

#[tokio::test]
async fn export_retries_the_unselected_row_in_the_next_frame() {
    let mut source = ExportFixture([3, 4, 2].into());
    let mut yields = 0;
    let frames = select_export_frames(&mut source, export_limits(), || {
        yields += 1;
        std::future::ready(())
    })
    .await
    .unwrap();
    assert_eq!(frames, [vec![3], vec![4]]);
    assert_eq!(yields, 3);
    assert_eq!(source.0.front(), Some(&2));
}

#[tokio::test]
async fn export_returns_the_source_error_when_one_row_does_not_fit() {
    let mut source = ExportFixture([8].into());
    let result =
        select_export_frames(&mut source, export_limits(), || std::future::ready(())).await;
    assert_eq!(
        result,
        Err(ExportError::PageTooSmall("record does not fit"))
    );
    assert_eq!(source.0.front(), Some(&8));
}

#[tokio::test]
async fn receives_a_complete_inventory_or_rejects_duplicates_across_pages() {
    fn decode_ids(bytes: &[u8]) -> Result<HaveFrame<mesh_replication::EventId>, &'static str> {
        let page = decode(bytes)?;
        Ok(HaveFrame {
            ids: page.ids.into_iter().map(|id| [id; 32]).collect(),
            more: page.more,
        })
    }

    let mut session = Session([vec![1, 9], vec![0, 8]].into());
    let remote = receive_inventory(&mut session, limits(), decode_ids)
        .await
        .unwrap();
    let local = mesh_replication::CompleteInventory::from_ids(&[[9; 32]], 3).unwrap();
    assert_eq!(remote.missing_from(&local).collect::<Vec<_>>(), [[8; 32]]);

    let mut session = Session([vec![1, 8], vec![0, 8]].into());
    assert!(matches!(
        receive_inventory(&mut session, limits(), decode_ids).await,
        Err(ReceiveInventoryError::Inventory(
            mesh_replication::InventoryError::Duplicate
        ))
    ));
}
