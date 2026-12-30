//! Encodes and decodes Connect protocol frames.
use bytes::{BufMut, Bytes, BytesMut};
use prost::Message;
use serde::Serialize;

use crate::{Error, Result};

pub const END_STREAM_FLAG: u8 = 0x02;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectCode {
    Canceled,
    ResourceExhausted,
    InvalidArgument,
    NotFound,
    Unavailable,
    Internal,
}

impl ConnectCode {
    fn as_str(self) -> &'static str {
        match self {
            Self::ResourceExhausted => "resource_exhausted",
            Self::Canceled => "canceled",
            Self::InvalidArgument => "invalid_argument",
            Self::NotFound => "not_found",
            Self::Unavailable => "unavailable",
            Self::Internal => "internal",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConnectErrorDetail {
    #[serde(rename = "type")]
    pub type_name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectStreamError {
    pub code: ConnectCode,
    pub message: String,
    pub details: Vec<ConnectErrorDetail>,
}

#[derive(Serialize)]
struct EndStreamResponse<'a> {
    error: WireError<'a>,
}

#[derive(Serialize)]
struct WireError<'a> {
    code: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    message: &'a str,
    #[serde(skip_serializing_if = "details_are_empty")]
    details: &'a [ConnectErrorDetail],
}

fn details_are_empty(details: &&[ConnectErrorDetail]) -> bool {
    details.is_empty()
}

pub fn encode_message<M: Message>(message: &M) -> Result<Bytes> {
    let len = message.encoded_len();
    let mut output = BytesMut::with_capacity(5 + len);
    output.put_u8(0);
    output.put_u32(len as u32);
    message.encode(&mut output)?;
    Ok(output.freeze())
}

pub fn encode_end_stream() -> Bytes {
    encode_end_stream_payload(b"{}")
}

pub fn encode_error_end_stream(error: &ConnectStreamError) -> Result<Bytes> {
    let payload = serde_json::to_vec(&EndStreamResponse {
        error: WireError {
            code: error.code.as_str(),
            message: &error.message,
            details: &error.details,
        },
    })?;
    Ok(encode_end_stream_payload(&payload))
}

fn encode_end_stream_payload(payload: &[u8]) -> Bytes {
    let mut output = BytesMut::with_capacity(5 + payload.len());
    output.put_u8(END_STREAM_FLAG);
    output.put_u32(payload.len() as u32);
    output.extend_from_slice(payload);
    output.freeze()
}

pub fn decode_unary<M: Message + Default>(body: &[u8]) -> Result<M> {
    if body.len() >= 5 {
        let flags = body[0];
        let length = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
        if flags & END_STREAM_FLAG == 0 && length == body.len() - 5 {
            return Ok(M::decode(&body[5..])?);
        }
    }
    Ok(M::decode(body)?)
}

pub fn decode_frames(mut body: &[u8]) -> Result<Vec<(u8, Bytes)>> {
    let mut frames = Vec::new();
    while !body.is_empty() {
        if body.len() < 5 {
            return Err(Error::Protocol("truncated Connect envelope".into()));
        }
        let flags = body[0];
        let length = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
        body = &body[5..];
        if body.len() < length {
            return Err(Error::Protocol("truncated Connect payload".into()));
        }
        frames.push((flags, Bytes::copy_from_slice(&body[..length])));
        body = &body[length..];
    }
    Ok(frames)
}

/// Extract exactly one complete client envelope. Keep the original wire bytes
/// for official forwarding, including compressed payloads and unknown fields.
pub fn take_client_frame(input: &mut BytesMut, limit: usize) -> Result<Option<Bytes>> {
    if input.len() < 5 {
        return Ok(None);
    }
    if input[0] > 1 {
        return Err(Error::Protocol("invalid Connect client flags".into()));
    }
    let length = u32::from_be_bytes(input[1..5].try_into().unwrap()) as usize;
    if length > limit || length > usize::MAX - 5 {
        return Err(Error::Protocol("Connect frame too large".into()));
    }
    if input.len() < 5 + length {
        return Ok(None);
    }
    Ok(Some(input.split_to(5 + length).freeze()))
}

#[test]
fn client_frames_split_coalesced_and_rejected() {
    let mut buf = BytesMut::new();
    for byte in [0, 0, 0, 0, 2, 8] {
        buf.extend_from_slice(&[byte]);
        assert!(take_client_frame(&mut buf, 2).unwrap().is_none());
    }
    buf.extend_from_slice(&[1, 1, 0, 0, 0, 1, 2]);
    assert_eq!(take_client_frame(&mut buf, 2).unwrap().unwrap().len(), 7);
    assert_eq!(
        &take_client_frame(&mut buf, 2).unwrap().unwrap()[..],
        &[1, 0, 0, 0, 1, 2]
    );
    for header in [[2, 0, 0, 0, 0], [0, 0, 0, 0, 3], [128, 0, 0, 0, 0]] {
        assert!(take_client_frame(&mut BytesMut::from(header.as_slice()), 2).is_err());
    }
}
