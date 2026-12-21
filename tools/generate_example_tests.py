#!/usr/bin/env python3
"""Generate the tests that deserialize the examples of the spec.

The spec gives example bodies for some requests and responses. Each one must
deserialize into the Rust type the generated client uses for that body: a
failure means the spec, an overlay or the generator disagrees with what the
API is documented to send.

Inputs, all produced by `generate-sdk`:
  --spec      the effective spec (after overlays), as JSON
  --bindings  openapi-to-rust's bindings metadata: the Rust type of the request
              and of the response of every generated client method
  --names     facade.toml: under [spec_examples], the examples known to be wrong

Output:
  --out       spec_examples.rs, a test module of the crate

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


def fail(message):
    sys.exit(f"generate_example_tests: {message}")


def snake(text):
    return re.sub(r"[^0-9a-zA-Z]+", "_", text).strip("_").lower()


def resolve(spec, node):
    while isinstance(node, dict) and "$ref" in node:
        target = spec
        for part in node["$ref"].removeprefix("#/").split("/"):
            target = target[part.replace("~1", "/").replace("~0", "~")]
        node = target
    return node


def examples_of(spec, media):
    """(name, value) of the examples of a media type object."""
    found = []
    if "example" in media:
        found.append(("example", media["example"]))
    for name, example in media.get("examples", {}).items():
        example = resolve(spec, example)
        if "value" in example:
            found.append((name, example["value"]))
    return found


def clean(tokens):
    """`Vec < Foo >` as rustfmt would write it."""
    return re.sub(r"\s*(::|<|>|,)\s*", lambda match: match.group(1) + (" " if match.group(1) == "," else ""), tokens).strip()


def ok_type(return_type):
    """`T` of `Result < T , E >`."""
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
            return clean(inner[:index])
    return None


def raw_string(text):
    hashes = "#"
    while f'"{hashes}' in text:
        hashes += "#"
    return f'r{hashes}"{text}"{hashes}'


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for flag in ("--spec", "--bindings", "--names", "--out"):
        parser.add_argument(flag, type=Path, required=True)
    args = parser.parse_args()

    spec = json.loads(args.spec.read_text())
    bindings = json.loads(args.bindings.read_text())
    skipped = tomllib.loads(args.names.read_text()).get("spec_examples", {}).get("skip", {})

    # JSON pointer of the operation -> its plain client method: buffered JSON
    # response, every parameter as an argument.
    methods = {}
    for symbol in bindings["symbols"]:
        operation = symbol.get("operation")
        if not symbol["path"].startswith("client::HttpClient::") or not operation:
            continue
        if symbol["name"] != snake(operation["operation_id"]):
            continue
        methods[operation["source_json_pointer"]] = symbol

    tests = []  # (test name, Rust type, example)
    used_skips = set()

    def add(kind, operation_id, example_name, rust_type, value):
        key = f"{kind}.{operation_id}.{example_name}"
        if key in skipped:
            used_skips.add(key)
            return
        tests.append((snake(f"{kind}_{operation_id}_{example_name}"), rust_type, value))

    for path, item in spec["paths"].items():
        for http_method in HTTP_METHODS:
            operation = item.get(http_method)
            if not operation:
                continue
            pointer = "/paths/" + path.replace("~", "~0").replace("/", "~1") + "/" + http_method
            symbol = methods.get(pointer)
            if symbol is None:
                continue
            signature = symbol["signature"]
            operation_id = operation["operationId"]

            body = resolve(spec, operation.get("requestBody", {}))
            media = body.get("content", {}).get("application/json")
            requests = [a for a in signature["arguments"] if a["name"] == "request"]
            if media and requests:
                for name, value in examples_of(spec, media):
                    add("request", operation_id, name, clean(requests[0]["rust_type"]), value)

            if symbol["operation"]["response_kind"] != "json":
                continue
            returned = ok_type(signature["return_type"])
            if returned is None:
                fail(f"cannot read the response type of HttpClient::{symbol['name']}")
            for status, response in operation.get("responses", {}).items():
                if not status.startswith("2"):
                    continue
                media = resolve(spec, response).get("content", {}).get("application/json")
                if media:
                    for name, value in examples_of(spec, media):
                        add("response", operation_id, name, returned, value)

    for key in sorted(set(skipped) - used_skips):
        fail(f"{args.names}: [spec_examples] skips {key}, which is not an example of the spec")
    names = [name for name, _, _ in tests]
    if len(names) != len(set(names)):
        fail("two examples give the same test name")

    lines = [
        "//! The example bodies of the spec deserialize into the generated types.",
        "//!",
        "//! Generated by tools/generate_example_tests.py. Do not edit manually: an",
        "//! example that is wrong in the spec goes under `[spec_examples]` in",
        "//! `facade.toml`.",
        "",
        "#[allow(unused_imports)]",
        "use crate::generated::client::*;",
        "#[allow(unused_imports)]",
        "use crate::generated::types::*;",
        "",
        "#[track_caller]",
        "fn check<T: serde::de::DeserializeOwned>(example: &str) {",
        "    if let Err(error) = serde_json::from_str::<T>(example) {",
        '        panic!("the example is not a {}: {error}", std::any::type_name::<T>());',
        "    }",
        "}",
        "",
    ]
    for name, rust_type, value in sorted(tests):
        text = json.dumps(value, indent=2, ensure_ascii=False)
        lines += [
            "#[test]",
            f"fn {name}() {{",
            f"    check::<{rust_type}>({raw_string(text)});",
            "}",
            "",
        ]
    result = subprocess.run(
        ["rustfmt", "--edition", "2024", "--emit", "stdout"],
        input="\n".join(lines),
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        fail(f"rustfmt rejected the generated tests:\n{result.stderr}")
    args.out.write_text(result.stdout)
    print(f"generate_example_tests: {len(tests)} examples, {len(used_skips)} skipped", file=sys.stderr)


if __name__ == "__main__":
    main()
