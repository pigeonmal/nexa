# nexa-updates

Initial OTA security primitives for `.nxb` v1. The crate provides a typed,
canonical bundle manifest; Ed25519 signing and strict verification; SHA-256
checks for the complete program, its sections, and resources; host compatibility
and capability checks; and bounded `.nxb` table validation.

It also provides threshold, expiry, version-floor, and signature checks for
TUF-shaped role records plus a digest-link helper. It is **not a complete TUF
client**: fetching, delegated roles, consistent snapshots, root rotation, and
the role-specific targets/snapshot/timestamp schema are still integration work.

The API deliberately verifies bytes in memory and does not stage, activate,
rollback, or read files. Callers must verify the whole candidate before writing
it to staging storage, then keep the baseline, last-known-good, and candidate
positions under a separate atomic installer.

## Workspace integration

This crate is currently isolated so the initial implementation does not alter
the root workspace manifest or lockfile. Integrate it in the main workspace by:

1. Adding `crates/nexa-updates` to the root `workspace.members`.
2. Moving its exact dependency pins into `[workspace.dependencies]` if shared
   dependency policy requires it; otherwise keep the exact pins here.
3. Regenerating the root lockfile with the chosen registry and Rust toolchain.
4. Adding `nexa-program` as the owner of the `.nxb` parser and typed section
   manifest, then replacing this crate's structural parser inputs with that
   validated program representation.
5. Adding an installer that invokes `verify_bundle` and the metadata-role
   checks before atomic staging, health checking, and three-position rollback.
6. Adding canonical serialization/parsing for the signed bundle envelope and
   each TUF role payload. Signatures must cover the exact parsed canonical
   bytes, and unknown fields must not be silently discarded.

The signing API uses `ed25519-dalek` 3.0.0 and SHA-256 uses `sha2` 0.11.3;
both versions are pinned exactly in `Cargo.toml` pending root workspace
dependency policy review.
