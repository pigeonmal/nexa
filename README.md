# Nexa ⚡

**The Ahead-Of-Time (AOT) Native Mobile Framework**  
Compiles declarative `.nx` apps directly into 100% native **Swift (SwiftUI)** for iOS and **Kotlin (Jetpack Compose)** for Android.

[![License](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.85+-orange.svg)](https://www.rust-lang.org)
[![Swift](https://img.shields.io/badge/swift-6.0-red.svg)](https://swift.org)
[![Kotlin](https://img.shields.io/badge/kotlin-2.4-purple.svg)](https://kotlinlang.org)
[![Platforms](https://img.shields.io/badge/platforms-iOS%2016+%20%7C%20Android%2023+-brightgreen.svg)]()

---

## Why Nexa?

Nexa eliminates the performance and architectural compromises of legacy cross-platform tools. There is **no bundled JavaScript engine**, **no custom canvas renderer**, and **zero runtime reflection**.

| Architectural Dimension | React Native | Flutter | Kotlin Multiplatform | Nexa ⚡ |
|---|---|---|---|---|
| **UI Rendering Engine** | JS Bridge / Fabric | Impeller (C++ Canvas) | Compose Multiplatform | **100% Native SwiftUI & Jetpack Compose** |
| **Runtime Engine Footprint** | Bundled Hermes / V8 (~15 MB) | Bundled Flutter Engine (~10 MB) | Bundled JVM / Native Runtime | **Zero Overhead (Direct OS Frameworks)** |
| **UI Type Erasure** | N/A (Dynamic JS) | Skia / Impeller Objects | Composable State Boxing | **Zero `AnyView` / Primitive Unboxed States** |
| **Hot Reload & Dev DX** | Fast Refresh (JS only) | Hot Reload (Dart VM) | Experimental | **State-Preserving Portable Hot Reload (<100 ms p95)** |
| **Native Plugin Bridge** | JNI / TurboModules | MethodChannels / FFI | Expect/Actual / C-Interop | **Statically-Typed `.nxid` (Swift, Kotlin, C++20)** |
| **Reactive Database** | Community Async Bridges | SQLite FFI Wrappers | SQLDelight / Room3 | **Optional SQLite plugin with typed `Signal<T>` queries** |

---

## Architecture Pipeline

```mermaid
graph TD
    NX[".nx Source Code"] --> Syntax["nexa-syntax\n(Lexer, Parser & AST)"]
    Syntax --> Compiler["nexa-compiler\n(Semantic Checks, Type Inference & Inlining)"]
    Compiler --> IR["nexa-ir\n(Typed Platform-Neutral IR)"]
    IR --> SwiftBackend["nexa-backend-swift\n(Swift 6 & SwiftUI Codegen)"]
    IR --> KotlinBackend["nexa-backend-kotlin\n(Kotlin & Jetpack Compose Codegen)"]
    PluginIDL[".nxid Plugin Contracts"] --> Codegen["nexa-codegen\n(Swift / Kotlin / C++20 JNI)"]
    Codegen --> SwiftBackend
    Codegen --> KotlinBackend
    SwiftBackend --> iOSBuild["Native iOS App (Xcode / SwiftPM)"]
    KotlinBackend --> AndroidBuild["Native Android App (Gradle / AGP)"]
    Syntax --> LSP["nexa-lsp (IDE Diagnostics & Autocomplete)"]
```

---

## Nexa 2.0 runtime

Nexa keeps pure AOT as a first-class target and adds an opt-in portable engine
shared by development and OTA updates:

- **Native by default** — `.nx` compiles to SwiftUI/Compose with no interpreter,
  reflection, or `AnyView` in hot paths.
- **Fast hot reload** — dev hosts negotiate `program_delta_v1`, apply NXPD
  deltas transactionally, and preserve per-identity state, scroll and focus.
  The full-feature ABI 10 benchmark measures 50-sample save-to-frame p95 of
  **88/93/81 ms** on iOS and **86 ms** on Android.
- **Signed OTA updates** — NXOTA bundles, TUF metadata, a three-slot recovery
  ledger, NXRS resources, and Live activation with NXAH state handoff, schema
  reconciliation, seeded first render, deferral and rollback.
- **One semantic contract** — the Rust compiler, SwiftUI and Compose backends,
  and the portable VM share the same typed IR and component catalog.

See [`docs/architecture.md`](docs/architecture.md) for the design and
[`docs/status.md`](docs/status.md) for the roadmap.

---

## 10-Second Quick Start

### 1. Installation

```bash
curl -fsSL https://raw.githubusercontent.com/pigeonmal/nexa/main/install.sh | sh
nexa --version
```

Windows PowerShell: `irm https://raw.githubusercontent.com/pigeonmal/nexa/main/install.ps1 | iex`.

### 2. Create & Launch an App

```bash
nexa create TaskFlow
cd TaskFlow
nexa dev
```

### CLI Command Reference

| Command | Syntax | Description |
|---|---|---|
| **Create Project** | `nexa create <name>` | Scaffolds a production-ready `.nx` app with Android & iOS templates. |
| **Type Check** | `nexa check` | Blazing-fast whole-project verification without launching native compilers. |
| **Live Development** | `nexa dev [--ios \| --android]` | Boots simulator/emulator with live portable hot reload. |
| **Run Tests** | `nexa test [--unit-only]` | Executes all in-language `.nx` `test` blocks and native test runners. |
| **Release Build** | `nexa release [--ios \| --android]` | Emits signed Android AABs and iOS production IPA archives. |
| **OTA Updates** | `nexa ota build\|verify\|publish\|rollback` | Builds signed portable update bundles, verifies TUF metadata, and manages local channels. |
| **Update CLI** | `nexa update` | Installs the latest CLI as the user-wide default without changing app pins. |
| **Upgrade App** | `nexa upgrade [VERSION]` | Checks a candidate toolchain, then updates only this app's version pin. |
| **Health Check** | `nexa doctor` | Checks native toolchains, Android SDK, and configured plugin dependencies without fetching packages. |
| **Plugin Authoring**| `nexa plugin new\|check\|generate` | Scaffolds, validates, and generates local plugin contracts. There is no registry install command. |

### Hot Reload Interactive Keys

When running `nexa dev`:
- `r` — Instantly reloads layout, functions, custom components, and styles.
- `Shift+R` — Hot restart (resets in-memory app state and reloads).
- `b` — Triggers a full native background rebuild and relaunch.

---

## Example: Task Board

This app keeps tasks in typed state, adds a task from a text field, filters completed rows, and updates a task immutably. Layout and text styling are component arguments in Nexa source.

```nexa
struct TaskItem {
    id: Int32,
    title: String,
    priority: String,
    isCompleted: Bool,
    dueLabel: String,
}

app TaskManager {
    state tasks: Array<TaskItem> = [
        TaskItem(1, "Review the release checklist", "High", false, "Today"),
        TaskItem(2, "Send design feedback", "Normal", true, "Yesterday")
    ]
    state showCompleted: Bool = false
    state draftTitle: String = ""

    Column(gap: 16, padding: 16) {
        Text("Team tasks", fontSize: 26, fontWeight: Bold)
        Row(gap: 8) {
            TextInput(value: draftTitle, placeholder: "Add a task")
            Button("Add task", icon: "add", disabled: draftTitle == "") {
                if draftTitle != "" {
                    tasks.append(TaskItem(tasks.count + 1, draftTitle, "Normal", false, "Today"))
                    draftTitle = ""
                }
            }
        }
        Switch(value: showCompleted, label: "Show completed tasks")
        if tasks.isEmpty {
            ContentUnavailable(title: "No tasks yet", icon: "checklist", description: "Add a task to start your list.")
        } else {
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
}
```

---

## Official Native Plugins

Nexa maintains a first-party native plugin ecosystem under [`plugins/`](https://github.com/pigeonmal/nexa-plugins):

> The table below is generated from each package's `plugin.config.nx`. Do not edit it by hand;
> run `cargo test -p nexa-cli --test plugin_reference` with `NEXA_UPDATE_SNAPSHOTS=1` to
> regenerate. Platform floors come from the manifests, so they cannot disagree with what the
> plugin generator actually emits.

<!-- nexadoc:begin plugin-index -->
| Plugin | Package ID | Key Capabilities | Supported Platforms |
|---|---|---|---|
| **Biometrics** | `dev.nexa.biometrics` | Face ID, Touch ID, and Android BiometricPrompt | iOS 13.0+ \| Android 28+ |
| **Browser** | `dev.nexa.browser` | In-app Safari and Chrome Custom Tabs for OAuth flows | iOS 16.0+ \| Android 23+ |
| **Camera** | `dev.nexa.camera` | Native camera preview, photo capture, video recording | iOS 17.0+ \| Android 23+ |
| **Data Extractor** | `dev.nexa.data-extractor` | On-device Vision OCR, barcode scanning, text recognition | iOS 13.0+ \| Android 28+ |
| **Download Manager** | `dev.nexa.download-manager` | Managed downloads with progress and cancellation | iOS 16.0+ \| Android 24+ |
| **In-App Purchases** | `dev.nexa.in-app-purchases` | StoreKit 2 and Google Play Billing subscriptions | iOS 17.0+ \| Android 23+ |
| **Mail Composer** | `dev.nexa.mail-composer` | Native email composition sheets with attachments | iOS 16.0+ \| Android 23+ |
| **Maps** | `dev.nexa.maps` | Interactive MapKit and Google Maps views with pins | iOS 17.0+ \| Android 23+ |
| **Media Picker** | `dev.nexa.media-picker` | System photo and video picker without privacy permissions | iOS 16.0+ \| Android 23+ |
| **MMKV** | `dev.nexa.mmkv` | High-speed memory-mapped key-value storage | iOS 13.0+ \| Android 21+ |
| **Music Player** | `dev.nexa.music-player` | Background audio playback, queue management, lock screen controls | iOS 16.0+ \| Android 24+ |
| **Notifications** | `dev.nexa.notifications` | Scheduled local notifications, badge counts, actions | iOS 13.0+ \| Android 23+ |
| **Sensors** | `dev.nexa.sensors` | Accelerometer, gyroscope, and magnetometer telemetry | iOS 17.0+ \| Android 26+ |
| **Share Sheet** | `dev.nexa.share-sheet` | Native sharing for text and links | iOS 16.0+ \| Android 23+ |
| **Social Sign-In** | `dev.nexa.social-sign-in` | Typed Google and Apple identity credentials | iOS 16.0+ \| Android 23+ |
| **SQLite** | `dev.nexa.sqlite` | Reactive `observeQuery<T>`, WAL mode, cross-process sync | iOS 13.0+ \| Android 23+ |
| **Text Codec** | `dev.nexa.text-codec` | Base64 UTF-8 text decoding without extra dependencies | iOS 13.0+ \| Android 21+ |
| **Video Player** | `dev.nexa.video-player` | Hardware-accelerated HLS and MP4 video playback | iOS 17.0+ \| Android 23+ |
| **Websocket** | `dev.nexa.websocket` | Low-latency binary and text WebSockets with auto-reconnect | iOS 13.0+ \| Android 21+ |
| **Webview** | `dev.nexa.webview` | In-app browser engine with two-way JavaScript bridge | iOS 16.0+ \| Android 24+ |
| **YouTube Downloader** | `dev.nexa.youtube-downloader` | YouTube stream extraction with playback metadata and request headers | iOS 16.0+ \| Android 24+ |
<!-- nexadoc:end plugin-index -->

---

## License

Nexa is open-source software licensed under the **Mozilla Public License 2.0 (MPL-2.0)**. The Rust framework spans all 20 crates in this workspace. See [LICENSE](LICENSE) for details.
