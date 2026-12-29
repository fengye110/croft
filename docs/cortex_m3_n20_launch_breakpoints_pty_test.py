#!/usr/bin/env python3
"""真实 PTY 回归：N20 真实 launch.json 的 `"breakpoints"` 配置。

用真实 N20 ELF/源码（只读复制到临时工作区）和与 N20 一致的真实配置
（`stopAtEntry: true`、默认 `loadOnAttach: true`、`"breakpoints":
["rt_hw_board_init", "rt_hw_net_init_nr():10"]`）在真实伪终端里验证：

1. 启动时加载停在入口，`rt_hw_net_init_nr():10` 解析为 `drv_n20.c:291`
   源码断点、`rt_hw_board_init` 解析为函数断点，两个断点都出现在
   BREAKPOINTS 列表并下发 `Z1`；
2. Debug Console 记录配置断点的应用结果；
3. F5 继续命中 `rt_hw_board_init`，点击 BREAKPOINTS 里的函数断点跳到
   `board.c`；
4. Shift+F5 后再次 F5（“再 load”）配置断点仍在 BREAKPOINTS 列表中并重新下发；
5. 点击函数断点行的 `✕` 可从列表移除函数断点。

不会修改 N20 固件树。默认读取 `/root/proj/n20/n20-fw-rt`，可用 `N20_ROOT`
覆盖；先构建最新二进制：

    cargo build --locked --bin croft
    python3 docs/cortex_m3_n20_launch_breakpoints_pty_test.py
"""
from __future__ import annotations

import json
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cortex_m3_debug_pty_test as t  # noqa: E402
import cortex_m3_n20_gports_pty_test as g  # noqa: E402
import vim_pty_test as vt  # noqa: E402

RT_HW_BOARD_INIT = 0x2002C100
RT_HW_NET_INIT_NR_LINE10 = 0x20007020


class HitMock(g.MockN20Server):
    """继续运行即命中 `rt_hw_board_init` 函数入口断点。"""

    def _reply(self, q: str) -> str:
        if q == "c":
            self.pc = RT_HW_BOARD_INIT
            return "T05"
        if q == "s":
            return self._reply("c")
        return super()._reply(q)


def make_real_ws(tmp: Path, endpoint: str) -> Path:
    ws = tmp / "n20"
    ws.mkdir(parents=True, exist_ok=True)
    (ws / ".croft").mkdir(exist_ok=True)
    for rel in [
        "bsp/mucse/libraries/HAL_Drivers/net/ethernet/mucse/drv_n20.c",
        "bsp/mucse/n20/board/board.c",
        "bsp/mucse/n20/applications/main.c",
    ]:
        dst = ws / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes((g.N20_ROOT / rel).read_bytes())
    config = json.loads((g.N20_ROOT / ".croft/launch.json").read_text())
    c0 = config["configurations"][0]
    # 只改测试目标的端点、ELF 路径和源码映射；保留真实配置的
    # stopAtEntry / breakpoints，loadOnAttach 保持缺省（即 true）。
    c0["target"] = endpoint
    c0["program"] = str(g.N20_ELF)
    c0["sourceFileMap"] = {str(g.N20_ROOT): str(ws)}
    (ws / ".croft/launch.json").write_text(json.dumps(config, indent=2))
    return ws


def wait_until(tui: vt.RealCroftPty, pred, label: str, *, timeout: float) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        tui.pump(0.1)
        if pred():
            return
    raise AssertionError(f"{label}\n{tui.screen_text()}")


def wait_paused_entry(tui: vt.RealCroftPty, label: str, *, timeout: float = 30.0) -> None:
    wait_until(
        tui,
        lambda: "Paused (e" in tui.screen_text(),
        label,
        timeout=timeout,
    )


def breakpoint_row(
    tui: vt.RealCroftPty, label: str
) -> tuple[int, int, str] | None:
    """只在 BREAKPOINTS 区段标题之后找带 `● ` 的断点列表行，返回
    (点击标签用的列, 行, 该行文本)。CALL STACK 的栈帧同名行不会被误认。"""
    screen = tui.screen_text()
    lines = screen.splitlines()
    start = next((i for i, line in enumerate(lines) if "BREAKPOINTS" in line), None)
    if start is None:
        return None
    needle = f"● {label}"
    for idx in range(start + 1, len(lines)):
        pos = lines[idx].find(needle)
        if pos >= 0:
            # 点标签文字中间，避开行尾的移除 ✕。
            return pos + len("● ") + 1, idx + 1, lines[idx]
    return None


def wait_breakpoint_row(
    tui: vt.RealCroftPty,
    label: str,
    message: str,
    *,
    timeout: float = 8.0,
) -> tuple[int, int, str]:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        tui.pump(0.1)
        row = breakpoint_row(tui, label)
        if row is not None:
            return row
    raise AssertionError(f"{message}\n{tui.screen_text()}")


def collapse_upper_sections(tui: vt.RealCroftPty) -> None:
    """折叠展开中的 CALL STACK / Registers / Locals / WATCH，让列表进入可视区。"""
    for header in ("CALL STACK", "Registers", "Locals", "WATCH"):
        screen = tui.screen_text()
        for idx, line in enumerate(screen.splitlines(), start=1):
            marker = f"▾ {header}"
            pos = line.find(marker)
            if pos >= 0:
                col = pos + 1
                tui.send(
                    f"\x1b[<0;{col};{idx}M\x1b[<0;{col};{idx}m",
                    settle=0.2,
                )
                break


def main() -> None:
    required = [
        g.N20_ELF,
        g.N20_ROOT / ".croft/launch.json",
        g.N20_ROOT / "bsp/mucse/libraries/HAL_Drivers/net/ethernet/mucse/drv_n20.c",
        g.N20_ROOT / "bsp/mucse/n20/board/board.c",
        g.N20_ROOT / "bsp/mucse/n20/applications/main.c",
    ]
    missing = [str(path) for path in required if not path.is_file()]
    if missing:
        sys.exit(
            "缺少 N20 固件文件（设置 N20_ROOT 指向 n20-fw-rt 仓库）:\n  "
            + "\n  ".join(missing)
        )
    server = HitMock()
    with tempfile.TemporaryDirectory(prefix="croft-n20-launch-bp-") as tmp_str:
        ws = make_real_ws(Path(tmp_str), server.endpoint)
        drv = ws / "bsp/mucse/libraries/HAL_Drivers/net/ethernet/mucse/drv_n20.c"
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=drv,
            zen=False,
            cols=160,
            rows=46,
            env_overrides={"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("drv_n20.c", timeout=6.0)
            t.select_m3_config(tui, "N20 Cortex-M3")
            wait_paused_entry(tui, "N20 真实配置：未停在入口（默认 loadOnAttach + stopAtEntry）")
            # 拉宽侧栏，让 BREAKPOINTS 条目完整显示；退出前恢复原宽度。
            origin_col, _ = t.find_sidebar_splitter(tui)
            t.drag_sidebar(tui, 80)

            # 1) 两个配置断点都出现在 BREAKPOINTS 列表，且下发了对应的 Z1。
            wait_breakpoint_row(
                tui,
                "drv_n20.c:291",
                "N20 真实配置：BREAKPOINTS 未显示 drv_n20.c:291",
            )
            wait_breakpoint_row(
                tui,
                "rt_hw_board_init",
                "N20 真实配置：BREAKPOINTS 未显示函数断点 rt_hw_board_init",
            )
            wait_until(
                tui,
                lambda: any(q == f"Z1,{RT_HW_NET_INIT_NR_LINE10:x},2" for q in server.transcript)
                and any(q == f"Z1,{RT_HW_BOARD_INIT:x},2" for q in server.transcript),
                "N20 真实配置：未下发两个配置断点的 Z1 包",
                timeout=8.0,
            )
            # 2) OUTPUT 的 Debug Console 频道输出配置断点应用结果。
            t.open_output_channel(tui, "Debug Console")
            t.maximize_bottom_panel(tui)
            t.wait_screen(
                tui,
                "breakpoint drv_n20.c:291",
                "N20 真实配置：Debug Console 未报告 drv_n20.c:291",
                timeout=8.0,
            )
            t.wait_screen(
                tui,
                "function breakpoint rt_hw_board_init",
                "N20 真实配置：Debug Console 未报告函数断点",
                timeout=8.0,
            )
            screen = tui.screen_text()
            assert 'config "' not in screen, (
                "N20 真实配置：Debug Console 不应再输出冗长的 config 配置名前缀:\n"
                f"{screen}"
            )
            t.hide_bottom_panel(tui)
            # 焦点回到侧栏/编辑器，再继续执行。
            col = max(30, tui.cols // 2)
            row = max(8, tui.rows // 2)
            tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.25)

            # 3) F5 继续命中 rt_hw_board_init；先点列表里的源码断点切到
            #    drv_n20.c:291，再点 BREAKPOINTS 中的函数断点行（`●` 开头，
            #    不是 CALL STACK 的同名栈帧）跳回 board.c 的 rt_hw_board_init 定义。
            tui.send(t.F5, settle=0.4)
            t.wait_screen(
                tui,
                "Paused (b",
                "N20 真实配置：继续后未命中 rt_hw_board_init",
                timeout=10.0,
            )
            if breakpoint_row(tui, "rt_hw_board_init") is None:
                collapse_upper_sections(tui)
            source_col, source_row, _ = wait_breakpoint_row(
                tui,
                "drv_n20.c:291",
                "N20 真实配置：命中后 BREAKPOINTS 未显示 drv_n20.c:291",
            )
            tui.send(
                f"\x1b[<0;{source_col};{source_row}M\x1b[<0;{source_col};{source_row}m",
                settle=0.4,
            )
            t.wait_screen(
                tui,
                "Ln 291,",
                "N20 真实配置：点击源码断点行未定位到 drv_n20.c:291",
                timeout=8.0,
            )
            func_col, func_row, _ = wait_breakpoint_row(
                tui,
                "rt_hw_board_init",
                "N20 真实配置：未找到列表里的函数断点行",
            )
            tui.send(
                f"\x1b[<0;{func_col};{func_row}M\x1b[<0;{func_col};{func_row}m",
                settle=0.4,
            )
            t.wait_screen(
                tui,
                "Ln 365,",
                "N20 真实配置：点击函数断点列表行未跳到 board.c 的 rt_hw_board_init 定义",
                timeout=8.0,
            )
            t.wait_screen(
                tui,
                "void rt_hw_board_init(void)",
                "N20 真实配置：跳转后未显示 board.c 的函数定义",
                timeout=8.0,
            )

            # 4) Shift+F5 停止后再 F5：断点列表仍在，Z1 重新下发。
            tui.send(t.SHIFT_F5, settle=0.4)
            t.wait_screen(tui, "Debug session stopped", "N20 真实配置：Shift+F5 未停止", timeout=8.0)
            server.transcript.clear()
            tui.send(t.F5, settle=0.4)
            wait_paused_entry(tui, "N20 真实配置：再次启动未停在入口")
            if breakpoint_row(tui, "rt_hw_board_init") is None:
                collapse_upper_sections(tui)
            wait_breakpoint_row(
                tui,
                "drv_n20.c:291",
                "N20 真实配置：再次启动后 BREAKPOINTS 缺少 drv_n20.c:291",
            )
            wait_breakpoint_row(
                tui,
                "rt_hw_board_init",
                "N20 真实配置：再次启动后 BREAKPOINTS 缺少函数断点 rt_hw_board_init",
            )
            wait_until(
                tui,
                lambda: any(q == f"Z1,{RT_HW_NET_INIT_NR_LINE10:x},2" for q in server.transcript)
                and any(q == f"Z1,{RT_HW_BOARD_INIT:x},2" for q in server.transcript),
                "N20 真实配置：再次启动后未重新下发 Z1 断点",
                timeout=8.0,
            )

            # 5) 点击 BREAKPOINTS 中函数断点行的 ✕ 移除函数断点。
            _, func_row, func_line = wait_breakpoint_row(
                tui,
                "rt_hw_board_init",
                "N20 真实配置：移除前未找到函数断点列表行",
            )
            close = func_line.rfind("✕")
            assert close >= 0, f"函数断点行尾没有 ✕:\n{tui.screen_text()}"
            col = close + 1
            tui.send(f"\x1b[<0;{col};{func_row}M\x1b[<0;{col};{func_row}m", settle=0.4)
            t.wait_screen(
                tui,
                "Function breakpoint removed: rt_hw_board_init",
                "N20 真实配置：点击 ✕ 未移除函数断点",
                timeout=8.0,
            )
            wait_until(
                tui,
                lambda: "● rt_hw_board_init" not in tui.screen_text(),
                "N20 真实配置：移除后 BREAKPOINTS 仍显示 rt_hw_board_init",
                timeout=8.0,
            )

            # 仍在暂停态（有 CALL STACK 行）时恢复侧栏原宽度，再停止并退出。
            t.drag_sidebar(tui, origin_col)
            tui.send(t.SHIFT_F5, settle=0.4)
            t.wait_screen(tui, "Debug session stopped", "N20 真实配置：Shift+F5 未停止", timeout=8.0)
            rc = t.quit_tui(tui)
            assert rc == 0, f"N20 真实配置：croft 退出码 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS N20 launch.json 断点 PTY：函数断点/函数相对行显示与下发、"
        "命中、再启动保留、点击跳转与移除"
    )
    print("N20_LAUNCH_BREAKPOINTS_OK")


if __name__ == "__main__":
    main()
