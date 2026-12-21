//! The bindings metadata of openapi-to-rust (`--bindings-metadata`): every
//! item it generated, with its Rust signature spelled as tokens.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Bindings {
    schema_version: Option<u64>,
    #[serde(default)]
    coverage: Vec<String>,
    pub symbols: Vec<Symbol>,
}

#[derive(Deserialize)]
pub struct Symbol {
    /// `client::HttpClient::list_files`, `types::FileSchema`.
    pub path: String,
    pub name: String,
    /// `method`, `struct`, `alias`, ...
    pub kind: String,
    /// The target of an alias.
    pub rust_type: Option<String>,
    #[serde(default)]
    pub fields: Vec<Field>,
    /// The variants of an enum.
    #[serde(default)]
    pub variants: Vec<Variant>,
    pub signature: Option<Signature>,
    /// The operation of the spec a client method sends.
    pub operation: Option<Operation>,
}

#[derive(Deserialize)]
pub struct Variant {
    pub name: String,
    /// Empty for a variant without a value.
    #[serde(default)]
    pub fields: Vec<Field>,
}

#[derive(Deserialize)]
pub struct Field {
    /// None in a tuple struct.
    pub name: Option<String>,
    pub public: bool,
    pub rust_type: String,
}

#[derive(Deserialize)]
pub struct Signature {
    /// `async fn list_files (& self , page : Option < i64 >) -> Result < .. >`
    pub rust: String,
}

#[derive(Deserialize)]
pub struct Operation {
    pub operation_id: String,
    pub source_json_pointer: String,
    /// `json`, `event_stream`, `binary` or `empty`.
    pub response_kind: String,
}

/// A method of the flat `HttpClient`.
pub struct ClientMethod {
    pub name: String,
    pub signature: syn::Signature,
    /// None for a constructor.
    pub operation: Option<Operation>,
}

impl Bindings {
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let bindings: Self = serde_json::from_str(&text)
            .with_context(|| format!("{} is not bindings metadata", path.display()))?;
        ensure!(
            bindings.schema_version == Some(1),
            "unsupported bindings schema_version {:?}",
            bindings.schema_version
        );
        ensure!(
            bindings.coverage.iter().any(|part| part == "http_client"),
            "the bindings metadata does not cover the HTTP client"
        );
        Ok(bindings)
    }
}

impl Symbol {
    /// The symbol as a method of `HttpClient`, if it is one.
    pub fn into_client_method(self) -> Result<Option<ClientMethod>> {
        if !self.path.starts_with("client::HttpClient::") || self.kind != "method" {
            return Ok(None);
        }
        let signature = self
            .signature
            .with_context(|| format!("{} has no signature", self.path))?;
        let signature = syn::parse_str(&signature.rust).with_context(|| {
            format!(
                "cannot read the signature of {}: `{}`",
                self.path, signature.rust
            )
        })?;
        Ok(Some(ClientMethod {
            name: self.name,
            signature,
            operation: self.operation,
        }))
    }
}

impl ClientMethod {
    /// The names of the arguments after the receiver, with their types.
    pub fn arguments(&self) -> Result<Vec<(&syn::Ident, &syn::Type)>> {
        self.signature
            .inputs
            .iter()
            .filter_map(|input| match input {
                syn::FnArg::Receiver(_) => None,
                syn::FnArg::Typed(argument) => Some(argument),
            })
            .map(|argument| match &*argument.pat {
                syn::Pat::Ident(pattern) => Ok((&pattern.ident, &*argument.ty)),
                _ => anyhow::bail!(
                    "HttpClient::{} has an argument that is not a name",
                    self.name
                ),
            })
            .collect()
    }
}
