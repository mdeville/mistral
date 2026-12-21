//! Helpers to read the Rust the bindings metadata describes, and to write Rust.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use proc_macro2::{Ident, Span, TokenStream};
use quote::quote;
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{GenericArgument, PathArguments, ReturnType, Type};

/// An identifier, raw when the name is a keyword.
pub fn ident(name: &str) -> Result<Ident> {
    let mut characters = name.chars();
    let starts = characters
        .next()
        .is_some_and(|first| first == '_' || first.is_alphabetic());
    ensure!(
        starts && characters.all(|character| character == '_' || character.is_alphanumeric()),
        "`{name}` is not an identifier"
    );
    // syn does not know the keyword of the 2024 edition.
    if name != "gen" && syn::parse_str::<Ident>(name).is_ok() {
        return Ok(Ident::new(name, Span::call_site()));
    }
    ensure!(
        !matches!(name, "_" | "self" | "Self" | "super" | "crate"),
        "`{name}` cannot be used as a name, even raw"
    );
    Ok(Ident::new_raw(name, Span::call_site()))
}

/// A type spelled as tokens: `Vec < Foo >`.
pub fn parse_type(tokens: &str) -> Result<Type> {
    syn::parse_str(tokens).with_context(|| format!("`{tokens}` is not a Rust type"))
}

/// The name of a type that is a plain name: `Foo`, not `Vec<Foo>` or `a::Foo`.
pub fn plain_name(rust_type: &Type) -> Option<String> {
    let Type::Path(path) = rust_type else {
        return None;
    };
    let ident = path
        .qself
        .is_none()
        .then(|| path.path.get_ident())
        .flatten()?;
    Some(ident.to_string())
}

/// The type arguments of `Name<..>`.
fn arguments<'a>(rust_type: &'a Type, name: &str) -> Option<Vec<&'a Type>> {
    let Type::Path(path) = rust_type else {
        return None;
    };
    if path.qself.is_some() || path.path.segments.len() != 1 {
        return None;
    }
    let segment = &path.path.segments[0];
    let PathArguments::AngleBracketed(generics) = &segment.arguments else {
        return None;
    };
    if segment.ident != name {
        return None;
    }
    generics
        .args
        .iter()
        .map(|argument| match argument {
            GenericArgument::Type(inner) => Some(inner),
            _ => None,
        })
        .collect()
}

/// `T` of `Name<T>`: `inner(ty, "Option")`.
pub fn inner<'a>(rust_type: &'a Type, name: &str) -> Option<&'a Type> {
    match arguments(rust_type, name)?.as_slice() {
        [inner] => Some(inner),
        _ => None,
    }
}

/// `(T, E)` of a `-> Result<T, E>`.
pub fn result_types(output: &ReturnType) -> Option<(&Type, &Type)> {
    let ReturnType::Type(_, returned) = output else {
        return None;
    };
    match arguments(returned, "Result")?.as_slice() {
        [ok, error] => Some((ok, error)),
        _ => None,
    }
}

/// Whether a type has an `impl Trait` anywhere in it.
pub fn has_impl_trait(rust_type: &Type) -> bool {
    struct Finder(bool);
    impl Visit<'_> for Finder {
        fn visit_type_impl_trait(&mut self, _: &syn::TypeImplTrait) {
            self.0 = true;
        }
    }
    let mut finder = Finder(false);
    finder.visit_type(rust_type);
    finder.0
}

/// Makes the paths of the generated client module resolve from `facade.rs`:
/// `super::sse::..` there is `crate::generated::sse::..` here.
pub struct Relocate;

impl VisitMut for Relocate {
    fn visit_path_mut(&mut self, path: &mut syn::Path) {
        let mut names = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string());
        if path.leading_colon.is_none()
            && names.next().as_deref() == Some("super")
            && names.next().as_deref() == Some("sse")
        {
            let rest = path.segments.iter().skip(1);
            *path = syn::parse_quote!(crate::generated::#(#rest)::*);
        }
        syn::visit_mut::visit_path_mut(self, path);
    }
}

/// Replaces the anonymous lifetime `'_` by `'a`.
pub struct NameLifetime;

impl VisitMut for NameLifetime {
    fn visit_lifetime_mut(&mut self, lifetime: &mut syn::Lifetime) {
        if lifetime.ident == "_" {
            *lifetime = syn::parse_quote!('a);
        }
    }
}

/// Doc attributes for a text, one per line. With `#!`, for a module.
fn doc_attributes(text: &str, inner: bool) -> TokenStream {
    let mut in_fence = false;
    let lines = text.lines().map(|line| {
        let mut line = line.trim_end().to_owned();
        // Untagged code fences would be compiled as Rust doctests.
        if line.trim_start().starts_with("```") {
            if !in_fence && line.trim() == "```" {
                line = line.replace("```", "```text");
            }
            in_fence = !in_fence;
        }
        let line = if line.is_empty() {
            line
        } else {
            format!(" {line}")
        };
        if inner {
            quote!(#![doc = #line])
        } else {
            quote!(#[doc = #line])
        }
    });
    lines.collect()
}

/// What [`blank_line`] leaves in the source for [`format`] to find.
const BLANK_LINE: &str = "@blank-line@";

/// An attribute for the next item, which puts a blank line before it.
///
/// Tokens have no layout and prettyplease separates items by a line break
/// only, so the blank lines of the generated code are all asked for.
pub fn blank_line() -> TokenStream {
    quote!(#[doc = #BLANK_LINE])
}

/// The items, with a blank line before each.
pub fn spaced(items: impl IntoIterator<Item = TokenStream>) -> TokenStream {
    let blank = blank_line();
    items.into_iter().map(|item| quote!(#blank #item)).collect()
}

pub fn docs(text: &str) -> TokenStream {
    doc_attributes(text, false)
}

pub fn module_docs(text: &str) -> TokenStream {
    doc_attributes(text, true)
}

/// The source of a file, formatted.
///
/// prettyplease lays the tokens out and turns the doc attributes back into
/// comments; rustfmt then gives the style of the rest of the crate, and drops
/// the blank lines that open a block.
pub fn format(file: TokenStream) -> Result<String> {
    let file = syn::parse2(file).context("the generated code is not a Rust file")?;
    let marker = format!("///{BLANK_LINE}");
    let source = prettyplease::unparse(&file)
        .lines()
        .map(|line| if line.trim() == marker { "" } else { line })
        .collect::<Vec<_>>()
        .join("\n");
    let mut rustfmt = Command::new("rustfmt")
        .args(["--edition", "2024", "--emit", "stdout"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run rustfmt")?;
    let mut input = rustfmt.stdin.take().context("rustfmt has no input")?;
    // rustfmt reads everything before it writes, so this cannot block.
    input.write_all(source.as_bytes())?;
    drop(input);
    let output = rustfmt.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "rustfmt rejected the generated code:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(String::from_utf8(output.stdout)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_are_raw() {
        assert_eq!(ident("list").unwrap().to_string(), "list");
        assert_eq!(ident("move").unwrap().to_string(), "r#move");
        assert_eq!(ident("gen").unwrap().to_string(), "r#gen");
        assert!(ident("self").is_err());
        assert!(ident("2fa").is_err());
    }

    #[test]
    fn reads_types() {
        let optional = parse_type("Option < Vec < Foo > >").unwrap();
        let list = inner(&optional, "Option").unwrap();
        assert_eq!(
            plain_name(inner(list, "Vec").unwrap()).as_deref(),
            Some("Foo")
        );
        assert!(inner(&optional, "Vec").is_none());
        assert!(has_impl_trait(
            &parse_type("Option < impl AsRef < str > >").unwrap()
        ));
        // Not an `impl Trait`, whatever its name contains.
        assert!(!has_impl_trait(&parse_type("Simple").unwrap()));
    }

    #[test]
    fn relocates_paths() {
        let mut rust_type =
            parse_type("Result < super :: sse :: SseStream < Foo > , Error >").unwrap();
        Relocate.visit_type_mut(&mut rust_type);
        assert_eq!(
            rust_type,
            parse_type("Result<crate::generated::sse::SseStream<Foo>, Error>").unwrap()
        );
    }

    #[test]
    fn tags_bare_fences() {
        let attributes = docs("Text\n```\ncode\n```\n```json\n{}\n```").to_string();
        assert_eq!(attributes.matches("```text").count(), 1);
        assert_eq!(attributes.matches("```json").count(), 1);
    }
}
