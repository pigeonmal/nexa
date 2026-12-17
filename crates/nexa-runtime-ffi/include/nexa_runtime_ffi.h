#ifndef NEXA_RUNTIME_FFI_H
#define NEXA_RUNTIME_FFI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct NexaRuntime NexaRuntime;
typedef struct NexaByteSlice {
    const uint8_t *data;
    uint32_t length;
} NexaByteSlice;

#ifdef NEXA_ENABLE_OTA_STORE
typedef struct NexaUpdateStore NexaUpdateStore;

typedef enum NexaUpdateStatusV1 {
    NEXA_UPDATE_OK = 0,
    NEXA_UPDATE_NULL_ARGUMENT = 1,
    NEXA_UPDATE_INVALID_COUNT = 2,
    NEXA_UPDATE_INVALID_VALUE = 3,
    NEXA_UPDATE_INVALID_BUNDLE = 4,
    NEXA_UPDATE_INCOMPATIBLE = 5,
    NEXA_UPDATE_UNTRUSTED_KEY = 6,
    NEXA_UPDATE_SIGNATURE_INVALID = 7,
    NEXA_UPDATE_CAPABILITY_DENIED = 8,
    NEXA_UPDATE_STORAGE_FAILURE = 9,
    NEXA_UPDATE_BUFFER_TOO_SMALL = 10,
    NEXA_UPDATE_STALE_TOKEN = 11,
    NEXA_UPDATE_POLICY_DENIED = 12,
    NEXA_UPDATE_NO_CANDIDATE = 13,
    NEXA_UPDATE_DEFERRED = 14,
    NEXA_UPDATE_NO_ROLLBACK_AVAILABLE = 15,
    NEXA_UPDATE_LOCK_POISONED = 16,
    NEXA_UPDATE_PANIC = 255
} NexaUpdateStatusV1;

typedef struct NexaTrustedBundleKeyV1 {
    NexaByteSlice key_id;
    uint8_t public_key[32];
    uint64_t valid_from_sequence;
    uint64_t revoked_at_sequence;
    uint8_t has_revoked_at;
    uint8_t reserved[7];
} NexaTrustedBundleKeyV1;

typedef struct NexaAllowedCapabilityV1 {
    NexaByteSlice stable_id;
    uint32_t abi_version;
    uint32_t reserved;
} NexaAllowedCapabilityV1;

typedef struct NexaUpdateStoreConfigV1 {
    uint32_t struct_size;
    uint32_t version;
    NexaByteSlice private_directory;
    NexaByteSlice embedded_baseline;
    uint64_t baseline_release_sequence;
    uint8_t activation_policy;
    uint8_t platform;
    uint8_t reserved[6];
    NexaByteSlice app_id;
    NexaByteSlice channel;
    NexaByteSlice host_id;
    uint32_t vm_abi;
    uint16_t render_contract;
    uint16_t bytecode_major;
    uint16_t bytecode_minor;
    uint16_t reserved_compat;
    uint64_t minimum_release_sequence;
    const NexaTrustedBundleKeyV1 *trusted_keys;
    uint32_t trusted_key_count;
    const NexaAllowedCapabilityV1 *allowed_capabilities;
    uint32_t allowed_capability_count;
} NexaUpdateStoreConfigV1;

typedef struct NexaUpdateSelectionV1 {
    uint64_t selection_token;
    uint64_t release_sequence;
    uint64_t program_size;
    uint64_t resource_frame_size;
    uint8_t slot;
    uint8_t reserved[7];
    uint8_t artifact_digest[32];
    uint8_t manifest_digest[32];
    uint64_t health_token;
} NexaUpdateSelectionV1;

typedef struct NexaMountedRuntimeIdentityV2 {
    uint64_t runtime_instance;
    uint64_t generation;
    uint64_t program_revision;
    uint8_t original_program_digest[32];
} NexaMountedRuntimeIdentityV2;

/* Nonmutating observation. Match the exact current selection, its scoped
 * health attempt, and a tracked native runtime loaded with the selected
 * release sequence as its generation. OK is not a mount or authorization
 * receipt; do not cache it or use it to bypass the existing health step. */
NexaUpdateStatusV1 nexa_update_store_validate_mounted_selection_v2(
    NexaUpdateStore *store,
    NexaRuntime *runtime,
    const NexaUpdateSelectionV1 *expected_selection,
    const NexaMountedRuntimeIdentityV2 *expected_runtime);

/* Trusted first-mount acknowledgment. Rechecks the exact observation and
 * if pending confirms that attempt before returning a nonzero process-local
 * receipt. One successful acknowledgement per selection. No Live admission
 * is performed. Output must be separately writable and is zero on error. */
NexaUpdateStatusV1 nexa_update_store_acknowledge_mounted_v2(
    NexaUpdateStore *store,
    NexaRuntime *runtime,
    const NexaUpdateSelectionV1 *expected_selection,
    const NexaMountedRuntimeIdentityV2 *expected_runtime,
    uint64_t *out_receipt);

/* Observation only; requires the original live runtime and current source. */
NexaUpdateStatusV1 nexa_update_store_check_mount_receipt_v2(
    NexaUpdateStore *store,
    NexaRuntime *runtime,
    uint64_t receipt);

/* Does not affect health or active state; old tokens cannot retire newer mounts. */
NexaUpdateStatusV1 nexa_update_store_retire_mount_receipt_v2(
    NexaUpdateStore *store,
    uint64_t receipt);

/* Resource identities in NXRS v1 correspond to .nxb ResourceId(n) as
 * "resource-n". The resource frame is always present, including when empty. */
NexaUpdateStatusV1 nexa_update_store_open_v1(
    const NexaUpdateStoreConfigV1 *config,
    NexaUpdateStore **out_store);
/* Only the installation seed uses this app-private backup-excluded directory.
 * The existing config.private_directory and legacy store format stay put. */
NexaUpdateStatusV1 nexa_update_store_open_with_cohort_directory_v1(
    const NexaUpdateStoreConfigV1 *config,
    NexaByteSlice protected_cohort_directory,
    NexaUpdateStore **out_store);
void nexa_update_store_destroy_v1(NexaUpdateStore *store);
NexaUpdateStatusV1 nexa_update_store_stage_bundle_v1(
    NexaUpdateStore *store,
    const uint8_t *bundle,
    uint32_t bundle_length,
    uint64_t *out_release_sequence);
/* Blocking TUF fetch and verification; call off the UI/main thread. Inputs are
 * copied during the call. URLs must use HTTPS or file; TUF metadata rollback
 * state is persisted below the store's private directory. */
NexaUpdateStatusV1 nexa_update_store_stage_tuf_target_v1(
    NexaUpdateStore *store,
    NexaByteSlice trusted_root,
    NexaByteSlice metadata_url,
    NexaByteSlice targets_url,
    NexaByteSlice target_name,
    uint64_t *out_release_sequence);
NexaUpdateStatusV1 nexa_update_store_select_startup_v1(
    NexaUpdateStore *store,
    NexaUpdateSelectionV1 *out_selection);
/* Both copy calls use a two-buffer size-query protocol. Required lengths are
 * always written; a short capacity copies neither output. Required-length
 * outputs and output buffers must be distinct and non-overlapping. */
NexaUpdateStatusV1 nexa_update_store_copy_selected_v1(
    NexaUpdateStore *store,
    uint64_t selection_token,
    uint8_t *program_output,
    uint64_t program_capacity,
    uint64_t *required_program,
    uint8_t *resource_output,
    uint64_t resource_capacity,
    uint64_t *required_resources);
NexaUpdateStatusV1 nexa_update_store_copy_candidate_v1(
    NexaUpdateStore *store,
    uint8_t *program_output,
    uint64_t program_capacity,
    uint64_t *required_program,
    uint8_t *resource_output,
    uint64_t resource_capacity,
    uint64_t *required_resources);
NexaUpdateStatusV1 nexa_update_store_confirm_healthy_v1(
    NexaUpdateStore *store,
    uint64_t health_token);
NexaUpdateStatusV1 nexa_update_store_report_active_failure_v1(NexaUpdateStore *store);
NexaUpdateStatusV1 nexa_update_store_rollback_v1(NexaUpdateStore *store);
/* defer_reason: 0 safe, 1 unsafe boundary, 2 noninterruptible operation,
 * 3 incompatible continuation, 4 incompatible state, 5 native transition,
 * 6 unsafe persistent migration. DEFERRED returns no ticket. */
NexaUpdateStatusV1 nexa_update_store_prepare_live_v1(
    NexaUpdateStore *store,
    uint8_t defer_reason,
    uint64_t *out_ticket);
NexaUpdateStatusV1 nexa_update_store_commit_live_v1(
    NexaUpdateStore *store,
    uint64_t ticket,
    uint64_t *out_health_token);
/* Import one bounded NXAH v1 AOT-state envelope for the currently verified
 * Live candidate. The store derives the expected context itself: app and
 * host identity come from the store configuration, and
 * candidate_artifact_digest is the SHA-256 of the verified candidate's
 * `.nxb` program bytes. The caller supplies the source-side bindings it
 * exported from its native snapshot (source_release_sequence,
 * source_generation, snapshot_revision, and the 32-byte
 * source_schema_digest; by convention the SHA-256 of the source `.nxb`
 * program bytes). The candidate state schema is derived from the verified
 * candidate program (canonical slots with their declared initializers;
 * non-canonical handoff entries are carried when their declaration and
 * type fingerprint survive in the candidate). On success this stages a
 * prepared reconciliation and returns a single-use prepared token bound to
 * that exact candidate (release sequence + program digest + manifest
 * digest); the candidate ledger and startup selection are untouched. Any
 * failure (oversized or malformed bytes, digest mismatch, context
 * mismatch, candidate-schema app mismatch, or a prepared value the
 * candidate VM cannot represent) returns an error status and stages
 * nothing. Status mapping: decode/digest/limit/representation failures
 * are INVALID_BUNDLE, activation-context and candidate-schema app
 * mismatches are INCOMPATIBLE, and no verified candidate is NO_CANDIDATE.
 * The staged snapshot is consumed with
 * nexa_update_store_copy_aot_handoff_snapshot_v1; prepare_live/commit_live
 * remain the separate ledger transitions for activating the candidate.
 * Inputs are copied during the call; no caller pointer is retained. */
NexaUpdateStatusV1 nexa_update_store_import_aot_handoff_v1(
    NexaUpdateStore *store,
    const uint8_t *handoff,
    uint32_t handoff_length,
    uint64_t source_release_sequence,
    uint64_t source_generation,
    uint64_t snapshot_revision,
    const uint8_t *source_schema_digest,
    uint64_t *out_prepared_token);
/* Size-query/copy of the NXVS v2 snapshot bytes staged by a successful
 * import (generation = candidate release sequence, state_revision = the
 * handoff snapshot_revision): the session boots the verified candidate
 * program and seeds its VM state from these bytes via
 * nexa_runtime_seed_state_snapshot_v1 before first render. Required length is
 * always written on the success and BUFFER_TOO_SMALL paths; a short
 * capacity copies nothing and does not consume the token. A successful
 * full copy consumes the token (single-use). A token whose candidate has
 * been replaced, promoted, or rolled back is STALE_TOKEN. The output
 * buffer and required_length must not overlap. */
NexaUpdateStatusV1 nexa_update_store_copy_aot_handoff_snapshot_v1(
    NexaUpdateStore *store,
    uint64_t prepared_token,
    uint8_t *output,
    uint64_t output_capacity,
    uint64_t *required_length);
#endif

typedef enum NexaFfiStatus {
    NEXA_FFI_OK = 0,
    NEXA_FFI_NULL_ARGUMENT = 1,
    NEXA_FFI_INVALID_COUNT = 2,
    NEXA_FFI_INVALID_VALUE = 3,
    NEXA_FFI_STALE_GENERATION = 4,
    NEXA_FFI_LOCK_POISONED = 5,
    NEXA_FFI_UNKNOWN_BINDING = 6,
    NEXA_FFI_TYPE_MISMATCH = 7,
    NEXA_FFI_DUPLICATE_BINDING = 8,
    NEXA_FFI_INVALID_PROGRAM = 9,
    NEXA_FFI_INVALID_FUNCTION = 10,
    NEXA_FFI_VM_FAILURE = 11,
    NEXA_FFI_BUFFER_TOO_SMALL = 12,
    NEXA_FFI_CAPABILITY_DENIED = 13,
    NEXA_FFI_STALE_STATE = 14,
    NEXA_FFI_QUEUE_EMPTY = 15,
    NEXA_FFI_INVALID_TOKEN = 16,
    NEXA_FFI_TASK_LIMIT = 17,
    NEXA_FFI_NOT_ASYNC = 18,
    NEXA_FFI_PANIC = 255
} NexaFfiStatus;

typedef enum NexaLiveDeferralSignalV1 {
    NEXA_LIVE_SIGNAL_NATIVE_TRANSITION = 1u << 0,
    NEXA_LIVE_SIGNAL_CRITICAL_FLOW_ACTIVE = 1u << 1,
    NEXA_LIVE_SIGNAL_ASYNC_WORK_IN_FLIGHT = 1u << 2,
    NEXA_LIVE_SIGNAL_TEXT_INPUT_FOCUSED = 1u << 3,
    NEXA_LIVE_SIGNAL_NAVIGATION_INCOMPATIBLE = 1u << 4,
    NEXA_LIVE_SIGNAL_STATE_SCHEMA_INCOMPATIBLE = 1u << 5,
    NEXA_LIVE_SIGNAL_PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE = 1u << 6
} NexaLiveDeferralSignalV1;

/* Stateless host-observation arbitration; does not authorize or mutate a
 * store. On OK, the byte uses the same 0..6 vocabulary as prepare_live.
 * Unknown required bits return INVALID_VALUE and write 255, never 0. */
NexaFfiStatus nexa_runtime_arbitrate_live_deferral_v1(
    uint32_t signal_bits,
    uint8_t *out_defer_reason);

typedef enum NexaValueTag {
    NEXA_VALUE_NULL = 0,
    NEXA_VALUE_BOOL = 1,
    NEXA_VALUE_I32 = 2,
    NEXA_VALUE_I64 = 3,
    NEXA_VALUE_F32 = 4,
    NEXA_VALUE_F64 = 5,
    NEXA_VALUE_UTF8 = 6,
    NEXA_VALUE_BYTES = 7
} NexaValueTag;

/* Host-trusted async capability permission. Register before loading `.nxb`.
 * `result_tag == NEXA_VALUE_NULL` declares a void result. effect_flags bit 0
 * means interruptible and bit 1 means idempotent. */
typedef struct NexaCapabilityGrantV1 {
    uint32_t capability_id;
    NexaByteSlice stable_id;
    uint32_t abi_version;
    const uint8_t *argument_tags;
    uint32_t argument_count;
    uint8_t result_tag;
    uint8_t effect_flags;
    uint8_t reserved[2];
} NexaCapabilityGrantV1;

typedef union NexaValuePayload {
    uint8_t boolean_value;
    int32_t i32_value;
    int64_t i64_value;
    float f32_value;
    double f64_value;
    NexaByteSlice slice;
} NexaValuePayload;

typedef struct NexaBindingUpdate {
    uint64_t node_id;
    uint32_t binding_id;
    uint8_t value_tag;
    uint8_t reserved[3];
    NexaValuePayload value;
} NexaBindingUpdate;

typedef struct NexaVmResult {
    uint8_t value_tag;
    uint8_t reserved[3];
    NexaValuePayload value;
} NexaVmResult;

typedef NexaVmResult NexaValueV1;

typedef struct NexaTaskOwnerV1 {
    uint64_t declaration_owner;
    uint64_t mounted_instance;
    uint64_t cancellation_scope;
} NexaTaskOwnerV1;

typedef struct NexaTaskTokenV1 {
    uint64_t runtime_instance;
    uint64_t generation;
    uint64_t task_id;
} NexaTaskTokenV1;

typedef struct NexaEffectTokenV1 {
    uint64_t runtime_instance;
    uint64_t generation;
    uint64_t task_id;
    uint64_t request_id;
} NexaEffectTokenV1;

typedef struct NexaRuntimeProgramInfo {
    uint64_t generation;
    uint32_t app_identity_length;
    uint32_t template_count;
    uint32_t node_count;
    uint32_t function_count;
    uint32_t state_slot_count;
    uint32_t capability_count;
} NexaRuntimeProgramInfo;

typedef struct NexaRuntimeSnapshotInfo {
    uint64_t generation;
    uint64_t state_revision;
    uint32_t program_length;
    uint32_t state_length;
} NexaRuntimeSnapshotInfo;

NexaRuntime *nexa_runtime_create_v1(uint64_t initial_generation);
void nexa_runtime_destroy_v1(NexaRuntime *runtime);

/* Add a host-trusted capability signature before loading a program. Portable
 * metadata must exactly match the ID, stable name, and ABI version. */
NexaFfiStatus nexa_runtime_define_capability_v1(
    NexaRuntime *runtime,
    const NexaCapabilityGrantV1 *grant);

/* Decode and verify the complete `.nxb` before replacing the active program.
 * Invalid input leaves the active generation and VM state untouched. */
NexaFfiStatus nexa_runtime_load_program_v1(
    NexaRuntime *runtime,
    const uint8_t *program,
    uint32_t program_length,
    uint64_t program_generation);

/* Load one fully verified portable program while seeding its patch sequence
 * revision. This preserves NXPD sequencing when an NXPF resync baseline is
 * newer than revision zero. Invalid input leaves the runtime untouched. */
NexaFfiStatus nexa_runtime_load_program_at_revision_v1(
    NexaRuntime *runtime,
    const uint8_t *program,
    uint32_t program_length,
    uint64_t program_generation,
    uint64_t program_revision);

#ifdef NEXA_ENABLE_OTA_STORE
/* Opt-in full program load with original input byte identity. Like the
 * v1 loader, failure leaves the runtime unchanged. Output storage must be
 * writable and distinct from input. An NXPD delta clears this identity. */
NexaFfiStatus nexa_runtime_load_program_for_mount_v2(
    NexaRuntime *runtime,
    const uint8_t *program,
    uint32_t program_length,
    uint64_t generation,
    uint64_t program_revision,
    NexaMountedRuntimeIdentityV2 *out_identity);
#endif

/* Seed the just-loaded candidate program's VM state from one bounded NXVS
 * v1/v2 snapshot (for example the bytes staged by
 * nexa_update_store_copy_aot_handoff_snapshot_v1), atomically and before
 * the first render: the snapshot is decoded and reconciled against the
 * candidate schema (exact full StateIdentity + type fingerprint;
 * fingerprint-changed/new slots take declared initializers, per-instance
 * entries survive only with a matching fingerprint) before any state is
 * swapped, so every failure leaves the loaded initial state untouched.
 * On success the runtime state revision becomes expected_state_revision,
 * so a following nexa_runtime_copy_program_snapshot_v1 with that revision
 * returns the seeded values.
 *
 * Contract: call after loading the candidate program
 * (nexa_runtime_load_program_at_revision_v1) and before the first invoke
 * or snapshot copy. Seeding an empty runtime returns
 * NEXA_FFI_INVALID_PROGRAM; seeding twice, seeding after the window
 * closed, or seeding while async tasks are active (NEXA_FFI_TASK_LIMIT)
 * is an error and changes nothing. expected_generation must equal both
 * the loaded program generation and the snapshot header generation
 * (else NEXA_FFI_STALE_GENERATION); expected_state_revision must equal
 * the snapshot header revision (else NEXA_FFI_STALE_STATE). Oversized
 * input (>16 MiB) is NEXA_FFI_INVALID_COUNT; malformed or
 * candidate-unrepresentable bytes are NEXA_FFI_INVALID_VALUE. Input is
 * copied during the call; no caller pointer is retained. */
NexaFfiStatus nexa_runtime_seed_state_snapshot_v1(
    NexaRuntime *runtime,
    const uint8_t *snapshot,
    uint32_t snapshot_length,
    uint64_t expected_generation,
    uint64_t expected_state_revision);

/* Applies one consecutive NXPD frame atomically after full structural and VM
 * verification. Generation must match the active program; success advances
 * generation and patch revision independently. Candidate capabilities must
 * match host-owned grants registered before program loading. Activation is
 * rejected while async tasks remain active. */
NexaFfiStatus nexa_runtime_apply_program_delta_v1(
    NexaRuntime *runtime,
    const uint8_t *delta,
    uint32_t delta_length,
    uint64_t program_generation);

NexaFfiStatus nexa_runtime_program_revision_v1(
    NexaRuntime *runtime,
    uint64_t *out_revision);

NexaFfiStatus nexa_runtime_program_info_v1(
    NexaRuntime *runtime,
    NexaRuntimeProgramInfo *out_info);

/* Snapshot size query and copy are generation/state-revision scoped. The
 * copied program is canonical `.nxb`; the state bytes use `NXVS` v2
 * (full state identity per record). A short
 * capacity reports both required lengths and copies neither buffer. The two
 * output buffers and required-length outputs must not overlap. */
NexaFfiStatus nexa_runtime_program_snapshot_info_v1(
    NexaRuntime *runtime,
    NexaRuntimeSnapshotInfo *out_info);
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

/* Verify a delta against `active` and return a separately owned candidate.
 * `out_candidate` is set to NULL on failure. Destroy it with
 * `nexa_runtime_destroy_v1` if native preparation fails. */
NexaFfiStatus nexa_runtime_fork_program_delta_v1(
    NexaRuntime *active,
    const uint8_t *delta,
    uint32_t delta_length,
    uint64_t expected_generation,
    NexaRuntime **out_candidate);

/* Copies UTF-8 app identity. On BUFFER_TOO_SMALL, required_length is set and
 * no output bytes are copied. */
NexaFfiStatus nexa_runtime_copy_app_identity_v1(
    NexaRuntime *runtime,
    uint8_t *output,
    uint32_t output_capacity,
    uint32_t *required_length);

/* Executes a zero-argument verified VM function. String/byte results are
 * copied into output; state changes commit only if result copying succeeds. */
NexaFfiStatus nexa_runtime_invoke_v1(
    NexaRuntime *runtime,
    uint32_t function_id,
    NexaVmResult *out_value,
    uint8_t *output,
    uint32_t output_capacity,
    uint32_t *required_length);

/* Executes a verified VM function with explicit typed arguments. */
NexaFfiStatus nexa_runtime_invoke_args_v1(
    NexaRuntime *runtime,
    uint32_t function_id,
    const NexaValueV1 *arguments,
    uint32_t argument_count,
    NexaVmResult *out_value,
    uint8_t *output,
    uint32_t output_capacity,
    uint32_t *required_length);

/* Configures the host sandbox root used by Path/File/Storage core capabilities. */
NexaFfiStatus nexa_runtime_set_sandbox_root_v1(
    NexaRuntime *runtime,
    NexaByteSlice root_path);

/* Updates host screen/layout environment metrics queried by Env capabilities. */
NexaFfiStatus nexa_runtime_set_env_metrics_v1(
    NexaRuntime *runtime,
    double screen_width,
    double screen_height,
    uint8_t is_dark_mode,
    uint8_t can_go_back,
    double inset_top,
    double inset_bottom,
    double inset_leading,
    double inset_trailing);

/* ABI 3 async entry points. `poll_effect` writes the canonical pointer-free
 * NXEF v1 wire record. Resume requires a previously delivered full token and
 * a result matching the trusted host grant. Task owner/token records are
 * opaque to portable bytecode. Starting an existing synchronous function
 * returns NEXA_FFI_NOT_ASYNC without allocating a task or changing state;
 * an unknown function returns NEXA_FFI_INVALID_FUNCTION. */
NexaFfiStatus nexa_runtime_start_async_v1(
    NexaRuntime *runtime,
    uint32_t function_id,
    const NexaValueV1 *arguments,
    uint32_t argument_count,
    const NexaTaskOwnerV1 *owner,
    NexaTaskTokenV1 *out_task,
    uint8_t *out_completed);
NexaFfiStatus nexa_runtime_poll_effect_v1(
    NexaRuntime *runtime,
    uint8_t *output,
    uint32_t output_capacity,
    uint32_t *required_length);
NexaFfiStatus nexa_runtime_resume_async_v1(
    NexaRuntime *runtime,
    const NexaEffectTokenV1 *effect,
    const NexaValueV1 *result,
    uint32_t error_code,
    uint8_t *out_completed);
NexaFfiStatus nexa_runtime_cancel_task_v1(
    NexaRuntime *runtime,
    const NexaTaskTokenV1 *task);
/* Whether a tracked task runs on the background executor (ABI 12). */
NexaFfiStatus nexa_runtime_task_background_v1(
    NexaRuntime *runtime,
    uint64_t task_id,
    uint8_t *out_background);
/* Copy just NXVS with exact length and tokens from program_snapshot_info_v1. */
NexaFfiStatus nexa_runtime_copy_state_snapshot_v1(NexaRuntime *runtime, uint64_t generation, uint64_t revision, uint8_t *output, uint32_t length);

/* Opt in to the built-in ABI 1 navigation channels before program load.
 * Query returns zero for non-push effects, otherwise the paired back ID. */
NexaFfiStatus nexa_runtime_enable_navigation_v1(NexaRuntime *runtime);
uint32_t nexa_runtime_navigation_return_id_v1(NexaRuntime *runtime, uint32_t capability_id);

/* Typed-grant variant of nexa_runtime_define_capability_v1: argument and
 * result register types travel in the byte encoding decoded by the host
 * runtime (scalar value tags plus 8=List, 9=ValueType(u32), 10=Optional,
 * 11=Object(u32)). An empty result encoding means void. The ID, stable name,
 * and ABI version match contract is unchanged. */
NexaFfiStatus nexa_runtime_define_capability_typed_v1(
    NexaRuntime *runtime,
    uint32_t capability_id,
    const uint8_t *stable_id,
    uint32_t stable_len,
    uint32_t abi_version,
    const uint8_t *argument_types,
    uint32_t argument_len,
    const uint8_t *result_type,
    uint32_t result_len,
    uint8_t effect_flags);

/* Generic typed completion for a previously polled effect token. Values and
 * typed failure payloads travel as portable TLV bytes (tag + payload).
 * completion_kind: 0 = value, 1 = void, 2 = failure message (UTF-8 bytes),
 * 3 = typed failure. A bad token or malformed payload does not consume the
 * pending request. */
NexaFfiStatus nexa_runtime_resume_async_generic_v1(
    NexaRuntime *runtime,
    const NexaEffectTokenV1 *effect,
    uint8_t completion_kind,
    uint8_t value_tag,
    const uint8_t *value_bytes,
    uint32_t value_len,
    uint8_t failure_tag,
    const uint8_t *failure_bytes,
    uint32_t failure_len,
    uint8_t *out_completed);

/* Returns one queued navigation-back event in canonical pointer-free NXNE v1
 * form: a 32-byte header (magic NXNE, version 1, header size 32, flags 0,
 * stable-id length, result value tag (0 when absent), result payload length,
 * reserved 0), followed by the stable-id UTF-8 bytes and the value's portable
 * TLV payload. A short buffer reports the required length and leaves the
 * event queued; a successful full copy consumes it. NEXA_FFI_QUEUE_EMPTY when
 * no event is pending. */
NexaFfiStatus nexa_runtime_poll_navigation_event_v1(
    NexaRuntime *runtime,
    uint8_t *output,
    uint32_t output_capacity,
    uint32_t *required_length);

/* Define the compiled contract for a binding before updates are applied.
 * `value_tag` must be one of BOOL through BYTES. NULL updates are accepted
 * only when `nullable` is nonzero. */
NexaFfiStatus nexa_runtime_define_binding_v1(
    NexaRuntime *runtime,
    uint64_t node_id,
    uint32_t binding_id,
    uint8_t value_tag,
    uint8_t nullable);

/* Applies the entire batch atomically. Record and slice pointers are borrowed
 * only for the duration of this call. String/byte data is validated and copied
 * before any value is committed. A nonzero update_count requires a readable,
 * correctly aligned array of that many NexaBindingUpdate records. */
NexaFfiStatus nexa_runtime_apply_binding_updates_v1(
    NexaRuntime *runtime,
    const NexaBindingUpdate *updates,
    uint32_t update_count,
    uint64_t program_generation);

#ifdef __cplusplus
}
#endif

#endif
