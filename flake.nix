{
  description = "Unofficial Mistral AI Rust SDK, generated from the OpenAPI spec with openapi-to-rust";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

    flake-parts = {
      url = "github:hercules-ci/flake-parts";
      inputs.nixpkgs-lib.follows = "nixpkgs";
    };

    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    inputs:
    inputs.flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];

      perSystem =
        {
          config,
          pkgs,
          system,
          ...
        }:
        let
          # Version and components are pinned in rust-toolchain.toml, shared
          # with rustup users. The pinned rust-overlay must know the version:
          # run `nix flake update rust-overlay` after bumping it.
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        in
        {
          _module.args.pkgs = import inputs.nixpkgs {
            inherit system;
            overlays = [ inputs.rust-overlay.overlays.default ];
          };

          packages = {
            # https://github.com/gpu-cli/openapi-to-rust — not packaged in nixpkgs.
            openapi-to-rust = pkgs.rustPlatform.buildRustPackage (finalAttrs: {
              pname = "openapi-to-rust";
              # One commit past v0.26.0, for the global `extensible_enums`
              # switch. Go back to a tagged release (fetchCrate) once one
              # includes it.
              version = "0.26.0-unstable-2026-12-04";

              src = pkgs.fetchFromGitHub {
                owner = "gpu-cli";
                repo = "openapi-to-rust";
                rev = "76608eaea60160b0bb2a79cca364b13e8180cf5e";
                hash = "sha256-5Wr2A6n2AprRTopXQYH59KepKhtaXhOjER0buTIzRIk=";
              };

              cargoHash = "sha256-FtS7UfEvh8NvH6LFaVrcZeKU3bMaF+SkfZ3Jqrdp/ic=";

              # Adds a `jiff` strategy for `format: date-time` / `date`
              # ([generator.types] in openapi-to-rust.toml); upstream only
              # offers chrono, time and string.
              patches = [ ./nix/openapi-to-rust-jiff.patch ];

              # nixpkgs' cargo hook sets AWS_LC_SYS_USE_SYSTEM=1, so rustls' crypto
              # backend (aws-lc-rs) links against the nixpkgs AWS-LC.
              nativeBuildInputs = [ pkgs.pkg-config ];
              buildInputs = [ pkgs.aws-lc ];

              # The test suite needs a git submodule and network access.
              doCheck = false;

              meta = {
                description = "OpenAPI generator for Rust: typed models, async reqwest/SSE clients, Axum server scaffolding";
                homepage = "https://github.com/gpu-cli/openapi-to-rust";
                license = pkgs.lib.licenses.mit;
                mainProgram = "openapi-to-rust";
              };
            });

            # Regenerate src/generated from openapi.yaml. Run from the repo root.
            #   generate-sdk           regenerate from the vendored spec
            #   generate-sdk --fetch   refresh openapi.yaml from upstream first
            #   generate-sdk --check   fail if src/generated is stale, or if
            #                          Cargo.toml lacks a dependency it needs (for CI)
            #
            # Three steps: `cargo xtask operation-ids` writes the overlay that
            # shortens FastAPI operationIds, openapi-to-rust writes the flat
            # client and the types, then `cargo xtask facade` groups the client
            # methods by tag (facade.rs), with the method names of facade.toml.
            # `cargo xtask conversions` adds the `From` conversions into the
            # unions (conversions.rs), and `cargo xtask example-tests` the tests
            # of the examples of the spec (spec_examples.rs). The xtask crate
            # is built on first use.
            generate-sdk = pkgs.writeShellApplication {
              name = "generate-sdk";
              runtimeInputs = [
                config.packages.openapi-to-rust
                pkgs.curl
                # cargo, to build and run xtask, and rustfmt, which it calls.
                rustToolchain
                # The linker of xtask, when run outside the dev shell.
                pkgs.stdenv.cc
              ];
              text = ''
                if [ ! -f openapi-to-rust.toml ]; then
                  echo "generate-sdk: run from the repository root (openapi-to-rust.toml not found)" >&2
                  exit 1
                fi
                check=false
                for arg in "$@"; do
                  case "$arg" in
                    --fetch)
                      curl --fail --silent --show-error --location \
                        --output openapi.yaml https://docs.mistral.ai/openapi.yaml
                      ;;
                    --check) check=true ;;
                    *)
                      echo "generate-sdk: unknown argument $arg" >&2
                      exit 2
                      ;;
                  esac
                done

                # Generate in a scratch copy. The facade step reads two large
                # JSON files that openapi-to-rust can only write next to its
                # output, and they are not part of the SDK.
                work=$(mktemp -d)
                trap 'rm -rf "$work"' EXIT
                cp -r openapi.yaml openapi-to-rust.toml overlays "$work"
                # An overlay too, but derived from the spec.
                operation_ids=overlays/operation-ids.overlay.yaml
                cargo xtask operation-ids \
                  --spec openapi.yaml --out "$work/$operation_ids"
                (
                  cd "$work"
                  openapi-to-rust generate --config openapi-to-rust.toml --quiet \
                    --bindings-metadata bindings.json --effective-spec effective-spec.json
                )
                # output_dir of openapi-to-rust.toml.
                out="$work/src/generated"
                cargo xtask facade \
                  --spec "$out/effective-spec.json" --bindings "$out/bindings.json" \
                  --names facade.toml --config openapi-to-rust.toml \
                  --out "$out/facade.rs" --methods "$out/FACADE_METHODS.md"
                cargo xtask conversions \
                  --bindings "$out/bindings.json" --out "$out/conversions.rs"
                cargo xtask example-tests \
                  --spec "$out/effective-spec.json" --bindings "$out/bindings.json" \
                  --names facade.toml --out "$out/spec_examples.rs"
                rm "$out/bindings.json" "$out/effective-spec.json"

                if [ "$check" = true ]; then
                  if ! diff --brief "$work/$operation_ids" "$operation_ids" ||
                    ! diff --recursive --brief "$out" src/generated; then
                    echo "generate-sdk: src/generated is stale, run generate-sdk" >&2
                    exit 1
                  fi
                  echo "src/generated is up to date"
                  cargo xtask check-deps
                else
                  cp "$work/$operation_ids" "$operation_ids"
                  rm -rf src/generated
                  cp -r "$out" src/generated
                  echo "Generated src/generated"
                fi
              '';
            };

            default = config.packages.openapi-to-rust;
          };

          devShells.default = pkgs.mkShell {
            packages = [
              rustToolchain
              config.packages.openapi-to-rust
              config.packages.generate-sdk
            ];
          };

          # The oldest toolchain the crate supports, to check that it still
          # builds with it: `nix develop .#msrv --command cargo check`.
          devShells.msrv = pkgs.mkShell {
            packages = [
              pkgs.rust-bin.stable."${(pkgs.lib.importTOML ./Cargo.toml).package.rust-version}.0".minimal
            ];
          };

          formatter = pkgs.nixfmt;
        };
    };
}
