//! Recently opened workspaces for the File menu's Open Recent submenu.
//!
//! The store is `~/.config/croft/recent.json`: local workspace folders,
//! `.code-workspace` files and SSH workspaces, newest first, deduplicated and
//! capped at [`MAX_ENTRIES`]. Writes hold a sibling lock and land through the
//! project's owner-only atomic writer; a store that exists but does not parse
//! is never overwritten by a record or clear.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Most rows the recent list keeps.
pub const MAX_ENTRIES: usize = 30;

/// Current on-disk schema version.
const STORE_VERSION: u32 = 1;

/// One workspace the user opened recently.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecentTarget {
    /// A local workspace folder (the primary root; secondary roots come back
    /// from `workspace_folders.json` when `change_workspace_root` runs).
    Folder { path: PathBuf },
    /// A `.code-workspace` file; reopening parses its folder list again.
    WorkspaceFile { path: PathBuf },
    /// A remote SSH workspace: `croft remote <host> [path]`.
    Ssh {
        host: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
}

/// A stored workspace and the instant it was opened (Unix milliseconds).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentEntry {
    #[serde(flatten)]
    pub target: RecentTarget,
    #[serde(default)]
    pub opened_at_ms: u64,
}

/// The on-disk file.
#[derive(Serialize, Deserialize)]
struct RecentFile {
    #[serde(default = "store_version")]
    version: u32,
    #[serde(default)]
    entries: Vec<RecentEntry>,
}

fn store_version() -> u32 {
    STORE_VERSION
}

/// The real store path: `~/.config/croft/recent.json` (XDG config dir).
pub fn store_path() -> PathBuf {
    crate::paths::config_dir().join("recent.json")
}

/// Wall-clock Unix milliseconds for a fresh open.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// The user's home directory for `~` labels, if the environment names one.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

/// Read the store for display: missing, unreadable or corrupt files read as
/// empty; the result is newest first, deduped and capped.
pub fn load(path: &Path) -> Vec<RecentEntry> {
    load_checked(path).map(normalize).unwrap_or_default()
}

/// Read for a write, refusing a corrupt store instead of overwriting it.
fn load_checked(path: &Path) -> Result<Vec<RecentEntry>, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let file: RecentFile =
        serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))?;
    if file.version > STORE_VERSION {
        return Err(format!(
            "unsupported recent store version {} in {}",
            file.version,
            path.display()
        ));
    }
    Ok(file.entries)
}

/// Record `target` opened now, using the wall clock.
pub fn record(path: &Path, target: RecentTarget) -> Result<Vec<RecentEntry>, String> {
    record_at(path, target, now_ms())
}

/// Record `target` opened at `now_ms`: remove an existing matching row, put
/// the new row at the front, sort newest first, cap at [`MAX_ENTRIES`], and
/// write the store atomically under a sibling lock.
pub fn record_at(
    path: &Path,
    target: RecentTarget,
    now_ms: u64,
) -> Result<Vec<RecentEntry>, String> {
    // An empty remote path means the host's default workspace, the same as
    // an omitted path; store the one spelling so the rows dedupe together.
    let target = match target {
        RecentTarget::Ssh {
            host,
            path: Some(path),
        } if path.is_empty() => RecentTarget::Ssh { host, path: None },
        other => other,
    };
    update(path, |entries| {
        entries.retain(|entry| !same_target(&entry.target, &target));
        entries.insert(
            0,
            RecentEntry {
                target,
                opened_at_ms: now_ms,
            },
        );
    })
}

/// Empty the store (keeping a corrupt store refused, as for a record).
pub fn clear(path: &Path) -> Result<(), String> {
    update(path, |entries| entries.clear()).map(|_| ())
}

/// The shared locked read-modify-write for the recent store. The lock is held
/// across load, mutation, normalize and the atomic replace.
fn update<F>(path: &Path, mutate: F) -> Result<Vec<RecentEntry>, String>
where
    F: FnOnce(&mut Vec<RecentEntry>),
{
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let lock_path = path.with_extension("lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|e| format!("open {}: {e}", lock_path.display()))?;
    lock.lock()
        .map_err(|e| format!("lock {}: {e}", lock_path.display()))?;
    // Held to end of scope; unlock on drop covers every early return.
    let mut entries = load_checked(path)?;
    mutate(&mut entries);
    let entries = normalize(entries);
    let file = RecentFile {
        version: STORE_VERSION,
        entries: entries.clone(),
    };
    let json = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    crate::session_state::write_private_atomically(path, json.as_bytes())
        .map_err(|e| format!("write {}: {e:#}", path.display()))?;
    Ok(entries)
}

/// Sort newest first, drop duplicate targets keeping the newest, cap the list.
fn normalize(mut entries: Vec<RecentEntry>) -> Vec<RecentEntry> {
    entries.sort_by_key(|b| std::cmp::Reverse(b.opened_at_ms));
    let mut out: Vec<RecentEntry> = Vec::with_capacity(entries.len().min(MAX_ENTRIES));
    for entry in entries {
        if out
            .iter()
            .any(|kept| same_target(&kept.target, &entry.target))
        {
            continue;
        }
        out.push(entry);
        if out.len() == MAX_ENTRIES {
            break;
        }
    }
    out
}

/// Whether two targets name the same recent workspace. SSH host aliases match
/// ignoring ASCII case (as the SSH config lookup does); paths stay exact.
fn same_target(a: &RecentTarget, b: &RecentTarget) -> bool {
    match (a, b) {
        (RecentTarget::Folder { path: a }, RecentTarget::Folder { path: b }) => a == b,
        (RecentTarget::WorkspaceFile { path: a }, RecentTarget::WorkspaceFile { path: b }) => {
            a == b
        }
        (
            RecentTarget::Ssh {
                host: host_a,
                path: path_a,
            },
            RecentTarget::Ssh {
                host: host_b,
                path: path_b,
            },
        ) => {
            host_a.eq_ignore_ascii_case(host_b)
                && path_a.as_deref().filter(|p| !p.is_empty())
                    == path_b.as_deref().filter(|p| !p.is_empty())
        }
        _ => false,
    }
}

/// Collapse the local home prefix to `~`.
fn collapse_home(path: &Path, home: Option<&Path>) -> String {
    let Some(home) = home else {
        return path.to_string_lossy().into_owned();
    };
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => String::from("~"),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// The path/body portion of a row's label (without an SSH suffix).
fn label_body(entry: &RecentEntry, home: Option<&Path>) -> String {
    match &entry.target {
        RecentTarget::Folder { path } | RecentTarget::WorkspaceFile { path } => {
            collapse_home(path, home)
        }
        RecentTarget::Ssh {
            path: Some(path), ..
        } if !path.is_empty() => path.clone(),
        RecentTarget::Ssh { .. } => String::new(),
    }
}

/// The `[SSH: host]` tag for a remote row.
fn ssh_tag(entry: &RecentEntry) -> Option<String> {
    match &entry.target {
        RecentTarget::Ssh { host, .. } => Some(format!("[SSH: {host}]")),
        _ => None,
    }
}

/// Display label for a recent row: home collapsed to `~`, SSH targets tagged
/// `[SSH: host]`.
pub fn label(entry: &RecentEntry, home: Option<&Path>) -> String {
    let body = label_body(entry, home);
    match ssh_tag(entry) {
        Some(tag) if body.is_empty() => tag,
        Some(tag) => format!("{body} {tag}"),
        None => body,
    }
}

/// Display label clipped in the middle with `…` to at most `max_cells`
/// terminal cells. For SSH rows the `[SSH: host]` suffix is kept whole when
/// the budget has room for it; the path is clipped instead.
pub fn label_within(entry: &RecentEntry, home: Option<&Path>, max_cells: usize) -> String {
    if max_cells == 0 {
        return String::new();
    }
    let full = label(entry, home);
    if UnicodeWidthStr::width(full.as_str()) <= max_cells {
        return full;
    }
    let body = label_body(entry, home);
    let Some(tag) = ssh_tag(entry) else {
        return clip_middle(&body, max_cells);
    };
    let tag_cells = UnicodeWidthStr::width(tag.as_str());
    if body.is_empty() || max_cells < tag_cells + 2 {
        return clip_middle(format!("{body} {tag}").trim_start(), max_cells);
    }
    let body_cells = max_cells - tag_cells - 1;
    let clipped_body = clip_middle(&body, body_cells);
    if clipped_body.is_empty() {
        clip_middle(&tag, max_cells)
    } else {
        format!("{clipped_body} {tag}")
    }
}

/// Label cell budget for a terminal `width` columns: wide enough for a real
/// path, small enough that the floating submenu does not cover the whole
/// screen. Zero (not laid out yet) uses the full 64.
pub fn label_cells_for_terminal(width: u16) -> usize {
    if width == 0 {
        return 64;
    }
    (width as usize).saturating_sub(32).clamp(20, 64)
}

/// Clip `text` in the middle to at most `max_cells` display cells, replacing
/// the middle with `…`. Keeps roughly half the prefix and half the suffix.
fn clip_middle(text: &str, max_cells: usize) -> String {
    if max_cells == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(text) <= max_cells {
        return text.to_string();
    }
    if max_cells == 1 {
        return String::from("…");
    }
    let budget = max_cells - 1;
    let left_budget = budget / 2;
    let right_budget = budget - left_budget;
    let mut left = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > left_budget {
            break;
        }
        left.push(ch);
        used += w;
    }
    let mut tail: Vec<char> = Vec::new();
    let mut used = 0;
    for ch in text.chars().rev() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > right_budget {
            break;
        }
        tail.push(ch);
        used += w;
    }
    tail.reverse();
    let right: String = tail.into_iter().collect();
    format!("{left}…{right}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &str) -> RecentTarget {
        RecentTarget::Folder {
            path: PathBuf::from(path),
        }
    }

    fn workspace_file(path: &str) -> RecentTarget {
        RecentTarget::WorkspaceFile {
            path: PathBuf::from(path),
        }
    }

    fn ssh(host: &str, path: Option<&str>) -> RecentTarget {
        RecentTarget::Ssh {
            host: host.to_string(),
            path: path.map(str::to_string),
        }
    }

    fn targets(entries: &[RecentEntry]) -> Vec<RecentTarget> {
        entries.iter().map(|e| e.target.clone()).collect()
    }

    #[test]
    fn missing_store_reads_empty() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(load(&tmp.path().join("recent.json")).is_empty());
    }

    #[test]
    fn records_sort_newest_first_and_promote_an_existing_target() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        record_at(&path, folder("/a"), 100).unwrap();
        record_at(&path, folder("/b"), 200).unwrap();
        record_at(&path, folder("/c"), 300).unwrap();
        assert_eq!(
            targets(&load(&path)),
            vec![folder("/c"), folder("/b"), folder("/a")]
        );

        record_at(&path, folder("/a"), 400).unwrap();
        let entries = load(&path);
        assert_eq!(
            targets(&entries),
            vec![folder("/a"), folder("/c"), folder("/b")]
        );
        assert_eq!(entries[0].opened_at_ms, 400);
        assert_eq!(entries.len(), 3, "promotion does not duplicate the row");
    }

    #[test]
    fn a_fresh_row_wins_an_equal_timestamp_tie() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        record_at(&path, folder("/a"), 500).unwrap();
        record_at(&path, folder("/b"), 500).unwrap();
        assert_eq!(targets(&load(&path)), vec![folder("/b"), folder("/a")]);
    }

    #[test]
    fn stores_are_capped_at_max_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        for i in 0..(MAX_ENTRIES + 5) {
            record_at(&path, folder(&format!("/ws/{i:02}")), 1_000 + i as u64).unwrap();
        }
        let entries = load(&path);
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert_eq!(
            entries.first().map(|e| e.target.clone()),
            Some(folder(&format!("/ws/{:02}", MAX_ENTRIES + 4)))
        );
        assert!(
            entries.iter().all(|e| e.target != folder("/ws/00")),
            "the oldest rows fall off the end"
        );
    }

    #[test]
    fn workspace_files_ssh_hosts_and_paths_dedupe_by_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        record_at(&path, ssh("Box", Some("/srv/app")), 100).unwrap();
        record_at(&path, ssh("box", Some("/srv/app")), 200).unwrap();
        record_at(&path, ssh("box", Some("/srv/other")), 300).unwrap();
        record_at(&path, ssh("box", None), 400).unwrap();
        record_at(&path, folder("/srv/app"), 500).unwrap();
        record_at(&path, workspace_file("/srv/app"), 600).unwrap();
        let entries = load(&path);
        assert_eq!(entries.len(), 5, "only the same SSH host+path collapsed");
        assert_eq!(
            targets(&entries),
            vec![
                workspace_file("/srv/app"),
                folder("/srv/app"),
                ssh("box", None),
                ssh("box", Some("/srv/other")),
                ssh("box", Some("/srv/app")),
            ]
        );
    }

    #[test]
    fn corrupt_store_reads_empty_and_is_never_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(load(&path).is_empty());
        assert!(record_at(&path, folder("/a"), 1).is_err());
        assert!(clear(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    }

    #[test]
    fn future_store_versions_read_empty_and_are_never_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        let original =
            r#"{"version":2,"entries":[{"kind":"folder","path":"/a","opened_at_ms":1}]}"#;
        std::fs::write(&path, original).unwrap();
        assert!(load(&path).is_empty());
        assert!(record_at(&path, folder("/b"), 2).is_err());
        assert!(clear(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn an_empty_ssh_path_records_as_no_path_and_dedupes() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        record_at(&path, ssh("box", None), 100).unwrap();
        record_at(&path, ssh("box", Some("")), 200).unwrap();
        record_at(&path, ssh("box", Some("/srv")), 300).unwrap();
        record_at(&path, ssh("box", Some("")), 400).unwrap();
        let entries = load(&path);
        assert_eq!(
            targets(&entries),
            vec![ssh("box", None), ssh("box", Some("/srv"))]
        );
        assert_eq!(entries[0].opened_at_ms, 400);
    }

    #[test]
    fn a_stored_empty_ssh_path_dedupes_with_no_path() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        // An older/hand-edited store may still hold `"path": ""`.
        let stored = r#"{"version":1,"entries":[
            {"kind":"ssh","host":"BOX","path":"","opened_at_ms":100},
            {"kind":"ssh","host":"box","opened_at_ms":200}
        ]}"#;
        std::fs::write(&path, stored).unwrap();
        let entries = load(&path);
        assert_eq!(targets(&entries), vec![ssh("box", None)]);
        assert_eq!(entries[0].opened_at_ms, 200);

        // Recording a pathless launch replaces the empty-path spelling too.
        record_at(&path, ssh("box", Some("")), 300).unwrap();
        let entries = load(&path);
        assert_eq!(targets(&entries), vec![ssh("box", None)]);
        assert_eq!(entries[0].opened_at_ms, 300);
    }

    #[test]
    fn clear_empties_the_store() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("recent.json");
        record_at(&path, folder("/a"), 1).unwrap();
        assert_eq!(load(&path).len(), 1);
        clear(&path).unwrap();
        assert!(load(&path).is_empty());
    }

    #[test]
    fn labels_collapse_home_and_tag_ssh_rows() {
        let home = Path::new("/home/me");
        let folder_entry = RecentEntry {
            target: folder("/home/me/proj"),
            opened_at_ms: 1,
        };
        assert_eq!(label(&folder_entry, Some(home)), "~/proj");
        let home_entry = RecentEntry {
            target: folder("/home/me"),
            opened_at_ms: 1,
        };
        assert_eq!(label(&home_entry, Some(home)), "~");
        let outside = RecentEntry {
            target: folder("/tmp/other"),
            opened_at_ms: 1,
        };
        assert_eq!(label(&outside, Some(home)), "/tmp/other");
        let ws_file = RecentEntry {
            target: workspace_file("/home/me/team.code-workspace"),
            opened_at_ms: 1,
        };
        assert_eq!(label(&ws_file, Some(home)), "~/team.code-workspace");

        let remote = RecentEntry {
            target: ssh("devbox", Some("/srv/app")),
            opened_at_ms: 1,
        };
        assert_eq!(label(&remote, Some(home)), "/srv/app [SSH: devbox]");
        let remote_home = RecentEntry {
            target: ssh("devbox", None),
            opened_at_ms: 1,
        };
        assert_eq!(label(&remote_home, Some(home)), "[SSH: devbox]");
    }

    #[test]
    fn labels_clip_in_the_middle_keeping_ssh_suffix_and_cjk_width() {
        let long = RecentEntry {
            target: ssh("devbox", Some("/very/long/path/to/a/project/named/croft")),
            opened_at_ms: 1,
        };
        let clipped = label_within(&long, None, 36);
        assert!(
            UnicodeWidthStr::width(clipped.as_str()) <= 36,
            "{clipped:?}"
        );
        assert!(clipped.ends_with("[SSH: devbox]"), "{clipped:?}");
        assert!(clipped.contains('…'), "{clipped:?}");
        assert!(clipped.contains("croft"), "{clipped:?}");

        let long_local = RecentEntry {
            target: folder("/home/me/a/b/c/d/e/f/g/h/i/j/k/l/m/n/croft"),
            opened_at_ms: 1,
        };
        let clipped_local = label_within(&long_local, Some(Path::new("/home/me")), 20);
        assert!(
            UnicodeWidthStr::width(clipped_local.as_str()) <= 20,
            "{clipped_local:?}"
        );
        assert!(clipped_local.starts_with("~/"), "{clipped_local:?}");
        assert!(clipped_local.contains('…'), "{clipped_local:?}");
        assert!(clipped_local.ends_with("croft"), "{clipped_local:?}");

        let cjk = RecentEntry {
            target: folder("/tmp/项目/这是一个很长的中文目录名称/子目录"),
            opened_at_ms: 1,
        };
        let clipped_cjk = label_within(&cjk, None, 18);
        assert!(
            UnicodeWidthStr::width(clipped_cjk.as_str()) <= 18,
            "{clipped_cjk:?} has {} cells",
            UnicodeWidthStr::width(clipped_cjk.as_str())
        );
        assert!(clipped_cjk.contains('…'), "{clipped_cjk:?}");
    }

    #[test]
    fn label_budget_scales_with_terminal_width() {
        assert_eq!(label_cells_for_terminal(0), 64);
        assert_eq!(label_cells_for_terminal(140), 64);
        assert_eq!(label_cells_for_terminal(120), 64);
        assert_eq!(label_cells_for_terminal(80), 48);
        assert_eq!(label_cells_for_terminal(60), 28);
        assert_eq!(label_cells_for_terminal(40), 20);
        assert_eq!(label_cells_for_terminal(20), 20);
    }
}
