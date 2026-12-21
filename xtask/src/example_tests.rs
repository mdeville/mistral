//! Generates the tests that deserialize the examples of the spec.
//!
//! The spec gives example bodies for some requests and responses. Each one
//! must deserialize into the Rust type the generated client uses for that
//! body: a failure means the spec, an overlay or the generator disagrees with
//! what the API is documented to send.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use proc_macro2::Literal;
use quote::quote;
use serde_json::Value;

use crate::bindings::{Bindings, ClientMethod};
use crate::rust;
use crate::spec::{self, HTTP_METHODS, snake};

#[derive(clap::Args)]
pub struct Arguments {
    /// The effective spec (after overlays), as JSON
    #[arg(long)]
    spec: PathBuf,
    /// The bindings metadata of openapi-to-rust: the Rust type of the request
    /// and of the response of every generated client method
    #[arg(long)]
    bindings: PathBuf,
    /// facade.toml: under [spec_examples], the examples known to be wrong
    #[arg(long)]
    names: PathBuf,
    /// spec_examples.rs, a test module of the crate
    #[arg(long)]
    out: PathBuf,
}

struct Test<'a> {
    name: String,
    rust_type: syn::Type,
    example: &'a Value,
}

/// (name, value) of the examples of a media type object.
fn examples_of<'a>(spec: &'a Value, media: &'a Value) -> Result<Vec<(&'a str, &'a Value)>> {
    let mut found = Vec::new();
    if let Some(example) = media.get("example") {
        found.push(("example", example));
    }
    for (name, example) in media
        .get("examples")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if let Some(value) = spec::resolve(spec, example)?.get("value") {
            found.push((name.as_str(), value));
        }
    }
    Ok(found)
}

/// The JSON body of a request or response object.
fn json_media<'a>(spec: &'a Value, body: &'a Value) -> Result<Option<&'a Value>> {
    Ok(spec::resolve(spec, body)?.pointer("/content/application~1json"))
}

/// A raw string literal, which shows the example as it is.
fn raw_string(text: &str) -> Result<Literal> {
    let mut hashes = "#".to_owned();
    while text.contains(&format!("\"{hashes}")) {
        hashes.push('#');
    }
    let literal = format!("r{hashes}\"{text}\"{hashes}");
    literal
        .parse()
        .ok()
        .with_context(|| format!("cannot write an example as a string: {text}"))
}

pub fn run(arguments: Arguments) -> Result<()> {
    let text = std::fs::read_to_string(&arguments.spec)
        .with_context(|| format!("cannot read {}", arguments.spec.display()))?;
    let spec: Value = serde_json::from_str(&text)?;
    let names: toml::Table = std::fs::read_to_string(&arguments.names)
        .with_context(|| format!("cannot read {}", arguments.names.display()))?
        .parse()?;
    let skipped = (|| names.get("spec_examples")?.get("skip")?.as_table())()
        .cloned()
        .unwrap_or_default();

    // JSON pointer of the operation -> its plain client method: buffered JSON
    // response, every parameter as an argument.
    let mut methods = HashMap::<String, ClientMethod>::new();
    for symbol in Bindings::read(&arguments.bindings)?.symbols {
        let Some(method) = symbol.into_client_method()? else {
            continue;
        };
        if let Some(operation) = &method.operation
            && method.name == snake(&operation.operation_id)
        {
            methods.insert(operation.source_json_pointer.clone(), method);
        }
    }

    let mut tests = BTreeMap::<String, Test>::new();
    let mut used_skips = BTreeSet::new();
    let mut add = |kind: &str, operation_id: &str, example: (&str, _), rust_type: &syn::Type| {
        let key = format!("{kind}.{operation_id}.{}", example.0);
        if skipped.contains_key(&key) {
            used_skips.insert(key);
            return Ok(());
        }
        let name = snake(&format!("{kind}_{operation_id}_{}", example.0));
        let test = Test {
            name: name.clone(),
            rust_type: rust_type.clone(),
            example: example.1,
        };
        ensure!(
            tests.insert(name.clone(), test).is_none(),
            "two examples give the test name {name}"
        );
        Ok(())
    };

    for (path, item) in spec::paths(&spec)? {
        for http_method in HTTP_METHODS {
            let Some(operation) = item.get(http_method) else {
                continue;
            };
            let Some(method) = methods.get(&spec::json_pointer(path, http_method)) else {
                continue;
            };
            let Some(kind) = method
                .operation
                .as_ref()
                .map(|operation| operation.response_kind.as_str())
            else {
                continue;
            };
            let operation_id = operation
                .get("operationId")
                .and_then(Value::as_str)
                .unwrap_or_default();

            let request = method
                .arguments()?
                .into_iter()
                .find(|(name, _)| *name == "request");
            if let (Some(body), Some((_, rust_type))) = (operation.get("requestBody"), request)
                && let Some(media) = json_media(&spec, body)?
            {
                for example in examples_of(&spec, media)? {
                    add("request", operation_id, example, rust_type)?;
                }
            }

            if kind != "json" {
                continue;
            }
            let Some((returned, _)) = rust::result_types(&method.signature.output) else {
                bail!(
                    "cannot read the response type of HttpClient::{}",
                    method.name
                );
            };
            for (status, response) in operation
                .get("responses")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                if status.starts_with('2')
                    && let Some(media) = json_media(&spec, response)?
                {
                    for example in examples_of(&spec, media)? {
                        add("response", operation_id, example, returned)?;
                    }
                }
            }
        }
    }

    if let Some(key) = skipped.keys().find(|key| !used_skips.contains(*key)) {
        bail!(
            "{}: [spec_examples] skips {key}, which is not an example of the spec",
            arguments.names.display()
        );
    }

    let module = rust::module_docs(
        "The example bodies of the spec deserialize into the generated types.\n\
         \n\
         Generated by `cargo xtask example-tests`. Do not edit manually: an\n\
         example that is wrong in the spec goes under `[spec_examples]` in\n\
         `facade.toml`.",
    );
    let blank = rust::blank_line();
    let functions = tests
        .values()
        .map(|test| {
            let name = rust::ident(&test.name)?;
            let rust_type = &test.rust_type;
            let example = raw_string(&serde_json::to_string_pretty(test.example)?)?;
            Ok(quote! {
                #blank
                #[test]
                fn #name() {
                    check::<#rust_type>(#example);
                }
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let file = quote! {
        #module

        #blank
        #[allow(unused_imports)]
        use crate::generated::client::*;
        #[allow(unused_imports)]
        use crate::generated::types::*;

        #blank
        #[track_caller]
        fn check<T: serde::de::DeserializeOwned>(example: &str) {
            if let Err(error) = serde_json::from_str::<T>(example) {
                panic!("the example is not a {}: {error}", std::any::type_name::<T>());
            }
        }

        #(#functions)*
    };
    std::fs::write(&arguments.out, rust::format(file)?)
        .with_context(|| format!("cannot write {}", arguments.out.display()))?;
    eprintln!(
        "xtask example-tests: {} examples, {} skipped",
        tests.len(),
        used_skips.len()
    );
    Ok(())
}
