//! Prepares a release, and gives its notes.
//!
//! `release-prepare` only edits files: the version in Cargo.toml and
//! Cargo.lock, and CHANGELOG.md. The commit that carries them to `main` is
//! the release: the `Release` workflow tags it and publishes the crate.

use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use toml_edit::DocumentMut;

const MANIFEST: &str = "Cargo.toml";
const LOCKFILE: &str = "Cargo.lock";
const CHANGELOG: &str = "CHANGELOG.md";
/// The heading of the changes that are not released yet.
const UNRELEASED: &str = "## Unreleased";

#[derive(clap::Args)]
pub struct PrepareArguments {
    /// The version to release: 0.3.0, 1.0.0-rc.1
    version: String,
}

#[derive(clap::Args)]
pub struct NotesArguments {
    /// The released version; the one of Cargo.toml when not given
    version: Option<String>,
}

fn read(path: &str) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("cannot read {path}"))
}

fn write(path: &str, content: &str) -> Result<()> {
    std::fs::write(path, content).with_context(|| format!("cannot write {path}"))
}

/// `1.2.3` or `1.2.3-rc.1`.
fn is_version(version: &str) -> bool {
    let (numbers, pre_release) = match version.split_once('-') {
        Some((numbers, pre_release)) => (numbers, Some(pre_release)),
        None => (version, None),
    };
    let number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let identifier = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    numbers.split('.').count() == 3
        && numbers.split('.').all(number)
        && pre_release.is_none_or(|pre_release| pre_release.split('.').all(identifier))
}

/// The manifest with the version of its package set, and the name of the package.
fn set_manifest_version(manifest: &str, version: &str) -> Result<(String, String)> {
    let mut document: DocumentMut = manifest.parse().context("Cargo.toml is not TOML")?;
    let package = document
        .get_mut("package")
        .and_then(toml_edit::Item::as_table_mut)
        .context("Cargo.toml has no [package]")?;
    let name = package
        .get("name")
        .and_then(toml_edit::Item::as_str)
        .context("Cargo.toml has no package name")?
        .to_owned();
    let current = package
        .get_mut("version")
        .and_then(toml_edit::Item::as_value_mut)
        .context("Cargo.toml has no package version")?;
    // Keeps what surrounds the value: its indentation and any comment.
    let decor = current.decor().clone();
    *current = version.into();
    *current.decor_mut() = decor;
    Ok((document.to_string(), name))
}

/// The lockfile with the version of the package `name` set.
fn set_lockfile_version(lockfile: &str, name: &str, version: &str) -> Result<String> {
    let mut document: DocumentMut = lockfile.parse().context("Cargo.lock is not TOML")?;
    let package = document
        .get_mut("package")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .and_then(|packages| {
            // The package of the workspace is the one without a source.
            packages.iter_mut().find(|package| {
                package.get("name").and_then(toml_edit::Item::as_str) == Some(name)
                    && !package.contains_key("source")
            })
        })
        .with_context(|| format!("Cargo.lock has no package {name}"))?;
    package["version"] = toml_edit::value(version);
    Ok(document.to_string())
}

/// The lines of the section under `heading`, up to the next section.
fn section<'a>(changelog: &'a str, heading: &str) -> Option<Vec<&'a str>> {
    let mut lines = changelog
        .lines()
        .skip_while(|line| line.trim_end() != heading);
    lines.next()?;
    Some(lines.take_while(|line| !line.starts_with("## ")).collect())
}

/// The heading of a released version: `## 0.3.0 - 2026-12-21`.
fn release_heading<'a>(changelog: &'a str, version: &str) -> Option<&'a str> {
    let start = format!("## {version} ");
    changelog.lines().find(|line| line.starts_with(&start))
}

/// The changelog where what is under "Unreleased" is the section of `version`.
///
/// Unchanged when "Unreleased" is empty and the version already has a section:
/// preparing the same release twice changes nothing.
fn release_changelog(changelog: &str, version: &str, date: &str) -> Result<String> {
    let unreleased = section(changelog, UNRELEASED)
        .with_context(|| format!("{CHANGELOG} has no \"{UNRELEASED}\" section"))?;
    if unreleased.iter().all(|line| line.trim().is_empty()) {
        ensure!(
            release_heading(changelog, version).is_some(),
            "{CHANGELOG} has nothing under Unreleased and no section for {version}"
        );
        return Ok(changelog.to_owned());
    }
    ensure!(
        release_heading(changelog, version).is_none(),
        "{CHANGELOG} already has a section for {version}, and changes under Unreleased"
    );
    let released = format!("{UNRELEASED}\n\n## {version} - {date}");
    let lines = changelog.lines().map(|line| {
        if line.trim_end() == UNRELEASED {
            released.as_str()
        } else {
            line
        }
    });
    Ok(lines.collect::<Vec<_>>().join("\n") + "\n")
}

/// The changes of a released version, without the heading.
fn notes(changelog: &str, version: &str) -> Result<String> {
    let heading = release_heading(changelog, version)
        .with_context(|| format!("{CHANGELOG} has no section for {version}"))?;
    let lines = section(changelog, heading).unwrap_or_default();
    Ok(lines.join("\n").trim().to_owned())
}

pub fn prepare(arguments: PrepareArguments) -> Result<()> {
    let version = arguments.version.as_str();
    ensure!(
        is_version(version),
        "{version} is not a version (expected e.g. 0.2.0 or 0.2.0-rc.1)"
    );
    let tag = format!("refs/tags/v{version}");
    let tagged = Command::new("git")
        .args(["rev-parse", "--quiet", "--verify", &tag])
        .output()
        .context("cannot run git")?;
    if tagged.status.success() {
        bail!("tag v{version} already exists");
    }

    // Everything is computed before anything is written.
    let (manifest, name) = set_manifest_version(&read(MANIFEST)?, version)?;
    let lockfile = set_lockfile_version(&read(LOCKFILE)?, &name, version)?;
    let today = jiff::ZonedDateTime::now().date().to_string();
    let changelog = release_changelog(&read(CHANGELOG)?, version, &today)?;
    write(MANIFEST, &manifest)?;
    write(LOCKFILE, &lockfile)?;
    write(CHANGELOG, &changelog)?;
    println!("Prepared {name} {version} in {MANIFEST}, {LOCKFILE} and {CHANGELOG}");
    Ok(())
}

pub fn print_notes(arguments: NotesArguments) -> Result<()> {
    let version = match arguments.version {
        Some(version) => version,
        None => {
            let manifest: toml::Table = read(MANIFEST)?.parse()?;
            (|| manifest.get("package")?.get("version")?.as_str())()
                .context("Cargo.toml has no package version")?
                .to_owned()
        }
    };
    println!("{}", notes(&read(CHANGELOG)?, &version)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANGELOG: &str = "# Changelog\n\n## Unreleased\n\n### Added\n\n- A thing.\n\n## 0.2.0 - 2026-12-21\n\n- Older.\n";

    #[test]
    fn versions() {
        assert!(is_version("0.2.0"));
        assert!(is_version("1.0.0-rc.1"));
        assert!(!is_version("0.2"));
        assert!(!is_version("v0.2.0"));
        assert!(!is_version("0.2.x"));
        assert!(!is_version("0.2.0-"));
    }

    #[test]
    fn sets_the_version_and_nothing_else() {
        let manifest = "[package]\n\tname = \"demo\"\n\tversion = \"0.1.0\" # kept\n\n[dependencies]\n\tserde = { version = \"1\" }\n";
        let (updated, name) = set_manifest_version(manifest, "0.2.0").unwrap();
        assert_eq!(name, "demo");
        assert_eq!(updated, manifest.replace("0.1.0", "0.2.0"));

        let lockfile = "version = 4\n\n[[package]]\nname = \"demo\"\nversion = \"9.9.9\"\nsource = \"registry\"\n\n[[package]]\nname = \"demo\"\nversion = \"0.1.0\"\ndependencies = [\n \"serde\",\n]\n";
        let updated = set_lockfile_version(lockfile, "demo", "0.2.0").unwrap();
        assert_eq!(updated, lockfile.replace("0.1.0", "0.2.0"));
    }

    #[test]
    fn releases_what_is_unreleased() {
        let released = release_changelog(CHANGELOG, "0.3.0", "2027-01-05").unwrap();
        assert_eq!(
            released,
            CHANGELOG.replace("## Unreleased", "## Unreleased\n\n## 0.3.0 - 2027-01-05")
        );
        assert_eq!(
            notes(&released, "0.3.0").unwrap(),
            "### Added\n\n- A thing."
        );
        assert_eq!(notes(&released, "0.2.0").unwrap(), "- Older.");
        // A second run finds nothing to move and the section it made.
        assert_eq!(
            release_changelog(&released, "0.3.0", "2027-01-06").unwrap(),
            released
        );
    }

    #[test]
    fn refuses_an_empty_or_duplicate_release() {
        let empty = CHANGELOG.replace("### Added\n\n- A thing.\n\n", "");
        assert!(release_changelog(&empty, "0.3.0", "2027-01-05").is_err());
        assert!(release_changelog(CHANGELOG, "0.2.0", "2027-01-05").is_err());
        assert!(notes(CHANGELOG, "0.3.0").is_err());
    }
}
