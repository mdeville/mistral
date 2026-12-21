//! The typed streaming methods: the events of an `*_sse` method, decoded.

use std::collections::HashMap;

use anyhow::{Result, ensure};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::Type;
use syn::visit_mut::VisitMut;

use super::pagination::Shape;
use super::{FacadeMethod, Generated, Operation, deprecation, group_signature};
use crate::bindings::ClientMethod;
use crate::rust::{self, Relocate};

/// Suffix of the `HttpClient` methods that return the raw events.
pub const RAW_SUFFIX: &str = "_sse";

/// The method of a request builder that sends the request and decodes the
/// events, next to its `send`.
const TERMINAL: &str = "send_typed";

/// How to decode the events of an operation.
pub struct Plan {
    /// The type of the `data` of an event.
    data: Type,
    error: Type,
    /// The statement that asks for a streamed response in the request body.
    flag: Option<TokenStream>,
}

/// The name of the typed method next to `{base}_sse`.
pub fn name(base: &str) -> String {
    // `stream_stream` would be the typed method of `stream_sse`.
    if base.ends_with("stream") {
        format!("{base}_events")
    } else {
        format!("{base}_stream")
    }
}

/// The name of the method giving the raw events, from the typed one's.
fn raw_name(typed: &str) -> String {
    let base = typed
        .strip_suffix("_events")
        .or_else(|| typed.strip_suffix("_stream"))
        .unwrap_or(typed);
    format!("{base}{RAW_SUFFIX}")
}

/// How to decode the events `method` returns, or None if their type is not
/// known: the spec must name the schema of the events, and that schema must
/// have a `data` property.
pub fn plan(
    operation: &Operation,
    method: &ClientMethod,
    shapes: &HashMap<String, Shape>,
) -> Result<Option<Plan>> {
    let Some(Shape::Struct(event)) = operation
        .event_schema
        .as_ref()
        .and_then(|name| shapes.get(name))
    else {
        return Ok(None);
    };
    let Some((_, data)) = event.iter().find(|(field, _)| field == "data") else {
        return Ok(None);
    };
    let Some((_, error)) = rust::result_types(&method.signature.output) else {
        return Ok(None);
    };

    // The API only streams when the body says so: `stream` is a field of the
    // body, which is an argument of the method.
    let mut flag = None;
    for (argument, rust_type) in method.arguments()? {
        let Some(Shape::Struct(fields)) =
            rust::plain_name(rust_type).and_then(|name| shapes.get(&name))
        else {
            continue;
        };
        let Some((_, field)) = fields.iter().find(|(field, _)| field == "stream") else {
            continue;
        };
        let is = |tokens: &str| rust::parse_type(tokens).is_ok_and(|expected| *field == expected);
        let value = if is("bool") {
            quote!(true)
        } else if is("Option<bool>") {
            quote!(Some(true))
        } else if is("Option<Option<bool>>") {
            quote!(Some(Some(true)))
        } else {
            continue;
        };
        flag = Some(quote! {
            let mut #argument = #argument;
            #argument.stream = #value;
        });
    }
    Ok(Some(Plan {
        data: data.clone(),
        error: error.clone(),
        flag,
    }))
}

pub fn emit(facade: &FacadeMethod, plan: &Plan) -> Result<TokenStream> {
    let FacadeMethod {
        name,
        operation,
        method,
        ..
    } = facade;
    let mut text = operation.summary.clone();
    if !text.is_empty() {
        text += "\n\n";
    }
    text += "The response as a stream of typed events: the `data` of each event, decoded.";
    if plan.flag.is_some() {
        text += " Sets `stream` in the request.";
    }
    text += &format!(
        " The stream ends with the response; an event that cannot be decoded is an error in it. \
         The builder of [`Self::{}_builder`] does the same with `.{TERMINAL}()`.\n\n\
         `{} {}`, operation `{}`. Calls [`HttpClient::{}`], which gives the raw events.",
        raw_name(name),
        operation.http_method.to_uppercase(),
        operation.path,
        operation.id,
        method.name
    );
    let docs = rust::docs(&text);
    let deprecated = deprecation(operation);

    let (data, error) = (&plan.data, &plan.error);
    let mut signature = group_signature(name, method)?;
    signature.output = syn::parse_quote!(-> Result<EventStream<#data>, #error>);
    Relocate.visit_return_type_mut(&mut signature.output);
    let target = rust::ident(&method.name)?;
    let passed = method
        .arguments()?
        .into_iter()
        .map(|(argument, _)| argument);
    let flag = &plan.flag;

    Ok(quote! {
        #docs
        #deprecated
        pub #signature {
            #flag
            Ok(typed_events(self.client.#target(#(#passed),*).await?))
        }
    })
}

/// The request builder of the operation of `facade`, and the method that
/// sends its request and decodes the events. None if it has no builder.
pub fn terminal(
    facade: &FacadeMethod,
    plan: &Plan,
    generated: &Generated,
) -> Result<Option<(String, TokenStream)>> {
    let starts_builder = format!("{}_builder", facade.method.name);
    let Some(builder) = generated
        .methods
        .get(&facade.operation.pointer)
        .into_iter()
        .flatten()
        .find(|method| method.name == starts_builder)
        .and_then(|method| match &method.signature.output {
            syn::ReturnType::Type(_, returned) => Some(returned),
            syn::ReturnType::Default => None,
        })
        .and_then(|returned| match &**returned {
            Type::Path(path) => path.path.segments.last(),
            _ => None,
        })
        .map(|segment| segment.ident.to_string())
    else {
        return Ok(None);
    };
    let Some(methods) = generated.builders.get(&builder) else {
        return Ok(None);
    };
    ensure!(
        methods.contains_key("send") && !methods.contains_key(TERMINAL),
        "{builder} has no `send`, or already a `{TERMINAL}`"
    );
    // The setter of the `stream` field of the body.
    let flag = methods
        .get("stream")
        .is_some_and(|signature| signature.replace(' ', "").contains("stream:bool"))
        .then(|| quote!(.stream(true)));

    let about = if flag.is_some() {
        "Sets `stream`, sends the request"
    } else {
        "Sends the request"
    };
    let docs = rust::docs(&format!(
        "{about} and gives the response as a stream of typed events: the `data` of each event, decoded. \
         [`Self::send`] gives the raw events."
    ));
    let (data, error) = (&plan.data, &plan.error);
    let mut output: syn::ReturnType = syn::parse_quote!(-> Result<EventStream<#data>, #error>);
    Relocate.visit_return_type_mut(&mut output);
    let name = format_ident!("{builder}");
    let terminal = format_ident!("{TERMINAL}");
    Ok(Some((
        builder,
        quote! {
            impl<'a> #name<'a> {
                #docs
                pub async fn #terminal(self) #output {
                    Ok(typed_events(self #flag .send().await?))
                }
            }
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_typed_method() {
        assert_eq!(name("complete"), "complete_stream");
        assert_eq!(raw_name("complete_stream"), "complete_sse");
        // Not `stream_stream`.
        assert_eq!(name("stream"), "stream_events");
        assert_eq!(name("append_stream"), "append_stream_events");
        assert_eq!(raw_name("append_stream_events"), "append_stream_sse");
    }
}
