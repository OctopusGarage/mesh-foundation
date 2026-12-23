use crate::{BlobLayout, BlobVerifier, FileError, bitmap, chunk_hash};

/// Staging storage for one authenticated object version. The host must isolate
/// different manifests and keep staged data private until final verification.
/// A successful write must survive restart. Interrupted writes may be visible
/// to the next reader and are revalidated before use.
pub trait ChunkStore {
    type Error;

    /// Return the stored plaintext for this index, bounded by the expected
    /// length. Return None for missing or incomplete records.
    fn read(&mut self, index: u32, expected_len: u32) -> Result<Option<Vec<u8>>, Self::Error>;
    fn write(&mut self, index: u32, plaintext: &[u8]) -> Result<(), Self::Error>;
}

#[derive(Debug)]
pub enum SparseReceiveError<E> {
    Invalid(FileError),
    Store(E),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChunkAcceptance {
    Stored,
    AlreadyStored,
}

#[derive(Clone, Copy)]
pub(crate) struct ChunkSpec {
    pub(crate) length: u32,
    hash: [u8; 32],
}

pub(crate) enum ChunkIntegrityError {
    WrongLength,
    HashMismatch,
}

impl BlobLayout {
    /// Verify a single chunk using the authenticated digest for this index.
    /// The host may load one signed page at a time. It owns page authentication,
    /// progress and final whole-object verification.
    pub fn verify_chunk(
        self,
        index: u32,
        expected: [u8; 32],
        bytes: &[u8],
    ) -> Result<(), FileError> {
        ChunkSpec {
            length: self.chunk_len(index)?,
            hash: expected,
        }
        .verify(index, bytes)
    }
}

impl ChunkSpec {
    fn verify(self, index: u32, bytes: &[u8]) -> Result<(), FileError> {
        self.check(bytes).map_err(|error| match error {
            ChunkIntegrityError::WrongLength => {
                FileError::Malformed("chunk length differs from layout".into())
            }
            ChunkIntegrityError::HashMismatch => FileError::ChunkHashMismatch(index),
        })
    }

    pub(crate) fn check(self, bytes: &[u8]) -> Result<(), ChunkIntegrityError> {
        if bytes.len() != self.length as usize {
            return Err(ChunkIntegrityError::WrongLength);
        }
        if chunk_hash(bytes) != self.hash {
            return Err(ChunkIntegrityError::HashMismatch);
        }
        Ok(())
    }
}

/// Receive independent plaintext chunks in any order after transport
/// authentication and, for encrypted content, after decryption. The caller
/// authenticates the manifest and owns peer selection and publication.
/// Stage chunks in any order and verify the complete plaintext before publishing.
///
/// Supply the layout and digests from a manifest the application already trusts.
/// Use a staging directory dedicated to the selected object version. On retry,
/// re-create the receiver and call [`Self::restore`] to check existing chunks.
///
/// ```
/// use mesh_blob::{
///     BlobLayout, DirectoryChunkStore, SparseBlobReceiver, chunk_hash, file_checksum,
/// };
///
/// let layout = BlobLayout::new(4, 2, 4).unwrap();
/// let chunk_hashes = [chunk_hash(b"ab"), chunk_hash(b"cd")];
/// let checksum = file_checksum(b"abcd");
/// let directory = tempfile::tempdir().unwrap();
/// let mut store = DirectoryChunkStore::open(directory.path()).unwrap();
/// let mut receiver = SparseBlobReceiver::new(layout, checksum, &chunk_hashes, 2).unwrap();
/// receiver.accept(&mut store, 1, b"cd").unwrap();
/// drop(receiver);
///
/// let mut receiver = SparseBlobReceiver::new(layout, checksum, &chunk_hashes, 2).unwrap();
/// receiver.restore(&mut store).unwrap();
/// assert_eq!(receiver.missing().collect::<Vec<_>>(), [0]);
/// receiver.accept(&mut store, 0, b"ab").unwrap();
/// receiver.verify(&mut store).unwrap();
/// ```
pub struct SparseBlobReceiver<'a> {
    layout: BlobLayout,
    checksum: [u8; 32],
    hashes: &'a [[u8; 32]],
    present: Vec<u8>,
    stored_chunks: u32,
}

impl<'a> SparseBlobReceiver<'a> {
    pub fn new(
        layout: BlobLayout,
        checksum: [u8; 32],
        hashes: &'a [[u8; 32]],
        max_chunks: u32,
    ) -> Result<Self, FileError> {
        if layout.chunk_count() > max_chunks || hashes.len() != layout.chunk_count() as usize {
            return Err(FileError::Malformed("invalid chunk hash count".into()));
        }
        let bytes = hashes.len().div_ceil(8);
        let mut present = Vec::new();
        present
            .try_reserve_exact(bytes)
            .map_err(|_| FileError::Malformed("unable to allocate chunk progress".into()))?;
        present.resize(bytes, 0);
        Ok(Self {
            layout,
            checksum,
            hashes,
            present,
            stored_chunks: 0,
        })
    }

    /// Number of chunks validated from staging or written successfully.
    pub fn stored_chunks(&self) -> u32 {
        self.stored_chunks
    }

    /// Enumerate missing indices. The scheduler may intersect these with
    /// each source's availability and exclude its outstanding requests.
    pub fn missing(&self) -> impl Iterator<Item = u32> + '_ {
        self.missing_from(0)
    }

    pub(crate) fn missing_from(&self, start: u32) -> impl Iterator<Item = u32> + '_ {
        bitmap::missing(&self.present, start..self.layout.chunk_count())
    }

    pub(crate) fn chunk_spec(&self, index: u32) -> Result<ChunkSpec, FileError> {
        Ok(ChunkSpec {
            length: self.layout.chunk_len(index)?,
            hash: self.hashes[index as usize],
        })
    }

    fn check(&self, index: u32, bytes: &[u8]) -> Result<(), FileError> {
        self.chunk_spec(index)?.verify(index, bytes)
    }

    /// Rebuild sparse progress by checking staged bytes against this manifest.
    /// A corrupt staged chunk remains missing and can be replaced.
    pub fn restore<S: ChunkStore>(
        &mut self,
        store: &mut S,
    ) -> Result<(), SparseReceiveError<S::Error>> {
        self.present.fill(0);
        self.stored_chunks = 0;
        for index in 0..self.layout.chunk_count() {
            let length = self
                .layout
                .chunk_len(index)
                .map_err(SparseReceiveError::Invalid)?;
            let bytes = store
                .read(index, length)
                .map_err(SparseReceiveError::Store)?;
            if bytes.is_some_and(|bytes| self.check(index, &bytes).is_ok()) {
                bitmap::mark(&mut self.present, index);
                self.stored_chunks += 1;
            }
        }
        Ok(())
    }

    pub fn accept<S: ChunkStore>(
        &mut self,
        store: &mut S,
        index: u32,
        bytes: &[u8],
    ) -> Result<ChunkAcceptance, SparseReceiveError<S::Error>> {
        self.check(index, bytes)
            .map_err(SparseReceiveError::Invalid)?;
        if bitmap::contains(&self.present, index) {
            return Ok(ChunkAcceptance::AlreadyStored);
        }
        store
            .write(index, bytes)
            .map_err(SparseReceiveError::Store)?;
        bitmap::mark(&mut self.present, index);
        self.stored_chunks += 1;
        Ok(ChunkAcceptance::Stored)
    }

    /// Verify the assembled object in index order with one chunk in memory.
    /// The host must keep the store stable until its publication completes.
    pub fn verify<S: ChunkStore>(&self, store: &mut S) -> Result<(), SparseReceiveError<S::Error>> {
        if self.missing().next().is_some() {
            return Err(SparseReceiveError::Invalid(FileError::Malformed(
                "blob incomplete".into(),
            )));
        }
        let mut verifier = BlobVerifier::for_layout(self.layout, self.checksum);
        for index in 0..self.layout.chunk_count() {
            let length = self
                .layout
                .chunk_len(index)
                .map_err(SparseReceiveError::Invalid)?;
            let bytes = store
                .read(index, length)
                .map_err(SparseReceiveError::Store)?
                .ok_or_else(|| {
                    SparseReceiveError::Invalid(FileError::Malformed("staged chunk missing".into()))
                })?;
            self.check(index, &bytes)
                .map_err(SparseReceiveError::Invalid)?;
            verifier
                .push(index, &bytes)
                .map_err(SparseReceiveError::Invalid)?;
        }
        verifier.finish().map_err(SparseReceiveError::Invalid)
    }
}

/// File-per-chunk staging. Use a private directory dedicated to one manifest,
/// with a single writer. Create the directory durably before opening it.
pub struct DirectoryChunkStore(std::path::PathBuf);

impl DirectoryChunkStore {
    pub fn open(directory: impl Into<std::path::PathBuf>) -> std::io::Result<Self> {
        let directory = directory.into();
        if !std::fs::metadata(&directory)?.is_dir() {
            return Err(std::io::ErrorKind::NotADirectory.into());
        }
        Ok(Self(directory))
    }
}

impl ChunkStore for DirectoryChunkStore {
    type Error = std::io::Error;

    fn read(&mut self, index: u32, expected_len: u32) -> std::io::Result<Option<Vec<u8>>> {
        use std::io::Read;
        let file = match std::fs::File::open(self.0.join(index.to_string())) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(u64::from(expected_len) + 1)
            .read_to_end(&mut bytes)?;
        Ok((bytes.len() == expected_len as usize).then_some(bytes))
    }

    fn write(&mut self, index: u32, plaintext: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        let mut temporary = tempfile::NamedTempFile::new_in(&self.0)?;
        temporary.write_all(plaintext)?;
        temporary.as_file().sync_all()?;
        temporary.persist(self.0.join(index.to_string()))?;
        #[cfg(unix)]
        std::fs::File::open(&self.0)?.sync_all()?;
        Ok(())
    }
}
