//! The `*_paginated` methods: a stream of the pages of a list operation.

use std::collections::HashMap;

use anyhow::{Result, ensure};
use proc_macro2::{Ident, Literal, TokenStream};
use quote::{format_ident, quote};
use syn::Type;
use syn::visit_mut::VisitMut;

use super::{FacadeMethod, Operation, deprecation, group_signature};
use crate::bindings::ClientMethod;
use crate::rust::{self, Relocate};

/// Suffix of the method that streams the pages of a list operation.
pub const SUFFIX: &str = "_paginated";

/// Request parameter holding the position of a page -> response field holding
/// the position of the next one.
const NEXT_TOKEN: [(&str, &str); 3] = [
    ("cursor", "next_cursor"),
    ("page_token", "next_page_token"),
    ("next_page_token", "next_page_token"),
];

/// A type of the generated `types` module, as far as pagination looks at it.
pub enum Shape {
    /// The public named fields of a struct.
    Struct(Vec<(String, Type)>),
    Alias(Box<Type>),
}

/// How to walk the pages of an operation.
pub struct Plan {
    /// The type of a page, and of the error of a request.
    ok: Type,
    error: Type,
    style: Style,
}

enum Style {
    /// A `cursor` or `page_token` parameter, and a `next_cursor` or
    /// `next_page_token` field in the response.
    Token {
        parameter: &'static str,
        field: &'static str,
        nested: bool,
    },
    /// A `page` parameter with a default in the spec.
    Page { first: i64, items: Items },
    /// `offset` and `limit` parameters.
    Offset { items: Items },
}

/// Where the items of a page are, to count them.
enum Items {
    /// The page is a list.
    Page,
    /// The only list field of the page.
    Field(Ident),
    OptionalField(Ident),
}

impl Items {
    fn count(&self, page: &Ident) -> TokenStream {
        match self {
            Self::Page => quote!(#page.len()),
            Self::Field(field) => quote!(#page.#field.len()),
            Self::OptionalField(field) => {
                quote!(#page.#field.as_ref().map_or(0, |items| items.len()))
            }
        }
    }
}

impl Style {
    /// The parameter that moves from page to page.
    fn parameter(&self) -> &'static str {
        match self {
            Self::Token { parameter, .. } => parameter,
            Self::Page { .. } => "page",
            Self::Offset { .. } => "offset",
        }
    }
}

fn is(rust_type: &Type, tokens: &str) -> bool {
    rust::parse_type(tokens).is_ok_and(|expected| *rust_type == expected)
}

/// `Vec<..>` or `Option<Vec<..>>`.
fn is_list(rust_type: &Type) -> bool {
    let rust_type = rust::inner(rust_type, "Option").unwrap_or(rust_type);
    rust::inner(rust_type, "Vec").is_some()
}

/// How to walk the pages of an operation, or None if it has none we can follow.
///
/// The conventions of [`Style`] are recognized from the Rust signature of the
/// plain client method and the fields of its response. `page` and `offset`
/// also need a response that is a list or has exactly one list field: its
/// length tells the last page.
pub fn plan(
    operation: &Operation,
    method: &ClientMethod,
    shapes: &HashMap<String, Shape>,
) -> Result<Option<Plan>> {
    let json = method
        .operation
        .as_ref()
        .is_some_and(|operation| operation.response_kind == "json");
    if operation.http_method != "get" || !json {
        return Ok(None);
    }
    let Some((ok, error)) = rust::result_types(&method.signature.output) else {
        return Ok(None);
    };
    let arguments = method.arguments()?;
    // Arguments are kept for the following requests, so they must be owned.
    let owned = |rust_type: &Type| {
        !rust::has_impl_trait(rust_type)
            || is(rust_type, "impl AsRef<str>")
            || is(rust_type, "Option<impl AsRef<str>>")
    };
    if !arguments.iter().all(|(_, rust_type)| owned(rust_type)) {
        return Ok(None);
    }
    let argument = |name: &str| {
        arguments
            .iter()
            .find(|(argument, _)| *argument == name)
            .map(|(_, rust_type)| *rust_type)
    };

    let shape = |rust_type: &Type| rust::plain_name(rust_type).and_then(|name| shapes.get(&name));
    let response = match shape(ok) {
        Some(Shape::Alias(target)) => target,
        _ => ok,
    };
    let no_fields = Vec::new();
    let (fields, items) = if rust::inner(response, "Vec").is_some() {
        (&no_fields, Some(Items::Page))
    } else if let Some(Shape::Struct(fields)) = shape(response) {
        let mut lists = fields.iter().filter(|(_, rust_type)| is_list(rust_type));
        let items = match (lists.next(), lists.next()) {
            (Some((name, rust_type)), None) if rust::inner(rust_type, "Vec").is_some() => {
                Some(Items::Field(rust::ident(name)?))
            }
            (Some((name, _)), None) => Some(Items::OptionalField(rust::ident(name)?)),
            _ => None,
        };
        (fields, items)
    } else {
        return Ok(None);
    };
    let field = |name: &str| {
        fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, rust_type)| rust_type)
    };

    let style = 'style: {
        for (parameter, next) in NEXT_TOKEN {
            let follows = argument(parameter)
                .is_some_and(|rust_type| is(rust_type, "Option<impl AsRef<str>>"));
            let nested = field(next).and_then(|rust_type| {
                let nested = is(rust_type, "Option<Option<String>>");
                (nested || is(rust_type, "Option<String>")).then_some(nested)
            });
            if let Some(nested) = nested.filter(|_| follows) {
                break 'style Style::Token {
                    parameter,
                    field: next,
                    nested,
                };
            }
        }
        let numbered =
            |name: &str| argument(name).is_some_and(|rust_type| is(rust_type, "Option<i64>"));
        let Some(items) = items else { return Ok(None) };
        if numbered("page")
            && let Some(first) = operation
                .query_defaults
                .get("page")
                .and_then(serde_json::Value::as_i64)
        {
            Style::Page { first, items }
        } else if numbered("offset") && argument("limit").is_some() {
            Style::Offset { items }
        } else {
            return Ok(None);
        }
    };
    Ok(Some(Plan {
        ok: ok.clone(),
        error: error.clone(),
        style,
    }))
}

pub fn emit(facade: &FacadeMethod, plan: &Plan) -> Result<TokenStream> {
    let FacadeMethod {
        name,
        operation,
        method,
        ..
    } = facade;
    let target = rust::ident(&method.name)?;
    let driver = format_ident!("{}", plan.style.parameter());
    let page = format_ident!("pagination_page");

    let mut own = Vec::new(); // statements taking ownership of the borrowed arguments
    let mut passed = Vec::new(); // the arguments of one request
    let mut kept = Vec::new(); // arguments cloned for each request
    for (argument, rust_type) in method.arguments()? {
        ensure!(
            !["pagination_client", "pagination_state", "pagination_page"]
                .iter()
                .any(|local| argument == local),
            "HttpClient::{} has an argument named {argument}",
            method.name
        );
        if *argument == driver {
            passed.push(match plan.style {
                Style::Token { .. } => quote!(#driver.as_deref()),
                Style::Page { .. } | Style::Offset { .. } => quote!(Some(#driver)),
            });
            continue;
        }
        kept.push(argument);
        if is(rust_type, "Option<impl AsRef<str>>") {
            own.push(quote!(let #argument = #argument.map(|value| value.as_ref().to_owned());));
            passed.push(quote!(#argument.as_deref()));
        } else if is(rust_type, "impl AsRef<str>") {
            own.push(quote!(let #argument = #argument.as_ref().to_owned();));
            passed.push(quote!(#argument.as_str()));
        } else {
            passed.push(quote!(#argument));
        }
    }
    let request = quote!(let #page = pagination_client.#target(#(#passed),*).await?;);
    let clones = (!kept.is_empty()).then(|| quote!(let (#(#kept,)*) = (#(#kept.clone(),)*);));

    let (about, first, next) = match &plan.style {
        Style::Token {
            parameter,
            field,
            nested,
        } => {
            let field = format_ident!("{field}");
            let flatten = nested.then(|| quote!(.flatten()));
            (
                format!(
                    "Follows `{field}` until the response has none. The first request uses the given `{parameter}`."
                ),
                quote!(Some(#driver.map(|value| value.as_ref().to_owned()))),
                quote! {
                    let next = #page.#field.clone() #flatten.filter(|token| !token.is_empty());
                    Ok(Some((#page, next.map(Some))))
                },
            )
        }
        Style::Page { first, items } => {
            let count = items.count(&page);
            let default = Literal::i64_unsuffixed(*first);
            (
                format!(
                    "Requests page after page, from the given `page` (default {first}), until a page is empty. \
                     The empty page is not part of the stream."
                ),
                quote!(Some(#driver.unwrap_or(#default))),
                quote! {
                    if #count == 0 {
                        return Ok(None);
                    }
                    Ok(Some((#page, Some(#driver + 1))))
                },
            )
        }
        Style::Offset { items } => {
            let count = items.count(&page);
            (
                "Moves `offset` forward by the size of each page, from the given `offset` (default 0), until a \
                 page is empty. The empty page is not part of the stream."
                    .to_owned(),
                quote!(Some(#driver.unwrap_or(0))),
                quote! {
                    if #count == 0 {
                        return Ok(None);
                    }
                    let next = #driver + #count as i64;
                    Ok(Some((#page, Some(next))))
                },
            )
        }
    };

    let mut text = operation.summary.clone();
    if !text.is_empty() {
        text += "\n\n";
    }
    let plain = name.strip_suffix(SUFFIX).unwrap_or(name);
    text += &format!(
        "Every page of [`Self::{plain}`], as a stream. {about} A request is sent when the stream is polled for \
         the next page; an error ends it.\n\n`{} {}`, operation `{}`. Calls [`HttpClient::{}`].",
        operation.http_method.to_uppercase(),
        operation.path,
        operation.id,
        method.name
    );
    let docs = rust::docs(&text);
    let deprecated = deprecation(operation);

    let (ok, error) = (&plan.ok, &plan.error);
    let mut signature = group_signature(name, method)?;
    signature.asyncness = None;
    signature.output = syn::parse_quote!(-> PageStream<'a, #ok, #error>);
    Relocate.visit_return_type_mut(&mut signature.output);

    Ok(quote! {
        #docs
        #deprecated
        pub #signature {
            let pagination_client = self.client;
            #(#own)*
            let pages = futures_util::stream::try_unfold(#first, move |pagination_state| {
                #clones
                async move {
                    let Some(#driver) = pagination_state else {
                        return Ok(None);
                    };
                    #request
                    #next
                }
            });
            page_stream(pages)
        }
    })
}
