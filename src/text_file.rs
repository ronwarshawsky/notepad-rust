use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding { CrLf, Lf, Cr }

/// A Notepad log file has the exact marker on its first logical line.
pub fn is_log_file(text: &str) -> bool {
    text.strip_prefix(".LOG").is_some_and(|rest| rest.is_empty() || rest.starts_with('\r') || rest.starts_with('\n'))
}

/// Append a log entry without converting any existing line endings.
pub fn append_log_timestamp(text: &str, timestamp: &str) -> String {
    let ending = if text.starts_with(".LOG\r\n") { "\r\n" }
        else if text.starts_with(".LOG\n") { "\n" }
        else if text.starts_with(".LOG\r") { "\r" }
        else { "\r\n" };
    let mut result = String::with_capacity(text.len() + timestamp.len() + ending.len() * 2);
    result.push_str(text);
    if !text.ends_with('\r') && !text.ends_with('\n') { result.push_str(ending); }
    result.push_str(timestamp);
    result.push_str(ending);
    result
}

/// Convert line separators without changing any other Unicode characters.
pub fn convert_line_endings(text: &str, ending: LineEnding) -> String {
    let replacement = match ending { LineEnding::CrLf => "\r\n", LineEnding::Lf => "\n", LineEnding::Cr => "\r" };
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') { chars.next(); }
            result.push_str(replacement);
        } else if ch == '\n' {
            result.push_str(replacement);
        } else { result.push(ch); }
    }
    result
}

/// Text encodings that can be decoded without guessing a legacy code page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

/// The text and encoding observed in a file. Line endings are preserved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFile {
    pub text: String,
    pub encoding: Encoding,
}

impl TextFile {
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::decode(&std::fs::read(path)?)
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        if bytes.starts_with(&[0xff, 0xfe, 0x00, 0x00])
            || bytes.starts_with(&[0x00, 0x00, 0xfe, 0xff])
        {
            return Err(invalid("UTF-32 is not supported"));
        }
        let (encoding, payload) = if let Some(data) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
            (Encoding::Utf8Bom, data)
        } else if let Some(data) = bytes.strip_prefix(&[0xff, 0xfe]) {
            (Encoding::Utf16Le, data)
        } else if let Some(data) = bytes.strip_prefix(&[0xfe, 0xff]) {
            (Encoding::Utf16Be, data)
        } else {
            (Encoding::Utf8, bytes)
        };

        Self::decode_payload(payload, encoding)
    }

    /// Resolve encoding explicitly when a BOM is ambiguous.
    pub fn decode_as(bytes: &[u8], encoding: Encoding) -> io::Result<Self> {
        let payload = match encoding {
            Encoding::Utf8 => bytes,
            Encoding::Utf8Bom => bytes.strip_prefix(&[0xef, 0xbb, 0xbf])
                .ok_or_else(|| invalid("missing UTF-8 BOM"))?,
            Encoding::Utf16Le => bytes.strip_prefix(&[0xff, 0xfe])
                .ok_or_else(|| invalid("missing UTF-16LE BOM"))?,
            Encoding::Utf16Be => bytes.strip_prefix(&[0xfe, 0xff])
                .ok_or_else(|| invalid("missing UTF-16BE BOM"))?,
        };
        Self::decode_payload(payload, encoding)
    }

    fn decode_payload(payload: &[u8], encoding: Encoding) -> io::Result<Self> {
        let text = match encoding {
            Encoding::Utf8 | Encoding::Utf8Bom => std::str::from_utf8(payload)
                .map_err(|_| invalid("invalid UTF-8; legacy encoding cannot be inferred"))?
                .to_owned(),
            Encoding::Utf16Le | Encoding::Utf16Be => {
                if payload.len() % 2 != 0 {
                    return Err(invalid("UTF-16 file has a trailing byte"));
                }
                let units: Vec<u16> = payload
                    .chunks_exact(2)
                    .map(|chunk| {
                        let pair = [chunk[0], chunk[1]];
                        if encoding == Encoding::Utf16Le {
                            u16::from_le_bytes(pair)
                        } else {
                            u16::from_be_bytes(pair)
                        }
                    })
                    .collect();
                String::from_utf16(&units).map_err(|_| invalid("invalid UTF-16"))?
            }
        };
        Ok(Self { text, encoding })
    }

    pub fn encode(&self) -> Vec<u8> {
        match self.encoding {
            Encoding::Utf8 => self.text.as_bytes().to_vec(),
            Encoding::Utf8Bom => {
                let mut bytes = Vec::with_capacity(self.text.len() + 3);
                bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
                bytes.extend_from_slice(self.text.as_bytes());
                bytes
            }
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let mut bytes = Vec::with_capacity(self.text.len().saturating_mul(2) + 2);
                bytes.extend_from_slice(if self.encoding == Encoding::Utf16Le {
                    &[0xff, 0xfe]
                } else {
                    &[0xfe, 0xff]
                });
                for unit in self.text.encode_utf16() {
                    bytes.extend_from_slice(&if self.encoding == Encoding::Utf16Le {
                        unit.to_le_bytes()
                    } else {
                        unit.to_be_bytes()
                    });
                }
                bytes
            }
        }
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ntest::timeout(2000)]
    fn round_trips_supported_encodings_without_changing_text() {
        let text = "\r\nfirst 😀\nlast\r";
        for encoding in [Encoding::Utf8, Encoding::Utf8Bom, Encoding::Utf16Le, Encoding::Utf16Be] {
            let original = TextFile { text: text.to_owned(), encoding };
            assert_eq!(TextFile::decode(&original.encode()).unwrap(), original);
        }
    }

    #[test]
    #[ntest::timeout(2000)]
    fn rejects_malformed_or_ambiguous_text_instead_of_replacing_bytes() {
        for bytes in [&b"\xff"[..], &b"\xff\xfea"[..], &b"\xff\xfe\x00\xd8"[..],
            &b"\xff\xfe\x00\x00"[..], &b"\x00\x00\xfe\xff"[..]]
        {
            assert_eq!(TextFile::decode(bytes).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    #[ntest::timeout(2000)]
    fn fixed_encodings_match_known_bytes() {
        let text = "A😀\r\n";
        let fixtures: &[(Encoding, &[u8])] = &[
            (Encoding::Utf8, b"A\xf0\x9f\x98\x80\r\n"),
            (Encoding::Utf8Bom, b"\xef\xbb\xbfA\xf0\x9f\x98\x80\r\n"),
            (Encoding::Utf16Le, b"\xff\xfeA\x00\x3d\xd8\x00\xde\r\x00\n\x00"),
            (Encoding::Utf16Be, b"\xfe\xff\x00A\xd8\x3d\xde\x00\x00\r\x00\n"),
        ];
        for &(encoding, bytes) in fixtures {
            let expected = TextFile { text: text.to_owned(), encoding };
            assert_eq!(TextFile::decode(bytes).unwrap(), expected);
            assert_eq!(expected.encode(), bytes);
        }
    }

    #[test]
    #[ntest::timeout(2000)]
    fn explicit_utf16le_can_resolve_utf32_bom_ambiguity() {
        let bytes = [0xff, 0xfe, 0x00, 0x00, 0x41, 0x00];
        assert!(TextFile::decode(&bytes).is_err());
        let expected = TextFile { text: "\0A".to_owned(), encoding: Encoding::Utf16Le };
        assert_eq!(TextFile::decode_as(&bytes, Encoding::Utf16Le).unwrap(), expected);
        assert_eq!(expected.encode(), bytes);
        assert!(TextFile::decode_as(b"plain", Encoding::Utf16Le).is_err());
    }

    #[test]
    #[ntest::timeout(2000)]
    fn distinguishes_empty_utf8_and_bom_files() {
        assert_eq!(TextFile::decode(b"").unwrap().encoding, Encoding::Utf8);
        assert_eq!(TextFile::decode(b"\xef\xbb\xbf").unwrap().encoding, Encoding::Utf8Bom);
        assert_eq!(TextFile::decode(b"\xff\xfe").unwrap().encoding, Encoding::Utf16Le);
        assert_eq!(TextFile::decode(b"\xfe\xff").unwrap().encoding, Encoding::Utf16Be);
    }
}
