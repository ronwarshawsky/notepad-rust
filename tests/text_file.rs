use rust_notepad::text_file::{Encoding, TextFile};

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