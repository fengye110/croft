# Review 第二轮意见（修复复核）

- **复核对象**：`review.md` 中 R1–R7 对应修复的当前工作区代码，以及本轮复核中追加的修正。
- **审查基线**：`7db266fa2`（`merge: 合并 main（0.2.314）到 develop`）上的未提交改动。
- **复核方式**：逐项代码复核 + 重新构建最新二进制 + 真实 PTY 回归 + 定向单元测试 + `release.sh` 真实外部目录构建验证。
- **复核结论**：`review.md` 中 R1–R7 均已落实，第一轮提到的路径解析、协议探测一致性、测试环境隔离、静态校验、分支覆盖与同类宽字符截断问题均已解决。本轮复核额外发现并修复了 **1 个由第一轮 `TERM_PROGRAM=croft` 严格门控引入的回归**（会阻断从 croft 面板发起的远程 croft 图片显示），并补强了 tmux 纯函数判定、显式 `TERM_PROGRAM` 优先级、`SetColors`/底色支持判定一致性和文档描述；目前无阻断合入的遗留缺陷，仅有 3 项低风险后续观察（见文末）。

---

## 一、`review.md` 意见修复核对

### R1 `release.sh` 相对路径 `CARGO_TARGET_DIR` — ✅ 已修复

- `release.sh:67-74` 在解析 `TARGET_DIR` 后 `export CARGO_TARGET_DIR="$TARGET_DIR"`，使 `cd "$REPO_ROOT"` 后的 Cargo、`musl-gcc` wrapper 路径与 `BIN` 校验使用同一个绝对路径。
- 实测在仓库外的临时目录以相对路径 `CARGO_TARGET_DIR=../<repo>/target` 运行 `<repo>/release.sh`，脚本正确找到并校验了 `<repo>/target/x86_64-unknown-linux-musl/release/croft`，未出现“未找到预期的二进制”。
- 复核确认：脚本 `$ORIG_PWD` 基准 + 回写绝对路径的方案与 Cargo 实际解析一致，问题关闭。

### R2 `iterm2_inline.rs` 协议探测与 `known_host_probe_from_env` 对齐 — ✅ 已修复（含本轮追加修正）

- 抽取并共享 `known_kitty_or_ghostty_from_env`、`resolve_inline_image_protocol`、`known_host_probe_for_env`（`crates/croft-software-formats/src/iterm2_inline.rs:594-845`）：
  - tmux/screen/STY 下不再通过辅助环境变量猜测 Kitty；本轮进一步让纯函数自身也识别 `TERM=tmux*`（此前依赖调用方传入 `in_tmux_or_screen`），并补充了对应单测。
  - `KITTY_WINDOW_ID`/`GHOSTTY_RESOURCES_DIR` 空字符串与 `known_host_probe` 统一按“非空才生效”处理，不再出现“跳过了 DA1/Sixel 探测却未启用 Kitty”的脱节。
  - 非 `ghostty`/`kitty` 的显式 `TERM_PROGRAM`（如 `vscode`、`Apple_Terminal`）不再因父进程泄漏的环境变量误判。
  - `CROFT_FORCE_INLINE_IMAGES=1` 优先于辅助变量推断；`CROFT_INLINE_IMAGES=0` 的嵌套 croft 面板仍严格关闭。
- **本轮复核发现并修复的回归**：第一轮修复把 `if term_program == Some(CROFT_TERM_PROGRAM) { return None; }` 放在 force 判定之前，但 `remote/launch_command.rs` 从 croft 面板启动远程会话时只导出 `CROFT_FORCE_INLINE_IMAGES=1 TERM_PROGRAM='croft'`，并不带面板内的 `CROFT_INLINE_IMAGES`（SSH 不转发该变量）；这会导致远程 croft 丢失图片能力（旧二进制与旧启动命令均依赖 force 生效）。
  - 现已将门控条件修正为仅在 `CROFT_INLINE_IMAGES` **显式存在且非 `"1"`** 时关闭（`iterm2_inline.rs:640-648`）；远程启动环境（`TERM_PROGRAM=croft` + `CROFT_FORCE_INLINE_IMAGES=1`、无 `CROFT_INLINE_IMAGES`）仍走 iTerm2/OSC 1337，同时 `CROFT_INLINE_IMAGES=0` + force 仍严格关闭。
  - 已补单元测试（`remote force` 允许 + `gate=None` 无 force 仍拒绝）及真实 PTY 场景（`docs/icon_atlas_rendering_pty_test.py:253-277`）。

### R3 PTY 测试基架环境隔离 — ✅ 已修复

- `docs/vim_pty_test.py:124-134` 现在默认清除 `KITTY_WINDOW_ID`、`GHOSTTY_RESOURCES_DIR`、`ITERM_SESSION_ID`、`TERM_PROGRAM`、`CROFT_INLINE_IMAGES`、`CROFT_FORCE_INLINE_IMAGES`，测试需要时再通过 `env_overrides` 显式注入。
- 本轮以敌对环境变量（同时导出 `GHOSTTY_RESOURCES_DIR=/usr/share/ghostty TERM_PROGRAM=iTerm.app CROFT_INLINE_IMAGES=1 CROFT_FORCE_INLINE_IMAGES=1`）重跑 `docs/icon_atlas_rendering_pty_test.py` 与 `docs/settings_menu_help_pty_test.py`，均通过，确认隔离生效且文本 fallback 测试不会误入图片模式。

### R4 `release.sh` `readelf` 校验 — ✅ 已修复

- `release.sh:135-143` 先执行 `headers="$(readelf -l "$BIN" 2>&1)"` 并检查退出码，失败时明确报错退出；成功后再检查 `INTERP`；缺少 `readelf` 时仍回退到 `file` 的 `statically linked|static-pie linked`。
- 实际 `release.sh` musl 静态构建通过上述检查并输出 `croft 0.2.314`。

### R5 分支测试覆盖缺口 — ✅ 已修复

- `src/app/tests/diff_vim.rs:3989-4090` 已覆盖 `Alt+Down/Up/Right/Left` 四个方向（含双文件 Diff 的 `Alt+Left`），并覆盖 Vim ON→OFF、OFF→ON 与 `vim_enter_normal_mode_command`。
- `docs/diff_edit_alt_and_vim_toggle_pty_test.py` 新增 Meta `Alt+Up`、两文件 Diff `Alt+Left` 以及非 Vim 选区下点击 VIM 胶囊开启 Vim 的 OFF→ON 真实 PTY 用例。
- `src/app/tests/right_click.rs:726-762` 覆盖 `pending_local_open`、`pending_discard`、`pending_diff_open_create` 三个确认框对 `Alt+M`/`Shift+F10` 的防穿透；`docs/editor_context_menu_alt_m_d_pty_test.py:298-318` 新增脏文件 `UNSAVED CHANGES` 确认框下的真实 PTY 防穿透。
- `crates/croft-software-widgets/src/widgets/editor/tests.rs:6684-6760` 补充中文 inlay hint 对 `inlay_cells_before_cursor`、`fill_mouse_row`、`content_cols` 的计算测试，以及控制字符/grapheme/中文 inline values 截断测试。

### R6 `render.rs` 同类宽字符截断与终端控制字符 — ✅ 已修复

- 新增 `truncate_to_display_cells`（`crates/croft-software-widgets/src/widgets/editor/render.rs:3135-3155`）：按扩展 grapheme cluster 和显示列宽截断，过滤任何含控制字符的 grapheme，返回实际占用宽度。
- inline blame 与 debugger inline values 统一使用该函数；blame hover/click span 使用返回的实际 `used` 宽度，不再溢出右边界。
- 既有中文 blame 真实 PTY 用例与新增单测全部通过。

### R7 文档记录不一致 — ✅ 已修复

- `docs/review任务列表.md` 已统一为 6 处 inlay 宽度修复、5 处 `release.sh` 修复等准确计数，并补充了共享纯函数、环境清理、远程 force 兼容和新增 PTY/单测覆盖记录；本轮另行修正了两段仍描述旧 `UnicodeWidthChar::width` 逻辑的详细日志文字。

---

## 二、本轮复核新增问题与处理

| 类型 | 位置 | 问题 | 处理 |
| --- | --- | --- | --- |
| `[中][已修复]` | `crates/croft-software-formats/src/iterm2_inline.rs:640-648` + `src/remote/launch_command.rs` | 第一轮严格 `TERM_PROGRAM=croft` 门控放在 force 之前，会打断 croft 面板内远程启动命令（`CROFT_FORCE_INLINE_IMAGES=1 TERM_PROGRAM='croft'`，无 `CROFT_INLINE_IMAGES`）的图片能力，且不兼容旧本地 croft 发出的启动命令。 | 门控改为仅在 `CROFT_INLINE_IMAGES` 显式存在且非 `"1"` 时关闭；补单测与 `docs/icon_atlas_rendering_pty_test.py` 第三场景真实 PTY 验证。 |
| `[低][已修复]` | `crates/croft-software-formats/src/iterm2_inline.rs:594-604` | `known_kitty_or_ghostty_from_env` 文档写“非 tmux/screen”，但纯函数自身只检查 `screen*` 的 `TERM`，未检查 `tmux*`，仅依赖调用方传入的 `in_tmux_or_screen`。 | 纯函数同步检查 `TERM` 以 `tmux`/`screen` 开头，并补单测断言。 |
| `[低][已修复]` | `docs/review任务列表.md`、`docs/icon_atlas_rendering_pty_test.py` 文档说明 | 部分详细日志仍停留在上一轮实现描述（如 `UnicodeWidthChar::width` 截断、未记录远程 force 场景）。 | 本轮同步更新日志与脚本头部覆盖说明。 |
| `[中][已修复]` | `crates/croft-software-formats/src/iterm2_inline.rs:594-618` | `known_kitty_or_ghostty_from_env` 在显式 `TERM_PROGRAM=kitty` 且继承到非空 `GHOSTTY_RESOURCES_DIR` 时仍返回 `Some(true)`，使 `known_host_probe_for_env` 将 `declrmm` 置为 true；Kitty 不支持 DECLRMM，split pane 会发出 Kitty 不支持的 DECSLRM。 | 改为显式 `TERM_PROGRAM=ghostty/kitty` 直接决定宿主，辅助环境变量仅在 `TERM_PROGRAM` 未指定时参与；新增 `TERM_PROGRAM=kitty` + 泄漏 `GHOSTTY_RESOURCES_DIR` 及反向泄漏单测。 |
| `[低][已修复]` | `crates/croft-software-formats/src/iterm2_inline.rs:1089-1115` | `read_iterm2_inline_support` 独立重写 force 判定，未同步 croft 门控：`TERM_PROGRAM=croft` + `CROFT_INLINE_IMAGES=0` + `CROFT_FORCE_INLINE_IMAGES=1` 时返回 true 而 `detect_inline_image_protocol()` 返回 None，导致 `SetColors`/底色路径与协议判定分叉。 | 抽取 `croft_pane_inline_images_disabled` 与 `iterm2_inline_support_in` 共享门控/force 判定，门控优先于 force；补纯函数一致性单测及真实 PTY 门控+force+`SetColors` 场景。 |
| `[低][已修复]` | `docs/icon_atlas_rendering_pty_test.py` 嵌套 croft 门控场景 | 只断言无 Kitty 序列，未断言无 OSC 1337 图片，也未覆盖 `CROFT_INLINE_IMAGES=0` 优先于 `CROFT_FORCE_INLINE_IMAGES=1`。 | 补无 `\x1b]1337;File=` 断言，并新增门控 + force + 外层泄漏变量的真实 PTY 场景（同时断言无 Kitty、无 OSC 1337 图片、无 `SetColors`）。 |

---

## 三、残余低风险观察（不阻断本次修复）

1. **`remote_croft_command_for_terminal` 仍只调用 `inline_image_protocol_in`**：若本地终端的 Kitty/Ghostty 能力只来自 `KITTY_WINDOW_ID` / `GHOSTTY_RESOURCES_DIR` 或环境中的 `CROFT_FORCE_INLINE_IMAGES=1`（`TERM_PROGRAM`/`TERM` 本身无 Kitty 标识），本地 croft 已能启用图片，但远程启动命令不会转发对应的 `TERM_PROGRAM=ghostty` / force 提示。该路径属于远程启动既有逻辑，不是本轮门控改动引入；后续可考虑复用 `resolve_inline_image_protocol` 的判定结果统一生成远程提示，并补远程 PTY 用例。
2. **debugger inline values 的独立真实 PTY 验证**：当前该分支与 inline blame 共用已由真实 PTY 验证的 `truncate_to_display_cells`，并有单测覆盖中文截断/控制字符/grapheme；仓库尚无 DAP 调试会话 PTY 测试基架，因此 inline values 的独立 PTY 断言可在后续调试器 PTY 测试体系建立时补充。
3. **仓库级 `cargo fmt --all --check` 存量差异**：本次新增代码已按 rustfmt 对齐（仅在 `iterm2_inline.rs:1536` 仍有一处与本次无关的仓库基线旧差异）；未在本轮扩大范围格式化其他存量文件。

---

## 四、本轮验证记录

- 构建最新调试二进制：`cargo build --bin croft` 成功（`target/debug/croft`，含本轮全部产品代码修正）。
- 使用最新 `target/debug/croft` 重跑真实 PTY：
  - `docs/icon_atlas_rendering_pty_test.py`（主动导出敌对协议环境变量）：**PASSED**（Kitty/iTerm2、Ghostty、嵌套 croft 禁用门控、远程 force、门控 + force + 外层泄漏变量场景）。
  - `docs/commit_graph_graphics_pty_test.py`：**PASSED**。
  - `docs/diff_edit_alt_and_vim_toggle_pty_test.py`：**PASSED**（含 `Alt+Up`、两文件 `Alt+Left`、Vim OFF→ON）。
  - `docs/editor_context_menu_alt_m_d_pty_test.py`：**PASSED**（含确认框 Alt+M 隔离）。
  - `docs/inline_blame_gitlens_pty_test.py`：**PASSED**。
  - `docs/settings_menu_help_pty_test.py`（主动导出敌对协议环境变量）：**PASSED**。
- 定向单元测试（均在上述 PTY 验证通过后执行）：
  - `cargo test -q -p croft-software-formats -- kitty_and_ghostty_env_detection_aligns_protocol_and_host_probe inline_image_protocol_detection_and_switch_warning cached_env_detectors_and_plain_host_thread_override`：3 passed。
  - `cargo test -q -p croft-software-widgets -- wide_cjk_inlay_hint_updates_cursor_clicks_and_horizontal_extent truncate_to_display_cells_handles_cjk_controls_graphemes_and_inline_values inline_blame_aligns_at_120_cells_or_two_past_a_longer_line`：3 passed。
  - `cargo test -q --bin croft -- non_vim_diff_right_edit_allows_alt_hunk_chords_and_keeps_typing_u toggling_vim_mode_in_diff_clears_diff_selection show_context_menu_keys_in_editor_match_right_click_and_ignore_plain_f10 vim_ex_vsplit_and_split_abbreviations`：4 passed。
  - `cargo test -q -p croft-software-lang -- i18n::tests settings_editor::tests`：14 passed。
- `release.sh` 验证：
  - `bash -n release.sh`、`./release.sh --help`、非法参数/目标退出码 `2`：通过。
  - 从外部临时目录以相对 `CARGO_TARGET_DIR=../<repo>/target` 运行 `<repo>/release.sh --output <tmp>/croft-release-probe`：静态 musl 构建成功，`croft 0.2.314`，产物复制成功。
  - 最终代码下再次从外部临时目录以同一相对 `CARGO_TARGET_DIR` 运行并指定 `--output` 为默认产物同路径：构建成功，输出 `输出路径与产物相同，保留 ...`（验证 `-ef` 同路径保护与 R1/R4 最终状态）。
- `git diff --check`：通过，无空白错误。
