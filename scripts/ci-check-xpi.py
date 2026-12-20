#!/usr/bin/env python3
"""Verify that a signed Firefox XPI exists, is non-empty, is a valid zip, and contains META-INF/mozilla.rsa."""

import os
import sys
import zipfile


def main() -> int:
    if len(sys.argv) != 2:
        print("Usage: ci-check-xpi.py <path-to-xpi>", file=sys.stderr)
        return 2

    path = sys.argv[1]
    if not os.path.isfile(path):
        print(f"XPI not found: {path}", file=sys.stderr)
        return 1

    if os.path.getsize(path) == 0:
        print(f"XPI is empty: {path}", file=sys.stderr)
        return 1

    try:
        with zipfile.ZipFile(path, "r") as zf:
            if "META-INF/mozilla.rsa" not in zf.namelist():
                print(f"XPI missing META-INF/mozilla.rsa: {path}", file=sys.stderr)
                return 1
    except (zipfile.BadZipFile, OSError) as exc:
        print(f"Invalid XPI zip ({path}): {exc}", file=sys.stderr)
        return 1

    return 0


if __name__ == "__main__":
    sys.exit(main())
