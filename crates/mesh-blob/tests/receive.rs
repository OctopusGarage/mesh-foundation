use mesh_blob::{BlobVerifier, file_checksum};

#[test]
fn rejects_missing_out_of_order_and_oversized_chunks() {
    let mut receive = BlobVerifier::new(2, 2, file_checksum(b"ab")).unwrap();
    assert!(receive.push(1, b"b").is_err());
    assert!(receive.push(0, b"abc").is_err());
    receive.push(0, b"a").unwrap();
    assert!(receive.push(0, b"a").is_err());
    receive.push(1, b"b").unwrap();
    assert!(receive.push(2, b"").is_err());
    receive.finish().unwrap();

    let mut truncated = BlobVerifier::new(2, 2, file_checksum(b"ab")).unwrap();
    truncated.push(0, b"a").unwrap();
    assert!(truncated.finish().is_err());
}

#[test]
fn requires_the_empty_chunk_and_checks_the_final_digest() {
    let mut empty = BlobVerifier::new(1, 0, file_checksum(b"")).unwrap();
    assert!(matches!(
        empty.finish(),
        Err(mesh_blob::FileError::Malformed(_))
    ));
    empty.push(0, b"").unwrap();
    empty.finish().unwrap();

    let mut short = BlobVerifier::new(1, 2, file_checksum(b"a")).unwrap();
    short.push(0, b"a").unwrap();
    assert!(matches!(
        short.finish(),
        Err(mesh_blob::FileError::Malformed(_))
    ));

    let mut corrupt = BlobVerifier::new(1, 2, file_checksum(b"ab")).unwrap();
    corrupt.push(0, b"ac").unwrap();
    assert!(matches!(
        corrupt.finish(),
        Err(mesh_blob::FileError::ChecksumMismatch)
    ));
}

#[test]
fn validated_layout_rejects_overflow_and_enforces_exact_chunk_sizes() {
    use mesh_blob::BlobLayout;

    assert!(BlobLayout::new(u64::MAX, 1, u64::MAX).is_err());
    assert!(BlobLayout::new(1, 0, 1).is_err());
    assert!(BlobLayout::new(5, 2, 4).is_err());
    let empty = BlobLayout::new(0, 2, 0).unwrap();
    assert_eq!(empty.chunk_count(), 1);
    assert_eq!(empty.chunk_len(0).unwrap(), 0);
    assert!(empty.chunk_len(1).is_err());

    let layout = BlobLayout::new(5, 2, 5).unwrap();
    assert_eq!(layout.chunk_count(), 3);
    assert_eq!(layout.chunk_len(2).unwrap(), 1);
    assert!(layout.chunk_len(3).is_err());
    let mut verifier = BlobVerifier::for_layout(layout, file_checksum(b"abcde"));
    assert!(verifier.push(0, b"a").is_err());
    assert_eq!(verifier.next_index(), 0);
    verifier.push(0, b"ab").unwrap();
    verifier.push(1, b"cd").unwrap();
    verifier.push(2, b"e").unwrap();
    verifier.finish().unwrap();
}

#[test]
fn byte_ranges_are_checked_before_io_and_do_not_truncate_large_offsets() {
    use mesh_blob::BlobLayout;
    let empty = BlobLayout::new(0, 4, 4).unwrap();
    assert_eq!(empty.chunk_range(0).unwrap(), (0, 0));
    assert!(empty.chunk_range(1).is_err());
    let layout = BlobLayout::new((1u64 << 32) + 7, 4096, u64::MAX).unwrap();
    assert_eq!(layout.chunk_range(1).unwrap(), (4096, 4096));
    assert_eq!(layout.chunk_range(1 << 20).unwrap(), (1u64 << 32, 7));
    assert!(layout.chunk_range(layout.chunk_count()).is_err());
}

#[test]
fn stream_verification_is_independent_of_frame_boundaries() {
    use mesh_blob::{BlobStreamVerifier, FileError};
    let bytes = b"abcdefghijk";
    let expected = file_checksum(bytes);
    for split in 0..=bytes.len() {
        let mut stream = BlobStreamVerifier::new(bytes.len() as u64);
        stream.push(&bytes[..split]).unwrap();
        stream.push(&[]).unwrap();
        assert_eq!(stream.remaining(), (bytes.len() - split) as u64);
        if split < bytes.len() {
            assert!(stream.finish(&expected).is_err());
        }
        assert!(stream.push(b"too many bytes").is_err());
        for byte in bytes[split..].chunks(1) {
            stream.push(byte).unwrap();
        }
        assert_eq!(stream.remaining(), 0);
        assert!(stream.push(b"x").is_err());
        for wrong in [&expected[..31], &[0; 32][..], &[0; 33][..]] {
            assert!(matches!(
                stream.finish(wrong),
                Err(FileError::ChecksumMismatch)
            ));
        }
        assert_eq!(stream.finish(&expected).unwrap(), expected);
    }
    let empty = BlobStreamVerifier::new(0);
    assert_eq!(
        empty.finish(&file_checksum(b"")).unwrap(),
        file_checksum(b"")
    );
}

#[test]
fn generation_requires_exact_size_and_paged_checks_are_independent() {
    use mesh_blob::{BlobLayout, BlobStreamVerifier, chunk_hash};
    let mut source = BlobStreamVerifier::new(5);
    source.push(b"abc").unwrap();
    assert!(source.checksum().is_err());
    source.push(b"de").unwrap();
    assert_eq!(source.checksum().unwrap(), file_checksum(b"abcde"));
    let layout = BlobLayout::new(5, 3, 5).unwrap();
    layout.verify_chunk(1, chunk_hash(b"de"), b"de").unwrap();
    assert!(layout.verify_chunk(0, chunk_hash(b"de"), b"de").is_err());
    assert!(layout.verify_chunk(1, chunk_hash(b"de"), b"ed").is_err());
    assert!(layout.verify_chunk(2, chunk_hash(b""), b"").is_err());
    layout.verify_chunk(0, chunk_hash(b"abc"), b"abc").unwrap();
    BlobLayout::new(0, 3, 5)
        .unwrap()
        .verify_chunk(0, chunk_hash(b""), b"")
        .unwrap();
}

#[test]
fn speculative_ranges_do_not_advance_the_accepted_prefix() {
    let mut accepted = mesh_blob::BlobStreamVerifier::new(6);
    accepted.push(b"abc").unwrap();
    let mut rejected = accepted.clone();
    rejected.push(b"xyz").unwrap();
    let expected = file_checksum(b"abcdef");
    assert!(rejected.finish(&expected).is_err());
    assert_eq!(accepted.remaining(), 3);
    let mut retry = accepted.clone();
    retry.push(b"def").unwrap();
    retry.finish(&expected).unwrap();
    assert_eq!(accepted.remaining(), 3);
}
