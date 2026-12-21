//! Checks that Cargo.toml mirrors src/generated/REQUIRED_DEPS.toml.
//!
//! openapi-to-rust rewrites REQUIRED_DEPS.toml on every generation with the
//! dependencies the generated code needs. Each of them must be in Cargo.toml,
//! in the same table, with the same version requirement, the same
//! `default-features` and at least the same features. A dependency of those
//! tables that the generated code does not need is reported too: it is
//! probably left over.
//!
//! Deliberate differences are declared in Cargo.toml:
//!
//! ```toml
//! [package.metadata.required-deps]
//! version-differs = ["base64"]  # version requirement not compared
//! extra = ["some-crate"]        # needed by hand-written code only
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use toml::{Table, Value};

#[derive(clap::Args)]
pub struct Arguments {
    #[arg(long, default_value = "Cargo.toml")]
    manifest: PathBuf,
    #[arg(long, default_value = "src/generated/REQUIRED_DEPS.toml")]
    required: PathBuf,
}

fn read(path: &Path) -> Result<Table> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    text.parse()
        .with_context(|| format!("{} is not TOML", path.display()))
}

/// Dependency tables of a manifest, by a readable name.
fn tables(manifest: &Table) -> BTreeMap<String, Table> {
    let dependencies = |table: &Table| match table.get("dependencies") {
        Some(Value::Table(dependencies)) => dependencies.clone(),
        _ => Table::new(),
    };
    let mut found = BTreeMap::from([("[dependencies]".to_owned(), dependencies(manifest))]);
    if let Some(Value::Table(targets)) = manifest.get("target") {
        for (target, content) in targets {
            if let Value::Table(content) = content {
                found.insert(
                    format!("[target.'{target}'.dependencies]"),
                    dependencies(content),
                );
            }
        }
    }
    found
}

#[derive(Debug)]
struct Requirement {
    version: Option<String>,
    default_features: bool,
    features: BTreeSet<String>,
}

impl Requirement {
    /// Of `name = "1"` or `name = { version = "1", .. }`.
    fn of(dependency: &Value) -> Self {
        let field = |key| dependency.as_table().and_then(|table| table.get(key));
        let version = dependency.as_str().or_else(|| field("version")?.as_str());
        let features = field("features")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        Self {
            version: version.map(str::to_owned),
            default_features: field("default-features")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            features: features
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        }
    }
}

/// A list of crate names under `[package.metadata.required-deps]`.
fn declared(manifest: &Table, key: &str) -> BTreeSet<String> {
    let list = (|| {
        manifest
            .get("package")?
            .get("metadata")?
            .get("required-deps")?
            .get(key)?
            .as_array()
    })();
    let list = list.cloned().unwrap_or_default();
    list.iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

pub fn run(arguments: Arguments) -> Result<()> {
    let manifest = read(&arguments.manifest)?;
    let required = read(&arguments.required)?;
    let version_differs = declared(&manifest, "version-differs");
    let extra = declared(&manifest, "extra");

    let ours = tables(&manifest);
    let theirs = tables(&required);
    let empty = Table::new();
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for table in ours.keys().chain(theirs.keys()).collect::<BTreeSet<_>>() {
        let actual = ours.get(table).unwrap_or(&empty);
        let expected = theirs.get(table).unwrap_or(&empty);
        for name in actual
            .keys()
            .chain(expected.keys())
            .collect::<BTreeSet<_>>()
        {
            seen.insert(name.clone());
            let place = format!("{table} {name}");
            let (Some(got), Some(want)) = (actual.get(name), expected.get(name)) else {
                if !actual.contains_key(name) {
                    problems.push(format!("{place}: missing, the generated code needs it"));
                } else if !extra.contains(name) {
                    problems.push(format!(
                        "{place}: the generated code does not need it (remove it, or list it in `extra`)"
                    ));
                }
                continue;
            };
            let (got, want) = (Requirement::of(got), Requirement::of(want));
            if got.version == want.version {
                // A stale exception would hide the next real difference.
                if version_differs.contains(name) {
                    problems.push(format!(
                        "[package.metadata.required-deps]: {name} no longer differs, remove it from `version-differs`"
                    ));
                }
            } else if !version_differs.contains(name) {
                let quoted = |version: &Option<String>| match version {
                    Some(version) => format!("\"{version}\""),
                    None => "not set".to_owned(),
                };
                problems.push(format!(
                    "{place}: version is {}, expected {}",
                    quoted(&got.version),
                    quoted(&want.version)
                ));
            }
            if got.default_features != want.default_features {
                problems.push(format!(
                    "{place}: default-features is {}, expected {}",
                    got.default_features, want.default_features
                ));
            }
            let missing = want.features.difference(&got.features).collect::<Vec<_>>();
            if !missing.is_empty() {
                problems.push(format!("{place}: missing features {missing:?}"));
            }
        }
    }
    for name in version_differs
        .union(&extra)
        .filter(|name| !seen.contains(*name))
    {
        problems.push(format!(
            "[package.metadata.required-deps]: {name} is not a dependency"
        ));
    }

    if !problems.is_empty() {
        bail!(
            "{} does not mirror {}:\n  {}",
            arguments.manifest.display(),
            arguments.required.display(),
            problems.join("\n  ")
        );
    }
    println!(
        "{} mirrors {}",
        arguments.manifest.display(),
        arguments.required.display()
    );
    Ok(())
}
