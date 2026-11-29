//! Single-object chunk exchange over an authenticated mesh-connect session.
use crate::ChunkSource;
use mesh_connect::{MAX_PLAINTEXT, PeerSession, TransportError};
use std::{io, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::Mutex,
    time::timeout,
};

const AVAILABILITY: &[u8; 4] = b"MBA1";
pub const MAX_AVAILABILITY_PAGE: u32 = 4096;
const REQUEST: &[u8; 4] = b"MBC1";
const BOUNDED_REQUEST: &[u8; 4] = b"MBR1";
const DATA: u8 = 1;
const MISSING: u8 = 0;
pub const MAX_CHUNK_BODY: usize = MAX_PLAINTEXT - 1;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid blob chunk exchange")
}

/// Ordered authenticated frames. A host can use its existing secure channel.
pub trait BlobSession {
    fn send(&mut self, frame: &[u8]) -> impl Future<Output = Result<(), TransportError>>;
    fn recv(&mut self) -> impl Future<Output = Result<Vec<u8>, TransportError>>;
}

impl<S: AsyncRead + AsyncWrite + Unpin> BlobSession for PeerSession<S> {
    async fn send(&mut self, frame: &[u8]) -> Result<(), TransportError> {
        PeerSession::send(self, frame).await
    }

    async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
        PeerSession::recv(self).await
    }
}

pub type SessionChunkSource<S> = AuthenticatedChunkSource<PeerSession<S>>;

/// One peer's availability snapshot and reusable authenticated connection.
/// The host performs discovery, verifies the peer and updates availability
/// by constructing a new source. This adapter returns the wire body as-is.
pub struct AuthenticatedChunkSource<S> {
    object: [u8; 32],
    available: Vec<bool>,
    session: Mutex<Option<S>>,
    deadline: Duration,
}

impl<S> AuthenticatedChunkSource<S> {
    pub fn new(object: [u8; 32], available: Vec<bool>, session: S, deadline: Duration) -> Self {
        Self {
            object,
            available,
            session: Mutex::new(Some(session)),
            deadline,
        }
    }
}

impl<S: BlobSession> AuthenticatedChunkSource<S> {
    /// Obtain a bounded availability snapshot on the authenticated connection.
    /// The caller supplies the validated manifest count and its local budget.
    pub async fn discover(
        object: [u8; 32],
        count: u32,
        max_chunks: u32,
        mut session: S,
        deadline: Duration,
    ) -> Result<Self, TransportError> {
        if count == 0 || count > max_chunks {
            return Err(invalid().into());
        }
        let available = timeout(deadline, fetch_availability(&mut session, object, count))
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        Ok(Self::new(object, available, session, deadline))
    }
}

async fn fetch_availability(
    session: &mut impl BlobSession,
    object: [u8; 32],
    count: u32,
) -> Result<Vec<bool>, TransportError> {
    let mut available = Vec::new();
    available
        .try_reserve_exact(count as usize)
        .map_err(|_| invalid())?;
    let mut start = 0;
    while start < count {
        let length = (count - start).min(MAX_AVAILABILITY_PAGE);
        let request = encode_request(AVAILABILITY, object, start, length);
        session.send(&request).await?;
        let response = session.recv().await?;
        available.extend(decode_availability_page(&response, length)?);
        start += length;
    }
    Ok(available)
}

fn decode_availability_page(
    response: &[u8],
    length: u32,
) -> io::Result<impl Iterator<Item = bool> + '_> {
    let Some((&DATA, page)) = response.split_first() else {
        return Err(io::ErrorKind::NotFound.into());
    };
    if page.len() != length as usize || page.iter().any(|&value| value > 1) {
        return Err(invalid());
    }
    Ok(page.iter().map(|&value| value == 1))
}

fn encode_request(tag: &[u8; 4], object: [u8; 32], index: u32, length: u32) -> [u8; 44] {
    let mut request = [0; 44];
    request[..4].copy_from_slice(tag);
    request[4..36].copy_from_slice(&object);
    request[36..40].copy_from_slice(&index.to_be_bytes());
    request[40..].copy_from_slice(&length.to_be_bytes());
    request
}

impl<S: BlobSession> ChunkSource for AuthenticatedChunkSource<S> {
    type Error = TransportError;

    fn has_chunk(&self, index: u32) -> bool {
        self.available.get(index as usize).copied().unwrap_or(false)
    }

    async fn fetch(&self, index: u32, length: u32) -> Result<Vec<u8>, TransportError> {
        self.request(RequestKind::Chunk, index, length).await
    }
}

impl<S: BlobSession> AuthenticatedChunkSource<S> {
    /// Fetch a variable-length wrapped block, such as a signed event. The host
    /// validates the envelope and applies it through its normal storage path.
    pub async fn fetch_bounded(&self, index: u32, limit: u32) -> Result<Vec<u8>, TransportError> {
        self.request(RequestKind::BoundedChunk, index, limit).await
    }

    async fn request(
        &self,
        kind: RequestKind,
        index: u32,
        length: u32,
    ) -> Result<Vec<u8>, TransportError> {
        if length as usize > MAX_CHUNK_BODY {
            return Err(invalid().into());
        }
        timeout(self.deadline, async {
            let mut slot = self.session.lock().await;
            let mut session = slot
                .take()
                .ok_or(io::Error::from(io::ErrorKind::NotConnected))?;
            let request = encode_request(kind.tag(), self.object, index, length);
            session.send(&request).await?;
            let reply = session.recv().await?;
            let result = match reply.split_first() {
                Some((&DATA, body)) if kind.response_length_matches(body.len(), length) => {
                    Ok(body.to_vec())
                }
                Some((&MISSING, [])) => Err(io::Error::from(io::ErrorKind::NotFound).into()),
                _ => return Err(invalid().into()),
            };
            *slot = Some(session);
            result
        })
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
    }
}

/// Serve one request. The loader must authorize the authenticated peer for
/// every object and index before reading. Return None for unavailable data.
pub async fn serve_chunk<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut PeerSession<S>,
    load: impl FnOnce(&[u8; 32], [u8; 32], u32, u32) -> Option<Vec<u8>>,
) -> Result<(), TransportError> {
    serve_request(session, load, |_, _, _, _| None).await
}

/// Dispatch one request from either an app or a relay. Both callbacks must
/// recheck authorization. Return None without revealing object availability.
pub async fn serve_request<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut PeerSession<S>,
    load: impl FnOnce(&[u8; 32], [u8; 32], u32, u32) -> Option<Vec<u8>>,
    availability: impl FnOnce(&[u8; 32], [u8; 32], u32, u32) -> Option<Vec<bool>>,
) -> Result<(), TransportError> {
    let bytes = session.recv().await?;
    let reply = respond_to_request(&bytes, session.peer_key(), load, availability)?;
    session.send(&reply).await
}

/// Identify a blob frame at the existing host's authenticated dispatch boundary.
pub fn is_blob_request(bytes: &[u8]) -> bool {
    RequestKind::from_prefix(bytes).is_some()
}

/// Build a reply for an already authenticated connection. Hosts can keep their
/// existing session type and pass its verified peer identity to both loaders.
pub fn respond_to_request<P>(
    bytes: &[u8],
    peer: &P,
    load: impl FnOnce(&P, [u8; 32], u32, u32) -> Option<Vec<u8>>,
    availability: impl FnOnce(&P, [u8; 32], u32, u32) -> Option<Vec<bool>>,
) -> io::Result<Vec<u8>> {
    let request = ChunkRequest::decode(bytes)?;
    let body = if request.kind == RequestKind::Availability {
        availability(peer, request.object, request.index, request.length)
            .map(|page| page.into_iter().map(u8::from).collect())
    } else {
        load(peer, request.object, request.index, request.length)
    };
    if let Some(body) = body {
        if !request
            .kind
            .response_length_matches(body.len(), request.length)
        {
            return Err(invalid());
        }
        let mut reply = Vec::with_capacity(body.len() + 1);
        reply.push(DATA);
        reply.extend_from_slice(&body);
        Ok(reply)
    } else {
        Ok(vec![MISSING])
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RequestKind {
    Chunk,
    BoundedChunk,
    Availability,
}

impl RequestKind {
    fn tag(self) -> &'static [u8; 4] {
        match self {
            Self::Chunk => REQUEST,
            Self::BoundedChunk => BOUNDED_REQUEST,
            Self::Availability => AVAILABILITY,
        }
    }

    fn from_prefix(bytes: &[u8]) -> Option<Self> {
        match bytes.first_chunk::<4>()? {
            REQUEST => Some(Self::Chunk),
            BOUNDED_REQUEST => Some(Self::BoundedChunk),
            AVAILABILITY => Some(Self::Availability),
            _ => None,
        }
    }

    fn allows_range(self, index: u32, length: u32) -> bool {
        match self {
            Self::Chunk | Self::BoundedChunk => length as usize <= MAX_CHUNK_BODY,
            Self::Availability => {
                (1..=MAX_AVAILABILITY_PAGE).contains(&length) && index.checked_add(length).is_some()
            }
        }
    }

    fn response_length_matches(self, actual: usize, length: u32) -> bool {
        match self {
            Self::BoundedChunk => actual <= length as usize,
            Self::Chunk | Self::Availability => actual == length as usize,
        }
    }
}

struct ChunkRequest {
    kind: RequestKind,
    object: [u8; 32],
    index: u32,
    length: u32,
}

impl ChunkRequest {
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let request: &[u8; 44] = bytes.try_into().map_err(|_| invalid())?;
        let kind = RequestKind::from_prefix(request).ok_or_else(invalid)?;
        let object = request[4..36].try_into().unwrap();
        let index = u32::from_be_bytes(request[36..40].try_into().unwrap());
        let length = u32::from_be_bytes(request[40..].try_into().unwrap());
        if !kind.allows_range(index, length) {
            return Err(invalid());
        }
        Ok(Self {
            kind,
            object,
            index,
            length,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct AvailabilitySession {
        ranges: Vec<(u32, u32)>,
        reply: Vec<u8>,
    }

    impl BlobSession for AvailabilitySession {
        async fn send(&mut self, frame: &[u8]) -> Result<(), TransportError> {
            self.reply = respond_to_request(
                frame,
                &(),
                |_, _, _, length| Some(vec![0; length as usize]),
                |_, _, start, length| {
                    self.ranges.push((start, length));
                    Some(vec![true; length as usize])
                },
            )?;
            Ok(())
        }

        async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
            Ok(std::mem::take(&mut self.reply))
        }
    }

    #[tokio::test]
    async fn discovery_qualifies_count_and_only_queries_the_remaining_chunks() {
        let count = MAX_AVAILABILITY_PAGE + 1;
        let discover = |count, limit| {
            AuthenticatedChunkSource::discover(
                [7; 32],
                count,
                limit,
                AvailabilitySession::default(),
                Duration::from_secs(1),
            )
        };
        assert!(discover(0, count).await.is_err());
        assert!(discover(count, count - 1).await.is_err());
        let source = discover(count, count).await.unwrap();
        assert!(source.has_chunk(0));
        assert!(source.has_chunk(count - 1));
        assert!(!source.has_chunk(count));
        assert_eq!(
            source.session.lock().await.as_ref().unwrap().ranges,
            [(0, MAX_AVAILABILITY_PAGE), (MAX_AVAILABILITY_PAGE, 1)]
        );
        let body = source
            .fetch_bounded(0, MAX_CHUNK_BODY as u32)
            .await
            .unwrap();
        assert_eq!(body.len(), MAX_CHUNK_BODY);
    }

    #[test]
    fn invalid_availability_ranges_never_call_the_loader() {
        for (start, length) in [(0, 0), (0, MAX_AVAILABILITY_PAGE + 1), (u32::MAX, 1)] {
            let request = encode_request(AVAILABILITY, [7; 32], start, length);
            let result = respond_to_request(
                &request,
                &(),
                |_, _, _, _| panic!("not a body request"),
                |_, _, _, _| panic!("invalid availability range"),
            );
            assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidData));
        }
    }

    #[test]
    fn blob_dispatch_recognizes_known_prefixes_before_full_validation() {
        for tag in [REQUEST, BOUNDED_REQUEST, AVAILABILITY] {
            assert!(is_blob_request(tag));
            assert!(ChunkRequest::decode(tag).is_err());
            assert!(is_blob_request(&encode_request(tag, [0; 32], 0, 1)));
        }
        for other in [b"".as_slice(), b"MBC", b"MBX1"] {
            assert!(!is_blob_request(other));
        }
    }

    #[test]
    fn availability_pages_distinguish_missing_and_malformed_responses() {
        let values = [DATA, 0, 1];
        let page: Vec<_> = decode_availability_page(&values, 2).unwrap().collect();
        assert_eq!(page, [false, true]);
        for (response, expected) in [
            (&[MISSING][..], io::ErrorKind::NotFound),
            (&[DATA, 0][..], io::ErrorKind::InvalidData),
            (&[DATA, 0, 2][..], io::ErrorKind::InvalidData),
        ] {
            assert_eq!(
                decode_availability_page(response, 2).err().unwrap().kind(),
                expected
            );
        }
    }

    #[test]
    fn an_empty_chunk_reply_is_distinct_from_a_missing_chunk() {
        let request = encode_request(REQUEST, [7; 32], 0, 0);
        let available = respond_to_request(
            &request,
            &(),
            |_, _, _, length| {
                assert_eq!(length, 0);
                Some(Vec::new())
            },
            |_, _, _, _| None,
        )
        .unwrap();
        let missing =
            respond_to_request(&request, &(), |_, _, _, _| None, |_, _, _, _| None).unwrap();
        assert_eq!(available, [DATA]);
        assert_eq!(missing, [MISSING]);
    }

    #[test]
    fn signed_envelope_response_obeys_the_requested_byte_limit() {
        let object = [7; 32];
        let request = encode_request(BOUNDED_REQUEST, object, 1, 4);
        let load = |peer: &u8, id, index, length| {
            assert_eq!((*peer, id, index, length), (9, object, 1, 4));
            Some(vec![2, 3, 4])
        };
        let reply = respond_to_request(&request, &9, load, |_, _, _, _| None).unwrap();
        assert_eq!(reply, [DATA, 2, 3, 4]);
        assert!(
            respond_to_request(
                &request,
                &9,
                |_, _, _, _| Some(vec![0; 5]),
                |_, _, _, _| None
            )
            .is_err()
        );
        let exact = encode_request(REQUEST, object, 1, 4);
        assert!(respond_to_request(&exact, &9, load, |_, _, _, _| None).is_err());
    }
}
