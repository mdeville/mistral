#!/usr/bin/env bash
# Prepare a release: set the version, date the changelog, run every check,
# commit and tag.
#
#   scripts/release.sh 0.2.0
#
# Run from the repository root, in the dev shell, on a clean `main`. Nothing
# leaves the machine: the script ends by printing the commands that push the
# commit and the tag, and that publish the crate.
set -euo pipefail

if [ $# -ne 1 ]; then
  echo "usage: scripts/release.sh <version>" >&2
  exit 2
fi
version=$1
tag="v$version"

if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "release: $version is not a version (expected e.g. 0.2.0 or 0.2.0-rc.1)" >&2
  exit 2
fi
if [ ! -f Cargo.toml ] || [ ! -f openapi-to-rust.toml ]; then
  echo "release: run from the repository root" >&2
  exit 1
fi
branch=$(git symbolic-ref --short HEAD)
if [ "$branch" != main ]; then
  echo "release: on branch $branch, releases are cut from main" >&2
  exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
  echo "release: the working tree has uncommitted changes" >&2
  exit 1
fi
if git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null; then
  echo "release: tag $tag already exists" >&2
  exit 1
fi
# Until the commit is made, a failure puts the files back.
restore() {
  git checkout --quiet -- Cargo.toml Cargo.lock CHANGELOG.md
  echo "release: failed, Cargo.toml, Cargo.lock and CHANGELOG.md restored" >&2
}
trap restore ERR

# The first `version` key of the manifest is the package's. Nothing changes
# when Cargo.toml is already at that version.
sed -i -E "0,/^([[:space:]]*version[[:space:]]*=[[:space:]]*)\"[^\"]*\"/s//\1\"$version\"/" Cargo.toml
# Writes the new version to Cargo.lock.
cargo check --quiet

# What is under "## Unreleased" becomes the section of this release.
unreleased=$(awk '/^## /{inside = ($0 == "## Unreleased"); next} inside && NF' CHANGELOG.md)
if [ -n "$unreleased" ]; then
  sed -i "s/^## Unreleased\$/## Unreleased\n\n## $version - $(date +%F)/" CHANGELOG.md
elif ! grep --quiet "^## $version " CHANGELOG.md; then
  echo "release: CHANGELOG.md has nothing under Unreleased and no section for $version" >&2
  false
fi

generate-sdk --check
# Fails if a call of the last release is gone and $version is not a breaking bump.
cargo xtask check-api
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test
cargo test --quiet --package xtask
cargo check --quiet --target wasm32-unknown-unknown
# Builds the crate from the packaged files, as crates.io would receive them.
cargo package --allow-dirty --quiet

if [ -n "$(git status --porcelain)" ]; then
  git commit --quiet --message "Release $tag" -- Cargo.toml Cargo.lock CHANGELOG.md
fi
trap - ERR
git tag --annotate "$tag" --message "Release $tag"

echo "Released $tag locally. To publish:"
echo "  git push origin main $tag"
echo "  cargo publish"
