//! Optional C ABI for the durable OTA install store.
//!
//! This module is deliberately excluded from pure AOT builds. Every entry
//! point contains Rust panics and copies caller-owned inputs before retaining
//! them. As with the core ABI, readable/writable pointer validity and handle
//! lifetime are caller obligations.

use super::*;
use ed25519_dalek::VerifyingKey;
use nexa_updates::{
    ActivationPolicy, HostPolicy, InstallStore, LiveActivationOutcome, LiveDeferReason, Platform,
    StartupProgram, StartupSelection, TrustedBundleKey, UpdateError,
};
use std::path::PathBuf;

const MAX_CONFIG_SLICE: usize = 1024 * 1024;
const MAX_TRUSTED_KEYS: usize = 256;
const MAX_ALLOWED_CAPABILITIES: usize = 512;
const MAX_RESOURCE_FRAME_BYTES: usize = 256 * 1024 * 1024 + 16 * 1024 * 1024;
const MAX_TUF_ROOT_BYTES: usize = 1024 * 1024;
const MAX_TUF_URL_BYTES: usize = 4096;
const MAX_TUF_TARGET_NAME_BYTES: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NexaUpdateStatusV1 {
    Ok = 0,
    NullArgument = 1,
    InvalidCount = 2,
    InvalidValue = 3,
    InvalidBundle = 4,
    Incompatible = 5,
    UntrustedKey = 6,
    SignatureInvalid = 7,
    CapabilityDenied = 8,
    StorageFailure = 9,
    BufferTooSmall = 10,
    StaleToken = 11,
    PolicyDenied = 12,
    NoCandidate = 13,
    Deferred = 14,
    NoRollbackAvailable = 15,
    LockPoisoned = 16,
    Panic = 255,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaTrustedBundleKeyV1 {
    pub key_id: NexaByteSlice,
    pub public_key: [u8; 32],
    pub valid_from_sequence: u64,
    /// Inclusive revoked-at release sequence, ignored when `has_revoked_at=0`.
    pub revoked_at_sequence: u64,
    pub has_revoked_at: u8,
    pub reserved: [u8; 7],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaAllowedCapabilityV1 {
    pub stable_id: NexaByteSlice,
    pub abi_version: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaUpdateStoreConfigV1 {
    pub struct_size: u32,
    pub version: u32,
    pub private_directory: NexaByteSlice,
    pub embedded_baseline: NexaByteSlice,
    pub baseline_release_sequence: u64,
    /// 0 = default NextLaunch, 1 = Live.
    pub activation_policy: u8,
    /// 1 = iOS, 2 = Android.
    pub platform: u8,
    pub reserved: [u8; 6],
    pub app_id: NexaByteSlice,
    pub channel: NexaByteSlice,
    pub host_id: NexaByteSlice,
    pub vm_abi: u32,
    pub render_contract: u16,
    pub bytecode_major: u16,
    pub bytecode_minor: u16,
    pub reserved_compat: u16,
    pub minimum_release_sequence: u64,
    pub trusted_keys: *const NexaTrustedBundleKeyV1,
    pub trusted_key_count: u32,
    pub allowed_capabilities: *const NexaAllowedCapabilityV1,
    pub allowed_capability_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NexaUpdateSelectionV1 {
    pub selection_token: u64,
    pub release_sequence: u64,
    pub program_size: u64,
    pub resource_frame_size: u64,
    /// 1 = baseline, 2 = last-known-good, 3 = candidate.
    pub slot: u8,
    pub reserved: [u8; 7],
    pub artifact_digest: [u8; 32],
    pub manifest_digest: [u8; 32],
    /// Zero when this selection does not require health confirmation.
    pub health_token: u64,
}

struct UpdateStoreState {
    store: InstallStore,
    root: PathBuf,
    next_token: u64,
    selected: Option<(u64, StartupProgram)>,
    health_tokens: BTreeMap<u64, nexa_updates::HealthAttemptToken>,
    live_tickets: BTreeMap<u64, nexa_updates::LiveActivationTicket>,
}

struct DecodedUpdateConfig {
    root: PathBuf,
    baseline: Vec<u8>,
    baseline_sequence: u64,
    policy: ActivationPolicy,
    keys: Vec<TrustedBundleKey>,
    host: HostPolicy,
}

/// Opaque OTA store handle. It is separate from `NexaRuntime`, making OTA
/// support an opt-in host capability.
#[repr(C)]
pub struct NexaUpdateStore {
    state: Mutex<UpdateStoreState>,
}

fn update_boundary(f: impl FnOnce() -> NexaUpdateStatusV1) -> NexaUpdateStatusV1 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(status) => status,
        Err(_) => NexaUpdateStatusV1::Panic,
    }
}

fn map_update_error(error: &UpdateError) -> NexaUpdateStatusV1 {
    match error {
        UpdateError::Storage(_) => NexaUpdateStatusV1::StorageFailure,
        UpdateError::Incompatible(_) => NexaUpdateStatusV1::Incompatible,
        UpdateError::UntrustedKey | UpdateError::KeyNotValidForSequence => {
            NexaUpdateStatusV1::UntrustedKey
        }
        UpdateError::SignatureInvalid | UpdateError::ThresholdNotMet(_) => {
            NexaUpdateStatusV1::SignatureInvalid
        }
        UpdateError::CapabilityDenied(_) => NexaUpdateStatusV1::CapabilityDenied,
        UpdateError::Rollback(_) => NexaUpdateStatusV1::PolicyDenied,
        UpdateError::Invalid(reason) if reason.contains("no OTA candidate") => {
            NexaUpdateStatusV1::NoCandidate
        }
        UpdateError::Invalid(reason) if reason.contains("rollback is available") => {
            NexaUpdateStatusV1::NoRollbackAvailable
        }
        UpdateError::Invalid(reason)
            if reason.contains("NextLaunch policy")
                || reason.contains("does not permit Live")
                || reason.contains("already active")
                || reason.contains("not greater than retained releases") =>
        {
            NexaUpdateStatusV1::PolicyDenied
        }
        UpdateError::Invalid(reason) if reason.contains("stale") => NexaUpdateStatusV1::StaleToken,
        UpdateError::Invalid(_) => NexaUpdateStatusV1::InvalidValue,
        UpdateError::Truncated(_)
        | UpdateError::Limit(_)
        | UpdateError::DigestMismatch(_)
        | UpdateError::Expired(_)
        | UpdateError::Tuf(_)
        | UpdateError::PortableProgram(_) => NexaUpdateStatusV1::InvalidBundle,
    }
}

unsafe fn copy_slice_with_limit(
    slice: NexaByteSlice,
    label: &'static str,
    limit: usize,
) -> Result<Vec<u8>, NexaUpdateStatusV1> {
    let length = slice.length as usize;
    if length > limit {
        return Err(NexaUpdateStatusV1::InvalidCount);
    }
    if length > 0 && slice.data.is_null() {
        return Err(NexaUpdateStatusV1::NullArgument);
    }
    if length == 0 {
        if label == "private directory"
            || label == "app ID"
            || label == "channel"
            || label == "host ID"
        {
            return Err(NexaUpdateStatusV1::InvalidValue);
        }
        return Ok(Vec::new());
    }
    // SAFETY: The caller guarantees readability for each nonempty slice.
    Ok(unsafe { std::slice::from_raw_parts(slice.data, length) }.to_vec())
}

unsafe fn copy_text(
    slice: NexaByteSlice,
    label: &'static str,
) -> Result<String, NexaUpdateStatusV1> {
    unsafe { copy_text_with_limit(slice, label, MAX_CONFIG_SLICE) }
}

unsafe fn copy_text_with_limit(
    slice: NexaByteSlice,
    label: &'static str,
    limit: usize,
) -> Result<String, NexaUpdateStatusV1> {
    let bytes = unsafe { copy_slice_with_limit(slice, label, limit) }?;
    let text = String::from_utf8(bytes).map_err(|_| NexaUpdateStatusV1::InvalidValue)?;
    if text.is_empty()
        || text
            .bytes()
            .any(|byte| byte == 0 || byte.is_ascii_control())
    {
        return Err(NexaUpdateStatusV1::InvalidValue);
    }
    Ok(text)
}

/// Test-only transport override for loopback HTTPS coverage. This static and
/// its setter exist only in `cfg(test)` builds; production staging always
/// uses the platform-root `DefaultTransport` inside `nexa-updates`.
#[cfg(test)]
static TEST_TUF_TRANSPORT: Mutex<Option<Box<dyn tough::Transport>>> = Mutex::new(None);

#[cfg(test)]
fn set_test_tuf_transport(transport: Option<Box<dyn tough::Transport>>) {
    if let Ok(mut slot) = TEST_TUF_TRANSPORT.lock() {
        *slot = transport;
    }
}

#[cfg(test)]
fn test_tuf_transport() -> Option<Box<dyn tough::Transport>> {
    TEST_TUF_TRANSPORT.lock().ok().and_then(|slot| slot.clone())
}

/// Forwards `Transport` for a boxed trait object so the test override can be
/// handed to the generic `verify_tuf_bundle_target_with_transport`.
#[cfg(test)]
#[derive(Clone)]
struct BoxedTransport(Box<dyn tough::Transport>);

#[cfg(test)]
impl std::fmt::Debug for BoxedTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
#[tough::async_trait]
impl tough::Transport for BoxedTransport {
    async fn fetch(&self, url: url::Url) -> Result<tough::TransportStream, tough::TransportError> {
        self.0.fetch(url).await
    }
}

async fn fetch_tuf_bundle(
    trusted_root: &[u8],
    metadata_url: url::Url,
    targets_url: url::Url,
    datastore: PathBuf,
    target_name: &str,
) -> Result<Vec<u8>, UpdateError> {
    #[cfg(test)]
    if let Some(transport) = test_tuf_transport() {
        return nexa_updates::verify_tuf_bundle_target_with_transport(
            trusted_root,
            metadata_url,
            targets_url,
            datastore,
            target_name,
            BoxedTransport(transport),
        )
        .await;
    }
    nexa_updates::verify_tuf_bundle_target(
        trusted_root,
        metadata_url,
        targets_url,
        datastore,
        target_name,
    )
    .await
}

fn tuf_runtime() -> Result<&'static tokio::runtime::Runtime, ()> {
    static RUNTIME: std::sync::OnceLock<Option<tokio::runtime::Runtime>> =
        std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
        .ok_or(())
}

unsafe fn copy_array<T: Copy>(
    pointer: *const T,
    count: u32,
    limit: usize,
) -> Result<Vec<T>, NexaUpdateStatusV1> {
    let count = count as usize;
    if count > limit {
        return Err(NexaUpdateStatusV1::InvalidCount);
    }
    if count > 0 && pointer.is_null() {
        return Err(NexaUpdateStatusV1::NullArgument);
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    // SAFETY: The caller supplies an aligned readable array of `count` records.
    Ok(unsafe { std::slice::from_raw_parts(pointer, count) }.to_vec())
}

unsafe fn decode_config(
    config_pointer: *const NexaUpdateStoreConfigV1,
) -> Result<DecodedUpdateConfig, NexaUpdateStatusV1> {
    if config_pointer.is_null() {
        return Err(NexaUpdateStatusV1::NullArgument);
    }
    // SAFETY: The caller guarantees a readable config record. Unaligned reads
    // make the boundary robust to packed foreign-language allocations.
    let config = unsafe { ptr::read_unaligned(config_pointer) };
    if config.version != 1 || config.struct_size as usize != size_of::<NexaUpdateStoreConfigV1>() {
        return Err(NexaUpdateStatusV1::InvalidValue);
    }
    if config.reserved != [0; 6] || config.reserved_compat != 0 {
        return Err(NexaUpdateStatusV1::InvalidValue);
    }
    let private_directory = unsafe { copy_text(config.private_directory, "private directory") }?;
    let baseline = unsafe {
        copy_slice_with_limit(
            config.embedded_baseline,
            "baseline",
            nexa_program::MAX_PROGRAM_BYTES,
        )
    }?;
    if baseline.is_empty() || config.baseline_release_sequence == 0 {
        return Err(NexaUpdateStatusV1::InvalidValue);
    }
    let policy = match config.activation_policy {
        0 => ActivationPolicy::NextLaunch,
        1 => ActivationPolicy::Live,
        _ => return Err(NexaUpdateStatusV1::InvalidValue),
    };
    let platform = match config.platform {
        1 => Platform::Ios,
        2 => Platform::Android,
        _ => return Err(NexaUpdateStatusV1::InvalidValue),
    };
    let app_id = unsafe { copy_text(config.app_id, "app ID") }?;
    let channel = unsafe { copy_text(config.channel, "channel") }?;
    let host_id = unsafe { copy_text(config.host_id, "host ID") }?;

    let raw_keys = unsafe {
        copy_array(
            config.trusted_keys,
            config.trusted_key_count,
            MAX_TRUSTED_KEYS,
        )
    }?;
    let mut trusted_keys = Vec::with_capacity(raw_keys.len());
    let mut key_ids = BTreeSet::new();
    for raw in raw_keys {
        if raw.has_revoked_at > 1 || raw.reserved != [0; 7] || raw.valid_from_sequence == 0 {
            return Err(NexaUpdateStatusV1::InvalidValue);
        }
        let id = unsafe { copy_text(raw.key_id, "key ID") }?;
        if !key_ids.insert(id.clone()) {
            return Err(NexaUpdateStatusV1::InvalidValue);
        }
        let key = VerifyingKey::from_bytes(&raw.public_key)
            .map_err(|_| NexaUpdateStatusV1::InvalidValue)?;
        let revoked_at_sequence = if raw.has_revoked_at == 0 {
            if raw.revoked_at_sequence != 0 {
                return Err(NexaUpdateStatusV1::InvalidValue);
            }
            None
        } else {
            Some(raw.revoked_at_sequence)
        };
        trusted_keys.push(TrustedBundleKey {
            id,
            key,
            valid_from_sequence: raw.valid_from_sequence,
            revoked_at_sequence,
        });
    }

    let raw_capabilities = unsafe {
        copy_array(
            config.allowed_capabilities,
            config.allowed_capability_count,
            MAX_ALLOWED_CAPABILITIES,
        )
    }?;
    let mut allowed_capabilities = BTreeMap::new();
    for raw in raw_capabilities {
        if raw.reserved != 0 || raw.abi_version == 0 {
            return Err(NexaUpdateStatusV1::InvalidValue);
        }
        let id = unsafe { copy_text(raw.stable_id, "capability ID") }?;
        if allowed_capabilities.insert(id, raw.abi_version).is_some() {
            return Err(NexaUpdateStatusV1::InvalidValue);
        }
    }
    let host = HostPolicy {
        app_id,
        platform,
        channel,
        runtime: nexa_updates::RuntimeCompatibility {
            host_id,
            platform,
            vm_abi: config.vm_abi,
            render_contract: config.render_contract,
            bytecode_major: config.bytecode_major,
            bytecode_minor: config.bytecode_minor,
        },
        minimum_release_sequence: config.minimum_release_sequence,
        allowed_capabilities,
    };
    Ok(DecodedUpdateConfig {
        root: PathBuf::from(private_directory),
        baseline,
        baseline_sequence: config.baseline_release_sequence,
        policy,
        keys: trusted_keys,
        host,
    })
}

fn open_or_initialize(
    root: PathBuf,
    baseline: Vec<u8>,
    baseline_sequence: u64,
    policy: ActivationPolicy,
    keys: Vec<TrustedBundleKey>,
    host: HostPolicy,
) -> Result<InstallStore, UpdateError> {
    match InstallStore::open(
        &root,
        baseline_sequence,
        &baseline,
        keys.clone(),
        host.clone(),
    ) {
        Ok(store) => Ok(store),
        Err(_) => match InstallStore::initialize(
            &root,
            baseline_sequence,
            &baseline,
            policy,
            keys.clone(),
            host.clone(),
        ) {
            Ok(store) => Ok(store),
            Err(_) => InstallStore::open(&root, baseline_sequence, &baseline, keys, host),
        },
    }
}

fn alloc_tokens(state: &mut UpdateStoreState, count: u64) -> Result<u64, NexaUpdateStatusV1> {
    let first = state.next_token;
    if first == 0 {
        return Err(NexaUpdateStatusV1::PolicyDenied);
    }
    state.next_token = first
        .checked_add(count)
        .ok_or(NexaUpdateStatusV1::PolicyDenied)?;
    Ok(first)
}

fn encode_resource_frame(
    resources: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, NexaUpdateStatusV1> {
    let mut encoded_size = 16usize;
    for (id, bytes) in resources {
        let id_length = u16::try_from(id.len()).map_err(|_| NexaUpdateStatusV1::InvalidBundle)?;
        let _ = id_length;
        encoded_size = encoded_size
            .checked_add(44)
            .and_then(|size| size.checked_add(id.len()))
            .and_then(|size| size.checked_add(bytes.len()))
            .ok_or(NexaUpdateStatusV1::InvalidBundle)?;
        if id.is_empty() || id.bytes().any(|byte| byte == 0) {
            return Err(NexaUpdateStatusV1::InvalidBundle);
        }
    }
    if encoded_size > MAX_RESOURCE_FRAME_BYTES || resources.len() > u32::MAX as usize {
        return Err(NexaUpdateStatusV1::InvalidBundle);
    }
    let mut output = Vec::with_capacity(encoded_size);
    output.extend_from_slice(b"NXRS");
    output.extend_from_slice(&1u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&(resources.len() as u32).to_le_bytes());
    output.extend_from_slice(&(encoded_size as u32).to_le_bytes());
    for (id, bytes) in resources {
        let id_length = u16::try_from(id.len()).map_err(|_| NexaUpdateStatusV1::InvalidBundle)?;
        output.extend_from_slice(&id_length.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        output.extend_from_slice(&nexa_updates::Sha256Digest::of(bytes).0);
        output.extend_from_slice(id.as_bytes());
        output.extend_from_slice(bytes);
    }
    Ok(output)
}

fn selection_slot(selection: Option<StartupSelection>) -> u8 {
    match selection {
        Some(StartupSelection::Baseline(_)) => 1,
        Some(StartupSelection::LastKnownGood(_)) => 2,
        Some(StartupSelection::CandidateNeedsHealth(_)) => 3,
        None => 3,
    }
}

fn selection_record(
    program: &StartupProgram,
    selection_token: u64,
    health_token: u64,
) -> Result<NexaUpdateSelectionV1, NexaUpdateStatusV1> {
    let resources = encode_resource_frame(&program.resources)?;
    Ok(NexaUpdateSelectionV1 {
        selection_token,
        release_sequence: program.release_sequence,
        program_size: program.program_bytes.len() as u64,
        resource_frame_size: resources.len() as u64,
        slot: selection_slot(program.selection),
        reserved: [0; 7],
        artifact_digest: program.artifact_digest.0,
        manifest_digest: program.manifest_digest.0,
        health_token,
    })
}

fn copy_artifact(
    program: &StartupProgram,
    output_program: *mut u8,
    program_capacity: u64,
    required_program: *mut u64,
    output_resources: *mut u8,
    resources_capacity: u64,
    required_resources: *mut u64,
) -> NexaUpdateStatusV1 {
    if required_program.is_null() || required_resources.is_null() {
        return NexaUpdateStatusV1::NullArgument;
    }
    let resources = match encode_resource_frame(&program.resources) {
        Ok(resources) => resources,
        Err(status) => return status,
    };
    let program_length = program.program_bytes.len() as u64;
    let resource_length = resources.len() as u64;
    if buffers_overlap(
        required_program.cast(),
        std::mem::size_of::<u64>() as u64,
        required_resources.cast(),
        std::mem::size_of::<u64>() as u64,
    ) || buffers_overlap(
        required_program.cast(),
        std::mem::size_of::<u64>() as u64,
        required_resources.cast(),
        std::mem::size_of::<u64>() as u64,
    ) || buffers_overlap(
        required_program.cast(),
        std::mem::size_of::<u64>() as u64,
        output_program,
        program_length,
    ) || buffers_overlap(
        required_program.cast(),
        std::mem::size_of::<u64>() as u64,
        output_resources,
        resource_length,
    ) || buffers_overlap(
        required_resources.cast(),
        std::mem::size_of::<u64>() as u64,
        output_program,
        program_length,
    ) || buffers_overlap(
        required_resources.cast(),
        std::mem::size_of::<u64>() as u64,
        output_resources,
        resource_length,
    ) {
        return NexaUpdateStatusV1::InvalidValue;
    }
    // SAFETY: Required-size pointers are writable caller-owned outputs.
    unsafe {
        ptr::write_unaligned(required_program, program_length);
        ptr::write_unaligned(required_resources, resource_length);
    }
    if program_capacity < program_length || resources_capacity < resource_length {
        return NexaUpdateStatusV1::BufferTooSmall;
    }
    if (program_length > 0 && output_program.is_null())
        || (resource_length > 0 && output_resources.is_null())
    {
        return NexaUpdateStatusV1::NullArgument;
    }
    // Capacities originate as u64 but each wire artifact is bounded below
    // 2^32 by the bundle and resource format limits.
    if program_length > u32::MAX as u64 || resource_length > u32::MAX as u64 {
        return NexaUpdateStatusV1::InvalidBundle;
    }
    if buffers_overlap(
        output_program,
        program_length,
        output_resources,
        resource_length,
    ) {
        return NexaUpdateStatusV1::InvalidValue;
    }
    // SAFETY: Output buffer validity for the provided capacities is a caller
    // obligation. No output is copied before both capacities are sufficient.
    unsafe {
        ptr::copy_nonoverlapping(
            program.program_bytes.as_ptr(),
            output_program,
            program_length as usize,
        );
        ptr::copy_nonoverlapping(
            resources.as_ptr(),
            output_resources,
            resource_length as usize,
        );
    }
    NexaUpdateStatusV1::Ok
}

fn buffers_overlap(left: *const u8, left_length: u64, right: *const u8, right_length: u64) -> bool {
    if left_length == 0 || right_length == 0 {
        return false;
    }
    let left_start = left as usize;
    let right_start = right as usize;
    let Some(left_end) = left_start.checked_add(left_length as usize) else {
        return true;
    };
    let Some(right_end) = right_start.checked_add(right_length as usize) else {
        return true;
    };
    left_start < right_end && right_start < left_end
}

/// Opens the app-private store or initializes it around the embedded baseline.
///
/// # Safety
/// `config` and `out_store` must refer to readable/writable caller storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_open_v1(
    config: *const NexaUpdateStoreConfigV1,
    out_store: *mut *mut NexaUpdateStore,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if out_store.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: Writable pointer storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_store, ptr::null_mut()) };
        let config = match unsafe { decode_config(config) } {
            Ok(config) => config,
            Err(status) => return status,
        };
        let store = match open_or_initialize(
            config.root.clone(),
            config.baseline,
            config.baseline_sequence,
            config.policy,
            config.keys,
            config.host,
        ) {
            Ok(store) => store,
            Err(error) => return map_update_error(&error),
        };
        let handle = Box::new(NexaUpdateStore {
            state: Mutex::new(UpdateStoreState {
                store,
                root: config.root,
                next_token: 1,
                selected: None,
                health_tokens: BTreeMap::new(),
                live_tickets: BTreeMap::new(),
            }),
        });
        // SAFETY: Writable pointer storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_store, Box::into_raw(handle)) };
        NexaUpdateStatusV1::Ok
    })
}

/// Destroys one store handle. No call may race with destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_destroy_v1(store: *mut NexaUpdateStore) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !store.is_null() {
            // SAFETY: The handle must have been returned by `open` and may be
            // destroyed exactly once after all other calls have completed.
            drop(unsafe { Box::from_raw(store) });
        }
    }));
}

/// Verifies and stages a complete signed OTA bundle before changing the store.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_stage_bundle_v1(
    store: *mut NexaUpdateStore,
    bundle: *const u8,
    bundle_length: u32,
    out_release_sequence: *mut u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null()
            || out_release_sequence.is_null()
            || (bundle_length > 0 && bundle.is_null())
        {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The caller supplied writable output storage.
        unsafe { ptr::write_unaligned(out_release_sequence, 0) };
        if bundle_length as usize > nexa_updates::MAX_BUNDLE_ARTIFACT_BYTES {
            return NexaUpdateStatusV1::InvalidCount;
        }
        // SAFETY: The handle is live and pointers obey this function's ABI.
        let store = unsafe { &*store };
        let bytes = if bundle_length == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(bundle, bundle_length as usize) }
        };
        let mut state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let outcome = match state.store.stage_bundle(bytes) {
            Ok(outcome) => outcome,
            Err(error) => return map_update_error(&error),
        };
        let sequence = match outcome {
            nexa_updates::RecoveryOutcome::CandidateStaged(program) => program.release_sequence,
            _ => return NexaUpdateStatusV1::InvalidBundle,
        };
        state.selected = None;
        state.health_tokens.clear();
        state.live_tickets.clear();
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_release_sequence, sequence) };
        NexaUpdateStatusV1::Ok
    })
}

/// Fetches, verifies, and stages one TUF target. This call performs blocking
/// repository I/O; native hosts must invoke it away from UI/main threads.
/// All inputs are copied and parsed before network access and no caller pointer
/// is retained. The TUF rollback datastore is kept under the store's private
/// directory.
///
/// # Safety
/// `store`, all non-empty slices, and `out_release_sequence` must refer to live
/// storage for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_stage_tuf_target_v1(
    store: *mut NexaUpdateStore,
    trusted_root: NexaByteSlice,
    metadata_url: NexaByteSlice,
    targets_url: NexaByteSlice,
    target_name: NexaByteSlice,
    out_release_sequence: *mut u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() || out_release_sequence.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_release_sequence, 0) };

        let trusted_root = match unsafe {
            copy_slice_with_limit(trusted_root, "TUF trusted root", MAX_TUF_ROOT_BYTES)
        } {
            Ok(value) if !value.is_empty() => value,
            Ok(_) => return NexaUpdateStatusV1::InvalidValue,
            Err(status) => return status,
        };
        let metadata_url = match unsafe {
            copy_text_with_limit(metadata_url, "TUF metadata URL", MAX_TUF_URL_BYTES)
        } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let targets_url = match unsafe {
            copy_text_with_limit(targets_url, "TUF targets URL", MAX_TUF_URL_BYTES)
        } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let target_name = match unsafe {
            copy_text_with_limit(target_name, "TUF target name", MAX_TUF_TARGET_NAME_BYTES)
        } {
            Ok(value) => value,
            Err(status) => return status,
        };
        let metadata_url = match url::Url::parse(&metadata_url) {
            Ok(value) if matches!(value.scheme(), "https" | "file") => value,
            _ => return NexaUpdateStatusV1::InvalidValue,
        };
        let targets_url = match url::Url::parse(&targets_url) {
            Ok(value) if matches!(value.scheme(), "https" | "file") => value,
            _ => return NexaUpdateStatusV1::InvalidValue,
        };

        // SAFETY: The handle is live and calls on it may not race with destroy.
        let store_handle = unsafe { &*store };
        let mut state = match store_handle.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let tuf_datastore = state.root.join("tuf-metadata");
        if std::fs::create_dir_all(&tuf_datastore).is_err() {
            return NexaUpdateStatusV1::StorageFailure;
        }

        let runtime = match tuf_runtime() {
            Ok(runtime) => runtime,
            Err(_) => return NexaUpdateStatusV1::StorageFailure,
        };
        let bundle = match runtime.block_on(fetch_tuf_bundle(
            &trusted_root,
            metadata_url,
            targets_url,
            tuf_datastore,
            &target_name,
        )) {
            Ok(bytes) => bytes,
            Err(error) => return map_update_error(&error),
        };
        // TUF authenticates the target bytes; InstallStore independently
        // checks the signed bundle, host policy, compatibility, and rollback.
        let outcome = match state.store.stage_bundle(&bundle) {
            Ok(outcome) => outcome,
            Err(error) => return map_update_error(&error),
        };
        let sequence = match outcome {
            nexa_updates::RecoveryOutcome::CandidateStaged(program) => program.release_sequence,
            _ => return NexaUpdateStatusV1::InvalidBundle,
        };
        state.selected = None;
        state.health_tokens.clear();
        state.live_tickets.clear();
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_release_sequence, sequence) };
        NexaUpdateStatusV1::Ok
    })
}

/// Persists and returns the startup selection before native rendering begins.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_select_startup_v1(
    store: *mut NexaUpdateStore,
    out_selection: *mut NexaUpdateSelectionV1,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() || out_selection.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: Output storage is a writable caller-owned record.
        unsafe { ptr::write_unaligned(out_selection, NexaUpdateSelectionV1::default()) };
        // SAFETY: The handle is live and output storage is writable.
        let store = unsafe { &*store };
        let mut state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let first = match alloc_tokens(&mut state, 2) {
            Ok(first) => first,
            Err(status) => return status,
        };
        state.selected = None;
        state.health_tokens.clear();
        let selected = match state.store.select_for_startup() {
            Ok(selected) => selected,
            Err(error) => return map_update_error(&error),
        };
        let health_token = if let Some(attempt) = selected.health_attempt {
            state.health_tokens.insert(first + 1, attempt);
            first + 1
        } else {
            0
        };
        let record = match selection_record(&selected, first, health_token) {
            Ok(record) => record,
            Err(status) => return status,
        };
        state.selected = Some((first, selected));
        // SAFETY: Output storage is a writable caller-owned record.
        unsafe { ptr::write_unaligned(out_selection, record) };
        NexaUpdateStatusV1::Ok
    })
}

/// Size-query/copies the exact selection identified by `selection_token`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_copy_selected_v1(
    store: *mut NexaUpdateStore,
    selection_token: u64,
    program_output: *mut u8,
    program_capacity: u64,
    required_program: *mut u64,
    resource_output: *mut u8,
    resource_capacity: u64,
    required_resources: *mut u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The handle is live and output pointers obey the ABI.
        let store = unsafe { &*store };
        let state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let Some((token, program)) = state.selected.as_ref() else {
            return NexaUpdateStatusV1::StaleToken;
        };
        if *token != selection_token {
            return NexaUpdateStatusV1::StaleToken;
        }
        copy_artifact(
            program,
            program_output,
            program_capacity,
            required_program,
            resource_output,
            resource_capacity,
            required_resources,
        )
    })
}

/// Size-query/copies the current verified candidate without selecting it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_copy_candidate_v1(
    store: *mut NexaUpdateStore,
    program_output: *mut u8,
    program_capacity: u64,
    required_program: *mut u64,
    resource_output: *mut u8,
    resource_capacity: u64,
    required_resources: *mut u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The handle is live and output pointers obey the ABI.
        let store = unsafe { &*store };
        let state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let candidate = match state.store.verified_candidate() {
            Ok(candidate) => candidate,
            Err(error) => return map_update_error(&error),
        };
        copy_artifact(
            &candidate,
            program_output,
            program_capacity,
            required_program,
            resource_output,
            resource_capacity,
            required_resources,
        )
    })
}

/// Confirms only the active, attempt-scoped health token returned by selection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_confirm_healthy_v1(
    store: *mut NexaUpdateStore,
    health_token: u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The handle is live.
        let store = unsafe { &*store };
        let mut state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let Some(attempt) = state.health_tokens.get(&health_token).copied() else {
            return NexaUpdateStatusV1::StaleToken;
        };
        match state.store.confirm_healthy(attempt) {
            Ok(_) => {
                state.health_tokens.remove(&health_token);
                NexaUpdateStatusV1::Ok
            }
            Err(error) => map_update_error(&error),
        }
    })
}

/// Reports an active native runtime failure and advances the recovery ledger.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_report_active_failure_v1(
    store: *mut NexaUpdateStore,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The handle is live.
        let store = unsafe { &*store };
        let mut state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        match state.store.report_active_failure() {
            Ok(_) => {
                state.selected = None;
                state.health_tokens.clear();
                state.live_tickets.clear();
                NexaUpdateStatusV1::Ok
            }
            Err(error) => map_update_error(&error),
        }
    })
}

/// Moves the active recovery position back one tier.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_rollback_v1(
    store: *mut NexaUpdateStore,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The handle is live.
        let store = unsafe { &*store };
        let mut state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        match state.store.rollback() {
            Ok(_) => {
                state.selected = None;
                state.health_tokens.clear();
                state.live_tickets.clear();
                NexaUpdateStatusV1::Ok
            }
            Err(error) => map_update_error(&error),
        }
    })
}

/// Prepares a policy-checked Live transition. Defer reason 0 means safe; 1–6
/// map to `LiveDeferReason` in declaration order. A deferred result returns 14.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_prepare_live_v1(
    store: *mut NexaUpdateStore,
    defer_reason: u8,
    out_ticket: *mut u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() || out_ticket.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: The handle is live and output storage is writable.
        unsafe { ptr::write_unaligned(out_ticket, 0) };
        let store = unsafe { &*store };
        let reason = match defer_reason {
            0 => None,
            1 => Some(LiveDeferReason::UnsafeTransactionBoundary),
            2 => Some(LiveDeferReason::NonInterruptibleOperation),
            3 => Some(LiveDeferReason::IncompatibleContinuation),
            4 => Some(LiveDeferReason::IncompatibleState),
            5 => Some(LiveDeferReason::NativeTransitionInProgress),
            6 => Some(LiveDeferReason::PersistentMigrationNotRollbackSafe),
            _ => return NexaUpdateStatusV1::InvalidValue,
        };
        let mut state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let token = match alloc_tokens(&mut state, 1) {
            Ok(token) => token,
            Err(status) => return status,
        };
        state.live_tickets.clear();
        match state.store.prepare_live(reason) {
            Ok(LiveActivationOutcome::Prepared(ticket)) => {
                state.live_tickets.insert(token, ticket);
                // SAFETY: Writable output storage is a caller obligation.
                unsafe { ptr::write_unaligned(out_ticket, token) };
                NexaUpdateStatusV1::Ok
            }
            Ok(LiveActivationOutcome::Deferred { .. }) => NexaUpdateStatusV1::Deferred,
            Err(error) => map_update_error(&error),
        }
    })
}

/// Commits a single-use native Live swap ticket and returns its health token.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_update_store_commit_live_v1(
    store: *mut NexaUpdateStore,
    ticket: u64,
    out_health_token: *mut u64,
) -> NexaUpdateStatusV1 {
    update_boundary(|| {
        if store.is_null() || out_health_token.is_null() {
            return NexaUpdateStatusV1::NullArgument;
        }
        // SAFETY: Output storage is writable.
        unsafe { ptr::write_unaligned(out_health_token, 0) };
        // SAFETY: The handle is live.
        let store = unsafe { &*store };
        let mut state = match store.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaUpdateStatusV1::LockPoisoned,
        };
        let Some(live_ticket) = state.live_tickets.get(&ticket).copied() else {
            return NexaUpdateStatusV1::StaleToken;
        };
        let health_token = match alloc_tokens(&mut state, 1) {
            Ok(token) => token,
            Err(status) => return status,
        };
        let committed = match state.store.commit_live(live_ticket) {
            Ok(committed) => committed,
            Err(error) => {
                state.live_tickets.remove(&ticket);
                return map_update_error(&error);
            }
        };
        state.live_tickets.remove(&ticket);
        state.selected = None;
        state.health_tokens.clear();
        state
            .health_tokens
            .insert(health_token, committed.health_attempt);
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_health_token, health_token) };
        NexaUpdateStatusV1::Ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_program::{Manifest, StateSchema, TypesAndConstants};
    use nexa_testkit::TempDir;

    fn baseline() -> Vec<u8> {
        PortableProgram {
            manifest: Manifest {
                app_identity: "ffi.ota-test".into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: Vec::new(),
            },
            types_and_constants: TypesAndConstants {
                types: Vec::new(),
                constants: Vec::new(),
            },
            state_schema: StateSchema {
                slots: Vec::new(),
                bindings: Vec::new(),
            },
            templates: Vec::new(),
            functions: Vec::new(),
            capabilities: Vec::new(),
            resources: Vec::new(),
            source_map: None,
            extensions: Vec::new(),
        }
        .encode()
        .expect("valid baseline .nxb")
    }

    fn byte_slice(bytes: &[u8]) -> NexaByteSlice {
        NexaByteSlice {
            data: bytes.as_ptr(),
            length: bytes.len() as u32,
        }
    }

    fn config(directory: &[u8], baseline: &[u8]) -> NexaUpdateStoreConfigV1 {
        NexaUpdateStoreConfigV1 {
            struct_size: size_of::<NexaUpdateStoreConfigV1>() as u32,
            version: 1,
            private_directory: byte_slice(directory),
            embedded_baseline: byte_slice(baseline),
            baseline_release_sequence: 1,
            activation_policy: 0,
            platform: 1,
            reserved: [0; 6],
            app_id: byte_slice(b"ffi.ota-test"),
            channel: byte_slice(b"production"),
            host_id: byte_slice(b"ios.test"),
            vm_abi: 1,
            render_contract: 1,
            bytecode_major: nexa_program::FORMAT_MAJOR,
            bytecode_minor: nexa_program::FORMAT_MINOR,
            reserved_compat: 0,
            minimum_release_sequence: 0,
            trusted_keys: ptr::null(),
            trusted_key_count: 0,
            allowed_capabilities: ptr::null(),
            allowed_capability_count: 0,
        }
    }

    fn signed_bundle(
        program: &[u8],
        key: &ed25519_dalek::SigningKey,
        activation: ActivationPolicy,
    ) -> Vec<u8> {
        signed_bundle_with(program, key, activation, 2, BTreeMap::new())
    }

    fn signed_bundle_with(
        program: &[u8],
        key: &ed25519_dalek::SigningKey,
        activation: ActivationPolicy,
        release_sequence: u64,
        resources: BTreeMap<String, Vec<u8>>,
    ) -> Vec<u8> {
        let decoded = PortableProgram::decode(program).expect("baseline program decodes");
        let sections = decoded
            .manifest
            .section_digests
            .iter()
            .map(|section| nexa_updates::SectionDigest {
                kind: section.kind,
                sha256: nexa_updates::Sha256Digest(section.sha256),
            })
            .collect();
        let manifest = nexa_updates::BundleManifest {
            schema_version: nexa_updates::BundleManifest::SCHEMA_VERSION,
            app_id: "ffi.ota-test".into(),
            platform: Platform::Ios,
            channel: "production".into(),
            runtime: nexa_updates::RuntimeCompatibility {
                host_id: "ios.test".into(),
                platform: Platform::Ios,
                vm_abi: 1,
                render_contract: 1,
                bytecode_major: nexa_program::FORMAT_MAJOR,
                bytecode_minor: nexa_program::FORMAT_MINOR,
            },
            release_sequence,
            activation,
            program: nexa_updates::ArtifactDigest {
                size: program.len() as u64,
                sha256: nexa_updates::Sha256Digest::of(program),
            },
            sections,
            resources: resources
                .iter()
                .map(|(id, bytes)| nexa_updates::ResourceDigest {
                    id: id.clone(),
                    size: bytes.len() as u64,
                    sha256: nexa_updates::Sha256Digest::of(bytes),
                })
                .collect(),
            required_capabilities: Vec::new(),
        };
        nexa_updates::BundleArtifact {
            signed_manifest: nexa_updates::sign_bundle_manifest("test-key", manifest, key)
                .expect("bundle manifest signs"),
            program_bytes: program.to_vec(),
            resources,
        }
        .encode()
        .expect("signed bundle encodes")
    }

    #[test]
    fn baseline_selection_uses_atomic_two_buffer_copy_and_stales_old_token() {
        let directory = TempDir::new("nexa-ota-ffi");
        let directory_bytes = directory
            .path()
            .to_str()
            .expect("UTF-8 temp path")
            .as_bytes();
        let baseline = baseline();
        let config = config(directory_bytes, &baseline);
        let mut store = ptr::null_mut();
        assert_eq!(
            unsafe { nexa_update_store_open_v1(&config, &mut store) },
            NexaUpdateStatusV1::Ok
        );
        assert!(!store.is_null());

        let mut selection = NexaUpdateSelectionV1::default();
        assert_eq!(
            unsafe { nexa_update_store_select_startup_v1(store, &mut selection) },
            NexaUpdateStatusV1::Ok
        );
        assert_eq!(selection.slot, 1);
        assert_eq!(selection.release_sequence, 1);
        assert_eq!(selection.health_token, 0);
        let mut required_program = 0u64;
        let mut required_resources = 0u64;

        let invalid_bundle = [0xff];
        let mut staged_sequence = 42u64;
        assert_eq!(
            unsafe {
                nexa_update_store_stage_bundle_v1(
                    store,
                    invalid_bundle.as_ptr(),
                    invalid_bundle.len() as u32,
                    &mut staged_sequence,
                )
            },
            NexaUpdateStatusV1::InvalidBundle
        );
        assert_eq!(staged_sequence, 0);
        assert_eq!(
            unsafe {
                nexa_update_store_copy_candidate_v1(
                    store,
                    ptr::null_mut(),
                    0,
                    &mut required_program,
                    ptr::null_mut(),
                    0,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::NoCandidate
        );

        assert_eq!(
            unsafe {
                nexa_update_store_copy_selected_v1(
                    store,
                    selection.selection_token,
                    ptr::null_mut(),
                    0,
                    &mut required_program,
                    ptr::null_mut(),
                    0,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::BufferTooSmall
        );
        assert_eq!(required_program as usize, baseline.len());
        assert_eq!(required_resources, 16);

        let mut program = vec![0xa5; required_program as usize];
        let mut resources = vec![0x5a; required_resources as usize];
        assert_eq!(
            unsafe {
                nexa_update_store_copy_selected_v1(
                    store,
                    selection.selection_token,
                    program.as_mut_ptr(),
                    program.len() as u64,
                    &mut required_program,
                    resources.as_mut_ptr(),
                    (resources.len() - 1) as u64,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::BufferTooSmall
        );
        assert!(program.iter().all(|byte| *byte == 0xa5));
        assert!(resources.iter().all(|byte| *byte == 0x5a));

        assert_eq!(
            unsafe {
                nexa_update_store_copy_selected_v1(
                    store,
                    selection.selection_token,
                    program.as_mut_ptr(),
                    program.len() as u64,
                    &mut required_program,
                    resources.as_mut_ptr(),
                    resources.len() as u64,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::Ok
        );
        assert_eq!(program, baseline);
        assert_eq!(&resources[..4], b"NXRS");
        assert_eq!(&resources[8..12], &0u32.to_le_bytes());

        let mut next_selection = NexaUpdateSelectionV1::default();
        assert_eq!(
            unsafe { nexa_update_store_select_startup_v1(store, &mut next_selection) },
            NexaUpdateStatusV1::Ok
        );
        assert_eq!(
            unsafe {
                nexa_update_store_copy_selected_v1(
                    store,
                    selection.selection_token,
                    ptr::null_mut(),
                    0,
                    &mut required_program,
                    ptr::null_mut(),
                    0,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::StaleToken
        );
        unsafe { nexa_update_store_destroy_v1(store) };
    }

    #[test]
    fn tuf_target_is_verified_before_bundle_staging_and_failure_keeps_candidate_empty() {
        let directory = TempDir::new("nexa-ota-ffi-tuf");
        let directory_bytes = directory.path().to_str().unwrap().as_bytes();
        let baseline = baseline();
        let config = config(directory_bytes, &baseline);
        let mut store = ptr::null_mut();
        assert_eq!(
            unsafe { nexa_update_store_open_v1(&config, &mut store) },
            NexaUpdateStatusV1::Ok
        );

        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexa-updates/tests/data/consistent-snapshots");
        let trusted_root = std::fs::read(repo.join("metadata/1.root.json")).unwrap();
        let metadata_url = url::Url::from_directory_path(repo.join("metadata"))
            .unwrap()
            .to_string();
        let targets_url = url::Url::from_directory_path(repo.join("targets"))
            .unwrap()
            .to_string();
        let direct_datastore = directory.path().join("direct-tuf-check");
        std::fs::create_dir_all(&direct_datastore).unwrap();
        let verified_target = tuf_runtime()
            .unwrap()
            .block_on(nexa_updates::verify_tuf_bundle_target(
                &trusted_root,
                url::Url::parse(&metadata_url).unwrap(),
                url::Url::parse(&targets_url).unwrap(),
                direct_datastore,
                "data1.txt",
            ))
            .unwrap();
        assert_eq!(verified_target, b"123\n456\n789\n0\n");
        let target_name = b"data1.txt";
        let metadata_bytes = metadata_url.as_bytes();
        let targets_bytes = targets_url.as_bytes();
        let mut sequence = 99u64;

        // The TUF repository and target digest are valid, so the fetch reaches
        // bundle verification. The fixture target is text rather than a Nexa
        // signed bundle and must therefore fail closed without staging.
        assert_eq!(
            unsafe {
                nexa_update_store_stage_tuf_target_v1(
                    store,
                    byte_slice(&trusted_root),
                    byte_slice(metadata_bytes),
                    byte_slice(targets_bytes),
                    byte_slice(target_name),
                    &mut sequence,
                )
            },
            NexaUpdateStatusV1::InvalidValue
        );
        assert_eq!(sequence, 0);
        let mut required_program = 0u64;
        let mut required_resources = 0u64;
        assert_eq!(
            unsafe {
                nexa_update_store_copy_candidate_v1(
                    store,
                    ptr::null_mut(),
                    0,
                    &mut required_program,
                    ptr::null_mut(),
                    0,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::NoCandidate
        );

        // Disallowed schemes are rejected before creating a candidate or
        // attempting a network request.
        let http_url = b"http://127.0.0.1/metadata";
        assert_eq!(
            unsafe {
                nexa_update_store_stage_tuf_target_v1(
                    store,
                    byte_slice(&trusted_root),
                    byte_slice(http_url),
                    byte_slice(targets_bytes),
                    byte_slice(target_name),
                    &mut sequence,
                )
            },
            NexaUpdateStatusV1::InvalidValue
        );
        assert_eq!(sequence, 0);
        unsafe { nexa_update_store_destroy_v1(store) };
    }

    #[test]
    fn signed_local_tuf_target_stages_through_c_abi_and_bad_target_keeps_ledger_unchanged() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexa-cli/tests/data/tuf-publish");
        let trusted_root = std::fs::read(root.join("root.json")).unwrap();
        let role_key = root.join("role-key.pem");
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let trusted_key = NexaTrustedBundleKeyV1 {
            key_id: byte_slice(b"test-key"),
            public_key: *signing_key.verifying_key().as_bytes(),
            valid_from_sequence: 1,
            revoked_at_sequence: 0,
            has_revoked_at: 0,
            reserved: [0; 7],
        };

        let temp = TempDir::new("nexa-ota-ffi-local-tuf-signed");
        let program = baseline();
        let bundle_path = temp.path().join("bundle.nxota");
        std::fs::write(
            &bundle_path,
            signed_bundle(&program, &signing_key, ActivationPolicy::NextLaunch),
        )
        .unwrap();

        let publish = |repository: &std::path::Path| {
            tuf_runtime()
                .unwrap()
                .block_on(nexa_updates::publish_tuf_bundle(
                    &bundle_path,
                    root.join("root.json"),
                    repository,
                    &role_key,
                    &role_key,
                    &role_key,
                    "3000-01-01T00:00:00Z",
                ))
                .unwrap();
        };

        // Successful path: local repository signatures and target digest are
        // verified by nexa-updates, then the native ABI stages the signed
        // Nexa bundle through InstallStore.
        let valid_repository = temp.path().join("valid-repository");
        publish(&valid_repository);
        let valid_directory = temp.path().join("valid-store");
        let valid_directory_bytes = valid_directory.to_str().unwrap().as_bytes();
        let mut valid_config = config(valid_directory_bytes, &program);
        valid_config.trusted_keys = &trusted_key;
        valid_config.trusted_key_count = 1;
        let mut valid_store = ptr::null_mut();
        assert_eq!(
            unsafe { nexa_update_store_open_v1(&valid_config, &mut valid_store) },
            NexaUpdateStatusV1::Ok
        );
        let metadata_url = url::Url::from_directory_path(valid_repository.join("metadata"))
            .unwrap()
            .to_string();
        let targets_url = url::Url::from_directory_path(valid_repository.join("targets"))
            .unwrap()
            .to_string();
        let mut sequence = 0;
        assert_eq!(
            unsafe {
                nexa_update_store_stage_tuf_target_v1(
                    valid_store,
                    byte_slice(&trusted_root),
                    byte_slice(metadata_url.as_bytes()),
                    byte_slice(targets_url.as_bytes()),
                    byte_slice(b"bundle.nxota"),
                    &mut sequence,
                )
            },
            NexaUpdateStatusV1::Ok
        );
        assert_eq!(sequence, 2);
        let mut required_program = 0u64;
        let mut required_resources = 0u64;
        assert_eq!(
            unsafe {
                nexa_update_store_copy_candidate_v1(
                    valid_store,
                    ptr::null_mut(),
                    0,
                    &mut required_program,
                    ptr::null_mut(),
                    0,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::BufferTooSmall
        );
        assert_eq!(required_program as usize, program.len());
        unsafe { nexa_update_store_destroy_v1(valid_store) };

        // Re-publish a clean repository then mutate the target bytes without
        // changing signed metadata. Verification must reject before staging,
        // and the persistent candidate ledger remains empty.
        let bad_repository = temp.path().join("bad-repository");
        publish(&bad_repository);
        let target_path = std::fs::read_dir(bad_repository.join("targets"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut target_bytes = std::fs::read(&target_path).unwrap();
        target_bytes[0] ^= 0x80;
        std::fs::write(target_path, target_bytes).unwrap();
        let bad_directory = temp.path().join("bad-store");
        let bad_directory_bytes = bad_directory.to_str().unwrap().as_bytes();
        let mut bad_config = config(bad_directory_bytes, &program);
        bad_config.trusted_keys = &trusted_key;
        bad_config.trusted_key_count = 1;
        let mut bad_store = ptr::null_mut();
        assert_eq!(
            unsafe { nexa_update_store_open_v1(&bad_config, &mut bad_store) },
            NexaUpdateStatusV1::Ok
        );
        let bad_metadata_url = url::Url::from_directory_path(bad_repository.join("metadata"))
            .unwrap()
            .to_string();
        let bad_targets_url = url::Url::from_directory_path(bad_repository.join("targets"))
            .unwrap()
            .to_string();
        sequence = 99;
        assert_eq!(
            unsafe {
                nexa_update_store_stage_tuf_target_v1(
                    bad_store,
                    byte_slice(&trusted_root),
                    byte_slice(bad_metadata_url.as_bytes()),
                    byte_slice(bad_targets_url.as_bytes()),
                    byte_slice(b"bundle.nxota"),
                    &mut sequence,
                )
            },
            NexaUpdateStatusV1::InvalidBundle
        );
        assert_eq!(sequence, 0);
        required_program = 0;
        required_resources = 0;
        assert_eq!(
            unsafe {
                nexa_update_store_copy_candidate_v1(
                    bad_store,
                    ptr::null_mut(),
                    0,
                    &mut required_program,
                    ptr::null_mut(),
                    0,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::NoCandidate
        );
        unsafe { nexa_update_store_destroy_v1(bad_store) };
    }

    #[test]
    fn resource_frame_is_sorted_and_contains_content_digest() {
        let mut resources = BTreeMap::new();
        resources.insert("resource-2".to_owned(), b"two".to_vec());
        resources.insert("resource-10".to_owned(), b"ten".to_vec());
        let frame = encode_resource_frame(&resources).expect("bounded resource frame");
        assert_eq!(&frame[..4], b"NXRS");
        assert_eq!(u32::from_le_bytes(frame[8..12].try_into().unwrap()), 2);
        assert_eq!(
            u32::from_le_bytes(frame[12..16].try_into().unwrap()) as usize,
            frame.len()
        );
        assert_eq!(u16::from_le_bytes(frame[16..18].try_into().unwrap()), 11);
        assert_eq!(&frame[60..71], b"resource-10");
        assert_eq!(&frame[71..74], b"ten");
        assert_eq!(&frame[28..60], &nexa_updates::Sha256Digest::of(b"ten").0);
    }

    #[test]
    fn signed_live_bundle_requires_safe_prepare_and_health_confirmation() {
        let directory = TempDir::new("nexa-ota-live-ffi");
        let directory_bytes = directory
            .path()
            .to_str()
            .expect("UTF-8 temp path")
            .as_bytes();
        let program = baseline();
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let key_id = b"test-key";
        let trusted_key = NexaTrustedBundleKeyV1 {
            key_id: byte_slice(key_id),
            public_key: signing_key.verifying_key().to_bytes(),
            valid_from_sequence: 1,
            revoked_at_sequence: 0,
            has_revoked_at: 0,
            reserved: [0; 7],
        };
        let bundle = signed_bundle(&program, &signing_key, ActivationPolicy::Live);
        let mut config = config(directory_bytes, &program);
        config.activation_policy = 1;
        config.trusted_keys = &trusted_key;
        config.trusted_key_count = 1;

        let mut store = ptr::null_mut();
        assert_eq!(
            unsafe { nexa_update_store_open_v1(&config, &mut store) },
            NexaUpdateStatusV1::Ok
        );
        let mut release_sequence = 0;
        assert_eq!(
            unsafe {
                nexa_update_store_stage_bundle_v1(
                    store,
                    bundle.as_ptr(),
                    bundle.len() as u32,
                    &mut release_sequence,
                )
            },
            NexaUpdateStatusV1::Ok
        );
        assert_eq!(release_sequence, 2);

        let mut ticket = 99u64;
        assert_eq!(
            unsafe { nexa_update_store_prepare_live_v1(store, 2, &mut ticket) },
            NexaUpdateStatusV1::Deferred
        );
        assert_eq!(ticket, 0);
        assert_eq!(
            unsafe { nexa_update_store_prepare_live_v1(store, 0, &mut ticket) },
            NexaUpdateStatusV1::Ok
        );
        assert_ne!(ticket, 0);
        let mut health_token = 0;
        assert_eq!(
            unsafe { nexa_update_store_commit_live_v1(store, ticket, &mut health_token) },
            NexaUpdateStatusV1::Ok
        );
        assert_ne!(health_token, 0);
        let committed_health_token = health_token;
        let mut stale_health_token = 99u64;
        assert_eq!(
            unsafe { nexa_update_store_commit_live_v1(store, ticket, &mut stale_health_token) },
            NexaUpdateStatusV1::StaleToken
        );
        assert_eq!(
            unsafe { nexa_update_store_confirm_healthy_v1(store, committed_health_token) },
            NexaUpdateStatusV1::Ok
        );
        assert_eq!(
            unsafe { nexa_update_store_confirm_healthy_v1(store, committed_health_token) },
            NexaUpdateStatusV1::StaleToken
        );
        assert_eq!(
            unsafe { nexa_update_store_rollback_v1(store) },
            NexaUpdateStatusV1::Ok
        );

        let mut selection = NexaUpdateSelectionV1::default();
        assert_eq!(
            unsafe { nexa_update_store_select_startup_v1(store, &mut selection) },
            NexaUpdateStatusV1::Ok
        );
        assert_eq!(selection.slot, 1);
        assert_eq!(selection.release_sequence, 1);
        unsafe { nexa_update_store_destroy_v1(store) };
    }

    fn gc_artifact_path(
        root: &std::path::Path,
        digest: nexa_updates::Sha256Digest,
    ) -> std::path::PathBuf {
        let hex: String = digest.0.iter().map(|byte| format!("{byte:02x}")).collect();
        root.join("artifacts").join(format!("{hex}.bin"))
    }

    fn gc_artifacts_bytes(root: &std::path::Path) -> u64 {
        fn walk(path: &std::path::Path) -> u64 {
            let metadata = std::fs::symlink_metadata(path).expect("measurement path exists");
            if metadata.file_type().is_dir() {
                std::fs::read_dir(path)
                    .expect("measurement dir readable")
                    .map(|entry| walk(&entry.expect("measurement entry").path()))
                    .sum()
            } else {
                metadata.len()
            }
        }
        walk(&root.join("artifacts"))
    }

    /// Physical GC through the C ABI only: stage/select/confirm/reopen via
    /// `nexa_update_store_*_v1`, with on-disk assertions on `artifacts/`.
    /// No GC-specific export exists; internal InstallStore collection runs
    /// at the same lifecycle transitions as the Rust API.
    #[test]
    fn garbage_collection_through_c_abi_prunes_abandoned_candidates() {
        let directory = TempDir::new("nexa-ota-ffi-gc");
        let root = directory.path().to_path_buf();
        let directory_bytes = root.to_str().expect("UTF-8 temp path").as_bytes();
        let program = baseline();
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let trusted_key = NexaTrustedBundleKeyV1 {
            key_id: byte_slice(b"test-key"),
            public_key: *signing_key.verifying_key().as_bytes(),
            valid_from_sequence: 1,
            revoked_at_sequence: 0,
            has_revoked_at: 0,
            reserved: [0; 7],
        };
        let mut config = config(directory_bytes, &program);
        config.trusted_keys = &trusted_key;
        config.trusted_key_count = 1;

        let baseline_path = gc_artifact_path(&root, nexa_updates::Sha256Digest::of(&program));
        let open_store = |config: &NexaUpdateStoreConfigV1| {
            let mut store = ptr::null_mut();
            assert_eq!(
                unsafe { nexa_update_store_open_v1(config, &mut store) },
                NexaUpdateStatusV1::Ok
            );
            assert!(!store.is_null());
            store
        };
        let stage = |store: *mut NexaUpdateStore, bundle: &[u8]| {
            let mut sequence = 0u64;
            assert_eq!(
                unsafe {
                    nexa_update_store_stage_bundle_v1(
                        store,
                        bundle.as_ptr(),
                        bundle.len() as u32,
                        &mut sequence,
                    )
                },
                NexaUpdateStatusV1::Ok
            );
            sequence
        };
        let select = |store: *mut NexaUpdateStore| {
            let mut selection = NexaUpdateSelectionV1::default();
            assert_eq!(
                unsafe { nexa_update_store_select_startup_v1(store, &mut selection) },
                NexaUpdateStatusV1::Ok
            );
            selection
        };

        let mut store = open_store(&config);
        assert!(baseline_path.is_file(), "baseline artifact stored");

        // Promotion via confirm_healthy: the promoted artifact and baseline
        // survive; a planted orphan directory is physically pruned.
        let bundle2 = signed_bundle_with(
            &program,
            &signing_key,
            ActivationPolicy::NextLaunch,
            2,
            BTreeMap::from([("assets/a.bin".to_owned(), vec![0xA2; 4096])]),
        );
        let path2 = gc_artifact_path(&root, nexa_updates::Sha256Digest::of(&bundle2));
        assert_eq!(stage(store, &bundle2), 2);
        assert!(path2.is_file(), "staged candidate stored");
        let selection = select(store);
        assert_eq!(selection.slot, 3);
        assert_ne!(selection.health_token, 0);
        let orphan_dir = root.join("artifacts/planted-orphan-dir");
        std::fs::create_dir_all(&orphan_dir).unwrap();
        std::fs::write(orphan_dir.join("inner.bin"), vec![0xEE; 1024]).unwrap();
        assert_eq!(
            unsafe { nexa_update_store_confirm_healthy_v1(store, selection.health_token) },
            NexaUpdateStatusV1::Ok
        );
        assert!(
            !orphan_dir.exists(),
            "confirm_healthy GC prunes planted orphans"
        );
        assert!(path2.is_file(), "promoted LKG artifact retained");
        assert!(baseline_path.is_file());

        // Second promotion replaces seq2 as LKG: its file is reclaimed and
        // the artifact area shrinks by exactly its length.
        let bundle3 = signed_bundle_with(
            &program,
            &signing_key,
            ActivationPolicy::NextLaunch,
            3,
            BTreeMap::from([("assets/a.bin".to_owned(), vec![0xA3; 4096])]),
        );
        let path3 = gc_artifact_path(&root, nexa_updates::Sha256Digest::of(&bundle3));
        assert_eq!(stage(store, &bundle3), 3);
        let selection3 = select(store);
        assert_eq!(selection3.slot, 3);
        let bytes_before = gc_artifacts_bytes(&root);
        let len2 = std::fs::metadata(&path2).unwrap().len();
        assert_eq!(
            unsafe { nexa_update_store_confirm_healthy_v1(store, selection3.health_token) },
            NexaUpdateStatusV1::Ok
        );
        assert!(!path2.exists(), "replaced LKG artifact pruned on promotion");
        assert!(path3.is_file(), "new LKG artifact retained");
        assert!(baseline_path.is_file());
        assert_eq!(bytes_before - gc_artifacts_bytes(&root), len2);

        // Unresolved candidate: select, destroy without confirming, reopen.
        // The reopen fallback must physically prune the candidate artifact.
        let bundle4 = signed_bundle_with(
            &program,
            &signing_key,
            ActivationPolicy::NextLaunch,
            4,
            BTreeMap::from([("assets/a.bin".to_owned(), vec![0xA4; 4096])]),
        );
        let path4 = gc_artifact_path(&root, nexa_updates::Sha256Digest::of(&bundle4));
        assert_eq!(stage(store, &bundle4), 4);
        let selection4 = select(store);
        assert_eq!(selection4.slot, 3);
        assert!(path4.is_file());
        unsafe { nexa_update_store_destroy_v1(store) };

        store = open_store(&config);
        assert!(!path4.exists(), "reopen fallback prunes rejected candidate");
        assert!(path3.is_file(), "LKG retained after fallback");
        assert!(baseline_path.is_file(), "baseline retained after fallback");
        let fallback = select(store);
        assert_eq!(fallback.slot, 2, "fallback selects last-known-good");
        assert_eq!(fallback.release_sequence, 3);

        // Rollback of a staged candidate prunes its artifact via the ABI.
        assert_eq!(stage(store, &bundle4), 4);
        assert!(path4.is_file(), "re-staged candidate stored again");
        assert_eq!(
            unsafe { nexa_update_store_rollback_v1(store) },
            NexaUpdateStatusV1::Ok
        );
        assert!(!path4.exists(), "rollback prunes abandoned candidate");
        assert!(path3.is_file());
        assert!(baseline_path.is_file());

        // report_active_failure of an active candidate prunes it as well.
        assert_eq!(stage(store, &bundle4), 4);
        let selection4 = select(store);
        assert_eq!(selection4.slot, 3);
        assert!(path4.is_file());
        assert_eq!(
            unsafe { nexa_update_store_report_active_failure_v1(store) },
            NexaUpdateStatusV1::Ok
        );
        assert!(
            !path4.exists(),
            "report_active_failure prunes failed candidate"
        );
        assert!(path3.is_file(), "LKG retained after failure report");
        assert!(baseline_path.is_file());
        let fallback = select(store);
        assert_eq!(fallback.slot, 2);
        assert_eq!(fallback.release_sequence, 3);

        unsafe { nexa_update_store_destroy_v1(store) };
    }

    #[test]
    fn open_null_outputs_and_invalid_records_return_status_without_panicking() {
        let mut store = ptr::NonNull::<NexaUpdateStore>::dangling().as_ptr();
        assert_eq!(
            unsafe { nexa_update_store_open_v1(ptr::null(), &mut store) },
            NexaUpdateStatusV1::NullArgument
        );
        assert!(store.is_null());
        assert_eq!(
            update_boundary(|| panic!("contained update boundary")),
            NexaUpdateStatusV1::Panic
        );
    }

    // -- Loopback HTTPS coverage -------------------------------------------
    //
    // The repository is served by a real TLS server on 127.0.0.1 with an
    // rcgen self-signed certificate. Staging succeeds only while the
    // `cfg(test)` transport override trusts that certificate; the production
    // transport and a wrong-host name must stage nothing.

    fn loopback_cert(subject_alt_names: &[&str]) -> (Vec<u8>, Vec<u8>) {
        let key_pair = rcgen::KeyPair::generate().expect("generate test key pair");
        let params = rcgen::CertificateParams::new(
            subject_alt_names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>(),
        )
        .expect("test certificate params");
        let cert = params
            .self_signed(&key_pair)
            .expect("self-sign test certificate");
        (cert.der().to_vec(), key_pair.serialize_der())
    }

    #[allow(deprecated)]
    fn loopback_tls_provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
        std::sync::Arc::new(rustls::crypto::ring::default_provider())
    }

    fn loopback_header_end(bytes: &[u8]) -> Option<usize> {
        bytes.windows(4).position(|window| window == b"\r\n\r\n")
    }

    fn loopback_content_length(header: &[u8]) -> Option<usize> {
        String::from_utf8_lossy(header).lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
    }

    #[derive(Clone)]
    struct LoopbackHttpsTransport {
        config: std::sync::Arc<rustls::ClientConfig>,
    }

    impl std::fmt::Debug for LoopbackHttpsTransport {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("LoopbackHttpsTransport")
        }
    }

    impl LoopbackHttpsTransport {
        fn trusting(cert_der: &[u8]) -> Self {
            let mut roots = rustls::RootCertStore::empty();
            roots
                .add(rustls::pki_types::CertificateDer::from(cert_der.to_vec()))
                .expect("add test root");
            let mut config = rustls::ClientConfig::builder_with_provider(loopback_tls_provider())
                .with_safe_default_protocol_versions()
                .expect("client TLS versions")
                .with_root_certificates(roots)
                .with_no_client_auth();
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            Self {
                config: std::sync::Arc::new(config),
            }
        }
    }

    fn loopback_transport_error(
        kind: tough::TransportErrorKind,
        url: &url::Url,
        message: impl Into<Box<dyn std::error::Error + Send + Sync>>,
    ) -> tough::TransportError {
        tough::TransportError::new_with_cause(kind, url.to_string(), message.into())
    }

    #[tough::async_trait]
    impl tough::Transport for LoopbackHttpsTransport {
        async fn fetch(
            &self,
            url: url::Url,
        ) -> Result<tough::TransportStream, tough::TransportError> {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let config = self.config.clone();
            async move {
                // The override is process-wide in test builds; delegate
                // file:// fetches to the filesystem transport so parallel
                // tests using local repositories are unaffected.
                if url.scheme() == "file" {
                    return tough::DefaultTransport::new().fetch(url).await;
                }
                if url.scheme() != "https" {
                    return Err(loopback_transport_error(
                        tough::TransportErrorKind::UnsupportedUrlScheme,
                        &url,
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "loopback transport is HTTPS only",
                        ),
                    ));
                }
                let host = url
                    .host_str()
                    .ok_or_else(|| {
                        loopback_transport_error(
                            tough::TransportErrorKind::Other,
                            &url,
                            std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing host"),
                        )
                    })?
                    .to_owned();
                let port = url.port().unwrap_or(443);
                let server_name = match host.parse::<std::net::IpAddr>() {
                    Ok(address) => rustls::pki_types::ServerName::IpAddress(address.into()),
                    Err(_) => rustls::pki_types::ServerName::DnsName(
                        rustls::pki_types::DnsName::try_from(host.clone()).map_err(|error| {
                            loopback_transport_error(tough::TransportErrorKind::Other, &url, error)
                        })?,
                    ),
                };
                let stream = tokio::net::TcpStream::connect((host.as_str(), port))
                    .await
                    .map_err(|error| {
                        loopback_transport_error(tough::TransportErrorKind::Other, &url, error)
                    })?;
                let connector = tokio_rustls::TlsConnector::from(config);
                let mut tls = connector
                    .connect(server_name, stream)
                    .await
                    .map_err(|error| {
                        loopback_transport_error(tough::TransportErrorKind::Other, &url, error)
                    })?;
                let path = if url.path().is_empty() {
                    "/".to_owned()
                } else {
                    url.path().to_owned()
                };
                let request = format!(
                    "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
                );
                tls.write_all(request.as_bytes()).await.map_err(|error| {
                    loopback_transport_error(tough::TransportErrorKind::Other, &url, error)
                })?;
                let mut raw = Vec::new();
                let mut chunk = [0u8; 8192];
                loop {
                    let count = tls.read(&mut chunk).await.map_err(|error| {
                        loopback_transport_error(tough::TransportErrorKind::Other, &url, error)
                    })?;
                    if count == 0 {
                        break;
                    }
                    raw.extend_from_slice(&chunk[..count]);
                    if let Some(header_end) = loopback_header_end(&raw) {
                        if let Some(length) = loopback_content_length(&raw[..header_end]) {
                            if raw.len() >= header_end + 4 + length {
                                break;
                            }
                        }
                    }
                }
                let header_end = loopback_header_end(&raw).ok_or_else(|| {
                    loopback_transport_error(
                        tough::TransportErrorKind::Other,
                        &url,
                        std::io::Error::new(std::io::ErrorKind::InvalidData, "truncated response"),
                    )
                })?;
                let header = String::from_utf8_lossy(&raw[..header_end]).into_owned();
                let status = header
                    .split_whitespace()
                    .nth(1)
                    .and_then(|value| value.parse::<u16>().ok())
                    .ok_or_else(|| {
                        loopback_transport_error(
                            tough::TransportErrorKind::Other,
                            &url,
                            std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "missing HTTP status",
                            ),
                        )
                    })?;
                match status {
                    200 => {
                        let body = raw[header_end + 4..].to_vec();
                        let length =
                            loopback_content_length(&raw[..header_end]).unwrap_or(body.len());
                        let body = body[..length.min(body.len())].to_vec();
                        Ok(Box::pin(futures::stream::once(async move {
                            Ok::<tough::Bytes, tough::TransportError>(tough::Bytes::from(body))
                        })) as tough::TransportStream)
                    }
                    403 | 404 | 410 => Err(loopback_transport_error(
                        tough::TransportErrorKind::FileNotFound,
                        &url,
                        std::io::Error::new(std::io::ErrorKind::NotFound, "loopback miss"),
                    )),
                    _ => Err(loopback_transport_error(
                        tough::TransportErrorKind::Other,
                        &url,
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "unexpected HTTP status",
                        ),
                    )),
                }
            }
            .await
        }
    }

    fn start_https_server(
        repo: std::path::PathBuf,
        cert_der: Vec<u8>,
        key_der: Vec<u8>,
    ) -> (
        u16,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<()>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread_stop = stop.clone();
        let (port_sender, port_receiver) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("server runtime");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("bind loopback TLS server");
                let _ = port_sender.send(listener.local_addr().expect("loopback addr").port());
                let mut config =
                    rustls::ServerConfig::builder_with_provider(loopback_tls_provider())
                        .with_safe_default_protocol_versions()
                        .expect("server TLS versions")
                        .with_no_client_auth()
                        .with_single_cert(
                            vec![rustls::pki_types::CertificateDer::from(cert_der)],
                            rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.into()),
                        )
                        .expect("server certificate");
                config.alpn_protocols = vec![b"http/1.1".to_vec()];
                let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config));
                while !thread_stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let accepted = tokio::time::timeout(
                        std::time::Duration::from_millis(50),
                        listener.accept(),
                    )
                    .await;
                    let Ok(Ok((stream, _))) = accepted else {
                        continue;
                    };
                    let Ok(mut tls) = acceptor.accept(stream).await else {
                        continue;
                    };
                    let mut request = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let mut served = false;
                    while loopback_header_end(&request).is_none() && request.len() <= 64 * 1024 {
                        match tls.read(&mut chunk).await {
                            Ok(0) | Err(_) => break,
                            Ok(count) => request.extend_from_slice(&chunk[..count]),
                        }
                    }
                    let header = String::from_utf8_lossy(&request).into_owned();
                    let path = header.split_whitespace().nth(1).unwrap_or("/");
                    let relative = path.trim_start_matches('/');
                    let response = if relative.contains("..") {
                        b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n".to_vec()
                    } else {
                        match tokio::fs::read(repo.join(relative)).await {
                            Ok(bytes) => {
                                let mut out = format!(
                                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n",
                                    bytes.len()
                                )
                                .into_bytes();
                                out.extend_from_slice(&bytes);
                                out
                            }
                            Err(_) => {
                                b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_vec()
                            }
                        }
                    };
                    if tls.write_all(&response).await.is_ok() {
                        served = true;
                    }
                    let _ = tls.flush().await;
                    let _ = served;
                }
            });
        });
        let port = port_receiver
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("loopback server port");
        (port, stop, handle)
    }

    #[test]
    fn https_loopback_tuf_target_stages_and_tls_failures_stage_nothing() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexa-cli/tests/data/tuf-publish");
        let trusted_root = std::fs::read(fixture.join("root.json")).unwrap();
        let role_key = fixture.join("role-key.pem");
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let trusted_key = NexaTrustedBundleKeyV1 {
            key_id: byte_slice(b"test-key"),
            public_key: *signing_key.verifying_key().as_bytes(),
            valid_from_sequence: 1,
            revoked_at_sequence: 0,
            has_revoked_at: 0,
            reserved: [0; 7],
        };

        let temp = TempDir::new("nexa-ota-ffi-https-tuf");
        let program = baseline();
        let bundle_path = temp.path().join("bundle.nxota");
        std::fs::write(
            &bundle_path,
            signed_bundle(&program, &signing_key, ActivationPolicy::NextLaunch),
        )
        .unwrap();
        let repository = temp.path().join("repository");
        tuf_runtime()
            .unwrap()
            .block_on(nexa_updates::publish_tuf_bundle(
                &bundle_path,
                fixture.join("root.json"),
                &repository,
                &role_key,
                &role_key,
                &role_key,
                "3000-01-01T00:00:00Z",
            ))
            .unwrap();

        let (cert_der, key_der) = loopback_cert(&["127.0.0.1"]);
        let (port, stop, server_thread) = start_https_server(repository, cert_der.clone(), key_der);

        let open_store = |name: &str| {
            let directory = temp.path().join(name);
            let directory_bytes = directory.to_str().unwrap().as_bytes().to_vec();
            let mut store_config = config(&directory_bytes, &program);
            store_config.trusted_keys = &trusted_key;
            store_config.trusted_key_count = 1;
            let mut store = ptr::null_mut();
            assert_eq!(
                unsafe { nexa_update_store_open_v1(&store_config, &mut store) },
                NexaUpdateStatusV1::Ok
            );
            store
        };
        let stage = |store: *mut NexaUpdateStore, host: &str| {
            let metadata_url = format!("https://{host}:{port}/metadata/");
            let targets_url = format!("https://{host}:{port}/targets/");
            let mut sequence = 99u64;
            let status = unsafe {
                nexa_update_store_stage_tuf_target_v1(
                    store,
                    byte_slice(&trusted_root),
                    byte_slice(metadata_url.as_bytes()),
                    byte_slice(targets_url.as_bytes()),
                    byte_slice(b"bundle.nxota"),
                    &mut sequence,
                )
            };
            (status, sequence)
        };
        let candidate_status = |store: *mut NexaUpdateStore| {
            let mut required_program = 0u64;
            let mut required_resources = 0u64;
            unsafe {
                nexa_update_store_copy_candidate_v1(
                    store,
                    ptr::null_mut(),
                    0,
                    &mut required_program,
                    ptr::null_mut(),
                    0,
                    &mut required_resources,
                )
            }
        };

        // Trusting the loopback test certificate only: target bytes are
        // TUF-verified (SHA-256) and the Ed25519-signed bundle is staged.
        set_test_tuf_transport(Some(
            Box::new(LoopbackHttpsTransport::trusting(&cert_der)) as Box<dyn tough::Transport>
        ));
        let valid_store = open_store("valid-store");
        let (status, sequence) = stage(valid_store, "127.0.0.1");
        set_test_tuf_transport(None);
        assert_eq!(status, NexaUpdateStatusV1::Ok);
        assert_eq!(sequence, 2);
        let mut required_program = 0u64;
        let mut required_resources = 0u64;
        assert_eq!(
            unsafe {
                nexa_update_store_copy_candidate_v1(
                    valid_store,
                    ptr::null_mut(),
                    0,
                    &mut required_program,
                    ptr::null_mut(),
                    0,
                    &mut required_resources,
                )
            },
            NexaUpdateStatusV1::BufferTooSmall
        );
        assert_eq!(required_program as usize, program.len());
        unsafe { nexa_update_store_destroy_v1(valid_store) };

        // Production transport (platform roots) rejects the self-signed
        // certificate and stages nothing.
        let prod_store = open_store("production-store");
        let (status, sequence) = stage(prod_store, "127.0.0.1");
        assert_ne!(status, NexaUpdateStatusV1::Ok, "untrusted cert must fail");
        assert_eq!(sequence, 0);
        assert_eq!(
            candidate_status(prod_store),
            NexaUpdateStatusV1::NoCandidate
        );
        unsafe { nexa_update_store_destroy_v1(prod_store) };

        // A certificate valid only for 127.0.0.1 does not authenticate the
        // localhost name.
        set_test_tuf_transport(Some(
            Box::new(LoopbackHttpsTransport::trusting(&cert_der)) as Box<dyn tough::Transport>
        ));
        let wrong_store = open_store("wrong-host-store");
        let (status, sequence) = stage(wrong_store, "localhost");
        set_test_tuf_transport(None);
        assert_ne!(status, NexaUpdateStatusV1::Ok, "wrong host must fail");
        assert_eq!(sequence, 0);
        assert_eq!(
            candidate_status(wrong_store),
            NexaUpdateStatusV1::NoCandidate
        );
        unsafe { nexa_update_store_destroy_v1(wrong_store) };

        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = server_thread.join();
    }
}
