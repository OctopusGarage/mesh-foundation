//! One budgeted typed operation. No wire codec, storage format or scheduling policy.
use crate::{
    model::{MailboxCursor, MailboxDeltaPage, Record, ScopeId},
    ports::MailboxTransport,
};
use mesh_replication::pull::{PullProgress, PullTurnLimits};
#[derive(Clone, Copy, Debug)]
pub struct MailboxTurnLimits {
    pub work: PullTurnLimits,
    pub pages: usize,
    pub page_records: usize,
}
impl Default for MailboxTurnLimits {
    fn default() -> Self {
        Self {
            work: PullTurnLimits::default(),
            pages: 8,
            page_records: 64,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct MailboxProgress {
    pub cursor: Option<MailboxCursor>,
    pub work: PullProgress,
    pub pages: usize,
}
#[derive(Debug)]
pub enum MailboxTurnErrorKind<Io, Commit> {
    InvalidLimits,
    Transport(Io),
    InvalidPage,
    InvalidRecords,
    BodyLimit,
    Commit(Commit),
    CheckpointInvalidated,
}
#[derive(Debug)]
pub struct MailboxTurnError<Io, Commit> {
    pub progress: Box<MailboxProgress>,
    pub kind: MailboxTurnErrorKind<Io, Commit>,
}
fn valid_page(
    page: &MailboxDeltaPage,
    scope: ScopeId,
    previous: Option<&MailboxCursor>,
    limit: usize,
) -> bool {
    let c = &page.cursor;
    if !page.is_well_formed(scope, limit) {
        return false;
    }
    let after = previous.map_or(0, |p| p.after);
    if !page.complete && c.after <= after {
        return false;
    }
    if !c
        .after
        .checked_sub(after)
        .is_some_and(|diff| i64::try_from(page.ids.len()).is_ok_and(|n| diff >= n))
    {
        return false;
    }
    previous.is_none_or(|prior| continues_page(page, prior))
}

fn continues_page(page: &MailboxDeltaPage, prior: &MailboxCursor) -> bool {
    let next = &page.cursor;
    if !next.same_epoch(prior) || next.revision < prior.revision {
        return false;
    }
    prior.window.is_none_or(|window| {
        if page.complete {
            (next.after, next.revision) == window
        } else {
            next.window == Some(window) && next.revision == prior.revision
        }
    })
}

/// Commits a complete admitted page and its cursor together, synchronously.
/// The host authenticates records and policy in that callback. Failure/cancellation
/// cannot acknowledge the current page; completed earlier pages remain durable.
/// `work.bytes` measures raw payload bytes, independent of any transport encoding.
pub async fn sync_turn<T: MailboxTransport + ?Sized, Commit>(
    transport: &mut T,
    scope: ScopeId,
    prior: Option<MailboxCursor>,
    limits: MailboxTurnLimits,
    mut commit: impl FnMut(&[Record], &MailboxCursor) -> Result<(), Commit>,
) -> Result<MailboxProgress, MailboxTurnError<T::Error, Commit>> {
    let mut progress = MailboxProgress {
        cursor: prior,
        ..Default::default()
    };
    if !limits.valid(scope, progress.cursor.as_ref()) {
        return Err(MailboxTurnError {
            progress: Box::new(progress),
            kind: MailboxTurnErrorKind::InvalidLimits,
        });
    }
    while limits.can_request_page(&progress) {
        match sync_page(transport, scope, limits, &mut progress, &mut commit).await {
            Ok(true) => {}
            Ok(false) => break,
            Err(kind) => {
                return Err(MailboxTurnError {
                    progress: Box::new(progress),
                    kind,
                });
            }
        }
    }
    Ok(progress)
}

impl MailboxTurnLimits {
    fn valid(self, scope: ScopeId, cursor: Option<&MailboxCursor>) -> bool {
        ![
            self.work.records,
            self.work.bytes,
            self.work.requests,
            self.pages,
            self.page_records,
        ]
        .contains(&0)
            && cursor.is_none_or(|cursor| cursor.is_well_formed_for(scope))
    }

    fn can_request_page(self, progress: &MailboxProgress) -> bool {
        progress.pages < self.pages
            && progress.work.requests < self.work.requests
            && progress.work.committed < self.work.records
            && progress.work.bytes < self.work.bytes
    }
}

async fn sync_page<T: MailboxTransport + ?Sized, Commit>(
    transport: &mut T,
    scope: ScopeId,
    limits: MailboxTurnLimits,
    progress: &mut MailboxProgress,
    commit: &mut impl FnMut(&[Record], &MailboxCursor) -> Result<(), Commit>,
) -> Result<bool, MailboxTurnErrorKind<T::Error, Commit>> {
    let limit = limits
        .page_records
        .min(limits.work.records - progress.work.committed);
    let available = limits.work.bytes - progress.work.bytes;
    let page = request_page(transport, scope, progress, limit, available).await?;
    let records = if page.ids.is_empty() {
        Vec::new()
    } else {
        if progress.work.requests == limits.work.requests {
            return Ok(false);
        }
        progress.work.requests += 1;
        transport
            .bodies(scope, &page.cursor, &page.ids, available)
            .await
            .map_err(MailboxTurnErrorKind::Transport)?
    };
    let bytes =
        crate::model::validate_batch(scope, &page.ids, &records, available).map_err(|error| {
            match error {
                crate::model::BatchError::Records => MailboxTurnErrorKind::InvalidRecords,
                crate::model::BatchError::Bytes => MailboxTurnErrorKind::BodyLimit,
            }
        })?;
    commit(&records, &page.cursor).map_err(MailboxTurnErrorKind::Commit)?;
    progress.work.committed += records.len();
    progress.work.bytes += bytes;
    progress.cursor = Some(page.cursor);
    progress.work.complete = page.complete;
    Ok(!page.complete)
}

async fn request_page<T: MailboxTransport + ?Sized, Commit>(
    transport: &mut T,
    scope: ScopeId,
    progress: &mut MailboxProgress,
    record_limit: usize,
    byte_limit: usize,
) -> Result<MailboxDeltaPage, MailboxTurnErrorKind<T::Error, Commit>> {
    progress.work.requests += 1;
    let page = transport
        .delta(scope, progress.cursor.as_ref(), record_limit, byte_limit)
        .await
        .map_err(MailboxTurnErrorKind::Transport)?;
    progress.pages += 1;
    if page.reset {
        return Err(MailboxTurnErrorKind::CheckpointInvalidated);
    }
    if !valid_page(&page, scope, progress.cursor.as_ref(), record_limit) {
        return Err(MailboxTurnErrorKind::InvalidPage);
    }
    Ok(page)
}

impl<I: std::fmt::Display, C: std::fmt::Display> std::fmt::Display for MailboxTurnError<I, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "mailbox turn stopped after {} committed records: ",
            self.progress.work.committed
        )?;
        match &self.kind {
            MailboxTurnErrorKind::InvalidLimits => f.write_str("invalid limits"),
            MailboxTurnErrorKind::Transport(e) => write!(f, "transport: {e}"),
            MailboxTurnErrorKind::InvalidPage => f.write_str("invalid page"),
            MailboxTurnErrorKind::InvalidRecords => f.write_str("invalid records"),
            MailboxTurnErrorKind::BodyLimit => f.write_str("payload byte limit"),
            MailboxTurnErrorKind::Commit(e) => write!(f, "commit: {e}"),
            MailboxTurnErrorKind::CheckpointInvalidated => f.write_str("checkpoint invalidated"),
        }
    }
}
impl<I: std::error::Error + 'static, C: std::error::Error + 'static> std::error::Error
    for MailboxTurnError<I, C>
{
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            MailboxTurnErrorKind::Transport(e) => Some(e),
            MailboxTurnErrorKind::Commit(e) => Some(e),
            _ => None,
        }
    }
}
