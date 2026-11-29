//! Dispatch for the existing authenticated mailbox delta protocol. The host
//! owns authentication, per-session negotiation and the transaction/permit.

use crate::rpc::{
    Frame, RpcError, decode_frame, encode_frame, valid_body_budget, valid_get_selection,
    valid_page_count,
};
use crate::{MailboxCursor, RecordId, ScopeId};

/// A capability probe for this generic mailbox profile. Hosts negotiate on an
/// authenticated session before dispatch; advertised support grants no access.
pub fn make_probe(scope: ScopeId) -> Result<Vec<u8>, RpcError> {
    encode_frame(&Frame::Probe { scope })
}
pub fn probe_scope(bytes: &[u8]) -> Option<ScopeId> {
    match decode_frame(bytes).ok()? {
        Frame::Probe { scope } => Some(scope),
        _ => None,
    }
}
pub fn read_probe_response(bytes: &[u8], scope: ScopeId) -> Result<bool, RpcError> {
    match decode_frame(bytes)? {
        Frame::Supported { scope: actual } if actual == scope => Ok(true),
        Frame::Unsupported { scope: actual } if actual == scope => Ok(false),
        _ => Err(RpcError::UnexpectedMessage),
    }
}

pub use crate::ports::MailboxStore;

pub struct MailboxReply {
    pub scope: ScopeId,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub enum DispatchError<E> {
    Wire(RpcError),
    Store(E),
}

/// Decode one negotiated request and encode its response. Open no store
/// selection before checking the exact connection scope and frame budget.
pub fn dispatch<S: MailboxStore>(
    store: &S,
    authorized: Option<ScopeId>,
    bytes: &[u8],
) -> Result<MailboxReply, DispatchError<S::Error>> {
    let request = decode_frame(bytes).map_err(DispatchError::Wire)?;
    let (scope, response) = match request {
        Frame::Delta {
            scope,
            prior,
            limit,
            max_bytes,
        } => (
            scope,
            delta_response(
                store,
                authorized,
                scope,
                prior.as_ref(),
                usize::from(limit),
                max_bytes,
            )?,
        ),
        Frame::Get {
            scope,
            cursor,
            ids,
            max_bytes,
        } => (
            scope,
            records_response(store, authorized, scope, &cursor, &ids, max_bytes)?,
        ),
        _ => return Err(unexpected_request()),
    };
    Ok(MailboxReply {
        scope,
        bytes: encode_frame(&response).map_err(DispatchError::Wire)?,
    })
}

fn unexpected_request<E>() -> DispatchError<E> {
    DispatchError::Wire(RpcError::UnexpectedMessage)
}

fn request_budget<E>(
    authorized: Option<ScopeId>,
    scope: ScopeId,
    max_bytes: u32,
) -> Result<usize, DispatchError<E>> {
    let bytes = max_bytes as usize;
    if authorized != Some(scope) || !valid_body_budget(bytes) {
        return Err(unexpected_request());
    }
    Ok(bytes)
}

fn delta_response<S: MailboxStore>(
    store: &S,
    authorized: Option<ScopeId>,
    scope: ScopeId,
    prior: Option<&MailboxCursor>,
    limit: usize,
    max_bytes: u32,
) -> Result<Frame, DispatchError<S::Error>> {
    let budget = request_budget(authorized, scope, max_bytes)?;
    if !valid_page_count(limit) {
        return Err(unexpected_request());
    }
    let page = store
        .delta_bounded(&scope, prior, limit, budget)
        .map_err(DispatchError::Store)?;
    if !page.is_well_formed(scope, limit) {
        return Err(unexpected_request());
    }
    Ok(Frame::Page(page))
}

fn records_response<S: MailboxStore>(
    store: &S,
    authorized: Option<ScopeId>,
    scope: ScopeId,
    cursor: &MailboxCursor,
    ids: &[RecordId],
    max_bytes: u32,
) -> Result<Frame, DispatchError<S::Error>> {
    let budget = request_budget(authorized, scope, max_bytes)?;
    if !valid_get_selection(scope, cursor, ids)
        || ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len()
    {
        return Err(unexpected_request());
    }
    let records = store
        .bodies(&scope, cursor, ids, budget)
        .map_err(DispatchError::Store)?;
    crate::model::validate_batch(scope, ids, &records, budget).map_err(|_| unexpected_request())?;
    Ok(Frame::Records { scope, records })
}

impl<E: std::fmt::Display> std::fmt::Display for DispatchError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Wire(error) => write!(f, "mailbox frame: {error}"),
            Self::Store(error) => write!(f, "mailbox store: {error}"),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for DispatchError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Wire(error) => Some(error),
            Self::Store(error) => Some(error),
        }
    }
}
