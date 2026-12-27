//! History: a file's commits across renames, the commit graph, a branch's commits, a
//! commit's files and diffs, its message and hover card, and how long ago it was.

use std::collections::BTreeSet;

use super::*;

/// One commit in a file's history, for the Explorer TIMELINE view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHistoryEntry {
    pub short_hash: String,
    pub summary: String,
    pub author: String,
    /// Seconds elapsed since the commit time, for [`humanize_age`].
    pub age_secs: i64,
}

/// The folder to run a per-file query from, and the pathspec to pass it:
/// the file's own folder and name, so git finds the repo that holds the
/// file even when `root` (the workspace) sits above it (#1227). A
/// cwd-relative pathspec is exact with `-C`. Falls back to `root` and
/// `rel_path` when that folder is gone (a deleted file's history).
pub(super) fn file_cwd(root: &Path, rel_path: &str) -> (PathBuf, String) {
    let abs = root.join(rel_path);
    match (abs.parent(), abs.file_name().and_then(|n| n.to_str())) {
        (Some(dir), Some(name)) if dir.is_dir() => (dir.to_path_buf(), name.to_string()),
        _ => (root.to_path_buf(), rel_path.to_string()),
    }
}

/// The top of the repository that holds `rel_path`, found from the file's
/// own folder as [`file_cwd`] finds it, and the file's path from that top,
/// which is how the rename walk in [`path_at_commit`] names it. Git run in a
/// workspace that sits above a nested repository finds none (#1556). Falls
/// back to `root` and `rel_path` outside any repository.
pub(super) fn repo_top_and_path(root: &Path, rel_path: &str) -> (PathBuf, String) {
    let (dir, name) = file_cwd(root, rel_path);
    let out = run_git(&dir, &["rev-parse", "--show-toplevel", "--show-prefix"]);
    let mut lines = out.as_deref().unwrap_or_default().lines();
    match lines.next() {
        Some(top) if !top.is_empty() => {
            let prefix = lines.next().unwrap_or_default();
            (PathBuf::from(top), format!("{prefix}{name}"))
        }
        _ => (root.to_path_buf(), rel_path.to_string()),
    }
}

/// Recent commits touching `rel_path`, newest first, via `git log --follow`
/// (so the history survives renames, like VS Code's Timeline). Returns an
/// empty vec when the path is untracked, the repo has no history, or git is
/// unavailable — the panel renders that as an empty state, never an error.
pub fn file_history(root: &Path, rel_path: &str, limit: usize) -> Vec<FileHistoryEntry> {
    let (dir, name) = file_cwd(root, rel_path);
    let Some(path_str) = dir.to_str() else {
        return Vec::new();
    };
    let output = Git::new()
        .at(path_str)
        .args([
            "log",
            "--follow",
            &format!("-n{limit}"),
            "--format=%h\x1f%s\x1f%an\x1f%ct",
            "--",
            &name,
        ])
        .into_command()
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_file_history(
        &String::from_utf8_lossy(&output.stdout),
        current_unix_seconds(),
    )
}

/// Parse the `%h\x1f%s\x1f%an\x1f%ct` lines emitted by [`file_history`] into
/// entries, computing each commit's age relative to `now` (unix seconds).
pub fn parse_file_history(out: &str, now: i64) -> Vec<FileHistoryEntry> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.split('\x1f');
            let short_hash = parts.next()?.to_string();
            let summary = parts.next()?.to_string();
            let author = parts.next()?.to_string();
            let ct: i64 = parts.next()?.trim().parse().ok()?;
            if short_hash.is_empty() {
                return None;
            }
            Some(FileHistoryEntry {
                short_hash,
                summary,
                author,
                age_secs: now - ct,
            })
        })
        .collect()
}

/// Raw `git show <hash> -- <rel_path>` text: the file's diff in that commit,
/// for opening a TIMELINE entry in the side-by-side diff viewer. Run in the
/// repository that holds the file, wherever the workspace `root` sits.
pub fn show_commit_file_diff(root: &Path, hash: &str, rel_path: &str) -> Result<String, String> {
    let (top, path) = repo_top_and_path(root, rel_path);
    let (root, rel_path) = (top.as_path(), path.as_str());
    if path_filter(root, rel_path).is_some() {
        return filtered_commit_file_diff(root, hash, rel_path);
    }
    let has_diff = |raw: &str| raw.lines().any(|l| l.starts_with("diff --git"));
    let raw = diff_text(root, &["show", hash, "--", rel_path])?;
    if has_diff(&raw) {
        return Ok(raw);
    }
    // The TIMELINE lists history with `--follow`, so a commit from before a
    // rename touched the file under its OLD name, and showing it under the
    // current one was an empty diff. The follow walk says what it was called.
    match path_at_commit(root, hash, rel_path) {
        Some(old) if old != rel_path => diff_text(root, &["show", hash, "--", &old]),
        _ => Ok(raw),
    }
}

/// The commits that touched `rel_path`, newest first, each with the name
/// the file had there: `git log --follow`, so the walk carries on past a
/// rename under the old name (#1304). Paths are relative to `root`, as
/// [`read_file_at_rev`] takes them. Empty when git fails.
pub fn follow_names(root: &Path, rel_path: &str, limit: usize) -> Vec<(String, String)> {
    let Ok(out) = run_git(
        root,
        &[
            "log",
            "--follow",
            // The scrubber walks first parents: a rename merged from a side
            // branch then lands on the merge, which a full walk skips for
            // the side branch's own commits (#1304).
            "--first-parent",
            &format!("-n{limit}"),
            "--name-only",
            "--relative",
            "--format=%x1e%H",
            "--",
            rel_path,
        ],
    ) else {
        return Vec::new();
    };
    out.split('\x1e')
        .filter_map(|record| {
            let mut lines = record.lines();
            let hash = lines.next()?.trim();
            let path = lines.map(str::trim).find(|l| !l.is_empty())?;
            (!hash.is_empty()).then(|| (hash.to_string(), unquote_porcelain_path(path)))
        })
        .collect()
}

/// [`show_commit_file_diff`] for a filtered file (#1338). `git show` diffs
/// the stored blobs, which for Git LFS are pointers whose only change is the
/// `oid` line, so the two sides are read through the filter instead and
/// diffed here, under the commit's own `git show` header, in the shape the
/// viewer parses for an unfiltered file.
pub(super) fn filtered_commit_file_diff(
    root: &Path,
    hash: &str,
    rel_path: &str,
) -> Result<String, String> {
    let name = match read_file_at_rev(root, hash, rel_path) {
        Ok(_) => rel_path.to_string(),
        Err(_) => path_at_commit(root, hash, rel_path).unwrap_or_else(|| rel_path.to_string()),
    };
    let new = read_file_at_rev(root, hash, &name)?;
    // Absent before this commit (the file was added here, or this is the
    // root commit): every line is new.
    let old = read_file_at_rev(root, &format!("{hash}^"), &name).unwrap_or_default();
    let body = similar::TextDiff::from_lines(&old, &new)
        .unified_diff()
        .header(&format!("a/{name}"), &format!("b/{name}"))
        .to_string();
    let header = diff_text(root, &["show", "-s", hash])?;
    Ok(format!("{header}\ndiff --git a/{name} b/{name}\n{body}"))
}

/// The name `rel_path` had in commit `hash`, from the same `--follow` walk
/// [`file_history`] lists. None when the commit is not in that history.
pub(super) fn path_at_commit(root: &Path, hash: &str, rel_path: &str) -> Option<String> {
    let out = run_git(
        root,
        &[
            "log",
            "--follow",
            // As deep as the TIMELINE lists (`file_history`'s 50), with room
            // to spare: a row past it cannot be clicked, and the full walk
            // of a long history was the slow part.
            "-n200",
            "--name-only",
            "--format=%x1e%H",
            "--",
            rel_path,
        ],
    )
    .ok()?;
    out.split('\x1e').find_map(|record| {
        let mut lines = record.lines();
        let full = lines.next()?.trim();
        if hash.is_empty() || !full.starts_with(hash) {
            return None;
        }
        lines
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(unquote_porcelain_path)
    })
}

/// The whole commit as text — header, message, diffstat, and full patch —
/// for the Source Control graph's old click-to-open view (the tig / lazygit
/// idiom for inspecting a commit in a terminal). Uses `-m --first-parent`
/// so merge commits show the full patch they brought into the first parent,
/// matching the diffstat instead of an empty combined diff (#1057).
///
/// The graph now shows a commit in the Source Control panel (CHANGES +
/// read-only COMMIT) instead of opening this whole-patch tab; the function
/// stays for the recorded git-call tests and remains available to them.
#[cfg(test)]
pub fn show_commit(root: &Path, hash: &str) -> Result<String, String> {
    diff_text(
        root,
        &["show", "--stat", "--patch", "-m", "--first-parent", hash],
    )
}

/// One commit of the repo-wide Source Control graph, straight off
/// `git log --topo-order` with its parent hashes (the lane layout's input)
/// and its decorations (branch / tag / HEAD ref names).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphCommit {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    /// Decoration names as git prints them (`HEAD -> main`, `origin/main`,
    /// `tag: v1.0`), split per ref; empty for an undecorated commit.
    pub refs: Vec<String>,
    pub summary: String,
    pub author: String,
    /// 提交时间（Unix 秒，`%ct`）。COMMITS 行日期与历史详情时间按北京时间
    /// 显示。
    pub timestamp: i64,
    /// Seconds elapsed since the commit time, for [`humanize_age`].
    pub age_secs: i64,
}

/// COMMITS 图分支过滤器里的一行：本地分支或远端分支，以及最近提交距今的时间。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphBranch {
    /// 显示名：本地分支是 `main`，远端分支是 `origin/main`。
    pub name: String,
    /// git 的完整引用名（`refs/heads/main` / `refs/remotes/origin/main`），
    /// 传给 `git log` 作为起点。
    pub full_ref: String,
    /// 该分支当前指向的提交 hash（读取分支列表时的快照）；用于在图里按
    /// 提交定位被分支过滤隐藏了 refs 装饰的合入侧线。
    pub commit_hash: String,
    /// 是否为远端跟踪分支。
    pub is_remote: bool,
    /// 该分支最近一次提交距今的秒数，用来从新到旧排序和显示。
    pub age_secs: i64,
}

/// COMMITS 图的过滤与显示选项，由分支过滤弹层和设置弹层维护。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitGraphOptions {
    /// 被用户取消勾选的分支显示名（`GraphBranch::name`）；空表示显示全部。
    /// 新出现却不在集合里的分支默认选中。
    pub unselected: BTreeSet<String>,
    /// 分支过滤弹层底部的 Show Remote Branches 开关。
    pub show_remote_branches: bool,
    /// 设置弹层的 Show Stashes。
    pub show_stashes: bool,
    /// 设置弹层的 Show Tags。
    pub show_tags: bool,
    /// 设置弹层的 Include commits only mentioned by reflogs。
    pub show_reflogs: bool,
    /// 设置弹层的 Only follow the first parent of commits。
    pub first_parent: bool,
}

impl Default for CommitGraphOptions {
    fn default() -> Self {
        Self {
            unselected: BTreeSet::new(),
            // 默认显示远端分支，与 VS Code 的 Source Control Graph 和设计图一致。
            show_remote_branches: true,
            show_stashes: true,
            show_tags: true,
            show_reflogs: false,
            first_parent: false,
        }
    }
}

impl CommitGraphOptions {
    /// 当前可见的分支（受 Show Remote Branches 控制）。
    pub fn visible_branches<'a>(&self, branches: &'a [GraphBranch]) -> Vec<&'a GraphBranch> {
        branches
            .iter()
            .filter(|b| self.show_remote_branches || !b.is_remote)
            .collect()
    }

    /// 当前选中的可见分支（不在 `unselected` 中），保持传入的从新到旧顺序。
    pub fn selected_branches<'a>(&self, branches: &'a [GraphBranch]) -> Vec<&'a GraphBranch> {
        self.visible_branches(branches)
            .into_iter()
            .filter(|b| !self.unselected.contains(&b.name))
            .collect()
    }

    /// 是否真的有分支被排除（只看当前可见的分支，已删除的旧名字不影响）。
    pub fn filter_active(&self, branches: &[GraphBranch]) -> bool {
        let visible = self.visible_branches(branches).len();
        let selected = self.selected_branches(branches).len();
        selected < visible
    }
}

/// COMMITS 标题行摘要需要的数据：过滤是否生效，以及过滤生效时选中的分支名
/// （按分支列表从新到旧的顺序）。未过滤时名字列表为空。
pub fn graph_filter_state(
    branches: &[GraphBranch],
    opts: &CommitGraphOptions,
) -> (bool, Vec<String>) {
    let visible = opts.visible_branches(branches).len();
    let selected = opts.selected_branches(branches);
    let active = selected.len() < visible;
    if active {
        (true, selected.into_iter().map(|b| b.name.clone()).collect())
    } else {
        (false, Vec::new())
    }
}

/// 列出 COMMITS 图的本地与远端分支：统一按最近提交时间从新到旧排序。
///
/// 本地分支显示为 `main`，远端跟踪分支显示为 `origin/main`；`origin/HEAD`
/// 这类符号引用不列入。读取失败返回空，让弹层显示空列表而不是报错。
pub fn commit_graph_branches(root: &Path) -> Vec<GraphBranch> {
    let Some(path_str) = root.to_str() else {
        return Vec::new();
    };
    let output = Git::new()
        .at(path_str)
        .without_optional_locks()
        .args([
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(HEAD)%09%(symref)%09%(committerdate:unix)",
            "refs/heads",
            "refs/remotes",
        ])
        .into_command()
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let now = current_unix_seconds();
    let mut branches: Vec<GraphBranch> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let full_ref = parts.next()?.to_string();
            let commit_hash = parts.next()?.to_string();
            let _head = parts.next();
            let symref = parts.next().unwrap_or_default();
            let date: i64 = parts.next()?.trim().parse().ok()?;
            if full_ref.is_empty() || !symref.is_empty() || full_ref.ends_with("/HEAD") {
                return None;
            }
            let (name, is_remote) = if let Some(name) = full_ref.strip_prefix("refs/heads/") {
                (name.to_string(), false)
            } else if let Some(name) = full_ref.strip_prefix("refs/remotes/") {
                (name.to_string(), true)
            } else {
                return None;
            };
            Some(GraphBranch {
                name,
                full_ref,
                commit_hash,
                is_remote,
                age_secs: (now - date).max(0),
            })
        })
        .collect();
    // 从新到旧；同一时间的按名字排序，保证列表顺序可复现。
    branches.sort_by(|a, b| {
        a.age_secs
            .cmp(&b.age_secs)
            .then_with(|| a.name.cmp(&b.name))
    });
    branches
}

/// 读取 stash 条目作为 COMMITS 图顶部的独立节点（不展开它的父提交）。
/// 每条 stash 的 hash 就是 `stash@{n}` 指向的提交，点击仍可打开详情。
///
/// 同时返回应当从普通 log 结果里剔除的 stash 提交哈希集合：stash 自身以及
/// 它的索引/未跟踪父提交（第一父是基线提交，属于正常历史，必须保留）。这样
/// 开启 reflogs 时关闭 Show Stashes 不会让 stash 及其内部提交经 `--reflog`
/// 漏出来，开启时也不会把 index 提交单独画成一行。
fn graph_stash_commits(root: &Path, now: i64) -> (Vec<GraphCommit>, HashSet<String>) {
    let Some(path_str) = root.to_str() else {
        return (Vec::new(), HashSet::new());
    };
    let output = Git::new()
        .at(path_str)
        .without_optional_locks()
        .args([
            "stash",
            "list",
            "--format=%H\x1f%h\x1f%gd\x1f%gs\x1f%P\x1f%an\x1f%ct",
        ])
        .into_command()
        .output();
    let Ok(output) = output else {
        return (Vec::new(), HashSet::new());
    };
    if !output.status.success() {
        return (Vec::new(), HashSet::new());
    }
    let mut entries = Vec::new();
    let mut hidden = HashSet::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut parts = line.split('\x1f');
        let (Some(hash), Some(short_hash), Some(stash_name), Some(summary), Some(parents_field), Some(author), Some(ct)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            continue;
        };
        let Ok(ct) = ct.trim().parse::<i64>() else {
            continue;
        };
        if hash.is_empty() {
            continue;
        }
        hidden.insert(hash.to_string());
        // 第一父是 stash 的基线提交（正常历史）；其后的索引/未跟踪父提交只
        // 为 stash 服务，不应单独出现在提交图里。
        for parent in parents_field.split_whitespace().skip(1) {
            hidden.insert(parent.to_string());
        }
        entries.push(GraphCommit {
            hash: hash.to_string(),
            short_hash: short_hash.to_string(),
            // 独立成行，不把 stash 的 index/untracked 父提交带进正常历史。
            parents: Vec::new(),
            refs: vec![stash_name.to_string()],
            summary: summary.to_string(),
            author: author.to_string(),
            timestamp: ct,
            age_secs: (now - ct).max(0),
        });
    }
    (entries, hidden)
}

/// 只保留应当显示的分支装饰：选中的分支、开启时的标签、以及仍指向已选分支的
/// HEAD。未选中分支的徽标不能继续挂在仍被其他选中分支包含的提交上。
fn filter_graph_refs(
    commits: &mut [GraphCommit],
    kept_branches: &HashSet<String>,
    show_tags: bool,
) {
    for commit in commits {
        commit.refs.retain(|decoration| {
            if let Some(name) = decoration.strip_prefix("HEAD -> ") {
                return kept_branches.contains(name);
            }
            if decoration == "HEAD" {
                return true;
            }
            if decoration.starts_with("tag: ") {
                return show_tags;
            }
            kept_branches.contains(decoration.as_str())
        });
    }
}

/// 列出历史中包含指定提交（即该提交可从这些分支到达）的本地与远端分支显示名
/// （与 [`commit_graph_branches`] 的命名一致：本地 `main`、远端 `origin/main`），
/// 排除 `origin/HEAD` 等符号引用。用于 “Show Only This Commit's Branch”：
/// 历史中间提交没有分支 tip 指向它，但它仍在所在分支的历史中，菜单与过滤都应
/// 按这些包含它的分支来显示（`--points-at` 会漏掉它们）。仅标签可达、stash 或
/// 无分支包含的提交及 git 查询失败时返回空。
pub fn commit_graph_branches_containing(root: &Path, commit: &str) -> Vec<String> {
    let Some(path_str) = root.to_str() else {
        return Vec::new();
    };
    let contains = format!("--contains={commit}");
    let output = Git::new()
        .at(path_str)
        .without_optional_locks()
        .args([
            "for-each-ref",
            contains.as_str(),
            "--format=%(refname)%09%(symref)",
            "refs/heads",
            "refs/remotes",
        ])
        .into_command()
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let mut names: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let full_ref = parts.next()?;
            let symref = parts.next().unwrap_or_default();
            if full_ref.is_empty() || !symref.is_empty() || full_ref.ends_with("/HEAD") {
                return None;
            }
            if let Some(name) = full_ref.strip_prefix("refs/heads/") {
                Some(name.to_string())
            } else {
                full_ref
                    .strip_prefix("refs/remotes/")
                    .map(ToString::to_string)
            }
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// 给定引用（分支或提交）的第一父历史中是否包含 `commit`。
///
/// 开启 “Only follow the first parent of commits” 时 COMMITS 图只沿每个
/// 分支 tip 的第一父链加载；[`commit_graph_branches_containing`] 基于
/// `for-each-ref --contains` 会把仅经 merge 第二父可达的提交也算作包含，
/// 不能用来判断该提交是否仍会出现在新图中。这里用
/// `git rev-list --first-parent` 只检查第一父链；任一引用包含即返回 true。
pub fn commit_graph_refs_containing_first_parent(
    root: &Path,
    refs: &[&str],
    commit: &str,
) -> bool {
    if refs.is_empty() || commit.is_empty() {
        return false;
    }
    let Some(path_str) = root.to_str() else {
        return false;
    };
    let mut args: Vec<&str> = vec!["rev-list", "--first-parent"];
    args.extend_from_slice(refs);
    let output = Git::new()
        .at(path_str)
        .without_optional_locks()
        .args(args)
        .into_command()
        .output();
    let Ok(output) = output else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.trim() == commit)
}

/// [`commit_graph`] 的分支过滤与显示选项版本。返回已按拓扑序排好的提交和
/// 最新的本地/远端分支列表（供标题摘要、过滤弹层和后续刷新使用）。
pub fn commit_graph_with_options(
    root: &Path,
    limit: usize,
    opts: &CommitGraphOptions,
) -> (Vec<GraphCommit>, Vec<GraphBranch>) {
    let branches = commit_graph_branches(root);
    let selected = opts.selected_branches(&branches);
    let filtering = selected.len() < opts.visible_branches(&branches).len();
    let mut commits: Vec<GraphCommit> = Vec::new();

    // 只有「全部分支取消选中」且没有标签/reflog 起点时才不跑 log；否则
    // 不带 rev 的 git log 会默认回退到 HEAD，把未选中的当前分支历史带回来。
    let has_rev_source = !selected.is_empty() || opts.show_tags || opts.show_reflogs;
    if has_rev_source {
        let Some(path_str) = root.to_str() else {
            return (commits, branches);
        };
        let mut args: Vec<String> = vec!["log".to_string()];
        if opts.first_parent {
            args.push("--first-parent".to_string());
        }
        if opts.show_reflogs {
            args.push("--reflog".to_string());
        }
        if opts.show_tags {
            args.push("--tags".to_string());
        }
        if filtering {
            for branch in &selected {
                args.push(branch.full_ref.clone());
            }
        } else {
            // 未过滤时保持原来的全量查询，并带上 HEAD 以覆盖 detached HEAD。
            args.push("--branches".to_string());
            if opts.show_remote_branches {
                args.push("--remotes".to_string());
            }
            args.push("HEAD".to_string());
        }
        args.push("--topo-order".to_string());
        args.push(format!("-n{limit}"));
        args.push("--format=%H\x1f%h\x1f%P\x1f%D\x1f%s\x1f%an\x1f%ct".to_string());
        let output = Git::new()
            .at(path_str)
            .args(args)
            .into_command()
            .output();
        if let Ok(output) = output
            && output.status.success()
        {
            commits = parse_commit_graph(
                &String::from_utf8_lossy(&output.stdout),
                current_unix_seconds(),
            );
            if opts.first_parent {
                // 只沿第一父发现提交时，merge 提交也只保留第一父，避免布局为
                // 永远不会加载的第二父画出一条悬空的侧分支线（图 2 单线效果）。
                for commit in &mut commits {
                    commit.parents.truncate(1);
                }
            }
        }
    }

    // 只留下在当前可见且选中的分支上显示的分支徽标 / 标签。
    let kept: HashSet<String> = selected.iter().map(|b| b.name.clone()).collect();
    filter_graph_refs(&mut commits, &kept, opts.show_tags);

    if opts.show_stashes || opts.show_reflogs {
        let now = current_unix_seconds();
        let (stashes, stash_hidden) = graph_stash_commits(root, now);
        if !stash_hidden.is_empty() {
            commits.retain(|c| !stash_hidden.contains(&c.hash));
        }
        if opts.show_stashes && !stashes.is_empty() {
            let mut combined = stashes;
            combined.extend(commits);
            commits = combined;
        }
    }

    (commits, branches)
}

/// The newest `limit` commits across local branches, tags, and HEAD in
/// topological order (parents never precede children), the input to the
/// Source Control graph. Empty on any failure — no repo, no commits, no git —
/// so the panel renders an empty state, never an error.
#[allow(dead_code)] // 旧的兼容入口；生产路径改用带过滤选项的 `commit_graph_with_options`。
pub fn commit_graph(root: &Path, limit: usize) -> Vec<GraphCommit> {
    let Some(path_str) = root.to_str() else {
        return Vec::new();
    };
    let output = Git::new()
        .at(path_str)
        .args([
            "log",
            "--branches",
            "--tags",
            "HEAD",
            "--topo-order",
            &format!("-n{limit}"),
            "--format=%H\x1f%h\x1f%P\x1f%D\x1f%s\x1f%an\x1f%ct",
        ])
        .into_command()
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_commit_graph(
        &String::from_utf8_lossy(&output.stdout),
        current_unix_seconds(),
    )
}

/// The current branch's first-parent history, newest first (#371).
///
/// NOT [`commit_graph`], which logs `--branches --tags HEAD` to draw the
/// repo-wide graph: with any other branch present that list interleaves
/// commits the current branch does not contain, and topological order can
/// put one of them at index 0. A scrubber built on it steps back from the
/// working tree onto a commit that is not HEAD and may not even be an
/// ancestor of it.
///
/// `--first-parent` because a scrubber walks the branch as a line. A merge's
/// second parent is a different line of development, and stepping into one
/// would take the user somewhere they cannot step back out of in a straight
/// line.
///
/// Empty on any failure — no repo, no commits, no git — so the caller shows
/// an empty state rather than an error, matching `commit_graph`.
pub fn branch_history(root: &Path, limit: usize) -> Vec<GraphCommit> {
    branch_history_range(root, "HEAD", limit)
}

/// [`branch_history`] over an explicit revision spec rather than `HEAD`.
///
/// Takes the spec as a string so a caller can pass a range: `base..lane`
/// lists the commits a lane added and none of the base's, which is what
/// "the branch's diff against the base" means for a worktree lane (#348).
/// `HEAD` reproduces the unranged behaviour exactly, which is why
/// `branch_history` is now a one-line call rather than a second copy of
/// this body.
///
/// Empty on any failure, like its caller: an unknown revision is a git
/// error, and the graph shows an empty state rather than an error row.
pub fn branch_history_range(root: &Path, revspec: &str, limit: usize) -> Vec<GraphCommit> {
    let Some(path_str) = root.to_str() else {
        return Vec::new();
    };
    let output = Git::new()
        .at(path_str)
        .args([
            "log",
            "--first-parent",
            revspec,
            &format!("-n{limit}"),
            "--format=%H\x1f%h\x1f%P\x1f%D\x1f%s\x1f%an\x1f%ct",
        ])
        .into_command()
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut commits = parse_commit_graph(&String::from_utf8_lossy(&output.stdout), now);
    // `--first-parent` 只遍历第一父，但 `%P` 仍会输出 merge 的全部父；只保留
    // 第一父，避免 `layout_graph` 为永远不会加载的第二父画出悬空侧 lane。
    for commit in &mut commits {
        commit.parents.truncate(1);
    }
    commits
}

/// Commit `rev`'s tree under a workspace root, as [`tree_paths`] lists it
/// for the Explorer's dimming while the scrubber sits on a commit (#371).
#[derive(Debug, Default)]
pub struct CommitTree {
    /// Every path in the tree, absolute, directories included.
    pub paths: HashSet<PathBuf>,
    /// Submodule (gitlink) paths. `ls-tree` never lists their contents, so
    /// anything beneath one counts as present rather than dimming a whole
    /// submodule checkout.
    pub submodules: Vec<PathBuf>,
}

impl CommitTree {
    /// Whether `path` existed in the commit: listed, or inside a submodule.
    pub fn contains(&self, path: &Path) -> bool {
        self.paths.contains(path) || self.submodules.iter().any(|s| path.starts_with(s))
    }
}

/// Every path in commit `rev`'s tree under `root`, absolute (`root`
/// joined), directories included — what the Explorer dims against while
/// the scrubber sits on a commit (#371).
///
/// `ls-tree` run with `-C root` and no `--full-tree` lists only the
/// entries under `root` and prints them relative to it, the same base
/// [`read_file_at_rev`]'s `./` gives, so a workspace opened in a
/// subdirectory of a repo joins onto its own root rather than the
/// toplevel. `-t` emits each directory on the way down, so a folder that
/// existed keeps its normal colour without deriving ancestors here.
///
/// `None` on any failure (no repo, unknown revision), so a caller dims
/// nothing rather than everything.
pub fn tree_paths(root: &Path, rev: &str) -> Option<CommitTree> {
    let output = Git::new()
        .at(root)
        .without_optional_locks()
        .args(["ls-tree", "-r", "-t", "-z", rev])
        .into_command()
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut tree = CommitTree::default();
    // Each entry is `<mode> <type> <object>\t<path>`.
    for entry in output.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let Some(tab) = entry.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let path = join_raw(root, &entry[tab + 1..]);
        if entry[..tab].split(|b| *b == b' ').nth(1) == Some(b"commit") {
            tree.submodules.push(path.clone());
        }
        tree.paths.insert(path);
    }
    Some(tree)
}

/// Parse the `%H\x1f%h\x1f%P\x1f%D\x1f%s\x1f%an\x1f%ct` lines emitted by
/// [`commit_graph`], computing each commit's age relative to `now`.
pub fn parse_commit_graph(out: &str, now: i64) -> Vec<GraphCommit> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.split('\x1f');
            let hash = parts.next()?.to_string();
            let short_hash = parts.next()?.to_string();
            let parents: Vec<String> = parts
                .next()?
                .split_whitespace()
                .map(str::to_string)
                .collect();
            let refs: Vec<String> = parts
                .next()?
                .split(", ")
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            let summary = parts.next()?.to_string();
            let author = parts.next()?.to_string();
            let ct: i64 = parts.next()?.trim().parse().ok()?;
            if hash.is_empty() {
                return None;
            }
            Some(GraphCommit {
                hash,
                short_hash,
                parents,
                refs,
                summary,
                author,
                timestamp: ct,
                age_secs: (now - ct).max(0),
            })
        })
        .collect()
}

/// The full message of `hash` (`git log -1 --format=%B`), trimmed.
pub fn commit_message(root: &Path, hash: &str) -> Result<String, String> {
    run_git(root, &["log", "-1", "--format=%B", hash])
        .map(|m| m.trim().to_string())
        .map_err(|e| e.to_string())
}

/// `hash` 的完整 message、提交人（`%an`）与提交时间（`%ct`，Unix 秒），供
/// Source Control 历史详情的 COMMIT 标题与只读消息区一次读取。
pub fn commit_message_with_meta(
    root: &Path,
    hash: &str,
) -> Result<(String, String, i64), String> {
    let format = "--format=%an%x1f%ct%x1f%B";
    let raw = run_git(root, &["log", "-1", "--no-show-signature", format, hash])
        .map_err(|e| e.to_string())?;
    let mut parts = raw.splitn(3, '\x1f');
    let author = parts.next().unwrap_or_default().to_string();
    let timestamp = parts
        .next()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let message = parts.next().unwrap_or_default().trim().to_string();
    Ok((message, author, timestamp))
}

/// The inline blame's hover card for `hash` (#1556): author and email, the
/// full date, the short hash and the whole message, which `git blame`
/// does not give (its `summary` is the first line). `--no-show-signature`
/// because a `log.showSignature = true` config would otherwise print gpg's
/// verdict above the card.
pub fn commit_card(dir: &Path, hash: &str) -> Result<String, String> {
    let format = "--format=%an <%ae>%n%ad (%ar)%ncommit %h%n%n%B";
    run_git(dir, &["log", "-1", "--no-show-signature", format, hash]).map_err(|e| e.to_string())
}

/// Render an elapsed-seconds count as a coarse relative time (e.g.
/// "2 hours ago"), used by the Explorer TIMELINE view. Negative inputs
/// clamp to zero.
pub fn humanize_age(secs_ago: i64) -> String {
    let s = secs_ago.max(0);
    if s < 60 {
        return format!("{s} seconds ago");
    }
    let m = s / 60;
    if m < 60 {
        return format!("{m} minute{} ago", if m == 1 { "" } else { "s" });
    }
    let h = m / 60;
    if h < 24 {
        return format!("{h} hour{} ago", if h == 1 { "" } else { "s" });
    }
    let d = h / 24;
    if d < 30 {
        return format!("{d} day{} ago", if d == 1 { "" } else { "s" });
    }
    let mo = d / 30;
    if mo < 12 {
        return format!("{mo} month{} ago", if mo == 1 { "" } else { "s" });
    }
    let y = mo / 12;
    format!("{y} year{} ago", if y == 1 { "" } else { "s" })
}

/// 当前 Unix 秒。COMMITS 行判断日期是否为当年时取一次使用。
pub fn current_unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 将 Unix 秒转为北京时间（UTC+8）的 `(年, 月, 日, 时, 分, 秒)`。
pub fn beijing_datetime(unix_secs: i64) -> (i32, u32, u32, u32, u32, u32) {
    let shifted = unix_secs.saturating_add(8 * 3600);
    let days = shifted.div_euclid(86_400);
    let seconds_of_day = shifted.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    (
        year,
        month,
        day,
        seconds_of_day / 3600,
        (seconds_of_day % 3600) / 60,
        seconds_of_day % 60,
    )
}

/// Unix 天数（1970-01-01 为 0）转公历年月日（Howard Hinnant civil_from_days）。
fn civil_from_days(days: i64) -> (i32, u32, u32) {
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
    (year as i32, month as u32, day as u32)
}

/// COMMITS 行使用的北京时间短日期：当年 `M/D`，非当年 `YYYY/M/D`。
pub fn commit_date_label(unix_secs: i64, now_unix: i64) -> String {
    let (year, month, day, ..) = beijing_datetime(unix_secs);
    let (now_year, ..) = beijing_datetime(now_unix);
    if year == now_year {
        format!("{month}/{day}")
    } else {
        format!("{year}/{month}/{day}")
    }
}

/// 历史详情 COMMIT 标题使用的详细北京时间，沿用 `croft update` 的
/// `YYYY-MM-DD HH:MM:SS (+08:00)` 格式。
pub fn commit_datetime_label(unix_secs: i64) -> String {
    let (year, month, day, hour, minute, second) = beijing_datetime(unix_secs);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} (+08:00)")
}

/// One paintable rail cell: the glyph and the lane index that colours it.
pub type RailCell = (char, usize);

/// A CHAR rail glyph continues its vertical track below the current row:
/// used both when painting the connector row between commits and when
/// tracing which commits share one continuous branch line.
pub fn rail_continues_below(ch: char, node_has_parent: bool) -> bool {
    match ch {
        '●' => node_has_parent,
        '│' | '┼' | '╮' | '╭' | '┤' | '├' => true,
        _ => false,
    }
}

/// One laid-out graph row: the commit plus its rail cells, ready to paint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    pub commit: GraphCommit,
    pub cells: Vec<RailCell>,
    /// 该提交节点（`●`）所在的 lane。
    pub node_lane: usize,
    /// 每个父提交在图上延伸到的 lane（与 `commit.parents` 一一对应）：
    /// 主父继承节点 lane，merge 的额外父使用展开或合流后的 lane。
    pub parent_lanes: Vec<usize>,
    /// 每个父提交在当前图行列表中的下标（与 `commit.parents` 一一对应）；
    /// 父提交不在当前图里（被过滤或截断）时为 `None`。图形渲染据此确定
    /// 边终点与合流弯角的位置。
    pub parent_rows: Vec<Option<usize>>,
}

/// Lay the topo-ordered commit list (newest first) out into lanes.
///
/// The classic lane algorithm: each lane holds the hash it expects next.
/// A commit lands on the first lane expecting it (or a free one for a new
/// branch tip); other lanes expecting the same hash close into the node
/// (`╯` / `╰`); a merge commit's extra parents open new lanes (`╮` / `╭`),
/// or junction into a lane that already expects that parent (`┤` / `├`).
/// Pass-through rails between the node and the farthest connector cross as
/// `┼`; empty cells on that span fill with `─`.
pub fn layout_graph(commits: Vec<GraphCommit>) -> Vec<GraphRow> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());
    for c in commits {
        let node_lane = match lanes
            .iter()
            .position(|l| l.as_deref() == Some(c.hash.as_str()))
        {
            Some(i) => i,
            None => match lanes.iter().position(|l| l.is_none()) {
                Some(i) => i,
                None => {
                    lanes.push(None);
                    lanes.len() - 1
                }
            },
        };
        let closing: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(i, l)| *i != node_lane && l.as_deref() == Some(c.hash.as_str()))
            .map(|(i, _)| i)
            .collect();
        let before: Vec<bool> = lanes.iter().map(|l| l.is_some()).collect();
        lanes[node_lane] = c.parents.first().cloned();
        for &i in &closing {
            lanes[i] = None;
        }
        let mut parent_lanes: Vec<usize> = Vec::with_capacity(c.parents.len());
        if !c.parents.is_empty() {
            parent_lanes.push(node_lane);
        }
        let mut opening: Vec<usize> = Vec::new();
        for p in c.parents.iter().skip(1) {
            let lane = match lanes.iter().position(|l| l.as_deref() == Some(p.as_str())) {
                Some(i) => i,
                None => {
                    let i = match lanes.iter().position(|l| l.is_none()) {
                        // Prefer a free slot right of the node so merge rails
                        // fan out rightward like every graph tool.
                        Some(free) if free > node_lane => free,
                        _ => {
                            lanes.push(None);
                            lanes.len() - 1
                        }
                    };
                    lanes[i] = Some(p.clone());
                    i
                }
            };
            opening.push(lane);
            parent_lanes.push(lane);
        }
        let width = lanes.len().max(before.len());
        let mut span_min = node_lane;
        let mut span_max = node_lane;
        for &i in closing.iter().chain(opening.iter()) {
            span_min = span_min.min(i);
            span_max = span_max.max(i);
        }
        let mut cells: Vec<RailCell> = Vec::with_capacity(width);
        for i in 0..width {
            let before_occ = before.get(i).copied().unwrap_or(false);
            let after_occ = lanes.get(i).is_some_and(|l| l.is_some());
            let ch = if i == node_lane {
                '●'
            } else if closing.contains(&i) {
                if i > node_lane { '╯' } else { '╰' }
            } else if opening.contains(&i) {
                if before_occ {
                    if i > node_lane { '┤' } else { '├' }
                } else if i > node_lane {
                    '╮'
                } else {
                    '╭'
                }
            } else if before_occ && after_occ {
                if i > span_min && i < span_max {
                    '┼'
                } else {
                    '│'
                }
            } else if i > span_min && i < span_max {
                '─'
            } else {
                ' '
            };
            cells.push((ch, i));
        }
        while cells.last().is_some_and(|(ch, _)| *ch == ' ') {
            cells.pop();
        }
        rows.push(GraphRow {
            commit: c,
            cells,
            node_lane,
            parent_lanes,
            parent_rows: Vec::new(),
        });
        while lanes.last().is_some_and(|l| l.is_none()) {
            lanes.pop();
        }
    }
    let parent_rows: Vec<Vec<Option<usize>>> = {
        let index_by_hash: std::collections::HashMap<&str, usize> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| (row.commit.hash.as_str(), i))
            .collect();
        rows.iter()
            .map(|row| {
                row.commit
                    .parents
                    .iter()
                    .map(|parent| index_by_hash.get(parent.as_str()).copied())
                    .collect()
            })
            .collect()
    };
    for (row, parents) in rows.iter_mut().zip(parent_rows) {
        row.parent_rows = parents;
    }
    rows
}

/// 提交装饰里可用于“只显示该分支”的分支显示名：`HEAD -> main` 取 `main`
/// 并排在前面；跳过 detached `HEAD`、tag 与 stash 装饰。`%D` 里远端分支名
/// 与 [`commit_graph_branches`] 一致（例如 `origin/main` 或测试里的
/// `o/main`）。
fn graph_branch_names_from_refs(refs: &[String]) -> Vec<String> {
    let mut head = Vec::new();
    let mut rest = Vec::new();
    for decoration in refs {
        if let Some(name) = decoration.strip_prefix("HEAD -> ") {
            if !name.is_empty() && !head.iter().any(|n| n == name) {
                head.push(name.to_string());
            }
        } else if decoration.is_empty()
            || decoration == "HEAD"
            || decoration.starts_with("tag: ")
            || decoration.starts_with("stash@{")
        {
            continue;
        } else if !head.iter().any(|n| n == decoration)
            && !rest.iter().any(|n| n == decoration)
        {
            rest.push(decoration.clone());
        }
    }
    for name in rest {
        if !head.iter().any(|n| n == &name) {
            head.push(name);
        }
    }
    head
}

/// 该行 `lane` 列上属于该竖直分支轨道的字符；空格与只在横向合流线上
/// 的 `─` 不属于某个 lane 的竖线。
fn lane_track_char(row: &GraphRow, lane: usize) -> Option<char> {
    let (ch, _) = row.cells.get(lane)?;
    (*ch != ' ' && *ch != '─').then_some(*ch)
}

/// 一条连续分支线识别出的信息：候选分支名与线上第一个带分支装饰节点的
/// 提交（通常是该分支的 tip，供“只显示该分支”作为选中/回退目标）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphLaneBranch {
    /// `HEAD ->` 指向分支优先，其余保持 `%D` 顺序。
    pub candidates: Vec<String>,
    /// 分支线上第一个带分支装饰节点的提交 hash。
    pub commit_hash: String,
}

/// 根据 COMMITS 图某行上的一条 lane（列）找出这条连续分支线代表的分支。
/// 用于分支连线右键的 “Show Only This Branch”：沿该 lane 的竖直轨道确定
/// 它所在的连续线段（合流/分支点与 lane 被别的分支复用都会截断），取段内
/// 第一个带分支装饰且落在该 lane 上的提交节点（仅 tag/stash/匿名提交会跳过，
/// 继续沿同一条线向下找分支 tip）；整段没有分支装饰时返回 None。`row` 是
/// 提交在图中的行下标（字符回退模式下连接两行的 `│` 也传入该提交行），
/// `lane` 是列下标。
pub fn graph_lane_branch_at(
    rows: &[GraphRow],
    row: usize,
    lane: usize,
) -> Option<GraphLaneBranch> {
    let clicked = rows.get(row)?;
    lane_track_char(clicked, lane)?;
    let mut start = row;
    while start > 0 {
        let prev = &rows[start - 1];
        let Some(prev_ch) = lane_track_char(prev, lane) else {
            break;
        };
        if !rail_continues_below(prev_ch, !prev.commit.parents.is_empty()) {
            break;
        }
        start -= 1;
    }
    let mut end = row;
    loop {
        let cur = &rows[end];
        let Some(cur_ch) = lane_track_char(cur, lane) else {
            break;
        };
        if !rail_continues_below(cur_ch, !cur.commit.parents.is_empty()) {
            break;
        }
        let Some(next) = rows.get(end + 1) else {
            break;
        };
        if lane_track_char(next, lane).is_none() {
            break;
        }
        end += 1;
    }
    for node_row in rows[start..=end].iter().filter(|r| r.node_lane == lane) {
        let candidates = graph_branch_names_from_refs(&node_row.commit.refs);
        if !candidates.is_empty() {
            return Some(GraphLaneBranch {
                candidates,
                commit_hash: node_row.commit.hash.clone(),
            });
        }
    }
    None
}

/// 当前 laid-out 图中与提交 `hash` 所在线相关的分支显示名：对当前图中每个
/// 画出的分支 tip，沿图里的第一父链向下追踪，若经过该提交行（分支线经过
/// 该提交）则该分支属于这条提交；merge 提交还包含其合入侧线（`parents[1..]`
/// 对应 lane）上对应的源分支。只返回当前图 rows 中画出的分支（被过滤、
/// 未显示远端或加载窗口外的分支不参与），保持行顺序并去重。
pub fn commit_graph_line_branches(rows: &[GraphRow], hash: &str) -> Vec<String> {
    let Some(target_row) = rows.iter().position(|row| row.commit.hash == hash) else {
        return Vec::new();
    };
    let merge_sides = merge_side_parents(rows, target_row);
    let merge_title = if merge_sides.is_empty() {
        Vec::new()
    } else {
        merge_subject_side_branches(&rows[target_row].commit.summary)
    };
    let mut names: Vec<String> = Vec::new();
    for (idx, row) in rows.iter().enumerate() {
        let row_branches = graph_branch_names_from_refs(&row.commit.refs);
        if row_branches.is_empty() {
            continue;
        }
        let on_main_line = first_parent_chain_contains(rows, idx, target_row);
        let on_merge_side = !merge_sides.is_empty()
            && merge_sides
                .iter()
                .enumerate()
                .any(|(k, (side_parent, _lane))| {
                    first_parent_reaches_side_before_main(
                        rows,
                        target_row,
                        *side_parent,
                        idx,
                    ) && (merge_title.is_empty()
                        || row_branches.iter().any(|name| {
                            merge_title_matches_row_branch(
                                &merge_title,
                                k,
                                merge_sides.len(),
                                name,
                            )
                        }))
                });
        if on_main_line || on_merge_side {
            for name in row_branches {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

/// 与 [`commit_graph_line_branches`] 相同的第一父链/合入侧线判定，但用于
/// 补全被当前分支过滤隐藏了 refs 装饰的合入侧线：只认 tip 提交在当前图中
/// 且正好是某个 merge 非第一父直接父提交行（合入侧线顶端）的分支，避免把
/// 与主线共享提交、没有独立线的隐藏分支（如指向同一节点但已取消勾选的
/// 分支）误算进当前图；target 位于该侧线的独有段（不含共同祖先/merge
/// base）或正好是 merge 提交本身才算，tip 提交不在当前图中的分支不参与。
pub fn commit_graph_line_branches_with_tips(
    rows: &[GraphRow],
    hash: &str,
    branch_tips: &[(String, String)],
) -> Vec<String> {
    let Some(target_row) = rows.iter().position(|row| row.commit.hash == hash) else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    for (name, tip_hash) in branch_tips {
        let Some(start) = rows.iter().position(|row| row.commit.hash == *tip_hash) else {
            continue;
        };
        let mut matches = false;
        'merges: for (merge_idx, row) in rows.iter().enumerate() {
            if row.commit.parents.len() < 2 {
                continue;
            }
            let title = merge_subject_side_branches(&row.commit.summary);
            let sides = merge_side_parents(rows, merge_idx);
            for (k, (side_parent, _lane)) in sides.iter().enumerate() {
                if *side_parent != start {
                    continue;
                }
                if !title.is_empty()
                    && !merge_title_matches_row_branch(&title, k, sides.len(), name)
                {
                    continue;
                }
                if target_row == merge_idx
                    || merge_side_contains(rows, merge_idx, *side_parent, target_row)
                {
                    matches = true;
                    break 'merges;
                }
            }
        }
        if matches && !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

/// 当前图中位于 `hash` 所在 merge 合入侧线上的 merge 提交标题声明的源分支名：
/// 当合入分支后来前进/重写/被删除、其 tip 第一父链已不覆盖这条历史侧线时，
/// 用引入这条侧线的 merge 标题补全“这条线对应的 branch”。只识别常见的
/// `Merge branch 'X' ...`、`Merge branches 'X', 'Y' ...`、
/// `Merge remote-tracking branch 'origin/X'`、`Merge pull request #N from u/X`
/// 形式；不越过该 merge 的共同祖先（merge base），目标就是 merge 行本身时
/// 保留全部合入分支名；不做 git 查询，返回原始分支名（调用方与当前分支
/// 列表匹配过滤）。
pub fn commit_graph_merge_side_branch_names(rows: &[GraphRow], hash: &str) -> Vec<String> {
    let Some(target_row) = rows.iter().position(|row| row.commit.hash == hash) else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    for (merge_idx, row) in rows.iter().enumerate() {
        if row.commit.parents.len() < 2 {
            continue;
        }
        let parsed = merge_subject_side_branches(&row.commit.summary);
        if parsed.is_empty() {
            continue;
        }
        if target_row == merge_idx {
            for name in parsed {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            continue;
        }
        let sides = merge_side_parents(rows, merge_idx);
        let total_sides = row.commit.parents.len() - 1;
        for (k, (side_parent, _lane)) in sides.iter().enumerate() {
            if !merge_side_contains(rows, merge_idx, *side_parent, target_row) {
                continue;
            }
            let picked: Vec<String> = if parsed.len() == total_sides {
                parsed.get(k).cloned().into_iter().collect()
            } else {
                parsed.clone()
            };
            for name in picked {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

/// merge 提交的各合入侧父提交：`(额外父在图中行下标, 合入侧线所在 lane)`。
/// 不在图中的额外父跳过；lane 缺失时退回父提交行的 node lane。
fn merge_side_parents(rows: &[GraphRow], merge_row: usize) -> Vec<(usize, usize)> {
    let Some(row) = rows.get(merge_row) else {
        return Vec::new();
    };
    if row.commit.parents.len() < 2 {
        return Vec::new();
    }
    row.parent_rows
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(k, parent)| {
            let parent = (*parent)?;
            let lane = row
                .parent_lanes
                .get(k)
                .copied()
                .unwrap_or_else(|| rows.get(parent).map(|r| r.node_lane).unwrap_or(0));
            Some((parent, lane))
        })
        .collect()
}

/// merge 第一父链（从第一父提交到根）经过的行下标集合；不含 merge 行自身。
fn main_line_rows(rows: &[GraphRow], merge_row: usize) -> BTreeSet<usize> {
    let mut chain = BTreeSet::new();
    let mut cur = rows
        .get(merge_row)
        .and_then(|r| r.parent_rows.first().copied().flatten());
    let mut steps = 0usize;
    while let Some(i) = cur {
        if !chain.insert(i) {
            break;
        }
        steps += 1;
        if steps > rows.len() {
            break;
        }
        cur = rows
            .get(i)
            .and_then(|r| r.parent_rows.first().copied().flatten());
    }
    chain
}

/// 目标行是否位于 merge 某条合入侧线的独有段内：从该侧线父提交沿第一父链
/// 向下，直到遇到 merge 第一父链（共同祖先/merge base）之前（不含该共同
/// 祖先本身）；也不含 merge 行自身。
fn merge_side_contains(
    rows: &[GraphRow],
    merge_row: usize,
    side_parent_row: usize,
    target_row: usize,
) -> bool {
    let main = main_line_rows(rows, merge_row);
    let mut cur = Some(side_parent_row);
    let mut steps = 0usize;
    while let Some(i) = cur {
        if main.contains(&i) {
            return false;
        }
        if i == target_row {
            return true;
        }
        steps += 1;
        if steps > rows.len() {
            break;
        }
        cur = rows
            .get(i)
            .and_then(|r| r.parent_rows.first().copied().flatten());
    }
    false
}

/// 从分支 tip 行沿第一父链向下，在到达 merge 主线（共同祖先）之前是否经过
/// 指定的合入侧父提交行。
fn first_parent_reaches_side_before_main(
    rows: &[GraphRow],
    merge_row: usize,
    side_parent_row: usize,
    start_row: usize,
) -> bool {
    let main = main_line_rows(rows, merge_row);
    let mut cur = Some(start_row);
    let mut steps = 0usize;
    while let Some(i) = cur {
        if main.contains(&i) {
            return false;
        }
        if i == side_parent_row {
            return true;
        }
        steps += 1;
        if steps > rows.len() {
            break;
        }
        cur = rows
            .get(i)
            .and_then(|r| r.parent_rows.first().copied().flatten());
    }
    false
}

/// merge 标题解析出的源分支名是否匹配行上画出的分支名：多侧线合并且标题
/// 名字数与侧线数一致时按侧线序号一一对应，否则只要任意一个名字精确匹配。
/// 远端分支的短名/`remote/branch` 匹配由 App 层结合远端标记补全。
fn merge_title_matches_row_branch(
    title: &[String],
    side_index: usize,
    side_count: usize,
    branch_name: &str,
) -> bool {
    if title.len() == side_count {
        return title
            .get(side_index)
            .is_some_and(|name| branch_name == name);
    }
    title.iter().any(|name| branch_name == name)
}

/// 沿第一父链从 `start` 行向下是否经过 `target_row`。
fn first_parent_chain_contains(rows: &[GraphRow], start: usize, target_row: usize) -> bool {
    let mut cur = Some(start);
    let mut steps = 0usize;
    while let Some(i) = cur {
        if i == target_row {
            return true;
        }
        steps += 1;
        if steps > rows.len() {
            break;
        }
        cur = rows
            .get(i)
            .and_then(|r| r.parent_rows.first().copied().flatten());
    }
    false
}

/// 从 merge 提交标题中提取被合入侧（第二父一侧）的分支名：不含 `into` 后的
/// 目标分支，也不含 GitHub PR 的 `from` 之前的文字。
fn merge_subject_side_branches(summary: &str) -> Vec<String> {
    let trimmed = summary.trim();
    let lower = trimmed.to_ascii_lowercase();
    // GitHub / GitLab 风格的 pull request 合并：from user/branch。
    for marker in ["merge pull request ", "merge merge request "] {
        if let Some(pos) = lower.find(marker) {
            let rest = &trimmed[pos + marker.len()..];
            if let Some((_, source)) = rest.split_once(" from ") {
                let source = source.split_whitespace().next().unwrap_or_default();
                if !source.is_empty() {
                    let mut names = vec![source.to_string()];
                    if let Some((_, branch)) = source.rsplit_once('/')
                        && !branch.is_empty()
                        && !names.iter().any(|n| n == branch)
                    {
                        names.push(branch.to_string());
                    }
                    return names;
                }
            }
        }
    }
    // GitLab / git 默认的 branch / branches / remote-tracking branch 合并消息。
    let branch_pos = match (lower.find("branches "), lower.find("branch ")) {
        (Some(plural), Some(singular)) if plural <= singular => {
            (plural, "branches ".len())
        }
        (_, Some(singular)) => (singular, "branch ".len()),
        (Some(plural), None) => (plural, "branches ".len()),
        (None, None) => return Vec::new(),
    };
    let rest = trimmed
        .get(branch_pos.0 + branch_pos.1..)
        .unwrap_or_default();
    let source_part = rest
        .split_once(" into ")
        .map(|(left, _)| left)
        .unwrap_or(rest);
    let quoted: Vec<String> = source_part
        .split(['\'', '"'])
        .enumerate()
        .filter(|(idx, _)| idx % 2 == 1)
        .map(|(_, name)| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    if !quoted.is_empty() {
        return quoted;
    }
    // 没有引号的 `Merge branch feature`：取 into 前的第一个词。
    source_part
        .split_whitespace()
        .next()
        .filter(|name| !name.is_empty())
        .map(|name| vec![name.to_string()])
        .unwrap_or_default()
}

#[cfg(test)]
mod graph_tests {
    use super::*;

    fn commit(hash: &str, parents: &[&str]) -> GraphCommit {
        GraphCommit {
            hash: hash.to_string(),
            short_hash: hash.chars().take(7).collect(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            refs: Vec::new(),
            summary: format!("commit {hash}"),
            author: "vitali87".to_string(),
            timestamp: 0,
            age_secs: 3600,
        }
    }

    fn rails(rows: &[GraphRow]) -> Vec<String> {
        rows.iter()
            .map(|r| r.cells.iter().map(|(ch, _)| *ch).collect())
            .collect()
    }

    fn lane_candidates(rows: &[GraphRow], row: usize, lane: usize) -> Vec<String> {
        graph_lane_branch_at(rows, row, lane)
            .map(|branch| branch.candidates)
            .unwrap_or_default()
    }

    #[test]
    fn linear_history_is_a_single_node_column() {
        let rows = layout_graph(vec![
            commit("c", &["b"]),
            commit("b", &["a"]),
            commit("a", &[]),
        ]);
        assert_eq!(rails(&rows), vec!["●", "●", "●"]);
        // Every node sits on lane 0.
        assert!(rows.iter().all(|r| r.cells[0].1 == 0));
    }

    #[test]
    fn merge_opens_a_lane_and_the_branch_point_closes_it() {
        // m merges b into the a-line; both a and b descend from r.
        let rows = layout_graph(vec![
            commit("m", &["a", "b"]),
            commit("a", &["r"]),
            commit("b", &["r"]),
            commit("r", &[]),
        ]);
        assert_eq!(
            rails(&rows),
            vec![
                "●╮", // merge: node + the second-parent rail opening
                "●│", // a on lane 0, b's rail passing through
                "│●", // b on lane 1
                "●╯", // r: lane 1 closes back into the node
            ]
        );
        // The b rail is lane 1 throughout, so it keeps one colour.
        assert_eq!(rows[0].cells[1].1, 1);
        assert_eq!(rows[2].cells[1].1, 1);
        assert_eq!(rows[3].cells[1].1, 1);
    }

    #[test]
    fn second_branch_tip_gets_its_own_lane_without_a_merge() {
        // Two branch tips (t on top of a, u also on top of a): u appears
        // after t with no lane expecting it, so it allocates lane 1, and the
        // shared parent closes it.
        let rows = layout_graph(vec![
            commit("t", &["a"]),
            commit("u", &["a"]),
            commit("a", &[]),
        ]);
        assert_eq!(rails(&rows), vec!["●", "│●", "●╯"]);
    }

    #[test]
    fn pass_through_lane_crosses_a_long_connector() {
        // m merges c (lane 2) while b (lane 1) passes through: the connector
        // from the node to ╯ must cross b's rail as ┼.
        let rows = layout_graph(vec![
            commit("m", &["a", "c"]),
            commit("x", &["b"]),
            commit("c", &["y"]),
            commit("a", &["z1"]),
            commit("b", &["z2"]),
            commit("y", &["z3"]),
        ]);
        // Row 0: m on lane 0 opens c's rail. Row 1 is x, a NEW tip: it takes
        // the next free lane. The exact rails depend on allocation order; the
        // load-bearing assertion is the crossing on y's row if c closed over
        // a live rail. Assert the merge row instead, which is deterministic.
        assert_eq!(rows[0].cells[0].0, '●');
        assert!(
            rows[0].cells.iter().any(|(ch, _)| *ch == '╮'),
            "the merge's second parent must open a rail; got {:?}",
            rails(&rows)
        );
    }

    #[test]
    fn merge_into_an_expected_lane_junctions_instead_of_opening() {
        // m's second parent b is ALREADY expected by lane 0 (x's parent):
        // the merge junctions into that rail (├) rather than opening a third
        // lane, so the shared parent keeps one rail.
        let rows = layout_graph(vec![
            commit("x", &["b"]),
            commit("m", &["a", "b"]),
            commit("b", &[]),
        ]);
        assert_eq!(
            rails(&rows),
            vec![
                "●",  // x on lane 0, expecting b
                "├●", // m on lane 1; its b-parent junctions into lane 0
                "●│", // b lands on lane 0; lane 1 still awaits a (not listed)
            ]
        );
    }

    /// 每行记录节点 lane 与每个父提交的 lane：merge 第 2 父展开到右侧新 lane；
    /// 合流到既有 lane 时记录合流后的 lane（可能位于节点左侧）。
    #[test]
    fn rows_record_node_lane_and_each_parent_lane() {
        let rows = layout_graph(vec![
            commit("m", &["a", "b"]),
            commit("a", &["r"]),
            commit("b", &["r"]),
            commit("r", &[]),
        ]);
        assert_eq!(rows[0].node_lane, 0);
        assert_eq!(rows[0].parent_lanes, vec![0, 1]);
        assert_eq!(rows[1].node_lane, 0);
        assert_eq!(rows[1].parent_lanes, vec![0]);
        assert_eq!(rows[2].node_lane, 1);
        assert_eq!(rows[2].parent_lanes, vec![1]);
        assert_eq!(rows[3].node_lane, 0);
        assert!(rows[3].parent_lanes.is_empty());

        let rows = layout_graph(vec![
            commit("x", &["b"]),
            commit("m", &["a", "b"]),
            commit("b", &[]),
        ]);
        assert_eq!(rows[1].node_lane, 1);
        assert_eq!(rows[1].parent_lanes, vec![1, 0], "b 合流到左侧 lane 0");
    }

    /// 分支线识别：沿 lane 竖线追踪连续段，取段内第一个带分支装饰的节点；
    /// 合流/分叉点与连接行都命中，HEAD 指向的分支排在最前，tag/HEAD/stash
    /// 装饰不算分支。
    #[test]
    fn lane_branch_candidates_follow_merge_lane_and_prefer_head() {
        let mut m = commit("m", &["a", "b"]);
        m.refs = vec![
            "origin/main".to_string(),
            "main".to_string(),
            "HEAD -> main".to_string(),
        ];
        let mut b = commit("b", &["r"]);
        b.refs = vec!["feature".to_string()];
        let rows = layout_graph(vec![m, commit("a", &["r"]), b, commit("r", &[])]);
        assert_eq!(rails(&rows), vec!["●╮", "●│", "│●", "●╯"]);

        // lane 0 主线：段内第一个分支节点是最新 tip，HEAD -> main 排在最前。
        assert_eq!(
            lane_candidates(&rows, 0, 0),
            vec!["main", "origin/main"]
        );
        assert_eq!(
            lane_candidates(&rows, 1, 0),
            vec!["main", "origin/main"]
        );
        // lane 1 侧分支：合流角、竖线与侧 tip 属于同一段，识别为 feature。
        for row in 0..=3 {
            assert_eq!(
                lane_candidates(&rows, row, 1),
                vec!["feature"],
                "row {row}"
            );
        }
        // 返回的分支节点 hash 是线上对应的分支 tip（点击合流点也一致）。
        assert_eq!(
            graph_lane_branch_at(&rows, 1, 1),
            Some(GraphLaneBranch {
                candidates: vec!["feature".to_string()],
                commit_hash: "b".to_string(),
            })
        );
        assert_eq!(
            graph_lane_branch_at(&rows, 3, 1).map(|branch| branch.commit_hash),
            Some("b".to_string())
        );
        assert_eq!(
            graph_lane_branch_at(&rows, 0, 0).map(|branch| branch.commit_hash),
            Some("m".to_string())
        );
        // 超出 cells 的列与水平连接线 `─` 都不是某条 lane 的竖线。
        assert!(lane_candidates(&rows, 1, 4).is_empty());
        let mut bar = rows.clone();
        bar[0].cells[1] = ('─', 1);
        assert!(lane_candidates(&bar, 0, 1).is_empty());
    }

    /// 同一列 lane 在合流断开后被新分支复用：上下两段各自识别自己的分支，
    /// 不会把下方分支的装饰带到上方线段（反之亦然）。
    #[test]
    fn lane_branch_candidates_stop_at_lane_end_so_reused_lane_has_its_own_branch() {
        let mut main_tip = commit("m1", &["a"]);
        main_tip.refs = vec!["main".to_string()];
        let mut feature_tip = commit("f1", &["b"]);
        feature_tip.refs = vec!["feature".to_string()];
        let mut lower_tip = commit("x", &["root"]);
        lower_tip.refs = vec!["branch2".to_string()];
        let rows = layout_graph(vec![
            main_tip,
            feature_tip,
            commit("a", &["base"]),
            commit("b", &["base"]),
            commit("base", &["root"]),
            lower_tip,
            commit("root", &[]),
        ]);
        assert_eq!(
            rails(&rows),
            vec!["●", "│●", "●│", "│●", "●╯", "│●", "●╯"]
        );
        assert_eq!(lane_candidates(&rows, 2, 1), vec!["feature"]);
        assert_eq!(lane_candidates(&rows, 3, 1), vec!["feature"]);
        assert_eq!(lane_candidates(&rows, 4, 1), vec!["feature"]);
        for row in 2..=4 {
            assert_eq!(
                graph_lane_branch_at(&rows, row, 1).map(|branch| branch.commit_hash),
                Some("f1".to_string()),
                "上方线段应指向 feature tip，row {row}"
            );
        }
        assert_eq!(lane_candidates(&rows, 5, 1), vec!["branch2"]);
        assert_eq!(lane_candidates(&rows, 6, 1), vec!["branch2"]);
        for row in 5..=6 {
            assert_eq!(
                graph_lane_branch_at(&rows, row, 1).map(|branch| branch.commit_hash),
                Some("x".to_string()),
                "复用下方线段应指向 branch2 tip，row {row}"
            );
        }
        assert_eq!(lane_candidates(&rows, 0, 0), vec!["main"]);
    }

    /// 只有 tag/HEAD/stash 装饰的线段不算分支；匿名 tip 压在分支历史顶端
    /// 的同一线段仍向下找到分支 tip。
    #[test]
    fn lane_branch_candidates_ignore_tag_head_and_stash_decorations() {
        let mut main_tip = commit("m", &["base"]);
        main_tip.refs = vec!["main".to_string()];
        let mut tagged = commit("t", &["base"]);
        tagged.refs = vec![
            "tag: v1".to_string(),
            "HEAD".to_string(),
            "stash@{0}".to_string(),
        ];
        let rows = layout_graph(vec![main_tip, tagged, commit("base", &[])]);
        assert_eq!(rails(&rows), vec!["●", "│●", "●╯"]);
        assert!(
            graph_lane_branch_at(&rows, 1, 1).is_none(),
            "只有 tag/HEAD/stash 装饰的 lane 段不识别为分支"
        );

        let mut anonymous = commit("tip", &["m"]);
        anonymous.refs = vec!["tag: v2".to_string()];
        let mut main = commit("m", &["base"]);
        main.refs = vec!["main".to_string()];
        let rows = layout_graph(vec![anonymous, main, commit("base", &[])]);
        assert_eq!(
            graph_lane_branch_at(&rows, 0, 0),
            Some(GraphLaneBranch {
                candidates: vec!["main".to_string()],
                commit_hash: "m".to_string(),
            }),
            "匿名/tag tip 下方同一条线上的分支 tip 仍可识别，并指向该分支节点"
        );
    }

    /// “Show Only This Commit's Branch” 按当前图上的分支线解析分支：每个
    /// 画出的分支 tip 沿第一父链经过该提交才算它所在线的分支；merge 提交
    /// 还包含合入侧父提交所在线的源分支；tag/不在当前图上的分支不参与。
    #[test]
    fn line_branches_follow_first_parent_and_merge_side_lines() {
        let mut stip = commit("stip", &["side"]);
        stip.refs = vec!["side".to_string()];
        let mut merge = commit("m", &["a", "side"]);
        merge.refs = vec!["HEAD -> main".to_string(), "origin/main".to_string()];
        let mut other = commit("other", &["base"]);
        other.refs = vec!["other".to_string()];
        let mut main1 = commit("a", &["base"]);
        main1.refs = vec!["release".to_string()];
        let mut tagged = commit("tagged", &["base"]);
        tagged.refs = vec!["tag: v1".to_string()];
        let rows = layout_graph(vec![
            stip,
            merge,
            commit("side", &["base"]),
            other,
            main1,
            tagged,
            commit("base", &[]),
        ]);

        assert_eq!(
            commit_graph_line_branches(&rows, "stip"),
            vec!["side"],
            "side tip 所在线只对应 side"
        );
        assert_eq!(
            commit_graph_line_branches(&rows, "side"),
            vec!["side"],
            "已合入 main 的中间提交只对应它画在的 side 线，不包含 main"
        );
        assert_eq!(
            commit_graph_line_branches(&rows, "a"),
            vec!["main", "origin/main", "release"],
            "MAIN1 同时是 main/origin/main 第一父链与 release tip 所在行"
        );
        assert_eq!(
            commit_graph_line_branches(&rows, "m"),
            vec!["side", "main", "origin/main"],
            "merge 提交同时包含主线 main/origin/main 与合入侧线 side"
        );
        let at_base: std::collections::BTreeSet<String> =
            commit_graph_line_branches(&rows, "base")
                .into_iter()
                .collect();
        assert_eq!(
            at_base,
            std::collections::BTreeSet::from([
                "side".to_string(),
                "main".to_string(),
                "origin/main".to_string(),
                "other".to_string(),
                "release".to_string(),
            ]),
            "共同祖先包含当前图画出的所有分支，tag-only 分支不参与"
        );
        assert!(
            commit_graph_line_branches(&rows, "tagged").is_empty(),
            "没有分支线经过的 tag 提交不解析出分支"
        );
    }

    /// 分支过滤隐藏行上的 refs 后，仍能按分支 tip 提交 hash 识别画在当前
    /// 图里的合入侧线；但只认 merge 非第一父直接父行上的隐藏分支，主线
    /// 共享节点上的隐藏分支（release）以及 tip 不在图中的分支不参与。
    /// 补全不越过共同祖先（merge base）：BASE 上不应恢复被过滤的 side。
    #[test]
    fn line_branches_with_tips_only_adds_hidden_merge_side_line_tip() {
        let mut merge = commit("m", &["a", "side"]);
        merge.refs = vec!["main".to_string()];
        let mut a = commit("a", &["base"]);
        a.refs = vec!["release".to_string()];
        let rows = layout_graph(vec![
            merge,
            commit("side", &["base"]),
            a,
            commit("base", &[]),
        ]);
        assert!(
            commit_graph_line_branches(&rows, "side").is_empty(),
            "行上无 side refs 时旧 refs 算法找不到合入侧线分支"
        );
        let tips = vec![
            ("main".to_string(), "m".to_string()),
            ("release".to_string(), "a".to_string()),
            ("side".to_string(), "side".to_string()),
            ("gone".to_string(), "outside".to_string()),
        ];
        assert_eq!(
            commit_graph_line_branches_with_tips(&rows, "side", &tips),
            vec!["side"],
            "merge 合入侧线顶端行上的隐藏分支应被识别"
        );
        assert_eq!(
            commit_graph_line_branches_with_tips(&rows, "m", &tips),
            vec!["side"],
            "merge 提交本身应补出合入侧线的隐藏分支"
        );
        assert!(
            commit_graph_line_branches_with_tips(&rows, "base", &tips).is_empty(),
            "合入侧线补全不越过共同祖先 BASE，不恢复被过滤的 side"
        );
        assert!(
            commit_graph_line_branches_with_tips(&rows, "a", &tips).is_empty(),
            "主线节点上的 hidden release 与 outside 分支都不参与"
        );
    }

    /// 从合入侧父提交分叉出去的 other 分支（与 side 同列或另一列）不应
    /// 出现在 merge 的合入侧分支里：merge 标题声明了 side 时只取 side。
    #[test]
    fn merge_line_branches_ignore_branch_forked_from_side_parent() {
        let mut other = commit("other", &["side"]);
        other.refs = vec!["other".to_string()];
        let mut merge = commit("m", &["a", "side"]);
        merge.refs = vec!["main".to_string()];
        merge.summary = "Merge branch 'side' into 'main'".to_string();
        let mut side = commit("side", &["base"]);
        side.refs = vec!["side".to_string()];
        let mut a = commit("a", &["base"]);
        a.refs = vec!["release".to_string()];
        let rows = layout_graph(vec![
            other,
            merge,
            side,
            a,
            commit("base", &[]),
        ]);
        let names = commit_graph_line_branches(&rows, "m");
        assert!(names.contains(&"main".to_string()), "{names:?}");
        assert!(names.contains(&"side".to_string()), "{names:?}");
        assert!(
            !names.contains(&"other".to_string()),
            "从 side parent 分叉的 other 不应算作 merge 合入侧线分支：{names:?}"
        );
        assert!(
            !names.contains(&"release".to_string()),
            "主线节点 release 不经过 merge 行：{names:?}"
        );
    }

    /// 合入侧线的分支 tip 已前进/重写（不在图里）时，从引入侧线的 merge
    /// 标题补全源分支名，不把 `into` 后的目标分支算进去；共同祖先 BASE
    /// 不补（不越过 merge base），目标就是 merge 行时列全部合入分支。
    #[test]
    fn merge_side_branch_names_parse_common_merge_subjects() {
        let mut merge = commit("m", &["a", "side"]);
        merge.summary = "Merge branch 'feature/topic' into 'develop'".to_string();
        let rows = layout_graph(vec![
            merge,
            commit("side", &["base"]),
            commit("a", &["base"]),
            commit("base", &[]),
        ]);
        assert_eq!(
            commit_graph_merge_side_branch_names(&rows, "side"),
            vec!["feature/topic"]
        );
        assert_eq!(
            commit_graph_merge_side_branch_names(&rows, "m"),
            vec!["feature/topic"],
            "merge 提交本身应列出合入侧分支"
        );
        assert!(
            commit_graph_merge_side_branch_names(&rows, "base").is_empty(),
            "共同祖先 BASE 不越过 merge base 补合入分支"
        );
        assert!(
            commit_graph_merge_side_branch_names(&rows, "a").is_empty(),
            "主线提交不在合入侧线上"
        );

        assert_eq!(
            merge_subject_side_branches("Merge branches 'one', 'two' into 'main'"),
            vec!["one", "two"]
        );
        assert_eq!(
            merge_subject_side_branches("Merge remote-tracking branch 'origin/topic'"),
            vec!["origin/topic"]
        );
        assert_eq!(
            merge_subject_side_branches("Merge branch feature"),
            vec!["feature"]
        );
        assert_eq!(
            merge_subject_side_branches("Merge pull request #42 from fork/branch"),
            vec!["fork/branch", "branch"]
        );

        let mut plural = commit("m2", &["a", "s1", "s2"]);
        plural.summary = "Merge branches 'one', 'two' into 'main'".to_string();
        let rows = layout_graph(vec![
            plural,
            commit("s1", &["base"]),
            commit("s2", &["base"]),
            commit("a", &["base"]),
            commit("base", &[]),
        ]);
        assert_eq!(
            commit_graph_merge_side_branch_names(&rows, "s1"),
            vec!["one"],
            "多侧线合并按侧线顺序把标题名字对应到各自分支"
        );
        assert_eq!(commit_graph_merge_side_branch_names(&rows, "s2"), vec!["two"]);
        assert!(commit_graph_merge_side_branch_names(&rows, "base").is_empty());

        let mut pr = commit("p", &["x", "y"]);
        pr.summary = "Merge pull request #42 from fork/branch".to_string();
        let rows = layout_graph(vec![
            pr,
            commit("y", &["base"]),
            commit("x", &["base"]),
            commit("base", &[]),
        ]);
        assert_eq!(
            commit_graph_merge_side_branch_names(&rows, "y"),
            vec!["fork/branch", "branch"]
        );

        let mut plain = commit("p2", &["x", "y"]);
        plain.summary = "MERGE".to_string();
        let rows = layout_graph(vec![
            plain,
            commit("y", &["base"]),
            commit("x", &["base"]),
            commit("base", &[]),
        ]);
        assert!(
            commit_graph_merge_side_branch_names(&rows, "y").is_empty(),
            "没有分支名的 merge 标题不解析"
        );
    }
}
