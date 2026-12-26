#!/usr/bin/env python3
"""Documentation, relative-link, SUMMARY.md coverage, and Mermaid syntax gate."""

import json
import pathlib
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
DOCS_SRC = ROOT / "docs" / "src"

LINK_RE = re.compile(r"\[[^\]]+\]\(([^)#?\s]+)(?:#[^)]*)?\)")
FENCE_RE = re.compile(r"```mermaid\s*\n(.*?)```", re.DOTALL)
ALLOWED_MERMAID_HEADERS = (
    "flowchart ",
    "graph ",
    "sequenceDiagram",
    "stateDiagram",
    "classDiagram",
    "erDiagram",
    "xychart-beta",
)


def check_markdown_file(md_path: pathlib.Path, errors: list[str]) -> int:
    text = md_path.read_text(encoding="utf-8")

    # 1. Verify relative file/directory links exist:
    for match in LINK_RE.finditer(text):
        target = match.group(1).strip()
        if not target or target.startswith(("http://", "https://", "mailto:")):
            continue
        resolved = (md_path.parent / target).resolve()
        if not resolved.exists():
            errors.append(f"{md_path.relative_to(ROOT)}: broken link -> '{target}'")

    # 2. Verify Mermaid diagram blocks:
    mermaid_count = 0
    for block in FENCE_RE.findall(text):
        mermaid_count += 1
        lines = [ln.strip() for ln in block.splitlines() if ln.strip() and not ln.strip().startswith("%%")]
        if not lines:
            errors.append(f"{md_path.relative_to(ROOT)}: empty mermaid block")
            continue
        if not lines[0].startswith(ALLOWED_MERMAID_HEADERS):
            errors.append(
                f"{md_path.relative_to(ROOT)}: unsupported mermaid diagram header '{lines[0]}'"
            )
        if block.count("[") != block.count("]"):
            errors.append(f"{md_path.relative_to(ROOT)}: unbalanced '[' / ']' in mermaid block")
        if block.count('"') % 2 != 0:
            errors.append(f"{md_path.relative_to(ROOT)}: unbalanced quotes in mermaid block")
    return mermaid_count


def check_package_metadata(errors: list[str]) -> None:
    """Guard the current package metadata and shipped license against drift."""
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    package = workspace["workspace"]["package"]
    license_path = ROOT / package["license-file"]
    license_bytes = license_path.read_bytes()
    if "license" in package:
        errors.append("Cargo.toml: custom license must use license-file, not an SPDX grant")
    for member in workspace["workspace"]["members"]:
        manifest = tomllib.loads((ROOT / member / "Cargo.toml").read_text(encoding="utf-8"))
        metadata = manifest["package"]
        member_license = metadata.get("license-file")
        if member_license == {"workspace": True}:
            member_license = license_path
        elif isinstance(member_license, str):
            member_license = ROOT / member / member_license
        else:
            errors.append(f"{member}: missing license-file")
            continue
        if "license" in metadata or not member_license.is_file() or member_license.read_bytes() != license_bytes:
            errors.append(f"{member}: package license does not match root LICENSE")

    sdk = ROOT / "clients/typescript"
    npm = json.loads((sdk / "package.json").read_text(encoding="utf-8"))
    lock = json.loads((sdk / "package-lock.json").read_text(encoding="utf-8"))
    for key in ("name", "version"):
        if npm[key] != lock[key] or npm[key] != lock["packages"][""][key]:
            errors.append(f"TypeScript: package-lock {key} does not match package.json")
    if npm["license"] != "SEE LICENSE IN LICENSE" or npm["license"] != lock["packages"][""]["license"]:
        errors.append("TypeScript: package/license metadata mismatch")
    if (sdk / "LICENSE").read_bytes() != license_bytes:
        errors.append("TypeScript: package LICENSE does not match root LICENSE")
    if npm["version"] != package["version"]:
        errors.append("TypeScript: package version does not match workspace")


def main() -> int:
    errors: list[str] = []
    md_files = [
        ROOT / "README.md",
        ROOT / "ARCHITECTURE.md",
        ROOT / "CONTRIBUTING.md",
        ROOT / "SECURITY.md",
        ROOT / "CHANGELOG.md",
        *sorted(DOCS_SRC.glob("*.md")),
        *sorted((ROOT / "docs" / "adr").glob("*.md")),
        *sorted((ROOT / "docs" / "audits").glob("*.md")),
        *sorted((ROOT / "docs" / "roadmap").glob("*.md")),
    ]

    total_mermaid = 0
    for path in md_files:
        if not path.exists():
            errors.append(f"missing required markdown file: {path.relative_to(ROOT)}")
            continue
        total_mermaid += check_markdown_file(path, errors)

    if total_mermaid < 2:
        errors.append(f"expected Mermaid diagrams in docs/README, found {total_mermaid}")

    # 3. Verify every docs/src/*.md chapter is listed in SUMMARY.md:
    summary_text = (DOCS_SRC / "SUMMARY.md").read_text(encoding="utf-8")
    referenced = {
        m.group(1)
        for m in LINK_RE.finditer(summary_text)
        if not m.group(1).startswith(("http://", "https://"))
    }
    actual = {p.name for p in DOCS_SRC.glob("*.md") if p.name != "SUMMARY.md"}
    unindexed = sorted(actual - referenced)
    if unindexed:
        errors.append(f"docs/src/SUMMARY.md missing chapters: {unindexed}")

    check_package_metadata(errors)

    if errors:
        for err in errors:
            print(f"[docs-check] FAIL: {err}", file=sys.stderr)
        return 1

    print(
        f"[docs-check] PASS: verified {len(md_files)} markdown files, "
        f"{len(actual)} mdBook chapters, and {total_mermaid} Mermaid diagrams."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
