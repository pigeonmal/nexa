# FastList contract mapping review

## Finding

The missing Kotlin primitive string is not a single-name omission that can be
fixed safely by setting it to `LazyColumn`. `FastList` is plan-polymorphic: its
native container is selected from the resolved `ListPlan` and `ListAxis`. The
current contract stores at most one primitive name per platform, so it cannot
describe the set of concrete FastList render strategies. The Swift generator
also uses the shared `swift_primitive` only for vertical lists and hard-codes
the other strategies.

## Evidence

- [`ComponentContract`](../../crates/nexa-ir/src/ui_semantics/component_contract.rs#L94)
  has one optional Swift name and one optional Kotlin name. The FastList record
  names `NexaFastListPrimitive` for Swift and leaves Kotlin `None`
  ([contract match](../../crates/nexa-ir/src/ui_semantics/component_contract.rs#L1401)).
- The typed [`ListPlan`](../../crates/nexa-ir/src/lib.rs#L1919) separates Count,
  Items, and Sections plans. [`ListAxis`](../../crates/nexa-ir/src/lib.rs#L2289)
  independently selects Vertical, Horizontal, Grid, AutoGrid, or Masonry.
- Kotlin's [`render_virtualized_list`](../../crates/nexa-backend-kotlin/src/generator/components/lists.rs#L424)
  routes sections to a separate renderer; linear plans choose `LazyRow` or
  `LazyColumn` by axis ([linear selection](../../crates/nexa-backend-kotlin/src/generator/components/lists.rs#L602));
  grid plans choose `LazyVerticalGrid` or `LazyVerticalStaggeredGrid`
  ([grid selection](../../crates/nexa-backend-kotlin/src/generator/components/lists.rs#L1206)).
- Swift's [`render_fast_list`](../../crates/nexa-backend-swift/src/generator/components/lists.rs#L753)
  uses the contract name for vertical lists, but emits
  `NexaFastHorizontalListPrimitive` and `NexaFastGridListPrimitive` for the
  other axes ([axis match](../../crates/nexa-backend-swift/src/generator/components/lists.rs#L756)).
- The existing contract-plan test covers the vertical subset only: Swift
  `NexaFastListPrimitive`, Kotlin `LazyColumn`, and Swift `AnyView` absence
  ([test](../../crates/nexa-compiler/tests/component_contract_plans.rs#L328)).

## Contract implication

Do not add `Some("LazyColumn")` as the Kotlin contract value. It would be
misleading for horizontal, grid, masonry, and sectioned plans, and the same
problem exists for Swift's non-vertical strategies. The render contract needs
to express a strategy set (for example, typed axis/plan-to-native-host
metadata), or a shared native host entry point per platform that accepts the
resolved strategy. Either choice is a schema change and should be coordinated
as an explicit contract version update; it is outside this frozen-interface
review.

For now the omission is intentional in the current implementation but exposes
a real Phase 1 modeling gap: `ComponentContract` does not fully represent the
concrete render strategy required by the frozen interface. The Kotlin AOT path
does emit native virtualized Compose containers, and the iOS AOT vertical path
uses the contract-selected primitive. This audit does not establish semantic
or visual parity across all strategies.

## Gate

`cargo test -p nexa-ir --test component_contract_ownership` checks contract
ownership metadata but does not assert every FastList plan strategy. The
compiler plan test covers only one vertical FastList shape. No implementation
or interface was changed in this review, so no additional gate was needed.

## Phase 1 resolution

The initial finding above was resolved by `ComponentContract` v2. The contract
now has eleven unique selectors: Count and Items for Vertical, Horizontal,
Grid, AutoGrid, and Masonry, plus Sections/Vertical. It records the axis
parameter shape, native platform-list route and row wrapper, and Kotlin's
vertical pager route. Swift and Kotlin AOT list generation now resolves native
entry names through the shared table, and generated DevRuntime adapter metadata
also carries the strategies. The contract version is host mapping metadata;
portable `.nxb` semantic contract version 1 is unchanged.

The updated `component_contract_ownership` test checks selector coverage,
uniqueness, exact axis parameter types, per-platform entries, platform-list
routes, row wrappers, and the flat-vertical-only page-snap matrix. The vertical
generator-specific test remains useful for generated output; the shared IR
test is the exhaustive strategy gate.
