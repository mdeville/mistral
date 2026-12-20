# mistral-sdk

Rust SDK for the [Mistral AI API](https://docs.mistral.ai/api/), generated from
the [OpenAPI spec](https://docs.mistral.ai/openapi.yaml) with
[openapi-to-rust](https://github.com/gpu-cli/openapi-to-rust).

## Usage

```rust
use mistral_sdk::{
    ChatCompletionRequestMessagesItemUnion, HttpClient, UserMessage, UserMessageContent,
};

let client = HttpClient::new().with_api_key(std::env::var("MISTRAL_API_KEY")?);
let response = client
    .chat_completion_v1_chat_completions_post_builder(
        vec![ChatCompletionRequestMessagesItemUnion::UserMessage(UserMessage {
            content: Some(UserMessageContent::String("Hello".into())),
            role: None,
        })],
        "mistral-small-latest".to_string(),
    )
    .send()
    .await?;
```

[`examples/chat.rs`](examples/chat.rs) shows a buffered and a streamed chat
completion: `MISTRAL_API_KEY=... cargo run --example chat`.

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
| `generate-sdk --check` | Fail if `src/generated` is stale |
| `cargo test` | Wire-format tests for the generated types |

## Layout

| Path | Role |
| --- | --- |
| `openapi.yaml` | Verbatim copy of the upstream spec |
| `overlays/fixes.overlay.yaml` | Corrections to the spec, applied at generation time |
| `openapi-to-rust.toml` | Generator configuration |
| `src/generated/` | Generated code. Do not edit |
| `nix/openapi-to-rust-jiff.patch` | Adds the `jiff` date strategy to the generator |
| `flake.nix` | Packages the generator and defines the dev shell |

`Cargo.toml` dependencies mirror `src/generated/REQUIRED_DEPS.toml`, which the
generator rewrites; update `Cargo.toml` when that file changes.

## Updating

- **Spec**: the `Update OpenAPI spec` workflow runs daily and opens a pull
  request when the upstream spec changes. Locally: `generate-sdk --fetch`.
- **Generator**: bump `version`, `rev`, `hash` and `cargoHash` of
  `openapi-to-rust` in `flake.nix`, check that the jiff patch still applies, then `generate-sdk`.
- **Toolchain**: bump `channel` in `rust-toolchain.toml`, then
  `nix flake update rust-overlay` if the pinned overlay does not know that version yet.
- **nixpkgs**: `nix flake update`.
