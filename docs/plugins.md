# Create a native plugin

Use a plugin to add an optional native capability without making Nexa's core depend on its SDK or runtime. The package contract is `native.nxid`; `plugin.config.nx` declares its sources, platform requirements, dependencies, permissions, and assets.

## 1. Scaffold a package

```sh
nexa plugin new dev.example.sensor --out plugins/sensor --name Sensor
```

A native scaffold creates `plugin.config.nx` and `native.nxid`. Implement platform code under the source roots declared by the manifest. For a Nexa-only package, use `--kind pure`; the scaffold creates `plugin.nx` and no native contract.

Plugins are local packages; there is no registry or install command. An app declares one by path:

```nx
plugin "plugins/sensor" as Sensor
```

Keep the package small and build a vertical slice: app declaration, typed call, native implementation, generated binding, and one app that compiles with it.

## 2. Define the typed contract

`native.nxid` declares the app-facing API and native implementation boundary. It supports `String`, `Bool`, signed and unsigned 8/16/32/64-bit integers, `Float32`, `Float64`, `Bytes`, `Array<T>`, `Set<T>`, `Map<K,V>`, `Pair<A,B>`, `Triple<A,B,C>`, structs, enums, typed errors, services, native classes, and native components. Set elements and map keys must be scalars. Optionals cannot be stored.

- Use `service` for stateless calls.
- Use `native class` for identity, construction, properties, or explicit disposal.
- Use `native component` for a native visual component with typed properties, events, and optional methods.
- Declare async and throwing behavior in the signature. App code handles throwing calls with `try { ... } catch { ... }` and matching error variants.

```nxid
error AccountError {
    unavailable
}

/// Loads a saved account profile.
service Account {
    async fn load(customerId: String) -> Profile? throws AccountError
}

struct Profile {
    displayName: String
    verified: Bool = false
}
```

Use standalone `//` or `///` lines directly above a declaration or member to document the generated API. Consecutive lines form one description; a blank line breaks the association and inline comments are ignored.

### Compile-time options

Declare options in the IDL `config` block. Options use scalar string, boolean, integer, or floating-point types and can have typed defaults. App values go under `plugins { Namespace { ... } }` in `nexa.config.nx`. Nexa validates required, unknown, and mistyped values before generation and emits native constants; it does not create a runtime options dictionary.

```nxid
config {
    endpoint: String
    timeoutMs: Int32 = 15000
}
```

```nx
config {
    plugins {
        Feed {
            endpoint: "https://api.example.com"
        }
    }
}
```

### Native components and refs

A component's properties become named arguments on `Namespace.Component(...)`; events become `.onEvent { ... }` modifiers. Call instance methods through a matching `ComponentRef<Namespace.Component>`.

```nxid
error PlayerControlFailure {
    unavailable
}

native component MediaTimeline {
    prop source: String
    fn seek(position: Float64) -> Void throws PlayerControlFailure
    async fn currentPosition() -> Float64 throws PlayerControlFailure
}
```

Generated refs return `Result<_, ComponentRefError<E>>`, distinguishing a detached component from its declared plugin error. Calls before attachment or after detachment fail immediately and are not queued. Attach method callbacks when the native view becomes available; clear them on release. Detaching blocks new calls but does not cancel in-flight work. Async methods run in the caller's Swift task or Kotlin coroutine.

### Typed values and errors

Generic methods bind `T` at each call site; generation emits concrete typed readers or writers. Sets and maps serialize in canonical byte order across platforms. Persisted values need a version field or a new key when a struct changes.

Swift errors are associated-value `Error` enums. Kotlin errors are sealed `Exception` subclasses with `@Throws`. Async throwing calls require explicit `try`/`catch`; handle declared variants and use `else` for untyped failures.

## 3. Declare platform integration

`plugin.config.nx` uses `schema: 2` and declares `id`, `version`, `sources.native` or `sources.nexa`, optional `assets`, and `ios`, `android`, and `cpp` blocks. Use the scaffold as the schema template; `nexa plugin check` rejects unknown fields, missing paths, and unsupported values.

| Block | Declare |
|---|---|
| `ios` | `minVersion`, Swift `sources` and `extensionSources`, frameworks, XCFrameworks, Swift packages, resources, privacy manifest, usage descriptions, entitlements, app delegate, background modes, and linker flags. |
| `android` | `minSdk`, Kotlin `sources`, resources, AARs, Maven dependencies and repositories, ProGuard rules, permissions, application metadata, picture-in-picture, services, and optional native libraries. |
| `cpp` | Standard (`c++17`, `c++20`, or `c++23`), source files, and headers. |

An iOS Swift package declares `url`, `products`, optional `extensionProducts`, and exactly one of `from`, `branch`, or `revision`. Prefer a pinned revision when upstream has no release tag. Android Maven coordinates belong under `android.dependencies`. `android.optionalNativeLibraries` requests optional vendor-library access. Plugin assets are copied with deterministic lowercase-safe names to Android `drawable-nodpi` and an iOS asset catalog.

`hostCapabilities: ["network"]` opts a reachable plugin into Nexa's shared URLSession/Cronet host implementation. It is the only supported value. Reuse Nexa's typed core network/path/file bindings; do not add a second HTTP or image engine.

## 4. Implement native behavior

Keep platform SDK types out of `.nxid` values. Generated bindings call package implementations through typed factories.

| Concern | iOS | Android |
|---|---|---|
| Calls | Native classes are `@MainActor` by default. `threadsafe native class` opts out with an unchecked-Sendable, nonisolated wrapper; it cannot declare events. | Methods run on the caller's coroutine dispatcher. Nexa does not move plugin work to another dispatcher. |
| Async | Swift task cancellation follows the caller. | Suspend cancellation follows the caller's coroutine. |
| Component ownership | Clear ref callbacks when the native view is released. | Clear ref callbacks when the composable leaves composition. |

### Borrowed C++ byte input

Use `BufferView` only as a direct, non-optional method parameter consumed before return. It is invalid in stored fields, properties, events, nested parameters, and return values. Treat it as read-only. Async code must copy it into owned memory before returning a future and must not capture the view. Nexa app code passes ordinary `Bytes`.

```nxid
service FrameDecoder {
    fn decode(frame: BufferView) -> Int32
}
```

The iOS bridge holds `Data.withUnsafeBytes` while C++ consumes or copies `{data, size}`. Android stages `ByteArray` in a direct `ByteBuffer` and passes its address and capacity through JNI. Async implementations copy to owned storage before returning. C++ adapters support fewer signatures than Swift/Kotlin; validate the generated C++ contract before promising parity.

## 5. Validate and generate

| Command | Use |
|---|---|
| `nexa plugin check <package-directory|native.nxid>` | Validate manifest, IDL, declared sources/assets, Nexa syntax, and available Swift/Kotlin checks. Native checks need installed SDKs; external dependencies can prevent local type-checking. |
| `nexa plugin generate <package-directory|native.nxid> --target <swift|kotlin|cpp> [--package <name>] [--out <dir>]` | Generate a typed Swift or Kotlin binding, or the supported C++ contract. |
| `nexa plugin doc <package-directory|native.nxid> [--out <file>]` | Render full API documentation from IDL declarations and comments; without `--out`, print to stdout. |

Generate every target the manifest claims, inspect the output, then compile a minimal Nexa app that calls the API. `check` does not replace host integration builds.

## Compiler analyzers

`compiler.analyzer` declares an executable and argument array launched from the package root without a shell. Nexa sends a versioned JSON request; stdout is reserved for its JSON response. Diagnostics may report severity, source span, and target. Hosts can also register in-process `nexa-plugin-compiler-api` hooks: `inspect_node` sees typed components, `inspect_call` sees resolved native signatures, and `finalize` runs after traversal. Use `ExtensionContext.report_call_error` to bind a diagnostic to a call.

## Examples and implementation source

- [`fast-math` native package](../examples/plugins/fast-math/): manifest, IDL, and C++ implementation.
- [SQLite plugin guide](../plugins/sqlite/README.md): typed rows, migrations, and reactive queries.
- [`nexa-plugin-idl` and `nexa-codegen`](../crates/): parser, validation, and binding generation.
