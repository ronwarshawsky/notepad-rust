use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabState {
    pub source_path: Option<String>,
    pub source_metadata: Option<SourceMetadata>,
    pub content: String,
    pub unsaved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMetadata {
    pub size: u64,
    pub encoding: u8,
    pub line_ending: u8,
    pub modified_filetime: u64,
    pub sha256: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(&'static str);

impl ParseError {
    pub(crate) fn new(message: &'static str) -> Self {
        Self(message)
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ParseError {}

pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8], ParseError> {
        let end = self
            .pos
            .checked_add(count)
            .ok_or(ParseError("record length overflow"))?;
        let result = self
            .bytes
            .get(self.pos..end)
            .ok_or(ParseError("truncated record"))?;
        self.pos = end;
        Ok(result)
    }

    pub(crate) fn byte(&mut self) -> Result<u8, ParseError> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn varint(&mut self) -> Result<u64, ParseError> {
        let mut value = 0u64;
        for shift in (0..=63).step_by(7) {
            let byte = self.byte()?;
            let part = u64::from(byte & 0x7f);
            if shift == 63 && part > 1 {
                return Err(ParseError("varint overflow"));
            }
            value |= part << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(ParseError("varint overflow"))
    }

    fn units(&mut self) -> Result<Vec<u16>, ParseError> {
        let units =
            usize::try_from(self.varint()?).map_err(|_| ParseError("string length overflow"))?;
        let bytes = self.take(
            units
                .checked_mul(2)
                .ok_or(ParseError("string length overflow"))?,
        )?;
        Ok(bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect())
    }

    fn string(&mut self) -> Result<String, ParseError> {
        String::from_utf16(&self.units()?).map_err(|_| ParseError("invalid UTF-16"))
    }

    pub(crate) fn checksum(&mut self, start: usize) -> Result<(), ParseError> {
        let end = self.pos;
        let stored = self.take(4)?;
        let expected = u32::from_be_bytes([stored[0], stored[1], stored[2], stored[3]]);
        if crc32(&self.bytes[start..end]) != expected {
            return Err(ParseError("TabState checksum mismatch"));
        }
        Ok(())
    }

    fn config(&mut self) -> Result<(), ParseError> {
        self.take(3)?;
        let len = usize::try_from(self.varint()?)
            .map_err(|_| ParseError("configuration length overflow"))?;
        self.take(len)?;
        Ok(())
    }
}

pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// Parses the observed Windows Notepad TabState record layouts, including edit chunks.
pub fn parse(bytes: &[u8]) -> Result<TabState, ParseError> {
    let mut r = Reader { bytes, pos: 0 };
    if r.take(2)? != b"NP" {
        return Err(ParseError("not a Notepad TabState record"));
    }
    r.varint()?;
    let (source_path, source_metadata) = match r.varint()? {
        0 => {
            r.byte()?;
            (None, None)
        }
        1 => {
            let path = r.string()?;
            let size = r.varint()?;
            let encoding = r.byte()?;
            let line_ending = r.byte()?;
            let modified_filetime = r.varint()?;
            let mut sha256 = [0; 32];
            sha256.copy_from_slice(r.take(32)?);
            r.take(2)?;
            (
                Some(path),
                Some(SourceMetadata {
                    size,
                    encoding,
                    line_ending,
                    modified_filetime,
                    sha256,
                }),
            )
        }
        _ => return Err(ParseError("unsupported TabState record type")),
    };
    r.varint()?;
    r.varint()?;
    r.config()?;
    let mut content = r.units()?;
    let mut unsaved = r.byte()? != 0;
    r.checksum(3)
        .map_err(|_| ParseError("base checksum mismatch"))?;
    if r.pos < bytes.len() && content.is_empty() {
        if let (Some(path), Some(metadata)) = (&source_path, &source_metadata) {
            content = crate::source_file::read_verified(path, metadata)?;
        }
    }
    while r.pos < bytes.len() {
        let start = r.pos;
        let position =
            usize::try_from(r.varint()?).map_err(|_| ParseError("edit position overflow"))?;
        let deleted =
            usize::try_from(r.varint()?).map_err(|_| ParseError("edit length overflow"))?;
        let added = r.units()?;
        r.checksum(start)
            .map_err(|_| ParseError("edit checksum mismatch"))?;
        let end = position
            .checked_add(deleted)
            .ok_or(ParseError("edit range overflow"))?;
        if end > content.len() {
            return Err(ParseError("edit range outside cached text"));
        }
        content.splice(position..end, added);
        unsaved = true;
    }
    let content = String::from_utf16(&content).map_err(|_| ParseError("invalid UTF-16"))?;
    Ok(TabState {
        source_path,
        source_metadata,
        content,
        unsaved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_varint(mut value: u64, out: &mut Vec<u8>) {
        while value >= 0x80 {
            out.push((value as u8) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }

    fn saved_file_record(
        path: &str,
        original: &[u8],
        encoding: u8,
        position: u8,
        added: &str,
    ) -> Vec<u8> {
        let mut bytes = b"NP\0\x01".to_vec();
        let path_units: Vec<_> = path.encode_utf16().collect();
        write_varint(path_units.len() as u64, &mut bytes);
        for unit in path_units {
            bytes.extend(unit.to_le_bytes());
        }
        write_varint(original.len() as u64, &mut bytes);
        bytes.extend([encoding, 1, 0]);
        bytes.extend(crate::source_file::sha256(original).unwrap());
        bytes.extend([0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend(crc32(&bytes[3..]).to_be_bytes());
        let start = bytes.len();
        bytes.extend([position, 0]);
        let units: Vec<_> = added.encode_utf16().collect();
        write_varint(units.len() as u64, &mut bytes);
        for unit in units {
            bytes.extend(unit.to_le_bytes());
        }
        bytes.extend(crc32(&bytes[start..]).to_be_bytes());
        bytes
    }

    fn record(text: &str) -> Vec<u8> {
        let mut result = b"NP\0\0\x01\0\0\x01\0\0\0".to_vec();
        let utf16: Vec<_> = text.encode_utf16().collect();
        assert!(utf16.len() < 128);
        result.push(utf16.len() as u8);
        for unit in utf16 {
            result.extend(unit.to_le_bytes());
        }
        result.push(1);
        result.extend(crc32(&result[3..]).to_be_bytes());
        result
    }

    #[test]
    #[ntest::timeout(2000)]
    fn parses_and_preserves_unicode_and_whitespace() {
        let parsed = parse(&record("\r\nhello 😀\n")).unwrap();
        assert_eq!(parsed.content, "\r\nhello 😀\n");
        assert!(parsed.unsaved);
    }

    #[test]
    #[ntest::timeout(2000)]
    fn applies_insert_delete_and_replacement_in_utf16_units() {
        let mut bytes = record("a😀z");
        let start = bytes.len();
        bytes.extend([1, 2, 1, b'X', 0]);
        bytes.extend(crc32(&bytes[start..]).to_be_bytes());
        assert_eq!(parse(&bytes).unwrap().content, "aXz");
    }

    #[test]
    #[ntest::timeout(2000)]
    fn refuses_corrupt_or_truncated_records() {
        let original = record("test");
        for n in 0..original.len() {
            assert!(parse(&original[..n]).is_err());
        }
        let mut corrupt = original;
        corrupt[12] ^= 1;
        assert!(parse(&corrupt).is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn reconstructs_saved_file_edits_only_from_the_verified_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved.txt");
        let original = "before 😀\r\nafter".as_bytes();
        std::fs::write(&path, original).unwrap();
        let path_text = path.to_str().unwrap();
        let bytes = saved_file_record(path_text, original, 5, 0, "START ");
        let state = parse(&bytes).unwrap();
        assert_eq!(state.content, "START before 😀\r\nafter");
        assert_eq!(
            state.source_metadata.as_ref().unwrap().size,
            original.len() as u64
        );
        std::fs::write(&path, b"changed").unwrap();
        assert!(parse(&bytes).unwrap_err().to_string().contains("differs"));
        std::fs::remove_file(&path).unwrap();
        assert!(
            parse(&bytes)
                .unwrap_err()
                .to_string()
                .contains("unavailable")
        );
    }

    #[test]
    #[ntest::timeout(5000)]
    fn reconstructs_utf16_original_without_exposing_its_byte_order_mark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved.txt");
        let mut original = vec![0xff, 0xfe];
        for unit in "a😀b".encode_utf16() {
            original.extend(unit.to_le_bytes());
        }
        std::fs::write(&path, &original).unwrap();
        let bytes = saved_file_record(path.to_str().unwrap(), &original, 2, 3, "!");
        assert_eq!(parse(&bytes).unwrap().content, "a😀!b");
    }

    #[test]
    #[ntest::timeout(5000)]
    fn rejects_ambiguous_ansi_source_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved.txt");
        let original = b"caf\xe9";
        std::fs::write(&path, original).unwrap();
        let bytes = saved_file_record(path.to_str().unwrap(), original, 1, 0, "!");
        assert!(parse(&bytes).unwrap_err().to_string().contains("code page"));
    }

}
