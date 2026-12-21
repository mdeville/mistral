// The front page of the documentation is the README.
#![doc = include_str!("../README.md")]

/// The code [openapi-to-rust](https://github.com/gpu-cli/openapi-to-rust)
/// generates from `openapi.yaml`. Its [`HttpClient`](generated::HttpClient)
/// has every operation as one flat method named after the operationId;
/// [`Client`] groups them and delegates to it.
#[rustfmt::skip]
#[allow(dead_code, clippy::all, rustdoc::all)]
pub mod generated;

// Same signatures as the generated client, so the same lints are off.
#[rustfmt::skip]
#[allow(clippy::all)]
#[path = "generated/facade.rs"]
mod facade;

// Only trait implementations, so nothing to export.
#[rustfmt::skip]
#[path = "generated/conversions.rs"]
mod conversions;

pub use facade::*;
pub use generated::sse;
pub use generated::types::*;

#[cfg(test)]
#[rustfmt::skip]
#[path = "generated/spec_examples.rs"]
mod spec_examples;
