# Phase 0 repository audit against plan §14

Checked the current workspace and runtime directories against the proposed
architecture in `nexa2.0plan.md` §14.

| Area | Current repository | Status |
|---|---|---|
| Core crates | All five proposed crates (`nexa-program`, `nexa-bytecode`, `nexa-vm`, `nexa-runtime-ffi`, `nexa-updates`) exist and are workspace members. | Present |
| Compiler and native backends | Syntax, IR, compiler, Swift/Kotlin backends, plugin IDL/codegen, CLI, LSP, and testkit remain in the workspace. | Present |
| Development crates | `nexa-dev-ir`, protocol, and server remain. `ProgramDelta` is in `nexa-program`; legacy Dev IR is still used by generated hosts. | Migration in progress |
| iOS runtime tree | `primitives`, `bindings`, `portable`, and `updates` exist. Development sources still live at `runtime/ios/NexaDev*.swift`; there is no `runtime/ios/development/` directory. | Partial layout |
| Android runtime tree | `portable` exists. Development sources remain at `runtime/android/NexaDev*.kt`; primitives, bindings, development, and updates are not split into the proposed directories. | Partial layout |
| Runtime mode selection | CLI has AOT, Dev, and OTA generation paths. Artifact and project-generation gates check that OTA content is removed from pure AOT output. Generated Dev hosts still use legacy Dev IR. | Partial integration |

The crate split in §14 is largely represented, while the native runtime tree
reorganization and DevRuntime migration are incomplete. These layout gaps do
not require moving files during Phase 0; moving them before host packaging is
updated would create churn without improving runtime behavior. The frozen
interfaces in `docs/architecture/nexa2.0-interfaces.md` remain the contract
for subsequent tracks.

This inventory does not establish the six-target iOS/Android × Dev/AOT/OTA
parity exit criterion. Current device and generated-host evidence is tracked in
the focused audits and remains incomplete.
