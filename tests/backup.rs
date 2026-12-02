use rust_notepad::backup;

const TAB: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const RAW_HASH: &str = "3eaa681d093719994f37e5f620407e24b4974290a4cdd6c658c7305c311eccfa";
const TEXT_HASH: &str = "f5dbf9fe930c4f499bc6573d86f0156f86ed10363bfee0a71efb3eacce58410f";
const RAW: &[u8] = &[0x4e,0x50,0x00,0x00,0x01,0x00,0x00,0x01,0x00,0x00,0x00,0x00,0x00,0x3f,0xad,0xaf,0x90];

#[test]
#[ntest::timeout(5000)]
fn verifies_both_real_backup_files_and_rejects_tampering() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(TAB);
    std::fs::create_dir(&directory).unwrap();
    let raw = directory.join(format!("{RAW_HASH}.bin"));
    let text = directory.join(format!("{RAW_HASH}--{TEXT_HASH}.txt"));
    std::fs::write(&raw, RAW).unwrap();
    std::fs::write(&text, b"historical").unwrap();

    let scan = backup::scan(root.path(), TAB).unwrap();
    assert_eq!(scan.candidates.len(), 1);
    assert!(scan.failures.is_empty());
    assert_eq!(scan.candidates[0].text, "historical");
    assert!(scan.candidates[0].raw_state.is_ok());

    std::fs::write(&text, b"tampered").unwrap();
    let scan = backup::scan(root.path(), TAB).unwrap();
    assert!(scan.candidates.is_empty());
    assert_eq!(scan.failures.len(), 1);
    assert!(scan.failures[0].message.contains("checksum"));

    std::fs::write(&text, b"historical").unwrap();
    std::fs::write(&raw, b"tampered").unwrap();
    let scan = backup::scan(root.path(), TAB).unwrap();
    assert!(scan.candidates.is_empty());
    assert_eq!(scan.failures.len(), 1);
    assert!(scan.failures[0].message.contains("checksum"));
}