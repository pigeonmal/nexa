# Project Bootstrap Reference

Install the CLI, create/configure an app, and run native targets. iOS builds require macOS/Xcode; Android builds require JDK/SDK. Rust is only needed to build Nexa from source.

---

## 1. System Requirements

| Toolchain | Minimum Version | Required For | Verification Command |
|---|---|---|---|
| **Rust** | `1.85.0+` | Building Nexa from source | `rustc --version` |
| **macOS & Xcode** | `macOS 14+`, `Xcode 15+` | iOS builds & simulators | `xcodebuild -version` |
<!-- nexadoc:begin android-sdk-requirement -->
| **Android SDK & JDK** | `JDK 17+`, `Android SDK Platform 37` | Android builds & emulators | `javac -version`, `adb --version` |
<!-- nexadoc:end android-sdk-requirement -->

> [!TIP]
> Run `nexa doctor` to check Rust, Xcode and simulator tools, Java, ADB, Clang, the Android SDK, and the configured plugin dependencies and lockfile. Plugin checks use cached sources only.

Generated Android projects compile against the Android SDK Platform listed above. An Android emulator is optional when building for a connected device; `nexa doctor` reports when no emulator is configured.

---

## 2. Installation

Install the latest Nexa CLI for your user account. The installer verifies the release SHA-256
checksum, adds Nexa to your user PATH, and does not require administrator access.

```bash
curl -fsSL https://raw.githubusercontent.com/pigeonmal/nexa/main/install.sh | sh
nexa --version
```

On Windows PowerShell, run `irm https://raw.githubusercontent.com/pigeonmal/nexa/main/install.ps1 | iex`.

`nexa update` changes the user-wide default. Each app keeps its exact compiler in the tracked
`.nexa-version` file. `nexa upgrade [VERSION]` checks a candidate with `nexa check --locked`
before changing that app's pin. New apps are pinned at creation, and an existing unpinned app
adopts the selected toolchain on its first Nexa command.

---

## 3. Project Creation & Structure

Create a new application with the standard scaffold:

```bash
nexa create Pulse
cd Pulse
```

### Directory Layout

```text
Pulse/
├── App.nx                   # Application UI, state, and behavior
├── nexa.config.nx           # App identity, platform floors, and permissions
├── .nexa-version            # Exact Nexa compiler version used by this app
├── .nexa/                   # Local signing settings; ignored by Git
└── build/                   # Native output created by dev, test, or release
```

---

## 4. Configuration: `nexa.config.nx`

App identity, platform floors, network settings, and permission purpose messages live in `nexa.config.nx`. `nexa create` generates this configuration shape:

```nexa
config {
    app {
        displayName: "Pulse App",
        version: "1.0.0",
        buildNumber: 1,
        orientation: "portrait-phones",
        deepLinks: []
    }
    flavors { staging { suffix: "staging" } }
    assets { icon: "", splash: "" }
    ios {
        minVersion: "16.0",
        bundleIdentifier: "dev.nexa.pulse",
        arch: ["arm64"],
    }
    android {
        minSdk: 24,
        targetSdk: 36,
        applicationId: "dev.nexa.pulse",
        arch: ["arm64", "x86_64"],
        cronet { provider: "play-services", diskCacheSizeMb: 64 },
    }
    permissions {
        camera: "Scan a return label to look up an order.",
        photos: "Choose a profile image for your account."
    }
}
```

Custom icon sets live directly in `assets/icons/<Set>/`; no app configuration
is needed. Add SVG files, then use `Icon(Icons.Set.name)` in an icon slot or on
its own. See the [custom icon guide](custom-icons.md) for SVG authoring, font
sidecars, rendering behavior, and migration from the removed config tables.

### Configuration Options Reference

> Generated from `ProjectConfig::from_defaults`, so the Default column is what the compiler
> substitutes for an omitted key. Run `cargo test -p nexa-cli --test project_config_reference`
> with `NEXA_UPDATE_SNAPSHOTS=1` to regenerate.

<!-- nexadoc:begin config-options -->
| Section | Key | Type | Default | Description |
|---|---|---|---|---|
| `app` | `displayName` | `String` | `"NexaApp"` | Human-readable app name shown on the device launcher. |
| `app` | `version` | `String` | `"1.0.0"` | Semantic version string (`MAJOR.MINOR.PATCH`). |
| `app` | `buildNumber` | `Int32` | `1` | Monotonically increasing build integer. |
| `app` | `orientation` | `String` | `"all"` | `"all"`, `"portrait"`, or `"portrait-phones"`. |
| `app` | `deepLinks` | `Array<String>` | `[]` | App URL schemes and HTTPS origins that register typed routes. A link uses the screen slug and supplies scalar arguments in the path or by parameter name in the query. |
| `app` | `stagingSuffix` | `String` | `"staging"` | Application ID suffix applied by the implicit `staging` flavor. |
| `assets` | `icon` | `String` | `—` | Path to the app icon asset. |
| `assets` | `splash` | `String` | `—` | Path to the splash image asset. |
| `assets` | `fonts` | font family to weight and path map | `—` | Aliases a logical fontFamily name to TTF or OTF faces and explicit weights. |
| `flavors.<name>` | `suffix` | `String` | `—` | Application ID suffix for that named flavor. Defaults to the flavor name when omitted. |
| `ios` | `minVersion` | `String` | `"16.0"` | Minimum supported iOS deployment target. |
| `ios` | `bundleIdentifier` | `String` | `"com.nexa.nexaapp"` | Reverse-DNS iOS app ID, derived from the project name by default. |
| `ios` | `appGroupIdentifier` | `String` | `—` | App Group identifier for plugins and widgets that share storage. |
| `ios` | `icon` | `String` or `Array<String>` | `—` | Primary and alternate app icon asset names. |
| `ios` | `arch` | `String` or `Array<String>` | `—` | Requested iOS architectures. Device builds require `arm64`. |
| `android` | `minSdk` | `Int32` | `23` | Minimum supported Android API level. Must be at least every used plugin's `minSdk`. |
| `android` | `targetSdk` | `Int32` | `36` | Target Android API level. Nexa currently requires `36`. |
| `android` | `applicationId` | `String` | `"com.nexa.nexaapp"` | Android package name, derived from the project name by default. |
| `android` | `icon` | `String` or `Array<String>` | `—` | Primary and alternate app icon asset names. |
| `android` | `arch` | `String` or `Array<String>` | `—` | Requested Android ABIs. |
| `android.cronet` | `provider` | `String` | `"play-services"` | `"play-services"` or `"embedded"` network provider. |
| `android.cronet` | `diskCacheSizeMb` | `Int32` | `64` | Cronet disk cache size in MiB. |
| `ota` | `channel` | `String` | `"production"` | Lowercase OTA release channel shared by the host and signed bundles. |
| `ota.trustedKeys.<keyID>` | `publicKey`, `validFromSequence`, `revokedAtSequence` | Ed25519 public key and `UInt64` sequence bounds | `—` | Host-owned public verifier key. The key must be 32 bytes encoded as 64 hex characters; revocation is exclusive at the configured sequence. |
| `ota.repository` | `trustedRoot`, `metadataUrl`, `targetsUrl`, `targetName` | host-owned TUF repository settings | `—` | Opt-in signed update fetch. Requires host-owned `trustedKeys`; Nexa embeds the TUF root JSON in the signed app, accepts HTTPS or file URLs, verifies the target metadata and digest, then stages the candidate for the next launch. |
| `permissions` | `<permission>` | `String` | `—` | Declares a permission; the message supplies its iOS usage description, and Nexa adds the matching Android manifest permissions. |
| `dependencies.<alias>` | `id`, `path` | strings | `—` | Local plugin package identity and path. |
| `dependencies.<alias>` | `id`, `git`, `rev`, `package` | strings | `—` | Pinned Git plugin source and optional package subdirectory. `rev` is required with `git`. |
| `plugins.<alias>` | `scalar option values` | string, boolean, or string array | `—` | Compile-time plugin options validated against the plugin contract. |
<!-- nexadoc:end config-options -->

---

## 5. Development Workflow & CLI

```bash
# 1. Type check the app for both targets
nexa check

# 2. Start live development with hot reload
nexa dev

# 3. Target a specific platform
nexa dev --ios
nexa dev --android
```

### CLI Command Matrix

> Generated from the CLI's own command and flag tables. Run
> `cargo test -p nexa-cli --test project_config_reference` with `NEXA_UPDATE_SNAPSHOTS=1` to
> regenerate.

<!-- nexadoc:begin cli-commands -->
| Command | Key Flags | Description |
|---|---|---|
| `nexa create <name>` | `--directory <path>` | Creates the app source, configuration, and local signing template. |
| `nexa check` | `--ios`, `--android`, `--locked`, `--deny-warnings`, `--audit`, `--json` | Validates source, plugin dependencies, types, and platform constraints; `--json` emits structured diagnostics for CI and editors. |
| `nexa fmt` | `--check` | Formats Nexa source files or checks whether they need formatting. |
| `nexa dev` | `--ios`, `--android`, `--all`, `--platform <ios\|android\|all>`, `--arch <arch>`, `--once`, `--compile-only`, `--dry-run`, `--flavor <name>`, `--staging`, `--out <directory>`, `--locked` | Builds and launches a native app with DevRuntime hot reload; `--dry-run` prints the plan. |
| `nexa test` | `--unit-only`, `--ios`, `--android`, `--all`, `--platform <ios\|android\|all>`, `--arch <arch>`, `--flavor <name>`, `--staging`, `--dry-run`, `--out <directory>`, `--locked` | Runs app tests; `--unit-only` skips native test hosts and `--dry-run` prints the build plan. |
| `nexa release` | `--ios`, `--android`, `--all`, `--platform <ios\|android\|all>`, `--arch <arch>`, `--flavor <name>`, `--staging`, `--dry-run`, `--out <directory>`, `--locked` | Builds an iOS archive or Android AAB using platform signing credentials; `--dry-run` prints the plan. |
| `nexa doctor` | `—` | Checks Rust, Xcode and simulator tools, Java, ADB, Clang, the Android SDK, and configured plugin dependencies without fetching or editing files. |
| `nexa update` | `—` | Installs the latest Nexa toolchain as the global default; app-specific pins stay unchanged. |
| `nexa upgrade [VERSION]` | `—` | Checks a candidate toolchain and updates only the current project's `.nexa-version` pin when validation succeeds. |
| `nexa audit <file>` | `--target <ios\|android\|all>`, `--release-sizes`, `--optimization-report`, `--out <path>` | Reports dependency resolution, compiler and codegen timings, generated source size, reachable features, permissions, and optional optimizer or native release measurements. |
| `nexa plugin <subcommand>` | `init <plugin.id> --out <directory>`, `check <package-directory\|native.nxid>`, `generate <package-directory\|native.nxid> --target <swift\|kotlin\|cpp>`, `doc <package-directory\|native.nxid> [--out <file>]` | Scaffolds and validates plugin packages, generates native bindings, and writes a typed API reference from `.nxid`. |
<!-- nexadoc:end cli-commands -->

`nexa check --json` writes one JSON report to stdout. It contains `formatVersion`, `ok`, `platform`, `diagnostics`, and `error`; each diagnostic has `severity`, `code`, `file`, `span`, and `message`. Compiler diagnostics include source locations, warnings include their stable code, and fields unavailable for a configuration error are `null`. The command exit status still indicates success or failure. Use `nexa audit` separately because `--audit` cannot be combined with `--json`.

### Interactive Portable Dev Host Shortcuts

While `nexa dev` is running in your terminal:

| Key Shortcut | Action | Description |
|---|---|---|
| `r` | **Hot Reload** | Updates views, functions, state initializers, and component trees instantly. |
| `Shift + R` | **Hot Restart** | Clears in-memory state and restarts the application flow. |
| `b` | **Rebuild Native Host**| Re-runs native compiler (Xcode/Gradle) when plugins or native code change. |
| `p` | **Toggle Overlay** | Toggles the on-device live FPS and frame latency diagnostics HUD. |
| `t` | **Runtime Trace** | Prints opt-in state, task, and native-call events without values or task handles. |

When a source compile fails, the running debug app keeps the last working screen and shows a tappable error banner. Choose **Open in editor** to open the reported file and line through the desktop's `vscode://` URL handler. Uncaught failures in asynchronous actions, tasks, and native event callbacks also show their `.nx` call site when available, alongside the runtime stack trace.

Hot reload keeps state while its scope, name, and declared shape stay the same. Changing only an initializer does not reset a live value. Changing a state type, a struct field, or an enum case set reinitializes that state; removing a state drops it. This applies to app, screen, and reusable component state. **Hot Restart** resets in-memory state from the current initializers.

---

## 6. Your First Complete App

This task board demonstrates typed state, input, filtering, immutable struct updates, and list rendering:

```nexa
struct TaskItem {
    id: Int32,
    title: String,
    priority: String,
    isCompleted: Bool,
    dueLabel: String,
}

app PulseTasks {
    state tasks: Array<TaskItem> = [
        TaskItem(1, "Review the release checklist", "High", false, "Today"),
        TaskItem(2, "Send design feedback", "Normal", true, "Yesterday")
    ]
    state draftTitle: String = ""
    state showCompleted: Bool = false

    Column(gap: 16, padding: 16) {
        Text("Today's tasks", fontSize: 26, fontWeight: Bold)
        Row(gap: 8) {
            TextInput(value: draftTitle, placeholder: "Add a task")
            Button("Add task", icon: Icons.system.add, disabled: draftTitle == "") {
                if draftTitle != "" {
                    tasks.append(TaskItem(tasks.count + 1, draftTitle, "Normal", false, "Today"))
                    draftTitle = ""
                }
            }
        }
        Switch(value: showCompleted, label: "Show completed tasks")

        FastList(tasks.filter { task -> showCompleted || !task.isCompleted }, key: .id) { task, index in
            Row(gap: 12, padding: 12, background: "#F1F5F9", cornerRadius: 10) {
                Button(task.isCompleted ? "Reopen" : "Complete", style: Plain) {
                    tasks = tasks.map { current ->
                        if current.id == task.id {
                            TaskItem(current.id, current.title, current.priority, !current.isCompleted, current.dueLabel)
                        } else {
                            current
                        }
                    }
                }
                Column(gap: 4) {
                    Text("\(index + 1). \(task.title)", fontWeight: Semibold)
                    Text(task.dueLabel, fontSize: 13, color: "#64748B")
                }
                Spacer()
                Row(padding: 6, background: "#E2E8F0", cornerRadius: 6) {
                    Text(task.priority, fontSize: 12, fontWeight: Semibold, color: "#334155")
                }
            }
        }
    }
}
```

---

## 7. Next Steps

- Language semantics: [`language-guide.md`](language-guide.md) covers static typing, collections, and `Result<T, E>`.
- Component syntax and concise explanations: generated [`components/README.md`](components/README.md), with one page per purpose.
- Check [**State & Navigation**](state-and-navigation.md) for multi-screen stacks, modal sheets, and reactive signals.
