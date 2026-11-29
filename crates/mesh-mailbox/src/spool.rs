//! Durable, bounded mailbox spool for hosts without an indexed relay store.
//! The spool owns its exclusive path lease. The host owns authenticated
//! admission, the clock, and when to invoke expiry.

use crate::{Record, RecordId, ScopeId};
use crate::{
    capacity::{Admission, CapacityLimits},
    delta::{DeltaError, DeltaScan, DeltaSelection},
    model::{MailboxCursor, MailboxDeltaPage},
    ports::MailboxStore,
};
use mesh_storage::{
    EncryptionKey, SALT_SIZE, StorageError,
    record_log::{EncryptedRecordLog, RecordLogError, ReplacementDurability},
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    num::NonZeroU64,
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 6] = b"MFMSP1";

#[derive(Debug)]
pub enum SpoolError {
    Storage(RecordLogError),
    InvalidRecord,
    StaleCursor,
    Limit,
    CounterExhausted,
}

impl From<RecordLogError> for SpoolError {
    fn from(error: RecordLogError) -> Self {
        Self::Storage(error)
    }
}

impl From<DeltaError> for SpoolError {
    fn from(error: DeltaError) -> Self {
        match error {
            DeltaError::InvalidLimit => Self::Limit,
            DeltaError::InvalidOrdinal => Self::StaleCursor,
            DeltaError::OrdinalExhausted => Self::CounterExhausted,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Deposit {
    Stored,
    AlreadyStored,
    CapacityUnavailable,
    TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpoolUsage {
    pub envelopes: usize,
    pub encoded_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpiryReport {
    pub removed: SpoolUsage,
    pub durability: ReplacementDurability,
}

#[derive(Clone, Serialize, Deserialize)]
enum JournalEntry {
    Header {
        scope: ScopeId,
        store_uuid: [u8; 16],
        epoch: i64,
    },
    Envelope {
        first_seen: u64,
        event: Record,
    },
}

struct Entry {
    event: Record,
}

/// Explicit host-selected retention. WindowAge expires the whole first-seen window.
#[derive(Clone, Copy, Debug)]
pub enum Retention {
    Manual,
    WindowAge(NonZeroU64),
}
#[derive(Clone, Copy)]
pub struct SpoolOptions {
    pub capacity: CapacityLimits,
    pub retention: Retention,
    pub max_record_bytes: usize,
    pub max_query_records: usize,
}

pub struct Spool {
    log: EncryptedRecordLog<JournalEntry>,
    cursor: MailboxCursor,
    entries: Vec<Entry>,
    positions: HashMap<RecordId, usize>,
    bytes: u64,
    limits: CapacityLimits,
    options: SpoolOptions,
    first_seen: Option<u64>,
    _lease: File,
}

fn encoded_size(event: &Record) -> Result<u64, SpoolError> {
    bincode::serialized_size(event).map_err(|_| SpoolError::InvalidRecord)
}

fn valid_record(scope: ScopeId, event: &Record) -> bool {
    event.scope == scope && event.verify_integrity()
}

fn spool_frame_limit(options: SpoolOptions) -> Result<u32, SpoolError> {
    if options.max_record_bytes == 0
        || options.max_query_records == 0
        || options
            .max_query_records
            .checked_add(1)
            .and_then(|n| i64::try_from(n).ok())
            .is_none()
    {
        return Err(SpoolError::Limit);
    }
    options
        .max_record_bytes
        .checked_add(128)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or(SpoolError::Limit)
}

fn acquire_spool_lease(path: &Path) -> Result<File, SpoolError> {
    let mut sidecar = path.as_os_str().to_owned();
    sidecar.push(".mesh-spool-lock");
    let lock_path = PathBuf::from(sidecar);
    if let Some(parent) = lock_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(RecordLogError::from)?;
    }
    let lease = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(RecordLogError::from)?;
    lease
        .try_lock()
        .map_err(|error| RecordLogError::Io(error.into()))?;

    Ok(lease)
}

#[derive(Default)]
struct SpoolReplay {
    header: Option<([u8; 16], i64)>,
    entries: Vec<Entry>,
    positions: HashMap<RecordId, usize>,
    bytes: u64,
    first_seen: Option<u64>,
}

impl SpoolReplay {
    fn accept(
        &mut self,
        scope: ScopeId,
        options: SpoolOptions,
        record: JournalEntry,
    ) -> Result<(), SpoolError> {
        match record {
            JournalEntry::Header {
                scope: actual,
                store_uuid,
                epoch,
            } if self.header.is_none() && actual == scope && epoch >= 0 => {
                self.header = Some((store_uuid, epoch));
                Ok(())
            }
            JournalEntry::Envelope { first_seen, event } => {
                self.accept_envelope(scope, options, first_seen, event)
            }
            _ => Err(SpoolError::InvalidRecord),
        }
    }

    fn expects_envelope(&self, first_seen: u64, id: &RecordId) -> bool {
        self.header.is_some()
            && self.first_seen.is_none_or(|old| old == first_seen)
            && !self.positions.contains_key(id)
    }

    fn accept_envelope(
        &mut self,
        scope: ScopeId,
        options: SpoolOptions,
        first_seen: u64,
        event: Record,
    ) -> Result<(), SpoolError> {
        if !self.expects_envelope(first_seen, &event.id)
            || event.body.len() > options.max_record_bytes
            || !valid_record(scope, &event)
        {
            return Err(SpoolError::InvalidRecord);
        }
        let size = encoded_size(&event)?;
        let admission = options
            .capacity
            .admit(self.entries.len() as u64, self.bytes, size)
            .map_err(|_| SpoolError::CounterExhausted)?;
        if admission != Admission::Accept {
            return Err(SpoolError::Limit);
        }
        self.bytes = self
            .bytes
            .checked_add(size)
            .ok_or(SpoolError::CounterExhausted)?;
        self.first_seen = Some(first_seen);
        self.positions.insert(event.id, self.entries.len());
        self.entries.push(Entry { event });
        Ok(())
    }
}

impl Spool {
    /// Acquire the exclusive lease before replaying records. Keep the persistent
    /// `.mesh-spool-lock` sidecar in place and use a single path for the spool.
    /// The count and wire-byte envelope
    /// limits also bound replay; a file exceeding the configured limits fails
    /// explicitly and remains available for offline recovery.
    pub fn open(
        path: &Path,
        password: &str,
        scope: ScopeId,
        limits: CapacityLimits,
        max_age_secs: NonZeroU64,
    ) -> Result<Self, SpoolError> {
        Self::open_with_key_provider(path, scope, limits, max_age_secs, |salt| {
            EncryptionKey::from_password(password, salt)
        })
    }

    /// Open with a caller-supplied key resolver. The spool still owns its
    /// exclusive writer lease, record-size ceiling, and durable cursor.
    pub fn open_with_key_provider(
        path: &Path,
        scope: ScopeId,
        limits: CapacityLimits,
        max_age_secs: NonZeroU64,
        derive: impl FnOnce(&[u8; SALT_SIZE]) -> Result<EncryptionKey, StorageError>,
    ) -> Result<Self, SpoolError> {
        Self::open_configured(
            path,
            scope,
            SpoolOptions {
                capacity: limits,
                retention: Retention::WindowAge(max_age_secs),
                max_record_bytes: 1024 * 1024,
                max_query_records: 200,
            },
            derive,
        )
    }

    /// Open with independent storage limits; no network profile is implied.
    pub fn open_configured(
        path: &Path,
        scope: ScopeId,
        options: SpoolOptions,
        derive: impl FnOnce(&[u8; SALT_SIZE]) -> Result<EncryptionKey, StorageError>,
    ) -> Result<Self, SpoolError> {
        let frame_limit = spool_frame_limit(options)?;
        let lease = acquire_spool_lease(path)?;
        let mut replay = SpoolReplay::default();
        let mut rejected = None;
        let log = EncryptedRecordLog::open_with_key_and_frame_limit(
            path,
            MAGIC,
            derive,
            frame_limit,
            |record| {
                replay.accept(scope, options, record).map_err(|error| {
                    rejected = Some(error);
                    RecordLogError::Io(std::io::Error::other("spool replay rejected"))
                })
            },
        );
        if let Some(error) = rejected {
            return Err(error);
        }
        let mut log = log?;
        let SpoolReplay {
            header,
            entries,
            positions,
            bytes,
            first_seen,
        } = replay;
        let (store_uuid, epoch) = if let Some(existing) = header {
            existing
        } else {
            let mut uuid = [0; 16];
            OsRng.fill_bytes(&mut uuid);
            log.append_durable(&JournalEntry::Header {
                scope,
                store_uuid: uuid,
                epoch: 0,
            })?;
            (uuid, 0)
        };
        let after = i64::try_from(entries.len()).map_err(|_| SpoolError::CounterExhausted)?;
        Ok(Self {
            log,
            cursor: MailboxCursor {
                store_uuid,
                scope,
                epoch,
                revision: after,
                after,
                window: None,
            },
            entries,
            positions,
            bytes,
            limits: options.capacity,
            options,
            first_seen,
            _lease: lease,
        })
    }

    fn expired(&self, now: u64) -> bool {
        match self.options.retention {
            Retention::Manual => false,
            Retention::WindowAge(age) => self
                .first_seen
                .is_some_and(|first| first.saturating_add(age.get()) <= now),
        }
    }

    /// Advance the destructive generation only after the replacement commits.
    pub fn expire_at(&mut self, now: u64) -> Result<bool, SpoolError> {
        self.expire_report(now).map(|report| report.is_some())
    }

    /// Retained occupancy, including entries awaiting explicit expiry.
    pub fn usage(&self) -> SpoolUsage {
        SpoolUsage {
            envelopes: self.entries.len(),
            encoded_bytes: self.bytes,
        }
    }

    /// Apply expiry and report the removed data and replacement durability.
    pub fn expire_report(&mut self, now: u64) -> Result<Option<ExpiryReport>, SpoolError> {
        if !self.expired(now) {
            return Ok(None);
        }
        self.clear().map(Some)
    }

    /// Explicit destructive reset; the old cursor is invalid only after commit.
    pub fn clear(&mut self) -> Result<ExpiryReport, SpoolError> {
        let epoch = self
            .cursor
            .epoch
            .checked_add(1)
            .ok_or(SpoolError::CounterExhausted)?;
        let removed = self.usage();
        let durability = self.log.rewrite_report(&[JournalEntry::Header {
            scope: self.cursor.scope,
            store_uuid: self.cursor.store_uuid,
            epoch,
        }])?;
        self.entries.clear();
        self.positions.clear();
        self.bytes = 0;
        self.cursor.epoch = epoch;
        self.first_seen = None;
        self.cursor.revision = 0;
        self.cursor.after = 0;
        Ok(ExpiryReport {
            removed,
            durability,
        })
    }

    /// The host authenticates the depositor before calling this method.
    pub fn deposit(&mut self, event: Record, now: u64) -> Result<Deposit, SpoolError> {
        self.deposit_observed(event, now, |_| {})
    }

    /// Report any committed expiry inline, even when the subsequent deposit
    /// fails. The callback must be fast and nonblocking.
    pub fn deposit_observed(
        &mut self,
        event: Record,
        now: u64,
        on_expiry: impl FnOnce(ExpiryReport),
    ) -> Result<Deposit, SpoolError> {
        if event.body.len() > self.options.max_record_bytes {
            return Ok(Deposit::TooLarge);
        }
        // Only byte-for-byte equivalent, previously authenticated entries can
        // skip verification. A matching ID alone cannot authenticate a retry.
        if !self.expired(now) && self.contains_exact_record(&event) {
            return Ok(Deposit::AlreadyStored);
        }
        if !valid_record(self.cursor.scope, &event) {
            return Err(SpoolError::InvalidRecord);
        }
        if let Some(report) = self.expire_report(now)? {
            on_expiry(report);
        }
        if self.positions.contains_key(&event.id) {
            return Ok(Deposit::AlreadyStored);
        }
        self.append_if_capacity_allows(event, now)
    }

    fn contains_exact_record(&self, event: &Record) -> bool {
        self.positions
            .get(&event.id)
            .is_some_and(|&position| self.entries[position].event == *event)
    }

    fn append_if_capacity_allows(
        &mut self,
        event: Record,
        now: u64,
    ) -> Result<Deposit, SpoolError> {
        let size = encoded_size(&event)?;
        match self
            .limits
            .admit(self.entries.len() as u64, self.bytes, size)
            .map_err(|_| SpoolError::CounterExhausted)?
        {
            Admission::Impossible => return Ok(Deposit::TooLarge),
            Admission::Backpressure => return Ok(Deposit::CapacityUnavailable),
            Admission::Accept => {}
        }
        let next = self
            .cursor
            .after
            .checked_add(1)
            .ok_or(SpoolError::CounterExhausted)?;
        let first_seen = self.first_seen.unwrap_or(now);
        self.log.append_durable(&JournalEntry::Envelope {
            first_seen,
            event: event.clone(),
        })?;
        self.positions.insert(event.id, self.entries.len());
        self.entries.push(Entry { event });
        self.bytes += size;
        self.first_seen = Some(first_seen);
        self.cursor.revision = next;
        self.cursor.after = next;
        Ok(Deposit::Stored)
    }

    pub fn durable_have(&self, id: &RecordId, now: u64) -> bool {
        !self.expired(now) && self.positions.contains_key(id)
    }

    /// Capture a clock observation for the synchronous request. The host keeps
    /// ownership exclusive until the reply is encoded.
    pub fn view(&self, now: u64) -> SpoolView<'_> {
        SpoolView { spool: self, now }
    }
}

pub struct SpoolView<'a> {
    spool: &'a Spool,
    now: u64,
}

impl SpoolView<'_> {
    fn scope_is_current(&self, scope: &ScopeId) -> bool {
        *scope == self.spool.cursor.scope && !self.spool.expired(self.now)
    }

    fn scan_window(&self, scan: &DeltaScan) -> Result<(usize, &[Entry]), SpoolError> {
        let lower = usize::try_from(scan.lower()).map_err(|_| SpoolError::StaleCursor)?;
        let upper = usize::try_from(scan.upper()).map_err(|_| SpoolError::StaleCursor)?;
        let window = self
            .spool
            .entries
            .get(lower..upper)
            .ok_or(SpoolError::StaleCursor)?;
        Ok((lower, window))
    }

    fn scan_page(
        &self,
        mut scan: DeltaScan,
        limit: usize,
        max_bytes: usize,
    ) -> Result<MailboxDeltaPage, SpoolError> {
        let (lower, window) = self.scan_window(&scan)?;
        let mut payload_bytes = 0usize;
        for (offset, entry) in window.iter().enumerate().take(limit + 1) {
            if !scan.accept_row() {
                break;
            }
            let Some(next_bytes) = payload_bytes.checked_add(entry.event.body.len()) else {
                return Err(SpoolError::Limit);
            };
            if next_bytes > max_bytes {
                if payload_bytes == 0 && offset == 0 {
                    return Err(SpoolError::Limit);
                }
                scan.defer_remaining();
                break;
            }
            payload_bytes = next_bytes;
            scan.push((lower + offset) as i64, entry.event.id)?;
        }
        Ok(scan.finish())
    }
}

impl MailboxStore for SpoolView<'_> {
    type Error = SpoolError;

    fn delta_bounded(
        &self,
        scope: &ScopeId,
        prior: Option<&MailboxCursor>,
        limit: usize,
        max_bytes: usize,
    ) -> Result<MailboxDeltaPage, SpoolError> {
        if limit == 0 || max_bytes == 0 || limit > self.spool.options.max_query_records {
            return Err(SpoolError::Limit);
        }
        if !self.scope_is_current(scope) {
            return Err(SpoolError::StaleCursor);
        }
        match DeltaSelection::open(&self.spool.cursor, prior, limit)? {
            DeltaSelection::Unchanged(page) => Ok(page),
            DeltaSelection::Scan(scan) => self.scan_page(scan, limit, max_bytes),
        }
    }

    fn bodies(
        &self,
        scope: &ScopeId,
        cursor: &MailboxCursor,
        ids: &[RecordId],
        max_bytes: usize,
    ) -> Result<Vec<Record>, SpoolError> {
        if !self.scope_is_current(scope) || !cursor.accepts(&self.spool.cursor) {
            return Err(SpoolError::StaleCursor);
        }
        if ids.len() > self.spool.options.max_query_records || max_bytes == 0 {
            return Err(SpoolError::Limit);
        }
        let mut bytes = 0u64;
        let mut selected = Vec::with_capacity(ids.len());
        for id in ids {
            let position = self
                .spool
                .positions
                .get(id)
                .copied()
                .filter(|&position| (position as i64) < cursor.after)
                .ok_or(SpoolError::StaleCursor)?;
            let entry = &self.spool.entries[position];
            bytes = bytes
                .checked_add(entry.event.body.len() as u64)
                .ok_or(SpoolError::CounterExhausted)?;
            if bytes > max_bytes as u64 {
                return Err(SpoolError::Limit);
            }
            selected.push(&entry.event);
        }
        Ok(selected.into_iter().cloned().collect())
    }
}

impl std::fmt::Display for SpoolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage(error) => write!(f, "mailbox storage: {error}"),
            Self::InvalidRecord => f.write_str("invalid opaque record"),
            Self::StaleCursor => f.write_str("mailbox source checkpoint invalidated"),
            Self::Limit => f.write_str("mailbox resource limit exceeded"),
            Self::CounterExhausted => f.write_str("mailbox counter exhausted"),
        }
    }
}
impl std::error::Error for SpoolError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Storage(error) => Some(error),
            _ => None,
        }
    }
}
