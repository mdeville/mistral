{
  description = "Mistral AI Rust SDK, generated from the OpenAPI spec with openapi-to-rust";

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
          # Latest stable toolchain known to the pinned rust-overlay;
          # bump it with `nix flake update rust-overlay`.
          rustToolchain = pkgs.rust-bin.stable.latest.default.override {
            extensions = [
              "rust-src"
              "rust-analyzer"
            ];
          };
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
            #   generate-sdk --check   fail if src/generated is stale (for CI)
            generate-sdk = pkgs.writeShellApplication {
              name = "generate-sdk";
              runtimeInputs = [
                config.packages.openapi-to-rust
                pkgs.curl
              ];
              text = ''
                if [ ! -f openapi-to-rust.toml ]; then
                  echo "generate-sdk: run from the repository root (openapi-to-rust.toml not found)" >&2
                  exit 1
                fi
                if [ "''${1:-}" = "--fetch" ]; then
                  shift
                  curl --fail --silent --show-error --location \
                    --output openapi.yaml https://docs.mistral.ai/openapi.yaml
                fi
                exec openapi-to-rust generate --config openapi-to-rust.toml "$@"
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

          formatter = pkgs.nixfmt;
        };
    };
}
