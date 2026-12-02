use rust_notepad::cache;

#[test]
#[ntest::timeout(5000)]
fn scan_excludes_zero_length_primaries_and_reports_invalid_records_without_deleting() {
    let dir = tempfile::tempdir().unwrap();
    let blank = dir.path().join("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.bin");
    let invalid = dir.path().join("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.bin");
    let companion = dir.path().join("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.0.bin");
    std::fs::write(&blank, b"").unwrap();
    std::fs::write(&invalid, b"broken").unwrap();
    std::fs::write(&companion, b"companion").unwrap();

    let scan = cache::scan(dir.path()).unwrap();
    assert_eq!(scan.zero_length_primary, 1);
    assert_eq!(scan.failures.len(), 1);
    assert_eq!(scan.failures[0].path, invalid);
    assert!(scan.records.is_empty());
    assert_eq!(std::fs::read(blank).unwrap(), b"");
    assert_eq!(std::fs::read(invalid).unwrap(), b"broken");
    assert_eq!(std::fs::read(companion).unwrap(), b"companion");
}
#[test]
#[ntest::timeout(5000)]
fn scan_keeps_unknown_companion_content_and_excludes_only_empty_untitled_records() {
    let dir = tempfile::tempdir().unwrap();
    let empty = [0x4e,0x50,0x00,0x00,0x01,0x00,0x00,0x01,0x00,0x00,0x00,0x00,0x00,0x3f,0xad,0xaf,0x90];
    let blank = dir.path().join("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.bin");
    let uncertain = dir.path().join("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.bin");
    let companion = dir.path().join("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.0.bin");
    std::fs::write(&blank, empty).unwrap();
    std::fs::write(&uncertain, empty).unwrap();
    std::fs::write(&companion, b"unknown companion data").unwrap();

    let scan = cache::scan(dir.path()).unwrap();
    assert!(scan.failures.is_empty());
    assert_eq!(scan.empty_untitled, 1);
    assert_eq!(scan.records.len(), 1);
    assert_eq!(scan.records[0].path, uncertain);
    assert_eq!(std::fs::read(blank).unwrap(), empty);
    assert_eq!(std::fs::read(companion).unwrap(), b"unknown companion data");
}
#[test]
#[ntest::timeout(5000)]
fn scan_parses_companions_and_reports_primary_size_mismatches() {
    let dir = tempfile::tempdir().unwrap();
    let empty = [0x4e,0x50,0x00,0x00,0x01,0x00,0x00,0x01,0x00,0x00,0x00,0x00,0x00,0x3f,0xad,0xaf,0x90];
    let matching = [0x4e,0x50,0x02,0x0e,0x00,0x11,0x00,0x00,0x00,0x00,0x00,0x00,0xee,0x14,0xf4,0xa3];
    let stale = [0x4e,0x50,0x02,0x0e,0x00,0x10,0x00,0x00,0x00,0x00,0x00,0x00,0x48,0x63,0xff,0x17];
    std::fs::write(dir.path().join("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.bin"), empty).unwrap();
    std::fs::write(dir.path().join("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.0.bin"), matching).unwrap();
    std::fs::write(dir.path().join("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.1.bin"), stale).unwrap();

    let scan = cache::scan(dir.path()).unwrap();
    assert_eq!(scan.records.len(), 1);
    assert!(scan.failures.is_empty());
    assert!(matches!(&scan.records[0].companions[0], cache::Companion::NonEmpty {
        state: Ok(state), primary_size_matches: Some(true), .. } if state.sequence == 2));
    assert!(matches!(&scan.records[0].companions[1], cache::Companion::NonEmpty {
        state: Ok(_), primary_size_matches: Some(false), .. }));
}