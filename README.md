# mistral-rs

[![crates.io](https://img.shields.io/crates/v/mistral-rs.svg)](https://crates.io/crates/mistral-rs)
[![docs.rs](https://img.shields.io/docsrs/mistral-rs)](https://docs.rs/mistral-rs)
[![CI](https://github.com/mdeville/mistral-rs/actions/workflows/release.yml/badge.svg)](https://github.com/mdeville/mistral-rs/actions/workflows/release.yml)
[![MSRV](https://img.shields.io/crates/msrv/mistral-rs)](https://github.com/mdeville/mistral-rs/blob/main/Cargo.toml)
[![License: MIT](https://img.shields.io/crates/l/mistral-rs)](https://github.com/mdeville/mistral-rs/blob/main/LICENSE)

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
| `list_paginated(..)`, `list_paginated_builder(required..)` then `.send()` | Every page of a list operation, as a stream |

[`src/generated/FACADE_METHODS.md`](https://github.com/mdeville/mistral-rs/blob/main/src/generated/FACADE_METHODS.md) lists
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
| [`chat`](https://github.com/mdeville/mistral-rs/blob/main/examples/chat.rs) | Listing the models, then a buffered and a streamed chat completion |
| [`ocr`](https://github.com/mdeville/mistral-rs/blob/main/examples/ocr.rs) | Extracting the text of a PDF given by URL |
| [`embeddings`](https://github.com/mdeville/mistral-rs/blob/main/examples/embeddings.rs) | Embedding sentences and ranking them by similarity to a question |
| [`tools`](https://github.com/mdeville/mistral-rs/blob/main/examples/tools.rs) | Function calling: the model calls a function of the program and answers with its result |
| [`structured`](https://github.com/mdeville/mistral-rs/blob/main/examples/structured.rs) | An answer that follows a JSON schema, read into a Rust type |
| [`files`](https://github.com/mdeville/mistral-rs/blob/main/examples/files.rs) | Uploading a file, listing with pagination, downloading and deleting |
| [`conversation`](https://github.com/mdeville/mistral-rs/blob/main/examples/conversation.rs) | A conversation (beta) streamed as typed events |

A `*_paginated` method takes the arguments of the plain one and requests the
following pages as the stream is polled. Where the plain method has a
`*_builder`, the paginated one has a `*_paginated_builder`:

```rust
use futures_util::TryStreamExt;

let mut pages = client.files().list_paginated_builder().page_size(100).send();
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

## Contributing

[`CONTRIBUTING.md`](https://github.com/mdeville/mistral-rs/blob/main/CONTRIBUTING.md)
describes the development setup, how the code is generated and how releases
are made.
