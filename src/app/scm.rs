//! Source Control: the panel and its keys, background git and its log, commits,
//! push, pull and sync, stash, branches and pickers, hunks, permalinks, the commit
//! graph, its dialogs, change gutters and inline blame.

use super::*;
use crate::widgets::confirm_frame::{ConfirmFrame, Inset, draw_confirm, yes_no_keys};
use crate::widgets::picker_rows::{PickerMouse, answer_mouse};
use crate::widgets::source_control::{
    CardButton, CommitDetail, CommitDetailMessage, CommitDetailMeta, CommitDetailMode, KeyStop,
};

/// Both Git baselines for a file opened with a particular encoding.
pub(super) struct GutterReply {
    generation: u64,
    path: PathBuf,
    encoding: &'static str,
    head: Option<crate::packed_lines::PackedLines>,
    index: Option<crate::packed_lines::PackedLines>,
    index_fingerprint: Option<[u8; 32]>,
}

/// The *Git: … Changes* commands that act on one file (#871).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GitFileCommand {
    Open,
    Stage,
    Unstage,
    Discard,
}

/// A *Git: … Changes* command run on the open file, waiting on its own
/// read of the repository's changes (#871): Source Control's list is only
/// kept fresh while the view is open, so the command never trusts it.
pub(super) struct GitFileLookup {
    command: GitFileCommand,
    /// The open file, as the editor names it.
    path: PathBuf,
    /// The workspace folder whose repository was read: the reply is
    /// dropped when Source Control has moved to another one meanwhile.
    folder: PathBuf,
    job: crate::jobs::Job<(crate::git::GitStatus, Vec<crate::git::ChangeEntry>)>,
}

impl GitFileCommand {
    /// The change list's own key for it, which is its shortcut.
    fn key(self) -> KeyCode {
        match self {
            GitFileCommand::Open => KeyCode::Enter,
            GitFileCommand::Stage => KeyCode::Char('s'),
            GitFileCommand::Unstage => KeyCode::Char('u'),
            GitFileCommand::Discard => KeyCode::Char('d'),
        }
    }
}

/// Source Control's `⋯` menu laid out (#871): its rows and top column, and
/// the open fly-out's rows and column.
pub(super) struct ScmMenuLayout {
    /// Which plain panel the top column is.
    pub(super) panel: crate::widgets::scm_menu::Panel,
    pub(super) rows: Vec<crate::widgets::scm_menu::Row>,
    pub(super) top: crate::widgets::scm_menu::Column,
    pub(super) fly_out: Option<(
        Vec<crate::widgets::scm_menu::Row>,
        crate::widgets::scm_menu::Column,
    )>,
}

/// How many commits the history scrubber loads up front (#371).
///
/// A ceiling rather than the whole history: the issue's own criterion is
/// that scrubbing 200 commits stays interactive, and a repo with 50,000 of
/// them should not pay for all of them to answer a question about the last
/// few hundred. Lazy loading around the cursor is the follow-up; this bounds
/// the first version so it cannot be slow on a large repo.
pub(super) const SCRUB_COMMIT_LIMIT: usize = 500;

/// Finished history-scrubber views kept for stepping back to (#371): a
/// few either side of the cursor. Each holds a whole file with its
/// highlighting, so this stays small.
pub(super) const SCRUB_VIEWS_KEPT: usize = 8;

/// Outlines of built history views kept while scrubbing (#371); cleared
/// wholesale past this, and rebuilt with each view the builder lands.
pub(super) const SCRUB_OUTLINES_KEPT: usize = 256;

/// What a share-link command does with the link (#1610).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShareLink {
    CopyPermalink,
    CopyHeadLink,
    OpenOnRemote,
}

/// What the COMMITS graph's right-click menu can do to a commit (#1627).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CommitAction {
    CherryPick,
    Revert,
    CheckoutDetached,
    CreateBranch,
    CreateTag,
    Reset(crate::git::ResetMode),
    CopyHash,
    CopyMessage,
    CompareWithWorkingTree,
    SelectForCompare,
    UnselectForCompare,
    CompareWithSelected,
    ShowOnlyBranch,
}

/// What a network git operation's worker hands back: the UI-thread half
/// of the operation, applied to the app when it arrives.
pub(super) type GitNetDone = Box<dyn FnOnce(&mut App) + Send>;

/// What runs once a commit has landed, with the name the user knows it by.
pub(super) type FollowUp = (&'static str, GitNetDone);

/// A Source Control write that records the files on disk (#1438): a commit
/// variant or a stash. Held while the unsaved-changes prompt is open, and
/// across a format-on-save write, so the choice runs the request it
/// interrupted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScmWrite {
    Commit,
    CommitStaged,
    CommitAll,
    Amend,
    CommitAndSync,
    CommitAndPush,
    Stash,
    StashIncludeUntracked,
    StashStaged,
    /// Stash & Checkout on a switch local changes blocked (#925).
    StashAndSwitch,
    /// Migrate Changes on a switch local changes blocked (#925).
    MigrateAndSwitch,
}

impl ScmWrite {
    pub(super) fn is_stash(self) -> bool {
        matches!(
            self,
            Self::Stash
                | Self::StashIncludeUntracked
                | Self::StashStaged
                | Self::StashAndSwitch
                | Self::MigrateAndSwitch
        )
    }

    /// The verb the prompt's buttons and status lines use.
    pub(super) fn verb(self) -> &'static str {
        if self.is_stash() { "Stash" } else { "Commit" }
    }
}

/// Why the branch picker is open, deciding what its Enter does. `Checkout`
/// is the default (click the branch name / "Checkout to"); the others are
/// reached from the Branch submenu and act on the highlighted *existing*
/// branch (or, for `CreateFrom`, use it as the base for a new branch).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BranchPurpose {
    #[default]
    Checkout,
    CreateFrom,
    Delete,
    Merge,
    Rebase,
}

/// COMMITS 图每次加载的提交条数窗口默认值。
pub(super) const COMMIT_GRAPH_LIMIT: usize = 400;
/// j 导航按需扩图的上限，避免极端仓库一次拉取过多历史。
pub(super) const COMMIT_GRAPH_LIMIT_MAX: usize = 6400;

impl BranchPurpose {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Checkout => "Checkout / Create Branch",
            Self::CreateFrom => "Create Branch from",
            Self::Delete => "Delete Branch",
            Self::Merge => "Merge Branch",
            Self::Rebase => "Rebase onto Branch",
        }
    }
}

/// A COMMITS graph reply: the root and revspec it answers, the laid-out rows,
/// and the freshly read branch list (newest commit first).
/// Tagged rather than bare so a reply for a since-left root or a superseded
/// view is discarded on drain (#348).
pub(super) type GraphReply = (
    PathBuf,
    Option<String>,
    Vec<crate::git::GraphRow>,
    Vec<crate::git::GraphBranch>,
);

impl App {
    /// Re-query git status, but no more than once every ~400ms to avoid
    /// spawning a `git` process on every keystroke.  Called after the file
    /// watcher reports any changes.
    pub(super) fn refresh_git_status_debounced(&mut self) {
        let want_changes = self.sidebar_view == SidebarView::SourceControl;
        self.git.request_status_debounced(want_changes);
        for (_, w) in &mut self.git_extra {
            w.request_status_debounced(want_changes);
        }
    }

    /// Re-read git status for each repository whose git state moved outside
    /// croft (#2577): a commit, checkout, staging, fetch or push run in
    /// another terminal changes only git's own folder, which the file
    /// watcher skips. Called on the watcher's poll. True when any asked.
    pub(super) fn refresh_git_status_if_git_moved(&mut self) -> bool {
        let want_changes = self.sidebar_view == SidebarView::SourceControl;
        let active = self.active_scm_root.clone();
        let mut asked = false;
        let mut active_moved = false;
        if self.git.refresh_if_git_moved(want_changes) {
            asked = true;
            active_moved |= self.roots.primary() == active.as_path();
        }
        for (root, w) in &mut self.git_extra {
            if w.refresh_if_git_moved(want_changes) {
                asked = true;
                active_moved |= *root == active;
            }
        }
        // COMMITS labels each commit with its refs: a checkout to a branch
        // at the same commit, a fetch, a push or a new tag relabels it
        // without moving HEAD, which is all the status refresh refetches
        // the graph for.
        if active_moved {
            self.refresh_commit_graph();
        }
        asked
    }

    /// Drain everything the git worker has shipped back since the last
    /// tick and apply each response to the matching cache (`git_status`
    /// for the status-bar badge, `source_control.entries` for the SC
    /// panel rows). Returns true iff anything was applied so the main
    /// loop knows to redraw. Cheap when the rx is empty: a single
    /// non-blocking try_recv. Called from `try_install_pending_init`,
    /// which already runs every tick.
    pub fn drain_git_responses(&mut self) -> bool {
        // The SCM surfaces follow the repository of the root owning the
        // focused file (#149): on a switch, seed the panel from that
        // worker's cached status and re-request its change list — the
        // non-active workers' lists are discarded at their drains below.
        if self.active_workspace_root_path() != self.scm_follow_root {
            // The user moved focus across folders: the panel resumes
            // following, releasing any overview pin (#161).
            self.scm_follow_root = self.active_workspace_root();
            self.scm_pin = None;
        }
        // A pin naming a folder that has since left the workspace would
        // re-seed a dead root forever (#162 review): drop it here so the
        // guard holds whichever path removed the folder.
        if self
            .scm_pin
            .as_ref()
            .is_some_and(|p| !self.roots.iter().any(|r| r == p))
        {
            self.scm_pin = None;
        }
        let active = self.scm_pin.as_ref().unwrap_or(&self.scm_follow_root);
        if *active != self.active_scm_root {
            let active = active.clone();
            self.seed_active_scm(active);
        }
        // Ship any refresh the debounce window coalesced once the gap clears,
        // so the trailing edge of an edit burst lands without another FS event.
        let mut changed = false;
        // Worked out off this thread (#1973): the answer lands a tick or more
        // later, and a rebind then owes the Testing view a redraw.
        let mut test_rebound = false;
        if let Some(test_root) = self.poll_test_root_rebind() {
            self.rebind_test_root(test_root);
            test_rebound = true;
        }
        self.take_default_branch();
        // Roots whose HEAD oid moved in this drain: the open Source Control
        // diffs for THESE re-read their HEAD blob (#471); the rest are
        // stamp-gated like any filesystem tick.
        let mut heads_moved: Vec<PathBuf> = Vec::new();
        let mut status_arrived = false;
        // The primary root's worker, then each added folder's, in order;
        // a root is copied only for a worker with news.
        for i in 0..=self.git_extra.len() {
            // Split the borrows: the panel is only handed to the active
            // repo's worker.
            let panel = &mut self.source_control;
            let (ws_root, w) = match i.checked_sub(1) {
                None => (self.roots.primary(), &mut self.git),
                Some(extra) => {
                    let (root, w) = &mut self.git_extra[extra];
                    (root.as_path(), w)
                }
            };
            let is_active = ws_root == self.active_scm_root;
            w.flush_pending();
            let this_changed = w.drain_into(is_active.then_some(panel));
            // A completed refresh whose status came back identical is still
            // news to an open staged / branch / previous-commit diff (#471):
            // those read the index or a ref, which porcelain status does
            // not fully describe.
            let arrived = w.take_status_arrival();
            if arrived {
                status_arrived = true;
            }
            // Its worker crashed again soon after being started again, so
            // it stopped rather than loop (#2589): say what is frozen and
            // how to retry.
            if w.take_stopped() {
                self.status = String::from(
                    "Git status stopped after its worker crashed twice: Source Control: Refresh starts it again",
                );
                claim_background_panic(git_worker::THREAD);
            }
            // The index may have moved in THIS repo — a stage/unstage in
            // croft or outside it, a commit, a stash — so the gutter's
            // staged bars for ITS files are stale. ANY reply arrival
            // invalidates, not only one that changed the summary: an
            // external `git add` moves the porcelain from " M" to "M "
            // while the summary stays equal (one change, a Modified
            // decoration, both times), and the bar must still flip to its
            // staged shade. Croft's own staging bypasses the status
            // debounce, so its bars land a tick after the command.
            // ponytail: any reply invalidates, not only ones that touch
            // staged lines — telling those apart means parsing the
            // porcelain per file, and the refetch is one `git show :0:`
            // per repo tab on these event ticks. Nothing is requested on
            // an idle tick, so nothing arrives and the idle sweep still
            // shells out nothing.
            if arrived {
                let ws_root = ws_root.to_path_buf();
                // Leave other workspaces' requests alone. A stale reply
                // frees its slot before the next refresh starts.
                for ((path, _), ticket) in &mut self.git_gutter_in_flight {
                    if self.roots.owning_root(path).is_some_and(|r| r == ws_root) {
                        *ticket = None;
                    }
                }
                for group in self.editor_layout.all_groups_mut(&mut self.editor) {
                    for ed in &mut group.editors {
                        let owned = ed
                            .path
                            .as_deref()
                            .and_then(|p| self.roots.owning_root(p))
                            .is_some_and(|r| r == ws_root);
                        if owned {
                            ed.git_index_for = None;
                        }
                    }
                }
            }
            if !this_changed {
                continue;
            }
            changed = true;
            let ws_root = ws_root.to_path_buf();
            let status = w.status().clone();
            if is_active && status.in_repo && self.default_branch_label.is_none() {
                self.ask_default_branch();
            }
            // HEAD moved in THIS repo (commit, checkout, pull): the cached
            // gutter baselines for ITS files are stale, as is blame; the
            // COMMITS graph refetches only for the active repo.
            let oid = status.head_oid.clone();
            if self.git_head_oids.get(&ws_root) != Some(&oid) {
                self.git_head_oids.insert(ws_root.clone(), oid);
                // The diff tag stores `scm_root()`, the git TOPLEVEL, which
                // is not the workspace root for a subdirectory workspace or
                // for a root reached through a symlink (git canonicalises
                // `--show-toplevel`). Record what the tag will compare with.
                heads_moved.push(status.repo_root.clone().unwrap_or_else(|| ws_root.clone()));
                if is_active {
                    self.refresh_commit_graph();
                }
                for group in self.editor_layout.all_groups_mut(&mut self.editor) {
                    for ed in &mut group.editors {
                        let owned = ed
                            .path
                            .as_deref()
                            .and_then(|p| self.roots.owning_root(p))
                            .is_some_and(|r| r == ws_root);
                        if owned {
                            ed.git_baseline_for = None;
                        }
                    }
                }
                self.blame_fetched = None;
                self.blame_fetched_seq = None;
                self.blame_gen = self.blame_gen.wrapping_add(1);
            }
        }
        if changed {
            self.refresh_activity_badges();
            // The overview rows track the same drains that feed the badge
            // (#162 review: sync_focus_flags runs on focus TRANSITIONS,
            // not per tick, so background-repo updates lagged).
            self.refresh_scm_repositories();
            // The Explorer dims git-ignored rows across EVERY root: each
            // worker's set is cwd-scoped to its root already, so the union
            // is exact. Single-root keeps the Arc clone (no set copy).
            if self.git_extra.is_empty() {
                self.tree.ignored = self.git.status().ignored.clone();
                self.tree.git_decorations = self.git.status().decorations.clone();
            } else {
                let mut union: std::collections::HashSet<PathBuf> =
                    self.git.status().ignored.as_ref().clone();
                let mut decorations = self.git.status().decorations.as_ref().clone();
                for (_, w) in &self.git_extra {
                    union.extend(w.status().ignored.iter().cloned());
                    // Roots can nest (a repo folder inside another root's
                    // tree), so a shared path keeps its strongest status.
                    for (path, &dec) in w.status().decorations.iter() {
                        let slot = decorations.entry(path.clone()).or_insert(dec);
                        *slot = (*slot).max(dec);
                    }
                }
                self.tree.ignored = std::sync::Arc::new(union);
                self.tree.git_decorations = std::sync::Arc::new(decorations);
            }
        }
        // A completed status refresh means HEAD or the index may have moved:
        // a Source Control diff re-reads its HEAD blob when its root's HEAD
        // oid changed, a staged / branch / previous-commit view re-runs its
        // `git diff` on every arrival (#471). This is the debounced cadence,
        // so a burst of writes costs one re-run, and a rebuilt view owes a
        // redraw even when the status itself was unchanged.
        let diffs_refreshed = (changed || status_arrived)
            && self.refresh_open_diff_views(true, &heads_moved, &std::collections::BTreeSet::new());
        changed || diffs_refreshed || test_rebound
    }

    /// Resolve the active repository's default branch on a thread of its
    /// own, unless that is already under way; [`Self::take_default_branch`]
    /// files the answer.
    pub(super) fn ask_default_branch(&mut self) {
        let root = self.active_scm_root.clone();
        if self
            .default_branch_ask
            .as_ref()
            .is_some_and(|(r, _)| *r == root)
        {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let asked = root.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::git::default_branch(&asked).ok());
        });
        self.default_branch_ask = Some((root, rx));
    }

    /// File the default branch [`Self::ask_default_branch`] resolved, if it
    /// is in and is for the repository still active.
    pub(super) fn take_default_branch(&mut self) {
        let Some((root, rx)) = self.default_branch_ask.as_ref() else {
            return;
        };
        let branch = match rx.try_recv() {
            Ok(branch) => branch,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        if *root == self.active_scm_root && self.default_branch_label.is_none() {
            self.default_branch_label = branch;
        }
        self.default_branch_ask = None;
    }

    /// Point the SCM surfaces at `active`'s repository: seed the panel
    /// from its worker's cached status, drop the outgoing repo's change
    /// list (rendering another repository's entries under this branch
    /// header would be wrong; the fresh list lands one worker roundtrip
    /// later), re-request it past the debounce, and refetch the COMMITS
    /// graph. Shared by the focus-follow switch and the remove-folder
    /// fallback (#150 review: assigning the field directly left the
    /// removed repo's panel on screen, since the switch-detect saw no
    /// difference).
    pub(super) fn seed_active_scm(&mut self, active: PathBuf) {
        // The line under the commit box describes the repository shown, as
        // a workspace switch keeps it (#2901).
        if active != self.active_scm_root {
            self.source_control.commit_feedback = None;
            self.source_control.commit_feedback_is_error = false;
            // 多仓库下切换活动仓库时退出上一个仓库的历史详情，并使仍在
            // 进行的详情加载过期，避免新仓库分支下继续显示旧仓库详情。
            self.leave_commit_detail();
            // 分支勾选属于仓库，换仓库后清掉；四个全局显示选项保留。
            self.reset_commit_graph_filter();
        }
        self.active_scm_root = active.clone();
        self.default_branch_label = None;
        // A lane diff belongs to the root it was asked for. Carried into
        // another repo the range names a branch that does not exist there,
        // and `branch_history_range` answers an unresolvable range with an
        // EMPTY vec rather than an error - so the panel would show a repo
        // with commits as having none, with nothing on screen saying why.
        self.graph_revspec = None;
        self.reset_graph_window_for_filter();
        self.clear_graph_branch_color_pin();
        let w = self.git_worker_for_root_mut(&active);
        w.bypass_debounce();
        w.request_status_and_changes();
        let worker = self.git_worker_for_root(&active);
        let (status, known) = (worker.status().clone(), worker.reported());
        self.source_control.status_known = known;
        self.source_control.set_status(status, Vec::new());
        self.refresh_scm_repositories();
        self.refresh_commit_graph();
    }

    /// Feed the Source Control empty state the repos one folder below the
    /// active root when that root is in none (#1227), so it offers to open
    /// them rather than `git init` around them. A depth-1 `read_dir`,
    /// rerun at most every two seconds while the card shows.
    pub(super) fn sync_nested_repos(&mut self) {
        if self.source_control.status.in_repo {
            self.source_control.nested_repos.clear();
            self.nested_repo_scan = None;
            return;
        }
        let root = self.active_scm_root.clone();
        let fresh = self
            .nested_repo_scan
            .as_ref()
            .is_some_and(|(r, at)| *r == root && at.elapsed() < Duration::from_secs(2));
        if fresh {
            return;
        }
        self.source_control.nested_repos = crate::git::child_repos(&root)
            .into_iter()
            .filter_map(|p| {
                let name = p.file_name()?.to_string_lossy().into_owned();
                Some((format!("{name}/"), p))
            })
            .collect();
        self.nested_repo_scan = Some((root, std::time::Instant::now()));
    }

    /// The git worker for a workspace root: the primary's, or the
    /// matching secondary's (#149).
    pub(super) fn git_worker_for_root(&self, ws_root: &Path) -> &GitWorker {
        self.git_extra
            .iter()
            .find(|(r, _)| r == ws_root)
            .map(|(_, w)| w)
            .unwrap_or(&self.git)
    }

    pub(super) fn git_worker_for_root_mut(&mut self, ws_root: &Path) -> &mut GitWorker {
        match self.git_extra.iter().position(|(r, _)| r == ws_root) {
            Some(i) => &mut self.git_extra[i].1,
            None => &mut self.git,
        }
    }

    /// The active repository's worker — what `self.git` meant while
    /// there was one root (#149).
    pub(super) fn scm_worker(&self) -> &GitWorker {
        self.git_worker_for_root(&self.active_scm_root)
    }

    /// Rebuild the multi-root repositories overview rows (#161) from the
    /// per-folder workers: called from the git drain (fresh statuses),
    /// the focus sync, and the seed (active-highlight moves with a row
    /// click). Empty — section hidden — with one folder.
    pub(super) fn refresh_scm_repositories(&mut self) {
        let rows = if self.roots.is_multi() {
            let roots: Vec<PathBuf> = self.roots.iter().map(Path::to_path_buf).collect();
            let labels = crate::workspace::root_display_labels(&roots);
            roots
                .iter()
                .zip(labels)
                .filter_map(|(ws, label)| {
                    let status = self.git_worker_for_root(ws).status();
                    if !status.in_repo {
                        return None;
                    }
                    Some(crate::widgets::source_control::RepoRow {
                        label,
                        branch: status.branch.clone(),
                        changes: status.changed_count,
                        active: *ws == self.active_scm_root,
                        workspace_root: ws.clone(),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        self.source_control.set_repositories(rows);
    }

    /// Let the ACTIVE repo's next debounced refresh through immediately —
    /// every Source Control mutation runs against the active repo (#149).
    pub(super) fn active_git_bypass_debounce(&mut self) {
        let ws = self.active_scm_root.clone();
        self.git_worker_for_root_mut(&ws).bypass_debounce();
    }

    fn drain_gutter_replies(&mut self) -> bool {
        let mut changed = false;
        while let Ok(reply) = self.git_gutter_rx.try_recv() {
            let key = (reply.path.clone(), reply.encoding);
            if self.git_gutter_in_flight.remove(&key) != Some(Some(reply.generation)) {
                continue;
            }
            for ed in self
                .editor_layout
                .all_groups_mut(&mut self.editor)
                .flat_map(|g| g.editors.iter_mut())
            {
                if ed.path.as_deref() == Some(&reply.path) && ed.encoding.name() == reply.encoding {
                    ed.set_git_head_lines(reply.path.clone(), reply.head.clone());
                    ed.set_git_index_lines(reply.path.clone(), reply.index.clone());
                    ed.git_index_fingerprint = reply.index_fingerprint;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Fetch HEAD and index baselines off the UI thread. A split showing the
    /// same path with the same encoding shares the fetch, including while
    /// the worker is running. The idle pass allocates nothing.
    pub(super) fn sync_git_gutters(&mut self) -> bool {
        use crate::idle_wait::SendToUi as _;
        let changed = self.drain_gutter_replies();
        #[cfg(not(test))]
        if crate::startup_gate::first_frame_pending() {
            return changed;
        }
        let generation = self.git_gutter_gen.wrapping_add(1);
        let mut pending = Vec::new();
        for ed in self
            .editor_layout
            .all_groups(&self.editor)
            .flat_map(|g| g.editors.iter())
        {
            let Some(path) = ed.path.as_deref() else {
                continue;
            };
            if ed.git_baseline_for.as_deref() == Some(path)
                && ed.git_index_for.as_deref() == Some(path)
            {
                continue;
            }
            let enc = ed.encoding;
            if self
                .git_gutter_in_flight
                .keys()
                .any(|(p, e)| p == path && *e == enc.name())
            {
                continue;
            }
            self.git_gutter_in_flight
                .insert((path.to_path_buf(), enc.name()), Some(generation));
            pending.push((path.to_path_buf(), enc));
        }
        if pending.is_empty() {
            return changed;
        }
        let roots: Vec<_> = self
            .roots
            .iter()
            .map(|ws| {
                let repo = self.git_worker_for_root(ws).status().repo_root.clone();
                (ws.to_path_buf(), repo)
            })
            .collect();
        self.git_gutter_gen = generation;
        let tx = self.git_gutter_tx.clone();
        let fetch = move || {
            for (path, enc) in pending {
                let root = roots
                    .iter()
                    .filter(|(ws, _)| path.starts_with(ws))
                    .max_by_key(|(ws, _)| ws.components().count())
                    .and_then(|(_, repo)| repo.clone())
                    .or_else(|| path.parent().and_then(crate::git::repo_toplevel));
                let decode = |bytes: Vec<u8>| {
                    crate::widgets::editor::decode_blob(&bytes, enc)
                        .map(|text| text.lines().collect())
                };
                let (head, index, index_fingerprint) = root
                    .as_ref()
                    .and_then(|root| {
                        // Git may report the physical checkout path while a
                        // tab was opened through a directory symlink (e.g.
                        // /var vs /private/var on macOS). Keep the final
                        // component intact, even for a tracked symlink.
                        let physical;
                        let rel = if let Ok(relative) = path.strip_prefix(root) {
                            relative
                        } else {
                            physical = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
                            physical.strip_prefix(root).ok()?
                        }
                        .to_str()?;
                        let raw = crate::git::read_bytes_at_index(root, rel).ok().flatten();
                        let index_fingerprint = raw.as_deref().map(crate::git::index_fingerprint);
                        let index = raw.and_then(decode);
                        let head = match crate::git::read_bytes_at_head(root, rel) {
                            Ok(bytes) => decode(bytes),
                            Err(_) if index.is_some() && crate::git::absent_at_head(root, rel) => {
                                Some(Default::default())
                            }
                            Err(_) => None,
                        };
                        Some((head, index, index_fingerprint))
                    })
                    .unwrap_or_default();
                let _ = tx.send_to_ui(GutterReply {
                    generation,
                    path,
                    encoding: enc.name(),
                    index_fingerprint,
                    head,
                    index,
                });
            }
        };
        #[cfg(not(test))]
        {
            if std::thread::Builder::new()
                .name("croft-git-gutter".into())
                .spawn(fetch)
                .is_err()
            {
                self.git_gutter_in_flight
                    .retain(|_, ticket| *ticket != Some(generation));
            }
            changed
        }
        #[cfg(test)]
        {
            fetch();
            self.drain_gutter_replies() || changed
        }
    }

    /// Drop the cached blame-fetch marker when `path` is the currently blamed
    /// file so the next [`Self::sync_blame`] refetches immediately (#1079).
    pub(super) fn invalidate_blame_for(&mut self, path: &Path) {
        if self.blame_fetched.as_deref() == Some(path) {
            self.blame_fetched = None;
            self.blame_fetched_seq = None;
            self.blame_gen = self.blame_gen.wrapping_add(1);
        }
    }

    /// Fetch per-line git blame for the active editor off-thread: immediately
    /// on active-file change, HEAD move, save, or external reload, and after a
    /// short debounce following edits so insertions/deletions do not blank
    /// blame across the rest of the file (#1079). Gated on the pref so a
    /// subprocess never runs when blame is off.
    pub(super) fn sync_blame(&mut self) {
        const LIVE_BLAME_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(400);
        const LIVE_BLAME_MAX_LINES: usize = 20_000;

        self.editor.blame_enabled = self.inline_blame_enabled;
        self.editor.provenance_overlay = self.provenance_overlay;
        let scope = editor_scope_id(&self.editor);
        self.editor.auto_close_pairs = self.auto_close_pairs_for(scope);
        self.editor.overwrite = self.overwrite_mode;
        self.editor.whitespace_mode =
            whitespace_mode_in(&self.language_prefs, self.whitespace_mode, scope);
        self.editor.indent_prefs = indent_prefs_in(&self.language_prefs, self.indent_prefs, scope);
        self.editor.save_cleanup = save_cleanup_in(&self.language_prefs, self.save_cleanup, scope);
        let wrap = self
            .language_prefs
            .get(scope)
            .and_then(|p| p.word_wrap)
            .unwrap_or(self.word_wrap);
        self.editor.set_wrap_default(wrap);
        if !self.inline_blame_enabled {
            self.blame_refetch_queued = false;
            return;
        }
        if self.editor.path.is_none() {
            self.blame_fetched = None;
            self.blame_fetched_seq = None;
            self.blame_refetch_queued = false;
            return;
        }
        let seq = self.editor.edit_seq;
        let same_path = self.blame_fetched.as_deref() == self.editor.path.as_deref();
        if same_path {
            if self.blame_fetched_seq == Some(seq) {
                return;
            }
            if self
                .editor
                .last_edit_at
                .is_some_and(|t| t.elapsed() < LIVE_BLAME_DEBOUNCE)
            {
                return;
            }
        }
        let Some(path) = self.editor.path.clone() else {
            return;
        };
        let dirty_live = self.editor.dirty && !self.editor.has_non_text_view();
        if same_path && dirty_live && self.editor.lines.len() > LIVE_BLAME_MAX_LINES {
            // Very large dirty buffers skip per-edit stdin piping; saving
            // still resets `blame_fetched` and refreshes from disk.
            self.blame_fetched_seq = Some(seq);
            return;
        }
        // Keep at most one `git blame` running at a time: if an earlier fetch
        // is still in flight on a slow repo, queue a single follow-up refresh
        // once it finishes instead of piling up overlapping git processes (#1079).
        if self.blame_in_flight.is_some() {
            self.blame_refetch_queued = true;
            return;
        }
        self.blame_fetched = Some(path.clone());
        self.blame_fetched_seq = Some(seq);
        // Pair `-C` and the pathspec with the OWNING workspace root
        // (#149): a secondary root's file blames within its own repo;
        // the cwd-relative pathspec stays consistent by construction.
        let root = self
            .roots
            .owning_root(&path)
            .unwrap_or_else(|| self.roots.primary())
            .to_path_buf();
        let Some(rel) = path
            .strip_prefix(&root)
            .ok()
            .and_then(|r| r.to_str())
            .map(String::from)
        else {
            // Outside the repo: no blame, but the marker is set so we don't
            // respawn every tick.
            self.editor.set_blame(path, None);
            return;
        };
        let contents = (dirty_live && self.editor.lines.len() <= LIVE_BLAME_MAX_LINES)
            .then(|| self.editor.disk_bytes_for_blame());
        self.blame_gen = self.blame_gen.wrapping_add(1);
        let generation = self.blame_gen;
        self.blame_in_flight = Some(generation);
        self.blame_refetch_queued = false;
        let tx = self.blame_tx.clone();
        std::thread::spawn(move || {
            use crate::idle_wait::SendToUi as _;
            let blame = match contents {
                Some(bytes) => crate::git::blame_contents(&root, &rel, &bytes),
                None => crate::git::blame(&root, &rel),
            };
            let _ = tx.send_to_ui((generation, path, blame));
        });
    }

    /// Install any blame reply whose generation is current and whose file is
    /// still the active editor. An empty result (untracked file, git
    /// unavailable) clears the annotation. Returns true when a reply landed so
    /// the frame redraws with it.
    pub(super) fn drain_blame(&mut self) -> bool {
        let mut changed = false;
        let mut finished_in_flight = false;
        while let Ok((generation, path, blame)) = self.blame_rx.try_recv() {
            if self.blame_in_flight == Some(generation) {
                self.blame_in_flight = None;
                finished_in_flight = true;
            }
            if generation == self.blame_gen && self.editor.path.as_deref() == Some(path.as_path()) {
                let data = if blame.is_empty() { None } else { Some(blame) };
                self.editor.set_blame(path, data);
                changed = true;
            }
        }
        if finished_in_flight && std::mem::take(&mut self.blame_refetch_queued) {
            self.sync_blame();
        }
        changed
    }

    /// The caret line's commit as the inline blame names it (#1556), full
    /// hash and short; when it names none, the status line says why.
    pub(super) fn caret_line_commit(&mut self) -> Option<(String, String)> {
        use crate::widgets::editor::LineBlame;
        let line = self.editor.cursor_row + 1;
        self.status = match self.editor.cursor_line_blame() {
            Some(LineBlame::Commit(c)) => {
                return Some((c.hash.clone(), c.short_hash().to_string()));
            }
            Some(LineBlame::Uncommitted) => format!("Line {line} has uncommitted changes"),
            None if !self.inline_blame_enabled => {
                String::from("Inline blame is off: Git: Toggle Inline Blame turns it on")
            }
            None => format!("Git has no commit for line {line}"),
        };
        None
    }

    /// Git: Open Commit for Line, and a click on the inline blame (#1556):
    /// the changes the caret line's commit made to this file, in the
    /// side-by-side diff a TIMELINE row opens (GitLens's Open Changes).
    pub(super) fn open_commit_for_line(&mut self) {
        if let Some((hash, _)) = self.caret_line_commit()
            && let Some(path) = self.editor.path.clone()
        {
            self.open_timeline_diff(path, hash);
        }
    }

    /// The pointer rested on the inline blame naming `hash` (#1556): fetch
    /// the commit's card off the UI thread, for [`Self::drain_blame_hover`].
    pub(super) fn hover_blame_card(&mut self, col: u16, row: u16, hash: String) {
        let shown = self.hover.popup.is_some();
        if shown && self.blame_hover.as_ref().is_some_and(|(h, _)| *h == hash) {
            return;
        }
        // The file's own folder is in its repository, as blame's is.
        let Some(dir) = self.editor.path.as_deref().and_then(Path::parent) else {
            return;
        };
        let dir = dir.to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        let job = hash.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::git::commit_card(&dir, &job));
        });
        // A word's hover still in flight must not land over the card.
        self.hover.request_id = None;
        self.hover.word = None;
        self.hover.anchor = Some((col, row));
        self.blame_hover = Some((hash, rx));
    }

    /// Show the inline blame's commit card once `git log` has it, if the
    /// pointer is still on an annotation naming that commit: a tab switch or
    /// caret move while git ran can put another commit's there. True when
    /// the card appeared.
    pub(super) fn drain_blame_hover(&mut self) -> bool {
        let Some((hash, card)) = self
            .blame_hover
            .as_ref()
            .and_then(|(hash, rx)| rx.try_recv().ok().map(|card| (hash.clone(), card)))
        else {
            return false;
        };
        let under = self
            .hover
            .dwell
            .cell()
            .and_then(|(c, r)| self.editor.blame_commit_at(c, r));
        if under != Some(hash.as_str()) {
            self.blame_hover = None;
            return false;
        }
        let card = card.unwrap_or_else(|e| format!("Could not read the commit: {e}"));
        self.hover.popup = Some(crate::widgets::hover_popup::HoverPopup::new(
            format!("{card}\n\nClick to open its changes (Git: Open Commit for Line)"),
            self.hover.anchor.unwrap_or((0, 0)),
        ));
        true
    }

    pub(super) fn dispatch_commit_menu_item(
        &mut self,
        item: crate::widgets::source_control::CommitMenuItem,
    ) {
        use crate::widgets::source_control::CommitMenuItem;
        match item {
            CommitMenuItem::CommitAndPush => self.commit_and_push_source_control(),
            CommitMenuItem::Push => self.push_source_control(),
            CommitMenuItem::Pull => self.pull_source_control(),
            CommitMenuItem::Sync => self.sync_source_control(),
            CommitMenuItem::CheckoutBranch => self.open_branch_picker(),
            CommitMenuItem::Stash => self.stash_source_control(),
            CommitMenuItem::StashPop => self.stash_pop_source_control(),
            CommitMenuItem::ViewStagedDiff => self.view_staged_diff_source_control(),
            CommitMenuItem::ViewPreviousCommitDiff => {
                self.view_previous_commit_diff_source_control()
            }
            CommitMenuItem::ViewDefaultBranchDiff => self.view_default_branch_diff_source_control(),
        }
    }

    pub(super) fn render_discard_confirm(&self, frame: &mut ratatui::Frame) {
        let Some(pd) = self.pending_discard.as_ref() else {
            return;
        };
        let title = format!(" {} ", crate::i18n::tr("DISCARD CHANGES?"));
        let frame_spec = ConfirmFrame {
            title: &title,
            accent: self.theme.ui(Color::Rgb(0xe7, 0x70, 0x70)),
            title_fg: Color::White,
            height: 8,
            inset: Inset::Wide,
        };
        draw_confirm(frame, self.theme, frame_spec, |frame, inner| {
            let warn_text = if pd.untracked {
                crate::i18n::tr("This will permanently delete the file from disk.")
            } else {
                crate::i18n::tr("This will overwrite your local changes from HEAD.")
            };
            let body = ratatui::text::Text::from(vec![
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    warn_text,
                    Style::default().fg(self.theme.ui(Color::White)),
                )),
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    truncate_for_display(&pd.rel_path, inner.width as usize),
                    Style::default().fg(self.theme.ui(Color::Rgb(0xeb, 0xcb, 0x8b))),
                )),
                ratatui::text::Line::from(""),
                yes_no_keys("es, discard"),
            ]);
            frame.render_widget(ratatui::widgets::Paragraph::new(body), inner);
        });
    }

    /// The unsaved-changes prompt in front of a commit or stash (#1438):
    /// names the unsaved files and offers Save All & Commit, Commit Anyway
    /// or Cancel, as VS Code does.
    pub(super) fn render_unsaved_scm_confirm(&self, frame: &mut ratatui::Frame) {
        let Some(pending) = self.pending_unsaved_scm.as_ref() else {
            return;
        };
        let accent = self.theme.ui(Color::Rgb(0xe5, 0xc0, 0x7b));
        let title = format!(" {} ", crate::i18n::tr("UNSAVED CHANGES"));
        let frame_spec = ConfirmFrame {
            title: &title,
            accent,
            title_fg: Color::Black,
            height: 8,
            inset: Inset::Wide,
        };
        let verb = pending.op.verb();
        draw_confirm(frame, self.theme, frame_spec, |frame, inner| {
            let n = pending.files.len();
            let names: Vec<String> = pending
                .files
                .iter()
                .map(|p| {
                    p.strip_prefix(&pending.root)
                        .unwrap_or(p)
                        .display()
                        .to_string()
                })
                .collect();
            let white = Style::default().fg(self.theme.ui(Color::White));
            let dim = Style::default().fg(self.theme.ui(Color::Rgb(0x9a, 0xa4, 0xb8)));
            let key = Style::default().fg(accent).add_modifier(Modifier::BOLD);
            let body = ratatui::text::Text::from(vec![
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    format!(
                        "{n} file{} {} unsaved changes: {}",
                        if n == 1 { "" } else { "s" },
                        if n == 1 { "has" } else { "have" },
                        names.join(", ")
                    ),
                    white,
                )),
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    format!("{verb} records the files on disk, without these edits."),
                    dim,
                )),
                ratatui::text::Line::from(""),
                ratatui::text::Line::from(vec![
                    ratatui::text::Span::styled("[S]", key),
                    ratatui::text::Span::raw(format!(" Save All & {verb}   ")),
                    ratatui::text::Span::styled("[C]", key),
                    ratatui::text::Span::raw(format!(" {verb} Anyway   ")),
                    ratatui::text::Span::styled("[Esc]", key),
                    ratatui::text::Span::raw(" Cancel"),
                ]),
            ]);
            frame.render_widget(
                ratatui::widgets::Paragraph::new(body).wrap(ratatui::widgets::Wrap { trim: false }),
                inner,
            );
        });
    }

    /// Confirmation modal for "Discard All Changes" — reverts every tracked
    /// edit to HEAD, so it gets the same red Y/N gate as a single discard.
    pub(super) fn render_discard_all_confirm(&self, frame: &mut ratatui::Frame) {
        if !self.pending_discard_all {
            return;
        }
        let frame_spec = ConfirmFrame {
            title: " DISCARD ALL CHANGES? ",
            accent: self.theme.ui(Color::Rgb(0xe7, 0x70, 0x70)),
            title_fg: Color::White,
            height: 7,
            inset: Inset::Wide,
        };
        draw_confirm(frame, self.theme, frame_spec, |frame, inner| {
            let body = ratatui::text::Text::from(vec![
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    "This reverts every tracked file to HEAD. Untracked files are kept.",
                    Style::default().fg(self.theme.ui(Color::White)),
                )),
                ratatui::text::Line::from(""),
                yes_no_keys("es, discard all"),
            ]);
            frame.render_widget(ratatui::widgets::Paragraph::new(body), inner);
        });
    }

    /// Confirmation modal for Drop Stash (#1128), in the Discard All style.
    /// Only Y drops: the pick that opened it was an Enter, and a second
    /// stray one must not delete the stash.
    pub(super) fn render_stash_drop_confirm(&self, frame: &mut ratatui::Frame) {
        let Some(pending) = &self.pending_stash_drop else {
            return;
        };
        let frame_spec = ConfirmFrame {
            title: " DROP STASH? ",
            accent: self.theme.ui(Color::Rgb(0xe7, 0x70, 0x70)),
            title_fg: Color::White,
            height: 8,
            inset: Inset::Wide,
        };
        draw_confirm(frame, self.theme, frame_spec, |frame, inner| {
            let white = Style::default().fg(self.theme.ui(Color::White));
            let body = ratatui::text::Text::from(vec![
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    pending.label.as_str(),
                    white.add_modifier(Modifier::BOLD),
                )),
                ratatui::text::Line::from(ratatui::text::Span::styled(
                    "This permanently deletes the stash.",
                    white,
                )),
                ratatui::text::Line::from(""),
                yes_no_keys("es, drop it"),
            ]);
            frame.render_widget(ratatui::widgets::Paragraph::new(body), inner);
        });
    }

    /// Source Control 面板当前是否有可切换的 CHANGES 文件：工作区条目或
    /// 历史详情的改动文件列表任一非空。F2/F3 只在有文件时接管按键。
    pub(super) fn source_control_has_change_files(&self) -> bool {
        match self.source_control.detail.as_ref() {
            Some(detail) => !detail.entries.is_empty(),
            None => !self.source_control.entries.is_empty(),
        }
    }

    /// CHANGES 文件列表顺序：工作区与历史详情都随当前显示方式——平铺按
    /// 逻辑行序（section 顺序 + 原始行序 / `detail.entries` 原序），tree
    /// 按目录树完整展开的深度优先顺序（与列表显示顺序一致）。同一文件同时
    /// 有 staged / unstaged 两条时两条都保留，与列表逐行切换一致。
    fn source_control_change_file_order(&self) -> Vec<usize> {
        if self.source_control.detail.is_some() {
            self.source_control.logical_detail_entry_order()
        } else {
            self.source_control.logical_entry_order()
        }
    }

    /// F2/F3 与 CHANGES 标题上下箭头：打开 CHANGES 的上一个/下一个文件，
    /// 不移动键盘焦点，方便连续按键逐个查看；到达首尾时保持不动。
    pub(super) fn step_source_control_change_file(&mut self, forward: bool) {
        let order = self.source_control_change_file_order();
        if order.is_empty() {
            return;
        }
        let selected = if self.source_control.detail.is_some() {
            self.source_control.detail_selected
        } else {
            self.source_control.selected_change
        };
        let current = selected.and_then(|sel| order.iter().position(|&i| i == sel));
        let target_pos = match (current, forward) {
            (None, true) => 0,
            (None, false) => order.len() - 1,
            (Some(pos), true) if pos + 1 < order.len() => pos + 1,
            (Some(pos), false) if pos > 0 => pos - 1,
            _ => return,
        };
        let Some(&idx) = order.get(target_pos) else {
            return;
        };
        let focus_editor = self.focus == Pane::Editor;
        self.source_control.select_change_reveal(idx);
        if self.source_control.detail.is_some() {
            self.open_commit_detail_entry_jump_focus(idx, None, focus_editor);
        } else {
            let root = self.scm_root();
            self.open_source_control_entry_in_focus(&root, idx, focus_editor);
        }
    }

    pub(super) fn handle_source_control_key(&mut self, key: KeyEvent) {
        if matches!(key.code, KeyCode::Esc) {
            // 历史详情态先退出详情回到工作区；没有详情时再按 Esc 才切回
            // Explorer，保持原有侧栏切换行为。
            if self.source_control.detail.is_some() {
                self.close_commit_detail();
                return;
            }
            self.set_sidebar_view(SidebarView::Explorer);
            return;
        }
        let cmd_or_ctrl = key.modifiers.contains(KeyModifiers::SUPER)
            || key.modifiers.contains(KeyModifiers::CONTROL);
        // 历史详情态只读查看 commit/比较：不允许暂存等写工作区的快捷键误触发。
        if self.source_control.detail.is_some()
            && cmd_or_ctrl
            && matches!(key.code, KeyCode::Char('a' | 'A' | 's' | 'S'))
        {
            return;
        }
        // Commit 消息只允许鼠标点击 Commit 按钮及其下拉菜单提交；不再提供
        // Enter / Ctrl+Enter 等键盘提交快捷键，避免编辑消息时误提交。
        // Cmd+A: select every entry row in the panel so a follow-up Cmd+S
        // stages them all in one go. Distinct from the editor's Cmd+A
        // (select-all text) which the user kept hitting in the SC pane
        // and getting the wrong scope.
        if cmd_or_ctrl && matches!(key.code, KeyCode::Char('a') | KeyCode::Char('A')) {
            let n = self.source_control.select_all_changes();
            self.status = format!("Selected {n} change(s)");
            return;
        }
        // Cmd+S: stage the selected entry, or every entry in the
        // multi-selection. Mirrors clicking the inline "+" icon but
        // sweeps across the whole selection.
        if cmd_or_ctrl && matches!(key.code, KeyCode::Char('s') | KeyCode::Char('S')) {
            self.stage_selected_source_control_entries();
            return;
        }
        self.source_control.settle_keys();
        // `B` in Source Control's lists folds or unfolds the commit
        // composer, as the palette's Git: Toggle Commit Box and a click on
        // its header do. The message field keeps plain letters for typing.
        if self.source_control.keys != KeyStop::Message
            && self.source_control.status.in_repo
            && !cmd_or_ctrl
            && !key.modifiers.contains(KeyModifiers::ALT)
            && matches!(key.code, KeyCode::Char('b' | 'B'))
        {
            self.toggle_source_control_commit_box();
            return;
        }
        match self.source_control.keys {
            KeyStop::Repositories => return self.handle_repositories_key(key),
            KeyStop::Commits => return self.handle_commit_graph_key(key),
            KeyStop::List => {
                if self.source_control.detail.is_some() {
                    return self.handle_commit_detail_entries_key(key);
                }
                return self.handle_source_control_list_key(key);
            }
            KeyStop::Card => return self.handle_card_key(key),
            KeyStop::Message => {
                if self.source_control.detail.is_some() {
                    return self.handle_commit_detail_message_key(key);
                }
            }
        }
        if self.vim.enabled
            && key.code == KeyCode::Char('w')
            && key.modifiers == KeyModifiers::CONTROL
        {
            self.source_control.backspace_word();
            self.poke_cursor();
            return;
        }
        if is_clipboard_paste_key(key) {
            if let Some(text) = self.clipboard_text() {
                self.source_control.insert_str(&text);
                self.poke_cursor();
            }
            return;
        }
        match key.code {
            KeyCode::Backspace => {
                self.source_control.backspace();
                self.poke_cursor();
            }
            KeyCode::Delete => {
                self.source_control.delete_char();
                self.poke_cursor();
            }
            KeyCode::Left => {
                self.source_control.move_cursor_left();
                self.poke_cursor();
            }
            KeyCode::Right => {
                self.source_control.move_cursor_right();
                self.poke_cursor();
            }
            // Home/End stay on the caret's line; with Ctrl they take the
            // whole message (#1334).
            KeyCode::Home if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.source_control.message_start();
                self.poke_cursor();
            }
            KeyCode::End if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.source_control.message_end();
                self.poke_cursor();
            }
            KeyCode::Home => {
                self.source_control.home();
                self.poke_cursor();
            }
            KeyCode::End => {
                self.source_control.end();
                self.poke_cursor();
            }
            // In a multi-line message Up/Down move between its lines; on
            // its first line Up scrolls the change list, and on its last
            // line Down steps into the list (#871), as Tab does.
            KeyCode::Up => {
                if self.source_control.move_cursor_up() {
                    self.poke_cursor();
                } else {
                    self.source_control.scroll_up(1);
                }
            }
            KeyCode::Down => {
                if self.source_control.move_cursor_down() {
                    self.poke_cursor();
                } else if !self.source_control.focus_list() {
                    self.source_control.scroll_down(1);
                }
            }
            // Tab steps to the change list, or past an empty one to COMMITS
            // (#871), so a clean repository still reaches its history;
            // Shift+Tab goes back up to REPOSITORIES, or round to COMMITS.
            KeyCode::Tab => self.step_source_control_keys(true),
            KeyCode::BackTab => self.step_source_control_keys(false),
            // Enter（含 Shift/Alt）只换行（提交消息正文），不提交；Cmd/Ctrl+
            // Enter 也不提交：提交只允许鼠标点击 Commit 按钮，避免误操作。
            KeyCode::Enter
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER) =>
            {
                self.source_control.insert_char('\n');
                self.poke_cursor();
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT)
                    && !key.modifiers.contains(KeyModifiers::SUPER) =>
            {
                self.source_control.insert_char(c);
                self.poke_cursor();
            }
            _ => {}
        }
    }

    /// Keys while the change list holds the keyboard (#871): Up/Down move
    /// the selection, Left folds the selected row's section and Right
    /// unfolds it again, Enter opens its diff, Space or `s` stages it, `u`
    /// unstages it, and Backspace, Delete or `d` asks before discarding it.
    /// Tab, or Up from the first row, returns to the message box. Rows
    /// folded out of sight do not act on Enter or the action keys.
    /// 历史详情态下变更列表的按键：Up/Down 移动文件选择，Enter 打开选中
    /// 文件的 diffview；不提供 stage/unstage/discard 等工作区写操作。
    pub(super) fn handle_commit_detail_entries_key(&mut self, key: KeyEvent) {
        use crate::git::ChangeSection;
        let has_mod = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        let selected = self.source_control.detail_selected;
        let selected_dir = self
            .source_control
            .detail_selected_dir
            .clone()
            .filter(|path| {
                !has_mod && self.source_control.dir_visible(ChangeSection::Changes, path)
            });
        let sc = &mut self.source_control;
        match (key.code, selected) {
            (KeyCode::BackTab, _) => self.step_source_control_keys(false),
            (KeyCode::Tab, _) => self.step_source_control_keys(true),
            (KeyCode::Char('r'), _) if !has_mod => self.refresh_source_control_from_key(),
            (KeyCode::Char('t'), _) if !has_mod => sc.toggle_changes_view(),
            (KeyCode::Left, _) if !has_mod => {
                if let Some(path) = selected_dir.as_deref() {
                    sc.collapse_change_dir(ChangeSection::Changes, path);
                } else {
                    sc.collapse_section(ChangeSection::Changes);
                }
            }
            (KeyCode::Right, _) if !has_mod => {
                if let Some(path) = selected_dir.as_deref() {
                    sc.expand_change_dir(ChangeSection::Changes, path);
                } else {
                    sc.expand_section(ChangeSection::Changes);
                }
            }
            (KeyCode::Up, _) if !has_mod => {
                if !sc.move_selection(true) {
                    sc.keys = KeyStop::Message;
                    if sc.commit_collapsed {
                        sc.settle_keys();
                    }
                }
            }
            (KeyCode::Down, _) if !has_mod => {
                sc.move_selection(false);
            }
            (KeyCode::Enter, _) if !has_mod && selected_dir.is_some() => {
                if let Some(path) = selected_dir.as_deref() {
                    sc.toggle_change_dir(ChangeSection::Changes, path);
                }
            }
            (KeyCode::Enter, Some(idx)) if !has_mod && sc.entry_visible(idx) => {
                self.open_commit_detail_entry(idx);
            }
            _ => {}
        }
    }

    /// 历史详情态下只读 COMMIT 消息区的按键：上下/翻页/Home/End 滚动长
    /// message，Tab 切到其他区域；不接受文本输入。
    pub(super) fn handle_commit_detail_message_key(&mut self, key: KeyEvent) {
        let has_mod = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        match key.code {
            KeyCode::Tab => self.step_source_control_keys(true),
            KeyCode::BackTab => self.step_source_control_keys(false),
            KeyCode::Up if !has_mod => self.source_control.scroll_detail_message(-1),
            KeyCode::Down if !has_mod => self.source_control.scroll_detail_message(1),
            KeyCode::PageUp if !has_mod => {
                let page = self.source_control.detail_message_page() as isize;
                self.source_control.scroll_detail_message(-page);
            }
            KeyCode::PageDown if !has_mod => {
                let page = self.source_control.detail_message_page() as isize;
                self.source_control.scroll_detail_message(page);
            }
            KeyCode::Home if !has_mod => self.source_control.detail_message_home(),
            KeyCode::End if !has_mod => self.source_control.detail_message_end(),
            _ => {}
        }
    }

    pub(super) fn handle_source_control_list_key(&mut self, key: KeyEvent) {
        if self.source_control.detail.is_some() {
            return self.handle_commit_detail_entries_key(key);
        }
        use crate::git::ChangeSection;
        let has_mod = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        let selected = self.source_control.selected_change.filter(|_| !has_mod);
        let selected_dir = self
            .source_control
            .selected_dir
            .clone()
            .filter(|(section, path)| {
                !has_mod && self.source_control.dir_visible(*section, path)
            });
        let section = selected
            .and_then(|i| self.source_control.entries.get(i))
            .map(|e| e.kind.section());
        let visible = selected.is_some_and(|i| self.source_control.entry_visible(i));
        // Stage acts on a row outside Staged and Unstage on a Staged one, as
        // the mouse's row actions do: a partly staged file has a row in
        // each, and `git add` from its Staged row (or `git reset` from its
        // Changes row) would undo the half the user kept apart.
        let staged = section == Some(ChangeSection::Staged);
        let sc = &mut self.source_control;
        match (key.code, selected) {
            // Source Control's Tab stops, in VS Code's order (#871): the
            // message box, the change list, COMMITS, and round again.
            (KeyCode::BackTab, _) => self.step_source_control_keys(false),
            (KeyCode::Tab, _) => self.step_source_control_keys(true),
            (KeyCode::Char('r'), _) => self.refresh_source_control_from_key(),
            (KeyCode::Char('t'), _) if !has_mod => sc.toggle_changes_view(),
            (KeyCode::Left, _) if !has_mod => {
                if let Some((dir_section, path)) = selected_dir.as_ref() {
                    sc.collapse_change_dir(*dir_section, path);
                } else if let Some(section) = section {
                    sc.collapse_section(section);
                }
            }
            (KeyCode::Right, _) if !has_mod => {
                if let Some((dir_section, path)) = selected_dir.as_ref() {
                    sc.expand_change_dir(*dir_section, path);
                } else {
                    let target = section.or_else(|| {
                        const ORDER: [ChangeSection; 4] = [
                            ChangeSection::Conflicts,
                            ChangeSection::Staged,
                            ChangeSection::Changes,
                            ChangeSection::Untracked,
                        ];
                        ORDER
                            .into_iter()
                            .find(|s| sc.collapsed_sections.contains(s))
                    });
                    if let Some(section) = target {
                        sc.expand_section(section);
                    }
                }
            }
            (KeyCode::Up, _) => {
                if !sc.move_selection(true) {
                    sc.keys = KeyStop::Message;
                    if sc.commit_collapsed {
                        sc.settle_keys();
                    }
                }
            }
            (KeyCode::Down, _) => {
                sc.move_selection(false);
            }
            (KeyCode::Enter, _) if !has_mod && selected_dir.is_some() => {
                if let Some((dir_section, path)) = selected_dir.as_ref() {
                    sc.toggle_change_dir(*dir_section, path);
                }
            }
            (KeyCode::Enter, Some(idx)) if visible => self.open_source_control_entry(idx),
            (KeyCode::Char(' ' | 's'), Some(idx)) if visible && !staged => {
                self.stage_source_control_entry(idx)
            }
            (KeyCode::Char('u'), Some(idx)) if visible && staged => {
                self.unstage_source_control_entry(idx)
            }
            (KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('d'), Some(idx)) if visible => {
                self.request_discard_source_control_entry(idx)
            }
            _ => {}
        }
    }

    /// *Git: Open Changes*, *Stage Changes*, *Unstage Changes* and *Discard
    /// Changes* (#871). While Source Control's change list has the keys they
    /// do what its own `Enter`, `S`, `U` and `D` do to the selected row,
    /// which are their shortcuts; anywhere else they act on the open file
    /// (a diff tab's file), as VS Code's do, once a fresh read of the
    /// repository's changes lands ([`Self::drain_git_file_lookup`]). A file
    /// with a row in each section gives Unstage its Staged row and the
    /// others its Changes row.
    pub(super) fn git_file_command(&mut self, command: GitFileCommand) {
        if self.focus == Pane::Tree
            && self.sidebar_view == SidebarView::SourceControl
            && self.source_control.keys == KeyStop::List
        {
            let key = KeyEvent::new(command.key(), KeyModifiers::NONE);
            self.handle_source_control_list_key(key);
            return;
        }
        let Some(path) = self.open_file_path() else {
            self.status = String::from("No file is open");
            return;
        };
        let folder = self.active_scm_root.clone();
        // One at a time, in the order they were run: each reads the changes
        // after the one before it has acted, so Stage then Unstage sees
        // what Stage staged. Every command joins the back of the line, and
        // the line starts its head, so a command run while an earlier one
        // waits (behind a discard's question, say) never jumps ahead of it.
        self.git_file_queue.push_back((command, path, folder));
        self.start_next_git_file_command();
    }

    /// Read `folder`'s repository's changes off the UI thread for
    /// `command` on `path`; [`Self::drain_git_file_lookup`] finishes it.
    fn start_git_file_lookup(&mut self, command: GitFileCommand, path: PathBuf, folder: PathBuf) {
        let root = self
            .git_worker_for_root(&folder)
            .status()
            .repo_root
            .clone()
            .unwrap_or_else(|| folder.clone());
        let job = crate::jobs::Job::spawn("git-file-command", crate::jobs::Start::Now, move || {
            (crate::git::query(&root), crate::git::query_changes(&root))
        });
        match job {
            Ok(job) => {
                self.status = String::from("Git: reading changes\u{2026}");
                self.git_file_lookup = Some(GitFileLookup {
                    command,
                    path,
                    folder,
                    job,
                });
            }
            Err(e) => self.status = format!("Could not read the changes: {e}"),
        }
    }

    /// The file the open tab shows: a diff tab's file, the old side of a
    /// deletion (whose new side is `/dev/null`), else the editor's file. A
    /// deletion's view names its file relative to the repository.
    fn open_file_path(&self) -> Option<PathBuf> {
        let diff_file = self.editor.diff.as_ref().map(|d| {
            if d.right_path == Path::new("/dev/null") {
                d.left_path.clone()
            } else {
                d.right_path.clone()
            }
        });
        let path = diff_file.or_else(|| self.editor.path.clone())?;
        Some(if path.is_relative() {
            self.scm_root().join(path)
        } else {
            path
        })
    }

    /// Finish a *Git: … Changes* command once its read of the changes has
    /// landed: show the fresh list and act on the open file's row. True
    /// when something changed on screen.
    pub(super) fn drain_git_file_lookup(&mut self) -> bool {
        // A discard asking first holds every command: one whose read is in
        // flight goes back to the front of the line and reads again once
        // the question is answered, so it neither replaces the file the
        // question is about nor acts behind it on what the read saw before
        // the answer.
        if self.pending_discard.is_some() {
            if let Some(lookup) = self.git_file_lookup.take() {
                self.git_file_queue
                    .push_front((lookup.command, lookup.path, lookup.folder));
            }
            return false;
        }
        let started = self.start_next_git_file_command();
        let reply = match self.git_file_lookup.as_ref().map(|l| l.job.poll()) {
            None | Some(crate::jobs::Poll::Pending) => return started,
            Some(crate::jobs::Poll::Done(reply)) => Some(reply),
            // Its thread crashed, and the crash notice said so.
            Some(crate::jobs::Poll::Died) => None,
        };
        let Some(lookup) = self.git_file_lookup.take() else {
            return started;
        };
        self.finish_git_file_lookup(lookup, reply);
        self.start_next_git_file_command();
        true
    }

    /// Start the next waiting *Git: … Changes* command, unless one is still
    /// reading or a discard is asking first: a command that ran meanwhile
    /// would act behind the question, and a second Discard would replace
    /// the file the open question is about. The queue moves on once the
    /// question is answered either way. True when one started.
    fn start_next_git_file_command(&mut self) -> bool {
        if self.git_file_lookup.is_some() || self.pending_discard.is_some() {
            return false;
        }
        let Some((command, path, folder)) = self.git_file_queue.pop_front() else {
            return false;
        };
        self.start_git_file_lookup(command, path, folder);
        true
    }

    /// Act on the open file's row in the changes `reply` read, against the
    /// repository root that read found: before git's first status lands the
    /// app's own idea of the root is the workspace folder, which for a
    /// folder inside a repository is not where git's paths start.
    fn finish_git_file_lookup(
        &mut self,
        lookup: GitFileLookup,
        reply: Option<(crate::git::GitStatus, Vec<crate::git::ChangeEntry>)>,
    ) {
        let Some((status, entries)) = reply else {
            self.status = String::from("Could not read the changes");
            return;
        };
        if lookup.folder != self.active_scm_root {
            self.status =
                String::from("Git: cancelled: Source Control moved to another repository");
            return;
        }
        let root = status.repo_root.clone().unwrap_or(lookup.folder);
        let Some(rel) = relative_to_repo(&lookup.path, &root) else {
            self.status = format!("{} is outside the repository", lookup.path.display());
            return;
        };
        self.source_control.set_status(status, entries);
        let Some(idx) = self.change_row_for(lookup.command, &rel) else {
            return;
        };
        match lookup.command {
            GitFileCommand::Open => self.open_source_control_entry_in(&root, idx),
            GitFileCommand::Stage => self.stage_source_control_entry_in(&root, idx),
            GitFileCommand::Unstage => self.unstage_source_control_entry_in(&root, idx),
            GitFileCommand::Discard => self.request_discard_source_control_entry_in(&root, idx),
        }
    }

    /// The change list's row for `rel` that `command` acts on, or `None`
    /// with the status line saying why.
    fn change_row_for(&mut self, command: GitFileCommand, rel: &str) -> Option<usize> {
        use crate::git::ChangeSection;
        let rows: Vec<(usize, bool)> = self
            .source_control
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.path == rel)
            .map(|(i, e)| (i, e.kind.section() == ChangeSection::Staged))
            .collect();
        let staged = rows.iter().find(|(_, staged)| *staged).map(|(i, _)| *i);
        let changed = rows.iter().find(|(_, staged)| !*staged).map(|(i, _)| *i);
        let row = match command {
            GitFileCommand::Unstage => staged,
            GitFileCommand::Stage => changed,
            GitFileCommand::Open | GitFileCommand::Discard => changed.or(staged),
        };
        if row.is_none() {
            self.status = match (command, rows.is_empty()) {
                (_, true) => format!("No changes in {rel}"),
                (GitFileCommand::Unstage, false) => format!("No staged changes in {rel}"),
                _ => format!("No unstaged changes in {rel}"),
            };
        }
        row
    }

    /// Tab (`forward`) or Shift+Tab in Source Control (#871): the keys go
    /// to the next of the view's stops on screen, in VS Code's order
    /// (REPOSITORIES, the message box, the change list, COMMITS; or with no
    /// repository, REPOSITORIES and the card's buttons), round again past
    /// either end.
    pub(super) fn step_source_control_keys(&mut self, forward: bool) {
        match self.source_control.next_stop(forward) {
            KeyStop::Repositories => self.source_control.focus_repositories(),
            KeyStop::Message => self.source_control.keys = KeyStop::Message,
            KeyStop::List => {
                self.source_control.focus_list();
            }
            KeyStop::Commits => self.focus_commit_graph(),
            KeyStop::Card => self.source_control.focus_card(forward),
        }
    }

    /// Show the repository of workspace folder `root` in Source Control,
    /// pinned there (#161) until the focus next crosses folders: what a
    /// click on its REPOSITORIES row, or Enter on it, does.
    pub(super) fn pin_scm_repository(&mut self, root: PathBuf) {
        self.scm_pin = Some(root.clone());
        self.seed_active_scm(root);
    }

    /// A key while REPOSITORIES has the keys (#871): the arrows, Home and
    /// End move its keyboard row, Enter or Space shows that row's
    /// repository, R refreshes, and Tab / Shift+Tab go on to the message
    /// box (or the card) / back round to COMMITS.
    pub(super) fn handle_repositories_key(&mut self, key: KeyEvent) {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return;
        }
        let sc = &mut self.source_control;
        match key.code {
            KeyCode::Tab => self.step_source_control_keys(true),
            KeyCode::BackTab => self.step_source_control_keys(false),
            KeyCode::Up => sc.move_repo_cursor(-1),
            KeyCode::Down => sc.move_repo_cursor(1),
            KeyCode::Home => sc.repo_cursor = 0,
            KeyCode::End => sc.move_repo_cursor(isize::MAX),
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(root) = sc.repo_under_cursor().map(|r| r.workspace_root.clone()) {
                    self.pin_scm_repository(root);
                }
            }
            KeyCode::Char('r' | 'R') => self.refresh_source_control_from_key(),
            _ => {}
        }
    }

    /// A key while the no-repository card has the keys (#871): Tab and
    /// Shift+Tab walk its buttons and then go on round the view, Up and
    /// Down walk the buttons, Enter or Space presses the one with the
    /// keys, and R refreshes.
    pub(super) fn handle_card_key(&mut self, key: KeyEvent) {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return;
        }
        let sc = &mut self.source_control;
        match key.code {
            KeyCode::Tab => {
                if !sc.move_card_button(true) {
                    self.step_source_control_keys(true);
                }
            }
            KeyCode::BackTab => {
                if !sc.move_card_button(false) {
                    self.step_source_control_keys(false);
                }
            }
            KeyCode::Up => {
                sc.move_card_button(false);
            }
            KeyCode::Down => {
                sc.move_card_button(true);
            }
            KeyCode::Enter | KeyCode::Char(' ') => match sc.keyed_card_button() {
                Some(CardButton::Initialize) => self.initialize_repository(),
                Some(CardButton::Open(repo)) => self.change_workspace_root(repo),
                None => {}
            },
            KeyCode::Char('r' | 'R') => self.refresh_source_control_from_key(),
            _ => {}
        }
    }

    /// Git: Initialize Repository from the Command Palette (#871): what the
    /// no-repository card's button does, which itself refuses a folder
    /// inside a repository. In one whose subfolders are repositories (where
    /// the card offers only their Open, as `git init` would wrap them), a
    /// line says why not.
    pub(super) fn initialize_repository_command(&mut self) {
        let folder = self.active_scm_root.clone();
        if !crate::git::child_repos(&folder).is_empty() {
            self.status = format!(
                "{} holds repositories in its subfolders: open one from Source Control",
                folder.display()
            );
            return;
        }
        self.initialize_repository();
    }

    /// COMMITS takes the keys (#871), its first row picked when none is.
    pub(super) fn focus_commit_graph(&mut self) {
        self.source_control.keys = KeyStop::Commits;
        if !self.commit_graph.has_selection() {
            self.commit_graph.select_working_tree();
        }
    }

    /// COMMITS 当前是否在编辑器标签页中显示（活动标签页为 COMMITS 视图）。
    pub(super) fn commit_graph_in_editor(&self) -> bool {
        self.editor.commit_graph_view
    }

    /// COMMITS 是否处于可操作的位置：活动编辑器标签页，或 Source Control
    /// 侧栏正显示 COMMITS。
    pub(super) fn commit_graph_visible_for_keys(&self) -> bool {
        self.commit_graph_in_editor()
            || (self.show_tree && self.sidebar_view == SidebarView::SourceControl)
    }

    /// 在编辑器区打开 COMMITS 视图（像打开文件一样新建/聚焦标签页），把
    /// 键盘焦点交给编辑器并确保提交图处于展开状态。
    pub(super) fn open_commit_graph_in_editor(&mut self) {
        if !self.source_control.status.in_repo {
            return;
        }
        // 离开文本标签前先清掉属于它的编辑器临时态（Vim 临态、补全、
        // 参数提示、片段），打开/复用 COMMITS 后再关闭内联查找栏，避免
        // 查找栏盖在图上或把 COMMITS 的按键吞进查找栏。
        self.leave_editor_tab(true);
        self.commit_graph.collapsed = false;
        self.editor.open_commit_graph();
        self.settle_text_editor_transients_for_graph();
        self.focus_pane(Pane::Editor);
        self.status = String::from("Opened COMMITS in Editor");
    }

    /// Git: Refresh (`R` in Source Control's lists, #871): what the header's
    /// refresh button does.
    pub(super) fn refresh_source_control_from_key(&mut self) {
        self.source_control.commit_feedback = None;
        self.source_control.commit_feedback_is_error = false;
        self.refresh_source_control();
        self.status = String::from("Refreshed Source Control");
    }

    /// Git: Toggle Commit Box: the palette's route to the same fold as a
    /// click on the commit composer's section header, showing Source
    /// Control first when it is not up.
    pub(super) fn toggle_source_control_commit_box(&mut self) {
        if self.sidebar_view != SidebarView::SourceControl || !self.show_tree {
            self.set_sidebar_view(SidebarView::SourceControl);
        }
        self.source_control.toggle_commit_collapsed();
        if self.source_control.commit_collapsed {
            self.source_control.settle_keys();
        } else {
            self.source_control.keys = KeyStop::Message;
            self.poke_cursor();
        }
    }

    /// A key while COMMITS has the keys (#871): the arrows, Home / End and
    /// PageUp / PageDown pick a commit, Enter opens its changes, Left and
    /// Right collapse and expand the section, R refreshes, and Tab /
    /// Shift+Tab go on to the message box / back to the change list.
    pub(super) fn handle_commit_graph_key(&mut self, key: KeyEvent) {
        // COMMITS 有焦点时 Ctrl/Cmd+F 打开按 commit 号或提交信息查找，与 `/` 同效。
        if matches!(key.code, KeyCode::Char('f' | 'F'))
            && key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
            && !key.modifiers.contains(KeyModifiers::ALT)
        {
            self.open_commit_find_popup();
            return;
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return;
        }
        // 方向键、PgUp/PgDn、Home/End 移动选中行后，要像鼠标点击 commit 行
        // 一样立即更新 CHANGES 与 COMMIT，不再需要按 Enter。先记下移动前的
        // 选中，移动后只有选择真正变化时才触发，避免列表边界重复请求。
        let before_selection = (
            self.commit_graph.selected_working_tree(),
            self.commit_graph.selected_commit().map(|c| c.hash.clone()),
        );
        let in_editor = self.commit_graph_in_editor();
        let graph = &mut self.commit_graph;
        let open = !graph.collapsed;
        match key.code {
            // On round to REPOSITORIES or the message box; back to the
            // change list, or past an empty one to the message box. 在编辑区
            // 承载 COMMITS 时不切换侧栏的 Tab 停止点。
            KeyCode::Tab if !in_editor => self.step_source_control_keys(true),
            KeyCode::BackTab if !in_editor => self.step_source_control_keys(false),
            KeyCode::Up if open => graph.move_selection(-1),
            KeyCode::Down if open => graph.move_selection(1),
            KeyCode::Char('j') if open => self.commit_graph_navigate(true),
            KeyCode::Char('k') if open => self.commit_graph_navigate(false),
            KeyCode::PageUp if open => {
                let page = graph.page() as isize;
                graph.move_selection(-page);
            }
            KeyCode::PageDown if open => {
                let page = graph.page() as isize;
                graph.move_selection(page);
            }
            KeyCode::Home if open => graph.select_working_tree(),
            KeyCode::End if open => {
                if graph.commit_count() == 0 {
                    graph.select_working_tree();
                } else {
                    let last = graph.last_row();
                    graph.select(last);
                }
            }
            KeyCode::Left if open => graph.toggle_collapse(),
            KeyCode::Right if !open => graph.toggle_collapse(),
            KeyCode::Enter if open => {
                if graph.selected_working_tree() {
                    self.close_commit_detail();
                } else if let Some((hash, short)) = graph
                    .selected_commit()
                    .map(|c| (c.hash.clone(), c.short_hash.clone()))
                {
                    self.open_commit_detail(&hash, &short);
                }
            }
            KeyCode::Char('r' | 'R') => self.refresh_source_control_from_key(),
            KeyCode::Char('f' | 'F') => self.open_commit_filter_popup(),
            KeyCode::Char('s' | 'S') => self.open_commit_settings_popup(),
            KeyCode::Char('/') => self.open_commit_find_popup(),
            _ => {}
        }
        let after_selection = (
            self.commit_graph.selected_working_tree(),
            self.commit_graph.selected_commit().map(|c| c.hash.clone()),
        );
        if after_selection != before_selection
            && matches!(
                key.code,
                KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End
            )
        {
            self.sync_commit_detail_to_selection();
        }
    }

    /// 当前是否处于历史详情态：已显示详情，或正在加载单提交 / 比较详情。
    /// 两 commit 比较与 Compare with Working Tree 的加载状态都是
    /// `Loading git diff <左>..<右或 working tree>…`，单提交详情是
    /// `Loading commit <短 hash>…`。
    fn in_commit_detail(&self) -> bool {
        self.source_control.detail.is_some()
            || self.status.starts_with("Loading commit ")
            || (self.status.starts_with("Loading git diff ") && self.status.contains(".."))
    }

    /// COMMITS 键盘移动选中行后的详情同步：与鼠标点击 commit / working tree
    /// 行一致，选中 commit 立即加载其详情（CHANGES + COMMIT），选中 working
    /// tree 回到可编辑工作区视图。
    fn sync_commit_detail_to_selection(&mut self) {
        if self.commit_graph.selected_working_tree() {
            if self.in_commit_detail() {
                self.close_commit_detail();
            }
            return;
        }
        if let Some((hash, short)) = self
            .commit_graph
            .selected_commit()
            .map(|c| (c.hash.clone(), c.short_hash.clone()))
        {
            self.open_commit_detail(&hash, &short);
        }
    }

    /// A workspace switch's part for Source Control: the git side
    /// collapses to the new primary root (#149). The secondary workers go
    /// with their roots, the active repository is `root`, and the
    /// per-repository HEAD markers start over. The worker is rebound before
    /// any query, or the next status request ran against the root captured
    /// at start and the panel kept reporting the old repository's state, or
    /// "no repo", after a Make Root into a real git tree. Until the new
    /// root's status lands, the card the old one may have left does not
    /// take the keys (#871), and the line under the commit box, which told
    /// the old repository's last commit, push or pull, is empty (#2901). The
    /// old repository's graph goes before the refresh refetches it for
    /// `root`; a reply still in flight for the old root is dropped by the
    /// drain's root tag.
    pub(super) fn rebind_source_control(&mut self, root: &Path) {
        self.git_extra.clear();
        self.active_scm_root = root.to_path_buf();
        self.git_head_oids.clear();
        self.git.bypass_debounce();
        self.git.set_root(root.to_path_buf());
        self.source_control.status_known = false;
        self.source_control.commit_feedback = None;
        self.source_control.commit_feedback_is_error = false;
        // 切换仓库时退出历史详情态，并使旧仓库进行中的详情加载过期。
        self.leave_commit_detail();
        self.refresh_git_status_debounced();
        self.commit_graph.clear();
        self.reset_commit_graph_filter();
        self.refresh_source_control();
    }

    pub(super) fn refresh_source_control(&mut self) {
        // Non-blocking: post a StatusAndChanges request and let the worker
        // reply via `git_response_rx`. The panel paints immediately from
        // whatever entries the last drain installed (typically <400 ms
        // old via the FS-watcher tick); the fresh state lands within one or
        // two frames after the click. StatusAndChanges (not just Changes) so
        // the branch sync counts (`↑1` / `↓N`) and dirty flag refresh too —
        // a commit changes those without changing the file list. Still off
        // the UI thread, so no synchronous `git status` stall.
        let ws = self.active_scm_root.clone();
        self.git_worker_for_root_mut(&ws)
            .request_status_and_changes();
        self.refresh_commit_graph();
    }

    /// Refetch the COMMITS graph off-thread: `git log --topo-order` plus the
    /// pure lane layout both run as the `commit-graph` job, and the finished
    /// rows come back tagged with the root they describe. The job in flight
    /// collapses a burst of triggers into one shell-out plus one
    /// queued refetch: a trigger during flight is answering a question the
    /// in-flight fetch predates (a Make Root, a newer HEAD), so it must
    /// re-fire when the reply drains rather than be dropped — a root change
    /// racing the fetch otherwise left the panel on "Loading" until HEAD
    /// next moved.
    pub(super) fn refresh_commit_graph(&mut self) {
        if self.graph_fetch.is_some() {
            self.graph_refetch_queued = true;
            return;
        }
        // The COMMITS section follows the active repo (#149).
        let root = self.active_scm_root.clone();
        let revspec = self.graph_revspec.clone();
        let options = self.commit_graph_options.clone();
        let limit = self.graph_limit;
        let job = crate::jobs::Job::spawn("commit-graph", crate::jobs::Start::Now, move || {
            let (commits, branches) = match revspec.as_deref() {
                Some(spec) => (
                    crate::git::branch_history_range(&root, spec, limit),
                    crate::git::commit_graph_branches(&root),
                ),
                None => crate::git::commit_graph_with_options(&root, limit, &options),
            };
            let rows = crate::git::layout_graph(commits);
            (root, revspec, rows, branches)
        });
        match job {
            Ok(job) => self.graph_fetch = Some(job),
            Err(e) => self.status = format!("Could not start the commit graph: {e}"),
        }
    }

    /// 把当前过滤选项和分支列表同步到 COMMITS 标题行（图标激活状态与已选
    /// 分支名摘要）。
    pub(super) fn sync_commit_graph_header(&mut self) {
        let (active, names) = crate::git::graph_filter_state(
            &self.commit_graph_branches,
            &self.commit_graph_options,
        );
        self.commit_graph.set_filter_state(active, names);
    }

    /// 分支过滤或显示选项的来源改变时，把 COMMITS 图的加载窗口恢复默认并
    /// 丢弃挂起的 j 导航与居中恢复任务，避免沿用上一个视图为导航扩大的窗口
    /// 上限。颜色固定不在这里清除：过滤前已由
    /// [`Self::remember_graph_branch_colors`] 记下原色，刷新落地后按分支重新
    /// 应用；范围视图与切换仓库处显式清除。
    pub(super) fn reset_graph_window_for_filter(&mut self) {
        self.graph_limit = COMMIT_GRAPH_LIMIT;
        self.graph_nav_pending = None;
        self.clear_graph_center_pending();
    }

    /// 清掉挂起的居中恢复任务及其扩图判定缓存。
    pub(super) fn clear_graph_center_pending(&mut self) {
        self.graph_center_pending = None;
        self.graph_center_widening = false;
    }

    /// 清除分支线颜色固定（恢复全部分支、范围视图或切换仓库时）。
    pub(super) fn clear_graph_branch_color_pin(&mut self) {
        self.graph_branch_color_pins.clear();
        self.commit_graph.clear_lane_color_override();
    }

    /// 过滤分支前记住当前图中各分支线的实际颜色（含已应用的颜色固定），
    /// 供刷新落地后在新布局里把这些分支线映射回原色；当前图中没有的分支
    /// 保留之前记下的颜色。
    pub(super) fn remember_graph_branch_colors(&mut self) {
        for branch in &self.commit_graph_branches {
            let Some(color_lane) = self.commit_graph.branch_color_lane(&branch.name) else {
                continue;
            };
            if let Some(entry) = self
                .graph_branch_color_pins
                .iter_mut()
                .find(|(name, _)| name == &branch.name)
            {
                entry.1 = color_lane;
            } else {
                self.graph_branch_color_pins
                    .push((branch.name.clone(), color_lane));
            }
        }
    }

    /// 把某个分支的颜色明确记为 `color_lane`（分支连线右键命中时以鼠标
    /// 所在连线的颜色为准）。
    fn pin_graph_branch_color(&mut self, branch: &str, color_lane: usize) {
        if let Some(entry) = self
            .graph_branch_color_pins
            .iter_mut()
            .find(|(name, _)| name == branch)
        {
            entry.1 = color_lane;
        } else {
            self.graph_branch_color_pins
                .push((branch.to_string(), color_lane));
        }
    }

    /// 图刷新落地后应用过滤分支的颜色保持：全部可见分支都选中（无分支过滤，
    /// 包括关闭 Show Remote Branches 后的本地全选）时清除固定恢复默认配色；
    /// 否则把新图中每个记住分支所在 lane 映射回它原来的颜色。
    pub(super) fn apply_graph_branch_color_pin(&mut self) {
        let selected = self
            .commit_graph_options
            .selected_branches(&self.commit_graph_branches);
        let visible = self
            .commit_graph_options
            .visible_branches(&self.commit_graph_branches);
        if selected.len() == visible.len() {
            self.clear_graph_branch_color_pin();
            return;
        }
        let mut overrides = std::collections::BTreeMap::new();
        for (branch, color_lane) in &self.graph_branch_color_pins {
            if let Some(lane) = self.commit_graph.lane_of_branch(branch)
                && *color_lane != lane
            {
                overrides.entry(lane).or_insert(*color_lane);
            }
        }
        if overrides.is_empty() {
            self.commit_graph.clear_lane_color_override();
        } else {
            self.commit_graph.set_lane_color_overrides(overrides);
        }
    }

    /// 切换活动仓库时清掉属于旧仓库的分支勾选与弹层；全局显示选项保留。
    pub(super) fn reset_commit_graph_filter(&mut self) {
        self.reset_graph_window_for_filter();
        self.clear_graph_branch_color_pin();
        let had_popup = self.commit_filter.is_some()
            || self.commit_find.is_some()
            || self.commit_settings.is_some()
            || self.commit_branch_popup.is_some();
        self.commit_graph_options.unselected.clear();
        self.commit_graph_branches.clear();
        self.commit_filter = None;
        self.commit_find = None;
        self.commit_graph.set_find_active(false);
        self.commit_settings = None;
        self.commit_branch_popup = None;
        self.sync_commit_graph_header();
        if had_popup {
            self.overlays.popup_clear.request();
            self.overlays.activity.mark_dirty();
            self.overlays.welcome.mark_dirty();
            self.overlays.hero.mark_dirty();
            self.invalidate_editor_image_layouts();
        }
    }

    /// 打开 Filter Branches 弹层：重新读取本地/远端分支列表（从新到旧），
    /// 并和 App 当前的过滤选项一起交给弹层显示。
    pub(super) fn open_commit_filter_popup(&mut self) {
        if !self.commit_graph_visible_for_keys() {
            return;
        }
        self.close_scm_menus();
        self.commit_find = None;
        self.commit_graph.set_find_active(false);
        self.commit_settings = None;
        self.commit_branch_popup = None;
        // 点击过滤入口（或按 F）时展开被折叠的 COMMITS，让过滤结果和提交图
        // 一起显示出来。
        self.commit_graph.collapsed = false;
        let root = self.scm_root();
        let branches = crate::git::commit_graph_branches(&root);
        self.commit_graph_branches = branches.clone();
        self.sync_commit_graph_header();
        self.commit_filter =
            Some(crate::widgets::commit_filter::CommitFilterPopup::new(branches));
        self.overlays.popup_clear.request();
        self.overlays.activity.mark_dirty();
        self.overlays.welcome.mark_dirty();
        self.overlays.hero.mark_dirty();
        self.invalidate_editor_image_layouts();
    }

    pub(super) fn close_commit_filter_popup(&mut self) {
        if self.commit_filter.take().is_some() {
            self.overlays.popup_clear.request();
            self.overlays.activity.mark_dirty();
            self.overlays.welcome.mark_dirty();
            self.overlays.hero.mark_dirty();
            self.invalidate_editor_image_layouts();
        }
    }

    /// 打开 COMMITS Settings 弹层（图 2 的四个提交图显示选项）。
    pub(super) fn open_commit_settings_popup(&mut self) {
        if !self.commit_graph_visible_for_keys() {
            return;
        }
        self.close_scm_menus();
        self.commit_filter = None;
        self.commit_find = None;
        self.commit_graph.set_find_active(false);
        self.commit_branch_popup = None;
        self.commit_settings = Some(crate::widgets::commit_settings::CommitSettingsPopup::new());
        self.overlays.popup_clear.request();
        self.overlays.activity.mark_dirty();
        self.overlays.welcome.mark_dirty();
        self.overlays.hero.mark_dirty();
        self.invalidate_editor_image_layouts();
    }

    pub(super) fn close_commit_settings_popup(&mut self) {
        if self.commit_settings.take().is_some() {
            self.overlays.popup_clear.request();
            self.overlays.activity.mark_dirty();
            self.overlays.welcome.mark_dirty();
            self.overlays.hero.mark_dirty();
            self.invalidate_editor_image_layouts();
        }
    }

    /// 打开 COMMITS 的按 commit 号或 commit message 查找弹层：展开折叠的
    /// COMMITS，把键盘焦点留在图上并激活标题行查找图标。
    pub(super) fn open_commit_find_popup(&mut self) {
        if !self.commit_graph_visible_for_keys() {
            return;
        }
        self.close_scm_menus();
        self.commit_filter = None;
        self.commit_settings = None;
        self.commit_branch_popup = None;
        // 查找跳转要在提交图里看效果：展开被折叠的 COMMITS，并让 COMMITS
        // 持有键盘（弹层关闭后可直接继续用方向键 / j/k 浏览）。
        self.commit_graph.collapsed = false;
        self.commit_graph.set_find_active(true);
        if !self.commit_graph_in_editor() {
            self.source_control.keys = KeyStop::Commits;
        }
        self.commit_find = Some(crate::widgets::commit_find::CommitFindPopup::new());
        self.overlays.popup_clear.request();
        self.overlays.activity.mark_dirty();
        self.overlays.welcome.mark_dirty();
        self.overlays.hero.mark_dirty();
        self.invalidate_editor_image_layouts();
    }

    pub(super) fn close_commit_find_popup(&mut self) {
        self.commit_graph.set_find_active(false);
        if self.commit_find.take().is_some() {
            self.overlays.popup_clear.request();
            self.overlays.activity.mark_dirty();
            self.overlays.welcome.mark_dirty();
            self.overlays.hero.mark_dirty();
            self.invalidate_editor_image_layouts();
        }
    }

    fn commit_find_matches(&self) -> Vec<usize> {
        let query = self
            .commit_find
            .as_ref()
            .map(|popup| popup.query.as_str())
            .unwrap_or("");
        self.commit_graph.find_matches(query)
    }

    /// 查询文本变化后高亮回到第一个匹配并自动跳过去（无匹配时保持当前
    /// 选中不动）。
    pub(super) fn commit_find_query_changed(&mut self) {
        if let Some(popup) = self.commit_find.as_mut() {
            popup.reset_after_query_change();
        }
        let matches = self.commit_find_matches();
        if matches.is_empty() {
            return;
        }
        self.commit_find_select_index(&matches, 0);
    }

    fn commit_find_select_index(&mut self, matches: &[usize], index: usize) {
        let Some(&row) = matches.get(index) else {
            return;
        };
        let Some(hash) = self.commit_graph.commit_row(row).map(|c| c.hash.clone()) else {
            return;
        };
        self.commit_graph.select_hash_centered(&hash);
    }

    /// 在匹配列表中循环上/下一个并跳到对应 commit（居中显示）。
    fn commit_find_step(&mut self, delta: isize) {
        let matches = self.commit_find_matches();
        if matches.is_empty() {
            return;
        }
        let selected = {
            let Some(popup) = self.commit_find.as_mut() else {
                return;
            };
            let count = matches.len() as isize;
            let current = popup.selected.min(matches.len() - 1) as isize;
            popup.selected = (current + delta).rem_euclid(count) as usize;
            popup.selected
        };
        self.commit_find_select_index(&matches, selected);
    }

    /// 按 commit 号或 commit message 查找弹层的键盘处理：输入 commit 号
    /// （支持前缀、可选 `#` 强制仅查 hash、大小写不敏感）或 commit message
    /// 时每次改动自动跳到第一个匹配；Enter/F3/Ctrl+J/Ctrl+N 下一个，
    /// Shift+Enter/Shift+F3/Ctrl+K/Ctrl+P 上一个，Esc 关闭；编辑键与
    /// Filter Branches 一致。
    pub(super) fn handle_commit_find_key(&mut self, key: KeyEvent) {
        // Cmd+V / Ctrl+V、原始 0x16 与 Shift+Insert：把剪贴板文本作为查询
        // 输入插入并触发自动跳转；宿主把 Cmd+V 作为括弧粘贴送达时由
        // `paste_into_popup` 处理。
        if is_clipboard_paste_key(key) {
            if let Some(text) = self.clipboard_text() {
                let changed = self
                    .commit_find
                    .as_mut()
                    .is_some_and(|popup| popup.push_str(&text));
                if changed {
                    self.commit_find_query_changed();
                }
            }
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let blocked = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        match key.code {
            KeyCode::Esc => self.close_commit_find_popup(),
            KeyCode::Enter => {
                let back = key.modifiers.contains(KeyModifiers::SHIFT);
                self.commit_find_step(if back { -1 } else { 1 });
            }
            KeyCode::F(3) => {
                let back = key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT);
                self.commit_find_step(if back { -1 } else { 1 });
            }
            KeyCode::Up | KeyCode::BackTab => self.commit_find_step(-1),
            KeyCode::Down | KeyCode::Tab => self.commit_find_step(1),
            KeyCode::Char('k' | 'K') if ctrl => self.commit_find_step(-1),
            KeyCode::Char('p' | 'P') if ctrl => self.commit_find_step(-1),
            KeyCode::Char('j' | 'J') if ctrl => self.commit_find_step(1),
            KeyCode::Char('n' | 'N') if ctrl => self.commit_find_step(1),
            KeyCode::Backspace => {
                if self.commit_find.as_mut().is_some_and(|p| p.pop_char()) {
                    self.commit_find_query_changed();
                }
            }
            KeyCode::Delete => {
                if self.commit_find.as_mut().is_some_and(|p| p.delete_char()) {
                    self.commit_find_query_changed();
                }
            }
            KeyCode::Left => {
                if let Some(popup) = self.commit_find.as_mut() {
                    popup.move_cursor_left();
                }
            }
            KeyCode::Right => {
                if let Some(popup) = self.commit_find.as_mut() {
                    popup.move_cursor_right();
                }
            }
            KeyCode::Home => {
                if let Some(popup) = self.commit_find.as_mut() {
                    popup.move_cursor_home();
                }
            }
            KeyCode::End => {
                if let Some(popup) = self.commit_find.as_mut() {
                    popup.move_cursor_end();
                }
            }
            KeyCode::Char(c) if !blocked => {
                if let Some(popup) = self.commit_find.as_mut() {
                    popup.push_char(c);
                }
                self.commit_find_query_changed();
            }
            _ => {}
        }
    }

    /// 按 commit 号或 commit message 查找弹层的鼠标处理：点击 Prev/Next
    /// 切换匹配并跳转，点击匹配行选中并跳转，点击弹层外关闭，滚轮切换匹配。
    pub(super) fn handle_commit_find_mouse(&mut self, m: MouseEvent) {
        let Some(popup) = self.commit_find.as_ref() else {
            return;
        };
        let inside = crate::widgets::hover::contains(popup.last_rect, Some((m.column, m.row)));
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Down(MouseButton::Right)
                if !inside =>
            {
                self.close_commit_find_popup();
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let matches = self.commit_find_matches();
                let (prev, next, row) = {
                    let Some(popup) = self.commit_find.as_ref() else {
                        return;
                    };
                    (
                        popup.click_prev(m.column, m.row),
                        popup.click_next(m.column, m.row),
                        popup.row_at(m.column, m.row, matches.len()),
                    )
                };
                if prev {
                    self.commit_find_step(-1);
                } else if next {
                    self.commit_find_step(1);
                } else if let Some(index) = row {
                    if let Some(popup) = self.commit_find.as_mut() {
                        popup.selected = index;
                    }
                    self.commit_find_select_index(&matches, index);
                }
            }
            MouseEventKind::ScrollDown => self.commit_find_step(1),
            MouseEventKind::ScrollUp => self.commit_find_step(-1),
            _ => {}
        }
    }

    /// 绘制按 commit 号或 commit message 查找弹层：锚定在 COMMITS 区域旁边
    /// 并裁剪在屏幕内。
    pub(super) fn render_commit_find_popup(&mut self, frame: &mut ratatui::Frame) {
        let full = frame.area();
        let matches = match self.commit_find.as_ref() {
            Some(popup) => self.commit_graph.find_matches(&popup.query),
            None => return,
        };
        let width = crate::widgets::commit_find::POPUP_WIDTH.min(full.width);
        let height = crate::widgets::commit_find::POPUP_HEIGHT.min(full.height);
        let rect = self.commit_popup_rect(full, width, height);
        if let Some(popup) = self.commit_find.as_mut() {
            crate::widgets::commit_find::render_commit_find(
                popup,
                &self.commit_graph,
                &matches,
                rect,
                frame.buffer_mut(),
                self.theme,
                self.pointer_cell,
            );
        }
    }

    /// 切换当前高亮行：首行进入 Show All（逻辑全选，界面只勾 Show All）；
    /// Show All 模式下选择任意分支会退出该模式并只保留被点击的分支，之后
    /// 分支行正常切换勾选。状态变化后同步标题并刷新图。
    fn commit_filter_toggle_current(&mut self) {
        enum Target {
            None,
            ShowAll,
            OnlyBranch { name: String, all_names: Vec<String> },
            ToggleBranch(String),
        }
        let target = {
            let Some(popup) = self.commit_filter.as_ref() else {
                return;
            };
            let matches = popup.matched_branches(&self.commit_graph_options);
            let show_all_checked = popup.show_all_checked(&self.commit_graph_options);
            if popup.selected == 0 {
                if show_all_checked {
                    Target::None
                } else {
                    Target::ShowAll
                }
            } else {
                match matches
                    .get(popup.selected.saturating_sub(1))
                    .and_then(|&i| popup.branches.get(i))
                {
                    Some(branch) => {
                        if show_all_checked {
                            Target::OnlyBranch {
                                name: branch.name.clone(),
                                all_names: popup
                                    .branches
                                    .iter()
                                    .map(|b| b.name.clone())
                                    .collect(),
                            }
                        } else {
                            Target::ToggleBranch(branch.name.clone())
                        }
                    }
                    None => Target::None,
                }
            }
        };
        if !matches!(target, Target::None) {
            self.remember_graph_branch_colors();
        }
        match target {
            Target::None => return,
            Target::ShowAll => self.commit_graph_options.unselected.clear(),
            Target::OnlyBranch { name, all_names } => {
                self.commit_graph_options.unselected = all_names
                    .into_iter()
                    .filter(|n| n != &name)
                    .collect();
            }
            Target::ToggleBranch(name) => {
                if !self.commit_graph_options.unselected.remove(&name) {
                    self.commit_graph_options.unselected.insert(name);
                }
            }
        }
        self.sync_commit_graph_header();
        self.reset_graph_window_for_filter();
        self.arm_graph_center_after_filter();
        self.refresh_commit_graph();
    }

    fn commit_filter_toggle_remote(&mut self) {
        self.remember_graph_branch_colors();
        self.commit_graph_options.show_remote_branches =
            !self.commit_graph_options.show_remote_branches;
        let opts = self.commit_graph_options.clone();
        if let Some(popup) = self.commit_filter.as_mut() {
            popup.clamp_selection(&opts);
        }
        self.sync_commit_graph_header();
        self.reset_graph_window_for_filter();
        self.arm_graph_center_after_filter();
        self.refresh_commit_graph();
    }

    /// Filter Branches 弹层的键盘处理：↑↓/Ctrl+J/K 循环导航，Space 切换勾选
    /// （首行进入 Show All），Ctrl+R 切换 Show Remote Branches，输入文字过滤
    /// 分支，Enter/Esc 关闭。
    pub(super) fn handle_commit_filter_key(&mut self, key: KeyEvent) {
        match (key.code, key.modifiers) {
            (KeyCode::Esc, _) | (KeyCode::Enter, _) => self.close_commit_filter_popup(),
            (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::CONTROL) => {
                let opts = self.commit_graph_options.clone();
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_selection(-1, &opts);
                }
            }
            (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::CONTROL) => {
                let opts = self.commit_graph_options.clone();
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_selection(1, &opts);
                }
            }
            (KeyCode::PageUp, _) => {
                let opts = self.commit_graph_options.clone();
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_selection(-10, &opts);
                }
            }
            (KeyCode::PageDown, _) => {
                let opts = self.commit_graph_options.clone();
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_selection(10, &opts);
                }
            }
            (KeyCode::Char('r'), KeyModifiers::CONTROL) => self.commit_filter_toggle_remote(),
            (KeyCode::Char(' '), m)
                if !m.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) =>
            {
                self.commit_filter_toggle_current();
            }
            (KeyCode::Backspace, _) => {
                let opts = self.commit_graph_options.clone();
                if let Some(p) = self.commit_filter.as_mut()
                    && p.pop_char()
                {
                    p.reset_after_query_change(&opts);
                }
            }
            (KeyCode::Delete, _) => {
                let opts = self.commit_graph_options.clone();
                if let Some(p) = self.commit_filter.as_mut()
                    && p.delete_char()
                {
                    p.reset_after_query_change(&opts);
                }
            }
            (KeyCode::Left, _) => {
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_cursor_left();
                }
            }
            (KeyCode::Right, _) => {
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_cursor_right();
                }
            }
            (KeyCode::Home, _) => {
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_cursor_home();
                }
            }
            (KeyCode::End, _) => {
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_cursor_end();
                }
            }
            (KeyCode::Char(c), m)
                if !m.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) =>
            {
                let opts = self.commit_graph_options.clone();
                if let Some(p) = self.commit_filter.as_mut() {
                    p.push_char(c);
                    p.reset_after_query_change(&opts);
                }
            }
            _ => {}
        }
    }

    /// Filter Branches 弹层的鼠标处理：点击行切换勾选，点击首行进入 Show All，
    /// 点击 Show Remote Branches 切换远端开关，点击弹层外关闭。
    pub(super) fn handle_commit_filter_mouse(&mut self, m: MouseEvent) {
        let Some(popup) = self.commit_filter.as_ref() else {
            return;
        };
        let inside = crate::widgets::hover::contains(popup.last_rect, Some((m.column, m.row)));
        match m.kind {
            MouseEventKind::Down(MouseButton::Left)
            | MouseEventKind::Down(MouseButton::Right)
                if !inside =>
            {
                self.close_commit_filter_popup();
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let (remote_hit, show_all_hit, list_row) = {
                    let Some(popup) = self.commit_filter.as_ref() else {
                        return;
                    };
                    (
                        crate::widgets::hover::contains(
                            popup.last_remote,
                            Some((m.column, m.row)),
                        ),
                        crate::widgets::hover::contains(
                            popup.last_show_all,
                            Some((m.column, m.row)),
                        ),
                        popup.list_row_at(m.column, m.row, &self.commit_graph_options),
                    )
                };
                if remote_hit {
                    self.commit_filter_toggle_remote();
                } else if show_all_hit {
                    if let Some(p) = self.commit_filter.as_mut() {
                        p.selected = 0;
                    }
                    self.commit_filter_toggle_current();
                } else if let Some(row) = list_row {
                    let opts = self.commit_graph_options.clone();
                    if let Some(p) = self.commit_filter.as_mut() {
                        p.selected = row + 1;
                        p.clamp_selection(&opts);
                    }
                    self.commit_filter_toggle_current();
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let opts = self.commit_graph_options.clone();
                if let Some(p) = self.commit_filter.as_mut() {
                    p.move_selection(
                        if matches!(m.kind, MouseEventKind::ScrollDown) {
                            1
                        } else {
                            -1
                        },
                        &opts,
                    );
                }
            }
            _ => {}
        }
    }

    /// COMMITS Settings 弹层的键盘处理：↑↓/Ctrl+J/K 循环选择，Space/Enter 切换
    /// 当前选项并立即刷新图，Esc 关闭。
    pub(super) fn handle_commit_settings_key(&mut self, key: KeyEvent) {
        match (key.code, key.modifiers) {
            (KeyCode::Esc, _) => self.close_commit_settings_popup(),
            (KeyCode::Up, _) | (KeyCode::Char('k'), KeyModifiers::CONTROL) => {
                if let Some(p) = self.commit_settings.as_mut() {
                    p.move_selection(-1);
                }
            }
            (KeyCode::Down, _) | (KeyCode::Char('j'), KeyModifiers::CONTROL) => {
                if let Some(p) = self.commit_settings.as_mut() {
                    p.move_selection(1);
                }
            }
            (KeyCode::Char(' '), m)
                if !m.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) =>
            {
                self.commit_settings_toggle_current();
            }
            (KeyCode::Enter, _) => self.commit_settings_toggle_current(),
            _ => {}
        }
    }

    fn commit_settings_toggle_current(&mut self) {
        let Some(idx) = self.commit_settings.as_ref().map(|p| p.selected) else {
            return;
        };
        self.remember_graph_branch_colors();
        crate::widgets::commit_settings::toggle_setting(&mut self.commit_graph_options, idx);
        self.reset_graph_window_for_filter();
        self.arm_graph_center_after_filter();
        self.refresh_commit_graph();
    }

    /// COMMITS Settings 弹层的鼠标处理：点击选项行切换，点击外部关闭。
    pub(super) fn handle_commit_settings_mouse(&mut self, m: MouseEvent) {
        let Some(popup) = self.commit_settings.as_ref() else {
            return;
        };
        let inside = crate::widgets::hover::contains(popup.last_rect, Some((m.column, m.row)));
        match m.kind {
            MouseEventKind::Down(MouseButton::Left)
            | MouseEventKind::Down(MouseButton::Right)
                if !inside =>
            {
                self.close_commit_settings_popup();
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let row = self
                    .commit_settings
                    .as_ref()
                    .and_then(|p| p.row_at(m.column, m.row));
                if let Some(idx) = row {
                    if let Some(p) = self.commit_settings.as_mut() {
                        p.selected = idx;
                    }
                    self.commit_settings_toggle_current();
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                if let Some(p) = self.commit_settings.as_mut() {
                    p.move_selection(
                        if matches!(m.kind, MouseEventKind::ScrollDown) {
                            1
                        } else {
                            -1
                        },
                    );
                }
            }
            _ => {}
        }
    }

    /// COMMITS 图的 j/k 分支导航：`older` 为 true（j）沿当前提交的父提交去
    /// 较旧方向，否则（k）沿子提交去较新方向。单候选直接跳转；merge/分叉
    /// 节点有多个候选时打开分支选择弹窗；没有候选时保持不动。沿父提交方向
    /// 的候选落在默认加载窗口之外时按需扩图并在刷新后继续导航。跳转后选中
    /// 提交在 COMMITS 可见区内垂直居中，并像鼠标点击 commit 行一样立即加载
    /// 其详情（同步更新 CHANGES 与 COMMIT），不需要再按 Enter。
    pub(super) fn commit_graph_navigate(&mut self, older: bool) {
        if !self.commit_graph_visible_for_keys() || self.commit_graph.collapsed {
            return;
        }
        let Some(current) = self.commit_graph.selected_commit().cloned() else {
            return;
        };
        // 沿父提交（j）导航时，父提交可能落在 COMMITS 图默认 400 条的加载
        // 窗口之外（多分支 topo-order 下其它分支的提交会占满窗口）。即使
        // merge 的另一个父已在图中，也先扩图把全部父提交纳入候选，避免漏掉
        // 窗口外的父分支；无法再扩图时按当前已加载的候选导航。
        let missing_older_parent = older
            && current
                .parents
                .iter()
                .any(|parent| !self.commit_graph.contains_commit(parent));
        if missing_older_parent && self.widen_graph_for_navigation(&current.hash) {
            return;
        }
        let targets = self.commit_graph.adjacent_commits(older);
        if targets.is_empty() {
            return;
        }
        self.navigate_to_graph_targets(&current, older, targets);
    }

    /// 按 j/k 导航候选跳转：单候选直接选中并居中；merge/分叉有多个候选时
    /// 打开分支选择弹窗。
    fn navigate_to_graph_targets(
        &mut self,
        current: &crate::git::GraphCommit,
        older: bool,
        targets: Vec<crate::widgets::commit_graph::CommitNavTarget>,
    ) {
        match targets.as_slice() {
            [] => {}
            [only] => {
                self.close_commit_branch_popup();
                self.select_commit_nav_target(&only.commit);
            }
            _ => {
                self.open_commit_branch_popup(current, older, targets);
            }
        }
    }

    /// `j` 导航在当前已加载的 COMMITS 图中缺少父提交时调用：若加载窗口
    /// 尚未到达历史尽头（已加载行数达到窗口上限），把窗口上限翻倍并挂起本次
    /// 导航，等图刷新完成后由 [`Self::continue_pending_graph_navigation`]
    /// 继续，返回 true；已加载全部历史（例如根提交/父子关系被分支过滤排除）
    /// 时保持不动并返回 false，由调用方按已有候选继续。
    fn widen_graph_for_navigation(&mut self, current_hash: &str) -> bool {
        if self.graph_limit >= COMMIT_GRAPH_LIMIT_MAX
            || self.commit_graph.commit_count() < self.graph_limit
        {
            return false;
        }
        self.graph_limit = (self.graph_limit * 2).min(COMMIT_GRAPH_LIMIT_MAX);
        self.clear_graph_center_pending();
        self.graph_nav_pending = Some((current_hash.to_string(), true));
        self.refresh_commit_graph();
        true
    }

    /// 分支过滤/显示选项或 Show Only This Commit's Branch 的图刷新落地后
    /// 恢复选中并居中：优先保持动作前选中的提交（仍在过滤后的图中时）；
    /// 否则有回退目标（Show Only 的菜单提交）时尝试回退目标并居中；都没有
    /// 时回到 COMMITS 列表开头。提交尚未加载、仍属于当前选中的分支且窗口
    /// 未到历史尽头时翻倍扩图找回。用户在刷新期间改选其它提交时不覆盖用户
    /// 的新选择。
    pub(super) fn continue_pending_graph_center(&mut self) {
        let Some((preferred, fallback)) = self.graph_center_pending.clone() else {
            self.graph_center_widening = false;
            return;
        };
        let current = self.commit_graph.selected_commit().map(|c| c.hash.clone());
        if self.commit_graph.selected_working_tree() {
            // 刷新期间用户改选 working tree：尊重用户选择。
            self.clear_graph_center_pending();
            return;
        }
        if let Some(cur) = current.as_deref()
            && cur != preferred
            && fallback.as_deref() != Some(cur)
        {
            self.clear_graph_center_pending();
            return;
        }
        if self.commit_graph.contains_commit(&preferred) {
            self.commit_graph.select_hash_centered(&preferred);
            self.clear_graph_center_pending();
            return;
        }
        if let Some(target) = fallback {
            if self.commit_graph.contains_commit(&target) {
                self.commit_graph.select_hash_centered(&target);
                self.clear_graph_center_pending();
                return;
            }
            if self.graph_limit < COMMIT_GRAPH_LIMIT_MAX
                && self.commit_graph.commit_count() >= self.graph_limit
            {
                self.graph_center_widening = false;
                self.widen_graph_for_center();
                return;
            }
            self.jump_commit_graph_to_start();
            self.clear_graph_center_pending();
            return;
        }
        // 通用分支过滤修改后原选中提交不在新图中：若它仍属于当前选中的
        // 分支只是落在加载窗口之外，则翻倍扩图找回；否则说明已被过滤掉，
        // 回到列表开头。首次确认仍在分支后缓存结果，后续扩图轮次不再重复
        // 同步执行历史判定。
        if self.graph_limit < COMMIT_GRAPH_LIMIT_MAX
            && self.commit_graph.commit_count() >= self.graph_limit
            && (self.graph_center_widening
                || self.commit_in_selected_filter_branches(&preferred))
        {
            self.graph_center_widening = true;
            self.widen_graph_for_center();
            return;
        }
        self.jump_commit_graph_to_start();
        self.clear_graph_center_pending();
    }

    /// 为挂起的居中恢复把 COMMITS 加载窗口上限翻倍并重新抓图；调用方需先
    /// 确认窗口未达上限。
    fn widen_graph_for_center(&mut self) {
        self.graph_limit = (self.graph_limit * 2).min(COMMIT_GRAPH_LIMIT_MAX);
        self.refresh_commit_graph();
    }

    /// 判断提交是否仍在当前分支过滤选中的分支历史中（用于区分“已被过滤
    /// 掉”与“只是在加载窗口之外”）。开启 first-parent 时只检查所选分支
    /// 的第一父链：仅经 merge 第二父可达的提交不会出现在新图中，必须视为
    /// 已被过滤。
    fn commit_in_selected_filter_branches(&self, hash: &str) -> bool {
        let selected = self
            .commit_graph_options
            .selected_branches(&self.commit_graph_branches);
        if selected.is_empty() {
            return false;
        }
        let root = self.scm_root();
        if self.commit_graph_options.first_parent {
            let refs: Vec<&str> = selected
                .iter()
                .map(|branch| branch.full_ref.as_str())
                .collect();
            return crate::git::commit_graph_refs_containing_first_parent(&root, &refs, hash);
        }
        let containing = crate::git::commit_graph_branches_containing(&root, hash);
        selected
            .iter()
            .any(|branch| containing.iter().any(|name| name == &branch.name))
    }

    /// 过滤后原选中提交已不在图中时回到 COMMITS 列表开头：选中第一个提交
    /// 并滚动到顶部；空图选中 working tree。
    fn jump_commit_graph_to_start(&mut self) {
        if self.commit_graph.commit_count() == 0 {
            self.commit_graph.select_working_tree();
        } else {
            self.commit_graph.select(0);
        }
    }

    /// 分支过滤/显示选项已改、图刷新前记录当前选中的提交，图刷新落地后
    /// 让它继续选中并居中；若它已不在过滤后的分支历史中则回到开头。
    fn arm_graph_center_after_filter(&mut self) {
        self.clear_graph_center_pending();
        self.graph_center_pending = self
            .commit_graph
            .selected_commit()
            .map(|commit| (commit.hash.clone(), None));
    }

    /// 扩图刷新落地后继续挂起的 j 导航：全部父提交都已加载就按单候选/分支
    /// 选择弹窗跳转；仍有父提交未加载且本次加载行数达到窗口上限（可能还有
    /// 更多历史）时继续翻倍加载；到达历史尽头或选中提交已被用户改变时结束
    /// 挂起。
    pub(super) fn continue_pending_graph_navigation(&mut self) {
        let Some((hash, older)) = self.graph_nav_pending.clone() else {
            return;
        };
        let Some(current) = self.commit_graph.selected_commit().cloned() else {
            self.graph_nav_pending = None;
            return;
        };
        if current.hash != hash {
            self.graph_nav_pending = None;
            return;
        }
        let missing_older_parent = older
            && current
                .parents
                .iter()
                .any(|parent| !self.commit_graph.contains_commit(parent));
        if missing_older_parent
            && self.graph_limit < COMMIT_GRAPH_LIMIT_MAX
            && self.commit_graph.commit_count() >= self.graph_limit
        {
            self.graph_limit = (self.graph_limit * 2).min(COMMIT_GRAPH_LIMIT_MAX);
            self.refresh_commit_graph();
            return;
        }
        self.graph_nav_pending = None;
        let targets = self.commit_graph.adjacent_commits(older);
        if !targets.is_empty() {
            self.navigate_to_graph_targets(&current, older, targets);
        }
    }

    /// j/k 导航及分支弹窗确认共用：选中目标提交并居中显示；目标存在于当前
    /// 图中时立即像鼠标点击 commit 行一样加载其详情（CHANGES 与 COMMIT 随之
    /// 更新），目标不在图中时保持原选择且不打开详情。
    fn select_commit_nav_target(&mut self, commit: &crate::git::GraphCommit) {
        if self.commit_graph.select_hash_centered(&commit.hash) {
            self.open_commit_detail(&commit.hash, &commit.short_hash);
        }
    }

    fn open_commit_branch_popup(
        &mut self,
        current: &crate::git::GraphCommit,
        older: bool,
        choices: Vec<crate::widgets::commit_graph::CommitNavTarget>,
    ) {
        self.close_scm_menus();
        self.commit_filter = None;
        self.commit_find = None;
        self.commit_graph.set_find_active(false);
        self.commit_settings = None;
        self.commit_branch_popup = Some(
            crate::widgets::commit_branch_popup::CommitBranchPopup::new(current, older, choices),
        );
        self.overlays.popup_clear.request();
        self.overlays.activity.mark_dirty();
        self.overlays.welcome.mark_dirty();
        self.overlays.hero.mark_dirty();
        self.invalidate_editor_image_layouts();
    }

    pub(super) fn close_commit_branch_popup(&mut self) {
        if self.commit_branch_popup.take().is_some() {
            self.overlays.popup_clear.request();
            self.overlays.activity.mark_dirty();
            self.overlays.welcome.mark_dirty();
            self.overlays.hero.mark_dirty();
            self.invalidate_editor_image_layouts();
        }
    }

    fn commit_branch_popup_confirm(&mut self) {
        let Some((hash, short)) = self.commit_branch_popup.as_ref().and_then(|p| {
            p.selected_choice()
                .map(|c| (c.commit.hash.clone(), c.commit.short_hash.clone()))
        }) else {
            self.close_commit_branch_popup();
            return;
        };
        self.close_commit_branch_popup();
        if self.commit_graph.select_hash_centered(&hash) {
            self.open_commit_detail(&hash, &short);
        }
    }

    /// COMMITS 分支选择弹窗的键盘处理：j/k 或 ↑↓ 循环切换候选，Enter 确认
    /// 跳转，Esc 取消。
    pub(super) fn handle_commit_branch_popup_key(&mut self, key: KeyEvent) {
        let blocked = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        match key.code {
            KeyCode::Esc => self.close_commit_branch_popup(),
            KeyCode::Enter => self.commit_branch_popup_confirm(),
            KeyCode::Up => {
                if let Some(p) = self.commit_branch_popup.as_mut() {
                    p.move_selection(-1);
                }
            }
            KeyCode::Down => {
                if let Some(p) = self.commit_branch_popup.as_mut() {
                    p.move_selection(1);
                }
            }
            KeyCode::Char('j' | 'J') if !blocked => {
                if let Some(p) = self.commit_branch_popup.as_mut() {
                    p.move_selection(1);
                }
            }
            KeyCode::Char('k' | 'K') if !blocked => {
                if let Some(p) = self.commit_branch_popup.as_mut() {
                    p.move_selection(-1);
                }
            }
            _ => {}
        }
    }

    /// COMMITS 分支选择弹窗的鼠标处理：点击卡片选中候选，点击确认/取消按钮
    /// 执行对应操作，点击弹窗外部取消，滚轮循环切换候选。
    pub(super) fn handle_commit_branch_popup_mouse(&mut self, m: MouseEvent) {
        let Some(popup) = self.commit_branch_popup.as_ref() else {
            return;
        };
        let inside = crate::widgets::hover::contains(popup.last_rect, Some((m.column, m.row)));
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Down(MouseButton::Right)
                if !inside =>
            {
                self.close_commit_branch_popup();
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let (confirm, cancel, choice) = {
                    let Some(p) = self.commit_branch_popup.as_ref() else {
                        return;
                    };
                    (
                        p.click_confirm(m.column, m.row),
                        p.click_cancel(m.column, m.row),
                        p.choice_at(m.column, m.row),
                    )
                };
                if confirm {
                    self.commit_branch_popup_confirm();
                } else if cancel {
                    self.close_commit_branch_popup();
                } else if let Some(idx) = choice
                    && let Some(p) = self.commit_branch_popup.as_mut()
                {
                    p.selected = idx;
                }
            }
            MouseEventKind::ScrollDown => {
                if let Some(p) = self.commit_branch_popup.as_mut() {
                    p.move_selection(1);
                }
            }
            MouseEventKind::ScrollUp => {
                if let Some(p) = self.commit_branch_popup.as_mut() {
                    p.move_selection(-1);
                }
            }
            _ => {}
        }
    }

    /// 计算锚定在 COMMITS 区域旁边、尽量不盖住左侧栏的弹层矩形。
    /// 侧栏左边时向右展开，侧栏在右边时向左展开，始终裁剪在屏幕内。
    fn commit_popup_rect(&self, full: Rect, width: u16, height: u16) -> Rect {
        let anchor = self.commit_graph.last_area;
        let sidebar = match self.last_sidebar_area {
            Some(s) if s.width > 0 => s,
            _ if anchor.width > 0 => anchor,
            _ => full,
        };
        let w = width.min(full.width);
        let x = if self.commit_graph_in_editor() && anchor.width > 0 {
            // COMMITS 在编辑区时贴着该视图左缘展开，右侧放不下就贴屏幕右缘。
            if anchor.x.saturating_add(w) <= full.right() {
                anchor.x
            } else {
                full.x
                    .saturating_add(full.width.saturating_sub(w))
                    .max(full.x)
            }
        } else if sidebar.right().saturating_add(w) <= full.right() {
            sidebar.right()
        } else if sidebar.x >= full.x.saturating_add(w) {
            sidebar.x.saturating_sub(w)
        } else {
            full.x.saturating_add(full.width.saturating_sub(w))
        };
        let h = height.min(full.height);
        let mut y = if anchor.height > 0 { anchor.y } else { full.y };
        if y.saturating_add(h) > full.bottom() {
            y = full.bottom().saturating_sub(h);
        }
        y = y.max(full.y);
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    pub(super) fn render_commit_filter_popup(&mut self, frame: &mut ratatui::Frame) {
        let full = frame.area();
        let matches = match self.commit_filter.as_ref() {
            Some(p) => p.matched_branches(&self.commit_graph_options).len(),
            None => return,
        };
        // 固定行 10：边框 2 + 摘要 1 + 输入框 3 + Show All 1 + 分隔 1
        // + Show Remote 1 + 提示 1；列表 3 行起，最多 20 行（受屏幕高度
        // 约束并留出底部 2 行边距），窗口比原先的 10 行上限更高。
        const CHROME_ROWS: u16 = 10;
        const MAX_LIST_ROWS: u16 = 20;
        let max_by_screen = full.height.saturating_sub(CHROME_ROWS + 2).max(3);
        let max_list = MAX_LIST_ROWS.min(max_by_screen);
        let list_rows = u16::try_from(matches)
            .unwrap_or(u16::MAX)
            .clamp(3, max_list);
        let height = CHROME_ROWS.saturating_add(list_rows).min(full.height);
        let width = 58u16.min(full.width);
        // Filter Branches 弹层：水平居中于整个终端，垂直 top 对齐。
        let rect = Rect {
            x: full.x + full.width.saturating_sub(width) / 2,
            y: full.y,
            width,
            height,
        };
        let opts = self.commit_graph_options.clone();
        if let Some(popup) = self.commit_filter.as_mut() {
            crate::widgets::commit_filter::render_commit_filter(
                popup,
                &opts,
                rect,
                frame.buffer_mut(),
                self.theme,
                self.pointer_cell,
            );
        }
    }

    pub(super) fn render_commit_settings_popup(&mut self, frame: &mut ratatui::Frame) {
        let full = frame.area();
        if self.commit_settings.is_none() {
            return;
        }
        // 宽度夹到屏幕后按实际宽度推导高度，确保图 3 的长说明完整折行显示。
        let width = crate::widgets::commit_settings::POPUP_WIDTH.min(full.width);
        let height = crate::widgets::commit_settings::popup_height(width);
        let rect = self.commit_popup_rect(full, width, height);
        let opts = self.commit_graph_options.clone();
        if let Some(popup) = self.commit_settings.as_mut() {
            crate::widgets::commit_settings::render_commit_settings(
                popup,
                &opts,
                rect,
                frame.buffer_mut(),
                self.theme,
                self.pointer_cell,
            );
        }
    }

    /// 绘制 COMMITS j/k 分支选择弹窗：水平、垂直都居中于整个终端。
    pub(super) fn render_commit_branch_popup(&mut self, frame: &mut ratatui::Frame) {
        let full = frame.area();
        let Some(choice_count) = self
            .commit_branch_popup
            .as_ref()
            .map(|popup| popup.choices.len())
        else {
            return;
        };
        let rect = crate::widgets::commit_branch_popup::popup_rect(full, choice_count);
        if let Some(popup) = self.commit_branch_popup.as_mut() {
            crate::widgets::commit_branch_popup::render_commit_branch_popup(
                popup,
                rect,
                frame.buffer_mut(),
                self.theme,
                self.pointer_cell,
            );
        }
    }

    /// 鼠标悬停在过滤摘要或齿轮上时显示 tooltip：过滤生效时展示完整已选
    /// 分支名（不截断、自动折行），否则给出入口名称与快捷键。
    pub(super) fn render_commit_graph_tooltip(&mut self, frame: &mut ratatui::Frame) {
        if !self.commit_graph_visible_for_keys() {
            return;
        }
        if self.popup_open()
            || self.commit_filter.is_some()
            || self.commit_find.is_some()
            || self.commit_settings.is_some()
            || self.commit_branch_popup.is_some()
        {
            return;
        }
        let Some(ptr) = self.pointer_cell else {
            return;
        };
        if self.commit_graph.last_area.width == 0 {
            return;
        }
        let on_filter =
            crate::widgets::hover::contains(self.commit_graph.filter_area, Some(ptr));
        let on_find = crate::widgets::hover::contains(self.commit_graph.find_area, Some(ptr));
        let on_gear =
            crate::widgets::hover::contains(self.commit_graph.settings_area, Some(ptr));
        let on_open =
            crate::widgets::hover::contains(self.commit_graph.open_editor_area, Some(ptr));
        let (text, compact) = if on_open {
            let hint = crate::command_registry::Command::GitOpenCommitsInEditor.keybinding_hint();
            (
                format!(
                    "Open COMMITS in Editor ({})",
                    crate::command_registry::platform_hint(hint)
                ),
                true,
            )
        } else if on_filter {
            if self.commit_graph.filter_active() {
                let names = self.commit_graph.filter_names();
                if names.is_empty() {
                    ("(no branches selected)".to_string(), true)
                } else {
                    (
                        crate::widgets::commit_filter::join_branch_names(names),
                        false,
                    )
                }
            } else {
                ("Filter Branches (F)".to_string(), true)
            }
        } else if on_find {
            ("Find Commit (Ctrl+F)".to_string(), true)
        } else if on_gear {
            ("COMMITS Settings (S)".to_string(), true)
        } else {
            return;
        };
        let mut popup = if compact {
            crate::widgets::hover_popup::HoverPopup::new_compact(text, ptr)
        } else {
            crate::widgets::hover_popup::HoverPopup::new(text, ptr)
        };
        popup.theme = self.theme;
        let area = popup.area_for(frame.area());
        if area.width > 0 && area.height > 0 {
            frame.render_widget(&popup, area);
        }
    }

    /// 在 Source Control 面板只读查看 `commit` 与当前 working tree 的比较：
    /// 后台读取该 commit 的 message 与 `git diff <hash>` 的改动文件列表，成功
    /// 后进入详情态——COMMIT 只读显示 message，CHANGES 列出该 commit 与
    /// working tree 的差异文件（含暂存与未暂存的已跟踪修改，未跟踪文件不
    /// 包含）；点击 CHANGES 文件才打开左为 commit 版本、右为 working 文件
    /// （可写回/随磁盘刷新）的 side-by-side diffview。该动作不改变选中行与
    /// 比较高亮。
    pub(super) fn open_commit_diff_against_working_tree(&mut self, hash: &str, short: &str) {
        self.open_commit_diff_against_working_tree_inner(hash, short, None);
    }

    /// Ctrl+点击 working tree 行（无论选中 commit 还是选中 working tree 作为
    /// 起点）发起的 commit ↔ working tree 比较：与两 commit 的 Ctrl+点击
    /// 比较一样在加载期间校验比较上下文，成功后设置 commit（左/基准）与
    /// working tree（右/对象）高亮；方向忽略点击顺序，working tree 始终在右。
    pub(super) fn compare_commit_with_working_tree(&mut self, hash: &str, short: &str) {
        let context = WorkingCompareContext {
            epoch: self.commit_graph.compare_epoch(),
            selected_working: self.commit_graph.selected_working_tree(),
            selected_hash: self.commit_graph.selected_commit().map(|c| c.hash.clone()),
            anchor_hash: self.commit_graph.compare_anchor().map(|c| c.hash.clone()),
        };
        self.open_commit_diff_against_working_tree_inner(hash, short, Some(context));
    }

    fn open_commit_diff_against_working_tree_inner(
        &mut self,
        hash: &str,
        short: &str,
        compare: Option<WorkingCompareContext>,
    ) {
        self.clear_ui_tooltip();
        let root = self.scm_root();
        let hash = hash.to_string();
        let short = short.to_string();
        let token = self.source_control.begin_detail_load();
        self.status = format!("Loading git diff {short}..working tree\u{2026}");
        self.spawn_git_view(move || {
            let result = crate::git::commit_message_with_meta(&root, &hash).and_then(
                |(message, author, timestamp)| {
                    crate::git::changes_against_working_tree(&root, &hash)
                        .map(|entries| (message, author, timestamp, entries))
                },
            );
            let hash_for_app = hash.clone();
            let short_for_app = short.clone();
            Box::new(move |app: &mut App| {
                if app.source_control.detail_request() != token {
                    return;
                }
                if let Some(ctx) = &compare {
                    let still_current = app.commit_graph.compare_epoch() == ctx.epoch
                        && app.commit_graph.selected_working_tree() == ctx.selected_working
                        && app.commit_graph.selected_commit().map(|c| c.hash.as_str())
                            == ctx.selected_hash.as_deref()
                        && app.commit_graph.compare_anchor().map(|c| c.hash.as_str())
                            == ctx.anchor_hash.as_deref();
                    if !still_current {
                        return;
                    }
                }
                match result {
                    Ok((message, author, timestamp, entries)) => {
                        if compare.is_some() {
                            app.commit_graph.set_compare_working_tree(&hash_for_app);
                        }
                        app.source_control.set_detail(CommitDetail {
                            root,
                            mode: CommitDetailMode::WorkingTree {
                                hash: hash_for_app,
                                short: short_for_app.clone(),
                            },
                            messages: vec![CommitDetailMessage {
                                short: short_for_app.clone(),
                                text: message,
                            }],
                            meta: Some(CommitDetailMeta { author, timestamp }),
                            entries,
                        });
                        app.status = format!("Showing changes {short_for_app}..working tree");
                    }
                    Err(e) => {
                        let what = format!("git diff {short_for_app}");
                        let why = app.git_error_line(&what, &e);
                        app.status = format!("Compare failed: {why}");
                    }
                }
            })
        });
    }

    /// 在当前 Source Control 面板只读查看两个 commit 的比较：后台读取两端
    /// message 与 `git diff <left> <right>` 的文件列表，成功后替换 COMMIT 和
    /// CHANGES 区域（不再直接打开整对 diff 标签页）。点击 CHANGES 中某个文件
    /// 才打开该文件的只读 side-by-side diffview。
    ///
    /// 成功后保留 anchor=左、peer=右 高亮，基准可继续用于下一次比较；失败，
    /// 被后续 git view 请求取代，或加载期间用户移动选择、重选基准、清空图
    /// 时不改动既有状态。
    pub(super) fn open_commit_diff_between(
        &mut self,
        left_hash: &str,
        left_short: &str,
        right_hash: &str,
        right_short: &str,
    ) {
        self.clear_ui_tooltip();
        let root = self.scm_root();
        // 保留调用方给出的“点击顺序”：anchors/peer 高亮仍按用户选定的角色，
        // 但比较内容与显示固定按提交时间老→新排序，与点击顺序无关。
        let first_hash = left_hash.to_string();
        let first_short = left_short.to_string();
        let second_hash = right_hash.to_string();
        let second_short = right_short.to_string();
        // 记录发起时的比较上下文：加载期间用户移动选择、重新选择基准、
        // Unselect 或清空图后，回调不再用旧请求覆盖新状态。
        let epoch = self.commit_graph.compare_epoch();
        let selected_hash = self.commit_graph.selected_commit().map(|c| c.hash.clone());
        let anchor_hash = self.commit_graph.compare_anchor().map(|c| c.hash.clone());
        let token = self.source_control.begin_detail_load();
        self.status = format!("Loading git diff {first_short}..{second_short}\u{2026}");
        self.spawn_git_view(move || {
            let first_meta = crate::git::commit_message_with_meta(&root, &first_hash);
            let second_meta = crate::git::commit_message_with_meta(&root, &second_hash);
            let result = first_meta.and_then(|(first_message, _, first_ts)| {
                second_meta.and_then(|(second_message, _, second_ts)| {
                    // 比较两个 commit 固定左老右新：提交时间更早的在左，
                    // 更新的在右；时间相同则保留调用方给出的顺序。
                    let swap = first_ts > second_ts;
                    let (left, left_shown, left_message, right, right_shown, right_message) =
                        if swap {
                            (
                                second_hash.clone(),
                                second_short.clone(),
                                second_message,
                                first_hash.clone(),
                                first_short.clone(),
                                first_message,
                            )
                        } else {
                            (
                                first_hash.clone(),
                                first_short.clone(),
                                first_message,
                                second_hash.clone(),
                                second_short.clone(),
                                second_message,
                            )
                        };
                    crate::git::changes_between_commits(&root, &left, &right).map(|entries| {
                        (
                            left,
                            left_shown,
                            left_message,
                            right,
                            right_shown,
                            right_message,
                            entries,
                        )
                    })
                })
            });
            let highlight_anchor = first_hash.clone();
            let highlight_peer = second_hash.clone();
            Box::new(move |app: &mut App| {
                if app.source_control.detail_request() != token {
                    return;
                }
                let still_current = app.commit_graph.compare_epoch() == epoch
                    && app.commit_graph.selected_commit().map(|c| c.hash.as_str())
                        == selected_hash.as_deref()
                    && app.commit_graph.compare_anchor().map(|c| c.hash.as_str())
                        == anchor_hash.as_deref();
                if !still_current {
                    return;
                }
                match result {
                    Ok((
                        left,
                        left_shown,
                        left_message,
                        right,
                        right_shown,
                        right_message,
                        entries,
                    )) => {
                        let range = format!("{left_shown}..{right_shown}");
                        app.commit_graph
                            .set_compare_pair(&highlight_anchor, &highlight_peer);
                        app.source_control.set_detail(CommitDetail {
                            root,
                            mode: CommitDetailMode::Compare {
                                left,
                                left_short: left_shown.clone(),
                                right,
                                right_short: right_shown.clone(),
                            },
                            messages: vec![
                                CommitDetailMessage {
                                    short: left_shown,
                                    text: left_message,
                                },
                                CommitDetailMessage {
                                    short: right_shown,
                                    text: right_message,
                                },
                            ],
                            meta: None,
                            entries,
                        });
                        app.status = format!("Showing changes {range}");
                    }
                    Err(e) => {
                        let what = format!("{first_short}..{second_short}");
                        let why = app.git_error_line(&what, &e);
                        app.status = format!("Compare failed: {why}");
                    }
                }
            })
        });
    }

    /// 在当前 Source Control 面板只读查看单个 commit：后台读取完整 message
    /// 与该 commit 改动的文件列表，成功后替换 COMMIT 和 CHANGES 区域；不再
    /// 打开整份 commit 补丁标签页。点击某个文件才打开对应单文件 diffview。
    pub(super) fn open_commit_detail(&mut self, hash: &str, short_hash: &str) {
        self.clear_ui_tooltip();
        let root = self.scm_root();
        let hash = hash.to_string();
        let short = short_hash.to_string();
        let selected_hash = self.commit_graph.selected_commit().map(|c| c.hash.clone());
        let token = self.source_control.begin_detail_load();
        self.status = format!("Loading commit {short}\u{2026}");
        self.spawn_git_view(move || {
            let result = crate::git::commit_message_with_meta(&root, &hash).and_then(
                |(message, author, timestamp)| {
                    crate::git::commit_changes(&root, &hash)
                        .map(|entries| (message, author, timestamp, entries))
                },
            );
            let short_for_app = short.clone();
            Box::new(move |app: &mut App| {
                if app.source_control.detail_request() != token {
                    return;
                }
                if app.commit_graph.selected_commit().map(|c| c.hash.as_str())
                    != selected_hash.as_deref()
                {
                    return;
                }
                match result {
                    Ok((message, author, timestamp, entries)) => {
                        app.source_control.set_detail(CommitDetail {
                            root,
                            mode: CommitDetailMode::Single {
                                hash,
                                short: short_for_app.clone(),
                            },
                            messages: vec![CommitDetailMessage {
                                short: short_for_app.clone(),
                                text: message,
                            }],
                            meta: Some(CommitDetailMeta { author, timestamp }),
                            entries,
                        });
                        app.status = format!("Showing commit {short_for_app}");
                    }
                    Err(e) => {
                        let why = app.git_error_line(&format!("commit {short_for_app}"), &e);
                        app.status = format!("Show commit failed: {why}");
                    }
                }
            })
        });
    }

    /// 离开历史详情上下文（多仓库切换活动仓库、离开 Source Control 视图）：
    /// 退出详情并让仍在进行的详情/比较/单文件 diff 加载过期；若此前有详情
    /// 或正在加载详情，把状态栏从旧详情提示恢复为工作区提示。
    ///
    /// 两 commit 比较与 Compare with Working Tree 的加载状态都是
    /// `Loading git diff <左>..<右或 working tree>…`，属于详情上下文，会被
    /// `clear_detail` 使过期。
    pub(super) fn leave_commit_detail(&mut self) {
        self.clear_ui_tooltip();
        let was_detail = self.in_commit_detail();
        self.source_control.clear_detail();
        if was_detail {
            // 回到工作区视图，但不改选中的 commit 行；j/k 分支导航等
            // 继续从原选中提交开始。
            self.status = String::from("Showing working changes");
        }
    }

    /// 退出历史详情态（Esc 或点击 COMMIT 标题的关闭按钮），恢复工作区
    /// CHANGES 与可编辑提交区；清理规则与离开详情上下文保持一致。
    pub(super) fn close_commit_detail(&mut self) {
        self.leave_commit_detail();
    }

    /// View Stash (#1581): stash `index`'s changes against the commit it
    /// was made on, untracked files included, in a read-only scratch tab
    /// like a commit's patch.
    pub(super) fn open_stash_patch(&mut self, index: usize) {
        let root = self.scm_root();
        let label = format!("stash@{{{index}}}");
        self.status = format!("Loading {label}\u{2026}");
        self.spawn_git_view(move || {
            let result = crate::git::show_stash(&root, index);
            Box::new(move |app: &mut App| match result {
                Ok(text) => match app.editor.open_text_buffer(Path::new(&label), &text) {
                    Ok(()) => {
                        app.focus_pane(Pane::Editor);
                        app.sync_open_file_poll_mtime();
                        app.status = format!("Opened {label}");
                    }
                    Err(e) => app.status = format!("Open stash failed: {e}"),
                },
                Err(e) => app.status = format!("Show stash failed: {e}"),
            })
        });
    }

    /// 历史详情态点击 CHANGES 文件：打开该文件在查看对象中的 side-by-side
    /// diff。单个 commit 用 `git show <hash> -- paths`，两个 commit 比较用
    /// `git diff <left> <right> -- paths`；与 working tree 比较时左栏是该
    /// commit 的版本、右栏是 working 目录中的同路径文件（可写回/随磁盘刷新，
    /// 缺失时可由 Revert hunk 递归创建）。重命名同时传旧路径与新路径，标签
    /// 带上短标识以区分不同查看对象并复用同一文件的标签。
    pub(super) fn open_commit_detail_entry(&mut self, entry_idx: usize) {
        self.open_commit_detail_entry_jump(entry_idx, None);
    }

    /// 历史详情态打开一个文件 diff；`jump` 为 `Some(true/false)` 时在打开
    /// 成功后定位首个/最后一个 hunk（跨文件 hunk 导航），`None` 保持普通点击。
    pub(super) fn open_commit_detail_entry_jump(&mut self, entry_idx: usize, jump: Option<bool>) {
        self.open_commit_detail_entry_jump_focus(entry_idx, jump, true);
    }

    /// [`Self::open_commit_detail_entry_jump`]，`focus_editor` 为 false 时
    /// 打开后不抢走键盘焦点（F2/F3、CHANGES 箭头切换文件用）。
    pub(super) fn open_commit_detail_entry_jump_focus(
        &mut self,
        entry_idx: usize,
        jump: Option<bool>,
        focus_editor: bool,
    ) {
        let Some(detail) = self.source_control.detail.as_ref() else {
            return;
        };
        let Some(entry) = detail.entries.get(entry_idx).cloned() else {
            return;
        };
        let root = detail.root.clone();
        let mode = detail.mode.clone();
        let token = self.source_control.detail_request();
        let previous_selected = self.source_control.detail_selected;
        let previous_selected_dir = self.source_control.detail_selected_dir.clone();
        self.source_control.detail_selected = Some(entry_idx);
        self.source_control.detail_selected_dir = None;
        let path = entry.path;
        let old_path = entry.old_path;
        let label = format!("{path} @ {}", mode.short_label());
        let error_prefix = match &mode {
            CommitDetailMode::Single { .. } => "Show file failed",
            CommitDetailMode::Compare { .. } | CommitDetailMode::WorkingTree { .. } => {
                "Compare file failed"
            }
        };
        // 重命名时左栏是旧路径，右栏/working 文件是新路径。
        let left_rel = old_path
            .as_deref()
            .filter(|p| !p.is_empty())
            .unwrap_or(&path)
            .to_string();
        let working_path = root.join(&path);
        let encoding = self.open_tab_encoding(&working_path);
        // 点击 CHANGES 文件后 COMMITS 编辑器标签页让位给文件 diff：仅当
        // COMMITS 原本在编辑器区（图会切回侧栏较小的可见区）时才需要让
        // 选中的提交重新居中；COMMITS 一直在侧栏时不应改变滚动位置。
        let graph_was_in_editor = self.commit_graph_in_editor();
        self.status = format!("Loading {label}\u{2026}");
        self.spawn_git_view(move || {
            let result = match &mode {
                CommitDetailMode::Single { hash, .. } => {
                    crate::git::show_commit_entry_diff(&root, hash, &path, old_path.as_deref())
                        .map(LoadedDetailFileDiff::Patch)
                }
                CommitDetailMode::Compare { left, right, .. } => {
                    crate::git::diff_entry_between(&root, left, right, &path, old_path.as_deref())
                        .map(LoadedDetailFileDiff::Patch)
                }
                CommitDetailMode::WorkingTree { hash, .. } => load_working_tree_file_diff(
                    &root,
                    hash,
                    &left_rel,
                    &working_path,
                    &path,
                    old_path.as_deref(),
                    encoding,
                ),
            };
            let working_compare =
                commit_detail_working_compare(&root, &mode, &path, old_path.as_deref());
            // 单文件 diff 的左右标题取 working 比较来源里的版本：单提交左为
            // 父提交真实短 hash（根提交为 /dev/null）、右为当前短 hash；比较
            // 模式左右各为对应 commit；与 working tree 比较左为 commit 短
            // hash、右为 `working tree`；重命名左用旧文件名、右用新文件名。
            // 标题只显示文件名，避免深层路径过长把 commit 号挤出标题栏。
            let left_title = compare_side_title(&working_compare.left, &left_rel);
            let right_title = compare_side_title(&working_compare.right, &path);
            // 标题/标签中显示的 commit 短号对应的提交元数据（悬停 tips 用）：
            // 从左右比较来源里的 Git 版本读取（单提交左为父提交、右为当前
            // 提交；两 commit 比较为两端；与 working tree 比较只有左侧
            // commit）。非 commit 来源（/dev/null、working tree）或读取失败
            // 时跳过。
            let mut commit_infos: Vec<crate::widgets::diff::DiffCommitInfo> = Vec::new();
            for side in [&working_compare.left, &working_compare.right] {
                let crate::widgets::diff::DiffSideSource::Git { rev, .. } = &side.source else {
                    continue;
                };
                let Some(rev_short) = crate::git::revision_short_hash(&root, rev) else {
                    continue;
                };
                // 用标题里实际显示的短标识作为匹配键，确保与标签/标题文本
                // 完全一致（两端 commit 的短号来自各自都认可的缩写）。
                let label_text = side.label.to_string_lossy();
                let shown = label_text
                    .rsplit_once(" @ ")
                    .map_or_else(|| rev_short.clone(), |(_, version)| version.to_string());
                if commit_infos.iter().any(|info| info.short == shown) {
                    continue;
                }
                if let Ok((message, author, timestamp)) =
                    crate::git::commit_message_with_meta(&root, rev)
                {
                    commit_infos.push(crate::widgets::diff::DiffCommitInfo {
                        short: shown,
                        message,
                        author,
                        timestamp,
                    });
                }
            }
            let open_root = root.clone();
            Box::new(move |app: &mut App| {
                // 文件 diff 属于当前详情：期间按 Esc 退出详情、离开视图或
                // 切换仓库会由 clear_detail 递增令牌，旧结果直接丢弃；连续
                // F2/F3 切换目标时只保留当前选中文件的加载结果。
                if app.source_control.detail_request() != token {
                    return;
                }
                if app.source_control.detail_selected != Some(entry_idx) {
                    return;
                }
                let opened: Result<(), String> = match result {
                    Ok(LoadedDetailFileDiff::Patch(raw)) => app
                        .editor
                        .open_git_diff_side_by_side(Path::new(&label), &raw)
                        .map_err(|e| e.to_string()),
                    Ok(LoadedDetailFileDiff::WorkingFile {
                        left_text,
                        right_text,
                        right_path,
                        encoding,
                    }) => {
                        app.editor.open_working_compare_tab(
                            PathBuf::from(&label),
                            &left_text,
                            &right_path,
                            &right_text,
                            open_root.clone(),
                        );
                        if let Some(diff) = app.editor.diff.as_mut() {
                            diff.text_encoding = encoding;
                        }
                        Ok(())
                    }
                    Err(e) => Err(e),
                };
                match opened {
                    Ok(()) => {
                        if let Some(diff) = app.editor.diff.as_mut() {
                            diff.working_compare = Some(working_compare);
                            diff.left_title = Some(left_title);
                            diff.right_title = Some(right_title);
                            diff.commit_infos = commit_infos;
                        }
                        if focus_editor {
                            app.focus_pane(Pane::Editor);
                        }
                        if let Some(forward) = jump {
                            if let Some(diff) = app.editor.diff.as_mut() {
                                let row = if forward {
                                    diff.first_change_row()
                                } else {
                                    diff.hunk_starts().last().copied()
                                };
                                if let Some(row) = row {
                                    diff.jump_to_change_row(row);
                                    diff.center_on_row_at_render(row);
                                }
                            }
                        }
                        // 若 COMMITS 原本在编辑器区，图会切回侧栏较小的可见区；
                        // 让刚选中的提交继续居中，避免切回后滚出视口。仅对
                        // 这种场景生效，侧栏 COMMITS 的滚动位置保持不变。
                        if graph_was_in_editor {
                            app.commit_graph.recenter_selected();
                        }
                        app.status = format!("Showing {label}");
                    }
                    Err(e) => {
                        if jump.is_some() {
                            app.source_control.detail_selected = previous_selected;
                            app.source_control.detail_selected_dir = previous_selected_dir;
                        }
                        let why = app.git_error_line(&label, &e);
                        app.status = format!("{error_prefix}: {why}");
                    }
                }
            })
        });
    }

    /// Open the change at `entry_idx` in the editor pane: a side-by-side
    /// diff against HEAD for Modified / StagedModified entries (the
    /// VS Code Source Control click behaviour), or a plain file open
    /// for everything else where the working tree IS the only version
    /// (Untracked, StagedAdded) or HEAD doesn't carry the file
    /// (Deleted). Selection state on the panel updates so the user can
    /// see which entry the editor is bound to.
    pub fn open_source_control_entry(&mut self, entry_idx: usize) {
        // 历史详情态下 CHANGES 列出的是 commit/比较的改动文件，点击打开
        // 对应只读 diffview，而不是工作区文件编辑视图。
        if self.source_control.detail.is_some() {
            self.open_commit_detail_entry(entry_idx);
            return;
        }
        let root = self.scm_root();
        self.open_source_control_entry_in(&root, entry_idx);
    }

    /// [`Self::open_source_control_entry`] for the repository at
    /// `scm_root`.
    pub(super) fn open_source_control_entry_in(&mut self, scm_root: &Path, entry_idx: usize) {
        self.open_source_control_entry_in_focus(scm_root, entry_idx, true);
    }

    /// 打开 `entry_idx` 对应的文件/diff，`focus_editor` 为 false 时保留
    /// 当前键盘焦点（F2/F3、CHANGES 标题箭头连续切换文件时使用）。
    pub(super) fn open_source_control_entry_in_focus(
        &mut self,
        scm_root: &Path,
        entry_idx: usize,
        focus_editor: bool,
    ) {
        use crate::git::ChangeKind;
        let Some(entry) = self.source_control.entries.get(entry_idx).cloned() else {
            return;
        };
        self.source_control.selected_change = Some(entry_idx);
        self.source_control.selected_dir = None;
        // Porcelain paths are toplevel-relative (#139): join and HEAD-read
        // against the repo root, never the workspace root.
        let abs = scm_root.join(&entry.path);
        let opened = match entry.kind {
            // A conflicted entry opens the three-way MERGE EDITOR (#253)
            // on the index stages — non-overlapping hunks pre-resolve,
            // and "Reopen as Text" reaches the old in-buffer marker flow.
            // If the stages are unreadable (e.g. binary), fall back to
            // opening the working file with its markers, parked on the
            // first conflict as before.
            ChangeKind::Conflicted => {
                if self.open_merge_editor_for_with_focus(&abs, focus_editor) {
                    true
                } else {
                    match self.editor.open_pinned(&abs) {
                        Ok(()) => {
                            if focus_editor {
                                self.focus_pane(Pane::Editor);
                            }
                            let n = self.editor.conflicts().len();
                            if let Some(block) = self.editor.conflicts().first().copied() {
                                self.editor.clear_selection();
                                self.editor.cursor_row = block.ours_start;
                                self.editor.cursor_col = 0;
                                self.editor.scroll_col = 0;
                                self.editor.ensure_cursor_col_visible();
                            }
                            self.status = format!(
                                "{n} conflict{} — F7 jumps, Cmd+. accepts, \"Merge: Complete Merge\" stages",
                                if n == 1 { "" } else { "s" }
                            );
                            true
                        }
                        Err(e) => {
                            self.status = format!("Open failed: {e}");
                            false
                        }
                    }
                }
            }
            // A submodule has no HEAD blob to diff against (`git show
            // HEAD:lib` is "bad object"): show what moved in it, read-only,
            // the way a commit's patch opens (#1235).
            ChangeKind::Modified | ChangeKind::StagedModified
                if crate::git::is_submodule(scm_root, &entry.path) =>
            {
                match crate::git::submodule_diff(scm_root, &entry.path) {
                    Ok(text) => {
                        let label = format!("{} (submodule)", entry.path);
                        match self.editor.open_text_buffer(Path::new(&label), &text) {
                            Ok(()) => {
                                self.status = format!("Submodule {}", entry.path);
                                true
                            }
                            Err(e) => {
                                self.status = format!("Open failed: {e}");
                                false
                            }
                        }
                    }
                    Err(e) => {
                        self.status = format!("git diff on submodule failed: {e}");
                        false
                    }
                }
            }
            ChangeKind::Modified | ChangeKind::StagedModified => {
                // Both sides decoded the way the file's open tab decodes it,
                // so a windows-1252 or UTF-16 file diffs too (#1242).
                let enc = self.open_tab_encoding(&abs);
                let texts =
                    crate::git::read_bytes_at_head(scm_root, &entry.path).and_then(|head| {
                        let working = std::fs::read(&abs).map_err(|e| e.to_string())?;
                        let decode = |b: &[u8]| crate::widgets::editor::decode_blob(b, enc);
                        decode(&head)
                            .zip(decode(&working))
                            .ok_or_else(|| format!("{} is not {}", entry.path, enc.name()))
                    });
                match texts {
                    Ok((head_text, working_text)) => {
                        let label = std::path::PathBuf::from(format!("{} (HEAD)", entry.path));
                        // The working side is the open tab's unsaved text
                        // when it has edits, in any split group.
                        let unsaved = self.unsaved_text_in_any_group(&abs);
                        match self.editor.open_head_diff_with_texts(
                            label,
                            &head_text,
                            unsaved.as_deref().unwrap_or(&working_text),
                            &abs,
                            true,
                            unsaved.is_some(),
                        ) {
                            Ok(()) => {
                                self.tag_open_diff(
                                    crate::widgets::diff::DiffSource::HeadVsWorking {
                                        root: scm_root.to_path_buf(),
                                        rel: entry.path.clone(),
                                    },
                                );
                                if let Some(diff) = self.editor.diff.as_mut() {
                                    diff.text_encoding = enc;
                                }
                                true
                            }
                            Err(e) => {
                                self.status = format!("Diff failed: {e}");
                                false
                            }
                        }
                    }
                    Err(e) => {
                        let why = self.git_error_line("show HEAD", &e);
                        self.status = format!("git show HEAD failed: {why}");
                        // Fall back to plain open so the user still sees
                        // something rather than nothing.
                        if abs.is_file() {
                            self.editor.open_pinned(&abs).is_ok()
                        } else {
                            false
                        }
                    }
                }
            }
            ChangeKind::Deleted | ChangeKind::StagedDeleted => {
                // No working-tree file to diff against — show the HEAD
                // blob as a one-sided unified diff so every removed
                // line is visible in red, matching `git diff` output
                // for a deletion.
                match crate::git::read_file_at_head(scm_root, &entry.path) {
                    Ok(head_text) => {
                        let label = std::path::PathBuf::from(&entry.path);
                        match self.editor.open_deleted_diff_with_text(&label, &head_text) {
                            Ok(()) => {
                                if let Some(diff) = self.editor.diff.as_mut() {
                                    let working_path = scm_root.join(&entry.path);
                                    let left = crate::widgets::diff::DiffCompareSide {
                                        label: label.clone(),
                                        working_path: working_path.clone(),
                                        source: crate::widgets::diff::DiffSideSource::Git {
                                            root: scm_root.to_path_buf(),
                                            rev: String::from("HEAD"),
                                            rel: entry.path.clone(),
                                        },
                                    };
                                    let right = crate::widgets::diff::DiffCompareSide {
                                        label,
                                        working_path,
                                        source: crate::widgets::diff::DiffSideSource::Empty,
                                    };
                                    diff.working_compare =
                                        Some(crate::widgets::diff::DiffWorkingCompare {
                                            left,
                                            right,
                                        });
                                }
                                true
                            }
                            Err(e) => {
                                self.status = format!("Open deletion view failed: {e}");
                                false
                            }
                        }
                    }
                    Err(e) => {
                        let why = self.git_error_line("show HEAD", &e);
                        self.status = format!("git show HEAD failed: {why}");
                        false
                    }
                }
            }
            _ => {
                if abs.is_file() {
                    match self.editor.open_pinned(&abs) {
                        Ok(()) => true,
                        Err(e) => {
                            self.status = format!("Open failed: {e}");
                            false
                        }
                    }
                } else {
                    false
                }
            }
        };
        if opened {
            if focus_editor {
                self.focus_pane(Pane::Editor);
            }
            self.sync_open_file_poll_mtime();
        }
    }

    /// The card's Initialize Repository: `git init` in the folder Source
    /// Control shows, which with several folders open is the focused
    /// file's, not the first (#2734).
    pub(super) fn initialize_repository(&mut self) {
        let folder = self.active_scm_root.clone();
        // Asked of git itself, right before acting: Source Control's own
        // status may not have arrived yet, or be the last folder's, and
        // `git init` inside a repository nests a new one in it (#871).
        let inside = crate::git::Git::new()
            .at(&folder)
            .args(["rev-parse", "--is-inside-work-tree"])
            .into_command()
            .output()
            .is_ok_and(|out| out.status.success());
        if inside {
            self.status = format!("{} is already in a Git repository", folder.display());
            return;
        }
        match crate::git::Git::new()
            .at(&folder)
            .arg("init")
            .into_command()
            .output()
        {
            Ok(out) if out.status.success() => {
                self.status = format!("Initialized empty Git repository in {}", folder.display());
                self.active_git_bypass_debounce();
                self.refresh_git_status_debounced();
                self.refresh_source_control();
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let why = self.git_error_line("init", &err);
                self.status = format!("git init failed: {why}");
            }
            Err(e) => {
                self.status = format!("git init failed: {e}");
            }
        }
    }

    pub fn stage_selected_source_control_entries(&mut self) {
        if self.repo_git_busy() {
            return;
        }
        let chosen: Vec<usize> = if self.source_control.multi_selection.is_empty() {
            self.source_control
                .selected_change
                .iter()
                .copied()
                .collect()
        } else {
            self.source_control
                .multi_selection
                .iter()
                .copied()
                .collect()
        };
        // A folded section hides its rows; Cmd+S must not stage a row the
        // user cannot see (its list keys are gated the same way).
        let indices: Vec<usize> = chosen
            .into_iter()
            .filter(|&i| self.source_control.entry_visible(i))
            .collect();
        if indices.is_empty() {
            self.status = String::from("No change selected to stage");
            return;
        }
        let paths: Vec<String> = indices
            .iter()
            .filter_map(|i| self.source_control.entries.get(*i))
            .filter(|e| e.kind.section() != crate::git::ChangeSection::Staged)
            .map(|e| e.path.clone())
            .collect();
        if paths.is_empty() {
            self.status = String::from("Selection is already staged");
            return;
        }
        match crate::git::stage_paths(&self.scm_root(), &paths) {
            Ok(()) => {
                self.status = if paths.len() == 1 {
                    format!("Staged {}", paths[0])
                } else {
                    format!("Staged {} files", paths.len())
                };
            }
            Err(err) => {
                let why = self.git_error_line("add", &err);
                self.status = format!("Stage failed: {why}");
                self.source_control.commit_feedback = Some(why);
                self.source_control.commit_feedback_is_error = true;
            }
        }
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
        self.refresh_source_control();
    }

    /// Push the current branch without committing. Sibling of
    /// `commit_and_push_source_control`, called from the commit dropdown's
    /// "Push" item so users can ship already-committed work without
    /// having to type a no-op commit message first.
    pub fn push_source_control(&mut self) {
        let root = self.scm_root();
        self.spawn_git_net("push", move || {
            let r = crate::git::push_or_publish(&root);
            Box::new(move |app: &mut App| app.finish_push(r))
        });
    }

    /// Report a finished push on one line (#858): git's ref update, or its
    /// error, from [`crate::git::summary_line`]; the Git Output log keeps the
    /// `remote:` chatter and the rest.
    pub(super) fn finish_push(&mut self, result: Result<String, String>) {
        self.log_git("push", &result);
        let result = result
            .map(|out| crate::git::summary_line(&out))
            .map_err(|err| crate::git::error_line(&err));
        match result {
            Ok(summary) => {
                self.source_control.commit_feedback = Some(if summary.is_empty() {
                    "pushed".to_string()
                } else {
                    format!("pushed: {summary}")
                });
                self.source_control.commit_feedback_is_error = false;
                self.status = if summary.is_empty() {
                    String::from("Pushed")
                } else {
                    format!("Pushed: {summary}")
                };
            }
            Err(err) => {
                self.source_control.commit_feedback = Some(format!("push failed: {err}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("Push failed: {err}");
            }
        }
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
    }

    /// Pull the current branch from its upstream. Sibling of
    /// `push_source_control`, reached from the commit dropdown's "Pull".
    pub fn pull_source_control(&mut self) {
        let root = self.scm_root();
        self.spawn_git_net("pull", move || {
            let r = crate::git::pull_current_branch(&root);
            Box::new(move |app: &mut App| app.finish_pull(r))
        });
    }

    /// Report a finished pull. One that stopped on conflicts names them, and
    /// a failure names git's `error:` or `fatal:` line, on one line (#858);
    /// the Git Output log keeps git's whole text.
    pub(super) fn finish_pull(&mut self, result: Result<String, String>) {
        self.log_git("pull", &result);
        match result {
            Ok(summary) => {
                // git's result ("Fast-forward", "Already up to date."), not
                // the `From <url>` / `Updating a..b` lines before it (#858).
                let summary = crate::git::result_line(&summary);
                self.source_control.commit_feedback = Some(if summary.is_empty() {
                    "pulled".to_string()
                } else {
                    format!("pulled: {summary}")
                });
                self.source_control.commit_feedback_is_error = false;
                self.status = if summary.is_empty() {
                    String::from("Pulled")
                } else {
                    format!("Pulled: {summary}")
                };
            }
            Err(err) => {
                self.source_control.commit_feedback = Some(crate::git::failure_line("pull", &err));
                self.source_control.commit_feedback_is_error = true;
                self.status = crate::git::failure_line("Pull", &err);
            }
        }
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
        self.refresh_source_control();
    }

    /// Sync = pull then push, mirroring VS Code's sync button. A failed
    /// pull short-circuits (we never push on top of an unmerged tree); a
    /// successful pull followed by a failed push reports both halves. A
    /// branch with no upstream has nothing to pull, so it is published.
    pub fn sync_source_control(&mut self) {
        let root = self.scm_root();
        self.spawn_git_net("sync", move || {
            let pull = match crate::git::unpublished_branch(&root) {
                Some(_) => Ok(String::from("nothing, branch not published yet")),
                None => crate::git::pull_current_branch(&root),
            };
            // Never push on top of a failed pull.
            let push = pull.is_ok().then(|| crate::git::push_or_publish(&root));
            Box::new(move |app: &mut App| app.finish_sync(pull, push))
        });
    }

    /// Report a finished Sync on one line (#858): what the pull did and the
    /// push's ref update ("Synced: pulled: Fast-forward | pushed: a..b main
    /// -> main"), or why either half failed; the Git Output log keeps both
    /// of git's texts.
    pub(super) fn finish_sync(
        &mut self,
        pull: Result<String, String>,
        push: Option<Result<String, String>>,
    ) {
        self.log_git("pull", &pull);
        let pull_summary = match pull {
            Ok(s) => crate::git::result_line(&s),
            Err(err) => {
                // One line (#858): the conflicts the pull stopped on, or
                // git's error line; the Git Output log has the rest.
                let why = crate::git::error_line(&err);
                self.source_control.commit_feedback = Some(format!("sync: pull failed: {why}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("Sync failed on pull: {why}");
                self.active_git_bypass_debounce();
                self.refresh_git_status_debounced();
                self.refresh_source_control();
                return;
            }
        };
        let push = push.unwrap_or_else(|| Err(String::from("push did not run")));
        self.log_git("push", &push);
        match push {
            Ok(push_summary) => {
                let push_summary = crate::git::summary_line(&push_summary);
                let combined = [("pulled", pull_summary), ("pushed", push_summary)]
                    .into_iter()
                    .filter(|(_, summary)| !summary.is_empty())
                    .map(|(half, summary)| format!("{half}: {summary}"))
                    .collect::<Vec<_>>()
                    .join(" | ");
                let (feedback, status) = if combined.is_empty() {
                    (String::from("synced"), String::from("Synced"))
                } else {
                    (format!("synced: {combined}"), format!("Synced: {combined}"))
                };
                self.source_control.commit_feedback = Some(feedback);
                self.source_control.commit_feedback_is_error = false;
                self.status = status;
            }
            Err(err) => {
                let why = crate::git::error_line(&err);
                self.source_control.commit_feedback = Some(format!("pull ok; push failed: {why}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("Sync: pull ok; push failed: {why}");
            }
        }
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
        self.refresh_source_control();
    }

    /// Stash the working tree (`git stash push`). Reached from the commit
    /// dropdown's "Stash" item. Reported on one line (#858); the Git Output
    /// log keeps git's text.
    pub fn stash_source_control(&mut self) {
        if self.hold_for_unsaved(ScmWrite::Stash) {
            return;
        }
        self.ask_stash_message(crate::git::StashKind::Tracked);
    }

    /// Ask what to call the stash before making it (#1581), as VS Code's
    /// Git: Stash does, seeded with the commit box's first line. Without a
    /// name every stash on a commit read `WIP on <branch>: <commit>`, and
    /// the Apply / Pop / Drop pickers chose between identical rows.
    pub(super) fn ask_stash_message(&mut self, kind: crate::git::StashKind) {
        use crate::widgets::input_prompt::{InputPrompt, InputPurpose};
        let title = match kind {
            crate::git::StashKind::Tracked => "Stash",
            crate::git::StashKind::IncludeUntracked => "Stash (Include Untracked)",
            crate::git::StashKind::Staged => "Stash Staged",
        };
        let seed = self
            .source_control
            .message
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        self.open_input_prompt(
            InputPrompt::new(
                InputPurpose::StashMessage { kind },
                title,
                "Message (optional)",
            )
            .allowing_blank()
            .with_hint("Enter names the stash \u{b7} left blank, git names it WIP on <branch>")
            .with_value(seed),
        );
    }

    /// Make the stash the prompt asked about, named `message` when given.
    pub(super) fn perform_stash(&mut self, kind: crate::git::StashKind, message: Option<&str>) {
        match kind {
            crate::git::StashKind::Tracked => self.stash_tracked(message),
            crate::git::StashKind::IncludeUntracked => {
                let r = crate::git::stash_push_untracked(&self.scm_root(), message);
                self.run_scm_op(
                    "stash push -u",
                    r,
                    "Stashed (incl. untracked)",
                    "Stash (incl. untracked)",
                );
            }
            crate::git::StashKind::Staged => {
                let r = crate::git::stash_push_staged(&self.scm_root(), message);
                self.run_scm_op("stash push --staged", r, "Stashed staged", "Stash staged");
            }
        }
    }

    pub(super) fn stash_tracked(&mut self, message: Option<&str>) {
        let stashed = crate::git::stash_push(&self.scm_root(), message);
        self.log_git("stash push", &stashed);
        match stashed {
            Ok(summary) => {
                let summary = crate::git::result_line(&summary);
                let (feedback, status) = if summary.is_empty() {
                    (String::from("stashed"), String::from("Stashed"))
                } else {
                    (format!("stashed: {summary}"), format!("Stashed: {summary}"))
                };
                self.source_control.commit_feedback = Some(feedback);
                self.source_control.commit_feedback_is_error = false;
                self.status = status;
            }
            Err(err) => {
                self.source_control.commit_feedback = Some(crate::git::failure_line("stash", &err));
                self.source_control.commit_feedback_is_error = true;
                self.status = crate::git::failure_line("Stash", &err);
            }
        }
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
        self.refresh_source_control();
    }

    /// Restore the most recent stash (`git stash pop`). A pop that stops on
    /// conflicts names them on one line (#858), so the user can resolve
    /// them; the Git Output log keeps git's whole text.
    pub fn stash_pop_source_control(&mut self) {
        let popped = crate::git::stash_pop(&self.scm_root());
        self.log_git("stash pop", &popped);
        match popped {
            Ok(summary) => {
                // The stash it dropped, not the `git status` dump before it.
                let summary = crate::git::result_line(&summary);
                let (feedback, status) = if summary.is_empty() {
                    (String::from("popped"), String::from("Stash popped"))
                } else {
                    (
                        format!("popped: {summary}"),
                        format!("Stash popped: {summary}"),
                    )
                };
                self.source_control.commit_feedback = Some(feedback);
                self.source_control.commit_feedback_is_error = false;
                self.status = status;
            }
            Err(err) => {
                self.source_control.commit_feedback =
                    Some(crate::git::failure_line("stash pop", &err));
                self.source_control.commit_feedback_is_error = true;
                self.status = crate::git::failure_line("Stash pop", &err);
            }
        }
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
        self.refresh_source_control();
    }

    /// Unstage a single entry by index (the inline "−" icon on a staged
    /// row). Mirror of `stage_source_control_entry`.
    pub fn unstage_source_control_entry(&mut self, entry_idx: usize) {
        let root = self.scm_root();
        self.unstage_source_control_entry_in(&root, entry_idx);
    }

    /// [`Self::unstage_source_control_entry`] in the repository at `root`.
    pub(super) fn unstage_source_control_entry_in(&mut self, root: &Path, entry_idx: usize) {
        if self.repo_git_busy() {
            return;
        }
        let Some(entry) = self.source_control.entries.get(entry_idx).cloned() else {
            return;
        };
        match crate::git::unstage_path(root, &entry.path) {
            Ok(()) => {
                self.status = format!("Unstaged {}", entry.path);
                self.active_git_bypass_debounce();
                self.refresh_git_status_debounced();
                self.refresh_source_control();
            }
            Err(err) => {
                let why = self.git_error_line("reset -q HEAD --", &err);
                self.status = format!("Unstage failed: {why}");
                self.source_control.commit_feedback = Some(why);
                self.source_control.commit_feedback_is_error = true;
            }
        }
    }
}

impl App {
    // --- Source Control "⋯" menu plumbing --------------------------------

    /// Append a git command + its outcome to the rolling output log, which
    /// the "Show Git Output" action surfaces read-only. Capped so a long
    /// session can't grow it without bound.
    pub(super) fn log_git(&mut self, label: &str, outcome: &Result<String, String>) {
        let body = match outcome {
            Ok(s) if s.is_empty() => String::from("(ok)"),
            Ok(s) => s.clone(),
            Err(e) => format!("error: {e}"),
        };
        self.git_output_log.push(format!("$ git {label}\n{body}"));
        const CAP: usize = 200;
        if self.git_output_log.len() > CAP {
            let excess = self.git_output_log.len() - CAP;
            self.git_output_log.drain(0..excess);
        }
    }

    /// Git's error `err` on the one line the status bar and the Source
    /// Control panel show ([`crate::git::error_line`]), its whole text sent
    /// to the Git Output log under `label` (#858).
    pub(super) fn git_error_line(&mut self, label: &str, err: &str) -> String {
        self.log_git(label, &Err(err.to_string()));
        crate::git::error_line(err)
    }

    /// The repository's operation in progress (#1356), read fresh, or
    /// `None` with a status saying there is none.
    pub(super) fn git_operation_or_say(&mut self) -> Option<crate::git::RepoOp> {
        let op = crate::git::repo_operation(&self.scm_root());
        if op.is_none() {
            self.status =
                String::from("No merge, rebase, cherry-pick, revert or bisect in progress");
        }
        op
    }

    /// Abort the merge, rebase, cherry-pick or revert in progress, or reset
    /// a bisect (#1356; VS Code's Abort Merge / Abort Rebase).
    pub(super) fn abort_git_operation(&mut self) {
        if self.repo_git_busy() {
            return;
        }
        let Some(op) = self.git_operation_or_say() else {
            return;
        };
        let r = crate::git::abort_operation(&self.scm_root(), op);
        let done = match op {
            crate::git::RepoOp::Bisect => String::from("Bisect reset"),
            _ => format!("Aborted the {}", op.command()),
        };
        self.run_scm_op(op.command(), r, &done, &format!("Git {}", op.command()));
    }

    /// Continue the rebase, cherry-pick or revert in progress once its
    /// conflicts are resolved and staged (#1356; VS Code's Continue Rebase).
    pub(super) fn continue_git_operation(&mut self) {
        if self.repo_git_busy() {
            return;
        }
        let Some(op) = self.git_operation_or_say() else {
            return;
        };
        let root = self.scm_root();
        self.spawn_git_step(root, op, crate::git::continue_operation, "Continued", None);
    }

    /// Skip the commit the rebase, cherry-pick or revert stopped on
    /// (#1356).
    pub(super) fn skip_git_operation(&mut self) {
        if self.repo_git_busy() {
            return;
        }
        let Some(op) = self.git_operation_or_say() else {
            return;
        };
        let root = self.scm_root();
        self.spawn_git_step(
            root,
            op,
            crate::git::skip_operation,
            "Skipped a commit of",
            None,
        );
    }

    /// Mark the commit a bisect is on good or bad (#1356).
    pub(super) fn bisect_mark_source_control(&mut self, good: bool) {
        if self.repo_git_busy() {
            return;
        }
        let r = crate::git::bisect_mark(&self.scm_root(), good);
        self.run_scm_op(
            "bisect",
            r,
            if good { "Marked good" } else { "Marked bad" },
            "Bisect",
        );
    }

    /// Report a Continue or Skip in the repository at `root`, which the
    /// panel may have left meanwhile, saying where the operation stands now:
    /// finished, or stopped again (the next conflict, with its step).
    pub(super) fn report_git_operation_step(
        &mut self,
        root: &Path,
        op: crate::git::RepoOp,
        r: Result<String, String>,
        verb: &str,
    ) {
        let now = crate::git::repo_operation(root);
        let done = match now {
            None => format!("{verb} the {}, which is done", op.command()),
            Some(next) => format!("{verb} the {}, now {}", op.command(), next.label()),
        };
        self.run_scm_op(op.command(), r, &done, &format!("Git {}", op.command()));
    }

    /// Continuing or skipping can sign the next commit. Keep the same
    /// worker and terminal rules as a new commit.
    fn spawn_git_step(
        &mut self,
        root: PathBuf,
        op: crate::git::RepoOp,
        step: fn(&std::path::Path, crate::git::RepoOp) -> Result<String, String>,
        verb: &'static str,
        follow_up: Option<FollowUp>,
    ) {
        self.spawn_git_net(op.command(), move || {
            let result = step(&root, op);
            Box::new(move |app| {
                let success = result.is_ok();
                app.report_git_operation_step(&root, op, result, verb);
                if success {
                    app.run_follow_up(&root, follow_up);
                }
            })
        });
    }

    /// Run what was asked for after a commit in the repository at `root`.
    /// Never push or sync a repository selected in the meantime: say that
    /// it did not run, so the user can go back and do it there.
    fn run_follow_up(&mut self, root: &Path, follow_up: Option<FollowUp>) {
        let Some((what, then)) = follow_up else {
            return;
        };
        if self.scm_root() == root {
            then(self);
        } else {
            self.say_left_undone(root, &format!("{what} did not run"));
        }
    }

    fn say_left_undone(&mut self, root: &Path, undone: &str) {
        let line = format!(
            "Committed in {}, but {undone}: Source Control moved to another repository",
            self.status_path(root)
        );
        self.git_output_log.push(line.clone());
        self.status = line;
    }

    /// After a commit made from Source Control mid-rebase (#1356, the #989
    /// path): carry on with the rebase, as VS Code's Commit button does
    /// there, instead of leaving HEAD detached with the rest unapplied.
    /// `root` is the repository that committed. When the panel has moved to
    /// another one since, nothing more runs in either.
    pub(super) fn continue_rebase_after_commit(
        &mut self,
        root: PathBuf,
        follow_up: Option<FollowUp>,
    ) {
        let Some(op @ crate::git::RepoOp::Rebase { .. }) = crate::git::repo_operation(&root) else {
            self.run_follow_up(&root, follow_up);
            return;
        };
        if self.scm_root() != root {
            let undone = match follow_up {
                Some((what, _)) => {
                    format!("the rebase was not continued and {what} did not run")
                }
                None => String::from("the rebase was not continued"),
            };
            self.say_left_undone(&root, &undone);
            return;
        }
        self.spawn_git_step(
            root,
            op,
            crate::git::continue_operation,
            "Committed and continued",
            follow_up,
        );
    }

    /// Run an immediate git operation: log it, surface its summary or error
    /// in the commit-feedback line, and refresh the panel. The single path
    /// every "⋯"-menu leaf that acts now (vs. opening a modal) flows through.
    /// `ok_prefix` heads a success ("Merged: …"); `noun` names the operation
    /// when it fails ("Merge failed: …", "Merge: 1 conflict (pricing.py)"),
    /// on one line from [`crate::git::failure_line`] (#858).
    pub(super) fn run_scm_op(
        &mut self,
        label: &str,
        outcome: Result<String, String>,
        ok_prefix: &str,
        noun: &str,
    ) {
        self.log_git(label, &outcome);
        match outcome {
            Ok(summary) => {
                // git's result line, past a fetch's `From <url>`, a push's
                // `To <url>` and the like (#858).
                let summary = crate::git::result_line(&summary);
                let line = if summary.is_empty() {
                    ok_prefix.to_string()
                } else if summary
                    .strip_prefix(ok_prefix)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                {
                    // Git already names some actions, e.g. "Deleted branch spike".
                    summary.to_string()
                } else {
                    format!("{ok_prefix}: {summary}")
                };
                self.source_control.commit_feedback = Some(line.clone());
                self.source_control.commit_feedback_is_error = false;
                self.status = line;
            }
            Err(err) => {
                let line = crate::git::failure_line(noun, &err);
                self.source_control.commit_feedback = Some(line.clone());
                self.source_control.commit_feedback_is_error = true;
                self.status = line;
            }
        }
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
        self.refresh_source_control();
    }

    /// Run a network git operation (push, pull, fetch, clone...) on a
    /// worker thread. Run inline, a slow remote or a large clone froze the
    /// whole UI until git returned. `job` runs off the UI thread and returns
    /// the half that updates the app, which `drain_git_net` applies. One at
    /// a time: two pushes racing each other help nobody.
    pub(super) fn spawn_git_net(
        &mut self,
        what: &str,
        job: impl FnOnce() -> GitNetDone + Send + 'static,
    ) {
        if self.git_net_busy() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let signing = self.git_signing.clone();
        std::thread::spawn(move || {
            if let Some(terminal) = signing {
                terminal.install_for_worker();
            }
            let _ = tx.send(job());
        });
        self.git_net_job = Some((what.to_string(), self.active_scm_root.clone(), rx));
        self.status = format!("Git: {what}\u{2026}");
    }

    /// Run a read-only git view off the UI thread; its finisher is applied by
    /// [`Self::drain_git_view`]. A newer request supersedes a pending one,
    /// whose result is then dropped.
    pub(super) fn spawn_git_view(&mut self, job: impl FnOnce() -> GitNetDone + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
        self.git_view_job = Some(rx);
    }

    /// Apply a finished git view. True when one landed.
    pub(super) fn drain_git_view(&mut self) -> bool {
        let Some(rx) = &self.git_view_job else {
            return false;
        };
        match rx.try_recv() {
            Ok(done) => {
                self.git_view_job = None;
                done(self);
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.git_view_job = None;
                false
            }
        }
    }

    /// Whether a network operation on THIS repository is still running,
    /// saying so: what a commit, stage or branch switch must not overlap
    /// (they fight over `index.lock`, and a pull would land on the switched
    /// branch). A clone writes into another directory and blocks nothing here.
    pub(super) fn repo_git_busy(&mut self) -> bool {
        match &self.git_net_job {
            Some((running, _, _)) if running != "clone" => {
                self.status = format!("Git: {running} is still running");
                true
            }
            _ => false,
        }
    }

    /// Whether a network git operation is still running, saying so.
    pub(super) fn git_net_busy(&mut self) -> bool {
        let Some((running, _, _)) = &self.git_net_job else {
            return false;
        };
        self.status = format!("Git: {running} is still running");
        true
    }

    /// [`spawn_git_net`] for an operation whose result is reported by
    /// [`run_scm_op`].
    pub(super) fn spawn_scm_op(
        &mut self,
        label: &'static str,
        ok_prefix: &'static str,
        noun: &'static str,
        op: impl FnOnce(&Path) -> Result<String, String> + Send + 'static,
    ) {
        let root = self.scm_root();
        self.spawn_git_net(label, move || {
            let r = op(&root);
            Box::new(move |app: &mut App| app.run_scm_op(label, r, ok_prefix, noun))
        });
    }

    pub(super) fn finish_clone(&mut self, result: Result<PathBuf, String>, origin: &Path) {
        match result {
            Ok(dest) => {
                self.log_git("clone", &Ok(format!("into {}", dest.display())));
                self.status = format!("Cloned into {}", self.status_path(&dest));
                // Opened only if the user is still where the clone started:
                // one who has moved to another folder meanwhile is not
                // pulled out of it when the clone lands.
                if self.tree.root == origin {
                    self.change_workspace_root(dest);
                }
            }
            Err(err) => {
                let why = self.git_error_line("clone", &err);
                self.source_control.commit_feedback = Some(format!("clone failed: {why}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("Clone failed: {why}");
            }
        }
    }

    /// Apply a finished network git operation. True when one landed.
    pub(super) fn drain_git_net(&mut self) -> bool {
        let Some((what, _, rx)) = &self.git_net_job else {
            return false;
        };
        match rx.try_recv() {
            Ok(done) => {
                let Some((_, started_in, _)) = self.git_net_job.take() else {
                    return false;
                };
                // Started for a repository Source Control no longer shows
                // (the workspace was switched, or another folder's
                // repository is shown): it still reports in the status bar
                // and the Git output log, but the line under the commit box
                // goes on describing the repository the panel shows (#2901).
                let left = self.active_scm_root != started_in;
                let feedback = (
                    self.source_control.commit_feedback.clone(),
                    self.source_control.commit_feedback_is_error,
                );
                done(self);
                if left {
                    (
                        self.source_control.commit_feedback,
                        self.source_control.commit_feedback_is_error,
                    ) = feedback;
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.status = format!("Git: {what} ended without a result");
                self.git_net_job = None;
                true
            }
        }
    }

    pub fn stage_all_source_control(&mut self) {
        let r = crate::git::stage_all(&self.scm_root());
        self.run_scm_op("add -A", r, "Staged all", "Stage all");
    }

    pub fn unstage_all_source_control(&mut self) {
        let r = crate::git::unstage_all(&self.scm_root());
        self.run_scm_op("reset HEAD", r, "Unstaged all", "Unstage all");
    }

    /// Arm the Discard All confirmation. Destructive (reverts every tracked
    /// edit to HEAD), so it never acts until `confirm_pending_discard_all`.
    pub fn request_discard_all_source_control(&mut self) {
        self.pending_discard_all = true;
    }

    /// Drop the stash the Drop Stash confirm was asked about (#1128).
    pub(super) fn confirm_pending_stash_drop(&mut self) {
        let Some(pending) = self.pending_stash_drop.take() else {
            return;
        };
        let r = crate::git::stash_drop_oid(&pending.root, &pending.oid);
        self.run_scm_op("stash drop", r, "Dropped stash", "Drop stash");
    }

    pub fn cancel_pending_discard_all(&mut self) {
        self.pending_discard_all = false;
    }

    pub fn confirm_pending_discard_all(&mut self) {
        if !self.pending_discard_all {
            return;
        }
        self.pending_discard_all = false;
        let r = crate::git::discard_all_tracked(&self.scm_root());
        self.run_scm_op(
            "checkout -- .",
            r,
            "Discarded all changes",
            "Discard all changes",
        );
    }

    /// `git stash push -u` from the commit dropdown.
    pub(super) fn stash_include_untracked_source_control(&mut self) {
        if self.hold_for_unsaved(ScmWrite::StashIncludeUntracked) {
            return;
        }
        self.ask_stash_message(crate::git::StashKind::IncludeUntracked);
    }

    /// `git stash push --staged` from the commit dropdown.
    pub(super) fn stash_staged_source_control(&mut self) {
        if self.hold_for_unsaved(ScmWrite::StashStaged) {
            return;
        }
        self.ask_stash_message(crate::git::StashKind::Staged);
    }

    /// The files of tabs with unsaved edits under the repository, each
    /// once, in tab order. Untitled tabs and files outside the repository
    /// are not the commit's business (#1438). A spreadsheet cell still being
    /// typed into counts: its value is on screen but not yet in the buffer.
    pub(super) fn unsaved_repo_files(&self) -> Vec<PathBuf> {
        let root = self.scm_root();
        let mut files: Vec<PathBuf> = Vec::new();
        let groups = self.editor_layout.all_groups(&self.editor);
        let unsaved = |e: &&crate::widgets::editor::Editor| {
            // A scratch tab (#951) is no file of the repository's, though
            // a Git Output tab's label sits under its root.
            (e.dirty && !e.scratch)
                || e.sheet
                    .as_ref()
                    .is_some_and(|s| s.editable() && s.editing.is_some())
        };
        for ed in groups.flat_map(|g| g.editors.iter()).filter(unsaved) {
            if let Some(p) = ed.path.as_ref()
                && p.starts_with(&root)
                && !files.contains(p)
            {
                files.push(p.clone());
            }
        }
        files
    }

    /// Whether `op` must wait for the unsaved-changes prompt (#1438). A
    /// commit or stash records the files on disk, so an edit still only in
    /// a tab would be left out with nothing said; VS Code asks first
    /// (`git.promptToSaveFilesBeforeCommit` / `...BeforeStash`). True when
    /// the prompt opened and the caller must stop.
    pub(super) fn hold_for_unsaved(&mut self, op: ScmWrite) -> bool {
        if std::mem::take(&mut self.scm_unsaved_cleared) {
            return false;
        }
        let files = self.unsaved_repo_files();
        if files.is_empty() {
            return false;
        }
        let root = self.scm_root();
        self.pending_unsaved_scm = Some(PendingUnsavedScm { op, root, files });
        true
    }

    /// Whether Source Control now points at a repository other than `root`,
    /// the one `op` was asked for (focus moved to another root's tab while
    /// the prompt was open). The write is then dropped rather than run
    /// against the wrong repository, and the status says so.
    pub(super) fn scm_root_moved(&mut self, op: ScmWrite, root: &Path) -> bool {
        if self.scm_root() == root {
            return false;
        }
        let msg = format!(
            "{} cancelled: Source Control moved to another repository",
            op.verb()
        );
        self.status = msg.clone();
        self.source_control.commit_feedback = Some(msg);
        self.source_control.commit_feedback_is_error = true;
        true
    }

    /// Run `op` past the unsaved-changes check, which already had its say.
    pub(super) fn run_scm_write(&mut self, op: ScmWrite) {
        self.scm_unsaved_cleared = true;
        match op {
            ScmWrite::Commit => self.commit_source_control(),
            ScmWrite::CommitStaged => self.commit_staged_source_control(),
            ScmWrite::CommitAll => self.commit_all_source_control(),
            ScmWrite::Amend => self.commit_amend_source_control(),
            ScmWrite::CommitAndSync => self.commit_and_sync_source_control(),
            ScmWrite::CommitAndPush => self.commit_and_push_source_control(),
            ScmWrite::Stash => self.stash_source_control(),
            ScmWrite::StashIncludeUntracked => self.stash_include_untracked_source_control(),
            ScmWrite::StashStaged => self.stash_staged_source_control(),
            ScmWrite::StashAndSwitch => self.stash_and_switch_picked(false),
            ScmWrite::MigrateAndSwitch => self.stash_and_switch_picked(true),
        }
        // A write that stopped before its check (busy git, empty message)
        // must not carry the clearance to the next request.
        self.scm_unsaved_cleared = false;
    }

    /// "Save All & Commit" (or Stash): save every dirty tab, then run the
    /// write only when nothing under the repository is left unsaved, so the
    /// commit never records half of the edits.
    pub fn save_all_then_pending_scm(&mut self) {
        let Some(pending) = self.pending_unsaved_scm.take() else {
            return;
        };
        if self.scm_root_moved(pending.op, &pending.root) {
            return;
        }
        // A cell still being typed into is part of the save, as Cmd+S
        // treats it (#1140): commit it so Save All writes it.
        for group in self.editor_layout.all_groups_mut(&mut self.editor) {
            for ed in &mut group.editors {
                if let Some(view) = ed.sheet.as_mut()
                    && view.editable()
                    && view.commit_edit().is_some()
                {
                    ed.mark_dirty();
                }
            }
        }
        self.save_all();
        if self.save_after_format.is_some() {
            // The active tab is written when its formatter replies.
            self.scm_after_format_save = Some((pending.op, pending.root));
            return;
        }
        self.finish_scm_after_save(pending.op, &pending.root);
    }

    /// Run `op` once Save All is done, or say which files kept it from
    /// running.
    pub(super) fn finish_scm_after_save(&mut self, op: ScmWrite, root: &Path) {
        if self.scm_root_moved(op, root) {
            return;
        }
        let left = self.unsaved_repo_files();
        if left.is_empty() {
            self.run_scm_write(op);
            return;
        }
        let names: Vec<String> = left
            .iter()
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect();
        self.status = format!(
            "{} cancelled: {} still unsaved - open it and press Cmd+S",
            op.verb(),
            names.join(", ")
        );
        self.source_control.commit_feedback = Some(format!(
            "{} cancelled: {} not saved",
            op.verb(),
            names.join(", ")
        ));
        self.source_control.commit_feedback_is_error = true;
    }

    /// "Commit Anyway" (or Stash): run the write on the files as they are on
    /// disk, as croft did before it asked.
    pub fn continue_pending_scm_without_saving(&mut self) {
        if let Some(pending) = self.pending_unsaved_scm.take()
            && !self.scm_root_moved(pending.op, &pending.root)
        {
            self.run_scm_write(pending.op);
        }
    }

    pub fn cancel_pending_unsaved_scm(&mut self) {
        self.pending_unsaved_scm = None;
    }

    /// The commit message currently in the input box, trimmed, or an error
    /// surfaced when it is empty (shared by the Commit submenu variants).
    pub(super) fn require_commit_message(&mut self) -> Option<String> {
        let message = self.source_control.message.trim().to_string();
        if message.is_empty() {
            self.source_control.commit_feedback = Some(String::from("Empty commit message"));
            self.source_control.commit_feedback_is_error = true;
            return None;
        }
        Some(message)
    }

    pub(super) fn commit_staged_source_control(&mut self) {
        let Some(message) = self.require_commit_message() else {
            return;
        };
        if self.hold_for_unsaved(ScmWrite::CommitStaged) {
            return;
        }
        let root = self.scm_root();
        let committed = message.clone();
        let committed_in = root.clone();
        self.spawn_commit(
            message,
            move || crate::git::commit_staged(&root, &committed),
            move |app, r| {
                let committed = r.is_ok();
                app.run_scm_op("commit -m", r, "Committed staged", "Commit staged");
                if committed {
                    app.continue_rebase_after_commit(committed_in, None);
                }
            },
        );
    }

    pub(super) fn commit_all_source_control(&mut self) {
        let Some(message) = self.require_commit_message() else {
            return;
        };
        // Before `add -A`, which would mark a conflict resolved with its
        // markers still in it (#989).
        if let Err(err) = crate::git::refuse_unmerged(&self.scm_root()) {
            self.run_scm_op("add -A", Err(err), "Stage all", "Stage all");
            return;
        }

        if self.hold_for_unsaved(ScmWrite::CommitAll) {
            return;
        }
        let root = self.scm_root();
        let committed = message.clone();
        let committed_in = root.clone();
        self.spawn_commit(
            message,
            move || {
                crate::git::stage_all(&root).map_err(|err| format!("stage all failed: {err}"))?;
                crate::git::commit_staged(&root, &committed)
            },
            move |app, r| {
                let committed = r.is_ok();
                app.run_scm_op("commit (all)", r, "Committed all", "Commit all");
                if committed {
                    app.continue_rebase_after_commit(committed_in, None);
                }
            },
        );
    }

    pub(super) fn commit_amend_source_control(&mut self) {
        // Amend keeps the prior message when the box is empty, otherwise
        // rewrites it — matching VS Code's amend.
        if self.hold_for_unsaved(ScmWrite::Amend) {
            return;
        }
        let message = self.source_control.message.trim().to_string();
        let root = self.scm_root();
        let committed = message.clone();
        self.spawn_commit(
            message,
            move || {
                if committed.is_empty() {
                    crate::git::commit_amend_no_edit(&root)
                } else {
                    crate::git::commit_amend(&root, &committed)
                }
            },
            |app, r| app.run_scm_op("commit --amend", r, "Amended commit", "Amend commit"),
        );
    }

    /// Undo Last Commit (#1350): the last commit goes back to Staged and
    /// its message back into an empty box, so a reword or a re-pick of the
    /// files is one step away. A commit already on the upstream is undone
    /// only on a second ask, after a warning that it means a force push.
    pub(super) fn undo_last_commit_source_control(&mut self) {
        let root = self.scm_root();
        let head = crate::git::query(&root).head_oid;
        if head.is_some()
            && crate::git::head_is_on_upstream(&root)
            && self.undo_pushed_commit_armed != head
        {
            self.undo_pushed_commit_armed = head;
            let warning = String::from(
                "The last commit is already pushed: undoing it means a force push later. Undo Last Commit again to undo it anyway",
            );
            self.source_control.commit_feedback = Some(warning.clone());
            self.source_control.commit_feedback_is_error = true;
            self.status = warning;
            return;
        }
        self.undo_pushed_commit_armed = None;
        let outcome = crate::git::undo_last_commit(&root);
        if let Ok(message) = &outcome
            && self.source_control.message.trim().is_empty()
        {
            self.source_control.clear_message();
            self.source_control.insert_str(message.trim());
        }
        let summary = outcome.map(|m| m.lines().next().unwrap_or("").trim().to_string());
        self.run_scm_op(
            "reset --soft HEAD~1",
            summary,
            "Undid last commit",
            "Undo last commit",
        );
    }

    pub(super) fn commit_and_sync_source_control(&mut self) {
        if self.git_net_busy() {
            return;
        }
        let Some(message) = self.require_commit_message() else {
            return;
        };
        if self.hold_for_unsaved(ScmWrite::CommitAndSync) {
            return;
        }
        let root = self.scm_root();
        let committed = message.clone();
        let committed_in = root.clone();
        self.spawn_commit(
            message,
            move || crate::git::commit(&root, &committed),
            move |app, commit| {
                app.log_git("commit", &commit);
                if let Err(err) = commit {
                    app.report_commit_failure(&err);
                    return;
                }
                // Mid-rebase, sync only once the rebase is back on its branch.
                app.continue_rebase_after_commit(
                    committed_in,
                    Some(("Sync", Box::new(App::sync_source_control))),
                );
            },
        );
    }

    pub(super) fn publish_branch_source_control(&mut self) {
        let Some(branch) = self.source_control.status.branch.clone() else {
            self.source_control.commit_feedback =
                Some(String::from("Detached HEAD has no branch to publish"));
            self.source_control.commit_feedback_is_error = true;
            return;
        };
        self.spawn_scm_op("push -u", "Published", "Publish branch", move |root| {
            crate::git::publish_branch(root, &branch)
        });
    }

    /// Open the read-only "Git Output" log in an editor tab (VS Code's Git
    /// output channel). Empty until croft has run an operation this session.
    pub(super) fn show_git_output(&mut self) {
        let body = if self.git_output_log.is_empty() {
            String::from("(no git operations run yet this session)")
        } else {
            self.git_output_log.join("\n\n")
        };
        let label = self.scratch_buffer_path("Git Output");
        if let Err(err) = self.editor.open_text_buffer(&label, &body) {
            self.status = format!("Could not open Git Output: {err}");
            return;
        }
        self.focus_pane(Pane::Editor);
    }

    /// Open the branch picker with an explicit purpose (Checkout by default,
    /// or one of the Branch-submenu verbs).
    pub(super) fn open_branch_picker_for(&mut self, purpose: BranchPurpose) {
        self.branch_purpose = purpose;
        self.open_branch_picker();
    }

    /// Route every "⋯"-menu leaf to its handler. Immediate ops run now;
    /// ops needing a value or a choice open a modal/picker.
    pub fn dispatch_scm_action(&mut self, action: crate::widgets::scm_menu::ScmAction) {
        use crate::widgets::input_prompt::{InputPrompt, InputPurpose};
        use crate::widgets::list_picker::ListPurpose;
        use crate::widgets::scm_menu::ScmAction;
        self.close_scm_menus();
        // Nothing else touches the repository while a push, pull or fetch
        // runs in the background: a commit or branch switch under it fights
        // over `index.lock`, and a pull would land on the switched branch.
        if !matches!(action, ScmAction::ShowGitOutput) && self.repo_git_busy() {
            return;
        }
        match action {
            ScmAction::Pull => self.pull_source_control(),
            ScmAction::Push => self.push_source_control(),
            ScmAction::Clone => self.open_input_prompt(InputPrompt::new(
                InputPurpose::CloneUrl,
                "Clone Repository",
                "Repository URL (https://… or git@…)",
            )),
            ScmAction::CheckoutTo => self.open_branch_picker_for(BranchPurpose::Checkout),
            ScmAction::Fetch => {
                self.spawn_scm_op(
                    "fetch --all --prune",
                    "Fetched",
                    "Fetch",
                    crate::git::fetch_all,
                );
            }
            ScmAction::ShowGitOutput => self.show_git_output(),
            ScmAction::ContinueOperation => self.continue_git_operation(),
            ScmAction::SkipOperation => self.skip_git_operation(),
            ScmAction::AbortOperation => self.abort_git_operation(),
            ScmAction::BisectGood => self.bisect_mark_source_control(true),
            ScmAction::BisectBad => self.bisect_mark_source_control(false),
            ScmAction::Commit => self.commit_source_control(),
            ScmAction::CommitStaged => self.commit_staged_source_control(),
            ScmAction::CommitAll => self.commit_all_source_control(),
            ScmAction::CommitAmend => self.commit_amend_source_control(),
            ScmAction::UndoLastCommit => self.undo_last_commit_source_control(),
            ScmAction::CommitAndPush => self.commit_and_push_source_control(),
            ScmAction::CommitAndSync => self.commit_and_sync_source_control(),
            ScmAction::StageAll => self.stage_all_source_control(),
            ScmAction::UnstageAll => self.unstage_all_source_control(),
            ScmAction::DiscardAll => self.request_discard_all_source_control(),
            ScmAction::Sync => self.sync_source_control(),
            ScmAction::PullRebase => {
                self.spawn_scm_op(
                    "pull --rebase",
                    "Pulled (rebase)",
                    "Pull (rebase)",
                    crate::git::pull_rebase,
                );
            }
            ScmAction::PushTo => self.open_push_to_remote_picker(),
            ScmAction::PushForce => {
                self.spawn_scm_op(
                    "push --force-with-lease",
                    "Force-pushed",
                    "Force push",
                    crate::git::push_force,
                );
            }
            ScmAction::PublishBranch => self.publish_branch_source_control(),
            ScmAction::CreateBranch => self.open_branch_picker_for(BranchPurpose::Checkout),
            ScmAction::CreateBranchFrom => self.open_branch_picker_for(BranchPurpose::CreateFrom),
            ScmAction::RenameBranch => {
                let seed = self
                    .source_control
                    .status
                    .branch
                    .clone()
                    .unwrap_or_default();
                self.open_input_prompt(
                    InputPrompt::new(
                        InputPurpose::RenameBranch,
                        "Rename Branch",
                        "New branch name",
                    )
                    .with_value(seed),
                );
            }
            ScmAction::DeleteBranch => self.open_branch_picker_for(BranchPurpose::Delete),
            ScmAction::Merge => self.open_branch_picker_for(BranchPurpose::Merge),
            ScmAction::Rebase => self.open_branch_picker_for(BranchPurpose::Rebase),
            ScmAction::AddRemote => self.open_input_prompt(InputPrompt::new(
                InputPurpose::AddRemoteName,
                "Add Remote",
                "Remote name (e.g. origin)",
            )),
            ScmAction::RemoveRemote => self.open_remote_picker(ListPurpose::RemoveRemote),
            ScmAction::Stash => self.stash_source_control(),
            ScmAction::StashIncludeUntracked => self.stash_include_untracked_source_control(),
            ScmAction::StashStaged => self.stash_staged_source_control(),
            ScmAction::ApplyStash => self.open_stash_picker(ListPurpose::StashApply),
            ScmAction::PopStashLatest => self.stash_pop_source_control(),
            ScmAction::PopStashPick => self.open_stash_picker(ListPurpose::StashPop),
            ScmAction::DropStash => self.open_stash_picker(ListPurpose::StashDrop),
            ScmAction::ViewStash => self.open_stash_picker(ListPurpose::StashView),
            ScmAction::CreateTag => self.open_input_prompt(InputPrompt::new(
                InputPurpose::CreateTag,
                "Create Tag",
                "Tag name (e.g. v1.0.0)",
            )),
            ScmAction::DeleteTag => self.open_tag_picker(),
            ScmAction::PushTags => self.push_tags_source_control(),
            ScmAction::DeleteRemoteTag => self.open_remote_tag_picker(),
        }
    }

    /// Source Control > Tags > Push Tags (#1582): every local tag to the
    /// remote a new branch would be published to.
    pub(super) fn push_tags_source_control(&mut self) {
        let remote = match crate::git::tag_remote(&self.scm_root()) {
            Ok(remote) => remote,
            Err(err) => {
                self.status = format!("Push tags: {err}");
                return;
            }
        };
        self.spawn_scm_op("push --tags", "Pushed tags", "Push tags", move |root| {
            crate::git::push_tags(root, &remote)
        });
    }

    /// Source Control > Tags > Delete Remote Tag (#1582): list the push
    /// remote's tags off the UI thread, then pick one to delete there.
    pub(super) fn open_remote_tag_picker(&mut self) {
        let root = self.scm_root();
        let remote = match crate::git::tag_remote(&root) {
            Ok(remote) => remote,
            Err(err) => {
                self.status = format!("Delete remote tag: {err}");
                return;
            }
        };
        self.spawn_git_net("ls-remote --tags", move || {
            let tags = crate::git::list_remote_tags(&root, &remote);
            Box::new(move |app: &mut App| app.show_remote_tags(&root, &remote, tags))
        });
    }

    /// Whether Source Control now points at a repository other than
    /// `root`, the one whose remote tags were listed (#1582). The deletion
    /// is then dropped rather than sent to another repository's remote of
    /// the same name, and the status says so.
    pub(super) fn remote_tag_root_moved(&mut self, root: &Path) -> bool {
        if self.scm_root() == root {
            return false;
        }
        self.status =
            String::from("Delete remote tag cancelled: Source Control moved to another repository");
        true
    }

    /// The picker over `remote`'s tags in `root`, once listed (#1582).
    pub(super) fn show_remote_tags(
        &mut self,
        root: &Path,
        remote: &str,
        tags: Result<Vec<String>, String>,
    ) {
        use crate::widgets::list_picker::{ListPicker, ListPurpose, ListRow};
        if self.remote_tag_root_moved(root) {
            return;
        }
        let tags = match tags {
            Ok(tags) => tags,
            Err(err) => {
                self.status = format!("Remote tags: {}", crate::git::result_line(&err));
                return;
            }
        };
        self.status.clear();
        self.remote_tag_root = Some(root.to_path_buf());
        let rows = tags
            .into_iter()
            .map(|tag| ListRow {
                id: format!("{remote}\t{tag}"),
                label: tag,
            })
            .collect();
        self.open_list_picker(
            ListPicker::new(
                ListPurpose::DeleteRemoteTag,
                format!("Delete Remote Tag from {remote}"),
                rows,
            ),
            &format!("No tags on {remote}"),
        );
    }

    pub(super) fn open_stash_picker(&mut self, purpose: crate::widgets::list_picker::ListPurpose) {
        use crate::widgets::list_picker::{ListPicker, ListRow};
        let rows: Vec<ListRow> = match crate::git::list_stashes(&self.scm_root()) {
            Ok(stashes) => stashes
                .into_iter()
                .map(|s| ListRow {
                    id: s.index.to_string(),
                    label: s.label(),
                })
                .collect(),
            Err(err) => {
                self.status = format!("Stashes: {err}");
                return;
            }
        };
        let title = match purpose {
            crate::widgets::list_picker::ListPurpose::StashApply => "Apply Stash",
            crate::widgets::list_picker::ListPurpose::StashDrop => "Drop Stash",
            crate::widgets::list_picker::ListPurpose::StashView => "View Stash",
            _ => "Pop Stash",
        };
        self.open_list_picker(
            ListPicker::new(purpose, title, rows),
            "No stashes to choose",
        );
    }

    pub(super) fn open_tag_picker(&mut self) {
        use crate::widgets::list_picker::{ListPicker, ListPurpose, ListRow};
        let rows: Vec<ListRow> = match crate::git::list_tags(&self.scm_root()) {
            Ok(tags) => tags
                .into_iter()
                .map(|t| ListRow {
                    id: t.clone(),
                    label: t,
                })
                .collect(),
            Err(err) => {
                self.status = format!("Tags: {err}");
                return;
            }
        };
        self.open_list_picker(
            ListPicker::new(ListPurpose::DeleteTag, "Delete Tag", rows),
            "No tags to delete",
        );
    }

    pub(super) fn open_remote_picker(&mut self, purpose: crate::widgets::list_picker::ListPurpose) {
        use crate::widgets::list_picker::{ListPicker, ListRow};
        let rows: Vec<ListRow> = match crate::git::list_remotes(&self.scm_root()) {
            Ok(remotes) => remotes
                .into_iter()
                .map(|r| ListRow {
                    id: r.name.clone(),
                    label: format!("{}  {}", r.name, r.url),
                })
                .collect(),
            Err(err) => {
                self.status = format!("Remotes: {err}");
                return;
            }
        };
        self.open_list_picker(
            ListPicker::new(purpose, "Remove Remote", rows),
            "No remotes configured",
        );
    }

    pub(super) fn open_push_to_remote_picker(&mut self) {
        use crate::widgets::list_picker::{ListPicker, ListPurpose, ListRow};
        let rows: Vec<ListRow> = match crate::git::list_remotes(&self.scm_root()) {
            Ok(remotes) => remotes
                .into_iter()
                .map(|r| ListRow {
                    id: r.name.clone(),
                    label: format!("{}  {}", r.name, r.url),
                })
                .collect(),
            Err(err) => {
                self.status = format!("Remotes: {err}");
                return;
            }
        };
        self.open_list_picker(
            ListPicker::new(ListPurpose::PushToRemote, "Push to Remote", rows),
            "No remotes configured",
        );
    }

    /// Resolve the branch-picker selection per its open purpose.
    pub(super) fn apply_branch_picker_selection(&mut self) {
        if self.repo_git_busy() {
            return;
        }
        // These two wait for a running clone too. Keep the picked branch.
        if matches!(
            self.branch_purpose,
            BranchPurpose::Merge | BranchPurpose::Rebase
        ) && self.git_net_busy()
        {
            return;
        }
        let Some(picker) = self.branch_picker.as_ref() else {
            return;
        };
        match self.branch_purpose {
            BranchPurpose::Checkout => {
                if let Some(action) = picker.selected_action() {
                    self.apply_branch_action(action);
                } else {
                    self.close_branch_picker();
                }
            }
            BranchPurpose::CreateFrom => {
                let Some(base) = picker.selected_existing_ref() else {
                    return;
                };
                self.close_branch_picker();
                self.open_input_prompt(crate::widgets::input_prompt::InputPrompt::new(
                    crate::widgets::input_prompt::InputPurpose::CreateBranchFrom { base },
                    "Create Branch from",
                    "New branch name",
                ));
            }
            BranchPurpose::Delete => {
                let Some(name) = picker.selected_existing_branch() else {
                    return;
                };
                self.close_branch_picker();
                let root = self.scm_root();
                let r = crate::git::delete_branch(&root, &name);
                if let Err(ref err) = r
                    && crate::git::is_unmerged_branch_error(err)
                    && let Some(tip) = crate::git::local_branch_tip(&root, &name)
                {
                    self.log_git("branch -d", &r);
                    self.open_input_prompt(crate::widgets::input_prompt::InputPrompt::confirm(
                        crate::widgets::input_prompt::InputPurpose::ForceDeleteBranch {
                            root,
                            tip,
                            name: name.clone(),
                        },
                        format!("Branch '{name}' is not fully merged. Delete anyway?"),
                        "Enter or Y to force delete · Esc or N to keep",
                    ));
                    self.status = format!(
                        "Branch '{name}' is not fully merged — press Enter/Y to force delete or Esc to keep"
                    );
                    return;
                }
                self.run_scm_op("branch -d", r, "Deleted branch", "Delete branch");
            }
            BranchPurpose::Merge => {
                let Some(branch_ref) = picker.selected_existing_ref() else {
                    return;
                };
                self.close_branch_picker();
                self.spawn_scm_op("merge", "Merged", "Merge", move |root| {
                    crate::git::merge_branch(root, &branch_ref)
                });
            }
            BranchPurpose::Rebase => {
                let Some(branch_ref) = picker.selected_existing_ref() else {
                    return;
                };
                self.close_branch_picker();
                self.spawn_scm_op("rebase", "Rebased", "Rebase", move |root| {
                    crate::git::rebase_branch(root, &branch_ref)
                });
            }
        }
    }

    /// Open the staged-changes diff (`git diff --staged`) in a read-only
    /// editor tab. Mirrors VS Code's "View Staged Changes" — users hit
    /// the dropdown, click View Staged Changes, and the editor tab pops up
    /// with every `+`/`-` line of the staged hunks highlighted.
    pub fn view_staged_diff_source_control(&mut self) {
        let raw = match crate::git::diff_staged(&self.scm_root()) {
            Ok(r) => r,
            Err(err) => {
                let why = self.git_error_line("diff --staged", &err);
                self.source_control.commit_feedback = Some(format!("diff failed: {why}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("View Staged Changes failed: {why}");
                return;
            }
        };
        let label = std::path::PathBuf::from("git diff --staged");
        if let Err(err) = self.editor.open_git_diff_side_by_side(&label, &raw) {
            self.source_control.commit_feedback = Some(format!("open failed: {err}"));
            self.source_control.commit_feedback_is_error = true;
            self.status = format!("Could not open staged diff: {err}");
            return;
        }
        self.tag_open_diff(crate::widgets::diff::DiffSource::GitCommand {
            root: self.scm_root(),
            kind: crate::widgets::diff::GitDiffKind::Staged,
        });
        self.source_control.commit_feedback = None;
        self.status = String::from("Showing git diff --staged");
        self.focus_pane(Pane::Editor);
    }

    /// Open `git diff <default-branch>` in a read-only editor tab. The
    /// default branch is resolved via `git::default_branch` (origin/HEAD
    /// first, then common local names). If resolution fails the error
    /// surfaces in the commit-feedback line so the user can fix the
    /// upstream-HEAD config instead of getting a silent no-op.
    pub fn view_default_branch_diff_source_control(&mut self) {
        let branch = match crate::git::default_branch(&self.scm_root()) {
            Ok(b) => b,
            Err(err) => {
                self.source_control.commit_feedback = Some(err.clone());
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("Default branch: {err}");
                return;
            }
        };
        let raw = match crate::git::diff_against_branch(&self.scm_root(), &branch) {
            Ok(r) => r,
            Err(err) => {
                let why = self.git_error_line(&format!("diff {branch}"), &err);
                self.source_control.commit_feedback = Some(format!("diff failed: {why}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("View Changes vs {branch} failed: {why}");
                return;
            }
        };
        // Name the base the diff starts from (#1444): the merge base, or
        // the branch tip when the two share no history.
        let (title, said) = match crate::git::merge_base(&self.scm_root(), &branch) {
            Some(base) => (
                format!(
                    "git diff {} (merge base with {branch})",
                    &base[..base.len().min(7)]
                ),
                format!("Showing changes since this branch left {branch}"),
            ),
            None => (
                format!("git diff {branch}"),
                format!("Showing git diff {branch}: no history in common, so against its tip"),
            ),
        };
        let label = std::path::PathBuf::from(title);
        if let Err(err) = self.editor.open_git_diff_side_by_side(&label, &raw) {
            self.source_control.commit_feedback = Some(format!("open failed: {err}"));
            self.source_control.commit_feedback_is_error = true;
            self.status = format!("Could not open diff vs {branch}: {err}");
            return;
        }
        self.tag_open_diff(crate::widgets::diff::DiffSource::GitCommand {
            root: self.scm_root(),
            kind: crate::widgets::diff::GitDiffKind::AgainstBranch(branch.clone()),
        });
        self.default_branch_label = Some(branch.clone());
        self.source_control.commit_feedback = None;
        self.status = said;
        self.focus_pane(Pane::Editor);
    }

    /// Open `git diff HEAD~1` (working tree versus the commit before HEAD)
    /// in a read-only editor tab. Mirrors "View Changes vs <default>" but
    /// anchored on the previous commit, so the user can review everything
    /// that changed since the last commit. A single-commit repo has no
    /// `HEAD~1`; that error surfaces in the commit-feedback line rather
    /// than as a silent no-op.
    pub fn view_previous_commit_diff_source_control(&mut self) {
        let raw = match crate::git::diff_previous_commit(&self.scm_root()) {
            Ok(r) => r,
            Err(err) => {
                let why = self.git_error_line("diff HEAD~1", &err);
                self.source_control.commit_feedback = Some(format!("diff failed: {why}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("View Changes vs previous failed: {why}");
                return;
            }
        };
        let label = std::path::PathBuf::from("git diff HEAD~1");
        if let Err(err) = self.editor.open_git_diff_side_by_side(&label, &raw) {
            self.source_control.commit_feedback = Some(format!("open failed: {err}"));
            self.source_control.commit_feedback_is_error = true;
            self.status = format!("Could not open diff vs previous: {err}");
            return;
        }
        self.tag_open_diff(crate::widgets::diff::DiffSource::GitCommand {
            root: self.scm_root(),
            kind: crate::widgets::diff::GitDiffKind::PreviousCommit,
        });
        self.source_control.commit_feedback = None;
        self.status = String::from("Showing git diff HEAD~1");
        self.focus_pane(Pane::Editor);
    }

    pub fn commit_and_push_source_control(&mut self) {
        // Checked before committing: a commit whose push is then refused
        // would leave the user thinking it had been pushed.
        if self.git_net_busy() {
            return;
        }
        let message = self.source_control.message.trim().to_string();
        if message.is_empty() {
            self.source_control.commit_feedback = Some(String::from("Empty commit message"));
            self.source_control.commit_feedback_is_error = true;
            return;
        }
        if self.hold_for_unsaved(ScmWrite::CommitAndPush) {
            return;
        }
        let root = self.scm_root();
        let committed = message.clone();
        let committed_in = root.clone();
        self.spawn_commit(
            message,
            move || crate::git::commit(&root, &committed),
            move |app, r| {
                app.log_git("commit", &r);
                let commit_summary = match r {
                    Ok(s) => crate::git::headline(&s).to_string(),
                    Err(err) => {
                        app.report_commit_failure(&err);
                        return;
                    }
                };
                // Mid-rebase, push only once the rebase is back on its
                // branch, never from the detached HEAD it works on.
                let push = move |app: &mut App| {
                    let root = app.scm_root();
                    app.spawn_git_net("push", move || {
                        let r = crate::git::push_or_publish(&root);
                        Box::new(move |app: &mut App| app.finish_commit_and_push(commit_summary, r))
                    });
                    app.active_git_bypass_debounce();
                    app.refresh_git_status_debounced();
                    app.refresh_source_control();
                };
                app.continue_rebase_after_commit(committed_in, Some(("Push", Box::new(push))));
            },
        );
    }

    /// Report Commit & Push on one line (#858): the commit's headline and
    /// the push's ref update, or why the push failed; the Git Output log
    /// keeps git push's whole text.
    pub(super) fn finish_commit_and_push(
        &mut self,
        commit_summary: String,
        push: Result<String, String>,
    ) {
        self.log_git("push", &push);
        let push = push
            .map(|out| crate::git::summary_line(&out))
            .map_err(|err| crate::git::error_line(&err));
        match push {
            Ok(push_summary) => {
                let combined = if push_summary.is_empty() {
                    commit_summary
                } else {
                    format!("{commit_summary} | pushed: {push_summary}")
                };
                self.source_control.commit_feedback = Some(combined.clone());
                self.source_control.commit_feedback_is_error = false;
                self.status = format!("Committed & pushed: {combined}");
            }
            Err(err) => {
                self.source_control.commit_feedback =
                    Some(format!("commit ok; push failed: {err}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("Commit ok; push failed: {err}");
            }
        }
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
        self.refresh_source_control();
    }

    pub fn stage_source_control_entry(&mut self, entry_idx: usize) {
        let root = self.scm_root();
        self.stage_source_control_entry_in(&root, entry_idx);
    }

    /// [`Self::stage_source_control_entry`] in the repository at `root`.
    pub(super) fn stage_source_control_entry_in(&mut self, root: &Path, entry_idx: usize) {
        if self.repo_git_busy() {
            return;
        }
        let Some(entry) = self.source_control.entries.get(entry_idx).cloned() else {
            return;
        };
        match crate::git::stage_path(root, &entry.path) {
            Ok(()) => {
                self.status = format!("Staged {}", entry.path);
                self.active_git_bypass_debounce();
                self.refresh_git_status_debounced();
                self.refresh_source_control();
            }
            Err(err) => {
                let why = self.git_error_line("add", &err);
                self.status = format!("Stage failed: {why}");
                self.source_control.commit_feedback = Some(why);
                self.source_control.commit_feedback_is_error = true;
            }
        }
    }

    /// The workspace-relative path + single-hunk patch for the hunk at `row`
    /// in the active diff (or the hunk under the caret in an editor tab,
    /// where `row` is ignored). Sets a status message and returns `None` when
    /// the active tab isn't a working-tree diff or no hunk sits there.
    pub(super) fn diff_hunk_patch_at_row(&mut self, row: usize) -> Option<(String, String)> {
        let built = match self.editor.diff.as_ref() {
            None => self.editor_hunk_patch_at_caret().map_err(str::to_string),
            Some(diff)
                if diff.swapped
                    && !matches!(diff.source, crate::widgets::diff::DiffSource::TwoFiles) =>
            {
                Err("Swap the diff sides back before applying hunk actions".to_string())
            }
            Some(diff) if !diff.left_is_git_head => {
                Err("Hunk actions need a working-tree diff from Source Control".to_string())
            }
            Some(diff) if diff.right_is_unsaved => {
                Err("Save the file first: hunk actions apply to the file on disk".to_string())
            }
            // The patch is built from the decoded text, which would put UTF-8
            // bytes into a blob stored in another encoding (#1242).
            Some(diff) if diff.text_encoding != encoding_rs::UTF_8 => Err(format!(
                "Hunk actions work on UTF-8 files only; this diff is {}: stage the whole file",
                diff.text_encoding.name()
            )),
            Some(diff) => match self.repo_relative_path(&diff.right_path) {
                None => Err("File is outside the repository".to_string()),
                Some(rel) => match diff.hunk_range_at(row) {
                    None => Err("No change hunk at the cursor".to_string()),
                    Some(range) => {
                        let patch = diff.hunk_patch(&rel, range);
                        Ok((rel, patch))
                    }
                },
            },
        };
        match built {
            Ok(pair) => Some(pair),
            Err(msg) => {
                self.status = msg.to_string();
                None
            }
        }
    }

    /// The workspace-relative path + single-hunk patch for the hunk under
    /// the diff caret (or the editor tab's change bar).
    pub(super) fn diff_hunk_patch_at_caret(&mut self) -> Option<(String, String)> {
        let row = self.editor.diff.as_ref().map_or(0, |d| d.action_row());
        self.diff_hunk_patch_at_row(row)
    }

    /// Stage / Unstage / Revert Hunk from an editor tab (#1352): the hunk
    /// whose change bar the caret is on, as a patch of the file on disk
    /// against HEAD, the same pair the gutter's bars come from. Refused
    /// with unsaved edits, since the patch is applied to the saved file.
    pub(super) fn editor_hunk_patch_at_caret(&mut self) -> Result<(String, String), &'static str> {
        let ctx = self.editor_hunk_context_at_caret(false)?;
        Ok((ctx.rel.clone(), ctx.diff.hunk_patch(&ctx.rel, ctx.range)))
    }

    /// `path` relative to the repository top level, where `git apply` runs
    /// (#139's convention). Relative to the WORKSPACE, a workspace opened on
    /// `repo/sub` sent `x` for `sub/x`, and every hunk action failed or hit
    /// a same-named file at the top level.
    pub(super) fn repo_relative_path(&self, path: &Path) -> Option<String> {
        relative_to_repo(path, &self.scm_root())
    }

    /// Stage only the hunk under the diff caret, or the selected lines (VS
    /// Code's Stage Selected Ranges), into whatever the index already holds:
    /// on a hunk staged in part it stages the rest (#1090).
    pub fn stage_hunk_at_caret(&mut self) {
        self.apply_index_hunk_action(crate::git::HunkAction::Stage);
    }

    /// Take only the hunk under the diff caret, or the selected lines, out of
    /// the index again, whatever part of them is staged (#1090).
    pub fn unstage_hunk_at_caret(&mut self) {
        self.apply_index_hunk_action(crate::git::HunkAction::Unstage);
    }

    /// Shared body of [`Self::stage_hunk_at_caret`] and
    /// [`Self::unstage_hunk_at_caret`]: the rows to act on, read off the open
    /// Source Control diff (checked against the file and HEAD as they are
    /// now) or the editor tab's change bars, applied to the live index by
    /// [`crate::git::apply_hunk_to_index`] (#1090).
    fn apply_index_hunk_action(&mut self, action: crate::git::HunkAction) {
        use crate::git::{HunkAction, IndexEdit};
        let target = match self.editor.diff.as_ref() {
            None => self
                .editor_hunk_context_at_caret(action == HunkAction::Stage)
                .map_err(str::to_string)
                .map(|mut ctx| HunkTarget {
                    head: crate::git::FileLines::parse(&ctx.head_text),
                    work: crate::git::FileLines::parse(&ctx.work_text),
                    rows: std::mem::take(&mut ctx.diff.rows),
                    picked: ctx.range,
                    expected_index: ctx.expected_index,
                    selected: false,
                    rel: ctx.rel,
                }),
            Some(diff) => self.diff_tab_hunk_target(diff),
        };
        let target = match target {
            Ok(target) => target,
            Err(msg) => {
                if msg == crate::git::REFUSE_STALE {
                    self.redraw_open_head_diff();
                }
                self.status = msg;
                return;
            }
        };
        let rel = target.rel.as_str();
        let what = if target.selected {
            "selected lines"
        } else {
            "hunk"
        };
        let req = crate::git::HunkRequest {
            rel,
            head: &target.head,
            work: &target.work,
            rows: &target.rows,
            picked: target.picked,
            whole_hunks: !target.selected,
            action,
        };
        let applied = match target.expected_index {
            Some(id) => crate::git::apply_hunk_at_snapshot(&self.scm_root(), &req, Some(id)),
            None => crate::git::apply_hunk_to_index(&self.scm_root(), &req),
        };
        match applied {
            Ok(IndexEdit::Patch(_)) => {
                self.status = match action {
                    HunkAction::Stage => format!("Staged {what} in {rel}"),
                    HunkAction::Unstage => format!("Unstaged {what} in {rel}"),
                };
                self.refresh_after_hunk_op();
            }
            Ok(IndexEdit::Unchanged) => {
                self.status = match (action, target.selected) {
                    (HunkAction::Stage, true) => {
                        format!("Selected lines in {rel} are already staged")
                    }
                    (HunkAction::Stage, false) => format!("Hunk in {rel} is already staged"),
                    (HunkAction::Unstage, true) => {
                        format!("Selected lines in {rel} have no staged changes")
                    }
                    (HunkAction::Unstage, false) => format!("Hunk in {rel} has no staged changes"),
                };
            }
            Err(err) => {
                let flat = format_git_patch_error(&err);
                self.status = match action {
                    HunkAction::Stage => format!("Stage {what} failed: {flat}"),
                    HunkAction::Unstage => format!("Unstage {what} failed: {flat}"),
                };
                if err == crate::git::REFUSE_STALE {
                    self.redraw_open_head_diff();
                } else if err == crate::git::REFUSE_INDEX {
                    self.editor.git_index_for = None;
                }
            }
        }
    }

    /// What a hunk action in the open diff `diff` works on: the reader's
    /// selection when it spans a changed row (VS Code's Stage Selected
    /// Ranges), else the hunk under the caret, with HEAD's and the file's
    /// texts read again, which the view must still show (#1090).
    fn diff_tab_hunk_target(
        &self,
        diff: &crate::widgets::diff::DiffData,
    ) -> Result<HunkTarget, String> {
        if diff.swapped && !matches!(diff.source, crate::widgets::diff::DiffSource::TwoFiles) {
            return Err("Swap the diff sides back before applying hunk actions".into());
        }
        if !diff.left_is_git_head {
            return Err("Hunk actions need a working-tree diff from Source Control".into());
        }
        if diff.right_is_unsaved {
            return Err("Save the file first: hunk actions apply to the file on disk".into());
        }
        // The patch is built from the decoded text, which would put UTF-8
        // bytes into a blob stored in another encoding (#1242).
        if diff.text_encoding != encoding_rs::UTF_8 {
            return Err(format!(
                "Hunk actions work on UTF-8 files only; this diff is {}: stage the whole file",
                diff.text_encoding.name()
            ));
        }
        let rel = self
            .repo_relative_path(&diff.right_path)
            .ok_or_else(|| String::from("File is outside the repository"))?;
        let sel = if let Some(s) = diff.selection.filter(|s| s.has_area()) {
            let (start, end) = s.normalized();
            diff.raw_selection(start.0, end.0)?
        } else {
            None
        };
        let picked = sel
            .or_else(|| diff.hunk_range_at(diff.action_row()))
            .ok_or_else(|| String::from("No change hunk at the cursor"))?;
        let (head, work) = current_view_texts(&self.scm_root(), &rel, diff)?;
        Ok(HunkTarget {
            rel,
            head,
            work,
            rows: diff.rows.clone(),
            picked,
            selected: sel.is_some(),
            expected_index: None,
        })
    }

    /// Rebuild the open Source Control diff from the file and HEAD as they
    /// are now, so a hunk action refused on a stale view leaves the current
    /// one to pick from (#1090). Forced by the root the view is tagged with,
    /// as a revert does, since a same-length write can keep its stamp.
    fn redraw_open_head_diff(&mut self) {
        let force_root = self
            .editor
            .diff
            .as_ref()
            .and_then(|d| match &d.source {
                crate::widgets::diff::DiffSource::HeadVsWorking { root, .. } => Some(root.clone()),
                _ => None,
            })
            .unwrap_or_else(|| self.scm_root());
        self.refresh_open_diff_views(
            true,
            std::slice::from_ref(&force_root),
            &std::collections::BTreeSet::new(),
        );
    }

    /// Context for an editor-tab hunk action.
    fn editor_hunk_context_at_caret(
        &mut self,
        staging: bool,
    ) -> Result<EditorHunkContext, &'static str> {
        let Some(path) = self.editor.path.clone() else {
            return Err("Hunk actions need a file in a git repository");
        };
        if self.editor.dirty {
            return Err("Save the file first: hunk actions apply to the file on disk");
        }
        let row = self.editor.cursor_row;
        self.editor.prepare_git_change()?;
        let Some(mark) = self.editor.current_git_mark_at(row) else {
            return Err("No change at the cursor");
        };
        let rel = self
            .repo_relative_path(&path)
            .ok_or("File is outside the repository")?;
        // Unstaged deletion bars are positioned against the index. Earlier
        // staged deletions shift HEAD row numbers, so locate and stage the
        // selected run against the same snapshot that produced the bar.
        let unstaged_deletion = matches!(
            mark,
            crate::widgets::editor::GitMark::Deleted { staged: false }
        );
        let read_index = || {
            crate::git::read_bytes_at_index(&self.scm_root(), &rel)
                .ok()
                .flatten()
                .and_then(|b| String::from_utf8(b).ok())
        };
        let expected_index = if staging && unstaged_deletion {
            let cached = self.editor.git_index_fingerprint.filter(|_| {
                self.editor.git_index_for.as_deref() == Some(path.as_path())
                    && self.editor.git_index_lines.is_some()
            });
            let Some(id) = cached else {
                self.editor.git_index_for = None;
                return Err(crate::git::REFUSE_INDEX);
            };
            Some(id)
        } else {
            None
        };
        let head = if let Some(id) = expected_index {
            let Some(index) =
                read_index().filter(|text| crate::git::index_fingerprint(text.as_bytes()) == id)
            else {
                self.editor.git_index_for = None;
                return Err(crate::git::REFUSE_INDEX);
            };
            index
        } else {
            crate::git::read_file_at_head(&self.scm_root(), &rel)
                .map_err(|_| "This file has no version in HEAD")?
        };
        let disk = std::fs::read_to_string(&path).map_err(|_| "Could not read the file")?;
        let data = crate::widgets::diff::DiffData::build_with_byte_check(
            PathBuf::from(&rel),
            path,
            head.lines().map(str::to_string).collect(),
            disk.lines().map(str::to_string).collect(),
            Some(&head),
            Some(&disk),
        );
        // The diff row showing this line; a deletion bar sits on the line
        // after the removed run, so its hunk is the row just above.
        use crate::diff::DiffRow;
        let i = data
            .rows
            .iter()
            .position(|r| match *r {
                DiffRow::Equal { right, .. }
                | DiffRow::Added { right }
                | DiffRow::Replaced { right, .. } => right == row,
                DiffRow::Removed { .. } => false,
            })
            .ok_or("No change at the cursor")?;
        let del = matches!(mark, crate::widgets::editor::GitMark::Deleted { .. });
        let mut at = if del { i.saturating_sub(1) } else { i };
        // The marks are index-relative now: a bar at the caret can come
        // from the staged pass, or from a deletion the INDEX made while
        // HEAD and the disk still agree on the line. A patch of HEAD
        // against the disk cannot express those, and hunk_range_at would
        // quietly pick the NEXT change — staging or reverting a hunk the
        // caret is not on. Refuse instead.
        let actionable = if del {
            // The bar sits on the line after the removed run, so the run
            // is the row just above. Only a pure Removed run counts: a
            // Replaced row there is a modification, not the caret's
            // deletion, and acting on it would eat an edit the caret is
            // not on.
            if matches!(data.rows[at], DiffRow::Removed { .. }) {
                true
            } else if i + 1 < data.rows.len()
                && data.rows[i + 1..]
                    .iter()
                    .all(|r| matches!(r, DiffRow::Removed { .. }))
            {
                // A deletion run at end of file: no line sits after it, so
                // the bar (and the caret) lands on the file's last line and
                // the run is just below the caret's row — accept when
                // everything below the caret is that pure-Removed run, of
                // any length, and anchor on the run itself so the hunk
                // picked is the one under the bar, not an edit or
                // replacement sitting in or above it.
                at = i + 1;
                true
            } else {
                false
            }
        } else {
            !matches!(data.rows[at], DiffRow::Equal { .. })
        };
        if !actionable {
            return Err(
                "No change against HEAD at the cursor: that bar marks a staged change or a neighbouring hunk",
            );
        }
        if !staging && unstaged_deletion {
            // A staged substitution can make two different deletions land at
            // the same bar. Only apply a HEAD patch that also describes the
            // index-relative hunk shown by the gutter, including its anchor.
            let refusal = "The deletion against HEAD no longer matches the gutter";
            let index = read_index().ok_or(refusal)?;
            if index != head {
                let expected = data.hunk_range_at(at).ok_or(refusal)?;
                let shown = crate::widgets::diff::DiffData::build_with_byte_check(
                    PathBuf::from(&rel),
                    PathBuf::from(&rel),
                    index.lines().map(str::to_owned).collect(),
                    disk.lines().map(str::to_owned).collect(),
                    Some(&index),
                    Some(&disk),
                );
                if !matches!(shown.rows.get(at), Some(DiffRow::Removed { .. }))
                    || shown.hunk_range_at(at).is_none_or(|r| {
                        shown.hunk_patch(&rel, r) != data.hunk_patch(&rel, expected)
                    })
                {
                    return Err(refusal);
                }
            }
        }
        let range = data.hunk_range_at(at).ok_or("No change at the cursor")?;
        Ok(EditorHunkContext {
            expected_index,
            rel,
            head_text: head,
            work_text: disk,
            diff: Box::new(data),
            range,
        })
    }

    /// Revert the hunk at `row` in the active diff immediately: the left
    /// side's content replaces the right side's hunk on disk. The seam's `→`
    /// revert-block button uses the hunk its cell was painted on, even when
    /// the caret is elsewhere.
    pub fn revert_hunk_at_row(&mut self, row: usize) {
        if self.editor.diff.as_ref().is_some_and(|d| {
            d.swapped && !matches!(d.source, crate::widgets::diff::DiffSource::TwoFiles)
        }) {
            self.status = String::from("Swap the diff sides back before applying hunk actions");
            return;
        }
        if self.editor.diff.as_ref().is_some_and(|d| {
            matches!(
                d.source,
                crate::widgets::diff::DiffSource::WorkingCompare { .. }
            )
        }) {
            self.revert_working_compare_hunk_at_row(row);
            return;
        }
        if let Some((rel_path, patch)) = self.diff_hunk_patch_at_row(row) {
            self.apply_revert_hunk(rel_path, patch);
        }
    }

    /// Revert the hunk under the caret immediately (the diff caret, or the
    /// change bar in an editor tab).
    pub fn revert_hunk_at_caret(&mut self) {
        if self.editor.diff.as_ref().is_some_and(|d| {
            d.swapped && !matches!(d.source, crate::widgets::diff::DiffSource::TwoFiles)
        }) {
            self.status = String::from("Swap the diff sides back before applying hunk actions");
            return;
        }
        if self.editor.diff.as_ref().is_some_and(|d| {
            matches!(
                d.source,
                crate::widgets::diff::DiffSource::WorkingCompare { .. }
            )
        }) {
            let row = self.editor.diff.as_ref().map_or(0, |d| d.action_row());
            self.revert_working_compare_hunk_at_row(row);
            return;
        }
        if let Some((rel_path, patch)) = self.diff_hunk_patch_at_caret() {
            self.apply_revert_hunk(rel_path, patch);
        }
    }

    /// 把 `WorkingCompare` 视图中 `row` 的左侧 hunk 写回右侧 working 文件。
    /// 与 [`Self::overwrite_two_file_hunk_at`] 同样的字节级校验：磁盘右侧
    /// 必须仍是视图显示的内容，否则拒绝覆盖；目标文件缺失时递归建目录并
    /// 创建 0 字节文件后再应用反向 patch。
    pub(super) fn revert_working_compare_hunk_at_row(&mut self, row: usize) {
        use crate::widgets::diff::DiffSource;
        let Some(diff) = self.editor.diff.as_ref() else {
            return;
        };
        if !matches!(diff.source, DiffSource::WorkingCompare { .. }) {
            return;
        }
        if diff.swapped {
            self.status = String::from("Swap the diff sides back before applying hunk actions");
            return;
        }
        if diff.right_is_unsaved {
            self.status =
                String::from("Save the file first: hunk actions apply to the file on disk");
            return;
        }
        if diff.text_encoding != encoding_rs::UTF_8 {
            self.status = format!(
                "Hunk actions work on UTF-8 files only; this diff is {}",
                diff.text_encoding.name()
            );
            return;
        }
        let right_path = diff.right_path.clone();
        if right_path.as_os_str().is_empty() || right_path == std::path::Path::new("/dev/null") {
            self.status = String::from("Compare with working tree has no working file");
            return;
        }
        let Some(range) = diff.hunk_range_at(row) else {
            self.status = String::from("No change hunk at the cursor");
            return;
        };
        // Never follow a symlink (or a parent symlink escaping the working
        // root) when reading or creating the target for a hunk write-back.
        let guard_root =
            super::diff_merge::working_compare_guard_root(&self.roots, diff, &right_path);
        if let Err(err) = super::diff_merge::verify_working_target(&guard_root, &right_path) {
            self.status = format!("Revert hunk failed: {err}");
            return;
        }
        let before = match std::fs::read(&right_path) {
            Ok(bytes) => Some(bytes),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                self.status = format!("Revert hunk failed: {}: {err}", right_path.display());
                return;
            }
        };
        let disk_text = match &before {
            Some(bytes) => match crate::widgets::editor::decode_blob(bytes, encoding_rs::UTF_8) {
                Some(text) => text,
                None => {
                    self.status = String::from("The working file is not UTF-8");
                    return;
                }
            },
            None => String::new(),
        };
        let same_side = disk_text
            .lines()
            .eq(diff.right_lines.iter().map(String::as_str))
            && disk_text
                .split('\n')
                .take(diff.right_lines.len())
                .map(|l| l.ends_with('\r'))
                .eq(diff.right_crlf.iter().copied())
            && (!disk_text.is_empty() && !disk_text.ends_with('\n')) == diff.right_no_final_nl;
        if !same_side {
            self.status =
                String::from("The file changed on disk; reopen the diff before overwriting a hunk");
            return;
        }
        let Some(name) = right_path.file_name().and_then(|n| n.to_str()) else {
            self.status = String::from("The target file name is not UTF-8");
            return;
        };
        let parent = right_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        if before.is_none()
            && let Err(err) = super::diff_merge::create_empty_working_file(&guard_root, &right_path)
        {
            self.status = format!("Revert hunk failed: {err}");
            return;
        }
        let patch = diff.hunk_patch(name, range);
        let before_bytes = before.unwrap_or_default();
        match crate::git::apply_patch(parent, &patch, false, true) {
            Ok(_) => {
                // Re-verify after the write to make sure a swapped-in symlink
                // or a parent directory escaping the root did not take hold.
                if let Err(err) = super::diff_merge::verify_working_target(&guard_root, &right_path)
                {
                    self.status = format!("Revert hunk failed: {err}");
                    return;
                }
                let label = right_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| right_path.display().to_string());
                if let Ok(after) = std::fs::read(&right_path) {
                    self.push_diff_edit(
                        right_path.clone(),
                        before_bytes,
                        after,
                        format!("revert hunk in {label}"),
                    );
                }
                self.status = format!("Reverted hunk in {label}");
                self.refresh_open_diff_views(
                    false,
                    &[],
                    &std::collections::BTreeSet::from([right_path.clone()]),
                );
            }
            Err(err) => self.status = format!("Revert hunk failed: {err}"),
        }
    }

    /// Diff view `Alt+Right`: copy the hunk under the caret from the left
    /// side onto the right side. A Source Control working-tree diff runs the
    /// ordinary revert (`R`); a two-file diff rewrites the right file's hunk
    /// with the left side's text.
    pub fn overwrite_hunk_left_to_right(&mut self) {
        if self.editor.diff.as_ref().is_some_and(|d| {
            d.swapped && !matches!(d.source, crate::widgets::diff::DiffSource::TwoFiles)
        }) {
            self.status = String::from("Swap the diff sides back before applying hunk actions");
            return;
        }
        let row = self.editor.diff.as_ref().map_or(0, |d| d.action_row());
        match self.editor.diff.as_ref() {
            None => {}
            Some(d) if d.left_is_real_file => self.overwrite_two_file_hunk_at(true, row),
            Some(d)
                if matches!(
                    d.source,
                    crate::widgets::diff::DiffSource::WorkingCompare { .. }
                ) =>
            {
                self.revert_working_compare_hunk_at_row(row);
            }
            Some(_) => self.revert_hunk_at_caret(),
        }
    }

    /// Diff view `Alt+Left`: copy the hunk under the caret from the right
    /// side onto the left side. Only a two-file diff has a real left file to
    /// rewrite.
    pub fn overwrite_hunk_right_to_left(&mut self) {
        let row = self.editor.diff.as_ref().map_or(0, |d| d.action_row());
        self.overwrite_hunk_right_to_left_at_row(row);
    }

    /// Click on the seam's `←` button in a two-file diff: copy the hunk at
    /// `row` from the right side onto the left file (right over left). Only
    /// a two-file diff has a real writable left file to rewrite.
    pub fn overwrite_hunk_right_to_left_at_row(&mut self, row: usize) {
        match self.editor.diff.as_ref() {
            None => {}
            Some(d) if d.left_is_real_file => self.overwrite_two_file_hunk_at(false, row),
            Some(_) => {
                self.status = String::from(
                    "Right-to-left overwrite needs a two-file diff: the left side is not a file on disk",
                );
            }
        }
    }

    /// Rewrite one file of a two-file diff with the `row` hunk's text from
    /// the other side: `left_to_right` writes the right file, otherwise the
    /// left file. Reads both files fresh, refuses while either has unsaved
    /// edits or the view no longer matches disk, then applies a byte-exact
    /// single-hunk patch to the target file in place.
    fn overwrite_two_file_hunk_at(&mut self, left_to_right: bool, row: usize) {
        use crate::widgets::diff::DiffData;
        let Some(diff) = self.editor.diff.as_ref() else {
            return;
        };
        if diff.text_encoding != encoding_rs::UTF_8 {
            self.status = format!(
                "Hunk actions work on UTF-8 files only; this diff is {}",
                diff.text_encoding.name()
            );
            return;
        }
        let left_path = diff.left_path.clone();
        let right_path = diff.right_path.clone();
        let old_left = diff.left_lines.clone();
        let old_right = diff.right_lines.clone();
        let old_rows = diff.rows.clone();
        let regular = |p: &std::path::Path| {
            std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())
        };
        if !regular(&left_path) || !regular(&right_path) {
            self.status = String::from("Overwriting a hunk needs two files on disk");
            return;
        }
        if self.unsaved_text_in_any_group(&left_path).is_some()
            || self.unsaved_text_in_any_group(&right_path).is_some()
        {
            self.status = String::from(
                "Save the files first: overwriting a hunk applies to the files on disk",
            );
            return;
        }
        let (Ok(left_raw), Ok(right_raw)) = (
            std::fs::read_to_string(&left_path),
            std::fs::read_to_string(&right_path),
        ) else {
            self.status = String::from("Could not read both files for the overwrite");
            return;
        };
        let lines = |t: &str| -> Vec<String> { t.lines().map(str::to_string).collect() };
        let fresh = DiffData::build_with_byte_check(
            left_path.clone(),
            right_path.clone(),
            lines(&left_raw),
            lines(&right_raw),
            Some(&left_raw),
            Some(&right_raw),
        );
        if fresh.left_lines != old_left || fresh.right_lines != old_right || fresh.rows != old_rows
        {
            self.status =
                String::from("The file changed on disk; reopen the diff before overwriting a hunk");
            return;
        }
        let Some(range) = fresh.hunk_range_at(row) else {
            self.status = String::from("No change hunk at the cursor");
            return;
        };
        let target = if left_to_right {
            &right_path
        } else {
            &left_path
        };
        let Some(name) = target.file_name().and_then(|n| n.to_str()) else {
            self.status = String::from("The target file name is not UTF-8");
            return;
        };
        let root = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        // The patch is left -> right. Writing the left file applies it
        // forward; writing the right file reverses it.
        let patch = fresh.hunk_patch(name, range);
        let before = std::fs::read(target).ok();
        match crate::git::apply_patch(root, &patch, false, left_to_right) {
            Ok(_) => {
                let label = target
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| target.display().to_string());
                let source = if left_to_right { "left" } else { "right" };
                if let (Some(before), Ok(after)) = (before, std::fs::read(target)) {
                    self.push_diff_edit(
                        target.clone(),
                        before,
                        after,
                        format!("overwrite hunk in {label} from the {source} side"),
                    );
                }
                self.status = format!("Overwrote {label} with the {source} hunk");
                self.refresh_open_diff_views(
                    false,
                    &[],
                    &std::collections::BTreeSet::from([target.clone()]),
                );
            }
            Err(err) => self.status = format!("Overwrite hunk failed: {err}"),
        }
    }

    /// Reverse-apply one built single-hunk patch to the working tree and
    /// refresh every view that shows the reverted file.
    fn apply_revert_hunk(&mut self, rel_path: String, patch: String) {
        let root = self.scm_root();
        let target = root.join(&rel_path);
        let before = std::fs::read(&target).ok();
        match crate::git::apply_patch(&root, &patch, false, true) {
            Ok(_) => {
                if let (Some(before), Ok(after)) = (before, std::fs::read(&target)) {
                    self.push_diff_edit(
                        target,
                        before,
                        after,
                        format!("revert hunk in {rel_path}"),
                    );
                }
                self.status = format!("Reverted hunk in {rel_path}");
                self.refresh_after_hunk_op();
                // Reverted from an editor tab (#1352): show the restored text
                // now rather than on the next file-system sweep.
                if self.editor.diff.is_none() && self.editor.reload_if_clean().is_some() {
                    self.sync_open_file_poll_mtime();
                }
                // The revert rewrote the working file; force the HEAD-side rebuild
                // of the open view so it refreshes even if the rewrite landed
                // within the stamp's granularity. Forced by the root the VIEW is
                // tagged with, not `scm_root()` re-read now: the tag may predate the
                // worker's first status reply and hold the workspace root.
                let force_root = self
                    .editor
                    .diff
                    .as_ref()
                    .and_then(|d| match &d.source {
                        crate::widgets::diff::DiffSource::HeadVsWorking { root, .. } => {
                            Some(root.clone())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| self.scm_root());
                self.refresh_open_diff_views(
                    true,
                    std::slice::from_ref(&force_root),
                    &std::collections::BTreeSet::new(),
                );
            }
            Err(err) => self.status = format!("Revert hunk failed: {err}"),
        }
    }

    pub(super) fn refresh_after_hunk_op(&mut self) {
        self.active_git_bypass_debounce();
        self.refresh_git_status_debounced();
        self.refresh_source_control();
    }

    pub fn request_discard_source_control_entry(&mut self, entry_idx: usize) {
        let root = self.scm_root();
        self.request_discard_source_control_entry_in(&root, entry_idx);
    }

    /// [`Self::request_discard_source_control_entry`] in the repository at
    /// `root`, which the confirmed discard then acts in.
    pub(super) fn request_discard_source_control_entry_in(
        &mut self,
        root: &Path,
        entry_idx: usize,
    ) {
        use crate::git::ChangeKind;
        let Some(entry) = self.source_control.entries.get(entry_idx).cloned() else {
            return;
        };
        let untracked = matches!(entry.kind, ChangeKind::Untracked);
        let staged = matches!(
            entry.kind,
            ChangeKind::StagedAdded
                | ChangeKind::StagedModified
                | ChangeKind::StagedDeleted
                | ChangeKind::StagedRenamed
        );
        self.pending_discard = Some(PendingDiscard {
            root: root.to_path_buf(),
            rel_path: entry.path,
            untracked,
            staged,
        });
    }

    pub fn confirm_pending_discard(&mut self) {
        let Some(pd) = self.pending_discard.take() else {
            return;
        };
        match crate::git::discard_path(&pd.root, &pd.rel_path, pd.untracked, pd.staged) {
            Ok(()) => {
                self.status = format!("Discarded {}", pd.rel_path);
                self.active_git_bypass_debounce();
                self.refresh_git_status_debounced();
                self.refresh_source_control();
            }
            Err(err) => {
                let why = self.git_error_line("checkout -- (discard)", &err);
                self.status = format!("Discard failed: {why}");
                self.source_control.commit_feedback = Some(why);
                self.source_control.commit_feedback_is_error = true;
            }
        }
    }

    pub fn cancel_pending_discard(&mut self) {
        self.pending_discard = None;
    }

    pub(super) fn commit_source_control(&mut self) {
        if self.repo_git_busy() {
            return;
        }
        let message = self.source_control.message.trim().to_string();
        if message.is_empty() {
            self.source_control.commit_feedback = Some(String::from("Empty commit message"));
            self.source_control.commit_feedback_is_error = true;
            return;
        }
        if self.hold_for_unsaved(ScmWrite::Commit) {
            return;
        }
        let root = self.scm_root();
        let committed = message.clone();
        let committed_in = root.clone();
        self.spawn_commit(
            message,
            move || crate::git::commit(&root, &committed),
            move |app, r| {
                app.log_git("commit", &r);
                match r {
                    Ok(summary) => {
                        let headline = crate::git::headline(&summary);
                        app.source_control.commit_feedback = Some(headline.to_string());
                        app.source_control.commit_feedback_is_error = false;
                        app.status = format!("Committed: {headline}");
                        app.active_git_bypass_debounce();
                        app.refresh_git_status_debounced();
                        app.refresh_source_control();
                        app.continue_rebase_after_commit(committed_in, None);
                    }
                    Err(err) => app.report_commit_failure(&err),
                }
            },
        );
    }

    /// Run a commit on the git worker (#1153). The repository's hooks
    /// (pre-commit, commit-msg) can run for minutes; inline, the whole UI
    /// froze until they ended and every key pressed meanwhile fired at once.
    /// The message stays in the box until the commit lands, and is cleared
    /// then only if it is still the one committed. `done` applies the
    /// result on the UI thread.
    pub(super) fn spawn_commit(
        &mut self,
        message: String,
        commit: impl FnOnce() -> Result<String, String> + Send + 'static,
        done: impl FnOnce(&mut App, Result<String, String>) + Send + 'static,
    ) {
        if self.git_net_busy() {
            return;
        }
        self.spawn_git_net("commit", move || {
            let r = commit();
            Box::new(move |app: &mut App| {
                if r.is_ok() && app.source_control.message.trim() == message.trim() {
                    app.source_control.clear_after_commit();
                }
                done(app, r)
            })
        });
        let running = String::from("Committing\u{2026} (running hooks)");
        self.source_control.commit_feedback = Some(running.clone());
        self.source_control.commit_feedback_is_error = false;
        self.status = running;
    }

    /// A refused `git commit` (#858): the panel and the status bar name why
    /// on one line ("nothing to commit, working tree clean", not the "On
    /// branch main" git prints first); the Git Output log has the rest.
    pub(super) fn report_commit_failure(&mut self, err: &str) {
        let why = crate::git::error_line(err);
        self.source_control.commit_feedback = Some(why.clone());
        self.source_control.commit_feedback_is_error = true;
        self.status = format!("Commit failed: {why}");
    }

    /// Open the Checkout / Create Branch picker, seeded with the repo's
    /// branches (most-recently-committed first). A one-shot `git
    /// for-each-ref` runs here, off the render path — same discipline as
    /// the zoxide jumper. Outside a git repo there is nothing to pick, so
    /// we report that instead of opening an empty box.
    pub(super) fn open_branch_picker(&mut self) {
        if self.branch_picker.is_some() {
            return;
        }
        self.close_scm_menus();
        let purpose = self.branch_purpose;
        let root = self.scm_root();
        let choices = match purpose {
            BranchPurpose::Checkout | BranchPurpose::Delete => crate::git::list_branches(&root),
            _ => crate::git::list_branch_bases(&root),
        };
        match choices {
            Ok(mut branches) => {
                let empty_msg = match purpose {
                    BranchPurpose::Checkout => None,
                    BranchPurpose::CreateFrom => Some("No branches to branch from"),
                    BranchPurpose::Merge | BranchPurpose::Rebase => {
                        branches.retain(|b| !b.is_current);
                        Some(if purpose == BranchPurpose::Merge {
                            "No other branches to merge"
                        } else {
                            "No other branches to rebase onto"
                        })
                    }
                    BranchPurpose::Delete => {
                        branches.retain(|b| !b.is_current && !b.is_remote);
                        Some("No other local branches to delete")
                    }
                };
                if branches.is_empty()
                    && let Some(msg) = empty_msg
                {
                    self.branch_purpose = BranchPurpose::Checkout;
                    self.status = String::from(msg);
                    return;
                }
                let n = branches.len();
                self.branch_picker =
                    Some(crate::widgets::branch_picker::BranchPicker::for_purpose(
                        branches,
                        purpose.title(),
                        purpose == BranchPurpose::Checkout,
                    ));
                self.overlays.popup_clear.request();
                self.status = match purpose {
                    BranchPurpose::Checkout => {
                        format!("Branches: {n} — type to filter or name a new branch, Esc to close")
                    }
                    BranchPurpose::CreateFrom => {
                        format!("Create branch from: {n} — select a base branch, Esc to close")
                    }
                    BranchPurpose::Merge => {
                        format!("Merge branch: {n} — select a branch to merge, Esc to close")
                    }
                    BranchPurpose::Rebase => {
                        format!("Rebase onto: {n} — select a branch to rebase onto, Esc to close")
                    }
                    BranchPurpose::Delete => {
                        format!(
                            "Delete branch: {n} — select a local branch to delete, Esc to close"
                        )
                    }
                };
            }
            Err(err) => {
                self.branch_purpose = BranchPurpose::Checkout;
                self.source_control.commit_feedback = Some(format!("branches: {err}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("Branch picker: {err}");
            }
        }
    }

    pub(super) fn close_branch_picker(&mut self) {
        if self.branch_picker.take().is_some() {
            self.branch_purpose = BranchPurpose::Checkout;
            self.overlays.popup_clear.request();
            self.overlays.activity.mark_dirty();
            self.overlays.welcome.mark_dirty();
            self.overlays.hero.mark_dirty();
            self.invalidate_editor_image_layouts();
            self.status.clear();
        }
    }

    /// Run the action the highlighted picker row resolves to: switch to an
    /// existing branch, or create-and-switch a new one. The picker closes
    /// on success; on failure it stays open with the error in the SC
    /// feedback line so the user can amend the name, unless local changes
    /// blocked the switch: then Stash & Checkout is offered (#925). True
    /// when the switch happened.
    pub(super) fn apply_branch_action(
        &mut self,
        action: crate::widgets::branch_picker::BranchAction,
    ) -> bool {
        use crate::widgets::branch_picker::BranchAction;
        let (result, verb, label, name) = match &action {
            BranchAction::Checkout(name) => (
                crate::git::checkout_branch(&self.scm_root(), name),
                "Switched to",
                "switch",
                name,
            ),
            BranchAction::Track { remote_ref, name } => (
                crate::git::track_remote_branch(&self.scm_root(), remote_ref, name),
                "Switched to",
                "switch --track",
                name,
            ),
            BranchAction::Create(name) => (
                crate::git::create_branch(&self.scm_root(), name),
                "Created",
                "switch -c",
                name,
            ),
        };
        self.log_git(label, &result);
        match result {
            Ok(summary) => {
                // One line (#858): git's result, or, when git said only which
                // edits it carried over (`M\tpath`) or how the branch stands
                // against its upstream, where the switch went.
                let summary = crate::git::result_line(&summary);
                let (feedback, status) = if summary.is_empty() {
                    let line = format!("{verb} {name}");
                    (line.clone(), line)
                } else {
                    (summary.clone(), format!("{verb}: {summary}"))
                };
                self.close_branch_picker();
                self.source_control.commit_feedback = Some(feedback);
                self.source_control.commit_feedback_is_error = false;
                self.status = status;
                self.active_git_bypass_debounce();
                self.refresh_git_status_debounced();
                self.refresh_source_control();
                true
            }
            Err(err) => {
                if crate::git::local_changes_block_switch(&err) {
                    self.offer_stash_and_switch(action);
                }
                let why = crate::git::error_line(&err);
                self.source_control.commit_feedback = Some(format!("branch: {why}"));
                self.source_control.commit_feedback_is_error = true;
                self.status = format!("Branch: {why}");
                false
            }
        }
    }

    /// A switch git refused because it would overwrite local changes
    /// (#925): instead of a dead end, offer what VS Code does, Stash &
    /// Checkout and Migrate Changes, in place of the branch picker.
    pub(super) fn offer_stash_and_switch(
        &mut self,
        action: crate::widgets::branch_picker::BranchAction,
    ) {
        use crate::widgets::list_picker::{ListPicker, ListPurpose, ListRow};
        let name = action.branch_name().to_string();
        let rows = vec![
            ListRow {
                id: String::from("stash"),
                label: format!("Stash & Checkout: stash your changes, then switch to {name}"),
            },
            ListRow {
                id: String::from("migrate"),
                label: format!("Migrate Changes: switch to {name} and bring your changes"),
            },
        ];
        self.close_branch_picker();
        let root = self.scm_root();
        let from = crate::git::current_branch(&root);
        self.blocked_switch = Some((root, from, action));
        let title = format!("Your changes block the switch to {name}");
        self.open_list_picker(ListPicker::new(ListPurpose::BlockedSwitch, title, rows), "");
    }

    /// Stash & Checkout or Migrate Changes picked (#925), past the
    /// unsaved-changes prompt as any stash is (#1438): git stashes the files
    /// on disk, so an edit still only in a tab would be left out, and the
    /// switch would change the file under it.
    pub(super) fn stash_and_switch_picked(&mut self, migrate: bool) {
        let op = if migrate {
            ScmWrite::MigrateAndSwitch
        } else {
            ScmWrite::StashAndSwitch
        };
        if self.hold_for_unsaved(op) {
            return;
        }
        let Some((root, from, action)) = self.blocked_switch.take() else {
            return;
        };
        // The prompt, or a formatter it waits on, leaves time to switch
        // branches by hand: the changes to stash are then another branch's.
        if crate::git::current_branch(&root) != from {
            let what = if migrate {
                "Migrate Changes"
            } else {
                "Stash & Checkout"
            };
            let line = format!("{what} cancelled: the branch changed since the switch was refused");
            self.source_control.commit_feedback = Some(line.clone());
            self.source_control.commit_feedback_is_error = true;
            self.status = line;
            return;
        }
        self.stash_and_switch(root, action, migrate);
    }

    /// Stash & Checkout, or with `migrate` Migrate Changes (#925): stash the
    /// changes that blocked the switch, switch, and for a migration pop them
    /// onto the new branch. A pop that stops on conflicts keeps the stash,
    /// as git does; a switch that still fails leaves the changes stashed.
    pub(super) fn stash_and_switch(
        &mut self,
        root: PathBuf,
        action: crate::widgets::branch_picker::BranchAction,
        migrate: bool,
    ) {
        if self.repo_git_busy() || root != self.scm_root() {
            return;
        }
        let name = action.branch_name().to_string();
        // The stash this makes is the one to pop, not an older one left
        // behind should there be nothing to stash by now, nor a newer one a
        // checkout hook pushes during the switch: it is popped by its commit.
        let before = crate::git::stash_oid(&root, 0).ok();
        let stash = crate::git::stash_push(&root, None);
        self.log_git("stash push", &stash);
        if let Err(err) = stash {
            let line = crate::git::failure_line("Stash", &err);
            self.source_control.commit_feedback = Some(line.clone());
            self.source_control.commit_feedback_is_error = true;
            self.status = line;
            return;
        }
        let created = crate::git::stash_oid(&root, 0)
            .ok()
            .filter(|oid| before.as_ref() != Some(oid));
        let switched = self.apply_branch_action(action);
        let Some(created) = created else {
            return;
        };
        let (line, is_error) = match (switched, migrate) {
            (false, _) => {
                let line = format!("{} \u{b7} your changes are in the stash", self.status);
                (line, true)
            }
            (true, false) => (
                format!("Stashed your changes and switched to {name}"),
                false,
            ),
            (true, true) => {
                let pop = crate::git::stash_pop_oid(&root, &created);
                self.log_git("stash pop", &pop);
                match pop {
                    Ok(_) => (format!("Switched to {name} with your changes"), false),
                    Err(err) => {
                        let why = crate::git::failure_line("Migrate changes", &err);
                        (format!("Switched to {name} \u{b7} {why}"), true)
                    }
                }
            }
        };
        self.source_control.commit_feedback = Some(line.clone());
        self.source_control.commit_feedback_is_error = is_error;
        self.status = line;
        self.refresh_source_control();
    }

    pub(super) fn handle_branch_picker_key(&mut self, key: KeyEvent) {
        let Some(picker) = self.branch_picker.as_mut() else {
            return;
        };
        match (key.code, key.modifiers) {
            (KeyCode::Esc, _) => self.close_branch_picker(),
            (KeyCode::Enter, _) => self.apply_branch_picker_selection(),
            (KeyCode::Up, _) => picker.select_prev(),
            (KeyCode::Down, _) => picker.select_next(),
            (KeyCode::Char('j'), KeyModifiers::CONTROL) => picker.select_next(),
            (KeyCode::Char('k'), KeyModifiers::CONTROL) => picker.select_prev(),
            (KeyCode::Char('n' | 'N'), KeyModifiers::ALT) => picker.select_next_wrapped(),
            (KeyCode::Char('p' | 'P'), KeyModifiers::ALT) => picker.select_prev_wrapped(),
            (KeyCode::Char('f'), KeyModifiers::CONTROL) => picker.page_down(),
            (KeyCode::Char('b'), KeyModifiers::CONTROL) => picker.page_up(),
            (KeyCode::PageUp, _) => {
                for _ in 0..10 {
                    picker.select_prev();
                }
            }
            (KeyCode::PageDown, _) => {
                for _ in 0..10 {
                    picker.select_next();
                }
            }
            (KeyCode::Left, _) => picker.move_cursor_left(),
            (KeyCode::Right, _) => picker.move_cursor_right(),
            (KeyCode::Home, _) => picker.move_cursor_home(),
            (KeyCode::End, _) => picker.move_cursor_end(),
            (KeyCode::Backspace, _) => picker.pop_char(),
            (KeyCode::Delete, _) => picker.delete_char(),
            (KeyCode::Char(c), m) if !m.intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER) => {
                picker.push_char(c);
            }
            _ => {}
        }
    }

    pub(super) fn handle_branch_picker_mouse(&mut self, m: MouseEvent) {
        let Some(picker) = self.branch_picker.as_mut() else {
            return;
        };
        match answer_mouse(picker, m) {
            PickerMouse::Close => self.close_branch_picker(),
            PickerMouse::Accept => self.apply_branch_picker_selection(),
            PickerMouse::Stay => {}
        }
    }

    pub(super) fn render_branch_picker(&mut self, frame: &mut ratatui::Frame) {
        let sidebar = self.last_sidebar_area;
        let full = frame.area();
        let theme = self.theme;
        let Some(picker) = self.branch_picker.as_mut() else {
            return;
        };
        // Anchor over the sidebar column like the jumper (it is a Source
        // Control action), widening rightward for readable branch names;
        // fall back to a centered box when the sidebar is collapsed.
        let rect = match sidebar {
            Some(side) if side.width >= 2 && side.height >= 4 => {
                let width = side
                    .width
                    .max(ZOXIDE_JUMP_MIN_WIDTH)
                    .min(full.width.saturating_sub(side.x));
                Rect {
                    x: side.x,
                    y: side.y,
                    width,
                    height: side.height,
                }
            }
            _ => fallback_popup_rect(full, 100),
        };
        crate::widgets::branch_picker::render_branch_picker(
            picker,
            rect,
            frame.buffer_mut(),
            theme,
        );
    }

    /// Source Control's `⋯` actions menu (#871), opened on the shared menu
    /// with its own look. A click opens it with no row highlighted, as it
    /// always has; the keyboard (`keyed`) opens it with its first row
    /// highlighted. The operation the repository is in leads it (#1356).
    pub(super) fn open_scm_actions_menu(&mut self, keyed: bool) {
        let op = crate::git::repo_operation(&self.scm_root());
        self.open_scm_actions_menu_for(op, keyed);
    }

    /// Open Source Control's `⋯` menu for a repository in `op`, whose rows
    /// lead it (#1356).
    pub(super) fn open_scm_actions_menu_for(
        &mut self,
        op: Option<crate::git::RepoOp>,
        keyed: bool,
    ) {
        use crate::widgets::scm_menu::{Node, menu_for};
        let leaf = |l: &crate::widgets::scm_menu::Leaf| {
            MenuEntry::item(l.label, MenuAction::Scm(l.action))
        };
        let items: Vec<MenuEntry> = menu_for(op)
            .iter()
            .map(|node| match node {
                Node::Item(l) => leaf(l),
                Node::Sep => MenuEntry::Separator,
                Node::Sub { label, items, .. } => MenuEntry::Submenu {
                    label: label.to_string(),
                    items: items.iter().map(leaf).collect(),
                },
            })
            .collect();
        let selected = items.iter().position(MenuEntry::is_selectable).unwrap_or(0);
        self.context_menu = Some(ContextMenu {
            origin: (0, 0),
            items,
            selected,
            open_submenu: None,
            submenu_selected: 0,
            target_dir: self.scm_root(),
            crumb: None,
            scroll: Default::default(),
            submenu_scroll: Default::default(),
            look: MenuLook::ScmActions { op },
            keyed,
            context_shortcut: false,
        });
    }

    /// Close Source Control's `⋯` menu or Commit dropdown, when one is the
    /// menu open: a prompt or picker one of its rows opened takes the keys
    /// from here on, and neither outlives its view.
    pub(super) fn close_scm_menus(&mut self) {
        if self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.look != MenuLook::Panel)
        {
            self.context_menu = None;
        }
    }

    /// The Commit button's `▾` dropdown (#871), opened on the shared menu
    /// with Source Control's look, under the `▾`. A click opens it with no
    /// row highlighted; the keyboard (`keyed`) with its first row
    /// highlighted.
    pub(super) fn open_commit_actions_menu(&mut self, keyed: bool) {
        use crate::widgets::source_control::CommitMenuItem;
        let default_branch = self.default_branch_label.as_deref().unwrap_or("default");
        let items = CommitMenuItem::ALL
            .iter()
            .map(|item| MenuEntry::item(item.label(default_branch), MenuAction::Commit(*item)))
            .collect();
        self.context_menu = Some(ContextMenu {
            origin: (0, 0),
            items,
            selected: 0,
            open_submenu: None,
            submenu_selected: 0,
            target_dir: self.scm_root(),
            crumb: None,
            scroll: Default::default(),
            submenu_scroll: Default::default(),
            look: MenuLook::CommitActions,
            keyed,
            context_shortcut: false,
        });
    }

    /// Git: Show Commit Actions (Cmd+K Shift+C, #871): the Commit button's
    /// dropdown from the keyboard, showing Source Control first when it is
    /// not up.
    pub(super) fn open_commit_actions_menu_from_keyboard(&mut self) {
        if self.sidebar_view != SidebarView::SourceControl || !self.show_tree {
            self.set_sidebar_view(SidebarView::SourceControl);
        }
        self.open_commit_actions_menu(true);
    }

    /// A left click while the Commit dropdown is open, answered as the
    /// dropdown always answered it: a row runs its action, and a click on
    /// the `▾` closes it; both are spent here (`true`). Anywhere else closes
    /// the dropdown and the click goes on to what it lands on (`false`).
    pub(super) fn click_commit_actions_menu(&mut self, x: u16, y: u16) -> bool {
        let row = self.scm_menu_layout().and_then(|l| l.top.row_at(x, y));
        let Some(menu) = self.context_menu.take() else {
            return false;
        };
        if let Some(action) = row
            .and_then(|i| menu.items.get(i))
            .and_then(MenuEntry::action)
            .cloned()
        {
            self.dispatch_menu_action(action, menu.target_dir);
            return true;
        }
        self.source_control.click_commit_caret(x, y)
    }

    /// A left click while Source Control's `⋯` menu is open (#871), answered
    /// as that menu always answered it: a row of the open fly-out runs its
    /// action; a fly-out's row in the top column opens that fly-out, or
    /// closes it when it is the one open; an action's row runs it; anywhere
    /// else, a separator included, closes the menu.
    pub(super) fn click_scm_actions_menu(&mut self, x: u16, y: u16) {
        let Some(layout) = self.scm_menu_layout() else {
            self.context_menu = None;
            return;
        };
        let Some(menu) = self.context_menu.as_mut() else {
            return;
        };
        let fly_out_hit = layout
            .fly_out
            .as_ref()
            .and_then(|(_, col)| col.row_at(x, y))
            .zip(menu.open_submenu);
        let action = if let Some((child, parent)) = fly_out_hit {
            match menu.items.get(parent) {
                Some(MenuEntry::Submenu { items, .. }) => {
                    items.get(child).and_then(MenuEntry::action).cloned()
                }
                _ => None,
            }
        } else if let Some(row) = layout.top.row_at(x, y) {
            match menu.items.get(row) {
                Some(MenuEntry::Item { action, .. }) => Some(action.clone()),
                Some(MenuEntry::Submenu { .. }) => {
                    let was_open = menu.open_submenu == Some(row);
                    menu.close_submenu();
                    if !was_open {
                        menu.selected = row;
                        menu.open_cursor_submenu();
                    }
                    return;
                }
                _ => None,
            }
        } else {
            None
        };
        let dir = menu.target_dir.clone();
        self.context_menu = None;
        if let Some(action) = action {
            self.dispatch_menu_action(action, dir);
        }
    }

    /// Git: Show Source Control Actions (Cmd+K Shift+A, #871): the `⋯` menu
    /// from the keyboard, showing Source Control first when it is not up.
    /// The view already up keeps its focus, in the message box or the list.
    pub(super) fn open_scm_actions_menu_from_keyboard(&mut self) {
        if self.sidebar_view != SidebarView::SourceControl || !self.show_tree {
            self.set_sidebar_view(SidebarView::SourceControl);
        }
        self.open_scm_actions_menu(true);
    }

    /// Source Control's open menu as it is laid out now: the `⋯` menu's top
    /// column under the header's `⋯` pill with its open fly-out beside its
    /// row, or the Commit dropdown under the button's `▾`. `None` unless one
    /// of them is open and what it hangs from is drawn.
    pub(super) fn scm_menu_layout(&self) -> Option<ScmMenuLayout> {
        use crate::widgets::scm_menu;
        let menu = self.context_menu.as_ref()?;
        let card = crate::theme::tones(self.theme).is_some();
        let op = match menu.look {
            MenuLook::Panel => return None,
            MenuLook::CommitActions => {
                let default_branch = self.default_branch_label.as_deref().unwrap_or("default");
                let rows = scm_menu::commit_rows(default_branch);
                let top = scm_menu::commit_column(
                    &rows,
                    self.source_control.last_commit_caret_area,
                    self.source_control.last_button_area,
                    self.last_frame_area,
                    card,
                )?;
                let rows_n = MenuRows::single_line(menu.items.len());
                let top = top.shown_from(menu.scroll_for(top.shown(), &rows_n));
                return Some(ScmMenuLayout {
                    panel: scm_menu::Panel::Commit,
                    rows,
                    top,
                    fly_out: None,
                });
            }
            MenuLook::ScmActions { op } => op,
        };
        let anchor = self.source_control.header_more_btn;
        if anchor.width == 0 {
            return None;
        }
        let screen = self.last_frame_area;
        let nodes = scm_menu::menu_for(op);
        let rows = scm_menu::rows(&nodes);
        // On a terminal too short for every row, each column shows a window
        // of them kept around the keyboard's row, as croft's other menus do.
        let top = scm_menu::top_column(&rows, anchor, screen, card);
        let top_rows = MenuRows::single_line(menu.items.len());
        let top = top.shown_from(menu.scroll_for(top.shown(), &top_rows));
        let fly_out = menu.open_submenu.and_then(|parent| {
            let items = scm_menu::fly_out_rows(&nodes, parent)?;
            let col = scm_menu::fly_out_column(top, parent, &items, screen, card);
            let child_rows = menu
                .items
                .get(parent)
                .and_then(|entry| match entry {
                    MenuEntry::Submenu { items, .. } => Some(items.len()),
                    _ => None,
                })
                .map(MenuRows::single_line)
                .unwrap_or_default();
            let col = col.shown_from(menu.submenu_scroll_for(col.shown(), &child_rows));
            Some((items, col))
        });
        Some(ScmMenuLayout {
            panel: scm_menu::Panel::Top,
            rows,
            top,
            fly_out,
        })
    }

    /// Paint Source Control's open menu: the top column, then the open
    /// fly-out. The keyboard's row shows once the keyboard drives the menu,
    /// on the level it is on; a card lifts the row under the pointer too.
    pub(super) fn render_scm_menu(&self, frame: &mut ratatui::Frame) {
        use crate::widgets::scm_menu::{Marks, Panel, paint_column};
        let (Some(menu), Some(layout)) = (self.context_menu.as_ref(), self.scm_menu_layout())
        else {
            return;
        };
        let cursor_colours = if self.popup_gradient() {
            (rgb_color(POPUP_SEL_BG), Color::White)
        } else {
            (self.theme.ui(Color::Rgb(0x4e, 0x9a, 0xff)), Color::Black)
        };
        let in_fly_out = menu.open_submenu.is_some();
        let top_marks = Marks {
            open: menu.open_submenu,
            cursor: (menu.keyed && !in_fly_out).then_some(menu.selected),
            pointer: self.pointer_cell,
            cursor_colours,
        };
        let buf = frame.buffer_mut();
        paint_column(
            buf,
            layout.top,
            &layout.rows,
            layout.panel,
            top_marks,
            self.theme,
        );
        if let Some((items, col)) = &layout.fly_out {
            let marks = Marks {
                open: None,
                cursor: (menu.keyed && in_fly_out).then_some(menu.submenu_selected),
                pointer: self.pointer_cell,
                cursor_colours,
            };
            paint_column(buf, *col, items, Panel::FlyOut, marks, self.theme);
        }
    }

    pub(super) fn toggle_inline_blame(&mut self) {
        self.inline_blame_enabled = !self.inline_blame_enabled;
        self.editor.blame_enabled = self.inline_blame_enabled;
        // Re-enabling refetches (the sync marker was left set); disabling
        // keeps the data so a later re-enable can be instant if unchanged.
        if self.inline_blame_enabled {
            self.blame_fetched = None;
            self.blame_fetched_seq = None;
        }
        self.status = if self.inline_blame_enabled {
            String::from("Inline Blame: on")
        } else {
            String::from("Inline Blame: off")
        };
        if !cfg!(test) {
            self.report_unsaved_setting(crate::prefs::save_inline_blame(self.inline_blame_enabled));
        }
    }

    /// The right-click menu of a COMMITS graph row (#1627), VS Code's
    /// Source Control Graph menu: start a cherry-pick or revert from the
    /// commit, check it out, branch, tag or reset there, or copy it.
    pub(super) fn commit_graph_menu(
        &self,
        origin: (u16, u16),
        commit: &crate::git::GraphCommit,
        rail_branch: Option<(&str, usize, &str)>,
    ) -> ContextMenu {
        use crate::git::ResetMode;
        let item = |label: &str, action: CommitAction| MenuEntry::Item {
            label: label.to_string(),
            action: MenuAction::CommitAction {
                action,
                hash: commit.hash.clone(),
                short: commit.short_hash.clone(),
            },
        };
        let mut items = vec![
            item("Cherry-Pick", CommitAction::CherryPick),
            item("Revert", CommitAction::Revert),
            MenuEntry::Separator,
            item("Checkout (Detached)", CommitAction::CheckoutDetached),
            item("Create Branch Here...", CommitAction::CreateBranch),
            item("Create Tag Here...", CommitAction::CreateTag),
            MenuEntry::Submenu {
                label: String::from("Reset Current Branch to Here"),
                items: vec![
                    item(
                        "Soft (keep changes staged)",
                        CommitAction::Reset(ResetMode::Soft),
                    ),
                    item(
                        "Mixed (keep changes unstaged)",
                        CommitAction::Reset(ResetMode::Mixed),
                    ),
                    item(
                        "Hard (discard changes)",
                        CommitAction::Reset(ResetMode::Hard),
                    ),
                ],
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                // 括号里给出该 commit 的真实完整 commit 号，便于确认要复制的是哪个提交。
                label: crate::i18n::tr("Copy Commit Hash ({})").replace("{}", &commit.hash),
                action: MenuAction::CommitAction {
                    action: CommitAction::CopyHash,
                    hash: commit.hash.clone(),
                    short: commit.short_hash.clone(),
                },
            },
            item("Copy Commit Message", CommitAction::CopyMessage),
            MenuEntry::Separator,
            item(
                "Compare with Working Tree",
                CommitAction::CompareWithWorkingTree,
            ),
        ];
        let anchor = self.commit_graph.compare_anchor().cloned();
        // 右键当前比较基准时提供 Unselect for Compare，其余情况提供
        // Select for Compare。
        if anchor
            .as_ref()
            .is_some_and(|anchor| anchor.hash == commit.hash)
        {
            items.push(item(
                "Unselect for Compare",
                CommitAction::UnselectForCompare,
            ));
        } else {
            items.push(item("Select for Compare", CommitAction::SelectForCompare));
        }
        // 动态标签先取翻译模板再替换为基准短 hash；静态项由
        // ContextMenu::localize 统一翻译。
        if let Some(anchor) = anchor.filter(|anchor| anchor.hash != commit.hash) {
            let label =
                crate::i18n::tr("Compare with Selected ({})").replace("{}", &anchor.short_hash);
            items.push(MenuEntry::Item {
                label,
                action: MenuAction::CommitAction {
                    action: CommitAction::CompareWithSelected,
                    hash: commit.hash.clone(),
                    short: commit.short_hash.clone(),
                },
            });
        }
        items.push(MenuEntry::Separator);
        let branches = self.commit_only_branch_menu_names(&commit.hash);
        let label = if branches.is_empty() {
            crate::i18n::tr("Show Only This Commit's Branch").into_owned()
        } else {
            crate::i18n::tr("Show Only This Commit's Branch ({})")
                .replace("{}", &branches.join(", "))
        };
        items.push(MenuEntry::Item {
            label,
            action: MenuAction::CommitAction {
                action: CommitAction::ShowOnlyBranch,
                hash: commit.hash.clone(),
                short: commit.short_hash.clone(),
            },
        });
        // 右键落在分支连线上时追加“只显示该分支”：按这条线对应的单个
        // 分支过滤（而非所有包含该提交的分支），并保持这条线的颜色。
        if let Some((branch, color_lane, target_hash)) = rail_branch {
            items.push(MenuEntry::Item {
                label: crate::i18n::tr("Show Only This Branch ({})").replace("{}", branch),
                action: MenuAction::ShowOnlyGraphBranch {
                    branch: branch.to_string(),
                    color_lane,
                    // 用分支线节点提交（该分支 tip）做选中/回退目标；鼠标所在行
                    // 可能是其它分支的提交（pass-through 线或合流点）。
                    hash: target_hash.to_string(),
                },
            });
        }
        ContextMenu {
            origin,
            items,
            selected: 0,
            open_submenu: None,
            submenu_selected: 0,
            target_dir: self.tree.root.clone(),
            crumb: None,
            scroll: Default::default(),
            submenu_scroll: Default::default(),
            look: MenuLook::Panel,
            keyed: true,
            context_shortcut: false,
        }
    }

    /// Run one entry of [`App::commit_graph_menu`] on `hash`. A cherry-pick
    /// or revert that conflicts stops like one started in a terminal, so
    /// Git: Continue / Skip / Abort take it from there; a hard reset asks
    /// first, the way Undo Last Commit does for a pushed commit.
    pub(super) fn run_commit_action(&mut self, action: CommitAction, hash: &str, short: &str) {
        use crate::git::ResetMode;
        use crate::widgets::input_prompt::{InputPrompt, InputPurpose};
        let root = self.scm_root();
        if action != CommitAction::Reset(ResetMode::Hard) {
            self.reset_hard_armed = None;
        }
        match action {
            // Both commit, so signing and the commit hooks run: on the git
            // worker, like a plain commit (#1153), not in the click.
            CommitAction::CherryPick => {
                let (hash, ok) = (hash.to_string(), format!("Cherry-picked {short}"));
                self.spawn_git_net("cherry-pick", move || {
                    let r = crate::git::cherry_pick(&root, &hash);
                    Box::new(move |app: &mut App| {
                        app.run_scm_op("cherry-pick", r, &ok, "Cherry-pick")
                    })
                });
            }
            CommitAction::Revert => {
                let (hash, ok) = (hash.to_string(), format!("Reverted {short}"));
                self.spawn_git_net("revert", move || {
                    let r = crate::git::revert_commit(&root, &hash);
                    Box::new(move |app: &mut App| app.run_scm_op("revert", r, &ok, "Revert"))
                });
            }
            // A big checkout or a slow `post-checkout` hook would freeze
            // the click, so this and reset run on the git worker too.
            CommitAction::CheckoutDetached => {
                let (hash, ok) = (hash.to_string(), format!("Checked out {short} (detached)"));
                self.spawn_git_net("switch --detach", move || {
                    let r = crate::git::checkout_detached(&root, &hash);
                    Box::new(move |app: &mut App| {
                        app.run_scm_op("switch --detach", r, &ok, "Checkout")
                    })
                });
            }
            CommitAction::CreateBranch => self.open_input_prompt(InputPrompt::new(
                InputPurpose::CreateBranchFrom {
                    base: hash.to_string(),
                },
                format!("Create Branch at {short}"),
                "New branch name",
            )),
            CommitAction::CreateTag => self.open_input_prompt(InputPrompt::new(
                InputPurpose::CreateTagAt {
                    target: hash.to_string(),
                },
                format!("Create Tag at {short}"),
                "Tag name (e.g. v1.0.0)",
            )),
            CommitAction::Reset(mode) => {
                let armed = (mode == ResetMode::Hard).then(|| {
                    (
                        root.clone(),
                        hash.to_string(),
                        crate::git::worktree_fingerprint(&root),
                    )
                });
                if armed.is_some() && self.reset_hard_armed != armed {
                    self.reset_hard_armed = armed;
                    let warning = format!(
                        "Reset --hard to {short} discards every uncommitted change. Choose Hard again to reset anyway"
                    );
                    self.source_control.commit_feedback = Some(warning.clone());
                    self.source_control.commit_feedback_is_error = true;
                    self.status = warning;
                    return;
                }
                self.reset_hard_armed = None;
                let (hash, ok) = (hash.to_string(), format!("Reset to {short}"));
                self.spawn_git_net("reset", move || {
                    let r = crate::git::reset_to(&root, &hash, mode);
                    Box::new(move |app: &mut App| app.run_scm_op("reset", r, &ok, "Reset"))
                });
            }
            CommitAction::CopyHash => {
                let landing = self.copy_where_pasted(hash);
                self.status = format!("Copied commit hash {short}{}", landing.note());
            }
            CommitAction::CopyMessage => {
                self.status = match crate::git::commit_message(&root, hash) {
                    Ok(message) => {
                        let landing = self.copy_where_pasted(&message);
                        format!("Copied the message of {short}{}", landing.note())
                    }
                    Err(e) => format!("Could not read the message of {short}: {e}"),
                };
            }
            CommitAction::CompareWithWorkingTree => {
                self.open_commit_diff_against_working_tree(hash, short);
            }
            CommitAction::SelectForCompare => {
                // 只设置比较基准并清掉旧对象；不改选中行、不打开补丁。
                self.commit_graph.set_compare_anchor(hash);
                self.status = format!("Selected {short} for compare");
            }
            CommitAction::UnselectForCompare => {
                // 只清除比较基准与比较高亮；不改选中行、不打开补丁。
                if self
                    .commit_graph
                    .compare_anchor()
                    .is_some_and(|anchor| anchor.hash.as_str() == hash)
                {
                    self.commit_graph.clear_compare();
                    self.status = format!("Unselected {short} for compare");
                }
            }
            CommitAction::CompareWithSelected => {
                let Some(anchor) = self.commit_graph.compare_anchor().cloned() else {
                    self.status = String::from("Compare with Selected: nothing selected yet");
                    return;
                };
                if anchor.hash == hash {
                    self.status = String::from("Compare with Selected: pick a different commit");
                    return;
                }
                self.open_commit_diff_between(&anchor.hash, &anchor.short_hash, hash, short);
            }
            CommitAction::ShowOnlyBranch => {
                self.show_only_branches_at(hash, short);
            }
        }
    }

    /// 提交 `hash` 的 “Show Only This Commit's Branch” 分支集合：只取当前
    /// 图中画出的、与提交所在分支线相关的分支（见
    /// [`crate::git::commit_graph_line_branches_with_tips`]）：分支 tip 提交
    /// 在当前图中且其第一父链经过该提交，merge 提交还包含合入侧父提交所在
    /// 线对应的源分支。分支被当前过滤隐藏了行上的 refs 装饰、但它的 tip 提交
    /// 仍画在当前图里时，这条线仍属于该分支，可据此切换过滤；tip 提交不在
    /// 当前图（加载窗口外/已删除）的分支与未显示的远端分支不参与。结果按
    /// 分支列表从新到旧排序，与分支过滤弹层/菜单标签一致。
    fn commit_only_branch_menu_names_with(
        &self,
        branches: &[crate::git::GraphBranch],
        hash: &str,
    ) -> Vec<String> {
        let tips: Vec<(String, String)> = branches
            .iter()
            .filter(|branch| {
                (self.commit_graph_options.show_remote_branches || !branch.is_remote)
                    && !branch.commit_hash.is_empty()
            })
            .map(|branch| (branch.name.clone(), branch.commit_hash.clone()))
            .collect();
        // 当前选中且可见的分支由行上的 refs 装饰解析；被过滤隐藏但 tip 仍
        // 作为合入侧线顶部节点的分支用 tip 提交 hash 补全（不依赖行的 refs）。
        let mut line_names = self.commit_graph.branch_names_for_commit(hash);
        if !tips.is_empty() {
            for name in self
                .commit_graph
                .branch_names_for_commit_with_tips(hash, &tips)
            {
                if !line_names.contains(&name) {
                    line_names.push(name);
                }
            }
        }
        // 合入侧线的分支 tip 已前进/重写/被删除时，第一父链追踪找不到它；
        // 用引入这条侧线的 merge 标题声明的源分支名补全图上画出的这条线。
        for name in self.commit_graph.merge_side_branch_names(hash) {
            if !line_names.contains(&name) {
                line_names.push(name);
            }
        }
        if line_names.is_empty() {
            return Vec::new();
        }
        if branches.is_empty() {
            return line_names;
        }
        branches
            .iter()
            .filter(|branch| {
                (self.commit_graph_options.show_remote_branches || !branch.is_remote)
                    && line_names
                        .iter()
                        .any(|name| Self::commit_line_branch_matches(branch, name))
            })
            .map(|branch| branch.name.clone())
            .collect()
    }

    /// 用 App 当前缓存的分支列表构造 “Show Only This Commit's Branch” 的
    /// 标签分支名（见 [`Self::commit_only_branch_menu_names_with`]）。
    fn commit_only_branch_menu_names(&self, hash: &str) -> Vec<String> {
        self.commit_only_branch_menu_names_with(&self.commit_graph_branches, hash)
    }

    /// 分支显示名是否对应图中线解析出的分支名：精确匹配，或远端分支去掉
    /// remote 前缀后与 merge 标题里的本地短分支名匹配。
    fn commit_line_branch_matches(branch: &crate::git::GraphBranch, line_name: &str) -> bool {
        if branch.name == line_name {
            return true;
        }
        branch.is_remote
            && branch
                .name
                .split_once('/')
                .is_some_and(|(_, rest)| rest == line_name)
    }

    /// 只保留 `targets` 对应分支（分支显示名）：其余分支加入未选集合、退出
    /// lane 范围视图、恢复默认加载窗口并清掉旧居中/颜色固定挂起，同步过滤
    /// 标题摘要；返回动作前选中的提交 hash 供调用方安排居中/回退。调用方负责
    /// 设置颜色固定、挂起选中目标并刷新图。
    fn begin_only_branch_filter(
        &mut self,
        branches: Vec<crate::git::GraphBranch>,
        targets: &std::collections::BTreeSet<String>,
    ) -> Option<String> {
        let selected_before = self.commit_graph.selected_commit().map(|c| c.hash.clone());
        self.commit_graph_options.unselected = branches
            .iter()
            .filter(|b| !targets.contains(&b.name))
            .map(|b| b.name.clone())
            .collect();
        self.commit_graph_branches = branches;
        self.commit_graph.collapsed = false;
        // 分支过滤不适用于 lane 范围（`base..branch`）视图，先退出该范围
        // 视图，否则 refresh_commit_graph 仍会走 branch_history_range
        // 而忽略新的过滤选项。
        self.graph_revspec = None;
        self.reset_graph_window_for_filter();
        self.sync_commit_graph_header();
        selected_before
    }

    /// 安排只显示分支后的刷新落地选中并居中：优先保持动作前选中的提交，
    /// 否则立即选中并居中 `target`（分支节点/菜单行的提交）。
    fn arm_only_branch_center(&mut self, selected_before: Option<String>, target: String) {
        self.graph_center_pending = Some(match selected_before {
            Some(selected) => (selected, Some(target)),
            None => {
                // 动作前没有选中具体提交（如选中 working tree）：立即定位到
                // 目标提交，刷新落地后再按新图位置居中。
                self.commit_graph.select_hash_centered(&target);
                (target.clone(), Some(target))
            }
        });
    }

    /// 右键分支连线 “Show Only This Branch”：只选中这一个分支，退出 lane
    /// 范围视图并按普通分支过滤刷新。记录该分支线原来的颜色，刷新落地后让
    /// 分支主线继续使用这个颜色；当前选中的提交继续保持选中并居中（此前没有
    /// 选中具体提交时立即选中该分支线上的分支节点提交并居中）。`hash` 必须
    /// 是所选分支线上的分支节点提交，确保过滤后一定在目标分支历史中，不会把
    /// 鼠标行上属于其它分支的提交当成扩图回退目标。Show Remote Branches 未
    /// 选中时不显示远端分支，也不会为了远端分支自动打开它。
    pub(super) fn show_only_graph_branch(&mut self, hash: &str, branch: &str, color_lane: usize) {
        let root = self.scm_root();
        let branches = crate::git::commit_graph_branches(&root);
        let Some(target) = branches
            .iter()
            .find(|b| b.name.as_str() == branch)
            .cloned()
        else {
            self.status = format!("No branch {branch}");
            return;
        };
        if target.is_remote && !self.commit_graph_options.show_remote_branches {
            self.status = format!("No branch {branch}");
            return;
        }
        // 先记住当前图里各分支线的颜色，再把本次右键连线的颜色明确记下；
        // 刷新落地后目标分支主线复用这个颜色，其它仍可见分支也保持原色。
        self.remember_graph_branch_colors();
        self.pin_graph_branch_color(branch, color_lane);
        let targets = std::collections::BTreeSet::from([branch.to_string()]);
        let selected_before = self.begin_only_branch_filter(branches, &targets);
        self.arm_only_branch_center(selected_before, hash.to_string());
        self.refresh_commit_graph();
        self.status = format!("Showing only branch {branch}");
    }

    /// 只显示当前图中与 `hash` 所在提交分支线相关的可见分支（分支 tip 在当前
    /// 图中且其第一父链经过该提交；merge 提交还包含合入侧父提交所在线对应的
    /// 源分支；过滤隐藏但 tip 仍作为合入侧线顶端画在当前图的分支、以及 tip
    /// 已前进时从 merge 标题识别出的侧线分支也参与；见
    /// [`Self::commit_only_branch_menu_names_with`]）：线不在当前图上的分支不
    /// 参与，Show Remote Branches 未选中时的远端分支不参与；其余分支加入未选
    /// 集合，同步标题摘要并刷新 COMMITS 图。当前图上没有任何相关分支（例如
    /// 仅 tag/stash 的可达提交或提交不在当前图中）时只提示，不改变现有过滤。
    fn show_only_branches_at(&mut self, hash: &str, short: &str) {
        let root = self.scm_root();
        let branches = crate::git::commit_graph_branches(&root);
        let targets = self.commit_only_branch_menu_names_with(&branches, hash);
        if targets.is_empty() {
            self.status = format!("No branch at {short}");
            return;
        }
        let target_set: std::collections::BTreeSet<String> = targets.iter().cloned().collect();
        self.remember_graph_branch_colors();
        let selected_before = self.begin_only_branch_filter(branches, &target_set);
        self.arm_only_branch_center(selected_before, hash.to_string());
        self.refresh_commit_graph();
        self.status = if targets.len() == 1 {
            format!("Showing only branch {}", targets[0])
        } else {
            format!("Showing only branches: {}", targets.join(", "))
        };
    }

    /// Git: Copy Permalink / Copy Head Link / Open on Remote (#1610): the
    /// active file's selected lines, else the caret's line, on its remote's
    /// web page. The status line says the link, or why there is none.
    pub(super) fn share_link(&mut self, how: ShareLink) {
        let Some(path) = self.editor.path.clone() else {
            self.status = String::from("Open a file to link to its lines");
            return;
        };
        let rev = match how {
            ShareLink::CopyHeadLink => crate::git::LinkRev::Branch,
            ShareLink::CopyPermalink | ShareLink::OpenOnRemote => crate::git::LinkRev::Commit,
        };
        let url = match crate::git::share_link(&path, Some(self.share_link_lines()), rev) {
            Ok(url) => url,
            Err(why) => {
                self.status = format!("No link: {why}");
                return;
            }
        };
        if how == ShareLink::OpenOnRemote {
            self.open_url_for_user(&url);
            return;
        }
        // The clipboard the user pastes from, as any copy reaches it: the
        // local one over the relay, else this machine's, else OSC 52.
        let landing = self.copy_where_pasted(&url);
        self.status = format!("Copied {url}{}", landing.note());
    }

    /// The 1-based lines a shared link points at: the selection's, less a
    /// last line it only reaches the start of (whole lines selected with
    /// Shift+Down), else the caret's.
    pub(super) fn share_link_lines(&self) -> (usize, usize) {
        let caret = self.editor.cursor_row + 1;
        let Some(sel) = self.editor.selection.filter(|s| s.has_area()) else {
            return (caret, caret);
        };
        let ((start, _), (end, end_col)) = sel.normalised();
        let end = if end_col == 0 && end > start {
            end - 1
        } else {
            end
        };
        (start + 1, end + 1)
    }

    /// The encoding `path`'s open tab decodes it with, in any group; UTF-8
    /// when it isn't open, which is what opening it would pick: a BOM still
    /// wins in `decode_blob`, and bytes that are not UTF-8 get the plain
    /// open rather than an editable diff of replacement characters.
    pub(super) fn open_tab_encoding(&self, path: &Path) -> &'static encoding_rs::Encoding {
        self.editor_layout
            .all_groups(&self.editor)
            .flat_map(|g| g.editors.iter())
            .find(|e| e.diff.is_none() && e.path.as_deref() == Some(path))
            .map_or(encoding_rs::UTF_8, |e| e.encoding)
    }
}

/// commit ↔ working tree 的 Ctrl+点击比较发起时记录的上下文：加载期间用户
/// 移动选中行、改选基准或清空图后，旧回调丢弃，不进入比较详情也不写高亮。
struct WorkingCompareContext {
    epoch: u64,
    selected_working: bool,
    selected_hash: Option<String>,
    anchor_hash: Option<String>,
}

/// 历史详情单文件 diff 的加载结果：普通 git patch（只读静态视图），或
/// “commit 版本 ↔ working 文件”的文本内容（`WorkingCompare` 视图，右侧为
/// 可写回的真实 working 文件）。
enum LoadedDetailFileDiff {
    Patch(String),
    WorkingFile {
        left_text: String,
        right_text: String,
        right_path: PathBuf,
        encoding: &'static encoding_rs::Encoding,
    },
}

/// 读取 `commit` 中的 `left_rel` 与 working 目录中的 `working_path` 作为
/// 单文件 diff 的两侧文本。任一侧缺失（新增/删除/重命名一侧）按 0 字节
/// 处理；若任一侧不是当前编码可解码的文本（二进制或非 UTF-8），退回 git
/// 生成的原始单文件 patch，仍可查看差异。
fn load_working_tree_file_diff(
    root: &Path,
    hash: &str,
    left_rel: &str,
    working_path: &Path,
    path: &str,
    old_path: Option<&str>,
    encoding: &'static encoding_rs::Encoding,
) -> Result<LoadedDetailFileDiff, String> {
    let left_bytes = crate::git::read_bytes_at_rev(root, hash, left_rel)?;
    let right_bytes = match std::fs::read(working_path) {
        Ok(bytes) => Some(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("reading {}: {err}", working_path.display())),
    };
    let left_text = match &left_bytes {
        Some(bytes) => crate::widgets::editor::decode_blob(bytes, encoding),
        None => Some(String::new()),
    };
    let right_text = match &right_bytes {
        Some(bytes) => crate::widgets::editor::decode_blob(bytes, encoding),
        None => Some(String::new()),
    };
    match (left_text, right_text) {
        (Some(left_text), Some(right_text)) => Ok(LoadedDetailFileDiff::WorkingFile {
            left_text,
            right_text,
            right_path: working_path.to_path_buf(),
            encoding,
        }),
        _ => crate::git::diff_against_working_tree_entry(root, hash, path, old_path)
            .map(LoadedDetailFileDiff::Patch),
    }
}

/// 历史详情单文件 diff 的左右标题：`<文件名> @ <版本>`，版本取自 working
/// 比较来源标签的 ` @ ...` 后缀（父提交真实短 hash、`/dev/null` 或对应
/// commit 短 hash）。只显示文件名，避免深层路径过长把 commit 号挤出标题栏
/// 或标签页可见宽度。
fn compare_side_title(side: &crate::widgets::diff::DiffCompareSide, rel: &str) -> String {
    let name = Path::new(rel)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string());
    let label = side.label.to_string_lossy();
    match label.rsplit_once(" @ ") {
        Some((_, version)) => format!("{name} @ {version}"),
        None => name,
    }
}

/// 历史详情单文件 diff 对应的左右侧来源：左栏是单 commit 的父版本或比较
/// 左 commit 的版本，右栏是 commit/比较右端版本；两个版本对应 working 目录
/// 中的同路径文件（重命名时左侧用旧路径、右侧用新路径）。与 working tree
/// 比较（`WorkingTree`）时左栏是 commit 版本，右栏直接是 working 文件。
pub(super) fn commit_detail_working_compare(
    root: &Path,
    mode: &CommitDetailMode,
    path: &str,
    old_path: Option<&str>,
) -> crate::widgets::diff::DiffWorkingCompare {
    use crate::widgets::diff::{DiffCompareSide, DiffSideSource, DiffWorkingCompare};
    let left_rel = old_path
        .filter(|p| !p.is_empty())
        .unwrap_or(path)
        .to_string();
    let side = |label: String, rel: &str, source: DiffSideSource| DiffCompareSide {
        label: PathBuf::from(label),
        working_path: root.join(rel),
        source,
    };
    let git_source = |rev: String, rel: &str| DiffSideSource::Git {
        root: root.to_path_buf(),
        rev,
        rel: rel.to_string(),
    };
    match mode {
        CommitDetailMode::Single { hash, short } => {
            let left_rev = format!("{hash}^1");
            // 初始提交没有父版本：左栏按 0 字节处理，标签用 /dev/null 标明
            // 没有父提交；有父提交时标题显示父提交的真实短 hash，而不是
            // `hash^1` 这种相对写法。
            let parent_short = if crate::git::revision_is_tree(root, &left_rev) {
                crate::git::revision_short_hash(root, &left_rev)
            } else {
                None
            };
            let (left_source, left_label) = match parent_short {
                Some(parent) => (
                    git_source(left_rev, &left_rel),
                    format!("{left_rel} @ {parent}"),
                ),
                None => (DiffSideSource::Empty, format!("{left_rel} @ /dev/null")),
            };
            DiffWorkingCompare {
                left: side(left_label, &left_rel, left_source),
                right: side(
                    format!("{path} @ {short}"),
                    path,
                    git_source(hash.clone(), path),
                ),
            }
        }
        CommitDetailMode::Compare {
            left,
            left_short,
            right,
            right_short,
        } => DiffWorkingCompare {
            left: side(
                format!("{left_rel} @ {left_short}"),
                &left_rel,
                git_source(left.clone(), &left_rel),
            ),
            right: side(
                format!("{path} @ {right_short}"),
                path,
                git_source(right.clone(), path),
            ),
        },
        CommitDetailMode::WorkingTree { hash, short } => DiffWorkingCompare {
            left: side(
                format!("{left_rel} @ {short}"),
                &left_rel,
                git_source(hash.clone(), &left_rel),
            ),
            right: side(
                format!("{path} @ working tree"),
                path,
                DiffSideSource::File(root.join(path)),
            ),
        },
    }
}

/// `path` as git names it in the repository at `root`: relative, with `/`
/// between parts. A workspace opened through a symlink (macOS's `/var` is
/// `/private/var`) names the file one way and git's root the other, so a
/// path outside `root` as spelled is retried with both resolved.
pub(super) fn relative_to_repo(path: &Path, root: &Path) -> Option<String> {
    let rel = match path.strip_prefix(root) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => path
            .canonicalize()
            .ok()?
            .strip_prefix(root.canonicalize().ok()?)
            .ok()?
            .to_path_buf(),
    };
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// Flatten multi-line `git apply` errors with `"; "` for single-line status bar
/// display so lines do not run together (`list.txt:1error:`) (#1090). The full
/// multi-line error is already logged to `OUTPUT › Git`.
fn format_git_patch_error(err: &str) -> String {
    err.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

/// The hunk under an editor tab's caret (#1352), with the HEAD and on-disk
/// texts its diff was built from.
struct EditorHunkContext {
    expected_index: Option<[u8; 32]>,
    rel: String,
    head_text: String,
    work_text: String,
    diff: Box<crate::widgets::diff::DiffData>,
    range: (usize, usize),
}

/// What a Stage or Unstage hunk action works on: the HEAD and working-tree
/// texts, the diff rows between them, and the picked rows (#1090).
struct HunkTarget {
    expected_index: Option<[u8; 32]>,
    rel: String,
    head: crate::git::FileLines,
    work: crate::git::FileLines,
    rows: Vec<crate::diff::DiffRow>,
    picked: (usize, usize),
    /// The rows are the reader's selection rather than a whole hunk.
    selected: bool,
}

/// HEAD's and the working tree's texts for `rel` as they are now, provided
/// the open view `diff` still shows exactly them: a view drawn from older
/// text would put the reader's rows on other lines (#1090). Each comes back
/// with its bytes as stored, byte-order mark included.
fn current_view_texts(
    root: &Path,
    rel: &str,
    diff: &crate::widgets::diff::DiffData,
) -> Result<(crate::git::FileLines, crate::git::FileLines), String> {
    let head = crate::git::read_bytes_at_head(root, rel)
        .map_err(|_| String::from("This file has no version in HEAD"))?;
    let work =
        std::fs::read(&diff.right_path).map_err(|_| String::from("Could not read the file"))?;
    let decode = |b: &[u8]| crate::widgets::editor::decode_blob(b, diff.text_encoding);
    let shown = match (decode(&head), decode(&work)) {
        (Some(h), Some(w)) => diff.shows(&h, &w),
        _ => false,
    };
    if !shown {
        return Err(crate::git::REFUSE_STALE.to_string());
    }
    match (String::from_utf8(head), String::from_utf8(work)) {
        (Ok(h), Ok(w)) => Ok((
            crate::git::FileLines::parse(&h),
            crate::git::FileLines::parse(&w),
        )),
        _ => Err(crate::git::REFUSE_STALE.to_string()),
    }
}
