#!/usr/bin/env python3
"""F38 远程 ELF 自动/手动更新机制（croft update & .croft.build & 更新弹窗）真实 PTY 回归测试。

使用本地 Python HTTP 服务器（完整支持 Range 206/Content-Range 与全量 200 GET）与基于
当前最新编译 `croft` 二进制拷贝修补 `.croft.build` 时间戳的真实可执行 ELF，完整验证：
1. CLI `croft update --check`：
   - 同时间/旧版远端 ELF：仅发起 4 次小 Range 请求（无全量 GET），输出 `no update`，退出码 0；
   - 新版（+3600s）远端 ELF：仅发起 4 次小 Range 请求，输出 `update available`，退出码 0；
   - 忽略 Range 直接返回 200 的服务端：拒绝下载，输出 `remote unavailable`，退出码 0；
2. CLI `croft update` 原地原子替换：
   - 将临时副本 `tmp_croft` 原地替换为新版 ELF，再次 `tmp_croft update --check` 显示 `no update`；
3. TUI 真实 PTY 更新弹窗全流程：
   - `CROFT_UPDATE_CHECK_DELAY_SECS=1` + 新版远端 ELF：自动触发更新提示卡片，校验版本文案并点击 `Ignore` 关闭；
   - 同版远端 ELF + 命令面板 `Update`：弹出 `No Update` 卡片并点击 `Ignore` 关闭；
   - 不可达远端 + 命令面板 `Update`：弹出 `Update Check Failed` 卡片并点击 `Ignore` 关闭。

用法：
    cargo build --bin croft
    python3 docs/remote_elf_update_pty_test.py
"""

from __future__ import annotations

import datetime
import http.server
import os
import shutil
import socketserver
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_P = b"\x10"
ENTER = b"\r"
MAGIC = b"CROFTMET"
UNIX_OFFSET = 12
UTC_OFFSET = 20
UTC_LEN = 20


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def sgr_click(col: int, row: int) -> bytes:
    return f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m".encode()


def find_text_cell(screen: str, needle: str) -> tuple[int, int]:
    for y, line in enumerate(screen.splitlines()):
        x = line.find(needle)
        if x >= 0:
            return x + 1, y + 1
    raise AssertionError(f"{needle!r} 未找到:\n{screen}")


def find_croft_build_section_offset(data: bytearray) -> int:
    """按 ELF64 节头表精确定位 `.croft.build` 节的文件偏移，避免误命中 .rodata 里的 MAGIC 常量。"""
    assert data[:4] == b"\x7fELF" and data[4] == 2 and data[5] == 1, "期望 64 位小端 ELF"
    e_shoff = struct.unpack_from("<Q", data, 40)[0]
    e_shentsize, e_shnum, e_shstrndx = struct.unpack_from("<HHH", data, 58)
    shstr_off, shstr_size = struct.unpack_from("<QQ", data, e_shoff + e_shstrndx * e_shentsize + 24)
    shstr = bytes(data[shstr_off : shstr_off + shstr_size])
    for i in range(e_shnum):
        ent = e_shoff + i * e_shentsize
        sh_name = struct.unpack_from("<I", data, ent)[0]
        end = shstr.index(0, sh_name)
        name = shstr[sh_name:end].decode("utf-8", errors="ignore")
        if name == ".croft.build":
            sh_offset = struct.unpack_from("<Q", data, ent + 24)[0]
            return sh_offset
    raise AssertionError("ELF 中未找到 .croft.build 节")


def patch_croft_build_time(src_bin: Path, dst_bin: Path, delta_secs: int) -> int:
    """拷贝真实 ELF 并仅修改 `.croft.build` 节中的时间戳与 UTC 字符串，保持可执行。"""
    data = bytearray(src_bin.read_bytes())
    idx = find_croft_build_section_offset(data)
    assert bytes(data[idx : idx + 8]) == MAGIC, "节头魔数不匹配"
    ver = struct.unpack_from("<I", data, idx + 8)[0]
    assert ver == 1, f"非预期格式版本: {ver}"
    old_secs = struct.unpack_from("<Q", data, idx + UNIX_OFFSET)[0]
    new_secs = old_secs + delta_secs
    utc_str = datetime.datetime.fromtimestamp(
        new_secs, tz=datetime.timezone.utc
    ).strftime("%Y-%m-%dT%H:%M:%SZ").encode("ascii")
    assert len(utc_str) == UTC_LEN
    struct.pack_into("<Q", data, idx + UNIX_OFFSET, new_secs)
    data[idx + UTC_OFFSET : idx + UTC_OFFSET + UTC_LEN] = utc_str
    dst_bin.write_bytes(data)
    dst_bin.chmod(0o755)
    return new_secs


class RangeElfServer:
    """本地测试 HTTP 服务器，记录 Range 与全量 GET 计数，支持动态切换被服务的 ELF。"""

    def __init__(self) -> None:
        self.payload: bytes = b""
        self.ignore_range: bool = False
        self.range_requests: int = 0
        self.full_requests: int = 0
        parent = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, fmt: str, *args) -> None:
                pass

            def do_GET(self) -> None:
                body = parent.payload
                total = len(body)
                rng = self.headers.get("Range")
                if rng and not parent.ignore_range:
                    parent.range_requests += 1
                    assert rng.startswith("bytes="), f"unexpected Range: {rng}"
                    start_s, end_s = rng[len("bytes=") :].split("-", 1)
                    start = int(start_s)
                    end = int(end_s)
                    chunk = body[start : end + 1]
                    self.send_response(206)
                    self.send_header("Content-Range", f"bytes {start}-{end}/{total}")
                    self.send_header("Content-Length", str(len(chunk)))
                    self.end_headers()
                    self.wfile.write(chunk)
                else:
                    parent.full_requests += 1
                    self.send_response(200)
                    self.send_header("Content-Length", str(total))
                    self.end_headers()
                    self.wfile.write(body)

        self._httpd = socketserver.TCPServer(("127.0.0.1", 0), Handler)
        self.port = self._httpd.server_address[1]
        self.url = f"http://127.0.0.1:{self.port}/croft"
        self._thread = threading.Thread(target=self._httpd.serve_forever, daemon=True)
        self._thread.start()

    def reset_counts(self) -> None:
        self.range_requests = 0
        self.full_requests = 0

    def close(self) -> None:
        self._httpd.shutdown()
        self._httpd.server_close()


def run_cli_update_tests(croft_bin: Path, root: Path, srv: RangeElfServer) -> None:
    same_elf = root / "croft_same"
    newer_elf = root / "croft_newer"
    target_elf = root / "croft_target"
    shutil.copy2(croft_bin, same_elf)
    shutil.copy2(croft_bin, target_elf)
    target_elf.chmod(0o755)
    patch_croft_build_time(croft_bin, newer_elf, 3600)

    # 1a) 同版本 --check：仅发 4 个 Range 请求，无全量 GET
    srv.payload = same_elf.read_bytes()
    srv.ignore_range = False
    srv.reset_counts()
    r = subprocess.run(
        [str(target_elf), "update", "--check", "--url", srv.url],
        capture_output=True,
        text=True,
        check=True,
    )
    assert "no update: remote build is not newer than local" in r.stdout, r.stdout
    assert "(+08:00)" in r.stdout, f"应以北京时间展示: {r.stdout}"
    assert srv.range_requests == 4 and srv.full_requests == 0, (
        f"期望 4 次 Range + 0 次全量，实际 range={srv.range_requests}, full={srv.full_requests}"
    )

    # 1b) 新版本 --check：仅发 4 个 Range 请求，报告 update available
    srv.payload = newer_elf.read_bytes()
    srv.reset_counts()
    r = subprocess.run(
        [str(target_elf), "update", "--check", "--url", srv.url],
        capture_output=True,
        text=True,
        check=True,
    )
    assert "update available: remote build is newer" in r.stdout, r.stdout
    assert srv.range_requests == 4 and srv.full_requests == 0

    # 1c) 服务端忽略 Range 返回 200：拒绝整包下载，正常退出码 0
    srv.ignore_range = True
    srv.reset_counts()
    r = subprocess.run(
        [str(target_elf), "update", "--check", "--url", srv.url],
        capture_output=True,
        text=True,
        check=True,
    )
    assert "remote unavailable" in r.stdout and "HTTP 200" in r.stdout, r.stdout
    srv.ignore_range = False

    # 1d) 真实原地原子替换：更新 target_elf 后再次 --check 变为 no update
    srv.payload = newer_elf.read_bytes()
    srv.reset_counts()
    r = subprocess.run(
        [str(target_elf), "update", "--url", srv.url],
        capture_output=True,
        text=True,
        check=True,
    )
    assert "updated " in r.stdout and "re-run croft" in r.stdout, r.stdout
    assert srv.range_requests == 4 and srv.full_requests == 1, (
        f"更新应执行 4 次 Range + 1 次全量下载，实际 range={srv.range_requests}, full={srv.full_requests}"
    )
    r2 = subprocess.run(
        [str(target_elf), "update", "--check", "--url", srv.url],
        capture_output=True,
        text=True,
        check=True,
    )
    assert "no update: remote build is not newer than local" in r2.stdout, r2.stdout
    print("  CLI croft update (--check / 200 reject / atomic self-replace): ok")


def run_tui_update_card_tests(croft_bin: Path, root: Path, srv: RangeElfServer) -> None:
    ws = root / "ws"
    ws.mkdir()
    (ws / "hello.txt").write_text("hello update\n")
    same_elf = root / "croft_same"
    newer_elf = root / "croft_newer"

    # 2a) 启动延迟检查（缩短为 1 秒）自动发现新版 ELF 弹出更新卡片并点击 Ignore 关闭
    srv.payload = newer_elf.read_bytes()
    srv.ignore_range = False
    srv.reset_counts()
    tui = vt.RealCroftPty(
        str(croft_bin),
        ws,
        open_file=ws / "hello.txt",
        cols=130,
        rows=30,
        env_overrides={
            "CROFT_UPDATE_URL": srv.url,
            "CROFT_UPDATE_CHECK_DELAY_SECS": "1",
        },
    )
    try:
        tui.wait_ready("NORMAL", timeout=8.0)
        screen = wait_for(
            tui,
            lambda s: "Ignore" in s and ("Update" in s and "available" in s.lower() or "New" in s or "croft" in s and "Ignore" in s),
            "启动 1 秒后自动弹出新版远程 ELF 更新卡片",
            timeout=10.0,
        )
        assert srv.range_requests == 4 and srv.full_requests == 0, (
            f"自动检查应仅发 4 次 Range，实际 range={srv.range_requests}, full={srv.full_requests}"
        )
        ix, iy = find_text_cell(screen, "Ignore")
        tui.send(sgr_click(ix, iy), settle=0.30)
        wait_for(tui, lambda s: "Ignore" not in s, "点击 Ignore 关闭新版本更新卡片")

        # 2b) 切回同版本 ELF，通过命令面板执行 Update -> 弹出 No Update 卡片
        srv.payload = same_elf.read_bytes()
        tui.send(CTRL_P, settle=0.25)
        tui.wait_contains("Search files by name")
        tui.send(">Update", settle=0.35)
        wait_for(tui, lambda s: "Update" in s, "命令面板列出 Update")
        tui.send(ENTER, settle=0.45)
        screen = wait_for(
            tui,
            lambda s: "No Update" in s and "Ignore" in s,
            "同版本手动检查弹出 No Update 卡片",
            timeout=8.0,
        )
        ix, iy = find_text_cell(screen, "Ignore")
        tui.send(sgr_click(ix, iy), settle=0.30)
        wait_for(tui, lambda s: "No Update" not in s, "点击 Ignore 关闭 No Update 卡片")

        # 2c) 服务端拒绝 Range（HTTP 200），通过命令面板再次执行 Update -> 弹出 Update Check Failed
        srv.ignore_range = True
        tui.send(CTRL_P, settle=0.25)
        tui.wait_contains("Search files by name")
        tui.send(">Update", settle=0.35)
        tui.send(ENTER, settle=0.45)
        screen = wait_for(
            tui,
            lambda s: "Update Check Failed" in s and "Ignore" in s,
            "异常远端手动检查弹出 Update Check Failed 卡片",
            timeout=8.0,
        )
        ix, iy = find_text_cell(screen, "Ignore")
        tui.send(sgr_click(ix, iy), settle=0.30)
        wait_for(tui, lambda s: "Update Check Failed" not in s, "点击 Ignore 关闭失败卡片")

        rc = tui.quit_and_wait(timeout=5.0)
        assert rc == 0, f"croft exited with {rc}"
    finally:
        tui.close()
    print("  TUI auto-offer / manual No Update / Update Check Failed cards: ok")


def main() -> None:
    croft_bin = Path(vt.find_croft_bin())
    print("F38 Remote ELF update (croft update & TUI cards) Real PTY test...")
    srv = RangeElfServer()
    try:
        with tempfile.TemporaryDirectory(prefix="croft-f38-update-") as root_str:
            root = Path(root_str)
            run_cli_update_tests(croft_bin, root, srv)
            run_tui_update_card_tests(croft_bin, root, srv)
    finally:
        srv.close()
    print("REMOTE ELF UPDATE REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
