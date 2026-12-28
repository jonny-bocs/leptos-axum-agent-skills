#!/usr/bin/env python3
"""Validate Agent Skills metadata and local links."""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def parse_frontmatter(text: str) -> dict[str, str] | None:
    match = re.match(r"^---\n(.*?)\n---\n", text, re.DOTALL)
    if not match:
        return None
    fields: dict[str, str] = {}
    for line in match.group(1).splitlines():
        key, sep, value = line.partition(":")
        if not sep:
            continue
        fields[key.strip()] = value.strip().strip('"').strip("'")
    return fields


def main() -> int:
    errors: list[str] = []
    skills = sorted((ROOT / "skills").glob("*/SKILL.md"))
    if not skills:
        errors.append("no skills/*/SKILL.md files found")

    for skill in skills:
        text = skill.read_text(encoding="utf-8")
        fields = parse_frontmatter(text)
        if fields is None:
            errors.append(f"{skill}: missing YAML frontmatter")
            continue
        if fields.get("name") != skill.parent.name:
            errors.append(
                f"{skill}: name {fields.get('name')!r} must match directory {skill.parent.name!r}"
            )
        description = fields.get("description", "")
        if len(description) < 30:
            errors.append(f"{skill}: description is missing or too short")
        for target in re.findall(r"\[[^\]]*\]\(([^)]+)\)", text):
            if target.startswith(("http://", "https://", "mailto:", "#")):
                continue
            path = (skill.parent / target.split("#", 1)[0]).resolve()
            if not path.exists():
                errors.append(f"{skill}: broken relative link {target}")

    if errors:
        print("Skill validation failed:", file=sys.stderr)
        for error in errors:
            print(f"  - {error}", file=sys.stderr)
        return 1

    print(f"OK: validated {len(skills)} skills")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
