---
name: nexa-app
description: "Use when designing, building, or troubleshooting a mobile app in Nexa `.nx`, especially when the user wants a complete cross-platform app without writing Swift or Kotlin."
---

# Nexa App Development

| Scope: `.nx` apps | Targets: iOS and Android | Native output: SwiftUI and Jetpack Compose |

Build the smallest complete Nexa app that meets the user's product goal. Optimize for clear,
maintainable, fast code; avoid unnecessary architecture, dependencies, and explanations.

**Quick start:**

```nx
app Welcome {
    state visits: Int32 = 0

    Column(gap: 8, padding: 16) {
        Text("Welcome back")
        Text("Visits: \(visits)")
        Button("Add a visit") {
            visits = visits + 1
        }
    }
}
```

## Workflow

1. **Inspect first.** Read the relevant `.nx` files, `nexa.config.nx`, and `.nexa-version`. Follow
   the project's existing structure and patterns. For a new project, use the smallest structure
   that fits the request.
2. **Plan only what matters.** Identify screens, navigation, state ownership, data flow, and native
   capabilities. Choose sensible defaults; ask only for missing information that would change
   product behavior, data safety, or platform support. If an app must update via OTA, check its
   installed host contract and the [portable boundaries](../../../docs/status.md#portable-ota-boundaries)
   before choosing features; AOT support does not imply OTA support.
3. **Check the real API.** Read only the relevant entries in
   [`docs/components/README.md`](../../../docs/components/README.md), then consult the language or navigation
   guide for semantics. The catalog is authoritative; do not guess component names, parameters,
   modifiers, or lifecycle events, and do not copy large API tables into the answer.
4. **Implement one coherent feature.** Put state and other declarations in their owning app, screen,
   or component scope. Put lifecycle hooks in that scope and rendered UI directly in the same
   declaration. Keep declarations and hooks before rendered UI. Use lowercase lifecycle names such
   as `onAppear`.
5. **Keep the design simple and fast.** Prefer typed state, derive display values instead of storing
   duplicates, and keep state at the narrowest scope that owns it. Extract a component when it is
   reused or meaningfully simplifies a screen. Use stable keys and `FastList` for large collections.
   Keep work in user actions or lifecycle hooks, not in repeated view construction.
6. **Preserve cross-platform behavior.** Shared `.nx` features target iOS and Android by default.
   Use platform-specific branches only for an explicit product difference or a native constraint.
   Add a plugin only when the feature needs a native capability that Nexa does not provide.
7. **Verify the result.** Run `nexa fmt` on edited source and `nexa check` from the project. For a
   visible interaction or layout change, compare the same flow on iOS and Android when devices are
   available. Follow repository instructions for broader tests. Never claim code compiles without
   running the check.
8. **Report briefly.** Summarize the feature, files changed, assumptions, and verification. Do not
   repeat API tables or narrate routine edits. Show generated Swift or Kotlin only when requested,
   and inspect the actual generated files first.

## Code shape

Keep small apps in one file. For multi-screen apps, split by responsibility and import related
files:

```text
App.nx                 # app state, shared functions, root navigation
screens/Home.nx        # screen-local state and UI
components/TaskRow.nx  # genuinely reused UI
models/Task.nx         # shared value types
```

- App state is for values shared across screens (including long-lived native handles such as databases, engines, and warm ML models); screen state belongs to one destination; component state belongs to one reusable instance.
- Keep heavyweight native resources warm across tab switches: cancel pending operations in `onDisappear`, rather than disposing and reloading ML models or engines on every tab change.
- Apps with `screen` declarations must provide a `NavigationStack` root in every top-level UI branch. For first-launch onboarding, switch directly at the `app` root (`if !onboardingCompleted { NavigationStack(root: Onboarding, showNavigationBar: false) } else { ... }`) instead of pushing `Onboarding` from `onAppear` or blocking behind a loading branch.
- For AOT full-screen layouts and custom headers, use `showNavigationBar: false` when appropriate. Keep root sizing and system-bar insets explicit. Do not offer hidden navigation chrome as an OTA feature without verifying the installed host supports it.
- Avoid duplicated boilerplate: extract shared async workflows, snapshots, and error mapping into top-level `fn` / `async fn` helpers (never declare `fn` inside `screen`, and never nest `Task.launch` inside another `Task.launch`—use sequential `await` inside one task).
- Annotate `let` bindings explicitly (`let items: Array<T> = []`) when initialized with empty collections, `Json.parse<T>`, `Int64` fallbacks, or `null` branches.
- Use immutable values for fixed data and typed collections for lists. Use `Signal<T>` when a typed plugin API provides reactive external data.
- Keep UI components declarative. Keep networking, persistence, permission requests, and other side effects in actions or lifecycle hooks, with typed error handling where the API requires it.
- Put permissions and host configuration in `nexa.config.nx`. Read the plugin's `native.nxid` before configuring or calling a native plugin.
- Do not edit generated Swift or Kotlin to implement behavior supported by Nexa. If Nexa lacks a required feature, explain the specific gap and offer the closest working design.

## Reference map

| Need | Source |
|---|---|
| Component syntax and explanation | [`docs/components/README.md`](../../../docs/components/README.md) |
| Types, expressions, collections, standard APIs | [`docs/language-guide.md`](../../../docs/language-guide.md) |
| State, screens, navigation | [`docs/state-and-navigation.md`](../../../docs/state-and-navigation.md) |
| Project configuration and CLI | [`docs/getting-started.md`](../../../docs/getting-started.md) |
| Working app patterns | `examples/` and `examples/archetypes/` |
| Native plugin APIs | `plugins/<name>/README.md` and `native.nxid` |

The main commands are `nexa create`, `nexa fmt`, `nexa check`, `nexa dev`, `nexa test`, and
`nexa release`. Read the CLI reference for current flags; do not invent commands or options.

## Visual QA

When a UI task changes appearance or interaction and Argent plus a simulator/emulator are available,
use the argent skills workflow to exercise both platforms and compare the same screen state.
Otherwise, compile both targets and state which device checks could not be run.
