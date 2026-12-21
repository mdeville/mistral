#!/usr/bin/env python3
"""Check that no call of the grouped client disappeared since the last release.

Compares src/generated/FACADE_METHODS.md with the one of the latest `v*` tag.
A call that is gone (`client.files().list`) breaks callers: a spec update
renamed or removed it. That is accepted only when the version in Cargo.toml is
a breaking bump over that release (0.1.x -> 0.2.0, 1.x -> 2.0.0). Otherwise,
pin the old name in facade.toml, or bump the version.

Only the standard library is used. `git` must be on PATH.
"""

import re
import subprocess
import sys
import tomllib
from pathlib import Path

METHODS = "src/generated/FACADE_METHODS.md"


def git(*arguments):
    result = subprocess.run(["git", *arguments], capture_output=True, text=True)
    return result.stdout if result.returncode == 0 else None


def calls(table):
    """Call -> request, from the rows of the methods table."""
    rows = re.findall(r"^\| `([^`]+)` \| `([^`]+)` \|", table, flags=re.MULTILINE)
    return dict(rows)


def release(version):
    """The numbers of a version, without pre-release."""
    return tuple(int(part) for part in version.split("-")[0].split("."))


def is_breaking_bump(old, new):
    old, new = release(old), release(new)
    # Before 1.0, the minor version is the breaking one.
    width = 1 if old[0] > 0 else 2
    return new[:width] > old[:width]


def main():
    tag = git("describe", "--tags", "--abbrev=0", "--match", "v[0-9]*")
    if tag is None:
        print("check_api: no release tag to compare with")
        return 0
    tag = tag.strip()
    released = git("show", f"{tag}:{METHODS}")
    if released is None:
        print(f"check_api: {tag} has no {METHODS}")
        return 0

    before = calls(released)
    now = calls(Path(METHODS).read_text())
    gone = sorted(set(before) - set(now))
    if not gone:
        print(f"Every call of {tag} is still there")
        return 0

    # A call with the same request under another name was renamed.
    by_request = {}
    for call, request in now.items():
        by_request.setdefault(request, []).append(call)
    details = []
    for call in gone:
        same = [other for other in by_request.get(before[call], []) if other not in before]
        details.append(f"  {call}" + (f"  (now {', '.join(sorted(same))}?)" if same else "  (removed)"))

    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    if is_breaking_bump(tag.removeprefix("v"), version):
        print(f"Calls of {tag} that are gone, accepted by the bump to {version}:")
        print("\n".join(details))
        return 0
    print(f"check_api: calls of {tag} are gone, which breaks callers:", file=sys.stderr)
    print("\n".join(details), file=sys.stderr)
    print(
        "Pin the old name in facade.toml, or make the version in Cargo.toml a "
        f"breaking bump over {tag}.",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    sys.exit(main())
