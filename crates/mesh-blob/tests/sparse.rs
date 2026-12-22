use mesh_blob::{
    BlobLayout, ChunkAcceptance, ChunkStore, FileError, SparseBlobReceiver, SparseReceiveError,
    chunk_hash, file_checksum,
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Store {
    chunks: BTreeMap<u32, Vec<u8>>,
    fail_write: bool,
}

impl ChunkStore for Store {
    type Error = ();

    fn read(&mut self, index: u32, _: u32) -> Result<Option<Vec<u8>>, ()> {
        Ok(self.chunks.get(&index).cloned())
    }

    fn write(&mut self, index: u32, bytes: &[u8]) -> Result<(), ()> {
        if self.fail_write {
            return Err(());
        }
        self.chunks.insert(index, bytes.to_vec());
        Ok(())
    }
}

#[test]
fn sparse_progress_survives_receiver_recreation_and_rejects_bad_chunks() {
    let layout = BlobLayout::new(5, 2, 5).unwrap();
    let hashes = [chunk_hash(b"ab"), chunk_hash(b"cd"), chunk_hash(b"e")];
    let open = || SparseBlobReceiver::new(layout, file_checksum(b"abcde"), &hashes, 3).unwrap();
    let mut store = Store::default();
    let mut receive = open();
    receive.accept(&mut store, 2, b"e").unwrap();
    receive.accept(&mut store, 0, b"ab").unwrap();
    assert!(receive.verify(&mut store).is_err());

    let mut receive = open();
    receive.restore(&mut store).unwrap();
    assert_eq!(receive.missing().collect::<Vec<_>>(), [1]);
    assert!(matches!(
        receive.accept(&mut store, 1, b"xx"),
        Err(SparseReceiveError::Invalid(FileError::ChunkHashMismatch(1)))
    ));
    store.fail_write = true;
    assert!(matches!(
        receive.accept(&mut store, 1, b"cd"),
        Err(SparseReceiveError::Store(()))
    ));
    assert_eq!(receive.missing().collect::<Vec<_>>(), [1]);
    store.fail_write = false;
    receive.accept(&mut store, 1, b"cd").unwrap();
    assert_eq!(
        receive.accept(&mut store, 1, b"cd").unwrap(),
        ChunkAcceptance::AlreadyStored
    );
    receive.verify(&mut store).unwrap();

    store.chunks.insert(0, b"xx".to_vec());
    assert!(receive.verify(&mut store).is_err());
    receive.restore(&mut store).unwrap();
    assert_eq!(receive.missing().collect::<Vec<_>>(), [0]);
}

#[tokio::test]
async fn complementary_sources_retry_and_resume_from_disk() {
    use mesh_blob::{ChunkSource, DirectoryChunkStore, DownloadError};
    use std::{cell::RefCell, num::NonZeroUsize};

    struct Source<'a> {
        chunks: &'a [(u32, &'a [u8])],
        requests: &'a RefCell<Vec<u32>>,
    }

    impl ChunkSource for Source<'_> {
        type Error = ();

        fn has_chunk(&self, index: u32) -> bool {
            self.chunks.iter().any(|(key, _)| *key == index)
        }

        async fn fetch(&self, index: u32, _: u32) -> Result<Vec<u8>, ()> {
            self.requests.borrow_mut().push(index);
            tokio::task::yield_now().await;
            self.chunks
                .iter()
                .find(|(key, _)| *key == index)
                .map(|(_, data)| data.to_vec())
                .ok_or(())
        }
    }

    let path = tempfile::tempdir().unwrap();
    let layout = BlobLayout::new(5, 2, 5).unwrap();
    let hashes = [chunk_hash(b"ab"), chunk_hash(b"cd"), chunk_hash(b"e")];
    let open = || SparseBlobReceiver::new(layout, file_checksum(b"abcde"), &hashes, 3).unwrap();
    use mesh_blob::{ChunkRejection, DownloadEvent};
    let events = RefCell::new(Vec::new());
    let requests = RefCell::new(Vec::new());
    let limit = NonZeroUsize::new(3).unwrap();
    {
        let mut store = DirectoryChunkStore::open(path.path()).unwrap();
        let mut receiver = open();
        let peers = [
            Source {
                chunks: &[(0, b"xx")],
                requests: &requests,
            },
            Source {
                chunks: &[(0, b"a")],
                requests: &requests,
            },
            Source {
                chunks: &[(0, b"ab")],
                requests: &requests,
            },
            Source {
                chunks: &[(2, b"e")],
                requests: &requests,
            },
        ];
        assert!(matches!(
            receiver
                .download_observed(&mut store, &peers, limit, |event| events
                    .borrow_mut()
                    .push(event))
                .await,
            Err(DownloadError::Unavailable(1))
        ));
    }
    assert!(events.borrow().contains(&DownloadEvent::SourceRejected {
        index: 0,
        reason: ChunkRejection::HashMismatch,
    }));
    assert!(events.borrow().contains(&DownloadEvent::SourceRejected {
        index: 0,
        reason: ChunkRejection::WrongLength,
    }));
    assert!(!events.borrow().contains(&DownloadEvent::Verified));
    events.borrow_mut().clear();
    requests.borrow_mut().clear();
    let mut store = DirectoryChunkStore::open(path.path()).unwrap();
    let mut receiver = open();
    receiver.restore(&mut store).unwrap();
    assert_eq!(receiver.missing().collect::<Vec<_>>(), [1]);
    let peer = Source {
        chunks: &[(1, b"cd")],
        requests: &requests,
    };
    assert_eq!(receiver.stored_chunks(), 2);
    receiver
        .download_observed(&mut store, &[peer], limit, |event| {
            events.borrow_mut().push(event)
        })
        .await
        .unwrap();
    assert_eq!(
        *events.borrow(),
        [
            DownloadEvent::ChunkStored { index: 1, bytes: 2 },
            DownloadEvent::Verified,
        ]
    );
    assert_eq!(*requests.borrow(), [1]);
}

#[test]
fn sparse_progress_only_counts_unique_valid_chunks() {
    let layout = BlobLayout::new(1, 1, 1).unwrap();
    let hashes = [chunk_hash(b"a")];
    let checksum = file_checksum(b"a");
    assert!(SparseBlobReceiver::new(layout, checksum, &hashes, 0).is_err());
    assert!(SparseBlobReceiver::new(layout, checksum, &[], 1).is_err());

    let mut receiver = SparseBlobReceiver::new(layout, checksum, &hashes, 1).unwrap();
    let mut store = Store::default();
    assert_eq!(receiver.stored_chunks(), 0);
    assert!(receiver.accept(&mut store, 0, b"b").is_err());
    assert_eq!(receiver.stored_chunks(), 0);
    receiver.accept(&mut store, 0, b"a").unwrap();
    receiver.accept(&mut store, 0, b"a").unwrap();
    assert_eq!(receiver.stored_chunks(), 1);
}

#[test]
fn staged_chunk_reads_reject_an_overlong_file_with_a_valid_prefix() {
    use mesh_blob::DirectoryChunkStore;

    let path = tempfile::tempdir().unwrap();
    let mut store = DirectoryChunkStore::open(path.path()).unwrap();
    store.write(0, b"ab").unwrap();
    assert_eq!(store.read(0, 1).unwrap(), None);
    assert_eq!(store.read(0, 2).unwrap().as_deref(), Some(b"ab".as_slice()));
}

#[tokio::test]
async fn a_slow_source_does_not_block_refilling_free_request_slots() {
    use mesh_blob::ChunkSource;
    use std::{num::NonZeroUsize, time::Duration};
    use tokio::sync::Notify;

    struct Source<'a> {
        slow: bool,
        fast_started_next: &'a Notify,
    }

    impl ChunkSource for Source<'_> {
        type Error = ();

        fn has_chunk(&self, index: u32) -> bool {
            self.slow == (index == 0)
        }

        async fn fetch(&self, index: u32, _: u32) -> Result<Vec<u8>, ()> {
            match index {
                0 => self.fast_started_next.notified().await,
                2 => self.fast_started_next.notify_one(),
                _ => {}
            }
            Ok(vec![index as u8])
        }
    }

    let fast_started_next = Notify::new();
    let sources = [true, false].map(|slow| Source {
        slow,
        fast_started_next: &fast_started_next,
    });
    let bytes = [0, 1, 2];
    let layout = BlobLayout::new(3, 1, 3).unwrap();
    let hashes = bytes.map(|byte| chunk_hash(&[byte]));
    let mut receiver = SparseBlobReceiver::new(layout, file_checksum(&bytes), &hashes, 3).unwrap();
    let mut store = Store::default();

    tokio::time::timeout(
        Duration::from_secs(2),
        receiver.download(&mut store, &sources, NonZeroUsize::new(2).unwrap()),
    )
    .await
    .expect("the free slot must start chunk 2 while chunk 0 is still pending")
    .unwrap();
}

#[tokio::test]
async fn download_never_starts_more_requests_than_the_concurrency_budget() {
    use mesh_blob::ChunkSource;
    use std::{cell::RefCell, future::Future, num::NonZeroUsize, task::Poll};

    struct BlockedSource(RefCell<Vec<u32>>);

    impl ChunkSource for BlockedSource {
        type Error = ();

        fn has_chunk(&self, _: u32) -> bool {
            true
        }

        async fn fetch(&self, index: u32, _: u32) -> Result<Vec<u8>, ()> {
            self.0.borrow_mut().push(index);
            std::future::pending().await
        }
    }

    let sources = [BlockedSource(RefCell::new(Vec::new()))];
    let bytes = [0, 1, 2];
    let layout = BlobLayout::new(3, 1, 3).unwrap();
    let hashes = bytes.map(|byte| chunk_hash(&[byte]));
    let mut receiver = SparseBlobReceiver::new(layout, file_checksum(&bytes), &hashes, 3).unwrap();
    let mut store = Store::default();
    let mut download =
        std::pin::pin!(receiver.download(&mut store, &sources, NonZeroUsize::new(2).unwrap(),));

    std::future::poll_fn(|cx| {
        assert!(download.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;

    assert_eq!(*sources[0].0.borrow(), [0, 1]);
}

#[tokio::test]
async fn download_without_sources_reports_the_first_missing_chunk() {
    use mesh_blob::{ChunkSource, DownloadError};
    use std::num::NonZeroUsize;

    struct AbsentSource;
    impl ChunkSource for AbsentSource {
        type Error = ();

        fn has_chunk(&self, _: u32) -> bool {
            unreachable!("the source list is empty")
        }

        async fn fetch(&self, _: u32, _: u32) -> Result<Vec<u8>, ()> {
            unreachable!("the source list is empty")
        }
    }

    let bytes = b"x";
    let hashes = [chunk_hash(bytes)];
    let layout = BlobLayout::new(1, 1, 1).unwrap();
    let mut receiver = SparseBlobReceiver::new(layout, file_checksum(bytes), &hashes, 1).unwrap();
    let mut store = Store::default();
    let sources: [AbsentSource; 0] = [];
    let error = receiver
        .download(&mut store, &sources, NonZeroUsize::MIN)
        .await
        .unwrap_err();
    assert!(matches!(error, DownloadError::Unavailable(0)));
    assert_eq!(receiver.missing().collect::<Vec<_>>(), [0]);
}

#[test]
fn packed_progress_preserves_short_checkpoints_and_ignores_padding() {
    use mesh_blob::bitmap;
    let mut bits = vec![0x81, 0xfd, 0xff];
    for total in 0..=32 {
        let expected = (0..total)
            .filter(|&i| !matches!(i, 0 | 7 | 8 | 10..=23))
            .collect::<Vec<_>>();
        assert_eq!(bitmap::count(&bits, total), total - expected.len() as u32);
        assert_eq!(
            bitmap::missing(&bits, 0..total).collect::<Vec<_>>(),
            expected
        );
    }
    assert!(!bitmap::mark(&mut bits, 7));
    bitmap::clear(&mut bits, 8);
    bitmap::clear(&mut bits, u32::MAX);
    assert_eq!(bits, [0x81, 0xfc, 0xff]);
    assert!(bitmap::mark(&mut bits, 32));
    assert_eq!(bits, [0x81, 0xfc, 0xff, 0, 1]);
    assert_eq!(bitmap::missing(&bits, 7..11).collect::<Vec<_>>(), [8, 9]);
}

#[test]
fn sparse_restore_rechecks_chunks_across_bitmap_byte_and_page_boundaries() {
    let layout = BlobLayout::new(257, 1, 257).unwrap();
    let hashes = [chunk_hash(&[1]); 257];
    let mut receiver =
        SparseBlobReceiver::new(layout, file_checksum(&[1; 257]), &hashes, 257).unwrap();
    let mut store = Store::default();
    for index in (0..257).rev() {
        receiver.accept(&mut store, index, &[1]).unwrap();
    }
    store.chunks.remove(&7);
    store.chunks.insert(8, vec![2]);
    store.chunks.remove(&256);
    receiver.restore(&mut store).unwrap();
    assert_eq!(receiver.stored_chunks(), 254);
    assert_eq!(receiver.missing().collect::<Vec<_>>(), [7, 8, 256]);
    for index in [256, 8, 7] {
        receiver.accept(&mut store, index, &[1]).unwrap();
    }
    receiver.verify(&mut store).unwrap();
}
