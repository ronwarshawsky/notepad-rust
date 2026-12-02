use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowState {
    pub sequence: u64,
    /// Tab identifiers in the order stored by Notepad (Windows GUID byte order).
    pub tab_ids: Vec<[u8; 16]>,
    pub active_tab: u64,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub width: u32,
    pub height: u32,
    /// Notepad may retain unused trailing bytes after the checked record.
    pub trailing_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowStateError(&'static str);
impl fmt::Display for WindowStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.0) }
}
impl std::error::Error for WindowStateError {}

struct Cursor<'a> { data: &'a [u8], pos: usize }
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WindowStateError> {
        let end = self.pos.checked_add(n).ok_or(WindowStateError("length overflow"))?;
        let bytes = self.data.get(self.pos..end).ok_or(WindowStateError("truncated window state"))?;
        self.pos = end;
        Ok(bytes)
    }
    fn varint(&mut self) -> Result<u64, WindowStateError> {
        let mut result = 0u64;
        for shift in (0..=63).step_by(7) {
            let byte = self.take(1)?[0];
            let part = u64::from(byte & 0x7f);
            if shift == 63 && part > 1 { return Err(WindowStateError("varint overflow")); }
            result |= part << shift;
            if byte & 0x80 == 0 { return Ok(result); }
        }
        Err(WindowStateError("varint overflow"))
    }
    fn u32_le(&mut self) -> Result<u32, WindowStateError> {
        let bytes: [u8; 4] = self.take(4)?.try_into().map_err(|_| WindowStateError("truncated window state"))?;
        Ok(u32::from_le_bytes(bytes))
    }
}

/// Parses the observed Notepad WindowState layout and verifies its CRC.
/// Unknown layouts and malformed records are rejected; trailing slack is retained only as a length.
pub fn parse(bytes: &[u8]) -> Result<WindowState, WindowStateError> {
    let mut reader = Cursor { data: bytes, pos: 0 };
    if reader.take(2)? != b"NP" { return Err(WindowStateError("not a Notepad window state")); }
    let sequence = reader.varint()?;
    let payload_length = usize::try_from(reader.varint()?).map_err(|_| WindowStateError("length overflow"))?;
    let payload_start = reader.pos;
    if reader.take(1)?[0] != 0 { return Err(WindowStateError("unsupported window state header")); }
    let count = usize::try_from(reader.varint()?).map_err(|_| WindowStateError("tab count overflow"))?;
    let tab_bytes = reader.take(count.checked_mul(16).ok_or(WindowStateError("tab count overflow"))?)?;
    let tab_ids = tab_bytes.chunks_exact(16).map(|chunk| {
        let mut id = [0u8; 16];
        id.copy_from_slice(chunk);
        id
    }).collect::<Vec<_>>();
    let active_tab = reader.varint()?;
    if (count == 0 && active_tab != 0) || (count > 0 && active_tab >= count as u64) {
        return Err(WindowStateError("active tab outside tab list"));
    }
    let left = reader.u32_le()? as i32;
    let top = reader.u32_le()? as i32;
    let right = reader.u32_le()? as i32;
    let bottom = reader.u32_le()? as i32;
    let width = reader.u32_le()?;
    let height = reader.u32_le()?;
    if reader.take(1)?[0] != 0 { return Err(WindowStateError("unsupported window state trailer")); }
    let checksum_offset = reader.pos;
    if checksum_offset.checked_sub(payload_start) != Some(payload_length) {
        return Err(WindowStateError("window state length mismatch"));
    }
    let stored: [u8; 4] = reader.take(4)?.try_into().map_err(|_| WindowStateError("truncated window state"))?;
    if u32::from_be_bytes(stored) != crate::tab_state::crc32(&bytes[2..checksum_offset]) {
        return Err(WindowStateError("window state checksum mismatch"));
    }
    Ok(WindowState { sequence, tab_ids, active_tab, left, top, right, bottom, width, height,
        trailing_bytes: bytes.len() - reader.pos })
}

/// Formats the first three GUID fields using Windows GUID little-endian byte order.
pub fn format_tab_id(id: &[u8; 16]) -> String {
    let first = u32::from_le_bytes([id[0], id[1], id[2], id[3]]);
    let second = u16::from_le_bytes([id[4], id[5]]);
    let third = u16::from_le_bytes([id[6], id[7]]);
    format!("{first:08x}-{second:04x}-{third:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        id[8], id[9], id[10], id[11], id[12], id[13], id[14], id[15])
}

#[cfg(test)]
mod tests {
    use super::*;
    const RECORD: &[u8] = &[
        0x4e,0x50,0x03,0x2c,0x00,0x01,0x00,0x01,0x02,0x03,0x04,0x05,0x06,0x07,0x08,0x09,
        0x0a,0x0b,0x0c,0x0d,0x0e,0x0f,0x00,0x64,0x00,0x00,0x00,0x64,0x00,0x00,0x00,0x64,
        0x00,0x00,0x00,0x64,0x00,0x00,0x00,0x64,0x00,0x00,0x00,0x64,0x00,0x00,0x00,0x00,
        0xfa,0x2e,0x16,0x89,
    ];
    #[test]
    #[ntest::timeout(2000)]
    fn reads_known_window_record_and_guid_byte_order() {
        let state = parse(RECORD).unwrap();
        assert_eq!(state.sequence, 3);
        assert_eq!(state.active_tab, 0);
        assert_eq!(state.tab_ids.len(), 1);
        assert_eq!(format_tab_id(&state.tab_ids[0]), "03020100-0504-0706-0809-0a0b0c0d0e0f");
        assert_eq!((state.left, state.top, state.width, state.height), (100,100,100,100));
    }
    #[test]
    #[ntest::timeout(2000)]
    fn rejects_corruption_and_truncation_but_tolerates_slack() {
        for end in 0..RECORD.len() { assert!(parse(&RECORD[..end]).is_err()); }
        let mut corrupt = RECORD.to_vec();
        corrupt[12] ^= 1;
        assert_eq!(parse(&corrupt).unwrap_err().to_string(), "window state checksum mismatch");
        let mut slack = RECORD.to_vec();
        slack.extend_from_slice(&[1,2,3]);
        assert_eq!(parse(&slack).unwrap().trailing_bytes, 3);
    }
}