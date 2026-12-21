//! Checks that no call of the grouped client disappeared since the last release.
//!
//! Compares src/generated/FACADE_METHODS.md with the one of the latest `v*`
//! tag. A call that is gone (`client.files().list`) breaks callers: a spec
//! update renamed or removed it. That is accepted only when the version in
//! Cargo.toml is a breaking bump over that release (0.1.x -> 0.2.0,
//! 1.x -> 2.0.0). Otherwise, pin the old name in facade.toml, or bump the
//! version.

use std::collections::BTreeMap;
use std::process::Command;

use anyhow::{Context, Result, bail};

const METHODS: &str = "src/generated/FACADE_METHODS.md";

/// The output of a git command, or None if it failed.
fn git(arguments: &[&str]) -> Result<Option<String>> {
    let output = Command::new("git")
        .args(arguments)
        .output()
        .context("cannot run git")?;
    Ok(output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned()))
}

/// Call -> request, from the rows of the methods table: ``| `call` | `request` | .. |``.
fn calls(table: &str) -> BTreeMap<&str, &str> {
    table
        .lines()
        .filter_map(|line| {
            let (call, rest) = line.strip_prefix("| `")?.split_once("` | `")?;
            let (request, _) = rest.split_once("` |")?;
            Some((call, request))
        })
        .collect()
}

/// The numbers of a version, without pre-release.
fn release(version: &str) -> Result<Vec<u64>> {
    let numbers = version.split('-').next().unwrap_or_default().split('.');
    numbers
        .map(|part| {
            part.parse()
                .with_context(|| format!("{version} is not a version"))
        })
        .collect()
}

fn is_breaking_bump(old: &str, new: &str) -> Result<bool> {
    let (old, new) = (release(old)?, release(new)?);
    // Before 1.0, the minor version is the breaking one.
    let width = if old.first().is_some_and(|major| *major > 0) {
        1
    } else {
        2
    };
    Ok(new.iter().take(width).gt(old.iter().take(width)))
}

pub fn run() -> Result<()> {
    let Some(tag) = git(&["describe", "--tags", "--abbrev=0", "--match", "v[0-9]*"])? else {
        println!("No release tag to compare with");
        return Ok(());
    };
    let tag = tag.trim();
    let Some(released) = git(&["show", &format!("{tag}:{METHODS}")])? else {
        println!("{tag} has no {METHODS}");
        return Ok(());
    };
    let current =
        std::fs::read_to_string(METHODS).with_context(|| format!("cannot read {METHODS}"))?;

    let before = calls(&released);
    let now = calls(&current);
    let gone = before
        .iter()
        .filter(|(call, _)| !now.contains_key(*call))
        .collect::<Vec<_>>();
    if gone.is_empty() {
        println!("Every call of {tag} is still there");
        return Ok(());
    }

    let details = gone
        .iter()
        .map(|(call, request)| {
            // A call with the same request under another name was renamed.
            let renamed = now
                .iter()
                .filter(|(other, other_request)| {
                    other_request == request && !before.contains_key(*other)
                })
                .map(|(other, _)| *other)
                .collect::<Vec<_>>();
            if renamed.is_empty() {
                format!("  {call}  (removed)")
            } else {
                format!("  {call}  (now {}?)", renamed.join(", "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    let manifest: toml::Table = std::fs::read_to_string("Cargo.toml")
        .context("cannot read Cargo.toml")?
        .parse()?;
    let version = (|| manifest.get("package")?.get("version")?.as_str())()
        .context("Cargo.toml has no package version")?;
    if is_breaking_bump(tag.trim_start_matches('v'), version)? {
        println!("Calls of {tag} that are gone, accepted by the bump to {version}:\n{details}");
        return Ok(());
    }
    bail!(
        "calls of {tag} are gone, which breaks callers:\n{details}\n\
         Pin the old name in facade.toml, or make the version in Cargo.toml a breaking bump over {tag}."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaking_bumps() {
        assert!(is_breaking_bump("0.1.3", "0.2.0").unwrap());
        assert!(!is_breaking_bump("0.2.0", "0.2.1").unwrap());
        assert!(!is_breaking_bump("1.2.0", "1.3.0-rc.1").unwrap());
        assert!(is_breaking_bump("1.2.0", "2.0.0").unwrap());
        assert!(is_breaking_bump("0.9.0", "1.0.0").unwrap());
    }

    #[test]
    fn reads_the_table() {
        let table = "| Call | Request | operationId |\n| --- | --- | --- |\n\
                     | `client.files().list` | `GET /v1/files` | `files_api_routes_list_files` |\n";
        assert_eq!(
            calls(table),
            BTreeMap::from([("client.files().list", "GET /v1/files")])
        );
    }
}
