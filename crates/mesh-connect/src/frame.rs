use crate::{MAX_FRAME, TransportError};
use std::io::{Error, ErrorKind, IoSlice};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Write a length-prefixed frame (4-byte big-endian length + blob) and flush.
pub async fn write_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    blob: &[u8],
) -> Result<(), TransportError> {
    check_frame_length(blob.len())?;
    let length = (blob.len() as u32).to_be_bytes();
    if w.is_write_vectored() && !blob.is_empty() {
        write_vectored_frame(w, &length, blob).await?;
    } else {
        w.write_all(&length).await?;
        w.write_all(blob).await?;
    }
    w.flush().await?;
    Ok(())
}

async fn write_vectored_frame<W: AsyncWrite + Unpin>(
    w: &mut W,
    length: &[u8; 4],
    blob: &[u8],
) -> std::io::Result<()> {
    let mut frame = [IoSlice::new(length), IoSlice::new(blob)];
    let mut pending = &mut frame[..];
    while !pending.is_empty() {
        let written = w.write_vectored(pending).await?;
        if written == 0 {
            return Err(Error::new(ErrorKind::WriteZero, "failed to write frame"));
        }
        IoSlice::advance_slices(&mut pending, written);
    }
    Ok(())
}

/// Read one length-prefixed frame, rejecting absurd lengths before allocating.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>, TransportError> {
    let len = read_frame_length(r).await?;
    check_frame_length(len)?;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await.map_err(incomplete_frame)?;
    Ok(buf)
}

fn check_frame_length(len: usize) -> Result<(), TransportError> {
    if len > MAX_FRAME {
        return Err(TransportError::FrameTooLarge(len));
    }
    Ok(())
}

fn incomplete_frame(error: std::io::Error) -> std::io::Error {
    match error.kind() {
        ErrorKind::UnexpectedEof
        | ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted
        | ErrorKind::BrokenPipe
        | ErrorKind::NotConnected => std::io::Error::new(ErrorKind::InvalidData, error),
        _ => error,
    }
}

async fn read_frame_length<R: AsyncRead + Unpin>(r: &mut R) -> Result<usize, TransportError> {
    let mut len_buf = [0u8; 4];
    // Only a close before any frame bytes is a compatibility/liveness signal.
    // Partial framing is malformed data and must never authorize a downgrade.
    let received = r.read(&mut len_buf).await?;
    if received == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "transport closed at frame boundary",
        )
        .into());
    }
    r.read_exact(&mut len_buf[received..])
        .await
        .map_err(incomplete_frame)?;
    Ok(u32::from_be_bytes(len_buf) as usize)
}
