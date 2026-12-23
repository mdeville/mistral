# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.3](https://github.com/mdeville/mistral-rs/compare/v0.2.2...v0.2.3) - 2026-12-23

### Fixed

- send multipart requests when retries are on ([#20](https://github.com/mdeville/mistral-rs/pull/20))

### Other

- add examples for embeddings, tools, structured output, files and conversations ([#18](https://github.com/mdeville/mistral-rs/pull/18))

## [0.2.2](https://github.com/mdeville/mistral-rs/compare/v0.2.1...v0.2.2) - 2026-12-21

### Other

- Add builders for the paginated list methods ([#14](https://github.com/mdeville/mistral-rs/pull/14))
- Add typed streaming methods and conversions into unions ([#13](https://github.com/mdeville/mistral-rs/pull/13))
- Show the README as the front page of the documentation ([#12](https://github.com/mdeville/mistral-rs/pull/12))
- Audit the dependencies with cargo-deny ([#8](https://github.com/mdeville/mistral-rs/pull/8))
- Keep the lock files and the actions up to date with Renovate ([#6](https://github.com/mdeville/mistral-rs/pull/6))

## [0.2.1](https://github.com/mdeville/mistral-rs/compare/v0.2.0...v0.2.1) - 2026-12-21

### Other

- Raise the minimum Rust version to 1.89 ([#4](https://github.com/mdeville/mistral-rs/pull/4))
- Make the releases with release-plz ([#1](https://github.com/mdeville/mistral-rs/pull/1))
- Port the generators and checks from Python to an xtask crate

## [0.2.0] - 2026-12-21

### Added

- `*_paginated` methods on 41 list operations, for example
  `client.files().list_paginated(..)`: a stream of the pages, which follows
  the cursor, page number or offset of the operation.
- `examples/ocr.rs`.

### Changed

- **Breaking**: operations whose operationId had FastAPI's default form are
  named after their function only. This shortens the methods of the flat
  `HttpClient` and the builders, parameter enums and error enums derived from
  them: `OcrV1OcrPostBuilder` becomes `OcrBuilder`, and
  `GetManagedIndexSummaryV1ContextSearchIndexesIndexNameSummaryFieldLanguageGetLanguage`
  becomes `GetManagedIndexSummaryLanguage`. The calls of the grouped `Client`
  keep their names.
- **Breaking**: `Client::new`, `Client::from_env` and `Client::with_config`
  give up on a connection that takes more than 10 seconds to establish and on
  a response that sends nothing for 120 seconds. There was no timeout before.
  Pass a `reqwest::Client` to `Client::with_client` for other limits.

## [0.1.0] - 2026-12-21

First release.

- `Client`, with the operations of the Mistral API grouped by tag:
  `client.chat().complete(..)`, `client.files().list(..)`.
- `Client::from_env`, which reads `MISTRAL_API_KEY`.
- Request builders, server-sent event streams and binary streams.
- Open enums and unions: a value the spec does not list yet deserializes to
  `Custom(String)` or `Unknown(serde_json::Value)`.
