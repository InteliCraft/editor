//! Base-protocol framing: `Content-Length` headers around JSON bodies.
//!
//! <https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#baseProtocol>

use std::fmt;

/// Refuse frames larger than this, so a corrupt header cannot exhaust memory.
pub const MAX_FRAME_LEN: usize = 256 * 1024 * 1024;
/// Refuse header blocks larger than this.
const MAX_HEADER_LEN: usize = 8 * 1024;

/// A violation of the framing protocol. The stream cannot be resynchronised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FramingError {
    MissingContentLength,
    InvalidHeader(String),
    TooLarge(usize),
}

impl fmt::Display for FramingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingContentLength => f.write_str("frame header has no Content-Length"),
            Self::InvalidHeader(header) => write!(f, "invalid frame header: {header:?}"),
            Self::TooLarge(len) => write!(f, "frame of {len} bytes exceeds the limit"),
        }
    }
}

impl std::error::Error for FramingError {}

/// Wrap a JSON body in a frame.
pub fn encode_frame(body: &[u8]) -> Vec<u8> {
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut frame = Vec::with_capacity(header.len() + body.len());
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(body);
    frame
}

/// Incremental frame decoder. Feed it bytes as they arrive, in chunks of any
/// size, and take complete bodies out.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buffer: Vec<u8>,
    /// Body length of the frame whose header has been consumed.
    pending_body: Option<usize>,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append bytes read from the stream.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// Bytes received but not yet returned as part of a frame.
    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    /// The next complete body, if one has fully arrived.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FramingError> {
        let body_len = match self.pending_body {
            Some(len) => len,
            None => {
                let Some(header_end) = find(&self.buffer, b"\r\n\r\n") else {
                    if self.buffer.len() > MAX_HEADER_LEN {
                        return Err(FramingError::InvalidHeader(
                            String::from_utf8_lossy(&self.buffer[..64]).into_owned(),
                        ));
                    }
                    return Ok(None);
                };
                let len = parse_headers(&self.buffer[..header_end])?;
                self.buffer.drain(..header_end + 4);
                self.pending_body = Some(len);
                len
            }
        };
        if self.buffer.len() < body_len {
            return Ok(None);
        }
        self.pending_body = None;
        let rest = self.buffer.split_off(body_len);
        Ok(Some(std::mem::replace(&mut self.buffer, rest)))
    }
}

fn parse_headers(block: &[u8]) -> Result<usize, FramingError> {
    let text = std::str::from_utf8(block)
        .map_err(|_| FramingError::InvalidHeader(String::from_utf8_lossy(block).into_owned()))?;
    let mut length = None;
    for line in text.split("\r\n") {
        // Tolerate stray blank lines some servers emit between frames.
        if line.is_empty() {
            continue;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| FramingError::InvalidHeader(line.to_owned()))?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            let len: usize = value
                .trim()
                .parse()
                .map_err(|_| FramingError::InvalidHeader(line.to_owned()))?;
            if len > MAX_FRAME_LEN {
                return Err(FramingError::TooLarge(len));
            }
            length = Some(len);
        }
    }
    length.ok_or(FramingError::MissingContentLength)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(decoder: &mut FrameDecoder) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(frame) = decoder.next_frame().unwrap() {
            out.push(String::from_utf8(frame).unwrap());
        }
        out
    }

    #[test]
    fn round_trips_unicode_with_byte_lengths() {
        let body = r#"{"text":"héllo 🦀 世界"}"#;
        let frame = encode_frame(body.as_bytes());
        assert!(frame.starts_with(format!("Content-Length: {}\r\n", body.len()).as_bytes()));
        let mut decoder = FrameDecoder::new();
        decoder.push(&frame);
        assert_eq!(decode_all(&mut decoder), [body]);
        assert_eq!(decoder.buffered_len(), 0);
    }

    #[test]
    fn handles_byte_by_byte_and_split_multibyte_chars() {
        let bodies = [r#"{"a":"🦀"}"#, r#"{"b":"ü"}"#];
        let stream: Vec<u8> = bodies
            .iter()
            .flat_map(|body| encode_frame(body.as_bytes()))
            .collect();
        let mut decoder = FrameDecoder::new();
        let mut out = Vec::new();
        for byte in stream {
            decoder.push(&[byte]);
            out.extend(decode_all(&mut decoder));
        }
        assert_eq!(out, bodies);
    }

    #[test]
    fn handles_merged_frames_and_extra_headers() {
        let mut stream = b"content-length: 2\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}"
            .to_vec();
        stream.extend(encode_frame(b"[1]"));
        stream.extend(b"Content-Length: 4\r\n\r\nnu"); // partial third frame
        let mut decoder = FrameDecoder::new();
        decoder.push(&stream);
        assert_eq!(decode_all(&mut decoder), ["{}", "[1]"]);
        decoder.push(b"ll");
        assert_eq!(decode_all(&mut decoder), ["null"]);
    }

    #[test]
    fn rejects_bad_headers() {
        let mut decoder = FrameDecoder::new();
        decoder.push(b"Content-Type: x\r\n\r\n{}");
        assert_eq!(
            decoder.next_frame(),
            Err(FramingError::MissingContentLength)
        );

        let mut decoder = FrameDecoder::new();
        decoder.push(b"Content-Length: nope\r\n\r\n");
        assert!(matches!(
            decoder.next_frame(),
            Err(FramingError::InvalidHeader(_))
        ));

        let mut decoder = FrameDecoder::new();
        decoder.push(format!("Content-Length: {}\r\n\r\n", MAX_FRAME_LEN + 1).as_bytes());
        assert!(matches!(
            decoder.next_frame(),
            Err(FramingError::TooLarge(_))
        ));

        let mut decoder = FrameDecoder::new();
        decoder.push(&[b'x'; MAX_HEADER_LEN + 1]);
        assert!(decoder.next_frame().is_err());
    }
}
