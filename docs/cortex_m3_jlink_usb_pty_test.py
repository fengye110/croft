#!/usr/bin/env python3
"""真实 PTY 回归：Cortex-M3 J-Link USB 后端缺省值与 TCP 保持一致。

需要本机唯一 SEGGER J-Link USB 探针与 N20 板卡（默认读取
`/root/proj/n20/n20-fw-rt`，可用 `N20_ROOT` 覆盖）以及最新构建的
`croft`（默认特性已启用 `cortex-m3-debug` 与 `jlink-usb`）：

    cargo build --bin croft
    python3 docs/cortex_m3_jlink_usb_pty_test.py

用例：
1. `allowMemoryWrite: false` 且不写 `loadOnAttach`：缺省 `loadOnAttach`
   为 true，与 TCP 一致，应在连接 USB 前报
   `loadOnAttach requires allowMemoryWrite`；
2. 仅配置 `jlink: true`（不写 `loadOnAttach`/`allowMemoryWrite`/
   `stopAtEntry`/`memoryRegions`/`breakpointMode`）：应连接唯一 J-Link，
   使用默认 `memoryRegions` `[0, 0x28100000)` 加载 ELF、回读校验并停在
   ELF 入口（状态栏 `Paused (entry)`），Debug Console 可见默认内存区间、
   USB 连接与加载日志。
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cortex_m3_debug_pty_test as t  # noqa: E402
import vim_pty_test as vt  # noqa: E402

N20_ROOT = Path(os.environ.get("N20_ROOT", "/root/proj/n20/n20-fw-rt"))
N20_ELF = N20_ROOT / "bsp/mucse/n20/rt-thread.elf"
CONFIG_NAME = "Cortex-M3 Firmware"


def make_workspace(tmp: Path, *, allow_memory_write: bool | None = None) -> Path:
    ws = tmp / "usb-defaults"
    (ws / ".croft").mkdir(parents=True)
    (ws / "fw.c").write_text("int main(void) { return 0; }\n")
    c0 = {
        "name": CONFIG_NAME,
        "type": "cortex-m3",
        "request": "attach",
        "program": str(N20_ELF),
        "jlink": True,
    }
    if allow_memory_write is not None:
        c0["allowMemoryWrite"] = allow_memory_write
    (ws / ".croft/launch.json").write_text(
        json.dumps({"version": "0.2.0", "configurations": [c0]}, indent=2)
    )
    return ws


def start_debug(ws: Path) -> vt.RealCroftPty:
    tui = vt.RealCroftPty(
        vt.find_croft_bin(),
        ws,
        open_file=ws / "fw.c",
        zen=False,
        cols=160,
        rows=44,
        env_overrides={
            "LANG": "C.UTF-8",
            "LC_ALL": "C.UTF-8",
            "LC_MESSAGES": "C.UTF-8",
            "CROFT_M3_ALLOW_WRITES": None,
        },
    )
    tui.wait_ready("NORMAL", timeout=10.0)
    tui.wait_contains("fw.c", timeout=6.0)
    t.select_m3_config(tui, CONFIG_NAME)
    return tui


def check_reject_default_load() -> None:
    """缺省 loadOnAttach=true 与 allowMemoryWrite=false 冲突，连接前拒绝。"""
    with tempfile.TemporaryDirectory(prefix="croft-usb-default-reject-") as tmp:
        ws = make_workspace(Path(tmp), allow_memory_write=False)
        tui = start_debug(ws)
        try:
            t.wait_screen(
                tui,
                "loadOnAttach requires allowMemoryWrite",
                "允许写为 false 时缺省 loadOnAttach 应连接前拒绝",
                timeout=15.0,
            )
            assert "Attached:" not in tui.screen_text(), (
                "连接前拒绝时不应显示 Attached:\n" + tui.screen_text()
            )
            rc = t.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print("PASS USB 缺省：allowMemoryWrite=false 与缺省 loadOnAttach=true 连接前冲突")


def check_default_success() -> None:
    """仅 jlink: true 时按 TCP 同样的缺省值加载 ELF 并停在入口。"""
    with tempfile.TemporaryDirectory(prefix="croft-usb-defaults-") as tmp:
        ws = make_workspace(Path(tmp))
        tui = start_debug(ws)
        try:
            t.wait_screen(
                tui,
                f"Attached: {CONFIG_NAME}",
                "USB attach 成功",
                timeout=240.0,
            )
            t.wait_screen(
                tui,
                "Paused (e",
                "缺省 loadOnAttach 加载后停在入口",
                timeout=120.0,
            )
            t.open_output_channel(tui, "Debug Console")
            t.maximize_bottom_panel(tui)
            screen = tui.screen_text()
            for needle in [
                "[m3] memory regions: 0x00000000..0x28100000 ram exec",
                "[usb] connected",
                "[load] writing",
                "[load] readback verified",
                "[load] set PC =",
            ]:
                assert needle in screen, f"Debug Console 缺少 {needle!r}:\n{screen}"
            t.hide_bottom_panel(tui)
            tui.send(t.SHIFT_F5, settle=0.4)
            t.wait_screen(tui, "Debug session stopped", "Shift+F5 未停止调试", timeout=10.0)
            rc = t.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print("PASS USB 缺省：默认内存区间加载 ELF、回读校验并停在入口")


def main() -> None:
    if not N20_ELF.is_file():
        raise SystemExit(f"找不到 N20 ELF：{N20_ELF}（可用 N20_ROOT 指定工程根目录）")
    check_reject_default_load()
    check_default_success()
    print("CORTEX_M3_JLINK_USB_DEFAULTS_OK")


if __name__ == "__main__":
    main()
