//! The generators and checks of the SDK, run by `generate-sdk` (flake.nix),
//! the CI and the release workflows: `cargo xtask <command>`.
//!
//! Paths are relative to the current directory, which is the repository root
//! in all of these.

mod bindings;
mod check_api;
mod check_deps;
mod example_tests;
mod facade;
mod operation_ids;
mod release;
mod rust;
mod spec;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Code generation and release checks of mistral-rs")]
struct Xtask {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate the overlay that shortens FastAPI operationIds
    OperationIds(operation_ids::Arguments),
    /// Generate the grouped client facade (src/generated/facade.rs)
    Facade(facade::Arguments),
    /// Generate the tests that deserialize the examples of the spec
    ExampleTests(example_tests::Arguments),
    /// Check that no call of the grouped client disappeared since the last release
    CheckApi,
    /// Check that Cargo.toml mirrors src/generated/REQUIRED_DEPS.toml
    CheckDeps(check_deps::Arguments),
    /// Set the version and date the changelog, for the commit that releases
    ReleasePrepare(release::PrepareArguments),
    /// Print the changelog section of a release
    ReleaseNotes(release::NotesArguments),
}

fn main() -> ExitCode {
    let (name, result) = match Xtask::parse().command {
        Command::OperationIds(arguments) => ("operation-ids", operation_ids::run(arguments)),
        Command::Facade(arguments) => ("facade", facade::run(arguments)),
        Command::ExampleTests(arguments) => ("example-tests", example_tests::run(arguments)),
        Command::CheckApi => ("check-api", check_api::run()),
        Command::CheckDeps(arguments) => ("check-deps", check_deps::run(arguments)),
        Command::ReleasePrepare(arguments) => ("release-prepare", release::prepare(arguments)),
        Command::ReleaseNotes(arguments) => ("release-notes", release::print_notes(arguments)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask {name}: {error:#}");
            ExitCode::FAILURE
        }
    }
}
