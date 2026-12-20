#!/usr/bin/env python3
"""Check that Cargo.toml mirrors src/generated/REQUIRED_DEPS.toml.

openapi-to-rust rewrites REQUIRED_DEPS.toml on every generation with the
dependencies the generated code needs. Each of them must be in Cargo.toml, in
the same table, with the same version requirement, the same `default-features`
and at least the same features. A dependency of those tables that the
generated code does not need is reported too: it is probably left over.

Deliberate differences are declared in Cargo.toml:

    [package.metadata.required-deps]
    version-differs = ["base64"]  # version requirement not compared
    extra = ["some-crate"]        # needed by hand-written code only
"""

import argparse
import sys
import tomllib


def tables(manifest):
    """Dependency tables of a manifest, by a readable name."""
    found = {"[dependencies]": manifest.get("dependencies", {})}
    for target, content in manifest.get("target", {}).items():
        found[f"[target.'{target}'.dependencies]"] = content.get("dependencies", {})
    return found


def normalize(spec):
    if isinstance(spec, str):
        spec = {"version": spec}
    return {
        "version": spec.get("version"),
        "default-features": spec.get("default-features", True),
        "features": set(spec.get("features", [])),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--manifest", default="Cargo.toml")
    parser.add_argument("--required", default="src/generated/REQUIRED_DEPS.toml")
    args = parser.parse_args()

    with open(args.manifest, "rb") as file:
        manifest = tomllib.load(file)
    with open(args.required, "rb") as file:
        required = tomllib.load(file)

    declared = manifest.get("package", {}).get("metadata", {}).get("required-deps", {})
    version_differs = set(declared.get("version-differs", []))
    extra = set(declared.get("extra", []))

    ours = tables(manifest)
    theirs = tables(required)
    problems = []
    seen = set()
    for table in sorted(ours.keys() | theirs.keys()):
        actual = ours.get(table, {})
        expected = theirs.get(table, {})
        for name in sorted(actual.keys() | expected.keys()):
            seen.add(name)
            where = f"{table} {name}"
            if name not in actual:
                problems.append(f"{where}: missing, the generated code needs it")
                continue
            if name not in expected:
                if name not in extra:
                    problems.append(
                        f"{where}: the generated code does not need it "
                        "(remove it, or list it in `extra`)"
                    )
                continue
            got, want = normalize(actual[name]), normalize(expected[name])
            if name not in version_differs and got["version"] != want["version"]:
                problems.append(
                    f"{where}: version is {got['version']!r}, expected {want['version']!r}"
                )
            if got["default-features"] != want["default-features"]:
                problems.append(
                    f"{where}: default-features is {str(got['default-features']).lower()}, "
                    f"expected {str(want['default-features']).lower()}"
                )
            missing = want["features"] - got["features"]
            if missing:
                problems.append(f"{where}: missing features {sorted(missing)}")

    # A stale exception would hide the next real difference.
    for name in sorted((version_differs | extra) - seen):
        problems.append(f"[package.metadata.required-deps]: {name} is not a dependency")
    for name in sorted(version_differs):
        for table in ours:
            if name in ours[table] and name in theirs.get(table, {}):
                same = normalize(ours[table][name])["version"] == normalize(
                    theirs[table][name]
                )["version"]
                if same:
                    problems.append(
                        f"[package.metadata.required-deps]: {name} no longer differs, "
                        "remove it from `version-differs`"
                    )

    if problems:
        print(f"{args.manifest} does not mirror {args.required}:", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1
    print(f"{args.manifest} mirrors {args.required}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
