//! Explicit `croft update`: read a remote croft ELF's `.croft.build` section
//! with HTTP Range requests, compare its compile time with this binary's, and
//! atomically replace the running executable when the remote build is newer.
//!
//! The check phase fetches four small ranges (ELF header, section header
//! table, `.shstrtab`, `.croft.build`) and never downloads the whole file.
//! Any failure during that phase is reported as `Outcome::RemoteUnavailable`:
//! the command prints why and exits normally without touching the local
//! binary. A full download happens only after a newer remote build is
//! confirmed, and the downloaded file is re-parsed before the atomic rename.
//! The same metadata check feeds the five-minute startup offer and the
//! Settings gear's Update item; the daily GitHub release check is separate.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::build_meta::format::{BASE_LEN, BuildMeta, SECTION_NAME, decode as decode_build_meta};
use crate::update_temp::{create_exclusive_executable, temp_beside};

/// Complete ELF URL checked by `croft update` when no flag or env overrides it.
pub const DEFAULT_URL: &str = "http://192.168.91.75:8080/tools/croft";
/// Environment variable that overrides [`DEFAULT_URL`] (`--url` still wins).
pub const URL_ENV: &str = "CROFT_UPDATE_URL";
/// ELF64 header length.
const ELF_HEADER_LEN: usize = 64;
/// ELF64 section header length.
const ELF_SHDR_LEN: usize = 64;
/// Upper bound on the section header table we are willing to fetch.
const MAX_SHDR_TABLE: u64 = 1024 * 1024;
/// Upper bound on the section-name string table.
const MAX_SHSTRTAB: u64 = 1024 * 1024;
/// Upper bound on the `.croft.build` section.
const MAX_META_SECTION: u64 = 4096;
/// Upper bound on `e_shnum`; real croft binaries have a few dozen sections.
const MAX_SECTIONS: u64 = 4096;
/// Metadata requests must finish promptly.
const METADATA_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const METADATA_READ_TIMEOUT: Duration = Duration::from_secs(10);
const METADATA_TOTAL_TIMEOUT: Duration = Duration::from_secs(20);
/// Downloads are larger, so only connection and idle-read timeouts apply.
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: u32 = 5;
/// Minimum byte step between progress callbacks during a download.
const DOWNLOAD_PROGRESS_STEP: u64 = 256 * 1024;

/// What `croft update` was asked to do.
#[derive(Debug)]
pub struct UpdateOptions {
    pub url: String,
    pub target: PathBuf,
    pub check: bool,
    pub force: bool,
}

/// Result of one `croft update` invocation. Every variant except a returned
/// `Err` is a normal exit (status 0).
#[derive(Debug)]
pub enum Outcome {
    /// The check phase failed; the local binary was not touched.
    RemoteUnavailable { local: BuildMeta, reason: String },
    /// `--check`: both build times were read; nothing was downloaded.
    Checked {
        local: BuildMeta,
        remote: BuildMeta,
        newer: bool,
    },
    /// Remote build is not strictly newer than local and `--force` was not set.
    UpToDate { local: BuildMeta, remote: BuildMeta },
    /// The target was atomically replaced with the downloaded binary.
    Updated {
        local: BuildMeta,
        remote: BuildMeta,
        target: PathBuf,
    },
    /// The remote binary changed while downloading and is no longer newer;
    /// the downloaded temp file was removed and the target left alone.
    ChangedDuringDownload { local: BuildMeta, remote: BuildMeta },
}

/// Parsed metadata plus the exact ELF size seen during the Range check.
#[derive(Debug)]
struct RemoteElf {
    meta: BuildMeta,
    total_size: u64,
}

/// A parsed ELF64 header, with all bounds the section walk relies on.
#[derive(Debug, Clone, Copy)]
struct ElfHeader {
    shoff: u64,
    shnum: u64,
    shentsize: u64,
    shstrndx: u64,
    total: u64,
}

/// The section header fields the metadata walk needs.
#[derive(Debug, Clone, Copy)]
struct Section {
    name_index: u32,
    sh_type: u32,
    offset: u64,
    size: u64,
}

/// A parsed `Content-Range` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ContentRange {
    start: u64,
    end: u64,
    total: Option<u64>,
}

/// Validate an update URL as an http(s) URL with a host.
pub fn validate_url(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    let url = url::Url::parse(trimmed).map_err(|e| format!("invalid update URL: {e}"))?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(format!(
                "invalid update URL: unsupported scheme {other:?} (use http or https)"
            ));
        }
    }
    if url.host_str().is_none() {
        return Err(String::from("invalid update URL: missing host"));
    }
    Ok(())
}

/// Resolve this process's actual executable path, following symlinks.
///
/// Replacing the real file keeps a symlink on PATH pointing at the updated
/// binary while satisfying "replace in place" for the running executable.
pub fn running_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("resolving the running croft executable: {e}"))?;
    std::fs::canonicalize(&exe)
        .map_err(|e| format!("resolving {} to its real path: {e}", exe.display()))
}

/// Run the update flow against `options.target` without progress reporting.
///
/// Errs only for fatal problems (bad URL, target write failure, download
/// failure, corrupted downloaded file). Remote check failures are returned
/// as [`Outcome::RemoteUnavailable`] so the CLI exits normally.
#[cfg(test)]
pub fn run_update(options: &UpdateOptions) -> Result<Outcome, String> {
    let mut ignore = |_: u64, _: u64| {};
    run_update_with_progress(options, &mut ignore)
}

/// Run the update flow against `options.target`, calling `progress` with
/// `(downloaded, total)` for the full download. The callback runs only when
/// an update is actually downloaded, starting at `0` and ending at `total`.
///
/// Errs only for fatal problems (bad URL, target write failure, download
/// failure, corrupted downloaded file). Remote check failures are returned
/// as [`Outcome::RemoteUnavailable`] so the CLI exits normally.
pub fn run_update_with_progress<F: FnMut(u64, u64)>(
    options: &UpdateOptions,
    progress: &mut F,
) -> Result<Outcome, String> {
    validate_url(&options.url)?;
    let local = crate::build_meta::local();
    let remote_elf = match fetch_remote_elf(&options.url) {
        Ok(elf) => elf,
        Err(reason) => return Ok(Outcome::RemoteUnavailable { local, reason }),
    };
    let remote = remote_elf.meta.clone();
    let newer = remote.newer_than(&local);
    if options.check {
        return Ok(Outcome::Checked {
            local,
            remote,
            newer,
        });
    }
    if !newer && !options.force {
        return Ok(Outcome::UpToDate { local, remote });
    }
    match download_and_replace(
        &options.url,
        &options.target,
        &local,
        options.force,
        remote_elf.total_size,
        progress,
    )? {
        DownloadOutcome::Replaced(meta) => Ok(Outcome::Updated {
            local,
            remote: meta,
            target: options.target.clone(),
        }),
        DownloadOutcome::Changed(meta) => Ok(Outcome::ChangedDuringDownload {
            local,
            remote: meta,
        }),
    }
}

/// A newer remote ELF offered by [`check_remote_update`] for the startup popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteUpdateOffer {
    pub url: String,
    pub meta: BuildMeta,
}

/// Resolve the update URL from an explicit flag, then `CROFT_UPDATE_URL`,
/// then [`DEFAULT_URL`]. Empty or whitespace-only values fall through.
pub fn resolve_url(flag: Option<&str>, env_value: Option<&str>) -> String {
    let pick = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    pick(flag)
        .or_else(|| pick(env_value))
        .unwrap_or_else(|| DEFAULT_URL.to_string())
}

/// Resolve the remote update URL from an explicit flag, then
/// `CROFT_UPDATE_URL`, then [`DEFAULT_URL`].
pub fn configured_url(flag: Option<&str>) -> String {
    let env_value = std::env::var(URL_ENV).ok();
    resolve_url(flag, env_value.as_deref())
}

/// Check the configured URL once without downloading the binary. Returns
/// `Ok(Some(offer))` only when the remote build is valid and strictly newer.
pub fn check_remote_update(url: &str) -> Result<Option<RemoteUpdateOffer>, String> {
    validate_url(url)?;
    let local = crate::build_meta::local();
    let remote = fetch_remote_elf(url)?.meta;
    if remote.newer_than(&local) {
        Ok(Some(RemoteUpdateOffer {
            url: url.to_string(),
            meta: remote,
        }))
    } else {
        Ok(None)
    }
}

/// Outcome of the full download plus verified replacement step.
enum DownloadOutcome {
    Replaced(BuildMeta),
    Changed(BuildMeta),
}

/// Build an HTTP agent for the small Range requests.
fn metadata_agent(url: &str) -> ureq::Agent {
    crate::net::builder(url)
        .timeout_connect(METADATA_CONNECT_TIMEOUT)
        .timeout_read(METADATA_READ_TIMEOUT)
        .timeout(METADATA_TOTAL_TIMEOUT)
        .redirects(MAX_REDIRECTS)
        .http_status_as_error(false)
        .build()
}

/// Build an HTTP agent for the streaming full download.
fn download_agent(url: &str) -> ureq::Agent {
    crate::net::builder(url)
        .timeout_connect(DOWNLOAD_CONNECT_TIMEOUT)
        .timeout_read(DOWNLOAD_READ_TIMEOUT)
        .redirects(MAX_REDIRECTS)
        .http_status_as_error(false)
        .build()
}

/// Client for HTTP byte ranges on one URL, enforcing 206 and `Content-Range`.
struct RangeClient<'a> {
    agent: &'a ureq::Agent,
    url: &'a str,
}

impl RangeClient<'_> {
    /// Fetch `bytes=start-end` and return the body plus the file's total size.
    ///
    /// When `expected_total` is set, the response's total must match it so a
    /// file changing between requests is rejected instead of mixed.
    fn fetch(
        &self,
        start: u64,
        end: u64,
        expected_total: Option<u64>,
    ) -> Result<(Vec<u8>, u64), String> {
        if end < start {
            return Err(format!("invalid byte range {start}-{end}"));
        }
        let len = end
            .checked_sub(start)
            .and_then(|d| d.checked_add(1))
            .ok_or_else(|| String::from("byte range overflows"))?;
        let range_header = format!("bytes={start}-{end}");
        let resp = self
            .agent
            .get(self.url)
            .header("Range", range_header.as_str())
            .call()
            .map_err(|e| crate::net::describe(&e))?;
        let status = resp.status().as_u16();
        if status == 200 {
            return Err(String::from(
                "server ignored Range (HTTP 200); refusing to download the whole file",
            ));
        }
        if status != 206 {
            return Err(format!("HTTP {status}"));
        }
        let raw = resp
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| String::from("206 response is missing Content-Range"))?;
        let parsed = parse_content_range(raw)?;
        if parsed.start != start || parsed.end != end {
            return Err(format!(
                "Content-Range {raw:?} does not match requested bytes={start}-{end}"
            ));
        }
        let total = parsed
            .total
            .ok_or_else(|| String::from("Content-Range does not give the file size"))?;
        if total <= end {
            return Err(format!(
                "Content-Range total {total} does not cover bytes={start}-{end}"
            ));
        }
        if let Some(expected) = expected_total
            && total != expected
        {
            return Err(format!(
                "remote file size changed during the check (from {expected} to {total})"
            ));
        }
        let body = crate::net::read_capped(resp.into_body().into_reader(), len).map_err(|e| {
            if crate::net::too_large(&e) {
                format!("Range response exceeded the requested {len} bytes")
            } else {
                format!("reading Range response: {e}")
            }
        })?;
        if body.len() as u64 != len {
            return Err(format!(
                "truncated Range response: got {} of {len} bytes",
                body.len()
            ));
        }
        Ok((body, total))
    }
}

/// Fetch and parse the remote ELF's `.croft.build` metadata using only ranges.
fn fetch_remote_elf(url: &str) -> Result<RemoteElf, String> {
    let agent = metadata_agent(url);
    let client = RangeClient { agent: &agent, url };
    let (header_bytes, total) = client.fetch(0, (ELF_HEADER_LEN - 1) as u64, None)?;
    let header = parse_elf_header(&header_bytes, total)?;
    let table_len = header
        .shnum
        .checked_mul(header.shentsize)
        .ok_or_else(|| String::from("ELF section header table size overflows"))?;
    let table_end = header
        .shoff
        .checked_add(table_len)
        .and_then(|e| e.checked_sub(1))
        .ok_or_else(|| String::from("ELF section header table range overflows"))?;
    let (table_bytes, _) = client.fetch(header.shoff, table_end, Some(total))?;
    let sections = parse_section_table(&table_bytes, &header)?;
    let shstr_sec = shstrtab_section(&sections, &header)?;
    let shstr_end = shstr_sec
        .offset
        .checked_add(shstr_sec.size)
        .and_then(|e| e.checked_sub(1))
        .ok_or_else(|| String::from("ELF .shstrtab range overflows"))?;
    let (shstr, _) = client.fetch(shstr_sec.offset, shstr_end, Some(total))?;
    let meta_sec = find_metadata_section(&sections, &shstr)?;
    let meta_end = meta_sec
        .offset
        .checked_add(meta_sec.size)
        .and_then(|e| e.checked_sub(1))
        .ok_or_else(|| String::from("ELF .croft.build range overflows"))?;
    let (meta_bytes, _) = client.fetch(meta_sec.offset, meta_end, Some(total))?;
    let meta = parse_meta_section(&meta_sec, &meta_bytes)?;
    Ok(RemoteElf {
        meta,
        total_size: total,
    })
}

/// Parse a `Content-Range: bytes start-end/total` (or `/*`) header value.
fn parse_content_range(raw: &str) -> Result<ContentRange, String> {
    let invalid = || format!("invalid Content-Range header {raw:?}");
    let (unit, rest) = raw.trim().split_once(' ').ok_or_else(invalid)?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return Err(invalid());
    }
    let (range_part, total_part) = rest.split_once('/').ok_or_else(invalid)?;
    let (start_part, end_part) = range_part.split_once('-').ok_or_else(invalid)?;
    let start = start_part.parse::<u64>().map_err(|_| invalid())?;
    let end = end_part.parse::<u64>().map_err(|_| invalid())?;
    if end < start {
        return Err(invalid());
    }
    let total = if total_part == "*" {
        None
    } else {
        Some(total_part.parse::<u64>().map_err(|_| invalid())?)
    };
    Ok(ContentRange { start, end, total })
}

/// Read a little-endian `u16` at `offset` with bounds checking.
fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| String::from("ELF field is outside the header"))?;
    Ok(u16::from_le_bytes(slice.try_into().expect("two bytes")))
}

/// Read a little-endian `u32` at `offset` with bounds checking.
fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| String::from("ELF field is outside the header"))?;
    Ok(u32::from_le_bytes(slice.try_into().expect("four bytes")))
}

/// Read a little-endian `u64` at `offset` with bounds checking.
fn read_u64_le(bytes: &[u8], offset: usize) -> Result<u64, String> {
    let slice = bytes
        .get(offset..offset + 8)
        .ok_or_else(|| String::from("ELF field is outside the header"))?;
    Ok(u64::from_le_bytes(slice.try_into().expect("eight bytes")))
}

/// ELF `e_machine` value for the architecture this croft was built for.
fn current_elf_machine() -> Option<u16> {
    if cfg!(target_arch = "x86_64") {
        Some(62)
    } else if cfg!(target_arch = "aarch64") {
        Some(183)
    } else if cfg!(target_arch = "riscv64") {
        Some(243)
    } else if cfg!(target_arch = "powerpc64") {
        Some(21)
    } else if cfg!(target_arch = "s390x") {
        Some(22)
    } else {
        None
    }
}

/// Validate an ELF64 little-endian header and its section table bounds.
fn parse_elf_header(bytes: &[u8], total: u64) -> Result<ElfHeader, String> {
    if bytes.len() < ELF_HEADER_LEN {
        return Err(format!(
            "ELF header is truncated: {} of {ELF_HEADER_LEN} bytes",
            bytes.len()
        ));
    }
    if bytes[..4] != [0x7f, b'E', b'L', b'F'] {
        return Err(String::from("not an ELF file (bad magic)"));
    }
    if bytes[4] != 2 {
        return Err(String::from("not a 64-bit ELF file (ELFCLASS64 required)"));
    }
    if bytes[5] != 1 {
        return Err(String::from(
            "not a little-endian ELF file (ELFDATA2LSB required)",
        ));
    }
    if bytes[6] != 1 {
        return Err(String::from("unsupported ELF identification version"));
    }
    let e_type = read_u16_le(bytes, 16)?;
    if !matches!(e_type, 2 | 3) {
        return Err(format!("unsupported ELF file type {e_type}"));
    }
    let machine = read_u16_le(bytes, 18)?;
    if let Some(expected) = current_elf_machine()
        && machine != expected
    {
        return Err(format!(
            "ELF machine {machine} does not match this croft build ({expected})"
        ));
    }
    if read_u32_le(bytes, 20)? != 1 {
        return Err(String::from("unsupported ELF version"));
    }
    if read_u16_le(bytes, 52)? as usize != ELF_HEADER_LEN {
        return Err(String::from("unexpected ELF header size"));
    }
    let shentsize = read_u16_le(bytes, 58)? as u64;
    if shentsize as usize != ELF_SHDR_LEN {
        return Err(format!("unsupported ELF section header size {shentsize}"));
    }
    let shoff = read_u64_le(bytes, 40)?;
    let shnum = read_u16_le(bytes, 60)? as u64;
    let shstrndx = read_u16_le(bytes, 62)? as u64;
    if shoff == 0 || shnum == 0 {
        return Err(String::from("ELF file has no section header table"));
    }
    if shnum > MAX_SECTIONS {
        return Err(format!("ELF has too many section headers ({shnum})"));
    }
    if shstrndx == 0 || shstrndx == 0xffff || shstrndx >= shnum {
        return Err(format!(
            "unsupported ELF section name table index {shstrndx}"
        ));
    }
    let table_len = shnum
        .checked_mul(shentsize)
        .ok_or_else(|| String::from("ELF section header table size overflows"))?;
    if table_len > MAX_SHDR_TABLE {
        return Err(format!(
            "ELF section header table is too large ({table_len} bytes)"
        ));
    }
    let table_end = shoff
        .checked_add(table_len)
        .ok_or_else(|| String::from("ELF section header table range overflows"))?;
    if table_end > total {
        return Err(String::from("ELF section header table is outside the file"));
    }
    Ok(ElfHeader {
        shoff,
        shnum,
        shentsize,
        shstrndx,
        total,
    })
}

/// Parse the section header table and validate every file-backed section's range.
fn parse_section_table(table: &[u8], header: &ElfHeader) -> Result<Vec<Section>, String> {
    let expected = header
        .shnum
        .checked_mul(header.shentsize)
        .ok_or_else(|| String::from("ELF section header table size overflows"))?;
    if table.len() as u64 != expected {
        return Err(format!(
            "ELF section header table is truncated: got {} of {expected} bytes",
            table.len()
        ));
    }
    let mut sections = Vec::with_capacity(header.shnum as usize);
    for index in 0..header.shnum {
        let base = (index as usize) * (header.shentsize as usize);
        let entry = &table[base..base + header.shentsize as usize];
        let section = Section {
            name_index: read_u32_le(entry, 0)?,
            sh_type: read_u32_le(entry, 4)?,
            offset: read_u64_le(entry, 24)?,
            size: read_u64_le(entry, 32)?,
        };
        // SHT_NOBITS (8) occupies no bytes in the file.
        if section.sh_type != 8 {
            let end = section
                .offset
                .checked_add(section.size)
                .ok_or_else(|| format!("ELF section {index} range overflows"))?;
            if section.offset > header.total || end > header.total {
                return Err(format!("ELF section {index} is outside the file"));
            }
        }
        sections.push(section);
    }
    Ok(sections)
}

/// Find and validate the `.shstrtab` section named by the ELF header.
fn shstrtab_section(sections: &[Section], header: &ElfHeader) -> Result<Section, String> {
    let section = sections
        .get(header.shstrndx as usize)
        .ok_or_else(|| String::from("ELF section name table index is out of range"))?;
    if section.sh_type != 3 {
        return Err(String::from("ELF section name table is not SHT_STRTAB"));
    }
    if section.size == 0 {
        return Err(String::from("ELF section name table is empty"));
    }
    if section.size > MAX_SHSTRTAB {
        return Err(format!(
            "ELF section name table is too large ({} bytes)",
            section.size
        ));
    }
    let end = section
        .offset
        .checked_add(section.size)
        .ok_or_else(|| String::from("ELF .shstrtab range overflows"))?;
    if end > header.total {
        return Err(String::from("ELF .shstrtab is outside the file"));
    }
    Ok(*section)
}

/// Read a NUL-terminated section name from `.shstrtab`.
fn section_name(shstr: &[u8], index: u32) -> Result<String, String> {
    let start = index as usize;
    if start >= shstr.len() {
        return Err(format!("section name offset {index} is outside .shstrtab"));
    }
    let rest = &shstr[start..];
    let Some(end) = rest.iter().position(|&b| b == 0) else {
        return Err(String::from("unterminated section name in .shstrtab"));
    };
    std::str::from_utf8(&rest[..end])
        .map(str::to_string)
        .map_err(|_| String::from("section name in .shstrtab is not valid UTF-8"))
}

/// Locate the single `.croft.build` PROGBITS section and enforce size bounds.
fn find_metadata_section(sections: &[Section], shstr: &[u8]) -> Result<Section, String> {
    let mut found = None;
    for section in sections.iter().skip(1) {
        let name = section_name(shstr, section.name_index)?;
        if name == SECTION_NAME {
            if found.is_some() {
                return Err(format!("ELF has multiple {SECTION_NAME} sections"));
            }
            found = Some(*section);
        }
    }
    let Some(section) = found else {
        return Err(format!("ELF file has no {SECTION_NAME} section"));
    };
    if section.sh_type != 1 {
        return Err(format!("{SECTION_NAME} is not a PROGBITS section"));
    }
    if section.size < BASE_LEN as u64 {
        return Err(format!(
            "{SECTION_NAME} section is too small ({} bytes)",
            section.size
        ));
    }
    if section.size > MAX_META_SECTION {
        return Err(format!(
            "{SECTION_NAME} section is too large ({} bytes)",
            section.size
        ));
    }
    Ok(section)
}

/// Decode fetched `.croft.build` bytes and check the fetched length matches.
fn parse_meta_section(section: &Section, bytes: &[u8]) -> Result<BuildMeta, String> {
    if bytes.len() as u64 != section.size {
        return Err(format!(
            "short read of {SECTION_NAME} section: got {} of {} bytes",
            bytes.len(),
            section.size
        ));
    }
    decode_build_meta(bytes).map_err(|e| format!("invalid {SECTION_NAME} section: {e}"))
}

/// Read a region from an open local file at an absolute offset.
fn read_at(file: &mut File, offset: u64, len: u64) -> Result<Vec<u8>, String> {
    let len = usize::try_from(len).map_err(|_| String::from("ELF region is too large"))?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| format!("seeking in file: {e}"))?;
    let mut bytes = vec![0u8; len];
    file.read_exact(&mut bytes)
        .map_err(|e| format!("truncated ELF file: {e}"))?;
    Ok(bytes)
}

/// Parse `.croft.build` from a complete local ELF file.
fn read_meta_from_file(path: &Path) -> Result<BuildMeta, String> {
    let mut file = File::open(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let total = file
        .metadata()
        .map_err(|e| format!("reading {} metadata: {e}", path.display()))?
        .len();
    if total < ELF_HEADER_LEN as u64 {
        return Err(String::from("ELF file is too small for its header"));
    }
    let header_bytes = read_at(&mut file, 0, ELF_HEADER_LEN as u64)?;
    let header = parse_elf_header(&header_bytes, total)?;
    let table_len = header
        .shnum
        .checked_mul(header.shentsize)
        .ok_or_else(|| String::from("ELF section header table size overflows"))?;
    let table_bytes = read_at(&mut file, header.shoff, table_len)?;
    let sections = parse_section_table(&table_bytes, &header)?;
    let shstr_sec = shstrtab_section(&sections, &header)?;
    let shstr = read_at(&mut file, shstr_sec.offset, shstr_sec.size)?;
    let meta_sec = find_metadata_section(&sections, &shstr)?;
    let meta_bytes = read_at(&mut file, meta_sec.offset, meta_sec.size)?;
    parse_meta_section(&meta_sec, &meta_bytes)
}

/// Stream the full remote file into `file`, enforcing the checked file size
/// and reporting progress for each chunk milestone.
fn download_into(
    url: &str,
    expected_total: u64,
    file: &mut File,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    let agent = download_agent(url);
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("download failed: {}", crate::net::describe(&e)))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("download failed: HTTP {status}"));
    }
    if let Some(len) = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        && len != expected_total
    {
        return Err(format!(
            "remote file size changed while downloading (expected {expected_total}, got {len})"
        ));
    }
    let mut reader = resp.into_body().into_reader();
    let mut buf = [0u8; 64 * 1024];
    let mut copied = 0u64;
    let mut reported = 0u64;
    progress(0, expected_total);
    loop {
        let remaining = expected_total.saturating_add(1).saturating_sub(copied);
        if remaining == 0 {
            break;
        }
        let limit = buf
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        let read = reader
            .read(&mut buf[..limit])
            .map_err(|e| format!("download failed: {e}"))?;
        if read == 0 {
            break;
        }
        copied += read as u64;
        if copied > expected_total {
            return Err(format!(
                "remote file size changed while downloading (expected {expected_total}, got more)"
            ));
        }
        file.write_all(&buf[..read])
            .map_err(|e| format!("download failed: {e}"))?;
        if copied == expected_total || copied.saturating_sub(reported) >= DOWNLOAD_PROGRESS_STEP {
            progress(copied, expected_total);
            reported = copied;
        }
    }
    if copied != expected_total {
        return Err(format!(
            "remote file size changed while downloading (expected {expected_total}, read {copied})"
        ));
    }
    if reported != copied {
        progress(copied, expected_total);
    }
    Ok(())
}

/// Download the remote binary into a same-directory temp file, re-validate it,
/// then fsync and atomically rename it over `target`.
///
/// The temp file is created exclusively (`create_new`), so a pre-planted
/// symlink at the name is refused rather than followed. On any error the temp
/// file is removed and the original target is untouched.
fn download_and_replace(
    url: &str,
    target: &Path,
    local: &BuildMeta,
    force: bool,
    expected_total: u64,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<DownloadOutcome, String> {
    let metadata = std::fs::metadata(target)
        .map_err(|e| format!("cannot inspect {}: {e}", target.display()))?;
    if !metadata.is_file() {
        return Err(format!(
            "update target {} is not a regular file",
            target.display()
        ));
    }
    let Some(dir) = target.parent() else {
        return Err(format!(
            "update target {} has no parent directory",
            target.display()
        ));
    };
    let tmp = temp_beside(dir);
    let mut file = create_exclusive_executable(&tmp).map_err(|e| {
        format!(
            "cannot create a temporary file in {}: {e} (croft update does not use sudo; check directory permissions)",
            dir.display()
        )
    })?;
    let tmp_for_cleanup = tmp.clone();
    let result = (move || -> Result<DownloadOutcome, String> {
        download_into(url, expected_total, &mut file, progress)?;
        file.sync_all()
            .map_err(|e| format!("syncing {}: {e}", tmp.display()))?;
        drop(file);
        let meta = read_meta_from_file(&tmp)
            .map_err(|e| format!("downloaded file is not a valid croft binary: {e}"))?;
        if !force && !meta.newer_than(local) {
            let _ = std::fs::remove_file(&tmp);
            return Ok(DownloadOutcome::Changed(meta));
        }
        std::fs::rename(&tmp, target)
            .map_err(|e| format!("cannot replace {}: {e}", target.display()))?;
        Ok(DownloadOutcome::Replaced(meta))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_for_cleanup);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_meta::format::{
        APP_VERSION_LEN, APP_VERSION_OFFSET, BASE_LEN, FORMAT_VERSION, GIT_FULL_OFFSET, GIT_LEN,
        GIT_SHORT_OFFSET, MAGIC, SECTION_LEN, SECTION_NAME, UNIX_OFFSET, UTC_LEN, UTC_OFFSET,
        VERSION_OFFSET, encode, format_utc,
    };
    use std::io::Write;
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    const SHSTRTAB: &[u8] = b"\0.croft.build\0.shstrtab\0";

    fn meta_at(unix_secs: u64) -> BuildMeta {
        BuildMeta {
            unix_secs,
            built: format_utc(unix_secs),
            git_short: String::from("abc1234"),
            git_full: String::from("0123456789abcdef0123456789abcdef01234567"),
            version: String::from("0.2.280"),
        }
    }

    fn put_u16(buf: &mut [u8], offset: usize, value: u16) {
        buf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u32(buf: &mut [u8], offset: usize, value: u32) {
        buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u64(buf: &mut [u8], offset: usize, value: u64) {
        buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn write_shdr(
        buf: &mut [u8],
        offset: usize,
        name: u32,
        sh_type: u32,
        file_offset: u64,
        size: u64,
    ) {
        put_u32(buf, offset, name);
        put_u32(buf, offset + 4, sh_type);
        put_u64(buf, offset + 8, 2);
        put_u64(buf, offset + 24, file_offset);
        put_u64(buf, offset + 32, size);
        put_u64(buf, offset + 48, 1);
    }

    /// Build a minimal ELF64 LE with a `.shstrtab` and (optionally) a
    /// `.croft.build` section whose payload is `meta_payload`.
    ///
    /// The file is padded past the sections so tests can prove the Range
    /// client never requests the whole thing.
    fn synthetic_elf(meta_payload: Option<&[u8]>) -> Vec<u8> {
        let mut file = vec![0u8; ELF_HEADER_LEN];
        let meta_offset = file.len() as u64;
        if let Some(payload) = meta_payload {
            file.extend_from_slice(payload);
        }
        let shstr_offset = file.len() as u64;
        file.extend_from_slice(SHSTRTAB);
        file.extend_from_slice(&vec![0u8; 4096]);
        while file.len() % 8 != 0 {
            file.push(0);
        }
        let shoff = file.len() as u64;
        let shnum = if meta_payload.is_some() {
            3usize
        } else {
            2usize
        };
        file.extend_from_slice(&vec![0u8; shnum * ELF_SHDR_LEN]);

        let shstr_name = 1 + SECTION_NAME.len() + 1;
        let mut shdr = shoff as usize;
        // Section 1: .croft.build (when present).
        if let Some(payload) = meta_payload {
            let shdr_offset = shdr + ELF_SHDR_LEN;
            write_shdr(
                &mut file,
                shdr_offset,
                1,
                1,
                meta_offset,
                payload.len() as u64,
            );
            shdr += ELF_SHDR_LEN;
        }
        // The next section is .shstrtab.
        let shstr_index = if meta_payload.is_some() { 2 } else { 1 };
        write_shdr(
            &mut file,
            shdr + ELF_SHDR_LEN,
            shstr_name as u32,
            3,
            shstr_offset,
            SHSTRTAB.len() as u64,
        );

        file[..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
        file[4] = 2;
        file[5] = 1;
        file[6] = 1;
        put_u16(&mut file, 16, 3); // ET_DYN
        put_u16(&mut file, 18, current_elf_machine().unwrap_or(62));
        put_u32(&mut file, 20, 1);
        put_u64(&mut file, 40, shoff);
        put_u16(&mut file, 52, ELF_HEADER_LEN as u16);
        put_u16(&mut file, 58, ELF_SHDR_LEN as u16);
        put_u16(&mut file, 60, shnum as u16);
        put_u16(&mut file, 62, shstr_index as u16);
        file
    }

    fn elf_with_meta(meta: &BuildMeta) -> Vec<u8> {
        let payload = encode(meta).unwrap();
        synthetic_elf(Some(&payload))
    }

    #[derive(Clone)]
    struct MockConfig {
        range_body: Vec<u8>,
        full_body: Vec<u8>,
        ignore_range: bool,
        status: u16,
        content_range_mismatch: bool,
        drift_total_after_first: bool,
        full_status: u16,
    }

    impl MockConfig {
        fn new(range_body: Vec<u8>) -> Self {
            Self {
                full_body: range_body.clone(),
                range_body,
                ignore_range: false,
                status: 200,
                content_range_mismatch: false,
                drift_total_after_first: false,
                full_status: 200,
            }
        }
    }

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        method: String,
        path: String,
        range: Option<(u64, u64)>,
    }

    struct MockServer {
        addr: SocketAddr,
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
    }

    impl MockServer {
        fn start(config: MockConfig) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let recorded = Arc::clone(&requests);
            std::thread::spawn(move || {
                let mut range_count = 0u64;
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    if handle_mock_connection(stream, &config, &recorded, &mut range_count).is_err()
                    {
                        continue;
                    }
                }
            });
            Self { addr, requests }
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{}", self.addr, path)
        }

        fn requests(&self) -> Vec<RecordedRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    fn parse_request_range(value: &str) -> Option<(u64, u64)> {
        let rest = value.strip_prefix("bytes=")?;
        let (start, end) = rest.split_once('-')?;
        Some((start.parse().ok()?, end.parse().ok()?))
    }

    fn handle_mock_connection(
        mut stream: TcpStream,
        config: &MockConfig,
        recorded: &Arc<Mutex<Vec<RecordedRequest>>>,
        range_count: &mut u64,
    ) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut head = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let n = stream.read(&mut buf)?;
            if n == 0 {
                break;
            }
            head.extend_from_slice(&buf[..n]);
            if head.windows(4).any(|w| w == b"\r\n\r\n") || head.len() > 64 * 1024 {
                break;
            }
        }
        let text = String::from_utf8_lossy(&head);
        let mut lines = text.split("\r\n");
        let first = lines.next().unwrap_or_default();
        let mut parts = first.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let path = parts.next().unwrap_or_default().to_string();
        let mut range = None;
        let mut range_header = false;
        for line in lines {
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("range")
            {
                range_header = true;
                range = parse_request_range(value.trim());
            }
        }
        recorded.lock().unwrap().push(RecordedRequest {
            method,
            path,
            range,
        });
        if config.status != 200 {
            let reply = format!(
                "HTTP/1.1 {} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                config.status
            );
            stream.write_all(reply.as_bytes())?;
            return Ok(());
        }
        if range_header {
            *range_count += 1;
            if config.ignore_range {
                stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\nConnection: close\r\n\r\n",
                )?;
                return Ok(());
            }
            let Some((start, end)) = range else {
                stream.write_all(
                    b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )?;
                return Ok(());
            };
            let body = &config.range_body;
            if start as usize >= body.len() {
                stream.write_all(
                    b"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )?;
                return Ok(());
            }
            let end = end.min(body.len() as u64 - 1);
            let total = if config.drift_total_after_first && *range_count > 1 {
                body.len() as u64 + 1
            } else {
                body.len() as u64
            };
            let slice = &body[start as usize..=end as usize];
            let content_range = if config.content_range_mismatch {
                format!("bytes {}-{}/{}", start + 1, end, total)
            } else {
                format!("bytes {start}-{end}/{total}")
            };
            write!(
                stream,
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: {content_range}\r\nConnection: close\r\n\r\n",
                slice.len()
            )?;
            stream.write_all(slice)?;
        } else {
            if config.full_status != 200 {
                write!(
                    stream,
                    "HTTP/1.1 {} Failed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    config.full_status
                )?;
                return Ok(());
            }
            let body = &config.full_body;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )?;
            stream.write_all(body)?;
        }
        Ok(())
    }

    fn temp_target(dir: &tempfile::TempDir, contents: &[u8]) -> PathBuf {
        let target = dir.path().join("croft");
        std::fs::write(&target, contents).unwrap();
        target
    }

    fn target_dir_entries(dir: &tempfile::TempDir) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Range checking fetches only the four small regions, never the file.
    #[test]
    fn range_check_reads_header_tables_and_section_only() {
        let remote = meta_at(crate::build_meta::local().unix_secs + 100);
        let elf = elf_with_meta(&remote);
        let total = elf.len() as u64;
        let server = MockServer::start(MockConfig::new(elf.clone()));
        let fetched = fetch_remote_elf(&server.url("/tools/croft")).unwrap();
        assert_eq!(fetched.meta, remote);
        assert_eq!(fetched.total_size, total);

        let requests = server.requests();
        assert_eq!(requests.len(), 4, "{requests:?}");
        let mut served = 0u64;
        for request in &requests {
            assert_eq!(request.method, "GET");
            assert_eq!(request.path, "/tools/croft");
            let (start, end) = request
                .range
                .unwrap_or_else(|| panic!("request without Range: {request:?}"));
            let len = end - start + 1;
            assert!(len < total, "request covered the whole file: {request:?}");
            served += len;
        }
        assert!(
            served < total / 2,
            "Range check downloaded {served} of {total} bytes"
        );
    }

    /// A server that ignores Range is rejected before reading a full body.
    #[test]
    fn range_check_rejects_server_ignoring_range() {
        let elf = elf_with_meta(&meta_at(1_756_000_000));
        let mut config = MockConfig::new(elf);
        config.ignore_range = true;
        let server = MockServer::start(config);
        let err = fetch_remote_elf(&server.url("/croft")).unwrap_err();
        assert!(err.contains("ignored Range"), "{err}");
        assert_eq!(server.requests().len(), 1);
    }

    /// HTTP 404 and malformed Content-Range responses are clear errors.
    #[test]
    fn range_check_rejects_http_errors_and_bad_content_range() {
        let elf = elf_with_meta(&meta_at(1_756_000_000));
        let mut config = MockConfig::new(elf.clone());
        config.status = 404;
        let server = MockServer::start(config);
        let err = fetch_remote_elf(&server.url("/croft")).unwrap_err();
        assert!(err.contains("HTTP 404"), "{err}");

        let mut config = MockConfig::new(elf.clone());
        config.content_range_mismatch = true;
        let server = MockServer::start(config);
        let err = fetch_remote_elf(&server.url("/croft")).unwrap_err();
        assert!(err.contains("does not match requested"), "{err}");

        let mut config = MockConfig::new(elf);
        config.drift_total_after_first = true;
        let server = MockServer::start(config);
        let err = fetch_remote_elf(&server.url("/croft")).unwrap_err();
        assert!(err.contains("size changed during the check"), "{err}");
    }

    /// Remote non-ELF bytes and ELFs without `.croft.build` are unavailable.
    #[test]
    fn range_check_rejects_non_elf_and_missing_section() {
        let not_elf = vec![0u8; 256];
        let server = MockServer::start(MockConfig::new(not_elf));
        let err = fetch_remote_elf(&server.url("/croft")).unwrap_err();
        assert!(err.contains("not an ELF file"), "{err}");

        let no_section = synthetic_elf(None);
        let server = MockServer::start(MockConfig::new(no_section));
        let err = fetch_remote_elf(&server.url("/croft")).unwrap_err();
        assert!(err.contains("no .croft.build section"), "{err}");
    }

    #[test]
    fn content_range_parser_accepts_valid_and_rejects_garbage() {
        assert_eq!(
            parse_content_range("bytes 0-63/1234").unwrap(),
            ContentRange {
                start: 0,
                end: 63,
                total: Some(1234)
            }
        );
        assert_eq!(
            parse_content_range("BYTES 10-20/*").unwrap(),
            ContentRange {
                start: 10,
                end: 20,
                total: None
            }
        );
        for raw in [
            "",
            "items 0-1/2",
            "bytes 0/2",
            "bytes 5-1/10",
            "bytes 0-1/x",
            "bytes 0-1",
        ] {
            assert!(parse_content_range(raw).is_err(), "{raw:?}");
        }
    }

    #[test]
    fn elf_header_parser_enforces_format_and_bounds() {
        let elf = elf_with_meta(&meta_at(1_756_000_000));
        let total = elf.len() as u64;
        let header = parse_elf_header(&elf[..ELF_HEADER_LEN], total).unwrap();
        assert_eq!(header.shnum, 3);
        assert_eq!(header.shstrndx, 2);

        assert!(
            parse_elf_header(&elf[..ELF_HEADER_LEN - 1], total)
                .unwrap_err()
                .contains("truncated")
        );
        let mut bad = elf[..ELF_HEADER_LEN].to_vec();
        bad[0] = 0;
        assert!(
            parse_elf_header(&bad, total)
                .unwrap_err()
                .contains("bad magic")
        );
        let mut bad = elf[..ELF_HEADER_LEN].to_vec();
        bad[4] = 1;
        assert!(
            parse_elf_header(&bad, total)
                .unwrap_err()
                .contains("64-bit")
        );
        let mut bad = elf[..ELF_HEADER_LEN].to_vec();
        bad[5] = 2;
        assert!(
            parse_elf_header(&bad, total)
                .unwrap_err()
                .contains("little-endian")
        );
        if let Some(machine) = current_elf_machine() {
            let mut bad = elf[..ELF_HEADER_LEN].to_vec();
            put_u16(&mut bad, 18, machine.wrapping_add(1));
            assert!(
                parse_elf_header(&bad, total)
                    .unwrap_err()
                    .contains("does not match")
            );
        }
        let mut bad = elf[..ELF_HEADER_LEN].to_vec();
        put_u64(&mut bad, 40, total);
        assert!(
            parse_elf_header(&bad, total)
                .unwrap_err()
                .contains("outside the file")
        );
        let mut bad = elf[..ELF_HEADER_LEN].to_vec();
        put_u16(&mut bad, 60, 0);
        assert!(
            parse_elf_header(&bad, total)
                .unwrap_err()
                .contains("no section header table")
        );
        let mut bad = elf[..ELF_HEADER_LEN].to_vec();
        put_u16(&mut bad, 60, 5000);
        assert!(
            parse_elf_header(&bad, total)
                .unwrap_err()
                .contains("too many section headers")
        );
        let mut bad = elf[..ELF_HEADER_LEN].to_vec();
        put_u16(&mut bad, 62, 9);
        assert!(
            parse_elf_header(&bad, total)
                .unwrap_err()
                .contains("section name table index")
        );
        let mut bad = elf[..ELF_HEADER_LEN].to_vec();
        put_u16(&mut bad, 58, 32);
        assert!(
            parse_elf_header(&bad, total)
                .unwrap_err()
                .contains("section header size")
        );
    }

    /// Local re-parsing and the section walk reject corrupt ELFs and payloads.
    #[test]
    fn local_elf_parser_rejects_corruption() {
        let meta = meta_at(1_756_000_000);
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good");
        let elf = elf_with_meta(&meta);
        std::fs::write(&good, &elf).unwrap();
        assert_eq!(read_meta_from_file(&good).unwrap(), meta);

        let tiny = dir.path().join("tiny");
        std::fs::write(&tiny, &elf[..20]).unwrap();
        assert!(
            read_meta_from_file(&tiny)
                .unwrap_err()
                .contains("too small")
        );

        let corrupt_meta = dir.path().join("corrupt-meta");
        let mut bad_payload = encode(&meta).unwrap();
        bad_payload[0] ^= 0xff;
        std::fs::write(&corrupt_meta, synthetic_elf(Some(&bad_payload))).unwrap();
        assert!(
            read_meta_from_file(&corrupt_meta)
                .unwrap_err()
                .contains("bad magic")
        );

        let missing = dir.path().join("missing");
        std::fs::write(&missing, synthetic_elf(None)).unwrap();
        assert!(
            read_meta_from_file(&missing)
                .unwrap_err()
                .contains("no .croft.build section")
        );

        let too_small = dir.path().join("too-small");
        std::fs::write(&too_small, synthetic_elf(Some(&[0u8; 8]))).unwrap();
        assert!(
            read_meta_from_file(&too_small)
                .unwrap_err()
                .contains("too small")
        );

        let mut out_of_bounds = elf.clone();
        let shoff = read_u64_le(&out_of_bounds[..ELF_HEADER_LEN], 40).unwrap() as usize;
        // Section 1 is .croft.build; move its offset past the file.
        put_u64(
            &mut out_of_bounds,
            shoff + ELF_SHDR_LEN + 24,
            elf.len() as u64,
        );
        let bad = dir.path().join("out-of-bounds");
        std::fs::write(&bad, out_of_bounds).unwrap();
        assert!(
            read_meta_from_file(&bad)
                .unwrap_err()
                .contains("outside the file")
        );

        let mut too_large = elf;
        let total = (too_large.len() + 5000) as u64;
        let shoff = read_u64_le(&too_large[..ELF_HEADER_LEN], 40).unwrap() as usize;
        put_u64(&mut too_large, shoff + ELF_SHDR_LEN + 32, 5000);
        too_large.resize(total as usize, 0);
        let large = dir.path().join("too-large");
        std::fs::write(&large, too_large).unwrap();
        assert!(
            read_meta_from_file(&large)
                .unwrap_err()
                .contains("too large")
        );
    }

    #[test]
    fn connection_failure_is_reported() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let err = fetch_remote_elf(&format!("http://{addr}/croft")).unwrap_err();
        assert!(
            err.contains("Connection failed") || err.contains("connect") || err.contains("io:"),
            "{err}"
        );
    }

    /// --check reads both times, reports newer, and never downloads the file.
    #[test]
    fn check_mode_does_not_download_or_modify_target() {
        let local = crate::build_meta::local();
        let remote = meta_at(local.unix_secs + 60);
        let elf = elf_with_meta(&remote);
        let server = MockServer::start(MockConfig::new(elf));
        let dir = tempfile::tempdir().unwrap();
        let target = temp_target(&dir, b"old local binary");
        let options = UpdateOptions {
            url: server.url("/croft"),
            target: target.clone(),
            check: true,
            force: false,
        };
        let outcome = run_update(&options).unwrap();
        match outcome {
            Outcome::Checked {
                local: l,
                remote: r,
                newer,
            } => {
                assert_eq!(l, local);
                assert_eq!(r, remote);
                assert!(newer);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        assert_eq!(std::fs::read(&target).unwrap(), b"old local binary");
        let requests = server.requests();
        assert_eq!(requests.len(), 4);
        assert!(
            requests.iter().all(|r| r.range.is_some()),
            "check mode sent a non-Range request: {requests:?}"
        );
        assert_eq!(target_dir_entries(&dir), vec!["croft"]);
    }

    /// A newer remote build is downloaded, re-validated and replaces the target.
    #[test]
    fn newer_remote_build_replaces_target_atomically() {
        let local = crate::build_meta::local();
        let remote = meta_at(local.unix_secs + 60);
        let elf = elf_with_meta(&remote);
        let server = MockServer::start(MockConfig::new(elf.clone()));
        let dir = tempfile::tempdir().unwrap();
        let target = temp_target(&dir, b"old local binary");
        let options = UpdateOptions {
            url: server.url("/croft"),
            target: target.clone(),
            check: false,
            force: false,
        };
        match run_update(&options).unwrap() {
            Outcome::Updated {
                local: l,
                remote: r,
                target: t,
            } => {
                assert_eq!(l, local);
                assert_eq!(r, remote);
                assert_eq!(t, target);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        assert_eq!(std::fs::read(&target).unwrap(), elf);
        assert_eq!(target_dir_entries(&dir), vec!["croft"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }
        let requests = server.requests();
        let full_requests: Vec<_> = requests.iter().filter(|r| r.range.is_none()).collect();
        assert_eq!(full_requests.len(), 1, "{requests:?}");
        assert_eq!(full_requests[0].path, "/croft");
        assert_eq!(
            requests.iter().filter(|r| r.range.is_some()).count(),
            4,
            "{requests:?}"
        );
    }

    /// Equal or older remote times leave the target alone unless --force.
    #[test]
    fn comparison_is_strictly_newer_and_force_overrides_it() {
        let local = crate::build_meta::local();
        for remote_secs in [local.unix_secs, local.unix_secs.saturating_sub(60)] {
            let remote = meta_at(remote_secs);
            let elf = elf_with_meta(&remote);
            let server = MockServer::start(MockConfig::new(elf.clone()));
            let dir = tempfile::tempdir().unwrap();
            let target = temp_target(&dir, b"unchanged");
            let options = UpdateOptions {
                url: server.url("/croft"),
                target: target.clone(),
                check: false,
                force: false,
            };
            match run_update(&options).unwrap() {
                Outcome::UpToDate {
                    local: l,
                    remote: r,
                } => {
                    assert_eq!(l, local);
                    assert_eq!(r, remote);
                }
                other => panic!("unexpected outcome: {other:?}"),
            }
            assert_eq!(std::fs::read(&target).unwrap(), b"unchanged");
            assert!(
                server.requests().iter().all(|r| r.range.is_some()),
                "up-to-date path downloaded the full file"
            );

            let force_options = UpdateOptions {
                force: true,
                ..options
            };
            match run_update(&force_options).unwrap() {
                Outcome::Updated { remote: r, .. } => assert_eq!(r, remote),
                other => panic!("unexpected forced outcome: {other:?}"),
            }
            assert_eq!(std::fs::read(&target).unwrap(), elf);
        }
    }

    /// If the file changes between the Range check and the full download, the
    /// old build is not installed and the temp file is removed.
    #[test]
    fn changed_remote_binary_is_not_installed() {
        let local = crate::build_meta::local();
        let new_remote = meta_at(local.unix_secs + 60);
        let old_remote = meta_at(local.unix_secs.saturating_sub(60));
        let mut config = MockConfig::new(elf_with_meta(&new_remote));
        config.full_body = elf_with_meta(&old_remote);
        let server = MockServer::start(config);
        let dir = tempfile::tempdir().unwrap();
        let target = temp_target(&dir, b"old target");
        let options = UpdateOptions {
            url: server.url("/croft"),
            target: target.clone(),
            check: false,
            force: false,
        };
        match run_update(&options).unwrap() {
            Outcome::ChangedDuringDownload {
                local: l,
                remote: r,
            } => {
                assert_eq!(l, local);
                assert_eq!(r, old_remote);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        assert_eq!(std::fs::read(&target).unwrap(), b"old target");
        assert_eq!(target_dir_entries(&dir), vec!["croft"]);
    }

    /// Download or reparse failures remove the temp file and keep the target.
    #[test]
    fn failed_download_or_corrupt_download_cleans_up() {
        let local = crate::build_meta::local();
        let remote = meta_at(local.unix_secs + 60);
        let range_elf = elf_with_meta(&remote);

        let mut config = MockConfig::new(range_elf.clone());
        config.full_status = 500;
        let server = MockServer::start(config);
        let dir = tempfile::tempdir().unwrap();
        let target = temp_target(&dir, b"old target");
        let options = UpdateOptions {
            url: server.url("/croft"),
            target: target.clone(),
            check: false,
            force: false,
        };
        let err = run_update(&options).unwrap_err();
        assert!(err.contains("HTTP 500"), "{err}");
        assert_eq!(std::fs::read(&target).unwrap(), b"old target");
        assert_eq!(target_dir_entries(&dir), vec!["croft"]);

        let mut config = MockConfig::new(range_elf.clone());
        config.full_body = vec![0u8; range_elf.len()];
        let server = MockServer::start(config);
        let dir = tempfile::tempdir().unwrap();
        let target = temp_target(&dir, b"old target");
        let options = UpdateOptions {
            url: server.url("/croft"),
            target,
            check: false,
            force: false,
        };
        let err = run_update(&options).unwrap_err();
        assert!(
            err.contains("not a valid croft binary") && err.contains("not an ELF file"),
            "{err}"
        );
        assert_eq!(
            std::fs::read(dir.path().join("croft")).unwrap(),
            b"old target"
        );
        assert_eq!(target_dir_entries(&dir), vec!["croft"]);
    }

    /// Temp creation uses create_new and refuses a pre-planted symlink.
    #[cfg(unix)]
    #[test]
    fn exclusive_temp_file_refuses_planted_symlink() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"do not overwrite").unwrap();
        let planted = dir.path().join(".croft-update-planted");
        symlink(&victim, &planted).unwrap();
        let err = create_exclusive_executable(&planted).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&victim).unwrap(), b"do not overwrite");
        assert!(planted.symlink_metadata().unwrap().file_type().is_symlink());
    }

    /// Unsupported URLs and wrong target types are fatal errors, not silence.
    #[test]
    fn invalid_url_and_bad_target_are_errors() {
        assert!(validate_url("ftp://example.com/croft").is_err());
        assert!(validate_url("not a url").is_err());
        assert!(validate_url("http://127.0.0.1:8080/croft").is_ok());
        let local = crate::build_meta::local();
        let remote = meta_at(local.unix_secs + 60);
        let server = MockServer::start(MockConfig::new(elf_with_meta(&remote)));
        let dir = tempfile::tempdir().unwrap();
        let options = UpdateOptions {
            url: server.url("/croft"),
            target: dir.path().to_path_buf(),
            check: false,
            force: false,
        };
        let err = run_update(&options).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
    }

    // Keep these format constants referenced in tests even when the main
    // parser only needs the decode side.
    #[test]
    fn format_constants_are_stable() {
        assert_eq!(MAGIC, *b"CROFTMET");
        assert_eq!(FORMAT_VERSION, 1);
        assert_eq!(UTC_LEN, 20);
        assert_eq!(VERSION_OFFSET, 8);
        assert_eq!(UNIX_OFFSET, 12);
        assert_eq!(UTC_OFFSET, 20);
        assert_eq!(GIT_SHORT_OFFSET, 40);
        assert_eq!(GIT_FULL_OFFSET, 88);
        assert_eq!(GIT_LEN, 48);
        assert_eq!(BASE_LEN, 136);
        assert_eq!(APP_VERSION_OFFSET, 136);
        assert_eq!(APP_VERSION_LEN, 32);
        assert_eq!(SECTION_LEN, 168);
    }
}
