# mistral-rs

[![crates.io](https://img.shields.io/crates/v/mistral-rs.svg)](https://crates.io/crates/mistral-rs)
[![docs.rs](https://img.shields.io/docsrs/mistral-rs)](https://docs.rs/mistral-rs)
[![CI](https://github.com/mdeville/mistral-rs/actions/workflows/release.yml/badge.svg)](https://github.com/mdeville/mistral-rs/actions/workflows/release.yml)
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
use mistral_rs::{Client, UserMessage};

// Reads MISTRAL_API_KEY. Or: Client::new().with_api_key(key)
let client = Client::from_env()?;

let models = client.models().list(None::<&str>, None::<&str>).await?;

let response = client
    .chat()
    .complete_builder(
        // `.into()` converts into a union from the type of one of its variants.
        vec![UserMessage { content: Some("Hello".into()), role: None }.into()],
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
| `complete_stream(request)`, `complete_sse_builder(required..)` then `.send_typed()` | Streamed response, as a stream of typed events |
| `complete_sse(request)`, `complete_sse_builder(required..)` then `.send()` | Streamed response, as raw server-sent events |
| `download_binary_stream(..)` | Binary response as a stream of chunks, instead of buffered |
| `list_paginated(..)` | Every page of a list operation, as a stream |

[`src/generated/FACADE_METHODS.md`](src/generated/FACADE_METHODS.md) lists
every call with its HTTP request.

A `*_stream` method sets `stream` in the request and decodes the events, here
into `CompletionChunk`s. `send_typed()` does the same at the end of a
`*_sse_builder`, where `send()` gives the raw events:

```rust
use futures_util::TryStreamExt;

let mut chunks = client
    .chat()
    .complete_sse_builder(messages, "mistral-small-latest".to_string())
    .max_tokens(200)
    .send_typed()
    .await?;
while let Some(chunk) = chunks.try_next().await? {
    // chunk.choices[..].delta.content
}
```

It exists where the spec names the type of the events: chat and FIM
completions, conversations, transcriptions and responses. It is called
`*_events` when the name of the operation already ends in `stream`:
`client.beta().conversations().start_stream_events(..)`.

Examples, run with `MISTRAL_API_KEY=... cargo run --example <name>`:

| Example | Shows |
| --- | --- |
| [`chat`](examples/chat.rs) | Listing the models, then a buffered and a streamed chat completion |
| [`ocr`](examples/ocr.rs) | Extracting the text of a PDF given by URL |

A `*_paginated` method takes the arguments of the plain one and requests the
following pages as the stream is polled:

```rust
use futures_util::TryStreamExt;

let mut pages = client.files().list_paginated(
    None, Some(100), None,
    None::<&str>, None::<&str>, None::<&str>, None::<&str>, None::<&str>,
);
while let Some(page) = pages.try_next().await? {
    for file in page.data {
        println!("{}", file.filename);
    }
}
```

It exists where the way to the next page can be read from the spec: a
`next_cursor` or `next_page_token` in the response, a `page` number, or an
`offset`. With a page number or an offset, the stream stops at the first empty
page, so it sends one request more than there are pages.

`Client::new()` and `Client::from_env()` give up on a connection that takes
more than 10 seconds to establish and on a response that sends nothing for 120
seconds; pass your own `reqwest::Client` to `Client::with_client` for other
limits. Requests are not retried unless `Client::with_config` gets a
`RetryConfig`, and multipart requests such as `files().upload(..)` fail when
retries are on.

Enums and tagged unions are open: a value the spec does not list yet
deserializes to `Custom(String)` or `Unknown(serde_json::Value)` instead of
failing, so match them with a wildcard arm.

A union converts from the type of each of its variants, so `value.into()`
replaces `Union::Variant(value)`, and from `&str` when a variant is a
`String`. There is no conversion from a type that two variants share.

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
| `cargo test` | Wire-format tests for the generated types, the examples of the spec, and tests of the grouped client |
| `cargo check --target wasm32-unknown-unknown` | Check the wasm build |
| `cargo test -p xtask` | Tests of the generators |

## Layout

| Path | Role |
| --- | --- |
| `openapi.yaml` | Verbatim copy of the upstream spec |
| `overlays/fixes.overlay.yaml` | Corrections to the spec, applied at generation time |
| `overlays/operation-ids.overlay.yaml` | Generated. Shortens the operationIds that have FastAPI's default form |
| `openapi-to-rust.toml` | Generator configuration |
| `facade.toml` | Method names of the grouped client, where the derived name reads badly, and the spec examples left out of the tests |
| `xtask/` | The generators and checks, a crate of the workspace that is not published. `cargo xtask --help` lists them |
| `src/generated/` | Generated code. Do not edit |
| `nix/openapi-to-rust-jiff.patch` | Adds the `jiff` date strategy to the generator |
| `release-plz.toml` | Configuration of release-plz, which makes the releases |
| `deny.toml` | Configuration of cargo-deny: the `Audit` workflow checks the dependencies for advisories and licenses every day |
| `flake.nix` | Packages the generator and defines the dev shell |

`Cargo.toml` dependencies mirror `src/generated/REQUIRED_DEPS.toml`, which the
generator rewrites; update `Cargo.toml` when that file changes.
`generate-sdk --check` compares the two. A deliberate difference goes in
`[package.metadata.required-deps]` of `Cargo.toml`.

## Grouped client

openapi-to-rust puts every operation on one `HttpClient`, as a method named
after its operationId (`files_api_routes_list_files`). `generate-sdk` then runs
`cargo xtask facade`, which writes `src/generated/facade.rs`: `Client` and one
`...Api` struct per tag, whose methods call the flat ones.
`Client::http()` returns the flat client, also exported as
`mistral_rs::generated::HttpClient`.

- **Group**: the operation's tag, split on dots. `beta.libraries.documents`
  gives `client.beta().libraries().documents()`.
- **Method name**: derived from the operationId, by dropping what repeats the
  path and the group. Operations whose names would clash inside a group keep a
  longer name, down to the full operationId.
- **Override**: `operationId = "name"` in `facade.toml`, for the names the
  derivation gets wrong.

A spec update can rename or remove a derived method, which breaks callers.
The diff of `src/generated/FACADE_METHODS.md` shows it, one line per call.
Either pin the old name in `facade.toml`, or accept the break: the release
pull request then proposes a breaking version (`0.2.x` to `0.3.0`), see
[Releasing](#releasing).

- **Pagination**: a list operation gets a `*_paginated` method when its
  signature shows one of three conventions: a `cursor` or `page_token`
  parameter with a `next_cursor` or `next_page_token` response field, a `page`
  parameter with a default, or `offset` and `limit`. The last two also need a
  response with exactly one list.
- **Type names**: openapi-to-rust names parameter and error enums after the
  operationId. `cargo xtask operation-ids` writes an overlay that reduces
  FastAPI's `{function}_{path}_{method}` to `{function}`, unless that is not
  unique.

## Spec examples

`src/generated/spec_examples.rs` has one test per example body of the spec: it
must deserialize into the type the client uses for that body. An example that
contradicts its own schema is listed, with the reason, under
`[spec_examples.skip]` in `facade.toml`; that list is the only part to
maintain.

Native support in the generator is requested in
[openapi-to-rust#136](https://github.com/gpu-cli/openapi-to-rust/issues/136).

## Releasing

Releases are made by [release-plz](https://release-plz.dev), from the
`Release` workflow, on every push to `main`:

1. It opens or updates a release pull request, with the next version in
   `Cargo.toml` and `Cargo.lock` and the new section of
   [`CHANGELOG.md`](CHANGELOG.md), written from the commits since the last
   release. [cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks)
   compares the public API with the last release: a break makes the next
   version a breaking one (`0.2.x` to `0.3.0`), anything else a patch.
2. Merging that pull request releases: once the checks of the CI pass on
   `main`, the workflow publishes the crate to crates.io, tags the commit
   `v<version>` and creates the GitHub release.

The changelog entries are the commit titles, so write them for users of the
crate. Edit the pull request branch to reword an entry or to choose another
version.

Publishing uses crates.io
[trusted publishing](https://crates.io/docs/trusted-publishing), so the
repository holds no token. The crate must list this repository as a trusted
publisher, with the workflow `release.yml` and the environment `release`.
Required reviewers on that environment make each publication wait for an
approval.

## Updating

- **Spec**: the `Update OpenAPI spec` workflow runs daily and opens a pull
  request when the upstream spec changes. Locally: `generate-sdk --fetch`.
- **Generator**: bump `version`, `rev`, `hash` and `cargoHash` of
  `openapi-to-rust` in `flake.nix`, check that the jiff patch still applies, then `generate-sdk`.
- **Toolchain**: bump `channel` in `rust-toolchain.toml`, then
  `nix flake update rust-overlay` if the pinned overlay does not know that version yet.
- **Lock files and actions**: Renovate (`.github/renovate.json5`) opens a pull
  request a week that refreshes `Cargo.lock` and `flake.lock`, and others for
  the GitHub Actions and the dependencies of `xtask`. Locally: `cargo update`
  and `nix flake update`.
