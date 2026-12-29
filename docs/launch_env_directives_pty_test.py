#!/usr/bin/env python3
"""真实 PTY 端到端测试：launch.json 的 `env` 变量引用、`$(readfile ...)` 与
`$(shell ...)` 指令。

覆盖：
1. `env` 中定义的键（`${V1}` 等）可在 `configurations` 的 `args` 中引用；
   `env` 值可以引用另一个 `env` 键（`V2: "${V1} yy"`），也可以引用 shell
   环境变量（`HOMECOPY: "${HOME}"`）；同名键时 launch.json 的 `env` 优先于
   shell 环境变量（测试环境把 `PROBE` 设为 `shell-value`，launch 配置设为
   `launch-value`）。
2. `env` 中的 `$(getstring ...)` 进入统一输入页面，提交后答案填入 env 并
   通过 `${V3}` 用于 args，同时作为环境变量传给被调试程序。
3. `$(readfile ...)` 读取相对工作区的文件并裁掉尾部换行；文件缺失时采用
   `default`。`$(shell ...)` 采用 stdout 并裁掉尾部换行；命令非零退出与
   超时都采用 `default`。
4. 只有 `readfile` / `shell`、没有用户输入指令的配置不打开输入页面，直接
   求值并启动。
5. `$(shell ...)` 中的 `${#x}`、`${p#*:}`、`${UNSET:-dflt}` 等 shell 参数
   展开原样交给 shell，配置 `env` 中的 `${V}` 由 Croft 展开；同一 shell 指令
   原文在 env 自引用上下文与另一上下文展开成不同命令时分别求值（缓存键区分
   展开后的参数）；无限输出命令触发输出上限并立即使用 `default`。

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
#include <stdlib.h>

static const char *env_or_missing(const char *name) {
    const char *value = getenv(name);
    return value ? value : "(missing)";
}

int main(int argc, char **argv) {
    printf("argc=%d\\n", argc);
    if (argc >= 12) {
        printf("a1=%s a2=%s a3=%s\\n", argv[1], argv[2], argv[3]);
        printf("a4=%s a5=%s a6=%s\\n", argv[4], argv[5], argv[6]);
        printf("a7=%s a8=%s a9=%s\\n", argv[7], argv[8], argv[9]);
        printf("a10=%s a11=%s\\n", argv[10], argv[11]);
    } else if (argc == 8) {
        printf("b1=%s b2=%s b3=%s b4=%s\\n", argv[1], argv[2], argv[3], argv[4]);
        printf("b5=%s b6=%s b7=%s\\n", argv[5], argv[6], argv[7]);
    } else {
        for (int i = 1; i < argc; ++i) {
            printf("arg%d=%s\\n", i, argv[i]);
        }
    }
    printf(
        "e2=%s e3=%s e4=%s\\n",
        env_or_missing("V2"),
        env_or_missing("V3"),
        env_or_missing("HDR")
    );
    printf(
        "e5=%s e6=%s e7=%s\\n",
        env_or_missing("SH"),
        env_or_missing("SLOW"),
        env_or_missing("PROBE")
    );
    printf(
        "e8=%s e9=%s\\n",
        env_or_missing("PROBECOPY"),
        getenv("HOMECOPY") && getenv("HOMECOPY")[0] ? "set" : "unset"
    );
    return 0;
}
"""


def write_workspace(root: Path) -> Path:
    src = root / "main.c"
    src.write_text(SOURCE)
    (root / "data").mkdir()
    (root / "data/version.txt").write_text("v1.2.3\n")
    (root / "build").mkdir()
    subprocess.run(
        ["gcc", "-g", "-O0", "-no-pie", str(src), "-o", str(root / "build/app")],
        check=True,
    )
    (root / ".croft").mkdir()
    configs = [
        {
            "name": "Env directives",
            "type": "gdb",
            "request": "launch",
            "program": "${workspaceFolder}/build/app",
            "cwd": "${workspaceFolder}",
            "env": {
                "V1": "xx",
                "V2": "${V1} yy",
                "V3": '$(getstring "env prompt" default="def")',
                "HDR": '$(readfile data/version.txt default="missing")',
                "HDRMISS": '$(readfile missing/file.txt default="fb")',
                "SH": '$(shell "printf shell-out" timeout=2 default="fallback")',
                "FAIL": '$(shell "exit 3" timeout=2 default="nonzero")',
                "SLOW": '$(shell "sleep 2" timeout=0.2 default="timed")',
                "PROBE": "launch-value",
                "PROBECOPY": "${PROBE}",
                "HOMECOPY": "${HOME}",
            },
            "args": [
                "${V1}",
                "${V2}",
                "${V3}",
                "${HDR}",
                "${HDRMISS}",
                "${SH}",
                "${FAIL}",
                "${SLOW}",
                "${PROBE}",
                "${PROBECOPY}",
                "${V1}-${V2}",
            ],
            "stopOnEntry": False,
        },
        {
            "name": "Env auto only",
            "type": "gdb",
            "request": "launch",
            "program": "${workspaceFolder}/build/app",
            "cwd": "${workspaceFolder}",
            "args": [
                '$(readfile data/version.txt default="missing")',
                '$(shell "printf auto-ok" timeout=2 default="fallback")',
            ],
            "stopOnEntry": False,
        },
        {
            "name": "Env shell syntax cap",
            "type": "gdb",
            "request": "launch",
            "program": "${workspaceFolder}/build/app",
            "cwd": "${workspaceFolder}",
            "env": {
                "V": "verify",
                "CROFT_CACHE_A": 'prefix-$(shell "printf %s ${CROFT_CACHE_A}")',
                "COPY": '$(shell "printf %s ${CROFT_CACHE_A}")',
            },
            "args": [
                "${CROFT_CACHE_A}",
                "${COPY}",
                "$(shell 'x=abcd; printf %s ${#x}' timeout=2)",
                "$(shell 'p=/a/b:/c; printf %s ${p#*:}' timeout=2)",
                "$(shell 'printf %s ${UNSET_CROFT_PTY_VAR:-dflt}' timeout=2)",
                "$(shell 'printf %s ${V}' timeout=2)",
                "$(shell 'while :; do printf \"%0500d\" 0; done' timeout=30 default=\"capped\")",
            ],
            "stopOnEntry": False,
        },
    ]
    (root / ".croft/launch.json").write_text(
        json.dumps({"version": "0.2.0", "configurations": configs}, indent=2)
    )
    return src


def run_env_scenario() -> None:
    with tempfile.TemporaryDirectory(prefix="croft-launch-env-pty-") as tmp_str:
        ws = Path(tmp_str)
        src = write_workspace(ws)
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=src,
            zen=False,
            cols=160,
            rows=46,
            env_overrides={
                **gdb.env_overrides(),
                "PROBE": "shell-value",
                "CROFT_CACHE_A": "base",
            },
        )
        try:
            gdb.wait_pty_ready(tui, "main.c")

            # 1) env 中的 getstring 进入同一输入页面；输入 hello 替换默认 def。
            gdb.select_config(tui, "Env directives")
            gdb.wait_screen(tui, "Launch Inputs", "env 中 getstring 的输入页面未打开")
            gdb.wait_screen(tui, "env prompt", "输入页面未显示 env prompt 提示")
            gdb.send_text(tui, "hello")
            gdb.wait_screen(tui, "› env prompt", "输入后 env prompt 行应保持聚焦")
            tui.send(b"\r", settle=0.4)
            gdb.wait_screen(tui, "Debug session ended", "提交后调试未运行结束", timeout=20.0)
            gdb.open_output_channel(tui, "Debug Console")
            gdb.wait_screen(tui, "argc=12", "程序未收到 11 个启动参数（argc=12）", timeout=8.0)

            # env 变量引用：V1/V2/V3、readfile 成功与 default、shell 成功/非零/超时
            # default，以及 launch env 优先于 shell 环境变量。
            expected_lines = [
                ("a1=xx a2=xx yy a3=hello", "env 引用 V1/V2 与 getstring 答案 V3"),
                (
                    "a4=v1.2.3 a5=fb a6=shell-out",
                    "readfile 成功/缺失 default 与 shell stdout",
                ),
                (
                    "a7=nonzero a8=timed a9=launch-value",
                    "shell 非零/超时 default 与 ${PROBE} 优先取 launch env",
                ),
                (
                    "a10=launch-value a11=xx-xx yy",
                    "PROBECOPY 优先级与同一 args 中多个 env 引用",
                ),
                (
                    "e2=xx yy e3=hello e4=v1.2.3",
                    "求值后的 V2/V3/HDR 传给程序环境",
                ),
                (
                    "e5=shell-out e6=timed e7=launch-value",
                    "shell 结果/超时默认与 launch env 覆盖 shell PROBE",
                ),
                (
                    "e8=launch-value e9=set",
                    "PROBECOPY 传给程序环境且 ${HOME} 回退 shell 环境变量",
                ),
            ]
            for needle, why in expected_lines:
                gdb.wait_screen(tui, needle, f"未看到 {needle}（{why}）", timeout=5.0)

            # 2) 只有 readfile/shell 的配置不打开输入页面，直接自动求值启动。
            gdb.select_config(tui, "Env auto only")
            screen = tui.screen_text()
            assert "Launch Inputs" not in screen, "无用户指令时不应打开输入页面"
            gdb.wait_screen(
                tui,
                "Debug session ended",
                "自动指令配置未运行结束",
                timeout=15.0,
            )
            gdb.open_output_channel(tui, "Debug Console")
            gdb.wait_screen(tui, "argc=3", "自动指令配置参数数量不对", timeout=8.0)
            gdb.wait_screen(tui, "arg1=v1.2.3", "自动 readfile 结果不对", timeout=5.0)
            gdb.wait_screen(tui, "arg2=auto-ok", "自动 shell 结果不对", timeout=5.0)

            # 3) shell 命令中的参数展开原样交给 shell，配置 env 键由 Croft
            #    展开；同一 shell 指令原文在 env 自引用与其他上下文展开成不同
            #    命令时分别求值；无限输出触发 1 MiB 上限并立即采用 default。
            gdb.select_config(tui, "Env shell syntax cap")
            assert "Launch Inputs" not in tui.screen_text(), "shell 语法配置不应打开输入页面"
            gdb.wait_screen(
                tui,
                "Debug session ended",
                "shell 语法/上限配置未运行结束",
                timeout=15.0,
            )
            gdb.open_output_channel(tui, "Debug Console")
            gdb.wait_screen(
                tui,
                "argc=8",
                "shell 语法/上限配置参数数量不对（期望 argc=8）",
                timeout=8.0,
            )
            gdb.wait_screen(
                tui,
                "b1=prefix-base b2=prefix-base b3=4 b4=/c",
                "env 自引用缓存区分或 shell 参数展开（# / #*:）不正确",
                timeout=5.0,
            )
            gdb.wait_screen(
                tui,
                "b5=dflt b6=verify b7=capped",
                "shell 默认展开、配置 env 展开或输出上限 default 不正确",
                timeout=5.0,
            )

            rc = gdb.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print(
        "PASS launch env/指令 PTY：env 引用与优先级、readfile/shell 成功与 "
        "default、env 中 getstring 输入页面、无用户指令时直接自动求值、"
        "shell 参数展开与输出上限、env 自引用缓存区分"
    )


def main() -> None:
    missing = [tool for tool in ("gcc", "gdb") if shutil.which(tool) is None]
    if missing:
        sys.exit("缺少真实 PTY 测试所需工具: " + ", ".join(missing))
    run_env_scenario()
    print("LAUNCH_ENV_DIRECTIVES_PTY_OK")


if __name__ == "__main__":
    main()
