//! Unofficial Rust SDK for the [Mistral AI API](https://docs.mistral.ai/api/).
//!
//! [`Client`] groups the operations as the API reference does:
//! `client.files().list(..)`, `client.beta().agents().get(..)`.
//!
//! Everything under `src/generated` is generated from `openapi.yaml`; do not
//! edit it by hand, regenerate instead (`generate-sdk`):
//! - [`generated`] comes from
//!   [openapi-to-rust](https://github.com/gpu-cli/openapi-to-rust). Its
//!   [`HttpClient`](generated::HttpClient) has every operation as one flat
//!   method named after the operationId.
//! - [`Client`] and the `...Api` groups come from `tools/generate_facade.py`
//!   and delegate to that flat client.

#[rustfmt::skip]
#[allow(dead_code, clippy::all, rustdoc::all)]
pub mod generated;

// Same signatures as the generated client, so the same lints are off.
#[rustfmt::skip]
#[allow(clippy::all)]
#[path = "generated/facade.rs"]
mod facade;

pub use facade::*;
pub use generated::sse;
pub use generated::types::*;

#[cfg(test)]
#[rustfmt::skip]
#[path = "generated/spec_examples.rs"]
mod spec_examples;
