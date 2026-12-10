#!/usr/bin/env python3
"""Fails if a built file contains a local path (a drive path, a user folder, a WSL mount)."""
import os
import re
import sys

PATTERNS = [
    re.compile(rb"[A-Za-z]:[\/](?:AIdev|Users)[\/]", re.I),
    re.compile(rb"/mnt/[a-z]/", re.I),
    re.compile(rb"/home/[a-z0-9_.-]+/", re.I),
]
if os.environ.get("USERNAME"):
    PATTERNS.append(re.compile(re.escape(os.environ["USERNAME"].encode()), re.I))


def main() -> int:
    bad = 0
    for path in sys.argv[1:]:
        data = open(path, "rb").read()
        for pat in PATTERNS:
            for m in pat.finditer(data):
                start = max(0, m.start() - 40)
                print(f"{os.path.basename(path)}: {data[start:m.end() + 40]!r}")
                bad += 1
                if bad > 20:
                    return 1
    if bad:
        return 1
    print(f"No local paths in {len(sys.argv) - 1} file(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
