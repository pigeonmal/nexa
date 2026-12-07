# Nexa Release Checklist

[![Release scope](https://img.shields.io/badge/scope-compiler%20%7C%20iOS%20%7C%20Android-blue.svg)](../README.md)

| **Scope**: CLI, Rust framework, LSP, and VS Code extension | **Current release**: `0.3.0` | **Tag format**: `vMAJOR.MINOR.PATCH` |

Run this checklist before publishing a Nexa release. It covers compiler behavior, both native targets, plugins, DevRuntime, generated references, and migration notes.

## 10-second install

```bash
curl -fsSL https://raw.githubusercontent.com/pigeonmal/nexa/main/install.sh | sh
nexa --version
```

## Quick start

```sh
export CARGO_TARGET_DIR=/tmp/nexa-verification-target
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets
cargo test --workspace
```

## Release gates

| Area | Required check | Pass condition |
|---|---|---|
| Rust workspace | The Quick start commands above | Formatting, all targets, lint, and tests pass. |
| Generated references | `cargo test -p nexa-syntax` and the applicable documentation tests | Catalogs and generated Markdown match compiler-owned data. |
| Swift AOT | `nexa test --ios` | The generated iOS host compiles and app tests pass. |
| Kotlin AOT | `nexa test --android` | The generated Android host compiles and app tests pass. |
| DevRuntime | Run the paired AOT/DevRuntime check on iOS and Android | Both hosts compile, reload the fixture, and match expected interactions. |
| Release isolation | `cargo test -p nexa-cli --test dev_runtime_command development_runtime_is_debug_only_and_removed_by_aot_regeneration` | AOT regeneration removes DevRuntime sources and plugin bridges. |
| Plugins | `cargo test -p nexa-cli --test native_plugin_build` and `cargo test -p nexa-codegen` | Plugin contracts and generated Swift, Kotlin, and supported C++ adapters pass. |
| Performance | Run [`tests/benchmark-suite.py`](../tests/benchmark-suite.py), the hot-reload latency check, and profile `examples/virtual_list.nx` on both targets when compiler, list, or rendering paths change. | Keep the JSON report with commit, device, OS, and toolchain details; compare only matching environments and inspect runtime frame time and allocations. |
| Cache compatibility | `cargo test -p nexa-cli --test cache_audit` | The cache version is documented when output-affecting behavior changes. |
| Migration notes | Review public syntax, component parameters, API signatures, and plugin contracts changed in the release | Every breaking change has a direct old-to-new example and a compiler diagnostic. |
| Release artifacts | Run `nexa release --all` with the release signing credentials | The signed iOS archive and Android bundle build from the release commit. |

## Toolchain versioning

The Cargo workspace version is the shared source for the CLI, framework crates, LSP, and VS Code
extension. Set all version metadata together, then verify it:

```sh
python3 scripts/version.py 0.3.1
python3 scripts/version.py --check
```

The version script updates Cargo and extension metadata; CI rejects drift. App versions from
`config.app.version`, plugin package versions, and third-party dependency versions remain separate.

## Publish a release

Update the shared version, review migration notes, and commit the complete release on `main`. Push
that commit and wait for CI to pass, then run:

```sh
./scripts/publish-release.sh
```

The script checks version consistency, a clean working tree, and that `main` matches `origin/main`.
It creates and pushes the matching `vMAJOR.MINOR.PATCH` tag. The tag starts the release workflow,
which builds the checksummed CLI and VS Code packages before publishing a GitHub release. The
release log lists every commit subject and commit body since the prior version tag; the first
release lists the repository history.

- Commit each app's exact `.nexa-version` pin so teammates and CI use the same compiler.
- `nexa update` changes the user-wide default without changing existing app pins.
- `nexa upgrade [VERSION]` checks a candidate with `nexa check --locked` before changing the
  current app pin. A failed check keeps the previous pin.
- New projects start pinned. An existing unpinned project records the selected toolchain on its
  first Nexa command.
- Release tags use `vMAJOR.MINOR.PATCH`; the release workflow builds checksummed CLI assets and a
  platform-matched VS Code package for macOS Intel/Apple Silicon, Linux x64, and Windows x64.

For Nexa `0.x`, a minor release may contain breaking changes. Patch releases should remain
compatible and should not require apps to change their `.nexa-version` pin.

## Device parity

For a release that changes shared UI or interaction behavior, run
[`tests/hot-reload-aot-parity.sh`](../tests/hot-reload-aot-parity.sh) on the supported iOS Simulator and Android emulator. Confirm that the same route, values, accessibility labels, and actions work in AOT and DevRuntime before collecting screenshots.

Record platform version, device model, route, and any remaining platform-specific behavior in the release notes. Keep human visual approval separate from automated Agent Review evidence.
