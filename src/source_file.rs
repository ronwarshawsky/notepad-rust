use crate::tab_state::{ParseError, SourceMetadata};
use std::io::Read;
use std::path::Path;
use windows::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_SHA256_ALGORITHM,
    BCryptCloseAlgorithmProvider, BCryptHash, BCryptOpenAlgorithmProvider,
};
use windows::core::PCWSTR;

pub(crate) fn sha256(bytes: &[u8]) -> Result<[u8; 32], ParseError> {
    if bytes.len() > u32::MAX as usize {
        return Err(ParseError::new("original file is too large to verify"));
    }
    let mut algorithm = BCRYPT_ALG_HANDLE::default();
    let status = unsafe {
        BCryptOpenAlgorithmProvider(
            &mut algorithm,
            BCRYPT_SHA256_ALGORITHM,
            PCWSTR::null(),
            BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
        )
    };
    if status.0 < 0 {
        return Err(ParseError::new("could not initialize SHA-256"));
    }
    let mut digest = [0; 32];
    let status = unsafe { BCryptHash(algorithm, None, bytes, &mut digest) };
    let _ = unsafe { BCryptCloseAlgorithmProvider(algorithm, 0) };
    if status.0 < 0 {
        return Err(ParseError::new("could not calculate original file SHA-256"));
    }
    Ok(digest)
}

pub(crate) fn read_verified(path: &str, metadata: &SourceMetadata) -> Result<Vec<u16>, ParseError> {
    let mut file = std::fs::File::open(Path::new(path)).map_err(|_| {
        ParseError::new("original file is unavailable; cached edits are incomplete")
    })?;
    if file.metadata().map(|value| value.len()).ok() != Some(metadata.size) {
        return Err(ParseError::new(
            "original file differs from the cached base; cached edits are incomplete",
        ));
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(metadata.size.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| {
            ParseError::new("could not read original file; cached edits are incomplete")
        })?;
    if bytes.len() as u64 != metadata.size || sha256(&bytes)? != metadata.sha256 {
        return Err(ParseError::new(
            "original file differs from the cached base; cached edits are incomplete",
        ));
    }
    decode(&bytes, metadata.encoding)
}

fn decode(bytes: &[u8], encoding: u8) -> Result<Vec<u16>, ParseError> {
    match encoding {
        1 => {
            if !bytes.is_ascii() {
                return Err(ParseError::new(
                    "ANSI code page is not recorded; cached edits are incomplete",
                ));
            }
            Ok(bytes.iter().copied().map(u16::from).collect())
        }
        2 | 3 => {
            let bytes = if encoding == 2 {
                bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes)
            } else {
                bytes.strip_prefix(&[0xfe, 0xff]).unwrap_or(bytes)
            };
            if bytes.len() % 2 != 0 {
                return Err(ParseError::new("invalid UTF-16 original file"));
            }
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|chunk| {
                    if encoding == 2 {
                        u16::from_le_bytes([chunk[0], chunk[1]])
                    } else {
                        u16::from_be_bytes([chunk[0], chunk[1]])
                    }
                })
                .collect();
            String::from_utf16(&units)
                .map_err(|_| ParseError::new("invalid UTF-16 original file"))?;
            Ok(units)
        }
        4 | 5 => {
            let bytes = if encoding == 4 {
                bytes
                    .strip_prefix(&[0xef, 0xbb, 0xbf])
                    .ok_or(ParseError::new("missing UTF-8 BOM in original file"))?
            } else {
                bytes
            };
            let text = std::str::from_utf8(bytes)
                .map_err(|_| ParseError::new("invalid UTF-8 original file"))?;
            Ok(text.encode_utf16().collect())
        }
        _ => Err(ParseError::new("unsupported original file encoding")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ntest::timeout(2000)]
    fn sha256_matches_a_known_vector() {
        assert_eq!(
            super::sha256(b"abc").unwrap(),
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
                0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
                0xf2, 0x00, 0x15, 0xad,
            ]
        );
    }
}
