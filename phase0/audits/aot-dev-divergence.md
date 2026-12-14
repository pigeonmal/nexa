# Phase 0: AOT and DevRuntime divergence audit

## Finding

Parity is not established. The first systematic divergence seam is before
native rendering: AOT backends lower typed compiler IR into generated Swift or
Kotlin, while DevRuntime lowers to `nexa_dev_ir::DevProgram` and interprets its
dynamic node payloads independently in Swift and Kotlin. Sharing native
primitive names does not establish equivalent property evaluation, defaults,
identity, modifiers, events, or lifecycle behavior. This is an architectural
risk, not evidence that every component currently differs (plan §§2, 5).

## Source and gate evidence

- Dev compilation calls `nexa_dev_ir::lower_incremental` in
  [`project.rs`](../../crates/nexa-cli/src/project.rs#L1233). The Swift renderer
  accepts dynamic `[String: Any]` fields and dispatches nodes in
  [`NexaDevRenderer.swift`](../../runtime/ios/NexaDevRenderer.swift#L2040);
  Kotlin consumes `JSONObject` nodes and separately dispatches them in
  [`NexaDevRenderer.kt`](../../runtime/android/NexaDevRenderer.kt#L1083).
- `ComponentContract` v2 is owned by
  [`component_contract.rs`](../../crates/nexa-ir/src/ui_semantics/component_contract.rs#L102).
  Rust emits typed Dev contract tables for both hosts in
  [`ui_semantics.rs`](../../crates/nexa-ir/src/ui_semantics.rs#L1764). Kotlin
  uses contract family for dispatch, but then has component-specific render
  branches ([`NexaDevRenderer.kt`](../../runtime/android/NexaDevRenderer.kt#L1096));
  Swift still switches on node tags in its dynamic renderer. Metadata existence
  and exhaustive table-generation tests do not establish that both AOT and Dev
  adapters consume every contract field.
- The Swift Dev FastList row path now uses a typed renderer for an allowlist;
  its eligibility predicate rejects unsupported node kinds/fields, and the
  production row call path does not fall back to the dynamic renderer. The
  source gate is [`check-ios-dev-fastlist-typed-subset.sh`](../../scripts/check-ios-dev-fastlist-typed-subset.sh).
  The documented coverage is 31 of 64 built-in kinds; the other 33 fail closed
  in this row context. General Dev rendering outside FastList rows still uses
  `AnyView` ([renderer](../../runtime/ios/NexaDevRenderer.swift#L1821)). This
  is a concrete supported-subset gap, not evidence of differing behavior for
  the 31 accepted row kinds.
- Generated AOT evidence is narrow: the FastList compiler test checks emitted
  Swift for the native primitive, row height, and absence of `AnyView`, and
  Kotlin for `LazyColumn`/`items()` in
  [`component_contract_plans.rs`](../../crates/nexa-compiler/tests/component_contract_plans.rs#L341).
  It does not execute generated apps or compare generated output to Dev output.
- The shared primitive test explicitly says it is a source-presence smoke test;
  it searches for primitive-name substrings in the two AOT backends and two Dev
  renderers ([`component_primitive_parity_gate.rs`](../../crates/nexa-compiler/tests/component_primitive_parity_gate.rs#L1)).
  It does not compare argument values/defaults, event traces, layout, state,
  accessibility, lifecycle, or screenshots. No same-fixture AOT-versus-Dev
  trace or screenshot gate was found in the cited coverage.
- Phase 0 ABI 3 portable-fixture runs on both native hosts, including the
  documented Argent checks for navigation, state, async action, and list growth,
  are portable-runtime evidence only. They do not compare AOT with generated
  DevRuntime. Likewise, the SwiftUI typed-row prototype is a feasibility
  experiment, not full-component parity evidence (see
  [`phase0/ios/README.md`](../ios/README.md)).

## Evidence limits and status

| Evidence type | Current evidence | What it establishes |
|---|---|---|
| Source presence | Shared primitive-name smoke gate | Selected names occur in all four source trees |
| Contract/compiler tests | IR contract-table generation and focused AOT FastList generation assertions | Metadata/generator properties; not runtime equivalence |
| Generated output | FastList source assertions only | A small set of emitted source properties; no paired AOT/Dev execution |
| Device evidence | Portable ABI fixture on iOS and Android; Swift Dev FastList source change is not device-verified per the Phase 0 README | Portable subset behavior only; no current AOT/Dev comparison |
| Full parity | No complete Dev/AOT/OTA matrix | Open; layouts, interactions, state, accessibility, lifecycle, and async semantics are not established across modes |

## First seam to close

Choose a representative component such as Button or Text. Derive typed values,
effective defaults, event payloads, identity, and modifier stages from the shared
contract, then make both AOT generation and Dev rendering consume those values.
Add one fixture that compares generated native arguments and state/event traces
for the same input on each platform. Expand to list, accessibility, lifecycle,
and navigation cases before claiming catalog-wide parity (plan §5.2; frozen
contract in [`nexa2.0-interfaces.md`](../../docs/architecture/nexa2.0-interfaces.md)).
