//! Formatting for Notepad-style printed headers and footers.

/// Render left, centered and right segments for one page.
pub fn render(template: &str, file: &str, date: &str, time: &str, page: usize) -> [String; 3] {
    let mut result = [String::new(), String::new(), String::new()];
    let first = template.as_bytes();
    let explicit_alignment = first.len() >= 2 && first[0] == b'&' && matches!(first[1].to_ascii_lowercase(), b'l' | b'c' | b'r');
    let mut alignment = 1usize;
    let mut chars = template.chars();
    while let Some(ch) = chars.next() {
        if ch != '&' { result[alignment].push(ch); continue; }
        let Some(code) = chars.next() else { result[alignment].push('&'); break; };
        match code.to_ascii_lowercase() {
            'l' if explicit_alignment => alignment = 0,
            'c' if explicit_alignment => alignment = 1,
            'r' if explicit_alignment => alignment = 2,
            'l' | 'c' | 'r' => {},
            'f' => result[alignment].push_str(file),
            'd' => result[alignment].push_str(date),
            't' => result[alignment].push_str(time),
            'p' => result[alignment].push_str(&page.to_string()),
            '&' => result[alignment].push('&'),
            _ => { result[alignment].push('&'); result[alignment].push(code); }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    #[ntest::timeout(5000)]
    fn expands_page_fields_unicode_and_alignment_without_losing_literals() {
        assert_eq!(render("&lFile &f&c&d &t&rPage &p", "🦀.txt", "12/1/2026", "4:30 PM", 12),
            ["File 🦀.txt", "12/1/2026 4:30 PM", "Page 12"]);
        assert_eq!(render("Title &lstill centered && &x &", "x", "d", "t", 1),
            ["", "Title still centered & &x &", ""]);
        assert_eq!(render("", "x", "d", "t", 1), ["", "", ""]);
    }
}
