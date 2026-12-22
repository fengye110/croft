# Vim Ex 命令 `:vsp` 垂直切分支持（及 `:vs[plit]` / `:sp[lit]` 缩写）

本文记录 Croft Vim 模式 Ex 命令 `:vsp`（垂直切分，左右并排）的缺陷定位、修复方案、边界、风险与回归测试。相关代码与文档：

- Ex 命令处理：`src/app/editor_input.rs::vim_run_ex`、`split_ex_verb`、`vim_complete_cmdline`
- 分屏实现：`src/app/editor_tabs.rs::split_editor`（左右并排）、`split_editor_dir`（四方向）
- 布局方向：`src/app/editor_layout.rs::SplitDir`
- Vim 键位映射：`src/app/editor_input.rs` 的 `VimAction::SplitEditor`（`Ctrl+w s`，上下）与 `VimAction::VsplitEditor`（`Ctrl+w v`，左右）
- 测试：
  - 实现层：`src/app/tests/vim.rs`
  - 真实 PTY：新增 `docs/vim_vsplit_pty_test.py`（复用 `docs/vim_pty_test.py` 的 `RealCroftPty`）
- 相关文档：`docs/vim优化.md`、`docs/VIM_TESTING.md`

## 1. 需求与现象

用户反馈：“vim 支持 `:vsp` 垂直切割，当前只支持 `:sp` 水平切割。”

即：在 Croft 的 Vim 命令模式下输入 `:vsp` 无法按 Vim 语义垂直切分（左右并排），只有 `:sp` 水平切分（上下堆叠）可用。

## 2. 现状（调研结论）

`src/app/editor_input.rs::vim_run_ex` 当前对分屏命令的匹配为：

```rust
"vs" | "vsplit" => {
    self.split_editor();
    if !arg.is_empty() { ... open_at(&path, 0, 0) ... }
}
"sp" | "split" => {
    self.split_editor_dir(crate::app::editor_layout::SplitDir::Vertical, true);
    if !arg.is_empty() { ... open_at(&path, 0, 0) ... }
}
```

- `:vs` / `:vsplit` 已经调用 `split_editor()`（`SplitDir::Horizontal`，新组在右侧，左右并排），方向与 Vim 的垂直切分一致；
- `:sp` / `:split` 调用 `split_editor_dir(SplitDir::Vertical, true)`（新组在下方，上下堆叠），方向与 Vim 的水平切分一致；
- **缺陷**：`vsp`（以及 `vspl`、`vspli` 这些 `:vsplit` 的合法前缀缩写；同理 `:sp[lit]` 的 `spl`、`spli`）不在 match 列表中，落入 `other => self.status = format!("Unknown command: {other}")`。因此用户输入 `:vsp` 只得到 `Unknown command: vsp`，只能改用 `:sp`，表现为“只支持 `:sp` 水平切割”。
- 命令补全 `vim_complete_cmdline` 的 `COMMANDS` 已包含 `"vsplit"` 与 `"split"`，`:vs<Tab>` / `:vsp<Tab>` 已可补全为 `:vsplit`，无需改动。
- `Ctrl+w s` / `Ctrl+w v`、`Cmd+\`、命令面板的 Split Editor 四方向以及 `:only` 行为不变；本次只补齐 Ex 命令输入入口。

## 3. 行为定义

按 Vim 的 Ex 缩写语法 `:vs[plit]` 与 `:sp[lit]`：

### 3.1 垂直切分（左右并排）：`:vs[plit]`

- 接受的命令名：`vs`、`vsp`、`vspl`、`vspli`、`vsplit`。
- 动作：等价于 `self.split_editor()` —— 在当前组右侧新建编辑器组，复制当前文件（光标/滚动位置同步），新组获得焦点；若当前组已有分屏，沿用 `split_active` 的既有布局规则。
- 可选文件名参数（如 `:vsp other.txt`）：先左右切分，再在**新聚焦组**打开该路径（`open_at`），左侧原组保留原文件；打开失败时状态栏显示 `Open failed: ...`（与既有 `:vs <file>` 一致）。
- 无法分屏的既有 guard 不变：当前标签无磁盘路径（如空白/未保存缓冲）时状态栏提示 `Cannot split: save the file first`，不创建新组。

### 3.2 水平切分（上下堆叠）：`:sp[lit]`

- 接受的命令名：`sp`、`spl`、`spli`、`split`。
- 动作与现有实现一致：`split_editor_dir(SplitDir::Vertical, true)`，新组在下方并聚焦；可选文件名参数同样在新组打开。
- 补齐 `spl` / `spli` 是为了与 `:sp[lit]` 的 Vim 缩写规则一致，行为与 `:sp` 完全相同。

### 3.3 边界

- 命令名大小写保持现有严格小写匹配（不新增大小写折叠，与其他 Ex 命令一致）。
- 最短缩写为 2 字符：`sp`、`vs`。不得匹配 `s`（`substitute` 命令）、`v` 等单字符前缀。
- `vsplit` 的前缀匹配只接受 `"vsplit".starts_with(verb)` 且 `verb.len() >= 2`，因此 `vspx`、`vspit` 等非法拼写仍报 `Unknown command: ...`。
- `parse_ex_substitute` 仍在 verb match 之前执行，`s/.../.../`、`%s/...` 等替换命令路径不受影响。
- `:vsp` 后的 `:only`、`:q`、`:bd`、`:wqa` 等窗口/标签命令沿用现有实现，不需要新增语义。
- 不新增 Vim 键位、F1 条目、key-ledger 条目或 golden 变化（Ex 命令不是全局 addressable chord；命令行补全列表已有 `vsplit`）。

## 4. 实现要点

1. `src/app/editor_input.rs`：
   - 新增私有辅助函数判断 Ex 命令缩写，例如：
     ```rust
     fn is_ex_abbrev(verb: &str, full: &str) -> bool {
         verb.len() >= 2 && full.starts_with(verb)
     }
     ```
   - 将 `vim_run_ex` 中的两条分支改为：
     ```rust
     verb if is_ex_abbrev(verb, "vsplit") => { /* 原 vs/vsplit 分支 */ }
     verb if is_ex_abbrev(verb, "split") => { /* 原 sp/split 分支 */ }
     ```
     保留分支内原有参数处理逻辑不变。
   - 注意 `match` 的 guard 顺序：`vsplit` 必须在 `split` 之前（`"vsplit"` 不以 `"sp"` 开头，但保留语义清晰；`split` 规则也不会匹配 `v...`）。
2. `docs/vim优化.md`：
   - Ex 能力表格（约第 168 行）中的 `:vs`/`:sp` 改为说明支持 Vim 缩写（`:vs[plit]`、`:sp[lit]`，包含 `:vsp`）。
   - Phase 2 第 517 行“基础 Ex 命令补充”处同步补充 `:vsp`。
3. `docs/VIM_TESTING.md`：
   - 在测试入口/套件覆盖处记录新增的真实 PTY 回归脚本 `docs/vim_vsplit_pty_test.py`（或说明其覆盖的 `:vsp` / `:sp` 方向验证）。
4. `docs/VIM_VSPLIT.md`：本方案与后续实现/验证记录。

## 5. 边界与风险

- **错误匹配风险**：只对 `"vsplit"`/`"split"` 做 `starts_with` 且要求 verb 至少 2 字符，不会截获 `:s`（substitute）、`:set`、`:sort`、`:saveas` 等其它 `s` 开头命令，也不会匹配非法拼写。
- **行为兼容**：`:vs`/`:vsplit`/`:sp`/`:split` 既有输入、带文件参数、`Cannot split` 提示均保持原样；`Ctrl+w s`/`v` 与鼠标/命令面板分屏不经过该分支。
- **缩写范围**：同时接受 `spl`/`spli`/`vspl`/`vspli` 是 Vim `:sp[lit]`/`:vs[plit]` 的自然结果（用户已确认全部支持），因此不再收窄为显式列表。
- **真实 PTY 方向断言**：脚本使用 `40x140` 的 `RealCroftPty`，确保左右/上下两栏都足以显示首行；左右并排时两组正文位于同一屏幕行，上下堆叠时位于不同屏幕行。断言使用正文中独一无二的标记字符串，避免与 tab 标签里的文件名混淆。
- **PTY 时序**：`RealCroftPty` 的 `pump`/`settle` 窗口需足够等待分屏重绘；断言前用 `wait_contains` 等待标记出现，避免首跑偶发竞态。

## 6. 回归验证计划

### 6.1 实现层测试（快速回归）

在 `src/app/tests/vim.rs` 新增测试，覆盖：

- `:vs`、`:vsp`、`:vspl`、`:vspli`、`:vsplit` 均生成左右并排（`root_split_dir() == Some(SplitDir::Horizontal)`，`leaf_count() == 2`，新组为活动组 `active_dfs_index() == 1`）；
- `:sp`、`:spl`、`:spli`、`:split` 均生成上下堆叠（`root_split_dir() == Some(SplitDir::Vertical)`，新组在下 `active_dfs_index() == 1`）；
- `:vsp <path>` 在新组打开指定文件且左组保留原文件；`:sp <path>` 同样；
- 非法拼写（如 `vspx`）仍为 `Unknown command: ...`；
- `:s/foo/bar/` 等替换路径不受影响（既有测试覆盖，可顺便回归）。

运行：`cargo test --bin croft -- --test-threads=4 vim_ex_`（或 `vim` 过滤）。

### 6.2 真实环境 PTY 测试（主验收）

新增 `docs/vim_vsplit_pty_test.py`，使用真实 `croft` 二进制与真实 PTY 字节流：

1. 准备 `left.txt`（含独一无二标记如 `LEFT_BODY_MARK`）与 `right.txt`（含 `RIGHT_BODY_MARK`）。
2. 启动 `croft <ws> --open-file left.txt`（`--zen` 默认用于编辑器最大化；若需可见面板则显式 `zen=False`），等待 `NORMAL`。
3. 输入 `:vsp right.txt<CR>`：
   - 等待两个正文标记出现；
   - 断言屏幕中存在**同一行**同时包含 `LEFT_BODY_MARK` 与 `RIGHT_BODY_MARK`（证明左右并排，而非上下）；
   - 屏幕不含 `Unknown command`;
   - 焦点在新组：在右侧输入修改并 `:w` 保存，落盘验证 `right.txt` 内容变化而 `left.txt` 未变；
   - `Ctrl+w h` 切到左侧并修改、`:w` 保存，落盘验证 `left.txt`。
4. `:only` 收回到单组，再输入 `:sp right.txt<CR>`：
   - 等待两个标记出现，断言它们位于**不同屏幕行**（证明上下堆叠）；
   - 保存验证后 `:only`，最后 `:qa!` 退出并断言退出码 0、两文件最终内容正确。
5. 脚本输出版本与 `VIM VSPLIT REAL-ENVIRONMENT PTY TEST PASSED!`，退出码 0。

### 6.3 全套回归

- `python3 docs/vim_vsplit_pty_test.py` 通过；
- `python3 docs/vim_pty_test.py` 现有 10 套真实 PTY 套件全部通过；
- `cargo test --bin croft -- --test-threads=4 vim` 通过；
- 确认无 golden/key-ledger 变化（`git status` 仅包含预期文件）。

## 7. 实现与验证结果（2026-12-22）

- **代码落地**：
  - `src/app/editor_input.rs::vim_run_ex`：把 `"vs" | "vsplit"` 与 `"sp" | "split"` 分支改为
    `verb if is_ex_abbrev(verb, "vsplit")` 与 `verb if is_ex_abbrev(verb, "split")`；
  - 新增私有 `is_ex_abbrev(verb, full) -> bool`（`verb.len() >= 2 && full.starts_with(verb)`），
    接受 `vs`/`vsp`/`vspl`/`vspli`/`vsplit`（左右并排，`SplitDir::Horizontal`）和
    `sp`/`spl`/`spli`/`split`（上下堆叠，`SplitDir::Vertical`），保留原带文件参数逻辑；
  - 单测：`src/app/tests/vim.rs` 新增 `vim_ex_vsplit_and_split_abbreviations`，覆盖全部 9 个缩写方向、
    `:vsp <file>`/`:sp <file>` 在新组打开文件且原组保留原文件、非法 `vspx` 仍为 `Unknown command: vspx`；
  - 真实 PTY：新增 `docs/vim_vsplit_pty_test.py`（`RealCroftPty`，40 行 × 140 列，`--zen` 默认编辑器最大化）。
- **通过的测试**：
  - `cargo test --bin croft -- --test-threads=4 vim_ex_`：3 passed, 0 failed（含新增测试与既有 Ex 测试）；
  - `python3 docs/vim_vsplit_pty_test.py`：`VIM VSPLIT REAL-ENVIRONMENT PTY TEST PASSED!`，退出码 0：
    - 逐个真实输入 `:vs`/`:vsp`/`:vspl`/`:vspli`/`:vsplit right.txt`，断言左右两个文件正文位于同一屏幕行且无 `Unknown command`；
    - 逐个真实输入 `:sp`/`:spl`/`:spli`/`:split right.txt`，断言两个文件正文位于不同屏幕行；
    - 重新 `:vsp right.txt` 后在右侧新组追加 `_REDIT` 并 `:w`，落盘确认只有 `right.txt` 变化；`Ctrl+w h` 切到左侧追加 `_LEDIT` 并 `:w`，确认 `left.txt` 变化；
    - `:only` 后 `:sp right.txt`，在下方新组追加 `_SEDIT` 并 `:w`，确认 `right.txt` 变为 `RIGHT_BODY_MARK_REDIT_SEDIT`；
    - 收尾 `:only`、`:qa!` 退出码 0，两文件最终内容断言一致。
  - `cargo test --bin croft -- --test-threads=4 app::tests::vim`：51 passed, 0 failed；
  - `python3 docs/vim_pty_test.py`：`ALL 10 REAL-ENVIRONMENT PTY VIM SUITES PASSED!`，退出码 0。
- **golden / key-ledger**：未改动。
