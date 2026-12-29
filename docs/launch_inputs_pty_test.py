#!/usr/bin/env python3
"""真实 PTY 端到端测试：launch.json 的 `$(getstring ...)` / `$(choice ...)`
用户输入页面。

覆盖：
1. 同一配置里的 getstring 与 choice 指令收集到同一个 `Launch Inputs` 页面；
   getstring 预填默认值并整段选中，输入替换默认值；Tab 切到 choice，方向键
   切换选项，Enter 提交后配置字符串按空格拆分并原样传给被调试程序。
2. `timeout` 到期自动采用默认值：getstring 的 `default`、choice 未写 default
   时的第一项；全部字段超时后页面自动提交并继续启动调试。
3. Esc 取消输入页面：关闭页面且不启动调试，不报错。

前提：Linux 系统的 PATH 中有 `gcc` 与真实 `gdb`（允许 ptrace）。
"""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402
import gdb_debug_pty_test as gdb  # noqa: E402

SOURCE = """#include <stdio.h>

int main(int argc, char **argv) {
    printf("argc=%d", argc);
    for (int i = 1; i < argc; ++i) {
        printf(" arg%d=%s", i, argv[i]);
    }
    printf("\\n");
    return 0;
}
"""


def write_workspace(root: Path, configs: list[dict]) -> Path:
    src = root / "main.c"
    src.write_text(SOURCE)
    (root / "build").mkdir()
    subprocess.run(
        ["gcc", "-g", "-O0", "-no-pie", str(src), "-o", str(root / "build/app")],
        check=True,
    )
    (root / ".croft").mkdir()
    (root / ".croft/launch.json").write_text(
        json.dumps({"version": "0.2.0", "configurations": configs}, indent=2)
    )
    return src


def run_form_and_timeout_scenario() -> None:
    with tempfile.TemporaryDirectory(prefix="croft-launch-inputs-pty-") as tmp_str:
        ws = Path(tmp_str)
        src = write_workspace(
            ws,
            [
                {
                    "name": "Directives form",
                    "type": "gdb",
                    "request": "launch",
                    "program": "${workspaceFolder}/build/app",
                    "cwd": "${workspaceFolder}",
                    "args": '-l $(getstring "serial" default="11") '
                    '$(choice "mode" "opt1 | opt2 | opt3")',
                    "stopOnEntry": False,
                },
                {
                    "name": "Directives timeout",
                    "type": "gdb",
                    "request": "launch",
                    "program": "${workspaceFolder}/build/app",
                    "cwd": "${workspaceFolder}",
                    "args": '$(getstring "token" timeout=1 default="auto11") '
                    '$(choice "mode" "fast | safe" timeout=1)',
                    "stopOnEntry": False,
                },
            ],
        )
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=src,
            zen=False,
            cols=160,
            rows=46,
            env_overrides=gdb.env_overrides(),
        )
        try:
            gdb.wait_pty_ready(tui, "main.c")

            # 1) 两个指令在同一页面；输入 22 替换默认 11，Tab 后选 opt2，Enter
            #    提交，程序收到 -l 22 opt2。
            gdb.select_config(tui, "Directives form")
            gdb.wait_screen(tui, "Launch Inputs", "输入页面未打开")
            gdb.wait_screen(tui, "serial", "输入页面未显示 getstring 提示 serial")
            gdb.wait_screen(tui, "mode", "输入页面未显示 choice 提示 mode")
            gdb.wait_screen(tui, "opt1", "输入页面未显示 choice 选项 opt1")
            gdb.wait_screen(tui, "opt3", "输入页面未显示 choice 选项 opt3")

            # 默认值 11 打开时整段选中，输入 22 应整体替换为 22。
            gdb.send_text(tui, "22")
            gdb.wait_screen(tui, "› serial", "输入后 serial 提示行应保持聚焦")
            # 真实终端按键编码：Down 切到 choice，End/Home 选首尾，数字键直接
            # 选，Space 切下一项，Left 回上一项，Up 回文本，Tab 再回 choice。
            tui.send(b"\x1b[B", settle=0.25)
            gdb.wait_screen(tui, "› mode", "Down 未把焦点切到 choice 字段")
            tui.send(b"\x1b[F", settle=0.25)
            gdb.wait_screen(tui, "‹opt3›", "End 未选中最后一项 opt3")
            tui.send(b"\x1b[H", settle=0.25)
            gdb.wait_screen(tui, "‹opt1›", "Home 未选中第一项 opt1")
            tui.send(b"2", settle=0.25)
            gdb.wait_screen(tui, "‹opt2›", "数字键 2 未选中第二项 opt2")
            tui.send(b" ", settle=0.25)
            gdb.wait_screen(tui, "‹opt3›", "Space 未切到下一项 opt3")
            tui.send(b"\x1b[D", settle=0.25)
            gdb.wait_screen(tui, "‹opt2›", "Left 未回到 opt2")
            tui.send(b"\x1b[A", settle=0.25)
            gdb.wait_screen(tui, "› serial", "Up 未把焦点切回 serial")
            tui.send(b"\t", settle=0.25)
            gdb.wait_screen(tui, "› mode", "Tab 未把焦点切回 choice 字段")
            tui.send(b"\r", settle=0.4)
            gdb.wait_screen(tui, "Debug session ended", "提交后调试未运行结束", timeout=15.0)
            gdb.open_output_channel(tui, "Debug Console")
            gdb.wait_screen(tui, "argc=4", "程序未收到 3 个启动参数（argc=4）", timeout=8.0)
            gdb.wait_screen(tui, "arg1=-l", "程序未收到参数 -l", timeout=5.0)
            gdb.wait_screen(tui, "arg2=22", "程序未收到输入的 22", timeout=5.0)
            gdb.wait_screen(tui, "arg3=opt2", "程序未收到选择的 opt2", timeout=5.0)

            # 2) 两个字段都有 timeout=1：不按任何键，页面到期自动采用默认值
            #    （getstring 的 default=auto11，choice 无 default 取第一项
            #    fast）并自动提交启动。
            gdb.select_config(tui, "Directives timeout")
            gdb.wait_screen(tui, "Launch Inputs", "timeout 配置的输入页面未打开")
            gdb.wait_screen(tui, "token", "timeout 页面未显示 token 提示")
            gdb.wait_screen(tui, "safe", "timeout 页面未显示 choice 选项 safe")
            gdb.wait_screen(
                tui,
                "argc=3",
                "timeout 到期后未自动提交并启动程序（期望 argc=3）",
                timeout=15.0,
            )
            gdb.wait_screen(tui, "arg1=auto11", "timeout 未采用 getstring 的 default", timeout=5.0)
            gdb.wait_screen(tui, "arg2=fast", "choice 超时未采用第一项 fast", timeout=5.0)

            rc = gdb.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print(
        "PASS launch 输入指令 PTY：getstring/choice 同页收集、默认值替换、"
        "Tab/方向键选择、timeout 自动采用默认并继续启动"
    )


def run_cancel_scenario() -> None:
    with tempfile.TemporaryDirectory(prefix="croft-launch-inputs-cancel-") as tmp_str:
        ws = Path(tmp_str)
        src = write_workspace(
            ws,
            [
                {
                    "name": "Directives cancel",
                    "type": "gdb",
                    "request": "launch",
                    "program": "${workspaceFolder}/build/app",
                    "cwd": "${workspaceFolder}",
                    "args": '$(getstring "cancel" default="no")',
                    "stopOnEntry": False,
                },
            ],
        )
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=src,
            zen=False,
            cols=160,
            rows=46,
            env_overrides=gdb.env_overrides(),
        )
        try:
            gdb.wait_pty_ready(tui, "main.c")
            gdb.select_config(tui, "Directives cancel")
            gdb.wait_screen(tui, "Launch Inputs", "取消场景的输入页面未打开")
            gdb.wait_screen(tui, "cancel", "取消场景未显示 cancel 提示")
            tui.send(b"\x1b", settle=0.4)
            gdb.wait_screen(
                tui,
                "Launch Inputs",
                "Esc 未关闭输入页面",
                absent=True,
                timeout=5.0,
            )
            tui.pump(0.5)
            screen = tui.screen_text()
            assert "Debug session ended" not in screen, (
                f"Esc 取消后不应启动调试:\n{screen}"
            )
            rc = gdb.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print("PASS launch 输入指令 PTY：Esc 取消输入页面且不启动调试")


def main() -> None:
    missing = [tool for tool in ("gcc", "gdb") if shutil.which(tool) is None]
    if missing:
        sys.exit("缺少真实 PTY 测试所需工具: " + ", ".join(missing))
    run_form_and_timeout_scenario()
    run_cancel_scenario()
    print("LAUNCH_INPUTS_PTY_OK")


if __name__ == "__main__":
    main()
