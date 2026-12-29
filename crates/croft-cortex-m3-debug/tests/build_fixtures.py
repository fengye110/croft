"""需要时用 Zig 0.13.0 及其自带 Clang 在本机重建可选的 Cortex-M3 回放 fixture。"""
import os, subprocess, tempfile
from pathlib import Path
root = Path(__file__).resolve().parent
zig = os.environ.get("ZIG", "zig")

def build_multi(names, dest, dwarf, layout):
    """把多个 C 源文件编译为对象后链接为同一个 Cortex-M3 ELF fixture。"""
    with tempfile.TemporaryDirectory() as tmp:
        objs = []
        for name in names:
            obj = str(Path(tmp) / f"{name}.o")
            subprocess.run(
                [
                    zig, "cc", "-target", "thumb-freestanding-eabi", "-mcpu=cortex_m3",
                    "-O0", "-g", f"-gdwarf-{dwarf}", "-fno-stack-protector",
                    "-ffreestanding", "-fdebug-compilation-dir=/fixture", "-c",
                    name + ".c", "-o", obj,
                ],
                cwd=root,
                check=True,
            )
            objs.append(obj)
        subprocess.run([zig, "ld.lld", *layout, *objs, "-o", dest + ".elf"], cwd=root, check=True)


def build(name, dest, dwarf, layout):
    build_multi([name], dest, dwarf, layout)


if __name__ == "__main__":
    build("fw", "fw", 4, ["-Ttext=0x08000000", "-e", "start"])
    for version in range(2, 6):
        build(
            "rich",
            f"rich{version}",
            version,
            ["-Ttext=0x08000000", "-Tbss=0x20000000", "-e", "start"],
        )
    build("emulated", "emulated", 4, ["-T", "emulated.ld"])
    # 跨 C 源文件汇编跳转：jump.c 的 start 调用 jump_other.c 的 board_remap。
    build_multi(
        ["jump", "jump_other"],
        "jump",
        4,
        ["-Ttext=0x08000000", "-Tbss=0x08020048", "-e", "start"],
    )
