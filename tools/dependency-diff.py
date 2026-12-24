#!/usr/bin/env python3
"""Report package additions and removals from Cargo locks without printing sources."""

from pathlib import Path
import re
import subprocess
import sys
import tomllib


def locked_packages(content: str) -> set[tuple[str, str, str, str]]:
    return {
        (package["name"], package["version"], package.get("source", ""), package.get("checksum", ""))
        for package in tomllib.loads(content).get("package", [])
    }


def main() -> None:
    (base,) = sys.argv[1:]
    if not re.fullmatch(r"[0-9a-f]{40}", base):
        raise SystemExit("Expected a full Git base commit SHA.")

    for path in (Path("Cargo.lock"), Path("fuzz/Cargo.lock")):
        old = subprocess.check_output(["git", "show", f"{base}:{path}"], text=True)
        before = locked_packages(old)
        after = locked_packages(path.read_text(encoding="utf-8"))
        print(path)
        for sign, packages in (("-", before - after), ("+", after - before)):
            for name, version, source, _ in sorted(packages):
                package_kind = "external" if source else "workspace"
                print(f"  {sign} {name} {version} ({package_kind})")


if __name__ == "__main__":
    main()
