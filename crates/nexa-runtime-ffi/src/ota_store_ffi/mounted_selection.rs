//! Additive identity preflight for a native host that is preparing to report
//! a mount. Validating it does not report health, construct a receipt, or
//! give permission to use a healthy OTA artifact as a Live source.

use super::*;
use nexa_updates::{HealthAttemptToken, RecoveryProgram, RecoverySlot, Sha256Digest};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NexaMountedRuntimeIdentityV2 {
    pub runtime_instance: u64,
    pub generation: u64,
    pub program_revision: u64,
    pub original_program_digest: [u8; 32],
}

/// Load a fully verified .nxb and capture its exact original byte identity.
/// Unlike the existing load entry points, this hashes input bytes rather than
/// any subsequent canonical re-encoding. An NXPD delta clears this identity.
///
/// # Safety
/// Same handle and readable input requirements as the ordinary loader.
/// Output must be writable and must not overlap input or the runtime handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_load_program_for_mount_v2(
    runtime: *mut NexaRuntime,
    program: *const u8,
    program_length: u32,
    generation: u64,
    program_revision: u64,
    out_identity: *mut NexaMountedRuntimeIdentityV2,
) -> NexaFfiStatus {
    status_boundary(|| {
        if out_identity.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Separately writable output is a caller obligation.
        unsafe { ptr::write_unaligned(out_identity, NexaMountedRuntimeIdentityV2::default()) };
        // SAFETY: Same caller obligations as the ordinary loader. Its
        // callback runs only after successful verification and generation checks.
        unsafe {
            load_program_at_revision(
                runtime,
                program,
                program_length,
                generation,
                program_revision,
                |bytes, runtime, loaded| {
                    let original_program_digest = Sha256Digest::of(bytes).0;
                    loaded.mounted_input_digest = Some(original_program_digest);
                    ptr::write_unaligned(
                        out_identity,
                        NexaMountedRuntimeIdentityV2 {
                            runtime_instance: runtime.runtime_instance,
                            generation,
                            program_revision,
                            original_program_digest,
                        },
                    );
                },
            )
        }
    })
}

fn runtime_identity(
    runtime_instance: u64,
    state: &RuntimeState,
) -> Option<NexaMountedRuntimeIdentityV2> {
    Some(NexaMountedRuntimeIdentityV2 {
        runtime_instance,
        generation: state.generation,
        program_revision: state.revision,
        original_program_digest: state.program.as_ref()?.mounted_input_digest?,
    })
}

fn selection_matches(
    expected: NexaUpdateSelectionV1,
    selected: &(u64, StartupProgram),
    active_slot: RecoverySlot,
    active: RecoveryProgram,
    health_tokens: &BTreeMap<u64, HealthAttemptToken>,
    runtime: NexaMountedRuntimeIdentityV2,
) -> bool {
    let (selected_token, program) = selected;
    let slot = match program.selection {
        Some(StartupSelection::Baseline(_)) if active_slot == RecoverySlot::Baseline => 1,
        Some(StartupSelection::LastKnownGood(_)) if active_slot == RecoverySlot::LastKnownGood => 2,
        Some(StartupSelection::CandidateNeedsHealth(_))
            if active_slot == RecoverySlot::Candidate =>
        {
            3
        }
        _ => return false,
    };
    let health_matches = match (slot, program.health_attempt) {
        (3, Some(attempt)) => {
            expected.health_token != 0
                && health_tokens.get(&expected.health_token) == Some(&attempt)
        }
        (1 | 2, None) => expected.health_token == 0,
        _ => false,
    };
    health_matches
        && expected.reserved == [0; 7]
        && expected.selection_token == *selected_token
        && expected.slot == slot
        && expected.release_sequence == program.release_sequence
        && expected.program_size == program.program_bytes.len() as u64
        && expected.artifact_digest == program.artifact_digest.0
        && expected.manifest_digest == program.manifest_digest.0
        && active.release_sequence == program.release_sequence
        && active.digest == program.artifact_digest
        // V2 hosts must use the selected release sequence as their load
        // generation, even when two releases embed identical .nxb bytes.
        && runtime.generation == program.release_sequence
        && runtime.original_program_digest == Sha256Digest::of(&program.program_bytes).0
}

#[derive(Default)]
pub(super) struct MountedReceipts {
    acknowledged_selection: Option<u64>,
    current: Option<MountedReceipt>,
}

impl MountedReceipts {
    pub(super) fn invalidate(&mut self) {
        self.current = None;
    }
}

struct MountedReceipt {
    token: u64,
    runtime: NexaMountedRuntimeIdentityV2,
    slot: RecoverySlot,
    source: RecoveryProgram,
}

static NEXT_MOUNT_RECEIPT: AtomicU64 = AtomicU64::new(1);

fn active_source(state: &UpdateStoreState) -> Option<(RecoverySlot, RecoveryProgram)> {
    let ledger = state.store.ledger();
    let slot = ledger.active_slot();
    let program = match slot {
        RecoverySlot::Baseline => Some(ledger.baseline()),
        RecoverySlot::LastKnownGood => ledger.last_known_good(),
        RecoverySlot::Candidate => ledger.candidate(),
    }?;
    Some((slot, program))
}

fn with_current_selection(
    store: &NexaUpdateStore,
    runtime: &NexaRuntime,
    expected_selection: NexaUpdateSelectionV1,
    expected_runtime: NexaMountedRuntimeIdentityV2,
    action: impl FnOnce(&mut UpdateStoreState, RecoverySlot, RecoveryProgram) -> NexaUpdateStatusV1,
) -> NexaUpdateStatusV1 {
    // All operations observing both handles take runtime then store. The
    // action must not call native code or attempt to re-enter either handle.
    let runtime_state = match runtime.state.lock() {
        Ok(state) => state,
        Err(_) => return NexaUpdateStatusV1::LockPoisoned,
    };
    if runtime_identity(runtime.runtime_instance, &runtime_state) != Some(expected_runtime) {
        return NexaUpdateStatusV1::StaleToken;
    }
    let mut state = match store.state.lock() {
        Ok(state) => state,
        Err(_) => return NexaUpdateStatusV1::LockPoisoned,
    };
    if state.store.ensure_ledger_available().is_err() {
        return NexaUpdateStatusV1::StorageFailure;
    }
    let (Some(selected), Some((slot, source))) = (state.selected.as_ref(), active_source(&state))
    else {
        return NexaUpdateStatusV1::StaleToken;
    };
    if !selection_matches(
        expected_selection,
        selected,
        slot,
        source,
        &state.health_tokens,
        expected_runtime,
    ) {
        return NexaUpdateStatusV1::StaleToken;
    }
    action(&mut state, slot, source)
}

/// Observe whether the current selection, exact health attempt, and exact
/// tracked runtime all still match. No filesystem IO, health confirmation,
/// mount claim, or activation is performed. A host must still finish the
/// native mount and use the authoritative health/activation APIs. This result
/// is not a reusable capability: staging/reselection can make it stale.
///
/// # Safety
/// Both handles must be live. The selection and runtime identity must point
/// to readable records for this call and no handle may race destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_validate_mounted_selection_v2(
    store: *mut NexaUpdateStore,
    runtime: *mut NexaRuntime,
    expected_selection: *const NexaUpdateSelectionV1,
    expected_runtime: *const NexaMountedRuntimeIdentityV2,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null()
            || runtime.is_null()
            || expected_selection.is_null()
            || expected_runtime.is_null()
        {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: Caller guarantees valid live handles and readable records.
        let (store, runtime, expected_selection, expected_runtime) = unsafe {
            (
                &*store,
                &*runtime,
                ptr::read_unaligned(expected_selection),
                ptr::read_unaligned(expected_runtime),
            )
        };

        with_current_selection(
            store,
            runtime,
            expected_selection,
            expected_runtime,
            |_, _, _| NexaUpdateStatusV1::Ok,
        )
    })
}

/// A trusted host acknowledges a successful first native mount. Atomically
/// recheck the selected runtime and health attempt and, if pending, complete
/// canonical health promotion before issuing an opaque process-local receipt.
/// The old host path is unchanged. This receipt never authorizes activation.
///
/// # Safety
/// Both handles must remain live. Both expected identity records must be
/// readable; output storage must be writable and may not alias the inputs
/// or handles. The host must serialize actual native mount/unmount events
/// around this call, and only acknowledge a mounted and healthy surface.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_acknowledge_mounted_v2(
    store: *mut NexaUpdateStore,
    runtime: *mut NexaRuntime,
    expected_selection: *const NexaUpdateSelectionV1,
    expected_runtime: *const NexaMountedRuntimeIdentityV2,
    out_receipt: *mut u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if out_receipt.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: Separately writable output is a caller obligation.
        unsafe { ptr::write_unaligned(out_receipt, 0) };
        if store.is_null()
            || runtime.is_null()
            || expected_selection.is_null()
            || expected_runtime.is_null()
        {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: Valid live handles and readable records are caller obligations.
        let (store, runtime, selection, identity) = unsafe {
            (
                &*store,
                &*runtime,
                ptr::read_unaligned(expected_selection),
                ptr::read_unaligned(expected_runtime),
            )
        };
        with_current_selection(
            store,
            runtime,
            selection,
            identity,
            |state, slot, source| {
                if state.mounted_receipts.acknowledged_selection == Some(selection.selection_token)
                {
                    return NexaUpdateStatusV1::StaleToken;
                }
                // Never reuse a receipt number, including across stores in one
                // process, and allocate before any fallible durable promotion.
                let Ok(token) = NEXT_MOUNT_RECEIPT.fetch_update(
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                    |value| value.checked_add(1),
                ) else {
                    return NexaUpdateStatusV1::InvalidCount;
                };
                let committed_slot = if slot == RecoverySlot::Candidate {
                    let Some(attempt) = state.health_tokens.get(&selection.health_token).copied()
                    else {
                        return NexaUpdateStatusV1::StaleToken;
                    };
                    if let Err(error) = state.store.confirm_healthy(attempt) {
                        return map_update_error(&error);
                    }
                    state.health_tokens.remove(&selection.health_token);
                    state.aot_handoffs.clear();
                    RecoverySlot::LastKnownGood
                } else {
                    slot
                };
                state.mounted_receipts.acknowledged_selection = Some(selection.selection_token);
                state.mounted_receipts.current = Some(MountedReceipt {
                    token,
                    runtime: identity,
                    slot: committed_slot,
                    source,
                });
                // SAFETY: Output remains caller-owned and writable as above.
                unsafe { ptr::write_unaligned(out_receipt, token) };
                NexaUpdateStatusV1::Ok
            },
        )
    })
}

/// Read-only check of the receipt against its original live runtime and the
/// current recovery slot. Receipt validity does not prove a future mount
/// remains live; this is not an admission API.
///
/// # Safety
/// Both handles must be live and must not race destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_check_mount_receipt_v2(
    store: *mut NexaUpdateStore,
    runtime: *mut NexaRuntime,
    receipt: u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() || runtime.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The caller guarantees live handles.
        let (store, runtime) = unsafe { (&*store, &*runtime) };
        let runtime_state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        if state.store.ensure_ledger_available().is_err() {
            return NexaUpdateStatusV1::StorageFailure;
        }
        let Some(mounted) = state.mounted_receipts.current.as_ref() else {
            return NexaUpdateStatusV1::StaleToken;
        };
        if mounted.token == receipt
            && runtime_identity(runtime.runtime_instance, &runtime_state) == Some(mounted.runtime)
            && active_source(&state) == Some((mounted.slot, mounted.source))
        {
            NexaUpdateStatusV1::Ok
        } else {
            NexaUpdateStatusV1::StaleToken
        }
    })
}

/// Retire the exact receipt when its trusted owner unmounts. Retiring a
/// missing, old, or foreign receipt cannot clear a newer mounted identity.
///
/// # Safety
/// The store handle must be live and must not race destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_retire_mount_receipt_v2(
    store: *mut NexaUpdateStore,
    receipt: u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The caller guarantees a live handle.
        let store = unsafe { &*store };
        let mut state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        if !state
            .mounted_receipts
            .current
            .as_ref()
            .is_some_and(|mounted| mounted.token == receipt)
        {
            return NexaUpdateStatusV1::StaleToken;
        }
        state.mounted_receipts.invalidate();
        NexaUpdateStatusV1::Ok
    })
}
