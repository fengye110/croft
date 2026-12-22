//! Build provenance embedded in the running binary.
//!
//! `build.rs` generates a fixed-layout payload and writes it to
//! `OUT_DIR/croft_build_section.rs`. On ELF targets the bytes live in their
//! own `.croft.build` section (`#[used]` keeps the static through LTO and
//! `--gc-sections`), so `croft update` can read the remote build time with
//! HTTP Range requests and `--build-info` reads the same local bytes.

#[allow(dead_code)]
pub mod format;

pub use format::{BuildMeta, decode};

include!(concat!(env!("OUT_DIR"), "/croft_build_section.rs"));

/// The metadata of this build, decoded from the section linked into the binary.
pub fn local() -> BuildMeta {
    decode(&CROFT_BUILD_SECTION).expect("embedded .croft.build section is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_meta::format::{
        FORMAT_VERSION, MAGIC, SECTION_LEN, encode, format_beijing, format_utc,
    };

    /// The generated section round-trips and agrees with every compile-time
    /// provenance value `build.rs` emitted.
    #[test]
    fn embedded_section_matches_compile_time_provenance() {
        let meta = local();
        assert_eq!(meta.built, env!("CROFT_BUILD_TIME"));
        assert_eq!(meta.git_short, env!("CROFT_GIT_HASH"));
        assert_eq!(meta.git_full, env!("CROFT_GIT_HASH_FULL"));
        assert_eq!(meta.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(meta.unix_secs.to_string(), env!("CROFT_BUILD_UNIX"));
        assert_eq!(encode(&meta).unwrap().as_slice(), &CROFT_BUILD_SECTION[..]);
        assert_eq!(decode(&CROFT_BUILD_SECTION).unwrap(), meta);
        assert!(!meta.git_short.is_empty());
        assert!(!meta.git_full.is_empty());
    }

    /// Encoding is deterministic and decoding rejects malformed payloads.
    #[test]
    fn format_roundtrip_and_malformed_payloads() {
        let meta = BuildMeta {
            unix_secs: 1_756_000_000,
            built: format_utc(1_756_000_000),
            git_short: String::from("abc1234-dirty"),
            git_full: String::from("0123456789abcdef0123456789abcdef01234567-dirty"),
            version: String::from("0.2.280"),
        };
        assert_eq!(meta.built, "2025-08-24T01:46:40Z");
        let bytes = encode(&meta).unwrap();
        assert_eq!(bytes.len(), SECTION_LEN);
        assert_eq!(&bytes[..8], &MAGIC);
        assert_eq!(
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
            FORMAT_VERSION
        );
        assert_eq!(decode(&bytes).unwrap(), meta);
        // Trailing padding is tolerated for forward-compatible writers.
        let mut padded = bytes.to_vec();
        padded.extend_from_slice(&[0u8; 8]);
        assert_eq!(decode(&padded).unwrap(), meta);
        // A legacy 136-byte payload still decodes, with version unknown.
        let legacy = decode(&bytes[..format::BASE_LEN]).unwrap();
        assert_eq!(legacy.version, "unknown");
        assert_eq!(legacy.unix_secs, meta.unix_secs);
        assert!(
            decode(&bytes[..format::SECTION_LEN - 1])
                .unwrap_err()
                .contains("version field is truncated")
        );

        let mut bad_magic = bytes;
        bad_magic[0] ^= 0xff;
        assert!(decode(&bad_magic).unwrap_err().contains("bad magic"));
        let mut bad_version = bytes;
        bad_version[8..12].copy_from_slice(&2u32.to_le_bytes());
        assert!(decode(&bad_version).unwrap_err().contains("format version"));
        assert!(
            decode(&bytes[..format::BASE_LEN - 1])
                .unwrap_err()
                .contains("truncated")
        );
        let mut bad_time = bytes;
        bad_time[20] = b'9';
        assert!(
            decode(&bad_time)
                .unwrap_err()
                .contains("does not match Unix timestamp")
        );
        let mut bad_hash = bytes;
        bad_hash[40 + 14] = b'y';
        assert!(
            decode(&bad_hash)
                .unwrap_err()
                .contains("after its NUL terminator")
        );

        let mut wrong_time = meta.clone();
        wrong_time.built = String::from("2025-08-24T01:46:41Z");
        assert!(encode(&wrong_time).unwrap_err().contains("does not match"));
        let mut long_hash = meta;
        long_hash.git_short = "x".repeat(49);
        assert!(encode(&long_hash).unwrap_err().contains("longer than"));
    }

    /// UTC and Beijing time formatting handle epoch, leap day, and end-of-year boundaries.
    #[test]
    fn time_formatting_edges() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_utc(1_735_689_599), "2024-12-31T23:59:59Z");
        assert_eq!(format_utc(1_735_689_600), "2025-01-01T00:00:00Z");
        assert_eq!(format_utc(4_102_444_799), "2099-12-31T23:59:59Z");
        assert_eq!(format_beijing(0), "1970-01-01 08:00:00 (+08:00)");
        assert_eq!(
            format_beijing(1_756_000_000),
            "2025-08-24 09:46:40 (+08:00)"
        );
        assert_eq!(
            format_beijing(1_735_689_599),
            "2025-01-01 07:59:59 (+08:00)"
        );
    }
}
