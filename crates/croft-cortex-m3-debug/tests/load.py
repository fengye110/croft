"""loadOnAttach / stopAtEntry / 默认值 / memoryRegions 单位的 DAP 回放测试。

运行：
    python3 crates/croft-cortex-m3-debug/tests/load.py \\
        target/debug/croft debug-adapter cortex-m3 --stdio
"""

import base64
import json
import os
import pathlib
import signal
import socket
import struct
import subprocess
import sys
import threading

HERE = pathlib.Path(__file__).resolve().parent
FW_ELF = HERE / "fw.elf"


def elf_load_segments():
    data = FW_ELF.read_bytes()
    phoff = struct.unpack_from("<I", data, 28)[0]
    phentsize = struct.unpack_from("<H", data, 42)[0]
    phnum = struct.unpack_from("<H", data, 44)[0]
    out = []
    for i in range(phnum):
        off = phoff + i * phentsize
        p_type, p_offset, p_vaddr, _paddr, p_filesz, p_memsz, _flags, _align = (
            struct.unpack_from("<IIIIIIII", data, off)
        )
        if p_type == 1:
            out.append((p_vaddr, data[p_offset : p_offset + p_filesz], p_memsz))
    return out


class LoadBoard:
    """最小 RSP Server：支持 M 写内存、P 写寄存器、m 回读与 g 快照。"""

    def __init__(self):
        self.transcript = []
        self.mem = {}
        self.regs = [0] * 19
        self.regs[13] = 0x20001000
        self.regs[14] = 0x0800002D
        self.regs[15] = 0x08000000
        self.regs[16] = 0x01000000
        self.regs[17] = 0x20001000
        self.regs[18] = 0x20000FE0
        self.listener = socket.socket()
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen()
        self.accepted = threading.Event()
        self.thread = threading.Thread(target=self._serve, daemon=True)
        self.thread.start()

    @property
    def endpoint(self):
        host, port = self.listener.getsockname()
        return f"{host}:{port}"

    def _read(self, addr, length):
        out = bytearray()
        for a in range(addr, addr + length):
            if a == 0xE000ED00:
                out += struct.pack("<I", 0x412FC230)
                break
            out.append(self.mem.get(a, 0))
        if len(out) < length:
            out += b"\x00" * (length - len(out))
        return out.hex()

    def _reply(self, q):
        if q.startswith("qSupported"):
            return "PacketSize=400"
        if q == "?":
            return "S05"
        if q == "g":
            return struct.pack("<19I", *self.regs).hex()
        if q.startswith("m"):
            addr_s, len_s = q[1:].split(",")
            return self._read(int(addr_s, 16), int(len_s, 16))
        if q.startswith("M"):
            addr_s, rest = q[1:].split(",", 1)
            len_s, hex_data = rest.split(":", 1)
            addr, n = int(addr_s, 16), int(len_s, 16)
            data = bytes.fromhex(hex_data)
            assert len(data) == n, (q[:40], len(data), n)
            for i, b in enumerate(data):
                self.mem[addr + i] = b
            return "OK"
        if q.startswith("P"):
            eq = q.index("=")
            idx = int(q[1:eq], 16)
            data = bytes.fromhex(q[eq + 1 :])
            assert len(data) == 4 and idx < len(self.regs), q
            self.regs[idx] = int.from_bytes(data, "little")
            return "OK"
        if q in ("c", "s"):
            return "T05thread:1;"
        if q.startswith(("Z", "z", "D")):
            return "OK"
        if q.startswith("qRcmd,"):
            return "OK"
        raise AssertionError(q)

    def _serve(self):
        try:
            conn, _ = self.listener.accept()
        except OSError:
            return
        self.accepted.set()
        with conn:
            conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            f = conn.makefile("rb")
            while True:
                b = f.read(1)
                if not b:
                    return
                if b == b"+":
                    continue
                assert b == b"$", b
                raw = bytearray()
                while True:
                    ch = f.read(1)
                    if ch == b"#":
                        break
                    assert ch
                    raw.extend(ch)
                assert int(f.read(2), 16) == sum(raw) % 256
                q = raw.decode()
                self.transcript.append(q)
                payload = self._reply(q).encode()
                conn.sendall(b"+" + b"$" + payload + b"#" + f"{sum(payload) % 256:02x}".encode())
                if q == "D":
                    return

    def close(self):
        try:
            self.listener.close()
        except OSError:
            pass


def start_adapter(writes_env):
    env = os.environ.copy()
    env.pop("CROFT_M3_ALLOW_WRITES", None)
    if writes_env is not None:
        env["CROFT_M3_ALLOW_WRITES"] = writes_env
    return subprocess.Popen(
        sys.argv[1:] or ["target/debug/croft-cortex-m3-debug"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        env=env,
    )


class Client:
    def __init__(self, writes_env=None):
        self.proc = start_adapter(writes_env)
        self.seq = 0
        self.outputs = []

    def send(self, cmd, **args):
        self.seq += 1
        data = json.dumps(
            {"type": "request", "seq": self.seq, "command": cmd, "arguments": args}
        ).encode()
        self.proc.stdin.write(f"Content-Length: {len(data)}\r\n\r\n".encode() + data)
        self.proc.stdin.flush()

    def recv(self, event=None, success=True):
        while True:
            header = self.proc.stdout.readline()
            assert header.startswith(b"Content-Length:"), header
            assert self.proc.stdout.readline() in (b"\r\n", b"\n")
            msg = json.loads(self.proc.stdout.read(int(header.split(b":")[1])))
            # attach 期间的操作日志以 DAP output 事件发出；等非 output 帧
            # 时跳过并收集它们，供日志内容断言使用。
            if event != "output" and msg.get("event") == "output":
                self.outputs.append(msg.get("body", {}).get("output", ""))
                continue
            if event is not None:
                assert msg.get("event") == event, msg
                return msg.get("body", {})
            assert msg.get("success") == success, msg
            return msg.get("body", {}) if success else msg

    def attach_args(self, endpoint, *, memory_regions=None, program=FW_ELF, **extra):
        args = {
            "program": str(program),
            "target": endpoint,
            "registerProfile": "m3-lab-v1",
            "sourceFileMap": {"/fixture": str(HERE)},
        }
        if memory_regions is not None:
            args["memoryRegions"] = memory_regions
        args.update(extra)
        return args

    def finish_disconnect(self):
        self.send("disconnect")
        self.recv()
        self.recv("terminated")
        assert self.proc.wait(timeout=3) == 0


def check_written_segments(board):
    expected = {}
    for addr, data, _memsz in elf_load_segments():
        for i, b in enumerate(data):
            expected[addr + i] = b
    assert expected, "fw.elf 没有可加载段"
    for addr, b in expected.items():
        assert board.mem.get(addr) == b, f"ELF 段写入不匹配 at {addr:#x}"


def run_load_case(label, *, load_on_attach=None, memory_regions=None, stop_at_entry=None):
    board = LoadBoard()
    cli = Client()
    try:
        cli.send("initialize")
        init = cli.recv()
        assert init.get("supportsWriteMemoryRequest") is True, init
        extra = {}
        if load_on_attach is not None:
            extra["loadOnAttach"] = load_on_attach
        if stop_at_entry is not None:
            extra["stopAtEntry"] = stop_at_entry
        cli.send(
            "attach",
            **cli.attach_args(board.endpoint, memory_regions=memory_regions, **extra),
        )
        cli.recv("initialized")
        attach_logs = "".join(cli.outputs)
        assert f"[gdb] connecting to {board.endpoint}" in attach_logs, attach_logs
        assert f"[gdb] connected to {board.endpoint}" in attach_logs, attach_logs
        assert "[elf] loading " in attach_logs, attach_logs
        assert "[elf] entry=" in attach_logs and "[elf] segments:" in attach_logs, attach_logs
        assert "[m3] target halted:" in attach_logs, attach_logs
        if load_on_attach is False:
            assert "[load] loadOnAttach=false" in attach_logs, attach_logs
            assert "[load] set PC" not in attach_logs, attach_logs
        else:
            assert "[load] writing " in attach_logs, attach_logs
            assert "[load] readback verified" in attach_logs, attach_logs
            assert "[load] set PC = 0x08000018" in attach_logs, attach_logs
        cli.send("configurationDone")
        cli.recv()
        cli.recv()
        if stop_at_entry is False and load_on_attach is not False:
            cli.recv("continued")
        cli.recv("stopped")
        assert board.accepted.is_set(), "adapter 未连接模拟 Server"
        items = board.transcript
        if load_on_attach is False:
            assert not any(q.startswith(("M", "P")) for q in items), items
            assert not any(q in ("c", "s") for q in items), items
            print(f"PASS loadOnAttach=false（{label}）：未加载也未执行指令")
            cli.finish_disconnect()
            return
        check_written_segments(board)
        assert "Pf=18000008" in items, "未把 PC 停在 ELF 入口"
        assert all(not q.startswith("Pd=") for q in items), "无向量表时不应写 SP"
        if stop_at_entry is False:
            assert "c" in items, "stopAtEntry=false 未发送继续运行命令"
            print(f"PASS stopAtEntry=false（{label}）：自动继续运行")
        else:
            assert not any(q in ("c", "s") for q in items), "stopAtEntry=true 时不应执行指令"
            print(f"PASS loadOnAttach 默认/显式加载（{label}）：停在入口且未执行指令")
        assert board.regs[15] == 0x08000018, hex(board.regs[15])
        if memory_regions is not None:
            # start 下划线 + 单位解析通过后，默认 allowMemoryWrite=true 写普通 RAM 可用。
            payload = b"\x44\x33\x22\x11"
            cli.send(
                "writeMemory",
                memoryReference="0x20000100",
                data=base64.b64encode(payload).decode(),
            )
            body = cli.recv()
            assert body.get("bytesWritten") == 4, body
            assert "M20000100,4:44332211" in board.transcript, board.transcript[-5:]
        cli.finish_disconnect()
    finally:
        cli.proc.kill()
        board.close()


def run_initial_sp_case():
    """带 Cortex-M 向量表的 ELF：写出初始 SP，并在日志中记录 SP/PC 设置。"""
    board = LoadBoard()
    cli = Client()
    try:
        cli.send("initialize")
        cli.recv()
        cli.send(
            "attach",
            **cli.attach_args(
                board.endpoint,
                program=HERE / "emulated.elf",
                memory_regions=[
                    {"kind": "ram", "start": "0", "length": "0x1000", "executable": True},
                    {"kind": "ram", "start": "0x20000000", "length": "0x10000"},
                ],
            ),
        )
        cli.recv("initialized")
        logs = "".join(cli.outputs)
        assert "[load] set SP = 0x20004000" in logs, logs
        assert "[load] set PC = 0x00000100 (ELF entry 0x00000101)" in logs, logs
        cli.send("configurationDone")
        cli.recv()
        cli.recv()
        cli.recv("stopped")
        assert "Pd=00400020" in board.transcript, board.transcript
        assert board.regs[13] == 0x20004000, hex(board.regs[13])
        cli.finish_disconnect()
        print("PASS loadOnAttach 向量表 ELF：写初始 SP 并记录 SP/PC 日志")
    finally:
        cli.proc.kill()
        board.close()


def run_refuse_case(label, *, writes_env=None, extra=None, expected=""):
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    listener.settimeout(0.2)
    endpoint = "127.0.0.1:%d" % listener.getsockname()[1]
    cli = Client(writes_env=writes_env)
    try:
        cli.send("initialize")
        cli.recv()
        cli.send("attach", **cli.attach_args(endpoint, **(extra or {})))
        msg = cli.recv(success=False)
        assert expected in msg.get("message", ""), msg
        try:
            conn, _ = listener.accept()
            conn.close()
            raise AssertionError("非法配置时不应连接 Server")
        except socket.timeout:
            pass
        cli.finish_disconnect()
        print(f"PASS 拒绝（{label}）：{expected}")
    finally:
        cli.proc.kill()
        listener.close()


if __name__ == "__main__":
    signal.alarm(45)
    run_load_case("缺省 memoryRegions 默认范围")
    run_load_case(
        "显式 memoryRegions start 下划线/单位",
        memory_regions=[
            {"kind": "ram", "start": "0x1_0000", "length": "256KB", "executable": True},
            {"kind": "ram", "start": "0x0800_0000", "length": "256k", "executable": True},
            {"kind": "ram", "start": "0x2000_0000", "length": "8KB", "executable": False},
        ],
    )
    run_load_case("显式关闭 loadOnAttach", load_on_attach=False)
    run_load_case(
        "loadOnAttach=false 且 stopAtEntry=false 不自动继续",
        load_on_attach=False,
        stop_at_entry=False,
    )
    run_load_case("stopAtEntry=false", stop_at_entry=False)
    run_initial_sp_case()
    run_refuse_case(
        "显式 allowMemoryWrite=false",
        extra={"allowMemoryWrite": False},
        expected="loadOnAttach requires allowMemoryWrite",
    )
    run_refuse_case(
        "CROFT_M3_ALLOW_WRITES=0",
        writes_env="0",
        expected="CROFT_M3_ALLOW_WRITES=0",
    )
    run_refuse_case(
        "显式 allowMemoryWrite=true 但 CROFT_M3_ALLOW_WRITES=0",
        writes_env="0",
        extra={"loadOnAttach": False, "allowMemoryWrite": True},
        expected="allowMemoryWrite requires target writes",
    )
    print("M3_LOAD_TESTS_OK")
