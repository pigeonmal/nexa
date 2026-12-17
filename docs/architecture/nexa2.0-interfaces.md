# Nexa 2.0 shared interfaces

Status: frozen for the 2.0 implementation tracks. Changes require an explicit
version bump and coordinated updates to the compiler, VM, native adapters, and
update tooling. `ComponentContract` v2 is host mapping metadata; it does not
change the portable semantic contract version carried by `.nxb` v1.

## Step 1 + Hot-Path Optimization checkpoint (2026-12-15)

The following ABI 10 additions supersede earlier runtime ceilings. NXB v1,
NXVS v2, NXEF and the NXAH v1 handoff format keep their envelopes.

- Class descriptors use tag 14 with record fields. Constant 11 uses a
  strict presence byte and, when present, one recursive constant. State schema
  tags 10 and 11 denote Optional and HeapObject. Opcodes 50–59 cover optional
  operations, stable sort, first-seen grouping, closures and objects.
- NXVS outer tag 8 accepts inner roots 8–13. Inner 11 carries optional presence
  and a nested value, 12 carries type ID, nonzero 64-bit object ID and fields,
  and 13 carries function ID and up to 256 captures. The first object definition
  wins within a snapshot. NXAH v1 cannot convey the new composite kinds.
- The [C header](../../crates/nexa-runtime-ffi/include/nexa_runtime_ffi.h)
  defines typed grants, generic completion kinds 0–3 and FIFO navigation
  events. VM scalar descriptors use 1, 2, 3, 5, 6 and 7. Tag 4 is binding-only
  F32. List and Optional prefix an inner descriptor with 8 and 10. ValueType
  and Object use 9 and 11 followed by a little-endian u32 ID.
- Hosts opt into ABI 1 navigation before load. Rust validates stable IDs,
  call shapes and paired result types. A push retains the full NXEF token,
  destination template ID and parameters. NXNE v1 has a 32-byte header,
  UTF-8 stable ID and optional payload. A sizing probe preserves the event.
  A matched return resumes with Some(value), plain back with None.
- Adapter field 200 identifies the registered native factory. Fields 201–209
  carry handler function IDs. Fields 210–255 carry arguments followed by an
  optional I64 ComponentRef token. The registered arity distinguishes the
  token from an I64 property. Missing factories render children.
- ABI 9 row handlers receive the live item and index, plus section for
  sectioned rows. Conditional colors use tag 9. The host resolves bindings
  at render or dispatch time.
- The [semantic expression pass](../../crates/nexa-compiler/src/semantic/expressions.rs)
  rejects standalone closure expressions before typed IR with
  `closures are only valid as collection transformation callbacks`.
  Collection callbacks remain supported. VM closure instructions do not
  extend standalone source syntax.

## ABI 11 language-parity checkpoint

Opcodes 60–86 close the remaining statement-level language gaps between
AOT and the portable VM (coverage: `portable_language_coverage.rs`):

- Opcodes 60–66 lower the pure String methods (`trim`/`trimmed`,
  `toLowercase`, `toUppercase`, `contains`, `startsWith`, `endsWith`,
  `split`) in the VM with headless-oracle semantics, replacing the
  previous capability rejection. Opcodes 67–70 and 85–86 are scalar
  display conversions for interpolation (Bool/Int32/Int64/UInt64/
  Float64/payload-less enum variant names).
- Opcodes 71–73 lower `Bytes.fromText`/`fromArray`/`count`; the Bytes
  type descriptor (kind tag 6) is now allocated by the compiler, and
  literal Bytes constructors are state-initializer constants.
- Opcodes 74–84 carry narrow numerics: Int8/Int16 sign-extend into I32,
  UInt8/UInt16/UInt32 zero-extend into I64, UInt64 rides I64 bit
  patterns with wrapping/unsigned ops, Float32 rounds into F64. Wrap
  opcodes run at arithmetic/negation/return producers so every narrow
  value is in range, matching the guide's wrap-at-width semantics.
  Signed checked arithmetic became wrapping to match AOT (`&+` etc.);
  only division/remainder by zero fails.
- Declared async functions are never host entries, so uncalled or
  awaited async helpers keep full register types and return values;
  entry restrictions apply only to synthesized hooks/task bodies.
  Unused parameters/receivers get entry dummy reads so inferred
  arity prefixes stay intact. Class static fields lower as global
  slots, present values wrap into optional returns and `let`
  bindings, and `map[key] ?? fallback` uses a nil-on-absent scan
  (ABI 8 opcodes) instead of trapping.

ABI 12 (opcodes 87-94) adds Regex matching/find/findAll/replace over
String-register patterns with record-typed match values, deterministic
LCG-seeded `shuffled()`/`random()` backed by a hidden seed slot,
`SpawnTaskBackground` for `TaskExecutor.Background` launches (the VM
retains the background flag for hosts; the FFI drains spawned children
into its effect queue at poll), and horizontal FastList tags (14
items / 15 count). Synchronous `Time.*` reads and `Log.*` writes lower
to typed core capabilities auto-granted by the FFI host at load (like
navigation); their stable IDs are kebab-case `nexa.core.time.*` /
`nexa.core.log.*`. Class stored-property initializers evaluate at
construction in declaration order, async class methods suspend through
the ordinary `Call` stack, screen presentation configuration rides
template marker nodes (Other tags 28 status bar / 29 navigation title)
applied by both portable navigation hosts, and computed render-position
expressions plus `derived` values materialize into hidden state slots
recomputed by synthesized functions at every mutating exit (extension
kind 9 lets the FFI delta path re-run them).

Wave 3 closes the gaps tracked by the `known_gaps` inventory in
`crates/nexa-compiler/tests/portable_language_coverage.rs`, not all AOT features:
remote (`https:`) and local-file (`file:`) `Image` sources with optional
`placeholder` child slots, `searchable` navigation titles (two-way state
write-back via synthesized setter functions) and custom principal/toolbar
slots on tag 29, per-instance `ComponentRef` wrapper nodes on custom
`.nx` components (Other tag 30), and manifest-declared `background task`
entries (Other tag 31) wired to iOS `BGTaskScheduler` and Android
`NexaPortableBackgroundTaskScheduler`.

ABI 13 extends standard card `NavigationLink` labels without changing `.nxb`
1.0 or adding a wire kind. Kind `9` keeps one child slot with one root. A
non-Text root or newly compiled styled Text requires ABI 13. The rich label
tree is limited to passive Text, Image, Row, Column and Stack nodes, with no
nested controls, selectable text or node action references. Old Text payloads
keep their legacy rendering path. Rich links reject destination arguments
until the portable host route can deliver them; shared transitions are not
part of this extension. Physical-device validation of the candidate is pending.

Both native decoder gates compile the same
[ABI 13 navigation label fixture](../../crates/nexa-compiler/tests/fixtures/portable-navigation-label-abi13.nx)
and require plain Text, styled Text, and rich Row labels to resolve to the same
declared destination. This is a decoder agreement check, not a device UI test.

## Step 2 verification (2026-12-15)

The full-feature 50-sample warm reload benchmark (5 warmup + 50 measured edits
across text, property and function edits over ABI 10 constructs: custom
components, FastList items/sections with row actions, dynamic colors/styles,
Optional state, interpolation) passes the 100 ms p95 budget on both device
hosts with zero portable fallback: iOS **88.2/92.7/81.4 ms** and Android
**85.5 ms** for text/property/function. Android initially rejected the baseline
as `InvalidProgram`: `NexaPortableProgramDecoder` did not pass a Text/Button's
dynamic style-field binding ids into its constant-argument check, so a
constant `Text` carrying a conditional color was rejected while iOS accepted
it. The decoder now passes `split.dynamicBindingIds()` on both paths, with a
JVM fixture regression test. Device Live activation also exposed that the iOS
portable host confirmed candidate health only on first appearance; the host's
mount callback is now keyed by the mounted program generation (`.task(id:)`),
so a Live session swap is confirmed and promoted instead of staying pending.

## Component contract

`nexa_ir::ui_semantics::component_contract(NodeKind)` remains the single
source of truth. No backend or portable dev host may introduce a second built-in
component contract.

Contract v2 includes the v1 node kind and render family, concrete Swift and
Kotlin primitive names, typed arguments with defaults, ordered child slots,
event bindings with typed payloads, ordered modifier stages, the metadata below,
and the FastList strategy table. `COMPONENT_CONTRACT_VERSION` versions this
in-process host mapping contract. It is independent of
`PortableManifest.semantic_contract_version`, which remains `1` while the `.nxb`
wire shape and program semantics remain unchanged.

| Field | Frozen type/meaning |
|---|---|
| `identity` | `Declaration`, `MountedNode`, `KeyedItem`, or `NavigationRoute`; identifies the state/native identity boundary |
| `layout` | `Leaf`, `Container`, `Overlay`, `Virtualized`, or `NativeHost`; native measurement strategy and child participation |
| `accessibility` | `NativeDefault`, `ExplicitSemantics`, `Decorative`, or `Container`; semantics ownership and traversal |
| `lifecycle` | `Mounted`, `Visibility`, `EventScoped`, or `NativeOwned`; when hooks and resources attach/dispose |
| `animation` | `NativeTransaction`, `Transition`, `ContinuousNative`, or `None`; animation ownership and update boundary |
| `dependencies` | `None` or `TypedArguments`; for `TypedArguments`, the compiler records concrete argument-to-binding invalidation edges from typed IR values |

These fields extend the existing `ComponentContract`; they do not create
parallel catalogs. The catalog ownership table and its drift test map each
public built-in to its typed IR owner or lowering form. A built-in is supported
only when the contract resolves to one native implementation per platform and
has AOT, Dev, and OTA parity coverage.

FastList has multiple native containers, so its v2 route is selected by the
resolved plan and axis. The table records concrete AOT and Dev entry points,
the axis parameter shape, the optional vertical platform-list route used for
row swipe/reorder behavior, the native row wrapper, and the optional Kotlin
page-snap route. Count and Items plans support Vertical, Horizontal, Grid,
AutoGrid, and Masonry; Sections force Vertical. Page snap is available only
for flat vertical lists. Grid routes carry a fixed column count, AutoGrid
carries a minimum cell width, and Masonry carries fixed columns with
variable-height rows. Both native AOT list generators resolve these names
through `fast_list_strategy` / `fast_list_axis_strategy` in the canonical
contract.

Dynamic values remain typed IR values. Contract arguments may not become
`AnyMap`, string-keyed parameter dictionaries, or reflected properties. Native
layout, scrolling, gestures, text editing, animation, accessibility, and list
virtualization stay in SwiftUI and Compose.

## `.nxb` portable program format v1

All integers are little-endian. The format is immutable and independent of
compiler and development-protocol versions.

| Header field | Width | Rule |
|---|---:|---|
| Magic | 4 bytes | ASCII `NXB\0` |
| Major / minor | 2 + 2 bytes | `1.0` for this specification |
| Header size | 4 bytes | `32` |
| Section count | 4 bytes | `1..=64` |
| Flags | 4 bytes | Must be zero in v1 |
| File size | 8 bytes | Exact total input length |
| Section table offset | 4 bytes | `32` |

Each section table entry is 24 bytes: `kind:u16`, `flags:u16`, `offset:u64`,
`length:u64`, `alignment:u32`. Entries are sorted by kind, unique, and aligned
to 8 bytes. Unknown sections are accepted only when the optional flag is set.
Offsets and lengths must fit the file, must not overlap the header/table or
another section, and must pass checked arithmetic before any allocation.

| Section kind | Required | Contents |
|---|---|---|
| 1 — Manifest | Yes | App identity, minimum runtime ABI, semantic contract version, and SHA-256 digests of the remaining sections |
| 2 — Types and constants | Yes | Typed descriptors and immutable constants |
| 3 — State schema | Yes | Stable state identities, type fingerprints, initialization plans, and binding dependencies |
| 4 — Render templates | Yes | Typed native node families, identities, slots, and binding/function indexes |
| 5 — Bytecode | Yes | Typed register functions and entry points |
| 6 — Capabilities | Yes | Bytecode-local capability ID, stable host capability ID, and ABI version; signed bundle requirements must exactly match this set |
| 7 — Resources | Optional | Bounded resource catalog and content digests |
| 8 — Source map | Optional | Development-only diagnostic locations; stripped from production OTA unless opted in |

The v1 decoder enforces a 64 MiB total program limit, at most 64 sections,
bounded table and pool counts, valid indexes, and exact section digests. The
limits are constants of the format implementation and can be raised only in a
future format version. `.nxb` integrity is SHA-256; authenticity belongs to
the signed update envelope and TUF metadata, not to an unsigned program file.

### Runtime ABI 2 render extension

The binary container remains `.nxb` 1.0 and the C ABI record layout is
unchanged. Programs using multiple screens, portable navigation links, or
count-based virtualized lists set `minimum_runtime_abi=2`; runtime ABI 1 must
reject them before activation. ABI 2 adds these render conventions:

- `RenderTemplate` records map one-to-one to screens. Each template ID is the
  screen's `TemplateId`; the compiler emits the `NavigationStack` root screen
  first, then remaining screens by stable screen ID. Screen names are not
  serialized in this subset, so the app identity is the native navigation
  title fallback. Screen parameters, screen-local state, and lifecycle hooks
  remain unsupported and must produce compiler diagnostics.
- `BuiltinNodeKind::NavigationLink` uses wire kind `9`, one `I64` argument
  containing the destination `TemplateId`, and one child slot containing the
  label node. Prior to ABI 13, the label must lower to one `Text` node;
  unsupported labels fail closed in the native decoder.
- `BuiltinNodeKind::FastList` uses existing wire kind `8`, one `I32` count
  argument (constant or direct app-state binding), and one child slot with a
  single row-template root. The count must be between zero and 100,000. Native
  adapters render the row template with platform list virtualization and
  stable index keys; item/index-scoped state, collection-backed rows, and list
  actions remain unsupported.

### Runtime ABI 4 content image extension

The container stays `.nxb` v1.0, and the C/JNI record layout and `ProgramDelta`
are unchanged. A program that renders a packaged `Image(asset: ...)` sets
`minimum_runtime_abi=4`; older hosts reject it before activation. Render kind
`6` uses three static arguments and no children, bindings, or functions:

1. A `Constant` reference to the UTF-8 resource key `resource-<ResourceId>`.
2. A direct Boolean (`false` = `Fit`, `true` = `Fill`).
3. A `Constant` reference to a UTF-8 accessibility description (empty means
   decorative).

The key maps to exactly one section-7 `ResourceDescriptor`; the signed update
must contain the corresponding `resource-<ResourceId>` bytes with exactly the
declared media type, length, and SHA-256 digest. The compiler derives the ID
from the app identity and normalized asset filename using its stable 32-bit
FNV-1a ID function and rejects collisions. AOT-generated asset catalog names
and portable resource IDs remain separate namespaces.

ABI 4 initially supports only a static packaged image with default image style,
no placeholder, no shared-element transition, no remote URL, and no local-file
source. OTA hosts install each selected artifact's verified resource set into
app-private storage and pass an immutable resolver with that mounted runtime.
SwiftUI and Compose decode through their native image pipelines; a missing or
undecodable resource renders the platform's neutral empty image surface and
never falls back to another slot's resource set. The compiler and verifier
reject image nodes whose resource descriptor or payload shape is missing.

ABI 2 does not add fields to `.nxb`, change `ProgramDelta`, or change C/JNI
signatures. The manifest's minimum runtime ABI is the compatibility gate.

### Runtime ABI 5/6 aggregate extension

The container stays `.nxb` v1.0; section 2 constants gain aggregate variants
(Record/Enum/List, wire tags 7/8/9, recursion depth ≤16) and section 5 gains
opcodes 15–22 (`MakeRecord`, `GetField`, `MakeEnum`, `MakeList`, `ListLen`,
`ListGet`, `GetEnumVariant`, `GetEnumPayload`). Programs using aggregate
opcodes or aggregate constants set `minimum_runtime_abi=5` (opcodes) or `6`
(aggregate constants / enum-payload extraction); older hosts reject them
before activation. Section 3 is unchanged: state slots reference section-2
constants via the existing `initializer_constant` index, so scalar programs
encode byte-identically, and aggregate initializers (record/enum/list,
including empty lists) materialize at VM startup. Payload enums carry one
typed payload per variant; `when`/`Selection` binding patterns extract via
`GetEnumVariant` + `GetEnumPayload`, payload-expression patterns keep exact
payload-equality semantics. The Rust FFI load gate and both native host ceilings now accept
`minimum_runtime_abi` up to 6 (raised with the Phase 4 native NXVS v2
decoders; >6 still fails closed). Native NXVS decoders accept major 1 and 2
and the composite extension tag. Templates consume composites through ABI 6
extraction bindings (section-4 node-value tag 7: base binding + mode
`0=Canonical`/`1=RowIndex` + fallback constant + path of ≤64 steps
Field/Index/ListLength/EnumPayload), lowered by the compiler for state-rooted
record-field, list-index/count, and single-binding-case enum-payload render
expressions and resolved on both hosts against the identity-keyed stores
(row-indexed entries resolve `collection_item_key=I64(row)` with canonical
fallback). Direct composite bindings and deeper extraction shapes still
fail closed at mount with the previous tree retained.

## `ProgramDelta`

`nexa_program::ProgramDelta` is the typed internal update contract:

```text
ProgramDelta {
  base_revision: u64,
  next_revision: u64,
  functions: ReplaceOrRemove<FunctionId, FunctionBody>,
  templates: ReplaceOrRemove<TemplateId, RenderTemplate>,
  declarations: ReplaceOrRemove<DeclarationId, Declaration>,
  state_schema: StateSchemaDelta,
  resources: ReplaceOrRemove<ResourceId, ResourceDescriptor>,
  required_capabilities: BTreeSet<CapabilityId>,
}
```

Revisions are monotonically increasing patch sequence tokens. They are not
source hashes, plugin-tree hashes, or state identities. `next_revision` must
be exactly `base_revision + 1`; the receiver applies a delta only against the
matching base. The receiver verifies all replacements, computes state
reconciliation, prepares native changes, and commits atomically. Any failure
leaves the active program and its state untouched. Full snapshots recover a
missed or incompatible base.

State identity is distinct from revision and render-node identity. A portable
state key is `(app, declaration owner, mounted instance, optional collection
item key, state declaration)`. `nexa-program` represents this with bounded,
typed `StateIdentity` and `PortableStateSnapshot` values. Reconciliation
transfers values only when the complete key and type fingerprint match; new or
incompatible slots use declared initializers. Preparation validates the full
candidate before one atomic store commit. Native object handles, open
transactions, and opaque async continuations cannot cross the AOT/VM boundary.

### AOT state handoff NXAH v1

`nexa_program::AotStateHandoff` is the canonical, bounded envelope for a native
AOT host to pass declared state to one already verified OTA candidate. It is
distinct from `NXVS`, which snapshots portable VM state. The format is
`magic[4]="NXAH"`, `version:u16=1`, `flags:u16=0`, `body_length:u32`, body,
and `sha256[32]`. The digest is SHA-256 over the domain
`NEXA-AOT-STATE-HANDOFF-V1\0` followed by the header and body; it detects
truncation and accidental mutation, but does not authenticate the sender.
Integers are little-endian and all lengths are checked before allocation.

The body order is `app_identity:utf8`, `host_id:utf8`,
`source_release_sequence:u64`, `source_generation:u64`,
`source_schema_digest[32]`, `candidate_artifact_digest[32]`,
`snapshot_revision:u64`, a `u32` navigation route count and that many
`DeclarationId:u32` values, then a `u32` state slot count and sorted state
entries. Each entry contains the full `StateIdentity`, `TypeFingerprint[32]`,
and a recursively tagged `PortableStateValue`. Collection item keys use tags
0=none, 1=i64, 2=u64, 3=UTF-8 string. The codec caps the entire envelope at 32
MiB, routes at 4,096, slots at 65,536, state values at depth 64, and the
snapshot's aggregate variable data at its existing 16 MiB limit.

Before reconciliation, the receiving host must compare the complete handoff
context with host-owned values: app identity, host ID, source release and
generation, exact state revision, source schema digest, and the verified
candidate artifact digest. Then it validates the candidate state schema and
calls `prepare_reconciliation`, which transfers only entries with the same
full identity and type fingerprint. NXAH is an in-memory handoff; do not write
it to disk or accept it from a network. Native Swift/Kotlin encoders
(`NexaAotStateHandoffEncoder.encode`, `NexaAotStateHandoff.encode`) produce
byte-identical envelopes to the Rust codec (golden-vector proven), and the
FFI import `nexa_update_store_import_aot_handoff_v1` (plus
`nexa_update_store_copy_aot_handoff_snapshot_v1`) stages a single-use
prepared reconciliation against the verified candidate's schema — derived
in the FFI from the candidate `.nxb` — with atomic rollback on any
decode/context/schema failure; caller-asserted source
release/generation/revision/schema-digest and the candidate digest
(SHA-256 of the verified candidate program bytes) bind the context.
Live activation then runs the existing prepare/commit ledger flow, and the
candidate VM is seeded directly from the staged NXVS snapshot before its
first render via `nexa_runtime_seed_state_snapshot_v1` (bounded, atomic:
generation/revision expectations checked, entries reconciled by full
identity + fingerprint with resets to declared initializers, double-seed
rejected; hosts open candidates through this seeded path — there is no
mount-with-initializers-then-overwrite). Validated NXAH navigation routes
(declaration ids mapped through the caller-supplied candidate declaration
registry) are applied in-session on both hosts; any removed or structurally
changed route defers instead. Deferral is deterministic and host-arbitrated
(`Defer -> NextLaunch`): focused/typing text input defers as
`UnsafeTransactionBoundary`, marked critical flows and in-flight async work
as `NonInterruptibleOperation`, structural navigation/state-schema/storage
incompatibility as `IncompatibleContinuation`/`IncompatibleState`/
`PersistentMigrationNotRollbackSafe`, with native-transition precedence.
Prepared tokens are process-local by design (a restart loses the staged
snapshot; the candidate remains staged and the host re-exports/re-imports).
The pony-effect proof (Rust InstallStore/VM, iOS macOS-host harness,
Android JVM) mounts a baseline, Live-activates a candidate adding a new
screen/component tree/function/navigation route plus strings/theme/image
resources in the same host binary, and preserves counter state by full
`StateIdentity`+fingerprint (fingerprint-changed slots reset to declared
initializers). The NXAH handoff latency gate measures **0.81 ms** median
(FFI import, 213 slots) and 0.45 ms on the direct Rust path against the
16 ms budget. Staged rollout and storage migration are signed manifest
extensions (backward-compatible: default manifests keep byte-identical
legacy encoding): `rollout_percent` admits a deterministic cohort
`SHA-256(host_id‖app_id‖channel‖release_sequence) mod 100 < percent`
(out-of-cohort candidates stay staged and GC-reachable; raises are
monotonic per cohort), and `storage_schema_version`/`storage_migration`
enforce fail-closed transition policies (carry / declared migratable-from
active / reset-required pending flag; undeclared jumps and downgrades
reject, and any storage change defers Live activation).

### Development transport envelopes

Generated development hosts default to the portable format: the dev root
(`NexaPortableDevRuntimeRoot` on iOS, `NexaPortableDevRuntimeRoot` on Android)
advertises `program_delta_v1` in `Hello.update_formats`, mounts NXPF baselines
into a `NexaPortableRuntimeSession`, and applies NXPD deltas transactionally.
A host may advertise `program_delta_v1` only after it can load `.nxb` and apply
updates through the portable runtime. The server returns that selection in
`Welcome.update_format`; one client connection must not mix update formats or
revisions. When the server does not select `program_delta_v1`, asks for a
rebuild, or the NXPF baseline is rejected with no portable program mounted, the
root keeps the last portable baseline/session and shows a visible diagnostic on
first mount. There is no Dev IR fallback: the `nexa-dev-ir` crate, its protocol
frames, and both native `NexaDev*` runtimes were physically deleted (Phase 8D).
Protocol version is 18 with no `dev_ir_format_version` field (serde tolerates
the old field from pre-18 clients, which are then rejected for protocol
version). A construct outside the portable subset now fails the dev compile
with an explicit `UnsupportedPortableConstruct: {path}: unsupported
{construct}: {reason}` diagnostic and keeps the last portable baseline/session
intact — there is no interpreter fallback. Remaining portable-rejected
constructs are the named blockers in the Phase 0 ledger (sections host
dispatch for row actions, plugin manifest-ABI/adapters/codecs/`ComponentRef`,
screen returns, throwing plugin/async arms, `sortedBy`/`groupedBy`, optional
indexing, standalone closures, classes, non-literal dynamic colors). `RequestFullModule` remains the resync request and
returns the selected format's baseline. Development and OTA hosts share the
same deployment floor and observation pipeline on both platforms: iOS dev keeps the
configured iOS 16 target and the Combine (`ObservableObject`) portable session
used by OTA, with per-`StateIdentity` publication and no `AnyView` erasure.
iOS dev builds link the prebuilt Rust `NexaRuntime.xcframework` without the OTA
store, signing, or baseline staging; Android dev builds package the JNI/CMake
FFI without `NEXA_ENABLE_OTA_STORE`. Pure AOT release generation excludes all
VM, Dev, and OTA artifacts (verified by the release-artifact and template
gates).

The portable baseline binary frame is `NXPF` v1: `magic[4]="NXPF"`,
`revision:u64`, `payload_length:u32`, followed by exactly that many canonical
`.nxb` bytes. All integers are little-endian. The total frame is limited to 32
MiB and checked before allocation. The payload's `.nxb` decoder independently
applies the format's 64 MiB container limit. Incremental updates use the `NXPD` `ProgramDelta` frame (codec v2 adds an
optional full type/constant-pool replacement section — ordinary literal
edits change the pool, and v1 frames without it remain byte-identical and
decodable; source maps are not carried by deltas). The portable program ABI
is additive: `minimum_runtime_abi` gates features (ABI 7 adds
`ConcatString`/comparison/arithmetic opcodes and the `Constant::Style(StyleSpec)`
section-2 tag carried as a trailing template argument; hosts reject programs
above their supported ABI fail-closed). This envelope does not change `ProgramDelta`
or `.nxb` v1. Declaration ownership metadata remains server-side because it is
development update metadata, not part of the production program container.

The server installs a portable baseline with its declaration registry,
validates registry references against the program, and retains both for
candidate validation. It sends `NXPF` on typed initial connection and resync,
and advances the retained baseline only after a delta applies and encodes
successfully. A newer portable publication replaces that target's baseline,
so a typed client cannot attach to stale bytecode. The CLI watcher compiles
and publishes typed baselines/deltas for clients that negotiate this format.
Generated iOS and Android dev hosts stage the portable dev root
(`NexaPortableDevRuntimeRoot`, `NexaPortableDevReceiver`/`DevConnection`); the
generated dev entry selects it directly (above). Applying one NXPD
frame is transactional: a candidate runtime is forked, its NXVS v2 snapshot is
decoded and the native tree prepared off-screen, and the active handle, tree and
state swap in one UI transaction. Any failure discards the candidate and keeps
the previous generation, mounted tree and state; the retained last-known-good
can be explicitly rolled back to. Native binding stores publish per
`StateIdentity` boxes, so a snapshot replacing one value updates only the boxes
whose identity or value changed, and unchanged subtrees keep scroll/focus state.

## C ABI and JNI v1

The C ABI is the only Rust/native runtime boundary. Swift calls it directly;
Android JNI validates and marshals into the same C ABI. ABI records use fixed
width integer and floating-point fields, explicit value tags, and opaque runtime
handles. No Rust allocation or borrowed pointer outlives a call. Strings and
byte slices are copied before a batch commits.

`nexa_runtime_load_program_v1` remains the revision-zero compatibility entry
point. `nexa_runtime_load_program_at_revision_v1` is an additive ABI v1
entry point with the same verified-load transaction and an explicit
`program_revision` argument. Typed development hosts pass the revision carried
by NXPF here, so the first NXPD after a nonzero reconnect/resync baseline is
checked against the correct sequence token. Failed verification does not
commit the program, generation, state, or revision.

One `nexa_runtime_apply_binding_updates_v1` call carries a typed array of
`(node_id, binding_id, tagged value)` updates and one program generation. The
runtime validates the complete batch, verifies generation and type tags,
copies borrowed data, then commits the batch atomically. It returns a small
status enum; Rust panics and C++/Java exceptions are contained and translated.
The FFI never exposes Rust `Result`, `String`, trait objects, reflection, or
untyped maps.

The maximum accepted batch is 4,096 updates and 1 MiB of variable-length data.
Swift mutations run on `MainActor`; Compose mutations run on the UI dispatcher.
JNI checks direct-buffer address, alignment, capacity, and overflow, clears and
translates pending Java exceptions, and never retains `JNIEnv*` across threads.
Callbacks use generation-scoped handles and are cancelled when their owning
program generation is disposed.

The v1 runtime also exposes an additive checked program boundary:
`nexa_runtime_load_program_v1` copies, decodes, structurally validates, and VM
verifies a bounded `.nxb` before atomically replacing the active generation.
Invalid or stale programs leave the active program unchanged. Fixed-width
metadata and app-identity copy calls expose no Rust-owned memory. The initial
`nexa_runtime_apply_program_delta_v1` accepts one bounded NXPD frame against
the active generation and separate patch revision, verifies the complete
candidate, transfers state only for stable IDs with unchanged VM types, then
commits atomically. Success increments runtime generation independently of the
ProgramDelta sequence token, invalidating stale native batches. The revision is
queried separately. `nexa_runtime_invoke_v1` accepts zero-argument functions,
runs them on cloned VM state, and commits only after any returned bytes fit the
caller's buffer. This first FFI host rejects programs or deltas that declare
capabilities unless each descriptor matches a pre-registered, generation-scoped
host grant. Portable baseline loading has two entry points: the existing
`nexa_runtime_load_program_v1` starts at patch revision 0, while the additive
`nexa_runtime_load_program_at_revision_v1` accepts the server's `NXPF` revision
and seeds the VM's sequence token to that exact value. Both perform identical
decode, verification, capability checks, and atomic activation. This is
required for typed reconnect and resync, where a full baseline can carry a
nonzero revision. ABI 3 task calls expose bounded start, poll, resume, and cancel
operations; native work is dispatched by polling and is never called back from
Rust.

The runtime implementation is in `crates/nexa-runtime-ffi`; the
[C header](../../crates/nexa-runtime-ffi/include/nexa_runtime_ffi.h) is the
shared contract. The Swift adapter and Android direct-buffer/JNI adapter
validate typed batches and contain native boundary failures. The Rust boundary
loads and verifies `.nxb` before activation, executes synchronous entries, and
exposes task start, effect poll, resume, cancel, and pre-load grant
registration. Generated hosts mount the full portable template/state delivery
on both platforms; current device coverage is recorded in
[`../status.md`](../status.md).

### Additive C ABI v1 native snapshot and candidate fork

The v1 ABI extension adds a consistent native-readable snapshot and an
off-to-the-side delta candidate. Existing symbols and record layouts do not
change. Native hosts use these calls for portable rendering and must keep the
active handle until the candidate has been decoded and its native tree has
been prepared successfully.

This extension is frozen as part of the 2.0 interface before its implementation
tracks. It closes the Rust-to-native snapshot and candidate ownership boundary;
it does not claim that `.nxb` templates are already decoded or mounted by the
generated hosts.

`NexaRuntimeSnapshotInfo` is a fixed-width record containing
`generation:u64`, `state_revision:u64`, `program_length:u32`, and
`state_length:u32`. `nexa_runtime_program_snapshot_info_v1` fills it while
holding the runtime lock. `nexa_runtime_copy_program_snapshot_v1` accepts the
expected generation and state revision, output buffers and capacities, and
required-length outputs. In one lock scope it encodes the active canonical
`.nxb` program and its current VM values. If either capacity is short, it
reports both required lengths and copies neither buffer. If generation or
state revision changed since the size query, it returns a stale status and
copies neither buffer. No Rust-owned pointer crosses the call.

The exact C entry points are:

```c
typedef struct NexaRuntimeSnapshotInfo {
    uint64_t generation;
    uint64_t state_revision;
    uint32_t program_length;
    uint32_t state_length;
} NexaRuntimeSnapshotInfo;

NexaFfiStatus nexa_runtime_program_snapshot_info_v1(
    NexaRuntime *runtime, NexaRuntimeSnapshotInfo *out_info);
NexaFfiStatus nexa_runtime_copy_program_snapshot_v1(
    NexaRuntime *runtime,
    uint64_t expected_generation,
    uint64_t expected_state_revision,
    uint8_t *program_output,
    uint32_t program_capacity,
    uint32_t *required_program_length,
    uint8_t *state_output,
    uint32_t state_capacity,
    uint32_t *required_state_length);
NexaFfiStatus nexa_runtime_fork_program_delta_v1(
    NexaRuntime *active,
    const uint8_t *delta,
    uint32_t delta_length,
    uint64_t expected_generation,
    NexaRuntime **out_candidate);
```

The additive status `NEXA_FFI_STALE_STATE=14` distinguishes a state-revision
mismatch from `NEXA_FFI_STALE_GENERATION=4`. Caller-owned output buffers must
not overlap one another or the required-length outputs. A fork initializes
`*out_candidate` to null before validation and transfers exactly one owned
handle to the caller only on success.

The state buffer is `NXVS` v1, a little-endian 40-byte header followed by
`entry_count` records. The header is `magic[4]="NXVS"`, `major:u16=1`,
`minor:u16=0`, `header_bytes:u32=40`, `flags:u32=0`, `generation:u64`,
`state_revision:u64`, `entry_count:u32`, and `total_bytes:u32`. Each record is
`state_id:u32`, `declaration_owner:u32`, `type_fingerprint[32]`,
`value_tag:u8`, `reserved[3]=0`, `payload_length:u32`, then payload bytes.
Records are sorted by state ID. Tags reuse `NexaValueTag` (NULL, BOOL, I32,
I64, F64, UTF8, BYTES); scalar payloads use their fixed-width little-endian
representation, UTF8 is validated, and NULL has no payload. Counts, lengths,
and total state bytes are bounded by the existing snapshot limits. Unknown
tags, nonzero reserved fields, invalid UTF8, duplicate IDs, trailing bytes,
and invalid lengths are rejected by native decoders.

NXVS v2 (current encoder output; header unchanged, `major:u16=2`) encodes the
complete frozen `StateIdentity` per record: `state_id:u32`,
`declaration_owner:u32`, `mounted_instance:u64`, collection item key
(`tag:u8` 0=none, 1=i64, 2=u64, 3=`u32` length + UTF-8 string, mirroring
NXAH), app identity (`u32` length + UTF-8), then the v1 suffix
`type_fingerprint[32]`, `value_tag:u8`, `reserved[3]=0`, `payload_length:u32`,
payload. Records are sorted by complete `StateIdentity`; duplicates and
out-of-order records are rejected. Decoders must accept major 1 and 2: v1
records decode to the canonical identity (`mounted_instance=0`, no item key,
app from host context). Limits reuse the portable snapshot caps (65,536
slots, 16 MiB total, 1 MiB per value, app ≤255 bytes, item-key string
≤1024 bytes). Composite (record/enum/list) values use outer value tag
`COMPOSITE=8` (extension tag, v2 records only; v1 records carrying it are
rejected) whose payload is a bounded recursive TLV inside the existing
`payload_length` frame. Each node is `tag:u8` + body: `1` BOOL (`u8`),
`2` I32, `3` I64, `5` F64 (little-endian bits; note PortableStateValue F64
tagging differs), `6` UTF8 and `7` BYTES (`u32` length + bytes), `8` RECORD
(`type_id:u32`, `field_count:u32`, then field nodes in declaration order),
`9` ENUM (`type_id:u32`, `variant:u32`, `has_payload:u8`, then payload node),
`10` LIST (`count:u32`, then element nodes). The root node must be
Record/Enum/List and consume the payload exactly. Depth is capped at 64
(mirroring `nexa-program` limits) and collections at 65,536 entries, with
all counts/lengths checked against remaining bytes before allocation;
`type_id`/`variant` are carried verbatim (descriptor validation is the
VM/program layer's job after restore). Portable conversion is type-aware:
the receiving program's descriptors re-derive `type_id`s, so
`reconcile_state` and delta fork are total for composites. Null/Optional
values remain fail-closed (`UnsupportedPortableValue`).

The AOT handoff uses the platform-neutral `PortableStateSnapshot` contract in
`nexa-program`, not the narrower `NXVS` VM snapshot. Generated AOT exporters
must emit only declared application state, keyed by the complete
`StateIdentity`, with the exact portable type fingerprint and a bounded typed
value. The native host binds a snapshot to its app identity, host generation,
and the candidate state's schema before preparing transfer. No value is written
to disk or sent over the network as part of a live handoff. Keychain material,
native object handles, transient control state, open state transactions, and
opaque async continuations are excluded. Scroll position, text composition,
selection, and other native control state stay with the native view tree and
transfer only when the same native identity remains mounted.

Preparation validates the complete snapshot and reconciles slots by full state
identity and type fingerprint. New or incompatible slots use the candidate's
declared initializer; missing initializers make that slot unavailable and
must reject activation when the candidate requires the slot. The transfer
envelope must also bind the app ID, source host generation, source schema
digest, and candidate bundle digest; the host checks them before reconciliation
and rejects cross-app, stale, or replayed snapshots. A matching fingerprint
does not replace value validation: the candidate schema must validate each
value against its canonical type descriptor, recursively and under the same
size/depth limits used by the program decoder. State identities are allocated
from stable compiler identities and mounted-node ancestry; keyed list identities
include a type-tagged item key, and collisions fail closed.

The host keeps the AOT tree and state
active until the portable candidate, state projection, navigation root, and
native tree are all prepared. It commits the engine, state, and mounted tree
at one UI transaction boundary. Any validation or preparation failure drops
the candidate and leaves the AOT app untouched. This is the required Phase 7
handoff contract; the native AOT exporters and host transaction are not yet
implemented.

The host also retains the old engine, program, state snapshot, and native tree
until the candidate passes its health check. A failed health check restores
that retained position before the next launch; this cannot undo external side
effects or persistent-data writes. Live activation therefore defers while a
noninterruptible native operation or an unsafe persistent-data migration is
active. Persistent migrations must remain readable by every retained recovery
position until it is promoted out of the rollback window. The shared OTA
`InstallStore` now retains verified artifacts and a crash-safe recovery ledger,
but it is not connected to native Live-tree retention. Navigation-path
identity transfer remains unimplemented.

`nexa_runtime_fork_program_delta_v1(active, delta, length,
expected_generation, out_candidate)` decodes, applies, and verifies a delta
against the active handle without mutating it. It returns a separately owned
opaque runtime handle with the next generation, next patch revision, and
state reconciled by complete `StateIdentity` + type fingerprint. The output
is initialized to null before work. Any failure leaves the active handle
unchanged and returns no candidate. The native host copies the candidate
snapshot, decodes its complete template set, prepares the native view tree,
then swaps its active handle and mounted tree in one UI-dispatcher operation;
on failure it destroys the candidate and retains both old objects. After a
successful swap it destroys the old runtime handle. The existing in-place
`nexa_runtime_apply_program_delta_v1` remains available for non-rendering
hosts and Rust tests, but does not provide cross-native atomicity.

Successful VM invocation advances `state_revision`; loading or forking a new
program starts the candidate's state revision at zero. Generation identifies
program changes; state revision identifies VM value changes. A snapshot copy
must match both tokens. These additive calls do not change `.nxb` v1 or NXPD
v1 encoding.

## Update and activation boundary

An OTA update replaces portable app behavior and signed resources within an
already-installed native host contract; it does not install new native plugin
code, permissions, OS registrations, or runtime ABIs. Those changes require a
native release. The [OTA boundary inventory](../../crates/nexa-compiler/tests/ota_boundary_inventory.rs)
separates valid app-language gaps from source errors, wire-only cases and
host-owned behavior. Compile/encode success is not a two-platform parity result.

Keep rollout policy in the shared store, not in separate platform roots:
[bundle, cohort, and storage policy](../../crates/nexa-updates/src/lib.rs)
defines the eligibility rules; [InstallStore](../../crates/nexa-updates/src/install_store.rs)
owns staging, runtime selection, persistence and health confirmation; the
[recovery ledger](../../crates/nexa-updates/src/recovery.rs) owns fallback
transitions. The platform roots apply the store's decisions and report health.
The [CLI builder](../../crates/nexa-cli/src/ota.rs) checks source and imported
portable programs before signing; this packaging check does not change the
wire format or grant additional host capabilities.

OTA bundles carry a signed manifest over the `.nxb` bytes, resource digests,
host compatibility, release sequence, and capability requirements. Sign with
Ed25519, hash content with SHA-256, and verify TUF root/targets/snapshot/timestamp
metadata before staging. Capability requirements must be a subset of the
precompiled host allowlist. The VM has no ambient filesystem, networking, native
symbol lookup, JIT, or arbitrary pointer access.

For `.nxb` v1 resources, `ResourceId(n)` maps to the normalized signed bundle
resource ID `resource-n`. `nexa ota build --source` automatically packages the
referenced static PNG, JPEG, and WebP assets from `assets/images`. With a
precompiled `.nxb`, repeated `--resource n=<file>` inputs supply the bytes; the
set must match the program resource descriptors exactly, and byte length plus
SHA-256 must match before signing. Filesystem paths are build inputs only and
never enter the signed manifest. Native hosts resolve the descriptor ID with
the same mapping after bundle verification.

`NextLaunch` is the default activation policy. `Live` activation prepares an
isolated candidate and transfers only compatible typed values at a quiescent
transaction boundary; otherwise it is deferred. Recovery retains exactly three
positions: embedded `baseline`, `last-known-good`, and `candidate`. Candidate
promotion follows a successful health check, and startup never requires a
network request.

`nexa_updates::InstallStore` is the shared durable staging boundary. It stores
an embedded baseline `.nxb` and content-addressed signed bundle artifacts under
the caller's app-private directory, then atomically replaces a versioned
`install-state.json` ledger. The store verifies a signed bundle before adding
its digest to the candidate slot, and re-reads and re-verifies a selected
candidate or last-known-good bundle before returning program and resource
bytes through `StartupProgram`, the host handoff to the checked runtime loader.
A persisted, attempt-scoped health token is written before a candidate is
returned for startup or Live activation; confirmation must present that exact
token. A reopened store treats an unresolved marker as a failed launch and
descends candidate → last-known-good → baseline. `open` is pinned to the
embedded baseline bytes and release sequence, and validates its capability
set against the host allowlist. It acquires an OS file lock so a second store
instance cannot overwrite newer ledger state. Candidate releases are rechecked
against the current host release floor; only a last-known-good fallback may
use a lower floor. Effective activation is `Live` only when both the signed
bundle requests `Live` and the host store permits it; otherwise it is
`NextLaunch`. TUF target verification remains the download boundary and must
complete before `stage_bundle`; local bundle signature and host-policy checks
are repeated by the store. Generated iOS and Android OTA roots open the store
with their embedded baseline, select and mount the checked startup program,
confirm health after native mount, then best-effort stage a configured signed
TUF target for `NextLaunch`. Local TUF candidates and post-signing target
tampering are exercised through both generated roots; the Android root also
checks candidate selection through its generated `MainActivity`/JNI/FFI path.
Remote TUF delivery is verified end-to-end over a loopback HTTPS server
(signed root/targets/snapshot/timestamp, target download, Ed25519 + SHA-256
verification, `InstallStore` staging through
`nexa_update_store_stage_tuf_target_v1`) at the `nexa-updates` and FFI layers;
the production transport keeps platform TLS roots (the trusting transport is
test-only). Root rotation requires cross-signed roots, revoked-key and
partial signatures are rejected, expired snapshot/timestamp metadata is
rejected under Safe enforcement, and a retained datastore rejects
timestamp/snapshot downgrades. `nexa ota publish`/`rollback` remain
explicitly local-only operations; remote-shaped repositories are exercised
through the library/FFI download path. Cross-process restart recovery is
proven deterministically: an unresolved candidate (selected without
`confirm_healthy`) falls back candidate → last-known-good → baseline across
store reopenings (Rust, iOS host harness, Android JVM layers) with
artifact-scoped resource cleanup. Runtime ABI 4 installs the selected
artifact's verified NXRS resources into an app-private namespace and gives
the portable image renderer an artifact-scoped resolver for static PNG,
JPEG, and WebP images (exact media-type sets enforced natively at section-7
decode; packaging rejects bytes whose magic signature mismatches the
declared format). Content-only resources ride the same NXRS v1 framing as
bounded JSON catalogs — `application/x-nexa-strings+json` and
`application/x-nexa-theme+json`, each ≤1 MiB / ≤8192 entries with strict
duplicate-key-rejecting parsers (mirrored Rust/Swift/Kotlin) validated
off-main at install/startup and exposed per selected artifact; a malformed
candidate catalog rejects before activation and leaves the last-known-good
set untouched.
Programs outside the portable subset fail closed with an explicit
`UnsupportedPortableConstruct` diagnostic (construct path and reason) and
keep the last portable baseline/session; there is no interpreter fallback.
The named blockers were closed through ABI 10 (FastList sections, plugin
adapters/manifest ABI/generic codecs/`ComponentRef`, row actions, screen
returns, throwing bodies, transforms/closures, optional indexing, classes and
dynamic colors), with remaining edges reported as diagnostics rather than
silently downgraded. Static localized text resolves through the active artifact's
strings catalog at render/eval time (`catalog[key] ?? compiledConstant` in
`nexa-vm` and both native hosts; content-only deltas leave bytecode sections
byte-identical), and theme tokens resolve through the same artifact-scoped
resolver (exposed API on both platforms, applied at the image-placeholder
color seam — portable templates carry no authored style arguments, so full
template color roles await a future style argument). Interpolated/dynamic
text localization and multi-catalog locale preference matching remain future
work, as do remote publishing/rollout operations. The Android connected fixture additionally tests a
test-only signed candidate, fallback, and safe Live preparation/commit/health;
the iOS host harness in `scripts/check-ios-updates.sh` exercises the matching
actor and runtime bootstrap flow.

### Native InstallStore ABI v1

The OTA-enabled runtime exposes additive `nexa_update_store_*_v1` calls behind
the Rust runtime's `ota-store` feature. A pure AOT archive does not enable that
feature. Existing `NexaRuntime` handles and C ABI records remain unchanged.
The Swift actor in `runtime/ios/updates/` and Android JNI/Kotlin wrapper in
`runtime/android/portable/` own the handle and validate bounded buffers before
calling the same records/functions. `scripts/check-ios-updates.sh` and the
Android portable gate typecheck/build these wrappers. Generated OTA hosts
construct the store and select startup programs; AOT/Dev hosts still do not.
Resource output is decoded and digest-checked at the ABI boundary. Generated
OTA roots now install each selected artifact's NXRS set and scope image lookup
to that artifact, so candidate fallback does not reuse another slot's resource
set. The ABI 4 native consumer renders static packaged PNG, JPEG, and WebP
images, and content catalogs are validated, exposed per artifact at
install/startup, and consumed at template level for static localized text
and theme-token lookup (above). `InstallStore` physically garbage-collects
unreachable artifacts: the reachable set is exactly the ledger-referenced
digests (baseline, last-known-good, candidate/live-prepared), and pruning
runs only after ledger-persisted transitions (confirm-healthy promotion,
fallback on open/select, rollback, report-active-failure, initialize) —
never on healthy open/select paths, idempotently and fail-closed when the
ledger does not validate. The deterministic cold-start gate (InstallStore
select → Ed25519/SHA-256 verify of program and resources → ABI 6 verify →
VM boot → first NXVS v2, with strings/theme catalogs resolved in the timed
path) measures an **8.2 ms** release median in the lead re-run (9.2–10.4 ms
across runs) with a descriptor-backed ~272 KiB-image candidate, inside the
15 ms budget.

`NexaUpdateStoreConfigV1` is a `struct_size`/`version=1` record containing the
UTF-8 app-private directory, embedded baseline `.nxb`, nonzero baseline release
sequence, activation policy (`0` means the default `NextLaunch`, `1` means
`Live`), platform (`1` iOS, `2` Android), app ID, channel, host ID, VM ABI,
render contract, bytecode major/minor, minimum release sequence, a borrowed
array of trusted Ed25519 keys, and a borrowed array of allowed stable
capability IDs/ABI versions. Key records contain a key ID, 32-byte public key,
valid-from sequence, optional revoked-at sequence, and zero reserved bytes.
All slices and arrays are validated and copied before the call returns.

The v1 record layout follows `nexa_runtime_ffi.h`: `struct_size:u32`,
`version:u32`, private-directory and baseline `NexaByteSlice`s,
`baseline_release_sequence:u64`, `activation_policy:u8`, `platform:u8`, six
zero reserved bytes, app/channel/host `NexaByteSlice`s, `vm_abi:u32`,
`render_contract:u16`, bytecode major/minor `u16`, zero `reserved_compat:u16`,
`minimum_release_sequence:u64`, trusted-key pointer/count, then capability
pointer/count. The v1 size must match exactly. Key records are
`key_id:NexaByteSlice`, `public_key[32]`, valid-from and revoked-at `u64`,
`has_revoked_at:u8`, and seven zero reserved bytes. Capability records contain
`stable_id:NexaByteSlice`, `abi_version:u32`, and zero `reserved:u32`. A zero
trusted-key or capability count permits a null array pointer. The baseline is
bounded by the `.nxb` program limit; other config strings are bounded at 1 MiB.

The exported operations are:

- `nexa_update_store_open_v1(config, out_store)` creates or reopens the
  app-private store. Existing ledger state is pinned to the embedded baseline,
  host policy, trusted keys, and capability allowlist.
- `nexa_update_store_stage_bundle_v1(store, bytes, length, out_sequence)` fully
  verifies the signed bundle and host compatibility before staging it as the
  candidate.
- `nexa_update_store_stage_tuf_target_v1(store, trusted_root, metadata_url,
  targets_url, target_name, out_sequence)` fetches one bounded target using the
  maintained TUF verifier, verifies repository metadata and the complete target
  digest before exposing bytes to `InstallStore`, then stages the signed bundle
  through the same signature and host-policy checks as `stage_bundle_v1`.
- `nexa_update_store_select_startup_v1(store, out_selection)` persists the
  candidate/LKG/baseline selection before returning. `NexaUpdateSelectionV1`
  contains a selection token, slot, release sequence, program/resource sizes,
  artifact and manifest digests, and an attempt-scoped health token when the
  candidate needs confirmation.
- `nexa_update_store_copy_selected_v1(store, selection_token, ...)` and
  `nexa_update_store_copy_candidate_v1(store, ...)` use size-query/copy
  semantics. A short capacity reports both required sizes and copies neither
  program nor resources. The selected-copy token prevents use after another
  selection.
- `nexa_update_store_confirm_healthy_v1(store, health_token)` promotes only
  the exact pending attempt. `nexa_update_store_report_active_failure_v1` and
  `nexa_update_store_rollback_v1` update the same three-position ledger.
- `nexa_update_store_prepare_live_v1(store, defer_reason, out_ticket)` returns
  a single-use ticket only when signed and host policy permit Live and the host
  reports a safe transaction boundary. `nexa_update_store_commit_live_v1`
  records the native swap as pending health and returns its health token.

The corresponding C header declares every call under
`NEXA_ENABLE_OTA_STORE`. Bundle lengths use `u32`; copy capacities and required
lengths use `u64`. A copy call always writes both required lengths. If either
capacity is short, it copies neither output. The two output buffers and both
required-length words must be distinct and non-overlapping. Startup slot tags
are `1` baseline, `2` last-known-good, and `3` candidate. Selection and health
tokens are process-local opaque `u64`s; selection tokens become stale on the
next selection or store mutation. Health tokens are attempt-scoped and
single-use. Live defer reason `0` means the host reports a safe boundary;
`1..=6` identify unsafe boundary, noninterruptible operation, incompatible
continuation, incompatible state, native transition, and unsafe persistent
migration. A deferred prepare returns status `14` with a zero ticket.

The TUF staging call accepts bounded UTF-8 byte slices for the out-of-band
trusted root JSON, metadata base URL, targets base URL, and target name. Root
JSON is host-provisioned in the signed native application; never replace it
with a root received from the update repository. Production URLs must use
HTTPS; `http` is rejected. The target name follows TUF path validation. The
verifier keeps rollback metadata in a durable subdirectory of the app-private
store and enforces expiry, signatures, delegations, and target length/digests.
Only after the target is completely verified does it pass the bytes to the
store's signed-bundle and capability checks. Any download, metadata, target,
signature, compatibility, or persistence failure leaves the candidate ledger
unchanged.

Publication is auditable (plan §10.5): `nexa ota verify`/`publish` emit an
inspection summary (release classification, template/function add/remove/change
sets, capability ABI diffs, storage transition, rollout percent) in stable
text lines or as one JSON object with `--json`, diffing against `--previous`
or the effective last-known-good/baseline. Shipped runtime and generated-host
code carries a deterministic no-dynamic-loading gate: no `dlopen`/class-loader/
exec-mapping/JIT surfaces anywhere in shipped trees (the bundled
`nexa_portable_bindings`/`nexa_plugins` `loadLibrary` sites are the only
allowlisted exceptions). Binary decoders are covered by seeded adversarial
corpora (truncation/flip/length-inflation per format, FFI status-code checks,
state-unchanged assertions) plus canonical-encoding rules: counted entries
are bounded by remaining payload before allocation, container padding must
be zero, and bundle resources are strictly ID-ordered on the wire. This is a blocking native operation: Swift callers use the
non-main-actor update-store actor, and Kotlin callers dispatch it to an IO
dispatcher. The JNI/Swift adapters copy or borrow bounded inputs for the call
only and retain no caller pointer.

`NexaUpdateStatusV1` keeps OTA statuses separate from `NexaFfiStatus`: `0` OK,
`1` null argument, `2` invalid count, `3` invalid value, `4` invalid bundle,
`5` incompatible host, `6` untrusted or out-of-range key, `7` invalid
signature, `8` denied capability, `9` storage failure, `10` short buffer,
`11` stale token, `12` policy denied, `13` no candidate, `14` deferred, `15` no
rollback position, `16` poisoned lock, and `255` contained Rust panic. Every
export catches Rust panics and reports status; pointer readability, output
writability, and handle lifetime remain caller preconditions.

Resource output uses `NXRS` v1: a 16-byte header (`magic[4]`, major/minor
`u16=1/0`, count `u32`, total bytes `u32`) followed by entries sorted by
resource ID. Each entry is `id_length:u16`, `reserved:u16=0`, `data_length:u64`,
`sha256[32]`, UTF-8 ID, and data. The decoder enforces the bundle resource
limit and validates each digest. Invalid pointers remain a caller precondition;
all reachable lengths, tags, reserved bytes, tokens, and arithmetic are checked
before mutation. Rust panics and Android JNI exceptions return status codes.
Image entries additionally carry exact `image/png`/`image/jpeg`/`image/webp`
descriptors in the program, and packaging validates magic bytes against the
declared format. Content entries use the
`application/x-nexa-strings+json` / `application/x-nexa-theme+json` media
types (≤1 MiB each, ≤8192 entries, bounded keys/values) with strict native
parsers; generic media types remain opaque-valid for `.nxb` v1 compatibility.

Pure AOT release builds do not link the VM, updater, dynamic dispatch, or Dev
Runtime. OTA support is an explicit host-build capability.

## Async execution and native capability boundary

The Rust VM and additive C/JNI surface implement resumable ABI 3 execution.
`CallHost` remains synchronous; `CallHostAsync` suspends a verified void entry
and yields a typed request for the native host to poll and complete. Portable
async lowering admits two source entry shapes: a top-level `async fn` whose
body is one straight-line `try { await Time.sleep(...) } catch { }`, and a
Button whose sole action is `Task.launch(executor: TaskExecutor.Main)` without
a task handle, containing that same body. The latter is represented by the
Button's existing function reference to a generated async callback; render
wire records do not change. Other `Task.launch` forms, `Task.cancel`, async
lifecycle hooks, trailing actions, and other async APIs remain rejected by
portable compilation.

ABI 3 task dispatch adds `NEXA_FFI_NOT_ASYNC=18`: `start_async` returns it for
an existing synchronous function without allocating a task or changing state.
An unknown function remains `NEXA_FFI_INVALID_FUNCTION`; verification and
execution failures retain their own statuses. Native event hosts can use this
result to route one typed callback through async start/effect service, or fall
back to synchronous invocation without guessing from a VM failure. The
`.nxb` v1 render record remains unchanged: an async event callback is a normal
function reference whose verified body contains `CallHostAsync`.

The resumable path uses VM-owned typed continuations and a pull-based native
effect queue. Running an async entry advances until it completes, fails, or
returns a bounded request containing a task ID, request ID, runtime generation,
typed owner identity, cancellation scope, continuation signature, typed
capability ID, effect interruptibility, and copied typed arguments. Task and
request IDs are unique within a runtime handle and generation; the host token
is `(handle, generation, task_id, request_id)`. Poll returns requests in queue
order and consumes each request once. Swift and JNI/Compose execute only
capability IDs in the precompiled host allowlist; neither side supplies a
symbol name, pointer, or untyped argument map. The native host later resumes
the task with the same token and a typed result or typed failure. Resume
consumes the pending request exactly once; duplicate, late, foreign-handle, or
wrong-generation completions fail without state mutation. Rust never invokes a
native callback while holding a runtime lock. Poll, resume, and cancel calls
use caller-owned buffers and report queue exhaustion, invalid tokens, stale
generations, and size limits through status values.

The VM captures only verified register values, function ID, resume location,
and the task's typed owner/generation. It never stores native futures, thread
handles, pointers, or host objects. It enforces step, active-task, continuation,
queue, argument-count, and value-byte limits; exceeding a limit fails the task
before additional work. Runtime calls serialize under the handle mutex, so
state transactions commit in the order the host submits completions. Tests
control that order. Replacing a generation invalidates all task tokens. The
first async ABI does not migrate continuations: load, delta application, and
candidate fork return `NEXA_FFI_TASK_LIMIT` while any task remains active.
`cancel_task` can remove a queued request or cancel a delivered interruptible
effect; it returns `NEXA_FFI_TASK_LIMIT` for a delivered noninterruptible
effect, which must finish and resume before activation. Generation checks
prevent late results from mutating state but cannot reverse an external side
effect.
Hosts must never automatically replay an effect. Capability metadata declares
whether execution is idempotent and interruptible, and non-idempotent effects
are issued at most once per request token. The Phase 5 patch path may retain a
compatible continuation only at a VM checkpoint with no pending host request;
it must match owner identity, cancellation scope, stable suspension-point ID,
and continuation signature, then explicitly bind the continuation to the new
generation before commit. Pending host requests are never silently re-homed.
Until that rebind transaction exists, any live patch with active tasks is
deferred or cancels them before activation.

The VM commits synchronous state writes before returning an effect request;
those writes cannot be rolled back if the external operation later fails. A
completion resumes in a new bounded transaction, validates token, generation,
capability result type, and payload size before state writes, then commits the
completion transaction only after the continuation returns successfully.
Non-idempotent effects are never retried automatically. The VM, runtime FFI,
and native wrappers implement the bounded token and typed-value transport;
application-specific polling, effect execution, and resume scheduling remain
host responsibilities. The opt-in iOS and Android portable sessions route the
supported no-handle Main-executor Button callback through async task start,
service the trusted `Time.sleep` effect, and resume the VM. Other rendered
async actions and lifecycle hooks remain unsupported.

### Runtime ABI 3 async extension

The first async release keeps the `.nxb` container at v1.0 and adds an opcode
inside bytecode section 5. Programs containing opcode 14 set
`minimum_runtime_abi=3`; ABI 1 and 2 hosts reject them before activation.
Opcode 14 is `CallHostAsync { dst: Option<Register>, capability: CapabilityId,
suspension_id: u32, args: Vec<Register> }`. `suspension_id` is unique within
its function and stable across compiler revisions while the same source
suspension remains. Its wire form is opcode `u8=14`, optional destination
(`present:u8`, then `register:u16` when present), `capability:u32`,
`suspension_id:u32`, `argument_count:u32`, then that many `register:u16`
values; every multibyte field is little-endian. The first release captures all
initialized typed registers in the continuation frame. Verification checks
capability argument/result types, resume register type, frame limits, and definite
initialization at suspension and resume edges before activation. ABI 2
decoders continue rejecting unknown opcodes.

No async-function flag is serialized in the first release. A startable async
entry must contain at least one opcode 14. A normal `Call` may target only a
synchronous function; the verifier rejects any call path into a function
containing opcode 14. Async entries may call synchronous helpers. The
synchronous `execute` API rejects an async entry. This makes the async boundary
verifiable without changing the existing function record.

The initial portable compiler async subset is one top-level async function or
one generated Button callback with a single straight-line `try { await
Time.sleep(milliseconds: Int64) } catch { }` statement and a `Void` result.
Button callbacks use the single no-handle Main-executor `Task.launch` form
described above. The explicitly empty catch models cancellation of this
interruptible sleep; nonempty catch bodies and typed catch arms are unsupported.
The host grant registers `stable_id="nexa.core.time.sleep"` and
`abi_version=1`. The compiler's core API catalog pins those host-owned grant
values. The host registers them before program load with the matching
`(I64) -> Void` signature and trusted effect flags
(`interruptible=true`, `idempotent=false`). The compiler owns the bytecode-local
ID mapping: `capability_id=stable_u32(stable_id)` using stable FNV-1a, which is
`0x64b83e32` (`1689796146`) for this capability. The host grant uses that
numeric ID as the local key; the verifier checks the full numeric ID, stable
ID, and version tuple. Effect flags are not asserted by bytecode. The
suspension ID is derived from app identity, function identity, and this
canonical API ID, so it does not depend on source offsets.
`compile_portable` roots declared top-level async functions, generated async
Button callbacks, and their synchronous dependencies; ordinary AOT compilation
continues to prune unused functions. Plugins, other async APIs,
multiple suspension points, async branches/loops, nonempty or typed catches,
task cancellation, and async lifecycle hooks remain unsupported and fail
closed. The one supported Button launch form is the no-handle Main-executor
wrapper described above. Synchronous programs retain their ABI 1 or 2 minimum
runtime ABI.

The async C API is additive. `NexaValueV1` aliases the existing
`NexaVmResult` record: `value_tag:u8`, `reserved[3]`, and the existing tagged
union. This in-process C record can contain a borrowed slice pointer; C entry
points validate it and copy its contents before return. JNI must not reinterpret
that record from a direct buffer: JNI decodes the canonical typed-value byte
sequence, creates temporary C records with local slice pointers, and calls the
same C API. `NexaTaskOwnerV1` is three `u64` fields in this order:
`declaration_owner`, `mounted_instance`,
`cancellation_scope`. `NexaTaskTokenV1` is three `u64` fields in this order:
`runtime_instance`, `generation`, `task_id`. `NexaEffectTokenV1` is those
fields followed by `request_id:u64`. Tokens are opaque to the host and
compared in full.

`poll_effect` writes one canonical `NXEF` v1 record, not a C struct containing
borrowed pointers. Its fixed 64-byte header is `magic[4]="NXEF"`,
`major:u16=1`, `minor:u16=0`, `header_bytes:u32=64`, `flags:u32=0`, all
integers little-endian, then the four `u64` effect-token fields,
`capability_id:u32`,
`effect_flags:u32` (bit 0 = interruptible, bit 1 = idempotent),
`argument_count:u32`, and `payload_length:u32`. The payload is a concatenation
of typed values: `tag:u8`, `reserved[3]=0`, `length:u32`, then bytes; lengths
and scalars are little-endian. `payload_length` includes each 8-byte value
header plus its data, but not the 64-byte effect header, and is bounded to
1 MiB. BOOL is exactly one byte containing 0 or 1; I32 is 4 bytes; I64 and F64
are 8 bytes; UTF8 is variable length and must be valid; BYTES is variable
length. NULL and F32 tags are rejected in VM effects. All reserved bytes must
be zero, header flags must be zero, and unknown effect flags are rejected. The
record contains no pointers or capability names.

`capability_id` and the effect flags come from the trusted, precompiled host
capability registry. That registry supplies the stable capability ID, ABI
version, argument/result signature, interruptibility, and idempotence. Unknown
capabilities or ABI mismatches fail verification before activation; portable
program metadata cannot assert or override effect flags.

The host provides that registry to the Rust runtime before loading `.nxb` with
`NexaCapabilityGrantV1`: `capability_id:u32`, `stable_id:NexaByteSlice` (UTF-8,
canonical capability syntax, at most 128 bytes), `abi_version:u32`,
`argument_tags:*const u8`, `argument_count:u32`, `result_tag:u8` (`NULL` means
void), `effect_flags:u8`, and `reserved[2]=0`. Argument tags are BOOL, I32,
I64, F64, UTF8, and BYTES; NULL and F32 are unsupported. Effect flag bits have
the same meaning as `NXEF`. Registration copies its borrowed bytes and is
accepted only before program load. Every program capability descriptor must
match a registered ID, stable ID, and ABI version exactly. Grant construction
belongs to trusted host code; bytecode and OTA bundles cannot add or change
permissions.

```c
NexaFfiStatus nexa_runtime_start_async_v1(
    NexaRuntime *runtime, uint32_t function_id,
    const NexaValueV1 *arguments, uint32_t argument_count,
    const NexaTaskOwnerV1 *owner, NexaTaskTokenV1 *out_task,
    uint8_t *out_completed);
NexaFfiStatus nexa_runtime_poll_effect_v1(
    NexaRuntime *runtime, uint8_t *output, uint32_t output_capacity,
    uint32_t *required_length);
NexaFfiStatus nexa_runtime_resume_async_v1(
    NexaRuntime *runtime, const NexaEffectTokenV1 *effect,
    const NexaValueV1 *result, uint32_t error_code,
    uint8_t *out_completed);
NexaFfiStatus nexa_runtime_cancel_task_v1(
    NexaRuntime *runtime, const NexaTaskTokenV1 *task);
```

`out_task` is zeroed on error. `start_async` returns a unique task token only
after validating the entry and its arguments. The token is still returned if
the entry completes before reaching its first effect; in that case
`out_completed=1` and the token is terminal. Otherwise `out_completed=0`.
`out_completed` accepts only 0 or 1. Async entry functions return void.
`resume_async` also sets `out_completed` when the continuation finishes. For a
typed host result, `result` is non-null and `error_code` is zero. For a void
host result, both are null/zero. For a host failure, `result` is null and `error_code` is
nonzero. `poll_effect` returns the next queued request in FIFO order and
consumes it only when the caller's buffer is large enough; no queued request
returns `NEXA_FFI_QUEUE_EMPTY`. Resume validates the complete effect token and
capability result type, and consumes the request exactly once. `cancel_task`
invalidates the task and any undelivered requests. It may invalidate a
delivered interruptible task, but cannot undo an external effect; it refuses to
cancel a delivered noninterruptible task and leaves it pending. Add statuses
`NEXA_FFI_QUEUE_EMPTY=15`,
`NEXA_FFI_INVALID_TOKEN=16`, and `NEXA_FFI_TASK_LIMIT=17` without renumbering
existing values. JNI transports canonical value/effect byte sequences through
checked direct buffers and never registers Java callbacks. Every input value
record requires zero reserved bytes, a supported tag, valid fixed or variable
length, and valid UTF-8 when tagged UTF8.

At a suspension, the VM commits the current state transaction and enqueues
the effect atomically. Resume executes the saved continuation against a new
state clone and commits only if it completes or reaches another verified
suspension. The runtime lock is not held while the host performs a polled
effect. Runtime replacement invalidates tasks; candidate forks start with an
empty task queue. The initial ABI rejects activation with active tasks unless
all tasks are cancelled or completed. This ABI does not migrate continuations
across ProgramDelta or OTA activation.

The Rust VM and C task functions execute in host tests. FFI task count and
continuation size are bounded. Program activation is rejected while async tasks
remain active; cancellation invalidates task/effect tokens and discards
undelivered requests. Continuations are not migrated through ProgramDelta or
OTA activation. Swift and Android adapters expose pre-load registration for
the trusted grants and the ABI 3 task transport, with an opt-in `Time.sleep`
dispatcher. Connecting this transport to rendered UI/lifecycle dispatch,
additional capability handlers, and the device matrix remain open.
