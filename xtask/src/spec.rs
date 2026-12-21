//! What the commands share about the OpenAPI spec and its names.

use anyhow::{Context, Result};
use serde_json::Value;

pub const HTTP_METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

/// `Beta.Libraries` and `betaLibraries` both give `beta_libraries` and
/// `betalibraries`: words are split on punctuation only, never on case.
pub fn snake(text: &str) -> String {
    text.split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("_")
        .to_ascii_lowercase()
}

pub fn pascal(text: &str) -> String {
    snake(text)
        .split('_')
        .map(|word| {
            let mut characters = word.chars();
            let first = characters
                .next()
                .map(|character| character.to_ascii_uppercase());
            first.into_iter().chain(characters).collect::<String>()
        })
        .collect()
}

/// A path as FastAPI spells it in its default operationId,
/// `{function}_{path}_{method}`: every non-word character becomes `_`.
pub fn fastapi_path(path: &str) -> String {
    path.chars()
        .map(|character| {
            if character.is_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

/// JSON pointer of an operation in the spec, as the bindings metadata gives it.
pub fn json_pointer(path: &str, http_method: &str) -> String {
    format!(
        "/paths/{}/{http_method}",
        path.replace('~', "~0").replace('/', "~1")
    )
}

/// Follows `$ref`s until a node that is not one.
pub fn resolve<'a>(spec: &'a Value, mut node: &'a Value) -> Result<&'a Value> {
    while let Some(reference) = node.get("$ref").and_then(Value::as_str) {
        let pointer = reference.strip_prefix('#').unwrap_or(reference);
        node = spec
            .pointer(pointer)
            .with_context(|| format!("the spec has nothing at {reference}"))?;
    }
    Ok(node)
}

/// A string field of a spec object, trimmed; empty when absent.
pub fn text<'a>(node: &'a Value, key: &str) -> &'a str {
    node.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
}

/// The path items of the spec, in its order.
pub fn paths(spec: &Value) -> Result<&serde_json::Map<String, Value>> {
    spec.get("paths")
        .and_then(Value::as_object)
        .context("the spec has no paths")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(snake("Beta.Libraries"), "beta_libraries");
        assert_eq!(snake("__get__file-id__"), "get_file_id");
        assert_eq!(snake("userExample"), "userexample");
        assert_eq!(pascal("beta.libraries"), "BetaLibraries");
        assert_eq!(pascal("OCR"), "Ocr");
        assert_eq!(fastapi_path("/v1/files/{file_id}"), "_v1_files__file_id_");
    }

    #[test]
    fn pointers() {
        assert_eq!(json_pointer("/v1/a~b", "get"), "/paths/~1v1~1a~0b/get");
        let spec = serde_json::json!({"components": {"a/b": {"$ref": "#/components/c"}, "c": {"type": "string"}}});
        let node = serde_json::json!({"$ref": "#/components/a~1b"});
        assert_eq!(resolve(&spec, &node).unwrap()["type"], "string");
    }
}
