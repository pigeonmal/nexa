# iOS OTA store wrapper

This module wraps the opt-in `NexaUpdateStore` C ABI. Build the Rust host with
`nexa-runtime-ffi/ota-store`, add `NEXA_ENABLE_OTA_STORE` as a Swift compilation
condition, and pass `-DNEXA_ENABLE_OTA_STORE` to Clang's C importer. The shared
`NexaRuntimeFFI` module map points at the feature-gated header; ordinary hosts
keep the OTA declarations hidden.

`NexaUpdateStoreClient` is an actor because opening a store, verifying and
staging a bundle, and copying an artifact can perform filesystem work. Its
synchronous C pointer views live only for each FFI call. Startup selections,
health tokens, and Live tickets are typed and tied to the store that created
them. `copySelected` and `copyCandidate` use the ABI's two-buffer size query,
then validate the NXRS resource-frame lengths, canonical identifiers, and
SHA-256 digests before returning resources.

The client stages and copies candidate bytes; the host remains responsible for
verifying and mounting the selected program before native activation. For Live
updates, call `prepareLive` with the current safety boundary, transfer and
validate state in the host, then `commitLive` only after that preparation is
ready. Confirm the returned health token after the candidate passes the host's
health window.

`NexaOTAHostBootstrap.mountStartup` is the owned NextLaunch startup seam. It
selects the durable candidate/LKG/baseline position, opens the selected `.nxb`
through the Rust verifier, and calls the generated host's mount closure. The
closure must return `true` only after the native root has mounted. Candidate
health is confirmed after that point. A rejected candidate or LKG advances the
recovery ledger and retries the next position; a broken embedded baseline is
reported as a terminal host error. The generated project still needs to embed
its baseline, configure host-specific trust/grants, stage the portable runtime,
and call this API from its application entry point.

Section-7 descriptors may also carry bounded JSON content catalogs beside
images: strings (`application/x-nexa-strings+json`:
`{"format":1,"kind":"strings","locale":..,"entries":{..}}`) and theme tokens
(`application/x-nexa-theme+json`:
`{"format":1,"kind":"theme","name":..,"tokens":{..}}`), capped at 1 MiB /
8192 entries / 256-byte keys / 4096-byte values (mirroring `nexa-program`).
`NexaOTAHostBootstrap` requires the NXRS frame to match the decoded
descriptors exactly and validates catalogs detached before the mount
closure; malformed, duplicate-key, oversized, or wrong-kind catalogs reject
the candidate with the previous artifact untouched. Hosts read parsed
catalogs artifact-scoped via `NexaOTAInstalledResourceSet.contentCatalogs(descriptors:)`.
Template-level consumption (localized `Text` keys) has no seam yet.

Run `bash scripts/check-ios-updates.sh` for the OTA-enabled iOS typecheck, the
OTA-disabled module visibility check, NXRS codec cases, and deterministic
signed update integration. The harness stages through `NexaUpdateStoreClient`,
launches via `NexaOTAHostBootstrap`, confirms health only after a successful
host mount, reopens an unresolved candidate to verify startup fallback, then
exercises safe Live prepare/mount/commit/health. It also mounts and confirms the
embedded baseline before exercising the generated root's `stageTufTarget` API
against a local signed repository. The test verifies that the target becomes a
NextLaunch candidate and that a digest-tampered target leaves the baseline
selected with no candidate ledger entry. Its fixed fixture signing seed is
test-only and is not included in production hosts. The generated `NexaOTAAppRoot`
uses that same actor API after baseline mount and health confirmation. A
simulator smoke check on 2026-12-14 generated and launched a configured OTA
host with Argent against a deterministic local signed repository using `file:`
URLs. The visible app mounted the embedded baseline, and its simulator data
container showed release 2 staged as `NextLaunch` while the baseline remained
active. A second generated host used a copy with the target digest changed; its
install-state record kept `candidate` empty and `active_slot` at `Baseline`.
The local simulator could read the repository outside the app bundle. This
verifies the generated root's local repository path and fail-closed staging; it
does not establish remote transport, device signing, or resource activation.
