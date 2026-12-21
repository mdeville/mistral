#!/usr/bin/env python3
"""Generate the grouped client facade (src/generated/facade.rs).

openapi-to-rust puts every operation on one `HttpClient`, named after its
operationId. This second generation step groups them by OpenAPI tag, so
`client.files_api_routes_list_files(..)` becomes `client.files().list(..)`.

Inputs, all produced by `generate-sdk`:
  --spec      the effective spec (after overlays), as JSON: tags, operationIds, docs
  --bindings  openapi-to-rust's bindings metadata: the exact Rust signature of
              every generated client method
  --names     facade.toml: hand-picked method names, where the derived one is poor
  --config    openapi-to-rust.toml: the timeout of the clients `Client` builds

Outputs:
  --out       facade.rs: `Client`, one `...Api` struct per tag, delegating methods
  --methods   FACADE_METHODS.md: every facade call with its operation. A renamed
              method shows up as a one-line diff there.

Only the standard library is used. `rustfmt` must be on PATH.
"""

import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

HTTP_METHODS = ("get", "put", "post", "delete", "options", "head", "patch", "trace")

# Rust keywords cannot be used as plain method names.
KEYWORDS = frozenset(
    """as async await break const continue crate dyn else enum extern false fn for gen if impl in
    let loop match mod move mut pub ref return self Self static struct super trait true try type
    unsafe use where while abstract become box do final macro override priv typeof unsized
    virtual yield""".split()
)

# Tokens that carry no meaning in an operationId.
NOISE = frozenset({"api", "routes", "v1"})

# A group word after one of these is not a repetition of the group.
PREPOSITIONS = frozenset({"to", "from", "by", "for", "of", "in", "with"})

# Path of the modules holding the generated code, as seen from facade.rs.
GENERATED = "crate::generated"
# Read by `Client::from_env`; the name the official Mistral SDKs use.
API_KEY_VARIABLE = "MISTRAL_API_KEY"
# Time to establish a connection, for clients that `Client` builds itself.
CONNECT_TIMEOUT_SECONDS = 10


def fail(message):
    sys.exit(f"generate_facade: {message}")


# --- Names -------------------------------------------------------------------


def snake(text):
    return re.sub(r"[^0-9a-zA-Z]+", "_", text).strip("_").lower()


def pascal(text):
    return "".join(part.capitalize() for part in snake(text).split("_"))


def word_forms(word):
    """A word with its singular and plural spellings: `libraries` also gives `library`."""
    forms = {word, word + "s"}
    if word.endswith("ies"):
        forms.add(word[:-3] + "y")
    if word.endswith("y"):
        forms.add(word[:-1] + "ies")
    if word.endswith("es"):
        forms.add(word[:-2])
    if word.endswith("s"):
        forms.add(word[:-1])
    return forms


def name_candidates(operation_id, http_method, path, group_path):
    """Method names for an operation inside a group, best first.

    The last one is the full operationId, which is unique in the whole spec.
    """
    full = snake(operation_id)

    # FastAPI's default operationId is `{function}_{path}_{method}` with every
    # non-word character of the path replaced by `_`. Only the function matters.
    base = operation_id
    path_part = re.sub(r"\W", "_", path)
    for suffix in (f"{path_part}_{http_method}", path_part):
        if base.endswith(suffix) and len(base) > len(suffix):
            base = base[: -len(suffix)]
            break
    tokens = snake(base).split("_")

    # `files_api_routes_upload_file`, `agents_api_v1_agents_list`: what comes
    # before `api` names the backend service, not the operation.
    if "api" in tokens[:3]:
        tokens = tokens[tokens.index("api") + 1 :]
    tokens = [token for token in tokens if token not in NOISE]

    # Inside `client.beta().libraries().documents()`, the words `libraries`
    # and `documents` (and their singular) repeat the group. After a
    # preposition they say something else: `import_from_dataset`.
    group_words = set()
    for segment in group_path:
        for word in snake(segment).split("_"):
            group_words |= word_forms(word)

    def repeats_group(index):
        return tokens[index] in group_words and (index == 0 or tokens[index - 1] not in PREPOSITIONS)

    def without_repeated_lead(words):
        # `usage_get_usage`, `batch_cancel_batch_job`: a leading resource
        # name that the rest of the name repeats.
        while len(words) > 2 and word_forms(words[0]) & set(words[1:]):
            words = words[1:]
        return words

    last = len(tokens) - 1
    short = [token for index, token in enumerate(tokens) if not repeats_group(index)]
    # Same, keeping the final noun: tells `create_user` from `create_users`.
    keep_last = [token for index, token in enumerate(tokens) if index == last or not repeats_group(index)]
    # `get_files` on the top-level collection lists it.
    if short == ["get"] and http_method == "get" and tokens[-1].endswith("s") and "{" not in path:
        short = ["list"]

    candidates = []
    for words in (short, keep_last, tokens):
        candidate = "_".join(without_repeated_lead(words))
        if candidate and not candidate[0].isdigit() and candidate not in candidates:
            candidates.append(candidate)
    if full not in candidates:
        candidates.append(full)
    return candidates


def rust_ident(name):
    return f"r#{name}" if name in KEYWORDS else name


# --- Inputs ------------------------------------------------------------------


def json_pointer(path, http_method):
    escaped = path.replace("~", "~0").replace("/", "~1")
    return f"/paths/{escaped}/{http_method}"


def resolve(spec, node):
    while isinstance(node, dict) and "$ref" in node:
        target = spec
        for part in node["$ref"].removeprefix("#/").split("/"):
            target = target[part.replace("~1", "/").replace("~0", "~")]
        node = target
    return node


def load_operations(spec):
    operations = []
    for path, item in spec["paths"].items():
        for http_method, operation in item.items():
            if http_method not in HTTP_METHODS:
                continue
            defaults = {}  # query parameter -> default value in the spec
            for parameter in item.get("parameters", []) + operation.get("parameters", []):
                parameter = resolve(spec, parameter)
                schema = resolve(spec, parameter.get("schema", {}))
                if parameter.get("in") == "query" and "default" in schema:
                    defaults[snake(parameter["name"])] = schema["default"]
            operations.append(
                {
                    "id": operation["operationId"],
                    "pointer": json_pointer(path, http_method),
                    "http_method": http_method,
                    "path": path,
                    "tags": operation.get("tags") or [],
                    "summary": (operation.get("summary") or "").strip(),
                    "description": (operation.get("description") or "").strip(),
                    "deprecated": bool(operation.get("deprecated")),
                    "deprecation": (operation.get("x-speakeasy-deprecation-message") or "").strip(),
                    "query_defaults": defaults,
                }
            )
    return operations


def clean_tokens(tokens):
    """Bindings spell signatures as spaced tokens; make them resolve from facade.rs."""
    return tokens.replace("super :: sse ::", f"{GENERATED}::sse::")


def load_bindings(bindings):
    if bindings.get("schema_version") != 1:
        fail(f"unsupported bindings schema_version {bindings.get('schema_version')}")
    if "http_client" not in bindings.get("coverage", []):
        fail("the bindings metadata does not cover the HTTP client")

    client_methods = {}  # JSON pointer of the operation -> its HttpClient methods
    constructors = []  # HttpClient methods that are not operations
    client_items = []  # public items of the client module, to re-export
    taken = set()  # every public type name of the generated modules
    structs = {}  # type of the types module -> the fields of a struct, the target of an alias
    for symbol in bindings["symbols"]:
        path = symbol["path"]
        if path.startswith("client::HttpClient::"):
            if symbol["kind"] != "method":
                continue
            if symbol["operation"]:
                pointer = symbol["operation"]["source_json_pointer"]
                client_methods.setdefault(pointer, []).append(symbol)
            else:
                constructors.append(symbol)
        elif path.count("::") == 1:
            module, name = path.split("::")
            if module in ("client", "types"):
                taken.add(name)
            if module == "types" and symbol["kind"] == "struct":
                structs[name] = symbol["fields"]
            if module == "types" and symbol["kind"] == "alias":
                structs[name] = symbol["rust_type"]
            if module == "client" and name != "HttpClient":
                client_items.append(name)
    return client_methods, constructors, sorted(set(client_items)), taken, structs


# --- Pagination --------------------------------------------------------------

# Suffix of the method that streams the pages of a list operation.
PAGINATED = "_paginated"
# Request parameter holding the position of a page -> response field holding
# the position of the next one.
NEXT_TOKEN = {"cursor": "next_cursor", "page_token": "next_page_token", "next_page_token": "next_page_token"}


def compact(rust_type):
    return re.sub(r"\s+", "", rust_type)


def split_result(return_type):
    """`(T, E)` of `Result < T , E >`, or None."""
    match = re.fullmatch(r"Result\s*<(.*)>", return_type.strip())
    if not match:
        return None
    depth = 0
    inner = match.group(1)
    for index, character in enumerate(inner):
        if character == "<":
            depth += 1
        elif character == ">":
            depth -= 1
        elif character == "," and depth == 0:
            return inner[:index].strip(), inner[index + 1 :].strip()
    return None


def plan_pagination(operation, symbol, structs):
    """How to walk the pages of an operation, or None if it has none we can follow.

    Three conventions of the API are recognized, from the Rust signature of
    the plain client method and the fields of its response:

    token   a `cursor` or `page_token` parameter, and a `next_cursor` or
            `next_page_token` field in the response
    page    a `page` parameter with a default in the spec, and a response that
            is a list or has exactly one list field
    offset  `offset` and `limit` parameters, and such a response
    """
    signature = symbol["signature"]
    if operation["http_method"] != "get" or symbol["operation"]["response_kind"] != "json":
        return None
    result = split_result(signature["return_type"])
    if result is None:
        return None
    types = {argument["name"]: compact(argument["rust_type"]) for argument in signature["arguments"]}
    # Arguments are kept for the following requests, so they must be owned.
    for rust_type in types.values():
        if "impl" in rust_type and rust_type not in ("implAsRef<str>", "Option<implAsRef<str>>"):
            return None

    response = compact(result[0])
    if isinstance(structs.get(response), str):
        response = compact(structs[response])
    if response.startswith("Vec<"):
        fields, lists = {}, None
    elif response in structs:
        fields = {field["name"]: compact(field["rust_type"]) for field in structs[response] if field["public"]}
        lists = [name for name, rust_type in fields.items() if rust_type.startswith(("Vec<", "Option<Vec<"))]
    else:
        return None
    # The number of items of a page, when it is a list or has one list field.
    if lists is None:
        count = "{page}.len()"
    elif len(lists) == 1 and fields[lists[0]].startswith("Vec<"):
        count = f"{{page}}.{rust_ident(lists[0])}.len()"
    elif len(lists) == 1:
        count = f"{{page}}.{rust_ident(lists[0])}.as_ref().map_or(0, |items| items.len())"
    else:
        count = None
    empty = count and f"{count} == 0"

    plan = {"ok": result[0], "error": result[1]}
    for parameter, field in NEXT_TOKEN.items():
        if types.get(parameter) == "Option<implAsRef<str>>" and fields.get(field) in ("Option<String>", "Option<Option<String>>"):
            flatten = ".flatten()" if fields[field].startswith("Option<Option<") else ""
            return plan | {"style": "token", "parameter": parameter, "field": field, "flatten": flatten}
    if types.get("page") == "Option<i64>" and empty and isinstance(operation["query_defaults"].get("page"), int):
        return plan | {
            "style": "page",
            "parameter": "page",
            "first": operation["query_defaults"]["page"],
            "empty": empty,
        }
    if types.get("offset") == "Option<i64>" and "limit" in types and empty:
        return plan | {"style": "offset", "parameter": "offset", "empty": empty, "count": count}
    return None


def emit_paginated(name, operation, symbol):
    plan = symbol["pagination"]
    signature = symbol["signature"]
    driver = plan["parameter"]
    declared, _ = arguments(signature)
    names = [argument["name"] for argument in signature["arguments"]]
    for local in ("pagination_client", "pagination_state", "pagination_page"):
        if local in names:
            fail(f"HttpClient::{symbol['name']} has an argument named {local}")

    own = []  # statements taking ownership of the borrowed arguments
    passed = []  # the arguments of one request
    kept = []  # arguments cloned for each request
    for argument in signature["arguments"]:
        argument_name, rust_type = argument["name"], compact(argument["rust_type"])
        if argument_name == driver:
            passed.append({"token": f"{driver}.as_deref()", "page": f"Some({driver})", "offset": f"Some({driver})"}[plan["style"]])
            continue
        kept.append(argument_name)
        if rust_type == "Option<implAsRef<str>>":
            own.append(f"let {argument_name} = {argument_name}.map(|value| value.as_ref().to_owned());")
            passed.append(f"{argument_name}.as_deref()")
        elif rust_type == "implAsRef<str>":
            own.append(f"let {argument_name} = {argument_name}.as_ref().to_owned();")
            passed.append(f"{argument_name}.as_str()")
        else:
            passed.append(argument_name)
    call = f"pagination_client.{symbol['name']}({', '.join(passed)}).await?"
    clones = f"let ({', '.join(kept)},) = ({', '.join(f'{kept_name}.clone()' for kept_name in kept)},);" if kept else ""

    page = "pagination_page"
    if plan["style"] == "token":
        about = (
            f"Follows `{plan['field']}` until the response has none. The first request "
            f"uses the given `{driver}`."
        )
        first = f"Some({driver}.map(|value| value.as_ref().to_owned()))"
        body = [
            f"let {page} = {call};",
            f"let next = {page}.{plan['field']}.clone(){plan['flatten']}.filter(|token| !token.is_empty());",
            f"Ok(Some(({page}, next.map(Some))))",
        ]
    elif plan["style"] == "page":
        about = (
            f"Requests page after page, from the given `page` (default {plan['first']}), until "
            "a page is empty. The empty page is not part of the stream."
        )
        first = f"Some({driver}.unwrap_or({plan['first']}))"
        body = [
            f"let {page} = {call};",
            f"if {plan['empty'].format(page=page)} {{ return Ok(None); }}",
            f"Ok(Some(({page}, Some({driver} + 1))))",
        ]
    else:
        about = (
            "Moves `offset` forward by the size of each page, from the given `offset` "
            "(default 0), until a page is empty. The empty page is not part of the stream."
        )
        first = f"Some({driver}.unwrap_or(0))"
        body = [
            f"let {page} = {call};",
            f"if {plan['empty'].format(page=page)} {{ return Ok(None); }}",
            f"let next = {driver} + {plan['count'].format(page=page)} as i64;",
            f"Ok(Some(({page}, Some(next))))",
        ]

    text = operation["summary"]
    text += ("\n\n" if text else "") + f"Every page of [`Self::{name[: -len(PAGINATED)]}`], as a stream. {about}"
    text += " A request is sent when the stream is polled for the next page; an error ends it."
    text += f"\n\n`{operation['http_method'].upper()} {operation['path']}`"
    text += f", operation `{operation['id']}`. Calls [`HttpClient::{symbol['name']}`]."
    deprecated = []
    if operation["deprecated"]:
        note = json.dumps(operation["deprecation"], ensure_ascii=False)
        attribute = f"#[deprecated(note = {note})]" if operation["deprecation"] else "#[deprecated]"
        deprecated = [f"    {attribute}", "    #[allow(deprecated)]"]
    ok, error = clean_tokens(plan["ok"]), clean_tokens(plan["error"])
    return [
        *doc_lines(text, "    "),
        *deprecated,
        f"    pub fn {rust_ident(name)}{signature['generics']}(self, {declared}) -> PageStream<'a, {ok}, {error}> {{",
        "        let pagination_client = self.client;",
        *(f"        {statement}" for statement in own),
        f"        let pages = futures_util::stream::try_unfold({first}, move |pagination_state| {{",
        f"            {clones}",
        "            async move {",
        f"                let Some({driver}) = pagination_state else {{ return Ok(None); }};",
        *(f"                {statement}" for statement in body),
        "            }",
        "        });",
        "        page_stream(pages)",
        "    }",
        "",
    ]


# --- Model -------------------------------------------------------------------


class Group:
    def __init__(self, path):
        self.path = path  # ("beta", "libraries", "documents")
        self.children = {}  # accessor name -> Group
        self.operations = []
        self.methods = []  # (name, operation, binding symbol)
        self.description = ""

    @property
    def struct(self):
        return "".join(pascal(segment) for segment in self.path) + "Api"

    @property
    def call(self):
        return "client" + "".join(f".{snake(segment)}()" for segment in self.path)

    def walk(self):
        for name in sorted(self.children):
            child = self.children[name]
            yield child
            yield from child.walk()


def build_groups(spec, operations):
    root = Group(())
    by_tag = {}
    for operation in operations:
        if not operation["tags"]:
            fail(f"operation {operation['id']} has no tag, so it belongs to no group")
        for tag in operation["tags"]:
            group = root
            for segment in tag.split("."):
                name = snake(segment)
                if name not in group.children:
                    group.children[name] = Group(group.path + (segment,))
                group = group.children[name]
            group.operations.append(operation)
            by_tag[tag] = group
    for tag in spec.get("tags", []):
        if tag["name"] in by_tag:
            by_tag[tag["name"]].description = (tag.get("description") or "").strip()
    return root


def name_methods(group, client_methods, overrides, used_overrides, structs):
    """Give every method of the group a name that is unique inside it."""
    reserved = set(group.children)  # accessors of the nested groups

    def variants(operation):
        """The HttpClient methods of an operation with their suffix (`_builder`, `_sse`, ...)."""
        symbols = client_methods.get(operation["pointer"])
        if not symbols:
            fail(f"no generated client method for operation {operation['id']}")
        base = min((symbol["name"] for symbol in symbols), key=len)
        for symbol in symbols:
            if not symbol["name"].startswith(base):
                fail(f"unexpected method {symbol['name']} for operation {operation['id']}")
            yield symbol["name"][len(base) :], symbol
            if symbol["name"] == base:
                plan = plan_pagination(operation, symbol, structs)
                if plan:
                    yield PAGINATED, symbol | {"pagination": plan}

    def names_of(operation, name):
        return {name + suffix for suffix, _ in variants(operation)}

    # Hand-picked names are placed first and must not clash.
    chosen = {}
    for operation in group.operations:
        if operation["id"] in overrides:
            name = overrides[operation["id"]]
            used_overrides.add(operation["id"])
            clash = names_of(operation, name) & reserved
            if clash:
                fail(f"facade.toml: {operation['id']} = \"{name}\" clashes in {group.call} ({', '.join(sorted(clash))})")
            reserved |= names_of(operation, name)
            chosen[operation["id"]] = name

    # Derived names: every operation starts at its best candidate. Operations
    # that clash all move to their next candidate, so the outcome does not
    # depend on the order of the spec.
    pending = {
        operation["id"]: (
            operation,
            name_candidates(operation["id"], operation["http_method"], operation["path"], group.path),
        )
        for operation in group.operations
        if operation["id"] not in chosen
    }
    level = dict.fromkeys(pending, 0)
    while True:
        owners = {}
        for operation_id, (operation, candidates) in pending.items():
            for name in names_of(operation, candidates[level[operation_id]]):
                owners.setdefault(name, []).append(operation_id)
        clashing = {
            operation_id
            for name, ids in owners.items()
            if len(ids) > 1 or name in reserved
            for operation_id in ids
        }
        if not clashing:
            break
        for operation_id in clashing:
            if level[operation_id] + 1 >= len(pending[operation_id][1]):
                fail(f"cannot name {operation_id} in {group.call}; set it in facade.toml")
            level[operation_id] += 1
    for operation_id, (operation, candidates) in pending.items():
        chosen[operation_id] = candidates[level[operation_id]]

    for operation in group.operations:
        for suffix, symbol in variants(operation):
            group.methods.append((chosen[operation["id"]] + suffix, operation, symbol))
    group.methods.sort(key=lambda method: method[0])


# --- Rust output -------------------------------------------------------------


def doc_lines(text, indent):
    lines = []
    in_fence = False
    for line in text.splitlines():
        line = line.rstrip()
        # Untagged code fences would be compiled as Rust doctests.
        if line.lstrip().startswith("```"):
            if not in_fence and line.strip() == "```":
                line = line.replace("```", "```text")
            in_fence = not in_fence
        lines.append(f"{indent}/// {line}".rstrip())
    return lines


def method_doc(operation, symbol, indent):
    text = operation["summary"]
    if operation["description"] and operation["description"] != operation["summary"]:
        text += ("\n\n" if text else "") + operation["description"]
    text += ("\n\n" if text else "") + f"`{operation['http_method'].upper()} {operation['path']}`"
    text += f", operation `{operation['id']}`. Calls [`HttpClient::{symbol['name']}`]."
    return doc_lines(text, indent)


def arguments(signature):
    declared = ", ".join(
        f"{argument['name']}: {clean_tokens(argument['rust_type'])}" for argument in signature["arguments"]
    )
    passed = ", ".join(argument["name"] for argument in signature["arguments"])
    return declared, passed


def emit_method(name, operation, symbol):
    if "pagination" in symbol:
        return emit_paginated(name, operation, symbol)
    signature = symbol["signature"]
    if signature["receiver"] != "& self":
        fail(f"unexpected receiver `{signature['receiver']}` on HttpClient::{symbol['name']}")
    declared, passed = arguments(signature)
    # The group is `Copy` and holds `&'a HttpClient`, so methods take `self`
    # and anything borrowing the client borrows it for `'a`, not from the
    # temporary group value.
    returned = clean_tokens(signature["return_type"]).replace("'_", "'a")
    keyword = "async fn" if signature["asynchronous"] else "fn"
    awaited = ".await" if signature["asynchronous"] else ""
    separator = ", " if declared else ""
    deprecated = []
    if operation["deprecated"]:
        # The message is not in the flat client, only in the spec.
        note = json.dumps(operation["deprecation"], ensure_ascii=False)
        attribute = f"#[deprecated(note = {note})]" if operation["deprecation"] else "#[deprecated]"
        deprecated = [f"    {attribute}", "    #[allow(deprecated)]"]
    return [
        *method_doc(operation, symbol, "    "),
        *deprecated,
        f"    pub {keyword} {rust_ident(name)}{signature['generics']}(self{separator}{declared}) -> {returned} {{",
        f"        self.client.{symbol['name']}({passed}){awaited}",
        "    }",
        "",
    ]


def emit_accessors(group, client_expr, lifetime):
    lines = []
    for name in sorted(group.children):
        child = group.children[name]
        receiver = "&self" if lifetime == "'_" else "self"
        lines += [
            f"    /// Operations under `{child.call}`.",
            f"    pub fn {rust_ident(name)}({receiver}) -> {child.struct}<{lifetime}> {{",
            f"        {child.struct} {{ client: {client_expr} }}",
            "    }",
            "",
        ]
    return lines


# Constructor -> the `HttpClient` constructor taking a reqwest client that it
# calls instead, and its documentation.
OWN_TRANSPORT = {
    "new": ("with_client", "Client with the default configuration and no API key."),
    "with_config": (
        "with_client_and_config",
        "Client with the given retry and tracing configuration. See "
        "[`HttpClient::with_config`].",
    ),
}


def emit_constructor(symbol):
    signature = symbol["signature"]
    declared, passed = arguments(signature)
    returned = signature["return_type"]
    if returned != "Self":
        fail(f"HttpClient::{symbol['name']} is neither an operation nor a constructor")
    head = f"    pub fn {symbol['name']}{signature['generics']}"
    doc = f"    /// See [`HttpClient::{symbol['name']}`]."
    # The two constructors that build the reqwest client themselves get the
    # one with timeouts: the generated ones would use a client without any.
    if symbol["name"] in OWN_TRANSPORT:
        target, about = OWN_TRANSPORT[symbol["name"]]
        passed = ", ".join(filter(None, ["default_transport()", passed]))
        return [
            f"    /// {about}",
            "    ///",
            "    /// Requests use the default timeouts, see [`Client`].",
            f"{head}({declared}) -> Self {{",
            f"        Self {{ inner: HttpClient::{target}({passed}) }}",
            "    }",
            "",
        ]
    if signature["receiver"] is None:
        return [
            doc,
            f"{head}({declared}) -> Self {{",
            f"        Self {{ inner: HttpClient::{symbol['name']}({passed}) }}",
            "    }",
            "",
        ]
    if signature["receiver"] == "mut self":
        return [
            doc,
            f"{head}(mut self, {declared}) -> Self {{",
            f"        self.inner = self.inner.{symbol['name']}({passed});",
            "        self",
            "    }",
            "",
        ]
    fail(f"unexpected receiver `{signature['receiver']}` on HttpClient::{symbol['name']}")


def emit_rust(root, constructors, client_items, read_timeout):
    names = {symbol["name"] for symbol in constructors}
    for name, (target, _) in OWN_TRANSPORT.items():
        if name not in names or target not in names:
            fail(f"HttpClient::{name} or HttpClient::{target} is gone, see OWN_TRANSPORT")
    lines = [
        "//! Grouped client: the operations of [`HttpClient`], reachable by OpenAPI tag.",
        "//!",
        "//! Generated by tools/generate_facade.py. Do not edit manually: change",
        "//! `facade.toml` to rename a method, then run `generate-sdk`.",
        "",
        f"use {GENERATED}::client::HttpClient;",
        "#[allow(unused_imports)]",
        f"use {GENERATED}::types::*;",
        "#[allow(unused_imports)]",
        "use std::collections::BTreeMap;",
        "",
        "// Everything public in the generated client module except the flat",
        "// `HttpClient`: errors, request builders, parameter enums.",
        f"pub use {GENERATED}::client::{{{', '.join(client_items)}}};",
        "",
        "/// Client for the Mistral AI API, with operations grouped as in the API",
        "/// reference: `client.files().list(..)`, `client.beta().agents().get(..)`.",
        "///",
        "/// Every method calls the method of [`HttpClient`] named in its",
        "/// documentation; [`Client::http`] gives access to that flat client.",
        "///",
        "/// # Timeouts",
        "///",
        "/// [`Client::new`], [`Client::from_env`] and [`Client::with_config`] give up",
        f"/// on a connection that takes more than {CONNECT_TIMEOUT_SECONDS} seconds to establish, and on a",
        f"/// response that sends nothing for {read_timeout} seconds. A streamed response can",
        "/// last longer, as long as data keeps arriving. For other limits, pass your",
        "/// own `reqwest::Client` to [`Client::with_client`]. There is no timeout on",
        "/// wasm, where reqwest does not offer these settings.",
        "///",
        "/// # Retries",
        "///",
        "/// Requests are not retried unless a [`RetryConfig`] is given to",
        "/// [`Client::with_config`]. With retries on, multipart requests such as",
        "/// `files().upload(..)` fail before being sent: the retry middleware cannot",
        "/// replay their streamed body.",
        "#[derive(Clone)]",
        "pub struct Client {",
        "    inner: HttpClient,",
        "}",
        "",
        "impl Default for Client {",
        "    fn default() -> Self {",
        "        Self::new()",
        "    }",
        "}",
        "",
        "/// Stream of the pages of a list operation, returned by the `*_paginated`",
        "/// methods. Use it with `futures_util::StreamExt` or `TryStreamExt`.",
        '#[cfg(not(target_arch = "wasm32"))]',
        "pub type PageStream<'a, T, E> = futures_util::stream::BoxStream<'a, Result<T, E>>;",
        "/// Stream of the pages of a list operation, returned by the `*_paginated`",
        "/// methods. Use it with `futures_util::StreamExt` or `TryStreamExt`.",
        '#[cfg(target_arch = "wasm32")]',
        "pub type PageStream<'a, T, E> = futures_util::stream::LocalBoxStream<'a, Result<T, E>>;",
        "",
        '#[cfg(not(target_arch = "wasm32"))]',
        "fn page_stream<'a, T, E>(",
        "    pages: impl futures_util::Stream<Item = Result<T, E>> + Send + 'a,",
        ") -> PageStream<'a, T, E> {",
        "    Box::pin(pages)",
        "}",
        "",
        '#[cfg(target_arch = "wasm32")]',
        "fn page_stream<'a, T, E>(",
        "    pages: impl futures_util::Stream<Item = Result<T, E>> + 'a,",
        ") -> PageStream<'a, T, E> {",
        "    Box::pin(pages)",
        "}",
        "",
        "/// The reqwest client of the constructors that do not take one.",
        "fn default_transport() -> reqwest::Client {",
        '    #[cfg(not(target_arch = "wasm32"))]',
        "    {",
        "        reqwest::Client::builder()",
        f"            .connect_timeout(std::time::Duration::from_secs({CONNECT_TIMEOUT_SECONDS}))",
        f"            .read_timeout(std::time::Duration::from_secs({read_timeout}))",
        "            .build()",
        "            // As `reqwest::Client::new`, which panics in this case too.",
        '            .expect("failed to initialize the HTTP client")',
        "    }",
        '    #[cfg(target_arch = "wasm32")]',
        "    {",
        "        reqwest::Client::new()",
        "    }",
        "}",
        "",
        "impl Client {",
        f"    /// Client authenticated with the API key in the `{API_KEY_VARIABLE}`",
        "    /// environment variable, with the configuration of [`Client::new`].",
        "    ///",
        "    /// Fails if the variable is not set, is empty or is not Unicode.",
        "    pub fn from_env() -> Result<Self, std::env::VarError> {",
        f'        let api_key = std::env::var("{API_KEY_VARIABLE}")?;',
        "        if api_key.is_empty() {",
        "            return Err(std::env::VarError::NotPresent);",
        "        }",
        "        Ok(Self::new().with_api_key(api_key))",
        "    }",
        "}",
        "",
        "impl From<HttpClient> for Client {",
        "    fn from(inner: HttpClient) -> Self {",
        "        Self { inner }",
        "    }",
        "}",
        "",
        "impl From<Client> for HttpClient {",
        "    fn from(client: Client) -> Self {",
        "        client.inner",
        "    }",
        "}",
        "",
        "impl Client {",
    ]
    for symbol in sorted(constructors, key=lambda symbol: symbol["name"]):
        lines += emit_constructor(symbol)
    lines += [
        "    /// The flat client every group delegates to.",
        "    pub fn http(&self) -> &HttpClient {",
        "        &self.inner",
        "    }",
        "",
    ]
    lines += emit_accessors(root, "&self.inner", "'_")
    lines += ["}", ""]

    for group in root.walk():
        about = f" {group.description}" if group.description else ""
        lines += doc_lines(f"`{group.call}`.{about}", "")
        lines += [
            "#[derive(Clone, Copy)]",
            f"pub struct {group.struct}<'a> {{",
            "    client: &'a HttpClient,",
            "}",
            "",
            f"impl<'a> {group.struct}<'a> {{",
        ]
        lines += emit_accessors(group, "self.client", "'a")
        for name, operation, symbol in group.methods:
            lines += emit_method(name, operation, symbol)
        lines += ["}", ""]
    return "\n".join(lines)


def emit_methods_table(root):
    lines = [
        "# Facade methods",
        "",
        "Generated by tools/generate_facade.py. Do not edit manually.",
        "",
        "Every call of the grouped `Client` and the operation behind it. To rename a",
        "method, set `operationId = \"name\"` under `[methods]` in `facade.toml`.",
        "",
        "| Call | Request | operationId |",
        "| --- | --- | --- |",
    ]
    for group in root.walk():
        for name, operation, _ in group.methods:
            request = f"{operation['http_method'].upper()} {operation['path']}"
            lines.append(f"| `{group.call}.{name}` | `{request}` | `{operation['id']}` |")
    return "\n".join(lines) + "\n"


def rustfmt(source):
    result = subprocess.run(
        ["rustfmt", "--edition", "2024", "--emit", "stdout"],
        input=source,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        fail(f"rustfmt rejected the generated facade:\n{result.stderr}")
    return result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for flag in ("--spec", "--bindings", "--names", "--config", "--out", "--methods"):
        parser.add_argument(flag, type=Path, required=True)
    args = parser.parse_args()

    spec = json.loads(args.spec.read_text())
    bindings = json.loads(args.bindings.read_text())
    overrides = tomllib.loads(args.names.read_text()).get("methods", {})

    operations = load_operations(spec)
    client_methods, constructors, client_items, taken, type_fields = load_bindings(bindings)
    root = build_groups(spec, operations)

    used_overrides = set()
    structs = {"Client", "PageStream"}
    for group in root.walk():
        if group.struct in structs:
            fail(f"two tags map to the struct {group.struct}")
        structs.add(group.struct)
        name_methods(group, client_methods, overrides, used_overrides, type_fields)
    clashes = structs & taken
    if clashes:
        fail(f"facade types clash with generated types: {', '.join(sorted(clashes))}")
    for operation_id, name in overrides.items():
        if operation_id not in used_overrides:
            fail(f"facade.toml: no operation is called {operation_id}")
        if not re.fullmatch(r"[a-z][a-z0-9_]*", name):
            fail(f"facade.toml: \"{name}\" is not a snake_case method name")

    http_client = tomllib.loads(args.config.read_text()).get("http_client", {})
    read_timeout = http_client.get("timeout_seconds")
    if not isinstance(read_timeout, int):
        fail(f"{args.config}: [http_client] timeout_seconds is not set")
    args.out.write_text(rustfmt(emit_rust(root, constructors, client_items, read_timeout)))
    args.methods.write_text(emit_methods_table(root))


if __name__ == "__main__":
    main()
