# mistral-rs

[![crates.io](https://img.shields.io/crates/v/mistral-rs.svg)](https://crates.io/crates/mistral-rs)
[![docs.rs](https://img.shields.io/docsrs/mistral-rs)](https://docs.rs/mistral-rs)
[![CI](https://github.com/mdeville/mistral/actions/workflows/ci.yml/badge.svg)](https://github.com/mdeville/mistral/actions/workflows/ci.yml)
[![MSRV](https://img.shields.io/crates/msrv/mistral-rs)](Cargo.toml)
[![License: MIT](https://img.shields.io/crates/l/mistral-rs)](LICENSE)

Unofficial Rust SDK for the [Mistral AI API](https://docs.mistral.ai/api/),
generated from the [OpenAPI spec](https://docs.mistral.ai/openapi.yaml) with
[openapi-to-rust](https://github.com/gpu-cli/openapi-to-rust). This project is
not affiliated with or endorsed by Mistral AI.

```sh
cargo add mistral-rs
```

## Usage

Operations are grouped as in the API reference: `client.chat()`,
`client.files()`, `client.beta().libraries().documents()`.

```rust
use mistral_rs::{
    ChatCompletionRequestMessagesItemUnion, Client, UserMessage, UserMessageContent,
};

// Reads MISTRAL_API_KEY. Or: Client::new().with_api_key(key)
let client = Client::from_env()?;

let models = client.models().list(None::<&str>, None::<&str>).await?;

let response = client
    .chat()
    .complete_builder(
        vec![ChatCompletionRequestMessagesItemUnion::UserMessage(UserMessage {
            content: Some(UserMessageContent::String("Hello".into())),
            role: None,
        })],
        "mistral-small-latest".to_string(),
    )
    .max_tokens(200)
    .send()
    .await?;
```

An operation can have several methods:

| Method | Use |
| --- | --- |
| `complete(request)` | Every parameter as an argument, optional ones as `Option` |
| `complete_builder(required..)` | Optional parameters as setters, then `.send()` |
| `complete_sse(request)`, `complete_sse_builder(required..)` | Streamed response, as server-sent events |
| `download_binary_stream(..)` | Binary response as a stream of chunks, instead of buffered |

[`src/generated/FACADE_METHODS.md`](src/generated/FACADE_METHODS.md) lists
every call with its HTTP request.
[`examples/chat.rs`](examples/chat.rs) lists the models, then runs a buffered
and a streamed chat completion: `MISTRAL_API_KEY=... cargo run --example chat`.

Enums and tagged unions are open: a value the spec does not list yet
deserializes to `Custom(String)` or `Unknown(serde_json::Value)` instead of
failing, so match them with a wildcard arm.

Dates and times are [jiff](https://docs.rs/jiff) types: `jiff::Timestamp` for
`date-time`, `jiff::civil::Date` for `date`.

## Development

The tools come from the Nix dev shell, loaded by direnv (`direnv allow`) or
with `nix develop`. It provides the Rust toolchain pinned in
`rust-toolchain.toml` (from
[rust-overlay](https://github.com/oxalica/rust-overlay)), `openapi-to-rust`
and `generate-sdk`.

| Command | Effect |
| --- | --- |
| `generate-sdk` | Regenerate `src/generated` from `openapi.yaml` |
| `generate-sdk --fetch` | Download the latest spec first |
| `generate-sdk --check` | Fail if `src/generated` is stale, or if `Cargo.toml` does not mirror `REQUIRED_DEPS.toml` |
| `cargo test` | Wire-format tests for the generated types, and tests of the grouped client |
| `cargo check --target wasm32-unknown-unknown` | Check the wasm build |
| `scripts/release.sh 0.2.0` | Set the version, run every check, commit and tag. Pushes and publishes nothing |

## Layout

| Path | Role |
| --- | --- |
| `openapi.yaml` | Verbatim copy of the upstream spec |
| `overlays/fixes.overlay.yaml` | Corrections to the spec, applied at generation time |
| `openapi-to-rust.toml` | Generator configuration |
| `facade.toml` | Method names of the grouped client, where the derived name reads badly |
| `tools/generate_facade.py` | Generates the grouped client from the flat one |
| `tools/check_deps.py` | Compares `Cargo.toml` with the dependencies the generated code needs |
| `scripts/release.sh` | Prepares a release |
| `src/generated/` | Generated code. Do not edit |
| `nix/openapi-to-rust-jiff.patch` | Adds the `jiff` date strategy to the generator |
| `flake.nix` | Packages the generator and defines the dev shell |

`Cargo.toml` dependencies mirror `src/generated/REQUIRED_DEPS.toml`, which the
generator rewrites; update `Cargo.toml` when that file changes.
`generate-sdk --check` compares the two. A deliberate difference goes in
`[package.metadata.required-deps]` of `Cargo.toml`.

## Grouped client

openapi-to-rust puts every operation on one `HttpClient`, as a method named
after its operationId (`files_api_routes_list_files`). `generate-sdk` then runs
`tools/generate_facade.py`, which writes `src/generated/facade.rs`: `Client`
and one `...Api` struct per tag, whose methods call the flat ones.
`Client::http()` returns the flat client, also exported as
`mistral_rs::generated::HttpClient`.

- **Group**: the operation's tag, split on dots. `beta.libraries.documents`
  gives `client.beta().libraries().documents()`.
- **Method name**: derived from the operationId, by dropping what repeats the
  path and the group. Operations whose names would clash inside a group keep a
  longer name, down to the full operationId.
- **Override**: `operationId = "name"` in `facade.toml`, for the names the
  derivation gets wrong.

A spec update can rename a derived method, which breaks callers. The diff of
`src/generated/FACADE_METHODS.md` shows it as one changed line; pin the old
name in `facade.toml` to keep it.

Native support in the generator is requested in
[openapi-to-rust#136](https://github.com/gpu-cli/openapi-to-rust/issues/136).

## Releasing

`scripts/release.sh <version>`, on a clean `main`: it sets the version in
`Cargo.toml`, runs the checks of the CI plus `cargo package`, commits and tags
`v<version>`. It then prints the commands to push and to publish, which it
does not run.

## Updating

- **Spec**: the `Update OpenAPI spec` workflow runs daily and opens a pull
  request when the upstream spec changes. Locally: `generate-sdk --fetch`.
- **Generator**: bump `version`, `rev`, `hash` and `cargoHash` of
  `openapi-to-rust` in `flake.nix`, check that the jiff patch still applies, then `generate-sdk`.
- **Toolchain**: bump `channel` in `rust-toolchain.toml`, then
  `nix flake update rust-overlay` if the pinned overlay does not know that version yet.
- **nixpkgs**: `nix flake update`.
