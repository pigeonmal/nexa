# Mounted OTA identity preflight (additive V2 bridge)

The opt-in tracked loader `nexa_runtime_load_program_for_mount_v2` accepts a
fully verified whole program and returns its runtime instance, generation,
program revision, and SHA-256 of the **original** .nxb bytes. It neither relies
on a canonical re-encoding nor equates this digest with the OTA bundle's
artifact digest. Ordinary v1 loads and program deltas do not create or retain
this identity. State revisions advance independently of program identity.

The optional OTA store entry point
`nexa_update_store_validate_mounted_selection_v2` compares the actual tracked
runtime to the host's expected runtime identity and the precise current
selection. The selected release sequence must equal the tracked load
generation. The store checks the selected slot against its active ledger slot,
the release sequence and artifact/manifest identities, and the health token
against the exact selected attempt. Noncandidate selections must have no
health attempt. It compares the selected program's raw bytes' SHA-256 against
the runtime's tracked digest.

A successful check is **a read-only observation**, not proof that the view
mounted, a health confirmation, a durable receipt, or permission to activate
another bundle. Existing native callers and the current baseline-only Live
guard are unchanged. Replacing the selection or changing either handle may
make the observation stale; a host must not cache it as an authorization.

## Optional trusted-host acknowledgment

The additive `nexa_update_store_acknowledge_mounted_v2` operation revalidates
both handles and the exact selected attempt. After the native owner reports
a healthy mount, it completes the existing health confirmation only if the
selection requires it, then issues an in-memory receipt for the resulting
Baseline or LastKnownGood position. One selection can be acknowledged once.
An invalid request never promotes. The caller must serialize native mount
and unmount events; this Rust API does not claim to observe the renderer.

The receipt cache is independent of the selected artifact-copy cache, so
staging a later candidate does not retire the mounted source. Receipt checks
revalidate the original runtime identity and the active recovery slot and
artifact. A later selection, activation, rollback, or active failure
invalidates it. Retiring a missing or old token does not affect a newer
receipt. Receipt numbers are not reused within the current process or
persisted across restarts. No existing host calls these APIs.

## Still required before B → C

- Candidate preparation must bind the candidate artifact and health
  attempt to this exact currently mounted source before admission.
  State and route restoration must remain fail-closed when incomplete.
- A coordinated Live commit must expose the same selection and health token,
  without a second startup selection that rotates the attempt. The v1 paths
  and their baseline-only guard are unchanged.
- Native adoption and Release device validation remain necessary. Static
  review of this foundation is not a test of health transitions or rendering.
