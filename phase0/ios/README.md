# SwiftUI typed-row prototype

`NexaPortableNodeHost.swift` and `NexaDevTypedRowPrototype.swift` are isolated
Phase 0 experiments. They use indirect recursive typed node enums and
`@ViewBuilder` hosts. A row can contain columns and rows to arbitrary runtime
depth; the recursive boundary is a concrete host view (`NexaDevTypedRowHost`),
so SwiftUI owns each nested layout without erasing it to `AnyView`. The typed
row sample includes Text, Button, Column, Row, and a conditional child, plus a
typed `ViewModifier` value. These files contain no `AnyView`.

`NexaDevTypedRowList` passes identifiable row nodes to native `List`, and
`NexaPortableFastList` does the same for portable nodes. Their `UInt64` IDs
must be allocated by the producer and kept stable across updates; neither host
derives identity from mutable content or collection position. The prototype
shows the lazy native list boundary and stable identity contract, but uses an
already materialized array and does not model production collection plans,
sections, swipe actions, bindings, or full component behavior. Its style is a
small typed modifier subset, not the complete contract modifier catalog.

The representation has a finite set of supported node cases, while recursive
nesting is unbounded. Extending the renderer means adding typed cases and
composition paths, not lifting that depth limit. The current DevRuntime still
uses the erased general renderer outside its FastList typed-row path.

Check both prototypes against the simulator SDK with:

```sh
xcrun --sdk iphonesimulator swiftc -warnings-as-errors -typecheck \
  -sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)" \
  -target arm64-apple-ios17.0-simulator \
  phase0/ios/NexaPortableNodeHost.swift \
  phase0/ios/NexaDevTypedRowPrototype.swift
```

The production FastList container is generic over row, header, and swipe-action
content. Each row passes through `NexaDevFastListRowContent`, which keeps row
identity and environment setup at a concrete seam. The source gate accounts for
all 64 built-in kinds: 31 enter recursive `@ViewBuilder` typed composition and
the other 33 fail closed with a row diagnostic. No FastList row falls back to
`NexaDevNodeList` or its `AnyView`-returning dispatcher. The general DevRenderer
still uses `AnyView` for dynamic rendering outside FastList rows.

`scripts/check-ios-dev-fastlist-typed-subset.sh` and
`scripts/check-ios-dev-list-typing.sh` now check the production FastList boundary,
catalog coverage, malformed child-array rejection, no dynamic row fallback, and
fail-closed diagnostics. The source-level gates pass. The updated generated host
has not been rebuilt or device-verified: Argent currently shows the older
installed `dev.nexa.typedlistcheck` binary rendering fail-closed Text diagnostics.
This stale binary does not verify the current Text eligibility source change.
The separate `NexaDevTypedRowPrototype.swift` remains a small feasibility
experiment; it does not cover the full DevRuntime component or modifier surface.

The typed row renderer currently covers 31 built-in kinds; the other 33 are
explicitly rejected until typed composition is implemented. Full built-in
behavior coverage and the generated-host/device check remain open. The hard
no-`AnyView` row requirement is enforced at the FastList boundary, while general
DevRuntime rendering still contains `AnyView` elsewhere.
