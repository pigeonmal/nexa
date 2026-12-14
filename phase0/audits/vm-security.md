# VM, FFI, and update security audit

## Result

The Rust implementation has a solid library-level verify-before-activation
boundary, typed capability grants, bounded VM execution, signed bundle checks,
and persistent three-position recovery. The focused Rust suites pass. These
primitives are not yet a production OTA trust chain: generated iOS/Android
hosts do not call `InstallStore`, independent security review and production
key operations are absent, and the malformed-input tests are deterministic
regression corpora rather than a sustained fuzz campaign.

## Verifier and VM boundary

- `nexa-program` rejects `.nxb` input above 64 MiB, checks the fixed header,
  checked section-table arithmetic, sorted/unique section kinds, alignment,
  overlap and bounds, required sections and section digests before materializing
  a `PortableProgram`. Pool and render-node counts are bounded. NXPD is capped
  at 32 MiB and checked before applying. Source: [`crates/nexa-program/src/lib.rs`](../../crates/nexa-program/src/lib.rs).
- `nexa-bytecode::FunctionBody::validate` checks register references/types,
  jump bounds, instruction presence, argument counts and duplicate suspension
  IDs. `nexa-vm::VerifiedProgram` additionally checks definite assignment,
  signatures/calls, host capability signatures, async constraints and state
  descriptors before returning an executable program. Its default budget is
  100,000 instructions per execution, call depth 64, 4,096 registers per
  function, 65,536 instructions per function, 1 MiB per value, 16 MiB total
  values/continuations, and 1,000,000 analysis cells. Integer addition is
  checked. Source: [`crates/nexa-bytecode/src/lib.rs`](../../crates/nexa-bytecode/src/lib.rs)
  and [`crates/nexa-vm/src/lib.rs`](../../crates/nexa-vm/src/lib.rs).
- `nexa_runtime_load_program_v1` decodes the whole program, checks runtime and
  semantic contract versions, checks exact host grants, VM-verifies, prepares
  initial state, and only then commits a newer generation. Delta application
  and fork paths verify a complete candidate before commit/return. Tests verify
  invalid or stale candidates do not replace active state. Source:
  [`crates/nexa-runtime-ffi/src/lib.rs`](../../crates/nexa-runtime-ffi/src/lib.rs).

## C ABI and capability containment

- Every exported Rust C entrypoint has an unwind boundary: status-returning
  calls use `status_boundary` and map a caught unwind to `NEXA_FFI_PANIC`;
  `create` catches and returns null; `destroy` catches best-effort. The release
  profile does not set `panic = "abort"`. Mutex poisoning is returned as a
  status rather than unwrapped. The focused FFI test injects a panic into
  `status_boundary`.
- ABI inputs use fixed-width records and explicit tags. Counts, byte lengths,
  generations, reserved fields, UTF-8, duplicate IDs and registered schema
  types are checked before state commit. Borrowed C pointers still require the
  caller to supply readable, aligned storage for the duration of a call and
  must not race with handle destruction; arbitrary invalid addresses cannot be
  safely probed by the callee.
- The VM has no ambient filesystem, networking, native pointer or symbol
  lookup. The FFI runtime stores host-owned grants; program capability IDs,
  stable names, ABI versions and typed signatures must match exactly before
  activation. The native adapters currently register only the narrow built-in
  `Time.sleep` operation, not a complete `.nxid` capability registry.

## Bundle authenticity, TUF, and recovery

- `nexa-updates` uses pinned `ed25519-dalek`, `sha2`, and `tough` dependencies.
  Signed bundle verification checks a canonical domain-separated signature,
  key validity/revocation sequence, host/app/platform/channel/runtime
  compatibility, monotonic release floor, exact capability subset, program
  size and SHA-256, `.nxb` section digests, and exact resource digests. The
  bundle and store decoders have explicit total-size, count, string, and
  resource limits. Source: [`crates/nexa-updates/src/lib.rs`](../../crates/nexa-updates/src/lib.rs).
- TUF target verification requires `https:` or `file:`, uses `tough` with safe
  expiry enforcement and a caller-provided persistent datastore for rollback
  state, and returns bytes only after target digest verification. The local
  publisher creates a new local repository using a pre-provisioned trusted
  root and separate role keys. Remote publishing, publication approval and
  staged rollout are absent.
- The recovery ledger retains only baseline, last-known-good and candidate.
  Startup selects candidate first, then last-known-good, then baseline. An
  unresolved candidate health attempt is rejected on reopen and descends one
  tier. Candidate promotion requires the exact persisted health token; stored
  artifacts are re-read and re-verified. `InstallStore` is Unix-only because
  its cross-process lock uses `flock`, which is appropriate to the current
  Apple/Android targets but not a portable host abstraction.

## Findings and remaining hardening

1. **Resolved — bound TUF target bytes before collection.**
   `verify_tuf_bundle_target` checks the verified target metadata's signed
   `length` against `MAX_BUNDLE_ARTIFACT_BYTES` before `read_target`, then
   rechecks the collected byte count. A boundary test covers the shared size
   validator; a signed oversized-target repository fixture would strengthen
   that gate.
2. **Partial — generated OTA startup and TUF staging are connected.** Generated
   iOS and Android OTA roots open `InstallStore`, select and verify the embedded
   baseline, register the host's built-in capability grant, and report health
   after native mount/frame confirmation. When a repository is configured, the
   root also stages a TUF target after baseline health using the store's signed
   bundle verifier. A local signed repository now passes through the real C ABI:
   a valid bundle stages and a tampered target is rejected without adding a
   candidate. Signed candidate selection/recovery through a generated host and
   remote repository delivery remain unverified. Keep the six-target OTA
   matrix blocked until generated-host delivery and recovery are exercised.
3. **Phase 8 incomplete.** The workspace contains deterministic truncation,
   byte-flip and bounded arbitrary-input mutation tests for `.nxb` decoding and
   recovery-record parsing. A file-backed regression also verifies that rejected
   recovery bytes remain unchanged on disk. `cargo fuzz --help` reports that
   the command is not installed, so these checks are not a coverage-guided
   campaign. Sustained fuzzing, soak, independent security review, production
   root ceremony, emergency revocation workflow, physical-device OTA soak and
   representative store pilot remain open; unit tests and local TUF fixtures do
   not establish them.

## Focused gates run

`cargo test --locked -p nexa-program -p nexa-bytecode -p nexa-vm
-p nexa-runtime-ffi -p nexa-updates` passed: 20 program, 2 bytecode, 9 VM,
22 FFI, 35 updates, and 4 TUF integration tests; all doctests passed.

Focused mutation gates:

```sh
cargo test --locked -p nexa-program bounded_deterministic_nxb_mutation_corpus
cargo test --locked -p nexa-updates malformed_recovery_corpus_tests
```

The recovery gate passed both tests, including the on-disk no-rewrite property.
`git diff --check` is required after adding this report. Source review is not an
independent security review.
