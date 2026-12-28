"""需要时用 Zig 0.13.0 及其自带 Clang 在本机重建可选的 Cortex-M3 回放 fixture。"""
import os, subprocess, tempfile
from pathlib import Path
root = Path(__file__).resolve().parent
zig = os.environ.get("ZIG", "zig")

def build(name, dest, dwarf, layout):
    with tempfile.TemporaryDirectory() as tmp:
        obj = str(Path(tmp) / "input.o")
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
        subprocess.run([zig, "ld.lld", *layout, obj, "-o", dest + ".elf"], cwd=root, check=True)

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
