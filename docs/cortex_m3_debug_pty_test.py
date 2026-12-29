#!/usr/bin/env python3
"""真实 PTY 端到端测试：Croft 内置 Cortex-M3 调试器。

启动最新构建的 `croft` 二进制（带 `cortex-m3-debug` feature），在真实
伪终端里走用户操作路径：

1. 打开固件源码、在第 3 行按 F9 设置断点；
2. `Ctrl+Shift+P` 打开命令面板，执行 `Debug: Select and Start Debugging`，
   在配置选择器里选中的 `cortex-m3` attach 配置；
3. attach 到本机模拟 GDB Server，Run and Debug 面板显示真实调用栈和寄存器；
4. 在调试控制台输入 `regs`、`asm`、`mem sp 128`，验证 regs/mem 居中
   消息卡片与 `2`/`3`/`R`/`Esc` 按键，以及 `asm` 打开编辑面板汇编标签
   （ARM 汇编语法高亮、当前 PC 停止行）；
5. F5 命中源码断点、F5 越断点继续后 F6 暂停、F10 源码单步，验证界面
   状态和 RSP 报文；
6. Shift+F5 停止调试，确认发出断点清理与 `D` 脱离；
7. 第二组用例使用 Fault 现场，验证 `fault` 卡片显示 CFSR/HFSR/BFAR
   与恢复的异常前 PC/SP；
8. 第三组用例用非 `attach` 或字符串中含 `$()` 指令的 Cortex-M3 配置验证
   连接/求值前拒绝（不执行 `$(shell)`、不打开输入页面）；
9. 设置 `CROFT_NO_FEATURE_BIN` 时，用未启用 `cortex-m3-debug` 的二进制
   验证提示 `--features cortex-m3-debug` 且不回退 LLDB；
10. 第四组用例验证默认 `loadOnAttach`/`allowMemoryWrite`/`stopAtEntry`、
    `memoryRegions` 下划线与单位写法、`stopAtEntry: false` 自动运行，以及
    `CROFT_M3_ALLOW_WRITES=0` 和 `allowMemoryWrite: false` 的连接前拒绝；
11. 验证断点状态与 Messages 日志显示 `文件名:行号`，并打开 OUTPUT 的
    Debug Console 与 Debug Adapter 通道，核对连接 GDB Server（IP:端口）、
    ELF 信息、加载 ELF、回读校验与设置 PC 的日志；
12. 拖宽侧栏验证 Registers 行同时显示 `0x... (十进制, 4 位分组 32 位二进制)`；
13. 展开 Globals / Statics，真实鼠标右键 `counter` 变量，核对菜单含
    `Copy as Expression` / `Add to Watch`，选择 `Add to Watch` 后 WATCH
    区段显示 `counter = 0x00000007`；
14. 通过命令面板打开 `Debug: Add Watch Expression`，验证输入前缀补全、
    Globals / Statics 异步加载后的 `counter` 候选、空输入 Tab 列出 Locals
    `x` 与 Globals `counter`、上下键与 Ctrl+J/K 选择、Tab/Enter 接受、鼠标点击候选、
    完整输入后 Enter 一步提交，以及 Esc 先收起候选再关闭弹窗；
15. 打开 Run and Debug 侧栏：验证默认自动选中 `.croft/launch.json` 配置、
    主按钮显示 `Debug Cortex-M3 Firmware`、空状态直接列出配置条目并可用
    真实鼠标点击条目启动；停止后仍显示选中条目，再点主按钮重新启动配置；
    最后通过配置选择器显式切回 “Debug active file — no configuration”，
    验证主按钮回到带 +x 的 `Debug fw.c`、条目取消选中标记且不再显示
    `Run fw.c`。
16. 使用 `rich4.elf` 结构体夹具，在 Add Watch Expression 中输入
    `selected->`、`payload.`、`channels[1].`，验证结构体成员按需异步加载、
    Ctrl+J/K 在成员候选中导航、前缀过滤、Tab/Enter 接受提交后 WATCH 求值。
17. 调试暂停中右键编辑器变量：菜单提供 `Add to Watch`（点击后 WATCH
    求值变量）与 `Add Breakpoint`（点击后设置该行断点，再右键显示
    `Remove Breakpoint` 并可移除）。
18. 调试暂停中右键编辑器源码里的结构体成员路径
    `channels[1].status`：`Add to Watch` 加入完整访问链并写入 WATCH。
19. `launch.json` 的 `"breakpoints"` 配置：函数名、`文件:行`、`文件:函数`、
    `函数:相对行` 与 `函数():相对行` 在启动时解析为断点并下发，工作区子目录的
    文件按文件名查找；断点列表显示对应行，继续后命中配置断点。目标运行中
    通过命令面板添加函数断点返回延迟绑定（`binding on next halt`）时不误报
    无法绑定，下次停机（F6）后由适配器 flush 真正下发 `Z1`；运行中添加的
    不存在函数在停机绑定失败时会在调试控制台点名提示，不静默丢弃。
20. 编辑器的数组声明行右键 `Add to Watch` 只加入变量名（`g_ports` 而非
    `g_ports[2]`）；WATCH 行右键菜单的 `Edit Expression` 预填原表达式，
    修改后原地替换并重新求值，Esc 取消保持原值。
21. C 源码右键 `Open Assembly` 直接以 `:vsp` 一样的效果在右侧分屏打开当前
    文件的只读汇编标签（C 源码保留在左侧分屏），启用 ARM 汇编语法高亮并按
    PC 定位停止行；汇编标签标记为只读（标题锁标记、状态栏 `Read-only`），
    `i`/`x`/`dd`/`p`、`:w` 与 `ZZ` 均拒绝修改并提示只读；跳转/调用指令行尾
    显示目的地的绝对地址、函数与目标指令（`@ -> ...`），点击（或 Ctrl+点击）
    即可跳转到目的地（目标不在当前标签时按地址解析：有 DWARF 源码位置则
    打开并切换到目标 C 源码，同时当前汇编分屏同步打开该源码对应的只读汇编
    并定位目标指令；无源码位置时按地址反汇编并打开目标函数的只读汇编标签
    定位）；汇编中调试时对应 C 源码标签/分屏也同步显示停止行
    三角形（同一文档的多个分屏同样保留）；`:vsp`/`:sp` 等 Vim 分屏命令
    打开同一汇编的左右/上下视图，新视图保持只读并显示停止行；在汇编标签中
    F11 按指令单步（RSP `s`），F10 在 `bl` 上按指令级 step over（安装临时
    硬件断点后继续到返回地址，不按 C 源码行跳过整个函数）。
22. 使用 jump.elf（jump.c / jump_other.c 双 C 源文件）在汇编中真实点击跳转到
    另一个 C 源码文件的函数：打开并切换到目标 C 源码标签，光标定位到目标
    函数行，当前汇编分屏同步打开该源码对应的只读汇编并定位到目标指令，
    左右分屏同时可见；再从 jump_other.c.s 点击回跳 jump.c 的链接，验证
    已打开的 jump.c.s 标签被激活定位、切回 jump.c 源码且分屏数量不增长。
23. 调试停止跨源码变化（汇编/源码活动两种状态）：F11 单步进入
    jump_other.c 时，左侧源码分屏自动打开/切换到 jump_other.c（并保留
    jump.c 等已有标签），右侧汇编分屏同步切到 jump_other.c.s 并定位停止
    指令；汇编活动时保持汇编焦点以便继续按指令粒度单步，源码活动时保持
    源码焦点；同文件停止行变化不重复切标签；再次进入另一源文件时复用
    已打开的对应源码/汇编标签，不新增第三分屏。

用法（先构建最新二进制；默认 feature 已包含 cortex-m3-debug）：
    cargo build --bin croft
    python3 docs/cortex_m3_debug_pty_test.py

无 feature 构建可用 `cargo build --no-default-features --bin croft` 生成，
并通过 `CROFT_NO_FEATURE_BIN` 指向它验证提示分支。
"""

from __future__ import annotations

import os
import socket
import struct
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

TESTS_DIR = Path(__file__).resolve().parent.parent / "crates/croft-cortex-m3-debug/tests"
FW_ELF = TESTS_DIR / "fw.elf"
FW_C = TESTS_DIR / "fw.c"
RICH_ELF = TESTS_DIR / "rich4.elf"
RICH_C = TESTS_DIR / "rich.c"
JUMP_ELF = TESTS_DIR / "jump.elf"
JUMP_C = TESTS_DIR / "jump.c"
JUMP_OTHER_C = TESTS_DIR / "jump_other.c"

# 终端按键编码（xterm 标准序列 + kitty CSI-u）
F5 = b"\x1b[15~"
F6 = b"\x1b[17~"
F9 = b"\x1b[20~"
F10 = b"\x1b[21~"
F11 = b"\x1b[23~"
SHIFT_F5 = b"\x1b[15;2~"
CTRL_SHIFT_P = b"\x1b[112;6u"
CTRL_SHIFT_D = b"\x1b[100;6u"
CTRL_SHIFT_U = b"\x1b[117;6u"
ESC = b"\x1b"
ENTER = b"\r"

# 与 fw.elf .text（0x08000000 起 46 字节）一致的机器码，模拟 Server 的 flash 内容。
CODE = bytes.fromhex(
    "81b00090 0098411c 40f24800 c0f60200 01600068 01b07047 "
    "80b56f46 ffe740f2 4800c0f6 02000068 fff7eaff f7e7"
)

FLASH_BASE = 0x08000000
FLASH_LEN = 0x1000
RAM_BASE = 0x20000000
RAM_LEN = 0x2000
COUNTER_ADDR = 0x08020048
LINE3_ADDR = 0x08000004


def thumb_width(first_halfword: int) -> int:
    """Thumb-2 宽度：高 5 位 11101..11111 为 4 字节，否则 2 字节。"""
    return 4 if (first_halfword >> 11) in (0b11101, 0b11110, 0b11111) else 2


class MockRspServer:
    """最小可回放的 GDB Remote Serial Protocol Server。

    支持 Croft 适配器 attach/断点/单步/继续/暂停/脱离所需报文，并记录
    每一笔事务供断言。
    """

    def __init__(self, *, fault: bool = False, program: Path | None = None) -> None:
        self.fault = fault
        self.program = program or FW_ELF
        self.lock = threading.Lock()
        self.transcript: list[str] = []
        self.pc = 0x08000000
        self.r0 = 0
        self.sp = 0x20001000
        self.lr = 0x0800002D
        self.xpsr = 0x01000000
        self.msp = 0x20001000
        self.psp = 0x20000FE0
        # 记录 M 包写入的字节，供 loadOnAttach 写后回读校验。
        self.mem: dict[int, int] = {}
        # continue 行为：
        #   "hit"        —— 命中源码断点（PC 设为 LINE3_ADDR）
        #   "wait_pause" —— 保持运行，直到收到裸 0x03 后返回 S02
        #   "immediate"  —— 立即围绕当前 PC 继续（用于非断点场景）
        #   "to_bp"      —— 运行到当前安装的下一个 Z1 硬件断点（若无则前进一条）
        self.continue_mode = "hit"
        # 记录已安装的 Z1 硬件断点地址，供 "to_bp" 模式命中临时断点。
        self.hw_bps: set[int] = set()
        self.port = socket.socket()
        self.port.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.port.bind(("127.0.0.1", 0))
        self.port.listen(1)
        self.thread = threading.Thread(target=self._serve, daemon=True)
        self.thread.start()

        self.flash = bytearray(FLASH_LEN)
        if program is None:
            self.flash[: len(CODE)] = CODE
        else:
            for addr, data in _elf_load_segments(program):
                if FLASH_BASE <= addr < FLASH_BASE + FLASH_LEN:
                    off = addr - FLASH_BASE
                    self.flash[off : off + len(data)] = data
        self.ram = bytearray(RAM_LEN)
        if program is None:
            # 与 replay.py 的栈夹具保持一致：0x20001000 处为 0x0000000b。
            struct.pack_into("<I", self.ram, 0x1000, 0x0000000B)
        else:
            # 与 advanced.py 的 rich 夹具一致：selected 指向 channels[1]，
            # 后者为 status=0x12340001/head=7/tail=9/位域=13，
            # payload、state 与 matrix 也放入 RAM。
            struct.pack_into("<I", self.ram, 0, 0x20000010)
            struct.pack_into("<IHHI", self.ram, 16, 0x12340001, 7, 9, 13)
            struct.pack_into("<II6i", self.ram, 40, 0x4321, 3, 1, 2, 3, 4, 5, 6)
        # 0x20000fe0 处放 8 个字的基本异常帧。
        if fault:
            # 与 replay.py 的 Fault 夹具一致：压栈 xPSR 的 bit9=1（对齐补字）
            # 且压栈 PC 指向 ELF 内的 start（0x08000018），保证恢复可信。
            struct.pack_into(
                "<8I",
                self.ram,
                0xFE0,
                0,
                0,
                0,
                0,
                0,
                0,
                0x08000018,
                0x01000200,
            )
        else:
            struct.pack_into(
                "<8I",
                self.ram,
                0xFE0,
                0,
                0,
                0,
                0,
                0,
                0,
                0x08000018,
                0x01000200,
            )
        self._special: dict[int, int] = {}
        self._put(0xE000ED00, struct.pack("<I", 0x412FC230))  # CPUID: Cortex-M3
        self._put(0xE000ED04, struct.pack("<I", 3 if fault else 0))  # ICSR
        self._put(0xE000ED28, struct.pack("<I", 0x00008200))  # CFSR: PRECISERR|BFARVALID
        self._put(0xE000ED2C, struct.pack("<I", 0x40000000))  # HFSR: FORCED
        self._put(0xE000ED34, struct.pack("<I", 0))
        self._put(0xE000ED38, struct.pack("<I", 0x40080000))  # BFAR

    @property
    def endpoint(self) -> str:
        host, port = self.port.getsockname()
        return f"{host}:{port}"

    def _put(self, addr: int, data: bytes) -> None:
        for i, b in enumerate(data):
            self._special[addr + i] = b

    def record(self, item: str) -> None:
        with self.lock:
            self.transcript.append(item)

    def snapshot(self) -> list[str]:
        with self.lock:
            return list(self.transcript)

    def wait_for(self, needle: str, *, start: int = 0, timeout: float = 5.0) -> int:
        """等待 transcript 从 start 起出现 needle，返回其下标。"""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            items = self.snapshot()
            for idx in range(start, len(items)):
                if items[idx] == needle:
                    return idx
            time.sleep(0.02)
        raise AssertionError(
            f"等待 RSP 事务 {needle!r} 超时；当前 transcript={self.snapshot()}"
        )

    def _read_memory(self, addr: int, length: int) -> str:
        out = bytearray()
        for i in range(length):
            a = addr + i
            if a in self._special:
                out.append(self._special[a])
            elif a in self.mem:
                out.append(self.mem[a])
            elif FLASH_BASE <= a < FLASH_BASE + FLASH_LEN:
                out.append(self.flash[a - FLASH_BASE])
            elif RAM_BASE <= a < RAM_BASE + RAM_LEN:
                out.append(self.ram[a - RAM_BASE])
            else:
                return "E01"
        return out.hex()

    def _reply(self, q: str) -> str:
        if q.startswith("qSupported"):
            return "PacketSize=400"
        if q == "?":
            return "S05"
        if q == "g":
            if self.fault:
                regs = [self.r0] + [0] * 12 + [
                    0x20001000,
                    0xFFFFFFFD,
                    self.pc,
                    0x01000003,
                    0x20001000,
                    0x20000FE0,
                ]
            else:
                regs = [self.r0] + [0] * 12 + [
                    self.sp,
                    self.lr,
                    self.pc,
                    self.xpsr,
                    self.msp,
                    self.psp,
                ]
            return struct.pack("<19I", *regs).hex()
        if q.startswith("m"):
            try:
                addr_s, len_s = q[1:].split(",")
                addr, length = int(addr_s, 16), int(len_s, 16)
            except ValueError:
                return "E01"
            if addr == COUNTER_ADDR:
                return "07000000"
            return self._read_memory(addr, length)
        if q.startswith(("Z", "z")):
            parts = q[1:].split(",")
            if parts and parts[0] == "1" and len(parts) > 1:
                try:
                    addr = int(parts[1], 16)
                except ValueError:
                    return "E01"
                with self.lock:
                    if q[0] == "Z":
                        self.hw_bps.add(addr)
                    else:
                        self.hw_bps.discard(addr)
            return "OK"
        if q.startswith("D"):
            return "OK"
        if q.startswith("P"):
            # P<regnum>=<hex>，支持 loadOnAttach 设置的 PC/SP 等通用寄存器。
            eq = q.index("=")
            idx = int(q[1:eq], 16)
            value = int.from_bytes(bytes.fromhex(q[eq + 1 :]), "little")
            if idx == 0:
                self.r0 = value
            elif idx == 13:
                self.sp = value
            elif idx == 14:
                self.lr = value
            elif idx == 15:
                self.pc = value
            elif idx == 16:
                self.xpsr = value
            elif idx == 17:
                self.msp = value
            elif idx == 18:
                self.psp = value
            return "OK"
        if q.startswith("M"):
            addr_s, rest = q[1:].split(",", 1)
            _len_s, hex_data = rest.split(":", 1)
            addr = int(addr_s, 16)
            for i, b in enumerate(bytes.fromhex(hex_data)):
                self.mem[addr + i] = b
            return "OK"
        if q.startswith("qRcmd,"):
            return "OK"
        # 未识别的命令返回空包（设计约定的“不支持”响应）。
        return ""

    def _send(self, conn: socket.socket, payload: str) -> None:
        data = payload.encode()
        conn.sendall(b"$" + data + b"#" + (f"{sum(data) % 256:02x}").encode())

    def _serve(self) -> None:
        # 支持多次 attach：第一次会话 D 脱离后继续接受下一次连接，
        # 以便验证“停止后再点主按钮重新启动同一配置”。
        while True:
            try:
                conn, _ = self.port.accept()
            except OSError:
                return
            with conn:
                f = conn.makefile("rb")
                ack = True
                while True:
                    b = f.read(1)
                    if not b:
                        break
                    if b == b"+":
                        continue
                    if b == b"\x03":
                        self.record("<pause>")
                        self._send(conn, "S02")
                        continue
                    if b != b"$":
                        continue
                    buf = bytearray()
                    while True:
                        ch = f.read(1)
                        if not ch or ch == b"#":
                            break
                        buf.extend(ch)
                    csum = f.read(2)
                    if int(csum, 16) != sum(buf) % 256:
                        conn.sendall(b"-")
                        continue
                    if ack:
                        conn.sendall(b"+")
                    q = buf.decode("ascii", "replace")
                    self.record(q)
                    if q == "c":
                        mode = self.continue_mode
                        if mode == "wait_pause":
                            # 目标保持运行，等待帧外 0x03 中断（由主循环读字节处理）。
                            continue
                        if mode == "hit":
                            self.pc = LINE3_ADDR
                        elif mode == "to_bp" and self.hw_bps:
                            with self.lock:
                                ahead = sorted(a for a in self.hw_bps if a > self.pc)
                                target = ahead[0] if ahead else min(self.hw_bps)
                            self.pc = target
                        else:
                            self.pc = self._advance(self.pc)
                        self._send(conn, "T05thread:1;")
                        continue
                    if q == "s":
                        self.pc = self._advance(self.pc)
                        self._send(conn, "T05thread:1;")
                        continue
                    if q.startswith("qRcmd,"):
                        self._send(conn, "O4d33")
                    self._send(conn, self._reply(q))
                    if q == "D":
                        break

    def _advance(self, pc: int) -> int:
        if FLASH_BASE <= pc < FLASH_BASE + FLASH_LEN - 4:
            first = struct.unpack_from("<H", self.flash, pc - FLASH_BASE)[0]
            width = thumb_width(first)
        else:
            width = 2
        return pc + width

    def close(self) -> None:
        try:
            self.port.close()
        except OSError:
            pass


def make_workspace(
    tmp: Path, endpoint: str, *, fault: bool = False, request: str = "attach"
) -> Path:
    """创建带 .croft/launch.json 和固件源码的隔离工作区。"""
    ws = tmp / "fw"
    ws.mkdir(parents=True, exist_ok=True)
    (ws / ".croft").mkdir(exist_ok=True)
    (ws / "fw.c").write_text(FW_C.read_text())
    extra = {
        "registerProfile": "m3-lab-v1",
        "sourceFileMap": {"/fixture": str(ws)},
        # 主流程/故障/环境变量用例测试只读调试，显式关闭默认加载。
        "loadOnAttach": False,
        "memoryRegions": [
            {"kind": "flash", "start": "0x08000000", "length": "0x1000", "executable": True},
            {"kind": "ram", "start": "0x08020048", "length": "4"},
            {"kind": "ram", "start": "0x20000000", "length": "0x2000"},
        ],
    }
    if fault:
        extra["faultRead"] = "onFault"
    import json

    config = {
        "version": "0.2.0",
        "configurations": [
            {
                "name": "Cortex-M3 Firmware",
                "type": "cortex-m3",
                "request": request,
                "program": str(FW_ELF),
                "target": endpoint,
                **extra,
            }
        ],
    }
    (ws / ".croft" / "launch.json").write_text(json.dumps(config, indent=2))
    return ws


def make_struct_workspace(tmp: Path, endpoint: str) -> Path:
    """创建 rich4.elf 夹具工作区：结构体指针/数组/union 全局变量。"""
    import json

    ws = tmp / "structs"
    ws.mkdir(parents=True, exist_ok=True)
    (ws / ".croft").mkdir(exist_ok=True)
    (ws / "rich.c").write_text(RICH_C.read_text())
    config = {
        "version": "0.2.0",
        "configurations": [
            {
                "name": "Cortex-M3 Firmware",
                "type": "cortex-m3",
                "request": "attach",
                "program": str(RICH_ELF),
                "target": endpoint,
                "registerProfile": "m3-lab-v1",
                "sourceFileMap": {"/fixture": str(ws)},
                "loadOnAttach": False,
                "memoryRegions": [
                    {"kind": "flash", "start": "0x08000000", "length": "0x1000", "executable": True},
                    {"kind": "ram", "start": "0x20000000", "length": "0x2000"},
                ],
            }
        ],
    }
    (ws / ".croft" / "launch.json").write_text(json.dumps(config, indent=2))
    return ws


def make_jump_workspace(tmp: Path, endpoint: str) -> Path:
    """创建包含 jump.c / jump_other.c 两个 C 源文件的双文件 ELF 工作区。"""
    import json

    ws = tmp / "jump"
    ws.mkdir(parents=True, exist_ok=True)
    (ws / ".croft").mkdir(exist_ok=True)
    (ws / "jump.c").write_text(JUMP_C.read_text())
    (ws / "jump_other.c").write_text(JUMP_OTHER_C.read_text())
    config = {
        "version": "0.2.0",
        "configurations": [
            {
                "name": "Cortex-M3 Firmware",
                "type": "cortex-m3",
                "request": "attach",
                "program": str(JUMP_ELF),
                "target": endpoint,
                "registerProfile": "m3-lab-v1",
                "sourceFileMap": {"/fixture": str(ws)},
                "loadOnAttach": False,
                "memoryRegions": [
                    {"kind": "flash", "start": "0x08000000", "length": "0x1000", "executable": True},
                    {"kind": "ram", "start": "0x08020048", "length": "4"},
                    {"kind": "ram", "start": "0x20000000", "length": "0x2000"},
                ],
            }
        ],
    }
    (ws / ".croft" / "launch.json").write_text(json.dumps(config, indent=2))
    return ws


def send_text(tui: vt.RealCroftPty, text: str, *, per_char: float = 0.01) -> None:
    for ch in text:
        tui.send(ch, settle=per_char)
    tui.pump(0.05)



def wait_screen(
    tui: vt.RealCroftPty,
    needle: str,
    label: str,
    *,
    timeout: float = 8.0,
    absent: bool = False,
) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        found = needle in last
        if found != absent:
            return last
    raise AssertionError(
        f"{label}：期望屏幕上{'不出现' if absent else '出现'} {needle!r}\n{last}"
    )


def select_m3_config(tui: vt.RealCroftPty, config_name: str = "Cortex-M3 Firmware") -> None:
    """真实用户路径：命令面板 -> Debug: Select and Start Debugging -> 选配置。"""
    tui.send(CTRL_SHIFT_P, settle=0.25)
    wait_screen(tui, "Command Palette", "Ctrl+Shift+P 应打开命令面板")
    send_text(tui, "Select and Start Debugging", per_char=0.008)
    wait_screen(tui, "Debug: Select and Start Debugging", "命令面板未显示目标命令")
    tui.send(ENTER, settle=0.25)
    wait_screen(tui, "Debug Configuration", "未打开 Debug Configuration 选择器")
    wait_screen(tui, config_name, "配置选择器未列出 Cortex-M3 配置")
    send_text(tui, "Cortex-M3", per_char=0.008)
    wait_screen(tui, config_name, "过滤后配置未显示")
    tui.send(ENTER, settle=0.25)


def quit_tui(tui: vt.RealCroftPty) -> int:
    # 把焦点点回编辑器后再走 Vim 的 :qa!，避免焦点停在侧栏时 : 不进入命令行。
    col = max(30, tui.cols // 2)
    row = max(8, tui.rows // 2)
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.2)
    return tui.quit_and_wait()


def assert_m3_card(
    tui: vt.RealCroftPty, expected_title: str, expected_fragments: list[str]
) -> None:
    wait_screen(tui, expected_title, f"未显示 {expected_title} 卡片", timeout=6.0)
    screen = tui.screen_text()
    for fragment in expected_fragments:
        assert fragment in screen, f"{expected_title} 卡片缺少 {fragment!r}:\n{screen}"
    footer = "[1] asm  [2] mem  [3] regs  [4] fault"
    assert footer in screen, f"{expected_title} 卡片缺少底部按键提示:\n{screen}"


def run_main() -> None:
    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=160,
            rows=44,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            # 光标从第 1 行下移两行到第 3 行，设置源码断点。
            tui.send("2j", settle=0.2)
            tui.send(F9, settle=0.2)
            wait_screen(tui, "Breakpoint set at fw.c:3", "F9 未设置断点")
            assert server.snapshot() == [], "选配置前不应连接 Server"

            select_m3_config(tui)
            wait_screen(tui, "CALL STACK", "attach 后未显示调用栈面板", timeout=10.0)
            wait_screen(tui, "Attached: Cortex-M3 Firmware", "attach 后状态栏未显示已附加")
            wait_screen(tui, "Paused (e", "初始停机未显示 Paused (entry)")
            wait_screen(tui, "Registers", "变量面板未加载 Registers scope", timeout=6.0)
            wait_screen(tui, "Globals / Statics", "变量面板缺少 Globals / Statics scope")
            screen = tui.screen_text()
            assert "inc" in screen and "fw.c:2" in screen, f"初始栈帧不是 inc/fw.c:2:\n{screen}"
            assert "Locals" in screen, f"变量面板缺少 Locals scope:\n{screen}"
            assert "r0" in screen and "xpsr" in screen, f"寄存器未展开:\n{screen}"

            # Registers 行同时显示十六进制、十进制与 4 位分组的 32 位二进制；
            # 拖宽侧栏以确认完整值没有被裁剪。
            origin_col, _ = find_sidebar_splitter(tui)
            drag_sidebar(tui, 90)
            screen = tui.screen_text()
            assert (
                "r0 = 0x00000000 (0, 0000_0000_0000_0000_0000_0000_0000_0000)"
                in screen
            ), f"Registers 的 r0 未显示三进制:\n{screen}"
            assert (
                "xpsr = 0x01000000 (16777216, 0000_0001_0000_0000_0000_0000_0000_0000)"
                in screen
            ), f"Registers 的 xpsr 未显示三进制:\n{screen}"
            drag_sidebar(tui, origin_col + 1)

            # 切到 Run and Debug 侧栏，确保焦点在侧栏后输入无前缀命令。
            tui.send(CTRL_SHIFT_D, settle=0.25)
            send_text(tui, "regs")
            tui.send(ENTER, settle=0.25)
            assert_m3_card(
                tui,
                "Cortex-M3  regs",
                ["M3 | regs", "r0", "pc", "xpsr", "msp", "psp", "[Esc] close", "[C]opy"],
            )
            # 1 -> 反汇编：在编辑面板标签中打开，不再占用居中的消息卡片。
            tui.send("1", settle=0.35)
            wait_screen(tui, "asm.s", "卡片按 1 未打开汇编编辑标签", timeout=6.0)
            wait_screen(tui, "ARM Assembly", "汇编编辑标签未启用 ARM 汇编语法高亮")
            wait_screen(tui, "08000000:", "汇编编辑标签缺少反汇编指令")
            wait_screen(tui, "sub sp, sp, 0x4", "汇编编辑标签缺少 PC 处指令")
            wait_screen(tui, "Cortex-M3  asm", "asm 不应再弹出消息卡片", absent=True)
            wait_screen(tui, "[1] asm", "打开汇编编辑标签后 M3 卡片应关闭", absent=True)
            # 切回 C 源码标签，继续验证 mem/regs 消息卡片。
            click_needle(tui, "fw.c \u2715")
            tui.send(CTRL_SHIFT_D, settle=0.25)
            send_text(tui, "mem sp 128")
            tui.send(ENTER, settle=0.25)
            # 2 -> 栈内存
            assert_m3_card(
                tui,
                "Cortex-M3  mem sp 128",
                ["M3 | mem", "20001000"],
            )
            # 3 -> 回到寄存器；R 原位刷新（等刷新结果落定后再关卡片，
            # 避免迟到的 evaluate 结果在 Esc 之后重新弹出卡片）
            tui.send("3", settle=0.25)
            assert_m3_card(tui, "Cortex-M3  regs", ["M3 | regs"])
            tui.send("2", settle=0.25)
            assert_m3_card(
                tui,
                "Cortex-M3  mem sp 128",
                ["M3 | mem", "20001000"],
            )
            tui.send("3", settle=0.25)
            assert_m3_card(tui, "Cortex-M3  regs", ["M3 | regs"])
            tui.send("R", settle=0.35)
            assert_m3_card(tui, "Cortex-M3  regs", ["M3 | regs"])
            tui.pump(0.35)
            # Esc 关闭卡片
            tui.send(ESC, settle=0.3)
            wait_screen(tui, "[1] asm", "Esc 未关闭 M3 卡片", absent=True)

            # 打开 OUTPUT 的 Messages 通道，确认断点日志记录的是文件名:行号。
            open_output_channel(tui, "Messages")
            maximize_bottom_panel(tui)
            assert "Breakpoint set at fw.c:3" in tui.screen_text(), (
                f"Messages 日志缺少断点文件名/行号:\n{tui.screen_text()}"
            )
            hide_bottom_panel(tui)
            assert_debug_console_logs(
                tui, endpoint=server.endpoint, load=False
            )

            # F5 命中第 3 行断点：Server 把 PC 放到 0x08000004 并返回 T05。
            server.continue_mode = "hit"
            tui.send(F5, settle=0.3)
            wait_screen(tui, "Paused (b", "继续后未命中源码断点")
            screen = tui.screen_text()
            assert "fw.c:3" in screen, f"断点命中未定位到 fw.c:3:\n{screen}"
            z = server.wait_for(f"Z1,{LINE3_ADDR:x},2", timeout=4.0)
            assert z >= 0

            # F5 越过当前断点：适配器先 z1 摘除断点，Server 保持运行；
            # F6 裸中断暂停后适配器恢复 Z1。
            server.continue_mode = "wait_pause"
            start = len(server.snapshot())
            tui.send(F5, settle=0.25)
            tui.send(F6, settle=0.3)
            server.wait_for("<pause>", start=start, timeout=5.0)
            wait_screen(tui, "Paused (p", "F6 未让运行中的目标暂停")
            items = server.snapshot()
            new_items = items[start:]
            z1 = f"z1,{LINE3_ADDR:x},2"
            assert z1 in new_items, f"越断点未摘除断点: {items}"
            z1_at = new_items.index(z1)
            # 摘除断点后先 s 单步越过，再在恢复 Z1 之后继续；暂停发生在继续期间。
            assert any(q == "s" for q in new_items[z1_at:]), f"越断点未单步执行: {items}"
            assert f"Z1,{LINE3_ADDR:x},2" in new_items[z1_at:], f"越断点后未恢复断点: {items}"

            # F10 源码单步：Server 按 Thumb 指令宽度推进 PC。
            server.continue_mode = "immediate"
            start = len(server.snapshot())
            tui.send(F10, settle=0.3)
            wait_screen(tui, "Paused (s", "F10 未完成源码单步", timeout=8.0)
            items = server.snapshot()
            assert any(q in ("s", "c") for q in items[start:]), f"单步未发送运行控制: {items[start:]}"

            # Shift+F5 停止：清理断点（z1）并协议脱离 D。
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "Shift+F5 未停止调试会话")
            server.wait_for("D", timeout=5.0)
            items = server.snapshot()
            assert any(q.startswith("z") for q in items), f"停止时未清理断点: {items}"
            assert not any(q.startswith("M") for q in items), f"只读模式不应写内存: {items}"

            rc = quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY 主流程：attach/断点/继续/暂停/单步/停止与视图卡片")


def run_fault() -> None:
    server = MockRspServer(fault=True)
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-fault-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint, fault=True)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=150,
            rows=48,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(tui, "CALL STACK", "Fault 场景 attach 后未显示调用栈", timeout=10.0)
            assert server.fault
            send_text(tui, "fault")
            tui.send(ENTER, settle=0.25)
            assert_m3_card(
                tui,
                "Cortex-M3  fault",
                ["M3 | fault", "IPSR=3", "CFSR=0x00008200", "HFSR=0x40000000", "PRECISERR", "FORCED"],
            )
            # 卡片内容较长，滚动到底部验证 BFAR 与异常帧恢复信息。
            for _ in range(12):
                tui.send("\x1b[B", settle=0.05)
            screen = tui.screen_text()
            assert "40080000" in screen, f"fault 卡片未显示 BFAR:\n{screen}"
            assert "20001004" in screen, f"fault 卡片未显示异常前 SP:\n{screen}"
            tui.send(ESC, settle=0.25)
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "Fault 场景停止调试失败")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY Fault 场景：fault 显示 CFSR/HFSR/BFAR 与异常现场")


def run_config_refusal() -> None:
    """Cortex-M3 配置只允许 attach：带 launch/禁用字段时连接前拒绝。"""
    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-refuse-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint, request="launch")
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=150,
            rows=40,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "Cortex-M3 accepts only direct firmware attach",
                "非法 Cortex-M3 配置未被拒绝",
            )
            assert server.snapshot() == [], f"被拒绝的配置不应连接 Server: {server.snapshot()}"
            rc = quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY 配置拒绝：非 attach 配置在连接前报错")


def run_directive_refusal() -> None:
    """配置字符串中的 $() 指令在通用求值前拒绝，不执行 shell/不弹输入页面。"""
    import json

    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-directive-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        marker = ws / "m3-directive-marker.txt"
        launch = ws / ".croft" / "launch.json"
        data = json.loads(launch.read_text())
        cfg = data["configurations"][0]
        cfg["program"] = '$(getstring "m3-program" default="fw.elf")'
        cfg["target"] = f'$(shell "echo ran > {marker}")'
        launch.write_text(json.dumps(data, indent=2))
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=150,
            rows=40,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            # 错误信息较长，状态栏会中间省略；匹配尾部未被截断的指令拒绝说明。
            wait_screen(
                tui,
                "no $(...) directives in configuration strings",
                "含 $() 指令的 Cortex-M3 配置未被拒绝",
            )
            screen = tui.screen_text()
            assert "Launch Inputs" not in screen, f"M3 拒绝前不应打开输入页面:\n{screen}"
            assert not marker.exists(), "M3 配置拒绝前不得执行 $(shell)"
            assert server.snapshot() == [], f"被拒绝的 M3 配置不应连接 Server: {server.snapshot()}"
            rc = quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY 指令拒绝：配置字符串中的 $() 在求值前拒绝且不执行 shell")


def run_no_feature(bin_path: str) -> None:
    """未启用 cortex-m3-debug feature 的构建必须明确报错，不能回退 LLDB。"""
    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-nofeature-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            bin_path,
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=150,
            rows=40,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "Rebuild Croft with --features cortex-m3-debug",
                "未启用 feature 的构建未提示 Cortex-M3 不可用",
            )
            assert server.snapshot() == [], f"未启用 feature 时不应连接 Server: {server.snapshot()}"
            rc = quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY 未启用 feature：提示需要 --features cortex-m3-debug")


def run_target_env() -> None:
    """target 支持 bash 风格的环境变量默认值：`${GDB_SERVER_IP:-默认IP}:端口`。"""
    import json

    for label, template, env_override in [
        (
            "环境变量优先",
            "${GDB_SERVER_IP:-192.168.70.53}:PORT",
            {"GDB_SERVER_IP": "127.0.0.1"},
        ),
        (
            "默认值回退",
            "${GDB_SERVER_IP:-127.0.0.1}:PORT",
            {"GDB_SERVER_IP": None},
        ),
    ]:
        server = MockRspServer()
        with tempfile.TemporaryDirectory(prefix="croft-m3-pty-target-env-") as tmp_str:
            ws = make_workspace(Path(tmp_str), "unused:1")
            cfg_path = ws / ".croft/launch.json"
            cfg = json.loads(cfg_path.read_text())
            port = server.port.getsockname()[1]
            cfg["configurations"][0]["target"] = template.replace("PORT", str(port))
            cfg_path.write_text(json.dumps(cfg, indent=2))
            overrides = {
                "LANG": "C.UTF-8",
                "LC_ALL": "C.UTF-8",
                "LC_MESSAGES": "C.UTF-8",
                **env_override,
            }
            tui = vt.RealCroftPty(
                vt.find_croft_bin(),
                ws,
                open_file=ws / "fw.c",
                zen=False,
                cols=150,
                rows=40,
                env_overrides=overrides,
            )
            try:
                tui.wait_ready("NORMAL", timeout=10.0)
                tui.wait_contains("fw.c", timeout=6.0)
                select_m3_config(tui)
                wait_screen(
                    tui,
                    "CALL STACK",
                    f"{label}: attach 后未显示调用栈面板",
                    timeout=10.0,
                )
                wait_screen(tui, "Attached: Cortex-M3 Firmware", f"{label}: 未显示 Attached")
                server.wait_for("g", timeout=5.0)
                tui.send(SHIFT_F5, settle=0.4)
                wait_screen(tui, "Debug session stopped", f"{label}: Shift+F5 未停止调试")
                server.wait_for("D", timeout=5.0)
                rc = quit_tui(tui)
                assert rc == 0, f"{label}: croft 退出码应为 0，实际 {rc}"
            finally:
                tui.close()
                server.close()
        print(f"PASS Cortex-M3 PTY target 环境变量：{label}")


def find_sidebar_splitter(tui: vt.RealCroftPty) -> tuple[int, int]:
    """返回侧栏右边界 ▕ 的 1-based (col, row)，用作拖拽起点。"""
    for row, line in enumerate(tui.screen_text().splitlines(), start=1):
        if "CALL STACK" in line or "Registers" in line:
            idx = line.find("▕")
            if idx >= 0:
                return idx + 1, row
    raise AssertionError(f"找不到侧栏分割线:\n{tui.screen_text()}")


def drag_sidebar(tui: vt.RealCroftPty, target_col: int) -> None:
    """用真实 SGR 左键把侧栏分割线拖到 1-based target_col。"""
    col, row = find_sidebar_splitter(tui)
    tui.send(f"\x1b[<0;{col};{row}M", settle=0.15)
    tui.send(f"\x1b[<32;{target_col};{row}M", settle=0.25)
    tui.send(f"\x1b[<0;{target_col};{row}m", settle=0.25)
    tui.pump(0.15)


def open_output_channel(tui: vt.RealCroftPty, channel: str) -> None:
    """真实用户路径：Ctrl+Shift+U 显示 OUTPUT，再经命令面板切换输出通道。"""
    tui.send(CTRL_SHIFT_U, settle=0.25)
    wait_screen(tui, "OUTPUT", "未显示 OUTPUT 面板")
    tui.send(CTRL_SHIFT_P, settle=0.25)
    wait_screen(tui, "Command Palette", "未打开命令面板")
    send_text(tui, "Select Channel", per_char=0.008)
    wait_screen(tui, "Output: Select Channel", "命令面板未显示 Output: Select Channel")
    tui.send(ENTER, settle=0.3)
    wait_screen(tui, "Output Channels", "未打开 Output Channels 通道选择器")
    send_text(tui, channel, per_char=0.008)
    wait_screen(tui, channel, f"通道选择器未显示 {channel}")
    tui.send(ENTER, settle=0.35)
    wait_screen(tui, channel, f"OUTPUT 未切换到 {channel} 通道")


def maximize_bottom_panel(tui: vt.RealCroftPty) -> None:
    """若底部面板处于分屏状态，点击标签行的 ▴ 最大化以显示完整日志。"""
    screen = tui.screen_text()
    for row, line in enumerate(screen.splitlines(), start=1):
        if "PROBLEMS" in line and "OUTPUT" in line:
            up = line.rfind("\u25b4")
            if up >= 0:
                x = up + 1
                tui.send(f"\x1b[<0;{x};{row}M\x1b[<0;{x};{row}m", settle=0.35)
            return
    raise AssertionError(f"找不到底部面板标签行:\n{screen}")


def hide_bottom_panel(tui: vt.RealCroftPty) -> None:
    """用 Ctrl+J 循环底部面板直到隐藏，焦点回到编辑器。"""
    for _ in range(3):
        if "PROBLEMS" not in tui.screen_text():
            return
        tui.send(b"\x0a", settle=0.3)
    raise AssertionError(f"底部面板未能隐藏:\n{tui.screen_text()}")


def assert_debug_console_logs(
    tui: vt.RealCroftPty,
    *,
    endpoint: str,
    load: bool,
    adapter_channel: bool = False,
) -> None:
    """打开 OUTPUT 的 Debug Console（或 Debug Adapter）并核对操作日志。"""
    channel = "Debug Adapter" if adapter_channel else "Debug Console"
    open_output_channel(tui, channel)
    maximize_bottom_panel(tui)
    screen = tui.screen_text()
    needles = [
        f"[gdb] connected to {endpoint}",
        "[elf] entry=",
        "[elf] segments:",
    ]
    if load:
        needles += [
            "[load] writing ",
            "[load] readback verified",
            "[load] set PC = 0x08000018",
        ]
    else:
        needles += ["[load] loadOnAttach=false"]
    for needle in needles:
        assert needle in screen, (
            f"{channel} 日志缺少 {needle!r}:\n{screen}"
        )
    hide_bottom_panel(tui)


def click_needle(
    tui: vt.RealCroftPty, needle: str, *, settle: float = 0.25, mods: int = 0
) -> None:
    """用真实 SGR 鼠标按下/抬起点击屏幕上第一次出现的 needle。"""
    screen = tui.screen_text()
    for row, line in enumerate(screen.splitlines(), start=1):
        col = line.find(needle)
        if col >= 0:
            x = col + 1
            tui.send(f"\x1b[<{mods};{x};{row}M\x1b[<{mods};{x};{row}m", settle=settle)
            return
    raise AssertionError(f"屏幕上找不到 {needle!r}:\n{screen}")


def next_nonempty_line(screen: str, needle: str) -> str:
    """返回包含 needle 的行之后第一个非空屏幕行。"""
    lines = screen.splitlines()
    for i, line in enumerate(lines):
        if needle in line:
            for nxt in lines[i + 1 :]:
                if nxt.strip():
                    return nxt
            break
    raise AssertionError(f"屏幕上找不到 {needle!r}:\n{screen}")


def run_collapse() -> None:
    """真实鼠标点击：CALL STACK/VARIABLES/WATCH 标题与 Registers/Locals scope 折叠。

    默认 CALL STACK、VARIABLES、WATCH、Registers、Locals 展开；
    Globals / Statics（expensive）默认收起；点击箭头行切换折叠状态。
    """
    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-collapse-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(tui, "CALL STACK", "折叠测试：attach 后未显示调用栈", timeout=10.0)
            wait_screen(tui, "VARIABLES", "折叠测试：未显示 VARIABLES")
            wait_screen(tui, "Registers", "折叠测试：未显示 Registers")
            wait_screen(tui, "Locals", "折叠测试：未显示 Locals")
            wait_screen(tui, "Globals / Statics", "折叠测试：未显示 Globals / Statics")
            screen = tui.screen_text()
            assert "▾ CALL STACK" in screen, f"CALL STACK 默认应展开:\n{screen}"
            assert "▾ VARIABLES" in screen, f"VARIABLES 默认应展开:\n{screen}"
            assert "▾ Registers" in screen, f"Registers 默认应展开:\n{screen}"
            assert "▾ Locals" in screen, f"Locals 默认应展开:\n{screen}"
            assert "▸ Globals / Statics" in screen, f"Globals / Statics 默认应收起:\n{screen}"

            # 1) CALL STACK 折叠：帧行隐藏，VARIABLES 紧随其后；再次点击展开。
            click_needle(tui, "CALL STACK")
            wait_screen(tui, "▸ CALL STACK", "点击 CALL STACK 未折叠")
            assert "VARIABLES" in next_nonempty_line(tui.screen_text(), "▸ CALL STACK")
            click_needle(tui, "CALL STACK")
            wait_screen(tui, "▾ CALL STACK", "再次点击 CALL STACK 未展开")
            assert "VARIABLES" not in next_nonempty_line(tui.screen_text(), "▾ CALL STACK")

            # 2) VARIABLES 折叠：scope 行隐藏，下一段 WATCH 紧随；状态彼此独立。
            click_needle(tui, "CALL STACK")
            wait_screen(tui, "▸ CALL STACK", "再次折叠 CALL STACK 失败")
            click_needle(tui, "VARIABLES")
            wait_screen(tui, "▸ VARIABLES", "点击 VARIABLES 未折叠")
            wait_screen(tui, "Registers", "VARIABLES 折叠后不应显示 Registers", absent=True)
            assert "WATCH" in next_nonempty_line(tui.screen_text(), "▸ VARIABLES")
            assert "▸ CALL STACK" in tui.screen_text(), "折叠 VARIABLES 后 CALL STACK 应保持折叠"
            click_needle(tui, "CALL STACK")
            wait_screen(tui, "▾ CALL STACK", "展开 CALL STACK 失败")
            wait_screen(tui, "▸ VARIABLES", "展开 CALL STACK 后 VARIABLES 应保持折叠")
            click_needle(tui, "VARIABLES")
            wait_screen(tui, "▾ VARIABLES", "再次点击 VARIABLES 未展开")
            wait_screen(tui, "Registers", "展开 VARIABLES 后未恢复 Registers")

            # 3) Registers scope 折叠：寄存器变量行隐藏；展开恢复并保留数据。
            wait_screen(tui, "xpsr = ", "Registers 展开时应显示 xpsr")
            click_needle(tui, "Registers")
            wait_screen(tui, "▸ Registers", "点击 Registers 未折叠")
            wait_screen(tui, "xpsr = ", "Registers 折叠后应隐藏 xpsr", absent=True)
            click_needle(tui, "Registers")
            wait_screen(tui, "▾ Registers", "再次点击 Registers 未展开")
            wait_screen(tui, "xpsr = ", "Registers 展开后未恢复 xpsr")

            # 4) Locals scope 折叠/展开。
            click_needle(tui, "Locals")
            wait_screen(tui, "▸ Locals", "点击 Locals 未折叠")
            click_needle(tui, "Locals")
            wait_screen(tui, "▾ Locals", "再次点击 Locals 未展开")

            # 5) Globals / Statics（expensive）默认收起，点击展开后再点击收起。
            click_needle(tui, "Globals / Statics")
            wait_screen(tui, "▾ Globals / Statics", "点击 Globals / Statics 未展开")
            click_needle(tui, "Globals / Statics")
            wait_screen(tui, "▸ Globals / Statics", "再次点击 Globals / Statics 未收起")

            # 6) WATCH 标题折叠：+ Add Expression 隐藏；展开后恢复。
            if "WATCH" not in tui.screen_text():
                click_needle(tui, "Registers")
                wait_screen(tui, "▸ Registers", "折叠 Registers 让 WATCH 进入视野失败")
            wait_screen(tui, "WATCH", "未显示 WATCH 区段", timeout=5.0)
            wait_screen(tui, "+ Add Expression", "WATCH 展开时应显示 + Add Expression")
            click_needle(tui, "WATCH")
            wait_screen(tui, "▸ WATCH", "点击 WATCH 未折叠")
            wait_screen(
                tui,
                "+ Add Expression",
                "WATCH 折叠后应隐藏 + Add Expression",
                absent=True,
            )
            click_needle(tui, "WATCH")
            wait_screen(tui, "▾ WATCH", "再次点击 WATCH 未展开")
            wait_screen(tui, "+ Add Expression", "WATCH 展开后未恢复 + Add Expression")

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "折叠测试：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"折叠测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY 侧栏折叠：CALL STACK/VARIABLES/Registers/Locals/WATCH 鼠标点击")


def run_watch_menu() -> None:
    """真实鼠标右键 Globals / Statics 变量，选择 Add to Watch。"""
    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-watch-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(tui, "Globals / Statics", "WATCH 菜单测试：未显示 Globals / Statics", timeout=10.0)

            # 收起占用多行的区段，让 Globals / Statics 的变量行留在屏幕内。
            click_needle(tui, "CALL STACK")
            wait_screen(tui, "▸ CALL STACK", "WATCH 菜单测试：CALL STACK 未折叠")
            click_needle(tui, "Registers")
            wait_screen(tui, "▸ Registers", "WATCH 菜单测试：Registers 未折叠")
            click_needle(tui, "Globals / Statics")
            wait_screen(tui, "▾ Globals / Statics", "WATCH 菜单测试：Globals / Statics 未展开")
            wait_screen(
                tui,
                "counter = 0x00000007",
                "WATCH 菜单测试：Globals / Statics 未显示 counter 值",
            )

            # 只取侧栏内的变量行，避免命中右侧编辑器源码里的 counter。
            row = col = None
            for idx, line in enumerate(tui.screen_text().splitlines(), start=1):
                pos = line.find("counter = 0x")
                if 0 <= pos < 40:
                    row, col = idx, pos + 1
                    break
            assert row is not None, f"WATCH 菜单测试：找不到侧栏 counter 行:\n{tui.screen_text()}"

            # 真实 SGR 右键（button=2）打开变量菜单。
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(tui, "Add to Watch", "变量右键菜单缺少 Add to Watch", timeout=5.0)
            wait_screen(tui, "Copy as Expression", "变量右键菜单缺少 Copy as Expression", timeout=5.0)
            click_needle(tui, "Add to Watch")

            wait_screen(tui, "Watching counter", "选择 Add to Watch 后状态栏未显示 Watching counter")
            deadline = time.monotonic() + 5.0
            while time.monotonic() < deadline:
                tui.pump(0.05)
                screen = tui.screen_text()
                if "▾ WATCH" in screen and "counter = 0x00000007" in screen.split("▾ WATCH", 1)[1]:
                    break
            else:
                raise AssertionError(f"WATCH 区段未显示 counter 的当前值:\n{tui.screen_text()}")

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "WATCH 菜单测试：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"WATCH 菜单测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY Globals / Statics 右键 Add to Watch：菜单项与 WATCH 求值")


def open_add_watch_prompt(tui: vt.RealCroftPty) -> None:
    """命令面板 -> Debug: Add Watch Expression -> 输入弹窗。"""
    tui.send(CTRL_SHIFT_P, settle=0.25)
    wait_screen(tui, "Command Palette", "补全测试：Ctrl+Shift+P 未打开命令面板")
    send_text(tui, "Add Watch Expression", per_char=0.008)
    wait_screen(tui, "Debug: Add Watch Expression", "补全测试：命令面板未显示 Add Watch Expression")
    tui.send(ENTER, settle=0.3)
    wait_screen(tui, "↵ confirm", "补全测试：未打开 Add Watch Expression 弹窗")


def watch_section(tui: vt.RealCroftPty) -> str:
    screen = tui.screen_text()
    assert "▾ WATCH" in screen, f"补全测试：屏幕缺少 WATCH 区段:\n{screen}"
    return screen.split("▾ WATCH", 1)[1]


def wait_watch_row(tui: vt.RealCroftPty, row: str, label: str, *, timeout: float = 5.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        tui.pump(0.05)
        if row in watch_section(tui):
            return
    raise AssertionError(f"{label}：WATCH 区段未显示 {row!r}\n{tui.screen_text()}")


def wait_completion_entry(
    tui: vt.RealCroftPty,
    entry: str,
    label: str,
    *,
    selected: bool = False,
    timeout: float = 6.0,
) -> None:
    """等待候选列表中出现 `entry`；`selected` 时要求它带 `› ` 选中标记。"""
    needle = f"› {entry}" if selected else entry
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        lines = last.splitlines()
        start = next((i for i, line in enumerate(lines) if "› " in line), None)
        if start is not None:
            for row in lines[start:]:
                if "↑↓/Ctrl+J/K choose" in row:
                    break
                if needle in row:
                    return
    raise AssertionError(f"{label}：候选列表未显示 {needle!r}\n{last}")


def click_completion_choice(tui: vt.RealCroftPty, choice: str) -> None:
    """真实鼠标左键点击候选列表中包含 `choice` 的行。"""
    lines = tui.screen_text().splitlines()
    start = next((i for i, line in enumerate(lines) if "› " in line), None)
    assert start is not None, f"补全测试：找不到候选列表:\n{tui.screen_text()}"
    for i in range(start, len(lines)):
        if "↑↓/Ctrl+J/K choose" in lines[i]:
            break
        col = lines[i].find(choice)
        if col >= 0:
            x = col + 1
            y = i + 1
            tui.send(f"\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m", settle=0.25)
            return
    raise AssertionError(f"补全测试：找不到候选 {choice!r}:\n{tui.screen_text()}")


def run_watch_completion() -> None:
    """真实 PTY：Add Watch Expression 的 Locals / Globals 变量补全。"""
    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-watch-comp-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(tui, "Locals", "补全测试：未显示 Locals 作用域", timeout=10.0)
            wait_screen(tui, "Globals / Statics", "补全测试：未显示 Globals / Statics 作用域")

            # 场景 1：Globals / Statics 初始折叠（expensive）时打开输入框，异步
            # 请求返回后输入前缀 `cou` 出现 `counter` 候选；Tab 接受、Enter 提交。
            open_add_watch_prompt(tui)
            send_text(tui, "cou")
            wait_completion_entry(tui, "counter", "补全测试：输入 cou 后未出现 counter 候选", selected=True)
            wait_screen(tui, "↑↓/Ctrl+J/K choose", "补全测试：候选列表未显示按键提示")
            tui.send(b"\t", settle=0.25)
            wait_screen(tui, "↑↓/Ctrl+J/K choose", "补全测试：Tab 接受后候选列表未收起", absent=True)
            wait_screen(tui, "↵ confirm", "补全测试：Tab 接受后弹窗被意外关闭")
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Watching counter", "补全测试：提交 counter 后状态栏未显示 Watching counter")
            wait_watch_row(tui, "counter = 0x00000007", "补全测试：WATCH 未显示 counter 值")

            # 场景 2：空输入 Tab 列出 Locals x 与 Globals counter；上下键切换，
            # Enter 先接受候选（弹窗仍在），再按 Enter 提交本地变量 x。
            open_add_watch_prompt(tui)
            tui.send(b"\t", settle=0.25)
            wait_completion_entry(tui, "x", "补全测试：空输入 Tab 未列出本地变量 x", selected=True)
            wait_completion_entry(tui, "counter", "补全测试：空输入 Tab 未列出全局变量 counter")
            tui.send(b"\x1b[B", settle=0.25)  # Down
            wait_completion_entry(tui, "counter", "补全测试：Down 未选中 counter", selected=True)
            tui.send(b"\x1b[A", settle=0.25)  # Up
            wait_completion_entry(tui, "x", "补全测试：Up 未回到 x", selected=True)
            tui.send(b"\x0a", settle=0.25)  # Ctrl+J
            wait_completion_entry(tui, "counter", "补全测试：Ctrl+J 未选中 counter", selected=True)
            tui.send(b"\x0b", settle=0.25)  # Ctrl+K
            wait_completion_entry(tui, "x", "补全测试：Ctrl+K 未回到 x", selected=True)
            tui.send(b"\x0a", settle=0.25)  # Ctrl+J
            wait_completion_entry(tui, "counter", "补全测试：Ctrl+J 循环未选中 counter", selected=True)
            tui.send(b"\x0b", settle=0.25)  # Ctrl+K
            wait_completion_entry(tui, "x", "补全测试：Ctrl+K 循环未回到 x", selected=True)
            tui.send(ENTER, settle=0.25)
            wait_screen(tui, "↑↓/Ctrl+J/K choose", "补全测试：Enter 接受后候选列表未收起", absent=True)
            wait_screen(tui, "↵ confirm", "补全测试：Enter 接受 x 后弹窗被意外关闭")
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Watching x", "补全测试：提交 x 后状态栏未显示 Watching x")
            wait_watch_row(tui, "x = 0x0000000b", "补全测试：WATCH 未显示 x 值")

            # 场景 3：Esc 先收起候选列表、保留弹窗；再按 Esc 关闭弹窗。
            open_add_watch_prompt(tui)
            tui.send(b"\t", settle=0.25)
            wait_completion_entry(tui, "x", "补全测试：Esc 测试前候选未出现", selected=True)
            tui.send(ESC, settle=0.25)
            wait_screen(tui, "↑↓/Ctrl+J/K choose", "补全测试：Esc 未收起候选列表", absent=True)
            wait_screen(tui, "↵ confirm", "补全测试：Esc 收起候选时误关弹窗")
            tui.send(ESC, settle=0.3)
            wait_screen(tui, "↵ confirm", "补全测试：第二次 Esc 未关闭弹窗", absent=True)

            # 场景 4：真实鼠标点击候选行 counter，接受后 Enter 提交（已 watch）。
            open_add_watch_prompt(tui)
            tui.send(b"\t", settle=0.25)
            wait_completion_entry(tui, "x", "补全测试：鼠标点击前候选未出现", selected=True)
            click_completion_choice(tui, "counter")
            wait_screen(tui, "↑↓/Ctrl+J/K choose", "补全测试：鼠标点击后候选列表未收起", absent=True)
            wait_screen(tui, "↵ confirm", "补全测试：鼠标点击后弹窗被意外关闭")
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Already watching counter", "补全测试：鼠标点击候选后未提交 counter")

            # 场景 5：输入完整变量名 x 时，候选等于输入，Enter 一步提交。
            open_add_watch_prompt(tui)
            send_text(tui, "x")
            wait_completion_entry(tui, "x", "补全测试：输入 x 后未出现候选", selected=True)
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Already watching x", "补全测试：完整输入后 Enter 未直接提交")

            # 场景 6：输入带运算符的表达式，空格后候选收起，Enter 直接提交。
            open_add_watch_prompt(tui)
            send_text(tui, "counter + 1")
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Watching counter + 1", "补全测试：带运算符表达式未直接提交")
            wait_watch_row(
                tui,
                "counter + 1 = 0x0000000",
                "补全测试：WATCH 未显示 counter + 1 值",
            )

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "补全测试：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"补全测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS Cortex-M3 PTY Add Watch Expression 变量补全："
        "前缀过滤/空列表/上下选择/Tab/Enter/鼠标/Esc"
    )


def run_watch_member_completion() -> None:
    """真实 PTY：Add Watch Expression 补全结构体成员（指针 `->`、点号、
    数组元素），按需异步加载子项并用真实按键接受/提交。"""
    server = MockRspServer(program=RICH_ELF)
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-watch-member-") as tmp_str:
        ws = make_struct_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "rich.c",
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("rich.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "Globals / Statics",
                "结构体补全测试：未显示 Globals / Statics 作用域",
                timeout=10.0,
            )
            # 拖宽侧栏，让 WATCH 行的完整表达式与值不被截断；结束前恢复，
            # 保证 quit_tui 点击编辑器中心时不会落在侧栏上。
            origin_col, _ = find_sidebar_splitter(tui)
            drag_sidebar(tui, 80)
            wait_screen(tui, "▾ WATCH", "结构体补全测试：拖宽侧栏后 WATCH 区段消失")

            # 场景 1：指针结构体 `selected->` 按需加载成员；Ctrl+J/K 在成员
            # 候选中导航，输入 h 过滤到 selected->head，Tab 接受、Enter 提交。
            open_add_watch_prompt(tui)
            send_text(tui, "selected->")
            wait_completion_entry(
                tui,
                "selected->status",
                "结构体补全测试：输入 selected-> 后未出现 selected->status 候选",
                selected=True,
                timeout=10.0,
            )
            wait_completion_entry(
                tui,
                "selected->head",
                "结构体补全测试：输入 selected-> 后未列出 selected->head",
                timeout=10.0,
            )
            tui.send(b"\x0a", settle=0.25)  # Ctrl+J
            wait_completion_entry(
                tui,
                "selected->head",
                "结构体补全测试：Ctrl+J 未选中 selected->head",
                selected=True,
            )
            tui.send(b"\x0b", settle=0.25)  # Ctrl+K
            wait_completion_entry(
                tui,
                "selected->status",
                "结构体补全测试：Ctrl+K 未回到 selected->status",
                selected=True,
            )
            send_text(tui, "h")
            wait_completion_entry(
                tui,
                "selected->head",
                "结构体补全测试：输入 h 未过滤到 selected->head",
                selected=True,
            )
            tui.send(b"\t", settle=0.25)
            wait_screen(
                tui,
                "↑↓/Ctrl+J/K choose",
                "结构体补全测试：Tab 接受成员后候选列表未收起",
                absent=True,
            )
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Watching selected->head", "结构体补全测试：未提交 selected->head")
            wait_watch_row(
                tui,
                "selected->head = 0x0007",
                "结构体补全测试：WATCH 未显示 selected->head 值",
            )

            # 场景 2：结构体/union 值 `payload.` 经真实 bracketed paste 输入，
            # 粘贴路径也要按需加载成员并补全。
            open_add_watch_prompt(tui)
            tui.send(b"\x1b[200~payload.\x1b[201~", settle=0.3)
            wait_completion_entry(
                tui,
                "payload.bytes",
                "结构体补全测试：粘贴 payload. 后未出现 payload.bytes 候选",
                timeout=10.0,
            )
            send_text(tui, "b")
            wait_completion_entry(
                tui,
                "payload.bytes",
                "结构体补全测试：输入 b 未过滤到 payload.bytes",
                selected=True,
            )
            tui.send(b"\t", settle=0.25)
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Watching payload.bytes", "结构体补全测试：未提交 payload.bytes")
            wait_watch_row(tui, "payload.bytes", "结构体补全测试：WATCH 未显示 payload.bytes")

            # 场景 3：结构体数组元素 `channels[1].` 两级按需加载并补全成员。
            open_add_watch_prompt(tui)
            send_text(tui, "channels[1].")
            wait_completion_entry(
                tui,
                "channels[1].head",
                "结构体补全测试：输入 channels[1]. 后未出现 channels[1].head 候选",
                timeout=10.0,
            )
            send_text(tui, "h")
            wait_completion_entry(
                tui,
                "channels[1].head",
                "结构体补全测试：输入 h 未过滤到 channels[1].head",
                selected=True,
            )
            tui.send(b"\t", settle=0.25)
            tui.send(ENTER, settle=0.3)
            wait_screen(
                tui, "Watching channels[1].head", "结构体补全测试：未提交 channels[1].head"
            )
            wait_watch_row(
                tui,
                "channels[1].head = 0x0007",
                "结构体补全测试：WATCH 未显示 channels[1].head 值",
            )

            drag_sidebar(tui, origin_col + 1)
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "结构体补全测试：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"结构体补全测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS Cortex-M3 PTY 结构体成员补全："
        "selected-> / payload. / channels[1]. 按需加载与提交"
    )


def run_editor_context_menu() -> None:
    """真实 PTY：调试暂停中右键编辑器变量加入 WATCH，右键源码行添加/移除断点。"""
    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-editor-menu-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "Globals / Statics",
                "编辑器右键测试：未显示 Globals / Statics",
                timeout=10.0,
            )

            def counter_line_pos() -> tuple[int, int]:
                screen = tui.screen_text()
                for idx, line in enumerate(screen.splitlines(), start=1):
                    if "counter = x + 1" in line:
                        return line.find("counter") + 1, idx
                raise AssertionError(
                    f"编辑器右键测试：屏幕找不到 fw.c 的 counter 行:\n{screen}"
                )

            # 1) 右键编辑器中的变量 counter：菜单同时有 Add to Watch 与
            # Add Breakpoint；点击 Add to Watch 后 WATCH 求值。
            col, row = counter_line_pos()
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(tui, "Add to Watch", "编辑器右键菜单缺少 Add to Watch", timeout=5.0)
            wait_screen(tui, "Add Breakpoint", "编辑器右键菜单缺少 Add Breakpoint", timeout=5.0)
            click_needle(tui, "Add to Watch")
            wait_screen(tui, "Watching counter", "编辑器右键 Add to Watch 未加入 counter")
            wait_watch_row(tui, "counter = 0x00000007", "编辑器右键 Add to Watch 未求值")

            # 2) 再次右键该源码行，点击 Add Breakpoint；设置后同一行右键菜单
            # 改为 Remove Breakpoint，点击后移除。
            col, row = counter_line_pos()
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(tui, "Add Breakpoint", "编辑器右键菜单缺少 Add Breakpoint")
            click_needle(tui, "Add Breakpoint")
            wait_screen(
                tui,
                "Breakpoint set at fw.c:3",
                "编辑器右键 Add Breakpoint 未设置断点",
            )

            col, row = counter_line_pos()
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(
                tui,
                "Remove Breakpoint",
                "已有断点行的编辑器右键菜单应显示 Remove Breakpoint",
            )
            click_needle(tui, "Remove Breakpoint")
            wait_screen(
                tui,
                "Breakpoint removed from fw.c:3",
                "编辑器右键 Remove Breakpoint 未移除断点",
            )

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "编辑器右键测试：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"编辑器右键测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY 编辑器右键：Add to Watch 与 Add Breakpoint")


def wait_for_stop_line(tui: vt.RealCroftPty, address: str, label: str, timeout: float = 6.0) -> str:
    """等待包含 address 的反汇编行带上编辑器 gutter 停止箭头。"""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        for line in last.splitlines():
            if address in line and "\u25b6" in line:
                return last
    raise AssertionError(f"{label}：汇编 {address} 行未出现停止标记\n{last}")


def assembly_lines(screen: str) -> list[str]:
    """提取汇编编辑视图的反汇编指令/源码注释行（用于确认只读未被改写）。"""
    return [
        line
        for line in screen.splitlines()
        if "080000" in line or "@ fw.c:" in line
    ]


def wait_for_stop_marks(
    tui: vt.RealCroftPty, address: str, count: int, label: str, timeout: float = 6.0
) -> str:
    """等待至少 `count` 个可见视口的 `address` 行带上停止箭头（分屏校验）。"""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        marked = sum(
            line.count("\u25b6") for line in last.splitlines() if address in line
        )
        if marked >= count:
            return last
    raise AssertionError(f"{label}：期望 {count} 个视口在 {address} 处有停止标记\n{last}")


def wait_for_text_stop_line(
    tui: vt.RealCroftPty, needle: str, label: str, timeout: float = 6.0
) -> str:
    """等待包含 needle 的编辑器窗格行带停止箭头。

    并排分屏时同一终端行包含多个窗格（例如左侧 C 源码行带箭头、右侧
    汇编的 `@ fw.c:` 注释在同一行），先按窗格竖边框切分再匹配。
    """
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        for line in last.splitlines():
            for seg in line.replace("\u258f", "\u2595").split("\u2595"):
                if needle in seg and "\u25b6" in seg:
                    return last
    raise AssertionError(f"{label}：{needle!r} 行未出现停止标记\n{last}")


def run_assembly_view() -> None:
    """真实 PTY：C 源码右键 Open Assembly 打开只读编辑面板汇编视图，验证
    ARM 汇编高亮、只读标记与编辑拒绝、PC 定位、F11/F10 指令级步进，以及
    `:vsp`/`:sp` 分屏查看同一汇编视图。"""
    server = MockRspServer()
    bl_addr = 0x08000028
    bl_return = 0x0800002C
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-assembly-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=240,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "Globals / Statics",
                "汇编视图：未显示 Globals / Statics",
                timeout=10.0,
            )

            # 1) 暂停中真实右键 C 源码 -> Open Assembly（以 :vsp 效果左右分屏）
            screen = tui.screen_text()
            row = col = None
            for idx, line in enumerate(screen.splitlines(), start=1):
                if "counter = x + 1" in line:
                    row = idx
                    col = line.find("counter") + 1
                    break
            assert row is not None, f"汇编视图：找不到 fw.c 的 counter 行:\n{screen}"
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(
                tui,
                "Open Assembly",
                "编辑器右键菜单缺少 Open Assembly",
                timeout=5.0,
            )
            click_needle(tui, "Open Assembly")
            wait_screen(tui, "fw.c.s", "未打开当前 C 文件的汇编标签", timeout=8.0)
            wait_screen(tui, "ARM Assembly", "汇编标签未启用 ARM 汇编语法高亮")
            # Open Assembly 直接像 :vsp 一样右侧分屏打开汇编：左侧 C 源码
            # 分屏仍可见，并在当前调试行（初始 PC 对应 fw.c:2）带停止行三角形。
            wait_for_text_stop_line(
                tui,
                "unsigned inc",
                "Open Assembly 未像 :vsp 一样保留左侧 C 源码分屏与停止行三角形",
            )
            wait_screen(tui, "inc:", "汇编标签缺少 inc 函数标签")
            wait_screen(tui, "08000000:", "汇编标签缺少地址列")
            wait_screen(tui, "sub sp, sp, 0x4", "汇编标签缺少 PC 处指令")
            wait_screen(
                tui,
                "@ fw.c:3: counter = x + 1;",
                "汇编视图的源码注释未内联显示对应的 C 源码",
            )
            wait_screen(
                tui,
                "@ fw.c:7: for (;;) inc(counter);",
                "汇编视图未内联显示循环所在 C 源码行",
            )
            wait_screen(tui, "Cortex-M3  asm", "打开汇编不应弹出消息卡片", absent=True)
            # 1a) 跳转/调用指令行尾显示目的地的函数与代码（绝对地址、符号与目标指令）
            wait_screen(
                tui,
                "@ -> 08000000 <inc> sub sp, sp, 0x4",
                "bl.w 行尾未显示跳转目标函数与目标代码",
            )
            wait_screen(
                tui,
                "@ -> 0800001e <start+0x6> mov r0, 0x48",
                "b 行尾未显示跳转目标函数与目标代码",
            )

            # 1b) 汇编标签标记为只读：标题锁标记（当前终端回退字形为 L）与
            # 状态栏 Read-only；编辑动作被拒绝且不改写指令行。
            wait_screen(tui, "Read-only", "汇编标签未显示状态栏 Read-only 标记")
            wait_screen(tui, "fw.c.s L", "汇编标签标题缺少只读锁标记")
            asm_before = assembly_lines(tui.screen_text())
            assert asm_before, "汇编视图没有可供只读校验的指令行"
            tui.send("i", settle=0.25)
            scr = wait_screen(
                tui,
                "Assembly view is read-only",
                "只读汇编按 i 未拒绝编辑并提示只读",
                timeout=4.0,
            )
            assert "-- INSERT --" not in scr and "NORMAL" in scr, (
                f"只读汇编不应进入 INSERT 模式:\n{scr}"
            )
            tui.send(ESC, settle=0.2)
            for seq, label in [("x", "x"), ("dd", "dd"), ("p", "p")]:
                tui.send(seq, settle=0.25)
                wait_screen(
                    tui,
                    "Assembly view is read-only",
                    f"只读汇编按 {label} 未拒绝编辑",
                    timeout=4.0,
                )
            assert assembly_lines(tui.screen_text()) == asm_before, (
                "只读汇编被编辑动作改写了内容:\n" + tui.screen_text()
            )
            assert "NORMAL" in tui.screen_text(), "只读汇编编辑拒绝后应保持 NORMAL 模式"

            # 1c) 点击行尾目的地：左键直接跳到目标指令行，Ctrl+点击同样生效
            click_needle(tui, "@ -> 0800001e", settle=0.35)
            wait_screen(
                tui, "Jumped to 0x0800001e", "左键点击跳转目的地未定位目标地址"
            )
            wait_screen(tui, "Ln 22, Col 1", "点击跳转后光标未落在目标指令行")
            click_needle(tui, "@ -> 08000000", settle=0.35, mods=16)
            wait_screen(
                tui, "Jumped to 0x08000000", "Ctrl+点击跳转目的地未定位目标地址"
            )
            wait_screen(tui, "Ln 3, Col 1", "Ctrl+点击跳转后光标未落在目标指令行")

            # 2) 初始 PC(0x08000000) 处有停止行箭头，左侧 C 源码分屏同步
            screen = wait_for_stop_line(tui, "08000000:", "打开汇编后未定位当前 PC")
            wait_for_text_stop_line(
                tui, "unsigned inc", "初始 PC 停止行未同步到 C 源码分屏"
            )

            # 3) 语法高亮：地址/机器码、助记符、寄存器与函数标签颜色互不相同
            lines = screen.splitlines()
            pc_idx = next(i for i, line in enumerate(lines) if "08000000:" in line)
            pc_line = lines[pc_idx]
            addr_col = pc_line.find("08000000:")
            mnem_col = pc_line.find("sub", addr_col + 9)
            reg_col = pc_line.find("sp", mnem_col + 3)
            label_idx = next(i for i, line in enumerate(lines) if "inc:" in line)
            label_col = lines[label_idx].find("inc:")
            assert (
                addr_col >= 0 and mnem_col > addr_col and reg_col > mnem_col and label_col >= 0
            ), f"汇编视图：无法定位高亮 token:\n{screen}"
            addr_fg = tui.cell_style(addr_col, pc_idx)[0]
            mnem_fg = tui.cell_style(mnem_col, pc_idx)[0]
            reg_fg = tui.cell_style(reg_col, pc_idx)[0]
            label_fg = tui.cell_style(label_col, label_idx)[0]
            assert mnem_fg != addr_fg, f"助记符未与地址列区分着色: {mnem_fg} == {addr_fg}"
            assert mnem_fg != reg_fg, f"助记符未与寄存器区分着色: {mnem_fg} == {reg_fg}"
            assert label_fg != mnem_fg, f"函数标签未与助记符区分着色: {label_fg} == {mnem_fg}"

            # 4) F11 在汇编标签中按指令单步：RSP 发 s，停在下一条指令
            before = len(server.snapshot())
            tui.send(F11, settle=0.4)
            wait_for_stop_line(tui, "08000002:", "F11 未把停止行推进到下一条指令")
            wait_for_text_stop_line(
                tui, "unsigned inc", "F11 单步后 C 源码分屏停止行三角形消失"
            )
            sent = server.snapshot()[before:]
            assert server.pc == 0x08000002, f"F11 后 PC 应为 0x08000002，实际 {server.pc:#x}"
            assert "s" in sent and "c" not in sent, f"汇编 F11 应发 RSP 单步 s: {sent}"

            # 5) 继续后中断暂停，把目标停在 bl 指令（0x08000028）
            server.continue_mode = "wait_pause"
            before = len(server.snapshot())
            tui.send(F5, settle=0.35)
            server.wait_for("c", start=before, timeout=4.0)
            server.pc = bl_addr
            tui.send(F6, settle=0.4)
            wait_for_stop_line(tui, "08000028:", "运行/暂停后未在汇编视图定位 bl 指令")
            wait_for_text_stop_line(
                tui,
                "for (;;) inc",
                "停在 bl 指令后 C 源码分屏未同步第 7 行停止行三角形",
            )

            # 6) 汇编 F10 在 bl 上按指令级 step over：临时断点跳过调用并停在返回地址
            server.continue_mode = "to_bp"
            before = len(server.snapshot())
            tui.send(F10, settle=0.5)
            wait_for_stop_line(tui, "0800002c:", "汇编 F10 未停在 bl 的返回地址")
            wait_for_text_stop_line(
                tui,
                "for (;;) inc",
                "汇编 F10 停止后 C 源码分屏未同步第 7 行停止行三角形",
            )
            sent = server.snapshot()[before:]
            assert server.pc == bl_return, (
                f"汇编 F10 后 PC 应为返回地址 {bl_return:#x}，实际 {server.pc:#x}"
            )
            assert f"Z1,{bl_return:x},2" in sent, f"汇编 F10 未在返回地址装临时断点: {sent}"
            assert "c" in sent, f"汇编 F10 未继续到返回地址: {sent}"
            assert "s" not in sent, f"汇编 F10 在 bl 上不应单步进函数: {sent}"

            # 7) 在右侧汇编分屏上再 `:vsp`：两个汇编视口并排（左侧仍是
            # C 源码分屏），两个汇编视口都显示同一指令与停止行，新分屏仍
            # 只读，`:w` 被拒绝。
            tui.ex("vsp", wait=0.4)
            scr = wait_for_stop_marks(
                tui, "0800002c:", 2, ":vsp 未打开两个并排的汇编视口"
            )
            assert scr.count("fw.c.s L") >= 2, f":vsp 后两个视口应显示只读汇编标签:\n{scr}"
            assert "Read-only" in scr, f":vsp 分屏后状态栏应保持只读标记:\n{scr}"
            tui.send("i", settle=0.25)
            wait_screen(
                tui,
                "Assembly view is read-only",
                "分屏后的汇编视图按 i 未拒绝编辑",
                timeout=4.0,
            )
            assert "-- INSERT --" not in tui.screen_text(), "分屏后的汇编视图不应进入 INSERT"
            tui.send(ESC, settle=0.15)
            tui.ex("w", wait=0.3)
            scr = wait_screen(
                tui,
                "Assembly view is read-only",
                "只读汇编 :w 未拒绝保存",
                timeout=4.0,
            )
            assert "Save failed" not in scr and "scratch" not in scr.lower(), (
                f"只读汇编 :w 不应进入 scratch 保存失败路径:\n{scr}"
            )
            tui.send("ZZ", settle=0.3)
            scr = wait_screen(
                tui,
                "Assembly view is read-only",
                "只读汇编 ZZ 未拒绝保存并关闭",
                timeout=4.0,
            )
            assert scr.count("fw.c.s L") >= 2, (
                f"只读汇编 ZZ 被拒绝后不应关闭分屏标签:\n{scr}"
            )
            # 8) `:sp` 上下分屏：在并排之上再叠加上下视图，三个视口都保持
            # 停止行与只读状态。
            tui.ex("sp", wait=0.4)
            scr = wait_for_stop_marks(
                tui, "0800002c:", 3, ":sp 未打开第三个上下分割的汇编视口"
            )
            assert scr.count("fw.c.s L") >= 3, f":sp 后三个视口应显示只读汇编标签:\n{scr}"
            assert "Read-only" in scr, f":sp 分屏后状态栏应保持只读标记:\n{scr}"
            # 分屏视口复制同一跳转链接，点击目的地照常定位
            click_needle(tui, "@ -> 08000000", settle=0.35)
            wait_screen(
                tui, "Jumped to 0x08000000", "分屏汇编点击目的地未跳转到目标地址"
            )

            # 8b) 多开汇编分屏后，Open Assembly 留下的左侧 C 源码分屏仍在，
            # 并在第 7 行（for (;;) inc(counter);）同步显示停止行三角形；
            # 点击汇编分屏行把焦点切回汇编继续调试时 C 源码箭头仍保持。
            wait_for_text_stop_line(
                tui,
                "for (;;) inc",
                "多分屏后 C 源码分屏停止行三角形消失",
            )
            click_needle(tui, "0800002c:", settle=0.4)
            wait_for_text_stop_line(
                tui,
                "for (;;) inc",
                "聚焦汇编分屏后 C 源码停止行三角形消失",
            )
            wait_for_stop_line(
                tui, "0800002c:", "聚焦汇编分屏后汇编停止行三角形消失"
            )

            # 9) 跨标签跳转：控制台 `asm` 只打开目标地址附近的汇编片段，点击片段里
            # `bl.w` 的目的地（不在当前标签内）会按地址反汇编目标函数，打开并
            # 切换到目标函数所属 C 源码，同时同步打开该源码对应的只读汇编。
            tui.ex("only", wait=0.35)
            # 仅剩的汇编分屏只有 fw.c.s 一个标签（单标签不显示 ✕），用 :bd
            # 关闭它，确保目标地址不在任何已打开的汇编标签里，点击目的地址
            # 才会走 “按地址反汇编目标函数” 的跨标签路径。
            tui.ex("bd", wait=0.35)
            wait_screen(tui, "fw.c.s L", "关闭 fw.c.s 标签失败", absent=True)
            tui.send(CTRL_SHIFT_D, settle=0.3)
            send_text(tui, "asm 0x08000028 4")
            tui.send(ENTER, settle=0.45)
            wait_screen(tui, "asm.s", "汇编片段未打开 asm.s 标签", timeout=6.0)
            wait_screen(
                tui,
                "@ -> 08000000 <inc>",
                "汇编片段的 bl.w 行尾未显示跨函数跳转目标",
            )
            click_needle(tui, "@ -> 08000000", settle=0.45)
            wait_screen(
                tui,
                "fw.c.s L",
                "跨函数跳转未同步打开目标 C 源码对应的只读汇编标签",
                timeout=8.0,
            )
            wait_screen(tui, "Jumped to 0x08000000", "跨函数跳转未定位目标地址")
            wait_screen(tui, "08000000:", "跨函数跳转标签缺少目标指令")
            # 目标函数 inc 属于 fw.c：打开并切换到 C 源码分屏，状态栏不再
            # 处于只读汇编标签。
            scr = wait_screen(
                tui,
                "unsigned inc",
                "跨函数跳转未打开并切换到目标 C 源码分屏",
                timeout=8.0,
            )
            assert "Read-only" not in scr, (
                f"跨函数跳转后焦点应切到目标 C 源码标签:\n{scr}"
            )
            # 目标源码 fw.c 第 2 行与当前停止行（第 7 行）不同：新打开的源码
            # 标签先写入停止行后仍须把光标留在目标源码行，不能被下一帧停止
            # 行同步拉回第 7 行。
            wait_screen(
                tui,
                f"Ln {_source_line(FW_C, 'unsigned inc(unsigned x) {')}, Col 1",
                "跨函数跳转后 C 源码光标被停止行同步拉回，未定位目标源码行",
            )

            # 结束会话并退出
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "汇编视图测试：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"汇编视图测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS Cortex-M3 PTY 汇编视图：Open Assembly（vsp 效果分屏）、ARM 汇编高亮、"
        "只读标记与拒绝编辑、PC 定位、F10/F11 指令级步进、:vsp/:sp 分屏、"
        "跳转目的地点击跳转与 C 源码同步停止行"
    )


def run_assembly_cross_source_jump() -> None:
    """真实 PTY：汇编里跳转到另一个 C 源码文件的函数时，打开并切换到目标
    C 源码，同时当前汇编分屏同步打开该源码对应的汇编并定位目标指令。"""
    board_addr = _elf_symbol_address(JUMP_ELF, "board_remap") & ~1
    jump_needle = f"@ -> {board_addr:08x} <board_remap>"
    jumped_status = f"Jumped to {board_addr:#010x}"
    board_line = f"{board_addr:08x}:"
    board_source_line = _source_line(JUMP_OTHER_C, "unsigned board_remap(unsigned x) {")
    inc_source_line = _source_line(JUMP_C, "unsigned inc(unsigned x) {")
    server = MockRspServer(program=JUMP_ELF)
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-cross-source-") as tmp_str:
        ws = make_jump_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "jump.c",
            zen=False,
            cols=240,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("jump.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "Globals / Statics",
                "跨 C 源码跳转：未显示 Globals / Statics",
                timeout=10.0,
            )

            # 1) C 源码右键 Open Assembly 打开 jump.c 的左右分屏汇编。
            screen = tui.screen_text()
            row = col = None
            for idx, line in enumerate(screen.splitlines(), start=1):
                if "counter = x + 1" in line:
                    row = idx
                    col = line.find("counter") + 1
                    break
            assert row is not None, f"跨 C 源码跳转：找不到 jump.c 的 counter 行:\n{screen}"
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(
                tui,
                "Open Assembly",
                "跨 C 源码跳转：右键菜单缺少 Open Assembly",
                timeout=5.0,
            )
            click_needle(tui, "Open Assembly")
            wait_screen(tui, "jump.c.s", "跨 C 源码跳转：未打开 jump.c 汇编", timeout=8.0)
            # 聚焦右侧汇编分屏并滚到文件末尾，让 start 里的 bl.w 目标行可见。
            click_needle(tui, "08000000:", settle=0.3)
            tui.send("G", settle=0.35)
            wait_screen(
                tui,
                jump_needle,
                "跨 C 源码跳转：start 的 bl.w 未显示 jump_other.c 目标函数",
                timeout=8.0,
            )

            # 2) 真实点击跨文件跳转目的地。
            click_needle(tui, jump_needle, settle=0.45)
            wait_screen(
                tui,
                jumped_status,
                "跨 C 源码跳转：未定位目标地址",
                timeout=8.0,
            )
            # 3) 目标 C 源码打开并成为活动标签，光标定位到目标源码行；
            #    状态栏不应再有只读汇编的 Read-only 标记。
            scr = wait_screen(
                tui,
                "unsigned board_remap",
                "跨 C 源码跳转：未打开并切换到目标 C 源码",
                timeout=8.0,
            )
            wait_screen(
                tui,
                f"Ln {board_source_line}, Col 1",
                "跨 C 源码跳转：目标 C 源码未定位到目标函数行",
            )
            assert "Read-only" not in scr, (
                f"跨 C 源码跳转：焦点应切到 C 源码而不是只读汇编:\n{scr}"
            )
            # 4) 当前汇编分屏同步打开并显示目标 C 源码对应的汇编，定位到
            #    board_remap 入口；源码与汇编仍在左右分屏同时可见。
            wait_screen(
                tui,
                "jump_other.c.s L",
                "跨 C 源码跳转：未同步打开目标 C 源码对应的只读汇编",
                timeout=8.0,
            )
            wait_screen(tui, "board_remap:", "跨 C 源码跳转：目标汇编缺少 board_remap")
            wait_screen(tui, board_line, "跨 C 源码跳转：目标汇编未定位到目标地址")
            scr = tui.screen_text()
            assert "unsigned board_remap" in scr and board_line in scr, (
                f"跨 C 源码跳转：目标源码与对应汇编未同时显示:\n{scr}"
            )

            # 5) 连续跨 C 源码跳转：点击 jump_other.c.s 中 board_remap 调用 inc
            #    的跳转链接，切回 jump.c 源码；右侧已打开的 jump.c.s 标签需被
            #    激活并定位，左右分屏数量不增长（不残留旧源码/汇编第三列）。
            back_needle = "@ -> 08000000 <inc>"
            wait_screen(
                tui,
                back_needle,
                "跨 C 源码跳转：jump_other.c.s 未显示回跳 jump.c 的链接",
            )
            click_needle(tui, back_needle, settle=0.45)
            wait_screen(
                tui,
                "Jumped to 0x08000000",
                "跨 C 源码跳转：回跳未定位目标地址",
                timeout=8.0,
            )
            wait_screen(
                tui,
                "unsigned inc",
                "跨 C 源码跳转：回跳未切换到 jump.c 目标 C 源码",
                timeout=8.0,
            )
            wait_screen(
                tui,
                f"Ln {inc_source_line}, Col 1",
                "跨 C 源码跳转：回跳未定位到 jump.c 目标函数行",
            )
            wait_screen(tui, "inc:", "跨 C 源码跳转：回跳后右侧未显示 jump.c 汇编")
            wait_screen(
                tui,
                "08000000:",
                "跨 C 源码跳转：回跳后 jump.c.s 未定位到目标地址",
            )
            scr = wait_screen(
                tui,
                "jump.c.s L",
                "跨 C 源码跳转：回跳未激活已打开的 jump.c.s 汇编标签",
            )
            assert "board_remap:" not in scr, (
                f"跨 C 源码跳转：回跳后右侧仍停留在旧汇编:\n{scr}"
            )
            assert "unsigned board_remap(unsigned x) {" not in scr, (
                f"跨 C 源码跳转：回跳后左侧仍停留在旧源码或新增了第三分屏:\n{scr}"
            )
            assert "unsigned inc" in scr and "08000000:" in scr, (
                f"跨 C 源码跳转：回跳后目标源码与对应汇编未同时显示:\n{scr}"
            )

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "跨 C 源码跳转：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"跨 C 源码跳转：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS Cortex-M3 PTY 跨 C 源码跳转：打开并切换目标 C 源码，"
        "同步打开该源码对应的只读汇编并定位目标指令"
    )


def run_assembly_stop_follows_source_change() -> None:
    """真实 PTY：调试停止跨 C 源文件时自动打开/切换对应源码，汇编模式已
    打开时同步切到该源码对应的汇编并定位；同源变化保持当前汇编焦点。"""
    board_addr = _elf_symbol_address(JUMP_ELF, "board_remap") & ~1
    board_line = f"{board_addr:08x}:"
    same_file_line = f"{board_addr + 8:08x}:"
    server = MockRspServer(program=JUMP_ELF)
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-stop-source-") as tmp_str:
        ws = make_jump_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "jump.c",
            zen=False,
            cols=240,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("jump.c", timeout=6.0)
            # 预先把 jump_other.c 打开为同组标签，再切回 jump.c：复现
            # 用户截图中目标源码已在左侧标签栏打开的路径。
            tui.ex("e jump_other.c", wait=0.35)
            wait_screen(tui, "unsigned board_remap", "停止跨源码：未打开 jump_other.c", timeout=6.0)
            tui.ex("bp", wait=0.35)
            wait_screen(
                tui,
                "counter = x + 1",
                "停止跨源码：未切回 jump.c 标签",
                timeout=6.0,
            )
            select_m3_config(tui)
            wait_screen(
                tui,
                "Globals / Statics",
                "停止跨源码：未显示 Globals / Statics",
                timeout=10.0,
            )

            # 1) 右键 jump.c -> Open Assembly，右侧打开 jump.c.s 且焦点在汇编。
            scr = tui.screen_text()
            row = col = None
            for idx, line in enumerate(scr.splitlines(), start=1):
                if "counter = x + 1" in line:
                    row = idx
                    col = line.find("counter") + 1
                    break
            assert row is not None, f"停止跨源码：找不到 jump.c 的 counter 行:\n{scr}"
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(
                tui,
                "Open Assembly",
                "停止跨源码：右键菜单缺少 Open Assembly",
                timeout=5.0,
            )
            click_needle(tui, "Open Assembly")
            wait_screen(tui, "jump.c.s L", "停止跨源码：未打开 jump.c 汇编", timeout=8.0)
            wait_screen(tui, "Read-only", "停止跨源码：汇编打开后应聚焦只读汇编")
            tui.send("G", settle=0.3)

            # 2) F11 指令级单步进入 jump_other.c 的 board_remap（模拟当前
            #    指令的前一条跳到函数入口）：源码分屏切到已打开的
            #    jump_other.c 标签，右侧汇编同步切到 jump_other.c.s 并
            #    停在入口指令；汇编保持活动（Read-only），继续支持指令步进。
            server.pc = board_addr - 2
            before = len(server.snapshot())
            tui.send(F11, settle=0.5)
            assert server.pc == board_addr, (
                f"停止跨源码：F11 后 PC 应为 {board_addr:#x}，实际 {server.pc:#x}"
            )
            sent = server.snapshot()[before:]
            assert "s" in sent, f"停止跨源码：汇编 F11 应发送指令单步 s: {sent}"
            wait_for_text_stop_line(
                tui,
                "unsigned board_remap",
                "停止跨源码：左侧源码分屏未切到 jump_other.c 并标记停止行",
            )
            wait_screen(
                tui,
                "jump_other.c.s L",
                "停止跨源码：右侧汇编未同步切到 jump_other.c.s",
                timeout=8.0,
            )
            wait_screen(tui, "board_remap:", "停止跨源码：目标汇编缺少 board_remap")
            wait_for_stop_line(
                tui,
                board_line,
                "停止跨源码：目标汇编未定位停止指令",
            )
            scr = tui.screen_text()
            assert "Read-only" in scr, (
                f"停止跨源码：汇编活动时跨源码停止后应保持汇编焦点:\n{scr}"
            )
            assert "unsigned board_remap" in scr and board_line in scr, (
                f"停止跨源码：源码与对应汇编未同时显示:\n{scr}"
            )
            assert "counter = x + 1" not in scr, (
                f"停止跨源码：左侧仍显示旧的 jump.c 内容:\n{scr}"
            )

            # 3) 同源码文件内 F11 到下一行：保持当前汇编标签，停止行在源码
            #    和汇编同步移动，不切回旧文件也不新增分屏。
            server.pc = board_addr + 6
            tui.send(F11, settle=0.5)
            assert server.pc == board_addr + 8, (
                f"停止跨源码：同文件 F11 后 PC 应为 {board_addr + 8:#x}，实际 {server.pc:#x}"
            )
            wait_for_stop_line(
                tui,
                same_file_line,
                "停止跨源码：同文件单步后汇编未定位新指令",
            )
            wait_for_text_stop_line(
                tui,
                "unsigned y = x ^ 0x55;",
                "停止跨源码：同文件单步后源码未同步到新行",
            )
            scr = tui.screen_text()
            assert "Read-only" in scr and "jump_other.c.s L" in scr, (
                f"停止跨源码：同文件停止不应切走汇编视图:\n{scr}"
            )
            assert "unsigned board_remap" in scr and "board_remap:" in scr, (
                f"停止跨源码：同文件停止后源码与汇编应同时可见:\n{scr}"
            )

            # 4) F11 再跨回 jump.c 的 inc：复用已打开的 jump.c 源码/汇编
            #    标签并定位，仍为左右双分屏；不残留 jump_other 的内容。
            server.pc = 0x07FFFFFE
            tui.send(F11, settle=0.5)
            assert server.pc == 0x08000000, (
                f"停止跨源码：回跳 F11 后 PC 应为 0x08000000，实际 {server.pc:#x}"
            )
            wait_for_text_stop_line(
                tui,
                "unsigned inc",
                "停止跨源码：回跳后左侧源码未切回 jump.c",
            )
            wait_for_stop_line(
                tui,
                "08000000:",
                "停止跨源码：回跳后右侧汇编未切回 jump.c.s 并定位",
            )
            scr = tui.screen_text()
            assert "jump.c.s L" in scr and "Read-only" in scr, (
                f"停止跨源码：回跳后应激活已打开的 jump.c.s 汇编标签:\n{scr}"
            )
            assert "unsigned inc" in scr and "08000000:" in scr, (
                f"停止跨源码：回跳后源码与对应汇编未同时显示:\n{scr}"
            )
            assert (
                "unsigned board_remap(unsigned x) {" not in scr
                and "board_remap:" not in scr
            ), f"停止跨源码：回跳后仍残留 jump_other.c 内容:\n{scr}"

            # 5) 切到左侧源码为活动视图，再跨回 jump_other.c：停止后源码
            #    标签保持活动（非只读），右侧旁分的汇编同步切换并定位。
            click_needle(tui, "unsigned inc", settle=0.35)
            wait_screen(tui, "Read-only", "停止跨源码：应能切回源码活动视图", absent=True)
            server.pc = board_addr - 2
            tui.send(F11, settle=0.5)
            assert server.pc == board_addr
            wait_for_text_stop_line(
                tui,
                "unsigned board_remap",
                "停止跨源码：源码活动时跨源停止未切换左侧源码",
            )
            wait_for_stop_line(
                tui,
                board_line,
                "停止跨源码：源码活动时跨源停止未定位右侧汇编",
            )
            scr = tui.screen_text()
            assert "Read-only" not in scr, (
                f"停止跨源码：源码活动时跨源停止不应把焦点切到只读汇编:\n{scr}"
            )
            assert "unsigned board_remap" in scr and board_line in scr, (
                f"停止跨源码：源码活动时源码与旁侧汇编未同时显示:\n{scr}"
            )
            assert "counter = x + 1" not in scr, (
                f"停止跨源码：源码活动时跨源停止后左侧仍显示旧源码:\n{scr}"
            )

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "停止跨源码：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"停止跨源码：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS Cortex-M3 PTY 停止跨源码：自动打开/切换对应源码与只读汇编并定位停止行"
    )


def run_editor_watch_member_path() -> None:
    """真实 PTY：调试暂停中右键 rich.c 的 channels[1].status 成员路径，
    菜单 Add to Watch 加入完整访问链并写入 WATCH 区段。"""
    server = MockRspServer(program=RICH_ELF)
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-editor-path-") as tmp_str:
        ws = make_struct_workspace(Path(tmp_str), server.endpoint)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "rich.c",
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("rich.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "Globals / Statics",
                "编辑器右键路径测试：未显示 Globals / Statics",
                timeout=10.0,
            )
            origin_col, _ = find_sidebar_splitter(tui)
            drag_sidebar(tui, 80)
            wait_screen(
                tui,
                "▾ WATCH",
                "编辑器右键路径测试：拖宽侧栏后 WATCH 区段消失",
            )

            target_row = target_col = None
            screen = tui.screen_text()
            for idx, line in enumerate(screen.splitlines(), start=1):
                pos = line.find("for (;;) channels[1].status")
                if pos >= 0:
                    status_pos = line.find("status", pos)
                    target_row = idx
                    target_col = status_pos + 3  # 1-based，点击 status 中间
                    break
            assert target_row is not None, (
                f"编辑器右键路径测试：屏幕找不到 channels[1].status 行:\n{screen}"
            )

            tui.send(
                f"\x1b[<2;{target_col};{target_row}M\x1b[<2;{target_col};{target_row}m",
                settle=0.3,
            )
            wait_screen(
                tui,
                "Add to Watch",
                "编辑器右键路径测试：右键菜单缺少 Add to Watch",
                timeout=5.0,
            )
            wait_screen(
                tui,
                "Add Breakpoint",
                "编辑器右键路径测试：右键菜单缺少 Add Breakpoint",
                timeout=5.0,
            )
            click_needle(tui, "Add to Watch")
            wait_screen(
                tui,
                "Watching channels[1].status",
                "编辑器右键路径测试：未加入完整成员路径 channels[1].status",
            )
            wait_watch_row(
                tui,
                "channels[1].status = ",
                "编辑器右键路径测试：WATCH 区段未显示 channels[1].status",
            )

            drag_sidebar(tui, origin_col + 1)
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(
                tui,
                "Debug session stopped",
                "编辑器右键路径测试：Shift+F5 未停止调试",
            )
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"编辑器右键路径测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY 编辑器右键：成员/下标访问路径 Add to Watch")


def run_launch_breakpoints() -> None:
    """真实 PTY：launch.json 的 "breakpoints" 支持函数名、文件:行、
    文件:函数与函数():相对行，并在启动时应用。"""
    import json

    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-launch-bp-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        # 把 fw.c 放到子目录，验证 "fw.c:..." 这类只有文件名的配置按 basename
        # 在工作区中查找；sourceFileMap 让 ELF 行表指向同一文件。
        src_dir = ws / "src"
        src_dir.mkdir(exist_ok=True)
        (ws / "fw.c").rename(src_dir / "fw.c")
        config_path = ws / ".croft" / "launch.json"
        config = json.loads(config_path.read_text())
        c0 = config["configurations"][0]
        c0["sourceFileMap"] = {"/fixture": str(src_dir)}
        c0["breakpoints"] = [
            "inc",          # 函数断点：inc 入口
            "fw.c:4",       # 文件:行
            "fw.c:inc",     # 文件:函数 -> inc 函数名所在第 2 行
            "inc:2",        # 函数:相对行 -> inc 起始行(2)算第 2 行 = 第 3 行
            "start():2",    # start 起始行(6)算第 2 行 = 第 7 行
            "missing.c:3",  # 不存在的文件 -> 解析警告，控制台提示（不带配置名前缀）
            "ghost",        # 不存在的函数 -> 适配器标记 unverified，控制台点名提示
        ]
        config_path.write_text(json.dumps(config, indent=2))

        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=src_dir / "fw.c",
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "CALL STACK",
                "launch 断点测试：attach 后未显示调用栈",
                timeout=10.0,
            )
            wait_screen(
                tui,
                "Paused (e",
                "launch 断点测试：初始停机未显示 Paused (entry)",
            )

            # 函数断点 "inc" 通过 setFunctionBreakpoints 在函数入口
            # 0x08000000 下发；其它四项解析为源码行断点。
            server.wait_for("Z1,8000000,2", timeout=5.0)
            server.wait_for(f"Z1,{LINE3_ADDR:x},2", timeout=5.0)

            # 折叠上方区段让 BREAKPOINTS 列表进入屏幕，核对四个配置行：
            # fw.c:inc -> 2、inc:2 -> 3、fw.c:4 -> 4、start():2 -> 7。
            click_needle(tui, "CALL STACK")
            wait_screen(tui, "▸ CALL STACK", "launch 断点测试：CALL STACK 未折叠")
            click_needle(tui, "Registers")
            wait_screen(tui, "▸ Registers", "launch 断点测试：Registers 未折叠")
            click_needle(tui, "Locals")
            wait_screen(tui, "▸ Locals", "launch 断点测试：Locals 未折叠")
            wait_screen(
                tui,
                "BREAKPOINTS",
                "launch 断点测试：未显示 BREAKPOINTS 区段",
                timeout=5.0,
            )
            for label in ("fw.c:2", "fw.c:3", "fw.c:4", "fw.c:7"):
                wait_screen(
                    tui,
                    label,
                    f"launch 断点测试：BREAKPOINTS 未显示 {label}",
                    timeout=5.0,
                )
            # 函数断点同样列入 BREAKPOINTS（含适配器未验证的 ghost）。
            for label in ("inc", "ghost"):
                wait_screen(
                    tui,
                    f"● {label}",
                    f"launch 断点测试：BREAKPOINTS 未显示函数断点 {label}",
                    timeout=5.0,
                )

            # 适配器无法绑定的函数断点（ghost）在 Debug Console 点名提示，
            # 而不是静默失败。
            open_output_channel(tui, "Debug Console")
            maximize_bottom_panel(tui)
            wait_screen(
                tui,
                "Function breakpoint ghost could not be bound",
                "launch 断点测试：未提示无法绑定的函数断点 ghost",
                timeout=5.0,
            )
            wait_screen(
                tui,
                "missing.c: file not found",
                "launch 断点测试：未提示缺失文件的配置断点",
                timeout=5.0,
            )
            screen = tui.screen_text()
            assert 'config "' not in screen, (
                f"launch 断点测试：断点提示不应再带冗长的 config 配置名前缀:\n{screen}"
            )
            hide_bottom_panel(tui)

            # 继续运行：Mock Server 命中第 3 行配置断点（由 inc:2 得到）。
            start = len(server.snapshot())
            tui.send(F5, settle=0.3)
            wait_screen(tui, "Paused (b", "launch 断点测试：继续后未命中配置断点")
            server.wait_for("c", start=start, timeout=4.0)
            click_needle(tui, "CALL STACK")
            wait_screen(tui, "▾ CALL STACK", "launch 断点测试：命中后 CALL STACK 未展开")
            screen = tui.screen_text()
            assert "inc" in screen and "fw.c:3" in screen, (
                f"launch 断点测试：命中后栈帧未定位到 inc/fw.c:3:\n{screen}"
            )

            # 运行中通过命令面板添加函数断点：适配器会把
            # setFunctionBreakpoints 排队并返回 "binding on next halt"，
            # 这是延迟绑定，不应在 Debug Console 被误报为无法绑定；下次
            # 停机（F6）时适配器 flush 并真正下发 start 入口的 Z1 断点。
            server.continue_mode = "wait_pause"
            start = len(server.snapshot())
            tui.send(F5, settle=0.25)
            tui.send(CTRL_SHIFT_P, settle=0.25)
            wait_screen(
                tui,
                "Command Palette",
                "运行中添加函数断点：Ctrl+Shift+P 未打开命令面板",
            )
            send_text(tui, "Add Function Breakpoint", per_char=0.008)
            wait_screen(
                tui,
                "Debug: Add Function Breakpoint",
                "运行中添加函数断点：命令面板未显示目标命令",
            )
            tui.send(ENTER, settle=0.25)
            wait_screen(
                tui,
                "Break on entry to function",
                "运行中添加函数断点：未打开函数名输入框",
            )
            send_text(tui, "start", per_char=0.02)
            tui.send(ENTER, settle=0.3)
            wait_screen(
                tui,
                "Function breakpoint: start",
                "运行中添加函数断点：提交后未显示状态",
            )
            # 再添加一个不存在的函数：运行中先排队，停机绑定失败时适配器
            # 必须在停机后点名提示，不能静默丢弃。
            tui.send(CTRL_SHIFT_P, settle=0.25)
            wait_screen(
                tui,
                "Command Palette",
                "运行中添加函数断点：第二次未打开命令面板",
            )
            send_text(tui, "Add Function Breakpoint", per_char=0.008)
            wait_screen(
                tui,
                "Debug: Add Function Breakpoint",
                "运行中添加函数断点：命令面板未显示目标命令（第二次）",
            )
            tui.send(ENTER, settle=0.25)
            wait_screen(
                tui,
                "Break on entry to function",
                "运行中添加函数断点：未打开函数名输入框（第二次）",
            )
            send_text(tui, "nosuch", per_char=0.02)
            tui.send(ENTER, settle=0.3)
            wait_screen(
                tui,
                "Function breakpoint: nosuch",
                "运行中添加函数断点：提交 nosuch 后未显示状态",
            )
            open_output_channel(tui, "Debug Console")
            maximize_bottom_panel(tui)
            wait_screen(
                tui,
                "Function breakpoint ghost could not be bound",
                "运行中添加函数断点：Debug Console 未显示启动时的 ghost 提示",
            )
            tui.pump(0.4)
            screen = tui.screen_text()
            assert "Function breakpoint start could not be bound" not in screen, (
                f"运行中延迟绑定被误报为无法绑定:\n{screen}"
            )
            assert "Function breakpoint nosuch could not be bound" not in screen, (
                f"运行中排队的不存在函数断点被提前报错:\n{screen}"
            )
            hide_bottom_panel(tui)
            tui.send(F6, settle=0.3)
            server.wait_for("<pause>", start=start, timeout=5.0)
            wait_screen(tui, "Paused (p", "运行中添加函数断点：F6 未暂停目标")
            new_items = server.snapshot()[start:]
            pause_at = new_items.index("<pause>")
            assert "Z1,8000018,2" in new_items[pause_at:], (
                f"运行中排队的函数断点未在下次停机绑定 start: {new_items}"
            )
            # 停机 flush 后，不存在的函数断点必须在控制台点名失败原因，
            # 而有效的 start 不应出现 could not be bound。
            open_output_channel(tui, "Debug Console")
            maximize_bottom_panel(tui)
            wait_screen(
                tui,
                "Function breakpoint nosuch could not be bound: function missing or ambiguous",
                "运行中添加不存在函数：停机绑定失败未在控制台提示",
                timeout=5.0,
            )
            screen = tui.screen_text()
            assert "Function breakpoint start could not be bound" not in screen, (
                f"有效函数断点在停机绑定后仍被误报:\n{screen}"
            )
            hide_bottom_panel(tui)
            if "▾ CALL STACK" in tui.screen_text():
                click_needle(tui, "CALL STACK")
            wait_screen(
                tui,
                "● start",
                "运行中添加函数断点：BREAKPOINTS 未显示 start",
                timeout=5.0,
            )
            wait_screen(
                tui,
                "● nosuch",
                "运行中添加函数断点：BREAKPOINTS 未显示 nosuch",
                timeout=5.0,
            )

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "launch 断点测试：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"launch 断点测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS Cortex-M3 PTY launch.json breakpoints："
        "函数名 / 文件:行 / 文件:函数 / 函数:相对行 / 函数():相对行 / "
        "函数断点列表显示与未绑定提示 / 运行中延迟绑定不误报 / 停机后失败提示"
    )


def run_watch_edit_and_array_decl() -> None:
    """真实 PTY：数组声明右键 Add to Watch 只取变量名；WATCH 行右键
    Edit Expression 预填原表达式，取消不变、提交后原地替换并求值。"""
    import json

    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-watch-edit-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        arrays = ws / "arrays.c"
        # 把 fw.elf 的行表文件映射到 arrays.c：暂停位置会打开它，首行即数组声明。
        arrays.write_text(
            "struct lane_port g_ports[2] = {0};\n"
            "__attribute__((noinline)) unsigned inc(unsigned x) {\n"
            "    counter = x + 1;\n"
            "}\n"
        )
        config_path = ws / ".croft" / "launch.json"
        config = json.loads(config_path.read_text())
        config["configurations"][0]["sourceFileMap"] = {"/fixture/fw.c": str(arrays)}
        config_path.write_text(json.dumps(config, indent=2))
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=arrays,
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("arrays.c", timeout=6.0)
            select_m3_config(tui)
            wait_screen(
                tui,
                "Globals / Statics",
                "WATCH 编辑测试：未显示 Globals / Statics",
                timeout=10.0,
            )
            wait_screen(
                tui,
                "g_ports[2]",
                "WATCH 编辑测试：暂停后未显示 arrays.c 的数组声明",
                timeout=5.0,
            )

            def array_decl_pos(needle: str) -> tuple[int, int]:
                screen = tui.screen_text()
                for idx, line in enumerate(screen.splitlines(), start=1):
                    pos = line.find("g_ports[2]")
                    if pos >= 0:
                        return line.find(needle, pos) + 1, idx
                raise AssertionError(
                    f"WATCH 编辑测试：屏幕找不到数组声明 g_ports[2]:\n{screen}"
                )

            # 1) 数组声明行右键 g_ports 或 [2]：只加入 g_ports。
            for needle in ("g_ports", "[2]"):
                col, row = array_decl_pos(needle)
                tui.send(
                    f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m",
                    settle=0.3,
                )
                wait_screen(
                    tui,
                    "Add to Watch",
                    "WATCH 编辑测试：编辑器右键菜单缺少 Add to Watch",
                    timeout=5.0,
                )
                click_needle(tui, "Add to Watch")
                if needle == "g_ports":
                    wait_screen(
                        tui,
                        "Watching g_ports",
                        "WATCH 编辑测试：数组声明未加入 g_ports",
                    )
                    wait_watch_row(
                        tui,
                        "g_ports = ",
                        "WATCH 编辑测试：WATCH 区段未显示 g_ports",
                    )
                    section = watch_section(tui)
                    assert "g_ports[2] = " not in section, (
                        f"WATCH 编辑测试：数组声明不应带 [2]:\n{tui.screen_text()}"
                    )
                else:
                    wait_screen(
                        tui,
                        "Already watching g_ports",
                        "WATCH 编辑测试：在 [2] 上右键应得到同一个 g_ports",
                    )

            # 2) 添加 counter 后，在其 WATCH 行右键 Edit Expression。
            open_add_watch_prompt(tui)
            send_text(tui, "counter")
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Watching counter", "WATCH 编辑测试：未添加 counter")
            wait_watch_row(
                tui, "counter = 0x00000007", "WATCH 编辑测试：counter 求值失败"
            )

            def watch_row_pos() -> tuple[int, int]:
                screen = tui.screen_text()
                for idx, line in enumerate(screen.splitlines(), start=1):
                    pos = line.find("counter = 0x")
                    if pos >= 0:
                        return line.find("counter", pos) + 1, idx
                raise AssertionError(
                    f"WATCH 编辑测试：屏幕找不到 counter WATCH 行:\n{screen}"
                )

            col, row = watch_row_pos()
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(
                tui, "Edit Expression", "WATCH 编辑测试：WATCH 行菜单缺少 Edit Expression"
            )
            click_needle(tui, "Edit Expression")
            wait_screen(
                tui,
                "Edit Watch Expression",
                "WATCH 编辑测试：未打开 Edit Watch Expression 弹窗",
            )
            screen = tui.screen_text()
            assert "counter" in screen, f"WATCH 编辑测试：输入框未预填 counter:\n{screen}"
            # Esc 取消：第一次收起补全候选（预填表达式有候选），第二次关闭
            # 编辑弹窗；原表达式和值保留。
            tui.send(ESC, settle=0.25)
            tui.send(ESC, settle=0.3)
            wait_screen(
                tui,
                "Edit Watch Expression",
                "WATCH 编辑测试：Esc 未关闭编辑弹窗",
                absent=True,
            )
            wait_watch_row(
                tui, "counter = 0x00000007", "WATCH 编辑测试：Esc 不应修改表达式"
            )

            # 再次打开并改为 x（预填值全选，直接输入 x 替换），提交后原地更新。
            col, row = watch_row_pos()
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.3)
            wait_screen(tui, "Edit Expression", "WATCH 编辑测试：第二次菜单缺少 Edit Expression")
            click_needle(tui, "Edit Expression")
            wait_screen(
                tui,
                "Edit Watch Expression",
                "WATCH 编辑测试：第二次未打开编辑弹窗",
            )
            send_text(tui, "x")
            tui.send(ENTER, settle=0.3)
            wait_screen(tui, "Watching x", "WATCH 编辑测试：修改表达式后未提交 x")
            wait_watch_row(tui, "x = 0x0000000b", "WATCH 编辑测试：修改后未重新求值 x")
            section = watch_section(tui)
            assert "counter = 0x" not in section, (
                f"WATCH 编辑测试：旧表达式 counter 未被替换:\n{tui.screen_text()}"
            )

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(
                tui, "Debug session stopped", "WATCH 编辑测试：Shift+F5 未停止调试"
            )
            server.wait_for("D", timeout=5.0)
            rc = quit_tui(tui)
            assert rc == 0, f"WATCH 编辑测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS Cortex-M3 PTY WATCH：数组声明只加变量名；Edit Expression 预填/取消/原地修改"
    )


def run_button_target() -> None:
    """真实 PTY：Run and Debug 空状态主按钮默认指向工作区 .croft/launch.json
    的第一个配置，点击直接启动它；显式切回 active file 后恢复活动文件按钮；
    带 +x 的 C 源码按 Debug 而不是 Run 处理。"""
    server = MockRspServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-pty-target-") as tmp_str:
        ws = make_workspace(Path(tmp_str), server.endpoint)
        # N20 仓库里的 .c 文件带 +x 权限位：不能被当成可直接执行的脚本/二进制。
        os.chmod(ws / "fw.c", 0o755)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            tui.send(CTRL_SHIFT_D, settle=0.25)
            wait_screen(tui, "RUN AND DEBUG", "主按钮测试：未打开 Run and Debug 侧栏")
            # 未做任何选择：.croft/launch.json 的第一个配置自动成为主按钮目标。
            wait_screen(
                tui,
                "Debug Cortex-M3 Firmware",
                "主按钮测试：主按钮应默认显示 .croft/launch.json 的第一个配置",
            )
            wait_screen(
                tui,
                "Cortex-M3 Firmware ▾",
                "主按钮测试：配置行应默认显示选中的配置",
            )
            # 空状态直接列出配置条目（选中项带 ▸ 标记），无需先点开选择器。
            wait_screen(
                tui,
                "▸ Cortex-M3 Firmware —",
                "主按钮测试：空状态应直接列出选中的配置条目",
            )
            wait_screen(
                tui,
                "Debug fw.c",
                "主按钮测试：默认选中配置后不应显示活动文件按钮",
                absent=True,
            )
            wait_screen(tui, "Run fw.c", "主按钮测试：C 源码不应显示 Run fw.c", absent=True)

            # 直接点击内嵌列表条目：选中并启动默认配置（无需配置选择器）。
            before = len(server.snapshot())
            click_needle(tui, "▸ Cortex-M3 Firmware")
            wait_screen(tui, "CALL STACK", "主按钮测试：点击内嵌条目未启动配置", timeout=10.0)
            wait_screen(tui, "Attached: Cortex-M3 Firmware", "主按钮测试：未显示已附加")
            assert len(server.snapshot()) > before, "主按钮测试：内嵌条目未产生协议事务"

            # 停止调试回到空状态：主按钮和配置行仍指向默认配置。
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "主按钮测试：Shift+F5 未停止调试")
            server.wait_for("D", timeout=5.0)
            wait_screen(tui, "RUN AND DEBUG", "主按钮测试：停止后未回到空状态")
            wait_screen(tui, "Debug Cortex-M3 Firmware", "主按钮测试：停止后主按钮未显示配置")
            wait_screen(tui, "Cortex-M3 Firmware ▾", "主按钮测试：停止后配置行未显示配置")
            wait_screen(
                tui,
                "▸ Cortex-M3 Firmware —",
                "主按钮测试：停止后内嵌列表应保留选中标记",
            )
            wait_screen(tui, "Debug fw.c", "主按钮测试：选中配置后活动文件按钮不应显示", absent=True)

            # 再次点击主按钮：直接重新启动该配置（真实第二次 attach）。
            before = len(server.snapshot())
            click_needle(tui, "Debug Cortex-M3 Firmware")
            wait_screen(tui, "CALL STACK", "主按钮测试：再次点击主按钮未启动配置", timeout=10.0)
            wait_screen(tui, "Attached: Cortex-M3 Firmware", "主按钮测试：主按钮未启动选中的配置")
            assert len(server.snapshot()) > before, "主按钮测试：第二次 attach 未产生新协议事务"

            # 停止后从配置选择器显式切回 “Debug active file — no configuration”：
            # 主按钮回到带 +x 的 C 活动文件的 Debug 形态（不是 Run）。
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(tui, "Debug session stopped", "主按钮测试：第二次停止未成功")
            wait_screen(tui, "Debug Cortex-M3 Firmware", "主按钮测试：第二次停止后未显示配置主按钮")
            click_needle(tui, "Cortex-M3 Firmware ▾")
            wait_screen(tui, "Debug Configuration", "主按钮测试：点击配置行未打开选择器")
            wait_screen(tui, "Debug active file", "主按钮测试：选择器缺少 Debug active file")
            tui.send(ENTER, settle=0.25)
            wait_screen(tui, "RUN AND DEBUG", "主按钮测试：选 active file 后未回到空状态")
            wait_screen(tui, "Debug fw.c", "主按钮测试：选 active file 后主按钮未回到 Debug fw.c")
            wait_screen(tui, "Run fw.c", "主按钮测试：选 active file 后 C 源码仍不应显示 Run", absent=True)
            wait_screen(tui, "1 debug entry", "主按钮测试：选 active file 后配置行未回到计数")
            wait_screen(
                tui,
                "Cortex-M3 Firmware —",
                "主按钮测试：选 active file 后内嵌列表仍应列出条目",
            )
            wait_screen(
                tui,
                "▸ Cortex-M3 Firmware",
                "主按钮测试：选 active file 后内嵌列表不应保留选中标记",
                absent=True,
            )
            wait_screen(
                tui,
                "Debug Cortex-M3 Firmware",
                "主按钮测试：显式选 active file 后不应再显示配置按钮",
                absent=True,
            )

            rc = quit_tui(tui)
            assert rc == 0, f"主按钮测试：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print("PASS Cortex-M3 PTY Run and Debug 主按钮：默认配置自动选中、点击启动、active file 回退")


def _source_line(path: Path, needle: str) -> int:
    """返回源文件中包含 `needle` 的第一行行号（1-based）。"""
    for idx, line in enumerate(path.read_text().splitlines(), start=1):
        if needle in line:
            return idx
    raise AssertionError(f"{path} 中找不到源码行 {needle!r}")


def _elf_symbol_address(path: Path, name: str) -> int:
    """读取 ELF32 小端 `.symtab` 中符号 `name` 的原始 st_value。"""
    data = path.read_bytes()
    shoff = struct.unpack_from("<I", data, 32)[0]
    shentsize = struct.unpack_from("<H", data, 46)[0]
    shnum = struct.unpack_from("<H", data, 48)[0]
    sections = []
    for i in range(shnum):
        off = shoff + i * shentsize
        fields = struct.unpack_from("<IIIIIIIIII", data, off)
        sections.append(fields)
    for _name, sh_type, _flags, _addr, sh_offset, sh_size, sh_link, _info, _align, sh_entsize in sections:
        if sh_type != 2:  # SHT_SYMTAB
            continue
        str_offset = sections[sh_link][4]
        entsize = sh_entsize or 16
        for off in range(sh_offset, sh_offset + sh_size, entsize):
            st_name, st_value, _size, _info, _other, _shndx = struct.unpack_from(
                "<IIIBBH", data, off
            )
            if st_name == 0:
                continue
            end = data.find(b"\0", str_offset + st_name)
            if data[str_offset + st_name : end].decode() == name:
                return st_value
    raise AssertionError(f"{path} 中找不到符号 {name}")


def _elf_load_segments(path: Path) -> list[tuple[int, bytes]]:
    data = path.read_bytes()
    phoff = struct.unpack_from("<I", data, 28)[0]
    phentsize = struct.unpack_from("<H", data, 42)[0]
    phnum = struct.unpack_from("<H", data, 44)[0]
    out = []
    for i in range(phnum):
        off = phoff + i * phentsize
        p_type, p_offset, p_vaddr, _paddr, p_filesz, _memsz, _flags, _align = (
            struct.unpack_from("<IIIIIIII", data, off)
        )
        if p_type == 1:
            out.append((p_vaddr, data[p_offset : p_offset + p_filesz]))
    return out


def run_load_defaults() -> None:
    """默认值、下划线/单位、stopAtEntry 与写权限拒绝的真实 PTY 回归。"""
    import json

    def run_case(
        label: str,
        mutate,
        *,
        env_override: dict[str, str | None] | None = None,
        expect_load: bool = True,
        expect_continue: bool = False,
        expect_error: str | None = None,
    ) -> None:
        server = MockRspServer()
        if expect_continue:
            server.continue_mode = "immediate"
        with tempfile.TemporaryDirectory(prefix="croft-m3-pty-load-") as tmp_str:
            ws = make_workspace(Path(tmp_str), server.endpoint)
            cfg_path = ws / ".croft/launch.json"
            cfg = json.loads(cfg_path.read_text())
            mutate(cfg["configurations"][0])
            cfg_path.write_text(json.dumps(cfg, indent=2))
            overrides = {
                "LANG": "C.UTF-8",
                "LC_ALL": "C.UTF-8",
                "LC_MESSAGES": "C.UTF-8",
                "CROFT_M3_ALLOW_WRITES": None,
                **(env_override or {}),
            }
            tui = vt.RealCroftPty(
                vt.find_croft_bin(),
                ws,
                open_file=ws / "fw.c",
                zen=False,
                cols=150,
                rows=44,
                env_overrides=overrides,
            )
            try:
                tui.wait_ready("NORMAL", timeout=10.0)
                tui.wait_contains("fw.c", timeout=6.0)
                select_m3_config(tui)
                if expect_error is not None:
                    wait_screen(tui, expect_error, f"{label}: 未显示预期错误", timeout=15.0)
                    assert server.snapshot() == [], (
                        f"{label}: 拒绝加载时不应连接 Server: {server.snapshot()[:5]}"
                    )
                else:
                    wait_screen(tui, "CALL STACK", f"{label}: attach 后未显示调用栈", timeout=15.0)
                    wait_screen(tui, "Attached: Cortex-M3 Firmware", f"{label}: 未显示 Attached")
                    wait_screen(tui, "Paused (", f"{label}: 未显示停机状态")
                    assert_debug_console_logs(
                        tui, endpoint=server.endpoint, load=expect_load
                    )
                    assert_debug_console_logs(
                        tui,
                        endpoint=server.endpoint,
                        load=expect_load,
                        adapter_channel=True,
                    )
                    items = server.snapshot()
                    if expect_load:
                        assert any(q.startswith("M") for q in items), (
                            f"{label}: 默认 loadOnAttach 未写内存: {items[:20]}"
                        )
                        expected: dict[int, int] = {}
                        for addr, data in _elf_load_segments(FW_ELF):
                            for i, b in enumerate(data):
                                expected[addr + i] = b
                        assert expected, "fw.elf 没有可加载段"
                        for addr, b in expected.items():
                            assert server.mem.get(addr) == b, (
                                f"{label}: ELF 写入不匹配 at {addr:#x}"
                            )
                        assert "Pf=18000008" in items, (
                            f"{label}: 未把 PC 设为 ELF 入口: {items[-10:]}"
                        )
                    if expect_continue:
                        assert "c" in items, (
                            f"{label}: stopAtEntry=false 未发送继续运行: {items[-10:]}"
                        )
                    else:
                        assert not any(q in ("c", "s") for q in items), (
                            f"{label}: stopAtEntry=true 不应执行指令: {items[-10:]}"
                        )
                    tui.send(SHIFT_F5, settle=0.4)
                    wait_screen(tui, "Debug session stopped", f"{label}: Shift+F5 未停止调试")
                    server.wait_for("D", timeout=5.0)
                rc = quit_tui(tui)
                assert rc == 0, f"{label}: croft 退出码应为 0，实际 {rc}"
            finally:
                tui.close()
                server.close()
        print(f"PASS Cortex-M3 PTY 加载配置：{label}")

    def defaults(c0: dict) -> None:
        for key in ("memoryRegions", "loadOnAttach", "allowMemoryWrite", "stopAtEntry"):
            c0.pop(key, None)

    def explicit_regions(c0: dict) -> None:
        for key in ("loadOnAttach", "allowMemoryWrite", "stopAtEntry"):
            c0.pop(key, None)
        c0["memoryRegions"] = [
            {
                "name": "vectors",
                "kind": "ram",
                "start": "0x0001_0000",
                "length": "8KB",
                "executable": True,
            },
            {
                "name": "code",
                "kind": "ram",
                "start": "0x0800_0000",
                "length": "128KB",
                "executable": True,
            },
            {
                "name": "bss",
                "kind": "ram",
                "start": "0x0802_0048",
                "length": "4B",
                "executable": False,
            },
        ]

    def auto_continue(c0: dict) -> None:
        for key in ("memoryRegions", "loadOnAttach", "allowMemoryWrite"):
            c0.pop(key, None)
        c0["stopAtEntry"] = False

    def deny_memory_write(c0: dict) -> None:
        defaults(c0)
        c0["allowMemoryWrite"] = False

    def explicit_write_env_off(c0: dict) -> None:
        defaults(c0)
        c0["loadOnAttach"] = False
        c0["allowMemoryWrite"] = True

    run_case("缺省全部字段按默认范围加载并停在入口", defaults)
    run_case("显式 memoryRegions 下划线与单位", explicit_regions)
    run_case("stopAtEntry=false 加载后自动继续", auto_continue, expect_continue=True)
    run_case(
        "allowMemoryWrite=false 与默认加载冲突",
        deny_memory_write,
        expect_error="loadOnAttach requires allowMemoryWrite",
    )
    run_case(
        "CROFT_M3_ALLOW_WRITES=0 禁用加载",
        defaults,
        env_override={"CROFT_M3_ALLOW_WRITES": "0"},
        expect_error="CROFT_M3_ALLOW_WRITES=0",
    )
    run_case(
        "显式 allowMemoryWrite=true 在 CROFT_M3_ALLOW_WRITES=0 时拒绝",
        explicit_write_env_off,
        env_override={"CROFT_M3_ALLOW_WRITES": "0"},
        expect_error="allowMemoryWrite requires target writes",
    )


if __name__ == "__main__":
    run_main()
    run_target_env()
    run_fault()
    run_config_refusal()
    run_directive_refusal()
    run_collapse()
    run_watch_menu()
    run_watch_completion()
    run_watch_member_completion()
    run_editor_context_menu()
    run_assembly_view()
    run_assembly_cross_source_jump()
    run_assembly_stop_follows_source_change()
    run_editor_watch_member_path()
    run_launch_breakpoints()
    run_watch_edit_and_array_decl()
    run_button_target()
    run_load_defaults()
    no_feature_bin = os.environ.get("CROFT_NO_FEATURE_BIN")
    if no_feature_bin:
        run_no_feature(no_feature_bin)
    print("CORTEX_M3_DEBUG_PTY_OK")
