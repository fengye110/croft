# COMMITS 图中的提交详情与比较

Source Control 的 COMMITS 图支持查看单个 commit 或两个 commit 的比较，并在
Source Control 面板内进入只读的「历史详情态」：CHANGES 列出改动的文件，
COMMIT 只读显示 message(s)，点击某个文件才打开该文件的只读 side-by-side
diffview。不再为单个 commit 打开整份补丁标签页，也不再为两个 commit 的比较
自动打开整对 diff 标签页；`Compare with Working Tree` 仍沿用原有的标签页行为。

## 单个 commit 详情

* 点击 COMMITS 中的一行，或把键盘焦点移到 COMMITS 后按 `Enter`：选中该行并
  在 Source Control 面板显示它的详情。状态栏显示 `Showing commit <短 hash>`。
* 后台执行 `git::commit_message` 读取完整 message，以及
  `git show --format= -m --first-parent --name-status -z -M <hash>` /
  `--numstat -z` 读取改动文件列表（根 commit 与 merge commit 均按第一父提交
  显示带入的改动）。
* CHANGES 文件行按 `A`/`M`/`D`/`R` 徽章显示新增、修改、删除、重命名，并带
  增删行数；重命名条目保留旧路径 `old_path`。标题显示文件数与总增删统计。
* 点击文件行或聚焦文件列表按 `Enter`：后台执行
  `git show --format= -m --first-parent -M <hash> -- <old_path?> <path>`，
  打开只读 side-by-side diff 标签页，标题左右分别显示
  `<旧文件名?> @ <父提交真实短 hash>` 与 `<文件名> @ <短 hash>`（根提交没有
  父版本，左侧显示 `/dev/null`；重命名同时传旧、新路径，标题只显示文件名，
  避免深层路径把 commit 号挤出可见宽度）。重复打开同一文件复用已有标签页；
  标签为静态 `DiffSource::Static`。
* 已删除文件、新增文件同样用该路径打开对应版本的 diff。

## 比较两个 commit

### 与工作区比较（保持原有行为）

* 右键 commit 行 → **Compare with Working Tree**。
* 后台执行 `git diff <commit>`：左栏是该 commit，右栏是当前工作区，包含已暂存
  和未暂存的已跟踪文件修改；未跟踪文件不参与比较。
* 标签页标题为 `git diff <短 hash>`；同一比较再次打开复用已有标签页。
* 无差异时显示 `(no changes)`；git 失败在状态栏显示 `Compare failed: ...`，
  错误全文同时写入 Git 输出日志。
* 该动作不改变当前选中行，也不改变比较基准或比较对象的高亮。

### 右键选择两个 commit（方式 a）

* **Select for Compare**：把该 commit 设为比较基准（anchor）并高亮，清掉旧
  peer。不改变当前选中行，不打开详情或标签页；状态栏提示
  `Selected <短 hash> for compare`。
* **Unselect for Compare**：右键当前比较基准时显示（替代 Select for Compare）。
  清除比较基准与比较对象高亮，不改变选中、不打开或切换标签页；状态栏提示
  `Unselected <短 hash> for compare`。之后右键该 commit 恢复显示
  `Select for Compare`。
* **Compare with Selected (<基准短 hash>)**：仅当已有基准，且右键的 commit 不是
  基准时显示。后台读取两端 message 与
  `git diff --name-status/--numstat -z -M <基准> <右键>` 的改动文件，成功后进入
  **比较详情态**：
  * COMMIT 只读显示两条 message，每条前带各自短 hash 标签、两条之间空一行；
    标题右侧显示 `<左短 hash>..<右短 hash>`。
  * CHANGES 列出两 commit 之间的差异文件；点击文件打开左右标题分别为
    `<旧文件名?> @ <左短 hash>` 与 `<文件名> @ <右短 hash>` 的单文件只读 diff
    （`git diff -M <left> <right> -- <old_path?> <path>`）。
  * 状态栏显示 `Showing changes <左短>..<右短>`；不自动打开整对 diff 标签。
  * 成功进入详情后把右键 commit 设为 peer 高亮，基准保持不变，两个 commit
    同时高亮，基准可继续用于下一次比较。
* 只有比较详情成功加载后才更新高亮；失败时状态栏显示 `Compare failed: ...`，
  不修改基准与 peer 状态；被后续 git view 请求取代的请求不改动状态。
* 加载期间用户移动选中行、重新选择比较基准、Unselect for Compare 或清空图后，
  该请求已经过期：回调被丢弃，不进入比较详情、不写回 anchor/peer；后台
  `set_rows` 刷新本身不会使请求过期。

### Ctrl+点击（方式 b）

* 普通点击（或键盘 `Enter`）一个 commit：选中它并进入它的单 commit 详情。
* **Ctrl+点击**（同时兼容 Cmd/SUPER）另一个 commit：以当前选中为左、点击行为
  右发起比较，进入比较详情；选中行保持主高亮，不改变选中、不打开点击行的
  补丁或整对 diff 标签。成功后点击行加次级高亮（peer），当前选中行成为 anchor。
* 没有选中行时 Ctrl+点击等同普通点击（进入该 commit 详情）。
* Ctrl+点击当前已经选中的同一行不发比较，按普通点击处理。

## 历史详情态的界面与操作

详情态与工作区保持相同的布局动作，除了数据来源不同、没有写操作：

* **只读 COMMIT 消息框**
  * 完整显示 message（比较时带短 hash 标签与空行分隔），不显示文本光标，
    不接受输入、粘贴、Backspace 或 Enter；普通字符不写入工作区提交草稿。
  * 上下、PageUp/PageDown、Home/End 滚动长 message（最多 6 行可见内容），
    滚动位置在首尾 clamp，不越界；面板拉高时滚动位置收回到新的最大滚动量。
  * 标题右侧始终显示当前短标识与 `✕` 关闭按钮（点击 `✕` 退出详情）。
  * 点击 COMMIT 标题或非 Message 焦点按 `B`（与工作区一致：Message 焦点不
    切换）折叠/展开只读消息框，复用工作区的 `commit_collapsed` 状态；折叠后
    Message Tab stop 离开循环，由 `settle_keys` 修正当前 stop。
  * 拖拽消息框下方的分隔条调整只读消息框内容行数（1..=`MESSAGE_MAX_ROWS`）。
    详情使用独立的 `detail_message_rows`，不改工作区提交框高度；未拖拽时按
    message 行数自适应（1..=`MESSAGE_MAX_ROWS` 内容行）。面板较矮时为分隔线、
    CHANGES 标题和至少一行文件保留空间。
* **只读 CHANGES 文件列表**
  * 外观与工作区列表一致（图标、徽章、选中/悬停底色、滚动条），不提供
    stage/unstage/discard 动作或行操作图标。
  * 点击标题或 `Left`/`Right` 折叠/展开（焦点在文件列表）。折叠后只保留标题、
    文件数与总增删统计，标题贴底停在 COMMITS 上方（与工作区折叠 section 一致）；
    文件行隐藏、`entry_at_y` 不命中、滚动与滚动条拖动忽略、`Enter` 不打开文件。
    展开后恢复顶部标题，选中行滚入视口。
  * 上下移动选择、滚动条拖动、`Enter`/点击打开对应文件的只读 diffview。
  * Tab 顺序：只读消息区（未折叠）→ CHANGES 文件列表（非空）→ COMMITS。
* **COMMITS 图**：仍可上下/翻页/Home/End 选择，`Enter` 打开选中 commit 详情，
  `Left`/`Right` 折叠/展开图（原行为）。顶部拖拽分隔条仍调整 COMMITS 高度；
  详情拖拽消息框分隔条只移动 CHANGES，不移动 COMMITS。
* **退出详情**
  * `Esc` 在 Source Control 中先退出详情回到工作区（CHANGES 恢复工作区
    entries、COMMIT 恢复可编辑提交框和 Commit 按钮）；再按 `Esc` 才切回
    Explorer。
  * 点击 COMMIT 标题右侧 `✕`、离开 Source Control 视图、切换仓库同样退出
    详情，并把状态栏从 `Showing commit ...` / `Loading ...` 恢复为
    `Showing working changes`（原本不在详情上下文中时不动状态栏）。
  * 进行中的详情加载、比较加载与详情内单文件 diff 加载都带 `detail_request`
    令牌；退出详情、离开视图、切换仓库（含多仓库下点击 REPOSITORIES 切换活动
    仓库）都会使它过期，旧回调不会把详情或旧文件 diff 弹回。Compare with
    Working Tree 打开 `git diff <短 hash>` 标签的 `Loading git diff <短 hash>…`
    是独立加载（不走令牌、不会过期），不属于详情上下文，离开视图不会改写它
    的状态；只有 `Loading git diff <左>..<右>…` 的两 commit 比较加载算详情加载。
* **只读保护**：详情态禁用 `Ctrl+Enter`（提交并推送）、`Cmd`/`Ctrl+A`
  （全选工作区改动）、`Cmd`/`Ctrl+S`（暂存选中）；工作区写操作不可触发。
  后台 `set_status` 仍更新工作区 `entries` 与状态，但不覆盖详情，退出详情后
  恢复显示最新工作区。
* **退出详情后的恢复**：`commit_collapsed` 与工作区共享；`detail_changes_collapsed`、
  `detail_message_rows`、`detail_selected`、`detail_scroll`、`detail_message_scroll`
  在退出详情时重置。详情之间切换保留 CHANGES 折叠与拖拽高度，重置选择/滚动。

## 高亮状态

* `selected` 保持原有主选中样式；基准（anchor）与比较对象（peer）使用次级
  高亮：不同底色 + 左侧 `▎` 色条（card/surfaces 与 boxed 主题均区分，色条颜色
  不同）。
* 高亮按 commit hash 保存，`set_rows` 刷新时按 hash 重新定位，某个 commit
  不在新图中就清掉对应高亮；`clear()` 与切换仓库清空基准和 peer；
  `clear_compare()`（Unselect for Compare）清除基准与 peer 但保留选中行并递增
  比较版本；普通点击或键盘移动只清 peer、保留 anchor；Select for Compare 可以
  覆盖 anchor 并清掉旧 peer。

## 涉及文件

* `src/git/changes.rs`：`ChangeEntry.old_path`、`ChangeKind::CommittedAdded/`
  `CommittedModified/CommittedDeleted/CommittedRenamed`、`parse_name_status_z`、
  `commit_changes`、`changes_between_commits`。
* `src/git/diffs.rs`：`show_commit_entry_diff`、`diff_entry_between`（均传
  `--literal-pathspecs`，路径中的 `:`/`*` 等按字面 pathspec）；`diff_text` 支持
  前置 `--literal-pathspecs` 全局选项，同时保留 `--no-color --no-ext-diff`。
* `src/git.rs`：导出新函数；`show_commit` 仅在 `#[cfg(test)]` 下导出（旧补丁标签
  测试用）。
* `src/widgets/source_control.rs`：`detail`、`detail_selected`、`detail_scroll`、
  `detail_changes_collapsed`、`detail_message_scroll`、`detail_message_rows`、
  `detail_close_area`、`detail_request` 字段。
* `src/widgets/source_control/detail.rs`：详情类型 `CommitDetail` /
  `CommitDetailMode` / `CommitDetailMessage`、message 行拆分、选择/滚动/请求
  令牌与重置逻辑。
* `src/widgets/source_control/render.rs`：`render_commit_detail`（只读消息框、
  分隔条、COMMIT/CHANGES 折叠标题贴底、文件行与滚动条）。
* `src/widgets/source_control/change_list.rs`、`key_stops.rs`、`clicks.rs`、
  `message.rs`：详情分支的列表命中、Tab stops、折叠、点击与无文本光标。
* `src/app/scm.rs`：`open_commit_detail`、`open_commit_diff_between`、
  `open_commit_detail_entry`、`close_commit_detail`、详情键盘处理、只读快捷键
  保护、Esc 退出与维护比较高亮。
* `src/app/mouse_input.rs`：COMMIT 行点击进入详情、关闭按钮点击、Ctrl/Super
  比较手势、分隔条拖拽入口沿用 `SplitterDrag::ScmMessage`。
* `src/app/workbench.rs`：离开 Source Control 清详情；`ScmMessage` 拖拽在详情
  态写 `detail_message_rows`，工作区写 `message_rows`。
* `src/app/key_input.rs`、`src/app/frame.rs`：详情态不当作文本输入；屏幕阅读器
  详情播报（commit details / changed files）。
* `src/widgets/commit_graph.rs`：`compare_anchor` / `compare_peer` 状态、hash
  刷新恢复、双高亮绘制与清理规则、`clear_compare()`，以及 `compare_epoch` 版本号
  （选择、基准、高亮或清空变化时递增，供异步比较回调判断请求是否过期）。
* `src/widgets/diff.rs`、`src/app/diff_merge.rs`：`GitDiffKind::AgainstCommit`
  （Compare with Working Tree）与 `GitDiffKind::BetweenCommits`（兼容重建路径）。
* `docs/commit_detail_pty_test.py`、`docs/commit_compare_pty_test.py`、
  `docs/source_control_resize_pty_test.py`：真实 PTY 回归脚本。

## 边界与风险

* 未跟踪文件不包含在 `git diff` / 提交详情中；暂存与未暂存的跟踪修改包含在
  Compare with Working Tree 中。
* merge commit 的详情按第一父提交的差异显示，与旧 `git show -m --first-parent`
  一致。
* 大 diff 的渲染沿用现有 diff 的 deadline/coarse 处理；详情数据在
  `spawn_git_view` 后台线程读取，新的 git view 请求替代尚未落地的旧请求；通过
  `detail_request` / `compare_epoch` / selected / anchor 校验使过期回调丢弃。
* 文件路径来自 git 输出，可能包含 `:`、`*`、空格等；单文件 diff 显式使用
  `--literal-pathspecs`，不会把路径当成 pathspec magic。
* 不同终端对 Ctrl+点击的捕获不同；终端上报 SUPER 时也能识别 Cmd+点击，否则
  使用右键菜单。
* 详情仅存在于 Source Control 面板；离开视图会退出详情，再次进入回到工作区。
* 右键菜单是 `MenuLook::Panel`，动态的 `Compare with Selected ({})` 必须在构造
  菜单项时先取翻译模板再把 `{}` 替换成基准短 hash。

## 回归方式

1. `cargo build --bin croft`
2. 真实 PTY 功能验证（最新二进制、真实鼠标/键盘事件）：
   * `python3 docs/commit_detail_pty_test.py`
   * `python3 docs/commit_compare_pty_test.py`
   * `python3 docs/source_control_resize_pty_test.py`
3. 真实 PTY 通过后再运行定向单元/集成测试：
   * `cargo test git::tests::commit_detail`
   * `cargo test git::tests::diff_against_commit_and_between_commits_match_git`
   * `cargo test widgets::source_control::tests::commit_detail`
   * `cargo test app::tests::scm`
   * `cargo test app::tests::diff_merge`
   * `cargo test git::recorded_calls`
4. `cargo fmt --check`（本次新增/修改的代码已按 rustfmt 对齐；仓库既有文件
   与当前 rustfmt 版本的格式差异属于基线，不在本次改动范围）
5. `cargo clippy --all-targets`（当前环境有既有基线告警，不在本次改动范围；
   检查输出中本次新增/修改文件是否有新告警）
6. `python3 -m unittest discover -s scripts/tests`

已知基线：`app::tests::scm::copy_permalink_links_selection_head_remote_and_refuses_unpushed_or_empty`
在带 `SSH_CONNECTION` 的环境中会失败，与本次改动无关。
