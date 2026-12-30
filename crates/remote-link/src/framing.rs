//! Length-prefixed QUIC stream framing with automatic deflate compression above 1 KiB.
use std::io::{Read, Write};

use flate2::{read::DeflateDecoder, write::DeflateEncoder, Compression};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{LinkError, Result};

/// Single-frame cap (32 MiB) matching BaoCode's stream framing ceiling.
pub const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
const COMPRESS_THRESHOLD_BYTES: usize = 1024;
const FLAG_DEFLATE: u8 = 0x01;

pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_FRAME_BYTES {
        return Err(LinkError::Framing(format!(
            "outbound frame exceeds limit: {} > {MAX_FRAME_BYTES}",
            payload.len()
        )));
    }
    let (flags, body): (u8, std::borrow::Cow<'_, [u8]>) =
        if payload.len() > COMPRESS_THRESHOLD_BYTES {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(payload)?;
            let compressed = encoder.finish()?;
            if compressed.len() < payload.len() {
                (FLAG_DEFLATE, std::borrow::Cow::Owned(compressed))
            } else {
                (0, std::borrow::Cow::Borrowed(payload))
            }
        } else {
            (0, std::borrow::Cow::Borrowed(payload))
        };

    let mut header = [0u8; 5];
    header[..4].copy_from_slice(&(body.len() as u32).to_be_bytes());
    header[4] = flags;
    writer.write_all(&header).await?;
    writer.write_all(&body).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads one complete frame. Returns `Ok(None)` on clean EOF at frame boundary.
pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Option<Vec<u8>>> {
    let mut header = [0u8; 5];
    match reader.read_exact(&mut header).await {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let flags = header[4];
    if len > MAX_FRAME_BYTES {
        return Err(LinkError::Framing(format!(
            "inbound frame exceeds limit: {len} > {MAX_FRAME_BYTES}"
        )));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;
    if flags & FLAG_DEFLATE != 0 {
        let mut decoder = DeflateDecoder::new(body.as_slice());
        let mut decoded = Vec::new();
        let mut limited = (&mut decoder).take((MAX_FRAME_BYTES + 1) as u64);
        limited.read_to_end(&mut decoded)?;
        if decoded.len() > MAX_FRAME_BYTES {
            return Err(LinkError::Framing(
                "decompressed frame exceeds maximum size".into(),
            ));
        }
        Ok(Some(decoded))
    } else {
        Ok(Some(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn small_and_compressed_frames_round_trip() {
        let (mut tx, mut rx) = tokio::io::duplex(64 * 1024);
        let small = b"{\"m\":\"state\"}".to_vec();
        let large = "hello crbyok remote link ".repeat(200).into_bytes();

        let small_clone = small.clone();
        let large_clone = large.clone();
        let writer = tokio::spawn(async move {
            write_frame(&mut tx, &small_clone).await.unwrap();
            write_frame(&mut tx, &large_clone).await.unwrap();
        });

        assert_eq!(read_frame(&mut rx).await.unwrap(), Some(small));
        assert_eq!(read_frame(&mut rx).await.unwrap(), Some(large));
        assert_eq!(read_frame(&mut rx).await.unwrap(), None);
        writer.await.unwrap();
    }
}
