//! Searching editor text with the user's Windows locale.
use windows_sys::Win32::{
    Foundation::{GetLastError, SetLastError, ERROR_SUCCESS},
    Globalization::{FindNLSString, FIND_FROMSTART, LOCALE_USER_DEFAULT, NORM_IGNORECASE},
};

/// A range in UTF-16 code units, as used by the native edit control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match { pub start: usize, pub end: usize }

/// Return occurrences in document order, including overlaps. Windows NLS can
/// match equivalent strings of different UTF-16 lengths (for example, composed
/// and decomposed accents); the returned range uses the source's actual length.
pub fn matches(text: &str, needle: &str, match_case: bool) -> Result<Vec<Match>, &'static str> {
    let source: Vec<u16> = text.encode_utf16().collect();
    let pattern: Vec<u16> = needle.encode_utf16().collect();
    if pattern.is_empty() || source.is_empty() { return Ok(Vec::new()); }
    let pattern_len = i32::try_from(pattern.len()).map_err(|_| "Search text is too long")?;
    i32::try_from(source.len()).map_err(|_| "Document is too long to search")?;
    let boundary = |index: usize| index == 0 || index == source.len()
        || !(0xdc00..=0xdfff).contains(&source[index]);
    let mut result = Vec::new();
    let mut cursor = 0;
    while cursor < source.len() {
        let mut found_length = 0i32;
        unsafe { SetLastError(ERROR_SUCCESS); }
        let index = unsafe { FindNLSString(LOCALE_USER_DEFAULT, FIND_FROMSTART | if match_case { 0 } else { NORM_IGNORECASE },
            source[cursor..].as_ptr(), (source.len() - cursor) as i32, pattern.as_ptr(), pattern_len, &mut found_length) };
        if index < 0 {
            if unsafe { GetLastError() } != ERROR_SUCCESS { return Err("Windows could not search this text"); }
            break;
        }
        let start = cursor + index as usize;
        let end = start.checked_add(usize::try_from(found_length).map_err(|_| "Windows returned an invalid match")?)
            .ok_or("Windows returned an invalid match")?;
        if end <= start || end > source.len() || !boundary(start) || !boundary(end) {
            return Err("Windows returned an invalid Unicode match");
        }
        result.push(Match { start, end });
        cursor = start + if (0xd800..=0xdbff).contains(&source[start]) { 2 } else { 1 };
    }
    Ok(result)
}

/// Find the next occurrence after or before a selection, with optional wrap.
pub fn next(found: &[Match], selection: (usize, usize), down: bool, wrap: bool) -> Option<Match> {
    if down {
        found.iter().copied().find(|item| item.start >= selection.1)
            .or_else(|| if wrap { found.first().copied() } else { None })
    } else {
        found.iter().rev().copied().find(|item| item.end <= selection.0)
            .or_else(|| if wrap { found.last().copied() } else { None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ntest::timeout(5000)]
    fn unicode_offsets_case_and_overlapping_matches() {
        assert_eq!(matches("🦀 One ONE one", "one", false).unwrap(), vec![
            Match { start: 3, end: 6 }, Match { start: 7, end: 10 }, Match { start: 11, end: 14 }]);
        assert_eq!(matches("aaaa", "aa", true).unwrap(), vec![Match { start: 0, end: 2 }, Match { start: 1, end: 3 }, Match { start: 2, end: 4 }]);
        assert_eq!(matches("абВ АБв", "АБВ", false).unwrap().len(), 2);
        assert_eq!(matches("A\u{30a} Å", "Å", false).unwrap(), vec![Match { start: 0, end: 2 }, Match { start: 3, end: 4 }]);
        assert!(matches("one", "", false).unwrap().is_empty());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn direction_and_wrap_use_selection_endpoints() {
        let found = [Match { start: 0, end: 3 }, Match { start: 6, end: 9 }];
        assert_eq!(next(&found, (0, 3), true, false), Some(found[1]));
        assert_eq!(next(&found, (6, 9), true, false), None);
        assert_eq!(next(&found, (6, 9), true, true), Some(found[0]));
        assert_eq!(next(&found, (0, 3), false, true), Some(found[1]));
    }
}
