# Vim 模式真实 PTY 回归测试指南

本文记录 Croft Vim 模式的真实终端（PTY）端到端测试思路、套件覆盖、运行方式与维护约定。测试脚本为 [`docs/vim_pty_test.py`](./vim_pty_test.py)，实现与历史缺陷记录见 [`docs/vim优化.md`](./vim优化.md) 第 6.8 节。

## 1. 测试目标与原则

- **只测真实运行路径**：启动编译出的真实 `croft` 二进制，在 Linux PTY 中用真实终端字节流驱动，不使用 `TestBackend`、不直接调用内部函数，也不以单元测试替代集成验收。
- **屏幕 + 落盘双重校验**：
  - 屏幕校验用于交互反馈：模式栏（`NORMAL`/`INSERT`/...）、`showcmd` 回显（如 `2d`）、光标形态 DECSCUSR（块/下划线/竖线）、状态文本、标签页等。
  - 文件落盘校验用于最终事实：通过 `:w` 或 `ZZ` 保存后读取磁盘内容，断言每个命令的最终效果。
- **隔离、可重复**：每个套件使用独立的临时工作区、临时 `HOME`、临时 `XDG_CONFIG_HOME`/`XDG_STATE_HOME` 与自己的配置文件，互不污染，也不会读写开发者的真实配置。
- **以标准 Vim 为语义基准**：不确定的语义先用本机真实 Vim 验证（例如 `vim -Nu NONE -n -es`），再写断言，避免凭记忆写出错误期望。

## 2. 运行方式

在仓库根目录执行（长命令建议按项目规范使用 `script -qefc` 保留实时输出与日志）：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --bin croft
python3 docs/vim_pty_test.py
```

成功时退出码为 0，并输出：

```text
ALL 7 REAL-ENVIRONMENT PTY VIM SUITES PASSED!
```

- 可通过环境变量 `CROFT_BIN=/path/to/croft` 指定被测二进制；否则自动从仓库根目录的 `cargo metadata` 解析 `target_directory`，使用其中的 `debug/croft`。
- 脚本会自行从自身位置推导仓库根目录，因此从任意当前目录运行 `python3 /path/to/croft/docs/vim_pty_test.py` 都可以。
- 辅助回归（实现层快速检查，不替代本脚本）：

```bash
cargo test --bin croft -- --test-threads=4 vim
```

## 3. 测试环境与夹具

### 3.1 进程与终端

`RealCroftPty` 使用 `pty.openpty()` 创建伪终端，通过 `TIOCSWINSZ` 设置默认 `30x120` 窗口：

- 启动命令：`croft <workspace> --zen --open-file <file>`（无文件场景可使用仅 workspace）。
- 环境变量：过滤 `SSH_*`、`TMUX`、`STY`、`KITTY_WINDOW_ID`、`ITERM_SESSION_ID`；设置 `HOME`/`XDG_CONFIG_HOME`/`XDG_STATE_HOME` 指向临时目录，`TERM=xterm-256color`、`COLORTERM=truecolor`、`SHELL=/bin/sh`。
- 写入 `$XDG_CONFIG_HOME/croft/config.json`：

```json
{
  "vim_mode": true,
  "suppress_terminal_warning": true,
  "vim": { "use_system_clipboard": false }
}
```

其中 `suppress_terminal_warning` 是真实测试的关键：在 `xterm-256color` 下 croft 启动会显示 `UNSUPPORTED TERMINAL` 启动提示，任何按键只用于关闭该提示，会吞掉脚本发送的第一个键（典型症状：`2d` 状态栏只剩 `d`，`3x` 只删 1 个字符）。测试必须关闭该提示，或先发送一个哑键。

- 可选 `keybindings.json`：仅套件 7 使用，用于验证用户映射。
- 启动参数 `--open-file` 让测试直接打开目标文件（路径由测试临时目录构造）。

### 3.2 终端交互

- `wait_ready("NORMAL")`：循环读取 PTY 输出，等待屏幕/文本中出现 `NORMAL` 后继续。
- `send()` / `send_keys()` / `ex()`：向 master fd 写入真实按键字节（普通字符、ESC 序列、Ctrl 字节等）；`ex("w")` 即发送 `:w<CR>`。
- 终端查询应答：脚本内 `_answer_terminal_queries()` 对 DA1（返回 `ESC[?62;22c`）与 DSR（`ESC[1;1R`）做响应，并跟踪 alt screen 状态。
- 输出读取：非阻塞 master fd + `select`，按固定 `pump`/`settle` 时间窗口收取字节。
- 退出：`quit_and_wait()` 发送 Esc 与 `:qa!` 并回收退出码；每个套件在 `finally` 中 `close()` 清理 master fd、进程组与临时目录。

### 3.3 简化 VT 屏幕模型

脚本内置了一个轻量 ANSI/VT 解析器，维护一个 `rows × cols` 字符网格与前缀/定位状态：

- 忽略 OSC / DCS / APC 序列与颜色样式。
- 支持测试用到的 CSI 子集：`H`/`f` 光标定位、`J` 清屏、`K` 清行、`b` 重复字符、`C` 光标前移，以及 `\r`、`\n` 与普通字符写入。
- 提供 `plain_text()`（去除控制序列后的原始文本）与 `screen_text()`（网格快照）。
- **限制**：它不是完整终端模拟器，不处理滚动、宽字符、完整 CSI 和颜色；因此屏幕断言用于辅助检查（模式、showcmd、光标形态、标签等），最终内容始终以保存后的文件为准。

## 4. 七个测试套件与覆盖点

脚本中 `run_all_tests()` 按顺序执行 7 个套件，每个套件独立临时工作区、独立进程，验证后保存/退出并断言文件内容。

### Suite 1：模式、光标形态、Insert/Replace、Undo/Redo 与 `.` 重复

- 文件：`hello world` / `  indented` / `last line`。
- 断言 Normal 块光标（`DECSCUSR`）、operator-pending 下划线光标及 `showcmd` 显示 `2d`、Insert 竖线光标。
- `i`/`a`/`I`/`A`/`o`/`O`、`Ctrl+[` 退出 Insert；计数插入 `3a!`、`I` 首个非空白、`o` 新行。
- Insert 模式控制键：`Ctrl+u`、`Ctrl+w`、`Ctrl+h`、`Ctrl+v<Tab>` 字面量、`Ctrl+o 0` 一次性 Normal 命令、`Ctrl+r a` 插入寄存器。
- 字符替换 `r`、计数替换 `2rX`、Replace 模式 `RYY`、`u`、`Ctrl+r`、`$.` 重复上一次修改。
- 关键标准校准：
  - `yw` 包含词后尾随空格（寄存器为 `PRE_hello `）。
  - `2rX` 后光标停在最后一个被替换字符（第二个 `X`），故 `llRYY` 实际覆盖 `t `，结果为 `XXsYYlinYY`。

### Suite 2：Motion 与视口滚动

- 脚本实际发送并验证的运动：`h/j/k/l` 与方向键（`Right/Down/Up/Left`）、`+`/`-`、`w/b/e`、`W/B/E/ge/gE`、`0/^/$/_/g_`、`{N}|`、`gg/G`、`f`/`t`/`;`、`}`/`{`、`(`/`)`、`%`、`]]`、`f+[(lrB` 组合、`Ctrl+d/u/e/y`、`zz/zt/zb`。
- 场景文件包含多段落、标点、句子、括号嵌套和查找目标行，验证落盘结果。
- 覆盖本轮修复的两个回归：
  - `0}` 从首段停到紧邻空行，再 `+` 进入下一段首（而非直接跳到文件末尾）。
  - 句子运动 `)`/`(` 可在句首/句中/空行/段首之间正确回退与前移（`Next sent!` → `Sext sent!` → `(rs` 回到 `second`）。
- 标准校准：`ge` 从 `deltA` 末尾回跳落在标点 `-`。
- 说明：Suite 2 的注释/标题列出了更广的运动清单（空格/退格/回车、`F`/`T`/`,`、`H`/`M`/`L`、`Ctrl+f/b`），当前脚本**没有**实际发送这些键；后续回归扩展可优先补齐。

### Suite 3：Operators、文本对象、大小写/缩进/注释与空定界符

- 文件为 Rust 代码，覆盖：
  - 空定界符 `ci(42`、`ci"ok`、转义引号内 `ci"`、`da[`、`ci<i32`、空标签 `<div></div>` 的 `citSPAN`。
  - 计数增量 `5Ctrl+a`（9→14）与 `2Ctrl+x`（14→12）。
  - `J` 合并行后 `gcc` 注释；`^gUiw` 大写、`w~` 翻转大小写、`>>` 缩进。
  - 末行 `Gcc` 替换整行并保留缩进。
- 全部通过保存文件内容断言。

### Suite 4：寄存器、行级粘贴、Visual / V-Block 与宏

- 匿名寄存器、`"0`、`"_` 黑洞、整行 `yy` 与 `"0P` 后光标落点校验（`rK` 验证落在首个非空白）。
- `Ctrl+v` 块选择 + `I#` 在三行同时插入前缀。
- 字符 Visual `vloU`：`o` 交换选区端点、`U` 转大写（`m1` → `M1`）。
- 宏录制 `qa...q` 与 `@a` 重放（`I*<Esc>jq`、`jq`、`@a`）。
- 说明：套件标题包含 V-Line，当前脚本未实际进入 `V` 行选择或 `gv` 重选；多行选择与选区路径已有其他场景/实现层测试覆盖，但若要作为真实 PTY 回归项需在脚本中补充。

### Suite 5：搜索/incsearch、Ex 替换、命令行与 `:sort`/`:set`

- `/alpha` 增量预览 + Esc 恢复原位；光标位于匹配起点时 `d/foo<CR>` 的删除边界。
- 正则捕获替换 `:2,2s/\([a-z]\+\)=\([a-z]\+\)/\2=\1/g`（`key=val one=two` → `val=key two=one`）。
- 交互式 `:3,3s/cat/dog/gc` + `ynl` 回答（`cat cat cat` → `dog cat dog`）。
- `:4,6sort` 排序；`:no<Tab>` 命令行补全为 `:noh`；`:set ic scs rnu`。
- 通过 `ZZ` 保存并关闭，清理退出。

### Suite 6：Marks、`gf`、跳转列表、交替文件与分屏

- 全局 mark `mA` 设置与 `'A` 跨文件跳回。
- 行内 `goto second.txt:2`，`w` 移到路径再 `gf` 打开第二文件并定位第 2 行，追加 `_GF`。
- `Ctrl+^` 切回交替文件并修改；`Ctrl+w s` 水平分屏、`Ctrl+w k`/`Ctrl+w Ctrl+j` 窗口跳转、`:only` 收尾、`:wqa` 退出。
- 标准校准：脚本按键必须为 `w` + `gf`（`wgf`）；写成 `wfgf` 会多一个 `f` 进入 find pending，状态栏停在 `f`，不会打开文件。
- 说明：该套件标题中的 Jump List 与 Tabs（`Ctrl+o`/`Ctrl+i`、`gt`/`gT`）当前没有独立按键/断言；实际覆盖的是全局 mark、`gf`、`Ctrl+^` 交替文件与分屏/`:only`。后续可在此套件追加 Jump List 和 Tabs 的真实 PTY 用例。

### Suite 7：用户 Keymap、Leader 序列、`jk -> Esc` 与 `timeoutlen`

- `config.json` 设置 `leader = " "`、`timeoutlen = 150`；`keybindings.json` 提供：
  - `jk -> <Esc>`（`vim_insert`）
  - `H -> ^`、`L -> $`（normal/visual）
  - `Q -> L`（`recursive: true`，展开后到 `$`）
  - `<leader> w -> save_file`（normal）
- 验证递归展开 `Qa!`、`ja` 立即输出、单个 `j` 超过 150ms 后按字面量输出、`jk` 退出 Insert、`H`/`iSTART_`、`<leader> w` 直接保存。
- 通过保存文件 `"    START_hello world!jaj\n"` 检查完整输入与超时行为。

## 5. 与标准 Vim 的校准记录

编写或修改断言前，用真实 Vim 对同一按键序列验证；当前已确认的差异点：

| 主题 | 标准 Vim 行为 | 说明 |
| --- | --- | --- |
| `yw` | yank 包含词后空格 | `"PRE_hello "`；只要词用 `ye` |
| `{count}r{char}` | 光标停在最后一个被替换字符 | `2rX` 后在第二个 `X` |
| `ge` 从词尾回跳 | 遇到标点串会停在标点上 | `gamma-deltA` 上落到 `-` |
| `}`/`{` | 段内 `}` 停在段尾空行；无空行时落到缓冲区最后字符 | 连续空行会跳过；空行上继续跨段 |
| `(`/`)` | 句首/段首/空行/EOF 均是边界；句首再退到上一句/空行 | 多行无标点段落视为同一句 |
| `gf` | 光标移到文件名后 `gf` 打开并解析 `:line` | 测试中先行 `w` 到 `second.txt:2` |

可以用如下方式快速验证标准 Vim：

```bash
vim -Nu NONE -n -es -c 'call cursor(1,1)' -c 'normal! 2rX' -c 'call writefile([col("."), getline(1)], "/tmp/vim-out")' -c 'qa!' file.txt
```

## 6. 新增/维护测试的约定

1. 在 `run_all_tests()` 中新增独立套件块（或先拆分为 `run_suite_N()` 函数），沿用 `with tempfile.TemporaryDirectory(...)` + `RealCroftPty(...)` + `try/finally tui.close()` 结构。
2. 文件写入后务必在退出/保存后读取磁盘内容断言；屏幕断言前保证已经 `pump` 到刷新（`wait_ready` 只保证 NORMAL 出现，不保证后续每帧已完成）。
3. 不要依赖真实用户目录：每个套件都使用临时 HOME/XDG 目录。
4. 新配置默认必须包含 `suppress_terminal_warning: true`，除非该套件专门测试启动提示。
5. 需要测试终端光标形态/状态栏 `showcmd` 时，直接断言 `raw_output` 中的 DECSCUSR 字节或 `screen_text()` 文本。
6. 若断言结果与直觉不符，先用本机 `vim` 验证标准语义，再决定修 croft 还是校准脚本；不要把错误的脚本期望留给后续回归。
7. 保持各套件的 `settle`/`pump` 足够覆盖异步渲染和输入处理；测试失败信息中附带屏幕尾行或文件内容，便于定位是状态机、渲染还是脚本时序问题。

## 7. 已知限制

- 依赖 Linux PTY 与 Python 3；不适用于 Windows 原生终端（WSL 可用 Linux 路径）。
- 默认被测二进制为 debug 构建（`target/debug/croft`，或 `CROFT_BIN` 指定）；不自动构建 release。
- 简化 VT 解析器只覆盖测试用到的序列，不是完整终端仿真；UI 大幅改版时可能需要同步扩展 `_feed_vt`。
- 系统剪贴板禁用（`vim.use_system_clipboard: false`），不验证真实系统剪贴板/OSC 52。
- 不覆盖 LSP 语义跳转、鼠标交互、内联图片与终端渲染样式。
- 时间驱动测试对高负载机器敏感；若出现偶发等待超时，先重跑并检查 `settle`/`pump` 与机器负载。

## 8. 关联文档

- Vim 实现细节、设计决策与历史缺陷：[`docs/vim优化.md`](./vim优化.md)
- 项目中其他无法复现/环境相关的测试陷阱记录：[`docs/bug.md`](./bug.md)
