use rust_notepad::text_file::{Encoding, TextFile};

#[test]
#[ntest::timeout(5000)]
fn log_marker_and_timestamp_preserve_existing_line_endings() {
    use rust_notepad::text_file::{append_log_timestamp, is_log_file};
    for text in [".LOG", ".LOG\r\nentry", ".LOG\nentry", ".LOG\rentry"] { assert!(is_log_file(text)); }
    for text in ["", ".log\n", " .LOG\n", ".LOGGING\n", "x\n.LOG\n"] { assert!(!is_log_file(text)); }
    assert_eq!(append_log_timestamp(".LOG\r\nentry", "12:00 1/2/2026"), ".LOG\r\nentry\r\n12:00 1/2/2026\r\n");
    assert_eq!(append_log_timestamp(".LOG\nentry\n", "time"), ".LOG\nentry\ntime\n");
    assert_eq!(append_log_timestamp(".LOG\rentry", "time"), ".LOG\rentry\rtime\r");
    assert_eq!(append_log_timestamp(".LOG", "time"), ".LOG\r\ntime\r\n");
}

#[test]
#[ntest::timeout(5000)]
fn converts_mixed_line_endings_without_changing_unicode_content() {
    use rust_notepad::text_file::{convert_line_endings, LineEnding};
    let text = "🦀\r\nalpha\nbeta\rgamma\r";
    assert_eq!(convert_line_endings(text, LineEnding::CrLf), "🦀\r\nalpha\r\nbeta\r\ngamma\r\n");
    assert_eq!(convert_line_endings(text, LineEnding::Lf), "🦀\nalpha\nbeta\ngamma\n");
    assert_eq!(convert_line_endings(text, LineEnding::Cr), "🦀\ralpha\rbeta\rgamma\r");
    assert_eq!(convert_line_endings("", LineEnding::Lf), "");
}

#[test]
#[ntest::timeout(5000)]
fn reads_real_files_in_each_supported_encoding_without_normalizing_content() {
    let directory = tempfile::tempdir().unwrap();
    let text = "alpha\r\n😀 beta\n\r";
    for (name, encoding) in [
        ("utf8.txt", Encoding::Utf8),
        ("utf8-bom.txt", Encoding::Utf8Bom),
        ("utf16le.txt", Encoding::Utf16Le),
        ("utf16be.txt", Encoding::Utf16Be),
    ] {
        let expected = TextFile { text: text.to_owned(), encoding };
        let path = directory.path().join(name);
        std::fs::write(&path, expected.encode()).unwrap();
        assert_eq!(TextFile::read(&path).unwrap(), expected);
        assert_eq!(std::fs::read(path).unwrap(), expected.encode());
    }
}

#[test]
#[ntest::timeout(5000)]
fn reports_real_file_errors_without_modifying_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing.txt");
    assert_eq!(TextFile::read(&missing).unwrap_err().kind(), std::io::ErrorKind::NotFound);

    let path = directory.path().join("invalid.txt");
    let bytes = [0xff, 0xfe, 0x61];
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(TextFile::read(&path).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}
