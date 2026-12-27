# Go to File 默认仅文件名搜索与 `+` 目录搜索

状态：**已实现**（2026-12-27）

本文记录 Go to File（`Ctrl+P` / `Cmd+P`）的两项搜索范围调整：

1. 默认的 **search files by names** 只匹配最终的文件名，不再匹配目录（路径）。
2. 新增 `+` 开关：输入 `+` 切换到 **search by file & directory**，同时匹配文件名和目录；删除 `+` 又切换回默认的仅文件名搜索。

相关代码与文档：

- 查询解析、前缀缓存与并行打分：`crates/croft-software-widgets/src/widgets/file_finder.rs`
- `file_name` 与目录路径在首页排行中的展示：同一文件 `render_file_finder` / `render_finder_card`
- 文件索引：`crates/croft-software-core/src/file_index.rs`
- 真实 PTY 回归：`docs/quick_open_directory_search_pty_test.py`
- 既有 Quick Open 前缀与退格回退：`docs/QUICK_OPEN_PREFIX.md`

## 1. 需求

1. 默认 `Search files by name` 模式不匹配目录，只匹配最终文件名。例如搜索 `alpha` 时，`src/alpha_file.rs` 命中，但 `alpha/only_here.txt` 不命中；搜索 `src` 时无匹配（目录名不算）。
2. 输入 `+` 切换到 `search by file & directory`（目录搜索）：同时匹配文件名和相对路径中的目录名。
3. 删除 `+` 又切换回 `search files by names`，只匹配文件名、不匹配目录。

## 2. 行为定义

- **`+` 是查询中的模式字符，保留在输入框里**：用户能看到自己输入的 `+`，用 `Backspace` / `Delete` 删除它即回到默认模式；不需要额外的模式切换快捷键，也不改变既有 `#`、`>`、`@`、`:` 前缀的路由行为。
- **位置不限**：`alpha+`、`+alpha`、`alp+ha` 都切换到目录搜索；存在多个 `+` 时同样处于目录搜索，删掉全部 `+` 才回到仅文件名模式。
- **`+` 本身不参与匹配**：解析匹配词时去掉所有 `+` 并修剪两侧空白，再转小写。例如 `alpha+` 匹配词为 `alpha`。
- **单独输入 `+`**：匹配词为空，仍列出工作区已索引的文件（和空查询一样），继续输入即进入目录搜索；`+:行号` 没有文件部分，结果为空。
- **匹配范围**：
  - 默认（无 `+`）：精确文件名、文件名前缀、文件名子串、文件名内的模糊子序列；**目录名不参与**任何一级匹配或打分。
  - 有 `+`：保留原有文件与目录联合匹配层级——文件名精确 > 文件名前缀 > 文件名子串 > 路径子串 > 模糊子序列（覆盖完整相对路径）。
  - 空白分词（`#979`）：默认每个词只匹配文件名；有 `+` 时每个词可匹配文件名或目录，顺序不限。
  - `:line` / `:line:col` / `:line-line` 行提示（`#472`）在两种模式下都先剥离再匹配，例如 `src+:2` 的匹配词为 `src` 且带第 2 行提示。`+` 在行提示之前或之后都有效：`alpha:12+`、`alpha:2-5+`、`alpha:+` 会先去掉 `+` 再解析行提示（完整提示带行号过滤，未输完的 `alpha:+` 在提示输入期间继续匹配 `alpha`）。
- **渲染高亮**（surfaces 主题）：默认只高亮文件名中的命中字符，目录部分不高亮；有 `+` 时延续按“文件名连续片段优先，其后完整路径”的既有高亮逻辑。输入行的占位符更新为 `Search files by name — + searches folders, :line to jump`（仍包含 `Search files by name`）。
- **空查询与索引**：不改文件索引内容（索引仍只包含文件，不含目录项）；目录搜索是让文件的相对路径参与匹配，结果仍是文件。
- **边界说明**：`+` 成为保留的模式字符，因此不能按字面用 `+` 精确搜索含 `+` 的文件名；仍可用不含 `+` 的其他文件名片段或模糊子序列找到该文件。

## 3. 实现要点

全部搜索逻辑在 `crates/croft-software-widgets/src/widgets/file_finder.rs`：

- `split_dir_toggle(query) -> (Cow<'_, str>, bool)`：对整条查询解析 `+`：包含 `+` 则返回去掉所有 `+` 的 `Cow::Owned(String)` 和 `true`（目录搜索），否则返回 `Cow::Borrowed(query)` 和 `false`（保持键入路径零额外分配）。
- `ParsedQuery::parse(query)`：统一的查询解析入口，**先**去掉 `+`，**再**用 `split_line_hint` 切出行提示并记录 `cut` 与文件部分长度；`refresh_results_waiting`、`FileFinder::line_hint()` 与 `render_finder_card` 全部复用它，`alpha:12+`、`alpha:2-5+`、`alpha:+` 的 `:line` 解析因此不会因尾部 `+` 失败。
- `refresh_results_waiting`：
  - 在空匹配词判断之前取出解析结果；`entries_have_filename` 的精确文件名回退使用去掉 `+` 后的字面查询（仅针对 `alpha:` 这类被截断的冒号文件名）。
  - `PreparedNeedle` 携带 `search_dirs`；并行打分任务 `ScoreTask` / `score_entries_parallel` 同步传递该标志。
  - `prefix_cache` 的类型改为 `(needle, search_dirs, indices)`，前缀缩窄只复用相同模式，缓存 `retain` 也按模式隔离；避免 `alpha` 与 `alpha+`（去掉 `+` 后同一匹配词）互相复用错误结果。
- 打分：`PreparedNeedle::score` 与 `score_single_term` 在无 `+` 时跳过路径子串检查，并将模糊评分限制在最终文件名（以 0 为文件名起点）；有 `+` 时保持原有完整路径行为。
- 高亮：`finder_match_offsets` 增加 `search_dirs`；无 `+` 时只对文件名片段调用 `match_offsets`，有 `+` 时对完整 `rel` 调用。
- 渲染：`render_finder_card` 用 `ParsedQuery::parse` 得到高亮用文件查询词与 `search_dirs`，占位符更新为 `Search files by name — + searches folders, :line to jump`；`render_file_finder`（boxed）的列表行不需要改（无命中高亮）。

## 4. 验证

### 4.1 真实 PTY 回归

`docs/quick_open_directory_search_pty_test.py`（复用 `docs/vim_pty_test.py::RealCroftPty`，最新 `cargo build --bin croft` 产物）：

- 两种主题：boxed（`theme: "black"`）与 surfaces（省略 `theme` 的默认主题）。
- 默认 `alpha` 只列出 `src/alpha_file.rs`，不列出目录匹配的 `alpha/only_here.txt`；surfaces 计数为 `1 match`。
- 追加 `+`（`alpha+`）：出现 `only_here.txt`，surfaces 计数为 `2 matches`；`Backspace` 删除 `+` 后目录匹配消失、回到 `1 match`。
- 默认 `src`：无匹配（surfaces `0 matches` + `No matching files`，boxed `No matches for 'src'`）；追加 `+`（`src+`）列出 `src` 下所有文件；再删 `+` 回到无匹配。
- 前缀 `+alpha`：目录匹配出现；逐字删掉 `alpha` 再删 `+`，重新输入 `alpha` 只匹配文件名。
- `Home` 后在开头插入 `+`（`+alpha`），分别用 `Backspace` 与 `Home`+`Delete` 删除 `+` 回到仅文件名。
- `End` 后 `Left` 两次在中间插入 `+`（`alp+ha`），`Backspace` 删除后回到仅文件名。
- 行提示后的 `+`：`alpha:5+` 与 `alpha:2-8+` 仍解析行提示并切换到目录搜索（只有 10 行的 `alpha/only_here.txt` 命中第 5 / 第 8 行，只有 2 行的 `src/alpha_file.rs` 被行过滤排除）；删除尾部 `+` 后回到仅文件名匹配（`only_here.txt` 消失）。`alpha:+` 在未输完行提示时也切换目录搜索，删掉 `+` 和 `:` 后回到 `alpha` 的仅文件名结果。
- bracketed paste 粘贴 `+alpha` 同样切换到目录搜索。
- `Shift`+`+` 的 Kitty CSI-u（`\x1b[43;2u`）与 xterm modifyOtherKeys（`\x1b[27;2;43~`）编码同样切换到目录搜索。
- 两个主题、成功路径退出码均为 0；失败时仅在 `finally` 中清理 PTY。

运行方式：

```bash
cargo build --bin croft
python3 docs/quick_open_directory_search_pty_test.py
```

### 4.2 定向单元测试（真实 PTY 通过后再运行）

- `cargo test -p croft-software-widgets widgets::file_finder`：
  - 新增 `default_matches_only_final_file_name_and_plus_searches_folders`：覆盖默认仅文件名、`alpha+`/`+alpha`/`alp+ha`/`++alpha++`、`src+`、`Backspace`/`Delete` 删除 `+`、单独 `+`、`+:2`、空白分词、`:line` 在 `+` 前/中/后（`src:2+`、`src:2-5+`、`src:+`、`src:+2`）、`score_entry` 两种模式、模糊子序列范围。
  - 新增 `plus_toggle_does_not_reuse_the_other_modes_prefix_cache`：`alpha` → `alpha+` → `alpha` 与 `src+` → `src` 的前缀缓存隔离。
  - 更新 `line_suffix_parsing_splits_hints_and_respects_literal_colon_filenames`（`alpha:236-239+`、`alpha:236+`、`alpha:236:7+`、`+alpha:236`、`alpha:+`、bare `+:236`/`::+`）、`a_line_hint_lists_only_files_that_have_the_line`（`a.ts:318+`、`a.ts:40-120+`、`api/a.ts:318+`、`a.ts:+`）、`ranking_orders_match_tiers_paths_and_empty_query`、`space_separated_terms_match_paths_and_commands_in_any_order`（含 `vscode launch:12+`）、`fuzzy_score_and_match_offsets_handle_unicode_and_bonuses`、`multi_root_index_survives_root_names_whose_lowercase_changes_byte_length` 与 `prefix_cache_and_parallel_pool_match_fresh_scan`，覆盖默认/`+` 两种模式及并行打分路径。
- `cargo test --bin croft app::tests::files::quick_open`：
  - 新增 `quick_open_plus_toggles_folder_search_and_default_is_name_only`：覆盖 `App::handle_key` 键入 `+`、`Backspace`、`Home`+`Delete`、`+src` 不做模式前缀路由、`handle_paste("alpha+")` 以及 `alpha:2-5+` 的 `line_hint()`。
- 回归其他受影响模块：`app::tests::palette::quick_open`、`app::tests::golden`（含 `quick-open` golden）、`app::tests::key_ledger`、`app::tests::navigation::nav_history_records_file_opens_and_go_to_line_not_cursor_motion`。

### 4.3 验证记录（2026-12-27）

- 先构建最新 `cargo build --bin croft`，再运行 `python3 docs/quick_open_directory_search_pty_test.py`：通过（boxed 与 surfaces 两轮；覆盖 `alpha:5+`、`alpha:2-8+`、`alpha:+` 等行提示与 `+` 的组合、终端输入编码和粘贴场景；退出码 0）。
- 同一最终二进制回归相关 Quick Open PTY：`python3 docs/quick_open_prefix_pty_test.py`（boxed/surfaces、右键菜单与设置菜单入口）与 `python3 docs/quick_open_nav_highlight_pty_test.py`（truecolor 与 16 色）均通过。
- 审查反馈（`:line` 先于 `+` 解析导致 `alpha:12+` 失败）修复后，重新构建最新二进制并复跑上述真实 PTY 全部通过，再运行定向单测：
  - `cargo test -p croft-software-widgets widgets::file_finder`：**24 passed, 0 failed, 1 ignored**。
  - `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test --bin croft app::tests::files::quick_open`：**2 passed, 0 failed**。
  - `app::tests::palette::quick_open`：**10 passed, 0 failed**。
  - `app::tests::golden`：**28 passed, 0 failed**。
  - `app::tests::key_ledger`：**21 passed, 0 failed**。
  - `app::tests::files::`：**75 passed, 0 failed, 1 ignored**。
  - `app::tests::navigation::nav_history_records_file_opens_and_go_to_line_not_cursor_motion`：**1 passed, 0 failed**。
- 说明：本记录中的单测数字来自功能实现后的定向运行；真实 PTY 在单测前已通过。

## 5. 测试覆盖核对（改动分支 → 覆盖用例）

| 改动分支 | 覆盖用例 |
| --- | --- |
| 默认无 `+`：仅文件名匹配（不匹配目录） | `default_matches_only_final_file_name_and_plus_searches_folders`、`ranking_orders_match_tiers_paths_and_empty_query`、`space_separated_terms...`、`quick_open_plus_toggles...`、真实 PTY `alpha`/`src` 默认场景 |
| 有 `+`：文件名 + 目录路径匹配（含模糊子序列） | 同上及 `prefix_cache_and_parallel_pool_match_fresh_scan`（并行池 `sub_00+`）、PTY `alpha+`/`src+`/`+alpha`/`alp+ha`/粘贴 `+alpha` |
| `+` 在末尾 / 开头 / 中间及多个 `+` | 单测 `alpha+`/`+alpha`/`alp+ha`/`++alpha++`；PTY 末尾、`Home` 开头、中间与粘贴 |
| 删除 `+` 切换回默认（Backspace / Delete） | 单测 `pop_char`、`delete_char`；App 测试 Backspace、Home+Delete；PTY 两种删除方式 |
| 空匹配词 + 单独 `+` / `+:line` 空结果 | 单测单独 `+` 与 `+:2`；PTY `+` 前缀场景 |
| `:line` 提示在 `+` 之前/中间/之后，及行过滤 + 目录搜索 | 单测 `line_suffix_parsing...`（`alpha:236-239+`、`alpha:236+`、`alpha:236:7+`、`+alpha:236`、`alpha:+`、`+:236`）、`default_matches...`（`src:2+`、`src:2-5+`、`src:+`）、`a_line_hint_lists...`（`a.ts:318+`、`a.ts:40-120+`、`api/a.ts:318+`、`a.ts:+`）、`space_separated...`（`vscode launch:12+`）；App 测试 `alpha:2-5+`；PTY `alpha:5+`、`alpha:2-8+`、`alpha:+`（boxed/surfaces） |
| 空白分词在两种模式下的匹配范围 | 单测 `space_separated_terms_match_paths_and_commands_in_any_order`、`src other` / `src+ other` |
| 前缀缓存模式隔离与并行打分路径 | `plus_toggle_does_not_reuse_the_other_modes_prefix_cache`、`prefix_cache_and_parallel_pool_match_fresh_scan` |
| surfaces 高亮仅文件名 / `+` 高亮路径 | `fuzzy_score_and_match_offsets_handle_unicode_and_bonuses`（`finder_match_offsets` 两种模式） |
| 键入、粘贴与不做 Quick Open 模式前缀路由 | App 测试 `quick_open_plus_toggles...`（`type_keys("+")`、`+src`、`handle_paste("alpha+")`）；PTY bracketed paste |
| `+` 的终端输入编码（普通字节、Kitty CSI-u、xterm modifyOtherKeys、Bracketed paste） | PTY 普通 `+`、粘贴 `+alpha`、`\x1b[43;2u`、`\x1b[27;2;43~`（boxed/surfaces 两轮） |
| 主题与渲染（boxed/surfaces） | PTY boxed（`theme: "black"`）与 surfaces（默认主题）两轮 |
