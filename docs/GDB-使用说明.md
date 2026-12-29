# 外部 GNU GDB 调试使用说明

Croft 内置 `crates/croft-gdb-mi` 桥接，通过 GNU GDB 的 MI2 接口把 DAP 请求转发给外部 GDB，支持 Cortex-M3 的 `arm-none-eabi-gdb` 以及本机 x86-64 的 `gdb` / `x86_64-gdb`。两种 GDB 均从 `PATH` 查找，也可以在单项配置中用 `gdbPath` 指定可执行文件绝对路径；不需要另外安装 DAP 适配器。原有 `cortex-m3`（内置 Rust RSP 后端，支持无前缀视图命令与 GDB 控制台语法）保持不变，默认的 C/C++、Python、JS/TS、Go 调试适配器也保持不变。

## 构建与配置

```bash
cargo build --locked --bin croft
./target/debug/croft --version
```

只用外部 GDB 时可省略默认 feature：`cargo build --locked --no-default-features --bin croft`。把 [launch.example.json](launch.example.json) 中需要的配置合并进工程的 `.croft/launch.json`（或 `.vscode/launch.json`），替换程序路径、端口等字段。进入工程后用编译好的 Croft 打开工程，在 Run and Debug 中选择配置，F5 开始/继续，F9 设置源码断点。

| type | request | 适用方式 |
|---|---|---|
| `arm-none-eabi-gdb` | `attach` | 启动外部 `arm-none-eabi-gdb`，用 `program` 的 ARM ELF 符号连接 `target`（GDB Server 地址）。读取 CPUID，只接受 Cortex-M3；默认用 GDB 将 ELF 加载段写入目标内存，从 ELF 向量表设置初始 SP、将 PC 设为 ELF 入口，并停在入口（`loadOnAttach` 默认 `true`，`stopAtEntry` 默认 `true`） |
| `gdb` 或 `x86_64-gdb` | `launch` | 启动系统 `gdb` 调试本机 x86-64 ELF。支持 `args`（字符串数组或按空白拆分的字符串，如 `"arg1 arg2 arg3=xc"`，单/双引号保留参数内空格）、`env`、`envFile`、`cwd`；`stopOnEntry` 为 `true` 时停在 `main` |
| `gdb` | `attach` | 用 `processId` 指定本机进程，或使用 `${command:pickProcess}` 进程选择器。`program` 与进程映像匹配；也可以省略 `program` 由 GDB 加载进程映像 |
| `gdb` | `attach` | 用 `target` 指定远端 gdbserver 地址（如 `127.0.0.1:2345`），并提供本地匹配的 x86-64 ELF 作为 `program` |
| `cortex-m3` | `attach` | 原有的原生 Rust RSP 客户端，不启动外部 GDB，提供无前缀视图命令并支持常用 GDB 控制台语法 |

`arm-none-eabi-gdb` 只接受 `attach` + `target`，与 `cortex-m3` 一样；`${command:pickProcess}` 仅适用于本机 `gdb` 的 `attach`，ARM GDB 和 `launch` 配置会被拒绝并提示。内置 `cortex-m3` 配置只支持 `${...}` 变量，字符串中出现任意 `$()` 指令都会在通用求值前被拒绝，不会打开输入页面或执行 `$(shell)`/`$(readfile)`。

## 使用说明

ARM 调试前，由用户启动探针对应的 GDB Server。建议使用 `-mcpu=cortex-m3 -mthumb -Og -g3` 编译。远端符号路径不同时可加：

```json
"sourceFileMap": { "/ci/fw": "/home/me/fw" }
```

这会在连接前通过 GDB 设置 `set substitute-path`。

`arm-none-eabi-gdb` 的 attach 与内置 `cortex-m3` 后端的默认流程一致：连接并校验 Cortex-M3 CPUID 后，执行 GDB `-target-download` 把 ELF 的加载段写入目标内存（RAM 固件写入 SRAM），从 ELF 向量表读取初始 SP 并设置 `$sp`，把 PC 设为 ELF 入口（保留 Thumb 位）；随后默认停在入口（`stopAtEntry: true`，也兼容 `stopOnEntry`），不发送 monitor/reset；不执行指令。可选字段：

- `"loadOnAttach": false`：只读附加，不下载 ELF、不修改 SP/PC（仍会连接并校验 CPUID）；
- `"stopAtEntry": false`（或 `"stopOnEntry": false`）：加载并设置 PC/SP 后，在客户端 `configurationDone` 时自动继续运行；
- 未写上述字段时，`loadOnAttach` 与 `stopAtEntry` 对 ARM GDB attach 均默认为 `true`。

注意：默认会写目标内存并改动核心状态，请确认 `program` 指向的 ELF 与目标硬件/地址布局一致；不需要写目标时显式设置 `"loadOnAttach": false`。远程断开时请求 detach，之后 CPU 状态由 GDB Server 决定。不要同时让 `cortex-m3` 与外部 GDB 两个后端连接同一探针。

本机示例可用 `gcc -g -O0 hello.c -o build/app` 编译。启动时工作目录默认是工程根目录，也可用 `cwd` 指定；`args` 与 `env` 会传给被调试程序。Linux 本机启动与 PID 附加需要系统允许 ptrace（Yama `ptrace_scope=1` 时，目标进程需要允许附加，例如设置 `PR_SET_PTRACER`，或由用户放宽设置）。`launch` 模式使用独立伪终端转发程序输出，不支持交互式输入；`attach` 模式保留原终端。

launch.json 的 `env` 与配置字符串里的 `$(...)` 指令：

- `env` 对象中的键值除传给被调试程序外，还可作为 `${键名}`（或 `${env:键名}`）在配置其他字段和 `env` 值中引用；查找时 launch.json 的 `env` 优先于 shell 环境变量，未定义时回退到 shell 环境变量（`${键名:-默认值}`/`${键名-默认值}` 等 bash 写法同样适用）。`env` 的值可以引用另一个 `env` 键（与声明顺序无关），循环依赖会在启动前报错；键值引用同名键（如 `"PATH": "${PATH}:/opt"`）时回退到 shell 中的同名变量。`env` 里同样支持下面的 `$(...)` 指令。
- `$(getstring "提示" timeout=秒 default="默认值")`：文本输入，`timeout` 与 `default` 可选；`timeout` 为秒（可小数，最大 86400 秒）；字符串有空格时用单/双引号，否则可不加引号。
- `$(choice "提示" "opt1 | opt2 | opt3" timeout=秒 default="opt2")`：单选，选项用 `|` 分割，`timeout` 与 `default` 可选（`timeout` 上限同样为 86400 秒）；未写 `default` 时超时采用第一项。
- `$(readfile 路径 default="回退")`：启动解析配置时读取 UTF-8 文本（相对路径以工作区根目录为基准，路径参数可含 `${...}` 变量），裁掉内容末尾换行；读取失败时使用 `default`，未写 `default` 报配置错误。
- `$(shell "命令" timeout=秒 default="回退")`：启动解析配置时在工作区目录用 `sh -c`（Windows 为 `cmd /C`）执行命令，取 stdout 并裁掉末尾换行；`timeout` 为秒（可小数，未写默认 10 秒，最大 86400 秒），超时、非零退出、无法启动或 stdout/stderr 合计超过 1 MiB 时终止整个命令组并使用 `default`，未写 `default` 报配置错误。命令含空格时必须用单/双引号包住；命令里的 `${...}` 只有 Croft 支持的变量（内建变量如 `${workspaceFolder}`、`${input:...}`、`${env:键名}`、多根 `${workspaceFolder:名称}`，以及 launch.json `env` 中定义的键和命中配置 `env` 的 `${键名:-默认值}`）在执行前展开，其余 `${...}`（如 shell 自身的 `${HOME}`、`${#PATH}`、`${PATH#*:}`、`${1:-x}`、`${IFS}`）和 `$变量` 原样交给 shell 处理。

`getstring` / `choice` 会在启动配置（或 compound 的所有成员）时去重收集到同一个 `Launch Inputs` 页面：`Tab`/`Shift+Tab`/`↑`/`↓` 切换字段，`←`/`→`/`Home`/`End` 选择选项，`Space`/数字键直接选选项，`Enter` 提交，`Esc` 取消；编辑带 `timeout` 的字段会取消该字段的超时；到期且未编辑的字段自动采用默认值（choice 未写 `default` 时采用第一项），只有全部字段都按超时默认完成时才自动继续启动，存在无 `timeout` 字段时仍等待输入并手动提交。提交后答案按指令原文填回并替换到配置中，`args` 字符串形式再按空格拆分成独立参数。`readfile` / `shell` 自动求值，不进入输入页面；配置里没有 `getstring`/`choice` 时直接求值并启动。同一次启动解析中，展开后命令/路径、超时和默认值相同的自动指令只求值一次；同一原文在不同 `env` 上下文展开出不同命令时分别求值。

仅使用可信的配置、ELF、GDB 和远端地址。`$(shell ...)` 会在启动配置时同步执行命令（直到完成或超时），只应用于可信配置；`$(readfile ...)` 也会读取指定路径。GDB 表达式及断点条件可能改变目标状态或读取外设；Rust 后端的内存保护开关不适用于外部 GDB。

## 调试功能

- 支持源码与函数断点、条件断点、正整数命中次数（忽略前 N-1 次）、继续、暂停（F6）、单步进入（F11）、跨过（F10）、跳出（Shift+F11）、指令粒度单步、线程和调用栈、Locals / Registers 作用域、子变量、表达式求值。部分能力依赖 DAP 前端；如当前前端未提供 `readMemory` / `disassemble` 的可视化入口，它们仍可通过 DAP 请求使用（`readMemory` 单次最多 4096 字节，`disassemble` 支持向前解码至多 256 条指令）。
- 外部后端不提供日志断点（带 `logMessage` 的断点会在响应中返回未验证及原因），但调试控制台支持调试类 GDB 指令。
- 调试控制台可直接输入普通表达式（如 `counter`、`a + b`、`$pc`、`i != 0`、`i/2`、`next + 1`）求值；带参数或格式的调试类 GDB 命令可直接输入（如 `p/x xx`、`b main`、`clear main`、`info registers`、`x/4i $pc`、`set $pc = ...`、`monitor reset`、`bt`），`watch` / `rwatch` / `awatch`（及缩写 `wa` / `rw` / `aw`）只要带表达式参数也直接按 GDB 命令执行（如 `watch g`、`watch -l g`、`watch *ptr`、`awatch phy_need_reset`），也可用 `/gdb <命令>` 或 `-exec <命令>` 显式执行任意调试 GDB CLI 命令。常用无参数调试命令 `bt`、`where`、`next`/`n`、`step`/`s`、`continue`/`c`、`finish`/`fin`、`delete`/`d`、`list`/`l` 也会直接执行；为避免与同名变量/表达式冲突，`run`、`load`、`monitor`、`info` 等无参数写法、`watch`/`rwatch`/`awatch` 无参数输入，以及 `p/x` 无参数、`x/2`、`i/2`、`x + 1`、`b *addr`、`p &x` 等写法不自动识别，请用 `/gdb` 或 `-exec`。
- 调试控制台执行 `break` / `clear` / `delete` 创建或删除断点、执行 `watch` / `rwatch` / `awatch` 创建 watchpoint 后，会同步更新左侧 BREAKPOINTS 与 WATCH：`=breakpoint-created` / `=breakpoint-deleted` 通知负责增量同步，`watch`/`rwatch`/`awatch`/`delete`/`clear` 等命令后还会用 `-break-list` 对账补发缺失条目或移除已消失的 watchpoint；`watch -l expr` 的 `-location` 前缀会被剥离为 `expr` 显示在 WATCH。控制台 `delete`/`clear`/`d` 删除 watchpoint 后 WATCH 中对应表达式也会移除（同一表达式仍有其它 watchpoint 时保留）。
- 在 WATCH 面板用 ✕、`Delete`、`Edit Expression` 或命令 `Debug: Remove All Watch Expressions` 删除/替换表达式时，会通过 `croft/deleteBreakpoints` 同步删除 GDB 中由控制台创建的对应 watchpoint（同一表达式多个编号如 `watch` + `awatch` 会一起删除；`Edit Expression` 删除旧表达式对应的 watchpoint），删除后 `info watch` 不再残留；该请求在目标运行中也可执行。控制台再次 `watch` 已在 WATCH 中的同名表达式时刷新其显示值而不重复添加行。
- 调试控制台仍拒绝会逃逸到本机 shell/脚本解释器的命令：`shell`（含 `!` 快捷方式）、`python` / `python-interactive` / `pi` / `py`、`source` / `so`、`eval` / `ev`、`define`、`document` / `doc`、`commands`、`compile`、`guile` / `guile-repl`、`if`、`while`；返回 `command not allowed`，不会发送给 GDB。单独输入同名变量（如 `so`、`ev`、`py`、`doc`）仍按表达式求值，带参数或显式 `/gdb`/`-exec` 时拒绝。`monitor`、`set` 以及 `/gdb load` 等可直接改变目标状态的调试指令仍可用，请只输入可信内容。
- 调试会话期间所有发送给 GDB 的命令（包括 `target remote`、`load`、`set $sp`、`set $pc`、`-break-insert` 以及内部 MI 查询）会以 `[gdb] <命令>` 形式记录在 OUTPUT 面板的 `Debug Console` 通道，与 GDB 控制台输出、程序 stdout 和 REPL 结果一起保留；DEBUG CONSOLE 不重复刷出内部命令日志。断开时产生的 interrupt/detach/quit 命令日志也会在协议层刷给客户端（Croft 停止会话后不再接收该会话的新事件）。`set environment KEY=VALUE` 只显示 `KEY=***`，启动参数显示为 `set args ***`，避免环境变量或参数中的凭据明文进入 OUTPUT。
- DEBUG CONSOLE 位于底部面板的独立 `DEBUG CONSOLE` 标签（与 PROBLEMS / OUTPUT / TERMINAL / PORTS / CAPTURES 并列），启动调试时自动显示该标签但不抢占左侧调试树焦点，也可通过命令面板 `View: Show Debug Console` 或点击标签切换；焦点在左侧 Run and Debug 面板时直接输入调试指令也会自动显示底部控制台。内容区首行是面板顶边线，下一行是横跨宽面板的 REPL 输入框（`❯`），其余高度为自动换行的日志输出区；输出区贴底显示最新输出并占满面板剩余高度，保留最近 200 行；输出超出时右侧显示垂直滚动条，可点击/拖动滚动条或在输出区滚动鼠标滚轮查看更早输出，滚回底部后恢复自动跟随新输出；隐藏底部面板再打开仍保留输出与滚动位置。补全候选弹出时临时占用输出区，可用方向键 / Tab / Enter 选择，或直接点击候选。
- DEBUG CONSOLE 日志支持鼠标拖选（可跨行/软换行，选区高亮）：按 `Ctrl+C`（或 `Cmd+C` / `Ctrl+Insert`）复制选区，右键菜单可 `Copy` 或 `Select All` 全选当前保留日志；开启 Settings 的 `Copy on Selection` 时松开鼠标即自动复制。会话结束后的最后输出保留在底部控制台的空闲状态中并同样支持拖选复制，直到下一次运行启动时清空。
- OUTPUT 面板所有通道（包括 `Debug Console`、`Messages` 以及各语言服务器通道）的日志正文同样支持鼠标拖选高亮与复制：按 `Ctrl+C`（或 `Cmd+C` / `Ctrl+Insert`）复制选区，`Ctrl+A` / `Cmd+A` 全选当前过滤后可见日志，右键菜单提供 `Copy` / `Select All`，开启 `Copy on Selection` 时松手自动复制；复制内容为去掉级别标签前缀的正文，跨行以换行连接、tab 按显示展开，支持宽字符与滚动后的历史输出。切换通道、改变级别过滤或清空通道会清除旧选区；右键工具栏、滚动条列或打开的通道下拉不会弹出日志复制菜单。
- 原有 `.croft/launch.json` 可继续使用；外部 GDB 配置从 [launch.example.json](launch.example.json) 按需新增。

### 内置 cortex-m3 后端的 GDB 控制台

`cortex-m3` 适配器不启动外部 GDB，控制台命令由内置 Rust 调试引擎原生执行，尽量贴近 `arm-none-eabi-gdb` 的用户体验与输出格式。DEBUG CONSOLE 直接输入（无需 `/m3` 前缀）：

- 专用视图：`asm [ADDRESS] [N]` 与 `asm file PATH` 在编辑面板打开只读的 ARM 汇编标签，不再占用居中的消息卡片；标题带只读锁标记、状态栏显示 `Read-only`，编辑与保存操作被拒绝（仍可导航、选择、复制、搜索与 `:vsp`/`:sp` 分屏）。汇编标签启用 ARM 汇编语法高亮，源码反汇编内联 `@ 文件:行号: C 源码` 注释并显示函数标签，按当前 PC 定位停止行；汇编中调试时对应 C 源码标签/分屏也同步显示停止行三角形（同一文档的多个分屏视图同样保留），不切换活动汇编标签；调试停止或切换调用栈帧到另一源文件时自动打开并切换到对应 C 源码标签（该源码已打开时激活原标签并定位），若汇编视图已打开也同步切到该源码对应的只读汇编并定位停止指令（汇编活动时保持汇编焦点以继续指令级单步，源码活动时保持源码焦点；同文件内停止行变化只同步停止行）；跳转/调用指令行尾以 `@ -> 地址 <函数> 目标指令` 标出目的地的函数与代码，左键点击（或 Ctrl+点击）即跳到目标指令：目标不在当前标签时按地址解析；目标有 DWARF 源码位置时打开并切换到对应的 C 源码标签，同时当前汇编分屏同步打开该 C 源码对应的只读汇编并定位目标指令（已在其他分屏打开时切换定位、不重复分屏），没有源码位置时才按地址反汇编并打开目标函数的只读汇编标签；活动标签为汇编视图时 F10/F11/Shift+F11 使用 DAP `instruction` 粒度单步（F10 遇到 `bl` 用临时硬件断点跳过调用）。C/C++ 源文件在 Cortex-M3 会话中右键 `Open Assembly` 可直接以 `:vsp` 一样的效果在右侧分屏打开当前文件的只读源码反汇编（C 源码保留在左侧分屏；该汇编已打开时聚焦并刷新已有分屏）。其余 `regs`、`mem ADDRESS|REG [N]`、`fault`、`verify [ADDRESS]`、`svd [PERIPH.REG] [SAMPLE]` 仍弹出居中的 Cortex-M3 消息卡片；无参数 `help` 显示视图命令与 GDB 摘要，`help TOPIC` 显示命令帮助，`/gdb help` 输出 GDB 命令摘要。
- 表达式与输出：普通表达式（如 `counter`、`counter + 1`、`x`、`i != 0`、`i/2`）仍按 Croft 表达式求值并保留调试控制台显示格式；`p` / `print` / `output` 支持 `/x /d /u /o /t /a /c /s /f /i` 格式，支持 C 风格类型转换 `(type)expr`（C 基础类型、DWARF typedef/struct/union/enum、指针，如 `(unsigned char)0x1234`、`*(int*)0x08000000`）、字符字面量 `'A'`/`'\n'`/`'\x41'`、`0b1010` 二进制、值历史 `$1`/`$2`（仅数值结果参与历史）以及 `$r13`/`$sp`、`$r14`/`$lr`、`$r15`/`$pc` 寄存器别名。
- 查看：`x/[COUNT][FORMAT][UNIT] ADDRESS`（FORMAT：`x d u o t a c s i f`，UNIT：`b h w g`；默认 4 个 4 字节 `x`；`x/4i $pc` 反汇编；`x/[COUNT]s ADDRESS` 读取 COUNT 个以 NUL 结尾的 C 字符串（默认 1 个，地址按每串结尾 NUL 递增）；无格式 `x ADDRESS` 按 GDB 默认显示 4 个 32 位字，`x ADDRESS BYTES` 兼容旧的按字节个数写法）、`info registers [NAME...]`（显示当前选中帧的寄存器）、`info locals`/`info args`（当前帧活跃变量/参数）、`info frame`、`info line [LOCATION]`、`info symbol ADDRESS`、`info address SYMBOL`、`info variables [FILTER]`、`info functions [FILTER]`、`info sources`、`info target`、`info threads`、`info breakpoints`、`info watchpoints`；`bt [N]`/`where`、`frame [N]`/`f [N]`、`up [N]`、`down [N]`、`list [LINE|FILE:LINE|FUNCTION|+|-]`、`disassemble [START[,END]]`/`disas`（`disasm` 保留从当前 PC 输出 12 条的旧格式）。选中的帧影响 `p`、`info registers/frame/line/list` 与 `bt` 的当前帧标记；前端切换选中帧或继续/暂停后自动重置。
- 断点与 watchpoint：`break`/`b`/`hbreak` 支持行号、`file:line`、函数名与 `*ADDRESS`/`*$REG`（自动清除 Thumb 最低位），可带 `if CONDITION`；`clear LOCATION`、`delete`/`d [NUMBER...]`（无参数删除全部）、`condition N [EXPR]`、`ignore N COUNT`。`tbreak` 返回不支持错误（请用 `break` 后 `delete`）。`watch`/`w`、`rwatch`/`rw`、`awatch`/`wa`/`aw` 支持 `-l`/`-location` 前缀，仅接受对齐的 1/2/4 字节 RAM 对象（包括 `memoryRegions` 中标记为可执行的 SRAM）；同一表达式的多个 watchpoint 在 WATCH 中只占一行。控制台创建/删除断点和 watchpoint 会同步编辑器 Gutter、BREAKPOINTS 与 WATCH；编辑器 F9 断点在 `info breakpoints` 中可见，控制台删除也会移除编辑器断点；WATCH 面板 ✕/`Delete`/`Edit Expression`/`Debug: Remove All Watch Expressions` 删除或替换表达式时通过 `croft/deleteBreakpoints` 同步卸载，运行中的删除请求排队到下次停机处理。
- 运行控制：`continue`/`c`、`next`/`n`、`step`/`s`、`nexti`/`ni`、`stepi`/`si`、`finish`/`fin`。控制台发起运行后前端进入 Running 并清空上次暂停提示；`next`/`finish` 使用临时硬件断点（Z1）跳过调用/返回，RSP 服务器不支持时给出提示并按有界单步回退；最外层 `finish` 报 `no caller frame`。
- 写状态：`set $REG = VALUE` 写寄存器（需 `allowRegisterWrite` 与目标写开关）；`set {TYPE}ADDRESS = VALUE`、`set *(TYPE*)ADDRESS = VALUE`、`set var EXPR = VALUE` 写非执行 RAM 中的 1/2/4/8 字节标量并回读校验（需 `allowMemoryWrite` 与目标写开关；寄存器中的局部变量请用 `set $rN` 或 Registers 面板）；`set pagination off` 等常见无害设置直接接受，`set args`/`environment`/`substitute-path` 等返回不支持。
- 识别与限制：任何命令可用 `/gdb <命令>` 或 `-exec <命令>` 显式执行。`p`/`print` 与带参数的 `p/x`、`p &x`、`p *ptr`、`p (int)x`、`x ADDRESS`/`x + 1`、`b *0x08000000`、`clear *0x08000000`、`watch -l x` 等直接生效（`x + 1` 与 GDB 一致按 `x` 命令解释，`+ 1` 是地址表达式；计算变量表达式请写 `p x + 1`）；为保留普通表达式，无参数的 `p`、`p/x`、`x`、`watch`/`rwatch`/`awatch`、`info`、`i`，以及缺地址的 `x/4i`、`i != 0`、`i/2`、`next + 1`、`b *符号` 不自动识别。`run`/`start`/`attach`/`target`/`file`/`load`/`kill`/`quit`/`detach`/`signal`/`jump`/`return`/`call`/`printf`/`display`/`until`/`advance` 在本 attach 会话中返回不支持；`cd`/`pwd` 也不执行（避免修改整个 Croft 进程的工作目录）；`shell`/`!`/`python`/`pi`/`py`/`source`/`so`/`eval`/`ev`/`define`/`document`/`doc`/`commands`/`compile`/`guile`/`if`/`while` 一律拒绝并返回 `command not allowed`。`info args` 与 `info locals` 一样列出当前帧活跃变量（未区分形参名）；`info functions`/`info variables` 过滤按名称子串（忽略首尾 `^$*/`）；`info address` 只识别 ELF 数据符号与函数名；`monitor` 仅支持 `monitor version`（需 `allowMonitor`）；`list` 要求源文件可读且不超过 4 MiB，`x`/`disassemble` 单次最多 256 个输出单元/指令。

## 验证与限制

```bash
cargo test --locked -p croft-gdb-mi
cargo test --locked -p croft-software-lang dap
cargo test --locked -p croft-cortex-m3-debug
cargo build --locked --bin croft
MODES=local python3 crates/croft-gdb-mi/tests/smoke.py target/debug/croft debug-adapter gdb-mi --stdio
python3 docs/gdb_debug_pty_test.py
python3 docs/launch_inputs_pty_test.py
python3 docs/launch_env_directives_pty_test.py
python3 docs/gdb_console_commands_pty_test.py
python3 docs/cortex_m3_debug_pty_test.py
python3 docs/cortex_m3_gdb_console_pty_test.py
python3 docs/debug_console_panel_pty_test.py
python3 docs/output_panel_select_copy_pty_test.py
```

- `croft-gdb-mi` 的 Rust 单测使用模拟 GDB 脚本覆盖参数校验、ELF 校验、CPUID、ARM 的 `-break-insert -h`、`sourceFileMap`、断点条件/命中次数、GDB 控制台命令识别（含 `watch`/`rwatch`/`awatch` 与 `watch -l`/`watch *ptr`、`wa`/`rw`/`aw` 缩写）与危险命令拒绝、`[gdb]` 命令日志及 env/args 脱敏、watchpoint 识别与 `-location` 前缀剥离、`=breakpoint-created` 通知去重、`-break-list` 对账（含 MI 数组解包与缺失/消失条目）、`croft/deleteBreakpoints` 删除及事件入队、断开日志刷新和 `readMemory`/`disassemble` 边界，不需要真实 GDB。
- `croft-cortex-m3-debug` 的 Rust 单测覆盖 GDB 控制台命令识别矩阵（含 `/gdb`/`-exec`、`p &x`、`b *ADDR`、`clear *ADDR`、`list +/-`、`ni`/`si` 与普通表达式/无参数歧义写法）、`x` 与 `print` 格式解析、u32 转换与 `bt`/watch 行格式、C 风格 cast/字符/`0b` 字面量语法、内置类型/寄存器别名与断点种类匹配/事件格式；`crates/croft-cortex-m3-debug/tests/advanced.py` 用回放 fixture 验证 DWARF 求值、视图命令、条件/日志/命中次数与临时 Z1 清理。
- `docs/cortex_m3_debug_pty_test.py` 在真实 PTY 中验证内置 Cortex-M3 调试器主流程、视图卡片、watch、launch.json 断点以及 C 源码右键 `Open Assembly` 以 `:vsp` 效果分屏打开的只读汇编编辑视图（ARM 汇编高亮、源码注释、PC 定位、只读标记与编辑/保存拒绝、F10/F11 指令级单步、`:vsp`/`:sp` 分屏、跳转指令行尾目标函数与代码显示、左键/Ctrl+点击跳转、跳转到另一个 C 源文件函数时打开并切换目标 C 源码且同步打开该源码对应的只读汇编、按地址反汇编打开目标函数标签的回退，汇编调试时对应 C 源码标签/分屏同步显示停止行三角形，以及调试停止跨 C 源文件时自动打开/切换对应源码并同步切换已打开的汇编视图、同文件停止行变化与源码/汇编两种活动焦点状态）；以及配置字符串中的 `$()` 指令在通用求值前拒绝（不执行 `$(shell)`、不打开输入页面，也不连接 Server）。
- `docs/cortex_m3_gdb_console_pty_test.py` 在真实 PTY 中验证内置 Cortex-M3 控制台的 GDB 语法：视图卡片与帮助摘要、表达式/类型转换/值历史/`x` 与 `set` 写、`info` 系列、`list` 定位/翻页/越界与 `disassemble`/`disas`/`disasm`、`bt`/`frame`/`up`/`down`、`si`/`s`/`n`/`ni`/`finish`（含临时断点与最外层报错）、F9 编辑器断点与 `break`/`condition`/`ignore`/`clear`/`delete` 双向同步、`watch`/`rwatch`/`awatch`/`watch -l` 与 WATCH 行 ✕/运行中 `Debug: Remove All Watch Expressions` 删除同步（含暂停即发与运行中排队后在 F6 停机发送 `z` 报文）、逃逸命令拒绝及 OUTPUT 的 Debug Console 通道输出。
- `smoke.py` 的 `MODES=local` 模式使用真实本机 `gcc`/`gdb` 验证 launch、断点、求值、单步、`/gdb` 与直接输入的 GDB 指令、危险命令拒绝、断开日志刷新、内存/反汇编边界；设置 `TEST_REMOTE_INTERRUPT=1` 可额外验证运行中暂停。
- `docs/gdb_debug_pty_test.py` 在真实 PTY 中验证本机启动（含数组与字符串形式的 `args`、`env`/`cwd`、`stopOnEntry`、F9 断点、F5/F10/F11/Shift+F11、求值与易误判表达式、Registers、直接输入 GDB 指令、危险命令拒绝、OUTPUT 命令日志、移除断点、`x86_64-gdb`、Shift+F5；字符串 `args` 按空格拆分后验证调试器收到的 `argc` 与 `argv`）、PID attach、`${command:pickProcess}` 和 ARM GDB 的 pickProcess 拒绝路径。若找到 `arm-none-eabi-gcc` 与 `arm-none-eabi-gdb`（也可用环境变量 `ARM_GCC`/`ARM_GDB` 指定路径），场景 C 会启动真实 `arm-none-eabi-gdb` 连接本地最小 RSP 模拟服务器，验证 ELF 加载段写入目标内存、初始 SP 与入口 PC 写入、OUTPUT 显示 `target remote`/`load`/`set $pc` 命令、`stopAtEntry: true` 停在入口、`stopAtEntry: false` 自动继续并进入 `Running`、`loadOnAttach: false` 只读附加（无内存/寄存器写入）、控制台 `awatch`/`watch -l`/`watch` 同步 WATCH（含 `-location` 前缀剥离）、在 WATCH 面板删除后 `info watch` 为 `No watchpoints.`，以及 detach；缺少 ARM 工具链时该场景打印 SKIP。
- `docs/launch_inputs_pty_test.py` 在真实 PTY 中验证 launch.json 的 `$(getstring ...)` / `$(choice ...)` 输入页面：getstring 与 choice 同页收集、默认值整段选中后输入替换、Tab/Down/Up/BackTab（真实 `\x1b[Z` Shift+Tab 编码）切字段与 Home/End/←/→/Space/数字键选择、Enter 提交后参数按空格传给程序、`timeout`（含 getstring 的 `default` 与 choice 未写 `default` 时取第一项）自动提交继续启动、编辑字段取消该字段 timeout、部分字段无 timeout 时超时默认完成后仍等待手动提交、输入页面与 Settings 编辑器叠加时真实按键与 bracketed paste 都进入输入页面（Esc 只关闭输入页面且设置搜索未被污染），以及 Esc 取消不启动调试。
- `docs/launch_env_directives_pty_test.py` 在真实 PTY 中验证 launch.json 的 `env` 变量引用与 `$(readfile)`/`$(shell)` 指令：`env` 键作为 `${...}` 用于 `args`、`env` 值互相引用、launch env 优先于 shell 环境变量、`${HOME}` 回退 shell 环境、`env` 中的 `$(getstring)` 进入统一输入页面并回填、readfile 成功去尾换行与缺失 default、shell stdout/非零退出与超时 default、shell 命令中 `${#x}`/`${p#*:}`/`${UNSET:-dflt}` 原样交给 shell 与配置 `env` 键由 Croft 展开、同一 shell 指令原文在 env 自引用与其他上下文展开成不同命令时分别求值、无限输出触发 1 MiB 上限并采用 default，以及只有自动指令时不打开输入页面直接启动。
- `docs/gdb_console_commands_pty_test.py` 在真实 PTY 中验证 DEBUG CONSOLE 直接输入 GDB 指令：`list`、`next`/`n`/`step`/`s`/`finish`/`continue`/`c`、`break`/`delete` 同步 BREAKPOINTS；`watch`/`rwatch`/`awatch`（含 `wa`/`rw`/`aw` 缩写、`watch -l` 前缀剥离、同一表达式多个编号）同步 WATCH，以及 `delete`/无参数 `delete`、WATCH 面板 ✕、右键 Edit Expression、键盘 Delete 与 `Debug: Remove All Watch Expressions` 删除/编辑/清空后同步删 GDB watchpoint（`info watch` 不再残留）。
- `docs/debug_console_panel_pty_test.py` 在真实 PTY 中验证底部宽面板 DEBUG CONSOLE：启动调试自动显示标签且左侧 Run and Debug 面板不再绘制控制台、输出区占满剩余高度并贴底跟随、命令面板 `View: Show Debug Console` 和标签切换、点击输入行输入调试命令、滚轮与滚动条查看更早输出、隐藏后重显保留输出与滚动位置；鼠标拖选高亮与 Ctrl+C 复制、选区右键 `Copy` / 无选区右键 `Select All`、跨行与软换行复制、空闲保留控制台的拖选复制，以及 `Copy on Selection` 松手自动复制与单击不复制。
- `docs/output_panel_select_copy_pty_test.py` 在真实 PTY 中验证 OUTPUT 面板的日志选择与右键复制：`Messages` 通道拖选高亮与 Ctrl+C（不含级别标签）、选区右键 `Copy` / 无选区右键 `Select All`、全选复制多行；GDB 调试产生 `Debug Console` 通道输出后经工具栏下拉切换通道并清除旧选区，滚轮滚动到历史输出后拖选复制、跨行复制、全选复制含寄存器与程序输出；`Copy on Selection` 松手自动复制与单击不复制；工具栏与滚动条列右键不弹日志菜单。
- `smoke.py` 的 `arm` 与 `x86` 模式还需要 `arm-none-eabi-gcc`、`arm-none-eabi-gdb`、`qemu-system-arm` 与 `qemu-x86_64`；`target` 远端 attach 还需要对应的 gdbserver/QEMU 环境。仓库不包含这些工具链或可执行文件。`crates/croft-cortex-m3-debug/tests/build_fixtures.py` 可在安装 Zig 0.13.0 后重建可选的 Cortex-M3 回放 fixture。
- 没有 ARM 硬件的环境可通过本地最小 RSP 模拟服务器（`docs/gdb_debug_pty_test.py` 场景 C）用真实 `arm-none-eabi-gdb` 验证 ELF 加载、初始 SP/入口 PC 设置与停机行为；真实 ARM 硬件/J-Link GDB Server、远端 x86-64 gdbserver、Windows 或完整交互界面仍需在具备相应工具的主机上验证。
