# Portable route instances and typed arguments (proposal)

Status: not implemented. This is the contract required to close the route argument
gap for both portable hosts. Android and iOS currently navigate using screen IDs
only; renderer metadata may carry values, but user actions still resolve the
parameter slots at the canonical mounted instance (zero). A host-only overlay
would give the view and VM different inputs and would not restore earlier
arguments when the same screen is pushed again.

## First supported slice

Support typed arguments on ordinary card `NavigationLink` pushes, with nested
repeat visits, Back, and Live OTA. Preserve the existing label and destination
layout. Include all existing render-expressible arguments that can pass the
portable value verifier; diagnose other argument forms until their lowering and
transport have parity. Root arguments, modal/capability navigation and typed
result navigation need explicit extension to this contract before declaring
all route forms portable.

## Wire and compatibility

- Reserve the next shared ABI only when both hosts and the runtime implement it.
  Do not advertise it for the old ABI 13 rich-label change.
- Add ordered, validated route metadata for each screen: stable declaration ID,
  screen template ID, parameter slot IDs and type fingerprints, parameter
  mutability, and the complete set of route-scoped slot IDs. Producer and
  consumers must agree on declaration order. Do not infer slots or their order
  from zero initializers, state IDs, visuals, or host reflection.
- Carry this metadata in an explicitly versioned portable section/declaration
  record with defined full-load and delta behavior. Initially, changes to route
  metadata require a full candidate; a delta without a replacement section may
  not modify its meaning. Existing legacy bundles stay decodable without the
  contract. New OTA builds with parameterized routes should fail closed until
  both clients support them.
- Retain the standard NavigationLink destination and trailing typed values.
  Validate target, exact arity/type compatibility, duplicate/nonexistent slots,
  and ownership against the destination metadata. Invalid programs cannot be
  made valid by a host callback or a best-effort cast.

## VM and host contract

1. A tap resolves arguments once in the **source** route's current binding,
   row, and section context. Freeze owned values. Reserve a new nonzero,
   opaque mount ID for the **destination** entry even if its screen and
   arguments match the previous entry. Application-global slots still use
   mounted instance zero.
2. The shared runtime checks generation/revision, source token, target and
   typed arguments, and prepares initial screen-local state and parameter slots
   atomically at the new mounted instance. Ordinary navigation cannot use the
   load-time-only seed API. A mount failure leaves path and state unchanged.
3. Both hosts mount using a route entry rather than a bare screen ID: Kotlin
   ties the ID to the NavBackStackEntry; Swift uses a hashable route value with
   the same instance and destination identifiers. Commit the prepared scope
   with the native push before rendering or firing lifecycle hooks. Cancel the
   prepared entry if navigation cannot commit. Use generation and entry tokens
   so late completions cannot commit to replacement screens.
4. Render projections and all VM state access for a route use that mounted
   instance. Route hooks/actions and continuations carry the instance context;
   app-global state still resolves globally. Parameters remain read-only where
   source semantics require it. Back reveals the previous entry unchanged and
   reclaims or cancels only the removed scope and its actions when safe.
5. For Live OTA or handoff, reconcile the **whole ordered stack**, including
   unique entry IDs, typed frozen inputs and scoped state. Match stable screen
   declarations and compatible slot fingerprints, not screen IDs alone.
   Preserve multiple visits to the same declaration independently. Unsupported
   old handoffs cannot reconstruct lost arguments; leave the active generation
   in place on an incompatible Live candidate rather than silently defaulting
   arguments. NXAH v1 carries only the ordered declarations; add a versioned
   handoff whose path lists each stable declaration and nonzero mount ID. Keep
   one canonical representation of argument values in the typed full-identity
   snapshot, not an additional competing tuple on path records. AOT exporters
   map their live route identities to unique portable mount IDs. Validate the
   root, all parent links and the full parameter schemas before any mount.
   Parameterless v1 stacks may keep the existing migration path when compatible.
   Delay navigation and lifecycle effects until commit. If migration fails,
   retain/restore the prior runtime and path together.

## Acceptance checks

- One screen pushed with argument A and then B: two entry IDs; B renders and its
  VM actions read B, while the retained entry still reads A. Back restores A
  and its independent local state, not B or a default. Run on both native
  hosts and compare equivalent AOT behavior.
- Resolve a dynamic argument from a source collection row; edit the source
  after pushing and verify destination input remains the tap-time value.
- Live-update a compatible candidate while both entries exist; preserve typed
  inputs, scope IDs, order and hook behavior. Rolling back keeps the same stack.
  For changed parameter type/order or removed screen, reject migration and
  keep the old active generation; do not activate with wrong/default arguments.
- Deliver a stale source/mount token after back or version change; require a
  typed failure with no state write, navigation, or hook dispatch. Cover wrong
  arity/type, noncanonical slot lists, poisoned IDs, duplicate scopes and
  repeated close/abort. Test late/suspended actions bound to a removed entry.
- Test full load, supported deltas, and legacy host refusal to activate the new
  ABI separately. Kotlin/Swift decoder parity alone is not device or
  release-mode evidence; capture paired pushes, back, Live and rollback on
  physical Android and iOS devices before shipping.
