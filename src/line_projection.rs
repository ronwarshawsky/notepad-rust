//! Exact UTF-16 position mapping for a newline-normalized editing projection.
//!
//! An editing surface can represent every line break as LF while the source
//! retains CRLF, LF and CR. The caller must supply the same tab identity and
//! source revision when mapping an edit back to the source.

#[derive(Debug, PartialEq, Eq)]
pub struct LineProjection {
    tab_id: String,
    revision: u64,
    normalized: String,
    crlf_boundaries: Vec<u32>,
    newline_kinds: Vec<u8>,
    surrogate_interiors: Vec<u32>,
    display_len: u32,
}

impl LineProjection {
    pub fn new(source: &str, tab_id: &str, revision: u64) -> Result<Self, &'static str> {
        if tab_id.is_empty() { return Err("The tab identity is required."); }
        let mut normalized = String::with_capacity(source.len());
        let mut crlf_boundaries = Vec::new();
        let mut newline_kinds = Vec::new();
        let mut surrogate_interiors = Vec::new();
        let mut display_len = 0u32;
        let mut source_len = 0u32;
        let mut chars = source.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\r' {
                normalized.push('\n');
                display_len = display_len.checked_add(1).ok_or("Document is too large for the editor.")?;
                source_len = source_len.checked_add(1).ok_or("Document is too large for the editor.")?;
                if chars.peek() == Some(&'\n') {
                    chars.next();
                    source_len = source_len.checked_add(1).ok_or("Document is too large for the editor.")?;
                    crlf_boundaries.push(display_len);
                    newline_kinds.push(2);
                } else { newline_kinds.push(1); }
            } else {
                normalized.push(ch);
                if ch == '\n' { newline_kinds.push(0); }
                let units = ch.len_utf16() as u32;
                if units == 2 {
                    surrogate_interiors.push(display_len.checked_add(1).ok_or("Document is too large for the editor.")?);
                }
                display_len = display_len.checked_add(units).ok_or("Document is too large for the editor.")?;
                source_len = source_len.checked_add(units).ok_or("Document is too large for the editor.")?;
            }
        }
        Ok(Self { tab_id: tab_id.to_owned(), revision, normalized, crlf_boundaries, newline_kinds, surrogate_interiors, display_len })
    }

    pub fn text(&self) -> &str { &self.normalized }

    /// Map an exact projected UTF-16 selection to source UTF-16 offsets.
    /// Reject stale revisions and offsets that split a surrogate pair.
    pub fn source_range(&self, tab_id: &str, revision: u64, range: (u32, u32)) -> Result<(u32, u32), &'static str> {
        if tab_id != self.tab_id || revision != self.revision { return Err("The tab or document changed after this view was created."); }
        if range.0 > range.1 || range.1 > self.display_len { return Err("The projected selection is invalid."); }
        let map = |offset: u32| -> Result<u32, &'static str> {
            if self.surrogate_interiors.binary_search(&offset).is_ok() { return Err("The projected selection splits a Unicode character."); }
            let extra = u32::try_from(self.crlf_boundaries.partition_point(|boundary| *boundary <= offset))
                .map_err(|_| "Document is too large for the editor.")?;
            offset.checked_add(extra).ok_or("Document is too large for the editor.")
        };
        Ok((map(range.0)?, map(range.1)?))
    }

    /// Apply non-overlapping edits against one projected revision. Replacement
    /// text is exact source text; its line endings are chosen by the caller.
    /// Unchanged source slices are retained byte-for-byte.
    pub fn apply(&self, source: &str, tab_id: &str, revision: u64, edits: &[ProjectedEdit]) -> Result<String, &'static str> {
        if tab_id != self.tab_id || revision != self.revision || Self::new(source, tab_id, revision)? != *self {
            return Err("The tab or document changed after this view was created.");
        }
        let mut mapped = Vec::with_capacity(edits.len());
        let mut source_offsets = Vec::with_capacity(edits.len() * 2);
        let mut display_offsets = Vec::with_capacity(edits.len() * 2);
        let mut previous_end = 0u32;
        let mut previous_start = None;
        for edit in edits {
            if edit.range.0 < previous_end || previous_start == Some(edit.range.0) {
                return Err("Projected edits overlap or are not ordered.");
            }
            let source_range = self.source_range(tab_id, revision, edit.range)?;
            source_offsets.extend([source_range.0, source_range.1]);
            display_offsets.extend([edit.range.0, edit.range.1]);
            mapped.push(edit);
            previous_start = Some(edit.range.0);
            previous_end = edit.range.1;
        }
        let source_bytes = ordered_utf16_bytes(source, &source_offsets).ok_or("The source selection is invalid.")?;
        let display_bytes = ordered_utf16_bytes(&self.normalized, &display_offsets).ok_or("The projected selection is invalid.")?;
        let mut result = String::with_capacity(source.len());
        let mut expected = String::with_capacity(self.normalized.len());
        let (mut source_cursor, mut display_cursor) = (0usize, 0usize);
        for (index, edit) in mapped.into_iter().enumerate() {
            let (source_start, source_end) = (source_bytes[index * 2], source_bytes[index * 2 + 1]);
            let (display_start, display_end) = (display_bytes[index * 2], display_bytes[index * 2 + 1]);
            result.push_str(&source[source_cursor..source_start]);
            result.push_str(&edit.replacement);
            expected.push_str(&self.normalized[display_cursor..display_start]);
            expected.push_str(Self::new(&edit.replacement, tab_id, revision)?.text());
            source_cursor = source_end;
            display_cursor = display_end;
        }
        result.push_str(&source[source_cursor..]);
        expected.push_str(&self.normalized[display_cursor..]);
        if Self::new(&result, tab_id, revision)?.text() != expected {
            return Err("The edit would merge neighboring line endings; edit in source mode instead.");
        }
        Ok(result)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ProjectedEdit {
    pub range: (u32, u32),
    pub replacement: String,
}

fn ordered_utf16_bytes(text: &str, offsets: &[u32]) -> Option<Vec<usize>> {
    let (mut units, mut byte) = (0u32, 0usize);
    let mut result = Vec::with_capacity(offsets.len());
    for &offset in offsets {
        if offset < units { return None; }
        while units < offset {
            let ch = text.get(byte..)?.chars().next()?;
            units = units.checked_add(ch.len_utf16() as u32)?;
            byte += ch.len_utf8();
        }
        if units != offset { return None; }
        result.push(byte);
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ntest::timeout(5000)]
    fn maps_adjacent_different_line_endings_without_guessing() {
        let view = LineProjection::new("a\r\n\nb\r😀", "tab", 7).unwrap();
        assert_eq!(view.text(), "a\n\nb\n😀");
        assert_eq!(view.source_range("tab", 7, (1, 2)).unwrap(), (1, 3));
        assert_eq!(view.source_range("tab", 7, (2, 3)).unwrap(), (3, 4));
        assert_eq!(view.source_range("tab", 7, (4, 5)).unwrap(), (5, 6));
        assert_eq!(view.source_range("tab", 7, (5, 7)).unwrap(), (6, 8));
        assert!(view.source_range("tab", 7, (5, 6)).is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn rejects_stale_or_invalid_boundaries() {
        let view = LineProjection::new("😀\r\nx\n", "tab", 42).unwrap();
        assert_eq!(view.source_range("tab", 42, (0, 5)).unwrap(), (0, 6));
        assert_eq!(view.source_range("tab", 42, (2, 3)).unwrap(), (2, 4));
        assert!(view.source_range("other", 42, (0, 0)).is_err());
        assert!(view.source_range("tab", 41, (0, 0)).is_err());
        assert!(view.source_range("tab", 42, (1, 2)).is_err());
        assert!(view.source_range("tab", 42, (4, 3)).is_err());
        assert!(view.source_range("tab", 42, (0, 6)).is_err());
        assert!(LineProjection::new("x", "", 42).is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn maps_all_boundaries_across_mixed_unicode_and_line_endings() {
        let segments: [(&str, &str, &[Option<u32>]); 5] = [
            ("a", "a", &[Some(0), Some(1)]),
            ("😀", "😀", &[Some(0), None, Some(2)]),
            ("\r\n", "\n", &[Some(0), Some(2)]),
            ("\n", "\n", &[Some(0), Some(1)]),
            ("\r", "\n", &[Some(0), Some(1)]),
        ];
        for combination in 0..625usize {
            let mut source = String::new();
            let mut expected_text = String::new();
            let mut boundaries = vec![Some(0u32)];
            let mut source_offset = 0u32;
            let mut choice = combination;
            let mut previous_cr = false;
            let mut joined_crlf = false;
            for _ in 0..4 {
                let (raw, shown, positions) = segments[choice % segments.len()];
                choice /= segments.len();
                if previous_cr && raw.starts_with('\n') { joined_crlf = true; }
                previous_cr = raw.ends_with('\r');
                source.push_str(raw);
                expected_text.push_str(shown);
                boundaries.extend(positions.iter().skip(1).map(|offset| offset.map(|offset| source_offset + offset)));
                source_offset += raw.encode_utf16().count() as u32;
            }
            if joined_crlf { continue; }
            let view = LineProjection::new(&source, "tab", 1).unwrap();
            assert_eq!(view.text(), expected_text);
            for (index, expected) in boundaries.iter().enumerate() {
                match expected {
                    Some(offset) => assert_eq!(view.source_range("tab", 1, (index as u32, index as u32)).unwrap(), (*offset, *offset)),
                    None => assert!(view.source_range("tab", 1, (index as u32, index as u32)).is_err()),
                }
            }
        }
    }

    #[test]
    #[ntest::timeout(5000)]
    fn applies_exact_edits_without_normalizing_neighboring_endings() {
        let source = "a\r\n\nb\r😀";
        let view = LineProjection::new(source, "tab", 7).unwrap();
        let edit = |range, replacement: &str| ProjectedEdit { range, replacement: replacement.into() };
        assert_eq!(view.apply(source, "tab", 7, &[edit((1, 2), "")]).unwrap(), "a\nb\r😀");
        assert_eq!(view.apply(source, "tab", 7, &[edit((2, 3), "")]).unwrap(), "a\r\nb\r😀");
        assert_eq!(view.apply(source, "tab", 7, &[edit((0, 1), "A"), edit((5, 7), "X\r\nY")]).unwrap(), "A\r\n\nb\rX\r\nY");
        assert!(view.apply("a\n\nb\r😀", "tab", 7, &[edit((0, 1), "x")]).is_err());
        assert!(view.apply(source, "other", 7, &[edit((0, 1), "x")]).is_err());
        assert!(view.apply(source, "tab", 8, &[edit((0, 1), "x")]).is_err());
        assert!(view.apply(source, "tab", 7, &[edit((5, 6), "x")]).is_err());
        assert!(view.apply(source, "tab", 7, &[edit((1, 3), "x"), edit((2, 3), "y")]).is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn rejects_edits_that_would_merge_line_endings() {
        let source = "a\rX\nb";
        let view = LineProjection::new(source, "tab", 2).unwrap();
        let edit = ProjectedEdit { range: (2, 3), replacement: String::new() };
        assert!(view.apply(source, "tab", 2, &[edit]).is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn applies_many_ordered_edits_to_large_source() {
        let source = "a".repeat(1_000_000);
        let view = LineProjection::new(&source, "tab", 3).unwrap();
        let edits: Vec<_> = (0..10_000u32).map(|index| ProjectedEdit {
            range: (index * 100, index * 100), replacement: "Z".into(),
        }).collect();
        let result = view.apply(&source, "tab", 3, &edits).unwrap();
        assert_eq!(result.len(), 1_010_000);
        assert_eq!(result.bytes().filter(|byte| *byte == b'Z').count(), 10_000);
    }
}
