# COMMITS 图中的提交比较

Source Control 的 COMMITS 图支持把 commit 与当前工作区比较，或比较两个 commit。
比较结果都在现有的只读 side-by-side diff 标签页中显示，不新增编辑器模式。

## 入口与行为

### 与工作区比较

* 右键 commit 行 → **Compare with Working Tree**。
* 后台执行 `git diff <commit>`：左栏是该 commit，右栏是当前工作区，
  包含已暂存和未暂存的已跟踪文件修改。
* 未跟踪文件按 `git diff` 的语义不参与比较。
* 标签页标题为 `git diff <短 hash>`；同一比较再次打开会复用已有标签页。
* 无差异时沿用现有的 `(no changes)` 展示；git 失败在状态栏显示
  `Compare failed: ...`，错误全文同时写入 Git 输出日志。
* 该动作不改变当前选中行，也不改变比较基准或比较对象的高亮。

### 右键选择两个 commit（方式 a）

* **Select for Compare**：当前右键的 commit 不是比较基准时显示。把该
  commit 设为比较基准（anchor）并高亮，清掉旧的比较对象（peer）。不改变
  当前选中行，不打开该 commit 的补丁。状态栏提示
  `Selected <短 hash> for compare`。
* **Unselect for Compare**：右键当前比较基准时显示（替代
  `Select for Compare`）。清除比较基准与比较对象高亮，不改变当前选中行、
  不打开或切换标签页。状态栏提示 `Unselected <短 hash> for compare`。
  之后右键该 commit 恢复显示 `Select for Compare`。
* **Compare with Selected (<基准短 hash>)**：仅当已有基准，且当前右键的
  commit 不是基准时显示（与 Explorer 的 Compare with Selected 一致）。
  执行 `git diff <基准> <右键 commit>`，先选为左、右键为右；打开
  `git diff <基准短 hash>..<右键短 hash>` 标签页，成功打开后把右键 commit
  设为 peer 高亮，基准保持不变，两个 commit 都保留高亮，可以继续用于下一次
  比较。
* 只有比较 diff 成功打开后才更新高亮；失败时在状态栏显示
  `Compare failed: ...`，不修改基准与 peer 状态；被后续 git view 请求取代
  的请求同样不改动高亮。
* 加载期间用户移动选中行、重新选择比较基准、Unselect for Compare 或清空图
  后，该请求已经过期：比较 diff 仍可打开，但回调不再写回 anchor/peer；
  后台 `set_rows` 刷新本身不会使请求过期。

### Ctrl+点击（方式 b）

* 先普通点击第一个 commit：保持现有行为，选中它并打开它的补丁标签页。
* 再 **Ctrl+点击**（同时兼容 Cmd/SUPER，适配不同终端）第二个 commit：
  * 立即执行 `git diff <当前选中> <点击行>`，左为当前选中、右为点击行；
    标签页标题为 `git diff <选中短 hash>..<点击短 hash>`，并聚焦编辑器。
  * 当前选中行保持主高亮，不改变当前选中，不打开第二个 commit 的补丁。
  * 比较 diff 成功打开后，点击行加次级高亮（peer），当前选中的第一个
    commit 同时成为比较基准（anchor），之后右键第三个 commit 也能看到
    Compare with Selected；失败、请求被取代，或加载期间移动选择/重选基准/
    清空图时，不改变原有高亮状态。
* 没有选中行时 Ctrl+点击 等同普通点击（选中并打开补丁）。
* Ctrl+点击当前已经选中的同一行不发比较，按普通点击处理。

## 高亮状态

* `selected` 保持原有的主选中样式（指针/键盘焦点样式不变）。
* 参与比较的基准（anchor）与比较对象（peer）使用另一种明显的次级高亮：
  不同底色 + 左侧 `▎` 色条；card（surfaces）主题与普通 boxed 主题都区分。
  基准色条与 peer 色条使用不同颜色，便于分辨两侧角色。
* 高亮按 commit hash 保存，在 `set_rows` 刷新时按 hash 重新定位；某个
  commit 不在新图中就清掉对应高亮。
* `clear()` 与切换仓库时清空基准和 peer；`clear_compare()`（Unselect for
  Compare）清除基准和 peer 但保留选中行，并递增比较版本。
* 普通点击或键盘移动选择（`select` / 上下移动 / Home / End / 翻页）清掉
  peer，但保留 anchor；Select for Compare 可以覆盖 anchor 并清掉旧 peer。

## 涉及文件

* `src/git/diffs.rs`：`diff_against_commit`、`diff_between_commits`，复用
  `diff_text`（自动带 `--no-color --no-ext-diff`）。
* `src/git.rs`：导出新 diff 函数。
* `src/widgets/diff.rs`：`GitDiffKind::AgainstCommit(String)` 与
  `GitDiffKind::BetweenCommits { left, right }`。
* `src/app/diff_merge.rs`：`rebuild_diff_view` 接入两种新类型；工作区比较
  标签页随 git 状态刷新自动重建。
* `src/widgets/commit_graph.rs`：`compare_anchor` / `compare_peer` 状态、
  hash 刷新恢复、双高亮绘制与清理规则、`clear_compare()`，以及
  `compare_epoch` 版本号（选择、基准、高亮或清空变化时递增，供异步比较回调
  判断请求是否过期）。
* `src/app/scm.rs`：右键菜单比较分组（基准上的 `Select for Compare` 替换为
  `Unselect for Compare`）、`CommitAction` 扩展、后台取 diff 并调用
  `open_git_diff_side_by_side`、成功回调前校验请求版本与选择/基准上下文；
  Ctrl+点击 与 `Compare with Selected` 成功后保留 anchor/peer 高亮，手动
  `Unselect for Compare` 清除选择。
* `src/app/mouse_input.rs`：commit 行点击分支处理 `CONTROL` / `SUPER`。
* `src/i18n.rs`：新增 `Compare with Working Tree`、
  `Compare with Selected ({})` 与 `Unselect for Compare`（动态标签在构造时
  取翻译模板再替换 `{}`）。
* `src/release_notes/unreleased/commit-compare.md`：发布说明片段。

## 边界与风险

* 未跟踪文件不包含在 `git diff` 中；暂存与未暂存的跟踪文件修改都包含。
* 大 diff 的渲染继续沿用现有 diff 的 deadline/coarse 处理，不引入新路径。
* 比较 diff 在 `spawn_git_view` 后台线程取数；新的 git view 请求会替代
  尚未落地的旧请求（现有行为）。不产生新 git view 的用户操作（方向键
  移动选择、Select / Unselect for Compare、清空图）通过 `compare_epoch`
  使旧请求过期；`set_rows` 重排不递增版本，仅按 hash 重新定位高亮。
* 不同终端对 Ctrl+点击的捕获不同；终端上报 SUPER 时也能识别 Cmd+点击，
  若终端把组合点击吞掉或转成右键，则只能走右键菜单路径。
* 右键菜单是 `MenuLook::Panel`，静态项（含 `Unselect for Compare`）交给
  `ContextMenu::localize`；动态的 `Compare with Selected ({})` 必须在构造
  菜单项时先取 `i18n::tr("Compare with Selected ({})")` 再把 `{}` 替换成
  基准短 hash。

## 回归方式

1. `cargo build --bin croft`
2. 真实 PTY 功能验证（最新二进制、真实鼠标/键盘事件）：
   `python3 docs/commit_compare_pty_test.py`
3. 真实 PTY 通过后再运行定向单元/集成测试：
   * `cargo test git::tests::diff_against_commit_and_between_commits_match_git`
   * `cargo test widgets::commit_graph`
   * `cargo test app::tests::scm`
   * `cargo test app::tests::diff_merge`
   * `cargo test app::tests::right_click`
   * `cargo test git::recorded_calls`
4. `cargo fmt --check`
5. `cargo clippy --all-targets -- -D warnings`
6. `python3 -m unittest discover -s scripts/tests`
