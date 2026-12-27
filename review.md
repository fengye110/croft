# Review 意见

- **审查对象**：当前工作区未提交的 9 项修复（`F40`、`F35`、`F21`、`F08`、`F15`、`F18`、`F05`/`F37`、`F24`、`F23`/`F22`）以及新增/扩充的 PTY 回归脚本。
- **审查基线**：`7db266fa2`（`merge: 合并 main（0.2.314）到 develop`），工作区中的 20 个已修改文件和 11 个新增 PTY 脚本。
- **审查方式**：逐文件静态审查代码与测试，并对关键项运行了定向单测和真实 PTY 脚本（见文末“验证记录”）。
- **总体结论**：9 项修复的根因判断和修复方向均正确，未发现阻断合入的严重缺陷。发现 **3 项中等风险问题**（主要是 `release.sh` 路径解析、协议环境变量探测一致性和 PTY 测试环境隔离）和若干低优先级的测试覆盖/健壮性建议，建议合入前确认或处理。

---

## 一、需要处理的问题

### R1 `[中][concern]` `release.sh` 的相对路径 `CARGO_TARGET_DIR` 与 Cargo 实际解析基准不一致

**位置**：`release.sh:16-18`、`release.sh:67-71`、`release.sh:119`

脚本先在第 18 行 `cd "$REPO_ROOT"`，随后把相对的 `CARGO_TARGET_DIR` 按 `$ORIG_PWD` 解析：

```bash
TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
case "$TARGET_DIR" in
  /*) ;;
  *) TARGET_DIR="$ORIG_PWD/$TARGET_DIR" ;;
esac
```

但后续 `cargo build` / `cargo zigbuild` 运行时的工作目录已经是 `$REPO_ROOT`，Cargo 会把相对的 `CARGO_TARGET_DIR` 解释为 `$REPO_ROOT/<的值>`，而不是调用脚本时所在的 `$ORIG_PWD/<的值>`。

已用 `cargo metadata` 验证：在仓库根目录执行 `CARGO_TARGET_DIR=some-rel-target cargo metadata ...` 返回的 `target_directory` 为 `<repo>/some-rel-target`。因此从其他目录用绝对路径调用 `release.sh` 且设置相对 `CARGO_TARGET_DIR` 时，脚本会去 `$ORIG_PWD/...` 找产物，而 Cargo 实际写到 `$REPO_ROOT/...`，最后在 `BIN` 校验处报“未找到预期的二进制”。这与任务记录中“支持 `CARGO_TARGET_DIR`”的目标不完全相符。

**建议**：二选一：
- 相对路径应以 `$REPO_ROOT` 为基准解析（与脚本内实际 cargo cwd 保持一致）；或
- 在解析成绝对路径后 `export CARGO_TARGET_DIR="$TARGET_DIR"`（也可显式给 cargo 传 `--target-dir "$TARGET_DIR"`），让 Cargo 使用与脚本完全相同的路径。

---

### R2 `[中][concern]` `iterm2_inline.rs` 新增环境变量探测与 `known_host_probe_from_env` 并未真正对齐

**位置**：`crates/croft-software-formats/src/iterm2_inline.rs:599-608`（对照 `:740-760`）

新增分支：

```rust
if term_program.as_deref() != Some(CROFT_TERM_PROGRAM)
    && (std::env::var_os("KITTY_WINDOW_ID").is_some_and(|v| !v.is_empty())
        || std::env::var_os("GHOSTTY_RESOURCES_DIR").is_some_and(|v| !v.is_empty()))
{
    return InlineImageProtocol::Kitty;
}
```

方向正确（确实修复了 `TERM=xterm-256color` 时被 `known_host_probe_from_env` 当成 Kitty 主机、但 `read_inline_image_protocol` 返回 `None` 的脱节），但存在以下与注释“与 `known_host_probe_from_env` 保持一致”不符或需要确认的行为差异：

1. **未排除 tmux/screen**：`known_host_probe_from_env()` 在 `detect_tmux()`、`STY`、`TERM` 以 `screen` 开头时直接返回 `None`（`:741-746`）；新分支没有这些判断。在 tmux 中继承到外部 Kitty/Ghostty 的 `KITTY_WINDOW_ID`/`GHOSTTY_RESOURCES_DIR` 时，Croft 现在会直接选 Kitty 协议。Croft 虽然有 `maybe_tmux_wrap` 的 DCS passthrough 包装，但 tmux 的 passthrough 是否开启、以及实际宿主是否真是 Kitty 图形终端并不由该环境变量决定。若这是有意支持 tmux 场景，应补充测试和注释；否则应与 `known_host_probe_from_env` 同样排除 tmux/screen。
2. **空值判断不一致**：`known_host_probe_from_env` 使用 `var_os(...).is_some()`，新分支使用 `is_some_and(|v| !v.is_empty())`。当 `KITTY_WINDOW_ID`/`GHOSTTY_RESOURCES_DIR` 被设置为空字符串时，`ask_host` 会走已知 Kitty 主机快速路径，但 `read_inline_image_protocol` 不认，仍然会重现“跳过了 DA1/Sixel 探测却未启用 Kitty”的脱节。
3. **可能误判嵌套终端环境**：只要不是 `TERM_PROGRAM=croft`，`TERM_PROGRAM=vscode`、`Apple_Terminal` 等终端若继承了 `KITTY_WINDOW_ID`（例如从 Kitty/Ghostty 启动编辑器，再在其集成终端中运行 croft），也会被判定为 Kitty 协议。`known_host_probe_from_env` 早已存在同类问题，但这次直接扩大到内联图片协议选择，会让错误选择的代价（输出终端不支持的 Kitty 图形序列、丢失 fallback 图标）更明显。建议把终端环境推断抽成纯函数并和 `known_host_probe_from_env` 共用，至少在 `TERM_PROGRAM` 明确为已知不支持 Kitty 图形的宿主时不要据此猜测。
4. **显式 `CROFT_FORCE_INLINE_IMAGES=1` 的优先级被改变**：新分支位于 `force_inline_images(...)`（`:609-611`）之前。以前在 `TERM` 被覆写为 `xterm-256color` 且设置 `CROFT_FORCE_INLINE_IMAGES=1` 时会强制使用 iTerm2；现在若同时存在 `KITTY_WINDOW_ID`/`GHOSTTY_RESOURCES_DIR`，会返回 Kitty。若显式环境变量约定为最高优先级，应把 force 判定放在新自动推断之前，或者明确记录该优先级变化。

**测试覆盖缺口**：新增 PTY 仅通过 `KITTY_WINDOW_ID=1` 走了该分支（`docs/icon_atlas_rendering_pty_test.py`、`docs/commit_graph_graphics_pty_test.py`）；`GHOSTTY_RESOURCES_DIR`、空变量值、`TERM_PROGRAM=croft` 嵌套门控和 `CROFT_FORCE_INLINE_IMAGES` 冲突场景均没有直接测试。建议抽出可单测的纯函数覆盖这些分支。

---

### R3 `[中][concern]` PTY 测试基架未清理新增协议探测依赖的环境变量，测试结果依赖开发者终端

**位置**：`docs/vim_pty_test.py:122-136`

`RealCroftPty` 现在只移除 `SSH_*`、`TMUX`、`STY`、`KITTY_WINDOW_ID`、`ITERM_SESSION_ID`，没有移除：

- `GHOSTTY_RESOURCES_DIR`
- `TERM_PROGRAM`
- `CROFT_INLINE_IMAGES`
- `CROFT_FORCE_INLINE_IMAGES`

本次产品代码新增了 `GHOSTTY_RESOURCES_DIR` 对 `read_inline_image_protocol` 的影响。开发者在 Ghostty 中运行全部 PTY 测试时，子进程会继承 `GHOSTTY_RESOURCES_DIR`，所有 PTY 测试里的 croft 都会切到 Kitty 图片协议，依赖纯文本 fallback（例如设置齿轮 fallback `*`、字符图标断言）的脚本可能在本地失败；在 iTerm2/WezTerm 中则可能因继承 `TERM_PROGRAM` 使新增 Kitty 用例提前走 iTerm2 分支（`docs/icon_atlas_rendering_pty_test.py:82`、`docs/commit_graph_graphics_pty_test.py:118` 只设置了 `KITTY_WINDOW_ID`，没有清理 `TERM_PROGRAM`）。这类环境泄漏会让测试在 CI 与本地表现不一致，也会掩盖/误报本次协议探测修复。

**建议**：在 `RealCroftPty` 初始化时默认清理所有与图片协议/终端探测相关的环境变量（至少补上 `GHOSTTY_RESOURCES_DIR`、`TERM_PROGRAM`、`CROFT_INLINE_IMAGES`、`CROFT_FORCE_INLINE_IMAGES`，以及 `TERM` 已覆盖），需要验证某个协议的测试再通过 `env_overrides` 显式注入。

---

### R4 `[低][minor]` `release.sh` 的 `readelf` 校验在 `readelf` 执行失败时会静默通过

**位置**：`release.sh:132-136`

```bash
if command -v readelf >/dev/null 2>&1; then
  if readelf -l "$BIN" | grep -q 'INTERP'; then
    echo "错误：$BIN 是动态链接的；需要静态 musl 二进制" >&2
    exit 1
  fi
```

在 `set -euo pipefail` 下，这整条 pipeline 处于 `if` 条件中，`readelf` 失败（非 0 退出）且 `grep` 无匹配时条件为假，脚本会把它当作“没有 `INTERP`”继续通过，而不是报校验失败。这正是本次修复想避免的“校验静默漏报”同类问题的另一个入口。此外 `readelf -l | grep -q` 在 `pipefail` 下有 `grep -q` 提前关闭管道导致上游收到 SIGPIPE 的极小概率误判。

**建议**：先单独校验 `readelf` 的退出状态，再在其输出中查找 `INTERP`，例如：

```bash
if ! headers="$(readelf -l "$BIN" 2>&1)"; then
  echo "错误：readelf 无法读取 $BIN：" >&2
  printf '%s\n' "$headers" >&2
  exit 1
fi
if printf '%s\n' "$headers" | grep -q 'INTERP'; then
  echo "错误：$BIN 是动态链接的；需要静态 musl 二进制" >&2
  exit 1
fi
```

---

### R5 `[低][minor]` 部分改动分支缺少直接测试覆盖

按 `AGENTS.md` 的“改动分派条件的每个分支都要有对应测试”口径核对，发现以下缺口：

| 改动 | 已覆盖 | 未直接覆盖的分支 / 建议 |
| --- | --- | --- |
| `src/app/diff_vim.rs:319-343` 提前的四个 Alt 快捷键 | 新增 PTY/单测均覆盖了右栏编辑态下的 `Alt+Down` 与 `Alt+Right`（`docs/diff_edit_alt_and_vim_toggle_pty_test.py:27-28,116,127`、`src/app/tests/diff_vim.rs`） | `Alt+Up`（`jump_diff_change(false)`）和 `Alt+Left`（`overwrite_hunk_right_to_left()` 的 `else` 分支，需要两文件 diff）未在“右栏内联编辑态”下验证。虽然旧 `docs/diff_vim_pty_test.py` 覆盖了非编辑态的 Up/Left，但本次移动后的新分支最好四种键各至少有一个回归断言，尤其 `Alt+Left` 的 `else` 分支。 |
| `src/app/editor_input.rs:319-326` `clear_selection` 同步清理 `diff.selection` | 已测试 Diff Visual 下 Vim ON→OFF（`toggling_vim_mode_in_diff_clears_diff_selection`、PTY 第三阶段） | 未测试 OFF→ON：非 Vim 下先在 Diff 右栏建立选区，再打开 Vim，应同样清理残留选区；`vim_enter_normal_mode_command` 走同一函数的分支也未单独断言。 |
| `src/app/key_input.rs:1633` 模态门控 | 已覆盖已开右键菜单、Prompt（单测）和设置齿轮菜单（PTY） | `pending_local_open`、`pending_discard`、`pending_diff_open_create` 三个确认框分支未针对 `Alt+M`/`Shift+F10` 单独测；由于它们共用 `modal_holds_keys()`，风险较低，可补一个参数化单测。 |
| `F18` 宽字符 inlay 宽度（`mouse.rs`/`wrap.rs`/`render.rs` 其它计算点） | 新增单测覆盖了 `row_cells.fill`（CJK hint 渲染）和 blame 右边界截断；PTY 覆盖中文 blame 不覆写 minimap | 现有单测对 `buffer_pos_at_maps_clicks_through_inlay_hints`（`mouse.rs::fill_mouse_row`）、`content_cols`（`wrap.rs`）和 `inlay_cells_before_cursor`（`render.rs`）使用的都是 ASCII hint `": i32"`；建议各补一个中文 inlay label 用例，锁住 6 处宽度计算改动中的其余 3 处。 |

---

### R6 `[建议][nit]` `render.rs` 同类宽字符截断遗留与零宽/控制字符处理

**位置**：`crates/croft-software-widgets/src/widgets/editor/render.rs:2310-2335`、`:2343-2361`

1. 同一段代码下方的 debugger inline values（`:2351`）仍然是 `let shown: String = note.chars().take(avail).collect();`。它与本次修掉的 blame 截断是同一种问题：如果调试器 inline value 含中文，仍会按字符数截断而不是按显示列，可能越过右边界覆盖 minimap。建议至少登记为后续修复项，避免同一函数里留下不一致的两种截断逻辑。
2. 新 blame 截断循环以 `UnicodeWidthChar::width(ch).unwrap_or(0)` 处理字符。对控制字符（如 `\t`；虽然 git 作者/摘要在正常仓库里通常不含控制字符）会返回宽度 0 并仍被 `push` 进 `shown`，交给 `buf.set_string` 后仍可能产生终端控制行为；另外按 `char` 而非 grapheme cluster 截断，遇到 ZWJ emoji 等复合字形时会在字符边界切开。可在循环中跳过/替换控制字符，必要时按 `unicode_segmentation` 的 grapheme 处理。

---

### R7 `[建议][nit]` 文档数字与改动有轻微不一致

- `docs/review任务列表.md:27` 写的是 “修复 `release.sh` 3 处隐患”，实际列出的修复是 4 项（还包括 `aarch64` 本机 `--version` 校验）；详细日志 `:88-91` 列的也是 4 项。
- `docs/review任务列表.md:35` 写 “5 处宽字符 inlay hint 宽度”，而实际改动为 6 处（`render.rs` 4 处 + `mouse.rs` 1 处 + `wrap.rs` 1 处；`:125` 也容易读成 5+1）。

不影响功能，建议顺手统一，避免后续核对覆盖时产生歧义。

---

## 二、逐项 Review 结论

| 编号 | 修复点 | 结论 | 说明 |
| --- | --- | --- | --- |
| `F40` | `release.sh` `CARGO_TARGET_DIR`、`readelf`/`file` 静态校验、`aarch64` `--version`、`--output` 同路径保护 | **需修改** | 绝对路径 `CARGO_TARGET_DIR`、默认路径、`readelf` 缺失回退、同路径保护方向均正确；但相对路径存在 R1，`readelf` 失败存在 R4。 |
| `F35` | `i18n.rs` 删除死条目 `"Copy Commit Hash"` | **通过** | 全仓复核 `scm.rs:7579` 仅使用 `Copy Commit Hash ({})` 模板，无其它生产调用点；`i18n::tests` 7 项通过。 |
| `F21` | `editor_input.rs::vim_run_ex` 用 `leaf_count()` 保护分屏失败后的 `open_at` | **通过** | `split_editor_dir` 在无磁盘路径时提前返回并设置 `Cannot split: save the file first`，`leaf_count` 不变，后续 `open_at` 不再覆盖提示/当前缓冲；`:vsp`/`:sp` 两种缩写均有 PTY 和单测覆盖。 |
| `F08` | `settings_editor.rs` 单测移除残留 `"tour_done"` | **通过** | 仅测试清理，生产代码无残留；`settings_editor` 与 `prefs` 测试记录通过。 |
| `F15` | `key_input.rs` 的 `Alt+M`/`Shift+F10` 增加 `!modal_holds_keys()` | **通过** | `is_show_context_menu_key` 位于 `prompt`/`pending_*`/`context_menu` 处理之前，加门控与后续处理顺序一致；Prompt 的 `handle_prompt_key` 会忽略带 Alt 的字符，菜单的 `handle_menu_key` 不会因重复 Alt+M 重置选中。仅 R5 的确认框分支覆盖建议补充。 |
| `F18` | `render.rs`/`mouse.rs`/`wrap.rs` 宽字符宽度与 inline blame 截断 | **基本通过** | 6 处 `UnicodeWidthStr::width` 与 `RowCells` 的“label cells”语义一致；blame 的 `avail` 截断与 `blame_span` 结束列均使用实际写入的显示宽度 `used`。补充 R5（mouse/wrap/其它计算点测试）和 R6（inline values 同类问题）建议。 |
| `F05`/`F37` | `iterm2_inline.rs` 识别 `KITTY_WINDOW_ID`/`GHOSTTY_RESOURCES_DIR` | **方向正确，需确认 R2/R3** | `TERM=xterm-256color` + `KITTY_WINDOW_ID` 场景已由 PTY 验证；`TERM_PROGRAM=croft` 时前面 `inline_image_protocol_in` 已先返回 `ITerm2`（`CROFT_INLINE_IMAGES=1`）或 `None`（否则），门控本身逻辑有效。但 R2 的一致性问题和 R3 的测试环境隔离需要处理/确认。 |
| `F24` | `diff_vim.rs::route_diff_key` 将 Alt 方向键提前到右栏内联编辑分支之前 | **通过** | 右栏编辑态下不再被 `handle_diff_edit_key` 吞掉（旧行为会落入 `handle_diff_key` 滚动而非 hunk 操作）；执行前 `reset_vim_for_diff_chord`/`clear_selection` 保留 cursor，`u` 仍在编辑分支之后不抢正文输入；`scm.rs` 的 `right_is_unsaved`/`unsaved_text_in_any_group` 守卫仍会阻止覆盖未保存右栏编辑。补齐 R5 的 `Alt+Up`/`Alt+Left` 编辑态用例即可。 |
| `F23`/`F22` | `editor_input.rs::vim_clear_transient_state(true)` 同步调用 `diff.clear_selection()` | **通过** | 已核对 4 处调用点（`vim_drop_text_view_mode`、`toggle_vim_mode`、`follow_vim_mode_pref`、`vim_enter_normal_mode_command`），均在切换/收口瞬态状态场景，清掉 diff 选区符合预期；`DiffData::clear_selection` 会保留 cursor 并 clamp。补 R5 的 OFF→ON 方向测试。 |

---

## 三、PTY 回归脚本审查备注

- 新增 11 个脚本和 6 个扩充的脚本整体结构、断言方向与文档描述一致，覆盖了 `Alt+M` 多种编码/模态、Diff 右栏编辑态 Alt hunk、Vim Visual 关闭清选区、中文 blame 截断、Kitty/iTerm2 图形输出、缩进参考线、主题 16 色、最近工作区、路径选择器、远程 ELF 更新等关键用户路径。
- 重点抽查的新增脚本：
  - `docs/editor_context_menu_alt_m_d_pty_test.py`：覆盖了传统 Meta、kitty CSI-u、分块 CSI-u、`Shift+F10`、菜单/Prompt/齿轮菜单防穿透和 Explorer/Search 隔离；未覆盖 `pending_discard` 等确认框分支（见 R5）。
  - `docs/diff_edit_alt_and_vim_toggle_pty_test.py`：覆盖了真实点击进入右栏编辑后 `Alt+Down`、`Alt+Right` 以及 Diff Visual 下关闭 Vim 的回归，但只有 xterm Alt 编码且只测了两个方向（见 R5）。
  - `docs/icon_atlas_rendering_pty_test.py`、`docs/commit_graph_graphics_pty_test.py`：确实通过 `KITTY_WINDOW_ID=1` + `cell_pixel` 走了新环境探测分支；但只覆盖 `KITTY_WINDOW_ID`，未覆盖 `GHOSTTY_RESOURCES_DIR`/嵌套 `croft` 门控（见 R2），且受 `RealCroftPty` 环境隔离问题影响（见 R3）。
- 现有 `cargo fmt --all --check` 在仓库基线本身存在大量存量差异；不过本次改动中的 `render.rs:2333-2334` 也有一个 rustfmt 差异，若以 CI 的格式化检查为准建议顺手格式化新增代码（不影响功能）。

---

## 四、验证记录

本次 review 实际执行的验证（未修改任何源码）：

- `cargo test -q -p croft-software-widgets inline_blame_aligns_at_120_cells_or_two_past_a_longer_line`：1 passed。
- `cargo test -q -p croft-software-lang i18n::tests`：7 passed。
- `cargo test -q --bin croft -- non_vim_diff_right_edit_allows_alt_hunk_chords_and_keeps_typing_u toggling_vim_mode_in_diff_clears_diff_selection vim_ex_vsplit_and_split_abbreviations show_context_menu_keys_in_editor_match_right_click_and_ignore_plain_f10`：4 passed。
- 使用当前 `target/debug/croft` 真实 PTY 重跑：
  - `python3 docs/diff_edit_alt_and_vim_toggle_pty_test.py`：PASSED。
  - `python3 docs/editor_context_menu_alt_m_d_pty_test.py`：PASSED。
- `CARGO_TARGET_DIR=some-rel-target cargo metadata --no-deps --format-version 1` 确认 Cargo 相对路径基于当前工作目录解析（用于佐证 R1）。
- 其余 PTY 脚本未在本次 review 中全部重跑，其结论依据静态审查和任务记录中的既有验证结果。
