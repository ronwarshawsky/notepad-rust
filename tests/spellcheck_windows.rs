//! Exercise the actual registered Windows spelling provider, not a substitute.
use rust_notepad::spellcheck::{add_to_dictionary, check, check_with_ignored, remove_from_dictionary, suggestions};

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
    assert!(add_to_dictionary("en-US", "").is_err());
    assert!(add_to_dictionary("en-US", "bad\0word").is_err());
    assert!(add_to_dictionary("zxx-ZZ", "word").is_err());
    assert!(remove_from_dictionary("en-US", "").is_err());
    assert!(remove_from_dictionary("en-US", "bad\0word").is_err());
    assert!(remove_from_dictionary("zxx-ZZ", "word").is_err());
}

#[test]
#[ntest::timeout(30000)]
fn empty_text_has_no_errors_but_still_checks_the_language() {
    assert!(check("en-US", "").unwrap().is_empty());
    assert!(check_with_ignored("en-US", "", &["spelinggg".into()]).unwrap().is_empty());
    assert!(check("zxx-ZZ", "").is_err());
    assert!(check_with_ignored("en-US", "", &["bad\0word".into()]).is_err());
}

#[test]
#[ntest::timeout(30000)]
fn provider_ignores_all_occurrences_only_for_the_requested_check() {
    let source = "spelinggg and spelinggg";
    let initial = check("en-US", source).unwrap();
    assert_eq!(initial.len(), 2, "the installed provider must flag both test words");
    assert!(check_with_ignored("en-US", source, &["spelinggg".into()]).unwrap().is_empty());
    assert_eq!(check("en-US", source).unwrap(), initial, "ignoring must not modify the persistent user dictionary");
    assert!(check_with_ignored("en-US", source, &["bad\0word".into()]).is_err());
}
