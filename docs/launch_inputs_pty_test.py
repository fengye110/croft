#!/usr/bin/env python3
"""真实 PTY 端到端测试：launch.json 的 `$(getstring ...)` / `$(choice ...)`
用户输入页面。

覆盖：
1. 同一配置里的 getstring 与 choice 指令收集到同一个 `Launch Inputs` 页面；
   getstring 预填默认值并整段选中，输入替换默认值；Tab/Shift+Tab 切换字段，
   方向键/Home/End/Space/数字键切换选项，Enter 提交后配置字符串按空格拆分并
   原样传给被调试程序。
2. `timeout` 到期自动采用默认值：getstring 的 `default`、choice 未写 default
   时的第一项；全部字段超时后页面自动提交并继续启动调试。
3. Esc 取消输入页面：关闭页面且不启动调试，不报错。
4. 编辑带 timeout 的字段会取消该字段的超时，超过 timeout 时间后不会自动提
   交，按 Enter 才继续启动。
5. 部分字段有 timeout、部分字段无 timeout 时，超时字段采用默认值后页面仍
   等待无 timeout 字段，不自动提交，填写后按 Enter 提交。
6. 先按 Ctrl+K，用鼠标点击侧栏配置条目启动带指令配置打开输入页面，再按
   Ctrl+E 执行 keybindings.json 的 `mod+k mod+e -> open_settings_editor`
   绑定，让 Settings 编辑器与输入页面叠加；随后真实键盘输入与 bracketed
   paste 都进入输入页面，Esc 只关闭输入页面并保留 Settings 编辑器，且设置
   搜索框未被按键或粘贴污染。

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


def click_needle(tui: vt.RealCroftPty, needle: str, *, settle: float = 0.3) -> None:
    """用真实 SGR 鼠标按下/抬起点击屏幕上第一次出现的 needle。"""
    screen = tui.screen_text()
    for row, line in enumerate(screen.splitlines(), start=1):
        col = line.find(needle)
        if col >= 0:
            x = col + 1
            tui.send(f"\x1b[<0;{x};{row}M\x1b[<0;{x};{row}m", settle=settle)
            return
    raise AssertionError(f"屏幕上找不到 {needle!r}:\n{screen}")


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
            tui.send(b"\x1b[Z", settle=0.25)
            gdb.wait_screen(tui, "› mode", "Shift+Tab 未把焦点从首个字段环绕到 choice")
            tui.send(b"\t", settle=0.25)
            gdb.wait_screen(tui, "› serial", "Tab 未把焦点环绕回 serial")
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


def run_edit_timeout_scenario() -> None:
    with tempfile.TemporaryDirectory(prefix="croft-launch-inputs-edit-timeout-") as tmp_str:
        ws = Path(tmp_str)
        src = write_workspace(
            ws,
            [
                {
                    "name": "Directives edit timeout",
                    "type": "gdb",
                    "request": "launch",
                    "program": "${workspaceFolder}/build/app",
                    "cwd": "${workspaceFolder}",
                    "args": '$(getstring "editable" timeout=1 default="auto")',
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
            gdb.select_config(tui, "Directives edit timeout")
            gdb.wait_screen(tui, "Launch Inputs", "编辑取消 timeout 场景的输入页面未打开")
            gdb.wait_screen(tui, "editable", "未显示 editable 提示")
            gdb.send_text(tui, "x")
            gdb.wait_screen(tui, "› editable", "输入后 editable 应保持聚焦")
            tui.pump(1.6)
            screen = tui.screen_text()
            assert "Launch Inputs" in screen, f"编辑后 timeout 不应自动提交:\n{screen}"
            assert "Debug session ended" not in screen, f"编辑后不应启动调试:\n{screen}"
            tui.send(b"\r", settle=0.4)
            gdb.wait_screen(
                tui,
                "Debug session ended",
                "手动 Enter 后调试未运行结束",
                timeout=15.0,
            )
            gdb.open_output_channel(tui, "Debug Console")
            gdb.wait_screen(tui, "argc=2", "程序未收到 1 个启动参数（argc=2）", timeout=8.0)
            gdb.wait_screen(tui, "arg1=x", "编辑后的值 x 未传给程序", timeout=5.0)
            rc = gdb.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print("PASS launch 输入指令 PTY：编辑字段取消 timeout，需按 Enter 才提交")


def run_mixed_timeout_scenario() -> None:
    with tempfile.TemporaryDirectory(prefix="croft-launch-inputs-mixed-timeout-") as tmp_str:
        ws = Path(tmp_str)
        src = write_workspace(
            ws,
            [
                {
                    "name": "Directives mixed timeout",
                    "type": "gdb",
                    "request": "launch",
                    "program": "${workspaceFolder}/build/app",
                    "cwd": "${workspaceFolder}",
                    "args": '$(getstring "auto" timeout=1 default="auto11") '
                    '$(getstring "manual" default="def")',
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
            gdb.select_config(tui, "Directives mixed timeout")
            gdb.wait_screen(tui, "Launch Inputs", "混合 timeout 场景的输入页面未打开")
            gdb.wait_screen(tui, "auto", "未显示 auto 提示")
            gdb.wait_screen(tui, "manual", "未显示 manual 提示")
            tui.pump(1.6)
            screen = tui.screen_text()
            assert "Launch Inputs" in screen, f"存在无 timeout 字段时不应自动提交:\n{screen}"
            assert "Debug session ended" not in screen, f"混合 timeout 不应启动调试:\n{screen}"
            gdb.wait_screen(tui, "timeout default", "auto 字段超时后应显示默认完成标记")
            gdb.wait_screen(tui, "✓ auto", "auto 字段应标记为默认完成")
            tui.send(b"\t", settle=0.25)
            gdb.wait_screen(tui, "› manual", "Tab 未切到无 timeout 的 manual 字段")
            gdb.send_text(tui, "m")
            gdb.wait_screen(tui, "› manual", "输入后 manual 应保持聚焦")
            tui.send(b"\r", settle=0.4)
            gdb.wait_screen(
                tui,
                "Debug session ended",
                "手动 Enter 后调试未运行结束",
                timeout=15.0,
            )
            gdb.open_output_channel(tui, "Debug Console")
            gdb.wait_screen(tui, "argc=3", "程序未收到 2 个启动参数（argc=3）", timeout=8.0)
            gdb.wait_screen(tui, "arg1=auto11", "超时字段未采用默认值 auto11", timeout=5.0)
            gdb.wait_screen(tui, "arg2=m", "manual 字段的输入值未传给程序", timeout=5.0)
            rc = gdb.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print("PASS launch 输入指令 PTY：部分字段无 timeout 时超时字段完成后仍等待提交")


def run_settings_editor_overlay_scenario() -> None:
    with tempfile.TemporaryDirectory(prefix="croft-launch-inputs-overlay-") as tmp_str:
        ws = Path(tmp_str)
        src = write_workspace(
            ws,
            [
                {
                    "name": "Directives overlay",
                    "type": "gdb",
                    "request": "launch",
                    "program": "${workspaceFolder}/build/app",
                    "cwd": "${workspaceFolder}",
                    "args": '$(getstring "overlay" default="old")',
                    "stopOnEntry": False,
                },
            ],
        )
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=src,
            keybindings=[
                {"key": "mod+k mod+e", "command": "open_settings_editor"}
            ],
            zen=False,
            cols=160,
            rows=46,
            env_overrides=gdb.env_overrides(),
        )
        try:
            gdb.wait_pty_ready(tui, "main.c")
            # 先打开 Run and Debug 侧栏，等待内嵌配置条目出现。
            tui.send(gdb.CTRL_SHIFT_D, settle=0.25)
            gdb.wait_screen(tui, "RUN AND DEBUG", "叠加场景未打开 Run and Debug 侧栏")
            gdb.wait_screen(tui, "▸ Directives overlay", "侧栏未列出目标配置")

            # 输入页面打开时普通按键都被它消费，只能走 Cmd+K 前缀：先在无弹窗
            # 时按 Ctrl+K，真实鼠标点击侧栏配置条目打开输入页面，再按 Ctrl+E
            # 触发 keybindings.json 的 mod+k mod+e -> open_settings_editor，
            # 让 Settings 编辑器与输入页面叠加。随后键盘与 bracketed paste
            # 都必须进入最上层的输入页面。
            tui.send(b"\x1b[107;5u", settle=0.2)  # Ctrl+K（kitty CSI-u）
            click_needle(tui, "▸ Directives overlay")
            gdb.wait_screen(tui, "Launch Inputs", "点击配置后输入页面未打开")
            gdb.wait_screen(tui, "› overlay", "未显示 overlay 字段")
            tui.send(b"\x1b[101;5u", settle=0.3)  # Ctrl+E（kitty CSI-u）
            gdb.send_text(tui, "key")
            tui.send(b"\x1b[200~paste\x1b[201~", settle=0.35)
            gdb.wait_screen(
                tui,
                "keypaste",
                "叠加时键盘输入与 bracketed paste 未都进入输入页面",
            )

            # Esc 应只关闭位于最上层的输入页面，Settings 编辑器仍在；其搜索
            # 框为空（首项 auto_save 可见），不含输入页面的 keypaste。
            tui.send(gdb.ESC, settle=0.3)
            gdb.wait_screen(
                tui,
                "Launch Inputs",
                "Esc 未关闭叠加的输入页面",
                absent=True,
            )
            gdb.wait_screen(
                tui,
                "auto_save ·",
                "Esc 后 Settings 编辑器未保持打开",
            )
            screen = tui.screen_text()
            assert "keypaste" not in screen, f"按键/粘贴不应进入 Settings 搜索框:\n{screen}"
            tui.send(gdb.ESC, settle=0.3)
            gdb.wait_screen(
                tui,
                "auto_save ·",
                "Esc 未关闭 Settings 编辑器",
                absent=True,
            )
            rc = gdb.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print(
        "PASS launch 输入指令 PTY：输入页面与 Settings 编辑器叠加时按键与粘贴"
        "都进入输入页面，Esc 只关闭输入页面"
    )


def main() -> None:
    missing = [tool for tool in ("gcc", "gdb") if shutil.which(tool) is None]
    if missing:
        sys.exit("缺少真实 PTY 测试所需工具: " + ", ".join(missing))
    run_form_and_timeout_scenario()
    run_cancel_scenario()
    run_edit_timeout_scenario()
    run_mixed_timeout_scenario()
    run_settings_editor_overlay_scenario()
    print("LAUNCH_INPUTS_PTY_OK")


if __name__ == "__main__":
    main()
