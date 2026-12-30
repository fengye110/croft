# ssi-flash-gdb-download：SSI Flash GDB 烧录方案（首版支持 N20）

状态：设计稿，2026-12-29。目标工程：`crates/ssi-flash-gdb-download/`。以下接口、构建命令和验收项均为拟实现内容。

在主机上提供独立的 Linux ELF 工具 `ssi-flash-gdb-download` 和 Rust 库 `ssi_flash_gdb_download`。Croft 从 `launch.json` 启动一次 `write-flash` 任务，直接调用同一套库。两种入口都通过现有 `croft-cortex-m3-debug` 连接已运行的 GDB Server，将原始 `.bin` 文件的指定区间写到目标芯片的 SSI SPI NOR Flash（首版内置 `n20` 芯片配置）。

**核心约定：** 支持跨多扇区大块流式烧录（不局限于单次 4 KiB）：仅首尾未按 4 KiB 对齐时预读保留原扇区字节，随后按 `64 KiB (0xD8)` / `32 KiB (0x52)` / `4 KiB (0x20)` 贪心块擦除覆盖区间（**擦除后不做全 `0xFF` 回读检查**），再分 64 KiB 批次高速连续烧录（自动跳过全 `0xFF` 页），**全部烧录完成后一次性连续读回整个写入区间逐字节校验**。Cortex-M3 全程停机，所有操作由主机 `ssi-flash-gdb-download` 通过 GDB RSP 多字节批量报文（`m` 4 KiB 读、优先二进制 `X` 写自动回退 `M`、`SSI DR0..DR35` / `UART STHR0..STHR15` 连续字窗口）完成，不使用 DMA。**所有外设基址（SSI、SFC 寄存器/映射内存、UART、SYSCTL、eSRAM）均由芯片配置提供，驱动层不写死任何绝对地址**；N20 时钟自动切至 `PLL1=500 MHz -> APB=50 MHz`（不支持 PLL 的环境自动回退 `25 MHz OSC`）；SSI 与 SFC 均自动探测并启用两线高速读 `0x3B`（SSI 使用 `DFS_32=31` 32-bit 帧 + 自动校准 `RX_SAMPLE_DLY`，不支持时无缝回退单线 `0x03`/`0x0B`），SSI 写使用 `12.5 MHz + 32-bit 帧 + DR0..DR30` 批量传输。烧录前初始化板端 UART（支持 `STHR` 16B 单包批量发送），在启动、探测、擦除、写入、统一校验与完成节点输出串口状态。

## 1. 使用方式

### 独立工具

```sh
# 从 a.bin 跳过 10 KiB，取 100 KiB，写到 Flash 地址 0x10000
ssi-flash-gdb-download --bin a.bin --flash-addr=0x10000 --bin-offset=10K \
  --size=100K --chip=n20 --gdb-server="192.169.3.10:2331"

# 从文件偏移 10 KiB 一直写到文件末尾
ssi-flash-gdb-download --bin a.bin --flash-addr=0x10000 --bin-offset=10K \
  --chip=n20 --gdb-server="192.169.3.10:2331"

# 整个文件，连接本机 GDB Server
ssi-flash-gdb-download --bin a.bin --flash-addr=0 --chip=n20

# 从文件偏移 10 KiB 取 1 MiB，循环处理 256 个 4 KiB 扇区
ssi-flash-gdb-download --bin a.bin --bin-offset=10K --size=1M \
  --flash-addr=0x10000 --chip=n20 --gdb-server="192.169.3.10:2331"

# 显式覆盖 SSI 基址（可选，默认由 --chip 决定，便于适配不同芯片/变体）
ssi-flash-gdb-download --bin a.bin --flash-addr=0x10000 --chip=n20 \
  --ssi-base=0x30006000 --gdb-server="192.169.3.10:2331"

# 指定 --sfc 烧录到 SFC 控制器控制的 Flash（N20 默认 sfc_reg=0x10041000, sfc_mem=0x28000000）
ssi-flash-gdb-download --sfc --bin a.bin --flash-addr=0x10000 --size=8K \
  --chip=n20 --gdb-server="192.169.3.10:2331"

# 无条件移除写保护（可独立使用，也可与 --bin / --lock-size 组合）
ssi-flash-gdb-download --unlock --chip=n20 --gdb-server="192.169.3.10:2331"
ssi-flash-gdb-download --sfc --unlock --chip=n20 --gdb-server="192.169.3.10:2331"

# 按 Flash 型号自动选择覆盖 [lock-offset, lock-offset + lock-size) 的最小保护区域（--lock-offset 默认 0）
ssi-flash-gdb-download --lock-size=10k --lock-offset=0 --chip=n20 --gdb-server="192.169.3.10:2331"
ssi-flash-gdb-download --sfc --bin a.bin --flash-addr=0 --unlock --lock-size=5k --gdb-server="192.169.3.10:2331"

# 记住当前写保护配置 -> 自动 unlock -> 烧录校验 -> 按原配置重新加锁
ssi-flash-gdb-download --relock --bin a.bin --flash-addr=0x10000 --chip=n20 --gdb-server="192.169.3.10:2331"

# 读取 Flash 内容到文件（--size=0 或省略时从 --flash-addr 读至整片 Flash 末尾；支持 SSI 与 --sfc）
ssi-flash-gdb-download --dump-flash=dump.bin --flash-addr=0x10000 --size=100k --chip=n20 --gdb-server="192.169.3.10:2331"
ssi-flash-gdb-download --dump-flash=full_flash.bin --chip=n20 --gdb-server="192.169.3.10:2331"
# 强制指定总线线宽（覆盖自动 4->2->1 线探测）或无 SYSCTL 的固定 25MHz APB 模式
ssi-flash-gdb-download --4line --bin a.bin --flash-addr=0x10000 --gdb-server="192.169.3.10:2331"
ssi-flash-gdb-download --2line --25mhz --bin a.bin --flash-addr=0x10000 --gdb-server="192.169.3.10:2331"
ssi-flash-gdb-download --1line --sfc --bin a.bin --flash-addr=0x10000 --gdb-server="192.169.3.10:2331"
```

### Croft 集成

在 `.croft/launch.json` 或 `.vscode/launch.json` 的 `configurations` 中添加配置，在“运行和调试”中选择后按 F5：

```json
{
  "version": "0.2.0",
  "configurations": [
    {
      "name": "N20 烧录 10 字节",
      "type": "write-flash",
      "request": "launch",
      "chip": "n20",
      "gdb-server": "192.169.3.10:2331",
      "bin": "${workspaceFolder}/a.bin",
      "bin-offset": "10K",
      "size": "10B",
      "flash-addr": "0x10000"
    }
  ]
}
```

上例将文件 `[10240, 10250)` 写到 Flash `[0x10000, 0x1000A)`。首字节落在 `0x10000`，同一扇区其余 4086 字节保持原值。省略 `size` 时，若文件长 12 KiB，则写入 2 KiB。

### 两个入口共用的参数

| CLI | JSON 字段 | 规则 |
|---|---|---|
| `--bin` | `bin` | 烧录时必填，原始二进制文件。相对路径在 CLI 按当前目录、在 Croft 按配置所属工作区根目录解析。若仅执行 `--dump-flash`、`--unlock` 或 `--lock-size` 操作可省略（四者至少提供一个）。 |
| `--dump-flash` | `dump-flash` | 可选，只读导出目标 Flash 内容到本地输出文件路径（支持 SSI 与 `--sfc`）。与 `--bin`/`--unlock`/`--lock-size`/`--relock` 及 `--bin-offset` 互斥，且不受禁写策略阻断。当 `--size` 省略或为 `0` 时，自动从 `--flash-addr` 读取至整片 Flash 末尾（`--flash-addr=0` 时即整片 Flash）。 |
| `--flash-addr` | `flash-addr` | 可选，默认 `0`。Flash 芯片内从 0 开始的字节地址，支持十进制、`0x` 十六进制及单位写法（如 `100K`、`1M`、`100B`、`100byte`、`100kb`）。 |
| `--bin-offset` | `bin-offset` | 可选，文件起始字节偏移，默认 `0`。 |
| `--size` | `size` | 可选，读写字节数。烧录模式省略时取 `文件长度 - bin-offset`（不允许为 `0`）；`--dump-flash` 模式省略或指定为 `0` 时读取从 `--flash-addr` 到整片 Flash 末尾的全部字节。 |
| `--unlock` | `unlock` | 可选布尔开关，默认 `false`。无条件清除目标 Flash 状态寄存器中的全部写保护位（保留 `QE` 等功能位）；若同时指定 `--bin`，在烧录擦写前执行。 |
| `--lock-size` | `lock-size` | 可选，需保护的字节大小（支持与 `size` 相同的单位与十六进制写法，须大于 `0`）。自动根据已探测 Flash 型号的最小保护粒度与编码表，选取覆盖 `[lock-offset, lock-offset + lock-size)` 的最小合法保护区（如最小支持 4 KiB 块且请求 5 KiB 时自动锁 2×4 KiB = 8 KiB）；若同时指定 `--bin`，在烧录校验完成后执行。 |
| `--lock-offset` | `lock-offset` | 可选，保护起始偏移，默认 `0`（仅与 `--lock-size` 配合使用；未传 `--lock-size` 而指定非零 `--lock-offset` 时报错）。 |
| `--relock` | `relock` | 可选布尔开关，默认 `false`。须与 `--bin` 一起使用，且与 `--lock-size`/`--lock-offset` 互斥。先读取并记住当前状态寄存器的写保护配置，再无条件解除写保护，完成烧录与校验后按原配置重新加锁并回读核验（烧录失败或取消时不重新加锁）。 |
| `--chip` | `chip` | 可选，默认 `n20`；目前内置 `n20`。芯片配置定义 eSRAM 起始地址/容量、SYSCTL 基址与时钟方案、SSI 基址与门控/复位位、SFC 寄存器/映射内存基址与门控位、UART 基址与门控/复位位/波特率，不同芯片各自维护配置，不硬编码。 |
| `--sfc` | `sfc` | 可选布尔开关，默认 `false`（走 SSI 控制器）。置 `true` / 传入 `--sfc` 时烧录到 SFC 控制器控制的 Flash：通过 SFC 命令寄存器探测 JEDEC ID/SFDP、管理写保护并发送块擦除指令，通过 SFC 映射内存基址（N20 为 `0x28000000`）直接读写 Flash 数据。 |
| `--4line` / `--2line` / `--1line` | `4line` / `2line` / `1line` | 可选互斥布尔开关。默认省略时自动按 **4 线 (`0x6B`/`0x32`) -> 2 线 (`0x3B`/`0xA2`或`0x02`) -> 1 线 (`0x03`/`0x02`)** 分级探测并动态扫描 `RX_SAMPLE_DLY` 最佳通过窗口中值；显式指定时强制按该线宽运行（若硬件不支持则报错退出）。 |
| `--25mhz` | `25mhz` | 可选布尔开关，默认 `false`。表示目标无 SYSCTL 模块、无法修改时钟：跳过全部 SYSCTL 时钟/门控/复位寄存器访问，固定 `APB = 25 MHz`。 |
| `--ssi-base` | `ssi-base` | 可选，仅 SSI 模式有效；省略时使用所选 `--chip` 的默认 `ssi_base`（`n20` 为 `0x30006000`）。支持无符号 32 位十六进制或十进制地址，连接前校验非零且 4 字节对齐。与 `--sfc` 同时指定时报错。 |
| `--sfc-reg-base` | `sfc-reg-base` | 可选，仅 `--sfc` 模式有效；省略时使用所选 `--chip` 的默认 `sfc_reg_base`（`n20` 为 `0x10041000`），非零且 4 字节对齐。 |
| `--sfc-mem-base` | `sfc-mem-base` | 可选，仅 `--sfc` 模式有效；省略时使用所选 `--chip` 的默认 `sfc_mem_base`（`n20` 为 `0x28000000`），非零且 4 字节对齐。 |
| `--gdb-server` | `gdb-server` | 指定 TCP `主机:端口`，如 `192.169.3.10:2331`。建议省略时默认 `127.0.0.1:2331`，兼容本机用法；显式地址连接失败直接报错。 |

- CLI 同时接受 `--值名 值` 和 `--值名=值`。JSON 数值字段可用非负整数或字符串；带单位及十六进制须用字符串。`flash-addr`、`bin-offset`、`size` 使用同一套非负数值解析：支持十进制无后缀、`0x` 十六进制，或十进制后接不区分大小写的 `B`/`byte`/`bytes`、`K`/`KB`、`M`/`MB`。`B` 为字节，`K = 1024`，`M = 1024 × 1024`；例如 `100B = 100`、`100byte = 100`、`100K = 102400`、`100kb = 102400`、`1M = 1048576`。十六进制末尾的 `B` 按十六进制数字解析（`0x10B = 267`，不表示字节单位）。`ssi-base` 不接受单位后缀，仅接受 `0x` 十六进制或十进制无符号 32 位整数，拒绝 `0` 和未按 4 字节对齐的地址。
- `gdb-server` 仅支持 IPv4 和主机名，不支持 IPv6（含带方括号的 IPv6 地址，解析时直接拒绝），端口范围 `1..65535`。记录配置地址及实际连接的对端。该地址指向 RSP 服务，由用户预先启动。
- 连接前用 `u64` 检查单位乘法、长度减法、两端地址加法。拒绝负数、小数、未知单位、空区间、文件越界、地址溢出、非法 `ssi-base` 和未知芯片。打开文件并确定所选区间，随后用同一个文件句柄精确读取每个扇区所需的字节，短读时在擦除当前扇区之前报错。
- 连接后先初始化时钟与串口，再初始化 SSI 并读取 JEDEC ID，按已核实的型号表确定实际容量和擦写几何。首次擦除前再次校验完整目标区间及覆盖的扇区。不能识别的型号、地址模式不明或范围超限均报错，禁止截断、回绕或自动改写地址。

## 2. 工程划分与复用

```text
独立 ELF ─┐
          ├─ ssi_flash_gdb_download ─ croft_cortex_m3_debug ─ TCP/RSP ─ GDB Server
Croft ────┘                                                               │
                                                         调试端口访问目标总线（CPU 停机）
                                                                          ├─ eSRAM（4 KiB 扇区缓冲）
                                                                          ├─ SYSCTL（PLL/总线时钟、门控、复位）
                                                                          ├─ UART（串口初始化与状态输出）
                                                                          └─ SSI 寄存器/FIFO（基址参数化）→ SPI NOR
```

| 拟新增位置（相对 `crates/ssi-flash-gdb-download/`） | 职责 |
|---|---|
| `src/main.rs` | 用 `clap` 解析 CLI，调用库，输出进度与错误，处理 Ctrl+C 和退出码。 |
| `src/lib.rs`、`src/request.rs` | 公开请求、校验、切片、进度、取消和结果类型；CLI 与 Croft 使用相同的单位、范围与 `ssi-base` 解析。 |
| `src/download.rs` | 管理独占连接、时钟/串口/SSI 初始化编排、逐扇区循环、eSRAM 暂存与局部覆盖、写回校验、串口与主机双通道进度及收尾。 |
| `src/chip/mod.rs`、`src/chip/n20.rs` | 定义芯片配置抽象 `ChipConfig`（eSRAM、SYSCTL/时钟配置、SSI 基址与门控/复位位、UART 基址与门控/复位位/波特率）及芯片查找表；`n20.rs` 实现 N20 具体配置与时钟切换逻辑。 |
| `src/uart.rs` | 基址无关的 DW_apb_uart 驱动：接收 `uart_base` 及门控/复位描述，按 APB 时钟完成初始化，并在 Flash 读/擦除/写各节点输出串口状态与刷空 FIFO。 |
| `src/ssi.rs` | 基址无关的 DW_apb_ssi 驱动：接收来自芯片配置（或覆盖参数）的 `ssi_base`，全部按 `ssi_base + offset` 访问寄存器，独立探测 TX/RX FIFO 深度并管理片选、水位、错误和超时。 |
| `src/sfc.rs` | 基址无关的 SFC 控制器驱动（参考 `spiburn/src/sfc.c`）：接收来自芯片配置（或覆盖参数）的 `sfc_reg_base` 与 `sfc_mem_base`，通过命令寄存器读 JEDEC ID、管理写保护与执行 4 KiB 擦除，并通过 `sfc_mem_base + offset` 直接读写 Flash。 |
| `src/nor.rs` | 识别 Flash 型号（含 SSI 常见型号及 SFC 板载 `GD25WQ16E` `0xC86515` 等）、检查容量和寻址模式，执行读、写使能、擦除、页编程及状态轮询。 |
| `src/protect.rs` | 按 Flash 型号定义硬件写保护位编码（Winbond SEC/TB/BP/CMP、GigaDevice BP4..0/CMP、Macronix BP3..0/TB、Micron/ISSI BP/TB），实现 `--unlock` 无条件清除保护与 `--lock-size`/`--lock-offset` 最小保护区域求解与状态寄存器回读核验。 |

在根 `Cargo.toml` 增加 workspace member。新包同时提供 `[lib]` 和 `[[bin]]`，将 CLI 依赖放到 `cli` feature；根包在 `cortex-m3-debug` 下可选依赖该库并关闭其默认 CLI feature。拟用以下命令分别构建：

```sh
cargo build --release -p ssi-flash-gdb-download --bin ssi-flash-gdb-download
cargo build --release -p ssi-flash-gdb-download --lib --no-default-features
```

库拟提供 `DownloadRequest::prepare()` 和 `download(plan, progress, cancel) -> Result<DownloadReport, DownloadError>`。前者生成包含文件句柄、源区间、目标范围和已解析芯片配置（含最终生效的 `ssi_base`）的计划；后者同步执行，在调用方的工作线程中运行。进度事件包括阶段、扇区序号、文件偏移、当前 Flash 地址、已校验字节和总字节。报告包含 JEDEC ID、实际对端、生效的 `ssi_base`、写入范围、擦除及校验扇区数、耗时。库通过回调上报主机进度，同时在板端通过 UART 输出硬件状态日志。

### `croft-cortex-m3-debug` 的最小扩展

当前 `src/lib.rs` 将 `rsp` 和 `session` 声明为私有模块。`Session::attach` 要求 `program` 并加载调试 ELF，不能直接用来处理用户的 `.bin`。拟在该 crate 内提供一个公开的 `FlashTarget` 窄接口，内部持有现有 `rsp::Client`：

| 能力 | 复用或补充 |
|---|---|
| 连接、协商、目标检查 | 复用 `connect`、`peer`、`init`：确认 all-stop、寄存器布局、M3 CPUID。沿用连接 5 秒、单次请求 2 秒的初始值。 |
| eSRAM 访问 | 复用 `mem`、`write_mem`，按 `PacketSize` 分包。一次 `mem` 最多 4096 字节，正好覆盖一个扇区。每次读写均限于第 3.5 节的 4 KiB 缓冲区。 |
| 寄存器访问 | 提供 `read32`、`write32`，按 4 字节对齐、小端编解码，每次向单个 MMIO 地址发送一条 `m地址,4` 或 `M地址,4:数据`。报文放不下就报错，禁止拆成多次窄访问。 |
| 停机控制 | 沿用 `init` 对 `?` 停止应答的检查。要求 GDB Server 已将目标停住，且停机期间调试端口可访问总线、外设时钟（UART/SSI）可运行。任务中不改 PC/SP、不发运行或单步命令，结束时保持停机。 |
| 写入策略 | 共享 `session::writes_enabled()` 的判断，`CROFT_M3_ALLOW_WRITES=0` 时在连接前拒绝任务。下载库只访问所选芯片配置的 eSRAM、SYSCTL、UART 与 SSI 寄存器区间。 |

单个任务仅有一个 RSP 所有者。主机无需安装 `arm-none-eabi-gdb`、Python 或单独的下载器。保持依赖方向为 `Croft → 下载库 → 调试库`，芯片寄存器、时钟、串口与 Flash 指令归下载工程。

## 3. 主机通过 GDB 直接控制目标芯片

参考目录：`/root/proj/n20/n20-fw-rt/bsp/mucse/spiburn/`（辅以同仓库 `libraries/N20_HAL/Inc/` 与 `libraries/HAL_Drivers/uart/drv_uart.c` 核对硬件寄存器与复位位）。将参考源码中的时钟、串口、SSI 寄存器访问顺序和 Flash 指令实现为主机 Rust 函数。目标端只使用现有硬件，不下载或执行任何烧录代码。RSP 的 `m`/`M` 访问内存映射外设，`p`/`P` 访问的是 CPU 核心寄存器。

所有外设寄存器地址均由 `外设基址 + 寄存器偏移` 运行时计算。例如在 N20（`ssi_base = 0x30006000`）下，读 `SSI_SR`（`ssi_base + 0x28`）的 RSP 负载为 `m30006028,4`，向 `SSI_SER`（`ssi_base + 0x10`）写入 `1` 为 `M30006010,4:01000000`。若切换为其他芯片或传入不同的 `--ssi-base`，同一套驱动会自动改写为对应基址的 RSP 地址。RSP 指定内存区间，底层总线访问宽度取决于 GDB Server 和调试探针。实板需要确认对齐的 4 字节请求对应一次 32 位外设访问，并关闭外设读缓存、预读及写合并。`SSI_DR` / `UART_RBR` 读出会弹出 FIFO 数据，`SSI_ICR` 读取会清除中断，不能批量扫寄存器或在响应丢失后盲目重读。

### 3.1 芯片配置与基址参数化（拒绝硬编码）

不同芯片的 eSRAM、SYSCTL、SSI、UART 基址及复位/时钟门控位均可能不同。下载库将芯片差异全部收敛到 `ChipConfig`，通用驱动模块（`ssi.rs`、`uart.rs`、`nor.rs`）**只保存寄存器偏移量，禁止出现任何绝对物理地址常量**。

```rust
pub struct RegBit {
    pub reg_offset: u32, // 相对 sysctl_base 的偏移
    pub bit: u8,         // 0..15；高 16 位为对应写使能掩码 (1 << (16 + bit))
}

pub struct ChipConfig {
    pub name: &'static str,
    pub esram_base: u32,
    pub esram_size: u32,
    pub osc_clk_hz: u32,
    pub sysctl_base: u32,
    pub ssi_base: u32,              // 默认 SSI 基址，可被 --ssi-base 覆盖
    pub ssi_clk_gate: Option<RegBit>,
    pub ssi_reset: Option<RegBit>,
    pub uart_base: u32,             // 默认串口基址
    pub uart_clk_gate: Option<RegBit>,
    pub uart_reset: Option<RegBit>,
    pub uart_baud: u32,
}
```

首版内置芯片 `n20` 的核实取值如下（来源：`hw_regs.h`、`uart_dev.h`、`sysctl_reset.h`、`spiburn/src/ssi.c`）：

| 配置项 | `n20` 取值 | 说明 |
|---|---|---|
| `esram_base` / `esram_size` | `0x20000000` / `512 KiB`（`0x80000`） | 烧录固定复用前 4 KiB `[0x20000000, 0x20001000)` |
| `osc_clk_hz` | `25_000_000`（25 MHz） | 参考晶振频率 `BSP_OSC_CLK_MHZ` |
| `sysctl_base` | `0x30007000` | SYSCTL 基址 |
| `ssi_base` | `0x30006000` | SSI 控制器基址（不同芯片只需修改此项或传 `--ssi-base`） |
| `ssi_clk_gate` | `sysctl_base + 0x24`, bit `11` | `spi_ctrl_apb` 时钟门控 |
| `ssi_reset` | `sysctl_base + 0x34`, bit `6` | `spi` 外设复位（写掩码 bit `22`） |
| `uart_base` | `0x30002000` | UART0 控制台基址（N20 UART1 为 `0x30003000`） |
| `uart_clk_gate` | `sysctl_base + 0x24`, bit `8` | `uart0` 时钟门控（UART1 为 bit `9`） |
| `uart_reset` | `sysctl_base + 0x34`, bit `3` | `uart0` 外设复位（写掩码 bit `19`；UART1 为 bit `4`） |
| `uart_baud` | `115200` | 默认 115200 8N1 |
| `sfc_reg_base` | `0x10041000` | SFC 寄存器基址（`--sfc` 模式使用，可被 `--sfc-reg-base` 覆盖） |
| `sfc_mem_base` | `0x28000000` | SFC 内存映射 Flash 基址（`--sfc` 模式直接读写，可被 `--sfc-mem-base` 覆盖） |
| `sfc_ahb_clk_gate` / `sfc_clk_gate` | `sysctl+0x24` bit `5` / `sysctl+0x28` bit `15` | `sfc_ahb` 与 `sfc` 时钟门控（来源 `sysctl_reset.h`） |

未来新增其他芯片（如不同代际或衍生 SoC）时，只需在 `src/chip/` 下新增对应 `ChipConfig` 并注册到芯片表，实现该芯片的时钟初始化钩子即可复用全部 `uart.rs`、`ssi.rs`、`nor.rs` 与 `download.rs` 逻辑。

**通用驱动寄存器偏移约定：**

- **DW_apb_ssi（相对 `ssi_base`）**：`CTRLR0(+0x00)`、`CTRLR1(+0x04)`、`SSIENR(+0x08)`、`SER(+0x10)`、`BAUDR(+0x14)`、`TXFTLR(+0x18)`、`RXFTLR(+0x1C)`、`TXFLR(+0x20)`、`RXFLR(+0x24)`、`SR(+0x28)`、`IMR(+0x2C)`、`ISR(+0x30)`、`RISR(+0x34)`、`ICR(+0x48)`、`DMACR(+0x4C)`、`DMATDLR(+0x50)`、`DMARDLR(+0x54)`、`SSI_VERSION(+0x5C)`、`DR(+0x60)`、`RX_SAMPLE_DLY(+0xF0)`、`SPI_CTRLR0(+0xF4)`。
- **DW_apb_uart（相对 `uart_base`）**：`RBR/THR/DLL(+0x00)`、`DLH/IER(+0x04)`、`IIR/FCR(+0x08)`、`LCR(+0x0C)`、`MCR(+0x10)`、`LSR(+0x14)`、`USR(+0x7C)`、`DLF(+0xC0)`、`CPR(+0xF4)`。

### 3.2 时钟初始化（参考 `spiburn/src/main.c::SystemInit`）

参考 `spiburn/src/main.c:284-296` 的 `SystemInit()` 与 `spiburn/src/pll.c`、`startup_gcc.S`：

```c
rt_hw_pll_set(25, 25);
rt_hw_ahb_clk_set(25);
rt_hw_apb_clk_set(25);
rt_hw_axi_clk_set(25);
rt_hw_sfc_clk_set(25 * 1024);
```

在 `spiburn` 固件中，`startup_gcc.S` 在进入 `SystemInit()` **之前** 先向 `OSC_TO_PLL`（`sysctl_base + 0x2C`）写入 `0xFFFF0000` 将总线切到 25 MHz OSC，避免复位 PLL 时正在运行的总线失锁。主机通过 GDB 直控时不执行 `startup_gcc.S`，因此必须按以下**安全顺序**通过 RSP 执行时钟初始化（所有 SYSCTL 寄存器高 16 位为写使能掩码）：

1. **先将各时钟域切至 25 MHz OSC**（等价于 `rt_hw_ahb_clk_set(25)`、`rt_hw_apb_clk_set(25)`、`rt_hw_axi_clk_set(25)`、`rt_hw_sfc_clk_set(25 * 1024)`）：
   - 向 `OSC_TO_PLL`（`sysctl_base + 0x2C`）写入各域清零掩码（`0 = 25 MHz OSC`，`1 = PLL`）：
     - `PLL_AXI`（bit `0`）：`write32(sysctl_base + 0x2C, (1 << 16) | 0)`
     - `PLL_APB`（bit `1`）：`write32(sysctl_base + 0x2C, (1 << 17) | 0)`
     - `PLL_AHB`（bit `2`）：`write32(sysctl_base + 0x2C, (1 << 18) | 0)`
     - `PLL_SFC`（bit `4`）：`write32(sysctl_base + 0x2C, (1 << 20) | 0)`
     - （亦可合并为一次写 `((BIT(0)|BIT(1)|BIT(2)|BIT(4)) << 16) | 0`，即 `0x0017_0000`，再读回确认这四位均为 `0`。）
2. **设置 PLL0 / PLL1 为 25 MHz Bypass**（严格对应 `rt_hw_pll_set(25, 25)` 在 `pll.c:333-419` 的寄存器操作）：
   - 拉低 PLL0/PLL1 复位：`write32(sysctl_base + 0x30, ((BIT(14) | BIT(15)) << 16) | 0)`（`0xC000_0000`）。
   - 设置 PLL0 bypass：`write32(sysctl_base + 0x04, (BIT(8) << 16) | BIT(8))`（`0x0100_0100`，`PLL_BYPASS = 1`）。
   - 设置 PLL1 bypass：`write32(sysctl_base + 0x0C, (BIT(8) << 16) | BIT(8))`（`0x0100_0100`，`PLL_BYPASS = 1`）。
   - 因两路均为 25 MHz bypass（`sel == 0`），按 `pll.c` 逻辑无需释放 PLL 复位，也无需等待 `PLL_SLIP_REG`（`+0xA0`）。
3. **回读校验与 APB 时钟计算**：
   - 读回 `OSC_TO_PLL`（`+0x2C`）确认 bit 0/1/2/4 均为 `0`，读回 `PLL0_SEL_REG`（`+0x04`）与 `PLL1_SEL_REG`（`+0x0C`）确认 `PLL_BYPASS`（bit 8）均为 `1`。
   - 按 `rt_hw_apb_clk_get_khz()` 逻辑读取 `OSC_TO_PLL`（以及若仍走 PLL 时读取 `PLL1` 与 `APB_DIV_REG +0x18`），确认当前 `apb_clk_hz == 25_000_000` 后传递给 UART 和 SSI 分频计算；若回读状态不符则直接报错并中止，防止波特率和 SPI 频率错乱。
4. **使能外设时钟门控**：
   - 检查并使能芯片配置中声明的 `uart_clk_gate`（N20 为 `sysctl_base + 0x24` bit 8）和 `ssi_clk_gate`（N20 为 `sysctl_base + 0x24` bit 11），按 `(1 << (16 + bit)) | (1 << bit)` 写入并读回确认，避免前置固件关闭了外设门控导致后续寄存器无响应。
5. **不执行 `rt_hw_sysctl_remap_0(REMAP_SRAM)`**：
   - 主机全程停机且按绝对物理地址访问 eSRAM，不依赖 0 地址重映射，避免改动芯片原有的向量表映射配置。

### 3.3 串口初始化与 Flash 状态输出

参考 `spiburn/src/uart.c` 与 `libraries/HAL_Drivers/uart/drv_uart.c`。在**时钟初始化完成、确认 `apb_clk_hz` 之后，SSI 初始化之前**执行串口初始化（与 `main.c::SystemInit()` 顺序一致）。

> **实例与复位位核实：** `hw_regs.h`、`uart_dev.h` 与 `drv_uart.c:760-766` 明确确认 N20 的 `UART0` 基址为 `0x30002000`（门控 `sysctl_base + 0x24` bit 8，复位 `sysctl_base + 0x34` bit 3），`UART1` 基址为 `0x30003000`（门控 bit 9，复位 bit 4）。`spiburn/src/uart.c` 虽定义 `UART_BASE = 0x30002000`（注释为 uart0），但误调用了 `rt_hw_clk_reset_uart1()`（bit 4）。本方案严格按芯片配置绑定 `uart_base` 与对应的门控/复位位，对 N20 UART0 复位 bit 3。

#### 3.3.1 UART 初始化步骤（全相对 `uart_base` 偏移）

1. **门控与复位**：按 `ChipConfig::uart_clk_gate` 打开时钟门控；若配置了 `uart_reset`，按 `SYSCTL` 写掩码拉低复位位（写 `0`）、短暂等待（主机侧 sleep 1 ms 或等待一次 RSP 往返）、再释放复位位（写 `1`）。
2. **计算分频系数**（沿用 `uart.c` / `drv_uart.c` 公式）：
   ```text
   baud_div = apb_clk_hz / (baud_rate * 16)
   dlh      = (baud_div >> 8) & 0xFF
   dll      = baud_div & 0xFF
   dlf      = (apb_clk_hz / baud_rate) & 0x0F
   ```
   以 N20（`apb_clk_hz = 25_000_000`、`baud_rate = 115200`）为例：`baud_div = 13`（`DLH = 0x00`、`DLL = 0x0D`），`DLF = 217 & 0x0F = 0x09`，实际波特率约为 `115207 bps`（误差 `0.006%`）。
3. **配置寄存器（115200、8N1、开启并复位 FIFO）**：
   - `write32(uart_base + 0x04, 0x00)`（`IER = 0`，禁用全部 UART 中断）。
   - `write32(uart_base + 0x0C, 0x83)`（`LCR`：8 位数据 `0b11`、1 停止位 `0`、无校验 `0b00`、置位 `DLAB = 1`）。
   - 依次写 `DLH(+0x04) = dlh`、`DLL(+0x00) = dll`、`DLF(+0xC0) = dlf`。
   - `write32(uart_base + 0x0C, 0x03)`（清除 `DLAB`，保持 8N1）。
   - 读 `CPR(+0xF4)` 记录 FIFO 参数；按 `drv_uart.c` 注释，N20 未启用 `UART_ADD_ENCODED_PARAMS` 时 `CPR` 可能读回 `0`，但硬件具备 16 字节 FIFO 且支持 `USR`。
   - `write32(uart_base + 0x08, 0x00)`（`FCR = 0`），随后 `write32(uart_base + 0x08, 0x07)`（使能 TX/RX FIFO 并复位收发 FIFO，触发级别 0）。
   - `write32(uart_base + 0x10, 0x00)`（`MCR = 0`）。

#### 3.3.2 通过 GDB RSP 发送串口日志的流控与超时

主机经 RSP 写 `THR(+0x00)` 输出字节时，需兼顾**不丢字节、不卡死、控制 RSP 往返开销**：

- **流控策略**：发送一段字符串时，先轮询 `LSR(+0x14)` 的 `THRE`（bit 5，TX 保持寄存器/FIFO 空），确认空闲后可按芯片已知安全突发长度（默认保守逐字节轮询 `LSR.THRE`；若已确认 16 字节 FIFO 可用且 `LSR.THRE == 1`，一次最多连续写入 ≤16 字节至 `THR` 后再次检查 `LSR.THRE`）写入字节，显著减少 RSP 往返次数。
- **刷空（flush）**：每条关键状态（或任务结束/出错断开前）轮询 `LSR(+0x14)` 的 `TEMT`（bit 6，发送移位寄存器与 FIFO 均空），确保最后字符已从引脚发出。
- **超时保护**：每次等待 `THRE` / `TEMT` 设置独立超时（例如单次等待上限 500 ms），禁止像裸机代码那样无条件 `while (1)` 轮询；超时时报错并记录 `uart_base` 与 `LSR` 读值。

#### 3.3.3 Flash 读 / 擦除 / 写串口状态输出规范

采用简洁紧凑的单行 ASCII 文本（`\r\n` 结尾），以**操作级 / 扇区级**输出，既包含定位所需的全部字段（操作类型、启动/完成状态、用途、十六进制 Flash 地址、字节大小、结果或失败原因），又避免在底层按页或 FIFO 分片循环中过度刷屏拖慢 RSP 传输。

| 阶段 / 操作 | 触发时机 | 必须包含的字段 | 输出格式示例 |
|---|---|---|---|
| 初始化启动 | UART 初始化完成 | 芯片名、APB 时钟、生效 `ssi_base`、`uart_base` | `[ssi-flash] start chip=n20 apb=25MHz ssi=0x30006000 uart=0x30002000\r\n` |
| Flash 探测 | SSI 初始化与 JEDEC ID 校验完成 | JEDEC ID、实测 `tx_depth`/`rx_depth`、总目标地址与总大小、扇区数 | `[ssi-flash] probe id=0xef4017 fifo=16/16 addr=0x00010000 size=102400 sectors=25\r\n` |
| **Flash 读**（预读原扇区 / 擦后校验 / 写后校验） | 每次整扇区读取前 & 完成后 | `read`、`start`/`done`、用途（`pre-read`/`erase-check`/`verify`）、`addr`、`size`、校验结果（`pass`/`fail` 及首个差异） | `[ssi-flash] read start (pre-read) addr=0x00010000 size=4096\r\n`<br>`[ssi-flash] read done (pre-read) addr=0x00010000 size=4096\r\n`<br>`[ssi-flash] read start (verify) addr=0x00010000 size=4096\r\n`<br>`[ssi-flash] read done (verify) addr=0x00010000 size=4096 pass\r\n` |
| **Flash 擦除** | 每次 4 KiB 扇区擦除前 & WIP 清零后 | `erase`、`start`/`done`、`addr`、`size`、扇区进度 `sector=i/total` | `[ssi-flash] erase start addr=0x00010000 size=4096 sector=1/25\r\n`<br>`[ssi-flash] erase done addr=0x00010000 size=4096 sector=1/25\r\n` |
| **Flash 写入** | 每次 4 KiB 扇区写回前 & 全部页编程完成后 | `write`、`start`/`done`、`addr`、`size`、扇区进度 `sector=i/total` | `[ssi-flash] write start addr=0x00010000 size=4096 sector=1/25\r\n`<br>`[ssi-flash] write done addr=0x00010000 size=4096 sector=1/25\r\n` |
| 完成 / 失败 / 取消 | 全部完成或异常退出前（随后 flush） | 状态（`ok`/`error`/`cancelled`）、范围或出错阶段、出错精确地址/大小/原因 | `[ssi-flash] finish ok addr=0x00010000 size=102400 sectors=25\r\n`<br>`[ssi-flash] error stage=write addr=0x00010200 size=256 reason=wip-timeout\r\n` |

注：对于底层单页/单片段失败（如页编程 WIP 超时、WEL 未置位或校验首字节不符），错误行中的 `addr` 和 `size` 打印精确的失败页/字节地址与相关长度，便于实板串口直接定位故障点。

### 3.4 SSI 初始化与动态探测 TX/RX FIFO 深度

参考 `spiburn/src/ssi.c` 的 `ssi_reset`、`ssi_init`、`ssi_clk_set`、`ssi_detch_tx_rx_fifo_depth` 及 `flash_*`：

| 步骤 | 设计取值及动作（所有 SSI 寄存器地址均为 `ssi_base + offset`） |
|---|---|
| 复位与版本检查 | 先写 `SSIENR(+0x08) = 0`。若 `ChipConfig::ssi_reset` 存在（N20 为 `sysctl_base + 0x34` bit 6，写掩码 bit 22），拉低复位、延时、释放复位，再次确认 `SSIENR = 0`。读取 `SSI_VERSION(+0x5C)` 检查版本高字节为 `'4'`；恢复默认寄存器并写 `IMR(+0x2C) = 0`、`DMACR(+0x4C) = 0`，读 `ICR(+0x48)` 清除旧中断。 |
| 频率与模式 | 初始化、写/擦除、读的请求频率分别为 7、5、25 MHz。`BAUDR(+0x14)` 取不超目标频率且不超 25 MHz 的最小合法偶数（`2..=65534`），基于实测 `apb_clk_hz` 计算；APB 为 25 MHz 时分别取 `4`、`6`、`2`（实际 6.25、约 4.17、12.5 MHz）。使用 CS0、单线 1-1-1、8 位帧，写用 TX-only，读用 EEPROM 模式并设置 `CTRLR1(+0x04) = 帧数 - 1`。 |
| NOR 指令 | `0x9F` 读 JEDEC ID、`0x05` 读状态、`0x06` 写使能、`0x20` 擦 4 KiB、`0x02` 页编程、`0x03` 读。地址高字节先发。每次擦写前确认 WEL，之后等待 WIP 清零；保持检查 `SR`、`RISR`、FIFO 计数及 BUSY/TFE。 |

首版按已验证的三字节地址模式设计，最大结束地址（不含）为 `0x01000000`，同时受实际容量限制。参考代码的 `0xC5` 分段只出现在部分读写路径，擦除未同步切段。对需要扩展地址的型号，须先验证该型号的选段、跨段擦写与回读、退出恢复，再开放支持。`flash-addr` 是 SSI Flash 地址，不解释 `main.c` 的 SFC 高位标记。

#### 3.4.1 动态探测 TX/RX FIFO 深度

参考 `src/ssi.c:472–495` 的 `ssi_detch_tx_rx_fifo_depth()` 和 `src/ssi.c:636–658` 的 `ssi_init()`。每次初始化 SSI 时，主机通过 GDB 分别试写并读回两个阈值寄存器，得到以帧为单位的 `tx_depth` 和 `rx_depth`。两者可以不同，不能从当前 FIFO 占用量推断容量。

| 方向 | 探测用阈值寄存器 | 传输时查询的当前帧数 | 探测后设置的阈值 |
|---|---|---|---|
| TX | `TXFTLR`（`ssi_base + 0x18`，N20 为 `0x30006018`） | `TXFLR`（`ssi_base + 0x20`，N20 为 `0x30006020`） | `0` |
| RX | `RXFTLR`（`ssi_base + 0x1C`，N20 为 `0x3000601C`） | `RXFLR`（`ssi_base + 0x24`，N20 为 `0x30006024`） | `rx_depth - 1` |

1. 完成 SSI 复位和版本检查，保持 `SSIENR=0`、`SER=0`，屏蔽中断并读 `ICR` 清除旧状态。
2. 先探测 `TXFTLR`，再独立探测 `RXFTLR`。对每个寄存器从 `0` 到 `256`（含）逐值执行 `write32(reg, d)`、`read32(reg)`。**首次成功读回的值与写入值不一致时，深度就是 `d`**，因为最大可写阈值为 `d - 1`。使用 `u32` 保存试写值，避免 `256` 被截断为 `0`。
3. RSP 读写失败、深度为零或试到 `256` 仍全部匹配时，报告寄存器地址和探测结果，终止初始化，不回退到固定深度。当前事务要求 `tx_depth >= 5`（命令、三字节地址及至少一字节数据）、`rx_depth >= 3`（一次读取 JEDEC ID），不满足时在擦除前报错。
4. 设置分频、清空 RX FIFO，按表中数值重新写入阈值并读回确认。将两个深度记录到本次 SSI 会话、主机日志与串口 `probe` 状态行，供第 3.6 节使用。逐扇区循环复用探测结果，SSI 复位后重新探测。

### 3.5 eSRAM 布局与扇区映射

eSRAM 起始地址和容量由 `ChipConfig` 指定。以 `n20` 为例：

| `chip` | `esram_base` | `esram_size` | 可用地址（左闭右开） |
|---|---|---|---|
| `n20` | `0x20000000` | `512 × 1024 = 0x80000` 字节 | `[0x20000000, 0x20080000)` |

512 KiB 是 N20 的物理容量。烧录只占用 `[esram_base, esram_base + 0x1000)`（N20 为 `[0x20000000, 0x20001000)`），保存**当前 Flash 扇区最终应有的全部 4096 字节**。每轮从同一基址开始使用，只有当前扇区校验通过后才能复用。执行期间独占目标，避免其他总线主设备修改该区域或操作 SSI。

按 Flash 扇区边界切分，文件偏移无需对齐。令 `total` 为选定的文件字节数，`done` 为已校验的文件字节数，初始值为 `0`。只要 `done < total`，就计算：

```text
file_pos      = bin_offset + done
flash_pos     = flash_addr + done
sector_offset = flash_pos % 4096
sector_base   = flash_pos - sector_offset
n             = min(total - done, 4096 - sector_offset)
patch_addr    = esram_base + sector_offset
```

`n` 是本轮取自 BIN 的字节数，擦除和写回的范围始终为 `[sector_base, sector_base + 4096)`。`n == 4096` 表示完整覆盖；`n < 4096` 表示需要先读原扇区，包括未对齐的首扇区和不足 4 KiB 的尾扇区。

示例（N20，`esram_base = 0x20000000`）：`bin-offset=10K`、`size=4106`、`flash-addr=0x10FFE`。虽然文件数据只比 4 KiB 多 10 字节，目标区间却涉及三个扇区：

| 轮次 | 文件区间 | BIN 覆盖的 eSRAM 区间 | Flash 扇区及处理 |
|---|---|---|---|
| 1 | `[0x2800, 0x2802)` | `[0x20000FFE, 0x20001000)` | 先读 `0x10000` 扇区，覆盖末尾 2 字节 |
| 2 | `[0x2802, 0x3802)` | `[0x20000000, 0x20001000)` | `0x11000` 扇区，直接写入 4096 字节 |
| 3 | `[0x3802, 0x380A)` | `[0x20000000, 0x20000008)` | 先读 `0x12000` 扇区，覆盖开头 8 字节 |

### 3.6 SSI 事务与 FIFO 时序

**主机通过 GDB 在 eSRAM 与 SSI FIFO 之间搬运数据。** 读原扇区时，主机从 `SSI_DR`（`ssi_base + 0x60`，N20 为 `0x30006060`）取出数据，再用 RSP `M` 写入 eSRAM。写回时，主机用 `m` 读取已准备好的 4 KiB eSRAM 内容，按页和 FIFO 容量拆分，逐帧写入固定的 `SSI_DR` 地址。RSP 往返时间远大于 SPI 帧间隔，因此必须在启动传输前保证一笔命令可独立完成。

1. 读取 `SR` 确认空闲，关闭 `SSIENR`，令 `SER=0`，配置 `CTRLR0`、`CTRLR1`、`SPI_CTRLR0`、`BAUDR`，清理旧状态。开启 `SSIENR`，保持片选未使能。
2. **发送**：确认 `TXFLR=0`，把命令、三字节地址（若有）及本次数据全部预装到 TX FIFO，核对 `TXFLR` 等于预装帧数后写 `SER=1`。单次页编程数据上限为 `min(剩余字节, 256 - (地址 % 256), tx_depth - 4)`。每个片段均为独立的写使能、页编程、等待完成事务。开始擦除前，须根据实测深度确认所选 Flash 允许所需次数的同页分次编程。
3. **接收**：确认 `RXFLR=0`，EEPROM 读模式下取 `N = min(剩余字节, rx_depth, CTRLR1 可表示的最大帧数)`，写入 `CTRLR1=N-1`，预装命令和地址，再启用片选。硬件收满约定帧数并空闲后，确认 `RXFLR=N`，逐次从同一 `DR` 地址取出 `N` 个字节。长读按地址递增拆成独立事务。
4. 每笔事务检查 `RISR`、`SR.BUSY`、`SR.TFE` 和 FIFO 计数，确认没有溢出、下溢或冲突后释放片选、关闭 SSI。实板先验证 `SER=0` 时可预装、`SER=1` 后一笔传输片选连续，以及停机状态下外设能独立完成传输。

### 3.7 SFC 控制器模式（`--sfc`，参考 `spiburn/src/sfc.c`）

当用户指定 `--sfc`（或 Croft 配置 `"sfc": true`）时，主机改为控制目标芯片的 SFC 控制器烧录片上/SFC NOR Flash。所有寄存器和映射地址按 `sfc_reg_base + offset` 与 `sfc_mem_base + flash_offset` 动态计算，绝不硬编码绝对地址。

- **寄存器偏移（相对 `sfc_reg_base`，N20 为 `0x10041000`）**：`START(+0x00)`、`DATA(+0x04)`、`CMD(+0x08)`、`ADDR(+0x0C)`、`CTRL1(+0x10)`、`CTRL2(+0x14)`、`JUSTIFY(+0x18)`、`HOLD_WP(+0x1C)`、`MEM_CMD(+0x20)`、`MEMRD(+0x24)`、`CACHE(+0x30)`、`PAGE_MEMWR(+0x34)`。
- **初始化**：
  1. 在第 3.2 节时钟初始化中已将 SFC 时钟域（`OSC_TO_PLL` bit 4）切至 25 MHz OSC；SFC 初始化进一步确保 `sfc_ahb_clk_gate`（N20 `sysctl+0x24` bit 5）与 `sfc_clk_gate`（N20 `sysctl+0x28` bit 15）均已开启。
  2. 不对 SFC 执行硬复位（避免清掉芯片上电/Boot 配好的 `MEM_CMD`/`MEMRD` 内存映射读模式寄存器），记录并关闭 `SFC_CACHE(+0x30) = 0`，防止通过 `sfc_mem_base` 回读校验时命中旧缓存。
- **命令收发与 JEDEC ID / 写保护**：
  - 发送命令：写 `CMD = cmd << 24`，写 `START = 1`，带独立超时轮询 `START == 0`。
  - 读寄存器（1..=4 字节）：`DATA = 0`、`CTRL1 = 8`（`CMD_BYTES(1)`）、`CTRL2 = (rbytes * 8) << 8`，发命令后取 `DATA` 低 `rbytes * 8` 位（例如 `0x9F` 读 3 字节直接得到大端 24 位 JEDEC ID，实板 N20 SFC 为 `GD25WQ16E` `0xC86515`，2 MiB；`0x05` 读 1 字节取低 8 位为 SR1）。
  - 写寄存器（0..=4 字节）：`CTRL1 = 8`、`CTRL2 = tbytes * 8`，若 `tbytes > 0` 则按高位在前打包至 `DATA`（`data[0] << 24 | ...`）后发命令。
  - 写保护解锁：若读回 SR1 检测到块保护位（GD25WQ 系列 bits `[6:2]`，其他型号 bits `[5:2]`）非零，按 `sfc.c::sfc_chip_write_protect_disable()` 发送 `0x06` + `0x01` 清除写保护并轮询 WIP 清零；若原已关闭则跳过，避免无谓改写状态寄存器。
- **擦除、直接内存读与直接内存写（复用同一 4 KiB eSRAM 扇区循环）**：
  - **读（`pre-read` / `erase-check` / `verify`）**：直接通过 RSP `read_mem(sfc_mem_base + sector_base, 4096)` 读出完整 4 KiB 扇区。
  - **写前擦除 4 KiB**：发 `0x06`（并校验 SR1 `WEL=1`），写 `CTRL1 = CMD_BYTES(1) | ADDR_BYTES(3)`（`0x0018_0008`）、`CTRL2 = 0`、`ADDR = sector_base << 8`，发 `0x20` 并轮询 `0x05` 至 `WIP=0`。
  - **写回整个扇区**：将步骤 2 从 eSRAM 核对读回的 4096 字节按 256 字节页对齐，依次通过 RSP `write_mem(sfc_mem_base + page_addr, page_data)` 直接写入 SFC 映射内存区间，每页写后轮询 `0x05` 确认 `WIP=0`；全扇区写完发 `0x04`（Write Disable），再通过 `sfc_mem_base + sector_base` 回读 4096 字节逐字节校验。
  - 串口状态输出规范与 SSI 模式完全一致（启动行与探测行标注 `mode=sfc` 与 `sfc_reg`/`sfc_mem` 基址）。

### 3.8 Flash 写保护（`--unlock`、`--lock-size`、`--lock-offset`、`--relock`）

支持独立执行或与 `--bin` 烧录组合执行（顺序固定为：**`--relock` 记原锁（若有） → `--unlock`（擦写前） → 逐扇区烧录校验（若有 `--bin`） → `--lock-size` 加新锁或 `--relock` 恢复原锁（完成后）**），SSI 与 SFC 两种控制器共用同一套保护求解逻辑：

- **`--unlock`（无条件移除写保护）**：无论当前状态寄存器值如何，均显式清除 SR1 全部块/扇区保护位（BP、SEC、TB、SRP0）及 SR2 的 `CMP`/`SRP1` 位（保留 `QE` 等功能位），等待 WIP 清零后回读核验所有保护位均为 `0`；若受硬件 WP#/SRP 锁定无法清除则直接报错。
- **`--relock`（记原锁 → 解锁 → 烧录 → 原配置重锁）**：必须与 `--bin` 搭配，且与 `--lock-size`/`--lock-offset` 互斥。在解除写保护前先读取并保存当前 `SR1` 与 `SR2`/`CR`，随后无条件清除写保护执行逐扇区烧录与校验；全部校验通过后将保存的原保护位原样写回并回读核验一致（若烧录失败或用户取消，不重新加锁）。
- **`--lock-size` / `--lock-offset`（自动求最小覆盖保护区）**：按已探测 `FlashModel` 对应的保护编码方案（如 Winbond W25Q 的 `SEC(bit6)/TB(bit5)/BP2..0/CMP`、GigaDevice GD25Q/GD25WQ 的 `BP4=TB(bit6)/BP3=SEC(bit5)/BP2..0/CMP`、Macronix 的 `BP3..0/TB`、Micron/ISSI 的 `BP3..0/TB`），枚举全部合法硬件保护组合并计算各组合覆盖的精确物理区间 `[start, end)`，在所有完全覆盖 `[lock_offset, lock_offset + lock_size)` 的候选中选取实际锁定字节数最小者（相等时优先 `CMP=0` 与 Bottom 保护），写入状态寄存器并回读确认。例如支持 4 KiB 粒度的型号请求 `5K @ 0` 时自动锁 `2 × 4 KiB = 8 KiB`，请求 `10K @ 0` 时自动锁 `4 × 4 KiB = 16 KiB`；仅支持 64 KiB 粒度的型号请求 `10K @ 0` 时自动锁 `64 KiB`。
- 串口输出：`[ssi-flash] relock save ...`、`[ssi-flash] unlock start/done ...`、`[ssi-flash] lock start/done ...` 与 `[ssi-flash] relock start/done ...`。

### 3.9 可选串口开关（`--uart`）与内嵌 Cortex-M3 RAM Flashloader 加速

- **`--uart`（默认关闭）**：为减少 MMIO 往返耗时并避免干扰目标已有串口配置，默认不初始化板端 UART、不输出串口状态；仅在显式传入 `--uart`（或 Croft `launch.json` 设置 `"uart": true`）时初始化 UART 并打印全流程日志。
- **内嵌位置无关 Cortex-M3 RAM Flashloader（`ram_loader.rs` + `stub/flash_stub.c`）**：
  - 将编译好的 1280 字节纯位置无关 Thumb-2 机器码内嵌到 Rust 二进制中（零外部工具或 ELF 文件依赖），部署在 `esram_base + esram_size - 4096`，数据缓冲区 `esram_base` 一次搬运 64 KiB（配合 RSP 二进制 `X` 最高 14 KiB/包写、`m` 最高 8 KiB/包读）。
  - 支持 `OP_NOP`（毫秒级探测）、`OP_PROGRAM`（目标 CPU 本地高速 4/2/1 线页编程 + 全 `0xFF` 页跳过）、`OP_READ_TO_RAM`（`--dump-flash` 64 KiB 极速导出）与 `OP_VERIFY_CRC32`（本地全速读回并计算 IEEE 802.3 CRC32，仅不符时回退逐块定位差异字节）。
  - 所有操作均透传参数化 `ssi_base` 及主机协商好的线宽/频率/`RX_SAMPLE_DLY`；若远端不支持 `P`/`c` 执行或处于只读策略（`CROFT_M3_ALLOW_WRITES=0`），自动透明回退到纯主机侧 MMIO 模式。
  - 烧录与 `--dump-flash` 完成后均统一输出汇总行：`烧录速率/导出速率: 总字节 xx.xx KB，用时 xx.xx 秒，速率 xx.xx KB/s`。

## 4. 逐扇区烧录与故障处理

完成一次连接、时钟初始化（第 3.2 节）、串口初始化并输出 `start` 行（第 3.3 节）、SSI 初始化（含 FIFO 探测）及 Flash 探测并输出 `probe` 行后，按第 3.5 节计算当前扇区，循环执行以下步骤：

1. **准备 eSRAM。** 根据本轮覆盖范围选择一种操作：
   - **整扇区（`n == 4096`）**：从 BIN 的 `file_pos` 读取 4096 字节，直接写到 `esram_base`，无需预读原 Flash。
   - **部分扇区（`n < 4096`）**：先通过串口输出 `read start (pre-read) addr=... size=4096`，再通过 SSI `0x03` 从 `sector_base` 读取完整的 4096 字节并写到 `esram_base`，完成后通过串口输出 `read done (pre-read) addr=... size=4096`。随后从 BIN 的 `file_pos` 读取 `n` 字节，仅覆盖 eSRAM 的 `[patch_addr, patch_addr + n)`，保留前后的原数据。
2. **擦除前核对。** 通过 RSP 读回完整 4 KiB eSRAM，逐字节核对 BIN 覆盖区和应保留的原数据。文件短读、原扇区读取失败或暂存内容不符时，通过串口与主机输出错误并立即停止，不擦除当前扇区。
3. **擦除 4 KiB 与擦后检查。**
   - 串口输出 `erase start addr=<sector_base> size=4096 sector=i/total`。
   - 通过 SSI 发送 `0x06`，确认 WEL 置位，向 `sector_base` 发送 `0x20`，轮询 `0x05` 至 WIP 清零。
   - 串口输出 `erase done addr=<sector_base> size=4096 sector=i/total`。
   - 串口输出 `read start (erase-check) addr=<sector_base> size=4096`，读取整扇区确认全为 `0xFF`，完成后串口输出 `read done (erase-check) addr=<sector_base> size=4096 pass`（失败则输出 `fail` 及首个非 `0xFF` 地址与读值并中止）。
4. **写回整个扇区。**
   - 串口输出 `write start addr=<sector_base> size=4096 sector=i/total`。
   - 以步骤 2 从 eSRAM 读回的 4096 字节为数据源，按第 3.6 节拆分事务，依次写入 `[sector_base, sector_base + 4096)`。每段执行写使能、`0x02` 页编程并等待完成。
   - 全部片段完成后，串口输出 `write done addr=<sector_base> size=4096 sector=i/total`。
5. **回读校验并推进。**
   - 串口输出 `read start (verify) addr=<sector_base> size=4096`。
   - 通过 SSI 重新读取整个 Flash 扇区，与 eSRAM 读回内容逐字节比较。失败则串口和主机均报告 `fail` 及首个差异地址、期望值和实际值并中止；通过则串口输出 `read done (verify) addr=<sector_base> size=4096 pass`。
   - 成功后 `done += n`，若 `done < total` 则复用同一 eSRAM 缓冲区处理下一扇区。主机进度只统计本轮从 BIN 取出的 `n` 字节。

主机对时钟切换、UART `THRE`/`TEMT` 等待、SSI FIFO/空闲及 Flash 忙状态设置独立超时，擦写上限依据器件手册并计入 RSP 通信时间。Ctrl+C 或 Croft 停止操作在扇区间生效，已开始擦除的扇区优先完成回写校验。失联或结果不明时停止发送写命令，报告当前扇区地址、已校验范围和可能受影响的区间，禁止自动重放。扇区更新不具备掉电原子性。

正常结束、失败或安全取消时，确认 Flash 和 SSI 空闲，释放片选、关闭 SSI；若连接仍可用，通过串口输出最终 `finish ok` / `error` / `cancelled` 状态行并等待 `UART_LSR.TEMT` 刷空，确认 CPU 仍停机后关闭连接。实板需核实 GDB Server 断开时的行为，防止自动恢复执行已被暂存数据覆盖的应用。

CLI 约定退出码 `0` 成功、`2` 参数或文件错误、`1` 连接或烧录失败、`130` 用户取消。两种入口都输出失败阶段、目标地址与原因；全部校验及收尾完成后才报告成功。

## 5. Croft 接入点

1. 在 `crates/croft-software-lang/src/dap/session/start_requests.rs` 与 `dap/configs/resolve.rs` 新增 `WriteFlash` 类型及 `write-flash` 映射，接受 `request: "launch"`。解析 `bin` 的 `${workspaceFolder}`，将公共参数（含可选 `ssi-base`）传给下载库。字段拼写错误直接提示，尤其避免将错拼的 `size`、`bin-offset` 或 `ssi-base` 当作省略。
2. 在 `dap/configs/directives.rs` 和配置求值前沿用 M3 的指令限制。无需 `program`、进程选择或调试 ELF；`gdb-server` 直接映射为 RSP 连接地址。
3. 在 `src/app/debugger/launch.rs::launch_resolved_in` 应用断点之前分派一次性烧录任务。工作线程调用库，通过消息将连接、时钟/串口初始化、探测、擦写、校验、完成或错误送至调试控制台和状态栏（板端 UART 同步输出对应状态）。任务结束释放资源，停止操作通知取消。相同目标已在调试或烧录时拒绝并发启动。
4. `cortex-m3-debug` feature 关闭时提示所需构建选项。Croft 集成只依赖库，用户无需把独立 ELF 放入 `PATH`。

## 6. 实施顺序与验收

先验证 CPU 停机时的 RSP 外设访问、时钟初始化（对齐 `main.c`）、UART0 初始化与串口输出、参数化 SSI 初始化、JEDEC ID 和重复读取一致性，再验证 4 KiB eSRAM 的整块写入和局部覆盖。确认 Flash 型号、容量、同页分次编程限制和片选时序后，实现扇区写入、串口状态联动与 CLI，再接入 Croft。每阶段先构建最新二进制并通过真实 PTY 用户路径验收，再补充相关定向测试。

| 改动分支 | 拟验收路径及判据 |
|---|---|
| CLI、单位、范围与 `ssi-base` | 真实 PTY 运行整文件、只给偏移、只给长度、`10K + 10B`、`100K`、十六进制；覆盖 `flash-addr` 的 `100K`、`1M`、`100B`、`100byte`、`100kb` 及大小写单位写法；验证省略 `--chip` 时默认 `n20`、省略 `--flash-addr` 时默认 `0`、省略 `--ssi-base` 时取芯片默认基址、传入 `--ssi-base` 时覆盖生效；空文件、越界、溢出、未知芯片、非法或未对齐 `ssi-base`、IPv6 地址、错误端口在连接前失败。随后补参数解析定向测试。 |
| 芯片配置与 SSI 基址参数化 | 用可控 RSP 服务分别以默认 `n20`（`0x30006000`）和自定义 `--ssi-base=0x40010000`（以及第二份模拟芯片配置）运行初始化与读写擦除，断言所有 SSI 寄存器 RSP 报文均严格落在 `ssi_base + offset`，驱动层零硬编码物理地址。 |
| 时钟初始化（参考 `main.c`） | 实板与可控 RSP 服务覆盖目标初始处于 PLL 模式和 25 MHz OSC 模式两种前置状态：验证主机先写 `OSC_TO_PLL`（`+0x2C`）将 AXI/APB/AHB/SFC 切至 25 MHz OSC，再写 `PLL_RESET_REG`（`+0x30`）与 `PLL0/PLL1_SEL_REG`（`+0x04`/`+0x0C`）设置 `PLL_BYPASS=1`，最后回读确认时钟源与 `apb_clk_hz = 25 MHz` 并开启 UART/SSI 门控；覆盖时钟回读校验失败时立即中止且不碰 Flash。 |
| 串口初始化与状态输出 | 实板接串口终端（115200 8N1）与可控 RSP 服务同步验证：检查 N20 UART0 门控（`+0x24` bit 8）与复位（`+0x34` bit 3，非 UART1 bit 4）、`DLH=0/DLL=13/DLF=9`、`LCR=0x83→0x03`、`FCR=0x00→0x07`、`MCR=0x00` 写入顺序；验证 `start`、`probe`、每次 Flash `read`（`pre-read`/`erase-check`/`verify`）、`erase`、`write` 的 `start` 与 `done`（含地址、大小、扇区进度与 `pass`/`fail`）以及最终 `finish ok` / `error` / `cancelled` 均完整输出并刷空 `TEMT`；模拟 `LSR` 恒 0 验证超时保护不死循环。 |
| RSP 直控寄存器 | PTY 使用指定 `--gdb-server` 连接实板，记录对端、CPUID、JEDEC ID 和停机状态。检查 RSP 报文只对 MMIO 做对齐单字访问，无写 PC/SP 或继续、单步命令。用可控 RSP 服务覆盖小包、错误 CPU、未停机、访问失败及断线。 |
| eSRAM 扇区缓冲 | 覆盖 4095、4096、4097 字节及第 3.5 节的 `2 + 4096 + 8` 示例。检查整扇区直接暂存、部分扇区先读原数据再局部覆盖，暂存不符时不擦除。对齐写入 1 MiB 应循环 256 次，每轮只使用同一 4 KiB 缓冲区，校验通过后才推进。 |
| FIFO 深度探测 | 实板记录两个阈值寄存器首次读写不符的值和最终阈值。可控 RSP 服务分别模拟 TX/RX 深度 `16/32`、`32/16`、`256/256`，验证独立探测、分段上限及复位后重探。覆盖读写失败、深度不足、始终匹配、阈值恢复失败，确认均未擦除 Flash。 |
| SSI FIFO 传输 | 验证 TX FIFO 恰好容纳、超一帧拆分、RX 分段、片选保持、WEL 未置位、WIP 超时及 FIFO 异常；在不同 RSP 延迟下核对最终内容并记录吞吐量。 |
| 擦写边界与校验 | 在实板预留测试扇区预置已知非空数据，覆盖 1、10、255、256、257 字节、跨页、跨扇区、整扇区、相同数据和容量末端。用独立读取路径比对完整扇区及相邻数据；越界、写保护、回读不符必须报错且串口输出对应 `fail` 信息。 |
| Croft 启动与取消 | 真实 PTY 从两种 `launch.json` 路径选择 `write-flash`，F5 启动、查看调试控制台进度与串口状态、停止、再次启动；与 CLI 比对同一镜像的写入结果。覆盖目标占用、禁写、缺失/错拼字段及 feature 关闭。 |
| SFC 控制器模式（`--sfc`） | 实板 PTY 使用 `--sfc`（以及 Croft `"sfc": true`）连接实板探测 `GD25WQ16E`（`0xC86515`），验证整扇区与跨扇区局部覆盖、擦除前指令与通过 `0x28000000` 直接读写及独立回读一致、原数据恢复；可控 RSP 服务验证自定义 `--sfc-reg-base`/`--sfc-mem-base` 零硬编码基址、`--sfc` 与 `--ssi-base` 冲突拦截以及串口状态输出。 |

拟将 CLI 和 Croft 的真实交互路径固化到 `docs/ssi_flash_gdb_download_pty_test.py`。实板擦写使用明确指定的测试区，记录原始内容并在验收后恢复核对。模拟服务用于复现协议故障、不同 `ssi_base` 及 UART/时钟异常，板端时钟、串口波特率、FIFO 时序和真实 Flash 内容以实板记录为准。
