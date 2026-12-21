//! Generates the grouped client facade (src/generated/facade.rs).
//!
//! openapi-to-rust puts every operation on one `HttpClient`, named after its
//! operationId. This second generation step groups them by OpenAPI tag, so
//! `client.files_api_routes_list_files(..)` becomes `client.files().list(..)`.

mod events;
mod naming;
mod pagination;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};
use serde_json::Value;
use syn::ReceiverKind;
use syn::visit_mut::VisitMut;

use crate::bindings::{Bindings, ClientMethod};
use crate::rust::{self, NameLifetime, Relocate};
use crate::spec::{self, HTTP_METHODS, pascal, snake};
use pagination::{Plan, Shape};

/// Read by `Client::from_env`; the name the official Mistral SDKs use.
const API_KEY_VARIABLE: &str = "MISTRAL_API_KEY";
/// Time to establish a connection, for clients that `Client` builds itself.
const CONNECT_TIMEOUT_SECONDS: u64 = 10;

/// Constructor -> the `HttpClient` constructor taking a reqwest client that it
/// calls instead, and its documentation.
const OWN_TRANSPORT: [(&str, &str, &str); 2] = [
    (
        "new",
        "with_client",
        "Client with the default configuration and no API key.",
    ),
    (
        "with_config",
        "with_client_and_config",
        "Client with the given retry and tracing configuration. See [`HttpClient::with_config`].",
    ),
];

#[derive(clap::Args)]
pub struct Arguments {
    /// The effective spec (after overlays), as JSON: tags, operationIds, docs
    #[arg(long)]
    spec: PathBuf,
    /// The bindings metadata of openapi-to-rust: the exact Rust signature of
    /// every generated client method
    #[arg(long)]
    bindings: PathBuf,
    /// facade.toml: hand-picked method names, where the derived one is poor
    #[arg(long)]
    names: PathBuf,
    /// openapi-to-rust.toml: the timeout of the clients `Client` builds
    #[arg(long)]
    config: PathBuf,
    /// facade.rs: `Client`, one `...Api` struct per tag, delegating methods
    #[arg(long)]
    out: PathBuf,
    /// FACADE_METHODS.md: every facade call with its operation. A renamed
    /// method shows up as a one-line diff there.
    #[arg(long)]
    methods: PathBuf,
}

// --- Inputs ------------------------------------------------------------------

/// An operation of the spec.
pub struct Operation {
    id: String,
    pointer: String,
    http_method: &'static str,
    path: String,
    tags: Vec<String>,
    summary: String,
    description: String,
    deprecated: bool,
    /// The message of the deprecation, if the spec has one.
    deprecation: String,
    /// Query parameter -> default value in the spec.
    query_defaults: HashMap<String, Value>,
    /// The schema of the events of a streamed response, if the spec names it.
    event_schema: Option<String>,
}

/// The name of the schema of a `text/event-stream` response of an operation.
fn event_schema(operation: &Value) -> Option<String> {
    operation
        .get("responses")?
        .as_object()?
        .iter()
        .filter(|(status, _)| status.starts_with('2'))
        .find_map(|(_, response)| {
            let schema = response.pointer("/content/text~1event-stream/schema/$ref")?;
            let name = schema.as_str()?.strip_prefix("#/components/schemas/")?;
            Some(name.to_owned())
        })
}

fn load_operations(spec: &Value) -> Result<Vec<Operation>> {
    let parameters = |node: &Value| {
        node.get("parameters")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let mut operations = Vec::new();
    for (path, item) in spec::paths(spec)? {
        for http_method in HTTP_METHODS {
            let Some(operation) = item.get(http_method) else {
                continue;
            };
            let mut query_defaults = HashMap::new();
            for parameter in parameters(item).iter().chain(&parameters(operation)) {
                let parameter = spec::resolve(spec, parameter)?;
                let Some(schema) = parameter.get("schema") else {
                    continue;
                };
                if parameter.get("in").and_then(Value::as_str) == Some("query")
                    && let Some(default) = spec::resolve(spec, schema)?.get("default")
                {
                    query_defaults.insert(snake(spec::text(parameter, "name")), default.clone());
                }
            }
            let tags = operation
                .get("tags")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            operations.push(Operation {
                id: operation
                    .get("operationId")
                    .and_then(Value::as_str)
                    .with_context(|| format!("{http_method} {path} has no operationId"))?
                    .to_owned(),
                pointer: spec::json_pointer(path, http_method),
                http_method,
                path: path.clone(),
                tags: tags.filter_map(Value::as_str).map(str::to_owned).collect(),
                summary: spec::text(operation, "summary").to_owned(),
                description: spec::text(operation, "description").to_owned(),
                deprecated: operation
                    .get("deprecated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                deprecation: spec::text(operation, "x-speakeasy-deprecation-message").to_owned(),
                query_defaults,
                event_schema: event_schema(operation),
            });
        }
    }
    Ok(operations)
}

/// What the facade needs from the bindings metadata.
#[derive(Default)]
struct Generated {
    /// JSON pointer of an operation -> its `HttpClient` methods.
    methods: HashMap<String, Vec<ClientMethod>>,
    /// `HttpClient` methods that are not operations.
    constructors: Vec<ClientMethod>,
    /// Public items of the client module, to re-export.
    client_items: BTreeSet<String>,
    /// Every public type name of the generated modules.
    taken: BTreeSet<String>,
    /// The types of the `types` module.
    shapes: HashMap<String, Shape>,
    /// Request builder -> its methods, with their signatures.
    builders: HashMap<String, HashMap<String, String>>,
}

fn load_bindings(bindings: Bindings) -> Result<Generated> {
    let mut generated = Generated::default();
    for symbol in bindings.symbols {
        if symbol.path.starts_with("client::HttpClient::") {
            let Some(method) = symbol.into_client_method()? else {
                continue;
            };
            match &method.operation {
                Some(operation) => {
                    generated
                        .methods
                        .entry(operation.source_json_pointer.clone())
                        .or_default()
                        .push(method);
                }
                None => generated.constructors.push(method),
            }
            continue;
        }
        let Some((module, name)) = symbol.path.split_once("::") else {
            continue;
        };
        if let Some((owner, method)) = name.split_once("::") {
            if let ("client", Some(signature)) = (module, &symbol.signature) {
                generated
                    .builders
                    .entry(owner.to_owned())
                    .or_default()
                    .insert(method.to_owned(), signature.rust.clone());
            }
            continue;
        }
        if module == "client" || module == "types" {
            generated.taken.insert(name.to_owned());
        }
        if module == "client" && name != "HttpClient" {
            generated.client_items.insert(name.to_owned());
        }
        if module == "types" && symbol.kind == "struct" {
            let fields = symbol
                .fields
                .iter()
                .filter(|field| field.public)
                .filter_map(|field| {
                    let name = field.name.clone()?;
                    Some(rust::parse_type(&field.rust_type).map(|rust_type| (name, rust_type)))
                });
            generated.shapes.insert(
                name.to_owned(),
                Shape::Struct(fields.collect::<Result<_>>()?),
            );
        }
        if module == "types"
            && symbol.kind == "alias"
            && let Some(target) = &symbol.rust_type
        {
            generated.shapes.insert(
                name.to_owned(),
                Shape::Alias(Box::new(rust::parse_type(target)?)),
            );
        }
    }
    generated.constructors.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(generated)
}

// --- Model -------------------------------------------------------------------

/// The operations of a tag: `client.beta().libraries()`.
#[derive(Default)]
struct Group<'a> {
    /// `["beta", "libraries", "documents"]`, as in the tag.
    path: Vec<String>,
    /// Accessor name -> group.
    children: BTreeMap<String, Group<'a>>,
    operations: Vec<&'a Operation>,
    /// Sorted by name.
    methods: Vec<FacadeMethod<'a>>,
    description: String,
}

/// A method of a group, and the `HttpClient` method it calls.
pub struct FacadeMethod<'a> {
    name: String,
    operation: &'a Operation,
    method: &'a ClientMethod,
    /// For a `*_paginated` method, which calls `method` once per page.
    pagination: Option<Plan>,
    /// For a typed streaming method, which decodes the events of `method`.
    events: Option<events::Plan>,
    /// Whether this is the method that starts the builder of the
    /// `*_paginated` one.
    paginated_builder: bool,
}

impl<'a> Group<'a> {
    fn struct_name(&self) -> String {
        self.path
            .iter()
            .map(|segment| pascal(segment))
            .collect::<String>()
            + "Api"
    }

    /// `client.beta().libraries()`
    fn call(&self) -> String {
        self.path.iter().fold("client".to_owned(), |call, segment| {
            format!("{call}.{}()", snake(segment))
        })
    }

    fn child(&mut self, segment: &str) -> &mut Self {
        let path = self
            .path
            .iter()
            .cloned()
            .chain([segment.to_owned()])
            .collect();
        self.children
            .entry(snake(segment))
            .or_insert_with(|| Group {
                path,
                ..Group::default()
            })
    }

    /// Every group under this one, parents first.
    fn walk(&self) -> Vec<&Self> {
        self.children
            .values()
            .flat_map(|child| [vec![child], child.walk()].concat())
            .collect()
    }

    /// Calls `visit` on every group under this one, parents first.
    fn try_for_each_mut(&mut self, visit: &mut impl FnMut(&mut Self) -> Result<()>) -> Result<()> {
        for child in self.children.values_mut() {
            visit(child)?;
            child.try_for_each_mut(visit)?;
        }
        Ok(())
    }
}

fn build_groups<'a>(spec: &Value, operations: &'a [Operation]) -> Result<Group<'a>> {
    let mut root = Group::default();
    for operation in operations {
        ensure!(
            !operation.tags.is_empty(),
            "operation {} has no tag, so it belongs to no group",
            operation.id
        );
        for tag in &operation.tags {
            let group = tag
                .split('.')
                .fold(&mut root, |group, segment| group.child(segment));
            group.operations.push(operation);
        }
    }
    for tag in spec
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let mut group = Some(&mut root);
        for segment in spec::text(tag, "name").split('.') {
            group = group.and_then(|group| group.children.get_mut(&snake(segment)));
        }
        // A tag no operation has gives no group.
        if let Some(group) = group.filter(|group| !group.operations.is_empty()) {
            group.description = spec::text(tag, "description").to_owned();
        }
    }
    Ok(root)
}

/// The methods of an operation in a group: the suffix of their name
/// (`_builder`, `_sse`, `_paginated`, ...) and what they call.
struct Variant<'a> {
    suffix: String,
    method: &'a ClientMethod,
    pagination: Option<Plan>,
    events: Option<events::Plan>,
    paginated_builder: bool,
}

impl Variant<'_> {
    /// The name of the method, for an operation called `base` in its group.
    fn name(&self, base: &str) -> String {
        if self.events.is_some() {
            events::name(base)
        } else {
            format!("{base}{}", self.suffix)
        }
    }
}

fn variants<'a>(operation: &Operation, generated: &'a Generated) -> Result<Vec<Variant<'a>>> {
    let methods = generated
        .methods
        .get(&operation.pointer)
        .map(Vec::as_slice)
        .unwrap_or_default();
    // The plain method; the others add a suffix to its name.
    let Some(base) = methods
        .iter()
        .map(|method| method.name.as_str())
        .min_by_key(|name| name.len())
    else {
        bail!("no generated client method for operation {}", operation.id);
    };
    let mut found = Vec::new();
    for method in methods {
        let Some(suffix) = method.name.strip_prefix(base) else {
            bail!(
                "unexpected method {} for operation {}",
                method.name,
                operation.id
            );
        };
        found.push(Variant {
            suffix: suffix.to_owned(),
            method,
            pagination: None,
            events: None,
            paginated_builder: false,
        });
        if suffix == events::RAW_SUFFIX
            && let Some(plan) = events::plan(operation, method, &generated.shapes)?
        {
            found.push(Variant {
                suffix: suffix.to_owned(),
                method,
                pagination: None,
                events: Some(plan),
                paginated_builder: false,
            });
        }
        if method.name == base
            && let Some(plan) = pagination::plan(operation, method, &generated.shapes)?
        {
            // Where the plain method has a builder, the paginated one too.
            let builder = format!("{base}_builder");
            if methods.iter().any(|method| method.name == builder) {
                found.push(Variant {
                    suffix: pagination::BUILDER_SUFFIX.to_owned(),
                    method,
                    pagination: Some(plan.clone()),
                    events: None,
                    paginated_builder: true,
                });
            }
            found.push(Variant {
                suffix: pagination::SUFFIX.to_owned(),
                method,
                pagination: Some(plan),
                events: None,
                paginated_builder: false,
            });
        }
    }
    Ok(found)
}

/// Gives every method of the group a name that is unique inside it.
fn name_methods<'a>(
    group: &mut Group<'a>,
    generated: &'a Generated,
    overrides: &BTreeMap<String, String>,
    used_overrides: &mut BTreeSet<String>,
) -> Result<()> {
    let call = group.call();
    let mut operations = Vec::new();
    for operation in &group.operations {
        operations.push((*operation, variants(operation, generated)?));
    }
    let names_of = |index: usize, name: &str| {
        operations[index]
            .1
            .iter()
            .map(|variant| variant.name(name))
            .collect::<BTreeSet<_>>()
    };

    // The accessors of the nested groups, then the hand-picked names, which
    // must not clash.
    let mut reserved = group.children.keys().cloned().collect::<BTreeSet<_>>();
    let mut chosen = BTreeMap::new();
    for (index, (operation, _)) in operations.iter().enumerate() {
        let Some(name) = overrides.get(&operation.id) else {
            continue;
        };
        used_overrides.insert(operation.id.clone());
        let names = names_of(index, name);
        let clash = names.intersection(&reserved).cloned().collect::<Vec<_>>();
        ensure!(
            clash.is_empty(),
            "facade.toml: {} = \"{name}\" clashes in {call} ({})",
            operation.id,
            clash.join(", ")
        );
        reserved.extend(names);
        chosen.insert(index, name.clone());
    }

    // Derived names: every operation starts at its best candidate. Operations
    // that clash all move to their next candidate, so the outcome does not
    // depend on the order of the spec.
    let mut pending = BTreeMap::new();
    for (index, (operation, _)) in operations.iter().enumerate() {
        if !chosen.contains_key(&index) {
            let candidates = naming::candidates(
                &operation.id,
                operation.http_method,
                &operation.path,
                &group.path,
            );
            pending.insert(index, (candidates, 0));
        }
    }
    loop {
        let mut owners = BTreeMap::<String, Vec<usize>>::new();
        for (index, (candidates, level)) in &pending {
            for name in names_of(*index, &candidates[*level]) {
                owners.entry(name).or_default().push(*index);
            }
        }
        let clashing = owners
            .iter()
            .filter(|(name, indexes)| indexes.len() > 1 || reserved.contains(*name))
            .flat_map(|(_, indexes)| indexes.iter().copied())
            .collect::<BTreeSet<_>>();
        if clashing.is_empty() {
            break;
        }
        for index in clashing {
            let (candidates, level) = pending
                .get_mut(&index)
                .expect("a clashing operation is pending");
            *level += 1;
            ensure!(
                *level < candidates.len(),
                "cannot name {} in {call}; set it in facade.toml",
                operations[index].0.id
            );
        }
    }
    for (index, (mut candidates, level)) in pending {
        chosen.insert(index, candidates.swap_remove(level));
    }

    for (index, (operation, variants)) in operations.into_iter().enumerate() {
        for variant in variants {
            group.methods.push(FacadeMethod {
                name: variant.name(&chosen[&index]),
                operation,
                method: variant.method,
                pagination: variant.pagination,
                events: variant.events,
                paginated_builder: variant.paginated_builder,
            });
        }
    }
    group.methods.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(())
}

// --- Rust output -------------------------------------------------------------

/// The attributes of a method whose operation is deprecated.
fn deprecation(operation: &Operation) -> Option<TokenStream> {
    // The message is not in the flat client, only in the spec.
    let note = &operation.deprecation;
    let attribute = if note.is_empty() {
        quote!(#[deprecated])
    } else {
        quote!(#[deprecated(note = #note)])
    };
    operation
        .deprecated
        .then(|| quote!(#attribute #[allow(deprecated)]))
}

/// The signature of the group method `name` that calls `method`.
///
/// The group is `Copy` and holds `&'a HttpClient`, so methods take `self`
/// and anything borrowing the client borrows it for `'a`, not from the
/// temporary group value.
fn group_signature(name: &str, method: &ClientMethod) -> Result<syn::Signature> {
    let mut signature = method.signature.clone();
    let shared = signature
        .receiver()
        .is_some_and(|receiver| matches!(receiver.kind, ReceiverKind::Reference(_, _, None)));
    ensure!(shared, "HttpClient::{} does not take `&self`", method.name);
    signature.ident = rust::ident(name)?;
    signature.inputs[0] = syn::parse_quote!(self);
    NameLifetime.visit_return_type_mut(&mut signature.output);
    Relocate.visit_signature_mut(&mut signature);
    Ok(signature)
}

fn emit_method(facade: &FacadeMethod, group: &Group) -> Result<TokenStream> {
    if facade.paginated_builder {
        return pagination::emit_builder_start(facade, &group.struct_name());
    }
    if let Some(plan) = &facade.pagination {
        return pagination::emit(facade, plan);
    }
    if let Some(plan) = &facade.events {
        return events::emit(facade, plan);
    }
    let FacadeMethod {
        name,
        operation,
        method,
        ..
    } = facade;
    let mut text = operation.summary.clone();
    if !operation.description.is_empty() && operation.description != operation.summary {
        text += if text.is_empty() { "" } else { "\n\n" };
        text += &operation.description;
    }
    text += if text.is_empty() { "" } else { "\n\n" };
    text += &format!(
        "`{} {}`, operation `{}`. Calls [`HttpClient::{}`].",
        operation.http_method.to_uppercase(),
        operation.path,
        operation.id,
        method.name
    );
    let docs = rust::docs(&text);
    let deprecated = deprecation(operation);
    let signature = group_signature(name, method)?;
    let target = rust::ident(&method.name)?;
    let passed = method
        .arguments()?
        .into_iter()
        .map(|(argument, _)| argument);
    let awaited = method.signature.asyncness.map(|_| quote!(.await));
    Ok(quote! {
        #docs
        #deprecated
        pub #signature {
            self.client.#target(#(#passed),*) #awaited
        }
    })
}

/// The accessors of the groups nested in `group`, which is `Client` when
/// `from_client`.
fn emit_accessors(group: &Group, from_client: bool) -> Result<Vec<TokenStream>> {
    let accessors = group.children.iter().map(|(name, child)| {
        let docs = rust::docs(&format!("Operations under `{}`.", child.call()));
        let name = rust::ident(name)?;
        let child = format_ident!("{}", child.struct_name());
        Ok(if from_client {
            quote! {
                #docs
                pub fn #name(&self) -> #child<'_> {
                    #child { client: &self.inner }
                }
            }
        } else {
            quote! {
                #docs
                pub fn #name(self) -> #child<'a> {
                    #child { client: self.client }
                }
            }
        })
    });
    accessors.collect()
}

fn emit_constructor(method: &ClientMethod) -> Result<TokenStream> {
    let name = rust::ident(&method.name)?;
    let signature = &method.signature;
    ensure!(
        signature.output == syn::parse_quote!(-> Self),
        "HttpClient::{} is neither an operation nor a constructor",
        method.name
    );
    let passed = method
        .arguments()?
        .into_iter()
        .map(|(argument, _)| argument)
        .collect::<Vec<_>>();
    // The two constructors that build the reqwest client themselves get the
    // one with timeouts: the generated ones would use a client without any.
    if let Some((_, target, about)) = OWN_TRANSPORT.iter().find(|(name, ..)| *name == method.name) {
        let docs = rust::docs(&format!(
            "{about}\n\nRequests use the default timeouts, see [`Client`]."
        ));
        let target = format_ident!("{target}");
        return Ok(quote! {
            #docs
            pub #signature {
                Self { inner: HttpClient::#target(default_transport() #(, #passed)*) }
            }
        });
    }
    let docs = rust::docs(&format!("See [`HttpClient::{}`].", method.name));
    match signature.receiver() {
        None => Ok(quote! {
            #docs
            pub #signature {
                Self { inner: HttpClient::#name(#(#passed),*) }
            }
        }),
        Some(syn::Receiver {
            kind: ReceiverKind::Value,
            mutability: Some(_),
            ..
        }) => Ok(quote! {
            #docs
            pub #signature {
                self.inner = self.inner.#name(#(#passed),*);
                self
            }
        }),
        Some(_) => bail!("unexpected receiver on HttpClient::{}", method.name),
    }
}

fn emit_rust(root: &Group, generated: &Generated, read_timeout: u64) -> Result<TokenStream> {
    for (name, target, _) in OWN_TRANSPORT {
        let exists = |name| {
            generated
                .constructors
                .iter()
                .any(|constructor| constructor.name == name)
        };
        ensure!(
            exists(name) && exists(target),
            "HttpClient::{name} or HttpClient::{target} is gone, see OWN_TRANSPORT"
        );
    }
    let module = rust::module_docs(
        "Grouped client: the operations of [`HttpClient`], reachable by OpenAPI tag.\n\
         \n\
         Generated by `cargo xtask facade`. Do not edit manually: change\n\
         `facade.toml` to rename a method, then run `generate-sdk`.\n\
         \n\
         Everything public in the generated client module is re-exported, except\n\
         the flat `HttpClient`: errors, request builders, parameter enums.",
    );
    let client = rust::docs(&format!(
        "Client for the Mistral AI API, with operations grouped as in the API
reference: `client.files().list(..)`, `client.beta().agents().get(..)`.

Every method calls the method of [`HttpClient`] named in its
documentation; [`Client::http`] gives access to that flat client.

# Timeouts

[`Client::new`], [`Client::from_env`] and [`Client::with_config`] give up
on a connection that takes more than {CONNECT_TIMEOUT_SECONDS} seconds to establish, and on a
response that sends nothing for {read_timeout} seconds. A streamed response can
last longer, as long as data keeps arriving. For other limits, pass your
own `reqwest::Client` to [`Client::with_client`]. There is no timeout on
wasm, where reqwest does not offer these settings.

# Retries

Requests are not retried unless a [`RetryConfig`] is given to
[`Client::with_config`]. With retries on, multipart requests such as
`files().upload(..)` fail before being sent: the retry middleware cannot
replay their streamed body."
    ));
    let from_env = rust::docs(&format!(
        "Client authenticated with the API key in the `{API_KEY_VARIABLE}`
environment variable, with the configuration of [`Client::new`].

Fails if the variable is not set, is empty or is not Unicode."
    ));
    let client_items = generated
        .client_items
        .iter()
        .map(|name| rust::ident(name))
        .collect::<Result<Vec<_>>>()?;
    let constructors = generated
        .constructors
        .iter()
        .map(emit_constructor)
        .collect::<Result<Vec<_>>>()?;
    let accessors = rust::spaced(emit_accessors(root, true)?);
    let constructors = rust::spaced(constructors);
    let blank = rust::blank_line();
    let connect_timeout = Literal::u64_unsuffixed(CONNECT_TIMEOUT_SECONDS);
    let read_timeout = Literal::u64_unsuffixed(read_timeout);

    // An operation can be in several groups; its builder is extended once.
    let mut terminals = BTreeMap::new();
    for group in root.walk() {
        for facade in &group.methods {
            if let Some(plan) = &facade.events
                && let Some((builder, terminal)) = events::terminal(facade, plan, generated)?
            {
                terminals.insert(builder, terminal);
            }
        }
    }
    let terminals = rust::spaced(terminals.into_values());

    let mut groups = TokenStream::new();
    for group in root.walk() {
        let mut text = format!("`{}`.", group.call());
        if !group.description.is_empty() {
            text = format!("{text} {}", group.description);
        }
        let docs = rust::docs(&text);
        let name = format_ident!("{}", group.struct_name());
        let accessors = rust::spaced(emit_accessors(group, false)?);
        let methods = rust::spaced(
            group
                .methods
                .iter()
                .map(|method| emit_method(method, group))
                .collect::<Result<Vec<_>>>()?,
        );
        let mut builders = TokenStream::new();
        for facade in group
            .methods
            .iter()
            .filter(|method| method.paginated_builder)
        {
            if let Some(plan) = &facade.pagination {
                builders.extend(pagination::emit_builder(
                    facade,
                    &group.struct_name(),
                    plan,
                )?);
            }
        }
        groups.extend(quote! {
            #blank
            #docs
            #[derive(Clone, Copy)]
            pub struct #name<'a> {
                client: &'a HttpClient,
            }

            #blank
            impl<'a> #name<'a> {
                #accessors
                #methods
            }

            #builders
        });
    }

    Ok(quote! {
        #module

        #blank
        use crate::generated::client::HttpClient;
        #[allow(unused_imports)]
        use crate::generated::types::*;
        #[allow(unused_imports)]
        use std::collections::BTreeMap;

        #blank
        pub use crate::generated::client::{#(#client_items),*};

        #blank
        #client
        #[derive(Clone)]
        pub struct Client {
            inner: HttpClient,
        }

        #blank
        impl Default for Client {
            fn default() -> Self {
                Self::new()
            }
        }

        #blank
        /// Stream of the pages of a list operation, returned by the `*_paginated`
        /// methods. Use it with `futures_util::StreamExt` or `TryStreamExt`.
        #[cfg(not(target_arch = "wasm32"))]
        pub type PageStream<'a, T, E> = futures_util::stream::BoxStream<'a, Result<T, E>>;
        /// Stream of the pages of a list operation, returned by the `*_paginated`
        /// methods. Use it with `futures_util::StreamExt` or `TryStreamExt`.
        #[cfg(target_arch = "wasm32")]
        pub type PageStream<'a, T, E> = futures_util::stream::LocalBoxStream<'a, Result<T, E>>;

        #blank
        #[cfg(not(target_arch = "wasm32"))]
        fn page_stream<'a, T, E>(
            pages: impl futures_util::Stream<Item = Result<T, E>> + Send + 'a,
        ) -> PageStream<'a, T, E> {
            Box::pin(pages)
        }

        #blank
        #[cfg(target_arch = "wasm32")]
        fn page_stream<'a, T, E>(
            pages: impl futures_util::Stream<Item = Result<T, E>> + 'a,
        ) -> PageStream<'a, T, E> {
            Box::pin(pages)
        }

        #blank
        /// Stream of the events of a streamed response, decoded, returned by the
        /// `*_stream` and `*_events` methods. Use it with
        /// `futures_util::StreamExt` or `TryStreamExt`.
        pub type EventStream<T> = crate::generated::sse::BoxSseStream<
            Result<T, crate::generated::sse::StreamingError>,
        >;

        #blank
        /// Decodes the `data` of each event. Leaves out what carries none: the
        /// `[DONE]` that ends a stream, pings and empty events.
        fn typed_events<T>(
            events: crate::generated::sse::BoxSseStream<
                Result<
                    crate::generated::sse::SseEvent<String>,
                    crate::generated::sse::StreamingError,
                >,
            >,
        ) -> EventStream<T>
        where
            T: serde::de::DeserializeOwned + Send + 'static,
        {
            use futures_util::StreamExt;
            Box::pin(events.filter_map(|event| {
                let decoded = match event {
                    Ok(event) => {
                        let data = event.data.trim();
                        if data.is_empty() || data == "[DONE]" || event.event == "ping" {
                            None
                        } else {
                            Some(serde_json::from_str(data).map_err(Into::into))
                        }
                    }
                    Err(error) => Some(Err(error)),
                };
                std::future::ready(decoded)
            }))
        }

        #blank
        /// The reqwest client of the constructors that do not take one.
        ///
        /// Panics if it cannot be initialized, as `reqwest::Client::new` does.
        fn default_transport() -> reqwest::Client {
            #[cfg(not(target_arch = "wasm32"))]
            {
                reqwest::Client::builder()
                    .connect_timeout(std::time::Duration::from_secs(#connect_timeout))
                    .read_timeout(std::time::Duration::from_secs(#read_timeout))
                    .build()
                    .expect("failed to initialize the HTTP client")
            }
            #[cfg(target_arch = "wasm32")]
            {
                reqwest::Client::new()
            }
        }

        #blank
        impl Client {
            #from_env
            pub fn from_env() -> Result<Self, std::env::VarError> {
                let api_key = std::env::var(#API_KEY_VARIABLE)?;
                if api_key.is_empty() {
                    return Err(std::env::VarError::NotPresent);
                }
                Ok(Self::new().with_api_key(api_key))
            }
        }

        #blank
        impl From<HttpClient> for Client {
            fn from(inner: HttpClient) -> Self {
                Self { inner }
            }
        }

        #blank
        impl From<Client> for HttpClient {
            fn from(client: Client) -> Self {
                client.inner
            }
        }

        #blank
        impl Client {
            #constructors

            #blank
            /// The flat client every group delegates to.
            pub fn http(&self) -> &HttpClient {
                &self.inner
            }

            #accessors
        }

        #groups

        #terminals
    })
}

fn emit_methods_table(root: &Group) -> String {
    let mut table = String::from(
        "\
# Facade methods

Generated by `cargo xtask facade`. Do not edit manually.

Every call of the grouped `Client` and the operation behind it. To rename a
method, set `operationId = \"name\"` under `[methods]` in `facade.toml`.

| Call | Request | operationId |
| --- | --- | --- |
",
    );
    for group in root.walk() {
        for FacadeMethod {
            name, operation, ..
        } in &group.methods
        {
            let request = format!(
                "{} {}",
                operation.http_method.to_uppercase(),
                operation.path
            );
            table += &format!(
                "| `{}.{name}` | `{request}` | `{}` |\n",
                group.call(),
                operation.id
            );
        }
    }
    table
}

fn read(path: &PathBuf) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
}

pub fn run(arguments: Arguments) -> Result<()> {
    let spec: Value = serde_json::from_str(&read(&arguments.spec)?)?;
    let names: toml::Table = read(&arguments.names)?.parse()?;
    let mut overrides = BTreeMap::new();
    for (operation_id, name) in names
        .get("methods")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
    {
        let name = name
            .as_str()
            .with_context(|| format!("facade.toml: {operation_id} is not a string"))?;
        let mut characters = name.chars();
        let snake_case = characters
            .next()
            .is_some_and(|first| first.is_ascii_lowercase())
            && characters.all(|character| matches!(character, 'a'..='z' | '0'..='9' | '_'));
        ensure!(
            snake_case,
            "facade.toml: \"{name}\" is not a snake_case method name"
        );
        overrides.insert(operation_id.clone(), name.to_owned());
    }

    let operations = load_operations(&spec)?;
    let generated = load_bindings(Bindings::read(&arguments.bindings)?)?;
    let mut root = build_groups(&spec, &operations)?;

    let mut used_overrides = BTreeSet::new();
    let mut structs = BTreeSet::from(["Client", "EventStream", "PageStream"].map(str::to_owned));
    root.try_for_each_mut(&mut |group| {
        ensure!(
            structs.insert(group.struct_name()),
            "two tags map to the struct {}",
            group.struct_name()
        );
        name_methods(group, &generated, &overrides, &mut used_overrides)?;
        for facade in group
            .methods
            .iter()
            .filter(|method| method.paginated_builder)
        {
            let builder = pagination::builder_name(&group.struct_name(), facade);
            ensure!(
                structs.insert(builder.clone()),
                "two builders are called {builder}"
            );
        }
        Ok(())
    })?;
    let clashes = structs
        .intersection(&generated.taken)
        .cloned()
        .collect::<Vec<_>>();
    ensure!(
        clashes.is_empty(),
        "facade types clash with generated types: {}",
        clashes.join(", ")
    );
    if let Some(unused) = overrides
        .keys()
        .find(|operation_id| !used_overrides.contains(*operation_id))
    {
        bail!("facade.toml: no operation is called {unused}");
    }

    let config: toml::Table = read(&arguments.config)?.parse()?;
    let read_timeout = (|| {
        config
            .get("http_client")?
            .get("timeout_seconds")?
            .as_integer()
    })()
    .and_then(|seconds| u64::try_from(seconds).ok())
    .with_context(|| {
        format!(
            "{}: [http_client] timeout_seconds is not set",
            arguments.config.display()
        )
    })?;

    let facade = rust::format(emit_rust(&root, &generated, read_timeout)?)?;
    std::fs::write(&arguments.out, facade)
        .with_context(|| format!("cannot write {}", arguments.out.display()))?;
    std::fs::write(&arguments.methods, emit_methods_table(&root))
        .with_context(|| format!("cannot write {}", arguments.methods.display()))
}
