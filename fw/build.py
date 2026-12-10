#!/usr/bin/env python3
"""Builds the OpenRig Pedal Probe firmware (build/probe.bin) with the PlatformIO ARM toolchain."""
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
GCC_BASE = os.environ.get("ARM_GCC_BASE") or os.path.join(
    os.path.expanduser("~"), ".platformio", "packages", "toolchain-gccarmnoneeabi")
EXE = ".exe" if os.name == "nt" else ""
GCC = os.path.join(GCC_BASE, "bin", "arm-none-eabi-gcc" + EXE)
OBJCOPY = os.path.join(GCC_BASE, "bin", "arm-none-eabi-objcopy" + EXE)
SIZE = os.path.join(GCC_BASE, "bin", "arm-none-eabi-size" + EXE)
OUT = os.path.join(HERE, "build")
LIMIT = 0x7FC0


def main() -> int:
    os.makedirs(OUT, exist_ok=True)
    elf = os.path.join(OUT, "probe.elf")
    binf = os.path.join(OUT, "probe.bin")
    flags = [
        "-mcpu=cortex-m7", "-mthumb", "-O2", "-ffreestanding", "-fno-builtin",
        "-fno-tree-loop-distribute-patterns", "-nostdlib", "-Wall", "-Wextra", "-Werror",
        "-ffunction-sections", "-Wl,--gc-sections",
        # No local paths in the shipped binary: no debug info, and file names relative to HERE.
        "-g0", "-ffile-prefix-map=" + HERE + "=.",
        "-T", os.path.join(HERE, "link.ld"),
    ]
    subprocess.run([GCC, *flags, "probe.c", "-o", elf, "-lgcc"], check=True, cwd=HERE)
    subprocess.run([OBJCOPY, "-O", "binary", elf, binf], check=True)
    size = os.path.getsize(binf)
    subprocess.run([SIZE, elf], check=True)
    if size > LIMIT:
        print(f"probe.bin is {size} bytes, over the {LIMIT}-byte DTCM window", file=sys.stderr)
        return 1
    print(f"probe.bin {size} bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main())
