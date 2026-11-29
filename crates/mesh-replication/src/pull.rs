//! Bounded pull of opaque record bodies selected by inventory comparison.

use crate::{CompleteInventory, EventId};
use std::collections::HashSet;

mod session;
pub use session::{
    MAX_RECORD_FRAME, RecordExchangeError, fetch_records, pull_over_session,
    pull_over_session_bounded, serve_record_request,
};

#[derive(Clone, Copy, Debug)]
pub struct PullLimits {
    pub records_per_batch: usize,
    /// Total body bytes per response, excluding transport framing.
    pub bytes_per_batch: usize,
}

impl PullLimits {
    pub(crate) fn valid(self) -> bool {
        self.records_per_batch != 0 && self.bytes_per_batch != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub id: EventId,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub struct PullError<Fetch, Commit> {
    /// Records acknowledged by earlier successful atomic commits.
    pub committed: usize,
    pub kind: PullErrorKind<Fetch, Commit>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PullErrorKind<Fetch, Commit> {
    InvalidLimits,
    Fetch(Fetch),
    UnexpectedRecords,
    BodyLimit,
    Commit(Commit),
}

impl<Fetch: std::fmt::Display, Commit: std::fmt::Display> std::fmt::Display
    for PullError<Fetch, Commit>
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "record pull stopped after {} committed records: ",
            self.committed
        )?;
        match &self.kind {
            PullErrorKind::InvalidLimits => f.write_str("invalid batch limits"),
            PullErrorKind::Fetch(error) => write!(f, "fetch failed: {error}"),
            PullErrorKind::UnexpectedRecords => {
                f.write_str("response does not match requested IDs")
            }
            PullErrorKind::BodyLimit => f.write_str("response exceeds the body byte budget"),
            PullErrorKind::Commit(error) => write!(f, "commit failed: {error}"),
        }
    }
}

impl<Fetch: std::error::Error + 'static, Commit: std::error::Error + 'static> std::error::Error
    for PullError<Fetch, Commit>
{
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            PullErrorKind::Fetch(error) => Some(error),
            PullErrorKind::Commit(error) => Some(error),
            _ => None,
        }
    }
}

/// Drain the complete difference, with per-batch limits only. For caller-scheduled
/// work, prefer [pull_missing_bounded] and inspect its completeness result.
///
/// Pull IDs present remotely and absent locally, for one already authorized
/// record scope. The fetch adapter must bound decoding before allocating
/// response bodies. This function independently checks the returned set and
/// aggregate size. It preserves the order in which the peer returned records.
///
/// The commit adapter must verify content IDs, authenticity and current
/// application authorization, then commit the entire batch atomically. A
/// failed or cancelled pull can be resumed from a fresh committed inventory.
/// Commit is synchronous, with no suspension between validation and reporting.
pub async fn pull_missing<Fetch, Commit>(
    remote: &CompleteInventory,
    local: &CompleteInventory,
    limits: PullLimits,
    fetch: impl AsyncFnMut(&[EventId], usize) -> Result<Vec<Record>, Fetch>,
    commit: impl FnMut(&[Record]) -> Result<(), Commit>,
) -> Result<usize, PullError<Fetch, Commit>> {
    pull_missing_observed(remote, local, limits, fetch, commit, |_| {}).await
}

/// Progress after one successful atomic commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PullCommitProgress {
    pub batch_records: usize,
    pub committed_records: usize,
}

/// Same authorization and commit contract as [pull_missing]. Progress runs
/// inline after commit returns. Use the commit adapter for a durable outbox.
pub async fn pull_missing_observed<Fetch, Commit>(
    remote: &CompleteInventory,
    local: &CompleteInventory,
    limits: PullLimits,
    fetch: impl AsyncFnMut(&[EventId], usize) -> Result<Vec<Record>, Fetch>,
    commit: impl FnMut(&[Record]) -> Result<(), Commit>,
    observe: impl FnMut(PullCommitProgress),
) -> Result<usize, PullError<Fetch, Commit>> {
    pull_batches(remote, local, limits, None, fetch, commit, observe)
        .await
        .map(|progress| progress.committed)
}

pub(crate) fn commit_batch<Fetch, Commit>(
    ids: &[EventId],
    records: &[Record],
    budget: usize,
    committed: usize,
    commit: impl FnOnce(&[Record]) -> Result<(), Commit>,
) -> Result<(), PullError<Fetch, Commit>> {
    validate_batch(ids, records, budget).map_err(|error| PullError {
        committed,
        kind: match error {
            InvalidBatch::Records => PullErrorKind::UnexpectedRecords,
            InvalidBatch::Bytes => PullErrorKind::BodyLimit,
        },
    })?;
    commit(records).map_err(|error| PullError {
        committed,
        kind: PullErrorKind::Commit(error),
    })
}

enum InvalidBatch {
    Records,
    Bytes,
}

fn validate_batch(ids: &[EventId], records: &[Record], bytes: usize) -> Result<(), InvalidBatch> {
    if records.len() != ids.len() {
        return Err(InvalidBatch::Records);
    }
    let mut expected: HashSet<_> = ids.iter().collect();
    let mut remaining = bytes;
    for record in records {
        if !expected.remove(&record.id) {
            return Err(InvalidBatch::Records);
        }
        remaining = remaining
            .checked_sub(record.body.len())
            .ok_or(InvalidBatch::Bytes)?;
    }
    Ok(())
}

/// Aggregate limits for one scheduling turn, independently of individual batches.
#[derive(Clone, Copy, Debug)]
pub struct PullTurnLimits {
    pub records: usize,
    pub bytes: usize,
    pub requests: usize,
}
impl Default for PullTurnLimits {
    fn default() -> Self {
        Self {
            records: 200,
            bytes: 1024 * 1024,
            requests: 8,
        }
    }
}
impl PullTurnLimits {
    pub(crate) fn valid(self) -> bool {
        self.records != 0 && self.bytes != 0 && self.requests != 0
    }

    pub(crate) fn exhausted(self, committed: usize, bytes: usize, requests: usize) -> bool {
        committed == self.records || bytes == self.bytes || requests == self.requests
    }
}

/// Only `complete` establishes that this captured difference was exhausted.
/// For another turn rebuild the local inventory from durable committed records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PullProgress {
    pub committed: usize,
    pub bytes: usize,
    pub requests: usize,
    pub complete: bool,
}

/// Pull one bounded turn. No offset is retained across changing inventories.
/// Hosts reauthorize the scope, rebuild committed inventory on resume and yield
/// between turns. Cancellation never acknowledges an uncommitted fetched batch.
pub async fn pull_missing_bounded<Fetch, Commit>(
    remote: &CompleteInventory,
    local: &CompleteInventory,
    batch: PullLimits,
    turn: PullTurnLimits,
    fetch: impl AsyncFnMut(&[EventId], usize) -> Result<Vec<Record>, Fetch>,
    commit: impl FnMut(&[Record]) -> Result<(), Commit>,
) -> Result<PullProgress, PullError<Fetch, Commit>> {
    pull_batches(remote, local, batch, Some(turn), fetch, commit, |_| {}).await
}

async fn pull_batches<Fetch, Commit>(
    remote: &CompleteInventory,
    local: &CompleteInventory,
    batch: PullLimits,
    turn: Option<PullTurnLimits>,
    mut fetch: impl AsyncFnMut(&[EventId], usize) -> Result<Vec<Record>, Fetch>,
    mut commit: impl FnMut(&[Record]) -> Result<(), Commit>,
    mut observe: impl FnMut(PullCommitProgress),
) -> Result<PullProgress, PullError<Fetch, Commit>> {
    if !batch.valid() || turn.is_some_and(|turn| !turn.valid()) {
        return Err(PullError {
            committed: 0,
            kind: PullErrorKind::InvalidLimits,
        });
    }
    let mut progress = PullProgress::default();
    let mut missing = remote.missing_from(local);
    loop {
        let (count, budget) = if let Some(turn) = turn {
            if turn.exhausted(progress.committed, progress.bytes, progress.requests) {
                progress.complete = missing.next().is_none();
                return Ok(progress);
            }
            (
                batch
                    .records_per_batch
                    .min(turn.records - progress.committed),
                batch.bytes_per_batch.min(turn.bytes - progress.bytes),
            )
        } else {
            (batch.records_per_batch, batch.bytes_per_batch)
        };
        let ids: Vec<_> = missing.by_ref().take(count).collect();
        if ids.is_empty() {
            progress.complete = true;
            return Ok(progress);
        }
        let records = fetch(&ids, budget).await.map_err(|error| PullError {
            committed: progress.committed,
            kind: PullErrorKind::Fetch(error),
        })?;
        commit_batch(&ids, &records, budget, progress.committed, &mut commit)?;
        if turn.is_some() {
            progress.bytes += records.iter().map(|r| r.body.len()).sum::<usize>();
            progress.requests += 1;
        }
        progress.committed += records.len();
        observe(PullCommitProgress {
            batch_records: records.len(),
            committed_records: progress.committed,
        });
    }
}
