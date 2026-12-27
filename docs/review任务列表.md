# 自定义功能逐项代码 Review 任务列表

本文档将 [自定义功能.md](./自定义功能.md) 中的全部 **40 项自定义功能**按实现复杂度与 Review 容易程度分为 4 个梯队（Tier 1 极易 → Tier 4 复杂），逐项执行代码审查、问题修复、真实 PTY 回归补齐与定向测试验证，并在每项完成后实时记录结果。

## Review 纪律（遵循 `AGENTS.md`）

1. **逐项真查代码**：对照需求文档、commit diff 与合并 `main`（0.2.314）后的最新六 crate 源码，检查逻辑正确性、边界条件、多终端编码、状态矩阵、并发/路径/panic 风险。
2. **有问题即修复**：发现实现缺陷或回归风险先修复代码，不得带病通过。
3. **真实 PTY 先行**：有代码改动或回归缺口时，必须先 `cargo build --bin croft` 构建最新二进制，再在真实 PTY 中跑通现有及补充的回归脚本；**真实 PTY 通过后**才编写或运行定向单元测试。
4. **即时记账**：每完成一项即更新本表状态、审阅记录以及 [自定义功能.md](./自定义功能.md) 对应复选框与覆盖级别。

---

## 总进度统计

- **总任务数**：40 项
- **已完成（✅）**：40 项（Tier 1 10/10 · Tier 2 10/10 · Tier 3 11/11 · Tier 4 9/9，全部完成）
- **进行中（🔄）**：0 项
- **待 Review（⬜）**：0 项

---

## Tier 1：极易（单点/局部逻辑，边界清晰，共 10 项）

| 顺序 | 编号 | 功能名称 | 原 PTY 状态 | 状态 | 发现问题与修复 / PTY 回归补齐记录 |
| --- | --- | --- | --- | --- | --- |
| 1 | `F40` | 构建发布脚本 `release.sh`、`AGENTS.md` 与 `.gitignore` | 不适用 | ✅ 完成 | 修复 `release.sh` 5 处隐患（支持并 `export` 相对/绝对 `CARGO_TARGET_DIR`、`readelf` 显式报错与缺省回退 `file` 静态校验、`aarch64` 本机 `--version`、`--output` 同路径保护）；语法、路径与校验逻辑实测通过 |
| 2 | `F35` | COMMITS 右键 `Copy Commit Hash` 菜单标签显示完整 40 位 Hash | ✅ 完整 | ✅ 完成 | 移除 `i18n.rs` 合并残留死条目 `"Copy Commit Hash"`；`commit_copy_hash_label_pty_test.py` 与 `i18n::tests` 通过 |
| 3 | `F04` | 底部面板向下箭头隐藏按钮（`▾`） | ✅ 完整 | ✅ 完成 | 源码逻辑干净无缺陷；`bottom_panel_hide_pty_test.py` 与 `terminal_panes` 4 项定向单测通过 |
| 4 | `F21` | Vim Ex 分屏缩写命令（`:vs[plit]` / `:sp[lit]`） | ✅ 完整 | ✅ 完成 | 修复无盘空白缓冲 `:vsp <file>`/`:sp <file>` 分屏失败仍覆盖原组与提示的缺陷；补充 PTY 与单测保护，全部通过 |
| 5 | `F08` | 欢迎页与命令面板移除 Take the Tour 入口（保留 `croft demo`） | ✅ 完整 | ✅ 完成 | 清理 `settings_editor.rs` 单测残留 `"tour_done"`；`welcome_tour_pty_test.py`、`app::tests::welcome`、`prefs`/`settings_editor` 单测通过 |
| 6 | `F15` | 编辑器右键 `Show Definition`（`Alt+D`）与 `Alt+M` 上下文菜单键 | ❌ 无 PTY → ✅ 完整 | ✅ 完成 | 修复 `key_input.rs` 中 `Alt+M`/`Shift+F10` 缺少 `!modal_holds_keys()` 穿透模态/已开菜单缺陷；新增 `editor_context_menu_alt_m_d_pty_test.py` 并通过 |
| 7 | `F17` | 缩进参考线三模式（`cursor`/`all`/`off`）与配置迁移 | ❌ 无 PTY → ✅ 完整 | ✅ 完成 | 审查渲染/配置层/导入逻辑无缺陷；新增 `indent_guides_pty_test.py` 覆盖三模式切换、持久化及旧键迁移并通过 |
| 8 | `F03` | 设置齿轮菜单扩展（Palette / Help / Show GitLens / Update） | ⚠️ 部分 → ✅ 完整 | ✅ 完成 | 源码审查无缺陷；扩充 `settings_menu_help_pty_test.py` 覆盖点击 `Update` 弹 `Update Check Failed` 卡片并点 `Ignore` 关闭，真实 PTY 与定向单测全过 |
| 9 | `F18` | GitLens Inline Blame 固定 120 列对齐与齿轮菜单快速开关 | ✅ 完整 | ✅ 完成 | 修复宽字符 inline blame 与 debugger inline values 右边界截断（按 grapheme 显示宽度截断并过滤控制字符），以及 `render.rs`/`mouse.rs`/`wrap.rs` 共 6 处宽字符 inlay hint 宽度误按 `chars().count()` 计算的偏移缺陷；扩充中文 PTY 与相关单测全过 |
| 10 | `F19` | 终端面板 `Ctrl+P`/`Ctrl+F` 透传与 `Ctrl+Alt+F` 终端查找 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；扩充 `terminal_find_keys_pty_test.py` 增加 alternate screen 下 `Ctrl+Alt+Up/Down` 透传实测，两项 PTY 与定向单测全过 |

## Tier 2：较易（单模块或独立子系统，共 10 项）

| 顺序 | 编号 | 功能名称 | 原 PTY 状态 | 状态 | 发现问题与修复 / PTY 回归补齐记录 |
| --- | --- | --- | --- | --- | --- |
| 11 | `F16` | 编辑器 `Alt+W` 关标签、`Alt+J/K` 切标签与菜单导航及状态清理 | ⚠️ 部分 → ✅ 完整 | ✅ 完成 | 源码审查无缺陷；新增 `editor_alt_w_jk_pty_test.py` 补齐右键菜单 `Alt+J/K` 导航、Meta/kitty 切标签回绕、Vim Insert 退模式与脏/净关闭，真实 PTY 与定向单测全过 |
| 12 | `F10` | Go to File 隐藏输入提示符与全入口模式前缀退格回退 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`quick_open_prefix_pty_test.py` 真实 PTY 与 `widgets`/`app::tests::palette` 定向单测全过 |
| 13 | `F11` | Quick Open `Ctrl+J/K` 导航、整行色带高亮（含 16 色）与 Footer 提示 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`quick_open_nav_highlight_pty_test.py` 真实 PTY 与定向单测全过 |
| 14 | `F02` | File 菜单 `Open Recent` 最近工作区 | ❌ 无 PTY → ✅ 完整 | ✅ 完成 | 源码审查无缺陷；新增 `file_menu_open_recent_pty_test.py` 覆盖跨进程 `recent.json`、子菜单、缺失目录、切根置顶、`.code-workspace`、清空与父菜单 `Exit`，真实 PTY 与定向单测全过 |
| 15 | `F28` | Source Control COMMIT 消息框仅鼠标点击提交与鼠标滚轮滚动 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`source_control_commit_mouse_only_pty_test.py`、`source_control_commit_wheel_pty_test.py` 与定向单测全过 |
| 16 | `F27` | Source Control 区域大小拖拽调整、折叠贴底、`B` 键切换与 Hero 图清理 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`source_control_resize_pty_test.py`、`source_control_hero_clear_pty_test.py` 与定向单测全过 |
| 17 | `F31` | CHANGES 列表平铺 / Tree 目录树显示方式切换 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`scm_changes_tree_view_pty_test.py` 与 4 项定向单测全过 |
| 18 | `F30` | CHANGES `F2`/`F3` 与标题箭头、Diff `↔` 交换与 Commit 短号悬浮 Tips | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`scm_changes_nav_diff_swap_pty_test.py` 与 8 项定向单测全过 |
| 19 | `F26` | Diff 标题栏与 Working 比较（`◧`/`◨`）及打开 Working 文件（`↗`） | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`diff_compare_working_pty_test.py`、`diff_open_working_file_pty_test.py` 与定向单测全过 |
| 20 | `F06` | 活动栏 4 格紧贴布局、移除心形与 Sixel 字号缩放（XTWINOPS） | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`activity_bar_zoom_pty_test.py` 与 `formats`/`croft` 5 项定向单测全过 |

## Tier 3：中等（跨多组件/协议/异步逻辑，共 11 项）

| 顺序 | 编号 | 功能名称 | 原 PTY 状态 | 状态 | 发现问题与修复 / PTY 回归补齐记录 |
| --- | --- | --- | --- | --- | --- |
| 21 | `F12` | 全选择器窗口 `Ctrl+J/K` 导航与 `Ctrl+F/B` 视口顶行翻页 | ⚠️ 部分 → ✅ 完整 | ✅ 完成 | 源码审查无缺陷；扩充 `picker_nav_pty_test.py` 补齐矮屏上下文菜单 `Ctrl+F/B` 翻页及 mock `zoxide` 的 `ZoxideJump` 全导航，真实 PTY 与定向单测全过 |
| 22 | `F13` | 选择器/设置/历史/右键菜单 `Alt+N`/`Alt+P` 循环导航 | ⚠️ 部分 → ✅ 完整 | ✅ 完成 | 源码审查无缺陷；扩充 `alt_n_p_wrap_pty_test.py` 补齐 `SettingsEditor`/`BranchPicker`/`PathPicker`/子菜单首尾回绕，真实 PTY 与定向单测全过 |
| 23 | `F07` | Dark 2026 默认主题、Vim Desert/256、16 色量化与焦点顶线 | ⚠️ 部分 → ✅ 完整 | ✅ 完成 | 源码审查无缺陷；新增 `theme_desert_16color_pty_test.py` 覆盖 `Desert`/`Desert256` truecolor、16 色 Rust 语法色相保留与 Dark 2026 16 色状态栏/hairline，真实 PTY 与定向单测全过 |
| 24 | `F01` | 活动栏 File 菜单与共享 PathPicker（Open File / Open Folder） | ⚠️ 部分 → ✅ 完整 | ✅ 完成 | 源码审查无缺陷；新增 `file_menu_path_picker_pty_test.py` 覆盖 `Open File` 补全/`Tab` 循环/`×`/外部文件、`Open Folder` 报错保窗/切根保标签及 `Exit` 脏守卫，真实 PTY 与定向单测全过 |
| 25 | `F14` | 编辑器右键 `Find in Files`、`Ctrl+Alt+F` 与 Search 非编辑态导航 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`search_keyboard_pty_test.py`、`vim_pty_test.py`（Suite 9–12）及定向单测全过 |
| 26 | `F22` | Vim `Ctrl+W h/j/k/l` 跨面板导航与状态栏 VIM 胶囊点击切换 | ⚠️ 部分 → ✅ 完整 | ✅ 完成 | 结合 `F23` 修复切换 Vim 时同步清理 `diff.selection`；新增 `vim_ctrl_w_and_pill_pty_test.py` 补齐 Explorer `Ctrl+W l`、活终端 `Ctrl+W j/k` 与点击状态栏 VIM 胶囊切换，真实 PTY 全过 |
| 27 | `F25` | Diff 变更导航跨 CHANGES 文件切换 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`diff_change_cross_file_pty_test.py` 全部 4 场景真实 PTY 通过 |
| 28 | `F33` | COMMITS 作者/短 Hash/北京时间日期列与 Find Commit 查找弹层 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`commit_graph_find_pty_test.py` 全部 15 项检查及定向单测全过 |
| 29 | `F34` | COMMITS 图 `j`/`k` 沿分支父/子导航、Merge/分叉弹窗与自动扩图居中 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`commit_graph_jk_nav_pty_test.py` 与 `commit_graph_changes_click_center_pty_test.py` 真实 PTY 全过 |
| 30 | `F38` | 远程 ELF 自动/手动更新机制（`croft update` & `.croft.build` & 弹窗） | ❌ 无 PTY → ✅ 完整 | ✅ 完成 | 源码审查（ELF64/Range206/独占原子替换）无缺陷；新增 `remote_elf_update_pty_test.py`（本地 Range HTTP 服务 + 修补时间戳真实 ELF）覆盖 CLI `--check`/200 拒绝/原地原子替换及 TUI 自动/手动/失败三态卡片，全过 |
| 31 | `F39` | Vendored `crossterm` 五项终端输入协议补丁 | ✅ 完整 | ✅ 完成 | 逐项审查 `parse.rs`/`mio.rs`/`tty.rs` 五项补丁无缺陷；全部 5 类字节流已由对应真实 PTY 脚本实测通过 |

## Tier 4：复杂（大型状态机/图形管线/深耦合核心，共 9 项）

| 顺序 | 编号 | 功能名称 | 原 PTY 状态 | 状态 | 发现问题与修复 / PTY 回归补齐记录 |
| --- | --- | --- | --- | --- | --- |
| 32 | `F09` | Explorer 键盘导航、`/` 搜索、预览跟随与活动文件高亮居中 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷（合并 `main` 后保留 `j/k/h/l/o`、`/` 搜索、预览跟随与其他字母 typeahead）；`explorer_keyboard_pty_test.py` 真实 PTY 全过 |
| 33 | `F05` | 内置图标图集无 Nerd Font 渲染与 iTerm2 局部重写 | ❌ 无 PTY → ✅ 完整 | ✅ 完成 | 抽取 `iterm2_inline.rs` 共享纯函数 `known_kitty_or_ghostty_from_env` / `resolve_inline_image_protocol` 与 `known_host_probe_for_env` 同源对齐（排除 tmux/screen 与其它显式 `TERM_PROGRAM`、显式 `TERM_PROGRAM=kitty/ghostty` 优先于泄漏辅助变量、统一非空判定、保留 `CROFT_FORCE_INLINE_IMAGES` 优先级与 `TERM_PROGRAM=croft` 禁用门控且门控优先于 force，同时统一 `detect_iterm2_inline_support` 的 SetColors/底色判定）；补齐 `vim_pty_test.py` 环境清理；新增 `icon_atlas_rendering_pty_test.py` 与单测全过 |
| 34 | `F23` | 只读 Diff 视图 Vim 支持与跨标签/分屏 Vim 临态收口 | ✅ 完整 | ✅ 完成 | 修复 `editor_input.rs::vim_clear_transient_state(true)` 未清理 `diff.selection` 导致从 Diff Visual 关 Vim 后误入右栏内联编辑态缺陷；新增 `diff_edit_alt_and_vim_toggle_pty_test.py`、`diff_vim_pty_test.py`（Suite 1–2）、`commits_editor_pty_test.py` 及单测全过 |
| 35 | `F24` | Diff Alt-方向键 Hunk 控制、撤销重做、概览标尺、中缝拖拽与冲突跳转 | ✅ 完整 | ✅ 完成 | 修复 `diff_vim.rs::route_diff_key` 中非 Vim `is_editing_right()` 分支截走 `Alt+Up/Down/Left/Right` 导致 4 个 hunk 快捷键静默失效缺陷；新增 `diff_edit_alt_and_vim_toggle_pty_test.py`、`diff_vim_pty_test.py`（Suite 3–7）、`vimdiff_hunk_jump_pty_test.py` 及单测全过 |
| 36 | `F29` | Source Control 面板内只读提交历史详情、固定 `working tree` 行与比较 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；5 个 `commit_detail_*` / `commit_compare_*` / `commit_graph_working_tree` 真实 PTY 全过 |
| 37 | `F32` | COMMITS 分支过滤、显示设置（含 first-parent）与右键只显示该分支 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；5 个 `commit_graph_filter` / `only_branch` / `rail_branch` / `first_parent` 真实 PTY 全过 |
| 38 | `F36` | 编辑器标签页打开 COMMITS 及分栏/查找/交互集成 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`commits_editor_pty_test.py` 全部 15 项检查真实 PTY 全过 |
| 39 | `F37` | COMMITS 提交图无字体图形渲染（Kitty/iTerm2/Sixel）与性能优化 | ⚠️ 部分 → ✅ 完整 | ✅ 完成 | 同 `F05` 修复 `KITTY_WINDOW_ID`/`GHOSTTY_RESOURCES_DIR` 协议识别；新增 `commit_graph_graphics_pty_test.py` 覆盖 Kitty 渲染/点击不重传/隐藏删除、Sixel RGB444 与 iTerm2 渲染，全过 |
| 40 | `F20` | Vim 模式全面优化、VSCodeVim 映射系统、Space 翻页与 V-LINE 修复 | ✅ 完整 | ✅ 完成 | 源码审查无缺陷；`vim_pty_test.py`（12/12 套件）与 `vim_visual_line_yank_pty_test.py` 真实 PTY 全过 |

---

## 详细 Review 日志

### 1. `F40` 构建发布脚本 `release.sh`、`AGENTS.md` 与 `.gitignore` — ✅ 完成
- **发现与修复**：
  - `release.sh` 原先硬编码 `$REPO_ROOT/target`，若环境设 `CARGO_TARGET_DIR` 会找不到产物；改为解析绝对 `TARGET_DIR` 并 `export CARGO_TARGET_DIR="$TARGET_DIR"`，确保从任意目录传入相对或绝对 `CARGO_TARGET_DIR` 时 Cargo 与脚本路径一致。
  - 原 `readelf -l "$BIN" | grep -q 'INTERP'` 在 `readelf` 缺失或执行失败时会静默通过；改为先检查 `readelf` 退出码并捕获输出再匹配 `INTERP`，缺 `readelf` 时回退到 `file` 校验 `statically linked|static-pie linked`。
  - 增加 `aarch64` 本机 `--version` 校验，以及 `--output` 与默认产物同路径（`-ef`）跳过 `cp` 防自拷贝报错。
- **验证**：`bash -n release.sh`、`./release.sh --help`、非法参数/目标退出码 `2` 校验通过。

### 2. `F35` COMMITS 右键 `Copy Commit Hash` 菜单标签显示完整 40 位 Hash — ✅ 完成
- **发现与修复**：合并 `main` 后 `crates/croft-software-lang/src/i18n.rs` 仍残留一条无任何调用方的 `"Copy Commit Hash"` 死条目，已删除；核实侧栏与编辑器 COMMITS 共用 `App::commit_graph_menu`。
- **验证**：最新二进制运行 `python3 docs/commit_copy_hash_label_pty_test.py` 通过；`cargo test -p croft-software-lang i18n::tests` 通过（7 passed）。

### 3. `F04` 底部面板向下箭头隐藏按钮（`▾`） — ✅ 完成
- **审查结论**：`PanelHitAreas::hide_button` 穷尽清零、`paint_panel_actions` 宽度不足自动让位、`frame.rs` 单终端 `header_slot` 边界左移避让、`mouse_input.rs` 优先于 splitter 拖动并复用 `toggle_terminal()`，实现干净无缺陷。
- **验证**：`python3 docs/bottom_panel_hide_pty_test.py` 通过；`terminal_panes` 4 项定向单测通过。

### 4. `F21` Vim Ex 分屏缩写命令（`:vs[plit]` / `:sp[lit]`） — ✅ 完成
- **发现与修复**：`src/app/editor_input.rs::vim_run_ex` 中 `:vs[plit] <file>` 与 `:sp[lit] <file>` 在无磁盘路径的空白缓冲分屏失败时仍继续执行 `open_at`，会覆盖 `"Cannot split: save the file first"` 并替换原组缓冲；改为比较分屏前后 `editor_layout.leaf_count()`，仅分屏成功时才在新聚焦组打开参数文件。
- **回归补齐与验证**：在 `docs/vim_vsplit_pty_test.py` 新增 `:vspx` 非法命令及 `:enew` 未保存缓冲执行 `:vsp right.txt` / `:sp right.txt` 真实 PTY 保护用例并运行通过；随后定向单测 `vim_ex_*`（3 passed）通过。

### 5. `F08` 欢迎页与命令面板移除 Take the Tour 入口（保留 `croft demo`） — ✅ 完成
- **发现与修复**：生产代码清理彻底，`crates/croft-software-lang/src/settings_editor.rs` 单元测试 `keys_to_hide` 中残留无效的 `"tour_done"` 项，已移除。
- **验证**：`python3 docs/welcome_tour_pty_test.py` 通过；`app::tests::welcome`（18 passed）、`prefs::tests::legacy_tour_done_is_dropped_silently` 与 `settings_editor::tests::rows_cover_all_settings_with_kinds_layers_and_unset_invariant` 均通过。

### 6. `F15` 编辑器右键 `Show Definition`（`Alt+D`）与 `Alt+M` 上下文菜单键 — ✅ 完成
- **发现与修复**：`src/app/key_input.rs` 中 `is_show_context_menu_key` 位于 `prompt` / `pending_*` / `context_menu` 模态层之前且缺少 `!self.modal_holds_keys()` 门控，导致按 `Alt+M` / `Shift+F10` 会穿透已打开的菜单或确认/输入框；已补充 `!self.modal_holds_keys()` 门控。
- **回归补齐与验证**：新增真实 PTY 脚本 `docs/editor_context_menu_alt_m_d_pty_test.py`，覆盖 surfaces（`dark-2026`）与 boxed（`black`）、Vim 开/关、传统 Meta / kitty CSI-u / CSI-u 分块 / `Shift+F10`、菜单顺序与底边 `Alt+M`、模态防穿透（含脏文件 `UNSAVED CHANGES` 确认框）、`Show Definition` / `Alt+D`、`Ctrl+Alt+D` 排除、Explorer `Alt+M` 及 Search `Alt+D` 隔离，全部通过；`app::tests::right_click` 单测补充菜单、Prompt 与三个 pending 确认框的 `Alt+M` / `Shift+F10` 防穿透断言。

### 7. `F17` 缩进参考线三模式（`cursor`/`all`/`off`）与配置迁移 — ✅ 完成
- **审查结论**：`IndentGuides` 三态渲染、配置层迁移（含同步投影与平台块重置）及 VS Code 导入实现严谨，无缺陷。
- **回归补齐与验证**：新增真实 PTY 脚本 `docs/indent_guides_pty_test.py`，覆盖 `cursor` 顶层/外层块/内层块与块内空行参考线、命令面板 `cursor → all → off → cursor` 切换及 `config.json` 持久化、`disable_indent_guides: true/false` 无告警迁移，全部通过；随后定向单元测试验证通过。

### 8. `F03` 设置齿轮菜单扩展（Palette / Help / Show GitLens / Update） — ✅ 完成
- **审查结论**：`open_settings_menu` 六项排序、键位提示、`Show GitLens` 同步、`Help` 与 `F1` 同源及 `Update` 卡片纯鼠标关闭（不抢键盘）逻辑均清晰无缺陷。
- **回归补齐与验证**：扩充 `docs/settings_menu_help_pty_test.py`，增加配置 `CROFT_UPDATE_URL=http://127.0.0.1:1/croft` 点击 `Update` 行弹出 `Update Check Failed` 卡片并点击 `Ignore` 关闭的真实 PTY 验收，全量通过；`gear_menu_show_gitlens` 与 `clicking_gear_actions_and_sponsor_palette_command` 定向单测通过。

### 9. `F18` GitLens Inline Blame 固定 120 列对齐与齿轮菜单快速开关 — ✅ 完成
- **发现与修复**：
  - `crates/croft-software-widgets/src/widgets/editor/render.rs` 中 inline blame 的右边界裁剪按 `note.chars().take(avail)` 截断，中文作者/摘要（每字占 2 cell）会超出编辑区覆盖右侧 minimap；改为抽取 `truncate_to_display_cells` 按扩展 grapheme 显示宽度截断并过滤控制字符，统一用于 inline blame 与 debugger inline values。
  - 同一模块中 6 处 inlay span 宽度计算（`render.rs` 行渲染 `row_cells.fill`、collaborator ghost label、`inlay_cells_before_cursor`、blame `hint_cols`，`mouse.rs::fill_mouse_row`，`wrap.rs` 水平滚动宽度）均误按 `chars().count()` 计算，导致宽字符 inlay hint 偏移并使 inline blame 覆盖 hint；全部修复为 `UnicodeWidthStr::width`。
- **回归补齐与验证**：在 `docs/inline_blame_gitlens_pty_test.py` 补充 145 列窗口下中文作者/摘要截断且不覆写右侧 minimap `⠉` 的第三阶段真实 PTY 验证并通过；`widgets::editor::tests` 11 项 `inline_blame`/`inlay` 单测（含新增宽字符 inlay hint 与中文 blame 裁剪用例）及 `croft` 内 `inline_blame` 定向单测全部通过。

### 10. `F19` 终端面板 `Ctrl+P`/`Ctrl+F` 透传与 `Ctrl+Alt+F` 终端查找 — ✅ 完成
- **审查结论**：终端 `Ctrl+P`/`Ctrl+F` 透传、非 TERMINAL 面板与 `Cmd+P` 分流、`Ctrl+Alt+F`/`Cmd+Opt+F`/`Cmd+F` 终端查找与 alternate screen 透传实现完整无缺陷。
- **回归补齐与验证**：在 `docs/terminal_find_keys_pty_test.py` 补齐第 10 步（进入 alternate screen `\x1b[?1049h` 运行 `cat -v` 验证 `Ctrl+Alt+Up/Down` 透传回显 `^[[1;7A`/`^[[1;7B`）；`terminal_ctrl_p_pty_test.py`、`terminal_find_keys_pty_test.py` 与 `app::tests::terminal` 3 项定向单测全部通过。

### 11. `F16` 编辑器 `Alt+W` 关标签、`Alt+J/K` 切标签与菜单导航及状态清理 — ✅ 完成
- **审查结论**：`key_input.rs`、`menus.rs`、`editor_input.rs` 与 `completion.rs` 在上下文菜单优先分派 `Alt+J/K`、切标签前退出 Vim Insert/Replace 并清理补全/签名/snippet、以及 `Alt+W` 关标签（含 MRU 回退与脏标签守卫）逻辑完整无缺陷。
- **回归补齐与验证**：新增真实 PTY 脚本 `docs/editor_alt_w_jk_pty_test.py`，覆盖传统 Meta 与 kitty CSI-u 的 `Alt+J/K` 切标签回绕、上下文菜单打开时 `Alt+J/K` 仅移菜单高亮不切标签、Vim Insert 下 `Alt+J` 退出 Insert 不插 `j` 及干净/脏标签 `Alt+W` 关闭，全部通过；`app::tests::menus` 与 `app::tests::tabs` 定向单测全过。

### 12. `F10` Go to File 隐藏输入提示符与全入口模式前缀退格回退 — ✅ 完成
- **审查结论**：Go to File 隐藏提示符、前缀 `>`/`@`/`#`/`:` 识别及各入口打开 Command Palette 后退格回退逻辑无缺陷。
- **验证**：`docs/quick_open_prefix_pty_test.py` 真实 PTY、`widgets` (`file_finder`/`quick_input`/`surface`) 及 `app::tests::palette` 定向单测全过。

### 13. `F11` Quick Open `Ctrl+J/K` 导航、整行色带高亮（含 16 色）与 Footer 提示 — ✅ 完成
- **审查结论**：`Ctrl+J/K` 上下移动、16 色整行色带对比度与 footer 模式提示共享规则清晰无缺陷。
- **验证**：`docs/quick_open_nav_highlight_pty_test.py` 真实 PTY 与 `app::tests::palette` 定向单测全过。

### 14. `F02` File 菜单 `Open Recent` 最近工作区 — ✅ 完成
- **审查结论**：`src/recent.rs`（schema 版本保护、sibling `.lock`、owner-only 原子写、损坏/高版本拒覆盖、SSH 空路径归一、CJK 宽度省略）与 `src/app/recent.rs`、`src/app/explorer.rs` 实现严谨无缺陷。
- **回归补齐与验证**：新增真实 PTY 脚本 `docs/file_menu_open_recent_pty_test.py`，覆盖跨进程写入/读取 `recent.json`、点击 File 图标展开 `Open Recent` 子菜单、缺失目录报错不改根、点击 `ws_alpha` 切根并置顶、点击 `.code-workspace` 恢复多根工作区、`Clear Recently Opened` 与 `No Recent Workspaces` 空态、以及父菜单 `Exit` 退出，全部通过；`recent::tests`（12 passed）与 `app::tests::file_menu` 定向单测全过。

### 15. `F28` Source Control COMMIT 消息框仅鼠标点击提交与鼠标滚轮滚动 — ✅ 完成
- **审查结论**：`source_control/message.rs` 与 `src/app/scm.rs`、`mouse_input.rs` 中键盘回车仅换行（含 Shift/Alt/Ctrl/Cmd+Enter 屏蔽提交）、仅鼠标点击 Commit 按钮提交，以及工作区/历史详情消息框滚轮（SGR/X10/rxvt）滚动分离与 `message_scroll_detached` 保持逻辑严谨无缺陷。
- **验证**：`docs/source_control_commit_mouse_only_pty_test.py`、`docs/source_control_commit_wheel_pty_test.py` 真实 PTY 及 `app::tests::scm`、`widgets::source_control::tests` 定向单测全过。

### 16. `F27` Source Control 区域大小拖拽调整、折叠贴底、`B` 键切换与 Hero 图清理 — ✅ 完成
- **审查结论**：`source_control/render.rs`、`clicks.rs`、`key_stops.rs`、`src/app/workbench.rs` 与 `src/app/inline_images.rs` 中消息框/COMMITS 拖拽高度与 clamp、折叠节标题贴底堆叠、折叠 COMMIT 时移除 Tab stop 并支持 `B` 键切换、以及初始化仓库后清零 `last_hero_area` 并发出一次 `terminal.clear()` 驱逐 iTerm2 hero 缓存图像逻辑严谨无缺陷。
- **验证**：`docs/source_control_resize_pty_test.py`、`docs/source_control_hero_clear_pty_test.py` 真实 PTY 及 `message_rows_resize_and_splitter_sits_between_button_and_list`、`source_control_resizes_message_box_and_commits_by_dragging_split_grips`、`leaving_the_no_repo_hero_requests_a_terminal_clear` 定向单测全过。

### 17. `F31` CHANGES 列表平铺 / Tree 目录树显示方式切换 — ✅ 完成
- **审查结论**：`source_control/change_tree.rs`、`render.rs`、`clicks.rs` 与 `src/app/scm.rs` 的平铺/目录树共享模型（工作区与历史详情一致）、目录折叠/展开、图标/快捷键 `t` 切换及 `F2`/`F3` 按当前显示顺序导航实现干净无缺陷。
- **验证**：`docs/scm_changes_tree_view_pty_test.py` 真实 PTY 及 `change_tree_path_helpers_edge_cases`、`source_control_tree_f2_f3_follow_display_order_and_list_keys`、`changes_view_icon_click_tooltip_and_directory_row_click`、`commit_detail_tree_f2_f3_and_hunk_jump_follow_tree_order` 定向单测全过。

### 18. `F30` CHANGES `F2`/`F3` 与标题箭头、Diff `↔` 交换与 Commit 短号悬浮 Tips — ✅ 完成
- **审查结论**：`source_control/clicks.rs`、`editor/diff_view.rs`、`src/app/scm.rs`、`src/app/diff_merge.rs` 中 `F2`/`F3` 多编码与标题 `↑`/`↓` 箭头同步、提交比较按时间先后排序、Diff 标题栏 `↔` 交换左右并保护写回与刷新保持方向、以及标题与标签短号悬浮显示 commit tips 均逻辑严谨无缺陷。
- **验证**：`docs/scm_changes_nav_diff_swap_pty_test.py` 真实 PTY 及 `diff_header_swap_button_hover_and_commit_hover_regions`、`source_control_f2_f3_*`、`diff_swap_*`、`swapped_*` 共 8 项定向单测全过。

### 19. `F26` Diff 标题栏与 Working 比较（`◧`/`◨`）及打开 Working 文件（`↗`） — ✅ 完成
- **审查结论**：`src/app/diff_merge.rs` 与 `editor/diff_view.rs` 中 `◧`/`◨` 比较工作区（含缺失 0 字节、递归建目录写回与撤销）、`↗` 打开工作区文件（右优先/重命名回退左、缺失文件弹窗创建或取消）实现完整无缺陷。
- **验证**：`docs/diff_compare_working_pty_test.py`、`docs/diff_open_working_file_pty_test.py` 真实 PTY 及 `compare_icons_open_working_views_from_a_two_file_diff` 定向单测全过。

### 20. `F06` 活动栏 4 格紧贴布局、移除心形与 Sixel 字号缩放（XTWINOPS） — ✅ 完成
- **审查结论**：`ACTIVITY_BAR_WIDTH=4` / `ACTIVITY_ICON_HEIGHT=2` / `ACTIVITY_ICON_GAP=0` 紧贴布局、移除心形图标保留命令面板 `Help: Sponsor croft`、Sixel 未知像素 `8×16` 保守回退铺底、以及 `on_resize` → `CELL_PIXEL_QUERY` → `xtwinops_cell_pixel` → `poll_cell_pixel_report` 字号缩放重烘逻辑严谨无缺陷。
- **验证**：`docs/activity_bar_zoom_pty_test.py` 真实 PTY 及 `da1_and_host_probe_parsing`、`activity_bar_*`、`cell_pixel_of_*`、`resolve_cell_pixel_*` 5 项定向单测全过。

### 21–31. Tier 3 全部 11 项（`F12`, `F13`, `F07`, `F01`, `F14`, `F22`, `F25`, `F33`, `F34`, `F38`, `F39`） — ✅ 全部完成
- **审查结论**：逐项核查全部 picker 分派与 `picker_rows.rs`、`color_depth.rs` 16 色量化、`path_picker.rs`、`search.rs`、`key_input.rs` 跨面板 `Ctrl+W`、`self_update.rs`/`build_meta/format.rs`/`host_integration.rs` 远程 ELF 更新及 `vendor/crossterm` 五项输入补丁，逻辑严谨无缺陷（`F22` 关联的 Diff 状态栏切 Vim 清理选区问题在 `F23` 一并修复）。
- **回归补齐与验证**：
  - 扩充 `docs/picker_nav_pty_test.py`（补齐矮屏上下文菜单 `Ctrl+F/B` 翻页及 mock `zoxide` 的 `ZoxideJump` 导航）、`docs/alt_n_p_wrap_pty_test.py`（补齐 `SettingsEditor`/`BranchPicker`/`PathPicker`/子菜单首尾回绕）；
  - 新增 `docs/theme_desert_16color_pty_test.py`（`F07`）、`docs/file_menu_path_picker_pty_test.py`（`F01`）、`docs/vim_ctrl_w_and_pill_pty_test.py`（`F22`）、`docs/remote_elf_update_pty_test.py`（`F38`）；
  - 全部 11 项对应真实 PTY 脚本（含 `search_keyboard`、`diff_change_cross_file`、`commit_graph_find`、`commit_graph_jk_nav`、`commit_graph_changes_click_center`）及定向单测全部通过。

### 32–40. Tier 4 全部 9 项（`F09`, `F05`, `F23`, `F24`, `F29`, `F32`, `F36`, `F37`, `F20`） — ✅ 全部完成
- **发现并修复 3 处生产代码缺陷**：
  1. **`F05`/`F37`（`crates/croft-software-formats/src/iterm2_inline.rs::read_inline_image_protocol`）**：`known_host_probe_from_env()` 通过 `KITTY_WINDOW_ID` / `GHOSTTY_RESOURCES_DIR` 识别主机并跳过 DA1/Sixel 探测，而 `read_inline_image_protocol()` 未识别这两个变量，导致 `TERM` 被覆写为 `xterm-256color` 时既跳过 Sixel 又无法启用 Kitty 图形协议。已抽取共享纯函数 `known_kitty_or_ghostty_from_env` / `resolve_inline_image_protocol` / `known_host_probe_for_env` 同源对齐：排除 tmux/screen 与其它显式 `TERM_PROGRAM`、显式 `TERM_PROGRAM=kitty/ghostty` 优先于泄漏的辅助变量（避免 Kitty 误开 DECLRMM）、统一非空判定、保留 `CROFT_FORCE_INLINE_IMAGES` 优先级与 `TERM_PROGRAM=croft` 禁用门控；共享门控判定同步约束 `detect_iterm2_inline_support`，确保禁用图片时不发 `SetColors`；PTY 补充 Ghostty、嵌套 croft 禁用门控与门控优先于 force 用例。
  2. **`F24`（`src/app/diff_vim.rs::route_diff_key`）**：`7db266fa2` 合并 `main` 后将非 Vim `is_editing_right()` 分支放在 `route_diff_key` 最顶部，提前截走了 `Alt+Up/Down/Left/Right` 并转交 `handle_diff_edit_key` 后被静默丢弃，导致非 Vim 右栏编辑态下 4 个 hunk Alt 方向键全部失灵。已将 `is_diff_change_jump_key` / `is_diff_overwrite_hunk_key` 提前并在执行前清理右栏编辑选区，同时保留 `u`/`Ctrl+U` 在编辑态之后以保护正文打字。
  3. **`F23`/`F22`（`src/app/editor_input.rs::vim_clear_transient_state`）**：`clear_selection == true` 时只清了 `self.editor.clear_selection()` 而漏清 `self.editor.diff.selection`，导致在可编辑 Diff 右栏处于 Vim Visual 选区时点击状态栏关闭 Vim 后，残留右栏选区立刻将只读 Diff 切入右栏内联编辑态。已补充同步清理 `diff.clear_selection()`。
- **回归补齐与验证**：
  - 新增 `docs/icon_atlas_rendering_pty_test.py`（`F05`，覆盖 Kitty/iTerm2、`GHOSTTY_RESOURCES_DIR`、`TERM_PROGRAM=croft` 禁用门控与远程 force 兼容场景）、`docs/commit_graph_graphics_pty_test.py`（`F37`）、`docs/diff_edit_alt_and_vim_toggle_pty_test.py`（`F23`/`F24` Bug 2 & 3 固化回归，含两文件 Diff `Alt+Left`、Meta `Alt+Up` 与 Vim OFF→ON 选区清理），全部在最新编译二进制真实 PTY 中通过；
  - 为 Bug 2 & 3 补充 `app::tests::diff_vim` 定向单测（覆盖 `Alt+Up/Down/Left/Right`、Vim ON↔OFF 与 `vim_enter_normal_mode_command`）并补充 `widgets::editor` 宽字符 inlay/debugger inline values 与 `iterm2_inline` 共享探测纯函数单测；
  - `explorer_keyboard`（`F09`）、5 个 `F29` 脚本、5 个 `F32` 脚本、`commits_editor`（`F36`）、`vim_pty`（12/12）与 `vim_visual_line_yank`（`F20`）、`vimdiff_hunk_jump`（`F24`）及 `diff_vim_pty_test.py`（7/7 套件，`F23`/`F24`）全部真实 PTY 回归通过。
