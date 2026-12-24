#!/usr/bin/env python3
"""Documentation, relative-link, SUMMARY.md coverage, and Mermaid syntax gate."""

import pathlib
import re
import sys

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
