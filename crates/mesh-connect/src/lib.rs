//! Pinned-key Noise sessions over reliable, ordered byte streams.

pub mod admission;
pub mod discovery;
pub mod frame;
pub mod handshake;
pub mod net;
pub mod retry;
pub mod session;
pub mod signal;
pub mod timing;

use frame::{read_frame, write_frame};
use handshake::Handshake;
use session::Session;
use tokio::io::{AsyncRead, AsyncWrite};

pub const NOISE_PARAMS: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";

/// Maximum size of a single Noise message on the wire (Noise spec limit).
pub const MAX_FRAME: usize = 65535;

/// Maximum plaintext per frame = `MAX_FRAME` minus the 16-byte AEAD tag.
pub const MAX_PLAINTEXT: usize = MAX_FRAME - 16;

/// Errors from the transport layer.
#[derive(Debug)]
pub enum TransportError {
    /// Underlying Noise/`snow` failure (handshake or AEAD).
    Noise(String),
    /// I/O failure on the byte stream.
    Io(std::io::Error),
    /// A declared frame length exceeded [`MAX_FRAME`].
    FrameTooLarge(usize),
    /// Plaintext exceeded [`MAX_PLAINTEXT`] for a single frame.
    PlaintextTooLarge(usize),
    /// Handshake ended without a peer static key.
    MissingRemoteStatic,
    /// Identity auth failed (bad signature or static-key mismatch).
    IdentityMismatch,
    /// Authenticated peer was not the one the caller expected.
    UnexpectedPeer,
    /// The host's admission policy rejected the verified caller.
    AdmissionDenied,
    /// (De)serialization of the auth payload failed.
    Serialization(String),
}

/// Low-cardinality transport failure categories suitable for metrics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransportErrorKind {
    Noise,
    Io,
    FrameTooLarge,
    PlaintextTooLarge,
    MissingRemoteStatic,
    IdentityMismatch,
    UnexpectedPeer,
    AdmissionDenied,
    Serialization,
}

impl TransportError {
    /// Classify the failure without exposing error text or peer information.
    pub fn kind(&self) -> TransportErrorKind {
        self.describe(|kind, _| kind)
    }

    fn describe<T>(
        &self,
        describe: impl FnOnce(TransportErrorKind, std::fmt::Arguments<'_>) -> T,
    ) -> T {
        use TransportErrorKind as Kind;

        match self {
            Self::Noise(message) => describe(Kind::Noise, format_args!("noise error: {message}")),
            Self::Io(error) => describe(Kind::Io, format_args!("io error: {error}")),
            Self::FrameTooLarge(bytes) | Self::PlaintextTooLarge(bytes) => {
                let (kind, subject) = size_diagnostic(matches!(self, Self::FrameTooLarge(_)));
                describe(kind, format_args!("{subject} too large: {bytes} bytes"))
            }
            Self::MissingRemoteStatic => describe(
                Kind::MissingRemoteStatic,
                format_args!("handshake produced no remote static key"),
            ),
            Self::IdentityMismatch => describe(
                Kind::IdentityMismatch,
                format_args!("peer identity authentication failed"),
            ),
            Self::UnexpectedPeer => describe(
                Kind::UnexpectedPeer,
                format_args!("authenticated peer was not the expected one"),
            ),
            Self::AdmissionDenied => {
                describe(Kind::AdmissionDenied, format_args!("peer admission denied"))
            }
            Self::Serialization(message) => describe(
                Kind::Serialization,
                format_args!("serialization error: {message}"),
            ),
        }
    }
}

fn size_diagnostic(wire_frame: bool) -> (TransportErrorKind, &'static str) {
    if wire_frame {
        (TransportErrorKind::FrameTooLarge, "frame")
    } else {
        (TransportErrorKind::PlaintextTooLarge, "plaintext")
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.describe(|_, message| f.write_fmt(message))
    }
}

impl std::error::Error for TransportError {}

impl From<std::io::Error> for TransportError {
    fn from(e: std::io::Error) -> Self {
        TransportError::Io(e)
    }
}

impl From<snow::Error> for TransportError {
    fn from(e: snow::Error) -> Self {
        TransportError::Noise(e.to_string())
    }
}

const PEER_SESSION_PROLOGUE: &[u8] = b"mesh-connect/pinned-session/1";

/// An encrypted peer session with local admission.
///
/// An interrupted or failed frame exchange retires the stream. Later calls
/// return an I/O error with kind `NotConnected`. An oversized outgoing
/// plaintext is rejected before starting a frame and leaves the session usable.
///
/// The keys below stand in for bindings already trusted by both applications.
///
/// ```
/// use mesh_connect::{PeerSession, TransportError};
/// use tokio::io::duplex;
/// use x25519_dalek::{PublicKey, StaticSecret};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), TransportError> {
/// let dialer = StaticSecret::random();
/// let listener = StaticSecret::random();
/// let expected_dialer = PublicKey::from(&dialer).to_bytes();
/// let expected_listener = PublicKey::from(&listener).to_bytes();
/// let (outgoing, incoming) = duplex(4096);
///
/// let (sender, receiver) = tokio::join!(
///     PeerSession::connect(outgoing, dialer.as_bytes(), &expected_listener),
///     PeerSession::accept(incoming, listener.as_bytes(), |key| {
///         key == &expected_dialer
///     }),
/// );
/// let (mut sender, mut receiver) = (sender?, receiver?);
/// sender.send(b"hello").await?;
/// assert_eq!(receiver.recv().await?, b"hello");
/// # Ok(())
/// # }
/// ```
pub struct PeerSession<S> {
    stream: Option<S>,
    cipher: Session,
    peer_key: [u8; 32],
}

async fn send_handshake_message(
    stream: &mut (impl AsyncWrite + Unpin),
    handshake: &mut Handshake,
) -> Result<(), TransportError> {
    let message = handshake.write_message()?;
    write_frame(stream, &message).await
}

async fn receive_handshake_message(
    stream: &mut (impl AsyncRead + Unpin),
    handshake: &mut Handshake,
) -> Result<(), TransportError> {
    let message = read_frame(stream).await?;
    handshake.read_message(&message)
}

impl<S: AsyncRead + AsyncWrite + Unpin> PeerSession<S> {
    /// Dial a peer with a previously trusted X25519 public key.
    pub async fn connect(
        mut stream: S,
        secret: &[u8; 32],
        expected_peer: &[u8; 32],
    ) -> Result<Self, TransportError> {
        let mut handshake = Handshake::build(secret, true, PEER_SESSION_PROLOGUE)?;
        send_handshake_message(&mut stream, &mut handshake).await?;
        receive_handshake_message(&mut stream, &mut handshake).await?;
        if &handshake.remote_static()? != expected_peer {
            return Err(TransportError::UnexpectedPeer);
        }
        send_handshake_message(&mut stream, &mut handshake).await?;
        let output = handshake.into_session()?;
        Ok(Self {
            stream: Some(stream),
            cipher: output.session,
            peer_key: output.remote_static,
        })
    }

    /// Authenticate the initiating static key and apply local admission policy.
    pub async fn accept(
        mut stream: S,
        secret: &[u8; 32],
        admit: impl FnOnce(&[u8; 32]) -> bool,
    ) -> Result<Self, TransportError> {
        let mut handshake = Handshake::build(secret, false, PEER_SESSION_PROLOGUE)?;
        receive_handshake_message(&mut stream, &mut handshake).await?;
        send_handshake_message(&mut stream, &mut handshake).await?;
        receive_handshake_message(&mut stream, &mut handshake).await?;
        let output = handshake.into_session()?;
        if !admit(&output.remote_static) {
            return Err(TransportError::AdmissionDenied);
        }
        Ok(Self {
            stream: Some(stream),
            cipher: output.session,
            peer_key: output.remote_static,
        })
    }

    pub fn peer_key(&self) -> &[u8; 32] {
        &self.peer_key
    }

    fn take_stream(&mut self) -> Result<S, TransportError> {
        self.stream.take().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotConnected, "peer session retired").into()
        })
    }

    pub async fn send(&mut self, frame: &[u8]) -> Result<(), TransportError> {
        if self.stream.is_some() && frame.len() > MAX_PLAINTEXT {
            return Err(TransportError::PlaintextTooLarge(frame.len()));
        }
        let mut stream = self.take_stream()?;
        let ciphertext = self.cipher.encrypt(frame)?;
        write_frame(&mut stream, &ciphertext).await?;
        self.stream = Some(stream);
        Ok(())
    }

    pub async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
        let mut stream = self.take_stream()?;
        let plaintext = self.cipher.decrypt(&read_frame(&mut stream).await?)?;
        self.stream = Some(stream);
        Ok(plaintext)
    }
}

pub mod capability;
