//! Exercise the actual registered Windows spelling provider, not a substitute.
use rust_notepad::spellcheck::{check, suggestions};

#[test]
#[ntest::timeout(30000)]
fn windows_provider_reports_misspelling_with_utf16_range_and_suggestions() {
    let text = "🦀 spelinggg";
    let issues = check("en-US", text).expect("the installed Windows en-US spelling provider must be available for this runtime test");
    let units: Vec<u16> = text.encode_utf16().collect();
    let issue = issues.iter().find(|issue| {
        let start = issue.start as usize;
        let end = start + issue.length as usize;
        String::from_utf16(&units[start..end]).ok().as_deref() == Some("spelinggg")
    }).expect("the Windows provider did not report the misspelled word");
    assert_eq!(issue.start, 3);
    assert!(!suggestions("en-US", "spelinggg").unwrap().is_empty());
}

#[test]
#[ntest::timeout(30000)]
fn windows_provider_rejects_unsupported_language_and_embedded_nul() {
    assert!(check("zxx-ZZ", "text").is_err());
    assert!(check("en-US", "text\0other").is_err());
}
