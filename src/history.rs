//! Per-tab undo history. Records only the replaced spans, not document copies.

#[derive(Clone, Debug, PartialEq, Eq)]
struct Delta {
    start: u32,
    removed: String,
    inserted: String,
    before_selection: (u32, u32),
    after_selection: (u32, u32),
}

#[derive(Default)]
pub struct History { undo: Vec<Delta>, redo: Vec<Delta> }

pub struct Plan {
    pub start: u32,
    pub end: u32,
    pub replacement: String,
    pub text: String,
    pub selection: (u32, u32),
}

// Compare long equal spans in blocks while keeping the returned offsets on UTF-8
// boundaries. Edits near either end of a large document are common.
fn changed_range(before: &str, after: &str) -> (usize, usize, usize) {
    const BLOCK: usize = 4096;
    let a = before.as_bytes();
    let b = after.as_bytes();
    let limit = a.len().min(b.len());
    let mut prefix = 0;
    while prefix + BLOCK <= limit && a[prefix..prefix + BLOCK] == b[prefix..prefix + BLOCK] {
        prefix += BLOCK;
    }
    while prefix < limit && a[prefix] == b[prefix] { prefix += 1; }
    while !before.is_char_boundary(prefix) || !after.is_char_boundary(prefix) { prefix -= 1; }

    let available = (a.len() - prefix).min(b.len() - prefix);
    let mut suffix = 0;
    while suffix + BLOCK <= available
        && a[a.len() - suffix - BLOCK..a.len() - suffix] == b[b.len() - suffix - BLOCK..b.len() - suffix]
    {
        suffix += BLOCK;
    }
    while suffix < available && a[a.len() - suffix - 1] == b[b.len() - suffix - 1] { suffix += 1; }
    let mut old_end = a.len() - suffix;
    let mut new_end = b.len() - suffix;
    while !before.is_char_boundary(old_end) || !after.is_char_boundary(new_end) {
        old_end += 1;
        new_end += 1;
    }
    (prefix, old_end, new_end)
}

impl History {
    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }

    pub fn update_after_selection(&mut self, selection: (u32, u32)) {
        if let Some(delta) = self.undo.last_mut() { delta.after_selection = selection; }
    }

    pub fn record(&mut self, before: &str, after: &str, before_selection: (u32, u32), after_selection: (u32, u32)) -> Result<(), &'static str> {
        if before == after { return Ok(()); }
        let (prefix, old_end, new_end) = changed_range(before, after);
        let unchanged = &before[..prefix];
        let start = u32::try_from(if unchanged.is_ascii() { unchanged.len() } else { unchanged.encode_utf16().count() }).map_err(|_| "Document is too large for undo")?;
        self.undo.push(Delta { start, removed: before[prefix..old_end].to_owned(), inserted: after[prefix..new_end].to_owned(), before_selection, after_selection });
        self.redo.clear();
        Ok(())
    }

    pub fn plan(&self, text: &str, redo: bool) -> Result<Option<Plan>, &'static str> {
        let Some(delta) = (if redo { self.redo.last() } else { self.undo.last() }) else { return Ok(None); };
        let (expected, replacement, selection) = if redo {
            (&delta.removed, &delta.inserted, delta.after_selection)
        } else { (&delta.inserted, &delta.removed, delta.before_selection) };
        let source: Vec<u16> = text.encode_utf16().collect();
        let expected_units: Vec<u16> = expected.encode_utf16().collect();
        let start = delta.start as usize;
        let end = start.checked_add(expected_units.len()).ok_or("Invalid undo range")?;
        if source.get(start..end) != Some(expected_units.as_slice()) { return Err("Undo history does not match the current text"); }
        let mut result = Vec::with_capacity(source.len() - expected_units.len() + replacement.encode_utf16().count());
        result.extend_from_slice(&source[..start]);
        result.extend(replacement.encode_utf16());
        result.extend_from_slice(&source[end..]);
        let text = String::from_utf16(&result).map_err(|_| "Undo would create invalid Unicode")?;
        let end = u32::try_from(end).map_err(|_| "Invalid undo range")?;
        Ok(Some(Plan { start: delta.start, end, replacement: replacement.clone(), text, selection }))
    }

    pub fn commit(&mut self, redo: bool) -> Result<(), &'static str> {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        to.push(from.pop().ok_or("Undo history changed during the operation")?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ntest::timeout(5000)]
    fn multiple_unicode_edits_undo_and_redo_without_losing_line_endings() {
        let mut history = History::default();
        let texts = ["a\r\n🦀", "a\r\n🦀!", "a\n🦀!", "a\n🐈!"];
        for pair in texts.windows(2) { history.record(pair[0], pair[1], (0, 0), (1, 1)).unwrap(); }
        let mut text = texts[3].to_owned();
        for expected in texts[..3].iter().rev() {
            let plan = history.plan(&text, false).unwrap().unwrap();
            assert_eq!(&plan.text, expected);
            text = plan.text; history.commit(false).unwrap();
        }
        assert!(!history.can_undo());
        for expected in &texts[1..] {
            let plan = history.plan(&text, true).unwrap().unwrap();
            assert_eq!(&plan.text, expected);
            text = plan.text; history.commit(true).unwrap();
        }
        assert!(!history.can_redo());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn new_edit_clears_redo_and_mismatched_text_is_rejected() {
        let mut history = History::default();
        history.record("a", "ab", (1, 1), (2, 2)).unwrap();
        assert!(history.plan("ax", false).is_err());
        let undone = history.plan("ab", false).unwrap().unwrap();
        history.commit(false).unwrap();
        assert!(history.can_redo());
        history.record(&undone.text, "ac", (1, 1), (2, 2)).unwrap();
        assert!(!history.can_redo());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn changed_ranges_preserve_unicode_boundaries_and_large_equal_spans() {
        let cases = [
            ("é", "ê"), ("💡a", "🐈a"), ("aé", "aê"),
            ("🦀x🦀", "🦀y🦀"), ("abc", "abc😀"), ("abc😀", "abc"),
            ("xé", "yê"), ("", "💡"),
        ];
        for (before, after) in cases {
            let (start, old_end, new_end) = changed_range(before, after);
            assert_eq!(&before[..start], &after[..start]);
            assert_eq!(&before[old_end..], &after[new_end..]);
            assert_eq!(format!("{}{}{}", &before[..start], &after[start..new_end], &before[old_end..]), after);
        }
        let before = format!("{}🦀{}", "a".repeat(8193), "b".repeat(8193));
        let after = format!("{}🐈{}", "a".repeat(8193), "b".repeat(8193));
        let (start, old_end, new_end) = changed_range(&before, &after);
        assert_eq!(&before[start..old_end], "🦀");
        assert_eq!(&after[start..new_end], "🐈");
    }

    #[test]
    #[ntest::timeout(20000)]
    fn change_records_round_trip_varied_utf8_and_block_boundaries() {
        let pieces = ["", "a", "é", "ê", "🦀", "🐈", "\r\n", "e\u{301}"];
        let large = "x".repeat(4095);
        for left in pieces {
            for right in pieces {
                for middle_before in pieces {
                    for middle_after in pieces {
                        let before = format!("{large}{left}{middle_before}{right}");
                        let after = format!("{large}{left}{middle_after}{right}");
                        let mut history = History::default();
                        history.record(&before, &after, (0, 0), (0, 0)).unwrap();
                        if before == after { assert!(!history.can_undo()); continue; }
                        let undo = history.plan(&after, false).unwrap().unwrap();
                        assert_eq!(undo.text, before);
                        history.commit(false).unwrap();
                        let redo = history.plan(&before, true).unwrap().unwrap();
                        assert_eq!(redo.text, after);
                    }
                }
            }
        }
    }
}
