#!/usr/bin/env python3
"""真实 PTY 回归测试：ssi-flash-gdb-download 独立 CLI 与 Croft write-flash 集成。

覆盖项：
1. CLI 参数、单位写法（B/byte/K/KB/M/MB/0x）、省略默认值、错误拦截（exit=2）与禁写（exit=1）；
2. 非硬编码 SSI 基址：同时覆盖默认 N20 `0x30006000` 与 `--ssi-base=0x40010000`，断言驱动不访问旧基址；
3. 时钟初始化（参考 spiburn/src/main.c）：验证先写 OSC_TO_PLL 再设 PLL_RESET/PLL_BYPASS 并开启门控；
4. UART0 初始化与 Flash 读/擦除/写状态输出：验证 UART0 门控 bit 8、复位 bit 3、115200 分频
   (DLH=0, DLL=13, DLF=9)，并断言串口字节流包含 start/probe/read/erase/write/finish 完整起止状态；
5. 不对称 TX/RX FIFO 深度动态探测（16/32、32/16）与跨 3 扇区局部覆盖（2 + 4096 + 8）；
6. Croft 真实 PTY 从 `.croft/launch.json` 与 `.vscode/launch.json` 按 F5 启动 `write-flash`、错拼字段拒绝与完成验证。

用法：
    cargo build -p ssi-flash-gdb-download --bin ssi-flash-gdb-download && cargo build --bin croft
    python3 docs/ssi_flash_gdb_download_pty_test.py
"""
from __future__ import annotations

import json
import os
import pty
import select
import socket
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLI_BIN = ROOT / "target/debug/ssi-flash-gdb-download"
CROFT_BIN = ROOT / "target/debug/croft"

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402


class MockN20FlashRspServer:
    """模拟 N20 SYSCTL + UART0 + 参数化基址 DW_apb_ssi + SPI NOR Flash + eSRAM 的 RSP 服务。"""

    def __init__(
        self,
        *,
        ssi_base: int = 0x30006000,
        sfc_reg_base: int = 0x10041000,
        sfc_mem_base: int = 0x28000000,
        uart_base: int = 0x30002000,
        sysctl_base: int = 0x30007000,
        esram_base: int = 0x20000000,
        tx_depth: int = 16,
        rx_depth: int = 32,
        jedec_id: bytes = b"\xef\x40\x17",  # W25Q64 8 MiB
        flash_size: int = 8 * 1024 * 1024,
        sfc_jedec_id: int = 0xC86515,  # GD25WQ16E 2 MiB
        sfc_flash_size: int = 2 * 1024 * 1024,
        sfc_initial_sr1: int = 0x00,
        initial_osc_pll: int = 0x17,  # 初始在 PLL 模式，验证先切 OSC
        pll_50mhz: bool = True,       # 默认模拟 N20 实板支持 PLL1=500MHz -> APB=50MHz
        uart_cpr: int = 0x00013532,   # 默认模拟 N20 实板 UART0 CPR (SHADOW=1, 16B FIFO)
        support_binary_x: bool = True,
        support_quad_pins: bool = False,
        sfc_support_quad_pins: bool = False,
        forbid_sysctl: bool = False,
        sfdp_bytes: bytes | None = None,
        sfc_sfdp_bytes: bytes | None = None,
        valid_rx_delays: set[int] | None = None,
        support_ram_stub: bool = False,
    ) -> None:
        self.ssi_base = ssi_base
        self.sfc_reg_base = sfc_reg_base
        self.sfc_mem_base = sfc_mem_base
        self.uart_base = uart_base
        self.sysctl_base = sysctl_base
        self.esram_base = esram_base
        self.tx_depth = tx_depth
        self.rx_depth = rx_depth
        self.jedec_id = jedec_id
        self.flash = bytearray(b"\xff" * flash_size)
        self.sfc_jedec_id = sfc_jedec_id
        self.sfc_flash = bytearray(b"\xff" * sfc_flash_size)
        self.sfc_sr1 = sfc_initial_sr1
        self.sfc_wel = False
        self.pll_50mhz = pll_50mhz
        self.support_binary_x = support_binary_x
        self.support_quad_pins = support_quad_pins
        self.sfc_support_quad_pins = sfc_support_quad_pins
        self.forbid_sysctl = forbid_sysctl
        self.sfdp_bytes = sfdp_bytes
        self.sfc_sfdp_bytes = sfc_sfdp_bytes
        self.valid_rx_delays = valid_rx_delays
        self.support_ram_stub = support_ram_stub
        self.regs: dict[int, int] = {}
        self.ram_stub_ops: list[int] = []
        self.ram_stub_corrupt_crc_once = False
        self.sysctl_access_count = 0
        self.uart_access_count = 0
        self.binary_x_packets = 0
        self.uart_sthr_bursts = 0
        self.ssi_erase_cmds: list[tuple[int, int]] = []
        self.ssi_dual_3b_reads = 0
        self.ssi_quad_6b_reads = 0
        self.ssi_32bit_writes = 0
        self.ssi_quad_writes = 0
        self.ssi_dual_writes = 0
        self.ssi_sfdp_reads = 0
        self.sfc_sfdp_reads = 0
        self.sfc_regs: dict[int, int] = {
            0x00: 0,
            0x04: 0,
            0x08: 0,
            0x0C: 0,
            0x10: 0,
            0x14: 0,
            0x20: 0,
            0x24: 0,
            0x30: 0x0F,  # 初始模拟缓存开启，验证初始化会关闭它
        }
        self.sfc_reg_accesses: list[int] = []
        self.sfc_mem_writes: list[tuple[int, int]] = []
        self.sfc_erased_sectors: list[int] = []
        self.esram = bytearray(512 * 1024)

        # SYSCTL 寄存器（初始处于 PLL 状态，测试安全切 OSC 顺序）
        self.sysctl_regs: dict[int, int] = {
            0x04: 0x00000400,  # PLL0_SEL: bypass=0
            0x0C: 0x00000400,  # PLL1_SEL: bypass=0
            0x18: 0x00000000,  # APB_DIV
            0x24: 0x00000000,  # CLK_GATE0
            0x28: 0x00000000,  # CLK_GATE1
            0x2C: initial_osc_pll,  # OSC_TO_PLL
            0x30: 0x0000C000,  # PLL_RESET
            0x34: 0x0000FFFF,  # DEV_RESET1
            0xA0: 0x00000000 if pll_50mhz else 0x0000000F,  # PLL_SLIP
            0xA4: (1 << 3) if pll_50mhz else 0x00000000,    # PLL_SW_ACK
        }
        self.sysctl_writes: list[tuple[int, int]] = []

        # UART0 状态记录
        self.uart_dlab = False
        self.uart_regs: dict[int, int] = {
            0x00: 0,
            0x04: 0,
            0x08: 0,
            0x0C: 0,
            0x10: 0,
            0xC0: 0,
            0xF4: uart_cpr,
        }
        self.uart_dll = 0
        self.uart_dlh = 0
        self.uart_fcr_writes: list[int] = []
        self.uart_tx_log = bytearray()

        # SSI 状态
        self.ssi_regs: dict[int, int] = {
            0x00: 0x00070000,
            0x04: 0,
            0x08: 0,
            0x10: 0,
            0x14: 0,
            0x18: 0,
            0x1C: 0,
            0x2C: 0,
            0x4C: 0,
            0x50: 0,
            0x54: 0,
            0x5C: 0x3430312A,  # "401*"
            0xF0: 0,
            0xF4: 0x200,
        }
        self.ssi_tx_fifo: list[int] = []
        self.ssi_rx_fifo: list[int] = []
        self.ssi_access_addrs: list[int] = []
        self.wel = False
        self.ssi_sr1 = 0x00
        self.ssi_sr2 = 0x02  # 模拟 QE=1，校验写保护操作保留 QE 位
        self.sfc_sr2 = 0x02
        self.mmio_writes: list[tuple[int, int]] = []
        self.bad_packets: list[str] = []

        self.srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.srv.bind(("127.0.0.1", 0))
        self.port = self.srv.getsockname()[1]
        self.srv.listen(4)
        self.srv.settimeout(0.2)
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()

    @property
    def endpoint(self) -> str:
        return f"127.0.0.1:{self.port}"

    def close(self) -> None:
        self._stop.set()
        self._thread.join(timeout=2)
        self.srv.close()

    def _serve(self) -> None:
        while not self._stop.is_set():
            try:
                conn, _ = self.srv.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            with conn:
                conn.settimeout(0.5)
                self._handle_client(conn)

    def _handle_client(self, conn: socket.socket) -> None:
        ack = True
        buf = bytearray()
        while not self._stop.is_set():
            try:
                chunk = conn.recv(4096)
                if not chunk:
                    return
                buf.extend(chunk)
            except socket.timeout:
                continue
            except OSError:
                return
            while True:
                idx = buf.find(b"$")
                if idx < 0:
                    buf.clear()
                    break
                if idx > 0:
                    del buf[:idx]
                end = buf.find(b"#")
                if end < 0 or len(buf) < end + 3:
                    break
                raw_payload = bytes(buf[1:end])
                del buf[: end + 3]
                if ack:
                    conn.sendall(b"+")
                reply = self._dispatch_bytes(raw_payload)
                if raw_payload == b"QStartNoAckMode" and reply == "OK":
                    ack = False
                csum = sum(reply.encode("latin1")) & 0xFF
                conn.sendall(f"${reply}#{csum:02x}".encode("latin1"))

    def _dispatch_bytes(self, raw: bytes) -> str:
        if raw.startswith(b"X"):
            if not self.support_binary_x:
                return ""
            colon = raw.index(b":")
            head = raw[1:colon].decode("latin1")
            a_s, l_s = head.split(",", 1)
            addr, length = int(a_s, 16), int(l_s, 16)
            esc = raw[colon + 1 :]
            data = bytearray()
            i = 0
            while i < len(esc):
                if esc[i] == 0x7D:
                    data.append(esc[i + 1] ^ 0x20)
                    i += 2
                else:
                    data.append(esc[i])
                    i += 1
            assert len(data) == length, f"X len mismatch: {len(data)} != {length}"
            self.binary_x_packets += 1
            self._write_mem(addr, bytes(data))
            return "OK"
        return self._dispatch(raw.decode("latin1"))

    def _dispatch(self, q: str) -> str:
        if q.startswith("qSupported"):
            return "PacketSize=4000;QStartNoAckMode+"
        if q == "QStartNoAckMode":
            return "OK"
        if q == "?":
            return "S05"
        if q.startswith("P") and "=" in q:
            if not self.support_ram_stub:
                return "E01"
            idx_s, hex_v = q[1:].split("=", 1)
            self.regs[int(idx_s, 16)] = int.from_bytes(bytes.fromhex(hex_v), "little")
            return "OK"
        if q.startswith("p"):
            if not self.support_ram_stub:
                return "E01"
            idx = int(q[1:], 16)
            return self.regs.get(idx, 0).to_bytes(4, "little").hex()
        if q == "c":
            if not self.support_ram_stub:
                self.bad_packets.append(q)
                return "E01"
            self._exec_ram_stub()
            return "S05"
        if q.startswith(("G", "s", "vCont")):
            self.bad_packets.append(q)
            return "E01"
        if q.startswith("m"):
            a_s, l_s = q[1:].split(",", 1)
            addr, length = int(a_s, 16), int(l_s, 16)
            return self._read_mem(addr, length).hex()
        if q.startswith("M"):
            head, hexdata = q[1:].split(":", 1)
            a_s, l_s = head.split(",", 1)
            addr, length = int(a_s, 16), int(l_s, 16)
            data = bytes.fromhex(hexdata)
            assert len(data) == length
            self._write_mem(addr, data)
            return "OK"
        return ""

    def _read_mem(self, addr: int, length: int) -> bytes:
        if self.esram_base <= addr and addr + length <= self.esram_base + len(self.esram):
            off = addr - self.esram_base
            return bytes(self.esram[off : off + length])
        if self.sfc_mem_base <= addr and addr + length <= self.sfc_mem_base + len(self.sfc_flash):
            off = addr - self.sfc_mem_base
            data = bytes(self.sfc_flash[off : off + length])
            # 若 SFC 处于 4 线读 (SFC_MEMRD bit18) 但硬件未接 IO2/IO3 或 QE=0，返回错位数据
            if (self.sfc_regs.get(0x24, 0) & (1 << 18)) != 0 and (
                not self.sfc_support_quad_pins or (self.sfc_sr2 & 0x02) == 0
            ):
                return bytes((b ^ 0x55) for b in data)
            return data
        # 支持 DW_apb_ssi DR0..DR35 (0x60..0xEC) 多字批量读
        if (
            addr == self.ssi_base + 0x60
            and length % 4 == 0
            and 4 <= length <= 36 * 4
        ):
            out = bytearray()
            for _ in range(length // 4):
                out.extend(self._read32(self.ssi_base + 0x60).to_bytes(4, "little"))
            return bytes(out)
        assert length == 4 and addr % 4 == 0, f"non-word MMIO read: {addr:#x},{length}"
        return self._read32(addr).to_bytes(4, "little")

    def _write_mem(self, addr: int, data: bytes) -> None:
        if self.esram_base <= addr and addr + len(data) <= self.esram_base + len(self.esram):
            off = addr - self.esram_base
            self.esram[off : off + len(data)] = data
            return
        if self.sfc_mem_base <= addr and addr + len(data) <= self.sfc_mem_base + len(self.sfc_flash):
            off = addr - self.sfc_mem_base
            assert (self.sfc_sr1 & 0x7C) == 0, f"SFC write while write-protected: SR1={self.sfc_sr1:#x}"
            self.sfc_mem_writes.append((off, len(data)))
            for i, b in enumerate(data):
                # 模拟真实 NOR 只能将 1 编程为 0（未擦除则写入必然校验失败）
                self.sfc_flash[off + i] &= b
            return
        # 支持 DW_apb_ssi DR0..DR30 (0x60..0xDC) 多字批量写
        if (
            addr == self.ssi_base + 0x60
            and len(data) % 4 == 0
            and 4 <= len(data) <= 31 * 4
        ):
            for i in range(0, len(data), 4):
                val = int.from_bytes(data[i : i + 4], "little")
                self._write32(self.ssi_base + 0x60, val)
            return
        # 支持 DW_apb_uart Shadow THR (0x30..0x6C) 多字批量写
        if (
            addr == self.uart_base + 0x30
            and (self.uart_regs.get(0xF4, 0) & (1 << 10)) != 0
            and len(data) % 4 == 0
            and 4 <= len(data) <= 16 * 4
        ):
            self.uart_access_count += 1
            self.uart_sthr_bursts += 1
            for i in range(0, len(data), 4):
                val = int.from_bytes(data[i : i + 4], "little")
                self.uart_tx_log.append(val & 0xFF)
            return
        assert len(data) == 4 and addr % 4 == 0, f"non-word MMIO write: {addr:#x},{len(data)}"
        val = int.from_bytes(data, "little")
        self.mmio_writes.append((addr, val))
        self._write32(addr, val)

    def _read32(self, addr: int) -> int:
        if addr == 0xE000ED00:
            return 0x412FC230  # Cortex-M3 CPUID
        if self.sysctl_base <= addr < self.sysctl_base + 0x1000:
            if self.forbid_sysctl:
                raise AssertionError(f"--25mhz mode must not read SYSCTL at {addr:#010x}")
            self.sysctl_access_count += 1
            return self.sysctl_regs.get(addr - self.sysctl_base, 0)
        if self.uart_base <= addr < self.uart_base + 0x100:
            self.uart_access_count += 1
            off = addr - self.uart_base
            if off == 0x14:  # LSR: THRE | TEMT 始终就绪
                return (1 << 5) | (1 << 6)
            if off == 0x7C:  # USR: TFNF
                return 1 << 1
            return self.uart_regs.get(off, 0)
        if self.ssi_base <= addr < self.ssi_base + 0x100:
            off = addr - self.ssi_base
            self.ssi_access_addrs.append(addr)
            if off == 0x20:
                return len(self.ssi_tx_fifo)
            if off == 0x24:
                return len(self.ssi_rx_fifo)
            if off == 0x28:
                sr = 0
                if len(self.ssi_tx_fifo) < self.tx_depth:
                    sr |= 1 << 1
                if len(self.ssi_tx_fifo) == 0:
                    sr |= 1 << 2
                if len(self.ssi_rx_fifo) > 0:
                    sr |= 1 << 3
                if len(self.ssi_rx_fifo) >= self.rx_depth:
                    sr |= 1 << 4
                return sr
            if off == 0x34:
                return 0x01 if len(self.ssi_tx_fifo) == 0 else 0x00
            if off == 0x48:
                return 0
            if off == 0x60:
                return self.ssi_rx_fifo.pop(0) if self.ssi_rx_fifo else 0
            return self.ssi_regs.get(off, 0)
        if self.sfc_reg_base <= addr < self.sfc_reg_base + 0x100:
            off = addr - self.sfc_reg_base
            self.sfc_reg_accesses.append(addr)
            return self.sfc_regs.get(off, 0)
        raise AssertionError(f"unexpected read32 at {addr:#010x}")

    def _write32(self, addr: int, val: int) -> None:
        if self.sysctl_base <= addr < self.sysctl_base + 0x1000:
            if self.forbid_sysctl:
                raise AssertionError(f"--25mhz mode must not write SYSCTL at {addr:#010x}={val:#x}")
            self.sysctl_access_count += 1
            off = addr - self.sysctl_base
            self.sysctl_writes.append((off, val))
            mask = (val >> 16) & 0xFFFF
            cur = self.sysctl_regs.get(off, 0)
            self.sysctl_regs[off] = (cur & ~mask) | (val & mask)
            return
        if self.uart_base <= addr < self.uart_base + 0x100:
            self.uart_access_count += 1
            off = addr - self.uart_base
            if off == 0x0C:
                self.uart_regs[off] = val
                self.uart_dlab = bool(val & 0x80)
            elif off == 0x00:
                if self.uart_dlab:
                    self.uart_dll = val & 0xFF
                else:
                    self.uart_tx_log.append(val & 0xFF)
            elif off == 0x04:
                if self.uart_dlab:
                    self.uart_dlh = val & 0xFF
                else:
                    self.uart_regs[off] = val
            elif off == 0x08:
                self.uart_fcr_writes.append(val)
                self.uart_regs[off] = val
            else:
                self.uart_regs[off] = val
            return
        if self.ssi_base <= addr < self.ssi_base + 0x100:
            off = addr - self.ssi_base
            self.ssi_access_addrs.append(addr)
            if off == 0x18:
                # 硬件仅接受 0..tx_depth-1（用掩码或饱和模拟 FIFO 深度探测）
                self.ssi_regs[off] = val if val < self.tx_depth else (val % self.tx_depth)
            elif off == 0x1C:
                self.ssi_regs[off] = val if val < self.rx_depth else (val % self.rx_depth)
            elif off == 0x08:
                self.ssi_regs[off] = val
                if val == 0:
                    self.ssi_tx_fifo.clear()
                    self.ssi_rx_fifo.clear()
            elif off == 0x60:
                assert self.ssi_regs.get(0x08, 0) == 1, "write DR while SSIENR=0"
                self.ssi_tx_fifo.append(val & 0xFFFFFFFF)
            elif off == 0x10:
                self.ssi_regs[off] = val
                if val == 1 and self.ssi_regs.get(0x08, 0) == 1:
                    self._exec_spi_tx()
            else:
                self.ssi_regs[off] = val
            return
        if self.sfc_reg_base <= addr < self.sfc_reg_base + 0x100:
            off = addr - self.sfc_reg_base
            self.sfc_reg_accesses.append(addr)
            if off == 0x00 and val == 1:
                self._exec_sfc_cmd()
                self.sfc_regs[0x00] = 0
            else:
                self.sfc_regs[off] = val
            return
        raise AssertionError(f"unexpected write32 at {addr:#010x}={val:#x}")

    def _exec_sfc_cmd(self) -> None:
        cmd = (self.sfc_regs.get(0x08, 0) >> 24) & 0xFF
        if cmd == 0x9F:
            self.sfc_regs[0x04] = self.sfc_jedec_id & 0xFFFFFF
        elif cmd == 0x5A:
            self.sfc_sfdp_reads += 1
            addr = (self.sfc_regs.get(0x0C, 0) >> 8) & 0xFFFFFF
            rx_bits = (self.sfc_regs.get(0x14, 0) >> 8) & 0xFF
            n = max(1, min(4, rx_bits // 8))
            val = 0
            for i in range(n):
                b = (
                    self.sfc_sfdp_bytes[addr + i]
                    if self.sfc_sfdp_bytes is not None and addr + i < len(self.sfc_sfdp_bytes)
                    else 0xFF
                )
                val = (val << 8) | b
            self.sfc_regs[0x04] = val
        elif cmd == 0x05:
            sr1 = (self.sfc_sr1 & 0xFC) | (0x02 if self.sfc_wel else 0x00)
            self.sfc_regs[0x04] = ((self.sfc_regs.get(0x04, 0) << 8) & 0xFFFFFF00) | sr1
        elif cmd == 0x35:
            self.sfc_regs[0x04] = ((self.sfc_regs.get(0x04, 0) << 8) & 0xFFFFFF00) | self.sfc_sr2
        elif cmd == 0x06:
            self.sfc_wel = True
        elif cmd == 0x04:
            self.sfc_wel = False
        elif cmd == 0x01:
            assert self.sfc_wel, "SFC WRSR without WEL"
            wdata = self.sfc_regs.get(0x04, 0)
            tx_bits = self.sfc_regs.get(0x14, 0) & 0xFF
            self.sfc_sr1 = (wdata >> 24) & 0xFC
            if tx_bits >= 16:
                self.sfc_sr2 = (wdata >> 16) & 0xFF
            self.sfc_wel = False
        elif cmd == 0x31:
            assert self.sfc_wel, "SFC WRSR2 without WEL"
            wdata = self.sfc_regs.get(0x04, 0)
            self.sfc_sr2 = (wdata >> 24) & 0xFF
            self.sfc_wel = False
        elif cmd in (0x20, 0x52, 0xD8):
            assert self.sfc_wel, "SFC erase without WEL"
            assert (self.sfc_sr1 & 0x7C) == 0, "SFC erase while protected"
            addr = (self.sfc_regs.get(0x0C, 0) >> 8) & 0xFFFFFF
            erase_sz = {0x20: 4096, 0x52: 32768, 0xD8: 65536}[cmd]
            assert addr % erase_sz == 0
            for off in range(0, erase_sz, 4096):
                self.sfc_erased_sectors.append(addr + off)
            self.sfc_flash[addr : addr + erase_sz] = b"\xff" * erase_sz
            self.sfc_wel = False
        else:
            raise AssertionError(f"unsupported SFC cmd {cmd:#04x}")

    def _exec_spi_tx(self) -> None:
        frames = list(self.ssi_tx_fifo)
        self.ssi_tx_fifo.clear()
        if not frames:
            return
        ctrlr0 = self.ssi_regs[0x00]
        spi_frf = (ctrlr0 >> 21) & 0x3
        dfs_32 = (ctrlr0 >> 16) & 0x1F
        tmod = (ctrlr0 >> 8) & 0x3
        rx_cnt = self.ssi_regs[0x04] + 1

        # 4 线 1-1-4 (0x6B) 或 2 线 1-1-2 (0x3B) 32-bit 增强型高速读模式
        if spi_frf in (0b01, 0b10) and dfs_32 == 31 and tmod == 0b10:
            cmd = frames[0] & 0xFF
            addr = frames[1] & 0xFFFFFF
            rsd = self.ssi_regs.get(0xF0, 0) & 0xFF
            bad_rsd = self.valid_rx_delays is not None and rsd not in self.valid_rx_delays
            if spi_frf == 0b10:
                assert cmd == 0x6B, f"unexpected quad cmd {cmd:#x}"
                bad_quad = (not self.support_quad_pins) or ((self.ssi_sr2 & 0x02) == 0)
                if not bad_quad and not bad_rsd:
                    self.ssi_quad_6b_reads += 1
                for w_idx in range(rx_cnt):
                    pos = addr + w_idx * 4
                    w = int.from_bytes(self.flash[pos : pos + 4], "big")
                    if bad_quad:
                        w ^= 0x5A5A5A5A
                    elif bad_rsd:
                        w ^= 0xA55AA55A
                    self.ssi_rx_fifo.append(w)
                return
            assert cmd == 0x3B, f"unexpected dual cmd {cmd:#x}"
            if not bad_rsd:
                self.ssi_dual_3b_reads += 1
            for w_idx in range(rx_cnt):
                pos = addr + w_idx * 4
                w = int.from_bytes(self.flash[pos : pos + 4], "big")
                if bad_rsd:
                    w ^= 0xA55AA55A
                self.ssi_rx_fifo.append(w)
            return

        # 增强型 4 线 (0x32) / 2 线 (0xA2) 32-bit 页编程模式
        if spi_frf in (0b01, 0b10) and dfs_32 == 31 and tmod == 0b01:
            cmd = frames[0] & 0xFF
            addr = frames[1] & 0xFFFFFF
            assert self.wel, "enhanced 32-bit program without WEL"
            if spi_frf == 0b10:
                assert cmd == 0x32, f"unexpected quad write cmd {cmd:#x}"
                assert self.support_quad_pins and (self.ssi_sr2 & 0x02) != 0, "quad write without pins/QE"
                self.ssi_quad_writes += 1
            else:
                assert cmd == 0xA2, f"unexpected dual write cmd {cmd:#x}"
                self.ssi_dual_writes += 1
            data = bytearray()
            for w in frames[2:]:
                data.extend(w.to_bytes(4, "big"))
            assert len(data) <= 256
            assert (addr // 256) == ((addr + len(data) - 1) // 256), "cross-page enhanced write"
            if not self._ssi_addr_protected(addr):
                for i, b in enumerate(data):
                    self.flash[addr + i] &= b
            self.wel = False
            return

        # 单线 32-bit 帧写模式 (DFS_32=31, TMOD=TX-Only)
        if spi_frf == 0 and dfs_32 == 31 and tmod == 0b01:
            hdr = frames[0]
            cmd = (hdr >> 24) & 0xFF
            addr = hdr & 0xFFFFFF
            assert cmd == 0x02, f"unexpected 32-bit tx cmd {cmd:#x}"
            assert self.wel, "32-bit program without WEL"
            self.ssi_32bit_writes += 1
            data = bytearray()
            for w in frames[1:]:
                data.extend(w.to_bytes(4, "big"))
            assert len(data) <= 256
            assert (addr // 256) == ((addr + len(data) - 1) // 256), "cross-page 32-bit write"
            if not self._ssi_addr_protected(addr):
                for i, b in enumerate(data):
                    self.flash[addr + i] &= b
            self.wel = False
            return

        # 标准 8-bit 帧模式
        cmd = frames[0] & 0xFF
        if cmd == 0x9F:
            assert tmod == 0b11
            self.ssi_rx_fifo.extend(self.jedec_id[:rx_cnt])
        elif cmd == 0x05:
            assert tmod == 0b11
            sr1 = (self.ssi_sr1 & 0xFC) | (0x02 if self.wel else 0x00)
            self.ssi_rx_fifo.extend([sr1] * rx_cnt)
        elif cmd == 0x35:
            assert tmod == 0b11
            self.ssi_rx_fifo.extend([self.ssi_sr2] * rx_cnt)
        elif cmd == 0x01:
            assert self.wel, "WRSR without WEL"
            data = [f & 0xFF for f in frames[1:]]
            if len(data) >= 1:
                self.ssi_sr1 = data[0] & 0xFC
            if len(data) >= 2:
                self.ssi_sr2 = data[1]
            self.wel = False
        elif cmd == 0x31:
            assert self.wel, "WRSR2 without WEL"
            self.ssi_sr2 = frames[1] & 0xFF
            self.wel = False
        elif cmd == 0x06:
            self.wel = True
        elif cmd in (0x20, 0x52, 0xD8):
            assert self.wel, "erase without WEL"
            addr = ((frames[1] & 0xFF) << 16) | ((frames[2] & 0xFF) << 8) | (frames[3] & 0xFF)
            erase_sz = {0x20: 4096, 0x52: 32768, 0xD8: 65536}[cmd]
            assert addr % erase_sz == 0
            self.ssi_erase_cmds.append((cmd, addr))
            if not self._ssi_addr_protected(addr):
                self.flash[addr : addr + erase_sz] = b"\xff" * erase_sz
            self.wel = False
        elif cmd == 0x02:
            assert self.wel, "program without WEL"
            addr = ((frames[1] & 0xFF) << 16) | ((frames[2] & 0xFF) << 8) | (frames[3] & 0xFF)
            data = [f & 0xFF for f in frames[4:]]
            assert len(data) <= self.tx_depth - 4
            assert (addr // 256) == ((addr + len(data) - 1) // 256), "cross-page write"
            if not self._ssi_addr_protected(addr):
                for i, b in enumerate(data):
                    # 真实 NOR Flash 只能将 1 编程为 0
                    self.flash[addr + i] &= b
            self.wel = False
        elif cmd == 0x03:
            assert tmod == 0b11
            addr = ((frames[1] & 0xFF) << 16) | ((frames[2] & 0xFF) << 8) | (frames[3] & 0xFF)
            self.ssi_rx_fifo.extend(self.flash[addr : addr + rx_cnt])
        elif cmd == 0x5A:
            assert tmod == 0b11
            addr = ((frames[1] & 0xFF) << 16) | ((frames[2] & 0xFF) << 8) | (frames[3] & 0xFF)
            self.ssi_sfdp_reads += 1
            for i in range(rx_cnt):
                b = (
                    self.sfdp_bytes[addr + i]
                    if self.sfdp_bytes is not None and addr + i < len(self.sfdp_bytes)
                    else 0xFF
                )
                self.ssi_rx_fifo.append(b)
        else:
            raise AssertionError(f"unsupported NOR cmd {cmd:#04x}")

    def _exec_ram_stub(self) -> None:
        """在 Mock RSP 服务中模拟执行内嵌 Cortex-M3 RAM Flashloader Stub。"""
        args_addr = self.regs.get(0, 0)
        off = args_addr - self.esram_base
        words = [
            int.from_bytes(self.esram[off + i * 4 : off + (i + 1) * 4], "little")
            for i in range(10)
        ]
        op, ssi_base, ram_addr, flash_addr, length, _baudr_rw, _mode_cfg, _ctrl_cfg, out0, _out1 = words
        self.ram_stub_ops.append(op)
        if op == 0:  # OP_NOP
            self.esram[off + 32 : off + 36] = (0x53545542).to_bytes(4, "little")
            self.regs[0] = 0
            return
        assert ssi_base == self.ssi_base, f"RAM stub wrong ssi_base: {ssi_base:#x}"
        if op == 1:  # OP_PROGRAM
            ram_off = ram_addr - self.esram_base
            src = self.esram[ram_off : ram_off + length]
            for i, b in enumerate(src):
                if not self._ssi_addr_protected(flash_addr + i):
                    self.flash[flash_addr + i] &= b
            self.regs[0] = 0
            return
        if op == 2:  # OP_READ_TO_RAM
            ram_off = ram_addr - self.esram_base
            self.esram[ram_off : ram_off + length] = self.flash[flash_addr : flash_addr + length]
            self.regs[0] = 0
            return
        if op == 3:  # OP_VERIFY_CRC32
            chunk = bytes(self.flash[flash_addr : flash_addr + length])
            # zlib.crc32(data, init) 内部对 init 做一次按位取反并在返回时再按位取反
            new_crc = (~zlib.crc32(chunk, (~out0) & 0xFFFFFFFF)) & 0xFFFFFFFF
            if self.ram_stub_corrupt_crc_once:
                self.ram_stub_corrupt_crc_once = False
                new_crc ^= 1
            self.esram[off + 32 : off + 36] = new_crc.to_bytes(4, "little")
            self.regs[0] = 0
            return
        self.regs[0] = 0xEE

    def _ssi_addr_protected(self, addr: int) -> bool:
        """简化模拟 W25Q64 (8MiB) SEC=1 4K 保护判断，验证锁定区不可擦除。"""
        sec = (self.ssi_sr1 >> 6) & 1
        tb = (self.ssi_sr1 >> 5) & 1
        bp = (self.ssi_sr1 >> 2) & 0x7
        if bp == 0:
            return False
        if sec == 1 and bp in (1, 2, 3, 4):
            sz = (1 << (bp - 1)) * 4096
            return addr < sz if tb == 1 else addr >= len(self.flash) - sz
        return False


def run_pty(cmd: list[str], env: dict[str, str] | None = None, timeout: float = 30.0) -> tuple[int, str]:
    master, slave = pty.openpty()
    full_env = os.environ.copy()
    if env:
        full_env.update(env)
    proc = subprocess.Popen(cmd, stdin=slave, stdout=slave, stderr=slave, env=full_env, close_fds=True)
    os.close(slave)
    out = bytearray()
    deadline = time.monotonic() + timeout
    while True:
        r, _, _ = select.select([master], [], [], 0.05)
        if r:
            try:
                chunk = os.read(master, 4096)
                if not chunk:
                    break
                out.extend(chunk)
            except OSError:
                break
        if proc.poll() is not None and not select.select([master], [], [], 0.05)[0]:
            break
        if time.monotonic() > deadline:
            proc.kill()
            raise TimeoutError(f"PTY timeout: {cmd}")
    os.close(master)
    return proc.wait(), out.decode("utf-8", errors="replace")


def test_cli_non_hardcoded_ssi_clock_uart_and_partial_sectors(tmp: Path) -> None:
    # 1) 默认 ssi_base=0x30006000 + 不对称 FIFO 16/32 + 跨 3 扇区 2 + 4096 + 8
    srv = MockN20FlashRspServer(ssi_base=0x30006000, tx_depth=16, rx_depth=32)
    try:
        # 预置非空已知原数据，校验部分扇区保留区不被破坏
        orig = bytes(((i * 19 + 7) & 0xFF) for i in range(3 * 4096))
        srv.flash[0x10000 : 0x13000] = orig

        bin_file = tmp / "image.bin"
        bin_data = bytes(((i * 53 + 0x33) & 0xFF) for i in range(20 * 1024))
        bin_file.write_bytes(bin_data)

        code, out = run_pty([
            str(CLI_BIN),
            "--uart",
            "--bin", str(bin_file),
            "--bin-offset=10K",
            "--size=4106B",
            "--flash-addr=0x10FFE",
            f"--gdb-server={srv.endpoint}",
        ])
        assert code == 0, f"CLI failed exit={code}\n{out}"
        assert not srv.bad_packets, f"unexpected CPU/run packets: {srv.bad_packets}"

        # 校验 Flash 最终 3 扇区数据逐字节精确
        exp = bytearray(orig)
        exp[0x0FFE : 0x0FFE + 4106] = bin_data[10240 : 10240 + 4106]
        assert bytes(srv.flash[0x10000:0x13000]) == bytes(exp), "跨 3 扇区数据不符！"

        # 校验时钟初始化顺序：先写 OSC_TO_PLL(+0x2C) 切 25MHz OSC，再复位并锁定 PLL0/PLL1=500MHz -> APB=50MHz
        offs = [off for off, _ in srv.sysctl_writes]
        assert offs.index(0x2C) < offs.index(0x30), f"必须先切 OSC 再复位 PLL: {offs}"
        assert (srv.sysctl_regs[0x2C] & (1 << 1)) != 0, "APB 应已切换至 50MHz PLL"
        assert (srv.sysctl_regs[0x18] & 0x3F) == 9, "APB_DIV 应为 9 (500/10=50MHz)"
        assert (srv.sysctl_regs[0x24] & ((1 << 8) | (1 << 11))) == ((1 << 8) | (1 << 11))

        # 校验 UART0 复位的是 bit 3（写掩码 bit 19）而不是 UART1 bit 4；50MHz/115200 -> (0, 27, 2) + STHR 批量写
        uart0_resets = [v for off, v in srv.sysctl_writes if off == 0x34 and (v & (1 << 19))]
        uart1_resets = [v for off, v in srv.sysctl_writes if off == 0x34 and (v & (1 << 20))]
        assert len(uart0_resets) >= 2 and not uart1_resets, f"UART0 复位位错误: {srv.sysctl_writes}"
        assert (srv.uart_dlh, srv.uart_dll, srv.uart_regs[0xC0]) == (0, 27, 2)
        assert srv.uart_fcr_writes == [0x00, 0x07]
        assert srv.uart_sthr_bursts > 0, "未启用 UART0 STHR 批量写入"

        # 校验串口输出日志覆盖启动、探测、首尾预读、整段块擦除（无擦后检查）、写入、统一校验与结束
        uart_text = srv.uart_tx_log.decode("ascii")
        for needle in [
            "[ssi-flash] start chip=n20 apb=50MHz ssi=0x30006000 uart=0x30002000",
            "[ssi-flash] probe id=0xef4017 fifo=16/32 addr=0x00010ffe size=4106 sectors=3",
            "[ssi-flash] read start (pre-read) addr=0x00010000 size=4096",
            "[ssi-flash] read done (pre-read) addr=0x00010000 size=4096",
            "[ssi-flash] read start (pre-read) addr=0x00012000 size=4096",
            "[ssi-flash] erase start addr=0x00010000 size=12288 blocks=3",
            "[ssi-flash] erase done addr=0x00010000 size=12288 blocks=3",
            "[ssi-flash] write start addr=0x00010000 size=12288",
            "[ssi-flash] write done addr=0x00010000 size=12288",
            "[ssi-flash] read start (verify) addr=0x00010000 size=12288",
            "[ssi-flash] read done (verify) addr=0x00010000 size=12288 pass",
            "[ssi-flash] finish ok addr=0x00010ffe size=4106 sectors=3",
        ]:
            assert needle in uart_text, f"串口输出缺少: {needle!r}\n实际串口输出:\n{uart_text}"
        # 不做擦除后全 0xFF 回读检查，且第 2 扇区整覆盖不应预读
        assert "erase-check" not in uart_text
        assert "read start (pre-read) addr=0x00011000" not in uart_text
        print("[PASS] 默认基址 + 50MHz 时钟 + UART STHR 批量写 + 无擦后检查 + 跨 3 扇区局部覆盖")
    finally:
        srv.close()

    # 2) 非硬编码 SSI 基址验证：模拟另一颗芯片 ssi_base=0x40010000、FIFO 32/16
    alt_base = 0x40010000
    srv2 = MockN20FlashRspServer(ssi_base=alt_base, tx_depth=32, rx_depth=16)
    try:
        small = tmp / "small.bin"
        small.write_bytes(b"HELLO-ALT-SSI-BASE!")
        code, out = run_pty([
            str(CLI_BIN),
            "--uart",
            "--bin", str(small),
            "--flash-addr=64KB",
            "--ssi-base=0x40010000",
            f"--gdb-server={srv2.endpoint}",
        ])
        assert code == 0, f"alt ssi-base failed exit={code}\n{out}"
        assert srv2.ssi_access_addrs, "no SSI register accessed"
        assert all(alt_base <= a < alt_base + 0x100 for a in srv2.ssi_access_addrs)
        assert bytes(srv2.flash[65536 : 65536 + 19]) == b"HELLO-ALT-SSI-BASE!"
        assert "ssi=0x40010000" in srv2.uart_tx_log.decode("ascii")
        assert "fifo=32/16" in srv2.uart_tx_log.decode("ascii")
        print("[PASS] 自定义 --ssi-base=0x40010000 + FIFO 32/16 零硬编码基址验证")
    finally:
        srv2.close()


def test_cli_validation_and_policy(tmp: Path) -> None:
    sample = tmp / "v.bin"
    sample.write_bytes(b"\x11" * 128)
    for label, args, env, exp_code in [
        ("空区间", ["--bin-offset=128"], None, 2),
        ("文件越界", ["--bin-offset=64", "--size=65B"], None, 2),
        ("未知单位", ["--size=10G"], None, 2),
        ("未知芯片", ["--chip=m99"], None, 2),
        ("IPv6 拒绝", ["--gdb-server=[::1]:2331"], None, 2),
        ("端口 0", ["--gdb-server=127.0.0.1:0"], None, 2),
        ("未对齐 ssi-base", ["--ssi-base=0x30006002"], None, 2),
        ("ssi-base=0", ["--ssi-base=0"], None, 2),
        ("禁写策略", ["--size=16B"], {"CROFT_M3_ALLOW_WRITES": "0"}, 1),
    ]:
        code, out = run_pty([str(CLI_BIN), "--bin", str(sample)] + args, env=env)
        assert code == exp_code, f"{label}: expect {exp_code}, got {code}\n{out}"
    print("[PASS] CLI 参数/单位/范围/ssi-base/IPv6/禁写拦截全部符合退出码约定")


def test_croft_pty_write_flash(tmp: Path) -> None:
    # 测试 .croft/launch.json 与 .vscode/launch.json 两种路径以及错拼字段报错
    for cfg_dir in (".croft", ".vscode"):
        srv = MockN20FlashRspServer(ssi_base=0x30006000, tx_depth=16, rx_depth=16)
        try:
            ws = tmp / f"ws_{cfg_dir.lstrip('.')}"
            ws.mkdir(parents=True)
            (ws / cfg_dir).mkdir()
            (ws / "fw.bin").write_bytes(bytes([0x42] * 32))
            readme = ws / "note.txt"
            readme.write_text("hello croft write-flash\n")
            (ws / cfg_dir / "launch.json").write_text(json.dumps({
                "version": "0.2.0",
                "configurations": [{
                    "name": "Flash Mock",
                    "type": "write-flash",
                    "request": "launch",
                    "chip": "n20",
                    "gdb-server": srv.endpoint,
                    "bin": "${workspaceFolder}/fw.bin",
                    "bin-offset": "4B",
                    "size": "12B",
                    "flash-addr": "0x2000",
                }],
            }, indent=2))

            tui = vt.RealCroftPty(str(CROFT_BIN), ws, open_file=readme, rows=32, cols=120, zen=False)
            try:
                tui.pump(0.8)
                if cfg_dir == ".croft":
                    # .croft/launch.json 支持免切面板直接 F5 启动默认配置
                    tui.send(b"\x1b[15~")  # F5
                else:
                    # .vscode/launch.json 通过 Quick Open (Ctrl+P) -> `>` 命令面板选择配置启动
                    tui.send(b"\x10")  # Ctrl+P
                    tui.pump(0.25)
                    tui.send(b">Select and Start Debugging")
                    tui.pump(0.3)
                    tui.send(b"\r")
                    tui.pump(0.4)
                    tui.send(b"Flash Mock")
                    tui.pump(0.25)
                    tui.send(b"\r")
                deadline = time.monotonic() + 20.0
                ok = False
                while time.monotonic() < deadline:
                    tui.pump(0.15)
                    sc = tui.screen_text()
                    if "Flashed Flash Mock" in sc or "[write-flash] 成功" in sc:
                        ok = True
                        break
                assert ok, f"Croft {cfg_dir}/launch.json write-flash 未完成:\n{tui.screen_text()}"
            finally:
                tui.close()
            assert bytes(srv.flash[0x2000:0x200C]) == bytes([0x42] * 12)
            assert bytes(srv.flash[0x200C:0x2010]) == b"\xff" * 4
        finally:
            srv.close()

    # 错拼字段检查（如 bin-ofset 必须报错而不是当作省略）
    ws_bad = tmp / "ws_typo"
    ws_bad.mkdir()
    (ws_bad / ".croft").mkdir()
    (ws_bad / "fw.bin").write_bytes(b"\x01" * 16)
    readme = ws_bad / "note.txt"
    readme.write_text("typo check\n")
    (ws_bad / ".croft" / "launch.json").write_text(json.dumps({
        "version": "0.2.0",
        "configurations": [{
            "name": "Bad Typo",
            "type": "write-flash",
            "request": "launch",
            "bin": "${workspaceFolder}/fw.bin",
            "bin-ofset": "4B",
        }],
    }, indent=2))
    tui = vt.RealCroftPty(str(CROFT_BIN), ws_bad, open_file=readme, rows=32, cols=120, zen=False)
    try:
        tui.pump(0.8)
        tui.send(b"\x1b[15~")
        deadline = time.monotonic() + 8.0
        found = False
        while time.monotonic() < deadline:
            tui.pump(0.15)
            if "bin-ofset" in tui.screen_text():
                found = True
                break
        assert found, f"未提示错拼字段 bin-ofset:\n{tui.screen_text()}"
    finally:
        tui.close()
    print("[PASS] Croft PTY (.croft 与 .vscode launch.json) F5 烧录与错拼字段拦截通过")


def test_sfc_controller_mode(tmp: Path) -> None:
    # 1) 默认 --sfc（GD25WQ16E 带初始写保护 SR1=0x24，验证自动解锁、先擦后写、跨 3 扇区局部覆盖与串口日志）
    srv = MockN20FlashRspServer(sfc_initial_sr1=0x24)
    try:
        orig = bytes(((i * 23 + 11) & 0xFF) for i in range(3 * 4096))
        srv.sfc_flash[0x10000:0x13000] = orig

        bin_file = tmp / "sfc_img.bin"
        bin_data = bytes(((i * 61 + 0x21) & 0xFF) for i in range(16 * 1024))
        bin_file.write_bytes(bin_data)

        code, out = run_pty([
            str(CLI_BIN),
            "--sfc",
            "--uart",
            "--unlock",
            "--bin", str(bin_file),
            "--bin-offset=10K",
            "--size=4106B",
            "--flash-addr=0x10FFE",
            f"--gdb-server={srv.endpoint}",
        ])
        assert code == 0, f"SFC CLI failed exit={code}\n{out}"
        assert srv.sfc_regs[0x30] == 0, "未关闭 SFC_CACHE"
        assert (srv.sfc_sr1 & 0x7C) == 0, "未清除 SFC 写保护"
        assert srv.sfc_erased_sectors == [0x10000, 0x11000, 0x12000]
        assert not srv.ssi_access_addrs, "SFC 模式不应访问 SSI 寄存器"

        exp = bytearray(orig)
        exp[0x0FFE : 0x0FFE + 4106] = bin_data[10240 : 10240 + 4106]
        assert bytes(srv.sfc_flash[0x10000:0x13000]) == bytes(exp)

        uart_text = srv.uart_tx_log.decode("ascii")
        for needle in [
            "[ssi-flash] start chip=n20 mode=sfc apb=50MHz sfc_reg=0x10041000 sfc_mem=0x28000000 uart=0x30002000",
            "[ssi-flash] probe mode=sfc id=0xc86515 addr=0x00010ffe size=4106 sectors=3",
            "[ssi-flash] read start (pre-read) addr=0x00010000 size=4096",
            "[ssi-flash] erase start addr=0x00010000 size=12288 blocks=3",
            "[ssi-flash] write start addr=0x00010000 size=12288",
            "[ssi-flash] read done (verify) addr=0x00010000 size=12288 pass",
            "[ssi-flash] finish ok addr=0x00010ffe size=4106 sectors=3",
        ]:
            assert needle in uart_text, f"SFC 串口缺少: {needle!r}\n{uart_text}"
        assert "erase-check" not in uart_text
        print("[PASS] SFC 默认基址 + 写保护解锁 + 两线读 + 大块写 + 跨 3 扇区局部覆盖 + 串口状态")
    finally:
        srv.close()

    # 2) 自定义 --sfc-reg-base / --sfc-mem-base（零硬编码）+ 冲突参数拦截 + Croft sfc=true
    alt_reg, alt_mem = 0x10050000, 0x2A000000
    srv2 = MockN20FlashRspServer(sfc_reg_base=alt_reg, sfc_mem_base=alt_mem)
    try:
        small = tmp / "sfc_alt.bin"
        small.write_bytes(b"ALT-SFC-BASE-OK!")
        code, out = run_pty([
            str(CLI_BIN),
            "--sfc",
            "--bin", str(small),
            "--flash-addr=0x4000",
            f"--sfc-reg-base={alt_reg:#x}",
            f"--sfc-mem-base={alt_mem:#x}",
            f"--gdb-server={srv2.endpoint}",
        ])
        assert code == 0, f"alt SFC failed exit={code}\n{out}"
        assert srv2.sfc_reg_accesses and all(alt_reg <= a < alt_reg + 0x100 for a in srv2.sfc_reg_accesses)
        assert bytes(srv2.sfc_flash[0x4000 : 0x4000 + 16]) == b"ALT-SFC-BASE-OK!"

        # 冲突参数检查
        c1, _ = run_pty([str(CLI_BIN), "--sfc", "--ssi-base=0x30006000", "--bin", str(small)])
        assert c1 == 2
        c2, _ = run_pty([str(CLI_BIN), "--sfc-reg-base=0x10041000", "--bin", str(small)])
        assert c2 == 2

        # Croft PTY `"sfc": true` 配置启动
        ws = tmp / "ws_croft_sfc"
        ws.mkdir()
        (ws / ".croft").mkdir()
        (ws / "sfc.bin").write_bytes(b"CROFT-SFC-LAUNCH")
        readme = ws / "note.txt"
        readme.write_text("croft sfc mock test\n")
        (ws / ".croft" / "launch.json").write_text(json.dumps({
            "version": "0.2.0",
            "configurations": [{
                "name": "Flash SFC Mock",
                "type": "write-flash",
                "request": "launch",
                "chip": "n20",
                "sfc": True,
                "sfc-reg-base": f"{alt_reg:#x}",
                "sfc-mem-base": f"{alt_mem:#x}",
                "gdb-server": srv2.endpoint,
                "bin": "${workspaceFolder}/sfc.bin",
                "flash-addr": "0x8000",
            }],
        }, indent=2))
        tui = vt.RealCroftPty(str(CROFT_BIN), ws, open_file=readme, rows=32, cols=120, zen=False)
        try:
            tui.pump(0.8)
            tui.send(b"\x1b[15~")  # F5
            deadline = time.monotonic() + 20.0
            ok = False
            while time.monotonic() < deadline:
                tui.pump(0.15)
                sc = tui.screen_text()
                if "Flashed Flash SFC Mock" in sc or "[write-flash] 成功 (sfc)" in sc:
                    ok = True
                    break
            assert ok, f"Croft SFC mock 未完成:\n{tui.screen_text()}"
        finally:
            tui.close()
        assert bytes(srv2.sfc_flash[0x8000 : 0x8000 + 16]) == b"CROFT-SFC-LAUNCH"
        print("[PASS] SFC 自定义基址零硬编码 + 冲突拦截 + Croft PTY sfc=true 烧录通过")
    finally:
        srv2.close()


def test_write_protect_cli_and_croft(tmp: Path) -> None:
    # 1) SSI (W25Q64 8MiB): --lock-size=5k (默认 offset=0 -> 锁 2x4KiB=8KiB), --lock-size=10k (-> 4x4KiB=16KiB), 锁后擦写被拒，--unlock 无条件解锁并保留 QE
    srv = MockN20FlashRspServer()
    try:
        srv.flash[0:16] = b"LOCKED-SSI-DATA!"
        c, o = run_pty([str(CLI_BIN), "--uart", "--lock-size=5k", f"--gdb-server={srv.endpoint}"])
        assert c == 0 and "actual=0x0+8192B" in o and "2x4KiB" in o and "sr1=0x68" in o, o
        assert srv.ssi_sr1 == 0x68 and srv.ssi_sr2 == 0x02

        # 锁定区拒绝未解锁烧录（擦后不检查，统一回读校验时捕获）
        try_bin = tmp / "try_write.bin"
        try_bin.write_bytes(b"SHOULD-FAIL-HERE")
        c, o = run_pty([str(CLI_BIN), "--bin", str(try_bin), "--flash-addr=0", f"--gdb-server={srv.endpoint}"])
        assert c == 1 and "verify-flash" in o, o
        assert bytes(srv.flash[0:16]) == b"LOCKED-SSI-DATA!"

        # --lock-size=10k -> 16 KiB (4x4KiB)
        c, o = run_pty([str(CLI_BIN), "--uart", "--lock-size=10k", f"--gdb-server={srv.endpoint}"])
        assert c == 0 and "actual=0x0+16384B" in o and "4x4KiB" in o and "sr1=0x6c" in o, o

        # --unlock 无条件移除保护且保留 QE=0x02，串口包含 unlock start/done 与 lock start/done
        c, o = run_pty([str(CLI_BIN), "--uart", "--unlock", f"--gdb-server={srv.endpoint}"])
        assert c == 0 and srv.ssi_sr1 == 0x00 and srv.ssi_sr2 == 0x02 and "速率:" not in o, o
        uart_txt = srv.uart_tx_log.decode("ascii")
        assert "[ssi-flash] lock start req=0x00000000+5120 actual=0x00000000+8192" in uart_txt
        assert "[ssi-flash] lock done actual=0x00000000+8192 sr1=0x68 sr2=0x02 pass" in uart_txt
        assert "[ssi-flash] unlock start sr1=0x6c sr2=0x02" in uart_txt
        assert "[ssi-flash] unlock done sr1=0x00 sr2=0x02 pass" in uart_txt

        # 组合顺序验证（SSI）：当前已被锁定(0x6c)，同时传 --unlock + --bin + --lock-size=5k
        # 必须严格按 先 unlock -> 擦写校验 -> 再 lock 的顺序执行
        srv.ssi_sr1 = 0x6C
        srv.uart_tx_log.clear()
        combo_bin = tmp / "combo_write.bin"
        combo_bin.write_bytes(b"UNLOCK-WRITE-LOCK")
        c, o = run_pty([
            str(CLI_BIN),
            "--uart",
            "--unlock",
            "--bin", str(combo_bin),
            "--flash-addr=0",
            "--lock-size=5k",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and srv.ssi_sr1 == 0x68 and srv.ssi_sr2 == 0x02, o
        assert bytes(srv.flash[0:17]) == b"UNLOCK-WRITE-LOCK"
        combo_log = srv.uart_tx_log.decode("ascii")
        pos_unlock = combo_log.index("[ssi-flash] unlock done sr1=0x00 sr2=0x02 pass")
        pos_erase = combo_log.index("[ssi-flash] erase start addr=0x00000000")
        pos_write = combo_log.index("[ssi-flash] write done addr=0x00000000")
        pos_verify = combo_log.index("[ssi-flash] read done (verify) addr=0x00000000 size=4096 pass")
        pos_lock = combo_log.index("[ssi-flash] lock start req=0x00000000+5120 actual=0x00000000+8192")
        assert pos_unlock < pos_erase < pos_write < pos_verify < pos_lock, combo_log

        # 2) SFC (GD25WQ16E 2MiB): 先预置保护，同样验证 --sfc --unlock --bin --lock-size=5k 先解锁 -> 写校验 -> 再加锁
        srv.sfc_sr1 = 0x6C
        srv.uart_tx_log.clear()
        c, o = run_pty([
            str(CLI_BIN), "--sfc", "--uart",
            "--unlock",
            "--bin", str(combo_bin),
            "--flash-addr=0",
            "--lock-size=5k",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and srv.sfc_sr1 == 0x68 and srv.sfc_sr2 == 0x02, o
        assert bytes(srv.sfc_flash[0:17]) == b"UNLOCK-WRITE-LOCK"
        sfc_combo_log = srv.uart_tx_log.decode("ascii")
        p_u = sfc_combo_log.index("[ssi-flash] unlock done sr1=0x00 sr2=0x02 pass")
        p_e = sfc_combo_log.index("[ssi-flash] erase start addr=0x00000000")
        p_v = sfc_combo_log.index("[ssi-flash] read done (verify) addr=0x00000000 size=4096 pass")
        p_l = sfc_combo_log.index("[ssi-flash] lock start req=0x00000000+5120 actual=0x00000000+8192")
        assert p_u < p_e < p_v < p_l, sfc_combo_log

        c, o = run_pty([
            str(CLI_BIN), "--sfc",
            "--lock-size=5k", "--lock-offset=0x1FE000",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and "actual=0x1fe000+8192B" in o and "sr1=0x28" in o, o
        assert srv.sfc_sr1 == 0x28

        c, o = run_pty([str(CLI_BIN), "--sfc", "--unlock", f"--gdb-server={srv.endpoint}"])
        assert c == 0 and srv.sfc_sr1 == 0x00 and srv.sfc_sr2 == 0x02, o

        # 3) Croft PTY 仅写保护任务（省略 bin，unlock=true + lock-size="5k"）
        ws = tmp / "ws_croft_protect"
        ws.mkdir()
        (ws / ".croft").mkdir()
        readme = ws / "note.txt"
        readme.write_text("croft protect test\n")
        (ws / ".croft" / "launch.json").write_text(json.dumps({
            "version": "0.2.0",
            "configurations": [{
                "name": "Lock N20 5K",
                "type": "write-flash",
                "request": "launch",
                "chip": "n20",
                "unlock": True,
                "lock-size": "5k",
                "lock-offset": 0,
                "gdb-server": srv.endpoint,
            }],
        }, indent=2))
        tui = vt.RealCroftPty(str(CROFT_BIN), ws, open_file=readme, rows=32, cols=120, zen=False)
        try:
            tui.pump(0.8)
            tui.send(b"\x1b[15~")
            deadline = time.monotonic() + 20.0
            ok = False
            while time.monotonic() < deadline:
                tui.pump(0.15)
                if "Flashed Lock N20 5K" in tui.screen_text():
                    ok = True
                    break
            assert ok, f"Croft protect task 未完成:\n{tui.screen_text()}"
        finally:
            tui.close()
        assert srv.ssi_sr1 == 0x68 and srv.ssi_sr2 == 0x02
        print("[PASS] 写保护 CLI (SSI+SFC: --unlock/--lock-size=5k/10k/offset) + Croft PTY 回归全部通过")
    finally:
        srv.close()


def test_relock_cli_and_croft(tmp: Path) -> None:
    img = tmp / "relock_payload.bin"
    img.write_bytes(b"RELOCK-TEST-DATA-1234567890")
    img2 = tmp / "relock_cmp.bin"
    img2.write_bytes(b"CMP-RELOCK-OK!")

    # 1) 参数冲突与缺失拦截（exit=2）
    for label, args in [
        ("relock 无 bin", ["--relock"]),
        ("relock 与 lock-size 冲突", ["--relock", "--lock-size=5k", "--bin", str(img)]),
        ("relock 与 lock-offset 冲突", ["--relock", "--lock-offset=0", "--bin", str(img)]),
    ]:
        c, o = run_pty([str(CLI_BIN)] + args)
        assert c == 2, f"{label}: expect 2 got {c}\n{o}"

    srv = MockN20FlashRspServer()
    try:
        # 2) SSI 预置 SR1=0x6C, SR2=0x02 -> --relock -> 顺序、数据与重锁拦阻验证
        srv.ssi_sr1 = 0x6C
        srv.ssi_sr2 = 0x02
        srv.flash[0:32] = b"OLD-LOCKED-CONTENT-0000000000000"
        c, o = run_pty([
            str(CLI_BIN), "--uart", "--relock",
            "--bin", str(img), "--flash-addr=0",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and "relock(saved_sr1=0x6c,sr2=0x02 -> restored_sr1=0x6c,sr2=0x02)" in o, o
        assert srv.ssi_sr1 == 0x6C and srv.ssi_sr2 == 0x02
        assert bytes(srv.flash[0:27]) == b"RELOCK-TEST-DATA-1234567890"
        assert bytes(srv.flash[27:32]) == b"00000"
        ulog = srv.uart_tx_log.decode("ascii")
        assert (
            ulog.index("[ssi-flash] relock save sr1=0x6c sr2=0x02")
            < ulog.index("[ssi-flash] unlock done sr1=0x00 sr2=0x02 pass")
            < ulog.index("[ssi-flash] erase start addr=0x00000000")
            < ulog.index("[ssi-flash] write done addr=0x00000000")
            < ulog.index("[ssi-flash] read done (verify) addr=0x00000000 size=4096 pass")
            < ulog.index("[ssi-flash] relock start sr1=0x6c sr2=0x02")
            < ulog.index("[ssi-flash] relock done sr1=0x6c sr2=0x02 pass")
            < ulog.index("[ssi-flash] finish ok")
        ), ulog
        # 重锁确实生效：不带 unlock/relock 向保护区写不同数据会被统一校验拦截且原数据未被破坏
        c_blk, o_blk = run_pty([
            str(CLI_BIN), "--bin", str(img2), "--flash-addr=0",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c_blk == 1 and "verify-flash" in o_blk, o_blk
        assert bytes(srv.flash[0:27]) == b"RELOCK-TEST-DATA-1234567890"

        # 3) SSI 反相保护 CMP=1 (SR1=0x48, SR2=0x42) + --relock --unlock 兼容
        srv.ssi_sr1 = 0x48
        srv.ssi_sr2 = 0x42
        srv.uart_tx_log.clear()
        c, o = run_pty([
            str(CLI_BIN), "--uart", "--relock", "--unlock",
            "--bin", str(img2), "--flash-addr=0x2000",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and srv.ssi_sr1 == 0x48 and srv.ssi_sr2 == 0x42, o
        assert bytes(srv.flash[0x2000 : 0x2000 + 14]) == b"CMP-RELOCK-OK!"
        assert "[ssi-flash] relock done sr1=0x48 sr2=0x42 pass" in srv.uart_tx_log.decode("ascii")

        # 4) 原无锁状态 (SR1=0x00, SR2=0x02) -> --relock 保持无锁
        srv.ssi_sr1 = 0x00
        srv.ssi_sr2 = 0x02
        c, o = run_pty([
            str(CLI_BIN), "--relock",
            "--bin", str(img2), "--flash-addr=0x3000",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and "当前无保护" in o and srv.ssi_sr1 == 0x00 and srv.ssi_sr2 == 0x02, o

        # 5) SFC (GD25WQ16E) 预置保护 SR1=0x28, SR2=0x02 -> --sfc --relock
        srv.sfc_sr1 = 0x28
        srv.sfc_sr2 = 0x02
        srv.uart_tx_log.clear()
        c, o = run_pty([
            str(CLI_BIN), "--sfc", "--uart", "--relock",
            "--bin", str(img), "--flash-addr=0x4000",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and srv.sfc_sr1 == 0x28 and srv.sfc_sr2 == 0x02, o
        assert bytes(srv.sfc_flash[0x4000 : 0x4000 + 27]) == b"RELOCK-TEST-DATA-1234567890"
        slog = srv.uart_tx_log.decode("ascii")
        assert (
            slog.index("[ssi-flash] relock save sr1=0x28 sr2=0x02")
            < slog.index("[ssi-flash] unlock done sr1=0x00 sr2=0x02 pass")
            < slog.index("[ssi-flash] erase start addr=0x00004000")
            < slog.index("[ssi-flash] relock done sr1=0x28 sr2=0x02 pass")
        ), slog

        # 6) 烧录校验失败时保持解锁不重锁
        srv.ssi_sr1 = 0x6C
        srv.ssi_sr2 = 0x02
        srv.uart_tx_log.clear()
        orig_exec = srv._exec_spi_tx

        def corrupt_prog() -> None:
            is_target = (
                len(srv.ssi_tx_fifo) >= 4
                and srv.ssi_tx_fifo[0] == 0x02
                and srv.ssi_tx_fifo[1:4] == [0x00, 0x50, 0x00]
            )
            orig_exec()
            if is_target:
                srv.flash[0x5000] ^= 0xFF

        srv._exec_spi_tx = corrupt_prog  # type: ignore[method-assign]
        try:
            c, o = run_pty([
                str(CLI_BIN), "--relock",
                "--bin", str(img2), "--flash-addr=0x5000",
                f"--gdb-server={srv.endpoint}",
            ])
        finally:
            srv._exec_spi_tx = orig_exec  # type: ignore[method-assign]
        assert c == 1 and "verify-flash" in o, o
        assert srv.ssi_sr1 == 0x00
        assert "[ssi-flash] relock start" not in srv.uart_tx_log.decode("ascii")

        # 7) Croft PTY "relock": true 正常烧录与 "relock"+"lock-size" 冲突拦截
        srv.ssi_sr1 = 0x68
        srv.ssi_sr2 = 0x02
        ws = tmp / "ws_croft_relock"
        ws.mkdir()
        (ws / ".croft").mkdir()
        (ws / "fw.bin").write_bytes(b"CROFT-RELOCK-OK!")
        readme = ws / "note.txt"
        readme.write_text("croft relock test\n")
        (ws / ".croft" / "launch.json").write_text(json.dumps({
            "version": "0.2.0",
            "configurations": [{
                "name": "Relock N20",
                "type": "write-flash",
                "request": "launch",
                "chip": "n20",
                "relock": True,
                "gdb-server": srv.endpoint,
                "bin": "${workspaceFolder}/fw.bin",
                "flash-addr": "0x0",
            }],
        }, indent=2))
        tui = vt.RealCroftPty(str(CROFT_BIN), ws, open_file=readme, rows=32, cols=120, zen=False)
        try:
            tui.pump(0.8)
            tui.send(b"\x1b[15~")
            deadline = time.monotonic() + 20.0
            ok = False
            while time.monotonic() < deadline:
                tui.pump(0.15)
                sc = tui.screen_text()
                if "Flashed Relock N20" in sc or "已恢复原锁" in sc:
                    ok = True
                    break
            assert ok, f"Croft relock 未完成:\n{tui.screen_text()}"
        finally:
            tui.close()
        assert srv.ssi_sr1 == 0x68 and srv.ssi_sr2 == 0x02
        assert bytes(srv.flash[0:16]) == b"CROFT-RELOCK-OK!"

        ws_bad = tmp / "ws_croft_relock_conflict"
        ws_bad.mkdir()
        (ws_bad / ".croft").mkdir()
        (ws_bad / "fw.bin").write_bytes(b"X" * 16)
        readme2 = ws_bad / "note.txt"
        readme2.write_text("conflict test\n")
        (ws_bad / ".croft" / "launch.json").write_text(json.dumps({
            "version": "0.2.0",
            "configurations": [{
                "name": "Bad Relock",
                "type": "write-flash",
                "request": "launch",
                "chip": "n20",
                "relock": True,
                "lock-size": "5k",
                "gdb-server": srv.endpoint,
                "bin": "${workspaceFolder}/fw.bin",
            }],
        }, indent=2))
        tui = vt.RealCroftPty(str(CROFT_BIN), ws_bad, open_file=readme2, rows=32, cols=120, zen=False)
        try:
            tui.pump(0.8)
            tui.send(b"\x1b[15~")
            deadline = time.monotonic() + 8.0
            found = False
            while time.monotonic() < deadline:
                tui.pump(0.15)
                sc = tui.screen_text()
                if "relock" in sc and "lock-size" in sc:
                    found = True
                    break
            assert found, f"Croft 未提示 relock 与 lock-size 冲突:\n{tui.screen_text()}"
        finally:
            tui.close()
        print("[PASS] --relock 回归 (SSI常规/CMP/无锁/SFC/失败不重锁/冲突拦截/Croft PTY) 全部通过")
    finally:
        srv.close()


def test_dump_flash_cli_and_croft(tmp: Path) -> None:
    dummy_bin = tmp / "dummy_dump.bin"
    dummy_bin.write_bytes(b"ABCD")
    out1 = tmp / "out.bin"

    # 1) 参数冲突与路径/地址边界拦截（exit=2）
    for label, args in [
        ("dump + bin", ["--dump-flash", str(out1), "--bin", str(dummy_bin)]),
        ("dump + unlock", ["--dump-flash", str(out1), "--unlock"]),
        ("dump + lock-size", ["--dump-flash", str(out1), "--lock-size=4k"]),
        ("dump + relock", ["--dump-flash", str(out1), "--relock"]),
        ("dump + bin-offset", ["--dump-flash", str(out1), "--bin-offset=16"]),
        ("dump 目标是目录", ["--dump-flash", str(tmp)]),
        ("dump 起始地址超 16M", ["--dump-flash", str(out1), "--flash-addr=16M"]),
    ]:
        c, o = run_pty([str(CLI_BIN)] + args)
        assert c == 2, f"{label}: expect 2 got {c}\n{o}"

    # 使用 1 MiB 型号（SSI: W25Q80, SFC: GD25WQ80E）覆盖指定大小、--size=0、省略 --size 及整片导出
    srv = MockN20FlashRspServer(
        tx_depth=256,
        rx_depth=256,
        jedec_id=b"\xef\x40\x14",
        flash_size=1024 * 1024,
        sfc_jedec_id=0xC86514,
        sfc_flash_size=1024 * 1024,
    )
    try:
        pattern_ssi = bytes(((i * 31 + (i >> 8) * 17 + 5) & 0xFF) for i in range(1024 * 1024))
        pattern_sfc = bytes(((i * 73 + (i >> 9) * 29 + 13) & 0xFF) for i in range(1024 * 1024))
        srv.flash[:] = pattern_ssi
        srv.sfc_flash[:] = pattern_sfc

        # 2) SSI 非对齐 + 100k + CROFT_M3_ALLOW_WRITES=0 只读放行 + 串口日志
        out_100k = tmp / "ssi_100k.bin"
        c, o = run_pty(
            [
                str(CLI_BIN), "--uart", f"--dump-flash={out_100k}",
                "--flash-addr=0x1234", "--size=100k",
                f"--gdb-server={srv.endpoint}",
            ],
            env={"CROFT_M3_ALLOW_WRITES": "0"},
        )
        assert c == 0 and out_100k.read_bytes() == pattern_ssi[0x1234 : 0x1234 + 100 * 1024], o
        assert "导出速率: 总字节 100.00 KB，用时 " in o and " KB/s" in o, o
        ulog = srv.uart_tx_log.decode("ascii")
        assert "[ssi-flash] read start (dump) addr=0x00001234 size=102400" in ulog
        assert "[ssi-flash] read done (dump) addr=0x00001234 size=102400 pass" in ulog

        # 3) SSI 省略 --size 与 --size=0 自动读至末尾；越界报错且不生成输出文件
        out_tail = tmp / "ssi_tail.bin"
        c, o = run_pty([
            str(CLI_BIN), f"--dump-flash={out_tail}",
            "--flash-addr=0xF8000", f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and out_tail.read_bytes() == pattern_ssi[0xF8000:], o

        out_zero = tmp / "ssi_zero.bin"
        c, o = run_pty([
            str(CLI_BIN), f"--dump-flash={out_zero}",
            "--flash-addr=0xFC000", "--size=0", f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and out_zero.read_bytes() == pattern_ssi[0xFC000:], o

        out_oob = tmp / "ssi_oob.bin"
        c, o = run_pty([
            str(CLI_BIN), f"--dump-flash={out_oob}",
            "--flash-addr=0xF0000", "--size=100k", f"--gdb-server={srv.endpoint}",
        ])
        assert c == 1 and not out_oob.exists(), o

        # 4) SFC 省略 --size 读整片 1 MiB（含自动建父目录）、100k 指定区间与 --size=0
        srv.uart_tx_log.clear()
        out_sfc_full = tmp / "nested/dir/sfc_full.bin"
        c, o = run_pty([
            str(CLI_BIN), "--sfc", "--uart", f"--dump-flash={out_sfc_full}",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and out_sfc_full.read_bytes() == pattern_sfc, o
        slog = srv.uart_tx_log.decode("ascii")
        assert "[ssi-flash] read start (dump) addr=0x00000000 size=1048576" in slog
        assert "[ssi-flash] read done (dump) addr=0x00000000 size=1048576 pass" in slog

        out_sfc_100k = tmp / "sfc_100k.bin"
        c, o = run_pty([
            str(CLI_BIN), "--sfc", f"--dump-flash={out_sfc_100k}",
            "--flash-addr=0x10000", "--size=100k", f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and out_sfc_100k.read_bytes() == pattern_sfc[0x10000 : 0x10000 + 100 * 1024], o
        assert "导出速率: 总字节 100.00 KB，用时 " in o and " KB/s" in o, o

        out_sfc_zero = tmp / "sfc_zero.bin"
        c, o = run_pty([
            str(CLI_BIN), "--sfc", f"--dump-flash={out_sfc_zero}",
            "--flash-addr=0xE0000", "--size=0", f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and out_sfc_zero.read_bytes() == pattern_sfc[0xE0000:], o

        # 5) Croft PTY "dump-flash" 按 F5 导出
        ws = tmp / "ws_croft_dump"
        ws.mkdir()
        (ws / ".croft").mkdir()
        readme = ws / "note.txt"
        readme.write_text("croft dump flash test\n")
        (ws / ".croft" / "launch.json").write_text(json.dumps({
            "version": "0.2.0",
            "configurations": [{
                "name": "Dump N20 SFC",
                "type": "write-flash",
                "request": "launch",
                "chip": "n20",
                "sfc": True,
                "dump-flash": "${workspaceFolder}/out/sfc_dump.bin",
                "flash-addr": "0x2000",
                "size": "6K",
                "gdb-server": srv.endpoint,
            }],
        }, indent=2))
        tui = vt.RealCroftPty(str(CROFT_BIN), ws, open_file=readme, rows=32, cols=120, zen=False)
        try:
            tui.pump(0.8)
            tui.send(b"\x1b[15~")
            deadline = time.monotonic() + 20.0
            ok = False
            while time.monotonic() < deadline:
                tui.pump(0.15)
                if "Dumped Dump N20 SFC" in tui.screen_text():
                    ok = True
                    break
            assert ok, f"Croft dump-flash 未完成:\n{tui.screen_text()}"
        finally:
            tui.close()
        assert (ws / "out/sfc_dump.bin").read_bytes() == pattern_sfc[0x2000 : 0x2000 + 6 * 1024]
        print("[PASS] --dump-flash 回归 (SSI 100k/末尾/只读豁免 + SFC 整片/100k/--size=0 + Croft PTY) 全部通过")
    finally:
        srv.close()


def test_high_speed_bulk_dual_and_block_erase(tmp: Path) -> None:
    # 1) tx_depth=256, rx_depth=256: 验证 100 KiB 贪心块擦 (64K 0xD8 + 32K 0x52 + 4K 0x20)、
    #    32-bit 帧批量写、二进制 X 写包、两线 0x3B 读与跳过全 0xFF 页
    srv = MockN20FlashRspServer(tx_depth=256, rx_depth=256)
    try:
        # 在地址 0x0 放入非平凡数据，验证启动即校准 2-line 0x3B @ 25MHz
        srv.flash[0:16] = bytes(range(16))
        img100 = tmp / "fast100k.bin"
        data100 = bytearray(((i * 29 + (i >> 8) * 13 + 7) & 0xFF) for i in range(100 * 1024))
        # 中间留 16 KiB 全 0xFF 空白页验证跳过编程
        data100[32 * 1024 : 48 * 1024] = b"\xff" * (16 * 1024)
        img100.write_bytes(data100)

        c, o = run_pty([
            str(CLI_BIN),
            "--uart",
            "--bin", str(img100),
            "--flash-addr=0x40000",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0, f"fast 100K failed: {c}\n{o}"
        assert "apb=50MHz" in o and "2-line(rd=0x3b@25.0MHz,wr=0x02/1L@12.5MHz" in o, o
        assert "KB/s [自擦除起" in o and "write_speed=" in o, o
        assert "烧录速率: 总字节 100.00 KB，用时 " in o and " KB/s" in o, o
        assert srv.ssi_erase_cmds == [
            (0xD8, 0x40000),
            (0x52, 0x50000),
            (0x20, 0x58000),
        ], f"期望 64K+32K+4K 三次块擦除，实际: {srv.ssi_erase_cmds}"
        assert srv.ssi_32bit_writes == (100 - 16) * 4, f"应跳过 16KiB 全 FF 页，实际写页数: {srv.ssi_32bit_writes}"
        assert srv.ssi_dual_3b_reads > 0, "未启用两线 0x3B 读"
        assert srv.binary_x_packets > 0, "未使用二进制 X 写包"
        assert srv.uart_sthr_bursts > 0, "未使用 UART STHR 批量写"
        assert bytes(srv.flash[0x40000 : 0x40000 + 100 * 1024]) == bytes(data100)
    finally:
        srv.close()

    # 2) 回退兼容性验证：PLL 不锁定回退 25MHz OSC + 无 UART SHADOW + 不支持二进制 X 回退 M 写包
    srv_fb = MockN20FlashRspServer(
        tx_depth=256,
        rx_depth=256,
        pll_50mhz=False,
        uart_cpr=0,
        support_binary_x=False,
    )
    try:
        small = tmp / "fallback.bin"
        payload = bytes(((i * 17 + 3) & 0xFF) for i in range(4096))
        small.write_bytes(payload)
        c, o = run_pty([
            str(CLI_BIN),
            "--uart",
            "--bin", str(small),
            "--flash-addr=0x20000",
            f"--gdb-server={srv_fb.endpoint}",
        ])
        assert c == 0 and "apb=25MHz" in o, o
        assert srv_fb.binary_x_packets == 0 and srv_fb.uart_sthr_bursts == 0
        assert (srv_fb.uart_dlh, srv_fb.uart_dll, srv_fb.uart_regs[0xC0]) == (0, 13, 9)
        assert bytes(srv_fb.flash[0x20000 : 0x21000]) == payload
        print("[PASS] 高速通道 (64K+32K+4K块擦/32-bit写/两线0x3B/二进制X/STHR/跳FF页) 与 25MHz/M写包回退全部通过")
    finally:
        srv_fb.close()


def make_sample_sfdp(capacity_bytes: int = 8 * 1024 * 1024, quad_114: bool = True) -> bytes:
    """构造标准 JESD216 BFPT SFDP 表（支持 1-1-2 0x3B、可选 1-1-4 0x6B、4K/32K/64K 擦除）。"""
    buf = bytearray(b"\xff" * 0x80)
    # SFDP Header (0x00..0x10): "SFDP", rev 1.6, NPH=0, ParamID=0x00, len=9 dwords, PTP=0x30
    buf[0:16] = bytes([
        0x53, 0x46, 0x44, 0x50, 0x06, 0x01, 0x00, 0xFF,
        0x00, 0x06, 0x01, 0x09, 0x30, 0x00, 0x00, 0xFF,
    ])
    dw1 = 0xFFF120E5 | ((1 << 22) if quad_114 else 0)
    dw2 = (capacity_bytes * 8) - 1
    dw3 = (0x6B08 << 16) if quad_114 else 0x00000000
    dw4 = 0xBB423B08  # 低 16 位 1-1-2 0x3B(8 dummy), 高 16 位 1-2-2 0xBB（应被忽略）
    dw8 = 0x520F200C  # 4K=0x20, 32K=0x52
    dw9 = 0xFF00D810  # 64K=0xD8
    dwords = [dw1, dw2, dw3, dw4, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, dw8, dw9]
    for i, dw in enumerate(dwords):
        buf[0x30 + i * 4 : 0x34 + i * 4] = dw.to_bytes(4, "little")
    return bytes(buf)


def test_sfdp_quad_dual_delay_window_rate_and_25mhz(tmp: Path) -> None:
    payload = tmp / "bus_test.bin"
    data = bytes(((i * 37 + (i >> 8) * 11 + 5) & 0xFF) for i in range(32 * 1024))
    payload.write_bytes(data)

    # 1) 参数互斥检查（--4line / --2line / --1line 不能同时指定，exit=2）
    for label, args in [
        ("4line+2line", ["--4line", "--2line"]),
        ("4line+1line", ["--4line", "--1line"]),
        ("2line+1line", ["--2line", "--1line"]),
    ]:
        c, o = run_pty([str(CLI_BIN), "--bin", str(payload)] + args)
        assert c == 2, f"{label}: expect 2 got {c}\n{o}"

    # 2) SSI 4 线 Auto + RX_SAMPLE_DLY 窗口 {2, 3, 4} 中值校准 rsd=3 + 0x6B/0x32 + 每笔速率输出
    sfdp_8m = make_sample_sfdp(8 * 1024 * 1024, quad_114=True)
    srv_q = MockN20FlashRspServer(
        tx_depth=256,
        rx_depth=256,
        support_quad_pins=True,
        sfdp_bytes=sfdp_8m,
        valid_rx_delays={2, 3, 4},
    )
    try:
        srv_q.flash[0:16] = bytes(range(1, 17))
        c, o = run_pty([
            str(CLI_BIN), "--bin", str(payload), "--flash-addr=0x20000",
            f"--gdb-server={srv_q.endpoint}",
        ])
        assert c == 0, f"SSI 4-line Auto failed: {c}\n{o}"
        assert "4-line(rd=0x6b@25.0MHz,wr=0x32/4L@12.5MHz,rsd=3,win=2..=4)" in o, o
        assert "SFDP v1.6" in o and "KB/s [自擦除起" in o and "write_speed=" in o, o
        assert srv_q.ssi_sfdp_reads > 0 and srv_q.ssi_quad_6b_reads > 0 and srv_q.ssi_quad_writes > 0
        assert bytes(srv_q.flash[0x20000 : 0x20000 + len(data)]) == data

        # 强制 --1line 覆盖 Auto，锁定单线 0x03/0x02
        prev_q_rd = srv_q.ssi_quad_6b_reads
        prev_q_wr = srv_q.ssi_quad_writes
        c, o = run_pty([
            str(CLI_BIN), "--1line", "--bin", str(payload), "--size=4K", "--flash-addr=0x30000",
            f"--gdb-server={srv_q.endpoint}",
        ])
        assert c == 0 and "1-line(rd=0x03@" in o and "wr=0x02/1L" in o, o
        assert srv_q.ssi_quad_6b_reads == prev_q_rd and srv_q.ssi_quad_writes == prev_q_wr
        assert bytes(srv_q.flash[0x30000 : 0x31000]) == data[:4096]
    finally:
        srv_q.close()

    # 3) Puya SONOS (0x856017) 无 4 线引脚 -> Auto 自动降级 2 线并启用 0xA2 两线写；强制 --4line 报错
    srv_puya = MockN20FlashRspServer(
        tx_depth=256,
        rx_depth=256,
        jedec_id=b"\x85\x60\x17",
        support_quad_pins=False,
        sfdp_bytes=sfdp_8m,
    )
    try:
        srv_puya.flash[0:16] = bytes(range(10, 26))
        c, o = run_pty([
            str(CLI_BIN), "--bin", str(payload), "--size=8K", "--flash-addr=0x10000",
            f"--gdb-server={srv_puya.endpoint}",
        ])
        assert c == 0, f"Puya 2-line 0xA2 failed: {c}\n{o}"
        assert "Puya P25Q64H" in o and "2-line(rd=0x3b@25.0MHz,wr=0xa2/2L@" in o, o
        assert srv_puya.ssi_dual_writes > 0 and srv_puya.ssi_dual_3b_reads > 0
        assert bytes(srv_puya.flash[0x10000 : 0x12000]) == data[:8192]

        # 无 4 线引脚时强制 --4line 必须失败退出 (exit=1)
        c4, o4 = run_pty([
            str(CLI_BIN), "--4line", "--bin", str(payload), "--size=4K", "--flash-addr=0x10000",
            f"--gdb-server={srv_puya.endpoint}",
        ])
        assert c4 == 1 and "强制 --4line" in o4, o4
    finally:
        srv_puya.close()

    # 4) 未知国产替代料 ID 0x994017 + 有效 SFDP -> 通过 SFDP 动态识别并完成烧录校验
    srv_unk = MockN20FlashRspServer(
        tx_depth=256,
        rx_depth=256,
        jedec_id=b"\x99\x40\x17",
        support_quad_pins=False,
        sfdp_bytes=sfdp_8m,
    )
    try:
        srv_unk.flash[0:16] = bytes(range(30, 46))
        c, o = run_pty([
            str(CLI_BIN), "--bin", str(payload), "--size=4K", "--flash-addr=0x4000",
            f"--gdb-server={srv_unk.endpoint}",
        ])
        assert c == 0 and "Generic SFDP-994017" in o and "SFDP v1.6" in o, o
        assert bytes(srv_unk.flash[0x4000 : 0x5000]) == data[:4096]
    finally:
        srv_unk.close()

    # 5) SFC 4 线 Auto + 无 4 线时强制 --4line 拦截
    sfdp_2m = make_sample_sfdp(2 * 1024 * 1024, quad_114=True)
    srv_sfc4 = MockN20FlashRspServer(
        sfc_support_quad_pins=True,
        sfc_sfdp_bytes=sfdp_2m,
    )
    try:
        srv_sfc4.sfc_flash[0:16] = bytes(range(2, 18))
        c, o = run_pty([
            str(CLI_BIN), "--sfc", "--bin", str(payload), "--size=16K", "--flash-addr=0x20000",
            f"--gdb-server={srv_sfc4.endpoint}",
        ])
        assert c == 0 and "4-line(rd=0x6b)" in o and "SFDP v1.6" in o and "KB/s [自擦除起" in o, o
        assert srv_sfc4.sfc_sfdp_reads > 0
        assert bytes(srv_sfc4.sfc_flash[0x20000 : 0x24000]) == data[:16384]

        # 关闭 4 线物理引脚：强制 --4line 报错，Auto 自动降级 2-line(rd=0x3b)
        srv_sfc4.sfc_support_quad_pins = False
        c4, o4 = run_pty([
            str(CLI_BIN), "--sfc", "--4line", "--bin", str(payload), "--size=4K", "--flash-addr=0x20000",
            f"--gdb-server={srv_sfc4.endpoint}",
        ])
        assert c4 == 1 and "SFC 强制 --4line" in o4, o4

        c2, o2 = run_pty([
            str(CLI_BIN), "--sfc", "--bin", str(payload), "--size=4K", "--flash-addr=0x24000",
            f"--gdb-server={srv_sfc4.endpoint}",
        ])
        assert c2 == 0 and "2-line(rd=0x3b)" in o2, o2
    finally:
        srv_sfc4.close()

    # 6) --25mhz 无 SYSCTL 固定时钟模式（forbid_sysctl=True 严格断言零 SYSCTL 读写 + APB=25MHz + UART 115200 分频）
    srv_25 = MockN20FlashRspServer(
        tx_depth=256,
        rx_depth=256,
        forbid_sysctl=True,
        sfdp_bytes=sfdp_8m,
    )
    try:
        srv_25.flash[0:16] = bytes(range(50, 66))
        c, o = run_pty([
            str(CLI_BIN), "--25mhz", "--2line", "--uart",
            "--bin", str(payload), "--size=4K", "--flash-addr=0x8000",
            f"--gdb-server={srv_25.endpoint}",
        ])
        assert c == 0, f"--25mhz failed: {c}\n{o}"
        assert srv_25.sysctl_access_count == 0, "在 --25mhz 模式下访问了 SYSCTL！"
        assert "apb=25MHz" in o and "2-line(rd=0x3b@12.5MHz" in o, o
        assert (srv_25.uart_dlh, srv_25.uart_dll, srv_25.uart_regs[0xC0]) == (0, 13, 9)
        assert bytes(srv_25.flash[0x8000 : 0x9000]) == data[:4096]

        # 同时验证 Croft PTY `"25mhz": true` + `"2line": true` 配置启动
        ws = tmp / "ws_croft_25mhz"
        ws.mkdir()
        (ws / ".croft").mkdir()
        (ws / "fw25.bin").write_bytes(b"CROFT-25MHZ-2LINE!")
        readme = ws / "note.txt"
        readme.write_text("croft 25mhz test\n")
        (ws / ".croft" / "launch.json").write_text(json.dumps({
            "version": "0.2.0",
            "configurations": [{
                "name": "Flash 25MHz 2L",
                "type": "write-flash",
                "request": "launch",
                "chip": "n20",
                "25mhz": True,
                "2line": True,
                "gdb-server": srv_25.endpoint,
                "bin": "${workspaceFolder}/fw25.bin",
                "flash-addr": "0xA000",
            }],
        }, indent=2))
        tui = vt.RealCroftPty(str(CROFT_BIN), ws, open_file=readme, rows=32, cols=120, zen=False)
        try:
            tui.pump(0.8)
            tui.send(b"\x1b[15~")
            deadline = time.monotonic() + 20.0
            ok = False
            while time.monotonic() < deadline:
                tui.pump(0.15)
                if "Flashed Flash 25MHz 2L" in tui.screen_text():
                    ok = True
                    break
            assert ok, f"Croft 25mhz 2line 未完成:\n{tui.screen_text()}"
        finally:
            tui.close()
        assert srv_25.sysctl_access_count == 0
        assert bytes(srv_25.flash[0xA000 : 0xA012]) == b"CROFT-25MHZ-2LINE!"
        print("[PASS] SFDP 动态识别 + 4线/2线(0xA2)/1线 + RX_SAMPLE_DLY 窗口中值 + 实时速率 + --25mhz 无 SYSCTL 全部通过")
    finally:
        srv_25.close()


def test_ram_loader_and_optional_uart(tmp: Path) -> None:
    # 1) 默认不传 --uart + RAM Flashloader 开启：零 UART 访问、RAM 烧录 + CRC32 校验 + RAM 高速导出
    srv = MockN20FlashRspServer(tx_depth=256, rx_depth=256, support_ram_stub=True)
    try:
        srv.flash[0:16] = bytes(range(1, 17))
        img = tmp / "ram_fast_100k.bin"
        data = bytes(((i * 41 + (i >> 8) * 19 + 3) & 0xFF) for i in range(100 * 1024))
        img.write_bytes(data)

        c, o = run_pty([
            str(CLI_BIN), "--bin", str(img), "--flash-addr=0x20000",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0, f"RAM loader burn failed: {c}\n{o}"
        assert "RAM加速=开启" in o and "CRC32=" in o and "烧录速率: 总字节 100.00 KB" in o, o
        assert "初始化板端串口" not in o and srv.uart_access_count == 0, "未传 --uart 不应访问 UART 寄存器！"
        assert 0 in srv.ram_stub_ops and 1 in srv.ram_stub_ops and 3 in srv.ram_stub_ops, srv.ram_stub_ops
        assert bytes(srv.flash[0x20000 : 0x20000 + len(data)]) == data

        # --dump-flash 同样走 RAM Flashloader (OP_READ_TO_RAM) 且零 UART 访问
        srv.ram_stub_ops.clear()
        out_dump = tmp / "ram_dump_100k.bin"
        c, o = run_pty([
            str(CLI_BIN), f"--dump-flash={out_dump}", "--flash-addr=0x20000", "--size=100K",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and out_dump.read_bytes() == data, o
        assert "RAM加速=开启" in o and "KB/s [用时 " in o and "导出速率: 总字节 100.00 KB" in o, o
        assert 2 in srv.ram_stub_ops and srv.uart_access_count == 0

        # CROFT_M3_ALLOW_WRITES=0 只读策略下 --dump-flash 不向目标写入 RAM stub
        srv.ram_stub_ops.clear()
        out_ro = tmp / "ro_dump.bin"
        c, o = run_pty(
            [str(CLI_BIN), f"--dump-flash={out_ro}", "--flash-addr=0x20000", "--size=4K", f"--gdb-server={srv.endpoint}"],
            env={"CROFT_M3_ALLOW_WRITES": "0"},
        )
        assert c == 0 and out_ro.read_bytes() == data[:4096] and not srv.ram_stub_ops, o

        # RAM CRC32 异常时回退精确字节定位：写入后将 Flash 保护使写入无效，验证精准报 verify-flash
        srv.ssi_sr1 = 0x68  # 锁定底部 8 KiB
        bad_img = tmp / "bad_ram.bin"
        bad_img.write_bytes(b"DIFF-BYTE-TEST!!" * 16)
        srv.flash[0:256] = b"\xAA" * 256
        c, o = run_pty([
            str(CLI_BIN), "--bin", str(bad_img), "--flash-addr=0",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 1 and "verify-flash" in o and "0x00000000" in o, o

        # 显式传入 --uart 时才初始化板端串口并打印日志
        srv.ssi_sr1 = 0x00
        c, o = run_pty([
            str(CLI_BIN), "--uart", "--bin", str(bad_img), "--flash-addr=0x10000",
            f"--gdb-server={srv.endpoint}",
        ])
        assert c == 0 and "初始化板端串口" in o and srv.uart_access_count > 0, o
        assert "[ssi-flash] finish ok" in srv.uart_tx_log.decode("ascii")
        print("[PASS] RAM Flashloader (烧录/CRC32/失败定位/导出/只读豁免) 与 --uart 可选开关全部通过")
    finally:
        srv.close()


def main() -> None:
    assert CLI_BIN.is_file(), f"请先构建 {CLI_BIN}"
    assert CROFT_BIN.is_file(), f"请先构建 {CROFT_BIN}"
    with tempfile.TemporaryDirectory(prefix="ssi_flash_pty_") as td:
        tmp = Path(td)
        test_cli_non_hardcoded_ssi_clock_uart_and_partial_sectors(tmp)
        test_cli_validation_and_policy(tmp)
        test_croft_pty_write_flash(tmp)
        test_sfc_controller_mode(tmp)
        test_write_protect_cli_and_croft(tmp)
        test_relock_cli_and_croft(tmp)
        test_dump_flash_cli_and_croft(tmp)
        test_high_speed_bulk_dual_and_block_erase(tmp)
        test_sfdp_quad_dual_delay_window_rate_and_25mhz(tmp)
        test_ram_loader_and_optional_uart(tmp)
    print("ALL PTY REGRESSION TESTS PASSED!")


if __name__ == "__main__":
    main()
