use crate::tab_state::{ParseError, Reader};

/// A Notepad tab companion state. Format codes 12-15 are observed on the
/// installed 11.2609.11.0 release; their individual meanings remain unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionState {
    pub sequence: u64,
    pub format_code: u64,
    pub flags: u8,
    pub primary_bytes: u64,
    pub selection_start: u64,
    pub selection_end: u64,
    pub configuration_flags: [u8; 3],
    pub extra_configuration: Vec<u8>,
}

pub fn parse(bytes: &[u8]) -> Result<CompanionState, ParseError> {
    let mut reader = Reader { bytes, pos: 0 };
    if reader.take(2)? != b"NP" { return Err(ParseError::new("not a Notepad companion state")); }
    let sequence = reader.varint()?;
    let format_code = reader.varint()?;
    if !(10..=15).contains(&format_code) {
        return Err(ParseError::new("unsupported companion state type"));
    }
    let flags = reader.byte()?;
    let primary_bytes = reader.varint()?;
    let selection_start = reader.varint()?;
    let selection_end = reader.varint()?;
    let configuration_flags: [u8; 3] = reader.take(3)?.try_into()
        .map_err(|_| ParseError::new("truncated companion configuration"))?;
    let extra_length = usize::try_from(reader.varint()?)
        .map_err(|_| ParseError::new("companion configuration length overflow"))?;
    let extra_configuration = reader.take(extra_length)?.to_vec();
    reader.checksum(2).map_err(|_| ParseError::new("companion checksum mismatch"))?;
    if reader.pos != bytes.len() {
        return Err(ParseError::new("unexpected trailing companion data"));
    }
    Ok(CompanionState { sequence, format_code, flags, primary_bytes, selection_start,
        selection_end, configuration_flags, extra_configuration })
}

#[cfg(test)]
mod tests {
    use super::*;
    const STATE: &[u8] = &[0x4e,0x50,0x02,0x0e,0x00,0x10,0x00,0x00,0x00,0x00,0x00,0x00,0x48,0x63,0xff,0x17];

    #[test]
    #[ntest::timeout(2000)]
    fn parses_known_companion_and_its_primary_size() {
        let state = parse(STATE).unwrap();
        assert_eq!(state.sequence, 2);
        assert_eq!(state.format_code, 14);
        assert_eq!(state.primary_bytes, 16);
        assert_eq!((state.selection_start, state.selection_end), (0,0));
        assert!(state.extra_configuration.is_empty());
    }

    #[test]
    #[ntest::timeout(2000)]
    fn rejects_truncated_corrupt_and_unrecognized_records() {
        for end in 0..STATE.len() { assert!(parse(&STATE[..end]).is_err()); }
        let mut corrupt = STATE.to_vec();
        corrupt[5] ^= 1;
        assert_eq!(parse(&corrupt).unwrap_err().to_string(), "companion checksum mismatch");
        let mut unknown = STATE.to_vec();
        unknown[3] = 16;
        assert_eq!(parse(&unknown).unwrap_err().to_string(), "unsupported companion state type");
        let mut extra = STATE.to_vec();
        extra.push(0);
        assert_eq!(parse(&extra).unwrap_err().to_string(), "unexpected trailing companion data");
    }
}