#!/usr/bin/env python3
"""真实 PTY 回归：N20 固件 DWARF 中 `g_ports` 的 Add Watch 补全与求值。

N20 的 `g_ports` 定义 DIE 没有 `DW_AT_name`/`DW_AT_type`，通过
`DW_AT_specification` 回指声明 DIE；Croft 的 Cortex-M3 DWARF 索引需要
在所有 CU 扫描完后回填名字与类型。本脚本启动最新构建的 `croft`，在真实
伪终端里只读使用 N20 固件 ELF/源码，验证：

1. `Globals / Statics` 正常加载；
2. 打开 Add Watch Expression 输入 `g_` 出现 `g_ports` 候选，Tab + Enter
   提交后状态栏显示 `Watching g_ports`，WATCH 区段显示 `g_ports = ...`；
3. 输入 `g_ports[0].` 按需加载结构体数组成员，出现 `g_ports[0].valid`
   候选；
4. 通过 `Shift+F5` 停止调试并正常退出。

不会修改 N20 固件树：N20 文件只被读取/复制到临时工作区。默认读取
`/root/proj/n20/n20-fw-rt`，可用环境变量 `N20_ROOT` 覆盖：

    cargo build --locked --bin croft
    python3 docs/cortex_m3_n20_gports_pty_test.py
    N20_ROOT=/path/to/n20-fw-rt python3 docs/cortex_m3_n20_gports_pty_test.py
"""
from __future__ import annotations

import json
import os
import socket
import struct
import sys
import tempfile
import threading
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cortex_m3_debug_pty_test as t  # noqa: E402
import vim_pty_test as vt  # noqa: E402

N20_ROOT = Path(os.environ.get("N20_ROOT", "/root/proj/n20/n20-fw-rt"))
N20_ELF = N20_ROOT / "bsp/mucse/n20/rt-thread.elf"

TARGET_XML = """<?xml version="1.0"?>
<!DOCTYPE target SYSTEM "gdb-target.dtd">
<target version="1.0">
<feature name="org.gnu.gdb.arm.core">
<reg name="r0" bitsize="32" regnum="0"/>
<reg name="r1" bitsize="32" regnum="1"/>
<reg name="r2" bitsize="32" regnum="2"/>
<reg name="r3" bitsize="32" regnum="3"/>
<reg name="r4" bitsize="32" regnum="4"/>
<reg name="r5" bitsize="32" regnum="5"/>
<reg name="r6" bitsize="32" regnum="6"/>
<reg name="r7" bitsize="32" regnum="7"/>
<reg name="r8" bitsize="32" regnum="8"/>
<reg name="r9" bitsize="32" regnum="9"/>
<reg name="r10" bitsize="32" regnum="10"/>
<reg name="r11" bitsize="32" regnum="11"/>
<reg name="r12" bitsize="32" regnum="12"/>
<reg name="sp" bitsize="32" regnum="13"/>
<reg name="lr" bitsize="32" regnum="14"/>
<reg name="pc" bitsize="32" regnum="15"/>
<reg name="xpsr" bitsize="32" regnum="16"/>
</feature>
<feature name="org.gnu.gdb.arm.m-system">
<reg name="msp" bitsize="32" regnum="17"/>
<reg name="psp" bitsize="32" regnum="18"/>
</feature>
</target>
"""


def elf_load_segments(path: Path):
    data = path.read_bytes()
    phoff = struct.unpack_from("<I", data, 28)[0]
    phentsize = struct.unpack_from("<H", data, 42)[0]
    phnum = struct.unpack_from("<H", data, 44)[0]
    out = []
    for i in range(phnum):
        off = phoff + i * phentsize
        p_type, p_offset, p_vaddr, _paddr, p_filesz, p_memsz, _flags, _align = (
            struct.unpack_from("<IIIIIIII", data, off)
        )
        if p_type == 1 and p_memsz:
            out.append((p_vaddr, data[p_offset : p_offset + p_filesz], p_memsz))
    return out


class MockN20Server:
    def __init__(self) -> None:
        self.segments = elf_load_segments(N20_ELF)
        self.pc = 0x20026940  # main
        self.lr = 0
        self.sp = 0x20070000
        self.r0 = 0x2005aff8  # &g_ports
        self.port = socket.socket()
        self.port.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.port.bind(("127.0.0.1", 0))
        self.port.listen(1)
        self.thread = threading.Thread(target=self._serve, daemon=True)
        self.thread.start()
        self.transcript = []

    @property
    def endpoint(self) -> str:
        host, port = self.port.getsockname()
        return f"{host}:{port}"

    def read_mem(self, addr: int, length: int) -> bytes | None:
        special = {}
        for base, value in {
            0xE000ED00: 0x412FC230,  # CPUID: Cortex-M3
            0xE000ED04: 0,
            0xE000ED28: 0x00008200,
            0xE000ED2C: 0x40000000,
            0xE000ED34: 0,
            0xE000ED38: 0x40080000,
        }.items():
            for i in range(4):
                special[base + i] = (value >> (8 * i)) & 0xFF
        out = bytearray()
        for i in range(length):
            a = addr + i
            if a in special:
                out.append(special[a])
                continue
            val = None
            for base, data, memsz in self.segments:
                if base <= a < base + memsz:
                    idx = a - base
                    val = data[idx] if idx < len(data) else 0
                    break
            out.append(val if val is not None else 0)
        return bytes(out)

    def _send(self, conn: socket.socket, payload: str) -> None:
        data = payload.encode()
        conn.sendall(b"$" + data + b"#" + f"{sum(data) % 256:02x}".encode())

    def _reply(self, q: str) -> str:
        if q.startswith("qSupported"):
            # 与 J-Link GDB Server 一致：通过 target.xml 声明的寄存器布局
            # 完成 Cortex-M3 校验，真实 launch.json 不需要 registerProfile。
            return "PacketSize=400;qXfer:features:read+;qXfer:memory-map:read+"
        if q.startswith("qXfer:features:read:target.xml:"):
            return "l" + TARGET_XML
        if q.startswith("qXfer:memory-map:read:"):
            return "l"
        if q == "?":
            return "S05"
        if q == "g":
            regs = [self.r0] + [0] * 12 + [
                self.sp,
                self.lr,
                self.pc,
                0x01000000,
                self.sp,
                0x20000FE0,
            ]
            return struct.pack("<19I", *regs).hex()
        if q.startswith("m"):
            try:
                addr_s, len_s = q[1:].split(",")
                addr, length = int(addr_s, 16), int(len_s, 16)
            except ValueError:
                return "E01"
            mem = self.read_mem(addr, length)
            return mem.hex() if mem is not None else "E01"
        if q.startswith(("Z", "z", "D", "M")):
            return "OK"
        if q.startswith("P"):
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
            return "OK"
        if q.startswith("qRcmd,"):
            self._send_rcmd = True
            return "OK"
        return ""

    def _serve(self) -> None:
        while True:
            try:
                conn, _ = self.port.accept()
            except OSError:
                return
            with conn:
                # 关闭 Nagle：RSP 的 ack 与响应分两次发送，延迟 ACK 会把
                # 每个包拖到 ~40ms，大固件加载测试会因此卡到几十秒。
                conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                f = conn.makefile("rb")
                while True:
                    b = f.read(1)
                    if not b:
                        break
                    if b == b"+":
                        continue
                    if b == b"\x03":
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
                    conn.sendall(b"+")
                    q = buf.decode("ascii", "replace")
                    self.transcript.append(q)
                    if q.startswith("qRcmd,"):
                        self._send(conn, "O4d33")
                    self._send(conn, self._reply(q))
                    if q == "D":
                        break

    def close(self) -> None:
        try:
            self.port.close()
        except OSError as _:
            pass


def make_ws(tmp: Path, endpoint: str) -> Path:
    ws = tmp / "n20"
    ws.mkdir(parents=True, exist_ok=True)
    (ws / ".croft").mkdir(exist_ok=True)
    for rel in [
        "bsp/mucse/libraries/HAL_Drivers/net/ethernet/mucse/drv_n20.c",
        "bsp/mucse/n20/applications/main.c",
    ]:
        dst = ws / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes((N20_ROOT / rel).read_bytes())
    config = {
        "version": "0.2.0",
        "configurations": [
            {
                "name": "Cortex-M3 Firmware",
                "type": "cortex-m3",
                "request": "attach",
                "program": str(N20_ELF),
                "target": endpoint,
                "stopAtEntry": True,
                "loadOnAttach": False,
                "registerProfile": "m3-lab-v1",
                "sourceFileMap": {str(N20_ROOT): str(ws)},
                "memoryRegions": [
                    {
                        "name": "SRAM0",
                        "start": "0x2000_0000",
                        "length": "508KB",
                        "kind": "ram",
                        "executable": True,
                    }
                ],
            }
        ],
    }
    (ws / ".croft" / "launch.json").write_text(json.dumps(config, indent=2))
    return ws


def main() -> None:
    required = [
        N20_ELF,
        N20_ROOT / "bsp/mucse/libraries/HAL_Drivers/net/ethernet/mucse/drv_n20.c",
        N20_ROOT / "bsp/mucse/n20/applications/main.c",
    ]
    missing = [str(path) for path in required if not path.is_file()]
    if missing:
        sys.exit(
            "缺少 N20 固件文件（设置 N20_ROOT 指向 n20-fw-rt 仓库）:\n  "
            + "\n  ".join(missing)
        )
    server = MockN20Server()
    with tempfile.TemporaryDirectory(prefix="croft-n20-gports-") as tmp_str:
        ws = make_ws(Path(tmp_str), server.endpoint)
        src = ws / "bsp/mucse/libraries/HAL_Drivers/net/ethernet/mucse/drv_n20.c"
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=src,
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("drv_n20.c", timeout=6.0)
            t.select_m3_config(tui)
            t.wait_screen(tui, "Globals / Statics", "未显示 Globals / Statics", timeout=20.0)
            # 1) Add Watch 输入 g_ 出现 g_ports 候选，Tab + Enter 提交。
            t.open_add_watch_prompt(tui)
            t.send_text(tui, "g_")
            t.wait_completion_entry(
                tui,
                "g_ports",
                "g_ 后未出现 g_ports 候选",
                timeout=10.0,
            )
            t.send_text(tui, "ports")
            t.wait_completion_entry(
                tui,
                "g_ports",
                "g_ports 未选中",
                selected=True,
                timeout=10.0,
            )
            tui.send(b"\t", settle=0.25)
            tui.send(t.ENTER, settle=0.3)
            t.wait_screen(tui, "Watching g_ports", "未提交 g_ports", timeout=10.0)
            t.wait_watch_row(tui, "g_ports = ", "WATCH 未显示 g_ports", timeout=10.0)
            # 2) 结构体数组元素成员补全：g_ports[0]. 产生 valid 成员候选。
            t.open_add_watch_prompt(tui)
            t.send_text(tui, "g_ports[0].")
            t.wait_completion_entry(
                tui,
                "g_ports[0].valid",
                "g_ports[0]. 后未出现成员候选",
                timeout=15.0,
            )
            tui.send(t.ESC, settle=0.25)
            tui.send(t.ESC, settle=0.25)
            # 退出
            tui.send(t.SHIFT_F5, settle=0.4)
            t.wait_screen(tui, "Debug session stopped", "Shift+F5 未停止调试", timeout=10.0)
            rc = t.quit_tui(tui)
            assert rc == 0, f"croft 退出码 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS N20 g_ports PTY：DW_AT_specification 回填后 Add Watch 补全、"
        "求值与 g_ports[0].valid 成员补全"
    )
    print("N20_GPORTS_OK")


if __name__ == "__main__":
    main()
