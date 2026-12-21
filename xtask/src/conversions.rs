//! Generates the `From` conversions into the unions of the generated types
//! (src/generated/conversions.rs).
//!
//! openapi-to-rust turns a `oneOf` or `anyOf` into an enum with one variant
//! per alternative, each holding a value. A conversion from the type of a
//! variant lets a caller write `value.into()` instead of naming the enum and
//! the variant.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use anyhow::{Context, Result};
use quote::{ToTokens, format_ident, quote};
use syn::Type;
use syn::visit_mut::VisitMut;

use crate::bindings::{Bindings, Symbol};
use crate::rust::{self, Relocate};

/// The variant of what the spec does not list, see `extensible_unions` in
/// openapi-to-rust.toml. Nothing converts into it.
const UNKNOWN_VARIANT: &str = "Unknown";

#[derive(clap::Args)]
pub struct Arguments {
    /// The bindings metadata of openapi-to-rust: the variants of every enum
    #[arg(long)]
    bindings: PathBuf,
    /// conversions.rs, a module of the crate
    #[arg(long)]
    out: PathBuf,
}

/// A type with its aliases replaced by what they stand for: two variants whose
/// types are the same under different names cannot both have a conversion.
fn resolved(rust_type: &Type, aliases: &HashMap<String, Type>) -> Type {
    struct Resolve<'a>(&'a HashMap<String, Type>);
    impl VisitMut for Resolve<'_> {
        fn visit_type_mut(&mut self, rust_type: &mut Type) {
            // An alias of an alias: bounded, in case two name each other.
            for _ in 0..8 {
                match rust::plain_name(rust_type).and_then(|name| self.0.get(&name)) {
                    Some(target) => *rust_type = target.clone(),
                    None => break,
                }
            }
            syn::visit_mut::visit_type_mut(self, rust_type);
        }
    }
    let mut rust_type = rust_type.clone();
    Resolve(aliases).visit_type_mut(&mut rust_type);
    rust_type
}

/// The conversions into `union`: (source type, expression of the variant from
/// `value`), for each variant whose type no other variant has.
fn conversions(
    union: &Symbol,
    aliases: &HashMap<String, Type>,
) -> Result<Vec<(Type, proc_macro2::TokenStream)>> {
    let mut variants = Vec::new();
    for variant in &union.variants {
        // A variant without a value makes this an enumeration of names, where
        // a conversion from `String` would bypass the names.
        let [field] = variant.fields.as_slice() else {
            return Ok(Vec::new());
        };
        if field.name.is_some() {
            return Ok(Vec::new());
        }
        let mut rust_type = rust::parse_type(&field.rust_type)
            .with_context(|| format!("variant {} of {}", variant.name, union.name))?;
        Relocate.visit_type_mut(&mut rust_type);
        variants.push((format_ident!("{}", variant.name), rust_type));
    }

    let key = |rust_type: &Type| resolved(rust_type, aliases).to_token_stream().to_string();
    let itself = union.name.as_str();
    let mut sources = BTreeMap::<String, Vec<(Type, proc_macro2::TokenStream)>>::new();
    for (name, rust_type) in &variants {
        if name == UNKNOWN_VARIANT {
            continue;
        }
        // A boxed value converts from the value itself.
        let (source, variant) = match rust::inner(rust_type, "Box") {
            Some(inner) => (inner, quote!(Self::#name(Box::new(value)))),
            None => (rust_type, quote!(Self::#name(value))),
        };
        sources
            .entry(key(source))
            .or_default()
            .push((source.clone(), variant));
    }
    let mut found = Vec::new();
    for (key, mut same) in sources {
        // `From<T> for T` exists already.
        if same.len() != 1 || key == itself {
            continue;
        }
        let (source, variant) = same.remove(0);
        if key == "String" {
            found.push((
                syn::parse_quote!(&str),
                quote!(Self::from(value.to_owned())),
            ));
        }
        found.push((source, variant));
    }
    Ok(found)
}

pub fn run(arguments: Arguments) -> Result<()> {
    let bindings = Bindings::read(&arguments.bindings)?;
    let of_types = |symbol: &&Symbol| {
        symbol
            .path
            .strip_prefix("types::")
            .is_some_and(|name| !name.contains("::"))
    };
    let mut aliases = HashMap::new();
    for symbol in bindings.symbols.iter().filter(of_types) {
        if symbol.kind == "alias"
            && let Some(target) = &symbol.rust_type
        {
            aliases.insert(symbol.name.clone(), rust::parse_type(target)?);
        }
    }

    let mut unions = bindings
        .symbols
        .iter()
        .filter(of_types)
        .filter(|symbol| symbol.kind == "enum")
        .collect::<Vec<_>>();
    unions.sort_by(|a, b| a.name.cmp(&b.name));
    let mut items = Vec::new();
    for union in unions {
        let name = rust::ident(&union.name)?;
        for (source, variant) in conversions(union, &aliases)? {
            items.push(quote! {
                impl From<#source> for #name {
                    fn from(value: #source) -> Self {
                        #variant
                    }
                }
            });
        }
    }

    let module = rust::module_docs(
        "Conversions into the unions of the generated types: `value.into()`\n\
         instead of `Union::Variant(value)`.\n\
         \n\
         Generated by `cargo xtask conversions`. Do not edit manually.\n\
         \n\
         A union converts from the type of each of its variants, unless two\n\
         variants have the same type, and from `&str` when a variant is a\n\
         `String`. A boxed variant converts from the value it boxes.",
    );
    let blank = rust::blank_line();
    let items = rust::spaced(items);
    let file = rust::format(quote! {
        #module

        #blank
        use crate::generated::types::*;

        #items
    })?;
    std::fs::write(&arguments.out, file)
        .with_context(|| format!("cannot write {}", arguments.out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The source types of the conversions into an enum with these variants.
    fn sources(variants: &[(&str, &[&str])], aliases: &[(&str, &str)]) -> Vec<String> {
        let variants = variants
            .iter()
            .map(|(name, types)| {
                let fields = types
                    .iter()
                    .map(|rust_type| serde_json::json!({ "public": true, "rust_type": rust_type }))
                    .collect::<Vec<_>>();
                serde_json::json!({ "name": name, "fields": fields })
            })
            .collect::<Vec<_>>();
        let union: Symbol = serde_json::from_value(serde_json::json!({
            "path": "types::Content", "name": "Content", "kind": "enum", "variants": variants,
        }))
        .unwrap();
        let aliases = aliases
            .iter()
            .map(|(name, target)| ((*name).to_owned(), rust::parse_type(target).unwrap()))
            .collect();
        conversions(&union, &aliases)
            .unwrap()
            .iter()
            .map(|(source, _)| source.to_token_stream().to_string())
            .collect()
    }

    #[test]
    fn converts_from_each_variant() {
        assert_eq!(
            sources(
                &[
                    ("String", &["String"]),
                    ("Chunks", &["Vec < Chunk >"]),
                    ("Tree", &["Box < Tree >"]),
                    ("Unknown", &["serde_json :: Value"]),
                ],
                &[]
            ),
            ["& str", "String", "Tree", "Vec < Chunk >"]
        );
    }

    #[test]
    fn leaves_out_what_is_ambiguous() {
        // Two variants of the same type, one of them under another name.
        assert_eq!(
            sources(
                &[
                    ("Text", &["String"]),
                    ("Name", &["Name"]),
                    ("Count", &["i64"])
                ],
                &[("Name", "String")]
            ),
            ["i64"]
        );
        // The union itself, boxed.
        assert!(sources(&[("Nested", &["Box < Content >"])], &[]).is_empty());
        // An enumeration of names, open to others.
        assert!(sources(&[("Small", &[]), ("Custom", &["String"])], &[]).is_empty());
    }
}
