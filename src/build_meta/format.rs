//! Fixed-layout payload of the `.croft.build` ELF section.
//!
//! Shared by `build.rs`, which encodes it into the binary, and the runtime,
//! which decodes the embedded copy and remote copies read over HTTP Range.
//! This file must stay dependency-free: `build.rs` includes it by path.

/// Name of the read-only ELF section carrying the build metadata.
pub const SECTION_NAME: &str = ".croft.build";
/// Magic bytes at the start of every v1 payload.
pub const MAGIC: [u8; 8] = *b"CROFTMET";
/// Format version understood by this build of croft.
pub const FORMAT_VERSION: u32 = 1;
/// Length of the UTC timestamp text (`YYYY-MM-DDTHH:MM:SSZ`).
pub const UTC_LEN: usize = 20;
/// Bytes reserved for each git hash field, NUL-padded.
pub const GIT_LEN: usize = 48;
/// Offset of the format version (`u32`, little-endian).
pub const VERSION_OFFSET: usize = 8;
/// Offset of the Unix timestamp in seconds (`u64`, little-endian).
pub const UNIX_OFFSET: usize = 12;
/// Offset of the fixed-width UTC timestamp text.
pub const UTC_OFFSET: usize = 20;
/// Offset of the NUL-padded short git hash.
pub const GIT_SHORT_OFFSET: usize = 40;
/// Offset of the NUL-padded full git hash.
pub const GIT_FULL_OFFSET: usize = 88;
/// Length of the legacy v1 prefix, before the crate version field existed.
/// Older croft binaries decode a newer section by ignoring bytes past this.
pub const BASE_LEN: usize = 136;
/// Offset of the NUL-padded crate version string.
pub const APP_VERSION_OFFSET: usize = BASE_LEN;
/// Bytes reserved for the crate version.
pub const APP_VERSION_LEN: usize = 32;
/// Total size of the current payload in bytes.
pub const SECTION_LEN: usize = APP_VERSION_OFFSET + APP_VERSION_LEN;

/// Build provenance stored in the embedded section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildMeta {
    /// Build time as seconds since the Unix epoch.
    pub unix_secs: u64,
    /// Build time as UTC `YYYY-MM-DDTHH:MM:SSZ`.
    pub built: String,
    /// Short git hash, with `-dirty` when applicable, or `unknown`.
    pub git_short: String,
    /// Full git hash, with `-dirty` when applicable, or `unknown`.
    pub git_full: String,
    /// Crate version (`CARGO_PKG_VERSION`), or `unknown` for a legacy section.
    pub version: String,
}

impl BuildMeta {
    /// Whether this build was compiled strictly later than `other`.
    pub fn newer_than(&self, other: &BuildMeta) -> bool {
        self.unix_secs > other.unix_secs
    }
}

/// Format seconds since the Unix epoch as UTC `YYYY-MM-DDTHH:MM:SSZ`.
pub fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    // Howard Hinnant's civil-from-days algorithm, shifted to 1970-01-01.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Seconds Beijing time (UTC+8) is ahead of UTC.
pub const BEIJING_OFFSET_SECS: u64 = 8 * 3600;

/// Format seconds since the Unix epoch as Beijing time
/// `YYYY-MM-DD HH:MM:SS (+08:00)` for user-facing `croft update` output.
///
/// The embedded section itself keeps UTC text plus the Unix timestamp; this
/// conversion happens only when displaying times.
pub fn format_beijing(secs: u64) -> String {
    let utc = format_utc(secs.saturating_add(BEIJING_OFFSET_SECS));
    let stamp = utc.trim_end_matches('Z').replacen('T', " ", 1);
    format!("{stamp} (+08:00)")
}

/// Encode `meta` into the fixed v1 section layout.
pub fn encode(meta: &BuildMeta) -> Result<[u8; SECTION_LEN], String> {
    if meta.built.len() != UTC_LEN || !meta.built.is_ascii() {
        return Err(format!(
            "build time must be {UTC_LEN} ASCII bytes: {:?}",
            meta.built
        ));
    }
    let expected = format_utc(meta.unix_secs);
    if expected != meta.built {
        return Err(format!(
            "build time {:?} does not match Unix timestamp {} ({expected})",
            meta.built, meta.unix_secs
        ));
    }
    let mut out = [0u8; SECTION_LEN];
    out[..MAGIC.len()].copy_from_slice(&MAGIC);
    out[VERSION_OFFSET..VERSION_OFFSET + 4].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
    out[UNIX_OFFSET..UNIX_OFFSET + 8].copy_from_slice(&meta.unix_secs.to_le_bytes());
    out[UTC_OFFSET..UTC_OFFSET + UTC_LEN].copy_from_slice(meta.built.as_bytes());
    write_fixed(
        &mut out[GIT_SHORT_OFFSET..GIT_SHORT_OFFSET + GIT_LEN],
        &meta.git_short,
        "short git hash",
    )?;
    write_fixed(
        &mut out[GIT_FULL_OFFSET..GIT_FULL_OFFSET + GIT_LEN],
        &meta.git_full,
        "full git hash",
    )?;
    if meta.version.is_empty() {
        return Err(String::from("crate version is empty"));
    }
    write_fixed(
        &mut out[APP_VERSION_OFFSET..SECTION_LEN],
        &meta.version,
        "crate version",
    )?;
    Ok(out)
}

/// Decode a payload in the v1 section layout.
///
/// Extra trailing bytes are ignored, so a future compatible writer may pad
/// the section; everything in the fixed prefix is validated.
pub fn decode(bytes: &[u8]) -> Result<BuildMeta, String> {
    if bytes.len() < BASE_LEN {
        return Err(format!(
            "build metadata section is truncated: {} of {BASE_LEN} bytes",
            bytes.len()
        ));
    }
    if bytes[..MAGIC.len()] != MAGIC {
        return Err(String::from("build metadata section has a bad magic"));
    }
    let version = u32::from_le_bytes(
        bytes[VERSION_OFFSET..VERSION_OFFSET + 4]
            .try_into()
            .expect("four bytes"),
    );
    if version != FORMAT_VERSION {
        return Err(format!(
            "unsupported build metadata format version {version}"
        ));
    }
    let unix_secs = u64::from_le_bytes(
        bytes[UNIX_OFFSET..UNIX_OFFSET + 8]
            .try_into()
            .expect("eight bytes"),
    );
    let built = std::str::from_utf8(&bytes[UTC_OFFSET..UTC_OFFSET + UTC_LEN])
        .map_err(|_| String::from("build time is not valid UTF-8"))?
        .to_string();
    let expected = format_utc(unix_secs);
    if built != expected {
        return Err(format!(
            "build time {built:?} does not match Unix timestamp {unix_secs} ({expected})"
        ));
    }
    let git_short = read_fixed(
        &bytes[GIT_SHORT_OFFSET..GIT_SHORT_OFFSET + GIT_LEN],
        "short git hash",
    )?;
    let git_full = read_fixed(
        &bytes[GIT_FULL_OFFSET..GIT_FULL_OFFSET + GIT_LEN],
        "full git hash",
    )?;
    let version = if bytes.len() == BASE_LEN {
        // Section built before the crate version field was added.
        String::from("unknown")
    } else if bytes.len() < SECTION_LEN {
        return Err(format!(
            "build metadata version field is truncated: {} of {SECTION_LEN} bytes",
            bytes.len()
        ));
    } else {
        read_fixed(&bytes[APP_VERSION_OFFSET..SECTION_LEN], "crate version")?
    };
    Ok(BuildMeta {
        unix_secs,
        built,
        git_short,
        git_full,
        version,
    })
}

/// Write `value` into `dst`, zero-padding the remainder.
fn write_fixed(dst: &mut [u8], value: &str, label: &str) -> Result<(), String> {
    let bytes = value.as_bytes();
    if bytes.len() > dst.len() {
        return Err(format!(
            "{label} is {} bytes, longer than the {} byte field",
            bytes.len(),
            dst.len()
        ));
    }
    if bytes.contains(&0) {
        return Err(format!("{label} contains a NUL byte"));
    }
    dst.fill(0);
    dst[..bytes.len()].copy_from_slice(bytes);
    Ok(())
}

/// Read a zero-padded string field.
fn read_fixed(field: &[u8], label: &str) -> Result<String, String> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    if field[end..].iter().any(|&b| b != 0) {
        return Err(format!("{label} has data after its NUL terminator"));
    }
    std::str::from_utf8(&field[..end])
        .map(str::to_string)
        .map_err(|_| format!("{label} is not valid UTF-8"))
}
