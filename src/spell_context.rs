//! Identify technical tokens that should not be treated as prose spelling.

/// A conservative token-level check. Whitespace separates tokens; punctuation
/// around a token does not stop paths and identifiers from being recognized.
pub fn technical_token(token: &str) -> bool {
    let chars: Vec<char> = token.chars().collect();
    let markdown_emphasis = token.starts_with('_') && token.ends_with('_')
        && token.len() > 2 && !token[1..token.len() - 1].contains('_');
    if !markdown_emphasis && chars.iter().enumerate().any(|(index, ch)| {
        *ch == '_' && (index > 0 && chars[index - 1].is_alphanumeric()
            || chars.get(index + 1).is_some_and(|next| next.is_alphanumeric()))
    }) { return true; }
    technical_path(token)
}

fn technical_path(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.contains(&b'\\') { return true; }
    let slash_count = bytes.iter().filter(|&&byte| byte == b'/').count();
    if slash_count == 0 { return false; }
    let trimmed = token.trim_start_matches(|ch: char| matches!(ch, '(' | '[' | '{' | '"' | '\''));
    slash_count >= 2 || trimmed.starts_with('/') || trimmed.starts_with("./") || trimmed.starts_with("../")
        || token.contains(":/") || token.rsplit('/').next().is_some_and(|part| {
            part.rsplit_once('.').is_some_and(|(stem, extension)| !stem.is_empty()
                && extension.chars().take_while(|ch| ch.is_alphanumeric()).count() >= 1)
        })
}

/// Quoted paths can contain spaces, so inspect the entire quoted range.
pub fn quoted_path_contains(text: &str, start: usize, end: usize) -> bool {
    let Some(prefix) = text.get(..start) else { return false; };
    let Some(suffix) = text.get(end..) else { return false; };
    let line_start = prefix.rfind(['\r', '\n']).map_or(0, |i| i + 1);
    let before = &text[line_start..start];
    if before.chars().filter(|&ch| ch == '"').count() % 2 != 1 { return false; }
    let Some(open) = before.rfind('"') else { return false; };
    let Some(close) = suffix.find('"') else { return false; };
    if suffix[..close].contains(['\r', '\n']) { return false; }
    technical_path(&text[line_start + open + 1..end + close])
}

/// UTF-16 ranges match the indexing convention of the Windows spell checker.
pub fn technical_spans(text: &str) -> Vec<(u32, u32)> {
    let mut spans = Vec::new();
    let mut offset = 0u32;
    let mut start = 0usize;
    let mut start_units = 0u32;
    let mut quote: Option<(usize, u32)> = None;
    for (index, ch) in text.char_indices() {
        if ch == '\r' || ch == '\n' { quote = None; }
        else if ch == '"' {
            if let Some((quote_byte, quote_units)) = quote.take() {
                if technical_path(&text[quote_byte + 1..index]) {
                    spans.push((quote_units, offset + 1));
                }
            } else { quote = Some((index, offset)); }
        }
        if ch.is_whitespace() {
            if start < index && technical_token(&text[start..index]) {
                spans.push((start_units, offset));
            }
            start = index + ch.len_utf8();
            start_units = offset + ch.len_utf16() as u32;
        }
        offset += ch.len_utf16() as u32;
    }
    if start < text.len() && technical_token(&text[start..]) {
        spans.push((start_units, offset));
    }
    spans.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (start, end) in spans {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 { last.1 = last.1.max(end); continue; }
        }
        merged.push((start, end));
    }
    merged
}

pub fn contains_issue(spans: &[(u32, u32)], start: u32, length: u32) -> bool {
    let end = start.saturating_add(length);
    let index = spans.partition_point(|&(_, span_end)| span_end <= start);
    spans.get(index).is_some_and(|&(span_start, span_end)| span_start < end && start < span_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn technical_tokens_keep_prose_separate() {
        for token in ["sql_stats", "sql_analysis,", "D:/JAVA/projects/webui/queue.rs:20", "/src/main/java", "src/main.rs", r"C:\Users\Ron\file.txt", "https://example.com/foo"] {
            assert!(technical_token(token), "{token}");
        }
        for token in ["spelinggg", "ordinary,", "_", "_spelinggg_", "(word)", "two-words", "and/or"] {
            assert!(!technical_token(token), "{token}");
        }
    }

    #[test]
    fn ranges_are_utf16_and_do_not_include_prose() {
        let text = "🦀 spelinggg sql_stats /src/main.rs wrng";
        let spans = technical_spans(text);
        let units = |s: &str| s.encode_utf16().count() as u32;
        assert!(!contains_issue(&spans, units("🦀 "), units("spelinggg")));
        assert!(contains_issue(&spans, units("🦀 spelinggg "), units("sql")));
        assert!(contains_issue(&spans, units("🦀 spelinggg sql_stats /src/"), units("main")));
        assert!(!contains_issue(&spans, units("🦀 spelinggg sql_stats /src/main.rs "), units("wrng")));
    }

    #[test]
    fn quoted_paths_can_contain_spaces_without_hiding_quoted_prose() {
        let text = r#"spelinggg "C:\Program Files\Bad Folder\file.txt" "wrng prose""#;
        let spans = technical_spans(text);
        let pos = |needle: &str| text[..text.find(needle).unwrap()].encode_utf16().count() as u32;
        assert!(contains_issue(&spans, pos("Files"), 5));
        assert!(quoted_path_contains(text, text.find("Files").unwrap(), text.find("Files").unwrap() + 5));
        assert!(!contains_issue(&spans, pos("wrng"), 4));
        assert!(!quoted_path_contains(text, text.find("wrng").unwrap(), text.find("wrng").unwrap() + 4));
    }
}
