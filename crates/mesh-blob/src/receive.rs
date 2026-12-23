use crate::FileError;
use sha2::{Digest, Sha256};

/// Validated fixed-chunk layout, with one zero-byte chunk for an empty blob.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlobLayout {
    size: u64,
    chunk_size: u32,
    count: u32,
}

impl BlobLayout {
    pub fn new(size: u64, chunk_size: u32, max_size: u64) -> Result<Self, FileError> {
        if chunk_size == 0 || size > max_size {
            return Err(FileError::Malformed(
                "invalid blob size or chunk size".into(),
            ));
        }
        let count = u32::try_from(size.div_ceil(u64::from(chunk_size)).max(1))
            .map_err(|_| FileError::Malformed("blob exceeds the chunk index range".into()))?;
        Ok(Self {
            size,
            chunk_size,
            count,
        })
    }

    pub fn chunk_count(self) -> u32 {
        self.count
    }

    pub fn chunk_len(self, index: u32) -> Result<u32, FileError> {
        self.chunk_range(index).map(|(_, length)| length)
    }

    /// Byte offset and exact plaintext length, including the short final chunk.
    /// Empty objects have a single range at offset zero with length zero.
    pub fn chunk_range(self, index: u32) -> Result<(u64, u32), FileError> {
        if index >= self.count {
            return Err(FileError::Malformed("chunk index exceeds layout".into()));
        }
        let offset = u64::from(index) * u64::from(self.chunk_size);
        Ok((
            offset,
            (self.size - offset).min(u64::from(self.chunk_size)) as u32,
        ))
    }
}

/// Constant-memory verification for a byte stream with no declared frame count.
/// The caller bounds the size, authenticates the expected digest and decides
/// when to publish. Frame boundaries and transport progress remain external.
/// Clone at an accepted boundary to verify a speculative range. Keep the
/// original until the entire range succeeds. Clones contain only the running
/// hash state and remaining length.
#[derive(Clone)]
pub struct BlobStreamVerifier {
    remaining: u64,
    digest: Sha256,
}

impl BlobStreamVerifier {
    pub fn new(size: u64) -> Self {
        Self {
            remaining: size,
            digest: Sha256::new(),
        }
    }

    pub fn remaining(&self) -> u64 {
        self.remaining
    }

    /// Empty slices are no-ops. Overruns leave the accepted prefix intact.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), FileError> {
        let remaining = self
            .remaining
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| FileError::Malformed("file size exceeds manifest".into()))?;
        self.digest.update(bytes);
        self.remaining = remaining;
        Ok(())
    }

    /// Generate a SHA-256 commitment only after exactly the declared bytes.
    /// This does not authenticate the source or compare against a known digest.
    pub fn checksum(&self) -> Result<[u8; 32], FileError> {
        if self.remaining != 0 {
            return Err(FileError::Malformed(
                "file incomplete or size mismatch".into(),
            ));
        }
        Ok(self.digest.clone().finalize().into())
    }

    /// Accept a SHA-256 commitment from a header or trailer. A successful
    /// receipt covers the exact declared length, including a zero-byte object.
    pub fn finish(&self, expected: &[u8]) -> Result<[u8; 32], FileError> {
        let actual = self.checksum()?;
        if actual != expected {
            return Err(FileError::ChecksumMismatch);
        }
        Ok(actual)
    }
}

/// Verify an ordered stream of authenticated plaintext chunks using constant
/// memory. Callers stage the bytes and publish them only after `finish` succeeds.
/// To recover after restart, replay the retained contiguous prefix in order.
pub struct BlobVerifier {
    count: u32,
    checksum: [u8; 32],
    layout: Option<BlobLayout>,
    next: u32,
    stream: BlobStreamVerifier,
}

impl BlobVerifier {
    pub fn new(count: u32, size: u64, checksum: [u8; 32]) -> Result<Self, FileError> {
        if count == 0 {
            return Err(FileError::Malformed("missing chunk count".into()));
        }
        Ok(Self {
            count,
            checksum,
            layout: None,
            next: 0,
            stream: BlobStreamVerifier::new(size),
        })
    }

    /// Verify exact per-chunk lengths as well as total size and checksum.
    pub fn for_layout(layout: BlobLayout, checksum: [u8; 32]) -> Self {
        Self {
            count: layout.count,
            checksum,
            layout: Some(layout),
            next: 0,
            stream: BlobStreamVerifier::new(layout.size),
        }
    }

    /// The next required chunk index, or the declared count after all chunks.
    pub fn next_index(&self) -> u32 {
        self.next
    }

    /// Record one already authenticated chunk. Invalid input leaves progress
    /// unchanged so the caller can retry the required index.
    pub fn push(&mut self, index: u32, plaintext: &[u8]) -> Result<(), FileError> {
        if index != self.next || index >= self.count {
            return Err(FileError::Malformed("unexpected chunk index".into()));
        }
        if let Some(layout) = self.layout
            && plaintext.len() as u64 != u64::from(layout.chunk_len(index)?)
        {
            return Err(FileError::Malformed(
                "chunk length differs from layout".into(),
            ));
        }
        self.stream.push(plaintext)?;
        self.next += 1;
        Ok(())
    }

    pub fn finish(&self) -> Result<(), FileError> {
        if self.next != self.count {
            return Err(FileError::Malformed(
                "file incomplete or size mismatch".into(),
            ));
        }
        self.stream.finish(&self.checksum).map(|_| ())
    }
}
