# croft-cortex-m3-debug + J-Link USB 直连调试实施方案

**调试专项版 2.1 · 2026-12-30 · 单核 Cortex-M3 · Linux USB · SWD only**

> 直接在 `croft-cortex-m3-debug` 内实现 J-Link USB 后端。Croft 按 F5 后，通过原有 stdio DAP 入口启动调试会话。用户选 USB 时由适配器独占 J-Link，直接控制 SWD。既不启动 GDB Server，也不在本机模拟一个 TCP 端口。原有 `target: host:port` 路径继续使用现有 RSP 客户端。

本文件以你上传的 `croft-cortex-m3-debug.tar.gz`（SHA-256 前缀 `56e73ca57880`）为准。重点是调试器本身，包括 RAM ELF 下载、源码断点、运行控制与异常恢复。文中新增字段和接口均为设计，当前上传版尚未实现 USB。原生调试器中的 GDB 风格命令由 Rust 解释，与独立 `croft-gdb-mi` 调用 GNU GDB 是两条路径。

## 1. F5 的四种用法

以下是拟议的 `.croft/launch.json`。四项均保持 `type: cortex-m3`、`request: attach`。在 N20 的 eSRAM 运行 RT-Thread 时，按自己的 ELF 路径和链接脚本校正示例。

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
        {
          "start": "0x20000000",
          "length": "0x80000",
          "kind": "ram",
          "executable": true
        }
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
        {
          "start": "0x20000000",
          "length": "0x80000",
          "kind": "ram",
          "executable": true
        }
      ]
    },
    {
      "name": "N20 / USB 按序列号 / 允许 RAM 软件断点",
      "type": "cortex-m3",
      "request": "attach",
      "program": "${workspaceFolder}/rtthread.elf",
      "loadOnAttach": false,
      "allowMemoryWrite": false,
      "swdSpeedKhz": 1000,
      "memoryRegions": [
        {
          "start": "0x20000000",
          "length": "0x80000",
          "kind": "ram",
          "executable": true
        }
      ],
      "jlinkSerial": "000059601234",
      "breakpointMode": "softwareRam",
      "allowSoftwareBreakpoints": true
    },
    {
      "name": "N20 / 远程调试",
      "type": "cortex-m3",
      "request": "attach",
      "program": "${workspaceFolder}/rtthread.elf",
      "loadOnAttach": false,
      "target": "192.168.70.53:2331"
    }
  ]
}
```

| 配置 | 选探针与停机行为 | F9 行为 |
|---|---|---|
| 第一项，查看现有现场 | 唯一探针自动连接；多台显示列表；停在当前 PC，不加载程序 | 仅硬件。FPB v1 无法覆盖 0x20000000 的 eSRAM，此时提示下一项或第三项 |
| 第二项，下载 RAM | 选择索引 1，显式加载 ELF，写 SP/PC 后停在入口。完成断点配置后由用户继续 | 允许在执行 RAM 植入临时或用户 BKPT |
| 第三项，调试已运行的 RAM 固件 | 精确 SN，不覆盖整份固件。普通 RAM 写关闭，单独授权软件断点 | 允许修改断点处的指令半字，会话结束应恢复 |
| 第四项，保留远程 | 经既有 GDB Server 连接。例子显式不加载 ELF；现有省略该字段的 TCP 配置仍按原逻辑加载 | 由远端处理 Z/z |

**最容易混淆的两件事**：USB 连接可停住目标，纯连接不代表 CPU 保持运行。采用 RAM 软件断点会修改指令，即使 `loadOnAttach=false` 也一样。若要求程序字节完全不变，使用第一项并接受硬件断点地址限制。

示例把 512 KiB eSRAM 整体标记为可执行，适合展示权限边界。这会使普通数据写入被 `safe_ram` 拒绝。若需要调试中修改变量，应按实际链接布局拆成互不重叠的代码 RAM、数据 RAM 和保留区。允许执行的范围只覆盖真实代码。`loadOnAttach` 下载与变量写入是不同操作。USB 模式不从其他项目推测内存图。

### 1.1 连接参数规范

- `jlink: true` 表示自动发现。`jlinkIndex: 0` 是第一台，`jlinkIndex: 1` 是第二台。`jlinkSerial` 是保留前导零的字符串。索引和 SN 互斥，单独给出任一个即可选择 USB。
- 同时填写 TCP target 和 USB 参数、重复的选择条件、`jlink: false` 配 USB 条件、仅提供速度、完全不提供连接信息时，在打开设备之前返回配置错误。旧 TCP 主机名 `jlink:2331` 仍解释为网络地址。
- `swdSpeedKhz` 默认 1000。首次识别后才切到更高值。`connectTimeoutMs / requestTimeoutMs / pauseTimeoutMs` 继承 5000 / 2000 / 3000 ms 默认值，USB 底层每次操作不得突破外层剩余预算。
- USB 不使用 `registerProfile` 或 target.xml。若项目想共用模板，显式拒绝不适用字段并提示删除。只支持 `Cortex-M3`，不降级到 JTAG 或其他内核。
- 原生后端使用 `stopAtEntry`，不要由 UI 缺省注入 `stopOnEntry=false`。已有的 `arm-none-eabi-gdb` 和 `gdb` 配置继续走 MI；对它们明确拒绝 USB 字段。
- 新增独立枚举入口 `croft-cortex-m3-debug --list-jlink --json`，集成版可提供 `croft debug-adapter cortex-m3 --list-jlink --json`。两者均只做本机列表，不发送 SWD 命令。正常 `--stdio` 路径不能向 stdout 写非 DAP 内容。

### 1.2 设备选择与独占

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



## 2. 源码改造边界

```mermaid
flowchart TD
    F5[Croft F5 / Run and Debug] --> DAP[serve_stdio]
    DAP --> S[Session]
    S --> Symbols[Image 与 DWARF]
    S --> Points[断点与单步规划]
    S --> Link[TargetLink]
    Points --> Link
    Link --> R[RspBackend]
    Link --> M[CortexM3Target]
    R --> G[原有 TCP Server]
    M --> A[DP / AHB-AP]
    A --> W[SWD 位流]
    W --> J[J-Link USB 命令]
    J --> U[Linux usbfs]
```

`Session` 负责调试意图和用户可见状态。`TargetLink` 负责连接和语义操作。`CortexM3Target` 实现每一种原先由外部 Server 提供的核控制能力。不得在 USB 里拼接伪造的 `T05` 再交回原字符串逻辑。RSP 的私有方法留在适配器内，避免上层继续依赖远程协议。

### 2.1 建议目录与职责

| 文件 | 改造要点 |
|---|---|
| `src/main.rs` | 当前直接调用 serve_stdio。新增独立枚举分流，原无参数启动保留 |
| `src/lib.rs` | 保留 DAP framing 和 FlashTarget 公共 API，移除主循环对 s.c.lost 的直接读取 |
| `src/target/{spec,lease,link,events}.rs` | 统一连接参数、设备身份、目标锁、运行代次和停止快照 |
| `src/target/rsp.rs` | 包装原 `src/rsp.rs`，保留 X/M、PacketSize、ACK、XML、vCont、Z/z |
| `src/jlink/{enumerate,usbfs,command,stream}.rs` | 设备枚举、USB 接口、命令及位流。仅 Linux 专用模块可使用 usbfs ABI |
| `src/arm/{swd,dp,mem_ap,cm3,fpb,dwt}.rs` | 处理 SWD、内存和 CoreSight 控制，提供语义化事件 |
| `src/session/points.rs` | 封装已安装资源、暂时停用的点、逻辑读覆盖和清理 |
| `src/session/{breakpoints,gdb,frames,values,views}.rs` | 调整调用边界，保留表达式、变量、反汇编、异常和终端视图 |
| `src/image.rs / locals.rs` | 保留离线解析和行号定位。不要因更换传输重新实现 DWARF |
| Croft 配置、启动和命令面板 | 转发 USB 字段、按需弹出选择器、显示连接状态。实际 UI 文件按主分支确认 |

### 2.2 接口草图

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



### 2.3 逐处替换清单

| 位置 | 当前耦合 | 验收条件 |
|---|---|---|
| `lib.rs:20–118` | FlashTarget 持有 rsp::Client，peer、packet_size 分别返回 SocketAddr 和 RSP 限制 | 内部换为 TargetLink，保留公开 TCP 构造函数，新增通用 Peer 和分离的能力上限 |
| `lib.rs:125–169` | exec_ram_stub 直接调用 P、run、poll、interrupt | 移入受控执行器，核对停止点和超时，由独立 Flash 执行事务处理 |
| `session.rs:73–204,457–656` | 默认内存区域、load_image 的参数为 Client、字段白名单、连接和加载 | 修改 load_image 接口，先解析连接类型，再计算默认加载策略和内存图 |
| `rsp.rs:519–561` | qSupported、no-ack、?、target.xml、CPUID、vCont | 全部留在 RSP 适配器。当前 Session 未利用 init 返回的 memory-map 支持位，不假设已自动读取 |
| `session.rs:324–390,779–795`，`session/breakpoints.rs:150,472–475` | Z/z、临时 Z1、CLI 与 DAP 观察点同步 | 改为句柄，保留已安装点和多来源所有权 |
| `session.rs:741–748,965–1005` | configurationDone 后可能继续；写内存拼 M 包 | 保留执行时序、64 B 非执行 RAM 限制和 DAP r0–r12 写限制 |
| `session/gdb.rs:514,1474–1508` | monitor version、写寄存器、标量 RAM 写、直接设置 lost | USB 返回探针版本；控制台与 DAP 共用授权，保留各自已有写入范围 |
| `session.rs:1054–1198`、`session/frames.rs:108`、`lib.rs:247` | 解析停止包、word、D、lost | 统一停止事件、故障快照、连接健康状态和关闭策略 |
| `croft-gdb-mi/src/lib.rs:814–956` | 外部 GDB 用 -target-select remote、CPUID、-target-download | 保持独立。拒绝 USB 字段，避免误以为外部 GNU GDB 也直接驱动 USB |

**RSP 保真清单**。`rsp.rs:61–132` 的 read32 / write32 是对齐单包 m/M，read_words 是连续单包，write_words 走 write_single_packet。`rsp.rs:280–326,378–442` 的 X 二进制写按转义后长度规划，连续内存单块上限 14 KiB，特殊字节 #、$、*、} 需要转义。对端空响应才能作为不支持 X 的证据，E01、超时与断线不得改用 M 重写。包太小时可在发送前选择 M。保留 RSP 的 PacketSize 协商，USB 上分别报告 CF 位数、IN/OUT 大小和操作窗口，不返回伪造 PacketSize。

第一笔改动只做 RSP 包装。冻结相同固件和 Mock 下的请求顺序、返回结果、权限拒绝和清理轨迹，验证通过才引入 USB。


## 3. DAP 会话与 ELF 加载

### 3.1 F5 事件顺序

```mermaid
sequenceDiagram
    participant C as Croft
    participant D as DAP 主循环
    participant W as 会话工作线程
    participant P as J-Link
    participant M as Cortex-M3
    C->>D: initialize
    D-->>C: capabilities
    C->>D: attach + USB 选择条件
    D->>W: 提交连接任务
    W->>W: 预检配置、ELF、内存图和租约
    W->>P: claim、查询能力、选 SWD、设速
    P->>M: 识别 DP / AP / CPUID
    W->>M: 停机并保存初始状态
    opt 显式 loadOnAttach
        W->>M: 分段写 RAM、验证、设置 SP 和 PC
    end
    W-->>D: 已停机，返回初始快照
    D-->>C: initialized
    C->>D: setBreakpoints 等
    D->>W: 安装物理资源
    W-->>D: 每个断点的校验结果
    D-->>C: 返回已验证及未验证的断点
    C->>D: configurationDone
    alt 加载且 stopAtEntry 为 false
        D->>W: 继续并确认命令已发出
        D-->>C: configurationDone 与 attach 响应，continued
    else 纯连接或停入口
        D-->>C: 两项响应，stopped
    end
```

上传的 `lib.rs:270–340` 在 attach 成功后先发 initialized，保存请求至 configurationDone 才回复。保留这套时序，避免 Croft 等不到配置断点的时机。下列是 USB 专项变更。

1. 先完成参数、权限和镜像静态预检，再 claim USB。多探针未决时，优先由 Croft 在启动前完成选择。独立 DAP 客户端没有选择 UI 时返回可诊断的错误，不在适配器 stdin 请求人工输入。
2. 现有 attach 同步调用 `Session::attach`。较大的 USB 下载会阻塞断开处理，应将目标 I/O 放到单一工作线程。DAP 主循环接收 disconnect 或取消时直接置取消标记，工作线程在传输边界检查。任何线程不得并行 claim 或操作同一探针。
3. 现有 `initialize` 时尚不知道实际设备槽位。可声明适配器具备相应请求处理能力，具体请求按当前授权和硬件逐项回答。没有槽位时返回未验证原因，禁止为了得到绿色断点图标而伪造成功。
4. 若连接或下载失败，回复 attach 失败，附失败阶段、目标、地址、已写区间。若 configurationDone 启动失败，不能继续发送成功运行事件。所有 pending 请求只完成一次。
5. 当前 `output.stop("entry")` 对两种停机采用同一理由。建议 USB 纯连接停机报告 pause 并写明当前 PC；加载后停入口才报告 entry。保留 TCP 原行为并用回放固定事件顺序。
6. 用户关闭窗口或 stdin EOF 时也执行有限时间的 close。若物理拔出，停止所有后续访问，发错误和一次 terminated，清空历史帧与变量句柄。

### 3.2 连接默认值是首个必须修改的地方

上传版 `session.rs:457` 在读取 target 前已将 loadOnAttach 缺省设为 true。只把 `Client::connect` 改成分支会使 USB 自动发现一台设备后立刻下发 ELF。正确做法是先解析 transport，再决定缺省值。

```rust
// 伪代码。bool_field 必须拒绝非布尔值，不能把错误类型等同于缺省。
let spec = TargetSpec::parse(args)?;
let usb = matches!(&spec, TargetSpec::JlinkUsb { .. });
let load = bool_field(args, "loadOnAttach")?.unwrap_or(!usb);
let stop = bool_field(args, "stopAtEntry")?.unwrap_or(true);
let write_ram = writes_enabled()
    && bool_field(args, "allowMemoryWrite")?.unwrap_or(!usb);
ensure!(!load || write_ram, "RAM download not authorized");
let run_after_config = load && !stop;
```

当前环境开关 `CROFT_M3_ALLOW_WRITES=0` 明确禁写，未设置时 `writes_enabled()` 返回 true。USB 的默认限制须在会话策略再落实一次。`allowRegisterWrite` 和 `allowSoftwareBreakpoints` 分别授权。禁止将授权的 RAM 下载扩展为任意外设写入。调试控制需要的 DHCSR、DCRSR、FPB、DWT 访问通过内部窄接口处理。

| 情况 | 加载 ELF 段 | 写 SP、PC | 配置完成后 |
|---|---|---|---|
| 旧 TCP，两项缺省 | 是，沿用原权限 | 有有效向量才写 SP，写入口 PC | 停在入口 |
| USB，load 缺省 | 否 | 否 | 当前现场停机 |
| USB，load=false，stop=false | 否 | 否 | 不自动继续 |
| USB，load=true，写未授权 | 拒绝 | 否 | 连接前失败 |
| USB，load=true，写授权，stop 缺省 | 是 | 按加载规则 | 停在入口 |
| USB，load=true，写授权，stop=false | 是 | 按加载规则 | 先安装断点，再继续 |

### 3.3 RAM 加载与现场保护

- `image.rs:132–173` 已读取段地址、内存长度和文件字节，检查总大小、溢出和段重叠。初始 SP 来自首段的前 8 字节，要求复位向量有 Thumb 位且与 ELF 入口忽略 bit0 后一致。保留这个判断。缺少可靠 SP 时，加载路径明确告知 SP 保持不变；若计划自动运行而不能证明 SP 有效，USB 拒绝自动运行并停机。
- `session.rs:73–80` 旧默认把 `[0,0x28100000)` 都当作可执行 RAM，其中包含 N20 的 SFC 映射及寄存器。USB 禁止沿用该宽泛默认值。使用显式 memoryRegions，或由已核验的板型注入区域。缺失时最多提供寄存器和受限核诊断，拒绝下载、补丁与任意内存读取。
- `load_image` 必须在首笔写前完成全段、SP、入口、目标身份及区域检查。入口必须落在可执行指令边界。只按已有约定写文件数据，BSS 的初始化归属不能因换后端改变。保持 CPU 停机，分块写入并执行完成屏障。
- TCP 原有每段首尾至多 16 字节抽检可保留。USB 首发建议全量分块回读，出现中间块不一致时报告偏移和范围。只在全部目标段通过后设置执行上下文。核验 PC、SP、xPSR.T、异常模式和指令取址条件。不能在 Handler 模式随意更改 PC 伪装从复位开始执行。
- 写入 RT-Thread 镜像不等于完成系统复位。VTOR、时钟、外设、看门狗和 DMA 可能残留。若需要复位后下载，另定义板级 reset-and-halt 配置和验收过程，普通 attach 不发 nRESET 或 SYSRESETREQ。
- 中途故障时不恢复运行被覆盖的旧代码。保持停机，保留已写段、验证失败处和恢复建议。下次连接要求重新核验 ELF 和板卡。

### 3.4 从真实调用点处理断点与透明单步

现有 `session/breakpoints.rs:132–150` 将 32 位 Thumb 指令映射为 RSP kind 3，将 16 位映射为 kind 2。**3 是协议编码，绝不是要改写 3 字节。** 统一接口保存指令宽度 2 或 4、实际补丁长度 2、物理地址和所有者。只在 RSP 适配器中生成 kind。

| 现有调用 | USB 容易出现的错误 | 处理 |
|---|---|---|
| `instruction()` 将在线字节与 ELF 全量比较 | 本地写入 BE00 后误报 ELF mismatch | 区分物理读与逻辑指令读，只覆盖确认仍属本会话的补丁 |
| `start_plan()` 为 next / finish 直接发 Z1 | 返回地址在 eSRAM，FPB v1 无法命中 | 统一选点策略，已授权的软件临时点或有界逐步 |
| `resume()` 暂时删除当前点 | 多个规则共用地址时误释放或重装两次 | 物理资源暂停与逻辑删除不同，保留所有者集合 |
| `poll()` 按 S05/T05 和 watch 文本决定是否继续 | 自然停机、异常或暂停被吞掉 | 改用 StopEvent，自动继续要求明确证明内部步进完成 |
| `sync_watches()` 先删后加 | DWT 满时旧观察点丢失 | 先校验槽位并形成差分计划，失败回滚并报告实际剩余点 |
| `session/gdb.rs` 中的 set / monitor / watch | 控制台绕过图形面板的权限 | 共用访问策略，拒绝任意 monitor 透传，写后刷新快照 |

**具体例子**。用户在 `0x20000120` 的 32 位 BL 设置断点，软件补丁只替换首半字。F10 时先确认 `0x20000124` 是指令边界。对返回地址申请临时点或复用用户点；恢复 BL 的首半字，核实完整指令，执行一条进入被调函数。立即恢复起点断点。若没有新用户断点、观察点、暂停或异常，再继续到返回点。命中时检查 SP 与预期栈帧；释放临时引用，保留用户引用。若没有临时点资源，退回受限源码步进。绝不可简单 PC+4 跳过函数执行。

### 3.5 事件和错误的优先级

停止原因可以并存。按“链路状态未知 → 复位或核运行异常 → Fault / 向量捕获 → 数据观察点 → 用户断点 → 用户暂停 → 计划步进”确定主报告，同时保留所有证据。条件断点为假只允许消除该规则的停机请求，不能消除另一地址规则、暂停、故障或数据观察点。每次恢复运行分配 run_id，停止后更新 epoch，使旧的变量、求值、栈帧句柄失效。USB 短写、补丁恢复冲突及探针丢失均禁止自动继续。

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


## 7. 调试器和烧录器共用设备时的边界

`FlashTarget` 与 `Session` 共用 TargetLink、枚举器和租约代码，分别拥有自己的操作权限。USB 直连不经 `exec_ram_stub` 实现调试单步，也不为调试自动部署 SSI Loader。两个进程应使用同一套跨进程资源锁，不仅依赖进程内 Mutex。

- UI 预选不长期占用设备；实际打开前由目标进程锁定物理路径，必要时追加唯一 SN 锁。持锁后复核身份，claim 被占用时提示关闭占用者，不抢占。
- 同一探针不能同时调试和烧录。调试中请求下载时默认返回 Busy。明确切换后先清理全部补丁，确认停止，释放租约，再依据原身份重新打开。禁止按旧索引盲选。
- N20 的 SSI Loader 可占用起始 64 KiB 和最后 4 KiB eSRAM，覆盖 RT-Thread 代码、栈或向量表。烧录后不得自动返回旧会话继续运行。重新 attach，按需要重新下载调试镜像。
- 不同探针允许并行。同一物理板若同时接两只探针或经远程 Server 暴露，另配置共享板级资源 ID。不同主机的本地锁无法互相协调。
- 当程序被强制杀死或 USB 拔出时，主机锁释放不证明板上补丁已经恢复。保留本次会话的补丁地址和镜像指纹。下一次先检查，未经确认不得将旧字节恢复到另一份运行映像。

## 8. 开发顺序与调试专项验收

| 阶段 | 合并内容 | 验收门槛 |
|---|---|---|
| 1 | 将现有 RSP 包成语义接口，替换 session、breakpoints、gdb、frames 的传输调用 | 未启用 USB 时原有测试与实际 TCP 行为保持 |
| 2 | 实现 Linux USB 枚举、按索引和 SN、设备租约、握手 | 可在未运行 GDB Server 时列设备，双探针无误选 |
| 3 | 实现 SWD、DP/AP、CPUID、DHCSR 和核心寄存器读 | 真板识别 Cortex-M3，停机后返回 PC/SP/xPSR，纯连接不写镜像 |
| 4 | 跑通 F5、F9、F10、单步进入与跳出、pause、异常、断点清理 | 硬件和 RAM 两类断点可分别验证，不能吞掉暂停 |
| 5 | 接入现有 load_image、运行计划、控制台和变量视图 | RAM 加载后按配置停入口或继续，GDB 风格命令继续工作 |
| 6 | 共用 FlashTarget、设备冲突提示、故障注入与稳定性测试 | 同一设备互斥，不同设备并行，断线后不续写 |

### 8.1 建议命令

以下新特性和枚举子命令属于待实施接口。工作区需通过 `jlink-usb` 转发 crate 特性。已有测试需要匹配的夹具、Python 和 QEMU。

```bash
cargo test --locked -p croft-cortex-m3-debug
cargo test --locked -p croft-cortex-m3-debug --features jlink-usb
cargo test --locked -p croft-software-lang dap
cargo build --locked --bin croft --features cortex-m3-debug,jlink-usb
cargo build --locked -p croft-cortex-m3-debug --features jlink-usb
./target/debug/croft-cortex-m3-debug --list-jlink --json

T=crates/croft-cortex-m3-debug/tests
for suite in replay advanced load emulator; do
  python3 "$T/$suite.py" target/debug/croft debug-adapter cortex-m3 --stdio || exit 1
done
```

### 8.2 必测场景

| 场景 | 通过条件 |
|---|---|
| 旧 TCP 无 USB 设备 | 不枚举 USB，默认 loadOnAttach 与原分支一致 |
| 单探针 USB 纯连接 | 未运行 Server 时成功，未写 ELF、PC、SP，暂停位置与目标一致 |
| 双探针，索引 1 | 仅第二台受影响。列表变化时拒绝旧选择 |
| SN 含前导零、重复或读不到 | 精确匹配；歧义报错；不靠去零猜测 |
| 关闭写入、配置加载、错误链接地址 | 首个目标写入前拒绝，不出现部分下载 |
| RAM 镜像内段中间字节错误 | 全量验证模式识别，阻止配置后自动继续 |
| 首次停机发生在 HardFault | 不改变原始 PC/SP 和故障证据，显示异常栈 |
| 32 位 Thumb RAM 断点与反汇编 | 逻辑视图显示原指令、物理视图可核对补丁，清理恢复完整原字节 |
| 同一地址用户点、日志点和临时点 | 只安装一个物理点；任一所有者移除不影响其余 |
| 条件为假同时命中 DWT 或用户 Pause | 保持停机，只有一次 stopped，保留全部触发原因 |
| 中途拔出、重插同型号探针 | 旧 run_id 与租约失效，不自动续写、恢复或继续 |
| 连接后另开 SSI | 原设备返回 Busy，不同设备可工作 |
| 一次失败后重连 | 原资源已回收或明确报告残留。调试器不携带旧 epoch、变量或断点现场 |

发布前要在真实 Croft 终端验证 F5、源码定位、Debug Console、变量树、反汇编、寄存器、内存、Fault 以及断开后重新连接。Mock 验证字节和错误路径，QEMU 回归旧 RSP，实体探针验证 USB 时序、SWD 电气、RAM 断点和核控制。这三类证据要分别记录。

## 9. 参考资料与结论

1. 用户上传的 `jlink-usb-swd-design.md`、`croft-cortex-m3-debug.tar.gz`、`croft-gdb-mi.tar.gz`、`ssi-flash-gdb-download.tar.gz`。文中源码行号按本次文件定位，旧 Croft 0.3.0 仅供 UI 对照。
2. [probe-rs 0.32.0 源码包](https://static.crates.io/crates/probe-rs/probe-rs-0.32.0.crate)，本次核对的 SHA-256 为 `b86561c00e5b857b2807ff4c41059666d8168aea45c180d02dceaa3d6df32f02`。发布包记录提交 `48f5e4d53c690a1d40c2454033c6f785b4f4f95c`。引用移植代码时保留来源、原始许可和修改记录；核对 MIT OR Apache-2.0 及具体文件的第三方声明。
3. [J-Link 枚举、收发、命令和 SWD 实现](https://github.com/probe-rs/probe-rs/blob/48f5e4d53c690a1d40c2454033c6f785b4f4f95c/probe-rs/src/probe/jlink/mod.rs)，重点 114–161、240–265、306–354、416–505、556–565、825–893、1431–1473 行。[能力位](https://github.com/probe-rs/probe-rs/blob/48f5e4d53c690a1d40c2454033c6f785b4f4f95c/probe-rs/src/probe/jlink/capabilities.rs) 与 [速度处理](https://github.com/probe-rs/probe-rs/blob/48f5e4d53c690a1d40c2454033c6f785b4f4f95c/probe-rs/src/probe/jlink/speed.rs)。
4. [probe-rs ADIv5 原始事务与重试](https://github.com/probe-rs/probe-rs/blob/48f5e4d53c690a1d40c2454033c6f785b4f4f95c/probe-rs/src/architecture/arm/traits/polyfill.rs)，重点 246–499、817 之后的帧构造和回应解析。批处理策略必须结合该版本的 DP 配置阅读。
5. 规范复核入口：[Arm Debug Interface Architecture Specification IHI 0031](https://developer.arm.com/documentation/ihi0031/latest/)、[Armv7-M Architecture Reference Manual DDI 0403](https://developer.arm.com/documentation/ddi0403/latest/)、[Cortex-M3 Technical Reference Manual](https://www.keil.com/dd/docs/datashts/arm/cortex_m3/r2p0/ddi0337g_cortex_m3_r2p0_trm.pdf)。具体的 DP 版本、AP 支持范围和比较器实现以实测与对应版本手册为准。
6. [Linux usbdevice_fs.h](https://github.com/torvalds/linux/blob/master/include/uapi/linux/usbdevice_fs.h)、[GNU GDB Remote Protocol Packets](https://sourceware.org/gdb/current/onlinedocs/gdb.html/Packets.html)。本文没有将第三方 J-Link 实现等同于所有 SEGGER 固件的正式保证，也未以未核验的 RM08001 章节作为唯一依据。



**交付范围**：专项设计与源码审查，尚未新增 USB 实现或完成实板测试。建议首先做单台及双台发现、读 CPUID、停机读 PC、恢复初始状态的最小闭环，再开放 RAM 写入。主工程 UI 和特性转发仍需在用户当前完整分支上核对。
