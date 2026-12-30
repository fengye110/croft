# Croft Cortex-M3 原生调试器详细设计

**目标目录**　`crates/croft-cortex-m3-debug/`　·　**建议入库路径**　`crates/croft-cortex-m3-debug/DESIGN.md`
**版本**　1.0　·　**日期**　2026-12-27　·　**状态**　工程设计稿，供开发、代码评审和板级联调使用

> 在运行 Croft 的主机上打开带符号的 C 固件 ELF，输入已运行的 GDB Server 地址，即可查看 Cortex-M3 停机现场，在源码和 Thumb 反汇编之间定位，设置断点并控制执行。调试后端全部用 Rust 编写，随同一个 `croft` 可执行文件交付。板侧调试链路和 GDB Server 由现有环境提供。
>
> 本文区分三个层次。第 2 节记录核对过的上游行为。其余章节定义拟实现的接口和验收标准。文中的地址、报文回放、故障现场和性能预算均为设计样例，尚无实板或编译验证结论。

## 阅读导航

| 读者要解决的问题 | 章节 |
|---|---|
| 是否覆盖当前板卡，如何连接，哪些动作会影响运行现场 | [1 范围](#scope) · [3 配置](#config) · [8 内存](#memory) |
| 在 Croft 哪些位置修改，如何复用现有界面 | [2 上游接入](#croft) · [4 模块](#crate) · [5 DAP](#dap) |
| 自研 GDB Server 至少要实现什么 | [6 RSP](#rsp) · [7 目标和寄存器](#register) · [附录 A](#server) |
| 如何完成源码、反汇编、断点和单步联动 | [9 ELF](#elf) · [10 DWARF](#lines) · [11 Thumb](#thumb) · [12 断点](#bp) · [13 单步](#step) |
| 如何可信地恢复变量、函数现场和异常栈 | [14 变量](#variables) · [15 回溯](#unwind) · [16 Fault](#fault) |
| 如何划分迭代、验证行为、定位问题 | [17 界面](#ui) · [18 可靠性](#reliability) · [19 测试](#tests) · [20 交付](#plan) · [附录 B](#refs) |

<a id="scope"></a>
## 1　产品边界和核心决策

### 1.1 支持矩阵

| 维度 | 本设计约定 | 超出范围时的行为 |
|---|---|---|
| CPU | 仅 Arm Cortex-M3，ARMv7-M，单核，Little Endian | M0/M0+/M4/M7/M23/M33、A/R 系列均拒绝，即使部分指令兼容 |
| 执行环境 | 裸机 C，Thread/Handler 两种模式，MSP/PSP，基本异常帧 | 无 FPU 扩展帧、TrustZone、多核、OS 进程、RTOS 任务感知 |
| 指令 | Thumb、Thumb-2，16/32 位混合，半字对齐 | 不切换 A32，不解析 A64，遇到不支持的编码明确标注 |
| 镜像 | 已链接 ELF32，EM_ARM，ET_EXEC，运行地址固定 | 拒绝 ET_REL、动态重定位、ELF64、大端。符号缺失允许汇编级降级 |
| 调试信息 | 以 GCC/Clang 的 C 固件为样本。DWARF 4 先验收，2/3/5 分能力补齐 | 仅能解析头部不算支持该版本，按行表、类型、位置、CFI 分别验收 |
| 连接 | TCP 上的 GDB Remote Serial Protocol，all-stop，单个可调试执行上下文 | 不实现 non-stop、多进程、文件 I/O 代理、远端 shell、自动启动 Server |
| 依赖 | Rust crate 内建 RSP 客户端、ELF/DWARF 和指令解码 | 运行时不调用 GDB、LLDB、objdump、readelf、Python 或其他外部调试工具 |
| 宿主 | 跟随目标 Croft 分支的宿主平台。首轮在 Linux 或 WSL2 联调 | 不承诺移植 Croft 到原生 Windows。目标 CPU 限定与宿主 CPU 无关 |

**单文件分发**指新增调试功能不额外交付工具。Croft 用自身可执行文件启动一个隐藏子命令，经标准输入输出使用 DAP。该设计包含两个进程。它不要求整个 Croft、系统 C 库和所有现有依赖都静态链接。

### 1.2 首次可用的端到端路径

1. 用户在已有环境启动 GDB Server，并确保它对应正确的调试端口和 CPU。用户在 Croft 选择 `Cortex-M3 Firmware`。
2. 本地解析 ELF、检查目标属性、构建基础索引。失败时还没有建立目标 TCP 连接。
3. 连接 Server，协商协议，确认已停机，解析寄存器布局。读取 CPUID 判断型号，核对字节序证据。
4. 取得 PC、xPSR 和寄存器快照，解析源码和反汇编。向前端报告初始停止。没有用户继续命令时保持该状态。
5. 对用户已设的源码断点返回具体绑定结果。继续后停在断点，执行一条指令，刷新 PC、寄存器和源码。
6. 从当前停机状态清除本会话拥有的断点，按协议尝试脱离。显示清理是否完成、最后已知状态和可能残留的断点。

这条路径是 P0 验收线。局部变量、跨异常回溯和完整源码单步属于 P1，不能以伪造的函数栈或变量值填补 P0 空缺。

### 1.3 必须始终成立的约束

- **所有目标操作只有一个所有者。** 任何时刻最多一个等待最终响应的 RSP 请求。控制台、变量树、反汇编和寄存器窗口不得分别持有 TCP 写端。
- **默认加载停在入口，可显式保护现场。** `loadOnAttach`、`allowMemoryWrite`、`stopAtEntry` 默认均为 true：attach 阶段把 ELF 的加载段写入 `memoryRegions` 中标记为 ram 的区间、把 PC/SP 设到 ELF 入口/向量表初始值，随后保持停机，不发送继续或单步。显式配置 `loadOnAttach: false` 时不加载、不写目标内存，也不发送 reset、continue、清除 Fault、执行自定义命令或修改固件；本机可通过环境变量 `CROFT_M3_ALLOW_WRITES=0` 全局禁用目标 RAM 写入（此时需同时显式关闭 `loadOnAttach`）。显式配置 `stopAtEntry: false` 时，加载完成后在客户端 `configurationDone` 后从入口继续运行。配置期允许安装用户已有且获准的硬件断点。Server 自身可能在连接时暂停 CPU，在脱离时恢复运行，客户端不能对板卡无扰动作保证。
- **运行状态与停机数据分离。** 每次运行、重连、成功修改目标或修改结果不明时，旧快照立即失效。没有收到新停止依据时不能复用缓存显示“当前 PC”。
- **地址有语义。** 函数 Thumb 标记、取指地址、数据地址、返回地址和 EXC_RETURN 分开处理。禁止全局对任意地址执行 `addr & !1`。
- **结论附带依据。** 目标读失败、缺少调试信息、优化消除、权限拒绝、无法识别的帧分别表示。不可用寄存器或内存不能填零。
- **写操作不盲重试。** 协议明确 NAK 与超时丢响应分开处理。清理、重连、错误恢复均不得偷偷重放修改命令。

<a id="croft"></a>
## 2　上游基线与 Croft 源码接入

### 2.1 已核对的入口

核对对象为 [vitali87/croft](https://github.com/vitali87/croft) 默认分支所读快照。根包 `croft-software` 声明版本 `0.2.314`，Rust edition 2024，可执行程序名 `croft`。以下 `DAP/` 代表 `crates/croft-software-lang/src/dap/`。表中短哈希是所读文件的 Git blob 前缀，仅供识别文件内容，不能用作整个仓库的提交号。

| 文件 | 已观察到的行为 | 拟修改内容 |
|---|---|---|
| `Cargo.toml` · `074e4f8c` | 工作区有多个子包，根包组装应用 | 增加 workspace member，根包增加可选依赖和 feature，核对发布脚本 |
| `src/main.rs` · `0352ffe3` | 进入 CLI 解析和执行分派 | 为自带 DAP 子命令提供早期分支，避免 TUI、终端控制码和欢迎信息进入 stdout |
| `DAP/configs.rs` · `5fb797fd` | 读取 `.croft/launch.json` 与 `.vscode/launch.json`，支持 JSONC | 保留两套入口。为 M3 增加结构化参数验证和配置模板 |
| `DAP/configs/resolve.rs` · `66f782e2` | `adapter_for_type` 识别已有类型，`resolve` 处理替换及部分公共字段 | 映射 `cortex-m3`，调整错误提示，在公共处理可能产生副作用之前检查禁用字段 |
| `DAP/session/start_requests.rs` · `e52cf278` | 定义 `AdapterKind`。`initialize_request` 中现有 adapterID 固定为 `debugpy` | 新增 `CortexM3`，增加可指定 ID 的请求构造器，旧调用保持行为 |
| `DAP/registry.rs` · `a0260cb6` | manifest 按文件扩展名选择默认调试器 | M3 只由显式配置选择，绝不覆盖普通 C/C++ 的 LLDB 映射 |
| `src/app/debugger/launch.rs` · `8a41f373` | 按 `AdapterKind` 选择启动方法并安装会话 | 新增独立分支，跳过进程选择器、LLDB 检测和宿主可执行文件检查 |
| `DAP/session/launch.rs` · `58ed736c` | `DapSession::launch_with` 拉起 stdio 子进程，连续写入 initialize 与启动请求 | 复用 stdio 启动通道，显式生成 attach。禁止把 RSP 地址交给 `attach_tcp` |
| `DAP/session/messages.rs` · `ceac4d11` | 收到 initialized 后发送断点、异常过滤、configurationDone，再把界面切成 Running | 增加 M3 的配置等待状态，等待真实 stopped。停机时复用栈、线程和异常请求 |
| `DAP/session/breakpoints.rs` · `c061c9f8` | 处理源码、函数、数据断点与 Run to Cursor | 保留绑定失败的原因、地址、实际行和 ID，支持后续变更事件 |
| `DAP/transport.rs` · `df4cecd6` | stdio 分帧，后台线程，原有正常断开宽限时间 2 秒 | 让 M3 等清理回执再销毁会话，超时走明确的残留告警流程 |

版本差异处理建议先在实际分支运行以下检查，再按符号定位调用点。此处不假定用户本地分支与上游一致。

```bash
git rev-parse HEAD
git grep -n -E 'enum AdapterKind|AdapterKind::|adapter_for_type' -- src crates
git grep -n -E 'launch_with\(|initialize_request\(|DISCONNECT_GRACE' -- src crates
git grep -n -E 'setBreakpoints|configurationDone|readMemory|disassemble' -- src crates
```

### 2.2 两条协议链路

```mermaid
flowchart TD
    A["Croft 调试界面"] --> B["现有 DapSession"]
    B <-->|"DAP / stdio"| C["同一个 croft 的隐藏子命令"]
    C --> D["M3 Session 与运行控制"]
    D --> E["ELF、DWARF 和 Thumb 解码"]
    D --> F["受策略约束的寄存器与内存访问"]
    F --> G["单一 RSP 客户端"]
    D --> G
    G <-->|"RSP / TCP"| H["已运行的 GDB Server"]
    H --> I["单核 Cortex-M3"]
```

`DapSession::attach_tcp` 所期待的是 DAP 对端。将它直接指向 3333 端口会把 JSON 发给 RSP 解析器。新方案只让子进程知道 RSP 地址。源码路径、ELF 路径和 `127.0.0.1` 都相对于实际运行调试子进程的那台主机解释。在 SSH 到开发机运行 Croft 时，回环地址指开发机。

### 2.3 启动、构建与分发

- 拟新增隐藏命令 `croft debug-adapter cortex-m3 --stdio`。父进程使用 `std::env::current_exe()` 的绝对路径和分离的参数数组，禁止经 shell 拼接。现有启动接口接收字符串，非 UTF-8 路径应改用 `OsStr` 或明确报错，不做有损替换。
- 子进程进入 `croft_cortex_m3_debug::serve_stdio()`，stdout 只能写 DAP 帧。诊断限流到 stderr 或 DAP output，父进程持续排空 stderr。禁止重复进入编辑器或再次启动子进程。
- `croft-software-lang` 只持有调试器类型、配置映射、协议数据。新 crate 不反向依赖根应用、TUI 或语言包。根包负责拼装，避免循环依赖。
- 建议先用 `cortex-m3-debug` feature 控制编译，开发阶段显式打开。正式交付的 Croft 构建预设启用它。关闭时遇到对应配置给出“此构建未启用 Cortex-M3 调试”的错误，禁止回退到 LLDB。
- 若根包继续发布到 crates.io，路径依赖需配套版本和发布顺序。先核对 crate 名可用性、许可证及发布权限。下列增量仅说明本地工作区接法，合并时追加到原有表。

```toml
# 根 Cargo.toml 中现有 workspace.members 追加 "crates/croft-cortex-m3-debug"
[features]
cortex-m3-debug = ["dep:croft-cortex-m3-debug"]

[dependencies]
croft-cortex-m3-debug = { path = "crates/croft-cortex-m3-debug", optional = true }
```

<a id="config"></a>
## 3　用户配置与操作约定

### 3.1 最小配置

以下为拟新增的 `.croft/launch.json`，当前未修改的上游版本无法直接识别。默认假设 Server 能提供寄存器描述和足够的目标访问能力。

```json
{
  "version": "0.2.0",
  "configurations": [
    {
      "name": "Cortex-M3 Firmware",
      "type": "cortex-m3",
      "request": "attach",
      "program": "${workspaceFolder}/build/fw.elf",
      "target": "127.0.0.1:3333"
    }
  ]
}
```

### 3.2 带地址区间的开发板示例

示例假设 Flash 为 512 KiB，SRAM 为 128 KiB。自研 SoC 必须根据链接脚本和实际总线窗口替换。ELF 里的段只能说明镜像如何布局，无法证明一个地址可以安全地读取。

```json
{
  "version": "0.2.0",
  "configurations": [
    {
      "name": "M3 Board / PCIe firmware",
      "type": "cortex-m3",
      "request": "attach",
      "program": "${workspaceFolder}/build/fw.elf",
      "target": "192.168.2.100:3333",
      "sourceFileMap": {
        "/ci/build/firmware": "${workspaceFolder}"
      },
      "connectTimeoutMs": 5000,
      "requestTimeoutMs": 2000,
      "pauseTimeoutMs": 3000,
      "breakpointMode": "hardware",
      "allowSoftwareBreakpoints": false,
      "loadOnAttach": false,
      "stopAtEntry": true,
      "allowMemoryWrite": false,
      "allowRegisterWrite": false,
      "allowMonitor": false,
      "faultRead": "onDemand",
      "detachMode": "protocol",
      "memoryRegions": [
        { "name": "code", "start": "0x0800_0000", "length": "512KB", "kind": "flash", "executable": true },
        { "name": "sram", "start": "0x2000_0000", "length": "128KB", "kind": "ram", "executable": false },
        { "name": "pcie", "start": "0x4008_0000", "length": "4KB", "kind": "mmio", "executable": false }
      ]
    }
  ]
}
```

### 3.3 字段契约

| 字段 | 默认值或取值 | 处理规则 |
|---|---|---|
| `type / request` | `cortex-m3 / attach` | 精确匹配。拒绝 launch、processId、远端 DAP 端口字段 |
| `program` | 必填 | 本机普通文件。先变量替换，再相对工作区解析，打开后固定同一份字节快照 |
| `target` | 必填 | host:port 或 [IPv6]:port，端口 1–65535。禁止嵌入命令、URL 和凭据 |
| `sourceFileMap` | 空映射 | 按目录分量最长前缀匹配，来自构建主机的路径转为当前工作区路径 |
| `connectTimeoutMs / requestTimeoutMs / pauseTimeoutMs` | 5000 / 2000 / 3000 | 范围 100–60000 毫秒，分别用于连接、普通事务、发中断后等停止。continue 不设普通事务截止时间 |
| `breakpointMode` | `hardware` | 可选 `softwareRam`，后者要求软件断点许可和明确的可执行 RAM |
| `allowSoftwareBreakpoints` | false | 单独允许 Server 在 RAM 改写指令，不允许 Flash 软件断点 |
| `allowMemoryWrite / allowRegisterWrite` | true / false | 分别控制显式普通 RAM 写和普通通用寄存器写，不扩展到系统寄存器和 MMIO；`CROFT_M3_ALLOW_WRITES=0` 时全局禁用目标写并将 `allowMemoryWrite` 视为 false |
| `loadOnAttach` | true | attach 时把 `program` 的 ELF 加载段写入 `memoryRegions` 中标记为 ram 的区间，并把 PC/SP 设到入口/初始栈后保持停机；需要 `allowMemoryWrite` 不为 false 且 `CROFT_M3_ALLOW_WRITES` 不为 `0`；任一加载段不在 ram 区间时在写入前报错；显式 `false` 可关闭加载以只读连接 |
| `stopAtEntry` | true | 仅 `loadOnAttach` 生效：`true` 时加载完成后停在 ELF 入口（`stopped` 原因 `entry`）；`false` 时在客户端 `configurationDone` 后从入口继续运行（发送 continue 并回报 `continued`） |
| `allowMonitor` | false | 仅开放人为执行的命令入口。项目配置不能自动执行任何命令 |
| `faultRead` | `onDemand` | 可选 `onFault`，仅在已知 Fault 上下文、访问宽度可靠时读取固定 SCB 白名单 |
| `detachMode` | `protocol` | 停机清理后发 D。`closeOnly` 仅关闭已清理的连接。两种模式的 CPU 行为都由 Server 决定 |
| `memoryRegions` | `[0, 0x28100000)` | [start, start+length) 区间；start/length 支持十进制、`0x`/`0X` 十六进制、数字中 `_` 分隔（解析时直接去除，如 `0x2000_0000`、`1_024`）及大小写不敏感的 `k/K/KB/M/MB/G/GB/B` 二进制单位（1K=1024）。未指定时为 0 到 `0x28000000 + 1MB` 的 ram/executable 区间（TCP 与 J-Link USB 后端共用）。类型 flash、ram、mmio、deny。范围不允许重叠 |
| `registerProfile` | 空 | Server 缺 XML 时可显式选择已验证的内建布局名，不允许按包长猜测 |
| `maxFrames / maxStepInstructions` | 64 / 4096 | 上限 256 / 65536，配合时间、读取和递归预算 |

配置解析拒绝重复字段、零长度、地址溢出、未知策略名、冲突的写权限和不能识别的 M3 字段。对 `initCommands`、`postAttachCommands`、`resetOnAttach`、`preLaunchTask`、`postDebugTask`、`envFile` 等会触发外部动作的字段在 M3 分支提前拒绝。避免它们在进入子进程前被通用逻辑执行。`loadOnAttach` 与 `allowMemoryWrite` 默认为 true，`stopAtEntry` 默认为 true；`CROFT_M3_ALLOW_WRITES=0` 可全局禁用目标写入，此时需同时显式关闭 `loadOnAttach`。显式 `allowMemoryWrite: false` 与默认 `loadOnAttach: true` 冲突，只读连接必须同时显式设置 `"loadOnAttach": false`。默认停在 ELF 入口；显式 `stopAtEntry: false` 时在 `configurationDone` 后发送继续运行。只传递规范化的允许字段，不继承任意环境设置。

**参数传递落点**　现有 `configs::resolve` 有读取 envFile 的逻辑，`src/app/debugger/launch.rs` 会在按 AdapterKind 分派前登记 postDebugTask 并可能启动 preLaunchTask。M3 必须在此之前按原始配置预检查。路径替换后重新校验，并从 `ResolvedConfig.program` 和筛选后的 `extra` 组装专用 attach arguments。不能把通用 `base_arguments` 自动注入的 stopOnEntry 当作 M3 用户输入。拒绝未知字段的检查应作用于专用配置对象，不应误拒 DAP 信封中的 seq、command 等通用字段。

**信任边界**　工作区配置表达需求。默认值（`loadOnAttach`、`allowMemoryWrite`、`stopAtEntry` 均为 true）属于本机工具策略；本机用户可通过 `CROFT_M3_ALLOW_WRITES=0` 全局禁用目标写入。monitor、软件断点、寄存器写仍需工作区配置显式开启并受写入总开关约束；仓库内容不能绕过本机写入总开关或越过 `memoryRegions` 访问系统寄存器与 MMIO。首次连接陌生项目时展示目标地址和 ELF 路径。RSP 建议仅监听受控网络，跨主机可使用用户已经建立的安全隧道。

<a id="crate"></a>
## 4　crate 结构、依赖与内部契约

### 4.1 目录和职责

下列路径均相对于 `crates/croft-cortex-m3-debug/`。按功能拆分，避免为不会支持的 CPU 引入架构工厂或动态插件。

| 路径 | 责任与关键类型 | 依赖约束 |
|---|---|---|
| `src/lib.rs`、`config.rs`、`error.rs` | 导出 `serve_stdio`、配置校验、稳定错误码 | 不初始化终端，不依赖 Croft App |
| `src/dap/{mod,codec,requests,events,handles}.rs` | DAP 分帧、请求路由、能力、引用表和事件顺序 | 只投递 Session 命令 |
| `src/session/{mod,state,driver,snapshot}.rs` | 状态转移、请求优先级、超时、快照和清理 | 唯一拥有可变目标状态 |
| `src/rsp/{mod,codec,client,features,stop,xml}.rs` | 字节流、协商、事务和 XML 描述 | 不解析 C、DWARF 或 UI |
| `src/m3/{mod,registers,cpuid,exception,fault}.rs` | Cortex-M3 寄存器、SCB、基本异常帧 | 只访问受限 TargetView |
| `src/memory/{mod,map,policy,cache}.rs` | 地址权限、分段、缓存、读写验证 | 每一次远端访问均有用途 |
| `src/image/{mod,elf,symbols,verify}.rs` | ELF、段、符号、镜像一致性 | 不直接连接 Server |
| `src/dwarf/{mod,lines,units,types,locations,eval,cfi}.rs` | CU 索引、类型、变量位置、表达式、CFI | 通过快照请求缺失数据 |
| `src/thumb/{mod,decode,boundaries}.rs` | 指令宽度、反汇编、代码边界、控制流分类 | 只接收显式字节与地址 |
| `src/run/{mod,breakpoints,stepping,watchpoints}.rs` | 逻辑断点、物理资源、运行计划 | 每个计划维护自己的资源清单 |
| `src/unwind.rs`、`src/variables.rs`、`src/expr.rs` | 栈恢复、变量树、受限 C 表达式 | 受读取、递归和时间预算约束 |
| `tests/{mock_rsp,dap_flow,fixtures,board}/` | 协议脚本、全流程、固件样本和实板测试 | 默认测试不连实际硬件 |

### 4.2 Rust 依赖选型

| 候选 | 采用方式 | 风险与决策 |
|---|---|---|
| `object` | 首选 ELF 低层读取接口配合通用符号接口 | 保留 p_paddr、e_flags、Arm 属性等细节，禁用无关格式和写模块 |
| `gimli` | 核心 DWARF、表达式和 CFI reader | 由调试器提供寄存器、CFA、内存、重定位上下文。它不会替应用决定读取权限 |
| `addr2line` | 可选，用于地址到行、内联帧交叉检查 | 首版可只用 gimli，避免两套索引及不兼容的 gimli 类型。反向行号索引仍需自行实现 |
| `yaxpeax-arm`、`yaxpeax-arch` | 按 Thumb 模式解码，封装在 `thumb/decode.rs` | 上游解码器可能接受超出 M3 的扩展编码。长度和控制流判定另外验证，不能依赖架构开关过滤全部非法指令 |
| `serde`、`serde_json`、`base64` | DAP、配置与字节负载 | 优先复用 workspace 依赖。正文长度按 UTF-8 字节计 |
| `quick-xml` 或等价 Rust XML reader | 受限解析 target.xml 和 SVD | 禁止外部实体、网络和宿主文件解析，按 annex 显式加载 include |
| 标准库网络、线程、通道 | 首版使用阻塞读线程和单个会话驱动 | 不需要在子进程嵌套整个编辑器运行时 |
| 本地 `rsp` 模块 | 只实现本设计列出的客户端子集 | `gdbstub` 主要面向服务端。候选协议库先跑相同回放测试再决定替换 |

锁版本时检查现有 Cargo.lock、最低 Rust 版本、许可证、特性传递和重复依赖。新增依赖需用 `cargo tree -p croft-cortex-m3-debug -e features` 检查。压缩调试节如需 zlib，选择 Rust 实现并限制解压大小。没有启用对应实现就返回具体节名和格式，避免无提示丢符号。

### 4.3 核心类型草案

下列签名定义模块边界，省略具体错误类型、构造器和 trait 实现。地址使用检查过的 32 位值，范围计算用更宽的整数。

```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Addr(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SnapshotId {
    pub connection: u64,
    pub stop: u64,
    pub revision: u32,
}

pub enum ReadPurpose {
    Code, Stack, Variable, UserRam, CpuIdentity, FaultStatus, ExplicitMmio,
}

pub enum ValueState<T> {
    Known(T),
    Unavailable(UnavailableReason),
    Partial { value: T, valid_bits: Vec<u8> },
}

pub trait TargetView {
    fn snapshot(&self) -> SnapshotId;
    fn register(&mut self, reg: M3Reg) -> Result<ValueState<u32>, DebugError>;
    fn read_exact(&mut self, at: Addr, len: usize, why: ReadPurpose)
        -> Result<Vec<u8>, DebugError>;
}

pub enum Command {
    Attach(AttachConfig),
    ReplaceBreakpoints(SourceKey, Vec<RequestedBreakpoint>),
    Read(SnapshotId, InspectRequest),
    Edit(SnapshotId, EditRequest),
    Resume(SnapshotId, RunPlan),
    Pause,
    Disconnect(DetachPolicy),
}
```

`TargetView` 只供停机检查使用。实际运行控制由 Session driver 实现。解析器需要等待远端数据时，以 `NeedMemory / NeedRegister` 等可恢复步骤将控制权还给驱动，或从预取快照中同步读取。禁止工作线程持锁等待自身才能处理的回调。

### 4.4 所有权、并发与快照

1. DAP 读线程验证帧并将请求投入有界队列。DAP 写线程独占 stdout，序号在输出时统一分配。日志拥塞先合并 output，不能丢停止和请求响应。
2. RSP 读线程只做增量解析，向 driver 投递 ACK、有效帧、坏帧、EOF。driver 是 TCP 唯一写者，必须优先处理协议确认和 pause。断开时先 shutdown 唤醒读线程，再回收。
3. ELF 文件按会话冻结为 `Arc<[u8]>`。解析时借用局部 reader，持久结构保存偏移或共享切片，避免把借用同一结构体内字段的 reader 直接存回自身。耗时索引后台构建，完成消息携带镜像 ID。
4. 每次重连递增 connection，每次执行后真实停机递增 stop，停机内写操作递增 revision。DAP frameId、variablesReference、内存缓存和求值任务均绑定完整三元组。拒绝过期请求，不能将句柄重新指向新帧。
5. 内部单步也产生新的目标状态。对 UI 仅报告最终停机，内部快照不能跨步复用。优先级按断开与暂停、协议控制、运行操作、可见检查、后台预取排列。长任务必须可取消且定期让出执行权。

<a id="dap"></a>
## 5　DAP 会话、事件和前端能力

### 5.1 状态机

| 状态 | 允许操作 | 成功转移 | 失败或取消 |
|---|---|---|---|
| New / Initialized | initialize 一次，随后 attach | Preparing | 重复初始化报错，不能重复建连 |
| Preparing | ELF 校验、TCP、协商、初始停机检测 | Configuring | attach 失败，取消索引并清理已建立的连接 |
| Configuring | 替换断点、异常过滤、configurationDone | Halted | 单个断点失败不取消全局配置，链路失败进入 Lost |
| Halted | 读写、断点、运行计划、disconnect | Resuming 或 Closing | 可预期操作失败留在 Halted |
| Resuming | 发出运行请求，接收 ACK 或快速停止 | Running 或 Halted | 发送状态不明进入 Unknown |
| Running | 异步等待，pause、disconnect、排队更新断点 | InterruptPending 或 Halted | EOF 进入 Lost，不以时间推测 CPU 已停 |
| InterruptPending | 接受自然停止或中断回应 | Halted | 超时进入 Unknown，不继续发普通命令 |
| Unknown / Lost | 仅本地诊断、关闭、显式重建 | Closing | 列出未确认的修改及潜在残留 |
| Closing / Closed | 清理本会话资源，完成一次关闭 | Closed | 有界终止并告警，不伪造清理成功 |

```mermaid
sequenceDiagram
    participant UI as Croft DAP
    participant AD as 内置适配器
    participant GS as GDB Server
    UI->>AD: initialize
    UI->>AD: attach
    AD-->>UI: initialize 成功与能力
    AD->>AD: 校验本地 ELF
    AD->>GS: qSupported、描述与停止查询
    GS-->>AD: 能力、XML、停止信息
    AD->>GS: CPUID 与核心寄存器
    GS-->>AD: 已停机的 Cortex-M3 现场
    AD-->>UI: initialized 事件
    UI->>AD: setBreakpoints、setExceptionBreakpoints
    AD->>GS: 安装获准的断点
    GS-->>AD: 逐项确认
    AD-->>UI: 各配置请求的响应
    UI->>AD: configurationDone
    AD-->>UI: configurationDone 成功
    AD-->>UI: attach 成功
    AD-->>UI: stopped 和 threadId 1
    UI->>AD: stackTrace、threads、scopes
```

Croft 的现有发送方式要求子进程能缓存提前到达的 attach。先响应 initialize，完成最低目标校验后发 initialized，再接受配置，不能等 attach 成功响应才发 initialized。对仅依次发送请求的标准客户端同样有效。初始校验失败直接回 attach 失败，不能让界面无限等待 initialized。配置超时使用独立计时器，断开时完成或取消所有未决请求。

### 5.2 请求映射与能力声明

| DAP 请求 | 后端动作及返回约束 | 阶段 |
|---|---|---|
| `initialize / attach / configurationDone` | 声明实现能力，验证配置、连接、发初始停止 | P0 |
| `threads` | 固定返回一个 DAP 线程，ID 1，名称 Cortex-M3。RSP 的 thread-id 独立保存 | P0 |
| `stackTrace / scopes / variables` | P0 至少一个真实 PC 顶帧与 Registers。P1 增加回溯、局部变量、参数和静态变量 | P0/P1 |
| `setBreakpoints` | 按 source 完整替换，按输入顺序返回一项对应一项，未绑定附 message | P0 |
| `setExceptionBreakpoints` | 接受空 filters。没有实现异常捕获控制时拒绝非空选项，不承诺开启 vector catch | P0 |
| `continue / pause` | 运行、裸中断。单核返回 allThreadsContinued 或 allThreadsStopped | P0 |
| `stepIn`，granularity=instruction | 单条机器指令。其他粒度未完成时显式报能力不足 | P0 |
| `readMemory / disassemble` | 返回 Base64 字节或定长指令列表，关联源码和地址 | P0 |
| `setInstructionBreakpoints` | 使用规范化代码地址和独立的断点所有者，支持清空 | P0 |
| `writeMemory / setVariable` | 按写策略开放，setVariable 首先只作用于 Registers 中允许写的项 | P0 可选 |
| `next / stepIn / stepOut` | 按语句和帧深度执行，支持取消，真实断点优先 | P1 |
| `dataBreakpointInfo / setDataBreakpoints` | 只给固定可寻址对象分配 dataId，含地址、长度和生命周期 | P1 |
| `evaluate / setFunctionBreakpoints` | 受限 C 表达式及符号查找，明确标注重名冲突 | P1 |
| `exceptionInfo` | 当前异常分类、状态位、恢复现场、证据限制 | P1 |
| `disconnect` | 清理后脱离，拒绝 terminateDebuggee=true。未实现 restart、terminate、反向执行 | P0 |

- `supportsConfigurationDoneRequest` 必须为真。`supportsReadMemoryRequest`、`supportsDisassembleRequest`、`supportsInstructionBreakpoints`、`supportsSteppingGranularity` 等只在实现对应功能和语义后开启。P0 仅有指令单步时由 M3 专用菜单发送请求，隐藏未完成的源码单步动作。
- initialize 时还未取得目标能力。区分“适配器实现此请求”和“当前目标已具备资源”。目标受限时返回具体原因，支持动态 capabilities 事件后再刷新菜单。不得把自定义 monitor 声明成标准 DAP 请求。
- 帧头为 `Content-Length: N\r\n\r\n`，N 为 JSON UTF-8 字节数。每个请求恰好一个 response，`request_seq` 对应原请求，事件使用独立递增 seq。路径用本地绝对路径，Croft 基线的行列均从 1 开始。
- `variablesReference=0` 表示叶节点，正引用避免超出 31 位范围。分页考虑 start/count 和 named/indexed 过滤。`memoryReference` 与 `instructionPointerReference` 返回规范十六进制地址字符串。标准地址字符串不充当权限令牌。
- 发出 continue 后，ACK 模式在收到 ACK 时完成本地提交，no-ack 模式在完整写入后完成。先答复 DAP 控制请求，再发 continued，再发布可能已到达的 stopped。若最终被 Server 拒绝，恢复已知停机并说明错误，无法确定时进入 Unknown。

### 5.3 断开与重连

1. 父进程保留正在关闭的会话并显示“清理中”。停止普通检查，等待子进程返回清理结果。不能调用原有 disconnect 后立刻假定清理完毕。
2. 如果目标运行中，显示“断开前需短暂停机以清理断点”。有资源需清理时，经用户选择后发送一次中断。用户拒绝停机时允许取消断开，或明确提示残留风险再强制关闭。无资源时也不能在 all-stop 的 continue 应答尚未返回时直接插入 D。
3. 已确认 Halted 后，按安装记录删除临时、软件、硬件和数据断点。只删自己拥有的资源。每项记录清理结果。失败时不主动恢复运行，不默默发送可能恢复执行的 D。
4. 协议脱离用 `D`，期望 OK。closeOnly 直接关闭。绝不发 `k`、`vKill` 或 reset。成功只代表服务器接受脱离，不代表板上继续或保持暂停。
5. 建议 M3 独立清理预算为 8 秒，父进程等待 10 秒并允许用户强制结束。与现有 2 秒回收窗口分开。超时给出地址清单和最后的目标状态，再按受控路径回收子进程。
6. 重连建立全新连接和寄存器布局，重新验证 CPUID 与 ELF。只恢复界面中的断点意图。若上一会话清理不确定，先展示未决资源，由用户核查后再绑定，不自动继续或重放写命令。

<a id="rsp"></a>
## 6　RSP 客户端和字节流处理

### 6.1 建连和协商

| 顺序 | 协议动作 | 判定 |
|---|---|---|
| 1 | TCP 连接，初始 ACK 模式，可设置 TCP_NODELAY | 接收缓冲从空开始。缓存提前到达的合法停止包，记录其先后关系 |
| 2 | `qSupported:xmlRegisters=arm` | 按分号拆分 `name+`、`name-`、`name=value`、`name?`。忽略未知特性并保留诊断。空包走保守路径 |
| 3 | 如声明支持，可发 `QStartNoAckMode` | 只有收到 OK 且客户端发送最后一个 `+` 后切换。拒绝或空包留在 ACK 模式 |
| 4 | `?` 查询停机原因 | 处理 S/T/W/X。确认是真实当前停止上下文，不能将历史包或超时解释为已暂停 |
| 5 | `qXfer:features:read:target.xml:0,400` | 按可用能力分片拉取描述，缺失按第 7 节降级 |
| 6 | 可选 `vCont?` | 解析可用动作。只使用已确认的 c、s，缺少时回落到传统 c、s；内存布局取显式 `memoryRegions` 或默认区间 |
| 7 | 身份读取、`g` 或 `p` | 形成首个停机快照。验证完成前禁止 Z、写入、运行和 monitor |

这里的 `400` 是十六进制请求长度样例。qXfer 响应以 `m` 表示还有后续，`l` 表示最后一段。偏移按解码后的实际数据字节累加，不含首字符。拒绝中间空片、无限递归 include、越界和不前进的响应。初始停机查询失败时给出“请让 Server 提供已暂停目标”的错误，不自动 reset 或强发 Ctrl+C。

### 6.2 编码、解码和重传

- 发送帧为 `$payload#cc`，校验是分隔符之间**实际传输字节**逐字节求和取低 8 位，输出两位十六进制。编码端先转义再计算，接收端先校验原始负载再还原。
- 流解析状态为 Seek、Payload、ChecksumHigh、ChecksumLow。半帧留存至下次读取。帧外 `+`、`-` 是 ACK/NAK。二进制字段以 `}` 转义，下一字节 XOR 0x20。解析 RLE 时区分转义后的字面星号和真实重复标记。严格限制展开长度。
- ACK 模式中，校验正确立即发送 `+`，损坏发 `-` 等待对方重发。对端明确 NAK 才按原始帧有限重发，建议最多两次。无 ACK 模式校验失败终止不可信连接。超时后不能靠再发一次写命令判断上次是否成功。
- 原始帧和解码后帧各设硬上限，初值 1 MiB。`PacketSize` 按十六进制解释，限制对端接收的 payload，不包含 `$#cc`。不能把它当作本地接收缓冲长度。未通告时按保守小包策略启动，例如 256 个字符，并允许经过验证的配置缩小。
- `Maddr,len:hex` 的实际长度为命令头字符数加 2 × len。每次改变 chunk 都重新计算十六进制长度和地址位数。读取 m 按预期响应长度和本地限额分片。P0 不依赖二进制写 X。
- 读到 `OK` 时先判完整状态，再识别 `O` 加偶数个合法十六进制字符的控制台输出。`O` 输出不结束当前事务。禁止将 `OK` 错当成输出，也不能将 qXfer 的 `m` 当作内存响应类型。解析由未决请求种类驱动。

### 6.3 事务与停止原因

| 报文 | 处理方式 |
|---|---|
| `S05` | SIGTRAP，只知道陷阱，需结合当前运行计划、PC 和已安装断点确定原因 |
| `T05thread:1;0f:34120008;` | 如远端 regnum 0x0f 已确认是 PC，则小端还原 0x08001234。其他字段容错保存 |
| `T05watch:20000010;` | 写观察点，另处理 rwatch、awatch。结合对应资源确定命中对象 |
| `Wxx / Xxx` | 目标退出或按信号终止，退出会话。不得把它解释成可继续的断点 |
| `Ehh`、空响应 | 前者为远端错误，保留原码。后者通常为未支持请求。不能把任意 E 码翻译为“硬件断点已满” |
| `O...` | 有界转送 console，去除终端控制序列。继续等待最终响应 |
| `F...` 或 non-stop 通知 | 本设计不提供宿主文件代理和 non-stop。拒绝该能力，协议失步时关闭连接 |

all-stop 下的 `c` 和 `s` 通常要等再次停机才返回最终响应。禁止在等待期间发送 `g`、`m`、`?` 或轮询心跳。暂停走帧外单字节 `0x03`，既不带 `$` 也不带校验。自然停止与 pause 竞争时先消费已排队的停止包，每个 runId 只对前端发一次 stopped。不能因为暂停请求到达较晚就覆盖真实断点、Fault 或 Watchpoint 原因。

**超时分类**　普通请求超时可能留下迟到响应。RSP 无通用事务 ID，本设计关闭并重连，防止错配下条请求。continue 无限期等待用户动作。单步和暂停使用独立截止时间。写入、断点变更、monitor、脱离等操作超时标记结果不明，并在界面列出待核查操作。

<a id="register"></a>
## 7　Cortex-M3 识别和寄存器模型

### 7.1 目标验证顺序

1. 检查 ELF32、Little Endian、EM_ARM 和 `.ARM.attributes`。Arm 架构标签兼容只能说明代码可能在 M3 执行。缺少标签保留警告，明确要求 v7E-M、浮点硬件或其他不兼容 ISA 时拒绝。
2. 核对 Server 描述为 M-profile 或经验证的等价布局。发现明确的 A/R profile、其他 CPU、多个独立内核或与 M3 冲突的寄存器特性时停止。
3. 目标已经停机后，在身份读取白名单内执行 `mE000ED00,4`，按小端解 CPUID。Implementer [31:24] 应为 `0x41`，PartNo [15:4] 应为 `0xC23`。Variant、Revision 作为信息展示，不能比较整个字的固定常数。
4. 示例字节 `30 c2 2f 41` 对应 `0x412FC230`，判定为 M3。可用 `(cpuid & 0xFF00_FFF0) == 0x4100_C230`。读取失败或型号不匹配时，只允许离线浏览 ELF。不得用“同属 Thumb-2”绕过限制。
5. 结合 ELF 字节序、CPUID 字节和可用时 AIRCR.ENDIANNESS 核对。证据矛盾则停止在线会话。调试桥如果屏蔽 PPB/SCB 读取，首版需要 Server 提供 CPUID 读取能力，配置文件中的字符串不能取代硬件证据。
6. 读取 PC 和 xPSR 后验证 T 位、IPSR、执行区和半字对齐。异常状态下的坏 PC 或 T=0 可能是关键诊断证据。保留原值，禁止盲目继续，允许读取故障现场。

### 7.2 寄存器和编号空间

| 逻辑名 | 用途 | 默认访问策略 |
|---|---|---|
| R0–R3、R12 | 参数、临时值、异常自动压栈 | 读，明确授权后可写 |
| R4–R11 | 跨调用保存寄存器，可能包含帧指针 | 读，写后必须废弃调用栈和变量缓存 |
| R13 / SP | 当前正在使用的栈指针 | 首版只读，不能同时代替 MSP 和 PSP |
| R14 / LR | 普通返回地址或 EXC_RETURN | 首版只读，原始值保留 bit 0 |
| R15 / PC | 当前取指位置 | 首版只读，提供 raw 和 code 两种显示 |
| xPSR | N/Z/C/V/Q、T、IT 状态、IPSR | 只读。IPSR 取低 9 位，T 取 bit 24 |
| MSP、PSP | 主栈和进程栈 | 有描述时读取，缺失时仅允许可证明的别名推导 |
| CONTROL、PRIMASK、BASEPRI、FAULTMASK | 特权、栈选择和屏蔽状态 | 可选，只读。使用实际传输位宽解码，再扩展为 u32 |

保持三张独立映射。`M3Reg` 是内部枚举，`RspRegNum` 由 XML 或已验证 profile 确定，`DwarfRegNum` 依 Arm DWARF ABI 解释。即使 R0–R15 的编号恰好相同，也不应把 xPSR 的 RSP 编号直接作为 DWARF 编号使用。

**target.xml 解析规则**

- 优先识别 `org.gnu.gdb.arm.m-profile` 的 r0…r12、sp、lr、pc、xpsr，支持明确的别名 r13/r14/r15。按名字和已验证格式处理附加系统寄存器。禁止把 cpsr 当成 xpsr。
- 按文档顺序展开 `xi:include`，只允许通过同一连接读取目标描述 annex。XML 上限建议 1 MiB、include 深度 8、文件数 32、寄存器数 256。禁用 DTD 外部解析，允许忽略常见的静态 DOCTYPE 声明。
- 缺省 regnum 从上一个编号加一，首项默认零，跨 feature 延续。检查重复编号、别名冲突、异常位宽和整数溢出。`g` 按递增编号和各项实际字节宽度解码，不能用 `regnum * 4` 计算偏移。
- 不认识的寄存器若位宽可靠仍需占位。遇到历史空洞、尾部缺项、包长不符时，只有明确验证过的前缀可使用，否则切为 `pN` 逐项读。全 x 或部分 x 表示不可用或部分未知。`p` 也不支持且布局不明时停止在线寄存器解析。
- 无 XML 的自研 Server 需要配套一个明确的 profile，包含名称、远端编号、位宽、g 包偏移、大小端和样例包。示例 `m3-lab-v1` 只是测试夹具，其定义见附录 A，不能作为所有板子的默认布局。

### 7.3 停止现场与写寄存器

优先利用 T 包明确携带的寄存器补齐现场，其余执行 g 或 p 获取。快照只合并同一个停止事件中的数据。用户展开寄存器树时才读额外系统寄存器。

写入先验证寄存器、值范围和快照，弹出原值与新值，使用 `P<regnum>=<target-endian-hex>`，成功后 p 或 g 回读。P 不支持时不退化为 G 整包覆盖。写成功但读回不符时提示实际值，旧变量和栈全部失效。

<a id="memory"></a>
## 8　内存布局、访问策略与一致性

### 8.1 地址分类

| 区间类型 | 自动读取 | 显式读取 | 写入 |
|---|---|---|---|
| 已确认可读代码 Flash/ROM | 反汇编、断点校验、用户选择的镜像核对 | 允许，限长 | 禁止 M/X 写和软件断点 |
| 已确认普通 RAM | 栈、变量、可执行 RAM 的代码 | 允许 | 仅显式授权的 RAM 写。可执行区另行限制 |
| 设备 MMIO | 禁止，包括变量预览、Hover、Watch、批量刷新 | 仅用户明确指定，且 Server 能保证对应总线宽度和访问语义 | 首版禁止 |
| SCB/PPB | 仅身份校验的小白名单，Fault 按设置读取 | 固定寄存器白名单 | 禁止，包括清状态位 |
| 未知、未映射、deny | 禁止 | 显示缺失区间并要求补全布局 | 禁止 |

采用显式板级区间；未指定 `memoryRegions` 时默认使用 `[0, 0x28000000 + 1MB)`（即 `[0, 0x28100000)`）的 ram/executable 区间。用户 deny 优先；显式区间覆盖默认区间。仅有 ELF 时允许离线反汇编和符号定位，在线任意地址读取按上述区间限制执行。

**访问宽度约束**　普通 RSP `maddr,4` 指定的是读取四个字节，协议没有承诺底层恰好一次 32 位总线读。对读清零、FIFO、W1C 状态关联寄存器和只允许固定访问宽度的总线窗口，必须取得 Server 的明确保证。没有证明时禁止通用 MMIO 访问，不能用四次字节读拼接。SCB 的 CPUID 和 Fault 状态同样要在 Server 的板级兼容测试中验证。

### 8.2 读写和缓存算法

1. 将起点和长度提升为 u64，检查长度上限、`end <= 0x1_0000_0000`、范围非空，按半开区间解析相邻区域。不能通过 u32 回绕读取到地址 0。
2. 先验证整个请求。普通读可按权限返回连续可读前缀，附首个不可读区间。栈、指令和变量的精确读取不允许用部分数据得出完整值。写请求只要跨入禁区，第一包也不能发。
3. 将读取分片限制在同一授权区内。普通 RAM 可按小块缓存，不能为对齐或填缓存多读一个设备字节。初始建议每块 128 字节，每次 UI 请求最多 4 KiB，单快照缓存最多 1 MiB。
4. 缓存键为 snapshotId、区域、起点及来源。CPU 停机时 DMA 或其他总线主设备仍可能写 RAM。提供“绕过缓存刷新”，带有读取时间和采样标记。MMIO 不进普通缓存。
5. RAM 写入限定在非执行 RAM 且不重叠断点。先展示差异，再按块使用 M，成功后逐块回读。失败报告已确认长度、当前不确定区间和未发送长度。不得声称操作原子，也不得自动回滚异步变化的内存。
6. `readMemory` 返回起始地址、Base64 数据和可确定的 unreadableBytes。`writeMemory` 未授权时拒绝。写后刷新 revision 并触发 UI 失效，不能让旧 handles 继续读出历史值。

<a id="elf"></a>
## 9　ELF32、符号和在线镜像校验

### 9.1 打开与校验

| 项目 | 实现要求 |
|---|---|
| 文件头 | 校验魔数、EI_CLASS、EI_DATA、e_machine、e_type、表大小和范围。保持 e_entry 原值及代码地址，不向 PC 写入入口 |
| Program Headers | 逐个验证 PT_LOAD，检查 p_filesz ≤ p_memsz、文件偏移、虚拟地址及对齐，拒绝无法消歧的运行区间重叠 |
| Section Headers | 支持无符号镜像，检查节表、字符串偏移、压缩大小及 NOBITS 特性。不能假设 .text 总是唯一的代码区 |
| Arm 属性 | 分析 .ARM.attributes、浮点 ABI 和体系结构要求。可兼容的通用低版本代码不等于目标型号证据 |
| 符号 | 记录 name、bind、type、section、原始 value、规范化地址、size。保留局部同名符号与多个地址别名 |
| 调试节 | 按需加载 .debug_info、.debug_abbrev、.debug_line、.debug_str、.debug_frame、.eh_frame 等，DWARF 5 还需 addr、line_str、str_offsets、loclists、rnglists |
| Arm 展开节 | 单独登记 .ARM.exidx、.ARM.extab。缺少支持的展开记录时报告原因，不把 EHABI 数据交给 DWARF CFI reader |

### 9.2 地址换算实例

设 PT_LOAD 具有 `p_offset=0x1000`、`p_vaddr=0x20000000`、`p_paddr=0x08010000`、`p_filesz=0x80`、`p_memsz=0x100`。运行时 `0x20000020` 对应 ELF 文件偏移 `0x1020`。运行时 `0x20000090` 位于零初始化尾部，没有文件字节。当前变量值必须从 RAM 读取，不能用 ELF 初值代替。

在许多嵌入式链接脚本中，p_paddr 可用于表达加载地址。实际使用需要和链接约定核对。运行时符号和 DWARF 按 VMA 查询。只在后续显式下载流程中解释 LMA。禁止自动假定 Flash 映射在 `0x08000000`，自研 Cortex-M3 的代码也可能从地址 0 或 SRAM 执行。

### 9.3 符号索引与镜像不一致

- 建立按名称到多个 SymbolId 的索引，按代码区间到候选符号的索引。函数入口如 `0x08001235` 规范为 `0x08001234`。数据对象如奇地址字节数组不做变化。
- `$t` 和 `$d` 等映射符号用于划分 Thumb 代码与内嵌常量。遇到 `$a` 代码区拒绝当作 M3 指令。函数大小为零时只把入口作为确切事实，推测范围不能跨节或强行覆盖下一个符号。
- 将 ELF 标识、路径、大小、修改时间和可用 build-id 绑定到会话。外部重新编译时提示“磁盘镜像已变化”，显式重载时取消旧索引任务、过期断点和变量引用。
- 可从未经软件断点修改的可执行只读区比对入口、当前 PC 附近及用户指定地址。样本一致只代表这些字节一致。可写数据段、BSS、运行时重定位区和设备区不参与。
- 证据状态分 Unchecked、SampleMatch、Mismatch、Unavailable。Mismatch 时允许查看原始目标寄存器和在线反汇编，阻止按旧源码自动设断、执行源码单步及以错误类型解释变量。显示首个差异地址和两侧字节。禁止自动刷写。
- 校验不可用时保留醒目提示。对源码断点至少核对实际指令位置与可信边界，无法获得可靠指令宽度则不安装。

<a id="lines"></a>
## 10　DWARF 行表与源文件映射

### 10.1 构建双向索引

1. 逐编译单元读取缩写表、地址宽度、版本、comp_dir、文件表和行程序。M3 本设计要求地址宽度 4。DWARF 的节偏移格式和目标地址宽度分开处理。
2. 将行程序按 sequence 划分。相邻不同地址形成 `[lo, hi)`，end_sequence 只关闭区间。相同地址的多条行记录保留其行、列、is_stmt、discriminator、prologue_end 和 epilogue_begin 标记，禁止跨序列补空洞。
3. PC→行使用区间索引，优先有效文件、非零行、语句起点。内联场景保留调用位置和被内联位置。地址未命中则显示函数名加偏移或原始地址。
4. 文件行→地址使用 `(SourceId, line) → Vec<Location>`。源文件主键包含 CU 和映射后的完整路径。不同目录的同名 `init.c` 不合并。支持头文件中的静态内联函数和同一行多处展开。
5. DWARF 2–4 与 5 的目录表、文件索引基数及位置表通过相应版本的 API 处理。不得对所有版本统一减一。对抽象来源、规范 DIE 和类型引用设置循环检测。
6. 第一阶段同步构建函数和当前 CU 的基础索引。其他 CU 后台构建。待索引的断点返回 verified=false 与“索引中”，完成后发 breakpoint changed，不能静默忽略。

### 10.2 源路径归一化

将 `DW_AT_comp_dir`、行表目录、文件名合并后，按构建主机语法先规范分隔符和路径根。匹配 sourceFileMap 最长的完整分量前缀。例如 `/ci/build/firmware/src/p.c` 映射到 `<workspace>/src/p.c`，而 `/ci/build/firmware-old` 不匹配。Windows 盘符和路径大小写按来源策略处理，不把 Linux 路径全转小写。

打开文件前校验规范路径与允许的源码根，防止符号链接或 `..` 越界。缺失文件时显示原始路径、映射后路径及 CU，允许用户指定映射。多个候选都存在时由用户选择，禁止仅凭 basename 自动命中。

### 10.3 源码断点选址

- 首先在请求行查找有效 is_stmt。无结果时只在已知同一函数、同一 sequence 中向前寻找下一可执行行，建议最多偏移 5 行。无法证明属于同一函数时保持未绑定。
- 每个地址须位于可执行范围、满足半字对齐、确定为指令首半字，并且未落入常量池。按规范化地址去重并稳定排序。
- 同行多地址时用一条逻辑断点持有多个物理位置。默认要求完整绑定。资源不足时回收本次新增部分，保留旧断点并向用户列出候选，可显式选择单个地址。
- 返回实际行号、校正原因和地址。空白行、宏展开、相同 PC 多行与优化合并都要可解释。源码改动未重编译时只提示偏差，不按编辑器当前文本推测机器码。

<a id="thumb"></a>
## 11　Thumb 与 Thumb-2 反汇编

### 11.1 指令宽度和边界

在**已知指令起点**读取首半字，按小端还原。高 5 位为 11101、11110、11111 时取两个半字，其余取一个。该判断只解决编码宽度，不证明编码有效或当前位置一定是起点。

```rust
fn thumb_width(first_halfword: u16) -> usize {
    match first_halfword >> 11 {
        0b11101..=0b11111 => 4,
        _ => 2,
    }
}
```

读取宽指令的第二个半字时再次检查区域权限和长度。反汇编器按内存字节顺序输入，不把两个半字交换后再送入解码器。使用 Thumb 模式，保留 `address, bytes, width, mnemonic, operands, flow, origin, confidence`。无法解码时展示原始字节和错误原因。未识别指令不能作为 step-over 的控制流依据。

| 地址 | 内存字节 | 解读 | 允许落断点 |
|---|---|---|---|
| `0x08001230` | `00 BF` | NOP，16 位 | 是，kind 2 |
| `0x08001232` | `00 F0 01 F8` | BL，32 位，顺序地址 0x08001236，目标 0x08001238 | 是，kind 3 |
| `0x08001234` | `01 F8` | 上一条指令的第二个半字 | 否 |
| `0x08001236` | `70 47` | BX LR，16 位 | 是，kind 2 |

这是指令解码夹具，不代表完整可运行函数。向上滚动时不能反复减 2 猜上一条指令。优先从已确认的函数入口、`$t`、可靠行地址或缓存边界向前解码，建立有序地址表。缺少锚点时展示不可确定区域，禁用在其上落点。IT 块必须记录条件执行上下文，入口不明时不推断指令一定执行。

### 11.2 数据来源与 DAP 行为

- 在线停机以目标字节优先，离线以 ELF 为准。若 Server 对 RAM 软件断点返回 BKPT 而非原指令，界面同时标明断点和保存的原始字节，不能将两个来源无标识拼接。
- DAP `disassemble` 先对 memoryReference 加字节 offset，再按 instructionOffset 走指令边界，支持负偏移。返回恰好 instructionCount 项，不可读处使用清楚标记的占位项，不捏造有效指令。单次请求建议不超过 256 项。
- 指令列表可选显示源码、函数偏移、PC、断点状态和跳转目标。BL 的返回位置按当前指令地址加宽度计算。PC 相对寻址及对齐取决于具体指令语义，不能统一用当前地址加 4。
- 对显示解码和运行规划做分层。允许展示“可能不适用于 M3”的解码结果。运行规划只使用经过 M3 测试向量验证的 BL、BLX 寄存器形式等有限类别，其他情况使用可靠的机器单步或安全停止。

<a id="bp"></a>
## 12　断点、观察点和资源管理

### 12.1 逻辑意图与物理资源

一个源文件行可以对应多个地址。反过来，源码行、函数断点、反汇编窗口和临时运行计划也可能共用一个地址。

| 对象 | 主键与内容 |
|---|---|
| LogicalBreakpoint | 稳定 ID、来源、请求行、实际行、条件、命中次数、候选地址集合、验证状态 |
| PhysicalBreakpoint | 连接 ID、Z 类型、规范地址、kind、所有者集合、安装状态、原指令证据 |
| InstallState | Pending、Installed、Rejected、Removing、Uncertain，附最后一次响应 |
| RunPlan | runId、起始快照、停止条件、临时资源集合、取消状态和预算 |

同一物理资源第一次有所有者时发送 Z，最后一个所有者释放时发送 z。删除必须沿用插入时的 type、address、kind。不能对不属于当前会话的地址做全局清除。RSP 通常没有通用的“列出现有断点及其所有者”接口，因此假定单一调试客户端独占目标。若 Server 预装相同断点且无法区分所有权，需由 Server 隔离或拒绝接管。

### 12.2 数据包和板级约束

| 用途 | 请求示例 | 关键约束 |
|---|---|---|
| 16 位硬件断点 | `Z1,8001230,2` | 使用实际指令地址和 Thumb kind |
| 32 位硬件断点 | `Z1,8001232,3` | 3 表示 Thumb-2 断点种类，不是写 3 字节 |
| RAM 软件断点 | `Z0,20000100,2` | 仅在授权、可执行 RAM 和 Server 已验证支持时使用 |
| 写观察点 | `Z2,20000010,4` | 最后一项为观测字节数 |
| 读观察点 | `Z3,20000010,4` | 受 DWT 实现和 Server 支持限制 |
| 访问观察点 | `Z4,20000010,4` | 不扩大范围避免误报，也不静默变为只监测写 |

GNU RSP 为 Z0 和 Z1 定义的 ARM kind 中，2 对应 16 位 Thumb，3 对应 32 位 Thumb-2，4 对应 A32。本项目不使用 A32。部分 Server 可能将最后一项解释为字节长度。只允许在经过该 Server 版本和实板验证的兼容配置中显式转换，不能在错误后盲试其他 kind。

FPB、DWT 比较器数量、地址范围、对齐限制以及 Server 已占用资源都可能不同。不写死“必有 6 个断点”或“必有 4 个观察点”。不绕开 Server 直接编程 FPB/DWT。无可靠容量查询时显示已成功安装的数量和失败原因，不能越过授权自动改为修改 RAM。

### 12.3 setBreakpoints 的完整替换

1. 将本次某 source 的完整请求规范化。空列表删除该 source 的所有逻辑所有者，其他 source、指令断点、临时断点不变。
2. 对每个请求先完成地址映射、条件校验和权限检查。未实现条件功能时，含条件的断点返回未验证，不能按无条件断点落地。
3. 对比 desired 和 installed。保留相同物理项，先增加可安装项，再删除无引用项。若硬件槽位不足且存在本次明确要删除的旧项，可在停机状态下先删这些项换取资源，并记录可逆日志。
4. 单个逻辑断点的多地址安装失败时，仅回收此次为它新增且无其他所有者的物理资源。可回退的旧项尽量恢复。失去连接或补偿失败时标记 Uncertain，列出可能仍在板上的资源，禁止假装操作成功。
5. 逐项响应 verified、id、line、instructionReference、message。旧项因替换失败仍然存在时必须单独显示。运行期间收到更新只保存最新 desired，发送“等待停机”的未验证响应，在下一次停机后重新绑定并通知 UI。
6. 当前停机地址上仍有断点时，先确认 Server 是否自动完成越断点执行。对已验证需要客户端处理的 Server，暂时摘除相应物理项，执行一次 s，确认停止后重新安装所有者仍存在的项。只有单步完成且没有更高优先级停止原因，才继续原计划。任何一步不确定都终止计划。

**绝不能统一把 PC 减 2。** 断点、显式 BKPT、指令单步和不同 Server 的停机地址语义可能不同。保留 raw PC，只在已确认的 Server 规则和匹配的安装记录下修正显示位置。不直接写 PC 越过故障。

<a id="step"></a>
## 13　运行控制与源码级单步

### 13.1 RunPlan 语义

| 操作 | 首选算法 | 保守降级 |
|---|---|---|
| Continue | 处理当前断点后发 vCont;c 或 c，直到真实停机 | 远端拒绝时留在停机状态 |
| Pause | 仅在当前 runId 仍运行时发一次 0x03 | 超时进入 Unknown，保留断线诊断 |
| Instruction Step | vCont;s 或 s，一次 CPU 指令 | 不用 PC+2/4 模拟执行 |
| Step Into | 机器单步直到进入新语句、可识别的新调用帧或新内联范围 | 没有行表则提供明确的指令单步选项 |
| Step Over | 普通指令逐条执行。确认是调用时在顺序返回地址放临时硬件断点，匹配原帧再停止 | 无资源或控制流不明时限步执行，无法判断帧深度时报告降级 |
| Step Out | 用可信展开结果取得调用者返回位置与 CFA，设临时断点并核对回到目标帧 | 只有不可靠 LR、异常边界不可恢复时拒绝，不能猜栈 |
| Run to Cursor | 将当前光标映射成一个或多个临时逻辑断点 | 遇到其他停止原因也要释放临时引用 |

### 13.2 判断语句和真实停止

每一轮比较 `CU、file、line、discriminator、inline depth、physical frame identity`。不只比较行号。递归进入相同源码行时，物理帧已改变。紧循环回到同一条语句时允许以明确的循环边界停止，避免用户看起来一直在运行。

运行过程优先顺序为目标退出或失联、明确异常、用户断点或观察点、用户暂停、计划完成、预算耗尽。共享临时断点与用户断点时优先报告后者。条件求值失败一律停下并解释。只有已确认条件为假且没有其他用户断点、Fault 或暂停请求时才允许内部继续。

### 13.3 有限执行与边界情况

- 单个源码动作建议最多 4096 条内部指令或 5 秒，触及任一预算并且当前运行时先请求暂停。收到停止包才报告位置。中断无回应要进入 Unknown。
- 遇到 IRQ 时保留真实 CPU 行为，不写 PRIMASK、BASEPRI 或服务端中断屏蔽配置。首版进入不同异常上下文即停止并提示，不能为“跨过中断”吞掉 Fault。
- BL/BLX 调用点必须考虑 IT 条件执行、递归、尾调用、noreturn 和函数指针。顺序地址只能用于确认的返回路径。异常返回不按普通 BX LR 处理。WFI/WFE 等待也需允许暂停。
- 内部 continue 在目标不停机时可能永不返回，墙钟预算必须由独立 driver 定时器执行。达到预算先中断再清理。任何出口统一释放本次计划的临时所有者，错误路径也包括在内。
- Run to Cursor 沿用 Croft 现有一次性断点行为时，明确由前端或后端一方负责建立和清理，避免两次添加、一次删除。建议由前端管理用户 Run to Cursor，后端只管理 step-over/out 的临时 owner。

<a id="variables"></a>
## 14　C 变量、类型和表达式

### 14.1 可见性与位置

1. 根据所选栈帧的查询 PC 找到 CU、subprogram、inlined_subroutine 和当前 lexical_block。按最内层优先解析重名变量，保留限定名以访问被遮蔽对象。
2. 查找 formal_parameter、variable、静态局部和文件静态对象。全局变量使用名称索引，出现多个 `static status` 时按文件列出，不能任意取第一项。
3. 从 `DW_AT_location` 获取单表达式或当前 PC 覆盖的位置列表。支持 v4 的 .debug_loc、v5 的 .debug_loclists 和 base address。没有当前覆盖项则显示“当前位置无有效位置”，不随意套用上一段。
4. 对 `DW_AT_const_value` 直接返回常量。`DW_OP_stack_value` 表示值本身。内存位置、寄存器位置、立即数和拼接片段必须保留类型信息，不能全部当作地址解引用。
5. 非顶帧不能直接套用 CPU 当前寄存器。只允许读取该帧通过 CFI 或异常栈恢复的值。易失寄存器不可恢复时显示不可用。

### 14.2 gimli 求值循环

| 求值器请求 | 处理方式 |
|---|---|
| RequiresRegister | 按 DWARF→M3 映射从指定帧读取，按字节宽度和类型回复 |
| RequiresMemory | 验证地址空间、长度、快照、读取目的，按目标小端提供字节。默认拒绝 MMIO |
| RequiresFrameBase | 计算所属 subprogram 的 DW_AT_frame_base，不能固定使用 r7 或 SP |
| RequiresCallFrameCfa | 使用该帧准确的 CFI 行和寄存器得到 CFA，避免与 frame_base 互相递归 |
| RequiresIndexedAddress / RequiresRelocatedAddress | 根据 CU、.debug_addr 和固定镜像运行映射解析，检查溢出 |
| RequiresEntryValue | 只有存在可靠调用点或入口值证据时提供。否则明确显示“缺入口值” |
| RequiresBaseType | 读取引用的基本类型、大小和编码，不认识时返回不支持 |
| Complete | 按 Piece 的 location、size_in_bits、bit_offset 拼装，缺失位标记未知 |
| 其他请求 | 给出具体不支持的操作或原因。绝不调用目标函数帮助求值 |

建议每个表达式限制 4096 步、64 次远端读取、16 KiB 字节和 16 层依赖。分离求值器指令预算和目标读取预算。缓存键包含 CU、DIE、帧和 snapshotId。依赖循环立即中止单个变量，不能影响整个变量窗口。

### 14.3 C 类型与显示

| 类型 | 展示规则 |
|---|---|
| 有符号/无符号整数、bool、char、enum | 按 DW_AT_encoding 和大小扩展。枚举同时显示名称和实际数值 |
| 指针、const、volatile、typedef | 保留类型链。空指针不访问，非空指针按需展开。volatile 不自动预取 |
| 数组、嵌套数组 | 依据 subrange 的 count 或上下界，支持分页和溢出检查。未知长度不猜无限数组 |
| struct、union | 依 data_member_location 或成员表达式计算。union 各候选解释不能标为运行时确定的活动成员 |
| 位域 | 区分 DW_AT_data_bit_offset 和旧式 bit_offset，按容器大小、小端布局和符号位处理，使用编译样例对照 |
| 浮点 C 变量 | 可选按内存中的 IEEE 编码显示软件浮点数据。M3 不因此增加 FPU 寄存器 |
| 字符串与链表 | C 字符串默认最多 128 字节，遇不可读立即停止。链表按需展开，地址与类型组成循环检测键 |

只在证据充分时标“已优化掉”。其他状态包括 NoLocation、RegisterUnavailable、MemoryDenied、Partial、UnsupportedOpcode、BudgetExceeded 和 StaleSnapshot。用户需要能展开诊断，看到哪一个地址、寄存器或表达式失败。

### 14.4 Watch 和条件断点

P1 定义只读 C 表达式子集，使用词法分析、优先级解析和显式 AST。先支持标识符、整数常量、括号、`.`、`->`、`[]`、`*p`、`&obj`、整型比较、按位运算、逻辑运算和短路。指针加减按元素大小计算。无符号运算按明确位宽，除零、越界移位、有符号溢出或不清晰的类型转换返回错误。

支持示例 `rx_ring[3].status & 0x1`、`ctx != 0 && ctx->state == 2`。拒绝赋值、自增、函数调用和隐式访问 MMIO。条件断点在本机停机后求值，会扰动实时性，要在界面说明。观察点针对可寻址字节范围，寄存器变量、拼接变量、位域及会随作用域变化的局部变量必须明确限制生命周期。首版只允许地址稳定的普通 RAM 对象。

<a id="unwind"></a>
## 15　普通调用栈与异常边界

### 15.1 回溯顺序与可信度

| 顺序 | 方法 | 接受条件 |
|---|---|---|
| 1 | 顶帧实时寄存器 | PC、SP 和当前模式均记录原始值，坏 PC 仍可显示原始现场 |
| 2 | 当前执行点的 DWARF CFI | 找到覆盖 PC 的有效 FDE/CIE，能计算 CFA 和返回规则 |
| 3 | 已证明的异常边界 | Handler 上下文、合法 EXC_RETURN、可靠硬件帧基址，按第 16 节恢复 |
| 4 | Arm EHABI 紧凑展开 | P2，实现明确支持的 .ARM.exidx/.ARM.extab 子集并通过回归后开放 |
| 5 | 帧指针或叶函数推导 | 可选。只有编译器约定和指令序言均有证据才给低置信提示，不作为自动 Step Out 依据 |
| 6 | 无可靠证据 | 终止并显示无法再展开的具体原因，禁止扫描栈找“像代码的地址”伪造帧 |

异常边界识别要在把 LR 当成普通代码地址之前执行。表中顺序表达取证策略，不能将已证明的 EXC_RETURN 送入普通函数地址查询。

### 15.2 DWARF CFI 处理

1. 顶帧使用真实 PC 查询展开规则。普通调用者帧保留原始返回地址和用于行表查询的地址。对于非零、已验证的普通返回地址，可用 `(ra & !1) - 1` 查询所在调用点区间。这个字节地址仅用于区间查找，不能作为断点或反汇编起点。异常恢复 PC 不做这一减法。
2. 查找 .debug_frame 或 .eh_frame 中覆盖地址的 FDE，计算目标指令位置的 unwind row。为 .eh_frame 设置正确节基址。遇冲突先记录两种来源，按已验证规则选择，不混拼两套数据。
3. 根据 CFA 的寄存器偏移或表达式规则计算规范帧地址。检查加减溢出、对齐和栈所属 RAM。处理 SameValue、Undefined、Offset、ValOffset、Register、Expression 与 ValExpression。Offset 要读取内存，ValOffset 是数值本身。
4. 根据 CIE 的返回列恢复返回地址，按 Arm ABI 构建上一帧的 SP 和有效寄存器集合。未提供恢复依据的寄存器不得套用顶帧值。跨调用后 R0–R3、R12 等通常不能当成可靠实参。
5. 对普通帧检查进展和有效区间。循环检测键由 PC、SP、活动栈和模式组成。相同 SP 的叶函数可有不同 PC，切换 MSP/PSP 时不套用单栈单调性。最大帧数默认 64。
6. 内联帧来自 DWARF 词法元数据，和物理调用帧分层，不能为每个内联函数弹一次栈。返回 DAP 的 startFrame/levels 分页结果时，只有完整回溯结束才承诺准确总帧数。

**计算示例**　若某行规定 `CFA = r7 + 24`，`LR = *(CFA - 4)`，已知 `r7=0x20000FE8`，得到 `CFA=0x20001000`。从 `0x20000FFC` 读取 `37 12 00 08`，得到 raw LR `0x08001237`，返回取指地址 `0x08001236`，普通调用点的区间查询地址 `0x08001235`。若边界表已知调用是从 `0x08001232` 开始的 BL，反汇编光标才落在该实际起点。

<a id="fault"></a>
## 16　Cortex-M3 异常栈和 Fault 诊断

### 16.1 当前模式、EXC_RETURN 与栈选择

IPSR 为 0 时处于 Thread 模式，非零为 Handler 模式。Handler 使用 MSP。Thread 的当前栈由 CONTROL.SPSEL 等信息判断。**异常前使用哪个栈要依据对应异常层的 EXC_RETURN**，不能从当前 Handler 的 SP 直接推断。

| EXC_RETURN | 返回模式 | 硬件帧所在栈 | 必须检查 |
|---|---|---|---|
| `0xFFFFFFF1` | Handler | MSP | 压栈 xPSR.IPSR 应非零，可能是嵌套异常 |
| `0xFFFFFFF9` | Thread | MSP | 压栈 xPSR.IPSR 应为零 |
| `0xFFFFFFFD` | Thread | PSP | 必须取得可信 PSP，不能拿当前 Handler 的 MSP 替代 |

Cortex-M3 仅识别上述基本帧返回值。其他高地址不能靠一个掩码猜作异常返回。进入异常后 C 编译器可能已经 PUSH、多次调整 SP 或通过 BL 覆盖 LR。此时先通过当前 Handler 的 CFI 和已验证的入口信息恢复异常入口时的 MSP、保存的 EXC_RETURN 以及相关寄存器。无法证明当前 SP 指向硬件帧时停止自动展开。即使当前 LR 恰好是 EXC_RETURN，也不能单凭这一点证明 Handler 未入栈。

### 16.2 基本硬件栈帧

令 B 为异常自动压栈完成后、Handler 软件序言之前的相应栈指针。先验证地址、对齐、RAM 范围和堆栈错误标志，再一次逻辑读取 32 字节。

| 相对 B 偏移 | 内容 | 相对 B 偏移 | 内容 |
|---|---|---|---|
| +0x00 | R0 | +0x10 | R12 |
| +0x04 | R1 | +0x14 | 被中断上下文的 LR |
| +0x08 | R2 | +0x18 | 压栈 PC |
| +0x0C | R3 | +0x1C | 压栈 xPSR |

```text
alignment_pad = 4 if (stacked_xpsr & 0x00000200) != 0 else 0
pre_exception_sp = checked_add(B, 32 + alignment_pad)
stacked_ipsr = stacked_xpsr & 0x1FF
thumb_state = (stacked_xpsr & 0x01000000) != 0
```

- 对齐补字位于基本帧高地址端，不能为它把 R0 的起点前移。以压栈 xPSR[9] 为依据，不单凭当前 CCR.STKALIGN 推测。
- 检查恢复 PC 是否合理，xPSR.T、IPSR 和返回模式是否一致。INVSTATE 等异常可能正是由于状态损坏而触发。保留坏值并降低可信度，不能直接丢失现场。
- R4–R11 没有包含在自动压入的 8 个字里。只可从已证实未修改的入口现场或软件保存记录恢复。不能把 Handler 深处的这些寄存器当作异常前值。
- 遇到 STKERR、MSTKERR、UNSTKERR、MUNSTKERR 时标记栈异常，停止无条件自动展开。允许用户显式查看候选原始 RAM，不把它发布为可信上层帧。
- 支持嵌套异常时每层独立解析 EXC_RETURN 和 SP。尾链或迟到异常未必存在一一对应的额外压栈记录，禁止猜测缺失层。默认异常层数上限 8。

### 16.3 SCB 读取表

| 地址 | 寄存器 | 读取用途与限制 |
|---|---|---|
| `0xE000ED00` | CPUID | 型号、变体和修订号 |
| `0xE000ED04` | ICSR | 当前活动异常及挂起状态，只读快照 |
| `0xE000ED08` | VTOR | 向量表位置，不写入 |
| `0xE000ED0C` | AIRCR | 字节序交叉验证，绝不写系统复位字段 |
| `0xE000ED14` | CCR | 栈对齐、未对齐访问和除零陷阱配置 |
| `0xE000ED24` | SHCSR | 可配置 Fault 的使能、挂起和活动状态 |
| `0xE000ED28` | CFSR | MMFSR、BFSR、UFSR 合并解码 |
| `0xE000ED2C` | HFSR | FORCED、VECTTBL、DEBUGEVT |
| `0xE000ED30` | DFSR | 调试停止证据，不能替代 CFSR |
| `0xE000ED34` | MMFAR | 仅 MMARVALID 为 1 时作为有效地址 |
| `0xE000ED38` | BFAR | 仅 BFARVALID 为 1 时作为有效地址 |

先保存原始 CFSR/HFSR 和当前异常号，再按有效位读取地址寄存器。所有结论带 snapshotId。Fault 状态位可能是历史粘滞位，多个原因可同时出现。读取操作不清位、不恢复运行、不自动访问 BFAR/MMFAR 指向的总线地址。

| 状态 | 应给用户的解释 |
|---|---|
| HFSR.FORCED，bit 30 | 可配置异常升级到 HardFault，需要继续看 CFSR 和 SHCSR |
| HFSR.VECTTBL，bit 1 | 异常向量读取失败，核查 VTOR 和向量存储区 |
| CFSR bits 0、1、3、4、7 | IACCVIOL、DACCVIOL、MUNSTKERR、MSTKERR、MMARVALID |
| CFSR bits 8、9、10、11、12、15 | IBUSERR、PRECISERR、IMPRECISERR、UNSTKERR、STKERR、BFARVALID |
| CFSR bits 16、17、18、19、24、25 | UNDEFINSTR、INVSTATE、INVPC、NOCP、UNALIGNED、DIVBYZERO |
| PRECISERR | 压栈 PC 是定位精确数据总线错误的重要依据，结合指令和有效 BFAR 交叉验证 |
| IMPRECISERR | 可能存在延迟写错误，报告时的 PC 不一定是出错指令。不能单凭这一位认定 BFAR 属于本次错误 |

### 16.4 完整样例：PCIe 寄存器读导致 HardFault

测试构造为 Handler 入口断住，当前 IPSR=3，LR=0xFFFFFFFD，PSP=0x20000FE0，MSP=0x20001F80。HFSR=0x40000000，CFSR=0x00008200，BFAR=0x40080000。PSP 处八个小端 32 位字如下。

```text
0x20000FE0  40080000  00000001  00000000  00000000
0x20000FF0  00000000  08001237  08002348  01000000
```

1. LR 选择 PSP，当前 MSP 不参与这次硬件帧读取。取回 R0=0x40080000、LR=0x08001237、PC=0x08002348。
2. 压栈 xPSR.T=1，IPSR=0，bit 9=0，异常前 SP 恢复为 0x20001000。若改为 0x01000200，结果为 0x20001004。
3. HFSR.FORCED=1，CFSR.PRECISERR=1 且 BFARVALID=1。假设已核对 PC 处实际指令字节为 `03 68`，即 `ldr r3, [r0, #0]`，有效地址与 BFAR 一致。
4. 建议输出“本次停机显示精确数据总线错误升级为 HardFault。压栈 PC 0x08002348 的读取地址与 BFAR 0x40080000 一致。”只有 DWARF 实际命中时才附文件名和行号。
5. 下一步检查芯片地址译码、PCIe 寄存器窗口、上电、复位、时钟和访问权限。这些是排查方向，现场数据没有证明其中某一项就是根因。调试器不自动重读故障地址。

<a id="ui"></a>
## 17　Croft 界面与操作设计

### 17.1 首版界面最小改动

| 位置 | P0 | P1 |
|---|---|---|
| Run and Debug | 选择配置、Attach、Pause、Continue、单指令、Disconnect | Step Into/Over/Out、异常信息 |
| 编辑器边栏 | 实心表示已验证，空心表示待绑定，失败可展开原因 | 同行多地址、条件、观察点 |
| Call Stack | 顶帧、PC、函数名、来源和缺失原因 | 物理帧、内联帧和异常边界，选帧切变量 |
| Variables | Registers 分组、十六进制/十进制/4 位分组 32 位二进制、变更标识 | Locals、Arguments、Statics、Globals、Watch |
| Disassembly | 字节、地址、助记符、操作数、PC、断点、在线或 ELF 来源 | 混合源码、分支目的、IT 上下文 |
| Memory | 地址输入、十六进制和 ASCII、不可读标记、刷新、RAM 修改预览 | 按类型解释、前后停机差异 |
| Fault | 只读原始状态入口 | 原因、有效地址、异常前 SP/PC、指令与证据置信度 |
| 调试控制台 | 帮助、连接能力、受限 monitor、会话诊断 | 只读 C 表达式求值及展开诊断 |

复用已有 Variables 和 Stack 路径能先完成寄存器与顶帧展示。内存和反汇编展示需要核对实际分支是否具有对应 DAP 请求、结果结构、消息分派和小组件。缺哪一层补哪一层。适配器实现 disassemble 后，仍需前端主动发送请求并渲染结果。

### 17.2 交互细节

- F5 继续沿用当前配置。默认普通 C 项目仍使用原适配器。新增命令统一放在 `Cortex-M3` 分类中，首版不强占 Vim、终端或现有调试快捷键。
- 停机后先显示线程、PC 和顶帧，接着加载展开的面板。寄存器、Fault 和内存的刷新结果带请求版本，快速切帧时丢弃旧结果。运行时变灰并注明“上次停机”，避免把旧数值当成实时值。
- 无文件行信息时自动定位反汇编。源码和反汇编区域共用选择地址，但“当前查看地址”与“CPU 实际 PC”使用不同图标。浏览不能修改 PC。
- 地址输入默认接受 `0x` 和明确解析成功的唯一符号。数值解析拒绝溢出或尾随字符。内存面板默认每行 16 字节，目标小端 16/32 位切换只改变显示，不自行扩大读取区间。
- 控制台不是 GNU GDB CLI。建议支持 `help`、`info target`、`info registers`、`x/16bx 0x20000000` 等有限别名，统一调用后端策略。不能把未知输入直接透传给 Server。
- `monitor` 用 RSP qRcmd 发送十六进制编码的命令，要求用户显式输入、许可和确认。限制长度，拒绝换行和 NUL。输出按 O 包和最终响应处理。可能改变执行状态的命令后作废快照和资源假设，必须重新同步，无法同步时要求重新连接。

### 17.3 示例 DAP 响应

一个源码断点成功、一个失败时，DAP 层可以成功完成请求，具体状态由各个 breakpoint 说明。

```json
{
  "seq": 12,
  "type": "response",
  "request_seq": 7,
  "command": "setBreakpoints",
  "success": true,
  "body": {
    "breakpoints": [
      { "id": 1, "verified": true, "line": 128, "instructionReference": "0x08002348" },
      { "id": 2, "verified": false, "line": 135, "message": "同一函数内没有可绑定的语句地址" }
    ]
  }
}
```

```json
{
  "seq": 23,
  "type": "event",
  "event": "stopped",
  "body": {
    "reason": "breakpoint",
    "threadId": 1,
    "allThreadsStopped": true,
    "hitBreakpointIds": [1]
  }
}
```

<a id="reliability"></a>
## 18　错误处理、日志与性能边界

### 18.1 稳定错误码

| 代码 | 示例 | 用户可采取的动作 |
|---|---|---|
| M3-CFG-001 | 缺少 program，或出现不允许的启动字段 | 指向具体 JSON 字段，连接前结束 |
| M3-ELF-001 | 大端、ELF64、错误架构、段越界 | 选择匹配的已链接 ELF |
| M3-ID-001 | 读到非 0xC23 的 PartNo | 显示 CPUID 与端点，检查是否连错 CPU |
| M3-ID-002 | PPB 不可读，无法确认身份 | 检查 Server 能力，保留离线分析 |
| M3-RSP-001 | 校验、帧长度、转义或 RLE 错误 | 显示包类别和长度，有限重试后关闭 |
| M3-RSP-002 | 等待响应超时或协议已失步 | 记录最后动作，禁止发送新事务 |
| M3-REG-001 | XML 与 g 包布局冲突 | 尝试可验证的 p 路径，否则补充准确 profile |
| M3-MEM-001 | 越界、MMIO、权限或访问宽度不符 | 报地址、请求用途与被拒区间 |
| M3-BP-001 | 断点未绑定 | 区分地址、kind、不支持、资源不足和未知错误 |
| M3-MUT-001 | 含副作用的请求结果未知 | 显示未确认地址、内容摘要和核查方法，阻止自动重试 |
| M3-IMG-001 | 在线字节与 ELF 不符 | 展示差异偏移，重新选择正确 ELF |
| M3-DW-001 | 不支持的 DWARF 操作或缺少上下文 | 仅降低当前变量、帧或行的功能 |
| M3-UNW-001 | 展开不再前进、缺失 PSP、栈损坏 | 标注最后可信帧和终止原因 |
| M3-STALE-001 | 旧变量句柄或延迟响应 | 丢弃并重新取得当前快照 |
| M3-DET-001 | 脱离未确认或断点清理不完整 | 列出可能残留的资源与最后已知 CPU 状态 |

错误对象至少包含 code、phase、operation、可选 address、可选 remoteCode、effect 和 recovery。effect 区分 NoChange、Confirmed、Partial、Unknown。DAP 对用户给出短句，详细字段可进诊断面板。未知的远端错误保留原值，不编造含义。

### 18.2 日志、安全和资源

- 连接 GDB Server（目标串及解析后的 IP:端口）、RSP 初始化、ELF 摘要（入口、初始 SP、加载段、代码/函数/源码行统计）、memoryRegions、加载段写入与回读校验、SP/PC 设置及停机寄存器状态，通过 DAP `output` 事件（`console`）显示在调试控制台，并同步写入 stderr 进入 OUTPUT 的 Debug Adapter 通道；断点设置/移除、条件断点、命中次数与 logpoint 的状态消息带 `文件名:行号` 写入状态栏与 Messages 通道。
- 默认只记录 sessionId、runId、snapshotId、DAP 请求类型、RSP 命令名、长度、耗时和结果。完整内存、ELF 内容、环境变量、密钥、路径和 monitor 输入均不默认落盘。
- 显式开启协议跟踪时使用单独文件、限制权限和容量，提供导出前脱敏预览。环形缓冲可保留最后 256 笔事务。避免把二进制控制字符直接打印到终端。
- 建议上限为 DAP 单帧 8 MiB、RSP 原始和解码帧各 1 MiB、XML 1 MiB、索引解压总量 256 MiB、独立变量展开 256 项。实现采用 checked arithmetic、按需分配和超限报错。大尺寸合法固件允许经本地配置调整解析预算。
- ELF、XML、源路径、DWARF、远端字符串都按非可信数据处理。禁用不必要网络访问和任意宿主文件读取。对 DAP 输入、目标输出和错误消息的展示统一转义。
- 目标代码停机并不意味着网卡 DMA、看门狗、PCIe 链路或定时器已停。停机时间长可能改变系统行为。调试器只显示风险，不擅自喂狗、禁中断或冻结外设。

### 18.3 性能验收建议

在固定主机上记录 CPU、内存、Server 名称和版本、目标时钟、链路延迟、ELF 大小、调试节大小及编译参数。使用约 10 MiB 的带符号测试镜像，模拟 Server 单次往返 1 ms，分别记录冷启动与热缓存至少 30 次。下表是候选目标，不是测量结果。

| 指标 | 建议目标 | 如何定位瓶颈 |
|---|---|---|
| 首次打开至可查看顶帧 | p95 ≤ 2 秒 | 分离 ELF、协商、寄存器和索引耗时 |
| 已收到 stop 到 UI 可显示 PC | p95 ≤ 100 ms | 停止包携带 PC 时不重复逐寄存器读取 |
| 读取 256 字节普通 RAM | 按包长分块，避免逐字节 RTT | 记录读取次数、有效字节和缓存命中 |
| 暂停命令进入 driver 至发出中断 | p95 ≤ 50 ms | 不等待 DWARF 全索引和大内存任务结束 |
| 1000 次停止和继续 | 过期 handle、临时断点和缓存数量有界 | 对比每轮释放后基线，区分不可变索引与会话对象 |

<a id="tests"></a>
## 19　测试方案和验收矩阵

### 19.1 三层自动化与一层实板验证

1. **确定性单元测试**覆盖 RSP codec、XML、地址策略、Thumb 指令宽度、行表、位域和 EXC_RETURN。使用内存字节夹具，不触网。
2. **模拟 Server 集成测试**使用本机随机端口，可编排拆包、粘包、延迟、回显、NAK、空包和断线。保存期待输入列表及禁止包列表。测试结束断言没有多余读写，不能只比较 UI 文本。
3. **端到端 DAP 回放**启动同一二进制的隐藏子命令，用真实 Content-Length 输入。交错发送请求，检查响应关联、事件顺序、退出状态、stderr 和残留进程。
4. **实板验收**由用户已有 Server 接入专用测试板。先完成只读再进行断点、单步及授权写入。异常用例在隔离测试固件执行，不能对生产网卡随意访问不存在的总线地址。

### 19.2 固件样本建议

```c
#include <stdint.h>

struct channel {
    uint32_t status;
    uint16_t head;
    uint16_t tail;
};

static volatile struct channel rx_ring[4];
static volatile uint32_t sample_count;

__attribute__((noinline))
static uint32_t read_channel(unsigned index) {
    const volatile struct channel *p = &rx_ring[index & 3u];
    uint32_t current = p->status;
    sample_count++;
    return current + p->head;
}

int main(void) {
    rx_ring[3].status = 0x12340001u;
    rx_ring[3].head = 7;
    for (;;) {
        (void)read_channel(3);
    }
}
```

这段代码放入已有板级启动工程，沿用其向量表、启动代码、链接脚本和时钟初始化。没有提供通用启动地址。测试构建可使用现有交叉编译器，编译器只用于生成测试固件，运行调试器不需要它。

```bash
arm-none-eabi-gcc -mcpu=cortex-m3 -mthumb -mfloat-abi=soft \
  -Og -g3 -gdwarf-4 -fno-omit-frame-pointer -fno-optimize-sibling-calls \
  -c debug_fixture.c -o debug_fixture.o
```

将目标文件链接入板级工程后使用最终 ELF，不能拿 .o 当在线调试镜像。主样本可加 `-fno-inline`，另建启用内联的版本。覆盖 `-O0 / -Og / -O2 / -O3`、DWARF 2/3/4/5、无调试节、仅符号、无符号、带 CFI、仅 EHABI 等。检查输出中实际包含哪些节，不能从编译选项直接推定存在 .debug_frame。

预期值为 rx_ring[3].status=0x12340001，head=7，函数返回值应为 0x12340008。对 sample_count 只断言每次执行该语句递增一次，不能假设首次 attach 时为零。高优化下若 current 无位置，正确返回“不可用”也可通过对应测试。

### 19.3 关键测试向量

| ID | 输入或操作 | 必须满足的验收条件 |
|---|---|---|
| T01 | 错误 ELF、未知配置、溢出区间 | 本地报错，Server 的 accept 计数为 0 |
| T02 | initialize 与 attach 同时写入同一管道 | 正确响应和初始化事件，不死锁、无额外 stdout |
| T03 | DAP 中文路径、半个帧头、两个粘连 JSON | 按 UTF-8 字节数拆分，request_seq 一一对应 |
| T04 | RSP 每次只发一个字节，或 ACK 与停止包粘连 | 解出相同事件序列。坏校验不交付业务层 |
| T05 | NAK、坏转义、超长 RLE、截断的 XML、include 循环 | 有限重发，限额生效，拒绝不可信布局 |
| T06 | QStartNoAckMode 成功与拒绝两条路径 | 成功时最后一个 + 存在，拒绝时继续 ACK |
| T07 | 无 XML 且无 profile，或 XML 编号有空洞 | 无布局不猜，空洞不按 regnum×4 计算偏移 |
| T08 | g 包含 x，系统寄存器不全，p 为空响应 | 标不可用，不能填零或错位显示 |
| T09 | CPUID=0x412FC230，或 0x410FC240 | 前者通过型号检查，后者为非 M3，拒绝在线操作 |
| T10 | 连接成功但没有已配置断点，且显式关闭 `loadOnAttach` | 不发送 reset、load、c、M、P、Z、qRcmd；默认 `loadOnAttach: true` 时仅发送加载所需 M/P，且默认 `stopAtEntry: true` 停在入口不发送 c/s；`stopAtEntry: false` 时在 `configurationDone` 后发送 c；`allowMemoryWrite: false` 且未关闭 `loadOnAttach` 时连接前拒绝 |
| T11 | 同一行多个 CU 地址，条件尚未支持 | 返回实际绑定状态，条件不能静默变无条件 |
| T12 | 16 位后接 32 位 BL，断点请求落在后半字 | 发正确 kind，后半字请求被拒，不发送 Z |
| T13 | 共享断点、清空 source、临时 owner 释放 | 仅最后一个 owner 离开时发一次 z |
| T14 | 批量安装第二项失败，随后撤销也失败 | 显示未确认地址和残留风险，禁止自动继续 |
| T15 | c 运行超过普通超时时间，再发 pause | 不插入 g、?、m，裸中断一次，最终只发一个 stopped |
| T16 | 用户 pause 与观察点同时发生 | 优先保留观察点证据，无重复停止事件 |
| T17 | 请求跨过 RAM 边界命中 MMIO，或从 0xFFFFFFFE 读取 4 字节 | 不越权访问，不产生地址回绕 |
| T18 | 目标 M 写入执行成功但回包丢失 | 记录 effect=Unknown，网络记录只有一次写入 |
| T19 | continue 后立刻使用旧 variablesReference | 返回 M3-STALE-001，不触发远端旧地址读取 |
| T20 | 同名 init.c、宏、行号 0、end_sequence 空洞 | 不跨 CU 猜路径，不把空洞映射到上一行 |
| T21 | RAM 中 .data 已变化，.bss 有非零值 | 展示在线值，不取 ELF 初值或隐式零值 |
| T22 | 优化消除、分片变量、丢失入口值 | 显示独立可用性原因，异步求值不会更新新快照 |
| T23 | 递归、叶函数、尾调用、内联、CFI 环 | 可信帧有限展开，内联不重复弹栈 |
| T24 | EXC_RETURN F1、F9、FD，xPSR[9] 分别为 0 和 1 | 模式、栈选择和 +32/+36 全部正确 |
| T25 | Handler 已执行 PUSH 和 BL，当前 LR 已覆盖 | 先通过 CFI 回到异常边界，证据不足必须中止 |
| T26 | CFSR=0x8200、0x0400、0x1000 | 分别验证精确错误、非精确错误和压栈错误的不同报告 |
| T27 | 确认 BFARVALID=0 | 不将残留 BFAR 显示为本次有效故障地址 |
| T28 | ELF 与目标 .text 不同，或运行中重新编译 | 标记差异并禁止基于旧符号的自动控制 |
| T29 | 断开清理耗时 3 秒，或超出总预算 | 前者不被原 2 秒父进程清理逻辑杀死，后者提示未决资源 |
| T30 | 禁用新 feature 后调试普通 C、Rust、Python、Go、JS | 原有默认适配器、启动和断开行为保持可用 |

### 19.4 模拟 Server 回放脚本设计

将测试脚本分成协议输入、目标状态和禁止动作三部分。示例使用拟议的测试 DSL，payload 未含帧头、帧尾和校验字段，由测试 codec 组装。无 XML 的测试使用附录 A 的固定 profile，RAM 和 Flash 区间由测试配置显式提供。实际测试应断言收发原始字节，使用独立的参考校验函数，避免同一 codec 在两端犯同一个错误。

```json
{
  "name": "continue-pause-no-interleaved-reads",
  "initialState": "halted-after-attach",
  "transport": "ack",
  "steps": [
    { "expectPacket": "c", "sendAck": true },
    { "simulateRunningMs": 2500, "expectSilence": true },
    { "injectDap": "pause", "expectRawHex": "03" },
    { "sendPacket": "T02thread:1;", "fragmentSizes": [1, 2, 1, 3, 1] },
    { "expectRawHex": "2b" }
  ],
  "assertions": {
    "stoppedEventsAfterContinue": 1,
    "interruptBytesSent": 1,
    "ordinaryRequestsWhileRunning": 0
  }
}
```

该夹具约定只提供传统 c/s 路径，未声明 vCont。fragmentSizes 消耗完后一次写出剩余字节。测试从已完成 attach 且停机的状态开始，2.5 秒等待刻意超过 2 秒普通事务预算。预期不会因为 continue 在等待而超时，也不会在运行期间轮询。

### 19.5 建议的 CI 命令

以下命令在新增 crate 和 feature 后执行，本文档交付时没有执行这些 Cargo 测试。

```bash
cargo fmt --all -- --check
cargo test -p croft-cortex-m3-debug
cargo clippy -p croft-cortex-m3-debug --all-targets -- -D warnings
cargo test -p croft-software-lang dap
cargo check -p croft-software
cargo check -p croft-software --features cortex-m3-debug
cargo test -p croft-software --features cortex-m3-debug
cargo tree -p croft-cortex-m3-debug -e features
```

额外进行一轮运行时依赖验收。使用隔离环境仅提供构建后的 croft、必要系统库、样本源码和 ELF。PATH 不包含 GDB、LLDB、Python、objdump 和 ARM 工具链。确认子进程仅为同一 croft 的隐藏命令，外部 GDB Server 按独立服务提供。

### 19.6 实板验收记录模板

| 记录项 | 填写内容 |
|---|---|
| 基线 | Croft commit、crate 版本、构建 feature、宿主 OS |
| 板卡 | 板号与修订、SoC 版本、原始 CPUID、MSP/PSP 是否可读 |
| 固件 | ELF 标识、链接区域、编译器、优化级别、DWARF 版本和展开节 |
| Server | 名称、版本、探针、连接时是否暂停、D 后是否恢复、断线行为 |
| 协议 | qSupported、target.xml、g 布局、p/P、vCont、Z0/Z1 kind、资源耗尽返回 |
| 现场 | 初始 PC、断点实际地址、指令字节、单步后 PC、变量和 Fault 对照 |
| 收尾 | 删除断点数量、未确认地址、D 响应、板卡最后观察状态 |
| 结论 | 通过、部分通过、失败、未测试，附复现步骤及脱敏日志 |

<a id="plan"></a>
## 20　开发顺序、交付条件与剩余风险

| 迭代 | 可独立评审的提交范围 | 退出条件 |
|---|---|---|
| 第 0 轮 | workspace、CLI 隐藏命令、配置、DAP 空会话、模拟 Server | 未启用 feature 无行为回归。可回放从 initialize 到 attach 失败的完整流程 |
| 第 1 轮 | RSP codec、协商、XML、CPUID、寄存器快照和受限读取 | 在没有外部调试器时读取 M3 的 PC/xPSR，非 M3 拒绝 |
| 第 2 轮 | ELF、行表、路径、Thumb、初始调用帧、反汇编和内存 UI | 源码地址双向定位，离线与在线数据来源区分清楚 |
| 第 3 轮 | 执行控制、硬件断点、指令单步、替换、断开清理 | 完成第 1.2 节的全路径，T01–T20 中相应测试通过 |
| 第 4 轮 | 授权 RAM/寄存器写、RAM 软件断点、手动 monitor | 读写策略、回读、失败与断线结果可追溯。未验证 Server 的可选能力保持关闭 |
| 第 5 轮 | CFI、MSP/PSP、异常回溯、HardFault 和 exceptionInfo | 第 16.4 节夹具与实板受控异常对照，缺证据时可解释停止 |
| 第 6 轮 | C 类型、作用域、位置表达式、源码单步、条件和观察点 | T21–T30 及相应真实固件验证通过，给出 DWARF 分版本测试矩阵 |
| 第 7 轮 | 特定 Server 的兼容性、优化固件和 EHABI 增强、可选 SVD | 每项能力按版本和板型单独验收，不改变 CPU 支持范围 |

全部迭代仅支持 Cortex-M3。P0 核心为前四个迭代，授权写操作等单独验收。P1 重点为异常、变量和源码单步。P2 的 SVD、EHABI 扩展或显式下载流程均不作为首版依赖。

**后续显式下载的边界**　若未来需要 RAM 装载、Flash 擦写或复位，另建操作入口、地址规划、镜像预览和确认流程。Flash 需核对扇区、保护区、掉电行为、Server 的 vFlash 能力和读回验证。此版没有定义可执行的烧写或复位流程，禁止通过 attach 配置隐式触发。

**优先验证的三项风险**

1. 自研 Server 是否暴露完整 PC、xPSR、MSP、PSP，是否允许 CPUID 和 SCB 的可靠读取。缺 PSP 时仍可做基础调试，但无法证明所有 Thread 异常栈。
2. Server 对 32 位 Thumb 断点 kind、断点命中 PC 和越断点继续是否遵循同一语义。必须先用第 11 节夹具实测，再启用自动运行计划。
3. 实际固件是否带可靠 CFI 和调试位置。只有 .ARM.exidx 而没有可用 CFI 时，P0 仍能展示真实顶帧，P1 的普通跨函数回溯和 Step Out 可能受限。

<a id="server"></a>
## 附录 A　自研 GDB Server 对接清单

### A.1 最小互通条件

| 功能 | 最小约定 | 能力缺失的后果 |
|---|---|---|
| TCP 与 ACK | 标准 $…#cc 和 +/-。不支持的普通命令返回空包 | 无法稳定协商和识别响应边界 |
| 停止原因 | ? 返回当前已停机的 S 或 T 包，c/s 完成后给最终停止包 | 不能建立可信会话 |
| 目标身份 | m 可读 CPUID，并能保证系统寄存器的读取语义 | 仅允许离线模式 |
| 核心寄存器 | g 或 p 至少提供 R0–R15 和 xPSR，配 XML 或明确 profile | 不能在线解释 PC 和栈 |
| 内存 | m 读合法代码和 RAM，错误返回 E 码 | 无法验证在线指令或查看内存 |
| 流程控制 | c、s、帧外 0x03，或等价 vCont 动作加暂停 | 缺哪项禁用哪项，不能通过 P0 执行控制验收 |
| 硬件断点 | Z1 和 z1，并记录支持的 kind | 仍可读现场，不能通过 P0 源码断点验收 |
| 脱离 | D 并说明脱离和 TCP EOF 对 CPU 的影响 | 必须验证 closeOnly 行为后才可采用它 |
| 可选 | p/P、M、Z0、Z2–4、qRcmd、MSP/PSP、no-ack | 逐项降级，不影响已验证的基础能力；内存布局由显式 `memoryRegions` 或默认区间决定 |

**测试 profile `m3-lab-v1`**　仅用于约定明确的模拟 Server。远端编号 0…15 对应 R0…PC，16 对应 xPSR，17 对应 MSP，18 对应 PSP。全部 32 位小端无空洞，g 共 76 字节，即 152 个十六进制字符。PC 从字节偏移 60 读取。`p10` 读取 xPSR，因为协议寄存器编号以十六进制发送。其他 Server 未经核对不得套用此布局。

### A.2 可复制到回放测试的线级报文

以下各组为独立片段，假定 ACK 模式、对应操作的前置校验已通过。C 表示内置客户端，S 表示 Server。右边才是线上内容，不包括方向前缀和换行。

```text
C $?#3f
S +
S $S05#b8
C +

C $mE000ED00,4#8b
S +
S $30c22f41#f5
C +

C $pF#b6
S +
S $34120008#92
C +

C $Z1,8001230,2#73
S +
S $OK#9a
C +

C $c#63
S +
S $S05#b8
C +

C $z1,8001230,2#93
S +
S $OK#9a
C +

C $D#44
S +
S $OK#9a
C +
```

`$c#63` 的 ACK 和后续 S05 之间可相隔任意运行时间。暂停测试在这段间隔发送单字节 03，不发送 ASCII 文本“03”。`$pF#b6` 只有在 regnum 15 对应 PC 的布局下才可解释为读 PC。若改用小写 f，必须重算校验和。

### A.3 建议保留的脱敏联调样本

- Server 名称和版本，qSupported 响应，target.xml 及 include 内容，显式 `memoryRegions` 或默认区间。
- 一份已知停机位置的 g 响应，PC、xPSR、MSP、PSP 的 p 响应以及 CPUID 的四字节数据。
- 同一 16 位和 32 位 Thumb 指令的安装、命中、单步、继续和删除流程。注明返回 PC 是命中地址还是后继地址。
- 一次用户主动 pause，一次硬件断点耗尽，一次正常 D 和一次模拟断线，记录目标是否恢复、是否有资源残留。
- 最小测试 ELF 及对应源码、链接脚本和编译参数。生产固件和敏感内存无需纳入通用测试库。

<a id="refs"></a>
## 附录 B　规范、源码与核对入口

以下链接用于工程复核。Croft 链接指向可变的上游分支，文件基线以第 2 节快照标记为准。协议语义优先以相应规范为准，具体 Server 行为需通过板级记录确认。

| 来源 | 用途 |
|---|---|
| [Croft 仓库](https://github.com/vitali87/croft) · [根 Cargo.toml](https://github.com/vitali87/croft/blob/HEAD/Cargo.toml) | 工作区、包名、编译和发布 |
| [Croft 调试入口](https://github.com/vitali87/croft/blob/HEAD/src/app/debugger/launch.rs) · [DAP 源码目录](https://github.com/vitali87/croft/tree/HEAD/crates/croft-software-lang/src/dap) | 适配器分派、配置解析和 DAP 会话 |
| [启动请求](https://github.com/vitali87/croft/blob/HEAD/crates/croft-software-lang/src/dap/session/start_requests.rs) · [消息处理](https://github.com/vitali87/croft/blob/HEAD/crates/croft-software-lang/src/dap/session/messages.rs) · [传输与关闭](https://github.com/vitali87/croft/blob/HEAD/crates/croft-software-lang/src/dap/transport.rs) | initialize、断点同步、断开时序 |
| [Microsoft DAP overview](https://microsoft.github.io/debug-adapter-protocol/overview.html) · [DAP specification](https://microsoft.github.io/debug-adapter-protocol/specification) · [协议 JSON Schema](https://github.com/microsoft/debug-adapter-protocol/blob/main/debugAdapterProtocol.json) | 生命周期、事件、能力、内存及反汇编字段 |
| [GNU RSP Overview](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Overview.html) · [Packets](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Packets.html) · [Packet Acknowledgment](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Packet-Acknowledgment.html) | 分帧、报文、ACK、运行控制 |
| [General Query Packets](https://sourceware.org/gdb/current/onlinedocs/gdb.html/General-Query-Packets.html) · [Stop Reply Packets](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Stop-Reply-Packets.html) | qSupported、qXfer、PacketSize、停止原因 |
| [ARM Features](https://sourceware.org/gdb/current/onlinedocs/gdb.html/ARM-Features.html) · [Target Description Format](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Target-Description-Format.html) · [ARM Breakpoint Kinds](https://sourceware.org/gdb/current/onlinedocs/gdb.html/ARM-Breakpoint-Kinds.html) | 寄存器、编号规则与断点 kind |
| [ST PM0056 Cortex-M3 Programming Manual](https://www.st.com/resource/en/programming_manual/pm0056-stm32f10xxx20xxx21xxxl1xxxx-cortexm3-programming-manual-stmicroelectronics.pdf) | 第 2 章异常模型、基本栈帧和 EXC_RETURN，第 4 章 SCB 与 Fault。仅引用核心通用部分，芯片外设地址仍以实际 SoC 为准 |
| [Arm ABI 文档集](https://github.com/ARM-software/abi-aa/releases) | AAELF32、AADWARF32、AAPCS32、EHABI32 |
| [DWARF 标准](https://dwarfstd.org/) · [DWARF 5](https://dwarfstd.org/dwarf5std.html) | 行表、类型、表达式、范围、CFI |
| [object read](https://docs.rs/object/latest/object/read/) · [gimli EvaluationResult](https://docs.rs/gimli/latest/gimli/read/enum.EvaluationResult.html) · [addr2line](https://docs.rs/addr2line/latest/addr2line/) | Rust 解析接口与求值驱动 |
| [yaxpeax-arm InstDecoder](https://docs.rs/yaxpeax-arm/latest/yaxpeax_arm/armv7/struct.InstDecoder.html) | Thumb 解码模式及架构限制说明 |

**交付判据**　开发者能够依据本设计实现一个仅面向 Cortex-M3 的 Croft 自带适配器。实际发布前必须用目标分支、目标 Server 和对应固件完成第 19 节验收。任何未通过的能力应在界面和兼容性记录中保持关闭或明确标为受限。
