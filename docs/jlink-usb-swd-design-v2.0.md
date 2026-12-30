# Croft Cortex-M3 与 SSI Flash 下载器的 J-Link USB 直连设计

**修订版 2.0 · 2026-12-30 · 设计评审与实施规格 · Linux 首发 · 单核 Cortex-M3 · 仅 SWD**

> **评审结论：保留双后端架构，修正协议、选板和写入恢复规则后实施。** 用户在 Croft 里选择 `cortex-m3`，或在 SSI CLI 里选择连接方式。使用 USB 时，当前进程直接打开本机 J-Link，不需要 IP、端口、GNU GDB、JLinkExe 或 JLinkGDBServer。使用 TCP 时，继续连接既有 RSP Server。两条路径均保留，不自动互相切换。

本文替代原方案中与本文冲突的条款。**现状**指静态阅读指定源码得到的结果。**拟议**指需要实施的接口和默认值。**待测**指必须通过真探针和板卡确认的行为。本文没有修改、编译或烧写用户工程。

## 1. 先看交付结果

| 用户操作 | 连接决策 | 目标行为 |
|---|---|---|
| Croft F5，保留旧 `target: host:port` | RSP/TCP | 原有 Server 继续工作，不枚举 USB |
| Croft F5，`jlink: true` | USB 自动探测 | 一台直接选中，多台弹出选择器 |
| Croft F5，`jlinkIndex: 1` | USB 第二台 | 显示实际序列号和物理端口后绑定 |
| `ssi-flash-gdb-download --list-jlink` | 只枚举 | 不初始化目标、不停止 CPU、不要求镜像 |
| `--jlink --dump-flash backup.bin` | USB 自动探测 | 单台导出，多台提示指定设备 |
| `--jlink-index 1 --bin app.bin` | USB 第二台 | 核验设备、板型、Flash 和写权限后执行 |
| `--jlink-serial 000059601234` | USB 按字符串精确选择 | 推荐工装和长期使用，不随枚举顺序变化 |
| `--gdb-server 192.168.70.53:2331` | RSP/TCP | 原有命令、控制器参数与退出码兼容 |
| SSI 未传任何连接参数 | 保留旧默认 `127.0.0.1:2331` | 防止旧脚本突然改写本地 USB 板 |
| Croft 未指定任何连接参数 | 配置错误 | 保留调试端原行为，不猜测目标 |

**关键决策**：序号从 0 开始。用户说的“第 2 个”对应索引 1。自动探测默认仅在唯一候选时连接。多台设备既不默认选第一台，也不跳过忙碌探针后自动连接下一台。USB 仅决定调试探针到主机的链路。SSI、SFC、SPI NOR 的单双四线模式与 SWD 互相独立。

### 1.1 审查基线与缺口

| 输入 | 识别信息 | 核对结论 |
|---|---|---|
| `jlink-usb-swd-design.md` | 483 行，SHA-256 前缀 `ab070925e64a` | 原设计，按原章节定位问题 |
| `croft-cortex-m3-debug.tar.gz` | `56e73ca57880`，crate 0.2.0 | 本次原生调试主基线，已有 FlashTarget、默认加载、GDB 风格控制台、RSP 二进制传输 |
| `croft-gdb-mi.tar.gz` | `2c40d9425bc4` | 本次外部 GDB 主基线，有独立 ARM 下载逻辑 |
| `croft-gdb-0.3.0-source.tar.gz` | `5902bfaf9c34` | 仅参考工作区和 UI 集成位置，内含的两个后端早于本次单独上传的版本 |
| 两份 SSI 压缩包 | 完整 SHA-256 均为 `9c1fb754f9fcf2d2dd168cd952fe4ff554fd86e3337ed24d9b9c478d3a18c11d` | 17 个文件完全一致。含实际工作的 CLI、库、N20 配置、C stub、链接脚本及 1704 字节机器码 |
| probe-rs 0.32.0 | 版本和固定提交见附录 | 核对了 J-Link 指令、能力、传输、PID 与 SWD 序列处理 |

**以本次补传的三个 crate 为准。** `ssi-flash-gdb-download/Cargo.toml` 依赖相邻的 `../croft-cortex-m3-debug`，后者的 `src/lib.rs:20–169` 已公开 `writes_enabled` 和 `FlashTarget`，接口与 SSI 调用相符。应直接改造现有实现，不要从早期源码包回填旧版。两份 M3 代码都可能声明 0.2.0，不能只按 Cargo 版本判定新旧。当前主工程的 Croft UI 和 write-flash 路由未随三个 crate 提供，相关改动按原稿和旧工作区路径定位，合并时以真实分支为准。

**比 USB 协议更早要处理的三项风险**

1. 两个 ARM 入口均默认下载 ELF。USB 与 TCP 缺省保持统一（`loadOnAttach=true`、`stopAtEntry=true`、`allowMemoryWrite` 默认允许），多探针时自动探测不猜设备（唯一探针才连接），纯连接模板显式配置 `loadOnAttach=false`。
2. 原生默认区域 `[0,0x28100000)` 全被标为可执行 RAM，覆盖 N20 SFC 寄存器及映射区的一部分。内存布局与传输后端无关，USB 与 TCP 共用同一默认区间，需要精确边界时用显式 `memoryRegions` 覆盖。
3. 当前 stub 等待代码接受任意 RSP 停止并读 r0，且部分错误被折算成“无加速”。须先补全停止归因和恢复契约，再把执行器接到 USB。

### 1.2 原方案问题清单

P0 表示可能连错板、破坏目标状态、写错数据或阻断主链路。P1 表示正式发布前需要解决。P2 表示后续优化。

| 级别 | 原稿位置 | 问题与影响 | 修订决定 |
|---|---|---|---|
| P0 | 3.2、4.2 | 连续 PID 范围会误识别 CMSIS-DAP。最大块能力误写 bit 10 | 采用固定版本的 PID 位判断和描述符校验。bit 10 是 ExecCode，bit 11 才是 GetMaxBlockSize |
| P0 | 3.3、7.4 | USB 地址会重排，默认首台、宽松 SN 和两次解析可能选错设备 | 快照选择、精确 SN、打开后复核、跨进程独占。多台必须明确选择 |
| P0 | 4.3 | 将收到整包的固件规避方法变成向 SWD 线补时钟，可能改变事务 | 单独处理 USB IN 长度。传输层禁止改变 SWD 位数 |
| P0 | 5.1、5.3 | WAIT 后继续按失败偏移重放，无法证明前后写入是否已生效 | 建立 ACK、posted read、写完成屏障和副作用分类。FIFO、擦写、状态寄存器不盲重放 |
| P0 | 6.2 | 解除停机同时修改 C_MASKINTS，断开时直接清调试位，清除故障证据 | 在停机状态单独变更掩码，先快照再清状态，按目的明确断开 |
| P0 | 6.3 | 高地址自动写 BKPT，可能污染 eSRAM 执行镜像 | 仅允许显式授权的可执行 RAM；建立原字节账本和读视图 |
| P0 | 6.4、7.3 | `SocketAddr`、CLI 默认值、CLI 输出和 `read_flash_region` 也绑定 TCP | 新增通用 Peer、连接计划和两个入口的适配，先冻结旧接口 |
| P0 | 6.4、8 | 把导出视为无写入、把 eSRAM 当空闲区，可能覆盖运行固件 | 按资源授权，导出默认不写 NOR。RAM 加速要求独占和明确工作区 |
| P0 | 8 | 失联、取消或验证失败后无法保证恢复保护位 | 区分主操作与清理结果，保留不可确认区间及原保护快照 |
| P1 | 3.1、8 | 默认全局 0666，未区分复合接口与设备节点权限 | 采用专用组或受控登录会话，限制 VID/PID，拒绝抢占 |
| P1 | 5.3、9 | 固定宣称 1 KiB 只需一两轮、Mock 能证明所有硬件语义 | 按位预算推算上限，分别测吞吐、等待和正确性 |
| P2 | 2、3 | 过早固定平台与跨平台成本 | Linux 先实现一个 USB 提供者，隔离描述符、热插拔与权限差异 |

## 2. 架构与改造顺序

### 2.1 数据流

```mermaid
flowchart TD
    UI[Croft 配置和设备选择] --> DAP[原生 Cortex-M3 DAP]
    UI --> Job[write-flash 任务]
    CLI[SSI 命令行] --> Plan[DownloadPlan]
    Job --> Plan
    Plan --> Algo[SSI / SFC / NOR / RAM Loader]
    DAP --> Session[Session 与断点管理]
    Algo --> Flash[FlashTarget 兼容外观]
    Session --> Gate[目标租约与访问策略]
    Flash --> Gate
    Gate --> Link[TargetLink]
    Link --> TCP[RSP 客户端]
    Link --> Core[CoreSight M3]
    Core --> ADI[MEM-AP 与 SWD DP]
    ADI --> Probe[J-Link 命令与位流]
    Probe --> USB[Linux USB Bulk]
    TCP --> Server[现有 GDB Server]
```

这里的 DAP 有两种常见含义。Croft 与调试适配器之间是 Debug Adapter Protocol。Arm 调试端口使用 DP/AP 表示。USB 模式可以沿用 Croft 自身的 stdio 适配器进程，不启动网络服务或环回代理。保留 `croft-gdb-mi` 的 `arm-none-eabi-gdb` 和系统 GDB 模式，其配置不接收 J-Link USB 参数。

### 2.2 最小变更与依赖方向

第一阶段保留 SSI 对调试 crate 的现有依赖，避免同时拆仓和改协议。让 `lib.rs` 公开窄接口，`Session` 不暴露给烧录器。调试 crate 不反向依赖 SSI。更晚若有第三个调用方再将目标访问层提取到共享 crate。

| 拟议文件或现有位置 | 责任与改动 |
|---|---|
| `croft-cortex-m3-debug/src/target/spec.rs` | 连接形态、规范化、端点标签、错误类型。与 Clap 和 DAP 解耦 |
| `target/lease.rs` | 枚举快照、设备身份、进程锁、板卡资源锁 |
| `target/link.rs`、`target/rsp.rs` | 定义面向操作的接口。复用现有 `src/rsp.rs`，由适配器翻译协议 |
| `src/jlink/{enumerate,usbfs,command,stream}.rs` | Linux USB、探针能力、包边界、SWD 原始位流，不感知 ELF 或 Flash |
| `src/arm/{swd,dp,mem_ap,cm3,fpb,dwt}.rs` | 单核 ADIv5、核状态、比较器、本次会话拥有的资源 |
| `src/flash_target.rs` | 保留当前 FlashTarget 公共语义，提供受限寄存器与 RAM 执行能力 |
| `src/session.rs`、`session/{breakpoints,frames}.rs`、`lib.rs` | 移走 RSP 字符串、直接读写 lost 字段、停止包解析和 XML 依赖 |
| `ssi-flash-gdb-download/src/{main,request,download,lib}.rs` | 连接参数、计划、日志、读区域入口、报告、取消与收尾 |
| `ssi.rs`、`uart.rs`、`sfc.rs`、`ram_loader.rs` | 区分 DR 窗口、UART 窗口、SFC 映射、普通 RAM 的访问效果 |
| `croft-software-lang/src/dap/configs/resolve.rs`、`src/app/debugger/launch.rs` | 识别调试字段、选择 UI、任务调度。若目标分支已有 WriteFlash，仅扩展其白名单和运行器 |

特性链为 Croft `jlink-usb` → M3 crate `jlink-usb` → Linux 专用依赖；SSI 的同名特性转发到 M3。Croft 默认特性启用 `cortex-m3-debug` 与 `jlink-usb`。TCP-only 构建用 `--no-default-features --features cortex-m3-debug` 继续可用。CLI 的 `cli` 特性和 USB 特性分开，Croft 直调库不需要拉入 Clap。构建未启用 USB 时明确提示缺少特性，绝不回退 TCP。

### 2.3 目标接口契约

```rust
// 设计签名，省略业务类型定义。接口不暴露裸 RSP 命令。
enum TargetSpec {
    GdbServer { host: String, port: u16 },
    JlinkUsb { selector: Selector, speed_khz: u16 },
}
enum Selector { Auto, Index(usize), Serial(String), PortPath(String) }
enum Peer {
    Tcp { configured: String, connected: std::net::SocketAddr },
    Usb { serial: Option<String>, path: String, interface: u8, pid: u16 },
}
enum TargetLink { Rsp(RspBackend), JlinkSwd(JlinkSwdBackend) }
enum AccessClass { Ram, Code, CoreDebug, SsiDr, UartShadow, SfcWindow, Mmio }
enum RunMode { Continue, Step { mask_interrupts: bool } }
enum StopCause { Breakpoint, Data, Step, Pause, VectorCatch, Fault, Reset, Unknown }
enum CloseAction { ProtocolDetach, KeepHalted, Resume, RestoreInitial, CloseOnly }

trait TargetIo {
    fn info(&self) -> &TargetInfo;
    fn read(&mut self, op: Access, dst: &mut [u8], ctx: &OpCtx) -> Result<()>;
    fn write(&mut self, op: Access, src: &[u8], ctx: &OpCtx) -> Result<()>;
    fn flush(&mut self, ctx: &OpCtx) -> Result<()>;
    fn registers(&mut self, ctx: &OpCtx) -> Result<RegisterSet>;
    fn set_reg(&mut self, reg: Reg, value: u32, ctx: &OpCtx) -> Result<()>;
    fn run(&mut self, mode: RunMode, ctx: &OpCtx) -> Result<RunId>;
    fn interrupt(&mut self, ctx: &OpCtx) -> Result<()>;
    fn poll(&mut self, ctx: &OpCtx) -> Result<Option<StopEvent>>;
    fn install(&mut self, spec: PointSpec, ctx: &OpCtx) -> Result<PointHandle>;
    fn remove(&mut self, handle: PointHandle, ctx: &OpCtx) -> Result<()>;
    fn close(&mut self, action: CloseAction, ctx: &OpCtx) -> Result<CloseReport>;
}
```

- `Access` 必须描述地址、访问宽度、递增策略和访问类别。长度由切片提供。只有内部受信代码能创建 CoreDebug 和特定外设的写授权。
- `OpCtx` 包含单调绝对截止时间、取消标记、操作号和授权。复合操作共享总时间预算，每次重试不重新计满。
- `TargetInfo` 含真实 Peer、CPUID、可选 DPIDR/AP IDR、寄存器集合、内存图来源、能力和约束。TCP 无法查询的硬件信息填未知，不伪造探针 SN。
- `StopEvent` 含运行代次、主因、全部证据、PC、可选命中槽、有效地址来源。保留原始 DFSR 或 RSP 停止包供诊断。RSP `S05` 不单凭信号推断具体原因。
- 单连接单所有者，所有探针命令串行。UI 通过有界队列送命令，暂停与取消优先于后续批处理。一次只能有一个未完成的 USB 命令或 RSP 请求。持锁线程退出前必须完成或明确放弃清理。

### 2.4 对照本次上传代码的重构检查点

| 位置 | 当前耦合 | 验收条件 |
|---|---|---|
| `lib.rs:20–118` | FlashTarget 持有 rsp::Client，peer、packet_size 分别返回 SocketAddr 和 RSP 限制 | 内部换为 TargetLink，保留公开 TCP 构造函数，新增通用 Peer 和分离的能力上限 |
| `lib.rs:125–169` | exec_ram_stub 直接调用 P、run、poll、interrupt | 移入受控执行器，核对停止点和超时，见 7.4 |
| `session.rs:73–204,457–656` | 默认内存区域、load_image 的参数为 Client、字段白名单、连接和加载 | 修改 load_image 接口，先解析连接类型，再计算默认加载策略和内存图 |
| `rsp.rs:519–561` | qSupported、no-ack、?、target.xml、CPUID、vCont | 全部留在 RSP 适配器。当前 Session 未利用 init 返回的 memory-map 支持位，不假设已自动读取 |
| `session.rs:324–390,779–795`，`session/breakpoints.rs:150,472–475` | Z/z、临时 Z1、CLI 与 DAP 观察点同步 | 改为句柄，保留已安装点和多来源所有权 |
| `session.rs:741–748,965–1005` | configurationDone 后可能继续；写内存拼 M 包 | 保留执行时序、64 B 非执行 RAM 限制和 DAP r0–r12 写限制 |
| `session/gdb.rs:514,1474–1508` | monitor version、写寄存器、标量 RAM 写、直接设置 lost | USB 返回探针版本；控制台与 DAP 共用授权，保留各自已有写入范围 |
| `session.rs:1054–1198`、`session/frames.rs:108`、`lib.rs:247` | 解析停止包、word、D、lost | 统一停止事件、故障快照、连接健康状态和关闭策略 |
| `croft-gdb-mi/src/lib.rs:814–956` | 外部 GDB 用 -target-select remote、CPUID、-target-download | 保持独立。拒绝 USB 字段，避免误以为外部 GNU GDB 也直接驱动 USB |

**RSP 保真清单**。`rsp.rs:61–132` 的 read32 / write32 是对齐单包 m/M，read_words 是连续单包，write_words 走 write_single_packet。`rsp.rs:280–326,378–442` 的 X 二进制写按转义后长度规划，连续内存单块上限 14 KiB，特殊字节 #、$、*、} 需要转义。对端空响应才能作为不支持 X 的证据，E01、超时与断线不得改用 M 重写。包太小时可在发送前选择 M。保留 RSP 的 PacketSize 协商，USB 上分别报告 CF 位数、IN/OUT 大小和操作窗口，不返回伪造 PacketSize。

第一笔改动只做 RSP 包装。冻结相同固件和 Mock 下的请求顺序、返回结果、权限拒绝和清理轨迹，验证通过才引入 USB。

## 3. 连接参数、自动发现与多探针

### 3.1 首选配置

以下是**拟议**的同一份 `.croft/launch.json`。N20 示例以 eSRAM 为执行区，故意不开放普通 MMIO。实际 ELF 若位于其他区域，按链接脚本和板卡资料补充准确范围。烧录配置由 Flash 任务处理，不进入 DAP 调试会话。

```json
{
  "version": "0.2.0",
  "configurations": [
    {
      "name": "N20 / USB 自动",
      "type": "cortex-m3",
      "request": "attach",
      "program": "${workspaceFolder}/rtthread.elf",
      "jlink": true,
      "loadOnAttach": false,
      "allowMemoryWrite": false,
      "swdSpeedKhz": 1000,
      "memoryRegions": [
        {"start":"0x20000000","length":"0x80000","kind":"ram","executable":true}
      ]
    },
    {
      "name": "N20 / USB 第 2 台 / 下载 RAM 并停在入口",
      "type": "cortex-m3",
      "request": "attach",
      "program": "${workspaceFolder}/rtthread.elf",
      "jlinkIndex": 1,
      "loadOnAttach": true,
      "allowMemoryWrite": true,
      "stopAtEntry": true,
      "breakpointMode": "softwareRam",
      "allowSoftwareBreakpoints": true,
      "swdSpeedKhz": 4000,
      "memoryRegions": [
        {"start":"0x20000000","length":"0x80000","kind":"ram","executable":true}
      ]
    },
    {
      "name": "N20 / 远程调试",
      "type": "cortex-m3",
      "request": "attach",
      "program": "${workspaceFolder}/rtthread.elf",
      "loadOnAttach": false,
      "target": "192.168.70.53:2331"
    },
    {
      "name": "N20 / USB 烧录",
      "type": "write-flash",
      "request": "launch",
      "chip": "n20",
      "jlink-serial": "000059601234",
      "swd-speed": 4000,
      "bin": "${workspaceFolder}/rtthread.bin",
      "flash-addr": "0x0"
    },
    {
      "name": "N20 / 远程烧录",
      "type": "write-flash",
      "request": "launch",
      "chip": "n20",
      "gdb-server": "192.168.70.53:2331",
      "bin": "${workspaceFolder}/rtthread.bin",
      "flash-addr": "0x0"
    }
  ]
}
```

USB 允许只给 `jlinkSerial` 或 `jlinkIndex`，隐式选择 USB。也允许显式 `jlink: true` 配合其中一个。SN 用字符串。调试配置使用 camelCase，Flash 配置保留原稿与 CLI 对应的 kebab-case。若已有分支对同一字段支持别名，解析时拒绝同义字段重复。`swdSpeedKhz` 单独出现不改变连接类型。

**不默认接管 `jlink:1` 这样的字符串。** 原有主机名完全可能叫 jlink。强行解释成索引会把旧 TCP 请求发到本地板卡。首版明确使用独立 USB 字段。以后可增加无歧义的 `jlink://index/1` 与 `jlink://serial/000059601234`，该扩展不影响首版验收。CLI 的 `--gdb-server` 始终接受原格式。

#### 3.1.1 必须区分连接、加载和运行

| 入口 | 用户当前源码行为 | 迁移策略 |
|---|---|---|
| 原生 Cortex-M3 TCP | `loadOnAttach` 缺省 true，`stopAtEntry` 缺省 true；只有加载且不要求停入口，才在 configurationDone 后继续 | TCP 缺省不变。保留 `tests/load.py`，示例明确 false 以保护现场 |
| 原生 Cortex-M3 USB | 新增 | 与 TCP 相同缺省：`loadOnAttach=true`、`stopAtEntry=true`、`allowMemoryWrite` 默认允许；`memoryRegions` 共用默认区间。纯连接显式配置 `loadOnAttach=false`。多台探针仍需明确选择 |
| ARM GDB/MI | ARM 默认下载，优先读取 stopOnEntry，其次 stopAtEntry。通过 GDB 下载，超时 60 秒，按需要设置 SP/PC | 仍由 GNU GDB 连接远端。不要把 jlink 字段传给 MI。UI 缺省时不能擅自生成 stopOnEntry=false |
| SSI | 无需 ELF。以 NOR 操作计划和 Loader 授权决定写入 | 不套用 DAP 的 loadOnAttach，绝不把 bin 当作 ELF 入口运行 |

原生 `load_image` 已在写前检查各段范围，只下发文件中有数据的部分，按段抽样回读首尾各至多 16 字节，有初始 SP 时写 SP，PC 取 ELF 入口清 bit0。**移植时要把 SP、入口、段重叠、溢出、写权限和所有目标范围的检查移至首笔写入之前**。不擅自清 BSS，不混用文件大小与段内存大小；未提供初始 SP 时明确记录保持原值。建议 USB 首发增加全量回读选项。中途失败时保留已写段列表、保持停机，禁止自动继续。`stopAtEntry=false` 只允许 DAP 安装完断点后继续，纯连接不改 PC/SP。

0.3.0 集成层只能作参考。核对主工程是否把字段放在 extra、是否过早强制要求 target、是否在 launch 侧合成默认值。USB 目标缺少 target 是合法输入。`stopOnEntry` 和 `stopAtEntry` 同时给出且不一致时应在 UI 处报错。检查 `tests/load.py`、`replay.py`、`advanced.py` 和控制台测试中的日志与请求顺序。

### 3.2 SSI 命令行

```bash
# 只列探针，不访问目标，不要求 --bin
ssi-flash-gdb-download --list-jlink
ssi-flash-gdb-download --list-jlink --json

# 单台自动，导出从 0 开始的 4 KiB
ssi-flash-gdb-download --jlink --dump-flash backup.bin --size 4096

# 第 2 台，2 线 NOR，25 MHz 固定 APB。两项均不改变 SWD 时钟
ssi-flash-gdb-download --jlink-index 1 --swd-speed 4000 --2line --25mhz --dump-flash n20.bin

# 固定序列号。此命令会写 Flash，执行前核对板卡、范围、镜像和写授权
ssi-flash-gdb-download --jlink-serial 000059601234 --chip n20 --bin rtthread.bin --flash-addr 0x0

# 保留原有远程方式
ssi-flash-gdb-download --gdb-server 192.168.70.53:2331 --dump-flash remote.bin
```

解析顺序如下。

1. `--list-jlink` 在镜像准备、写权限、连接默认值之前执行。允许 `--json`。列举成功且设备为零返回 0 和空数组。枚举失败返回 1。与写入、导出、控制器或连接参数混用返回 2。
2. `main.rs:106` 原本给 `gdb_server: String` 设置 Clap 默认值。改成 `Option<String>` 或使用 ValueSource 识别显式输入。先检查用户显式参数互斥，再把旧默认注入 TCP 分支。否则所有 USB 请求都会与默认 TCP 地址冲突。
3. 显式 TCP 与任何 USB 选择、速度字段冲突。索引、SN、物理端口三选一。拒绝负数、小数、超出 usize、空 SN、布尔 false 与选择字段并存。检查速度后才转 u16。首版配置范围 100–50000 kHz，另受探针和板级上限约束。
4. `request.rs:610` 的 `parse_gdb_server` 继续处理原有 IPv4/主机名及端口，对 IPv6 的现有拒绝测试保留。调试端原有 TCP 解析行为保持独立，不能因为共享结构而收窄。
5. 参数组合错误沿用退出码 2。连接、探针越界、忙碌、权限、硬件、验证错误沿用 1。取消沿用 130。错误同时提供稳定的机器错误码。

### 3.3 枚举快照与身份

建议在 Croft 命令面板添加“列出 J-Link”“选择 J-Link”“复制当前探针序列号”。打开选择器时显示索引、产品、SN 和端口，灰显不可访问项并注明原因。只有显式选“保存到配置”才把选择写为 SN，避免一次性序号永久绑定。独立调试器可提供 `croft-cortex-m3-debug --list-jlink --json` 子命令，由 `src/main.rs` 在进入 stdio DAP 前分流。DAP 会话期间 stdout 只能输出协议帧，枚举日志不能混入。

上传版 `session/gdb.rs:1790` 的 `info target` 已显示符号文件、入口和内存区域。增补 transport、配置与实际 Peer、CPUID、SWD 速度、VTref 和当前授权。`monitor version` 继续遵守 `allowMonitor`，USB 返回已缓存的探针版本。不要将其他 monitor 字符串透传成任意 USB 命令。

- 从 USB 描述符枚举设备，不在列表操作中声称接口或设置速度。先按物理设备合并接口。列出 `index, serial, product, vid, pid, bus, address, portPath, interface, access, snapshotId`。无权限、序列号不可读等状态保留在列表中。未尝试 claim 时不承诺设备空闲。
- 按总线号和物理端口链的数值分段排序，接口号作为次序，缺端口信息时回退 bus/address。只对本次快照保证顺序。热插拔、重启、更换集线器均可能改变序号。端口链也不等于永久身份。
- SN 原样保留前导零。空值、全零或重复 SN 不作唯一身份。用户输入完全匹配优先；若后续增加宽松十进制别名，必须唯一且展示原值。使用冲突的 SN 时只能再以明确端口或当前快照索引选择。
- UI 显示“第 2 台 · index 1 · SN … · USB 1-2.4”。选择后传递不可变身份票据。适配器复查快照，禁止以旧索引再次解析另一台。自动发现遇到候选不完整时也应要求选择，不静默筛掉权限不足的设备。
- CLI 单次命令中的 `--jlink-index` 针对本次枚举。自动化可再传 `--expect-jlink-serial` 作一致性断言，或传 `--expect-snapshot`；两者均不参与选择。长期工位首选 SN，必要时加板卡唯一 ID。仅 CPUID 和 JEDEC ID 无法证明是哪块 N20。
- 对 USB 打开后的设备重新核验 VID/PID、描述符、SN、总线、端口及枚举代次。设备节点被复用或快照变化即返回 `ProbeChanged`。若两台无 SN 的同型号设备在选择前后已不可区分，禁止无人值守擦写。

```json
{
  "snapshotId": "example-7",
  "devices": [
    {"index":0,"serial":"000059601234","product":"J-Link","vid":"1366","pid":"0101","bus":1,"address":6,"portPath":"1-2.2","interface":0,"access":"unclaimed"},
    {"index":1,"serial":"000059601235","product":"J-Link","vid":"1366","pid":"1059","bus":1,"address":8,"portPath":"1-2.4","interface":2,"access":"unclaimed"}
  ]
}
```

### 3.4 资源锁和切换

```mermaid
sequenceDiagram
    participant UI as Croft 或 CLI
    participant L as 设备选择与锁
    participant P as J-Link
    participant T as N20
    UI->>L: 显式选择 USB 与选择条件
    L->>L: 枚举快照并解析身份
    alt 多台且未指定
        L-->>UI: 返回候选，等待选择
        UI->>L: 身份票据及快照代次
    end
    L->>L: 锁定物理设备并复查
    L->>P: 打开并独占调试接口
    P-->>L: 能力、VTref 与接口
    L->>T: SWD 识别 DP、AP 与 CPUID
    T-->>L: 目标证据
    L-->>UI: 已绑定的 Peer 与能力
    UI->>L: 调试或独占 Flash 作业
    L->>L: 检查收尾结果并释放接口与锁
```

- USB 锁以规范化物理路径为主，唯一 SN 作附加锁。所有入口按相同顺序获取锁，防止 SN 与 index 绕过互斥。跨进程建议使用本机运行目录下的文件锁，目录所有者和权限受控，拒绝符号链接；不同用户最终由 USB 接口独占保护。锁文件存在不代表仍占用。
- 同一目标同时接入不同探针、远程 Server 与本地 USB 时，USB 锁不能单独解决冲突。允许板级配置 `targetResourceId`，对该资源追加互斥。跨主机须由工位调度器统一租约或现场互斥，不能宣称仅凭 TCP 地址和 USB SN 就能自动识别同板。
- Croft 在调试期间触发烧录，默认返回 Busy 并定位到现有会话。可显式选择“结束调试后烧录”，等待断点清理、停机结果及租约释放，复核原目标再重新打开。烧录后另行启动调试，清空旧栈帧、断点快照和 ELF 缓存。不同设备独立并行。
- 拔出后立即使租约代次失效。禁止自动续写、自动切换第 0 台或重试另一后端。

## 4. USB 与 J-Link 协议移植

### 4.1 平台策略

首版保留原方案的 Linux `sysfs + usbfs`，把必要的 unsafe 限制在单个 ABI 模块。原因是能用已有 libc，适合离线工作区。不能由此推出整个 Croft 必然静态链接。若项目接受新增依赖，可将 nusb 作为替代 USB 实现，其余层不变。probe-rs 0.32.0 使用 nusb，移植的是命令和语义，底层 API 不能直接照抄。

1. 扫描 `/sys/bus/usb/devices`。仅使用当前激活配置，解析描述符时检查长度、边界、端点方向和备用设置。拒绝零长度、重复或越界。允许读取 sysfs 的设备链接，验证最终落在 USB 设备树中。
2. VID 要等于 `0x1366`。旧 PID 为 `0101/0102/0103/0104/0105/0107/0108`，均按十六进制。新 PID 按固定版本源码检查 `(pid & 0x1000) != 0 && (pid & 0x0030) != 0`。`0x1008` 拒绝，`0x1059` 进入候选。这个规则只做初筛。
3. 接口 class、subclass、protocol 均为 `0xff`。恰好两个 Bulk 端点，各一个 IN、OUT。不要写死端点号。多个符合条件的接口或 alt setting 不擅自挑选。首版只支持可确认的当前设置。禁止重设整机 USB 配置、抢占 CDC/HID 或主动断开其他驱动。
4. 以读写和 close-on-exec 打开 `/dev/bus/usb/BBB/DDD`，对已打开描述符执行身份复核，claim 精确接口；失败时按权限、占用或消失分类。使用系统 UAPI 对照 `usbdevfs_bulktransfer` 大小、指针宽度和 ioctl 编号。分平台编译断言，避免硬编码其他 ABI 的常量。
5. IN/OUT 最大包长分别保存。每个操作有毫秒超时，非零剩余时间向上取整至少 1 ms；到期直接退出，避免用 0 表示无限等待。同步 ioctl 只在工作线程执行。批量任务在包间检查取消。释放接口使用显式 close，Drop 仅兜底。

**Linux 权限模板**，以本机已确认 PID 为例。管理员先创建授权组。规则作用于设备节点，不能隔离复合设备里每个接口。不要在通用系统上默认给所有用户开放调试设备。

```text
SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", ATTR{idVendor}=="1366", ATTR{idProduct}=="0101", GROUP="croft-debug", MODE="0660"
```

### 4.2 指令及能力表

以附录固定版本为参考。除单字节外，字段按小端编码。命令串行；表中无回复的命令不得自行读一个“成功字节”。

| 指令 | OUT | IN | 门槛与校验 |
|---|---|---|---|
| GET_CAPS | E8 | 4 B | 先读基础能力 |
| GET_CAPS_EX | ED | 32 B | bit 31。检查已知公共位一致，保留未知位供诊断 |
| VERSION | 01 | u16 长度，随后字符串 | 长度上限例如 4096，首个 NUL 截断，日志转义 |
| GET_HW_VERSION | F0 | 4 B | bit 1，仅代表读取硬件版本 |
| GET_MAX_MEM_BLOCK | D4 | 4 B | **bit 11**。结合固件限制和本地主机上限使用 |
| GET_SPEEDS | C0 | 6 B | bit 9；u32 基频 Hz，u16 最小分频，零值报错 |
| GET_STATE | 07 | 8 B | 前 2 字节为 VTref mV。其余原样保留 |
| SELECT_IF 查询 | C7 FF | 4 B | bit 17；返回掩码要含 bit 1 |
| SELECT_IF SWD | C7 01 | 4 B | 返回原接口编号，切换后重新设速 |
| SET_SPEED | 05 LL HH | 无 | 固定 kHz，禁用 0 和 FFFF |
| SWD I/O | CF 00 LL HH + dir + out | 采样 + 1 B 状态 | 选择 SWD 后使用。状态不依赖硬件版本位 |
| 拉低/释放 nRESET | DC / DD | 无 | 板卡接线和复位策略允许时才执行；释放是高阻，不能假设引脚接通 |

**握手顺序**：打开 → E8 → 可选 ED → 版本、能力与安全上限 → 07 → C7 FF → C7 01 → 速度信息与 05 → SWD 同步 → DP 上电 → AP 识别 → CPUID → 目标状态。缺少 bit 17 或 SWD 能力直接拒绝。不要使用 JTAG 命令回退。不发探针供电指令。`0xCF` 在原实现中虽名为 HwJtag3，此处只使用 SWD 模式。

速度建议首连 1000 kHz，完成识别后按用户要求提升，例如 4000 kHz，随后重复读 DPIDR 和 CPUID。速度上限取板级上限、探针上限和实现上限的最小值。显式请求超限应报错或经明确授权降速，记录 requested / configured 两个值。只在未开始修改目标的识别阶段自动降速。VTref 阈值由板级配置给出；1200 mV 只是原稿建议，不能作为所有探针和目标的通用门槛。对未知、为零或低于允许范围的读数，默认拒绝主动控制。

### 4.3 位流与 USB 边界

令 B 为有效 SWCLK 数，N = ceil(B / 8)。B 取 1–65535。请求大小 `4 + 2N`，回复大小 `N + 1`。方向平面和数据平面均 LSB-first。方向 1 为探针驱动，0 为释放采样。输入阶段的发送值与最后一字节无效高位清零。接收只保留 B 位。状态非零时整次结果不得交给 SWD 解码器。

```text
测试向量 A   8 位纯输出 0xA5
OUT          CF 00 08 00 FF A5
IN           xx 00
测试向量 B   9 位，前 8 位输出 0xA5，第 9 位输入
OUT          CF 00 09 00 FF 00 A5 00
IN           xx 01 00
```

以上是编解码器测试向量，不能独立作为完整的线上 DP 访问。若输出总预算为 M 字节，则 `Bmax = min(65535, 8 × floor((M − 4) / 2))`。M 小于 6 直接拒绝，先校验再减法。另计主机 IN 限制、固件兼容表和空闲周期。未提供 D4 时先采用可配置的保守上限，例如 1024 字节，在已验证的硬件上逐步放宽。该默认值属于本方案。上游对无 D4 的默认值、个别 JTAG 长度限制均不能当作所有 SWD 固件的验证结果。

- OUT 短写后命令可能已部分接受，不继续发送剩余部分，不从头重放。标为传输失步并关闭。
- IN 不足时在同一截止时间内累积，重复零字节、额外未知数据、超限或失联判错。没有后续命令在途。
- 上游 `JLink::read` 对**预期接收长度**恰好为 IN 最大包长整数倍时分配额外 1 字节的接收空间，完成条件仍为预期长度。移植时结合 usbfs 实测 ZLP 和短包行为，不能再无条件发起一次额外读。未知多余字节默认记录并使会话失步，例外需有固件证据。
- 例如 MPS=64，N=30 时 OUT 为 64、IN 为 31；N=63 时 OUT 为 130、IN 为 64。两者不是同一问题。加 1 bit 未必改变 N，更不能用来修复 USB framing。若具体固件存在 OUT 边界问题，仅允许规划器在合法事务边界改分组。
- EPIPE 的清 halt 只能复原端点状态，不证明探针命令、DP 或 Flash 作业可重放。遇到写结果未知，先封锁后续写入。

## 5. ADIv5、SWD 与 MEM-AP

### 5.1 状态机与电气时序

只支持单目标 SWD，首版不支持 multidrop、TARGETSEL、JTAG TAP、IR/DR 或链式扫描。SWJ 切换序列只用于让端口进入 SWD。

1. 主机驱动至少 50 个高电平周期，建议 56。LSB-first 输出 16 位 `0xE79E`，再输出 56 个高周期和 8 个低空闲周期。对要求其他唤醒流程的目标明确报不支持。
2. 第一笔识别读 DP DPIDR。输出请求 `0xA5`。起始位 1，APnDP、RnW、A2、A3、四位异或校验、Stop=0、Park=1。地址只取寄存器字节偏移 bit 2、3。读写数据为 32 位小端位序加一位偶校验。
3. 默认 turnaround=1。请求后主机释放 SWDIO，目标返回 3 位 ACK。按 LSB-first 归一化后 OK=1、WAIT=2、FAULT=4。读 OK 时继续采 32 位数据和 parity，再换向；写 OK 时先换向，后输出数据和 parity。双方换向周期均须按协议释放，不能由主机强驱动高电平。
4. 默认成功帧共 46 周期，索引从 0 起。请求 0–7，换向 8，ACK 9–11。读数据 12–43、校验 44、换向 45。写换向 12、数据 13–44、校验 45。空闲周期另计。不要将失败 ACK 的数据阶段无条件当成有效负载。
5. 首次有效识别后按 DP 版本清既有粘滞位，常用 ABORT `0x1E`。无 ACK、线路全 1 或全 0 时先检查接线、时钟、VTref 与线路同步；不要反复盲发 ABORT。写 CTRL/STAT 请求调试和系统电源，REQ 掩码 `0x50000000`。轮询 `(value & 0xA0000000) == 0xA0000000`，必要时另验 REQ；不可用全四位掩码与仅含 ACK 的值直接比较。
6. 读 AP IDR 前设置 SELECT 的 APSEL、APBANKSEL=0xF 和正确 DPBANKSEL。通过 RDBUFF 取得有效值。验证 MEM-AP 类别、支持的 AHB 类型、CSW 可用性及访问宽度。优先使用板级 APSEL，否则有界扫描 0–7。找到多个可用 M3 时停止并要求板级指定。首版不把 AP0 当作强制条件。
7. 经候选 AP 读取 `0xE000ED00`，校验 `(cpuid & 0xFF00FFF0) == 0x4100C230`。先确认核心，再允许写 DHCSR 或板级时钟。该条件只证明 Cortex-M3，不能证明 N20、Flash 型号或工位身份。

### 5.2 WAIT、FAULT 和完成语义

**实现首版的难点是提前发出的位流。** `0xCF` 返回 ACK 前，同一包的后续 SWCLK 已经发生。首个 WAIT 的位置不等于最后成功写入的地址。

| 状态 | 必须执行 | 禁止行为 |
|---|---|---|
| OK | 校验原始命令状态、读 parity、posted 管线归属，写入后做完成检查 | 单凭 USB 成功就累计已写字节 |
| 单笔 WAIT | 仅在能证明请求未被接受且事务边界清晰时重试该笔，逐步增加空闲周期。时间与次数双限 | 超时后永久重试，或重发之前已接受的命令 |
| FAULT | 可行时先记录 CTRL/STAT、APSEL、失败操作；按协议清粘滞状态并重新验证 | 清错后默认从失败偏移续写 |
| parity、非法 ACK | 中止当前事务，丢弃不可信结果，标记 SELECT、CSW、TAR 和 posted 状态无效 | 自动重读可能带出队或读清副作用的寄存器 |
| USB 短写、超时、热拔 | 区分未发出、已发出未确认、已确认未验证。失联后停止所有访问 | 换端口继续执行、自动重发擦除或页编程 |

**阶段 A** 使用可验证的单事务基线。明确读取或配置 DP 的 ORUNDETECT，并将 WAIT/FAULT 的数据阶段和换向规则编码进序列生成器。当未启用 overrun detection 时，WAIT/FAULT 不具有与 OK 相同的数据阶段。对风险操作，先验证探针能否跨 USB 命令保持 SWDIO 方向和 SWCLK 暂停，若可行则分请求/ACK 与后段发送；否则仅采用经该硬件验证的完整序列。能力未知时禁用依赖该行为的写操作。

**阶段 B** 优先批处理普通 RAM。只有正确处理 ORUNDETECT、粘滞错、posted read 与写完成的探针组合才开放加速。对有副作用访问，先保留串行基线。WAIT 建议最大 64 次，先少量短空闲，再指数退避并设上限。总超时优先。录制 OK、WAIT 后 FAULT、错误 parity、尾部 RDBUFF 失败等轨迹逐一测试。

### 5.3 连续读写规划器

- SELECT 缓存键至少含 DP 实例、APSEL、APBANKSEL、DPBANKSEL。CSW、TAR、posted 状态按 AP 隔离。复位、线重同步、电源切换、失步及不确定错误后全部失效。CSW 只改允许字段并读回验证，不假定支持 8/16 位或 packed 模式。
- 连续字访问按 `min(剩余字数, (1024 - (addr & 0x3ff))/4, 位流容量, 区域剩余字数, 调用方窗口上限)` 分块。每跨 1 KiB 显式重写 TAR。对齐和长度先以 u64 校验，空块不发请求。例：从 `0x200003FC` 读 3 字，首段 1 字，下一段 2 字。
- AP 读返回的是前一笔 AP 结果。单字访问等于 AP 读请求再读 DP.RDBUFF。连续 3 字读依次得到无效旧值、W0、W1，最后 RDBUFF 得 W2。在改变 AP、执行其他操作或交付结果前排空流水线。每个返回值保留对应的逻辑地址，不能按其所在帧编号直接计数。
- AP 写接受后可能延迟报错。批尾插入 DP.RDBUFF 完成屏障，必要时检查 CTRL/STAT 粘滞错误。向外设发起启动、擦写或执行核心前必须先完成前序写。DP 完成不代表 NOR WIP 已清。
- 普通小端 RAM 非对齐头尾使用真实支持的 8/16 位访问，数据按地址所在字节通道摆放。仅在独占且无副作用的普通 RAM 才允许经批准的读改写。外设禁止通过扩大读取、拆分或读改写模拟所需宽度。
- 每批记录首地址、字数、ACK 图、确认前缀、未确认区间和耗时。已确认且读回一致的 RAM 可跳过。结果未知时 RAM 只能在目标未运行、工作区仍独占且重新确认身份后比对重建。Flash、FIFO、UART 不能套用该规则。

**容量计算样例**：M=1024 时最多容纳 4080 个有效位。按 46 周期/成功事务，不含空闲及 SELECT、CSW、TAR、屏障，最多 88 个事务。1 KiB 有 256 个字，读还要一次 RDBUFF，理想下限已经是 3 个 CF 命令。若为提高可靠性拆分 ACK，实际更多。64 KiB 是 Loader 数据缓冲上限，和单个 USB 包大小无直接关系。

## 6. Cortex-M3 调试语义

### 6.1 连接、状态快照、运行和暂停

| 寄存器 | 地址 | 使用规则 |
|---|---|---|
| CPUID / AIRCR | `0xE000ED00 / 0xE000ED0C` | 核心校验。系统复位需显式许可，使用 VECTKEY 并保留必要分组位 |
| DFSR | `0xE000ED30` | HALTED、BKPT、DWTTRAP、VCATCH、EXTERNAL。记录后按 W1C 清记录过的位 |
| DHCSR | `0xE000EDF0` | 写 key `0xA05F0000`，只写明确的控制位。检查 S_REGRDY、S_HALT、S_SLEEP、S_LOCKUP、S_RESET_ST |
| DCRSR / DCRDR | `0xE000EDF4 / 0xE000EDF8` | 停机后传输寄存器，每次等待完成 |
| DEMCR | `0xE000EDFC` | 快照与按位更新 TRCENA、复位和故障捕获位，仅恢复会话改过的位 |
| FPB / DWT | `0xE0002000 / 0xE0001000` | 分别探测版本和槽位，禁止覆盖原有槽 |

拟议 USB attach 默认先记录核原状态，再停机。若不允许干预运行目标，可用 `requireHalted` 策略在核运行时拒绝。USB 纯连接（loadOnAttach=false）不复位、不下载 ELF、不更改 PC；首次停在当前指令，不能承诺 main 入口。RSP 继续使用已有的停机检查。捕获初始 DFSR、xPSR、PC 和复位证据后，才清除本次已处理的状态。S_RESET_ST 等有读取副作用的位只由工作线程采样和累计。

1. 读寄存器：写 DCRSR 选择器，等 S_REGRDY 后读 DCRDR。写寄存器：写 DCRDR，再写 DCRSR 的 REGWnR 和选择器，等 S_REGRDY。每笔传输有截止时间，不把 19 笔无条件拼接后假定全部成功。
2. 核寄存器号 0–12、13 SP、14 LR、15 PC、16 xPSR、17 MSP、18 PSP、20 为特殊寄存器组合。区分当前 SP 与 MSP/PSP，避免恢复时互相覆盖。RAM 加载和 Flash 执行通过各自受控事务写执行现场。
3. 单步前确认 S_HALT。在 C_HALT 仍为 1 时设置所需 C_MASKINTS，随后保持掩码值、置 C_STEP 并解除 C_HALT。确认重新停机后，在停机状态恢复原掩码。普通继续明确清 C_STEP。屏蔽中断会改变实时行为，默认尊重当前状态，策略可选。
4. 指令完成可能快于首次轮询。运行前先清已消费的旧证据，生成 run_id。接受同代的快速重新停机，不强制先观察到一次 S_HALT=0。若没有新证据且指令为自跳转，不以 PC 是否变化作唯一判断。暂停与自然停止竞态合并为一个事件。
5. 运行时仅做有界轮询。建议 4–8 ms 起步，空闲渐增，暂停请求抢占下一批。单步超时后尝试停机并核实，未确认停机时禁止寄存器写、断点恢复和 Loader 重入。
6. USB 默认建议在普通调试 detach 后按初始状态恢复，前提是资源已清理、无复位和未决异常。初态未知、RAM 被覆盖、Fault 或收尾异常时保持停机并报告。Flash 成功后要求保持停机。RSP 保留 protocol / closeOnly 的原约定，特别核实 Server 收到 D 或 TCP 断开后的行为。

### 6.2 断点与观察点

**FPB**：先读 FP_CTRL 版本，按实测版本解释 NUM_CODE。v1 代码比较器数为 `((ctrl >> 4) & 0xf) | (((ctrl >> 12) & 7) << 4)`。只分配未占用的代码槽，使用 KEY 和 ENABLE，读回确认。按 Thumb 指令起点清 bit0，低/高半字分别用 REPLACE 1/2，地址掩码 `0x1ffffffc`。v1 不能把 `0x20000000` 的高位截去后写进比较器。未知版本拒绝设置并保留其他调试功能。

**N20 eSRAM 软件断点**：必须同时满足可执行 RAM、固件比对通过、用户显式启用及写门禁。要求 `writes_enabled()` 为真、`allowSoftwareBreakpoints: true`、`breakpointMode: "softwareRam"` 的既有路径。建议后续增加混合模式，但只在明确授权时按区域选择。原有 `allowMemoryWrite` 不授予修改指令权限。

- 保存首半字、原指令长度、映像指纹和目标代次。Thumb-2 只替换指令起始半字为 `0xBE00`，不在第二半字设点。原本就是 BKPT 时不冒认所有权。写后回读。
- 反汇编、在线 ELF 比对、Step Over 识别走逻辑视图。只有原始字节仍等于本会话补丁时才覆盖回原字节。物理读与清理使用真实值。被固件自修改时报告冲突，禁止盲目写回。
- 继续、条件不成立、日志断点自动继续及单步统一使用“移除当前点 → 执行一条 → 恢复点 → 决定是否继续”。保留临时点所有权，恢复失败即阻止运行。用户中断、另一断点、DWT 或 Fault 命中优先，不自动越过。不能对所有 BKPT 一律 PC+2。
- 上传版的临时点逻辑直接安装 Z1。迁移后按目标地址和权限申请临时 FPB 或 RAM 点。不可用则有界逐指令后退方案，超时给出真实停机位置。禁止为优化 Step Over 擅自修改 RAM。

**DWT**：保存 DEMCR，必要时启用 TRCENA。以 DWT_CTRL.NUMCOMP 为准。每槽基址 `0xE0001020 + 16n`，禁用后配置 COMP、MASK、FUNCTION 并读回。对齐的 1/2/4 字节按地址范围使用 MASK 0/1/2；读、写、读写 FUNCTION 分别为 5/6/7。不要把数据值比较用的 DATAVSIZE 当成地址范围控制。扫描自有槽的 MATCHED 并一次缓存。上报“匹配范围及槽位”，无法由地址比较器单独证明具体触发字节。多个槽同时命中时保留全量证据。

**异常与清理**：向已有 Fault 和堆栈模块提供相同寄存器集及受限 SCS 读取。保留 CFSR/HFSR 原始值，按有效位解释 BFAR/MMFAR。观察点与断点并发时不丢异常证据。清理依次停机、撤临时点、恢复 RAM、释放自有 FPB/DWT、恢复自有 DEMCR 位，再执行关闭策略。硬件失联时输出残留列表，不宣称清理成功。

## 7. 对接已运行的 ssi-flash-gdb-download

### 7.1 按实际代码改，先保护现有路径

本节行号来自两份相同的 SSI 压缩包，均相对于 `crates/ssi-flash-gdb-download/src/`。保留 `DownloadRequest → prepare → DownloadPlan → download → DownloadReport` 和现有进度回调、取消、型号表、SFDP、时序校准、保护算法。不能把这些职责移进 J-Link 传输层。

| 位置 | 现状 | 改造建议 |
|---|---|---|
| `main.rs:106,191,233,240,340,358` | 默认 TCP、构造请求、预览和成功报告直接引用地址 | 延迟注入默认值，引入选择器。所有输出改用配置描述与实际 Peer，日志写 stderr，JSON 输出保持纯净 |
| `request.rs:15–26,78–113,210,388,441–452,610` | `gdb_server: String` 转为 `GdbServerAddr` | 保留 TCP parser，新增 `ConnectionInput::normalize` 和通用计划。连接解析不触碰硬件 |
| `lib.rs:15–30,75` | 对外重导出下载接口与错误退出码 | 追加通用入口与结构化错误上下文，保持 CLI 退出码 |
| `download.rs:297–324` | `configured_server: String`、`peer: SocketAddr` | 通用报告用 `configured_target` 和 `Peer`；USB 不填虚假的 127.0.0.1:0 |
| `download.rs:348–369` | `read_flash_region` 独立连接并初始化 SSI | 同步增加 `read_flash_region_with_target` 和已连接版本，复用租约与收尾。原入口仍为 SSI，不承诺自动支持 SFC |
| `download.rs:372–451` | 写门禁、解析 Socket、连接、CPUID、初始化时钟 | 在这里注入已授权目标，先核实停机、身份、策略，再碰 SYSCTL |
| `download.rs:635–649,787–895,1314–1388` | QE、RAM Loader、临时解锁、恢复与 shutdown | 收敛正常、错误、取消、掉线四种退出路径，单独记录恢复结果 |
| `ram_loader.rs:61–118,148–380` | 工作区布局、NOP 探测、批量写/读/CRC | 保留协议 ABI，强化错误分类、状态恢复、工作区许可 |
| `ssi.rs:60–64,705–717,1010–1048` | 读写 DR 窗口 | 保留窗口边界和访问宽度，限制不确定重试 |
| `uart.rs:157–179` | STHR 影子寄存器或普通 THR | 标记为不可重放的输出，关闭 UART 时不访问相关寄存器 |
| `sfc.rs:324,408–431` | 映射区连续读写 | 显式标记 SfcWindow，禁止按普通 RAM 写优化 |
| `chip/mod.rs:96–105,183`、`chip/n20.rs` | 板型、时钟、门控、基址 | 保留 `--25mhz` 无 SYSCTL 契约和配置覆盖校验；不从 SWD 时钟推断 APB |
| `protect.rs / nor.rs / sfdp.rs` | 型号、保护、容量与指令决策 | 不依赖 USB 类型。区分 SFDP 不支持与链路失败，不在断线时继续按 ID 表写入 |

**推荐兼容迁移**：公共 Rust struct 增删字段会破坏旧调用者的字面量初始化。首版保留旧 `DownloadRequest / DownloadPlan / DownloadReport` 和 `download` 作为 TCP API；新增 `DownloadOptions`（只含操作参数）、`TargetRequest { connection, options }`、`TargetPlan`、`TargetReport` 与 `download_target`。将旧 `prepare` 的文件、范围、冲突和分区验证提取为公共纯函数。旧入口转入同一个执行内核，只有确实建立 TCP 时才回填旧报告。不要在 USB 分支构造伪造的 GdbServerAddr。若已掌握所有内部调用方，可在一次有版本说明的迁移中统一改类型，不能同时宣称 Rust 源码零破坏。

```rust
// 兼容外观，名称以用户当前工作树为准
impl FlashTarget {
    pub fn connect(server: &str) -> Result<Self>; // 旧 TCP 包装
    pub fn connect_spec(spec: &TargetSpec, ctx: &OpCtx) -> Result<Self>;
    pub fn peer_info(&self) -> &Peer;
    pub fn cpuid(&self) -> u32;
    pub fn is_lost(&self) -> bool;
    pub fn is_stopped(&mut self) -> Result<bool>;
    pub fn read32(&mut self, addr: u32) -> Result<u32>;
    pub fn write32(&mut self, addr: u32, value: u32) -> Result<()>;
    pub fn read_mem(&mut self, addr: u32, len: usize) -> Result<Vec<u8>>;
    pub fn write_mem(&mut self, addr: u32, bytes: &[u8]) -> Result<()>;
    pub fn read_words_burst(&mut self, addr: u32, count: usize) -> Result<Vec<u32>>;
    pub fn write_words_burst(&mut self, addr: u32, words: &[u32]) -> Result<()>;
    pub fn exec_ram_stub(&mut self, code: u32, sp: u32, args: u32,
        timeout: Duration, cancel: &AtomicBool) -> Result<Option<u32>>;
}
```

以上为与现有 lib.rs 对照的迁移草图。保留 connect_with_timeouts、默认连接 5000 ms、默认请求 2000 ms。保留现有 TCP `peer()` 的调用方时，用 TCP 专用外观隔离；在通用内核中一律调用 `peer_info()`。`is_lost=false` 仅表示尚未判定链路断开，不证明目标状态可安全继续。另设 `Healthy / NeedsResync / OutcomeUnknown / Lost`。

### 7.2 最重要的区别：四类同名批量操作

| 调用位置 | 总线实际语义 | USB 分组及失败处理 |
|---|---|---|
| `ram_loader.rs` 的代码、数据及十字参数 | 普通递增 RAM，参数小端 u32 | 可跨包，按 TAR 边界切。写后 flush 并校验，核已停且仍独占时允许按比对修复 |
| `ssi.rs` 的 DR0..DR35 | 递增别名寄存器共享 FIFO，访问有入队/出队副作用 | 从 DR0 开始，地址每字 +4，不越出 36 字窗口。每次新的上层 burst 从 DR0 重新开始。不能跨越到 RX_DLY |
| `uart.rs` 的 STHR0..15 | 每字承载一个输出字节，有顺序和容量限制 | CPR.SHADOW=1 时最多 min(TX 深度,16)，否则按既有 THR 单写，不重复发送 |
| `sfc.rs` 的映射写 | 总线写会触发 NOR 编程 | 独立页与忙状态约束，按芯片手册核准访问粒度。不可假设 RAM 写重试或任意对齐重组是安全的 |

当前 N20 代码记录的 RSP 经验值为读 36 字、写 31 字，第 32 字写可能返回 E01。这是现有组合限制，不是所有 J-Link 的物理包限制。首版两个后端均沿用控制器给定的 36/31 上限。后续测出设备能力后再调整。若一次上层 burst 在传输层切包，后半段保留原逻辑地址进度；FIFO 不能无条件重发。8 位 SPI 帧不等于 AP 必须发 8 位写，DR 寄存器仍按已验证的 32 位访问。

建议逐步把同名调用升级为 `ram_write_words`、`ssi_dr_push/pop`、`uart_shadow_push`、`sfc_window_program`。过渡期由带板型和当前操作角色的适配器将地址归类，覆盖基址来自已验证的 ChipConfig。未分类的外设批量访问拒绝。远程 RSP 的 m/M/X 只表达地址与长度，不能仅凭字节数推定调试服务器最终发出的总线访问宽度；保留已跑通的具体服务端路径并做总线回归。

### 7.3 N20 地址表与工作区核算

下表是 `chip/n20.rs:45–62` 和 `ram_loader.rs:20–76` 的代码配置值，不是对所有板卡版本的保证。区间左闭右开。

| 区域 | 地址或范围 | 限制 |
|---|---|---|
| eSRAM | `[0x20000000, 0x20080000)`，512 KiB | 调试可运行固件，烧录需单独占用 |
| Loader 缓冲 | `[0x20000000, 0x20010000)`，最大 64 KiB | 与低地址固件、向量、旧 4 KiB 工作区可能冲突 |
| Stub 尾部预留 | `[0x2007F000, 0x20080000)`，4096 B | 不得同时用于其他任务 |
| 当前机器码 | `[0x2007F000, 0x2007F6A8)`，1704 B | 到参数块前总容量 3072 B，大小变化必须重新检查 |
| 参数块 | `[0x2007FC00, 0x2007FC28)`，40 B | out0 在 `0x2007FC20`，out1 在 `0x2007FC24` |
| 栈 | 初始 SP `0x20080000`，向低地址增长 | 到参数尾仅 984 B，可用量还要扣保护带和异常压栈 |
| SSI | `0x30006000`，DR0..35 为 `0x30006060..0x300060EC` | 末字地址 +4 即 RX_DLY 的地址，禁止越界 |
| SYSCTL / UART | `0x30007000 / 0x30002000` | 固定 25 MHz 模式跳过 SYSCTL。UART STHR 起点 `0x30002030` |
| SFC 控制 / 映射 | `0x10041000 / 0x28000000` | 映射区长度按实际容量及寻址模式核定 |

**现场保护**：下载器具有对目标 RAM、时钟及控制器的主动控制权。不能把该权限自动传给调试面板。默认禁止在未知活动现场中借用这些范围。量产工位可声明专用 Loader 工作区并允许覆盖；研发环境可选择备份用到的 RAM、写后恢复并校验，或选择纯 MMIO。若应用、RTOS、DMA 或其他总线主机仍可能使用工作区，不能仅依靠 CPU 停机来证明安全。即使 RAM 已恢复，时钟、外设、Flash 和系统时间也可能变化，默认不自动继续原程序。

### 7.4 RAM Flashloader 执行事务

当前 `flash_stub.bin` 的 SHA-256 为 `55f141f52bf1a4baaf932b4ad95b88cfae5110e08875bcc3213a59f9f1d63841`。入口前十字节为 `72 B6 00 F0 15 FA 00 BE FE E7`，与 `flash_stub.c:527–536` 的关中断、调用分发、BKPT、原地循环相符。**本版本完成点为入口 +6，即 0x2007F006。** 应由构建产物记录入口、退出符号、大小和摘要。重编译后不继承旧偏移。不要通过扫描第一个 00 BE 推断退出点。

| 字段或操作 | 已实现契约 | 新后端要求 |
|---|---|---|
| args[0..4] | op、ssi_base、ram_addr、flash_addr、len | 写前核对 scratch、Flash 和 SSI 基址，序列化为小端 |
| args[5..7] | baudr_rw、mode_cfg、ctrl_cfg | 保留时钟分频、读写命令、线宽、等待周期、采样延迟和 FIFO 深度 |
| args[8..9] | out0、out1 | 读回失败必须保留错误。禁止将通信错误冒充 0 返回值 |
| NOP=0 | 2 秒；r0=0 且 out0=`0x53545542` | 清旧输出、写后读回，验证完整执行通路 |
| PROGRAM=1 | 每次执行 20 秒 | 超时结果不明，不能改走 MMIO 重写 |
| READ_TO_RAM=2 | 每次执行 10 秒 | 返回成功且内存读取完整才入文件 |
| VERIFY_CRC32=3 | 每次执行 15 秒 | 原始累加值跨块传递。初值全 1，最终取反一次 |

执行步骤如下。

1. 持有独占 Flash 租约，核已停，核对 xPSR、模式、控制寄存器、看门狗和 DMA 策略。首版只允许可确认的特权 Thread 模式。Handler、Lockup、未授权的 PSP 切换或无法建立受控栈时不运行 stub。
2. 保存 r0–r12、LR、PC、xPSR、MSP、PSP、特殊寄存器、调试资源和必要 RAM。留意 CONTROL.SPSEL、PRIMASK、BASEPRI、FAULTMASK 与 IT 状态。若后端无法满足既定保存和恢复契约，在首次写目标前返回不可用。
3. 校验代码长度不越过参数块，SP 8 字节对齐，地址计算使用 checked_add。链接时断言入口在偏移 0、无未解析重定位。设置栈保护字并在压力测试中记录高水位。代码、参数、数据写完后完成屏障并按策略回读。
4. 配置受控栈、R0=参数地址、有效 Thumb 执行状态和入口 PC。区分函数指针 bit0 和架构 PC 的半字对齐。先处理异常与中断条件，避免在第一条 cpsid i 之前被切走。不能只写 SP、PC 后假设其他状态满足要求。
5. 启动并等候同一运行代次的停止事件。只接受已验证的完成 BKPT、正确 PC、无异常抢占、正确 r0 及所需输出。某些 Server 报告下一半字时，必须先用该后端的合格测试证明并核对物理指令。任意 T05 或用户暂停都不等价于成功。
6. 先取返回值和诊断，然后恢复约定现场并确认停机。核对栈保护、失效 AP/SSI 缓存，保留原 `invalidate_cached_baudr`。Restore 失败时报告 `TargetDirty`，不继续烧录或自动恢复运行。

**已确认的执行器风险**。`lib.rs:125–169` 目前试写 r0，若失败且 lost 为 false 则返回 None。之后写 SP、LR=0xFFFFFFFF、xPSR=0x01000000 和 PC，继续运行，收到可识别的停止回复后直接读 r0。该路径未见检查预期 BKPT 或完整恢复寄存器。写 xPSR 也不能替代检查是否处于异常上下文。`connect_with_timeouts` 使用 m3-lab-v1 作为无 XML 兜底，但实际 stub 需要写核心寄存器，不能把“能够读 CPUID”等同于“布局可安全执行”。对未知布局只允许经验证的 MMIO 路径。

当前取消后的第二个截止时间是原始 deadline + 2 秒，若 20 秒操作刚开始即取消，可能等待接近 22 秒。改为在实际发出中断时创建 `interrupt_deadline = now + 2s`，并记录 interrupt 发送失败。若中断与 BKPT 同时发生，保留真实完成证据，同时停止后续批次。中断无响应时进入 OutcomeUnknown，禁止继续访问可能仍由 CPU 使用的 SSI。

**回退规则必须修改**。现有 `RamFlashLoader::try_init` 对部分写失败、非 lost 的执行错误以及魔数读取失败会返回 None。新增 `UnsupportedBeforeTouch / ProbeFailedRestored / Cancelled / OutcomeUnknown / Lost`。只有未接触目标，或者确知仅 NOP 探测失败、现场完整恢复且控制器重新验证成功，才允许回退。取消、未知执行位置、错误停机、写结果未知或连接丢失均直接退出。SFC 不借用 SSI stub。

### 7.5 NOR 范围、时钟、保护和断电恢复

- `nor.rs` 当前扇区 4096 B、页 256 B、三字节上界 `0x01000000`。上界取容量与寻址上限两者较小值。写前计算请求区间和实际擦除区间，拒绝对齐扩展后越界。容量大于 16 MiB 不等于已支持四字节指令。所谓整片导出必须报告实际覆盖范围，不能静默截断后称完整。
- 保留 `--1line / --2line / --4line` 的互斥与自动协商。`--25mhz` 固定 APB 且完全不碰 SYSCTL，包括 UART、SSI、SFC 的门控/复位路径。它不设置 SWD 频率。使用 `--uart` 时，独立检查 UART 初始化和 FIFO；不允许诊断输出掩盖主错误。
- 原路径会预读需保留的边界扇区、擦除后按批重组写入，再对完整擦除覆盖区校验。仅保存在内存中的边界数据遭遇进程崩溃会丢失。建议在第一次擦除前持久化首尾保留数据、镜像摘要、板卡身份、JEDEC、容量和擦除计划。生产工位可改为逐扇区或有界小组提交，缩小断电窗口。
- 例：从 `0x0FFE` 写入 4 字节，实际涉及两个 4 KiB 扇区。先备份两个完整扇区，覆盖前一扇区最后 2 字节和后一扇区最初 2 字节。校验 8192 字节，报告 requested=4、erased_span=8192、verified_payload=4。只写同一扇区时只备份一次。
- 保留 CRC32 加速和不匹配逐字节定位。校验范围包含被保留的首尾数据。IEEE CRC32 测试向量 `123456789 → CBF43926`。关键镜像允许强制全量读回。CRC 一致仅用于传输校验，不能验证镜像来源。
- `--relock` 现有恢复在正常业务闭包后段。解锁后发生早退可能跳过恢复。建议将原保护字段、实际写入字段、执行阶段先落盘，收尾单独运行。恢复只写型号允许的保护位，避免覆盖 QE、保留位、一次性位或其他状态。独立 `--unlock` 的显式意图不能被统一恢复逻辑悄悄撤销。
- 仅在身份不变、CPU 已停、控制器和 NOR 空闲、状态可读且恢复规则经过验证时尝试恢复。若 WIP 未清、断线或身份有疑问，记录 `ProtectionUnknown` 和人工核验步骤。保持原始错误与清理错误并列，不能在恢复失败时返回成功。
- 导出由直接 `File::create` 改为同目录临时文件、校验长度、flush、按需要 sync、成功后原子发布。已有文件默认不覆盖，失败保留带完成长度的 partial 文件。禁止将未完整导出的文件冒充备份。
- 程序重启后先核验身份、JEDEC、保护状态和实际数据，生成差异计划，由用户重新授权。若首尾保留数据已丢失且没有可信备份，不得声称可以自动恢复原始内容。

### 7.6 写权限矩阵

| 操作 | 允许的最小副作用 | 缺少写权限时 |
|---|---|---|
| 列表 | 读 USB 描述符 | 允许，不 claim、不停机 |
| 调试 attach、单步、FPB、DWT | 探针设置、DP/AP 和必要 CoreSight 控制 | 允许受限调试控制；不开放任意 RAM、外设或通用寄存器写 |
| 普通 DAP 写 / RAM 断点 | 按操作核对环境开关与配置，分别校验地址范围、长度、类型 | 拒绝 |
| `--dump-flash` | 为读 NOR 必需的受限时钟、控制器配置和 FIFO 写 | 可导出；禁改 QE、保护位和 NOR 内容，禁 RAM Loader，必要时降为安全线宽 |
| 导出使用 Loader | 额外允许写 scratch、执行 stub，仍不能改 NOR | 仅在已有写门禁通过且工作区明确授权时启用 |
| 烧录、解锁、设置保护、relock | 下载任务权限、身份核验和范围授权 | 写门禁失败时必须在连接前拒绝 |
| 系统复位、驱动 nRESET | 独立复位策略和板级接线确认 | 普通 attach、失败重试均不得隐式复位 |

**实际门禁**：本次上传的 `session.rs:270` 用 `std::env::var("CROFT_M3_ALLOW_WRITES").as_deref() != Ok("0")`。未设置时默认允许，显式 0 才禁写。`lib.rs:20` 公开同一判定。`session.rs:710` 在 allowMemoryWrite 没有显式 false 且环境允许时开放普通 RAM 写，寄存器写仍需显式 true。早期包的默认禁写行为不可作为新分支事实。保持 TCP 与 SSI 已有语义，USB 共用同一策略（`allowMemoryWrite` 缺省允许、显式 false 关闭；`loadOnAttach`、`stopAtEntry` 默认同 TCP）。需严格管控的工位在进程环境显式设 0。GDB/MI 的 ARM 下载代码未见相同门禁，不能把这个变量当成跨适配器的全局保障。若要统一，另在应用层实现带测试的策略。`download.rs:383` 的原检查依赖 prepare 已保证 dump 与写任务互斥；通用库入口仍要复验，尤其防止调用方手工构造相互矛盾的计划。允许读取 Flash 内容不表示目标完全无写入。若要求不改变 CPU 或任何外设状态，应拒绝需要主动初始化的下载器操作。

## 8. 作业状态、失败语义与可观测性

```mermaid
stateDiagram-v2
    [*] --> Planned
    Planned --> Leased: 参数与写权限通过
    Leased --> Identified: 身份与 CPUID 通过
    Identified --> Halted: 确认停止
    Halted --> Debug: 调试租约
    Halted --> Prepared: Flash 租约
    Prepared --> Active: 工作区与保护快照完成
    Active --> Verify: 写入完成
    Active --> Cleanup: 导出完成或取消
    Verify --> Cleanup: 成功或校验失败
    Debug --> Cleanup: 断开
    Prepared --> Cleanup: 已触碰现场后失败
    Active --> Unknown: 失联或结果不明
    Verify --> Unknown: 失联
    Debug --> Unknown: 热拔
    Cleanup --> Unknown: 恢复未确认
    Cleanup --> Closed: 资源已核实
    Unknown --> Closed: 只做主机收尾并报告
    Closed --> [*]
```

图中 Closed 仅表示主机任务结束，成功由最终报告决定。所有未进入图示正常路径的早退也必须释放已取得的资源。必须在首次配置时钟前注册清理责任，不能只在 `download.rs:1356` 的最终处理块中兜底。

### 8.1 错误模型与恢复动作

| 机器码 | UI / CLI 应提示什么 | 是否自动恢复 |
|---|---|---|
| MissingTransport / ConflictingOptions | 列出冲突参数，未访问硬件 | 否 |
| ProbeNotFound / AmbiguousProbe | 显示完整候选及示例，不泄露到公共遥测 | 用户选择后新建请求 |
| ProbeChanged / Busy / AccessDenied | 快照变化、接口号、节点、锁所有者或权限组 | 不切换设备，不强行断开占用方 |
| UnsupportedInterface / InvalidCaps | 硬件版本、能力位和失败命令 | 禁止回退 JTAG |
| VrefOutOfRange / WrongCore | 毫伏、板级范围或原始 CPUID | 不复位、不写板级寄存器 |
| WaitTimeout / SwdFault / BadParity | DP/AP、地址、操作序号、ACK、等待时间、可用的粘滞位 | 仅执行已批准的无副作用恢复 |
| UnsupportedAccess / WatchSlotFull | 地址、要求的宽度、资源约束 | 提示授权或释放槽位，不隐式写 RAM |
| StubUnexpectedStop / TargetDirty | 原始停止证据、PC、xPSR、已修改资源 | 保持停机，不按 r0 猜成功 |
| OutcomeUnknown / ProtectionUnknown | Flash 区间、最后确认批、保护恢复状态、证据文件 | 禁止自动续写或换探针 |
| Cancelled / ProbeLost | 已验证字节、未确认区间、残留断点和目标状态 | 只在目标可证明安全时做受控清理 |

DAP 初始化失败返回失败响应并关闭会话，不发送虚假的成功停止事件。已连接会话掉线时发一次含目标标签的 output 和一次 terminated。CLI 的 SIGINT 只设置取消标记，控制线程处理。取消后停止提交新页，已有 NOR 操作等待可安全停止点；硬件仍忙或用户强制退出时必须指出哪些区间状态未知。若取消与恢复失败并存，保留取消原因并突出恢复风险。

### 8.2 进度报告与性能验收

保留现有 `ProgressStage / ProgressEvent`。新增上下文字段可通过独立事件外壳传递，确保旧回调仍可消费。报告包括配置标签、真实身份、固件/硬件版本、目标核心、SWD 请求/设定速度、APSEL、时钟模式、JEDEC、总线模式、Loader 启用或回退原因、逻辑字节与物理擦除字节、校验结果、清理结果。默认不记录完整镜像或整段 RAM。跟踪日志按需打开，分享时对 SN 脱敏。

| 试验 | 固定条件 | 至少记录 |
|---|---|---|
| 连接与单步 | 同一板、探针、固件、断点，USB 与本地 Server 分开跑 | attach、首次寄存器、step、pause 的中位数和 P95 |
| RAM 读写 | 4 B、1 KiB、4 KiB、64 KiB，加跨 TAR 非对齐用例 | 吞吐、CF 次数、实际字节、WAIT、重试、回读一致性 |
| SSI / SFC | 同一镜像、NOR、线宽、采样配置；MMIO 与 Loader 分开 | 擦除、写入、校验、导出耗时及总耗时 |
| 长稳与热拔 | 单探针、双探针、不同固件版本、USB Hub | 失联判定、残留资源、错板次数、重复副作用 |

建议延迟用例至少 100 次，破坏性烧写按专用测试分区和器件擦写寿命安排。首要门槛为零错板、零静默坏数据、零未知状态下续写。没有板级测量前不承诺 USB 一定比本地 GDB Server 更快。

## 9. 实施计划和验收矩阵

### 9.1 推荐合并顺序

| 变更 | 独立产物 | 放行门槛 |
|---|---|---|
| A 基线 | 在真实工作树固定三个 crate、UI 和板级配置，记录旧 TCP 调试与 SSI 的成功和失败轨迹 | 能重放已有行为，记录写开关、loadOnAttach 默认值和收尾 |
| B 抽象 | 仅引入 TargetSpec、Peer、RSP 适配器、操作权限和停止事件 | 关闭 USB 特性仍能编译。旧脚本、进度、断点、导出和回读一致 |
| C 设备 | list、快照选择、复核、锁、USB 描述符、命令编解码 | 无设备、复合设备、双探针、权限和抢占全部有确定结果 |
| D 只读链路 | SWD 同步、DP/AP、CPUID、单字 RAM、错误诊断 | 对照同一块板的 RSP 读值，不先做 NOR 写 |
| E 调试 | 停机、寄存器、步进、异常、FPB/DWT、RAM 断点、ELF 加载 | 纯连接与 RAM 加载分开测试。确认 USB 模式无 TCP 服务依赖 |
| F Flash 基线 | SPI NOR ID、SFDP、只读导出、SSI/SFC MMIO、保护与清理事务 | 在隔离分区双后端导出相同，边界保护、故障与取消有记录 |
| G 加速 | RAM 缓冲、Loader NOP、读取、CRC、最后启用 PROGRAM | 各阶段与 MMIO 对照，注入异常后无危险回退 |
| H 集成 | F5、write-flash、设备选择器、日志、发布包与版本说明 | 真实 PTY、实体探针、断开互斥、配置迁移和回滚全部验证 |

先做最小纵向闭环：`--list-jlink → 选第 2 台 → SWD 读 CPUID → halt → 读 PC → 释放`。第二条闭环是原生调试纯连接与单步。第三条是两种传输分别导出同一段 NOR 并逐字节比对。完成三条闭环后才验证可破坏的测试分区。

### 9.2 可执行的测试清单

| ID | 场景与注入 | 通过条件 |
|---|---|---|
| CFG-01 | 无参数、显式旧 TCP、USB 自动、index=0/1、SN、速度单独出现、TCP+USB | SSI 默认 TCP 不变；USB 不触发 DNS；冲突先于设备访问失败 |
| CFG-02 | loadOnAttach 缺省/true/false，stopAtEntry true/false，写开关缺省/0/1 | TCP 与 USB 缺省均加载，禁止写时无 RAM 下发 |
| USB-01 | VID 1366，PID 0106、1008、1059，双 IN、双 OUT、多个候选 | 错误设备不 claim，端点顺序互换不影响识别 |
| USB-02 | 0、1、2 台，重复 SN、全零、无权限、路径变化、拔出再插入 | 自动模式不误连；index 1 只作用于第二台；快照过期拒绝 |
| USB-03 | 一进程用 SN、另一进程用 index 打开同一台；另开不同台 | 前者互斥，后者可并行，进程异常退出后锁可回收 |
| CMD-01 | 仅 bit 10、仅 bit 11、无 bit 1、缺 bit 17、扩展位矛盾、分频 0 | D4 只按 bit 11，CF 状态始终校验；异常能力不冒险继续 |
| CMD-02 | 位数 1/7/8/9/65535/65536，MPS 64/512，短写、零读、非零 status | 长度和 LSB 顺序正确，禁止未授权补时钟、重放或无限等待 |
| SWD-01 | DPIDR 请求 A5、WAIT 后 OK、FAULT、非法 ACK、校验失败 | 读写换向正确，截止时间生效；错误输出保留帧编号 |
| SWD-02 | 单字、三字读、跨 0x400、末笔屏障失败、TAR 被重置 | 返回顺序准确，最后一字不丢失，错误不会被记作已确认 |
| SWD-03 | 第 k 个 DR 写、FIFO 读、UART 推送、SFC 映射写后丢响应 | 不自动重放，不继续下一批；报告未知范围 |
| DBG-01 | 当前上传的 replay、advanced、load、emulator 与控制台功能 | 原 RSP 通过，保留源码、变量、跳转、watch、Fault 和日志语义 |
| DBG-02 | FPB v1 高地址、RAM BKPT、32 位 Thumb、原代码自修改、撤点失败 | 未授权时不写；无错误截断或覆盖新代码；失败阻止继续 |
| DBG-03 | Step Over、Step Out、递归、条件断点继续与 pause 同时到达 | 一次运行代次至多一次 stopped，暂停或异常不被自动越过 |
| DBG-04 | CPU 已停、运行、睡眠、异常、复位、连接断开 | 未确认停机不写 DCRSR；异常证据未被提前清除 |
| FLS-01 | `--25mhz` 加 SSI、SFC、UART 组合 | 捕获到的 SYSCTL 访问数为零；其他时钟模式与现有程序一致 |
| FLS-02 | 读 DR 36 字、写 31 字、UART 16 字、RAM 10 字参数 | 每次地址及宽度正确，观察到的 FIFO 元素与期望一致 |
| FLS-03 | 纯导出、禁写、强制四线且 QE 未开、输出盘满 | 不改 NOR 状态；拒绝或按已声明策略降级，残缺文件不可冒充完整 |
| FLS-04 | 非对齐首尾、跨页、全 FF、超过 16 MiB、部分扇区 | 拒绝越界，保留未覆盖数据，完整擦除区与预期逐字节一致 |
| FLS-05 | NOP 魔数错、r0=0 但 PC 错、出错后寄存器已部分写、栈保护破坏 | 不误报成功；不满足回退条件时中止 |
| FLS-06 | 擦除中取消、relock 前掉线、验证失败、清理时 UART 错误 | 记录原始错误、保护结果与最后确认区间；无静默恢复成功 |
| FLS-07 | 原 RSP Server 只支持 M，X 返回空、E01、超时；无 XML 模拟端 | 只在明确支持的情形降级，未知寄存器布局不擅自运行 stub |
| E2E-01 | 不运行 GDB Server，断网，F5 USB 和 SSI USB；再运行旧 TCP 流程 | USB 不连接任何调试端口，不拉起外部 GDB 进程；TCP 保持可用 |
| E2E-02 | 探针 A 调试，探针 B 导出。交换 USB 顺序再按 SN 操作 | 两套板的独立标记和实际读回均匹配，旧快照不被复用 |

### 9.3 复现命令与测试分层

以下命令用于完成合入后的工作区，假设新增特性按本文命名。运行实体烧录前，先用只读测试或隔离分区。不要把普通开发板整片 NOR 当自动化擦除目标。

```bash
cargo test --locked -p croft-cortex-m3-debug
cargo test --locked -p ssi-flash-gdb-download
cargo test --locked -p croft-gdb-mi
cargo test --locked -p croft-software-lang dap
cargo test --locked -p croft-cortex-m3-debug --features jlink-usb
cargo test --locked -p ssi-flash-gdb-download --features jlink-usb
cargo build --locked --bin croft --features cortex-m3-debug,jlink-usb
cargo build --locked -p ssi-flash-gdb-download --features jlink-usb

T=crates/croft-cortex-m3-debug/tests
for suite in replay advanced load emulator; do
  python3 "$T/$suite.py" target/debug/croft debug-adapter cortex-m3 --stdio || exit 1
done
```

测试分四层。第一层是命令字节和 MockUsb。第二层是带 posted read、延迟写入、FIFO 和 W1C 的目标模型。第三层是原有 RSP Mock、QEMU 和真实 PTY 的 Croft UI 回归。第四层是至少两台实体 J-Link、不同固件以及 N20 专用测试板。QEMU 的 GDB 端口不能证明 J-Link USB 位流、VTref、目标掉电或 SSI FIFO 正确。每层记录使用的源码版本、板型、探针型号、固件版本、传输速度与通过证据。

### 9.4 发布与回滚

- USB 通过特性和配置双重启用。禁用后保留 TCP、原生 M3 和 GDB/MI。失败回滚须显式切换配置，不自动换后端重试。
- 提供示例配置、设备清单、错误码、udev 模板和目标资源清单。发布源代码时尊重项目纯源码约束：上传的 SSI 使用 `include_bytes!("stub/flash_stub.bin")`，若分发时删除 bin，必须同步提供可复现的构建脚本或改用 OUT_DIR，并记录编译器、链接地址、入口与退出偏移。不能直接删除后声称仍然可构建。
- 合入前还需取得主工作树实际的 write-flash 参数表、UI 任务锁和父进程传参逻辑；取得支持的探针型号与固件清单；由板卡负责人确认 VTref 范围、nRESET 接线、可覆盖 RAM、看门狗及安全测试分区。上述内容不阻塞接口和 Mock 开发。

## 附录 A · 技术依据与证据边界

1. 用户上传的 `jlink-usb-swd-design.md`、`croft-cortex-m3-debug.tar.gz`、`croft-gdb-mi.tar.gz`、`ssi-flash-gdb-download.tar.gz`。文中源码行号按本次文件定位，旧 Croft 0.3.0 仅供 UI 对照。
2. [probe-rs 0.32.0 源码包](https://static.crates.io/crates/probe-rs/probe-rs-0.32.0.crate)，本次核对的 SHA-256 为 `b86561c00e5b857b2807ff4c41059666d8168aea45c180d02dceaa3d6df32f02`。发布包记录提交 `48f5e4d53c690a1d40c2454033c6f785b4f4f95c`。引用移植代码时保留来源、原始许可和修改记录；核对 MIT OR Apache-2.0 及具体文件的第三方声明。
3. [J-Link 枚举、收发、命令和 SWD 实现](https://github.com/probe-rs/probe-rs/blob/48f5e4d53c690a1d40c2454033c6f785b4f4f95c/probe-rs/src/probe/jlink/mod.rs)，重点 114–161、240–265、306–354、416–505、556–565、825–893、1431–1473 行。[能力位](https://github.com/probe-rs/probe-rs/blob/48f5e4d53c690a1d40c2454033c6f785b4f4f95c/probe-rs/src/probe/jlink/capabilities.rs) 与 [速度处理](https://github.com/probe-rs/probe-rs/blob/48f5e4d53c690a1d40c2454033c6f785b4f4f95c/probe-rs/src/probe/jlink/speed.rs)。
4. [probe-rs ADIv5 原始事务与重试](https://github.com/probe-rs/probe-rs/blob/48f5e4d53c690a1d40c2454033c6f785b4f4f95c/probe-rs/src/architecture/arm/traits/polyfill.rs)，重点 246–499、817 之后的帧构造和回应解析。批处理策略必须结合该版本的 DP 配置阅读。
5. 规范复核入口：[Arm Debug Interface Architecture Specification IHI 0031](https://developer.arm.com/documentation/ihi0031/latest/)、[Armv7-M Architecture Reference Manual DDI 0403](https://developer.arm.com/documentation/ddi0403/latest/)、[Cortex-M3 Technical Reference Manual](https://www.keil.com/dd/docs/datashts/arm/cortex_m3/r2p0/ddi0337g_cortex_m3_r2p0_trm.pdf)。具体的 DP 版本、AP 支持范围和比较器实现以实测与对应版本手册为准。
6. [Linux usbdevice_fs.h](https://github.com/torvalds/linux/blob/master/include/uapi/linux/usbdevice_fs.h)、[GNU GDB Remote Protocol Packets](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Packets.html)。本文没有将第三方 J-Link 实现等同于所有 SEGGER 固件的正式保证，也未以未核验的 RM08001 章节作为唯一依据。

**评审完成标志**：本文核对了三份上传源码、SSI 重复归档、当前 stub 二进制头和固定版本 probe-rs 源码。文中命令和矩阵是实施后的验收计划，不代表已经在实板或当前分支执行通过。

