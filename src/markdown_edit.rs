//! Source-preserving Markdown editing transactions.
//!
//! Offsets at this boundary are UTF-16 code units, as used by the Windows
//! editor. A transaction replaces exactly one source range and leaves every
//! other byte unchanged.
use pulldown_cmark::{Event, Options, Parser, Tag};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineStyle { Bold, Italic, Strikethrough }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListStyle { Bulleted, Numbered, Task }

#[derive(Debug, PartialEq, Eq)]
pub struct SourceEdit {
    pub range: (u32, u32),
    pub replacement: String,
    pub selection: (u32, u32),
}

/// Wrap an existing selection in a Markdown link while preserving all source
/// outside the selected range. Verify the resulting syntax with the same
/// CommonMark parser used by the preview before modifying the document.
pub fn link(source: &str, selection: (u32, u32), destination: &str) -> Result<SourceEdit, &'static str> {
    if selection.0 >= selection.1 { return Err("Select the text to turn into a link."); }
    let start = utf16_to_byte(source, selection.0).ok_or("The selection splits a Unicode character.")?;
    let end = utf16_to_byte(source, selection.1).ok_or("The selection splits a Unicode character.")?;
    if !boundary(source, start) || !boundary(source, end) { return Err("The selection splits a Windows line ending."); }
    if destination.is_empty() || destination.chars().any(|c| c.is_control() || c == '<') {
        return Err("Enter a link destination without control characters or '<'.");
    }
    let mut escaped = String::new();
    for ch in destination.chars() {
        if ch == '\\' || ch == '>' { escaped.push('\\'); }
        escaped.push(ch);
    }
    let selected = &source[start..end];
    let replacement = format!("[{selected}](<{escaped}>)");
    let mut result = String::with_capacity(source.len() + replacement.len());
    result.push_str(&source[..start]);
    result.push_str(&replacement);
    result.push_str(&source[end..]);
    let expected_range = start..start + replacement.len();
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES;
    let valid = Parser::new_ext(&result, options).into_offset_iter().any(|(event, range)| {
        range == expected_range && matches!(event, Event::Start(Tag::Link { dest_url, .. }) if dest_url.as_ref() == destination)
    });
    if !valid { return Err("The selection and destination cannot form a Markdown link here."); }
    let content_start = selection.0.checked_add(1).ok_or("Document is too large for the editor.")?;
    let content_end = content_start.checked_add(utf16_len(selected)?).ok_or("Document is too large for the editor.")?;
    Ok(SourceEdit { range: selection, replacement, selection: (content_start, content_end) })
}

/// Insert a GFM table at a blank source line without normalizing neighboring
/// line endings. The initial table contains a header and the requested number
/// of body rows; its cells are empty and ready for editing.
pub fn table(source: &str, selection: (u32, u32), columns: usize, rows: usize) -> Result<SourceEdit, &'static str> {
    if selection.0 != selection.1 { return Err("Place the caret on a blank line to insert a table."); }
    if !(1..=12).contains(&columns) || !(1..=20).contains(&rows) { return Err("Choose 1–12 columns and 1–20 rows."); }
    let position = utf16_to_byte(source, selection.0).ok_or("The selection splits a Unicode character.")?;
    if !boundary(source, position) { return Err("The selection splits a Windows line ending."); }
    let start = source[..position].rfind(['\r', '\n']).map_or(0, |index| index + 1);
    let end = source[start..].find(['\r', '\n']).map_or(source.len(), |index| start + index);
    if !source[start..end].trim().is_empty() { return Err("Place the caret on a blank line to insert a table."); }
    if Parser::new(source).into_offset_iter().any(|(event, range)| matches!(event, Event::Start(Tag::CodeBlock(_))) && range.start <= start && start < range.end) {
        return Err("A table cannot be inserted inside a code block.");
    }
    let bytes = source.as_bytes();
    let ending = if end < source.len() {
        if bytes[end] == b'\r' && bytes.get(end + 1) == Some(&b'\n') { "\r\n" } else if bytes[end] == b'\r' { "\r" } else { "\n" }
    } else if start >= 2 && bytes[start - 2..start] == *b"\r\n" { "\r\n" }
    else if start > 0 && bytes[start - 1] == b'\r' { "\r" }
    else if start > 0 && bytes[start - 1] == b'\n' { "\n" } else { "\r\n" };
    let cells = format!("|{}", "   |".repeat(columns));
    let separator = format!("|{}", " --- |".repeat(columns));
    let mut replacement = format!("{cells}{ending}{separator}");
    for _ in 0..rows { replacement.push_str(ending); replacement.push_str(&cells); }
    if end < source.len() { replacement.push_str(ending); }
    let mut result = String::with_capacity(source.len() + replacement.len());
    result.push_str(&source[..start]); result.push_str(&replacement); result.push_str(&source[end..]);
    let valid = Parser::new_ext(&result, Options::ENABLE_TABLES).into_offset_iter().any(|(event, range)| {
        matches!(event, Event::Start(Tag::Table(ref alignments)) if alignments.len() == columns)
            && range.start == start && range.end <= start + replacement.len() && range.end > start
    });
    if !valid { return Err("A table cannot be inserted at this location."); }
    let range_start = utf16_len(&source[..start])?;
    let range_end = utf16_len(&source[..end])?;
    let caret = range_start.checked_add(2).ok_or("Document is too large for the editor.")?;
    Ok(SourceEdit { range: (range_start, range_end), replacement, selection: (caret, caret) })
}

fn utf16_to_byte(source: &str, offset: u32) -> Option<usize> {
    let mut units = 0u32;
    for (byte, ch) in source.char_indices() {
        if units == offset { return Some(byte); }
        units = units.checked_add(ch.len_utf16() as u32)?;
        if units > offset { return None; }
    }
    (units == offset).then_some(source.len())
}

fn utf16_len(s: &str) -> Result<u32, &'static str> {
    u32::try_from(s.encode_utf16().count()).map_err(|_| "Document is too large for the editor.")
}

fn boundary(source: &str, byte: usize) -> bool {
    !(byte > 0 && byte < source.len() && source.as_bytes()[byte - 1] == b'\r' && source.as_bytes()[byte] == b'\n')
}

fn list_prefix(line: &str) -> (usize, Option<ListStyle>, usize, Option<&str>) {
    let indent = line.bytes().take_while(|c| *c == b' ' || *c == b'\t').count();
    let rest = &line[indent..];
    let bytes = rest.as_bytes();
    let marker = if bytes.len() >= 2 && matches!(bytes[0], b'-' | b'+' | b'*') && matches!(bytes[1], b' ' | b'\t') {
        Some((ListStyle::Bulleted, 2))
    } else {
        let digits = bytes.iter().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && digits <= 9 && bytes.get(digits).is_some_and(|c| matches!(c, b'.' | b')'))
            && bytes.get(digits + 1).is_some_and(|c| matches!(c, b' ' | b'\t')) {
            Some((ListStyle::Numbered, digits + 2))
        } else { None }
    };
    let Some((style, length)) = marker else { return (indent, None, 0, None); };
    let after = &rest[length..];
    let task = if after.len() >= 4 && after.as_bytes()[0] == b'['
        && matches!(after.as_bytes()[1], b' ' | b'x' | b'X') && after.as_bytes()[2] == b']'
        && matches!(after.as_bytes()[3], b' ' | b'\t') { Some(&after[..4]) } else { None };
    (indent, Some(if task.is_some() { ListStyle::Task } else { style }), length, task)
}

/// Set or toggle a Markdown list over selected source lines while retaining
/// each existing line separator and untouched line content.
pub fn list(source: &str, selection: (u32, u32), style: ListStyle) -> Result<SourceEdit, &'static str> {
    if selection.0 > selection.1 { return Err("The selection is invalid."); }
    let start = utf16_to_byte(source, selection.0).ok_or("The selection splits a Unicode character.")?;
    let end = utf16_to_byte(source, selection.1).ok_or("The selection splits a Unicode character.")?;
    if !boundary(source, start) || !boundary(source, end) { return Err("The selection splits a Windows line ending."); }
    let line_start = source[..start].rfind(['\r', '\n']).map_or(0, |i| i + 1);
    let mut cursor = line_start;
    let mut lines = Vec::new();
    loop {
        let remaining = &source[cursor..];
        let body_len = remaining.find(['\r', '\n']).unwrap_or(remaining.len());
        let ending = if body_len == remaining.len() { 0 } else if remaining.as_bytes()[body_len] == b'\r' && remaining.as_bytes().get(body_len + 1) == Some(&b'\n') { 2 } else { 1 };
        lines.push((&remaining[..body_len], &remaining[body_len..body_len + ending]));
        cursor += body_len + ending;
        if ending == 0 || cursor >= end { break; }
    }
    if Parser::new_ext(source, Options::ENABLE_TASKLISTS).into_offset_iter().any(|(event, range)| matches!(event, Event::Start(Tag::CodeBlock(_))) && range.start < cursor && range.end > line_start) {
        return Err("Lists cannot be applied inside a code block.");
    }
    let nonempty = lines.iter().filter(|(line, _)| !line.trim().is_empty()).count();
    let caret_blank = nonempty == 0 && start == end && lines.len() == 1;
    let toggle_off = nonempty > 0 && lines.iter().filter(|(line, _)| !line.trim().is_empty()).all(|(line, _)| list_prefix(line).1 == Some(style));
    let mut replacement = String::new();
    let mut sequence = 0usize;
    let mut selected_end = 0usize;
    for (line, ending) in lines {
        let (indent, existing, marker_len, task) = list_prefix(line);
        if line.trim().is_empty() && !(start == end && nonempty == 0) {
            replacement.push_str(line);
        } else {
            sequence += 1;
            replacement.push_str(&line[..indent]);
            let rest = &line[indent + marker_len..];
            if toggle_off {
                if style == ListStyle::Task {
                    replacement.push_str(&line[indent..indent + marker_len]);
                    replacement.push_str(&rest[task.map_or(0, str::len)..]);
                } else { replacement.push_str(rest); }
            } else {
                match style {
                    ListStyle::Bulleted => replacement.push_str("- "),
                    ListStyle::Numbered => replacement.push_str(&format!("{sequence}. ")),
                    ListStyle::Task => {
                        if marker_len > 0 { replacement.push_str(&line[indent..indent + marker_len]); }
                        else { replacement.push_str("- "); }
                        replacement.push_str(task.unwrap_or("[ ] "));
                    }
                }
                if existing == Some(ListStyle::Task) { replacement.push_str(&rest[task.map_or(0, str::len)..]); }
                else { replacement.push_str(rest); }
            }
        }
        selected_end = replacement.len();
        replacement.push_str(ending);
    }
    let range_start = utf16_len(&source[..line_start])?;
    let range_end = utf16_len(&source[..cursor])?;
    let selected_end = range_start.checked_add(utf16_len(&replacement[..selected_end])?).ok_or("Document is too large for the editor.")?;
    Ok(SourceEdit { range: (range_start, range_end), replacement, selection: (if caret_blank { selected_end } else { range_start }, selected_end) })
}

/// Set or remove an ATX heading on all selected nonempty source lines.
/// The original line separators and all text other than heading prefixes are
/// preserved. A selection ending at the beginning of a line excludes it.
pub fn heading(source: &str, selection: (u32, u32), level: u8) -> Result<SourceEdit, &'static str> {
    if level > 6 || selection.0 > selection.1 { return Err("The heading or selection is invalid."); }
    let start = utf16_to_byte(source, selection.0).ok_or("The selection splits a Unicode character.")?;
    let end = utf16_to_byte(source, selection.1).ok_or("The selection splits a Unicode character.")?;
    if !boundary(source, start) || !boundary(source, end) { return Err("The selection splits a Windows line ending."); }
    let line_start = source[..start].rfind(['\r', '\n']).map_or(0, |i| i + 1);
    let current_line_end = source[line_start..].find(['\r', '\n']).map_or(source.len(), |i| line_start + i);
    if start == end && level != 0 && source[line_start..current_line_end].trim().is_empty() {
        if Parser::new(source).into_offset_iter().any(|(event, range)| matches!(event, Event::Start(Tag::CodeBlock(_))) && range.start <= line_start && line_start < range.end) {
            return Err("Headings cannot be applied inside a code block.");
        }
        let prefix = format!("{} ", "#".repeat(level as usize));
        let position = utf16_len(&source[..line_start])?;
        let caret = position.checked_add(prefix.len() as u32).ok_or("Document is too large for the editor.")?;
        return Ok(SourceEdit { range: (position, position), replacement: prefix, selection: (caret, caret) });
    }
    let mut cursor = line_start;
    let mut replacement = String::new();
    let selection_end = loop {
        let remaining = &source[cursor..];
        let body_len = remaining.find(['\r', '\n']).unwrap_or(remaining.len());
        let body = &remaining[..body_len];
        let mut ending_len = 0;
        if body_len < remaining.len() {
            ending_len = if remaining.as_bytes()[body_len] == b'\r' && remaining.as_bytes().get(body_len + 1) == Some(&b'\n') { 2 } else { 1 };
        }
        let indent_len = body.bytes().take_while(|b| *b == b' ').count().min(3);
        let rest = &body[indent_len..];
        let hashes = rest.bytes().take_while(|b| *b == b'#').count();
        let prefix_len = if (1..=6).contains(&hashes) && rest.as_bytes().get(hashes).is_some_and(|c| *c == b' ' || *c == b'\t') {
            hashes + rest[hashes..].bytes().take_while(|b| *b == b' ' || *b == b'\t').count()
        } else { 0 };
        if rest.trim().is_empty() { replacement.push_str(body); }
        else {
            replacement.push_str(&body[..indent_len]);
            if level != 0 { replacement.push_str(&"#".repeat(level as usize)); replacement.push(' '); }
            replacement.push_str(&rest[prefix_len..]);
        }
        let selected_end = replacement.len();
        replacement.push_str(&remaining[body_len..body_len + ending_len]);
        cursor += body_len + ending_len;
        if ending_len == 0 || cursor >= end { break selected_end; }
    };
    if Parser::new(source).into_offset_iter().any(|(event, range)| matches!(event, Event::Start(Tag::CodeBlock(_))) && range.start < cursor && range.end > line_start) {
        return Err("Headings cannot be applied inside a code block.");
    }
    let range_start = utf16_len(&source[..line_start])?;
    let range_end = utf16_len(&source[..cursor])?;
    let selected_end = range_start.checked_add(utf16_len(&replacement[..selection_end])?).ok_or("Document is too large for the editor.")?;
    Ok(SourceEdit { range: (range_start, range_end), replacement, selection: (range_start, selected_end) })
}

fn has_exact_span(source: &str, style: InlineStyle, span: std::ops::Range<usize>) -> bool {
    Parser::new_ext(source, Options::ENABLE_STRIKETHROUGH).into_offset_iter().any(|(event, range)| {
        range == span && matches!((style, event),
            (InlineStyle::Bold, Event::Start(Tag::Strong)) |
            (InlineStyle::Italic, Event::Start(Tag::Emphasis)) |
            (InlineStyle::Strikethrough, Event::Start(Tag::Strikethrough)))
    })
}

/// Toggle one inline style on a selection. Invalid UTF-16/CRLF boundaries and
/// selections that cannot form the requested CommonMark span are rejected.
pub fn inline(source: &str, selection: (u32, u32), style: InlineStyle) -> Result<SourceEdit, &'static str> {
    if selection.0 > selection.1 { return Err("The selection is invalid."); }
    let start = utf16_to_byte(source, selection.0).ok_or("The selection splits a Unicode character.")?;
    let end = utf16_to_byte(source, selection.1).ok_or("The selection splits a Unicode character.")?;
    if !boundary(source, start) || !boundary(source, end) { return Err("The selection splits a Windows line ending."); }
    let marker = match style { InlineStyle::Bold => "**", InlineStyle::Italic => "*", InlineStyle::Strikethrough => "~~" };
    let selected = &source[start..end];
    if selected.is_empty() {
        let caret = selection.0.checked_add(marker.len() as u32).ok_or("Document is too large for the editor.")?;
        return Ok(SourceEdit { range: selection, replacement: format!("{marker}{marker}"), selection: (caret, caret) });
    }
    let content = selected.trim_matches(char::is_whitespace);
    if content.is_empty() { return Err("Select some text to format."); }
    let leading = selected.len() - selected.trim_start_matches(char::is_whitespace).len();
    let trailing = selected.trim_end_matches(char::is_whitespace).len();
    let a = start + leading;
    let b = start + trailing;
    if a >= marker.len() && source[..a].ends_with(marker) && source[b..].starts_with(marker)
        && has_exact_span(source, style, a - marker.len()..b + marker.len()) {
        let outer_start = a - marker.len();
        let outer_end = b + marker.len();
        let new_start = utf16_len(&source[..outer_start])?;
        let new_end = new_start.checked_add(utf16_len(&source[a..b])?).ok_or("Document is too large for the editor.")?;
        return Ok(SourceEdit { range: (new_start, utf16_len(&source[..outer_end])?), replacement: source[a..b].to_owned(), selection: (new_start, new_end) });
    }
    let mut expected = String::with_capacity(source.len() + marker.len() * 2);
    expected.push_str(&source[..a]); expected.push_str(marker); expected.push_str(&source[a..b]);
    expected.push_str(marker); expected.push_str(&source[b..]);
    let span = a..b + marker.len() * 2;
    if !has_exact_span(&expected, style, span) { return Err("This selection cannot be formatted as one Markdown span."); }
    let mut replacement = String::new();
    replacement.push_str(&source[start..a]); replacement.push_str(marker); replacement.push_str(&source[a..b]);
    replacement.push_str(marker); replacement.push_str(&source[b..end]);
    let content_start = selection.0.checked_add(utf16_len(&source[start..a])?).and_then(|n| n.checked_add(marker.len() as u32)).ok_or("Document is too large for the editor.")?;
    let content_end = content_start.checked_add(utf16_len(content)?).ok_or("Document is too large for the editor.")?;
    Ok(SourceEdit { range: selection, replacement, selection: (content_start, content_end) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(source: &str, edit: &SourceEdit) -> String {
        let a = utf16_to_byte(source, edit.range.0).unwrap();
        let b = utf16_to_byte(source, edit.range.1).unwrap();
        format!("{}{}{}", &source[..a], edit.replacement, &source[b..])
    }

    #[test]
    #[ntest::timeout(5000)]
    fn link_preserves_source_and_unicode_boundaries() {
        let source = "😀 link\r\nnext\nlast\r";
        let edit = link(source, (3, 7), "https://example.com/a b").unwrap();
        let result = apply(source, &edit);
        assert_eq!(result, "😀 [link](<https://example.com/a b>)\r\nnext\nlast\r");
        assert_eq!(&result[utf16_to_byte(&result, edit.selection.0).unwrap()..utf16_to_byte(&result, edit.selection.1).unwrap()], "link");
        assert!(link(source, (1, 3), "https://example.com").is_err());
        assert!(link(source, (7, 8), "https://example.com").is_err());
        assert!(link(source, (3, 7), "bad\nurl").is_err());
        assert!(link(source, (3, 3), "https://example.com").is_err());
        assert!(link("`code`", (1, 5), "https://example.com").is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn inserts_table_at_blank_lines_without_changing_existing_endings() {
        let source = "😀\r\n\r\nafter\nlast\r";
        let edit = table(source, (4, 4), 2, 1).unwrap();
        assert_eq!(apply(source, &edit), "😀\r\n|   |   |\r\n| --- | --- |\r\n|   |   |\r\n\r\nafter\nlast\r");
        assert_eq!(edit.selection, (6, 6));
        let at_end = table("😀\n", (3, 3), 1, 1).unwrap();
        assert_eq!(apply("😀\n", &at_end), "😀\n|   |\n| --- |\n|   |");
        assert!(table("not blank", (0, 0), 2, 2).is_err());
        assert!(table("\r\n", (1, 1), 2, 2).is_err());
        assert!(table("", (0, 0), 0, 1).is_err());
        assert!(table("```\n\n```", (4, 4), 2, 2).is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn applies_and_removes_each_style_without_rewriting_surrounding_text() {
        for (style, marker) in [(InlineStyle::Bold, "**"), (InlineStyle::Italic, "*"), (InlineStyle::Strikethrough, "~~")] {
            let source = "prefix word suffix\r\nnext\nlast\r";
            let edit = inline(source, (7, 11), style).unwrap();
            let formatted = apply(source, &edit);
            assert_eq!(formatted, format!("prefix {marker}word{marker} suffix\r\nnext\nlast\r"));
            let undo = inline(&formatted, edit.selection, style).unwrap();
            assert_eq!(apply(&formatted, &undo), source);
            assert_eq!(undo.selection, (7, 11));
        }
    }

    #[test]
    #[ntest::timeout(5000)]
    fn preserves_whitespace_unicode_and_utf16_selection() {
        let source = "🦀  café\u{301}  \r\nעברית";
        let edit = inline(source, (2, 11), InlineStyle::Bold).unwrap();
        let output = apply(source, &edit);
        assert_eq!(output, "🦀  **café\u{301}**  \r\nעברית");
        let start = utf16_to_byte(&output, edit.selection.0).unwrap();
        let end = utf16_to_byte(&output, edit.selection.1).unwrap();
        assert_eq!(&output[start..end], "café\u{301}");
        let undo = inline(&output, edit.selection, InlineStyle::Bold).unwrap();
        assert_eq!(apply(&output, &undo), source);
    }

    #[test]
    #[ntest::timeout(5000)]
    fn inserts_markers_at_an_empty_caret() {
        let edit = inline("a🦀b", (3, 3), InlineStyle::Italic).unwrap();
        assert_eq!(apply("a🦀b", &edit), "a🦀**b");
        assert_eq!(edit.selection, (4, 4));
    }

    #[test]
    #[ntest::timeout(5000)]
    fn rejects_invalid_selection_and_unrepresentable_spans() {
        assert!(inline("🦀\r\nx", (1, 2), InlineStyle::Bold).is_err());
        assert!(inline("🦀\r\nx", (3, 3), InlineStyle::Bold).is_err());
        assert!(inline("abc", (4, 4), InlineStyle::Bold).is_err());
        assert!(inline("abc", (2, 1), InlineStyle::Bold).is_err());
        assert!(inline("  \r\n ", (0, 5), InlineStyle::Bold).is_err());
        assert!(inline("one\n\ntwo", (0, 8), InlineStyle::Bold).is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn headings_preserve_mixed_endings_and_exclude_the_next_line() {
        let source = "🦀 first\r\nsecond\nthird\r";
        let end = utf16_len("🦀 first\r\nsecond\n").unwrap();
        let edit = heading(source, (0, end), 2).unwrap();
        let result = apply(source, &edit);
        assert_eq!(result, "## 🦀 first\r\n## second\nthird\r");
        let cleared = heading(&result, edit.selection, 0).unwrap();
        assert_eq!(apply(&result, &cleared), source);
    }

    #[test]
    #[ntest::timeout(5000)]
    fn heading_replaces_existing_prefix_and_rejects_invalid_boundaries() {
        let source = "  ### title\r\nrest";
        let edit = heading(source, (4, 4), 1).unwrap();
        assert_eq!(apply(source, &edit), "  # title\r\nrest");
        assert!(heading(source, (12, 12), 1).is_err());
        assert!(heading(source, (0, 0), 7).is_err());
        let empty = heading("\r\nnext", (0, 0), 2).unwrap();
        assert_eq!(apply("\r\nnext", &empty), "## \r\nnext");
        assert_eq!(empty.selection, (3, 3));
        assert!(heading("```\ncode\n```", (4, 4), 1).is_err());
    }

    #[test]
    #[ntest::timeout(5000)]
    fn list_operations_preserve_mixed_endings_and_untouched_lines() {
        let source = "🦀 first\r\nsecond\nthird\r";
        let end = utf16_len("🦀 first\r\nsecond\n").unwrap();
        for (style, expected) in [(ListStyle::Bulleted, "- 🦀 first\r\n- second\nthird\r"),
            (ListStyle::Numbered, "1. 🦀 first\r\n2. second\nthird\r"),
            (ListStyle::Task, "- [ ] 🦀 first\r\n- [ ] second\nthird\r")] {
            let edit = list(source, (0, end), style).unwrap();
            let output = apply(source, &edit);
            assert_eq!(output, expected);
            let toggled = list(&output, edit.selection, style).unwrap();
            let after = apply(&output, &toggled);
            if style == ListStyle::Task { assert_eq!(after, "- 🦀 first\r\n- second\nthird\r"); }
            else { assert_eq!(after, source); }
        }
    }

    #[test]
    #[ntest::timeout(5000)]
    fn task_toggle_preserves_ordered_markers_and_blank_line_caret() {
        let checked = "1. [x] done\r\n";
        let edit = list(checked, (0, 11), ListStyle::Task).unwrap();
        assert_eq!(apply(checked, &edit), "1. done\r\n");
        let empty = list("\r\nnext", (0, 0), ListStyle::Task).unwrap();
        assert_eq!(apply("\r\nnext", &empty), "- [ ] \r\nnext");
        assert_eq!(empty.selection, (6, 6));
        assert!(list("```\ncode\n```", (4, 4), ListStyle::Bulleted).is_err());
        assert!(list("a\r\nb", (2, 2), ListStyle::Bulleted).is_err());
        let bullet = list("- [x] done\r\n", (0, 10), ListStyle::Bulleted).unwrap();
        assert_eq!(apply("- [x] done\r\n", &bullet), "- done\r\n");
        let numbered = list("- [x] done\r\n", (0, 10), ListStyle::Numbered).unwrap();
        assert_eq!(apply("- [x] done\r\n", &numbered), "1. done\r\n");
    }
}
