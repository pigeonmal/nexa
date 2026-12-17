#![deny(unsafe_op_in_unsafe_fn)]

//! Version 1 of the Nexa Rust/native runtime boundary.
//!
//! C callers must provide live, readable pointers for the duration of each
//! call. The crate copies every accepted string and byte slice before commit;
//! it never stores a caller-owned pointer.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use nexa_program::{Declaration, DeclarationId, DeltaApplyError, PortableProgram, ProgramDelta};
use nexa_vm::{
    AsyncEffect, AsyncOutcome, AsyncTask, CapabilityHost, CapabilitySignature, Value,
    VerifiedProgram, VmLimits, VmState,
};

mod core_capabilities;
mod live_deferral;
pub use live_deferral::nexa_runtime_arbitrate_live_deferral_v1;

#[cfg(feature = "ota-store")]
mod ota_store_ffi;

// Empty unless an explicit trusted baseline was supplied when compiling the
// host archive. Incoming programs cannot add or replace a registration.
const HOST_NATIVE_FUNCTIONS: &[nexa_vm::NativeFunction] =
    include!(concat!(env!("OUT_DIR"), "/native_registry.rs"));

fn verify_host_program(
    program: PortableProgram,
    host: &impl CapabilityHost,
    functions: &[nexa_vm::NativeFunction],
) -> Result<VerifiedProgram, nexa_vm::VmError> {
    let verified =
        VerifiedProgram::verify_with_native_functions(program, VmLimits::default(), functions)?;
    verified.validate_capability_signatures(host)?;
    Ok(verified)
}

#[cfg(test)]
thread_local! {
    static NATIVE_TEST_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "../native_fixture.rs"]
mod native_fixture;

#[cfg(test)]
#[test]
fn generated_native_host_rejects_changed_baseline() {
    use nexa_bytecode::{Constant, FunctionId};
    const FIXTURE: &[nexa_vm::NativeFunction] =
        include!(concat!(env!("OUT_DIR"), "/native_registry_test.rs"));
    let grants = BTreeMap::new();
    let mut host = RegistryCapabilityHost::new(&grants);
    let mut program = native_fixture::program();
    let id = FunctionId(79);
    let native = verify_host_program(program.clone(), &host, FIXTURE).unwrap();
    let portable = verify_host_program(program.clone(), &host, &[]).unwrap();
    assert!(native.native_function_enabled(id));
    assert!(!portable.native_function_enabled(id));
    for n in [i32::MIN, -1, 0, 9, i32::MAX] {
        let args = [Value::I32(n)];
        let expected = Some(Value::I32(n.wrapping_mul(2)));
        assert_eq!((FIXTURE[0].invoke)(&args), expected);
        for vm in [&native, &portable] {
            assert_eq!(
                vm.execute(id, &args, &mut VmState::new(), &mut host)
                    .unwrap(),
                expected
            );
        }
    }
    assert_eq!((FIXTURE[0].invoke)(&[]), None);
    assert_eq!((FIXTURE[0].invoke)(&[Value::I64(5)]), None);
    program.types_and_constants.constants[0] = Constant::I32(3);
    let updated = verify_host_program(program, &host, FIXTURE).unwrap();
    assert!(!updated.native_function_enabled(id));
    assert_eq!(
        updated
            .execute(id, &[Value::I32(5)], &mut VmState::new(), &mut host)
            .unwrap(),
        Some(Value::I32(15))
    );
}

#[cfg(test)]
#[test]
fn generated_native_host_ffi_rebinds() {
    use nexa_bytecode::{Constant, FunctionId};
    let mut runtime = NexaRuntime::new(0);
    let mut program = native_fixture::program();
    let id = FunctionId(79);
    let opt_in = HOST_NATIVE_FUNCTIONS.iter().any(|entry| {
        entry.id == id
            && entry.fingerprint == program.native_function_compatibility()[&id].fingerprint
    });
    if option_env!("NEXA_NATIVE_BASELINE").is_none() {
        assert!(HOST_NATIVE_FUNCTIONS.is_empty());
    }
    // The test runner can explicitly require a matching build-time fixture.
    if std::env::var_os("NEXA_TEST_REQUIRE_NATIVE_FIXTURE").is_some() {
        assert!(
            opt_in,
            "build with NEXA_NATIVE_BASELINE set to native_fixture.nxb"
        );
    }
    for (generation, factor) in [(1, 2), (2, 3), (3, 2)] {
        program.types_and_constants.constants[0] = Constant::I32(factor);
        let bytes = program.encode().unwrap();
        // SAFETY: the live local handle and byte slice outlive this synchronous call.
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    &mut runtime,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    generation,
                )
            },
            NexaFfiStatus::Ok
        );
        let enabled = runtime
            .state
            .lock()
            .unwrap()
            .program
            .as_ref()
            .unwrap()
            .vm
            .native_function_enabled(id);
        assert_eq!(enabled, opt_in && factor == 2);
        NATIVE_TEST_HITS.with(|n| n.set(0));
        let mut expected = 5;
        for _ in 0..3 {
            let mut out = NexaVmResult {
                value_tag: TAG_NULL,
                reserved: [0; 3],
                value: NexaValuePayload { i64_value: 0 },
            };
            let mut required = 0;
            // SAFETY: the result and length have live storage; no buffer is passed for a scalar.
            assert_eq!(
                unsafe {
                    nexa_runtime_invoke_v1(
                        &mut runtime,
                        78,
                        &mut out,
                        ptr::null_mut(),
                        0,
                        &mut required,
                    )
                },
                NexaFfiStatus::Ok
            );
            assert_eq!(out.value_tag, TAG_I32);
            expected *= factor * factor;
            // SAFETY: the tag above identifies the initialized scalar arm.
            assert_eq!(unsafe { out.value.i32_value }, expected);
        }
        let hits = NATIVE_TEST_HITS.with(|n| n.get());
        assert_eq!(hits, if enabled { 6 } else { 0 });
        eprintln!("generated host generation={generation}, factor={factor}, native_hits={hits}");
    }
}

pub const MAX_BATCH_COUNT: u32 = 4_096;
pub const MAX_BATCH_BYTES: usize = 1_048_576;
pub const MAX_ASYNC_TASKS: usize = 1_024;
pub const MAX_EFFECT_BYTES: usize = 1_048_576;

const TAG_NULL: u8 = 0;
const TAG_BOOL: u8 = 1;
const TAG_I32: u8 = 2;
const TAG_I64: u8 = 3;
const TAG_F32: u8 = 4;
const TAG_F64: u8 = 5;
const TAG_UTF8: u8 = 6;
const TAG_BYTES: u8 = 7;
const EFFECT_FLAG_INTERRUPTIBLE: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaByteSlice {
    pub data: *const u8,
    pub length: u32,
}

/// A host-owned permission for one portable capability. Register these before
/// loading a program; declarations inside `.nxb` must match this trusted record.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaCapabilityGrantV1 {
    pub capability_id: u32,
    pub stable_id: NexaByteSlice,
    pub abi_version: u32,
    pub argument_tags: *const u8,
    pub argument_count: u32,
    /// Zero means void; otherwise one of BOOL, I32, I64, F64, UTF8, BYTES.
    pub result_tag: u8,
    /// Bit 0 = interruptible, bit 1 = idempotent.
    pub effect_flags: u8,
    pub reserved: [u8; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union NexaValuePayload {
    pub boolean_value: u8,
    pub i32_value: i32,
    pub i64_value: i64,
    pub f32_value: f32,
    pub f64_value: f64,
    pub slice: NexaByteSlice,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaBindingUpdate {
    pub node_id: u64,
    pub binding_id: u32,
    pub value_tag: u8,
    pub reserved: [u8; 3],
    pub value: NexaValuePayload,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaVmResult {
    pub value_tag: u8,
    pub reserved: [u8; 3],
    pub value: NexaValuePayload,
}

pub type NexaValueV1 = NexaVmResult;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct NexaTaskOwnerV1 {
    pub declaration_owner: u64,
    pub mounted_instance: u64,
    pub cancellation_scope: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct NexaTaskTokenV1 {
    pub runtime_instance: u64,
    pub generation: u64,
    pub task_id: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct NexaEffectTokenV1 {
    pub runtime_instance: u64,
    pub generation: u64,
    pub task_id: u64,
    pub request_id: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NexaRuntimeProgramInfo {
    pub generation: u64,
    pub app_identity_length: u32,
    pub template_count: u32,
    pub node_count: u32,
    pub function_count: u32,
    pub state_slot_count: u32,
    pub capability_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct NexaRuntimeSnapshotInfo {
    pub generation: u64,
    pub state_revision: u64,
    pub program_length: u32,
    pub state_length: u32,
}

#[derive(Clone, Debug)]
struct CapabilityGrant {
    stable_id: String,
    abi_version: u32,
    arguments: Vec<nexa_bytecode::RegisterType>,
    result: Option<nexa_bytecode::RegisterType>,
    effect_flags: u32,
}

struct RegistryCapabilityHost<'a> {
    grants: &'a BTreeMap<nexa_bytecode::CapabilityId, CapabilityGrant>,
    navigation_events: NavigationEventQueue,
    types: &'a [nexa_program::TypeDescriptor],
    core_state: Option<core_capabilities::CoreHostState>,
}

impl<'a> RegistryCapabilityHost<'a> {
    fn new(grants: &'a BTreeMap<nexa_bytecode::CapabilityId, CapabilityGrant>) -> Self {
        Self {
            grants,
            navigation_events: Default::default(),
            types: &[],
            core_state: None,
        }
    }

    fn with_runtime(
        grants: &'a BTreeMap<nexa_bytecode::CapabilityId, CapabilityGrant>,
        types: &'a [nexa_program::TypeDescriptor],
        core_state: core_capabilities::CoreHostState,
    ) -> Self {
        Self {
            grants,
            navigation_events: Default::default(),
            types,
            core_state: Some(core_state),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NexaFfiStatus {
    Ok = 0,
    NullArgument = 1,
    InvalidCount = 2,
    InvalidValue = 3,
    StaleGeneration = 4,
    LockPoisoned = 5,
    UnknownBinding = 6,
    TypeMismatch = 7,
    DuplicateBinding = 8,
    InvalidProgram = 9,
    InvalidFunction = 10,
    VmFailure = 11,
    BufferTooSmall = 12,
    CapabilityDenied = 13,
    StaleState = 14,
    QueueEmpty = 15,
    InvalidToken = 16,
    TaskLimit = 17,
    NotAsync = 18,
    Panic = 255,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BindingKey {
    pub node_id: u64,
    pub binding_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingType {
    pub value_tag: u8,
    pub nullable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BindingValue {
    Null,
    Bool(bool),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    Utf8(String),
    Bytes(Vec<u8>),
}

/// One queued navigation-back event captured from a synchronous
/// `navigation.back` / `navigation.back-with-result.*` capability
/// invocation, drained by the host session which owns the native
/// navigation stack (pop + resume the awaiting caller).
type NavigationEventQueue = VecDeque<Vec<u8>>;

fn navigation_frame(name: &str, value: Option<&Value>) -> Result<Vec<u8>, String> {
    let mut wire = Vec::with_capacity(40 + name.len());
    wire.extend_from_slice(b"NXNE");
    wire.extend_from_slice(&1u32.to_le_bytes());
    wire.extend_from_slice(&32u32.to_le_bytes());
    wire.extend_from_slice(&[0; 4]);
    wire.extend_from_slice(&(name.len() as u32).to_le_bytes());
    wire.extend_from_slice(&[0; 12]);
    wire.extend_from_slice(name.as_bytes());
    if let Some(value) = value {
        let tag = nexa_vm::append_portable_value(value, &mut wire)
            .map_err(|_| "invalid navigation result")?;
        let len = wire.len() - 32 - name.len();
        if len > MAX_EFFECT_BYTES {
            return Err("navigation value too large".into());
        }
        wire[20] = tag;
        wire[24..28].copy_from_slice(&(len as u32).to_le_bytes());
    }
    Ok(wire)
}

#[derive(Default)]
struct RuntimeState {
    generation: u64,
    revision: u64,
    state_revision: u64,
    /// A validated NXVS snapshot has been seeded into the loaded program.
    snapshot_seeded: bool,
    /// The seed window closed because the program executed or a snapshot
    /// was copied; seeding is only valid immediately after program load.
    seed_window_closed: bool,
    schema: BTreeMap<BindingKey, BindingType>,
    values: BTreeMap<BindingKey, BindingValue>,
    declarations: BTreeMap<DeclarationId, Declaration>,
    navigation_enabled: bool,
    capability_grants: Arc<BTreeMap<nexa_bytecode::CapabilityId, CapabilityGrant>>,
    async_tasks: BTreeMap<u64, ActiveAsyncTask>,
    effect_queue: VecDeque<u64>,
    next_task_id: u64,
    task_ids_exhausted: bool,
    program: Option<LoadedProgram>,
    /// Navigation-back events pending host-session drain.
    navigation_events: NavigationEventQueue,
    /// Stateful sandbox storage, clipboard, and environment metrics for ABI 15+ core APIs.
    core_state: core_capabilities::CoreHostState,
}

struct ActiveAsyncTask {
    _owner: NexaTaskOwnerV1,
    task: AsyncTask,
    effect: AsyncEffect,
    effect_wire: Vec<u8>,
    effect_delivered: bool,
    /// Spawned tasks drained from the VM spawn registry carry their
    /// executor here (entry tasks are always main-executor).
    background: bool,
}

struct LoadedProgram {
    /// Set only by the explicit tracked OTA loader, never by a dev delta
    /// or by lazy re-encoding. This is the original input byte identity.
    #[cfg(feature = "ota-store")]
    mounted_input_digest: Option<[u8; 32]>,
    encoded: std::sync::OnceLock<Arc<Vec<u8>>>,
    snapshot: Option<(u64, Arc<Vec<u8>>)>,
    program: PortableProgram,
    vm: VerifiedProgram,
    state: VmState,
}

/// Opaque C handle. The pointer must be created and destroyed exactly once
/// through this crate's C ABI functions.
#[repr(C)]
pub struct NexaRuntime {
    runtime_instance: u64,
    state: Mutex<RuntimeState>,
}

static NEXT_RUNTIME_INSTANCE: AtomicU64 = AtomicU64::new(1);

fn next_runtime_instance() -> u64 {
    // Runtime IDs only need uniqueness within this process. Refuse zero after
    // wrap rather than ever issuing the reserved all-zero token component.
    loop {
        let value = NEXT_RUNTIME_INSTANCE.fetch_add(1, Ordering::Relaxed);
        if value != 0 {
            return value;
        }
    }
}

impl NexaRuntime {
    fn new(generation: u64) -> Self {
        Self {
            runtime_instance: next_runtime_instance(),
            state: Mutex::new(RuntimeState {
                generation,
                ..RuntimeState::default()
            }),
        }
    }

    /// Builds a runtime with a typed schema for Rust callers and tests.
    pub fn with_schema(
        generation: u64,
        schema: impl IntoIterator<Item = (BindingKey, BindingType)>,
    ) -> Result<Self, NexaFfiStatus> {
        let mut map = BTreeMap::new();
        for (key, ty) in schema {
            if !is_value_tag(ty.value_tag) || map.insert(key, ty).is_some() {
                return Err(NexaFfiStatus::InvalidValue);
            }
        }
        Ok(Self {
            runtime_instance: next_runtime_instance(),
            state: Mutex::new(RuntimeState {
                generation,
                schema: map,
                values: BTreeMap::new(),
                revision: 0,
                state_revision: 0,
                snapshot_seeded: false,
                seed_window_closed: false,
                declarations: BTreeMap::new(),
                navigation_enabled: false,
                capability_grants: Default::default(),
                async_tasks: BTreeMap::new(),
                effect_queue: VecDeque::new(),
                next_task_id: 0,
                task_ids_exhausted: false,
                program: None,
                navigation_events: Default::default(),
                core_state: core_capabilities::CoreHostState::default(),
            }),
        })
    }

    /// Returns an owned snapshot for native adapters and tests.
    pub fn snapshot(&self) -> Result<BTreeMap<BindingKey, BindingValue>, NexaFfiStatus> {
        self.state
            .lock()
            .map(|state| state.values.clone())
            .map_err(|_| NexaFfiStatus::LockPoisoned)
    }
}

impl CapabilityHost for RegistryCapabilityHost<'_> {
    fn signature(
        &self,
        capability: &nexa_program::CapabilityDescriptor,
    ) -> Option<CapabilitySignature> {
        let grant = self.grants.get(&capability.id)?;
        if grant.stable_id != capability.stable_id || grant.abi_version != capability.abi_version {
            return None;
        }
        Some(CapabilitySignature {
            abi_version: grant.abi_version,
            arguments: grant.arguments.clone(),
            result: grant.result.clone(),
        })
    }

    fn invoke(
        &mut self,
        capability: &nexa_program::CapabilityDescriptor,
        arguments: &[Value],
    ) -> Result<Option<Value>, String> {
        // Navigation back channels are session-owned synchronous
        // effects: capture the event for the host session to drain
        // (pop + resume the awaiting caller) instead of failing.
        let stable_id = capability.stable_id.as_str();
        let event = match (stable_id, arguments) {
            ("navigation.back", []) => Some(navigation_frame(stable_id, None)?),
            (id, [value]) if id.starts_with("navigation.back-with-result.") => {
                Some(navigation_frame(id, Some(value))?)
            }
            ("component-ref.nexa-fast-list-ref.scroll-to-index", args) => {
                let Some(Value::I64(token)) = args.first() else {
                    return Err("FastListRef.scrollToIndex missing token".to_owned());
                };
                let Some(Value::I32(index)) = args.get(1) else {
                    return Err("FastListRef.scrollToIndex missing index".to_owned());
                };
                let animated = match args.get(2) {
                    Some(Value::Bool(v)) => *v,
                    None => true,
                    _ => return Err("FastListRef.scrollToIndex invalid animated arg".to_owned()),
                };
                let view_position = match args.get(3) {
                    Some(Value::F64(v)) => *v,
                    None => 0.0,
                    _ => {
                        return Err("FastListRef.scrollToIndex invalid viewPosition arg".to_owned());
                    }
                };
                let payload = Value::String(format!("{token}:{index}:{animated}:{view_position}"));
                Some(navigation_frame(stable_id, Some(&payload))?)
            }
            (
                "component-ref.nexa-fast-list-ref.scroll-to-top"
                | "component-ref.nexa-fast-list-ref.scroll-to-end",
                args,
            ) => {
                let Some(Value::I64(token)) = args.first() else {
                    return Err("FastListRef scroll missing token".to_owned());
                };
                let animated = match args.get(1) {
                    Some(Value::Bool(v)) => *v,
                    None => true,
                    _ => return Err("FastListRef scroll invalid animated arg".to_owned()),
                };
                let payload = Value::String(format!("{token}:{animated}"));
                Some(navigation_frame(stable_id, Some(&payload))?)
            }
            _ => None,
        };
        if let Some(event) = event {
            let queue = &mut self.navigation_events;
            if queue.len() >= MAX_ASYNC_TASKS {
                return Err("navigation event queue full".to_owned());
            }
            queue.push_back(event);
            return Ok(None);
        }
        // ABI 12+: synchronous Time/Log and ABI 15 core capabilities answered by the FFI host.
        if stable_id.starts_with("nexa.core.time.") || stable_id.starts_with("nexa.core.log.") {
            return invoke_core_capability(stable_id, arguments);
        }
        if stable_id.starts_with("nexa.core.") {
            let core = self
                .core_state
                .get_or_insert_with(core_capabilities::CoreHostState::default);
            return core_capabilities::invoke_extended_core(
                stable_id,
                arguments,
                self.types,
                core,
                &mut self.navigation_events,
                navigation_frame,
            );
        }
        Err("native effects are dispatched through the async effect queue".to_owned())
    }
}

/// Adds a host-trusted capability permission before a program is loaded. A
/// portable program may reference this grant only when its ID, stable name,
/// and ABI version all match exactly.
///
/// # Safety
/// `runtime` must be a live handle. The grant's stable ID and argument-tag
/// slices must be readable for their declared lengths until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_define_capability_v1(
    runtime: *mut NexaRuntime,
    grant: *const NexaCapabilityGrantV1,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || grant.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        if !(grant as usize).is_multiple_of(std::mem::align_of::<NexaCapabilityGrantV1>()) {
            return NexaFfiStatus::InvalidValue;
        }
        // SAFETY: Required by this function's record pointer contract.
        let grant = unsafe { ptr::read_unaligned(grant) };
        if grant.reserved != [0; 2]
            || grant.effect_flags & !0b11 != 0
            || grant.abi_version == 0
            || grant.argument_count > 256
            || (grant.argument_count > 0 && grant.argument_tags.is_null())
            || (grant.stable_id.length > 0 && grant.stable_id.data.is_null())
            || grant.stable_id.length == 0
            || grant.stable_id.length > 128
        {
            return NexaFfiStatus::InvalidValue;
        }
        let stable_bytes = unsafe {
            std::slice::from_raw_parts(grant.stable_id.data, grant.stable_id.length as usize)
        };
        let Ok(stable_id) = std::str::from_utf8(stable_bytes) else {
            return NexaFfiStatus::InvalidValue;
        };
        if !valid_stable_capability_id(stable_id) {
            return NexaFfiStatus::InvalidValue;
        }
        let argument_tags = if grant.argument_count == 0 {
            &[]
        } else {
            unsafe {
                std::slice::from_raw_parts(grant.argument_tags, grant.argument_count as usize)
            }
        };
        let mut arguments = Vec::with_capacity(argument_tags.len());
        for tag in argument_tags {
            let Some(register_type) = register_type_for_tag(*tag) else {
                return NexaFfiStatus::InvalidValue;
            };
            arguments.push(register_type);
        }
        let result = if grant.result_tag == TAG_NULL {
            None
        } else {
            let Some(result) = register_type_for_tag(grant.result_tag) else {
                return NexaFfiStatus::InvalidValue;
            };
            Some(result)
        };
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if state.program.is_some() {
            return NexaFfiStatus::InvalidProgram;
        }
        let capability_id = nexa_bytecode::CapabilityId(grant.capability_id);
        if state.capability_grants.contains_key(&capability_id)
            || state
                .capability_grants
                .values()
                .any(|existing| existing.stable_id == stable_id)
        {
            return NexaFfiStatus::InvalidValue;
        }
        Arc::make_mut(&mut state.capability_grants).insert(
            capability_id,
            CapabilityGrant {
                stable_id: stable_id.to_owned(),
                abi_version: grant.abi_version,
                arguments,
                result,
                effect_flags: u32::from(grant.effect_flags),
            },
        );
        NexaFfiStatus::Ok
    })
}

/// Decode one register type from the typed-grant byte encoding
/// (scalar value tags plus 8=List, 9=ValueType(u32), 10=Optional,
/// 11=Object(u32)); returns the type and bytes consumed.
fn decode_typed_register_type(
    bytes: &[u8],
    depth: usize,
) -> Option<(nexa_bytecode::RegisterType, usize)> {
    use nexa_bytecode::RegisterType;
    if depth > 16 || bytes.is_empty() {
        return None;
    }
    let scalar = |ty: RegisterType| Some((ty, 1));
    match bytes[0] {
        TAG_BOOL => scalar(RegisterType::Bool),
        TAG_I32 => scalar(RegisterType::I32),
        TAG_I64 => scalar(RegisterType::I64),
        TAG_F64 => scalar(RegisterType::F64),
        TAG_UTF8 => scalar(RegisterType::String),
        TAG_BYTES => scalar(RegisterType::Bytes),
        8 => {
            let (inner, used) = decode_typed_register_type(&bytes[1..], depth + 1)?;
            Some((RegisterType::List(Box::new(inner)), 1 + used))
        }
        9 => {
            let raw: [u8; 4] = bytes.get(1..5)?.try_into().ok()?;
            Some((RegisterType::ValueType(u32::from_le_bytes(raw)), 5))
        }
        10 => {
            let (inner, used) = decode_typed_register_type(&bytes[1..], depth + 1)?;
            Some((RegisterType::Optional(Box::new(inner)), 1 + used))
        }
        11 => {
            let raw: [u8; 4] = bytes.get(1..5)?.try_into().ok()?;
            Some((RegisterType::Object(u32::from_le_bytes(raw)), 5))
        }
        _ => None,
    }
}

fn decode_typed_register_types(bytes: &[u8]) -> Option<Vec<nexa_bytecode::RegisterType>> {
    let mut types = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (ty, used) = decode_typed_register_type(rest, 0)?;
        types.push(ty);
        rest = &rest[used..];
    }
    Some(types)
}

/// Typed-grant variant of `nexa_runtime_define_capability_v1` for
/// capabilities whose argument/result register types include lists,
/// optionals, records/enums (`ValueType`), or heap objects: register
/// types travel in the byte encoding decoded by
/// `decode_typed_register_type`. An empty result encoding means void.
/// Grants keep the same exact ID/stable-ID/ABI match contract.
///
/// # Safety
/// `runtime` must be live. All byte slices must be readable for their
/// declared lengths until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_define_capability_typed_v1(
    runtime: *mut NexaRuntime,
    capability_id: u32,
    stable_id: *const u8,
    stable_len: u32,
    abi_version: u32,
    argument_types: *const u8,
    argument_len: u32,
    result_type: *const u8,
    result_len: u32,
    effect_flags: u8,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null()
            || abi_version == 0
            || effect_flags & !0b11 != 0
            || stable_len == 0
            || stable_len > 128
            || (stable_len > 0 && stable_id.is_null())
            || (argument_len > 0 && argument_types.is_null())
            || (result_len > 0 && result_type.is_null())
            || argument_len > 1024
            || result_len > 256
        {
            return NexaFfiStatus::InvalidValue;
        }
        // SAFETY: Caller guarantees readable slices for the call duration.
        let stable_bytes = unsafe { std::slice::from_raw_parts(stable_id, stable_len as usize) };
        let Ok(stable_id) = std::str::from_utf8(stable_bytes) else {
            return NexaFfiStatus::InvalidValue;
        };
        if !valid_stable_capability_id(stable_id) {
            return NexaFfiStatus::InvalidValue;
        }
        // SAFETY: Caller guarantees readable slices for the call duration.
        let argument_bytes = if argument_len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(argument_types, argument_len as usize) }
        };
        let Some(arguments) = decode_typed_register_types(argument_bytes) else {
            return NexaFfiStatus::InvalidValue;
        };
        if arguments.len() > 256 {
            return NexaFfiStatus::InvalidValue;
        }
        let result = if result_len == 0 {
            None
        } else {
            // SAFETY: Caller guarantees readable slice for the call duration.
            let result_bytes =
                unsafe { std::slice::from_raw_parts(result_type, result_len as usize) };
            let Some(results) = decode_typed_register_types(result_bytes) else {
                return NexaFfiStatus::InvalidValue;
            };
            if results.len() != 1 {
                return NexaFfiStatus::InvalidValue;
            }
            Some(results.into_iter().next().expect("one result type"))
        };
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if state.program.is_some() {
            return NexaFfiStatus::InvalidProgram;
        }
        let capability_id = nexa_bytecode::CapabilityId(capability_id);
        if state.capability_grants.contains_key(&capability_id)
            || state
                .capability_grants
                .values()
                .any(|existing| existing.stable_id == stable_id)
        {
            return NexaFfiStatus::InvalidValue;
        }
        Arc::make_mut(&mut state.capability_grants).insert(
            capability_id,
            CapabilityGrant {
                stable_id: stable_id.to_owned(),
                abi_version,
                arguments,
                result,
                effect_flags: u32::from(effect_flags),
            },
        );
        NexaFfiStatus::Ok
    })
}

fn register_type_for_tag(tag: u8) -> Option<nexa_bytecode::RegisterType> {
    use nexa_bytecode::RegisterType;
    match tag {
        TAG_BOOL => Some(RegisterType::Bool),
        TAG_I32 => Some(RegisterType::I32),
        TAG_I64 => Some(RegisterType::I64),
        TAG_F64 => Some(RegisterType::F64),
        TAG_UTF8 => Some(RegisterType::String),
        TAG_BYTES => Some(RegisterType::Bytes),
        _ => None,
    }
}

/// Grant-side value/type agreement mirroring VM register matching for
/// the shapes that can cross the FFI boundary: empty lists and null
/// optionals match any element/inner type, composites match by
/// descriptor identity.
fn value_matches_expected(value: &Value, expected: &nexa_bytecode::RegisterType) -> bool {
    use nexa_bytecode::RegisterType;
    match (value, expected) {
        (Value::Bool(_), RegisterType::Bool) => true,
        (Value::I32(_), RegisterType::I32) => true,
        (Value::I64(_), RegisterType::I64) => true,
        (Value::F64(_), RegisterType::F64) => true,
        (Value::String(_), RegisterType::String) => true,
        (Value::Bytes(_), RegisterType::Bytes) => true,
        (Value::Record { type_id, .. }, RegisterType::ValueType(expected_id)) => {
            type_id == expected_id
        }
        (Value::Enum { type_id, .. }, RegisterType::ValueType(expected_id)) => {
            type_id == expected_id
        }
        (Value::List(items), RegisterType::List(element)) => items
            .iter()
            .all(|item| value_matches_expected(item, element)),
        (Value::Optional(None), RegisterType::Optional(_)) => true,
        (Value::Optional(Some(inner)), RegisterType::Optional(expected_inner)) => {
            value_matches_expected(inner, expected_inner)
        }
        (Value::Object { type_id, .. }, RegisterType::Object(expected_id)) => {
            type_id == expected_id
        }
        (Value::Closure { function, .. }, RegisterType::Closure(expected)) => function == expected,
        _ => false,
    }
}

fn valid_stable_capability_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'.' | b'-' | b'_' | b':')
        })
}

/// Opts into only the VM's local navigation effects. Plugins still require explicit grants.
///
/// # Safety
/// The runtime must be live throughout the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_enable_navigation_v1(
    runtime: *mut NexaRuntime,
) -> NexaFfiStatus {
    status_boundary(|| {
        // SAFETY: Live handle required by the caller contract.
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return NexaFfiStatus::NullArgument;
        };
        let Ok(mut state) = runtime.state.lock() else {
            return NexaFfiStatus::LockPoisoned;
        };
        if state.program.is_some() {
            return NexaFfiStatus::InvalidProgram;
        }
        state.navigation_enabled = true;
        NexaFfiStatus::Ok
    })
}

fn navigation_id(name: &str) -> u32 {
    name.bytes().fold(0x84222325u32, |hash, b| {
        (hash ^ u32::from(b)).wrapping_mul(0x1b3)
    })
}

/// # Safety
/// The runtime must be live throughout the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_navigation_return_id_v1(
    runtime: *mut NexaRuntime,
    capability_id: u32,
) -> u32 {
    // SAFETY: Live handle required by the caller contract.
    let Some(runtime) = (unsafe { runtime.as_ref() }) else {
        return 0;
    };
    let Ok(state) = runtime.state.lock() else {
        return 0;
    };
    state
        .capability_grants
        .get(&nexa_bytecode::CapabilityId(capability_id))
        .and_then(|grant| grant.stable_id.strip_prefix("navigation.push-for-result."))
        .map_or(0, |screen| {
            navigation_id(&format!("navigation.back-with-result.{screen}"))
        })
}

type Grants = Arc<BTreeMap<nexa_bytecode::CapabilityId, CapabilityGrant>>;

fn program_grants(
    program: &PortableProgram,
    state: &RuntimeState,
) -> Result<Grants, NexaFfiStatus> {
    use nexa_bytecode::{Instruction, RegisterType};
    let mut grants = state.capability_grants.clone();
    if state.navigation_enabled {
        let mut channels = BTreeMap::new();
        for cap in &program.capabilities {
            let name = cap.stable_id.as_str();
            if !name.starts_with("navigation.") {
                continue;
            }
            let push = name.strip_prefix("navigation.push-for-result.");
            let back = name.strip_prefix("navigation.back-with-result.");
            if cap.abi_version != 1
                || !valid_stable_capability_id(name)
                || navigation_id(name) != cap.id.0
                || (name != "navigation.back" && push.or(back).is_none_or(str::is_empty))
                || grants
                    .get(&cap.id)
                    .is_some_and(|grant| grant.stable_id != name)
            {
                return Err(NexaFfiStatus::CapabilityDenied);
            }
            channels.insert(cap.id, (name, push, back));
            Arc::make_mut(&mut grants).insert(
                cap.id,
                CapabilityGrant {
                    stable_id: name.into(),
                    abi_version: 1,
                    arguments: vec![],
                    result: None,
                    effect_flags: EFFECT_FLAG_INTERRUPTIBLE,
                },
            );
        }
        if !channels.is_empty() {
            let mut returns = BTreeMap::new();
            for body in &program.functions {
                for op in &body.instructions {
                    let (id, regs, dst, is_async) = match op {
                        Instruction::CallHost {
                            capability,
                            args,
                            dst,
                        } => (capability, args, dst, false),
                        Instruction::CallHostAsync {
                            capability,
                            args,
                            dst,
                            ..
                        } => (capability, args, dst, true),
                        _ => continue,
                    };
                    let Some(&(name, push, back)) = channels.get(id) else {
                        continue;
                    };
                    let ty = |reg: &nexa_bytecode::Register| {
                        body.registers
                            .get(reg.0 as usize)
                            .ok_or(NexaFfiStatus::InvalidProgram)
                    };
                    let args = regs.iter().map(ty).collect::<Result<Vec<_>, _>>()?;
                    let result = dst.as_ref().map(ty).transpose()?;
                    let pair = match (name, push, back, is_async, args.as_slice(), result) {
                        ("navigation.back", _, _, false, [], None) => None,
                        (
                            _,
                            Some(screen),
                            _,
                            true,
                            [RegisterType::I64, ..],
                            Some(RegisterType::Optional(inner)),
                        ) => Some((screen, inner.as_ref())),
                        (_, _, Some(screen), false, [value], None) => Some((screen, *value)),
                        _ => return Err(NexaFfiStatus::CapabilityDenied),
                    };
                    if let Some((screen, ty)) = pair
                        && returns.insert(screen, ty).is_some_and(|old| old != ty)
                    {
                        return Err(NexaFfiStatus::TypeMismatch);
                    }
                    let grant = Arc::make_mut(&mut grants)
                        .get_mut(id)
                        .ok_or(NexaFfiStatus::CapabilityDenied)?;
                    grant.arguments = args.into_iter().cloned().collect();
                    grant.result = result.cloned();
                }
            }
        }
    }
    // ABI 12: synchronous Time reads and Log writes are auto-granted
    // (signatures derived from their call sites, like navigation)
    // and answered by the FFI host in `invoke_core_capability`.
    {
        let mut core_channels = BTreeMap::new();
        for cap in &program.capabilities {
            let name = cap.stable_id.as_str();
            let is_core = core_capabilities::is_auto_granted_core_capability(name);
            if !is_core {
                continue;
            }
            if cap.abi_version != 1
                || !valid_stable_capability_id(name)
                || navigation_id(name) != cap.id.0
                || grants
                    .get(&cap.id)
                    .is_some_and(|grant| grant.stable_id != name)
            {
                return Err(NexaFfiStatus::CapabilityDenied);
            }
            core_channels.insert(cap.id, name);
            if !grants.contains_key(&cap.id) {
                Arc::make_mut(&mut grants).insert(
                    cap.id,
                    CapabilityGrant {
                        stable_id: name.into(),
                        abi_version: 1,
                        arguments: vec![],
                        result: None,
                        effect_flags: 0,
                    },
                );
            }
        }
        if !core_channels.is_empty() {
            for body in &program.functions {
                for op in &body.instructions {
                    let (id, regs, dst, is_async) = match op {
                        Instruction::CallHost {
                            capability,
                            args,
                            dst,
                        } => (capability, args, dst, false),
                        Instruction::CallHostAsync {
                            capability,
                            args,
                            dst,
                            ..
                        } => (capability, args, dst, true),
                        _ => continue,
                    };
                    if !core_channels.contains_key(id) {
                        continue;
                    }
                    let ty = |reg: &nexa_bytecode::Register| {
                        body.registers
                            .get(reg.0 as usize)
                            .ok_or(NexaFfiStatus::InvalidProgram)
                    };
                    let args = regs.iter().map(ty).collect::<Result<Vec<_>, _>>()?;
                    let result = dst.as_ref().map(ty).transpose()?;
                    let grant = Arc::make_mut(&mut grants)
                        .get_mut(id)
                        .ok_or(NexaFfiStatus::CapabilityDenied)?;
                    if grant.arguments.is_empty() && grant.result.is_none() {
                        grant.arguments = args.into_iter().cloned().collect();
                        grant.result = result.cloned();
                        if is_async && grant.effect_flags == 0 {
                            grant.effect_flags = 1;
                        }
                    } else if grant.arguments != args.iter().cloned().cloned().collect::<Vec<_>>()
                        || grant.result.as_ref() != result
                    {
                        return Err(NexaFfiStatus::TypeMismatch);
                    }
                }
            }
        }
    }
    validate_capability_grants(program, &grants)?;
    Ok(grants)
}

/// ABI 12 synchronous core capabilities answered by the FFI host:
/// `nexa.core.time.*` reads (except the pinned async sleep) and
/// `nexa.core.log.*` writes. Formatting is UTC-based (the FFI has no
/// device locale/timezone access); localized formatters use en-US
/// patterns. This mirrors the navigation auto-grant precedent.
fn invoke_core_capability(stable_id: &str, arguments: &[Value]) -> Result<Option<Value>, String> {
    fn i64_arg(arguments: &[Value], index: usize) -> Result<i64, String> {
        match arguments.get(index) {
            Some(Value::I64(value)) => Ok(*value),
            _ => Err("core capability argument type mismatch".to_owned()),
        }
    }
    fn f64_arg(arguments: &[Value], index: usize) -> Result<f64, String> {
        match arguments.get(index) {
            Some(Value::F64(value)) => Ok(*value),
            _ => Err("core capability argument type mismatch".to_owned()),
        }
    }
    fn string_arg(arguments: &[Value], index: usize) -> Result<String, String> {
        match arguments.get(index) {
            Some(Value::String(value)) => Ok(value.clone()),
            _ => Err("core capability argument type mismatch".to_owned()),
        }
    }
    match stable_id {
        "nexa.core.log.info" | "nexa.core.log.warning" | "nexa.core.log.error" => {
            let level = stable_id.rsplit('.').next().unwrap_or("info");
            eprintln!("[nexa {level}] {}", string_arg(arguments, 0)?);
            Ok(None)
        }
        "nexa.core.time.now" => Ok(Some(Value::I64(now_millis()))),
        "nexa.core.time.monotonic" => Ok(Some(Value::I64(monotonic_nanos()))),
        "nexa.core.time.elapsed" => {
            let since = i64_arg(arguments, 0)?;
            Ok(Some(Value::I64(monotonic_nanos().wrapping_sub(since))))
        }
        "nexa.core.time.elapsed-seconds" => {
            let since = i64_arg(arguments, 0)?;
            let seconds = monotonic_nanos().wrapping_sub(since) as f64 / 1_000_000_000.0;
            Ok(Some(Value::F64(seconds)))
        }
        "nexa.core.time.iso8601" => {
            let timestamp = i64_arg(arguments, 0)?;
            Ok(Some(Value::String(format_iso8601(timestamp))))
        }
        "nexa.core.time.iso8601-to-millis" => {
            let text = string_arg(arguments, 0)?;
            let millis = text
                .parse::<jiff::Timestamp>()
                .ok()
                .map(|timestamp| Value::I64(timestamp.as_millisecond()));
            Ok(Some(Value::Optional(millis.map(Box::new))))
        }
        "nexa.core.time.start-of-day" => {
            let timestamp = i64_arg(arguments, 0)?;
            Ok(Some(Value::I64(
                timestamp.div_euclid(86_400_000) * 86_400_000,
            )))
        }
        "nexa.core.time.add-calendar-days" => {
            let timestamp = i64_arg(arguments, 0)?;
            let days = match arguments.get(1) {
                Some(Value::I32(value)) => i64::from(*value),
                _ => return Err("core capability argument type mismatch".to_owned()),
            };
            Ok(Some(Value::I64(
                timestamp.wrapping_add(days.wrapping_mul(86_400_000)),
            )))
        }
        "nexa.core.time.format" => {
            let timestamp = i64_arg(arguments, 0)?;
            let pattern = string_arg(arguments, 1)?;
            Ok(Some(Value::String(format_with_icu_pattern(
                timestamp, &pattern,
            ))))
        }
        "nexa.core.time.format-duration" => {
            let seconds = f64_arg(arguments, 0)?;
            Ok(Some(Value::String(format_duration(seconds))))
        }
        "nexa.core.time.localized-date" => Ok(Some(Value::String(format_zoned_utc(
            i64_arg(arguments, 0)?,
            "%b %-d, %Y",
        )))),
        "nexa.core.time.localized-long-date" => Ok(Some(Value::String(format_zoned_utc(
            i64_arg(arguments, 0)?,
            "%B %-d, %Y",
        )))),
        "nexa.core.time.localized-time" => Ok(Some(Value::String(format_zoned_utc(
            i64_arg(arguments, 0)?,
            "%-I:%M:%S %p",
        )))),
        "nexa.core.time.localized-date-time" => Ok(Some(Value::String(format_zoned_utc(
            i64_arg(arguments, 0)?,
            "%b %-d, %Y at %-I:%M:%S %p",
        )))),
        _ => Err(format!("unsupported core capability {stable_id}")),
    }
}

fn now_millis() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn monotonic_nanos() -> i64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

fn zoned_utc(timestamp_millis: i64) -> jiff::Zoned {
    let timestamp =
        jiff::Timestamp::from_millisecond(timestamp_millis).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    timestamp.to_zoned(jiff::tz::TimeZone::UTC)
}

fn format_iso8601(timestamp_millis: i64) -> String {
    format!(
        "{}",
        zoned_utc(timestamp_millis).strftime("%Y-%m-%dT%H:%M:%SZ")
    )
}

fn format_zoned_utc(timestamp_millis: i64, pattern: &str) -> String {
    format!("{}", zoned_utc(timestamp_millis).strftime(pattern))
}

fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "00:00".to_owned();
    }
    let whole = seconds.floor() as i64;
    let minutes = whole / 60;
    let remainder = whole % 60;
    format!("{minutes:02}:{remainder:02}")
}

/// Convert the common ICU date-pattern tokens used by Nexa apps to a
/// jiff strftime pattern and format in UTC. Quoted literals pass
/// through (with `%` escaped); unknown letter runs pass through as
/// literals.
fn format_with_icu_pattern(timestamp_millis: i64, pattern: &str) -> String {
    let mut converted = String::with_capacity(pattern.len() * 2);
    let chars: Vec<char> = pattern.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\'' {
            if chars.get(index + 1) == Some(&'\'') {
                converted.push('\'');
                index += 2;
                continue;
            }
            index += 1;
            while index < chars.len() && chars[index] != '\'' {
                if chars[index] == '%' {
                    converted.push_str("%%");
                } else {
                    converted.push(chars[index]);
                }
                index += 1;
            }
            index += 1;
            continue;
        }
        if ch.is_ascii_alphabetic() {
            let mut count = 0usize;
            while index < chars.len() && chars[index] == ch {
                count += 1;
                index += 1;
            }
            let token = match (ch, count) {
                ('y', 1..=2) => "%y".to_owned(),
                ('y', _) => "%Y".to_owned(),
                ('M', 1) => "%-m".to_owned(),
                ('M', 2) => "%m".to_owned(),
                ('M', 3) => "%b".to_owned(),
                ('M', _) => "%B".to_owned(),
                ('d', 1) => "%-d".to_owned(),
                ('d', _) => "%d".to_owned(),
                ('H', 1) => "%-H".to_owned(),
                ('H', _) => "%H".to_owned(),
                ('h', 1) => "%-I".to_owned(),
                ('h', _) => "%I".to_owned(),
                ('m', 1) => "%-M".to_owned(),
                ('m', _) => "%M".to_owned(),
                ('s', 1) => "%-S".to_owned(),
                ('s', _) => "%S".to_owned(),
                ('S', 1..=2) => "%S".to_owned(),
                ('S', _) => "%.3f".to_owned(),
                ('a', _) => "%p".to_owned(),
                ('E', 1..=3) => "%a".to_owned(),
                ('E', _) => "%A".to_owned(),
                _ => ch.to_string().repeat(count),
            };
            converted.push_str(&token);
            continue;
        }
        if ch == '%' {
            converted.push_str("%%");
        } else {
            converted.push(ch);
        }
        index += 1;
    }
    format_zoned_utc(timestamp_millis, &converted)
}

/// Recompute function ids from extension kind 9 (little-endian u32s),
/// written by the compiler for ABI 12 computed/derived slots.
fn extension_function_ids(program: &PortableProgram, kind: u16) -> Vec<nexa_bytecode::FunctionId> {
    program
        .extensions
        .iter()
        .filter(|extension| extension.kind == kind)
        .flat_map(|extension| {
            extension
                .payload
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| nexa_bytecode::FunctionId(u32::from_le_bytes(*chunk)))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn extension_recompute_ids(program: &PortableProgram) -> Vec<nexa_bytecode::FunctionId> {
    extension_function_ids(program, 9)
}

/// Strict, bounded interpretation of legacy computed-slot metadata for
/// speculative in-process forks. Legacy load/in-place semantics are unchanged.
fn speculative_recompute_ids(program: &PortableProgram) -> Option<Vec<nexa_bytecode::FunctionId>> {
    let mut extensions = program
        .extensions
        .iter()
        .filter(|section| section.kind == 9);
    let extension = extensions.next()?;
    if extensions.next().is_some() {
        return None;
    }
    let (entries, trailing) = extension.payload.as_chunks::<4>();
    if !trailing.is_empty() || entries.len() > program.functions.len().min(1024) {
        return None;
    }
    let mut unique = BTreeSet::new();
    let mut ids = Vec::with_capacity(entries.len());
    for bytes in entries {
        let id = nexa_bytecode::FunctionId(u32::from_le_bytes(*bytes));
        if !unique.insert(id) {
            return None;
        }
        ids.push(id);
    }
    Some(ids)
}

fn validate_capability_grants(
    program: &PortableProgram,
    grants: &BTreeMap<nexa_bytecode::CapabilityId, CapabilityGrant>,
) -> Result<(), NexaFfiStatus> {
    for capability in &program.capabilities {
        let Some(grant) = grants.get(&capability.id) else {
            return Err(NexaFfiStatus::CapabilityDenied);
        };
        if grant.stable_id != capability.stable_id || grant.abi_version != capability.abi_version {
            return Err(NexaFfiStatus::CapabilityDenied);
        }
    }
    Ok(())
}

fn decode_vm_value(record: &NexaValueV1, byte_count: &mut usize) -> Result<Value, NexaFfiStatus> {
    if record.reserved != [0; 3] {
        return Err(NexaFfiStatus::InvalidValue);
    }
    match record.value_tag {
        TAG_BOOL => {
            // SAFETY: The union field is selected by the explicit tag.
            match unsafe { record.value.boolean_value } {
                0 => Ok(Value::Bool(false)),
                1 => Ok(Value::Bool(true)),
                _ => Err(NexaFfiStatus::InvalidValue),
            }
        }
        TAG_I32 => {
            // SAFETY: The union field is selected by the explicit tag.
            Ok(Value::I32(unsafe { record.value.i32_value }))
        }
        TAG_I64 => {
            // SAFETY: The union field is selected by the explicit tag.
            Ok(Value::I64(unsafe { record.value.i64_value }))
        }
        TAG_F64 => {
            // SAFETY: The union field is selected by the explicit tag.
            Ok(Value::F64(unsafe { record.value.f64_value }))
        }
        TAG_UTF8 | TAG_BYTES => {
            // SAFETY: The union field is selected by the explicit tag.
            let slice = unsafe { record.value.slice };
            if slice.length > 0 && slice.data.is_null() {
                return Err(NexaFfiStatus::InvalidValue);
            }
            *byte_count = byte_count
                .checked_add(slice.length as usize)
                .filter(|total| *total <= MAX_EFFECT_BYTES)
                .ok_or(NexaFfiStatus::InvalidCount)?;
            // SAFETY: Readability and lifetime are caller obligations. Empty
            // values avoid `from_raw_parts`' non-null requirement.
            let bytes = if slice.length == 0 {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(slice.data, slice.length as usize) }
            };
            if record.value_tag == TAG_UTF8 {
                std::str::from_utf8(bytes)
                    .map(|value| Value::String(value.to_owned()))
                    .map_err(|_| NexaFfiStatus::InvalidValue)
            } else {
                Ok(Value::Bytes(bytes.to_vec()))
            }
        }
        // NULL and F32 do not have VM effect representations.
        _ => Err(NexaFfiStatus::InvalidValue),
    }
}

fn encode_vm_value(value: &Value, output: &mut Vec<u8>) -> Result<(), NexaFfiStatus> {
    // Generic portable TLV marshalling (shared with NXVS composites):
    // scalars keep their historical NXEF bytes; record/enum/list/
    // optional values ride the composite extension tag. Heap objects
    // and closures cannot cross the host boundary.
    if matches!(value, Value::Object { .. } | Value::Closure { .. }) {
        return Err(NexaFfiStatus::InvalidValue);
    }
    let start = output.len();
    output.extend_from_slice(&[0; 8]);
    let tag =
        nexa_vm::append_portable_value(value, output).map_err(|_| NexaFfiStatus::InvalidValue)?;
    let len = u32::try_from(output.len() - start - 8).map_err(|_| NexaFfiStatus::InvalidCount)?;
    output[start] = tag;
    output[start + 4..start + 8].copy_from_slice(&len.to_le_bytes());
    Ok(())
}

fn encode_nxef(
    token: NexaEffectTokenV1,
    capability: nexa_bytecode::CapabilityId,
    effect_flags: u32,
    arguments: &[Value],
) -> Result<Vec<u8>, NexaFfiStatus> {
    if effect_flags & !0b11 != 0 {
        return Err(NexaFfiStatus::InvalidValue);
    }
    let argument_count = u32::try_from(arguments.len()).map_err(|_| NexaFfiStatus::InvalidCount)?;
    let mut output = Vec::with_capacity(64 + arguments.len() * 16);
    output.extend_from_slice(b"NXEF");
    output.extend_from_slice(&1u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&64u32.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&token.runtime_instance.to_le_bytes());
    output.extend_from_slice(&token.generation.to_le_bytes());
    output.extend_from_slice(&token.task_id.to_le_bytes());
    output.extend_from_slice(&token.request_id.to_le_bytes());
    output.extend_from_slice(&capability.0.to_le_bytes());
    output.extend_from_slice(&effect_flags.to_le_bytes());
    output.extend_from_slice(&argument_count.to_le_bytes());
    output.extend_from_slice(&[0; 4]);
    for argument in arguments {
        encode_vm_value(argument, &mut output)?;
        if output.len() - 64 > MAX_EFFECT_BYTES {
            return Err(NexaFfiStatus::InvalidCount);
        }
    }
    let len = (output.len() - 64) as u32;
    output[60..64].copy_from_slice(&len.to_le_bytes());
    Ok(output)
}

fn is_value_tag(tag: u8) -> bool {
    (TAG_BOOL..=TAG_BYTES).contains(&tag)
}

fn status_boundary(f: impl FnOnce() -> NexaFfiStatus) -> NexaFfiStatus {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(status) => status,
        Err(_) => NexaFfiStatus::Panic,
    }
}

/// Decodes and verifies the complete `.nxb` before replacing the active
/// program. Invalid input leaves the prior generation and program untouched.
///
/// # Safety
/// `runtime` must be a live handle. For nonzero `program_length`, `program`
/// must reference that many readable bytes until this call returns. No call
/// may race with handle destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_load_program_v1(
    runtime: *mut NexaRuntime,
    program: *const u8,
    program_length: u32,
    program_generation: u64,
) -> NexaFfiStatus {
    status_boundary(|| unsafe {
        load_program_at_revision(
            runtime,
            program,
            program_length,
            program_generation,
            0,
            |_, _, _| {},
        )
    })
}

/// Decodes and verifies the whole NXB and commits it with an explicit
/// development patch revision. Invalid input leaves the prior generation,
/// revision, and program untouched. The explicit revision is needed when a
/// reconnect receives an NXPF baseline after one or more ProgramDelta frames.
///
/// # Safety
/// `runtime` must be a live handle. For nonzero `program_length`, `program`
/// must reference that many readable bytes until this call returns. No call
/// may race with handle destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_load_program_at_revision_v1(
    runtime: *mut NexaRuntime,
    program: *const u8,
    program_length: u32,
    program_generation: u64,
    program_revision: u64,
) -> NexaFfiStatus {
    status_boundary(|| unsafe {
        load_program_at_revision(
            runtime,
            program,
            program_length,
            program_generation,
            program_revision,
            |_, _, _| {},
        )
    })
}

unsafe fn load_program_at_revision(
    runtime: *mut NexaRuntime,
    program: *const u8,
    program_length: u32,
    program_generation: u64,
    program_revision: u64,
    capture_input: impl FnOnce(&[u8], &NexaRuntime, &mut LoadedProgram),
) -> NexaFfiStatus {
    if runtime.is_null() || (program_length > 0 && program.is_null()) {
        return NexaFfiStatus::NullArgument;
    }
    if program_length as usize > nexa_program::MAX_PROGRAM_BYTES {
        return NexaFfiStatus::InvalidCount;
    }
    // SAFETY: Pointer readability and lifetime are caller obligations;
    // zero-length input avoids `from_raw_parts`' non-null requirement.
    let bytes = if program_length == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(program, program_length as usize) }
    };
    let decoded = match PortableProgram::decode(bytes) {
        Ok(program) => program,
        Err(_) => return NexaFfiStatus::InvalidProgram,
    };
    if decoded.manifest.minimum_runtime_abi > nexa_program::UNIVERSAL_OTA_RUNTIME_ABI
        || decoded.manifest.semantic_contract_version != 1
    {
        return NexaFfiStatus::InvalidProgram;
    }
    // SAFETY: Required by this function's handle contract.
    let runtime = unsafe { &*runtime };
    let mut state = match runtime.state.lock() {
        Ok(state) => state,
        Err(_) => return NexaFfiStatus::LockPoisoned,
    };
    if !state.async_tasks.is_empty() {
        return NexaFfiStatus::TaskLimit;
    }
    if state.program.is_some() && program_generation <= state.generation {
        return NexaFfiStatus::StaleGeneration;
    }
    if state.program.is_none() && program_generation < state.generation {
        return NexaFfiStatus::StaleGeneration;
    }
    let grants = match program_grants(&decoded, &state) {
        Ok(g) => g,
        Err(e) => return e,
    };
    let host = RegistryCapabilityHost::new(&grants);
    let vm = match verify_host_program(decoded.clone(), &host, HOST_NATIVE_FUNCTIONS) {
        Ok(vm) => vm,
        Err(_) => return NexaFfiStatus::InvalidProgram,
    };
    let mut initial_state = VerifiedProgram::initial_state(&decoded);
    // ABI 15 dynamic initializers (kind 10) populate initial state
    // slots before ABI 12 computed recompute functions (kind 9) run.
    {
        let mut startup_ids = extension_function_ids(&decoded, 10);
        startup_ids.extend(extension_function_ids(&decoded, 9));
        if !startup_ids.is_empty() {
            let mut recompute_host = RegistryCapabilityHost::with_runtime(
                &grants,
                &decoded.types_and_constants.types,
                state.core_state.clone(),
            );
            for function_id in startup_ids {
                let _ = vm.execute(function_id, &[], &mut initial_state, &mut recompute_host);
            }
            if let Some(updated_core) = recompute_host.core_state {
                state.core_state = updated_core;
            }
        }
    }
    state.generation = program_generation;
    state.revision = program_revision;
    state.state_revision = 0;
    state.snapshot_seeded = false;
    state.seed_window_closed = false;
    state.schema.clear();
    state.values.clear();
    state.declarations.clear();
    state.async_tasks.clear();
    state.effect_queue.clear();
    state.capability_grants = grants;
    state.navigation_events = Default::default();
    let mut loaded = LoadedProgram {
        #[cfg(feature = "ota-store")]
        mounted_input_digest: None,
        encoded: Default::default(),
        snapshot: None,
        program: decoded,
        vm,
        state: initial_state,
    };
    capture_input(bytes, runtime, &mut loaded);
    state.program = Some(loaded);
    NexaFfiStatus::Ok
}

/// Seeds the just-loaded candidate program's VM state from one bounded
/// NXVS v1/v2 snapshot, atomically: the snapshot is decoded and reconciled
/// against the candidate schema (exact full identity + type fingerprint;
/// fingerprint-changed/new slots take declared initializers) before any
/// state is swapped, so every failure leaves the loaded initial state
/// untouched. On success the runtime state revision becomes
/// `expected_state_revision` (the decoded header revision), so a following
/// `nexa_runtime_copy_program_snapshot_v1` observes the seeded values.
///
/// Contract: call after `nexa_runtime_load_program_at_revision_v1` and
/// before the first invoke or snapshot copy of that program. Seeding an
/// empty runtime, seeding twice, seeding after the window closed, or
/// seeding while async tasks are active is an error and changes nothing.
/// `expected_generation` must equal both the loaded program generation and
/// the snapshot header generation; `expected_state_revision` must equal
/// the snapshot header revision.
///
/// Status mapping: generation mismatch is `StaleGeneration`, revision
/// mismatch is `StaleState`, oversized input is `InvalidCount`, and
/// malformed/unrepresentable snapshot bytes are `InvalidValue`.
///
/// # Safety
/// `runtime` must be a live handle. For nonzero `snapshot_length`,
/// `snapshot` must reference that many readable bytes until this call
/// returns. No call may race with handle destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_seed_state_snapshot_v1(
    runtime: *mut NexaRuntime,
    snapshot: *const u8,
    snapshot_length: u32,
    expected_generation: u64,
    expected_state_revision: u64,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || (snapshot_length > 0 && snapshot.is_null()) {
            return NexaFfiStatus::NullArgument;
        }
        if snapshot_length == 0 {
            return NexaFfiStatus::InvalidCount;
        }
        if snapshot_length as usize > nexa_program::MAX_SNAPSHOT_TOTAL_BYTES {
            return NexaFfiStatus::InvalidCount;
        }
        // SAFETY: Pointer readability and lifetime are caller obligations;
        // the bounded length above was checked before forming the slice.
        let bytes = unsafe { std::slice::from_raw_parts(snapshot, snapshot_length as usize) };
        // Copy before locking so decode/reconcile never extends the borrow
        // of caller memory beyond this call's locked section.
        let owned = bytes.to_vec();
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if !state.async_tasks.is_empty() {
            return NexaFfiStatus::TaskLimit;
        }
        if state.snapshot_seeded || state.seed_window_closed {
            return NexaFfiStatus::InvalidValue;
        }
        let Some(loaded) = state.program.as_ref() else {
            return NexaFfiStatus::InvalidProgram;
        };
        if state.generation != expected_generation {
            return NexaFfiStatus::StaleGeneration;
        }
        let seeded = match loaded.vm.seed_state_from_snapshot_bytes(
            &owned,
            Some(expected_generation),
            Some(expected_state_revision),
        ) {
            Ok(state) => state,
            Err(nexa_vm::SnapshotCodecError::GenerationMismatch { .. }) => {
                return NexaFfiStatus::StaleGeneration;
            }
            Err(nexa_vm::SnapshotCodecError::StateRevisionMismatch { .. }) => {
                return NexaFfiStatus::StaleState;
            }
            Err(nexa_vm::SnapshotCodecError::Limit(_)) => {
                return NexaFfiStatus::InvalidCount;
            }
            Err(_) => return NexaFfiStatus::InvalidValue,
        };
        let Some(loaded) = state.program.as_mut() else {
            return NexaFfiStatus::InvalidProgram;
        };
        loaded.snapshot = None;
        loaded.state = seeded;
        state.state_revision = expected_state_revision;
        state.snapshot_seeded = true;
        NexaFfiStatus::Ok
    })
}

/// Applies a complete NXPD frame and VM-verifies its candidate before commit.
/// State values with an unchanged stable slot ID and verified type are copied
/// to the candidate VM. Any failure leaves the active program, revision,
/// generation, and state untouched.
///
/// Candidate capabilities must match host-owned grants already registered on
/// this runtime. On success, runtime generation advances independently from
/// the patch sequence token so stale native binding batches are rejected.
///
/// # Safety
/// `runtime` must be a live handle. For nonzero `delta_length`, `delta` must
/// reference that many readable bytes until this call returns. No call may
/// race with handle destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_apply_program_delta_v1(
    runtime: *mut NexaRuntime,
    delta: *const u8,
    delta_length: u32,
    program_generation: u64,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || (delta_length > 0 && delta.is_null()) {
            return NexaFfiStatus::NullArgument;
        }
        if delta_length as usize > nexa_program::MAX_DELTA_BYTES {
            return NexaFfiStatus::InvalidCount;
        }
        // SAFETY: Pointer readability and lifetime are caller obligations;
        // zero-length input avoids `from_raw_parts`' non-null requirement.
        let bytes = if delta_length == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(delta, delta_length as usize) }
        };
        let delta = match ProgramDelta::decode(bytes) {
            Ok(delta) => delta,
            Err(_) => return NexaFfiStatus::InvalidProgram,
        };
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if state.generation != program_generation {
            return NexaFfiStatus::StaleGeneration;
        }
        if !state.async_tasks.is_empty() {
            return NexaFfiStatus::TaskLimit;
        }
        let Some(active) = state.program.as_ref() else {
            return NexaFfiStatus::InvalidProgram;
        };
        let candidate = match delta.apply_to(&active.program, state.revision, &state.declarations) {
            Ok(candidate) => candidate,
            Err(DeltaApplyError::Sequence(_)) => return NexaFfiStatus::StaleGeneration,
            Err(DeltaApplyError::Program(_)) => return NexaFfiStatus::InvalidProgram,
        };
        let grants = match program_grants(&candidate.program, &state) {
            Ok(g) => g,
            Err(e) => return e,
        };
        let host = RegistryCapabilityHost::new(&grants);
        let next_vm = match VerifiedProgram::verify_fork_ref_with_host(
            &active.vm,
            &candidate.program,
            VmLimits::default(),
            &host,
        ) {
            Ok(vm) => vm,
            Err(_) => return NexaFfiStatus::InvalidProgram,
        };
        let mut next_vm_state = match next_vm.reconcile_state(&active.vm, &active.state) {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::InvalidProgram,
        };
        // ABI 12 computed slots: re-run synthesized recompute
        // functions (extension kind 9) so materialized values match
        // the patched program before the candidate is published.
        // Best-effort: a failing recompute keeps the reconciled
        // slot value until the next mutation refreshes it.
        let recompute_ids = extension_recompute_ids(&candidate.program);
        if !recompute_ids.is_empty() {
            let mut recompute_host = RegistryCapabilityHost::with_runtime(
                &grants,
                &candidate.program.types_and_constants.types,
                state.core_state.clone(),
            );
            for function_id in recompute_ids {
                let _ = next_vm.execute(function_id, &[], &mut next_vm_state, &mut recompute_host);
            }
        }
        let Some(next_generation) = state.generation.checked_add(1) else {
            return NexaFfiStatus::InvalidCount;
        };

        state.generation = next_generation;
        state.revision = candidate.revision;
        state.state_revision = 0;
        // A delta candidate is reconciled during apply; it is not seedable.
        state.snapshot_seeded = true;
        state.seed_window_closed = true;
        state.schema.clear();
        state.values.clear();
        state.declarations = candidate.declarations;
        state.async_tasks.clear();
        state.effect_queue.clear();
        state.capability_grants = grants;
        state.navigation_events = Default::default();
        state.program = Some(LoadedProgram {
            #[cfg(feature = "ota-store")]
            mounted_input_digest: None,
            encoded: Default::default(),
            snapshot: None,
            program: candidate.program,
            vm: next_vm,
            state: next_vm_state,
        });
        NexaFfiStatus::Ok
    })
}

/// Prepares a verified program-delta candidate without changing the active
/// runtime. The caller owns the returned handle and must destroy it unless it
/// becomes the host's active handle after native view preparation.
///
/// # Safety
/// `active` must be a live handle. For nonzero `delta_length`, `delta` must
/// reference that many readable bytes until this call returns. `out_candidate`
/// must point to writable pointer storage. No call may race with handle
/// destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_fork_program_delta_v1(
    active: *mut NexaRuntime,
    delta: *const u8,
    delta_length: u32,
    expected_generation: u64,
    out_candidate: *mut *mut NexaRuntime,
) -> NexaFfiStatus {
    status_boundary(|| {
        if out_candidate.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_candidate, ptr::null_mut()) };
        if active.is_null() || (delta_length > 0 && delta.is_null()) {
            return NexaFfiStatus::NullArgument;
        }
        if delta_length as usize > nexa_program::MAX_DELTA_BYTES {
            return NexaFfiStatus::InvalidCount;
        }
        let bytes = if delta_length == 0 {
            &[]
        } else {
            // SAFETY: Pointer readability and lifetime are caller obligations.
            unsafe { std::slice::from_raw_parts(delta, delta_length as usize) }
        };
        let delta = match ProgramDelta::decode(bytes) {
            Ok(delta) => delta,
            Err(_) => return NexaFfiStatus::InvalidProgram,
        };
        // SAFETY: Required by this function's handle contract.
        let active = unsafe { &*active };
        let state = match active.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if !state.async_tasks.is_empty() {
            return NexaFfiStatus::TaskLimit;
        }
        let candidate_state = match prepare_program_delta(&state, delta, expected_generation) {
            Ok(candidate) => candidate,
            Err(status) => return status,
        };
        let candidate = match catch_unwind(|| {
            Box::into_raw(Box::new(NexaRuntime {
                runtime_instance: next_runtime_instance(),
                state: Mutex::new(candidate_state),
            }))
        }) {
            Ok(candidate) => candidate,
            Err(_) => return NexaFfiStatus::Panic,
        };
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_candidate, candidate) };
        NexaFfiStatus::Ok
    })
}

/// Returns the sequence-token revision of the active portable program.
///
/// # Safety
/// `runtime` must be live and `out_revision` must point to writable storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_program_revision_v1(
    runtime: *mut NexaRuntime,
    out_revision: *mut u64,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || out_revision.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if state.program.is_none() {
            return NexaFfiStatus::InvalidProgram;
        }
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_revision, state.revision) };
        NexaFfiStatus::Ok
    })
}

/// Builds the deterministic `.nxb` and current VM state snapshots while the
/// runtime is locked. The state payload is bounded by the portable snapshot
/// limits and uses the `NXVS` v2 wire format (full `StateIdentity` per
/// record; see `nexa-vm`'s snapshot codec).
type SnapshotBuffers = (Arc<Vec<u8>>, Arc<Vec<u8>>);
fn encode_program_snapshot(state: &mut RuntimeState) -> Result<SnapshotBuffers, NexaFfiStatus> {
    let loaded = state
        .program
        .as_mut()
        .ok_or(NexaFfiStatus::InvalidProgram)?;
    let program = if let Some(bytes) = loaded.encoded.get() {
        bytes.clone()
    } else {
        let bytes = Arc::new(
            loaded
                .program
                .encode_validated()
                .map_err(|_| NexaFfiStatus::InvalidProgram)?,
        );
        if bytes.len() > nexa_program::MAX_PROGRAM_BYTES {
            return Err(NexaFfiStatus::InvalidCount);
        }
        loaded.encoded.get_or_init(|| bytes).clone()
    };
    if let Some((revision, values)) = &loaded.snapshot
        && *revision == state.state_revision
    {
        return Ok((program, values.clone()));
    }
    let values = Arc::new(
        nexa_vm::encode_state_snapshot(
            &loaded.state,
            &loaded.vm,
            state.generation,
            state.state_revision,
        )
        .map_err(|error| match error {
            nexa_vm::SnapshotCodecError::Limit(_) => NexaFfiStatus::InvalidCount,
            _ => NexaFfiStatus::InvalidProgram,
        })?,
    );
    loaded.snapshot = Some((state.state_revision, values.clone()));
    Ok((program, values))
}

fn prepare_program_delta(
    state: &RuntimeState,
    delta: ProgramDelta,
    expected_generation: u64,
) -> Result<RuntimeState, NexaFfiStatus> {
    if state.generation != expected_generation {
        return Err(NexaFfiStatus::StaleGeneration);
    }
    let active = state
        .program
        .as_ref()
        .ok_or(NexaFfiStatus::InvalidProgram)?;
    let candidate = delta
        .apply_to(&active.program, state.revision, &state.declarations)
        .map_err(|error| match error {
            DeltaApplyError::Sequence(_) => NexaFfiStatus::StaleGeneration,
            DeltaApplyError::Program(_) => NexaFfiStatus::InvalidProgram,
        })?;
    let grants = program_grants(&candidate.program, state)?;
    let mut host = RegistryCapabilityHost::new(&grants);
    let next_vm = VerifiedProgram::verify_fork_ref_with_host(
        &active.vm,
        &candidate.program,
        VmLimits::default(),
        &host,
    )
    .map_err(|_| NexaFfiStatus::InvalidProgram)?;
    let mut next_vm_state = next_vm
        .reconcile_state(&active.vm, &active.state)
        .map_err(|_| NexaFfiStatus::InvalidProgram)?;
    let generation = state
        .generation
        .checked_add(1)
        .ok_or(NexaFfiStatus::InvalidCount)?;
    if let Some(entries) = speculative_recompute_ids(&candidate.program) {
        // Never run host effects, native hooks or tasks in the provisional
        // runtime. If the batch cannot run, keep the reconciled state rather
        // than publishing partial writes or changing the active runtime.
        let _ = next_vm.execute_state_only_batch(&entries, &mut next_vm_state, &mut host);
    }
    Ok(RuntimeState {
        generation,
        revision: candidate.revision,
        state_revision: 0,
        // A forked delta candidate is reconciled during preparation.
        snapshot_seeded: true,
        seed_window_closed: true,
        schema: BTreeMap::new(),
        values: BTreeMap::new(),
        declarations: candidate.declarations,
        navigation_enabled: state.navigation_enabled,
        capability_grants: grants,
        async_tasks: BTreeMap::new(),
        effect_queue: VecDeque::new(),
        next_task_id: 0,
        task_ids_exhausted: false,
        program: Some(LoadedProgram {
            #[cfg(feature = "ota-store")]
            mounted_input_digest: None,
            encoded: Default::default(),
            snapshot: None,
            program: candidate.program,
            vm: next_vm,
            state: next_vm_state,
        }),
        navigation_events: Default::default(),
        core_state: state.core_state.clone(),
    })
}

fn ranges_overlap(a: *const u8, a_length: usize, b: *const u8, b_length: usize) -> bool {
    if a_length == 0 || b_length == 0 {
        return false;
    }
    let a_start = a as usize;
    let b_start = b as usize;
    let Some(a_end) = a_start.checked_add(a_length) else {
        return true;
    };
    let Some(b_end) = b_start.checked_add(b_length) else {
        return true;
    };
    a_start < b_end && b_start < a_end
}

/// Returns the exact output capacities needed for a consistent program and
/// VM-state copy. The pair is encoded under one runtime lock.
///
/// # Safety
/// `runtime` must be a live handle and `out_info` must point to writable
/// storage for one `NexaRuntimeSnapshotInfo`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_program_snapshot_info_v1(
    runtime: *mut NexaRuntime,
    out_info: *mut NexaRuntimeSnapshotInfo,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || out_info.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        let (program, values) = match encode_program_snapshot(&mut state) {
            Ok(snapshot) => snapshot,
            Err(status) => return status,
        };
        let Ok(program_length) = u32::try_from(program.len()) else {
            return NexaFfiStatus::InvalidCount;
        };
        let Ok(state_length) = u32::try_from(values.len()) else {
            return NexaFfiStatus::InvalidCount;
        };
        let info = NexaRuntimeSnapshotInfo {
            generation: state.generation,
            state_revision: state.state_revision,
            program_length,
            state_length,
        };
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(out_info, info) };
        NexaFfiStatus::Ok
    })
}

/// Copies the canonical `.nxb` and `NXVS` state snapshot from one locked
/// runtime generation/revision. If either capacity is short, it reports both
/// required lengths and copies neither buffer.
///
/// # Safety
/// `runtime` must be live. Required-length pointers must be writable and
/// aligned. Each nonempty output must be writable for its declared capacity;
/// the two output ranges must not overlap. No call may race with destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_copy_program_snapshot_v1(
    runtime: *mut NexaRuntime,
    expected_generation: u64,
    expected_state_revision: u64,
    program_output: *mut u8,
    program_capacity: u32,
    required_program_length: *mut u32,
    state_output: *mut u8,
    state_capacity: u32,
    required_state_length: *mut u32,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || required_program_length.is_null() || required_state_length.is_null()
        {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if state.program.is_none() {
            return NexaFfiStatus::InvalidProgram;
        }
        if state.generation != expected_generation {
            return NexaFfiStatus::StaleGeneration;
        }
        if state.state_revision != expected_state_revision {
            return NexaFfiStatus::StaleState;
        }
        let required_program_length_bytes = required_program_length.cast::<u8>() as *const u8;
        let required_state_length_bytes = required_state_length.cast::<u8>() as *const u8;
        if ranges_overlap(
            program_output,
            program_capacity as usize,
            state_output,
            state_capacity as usize,
        ) || ranges_overlap(
            program_output,
            program_capacity as usize,
            required_program_length_bytes,
            std::mem::size_of::<u32>(),
        ) || ranges_overlap(
            program_output,
            program_capacity as usize,
            required_state_length_bytes,
            std::mem::size_of::<u32>(),
        ) || ranges_overlap(
            state_output,
            state_capacity as usize,
            required_program_length_bytes,
            std::mem::size_of::<u32>(),
        ) || ranges_overlap(
            state_output,
            state_capacity as usize,
            required_state_length_bytes,
            std::mem::size_of::<u32>(),
        ) || ranges_overlap(
            required_program_length_bytes,
            std::mem::size_of::<u32>(),
            required_state_length_bytes,
            std::mem::size_of::<u32>(),
        ) {
            return NexaFfiStatus::InvalidValue;
        }
        let (program, values) = match encode_program_snapshot(&mut state) {
            Ok(snapshot) => snapshot,
            Err(status) => return status,
        };
        let Ok(program_length) = u32::try_from(program.len()) else {
            return NexaFfiStatus::InvalidCount;
        };
        let Ok(state_length) = u32::try_from(values.len()) else {
            return NexaFfiStatus::InvalidCount;
        };
        // SAFETY: Writable output storage is a caller obligation.
        unsafe {
            ptr::write_unaligned(required_program_length, program_length);
            ptr::write_unaligned(required_state_length, state_length);
        }
        if program_capacity < program_length || state_capacity < state_length {
            return NexaFfiStatus::BufferTooSmall;
        }
        if (program_length > 0 && program_output.is_null())
            || (state_length > 0 && state_output.is_null())
        {
            return NexaFfiStatus::NullArgument;
        }
        state.seed_window_closed = true;
        drop(state);
        if program_length > 0 {
            // SAFETY: Caller guarantees writable, nonoverlapping output storage.
            unsafe {
                ptr::copy_nonoverlapping(program.as_ptr(), program_output, program_length as usize)
            };
        }
        if state_length > 0 {
            // SAFETY: Caller guarantees writable, nonoverlapping output storage.
            unsafe {
                ptr::copy_nonoverlapping(values.as_ptr(), state_output, state_length as usize)
            };
        }
        NexaFfiStatus::Ok
    })
}

/// Copy only NXVS after the host has mounted the immutable program for
/// this generation. Exact length comes from program_snapshot_info_v1.
///
/// # Safety
/// The runtime must be live and output must be writable for length bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_copy_state_snapshot_v1(
    runtime: *mut NexaRuntime,
    generation: u64,
    revision: u64,
    output: *mut u8,
    length: u32,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || output.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: The caller guarantees a live handle.
        let runtime = unsafe { &*runtime };
        let Ok(mut state) = runtime.state.lock() else {
            return NexaFfiStatus::LockPoisoned;
        };
        if generation != state.generation {
            return NexaFfiStatus::StaleGeneration;
        }
        if revision != state.state_revision {
            return NexaFfiStatus::StaleState;
        }
        let (_, values) = match encode_program_snapshot(&mut state) {
            Ok(buffers) => buffers,
            Err(e) => return e,
        };
        if length as usize != values.len() {
            return NexaFfiStatus::InvalidCount;
        }
        state.seed_window_closed = true;
        drop(state);
        // SAFETY: Capacity is exact. The Arc keeps private storage alive after unlock.
        unsafe { ptr::copy_nonoverlapping(values.as_ptr(), output, values.len()) };
        NexaFfiStatus::Ok
    })
}

/// Copies portable program counts and generation into a fixed-width record.
///
/// # Safety
/// `runtime` must be a live handle and `out_info` must point to writable,
/// correctly aligned storage for one [`NexaRuntimeProgramInfo`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_program_info_v1(
    runtime: *mut NexaRuntime,
    out_info: *mut NexaRuntimeProgramInfo,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || out_info.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        let Some(loaded) = &state.program else {
            return NexaFfiStatus::InvalidProgram;
        };
        let node_count: usize = loaded.program.templates.iter().map(|t| t.nodes.len()).sum();
        let info = NexaRuntimeProgramInfo {
            generation: state.generation,
            app_identity_length: loaded
                .program
                .manifest
                .app_identity
                .len()
                .min(u32::MAX as usize) as u32,
            template_count: loaded.program.templates.len().min(u32::MAX as usize) as u32,
            node_count: node_count.min(u32::MAX as usize) as u32,
            function_count: loaded.program.functions.len().min(u32::MAX as usize) as u32,
            state_slot_count: loaded
                .program
                .state_schema
                .slots
                .len()
                .min(u32::MAX as usize) as u32,
            capability_count: loaded.program.capabilities.len().min(u32::MAX as usize) as u32,
        };
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write(out_info, info) };
        NexaFfiStatus::Ok
    })
}

/// Copies the active program's UTF-8 app identity. On insufficient capacity,
/// reports the required byte count and copies nothing.
///
/// # Safety
/// `runtime` must be live. `required_length` must be writable and aligned.
/// When the active identity is nonempty and capacity is sufficient, `output`
/// must reference writable storage of at least `output_capacity` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_copy_app_identity_v1(
    runtime: *mut NexaRuntime,
    output: *mut u8,
    output_capacity: u32,
    required_length: *mut u32,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || required_length.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        let Some(loaded) = &state.program else {
            return NexaFfiStatus::InvalidProgram;
        };
        let identity = loaded.program.manifest.app_identity.as_bytes();
        let required = identity.len().min(u32::MAX as usize) as u32;
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(required_length, required) };
        if output_capacity < required {
            return NexaFfiStatus::BufferTooSmall;
        }
        if required > 0 && output.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        if required > 0 {
            // SAFETY: The caller provides writable capacity after this check.
            unsafe { ptr::copy_nonoverlapping(identity.as_ptr(), output, required as usize) };
        }
        NexaFfiStatus::Ok
    })
}

/// Executes a zero-argument verified VM function. Scalar results are returned
/// inline; strings and bytes are copied into the caller's output buffer.
/// Execution happens on a cloned state and commits only after result copying
/// succeeds, so a short output buffer cannot partially apply VM state writes.
///
/// # Safety
/// `runtime` must be live, `out_value` and `required_length` must be writable
/// aligned storage, and any nonnull output buffer must be writable for its
/// declared capacity. No call may race with handle destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_invoke_v1(
    runtime: *mut NexaRuntime,
    function_id: u32,
    out_value: *mut NexaVmResult,
    output: *mut u8,
    output_capacity: u32,
    required_length: *mut u32,
) -> NexaFfiStatus {
    unsafe {
        invoke_with_args(
            runtime,
            function_id,
            &[],
            out_value,
            output,
            output_capacity,
            required_length,
        )
    }
}

/// Executes a verified VM function with explicit typed arguments.
///
/// # Safety
/// `runtime`, `out_value`, `required_length`, and (for nonzero counts) `arguments`
/// and `output` must satisfy the crate's pointer readability/writability contracts.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_invoke_args_v1(
    runtime: *mut NexaRuntime,
    function_id: u32,
    arguments: *const NexaValueV1,
    argument_count: u32,
    out_value: *mut NexaVmResult,
    output: *mut u8,
    output_capacity: u32,
    required_length: *mut u32,
) -> NexaFfiStatus {
    if argument_count > 256 {
        return NexaFfiStatus::InvalidCount;
    }
    if argument_count > 0 && arguments.is_null() {
        return NexaFfiStatus::NullArgument;
    }
    if argument_count > 0
        && !(arguments as usize).is_multiple_of(std::mem::align_of::<NexaValueV1>())
    {
        return NexaFfiStatus::InvalidValue;
    }
    let records = if argument_count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(arguments, argument_count as usize) }
    };
    let mut copied_arguments = Vec::with_capacity(records.len());
    let mut byte_count = 0usize;
    for record in records {
        match decode_vm_value(record, &mut byte_count) {
            Ok(value) => copied_arguments.push(value),
            Err(status) => return status,
        }
    }
    unsafe {
        invoke_with_args(
            runtime,
            function_id,
            &copied_arguments,
            out_value,
            output,
            output_capacity,
            required_length,
        )
    }
}

unsafe fn invoke_with_args(
    runtime: *mut NexaRuntime,
    function_id: u32,
    args: &[Value],
    out_value: *mut NexaVmResult,
    output: *mut u8,
    output_capacity: u32,
    required_length: *mut u32,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || out_value.is_null() || required_length.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        let Some(next_state_revision) = state.state_revision.checked_add(1) else {
            return NexaFfiStatus::InvalidCount;
        };
        let grants = state.capability_grants.clone();
        let available = MAX_ASYNC_TASKS - state.navigation_events.len();
        let core_snapshot = state.core_state.clone();
        let (result, events, updated_core, next_state) = {
            let Some(loaded) = state.program.as_mut() else {
                return NexaFfiStatus::InvalidProgram;
            };
            let mut next_state = loaded.state.clone();
            let mut host = RegistryCapabilityHost::with_runtime(
                &grants,
                &loaded.program.types_and_constants.types,
                core_snapshot,
            );
            let result = match loaded.vm.execute(
                nexa_bytecode::FunctionId(function_id),
                args,
                &mut next_state,
                &mut host,
            ) {
                Ok(value) => value,
                Err(nexa_vm::VmError::UnknownFunction(_)) => return NexaFfiStatus::InvalidFunction,
                Err(
                    nexa_vm::VmError::EntryArgumentCount { .. }
                    | nexa_vm::VmError::EntryArgumentType { .. },
                ) => return NexaFfiStatus::InvalidValue,
                Err(nexa_vm::VmError::StepLimitExceeded) => {
                    eprintln!(
                        "nexa-runtime-ffi: VM step or wall-clock limit exceeded; state changes rolled back"
                    );
                    return NexaFfiStatus::VmFailure;
                }
                Err(_) => return NexaFfiStatus::VmFailure,
            };
            (result, host.navigation_events, host.core_state, next_state)
        };
        let (tag, payload, bytes) = match result {
            None => (TAG_NULL, NexaValuePayload { i64_value: 0 }, None),
            Some(Value::Bool(value)) => (
                TAG_BOOL,
                NexaValuePayload {
                    boolean_value: u8::from(value),
                },
                None,
            ),
            Some(Value::I32(value)) => (TAG_I32, NexaValuePayload { i32_value: value }, None),
            Some(Value::I64(value)) => (TAG_I64, NexaValuePayload { i64_value: value }, None),
            Some(Value::F64(value)) => (TAG_F64, NexaValuePayload { f64_value: value }, None),
            Some(Value::String(value)) => (
                TAG_UTF8,
                NexaValuePayload { i64_value: 0 },
                Some(value.into_bytes()),
            ),
            Some(Value::Bytes(value)) => {
                (TAG_BYTES, NexaValuePayload { i64_value: 0 }, Some(value))
            }
            Some(Value::Record { .. })
            | Some(Value::Enum { .. })
            | Some(Value::List(_))
            | Some(Value::Optional(_))
            | Some(Value::Object { .. })
            | Some(Value::Closure { .. }) => {
                return NexaFfiStatus::InvalidValue;
            }
        };
        let byte_count = bytes.as_ref().map_or(0, Vec::len);
        if byte_count > u32::MAX as usize {
            return NexaFfiStatus::InvalidCount;
        }
        // SAFETY: Writable output storage is a caller obligation.
        unsafe { ptr::write_unaligned(required_length, byte_count as u32) };
        if byte_count > output_capacity as usize {
            return NexaFfiStatus::BufferTooSmall;
        }
        if byte_count > 0 && output.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        if let Some(bytes) = &bytes {
            // SAFETY: The caller provides writable capacity after this check.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), output, bytes.len()) };
        }
        // SAFETY: Writable result storage is a caller obligation.
        unsafe {
            ptr::write_unaligned(
                out_value,
                NexaVmResult {
                    value_tag: tag,
                    reserved: [0; 3],
                    value: payload,
                },
            )
        };
        if events.len() > available {
            return NexaFfiStatus::TaskLimit;
        }
        if let Some(loaded) = state.program.as_mut() {
            loaded.state = next_state;
        }
        state.navigation_events.extend(events);
        if let Some(updated_core) = updated_core {
            state.core_state = updated_core;
        }
        state.state_revision = next_state_revision;
        state.seed_window_closed = true;
        NexaFfiStatus::Ok
    })
}

/// Configures the host sandbox root used by Path/File/Storage core capabilities.
///
/// # Safety
/// `runtime` must be a live handle and `root_path` must refer to readable UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_set_sandbox_root_v1(
    runtime: *mut NexaRuntime,
    root_path: NexaByteSlice,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || (root_path.length > 0 && root_path.data.is_null()) {
            return NexaFfiStatus::NullArgument;
        }
        if root_path.length == 0 || root_path.length > 4096 {
            return NexaFfiStatus::InvalidCount;
        }
        let slice = unsafe { std::slice::from_raw_parts(root_path.data, root_path.length as usize) };
        let Ok(path_str) = std::str::from_utf8(slice) else {
            return NexaFfiStatus::InvalidValue;
        };
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        state.core_state.sandbox_root = std::path::PathBuf::from(path_str);
        NexaFfiStatus::Ok
    })
}

/// Updates host layout and environment metrics queried by Env capabilities.
///
/// # Safety
/// `runtime` must be a live handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_set_env_metrics_v1(
    runtime: *mut NexaRuntime,
    screen_width: f64,
    screen_height: f64,
    is_dark_mode: u8,
    can_go_back: u8,
    inset_top: f64,
    inset_bottom: f64,
    inset_leading: f64,
    inset_trailing: f64,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        state.core_state.env = core_capabilities::HostEnvMetrics {
            screen_width,
            screen_height,
            is_dark_mode: is_dark_mode != 0,
            can_go_back: can_go_back != 0,
            inset_top,
            inset_bottom,
            inset_leading,
            inset_trailing,
        };
        NexaFfiStatus::Ok
    })
}

fn allocate_task_id(state: &mut RuntimeState) -> Result<u64, NexaFfiStatus> {
    if state.task_ids_exhausted {
        return Err(NexaFfiStatus::TaskLimit);
    }
    let task_id = if state.next_task_id == 0 {
        1
    } else {
        state.next_task_id
    };
    if task_id == u64::MAX {
        state.task_ids_exhausted = true;
        state.next_task_id = 0;
    } else {
        state.next_task_id = task_id + 1;
    }
    Ok(task_id)
}

fn effect_token_for(
    runtime: &NexaRuntime,
    generation: u64,
    task: u64,
    request: u64,
) -> NexaEffectTokenV1 {
    NexaEffectTokenV1 {
        runtime_instance: runtime.runtime_instance,
        generation,
        task_id: task,
        request_id: request,
    }
}

unsafe fn clear_async_start_outputs(out_task: *mut NexaTaskTokenV1, out_completed: *mut u8) {
    // SAFETY: Callers invoke this only after checking both pointers and that
    // their writable ranges do not overlap.
    unsafe {
        ptr::write_unaligned(out_task, NexaTaskTokenV1::default());
        ptr::write_unaligned(out_completed, 0);
    }
}

/// Starts an async entry and runs it until the first host effect or completion.
/// Arguments and their slices are copied before returning. State commits only
/// when the VM completes or yields a queued effect.
///
/// # Safety
/// `runtime` must be live. Nonzero argument arrays and their tagged string or
/// byte slices must be readable until return. `owner`, `out_task`, and
/// `out_completed` must point to records writable/readable for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_start_async_v1(
    runtime: *mut NexaRuntime,
    function_id: u32,
    arguments: *const NexaValueV1,
    argument_count: u32,
    owner: *const NexaTaskOwnerV1,
    out_task: *mut NexaTaskTokenV1,
    out_completed: *mut u8,
) -> NexaFfiStatus {
    status_boundary(|| {
        if out_task.is_null() || out_completed.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        if ranges_overlap(
            out_task.cast::<u8>(),
            std::mem::size_of::<NexaTaskTokenV1>(),
            out_completed,
            std::mem::size_of::<u8>(),
        ) {
            return NexaFfiStatus::InvalidValue;
        }
        if argument_count > 256 {
            // SAFETY: Output pointers were checked for null and overlap.
            unsafe { clear_async_start_outputs(out_task, out_completed) };
            return NexaFfiStatus::InvalidCount;
        }
        if owner.is_null() || (argument_count > 0 && arguments.is_null()) {
            // SAFETY: Output pointers were checked for null and overlap.
            unsafe { clear_async_start_outputs(out_task, out_completed) };
            return NexaFfiStatus::NullArgument;
        }
        if argument_count > 0
            && !(arguments as usize).is_multiple_of(std::mem::align_of::<NexaValueV1>())
        {
            // SAFETY: Output pointers were checked for null and overlap.
            unsafe { clear_async_start_outputs(out_task, out_completed) };
            return NexaFfiStatus::InvalidValue;
        }
        let records = if argument_count == 0 {
            &[]
        } else {
            // SAFETY: Caller guarantees a readable array; count is bounded.
            unsafe { std::slice::from_raw_parts(arguments, argument_count as usize) }
        };
        let mut copied_arguments = Vec::with_capacity(records.len());
        let mut byte_count = 0usize;
        for record in records {
            match decode_vm_value(record, &mut byte_count) {
                Ok(value) => copied_arguments.push(value),
                Err(status) => {
                    // The invalid record and all earlier borrowed slices have
                    // already been consumed; no later input is read.
                    unsafe { clear_async_start_outputs(out_task, out_completed) };
                    return status;
                }
            }
        }
        // SAFETY: Caller guarantees one readable owner record.
        let owner = unsafe { ptr::read_unaligned(owner) };
        // SAFETY: Output pointers were checked for null and overlap. All
        // borrowed input values and the owner have been copied by this point.
        unsafe { clear_async_start_outputs(out_task, out_completed) };
        if runtime.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        let Some(loaded) = state.program.as_ref() else {
            return NexaFfiStatus::InvalidProgram;
        };
        match loaded
            .vm
            .async_entry_kind(nexa_bytecode::FunctionId(function_id))
        {
            None => return NexaFfiStatus::InvalidFunction,
            Some(false) => return NexaFfiStatus::NotAsync,
            Some(true) => {}
        }
        if state.async_tasks.len() >= MAX_ASYNC_TASKS || state.effect_queue.len() >= MAX_ASYNC_TASKS
        {
            return NexaFfiStatus::TaskLimit;
        }
        let Some(next_state_revision) = state.state_revision.checked_add(1) else {
            return NexaFfiStatus::InvalidCount;
        };
        let task_id = match allocate_task_id(&mut state) {
            Ok(task_id) => task_id,
            Err(status) => return status,
        };
        let generation = state.generation;
        let runtime_instance = runtime.runtime_instance;
        let grants = state.capability_grants.clone();
        let core_snapshot = state.core_state.clone();
        let (outcome, next_state, events, updated_core) = {
            let Some(loaded) = state.program.as_mut() else {
                return NexaFfiStatus::InvalidProgram;
            };
            let mut next_state = loaded.state.clone();
            let mut host = RegistryCapabilityHost::with_runtime(
                &grants,
                &loaded.program.types_and_constants.types,
                core_snapshot,
            );
            match loaded.vm.start_async(
                nexa_bytecode::FunctionId(function_id),
                &copied_arguments,
                &mut next_state,
                &mut host,
            ) {
                Ok(outcome) => (outcome, next_state, host.navigation_events, host.core_state),
                Err(nexa_vm::VmError::UnknownFunction(_)) => {
                    return NexaFfiStatus::InvalidFunction;
                }
                Err(
                    nexa_vm::VmError::EntryArgumentCount { .. }
                    | nexa_vm::VmError::EntryArgumentType { .. },
                ) => {
                    return NexaFfiStatus::InvalidValue;
                }
                Err(_) => return NexaFfiStatus::VmFailure,
            }
        };
        let task_token = NexaTaskTokenV1 {
            runtime_instance,
            generation,
            task_id,
        };
        if events.len() > MAX_ASYNC_TASKS - state.navigation_events.len() {
            return NexaFfiStatus::TaskLimit;
        }
        match outcome {
            AsyncOutcome::Complete { value: None } => {
                if let Some(loaded) = state.program.as_mut() {
                    loaded.state = next_state;
                }
                if let Some(c) = updated_core {
                    state.core_state = c;
                }
                state.navigation_events.extend(events);
                state.state_revision = next_state_revision;
                state.seed_window_closed = true;
                // SAFETY: Output pointers were checked before the VM ran.
                unsafe {
                    ptr::write_unaligned(out_task, task_token);
                    ptr::write_unaligned(out_completed, 1);
                }
                NexaFfiStatus::Ok
            }
            AsyncOutcome::Complete { value: Some(_) } => NexaFfiStatus::VmFailure,
            AsyncOutcome::Pending { task, effect } => {
                if effect.request_id == 0 || state.effect_queue.len() >= MAX_ASYNC_TASKS {
                    return NexaFfiStatus::TaskLimit;
                }
                let Some(grant) = grants.get(&effect.capability) else {
                    return NexaFfiStatus::CapabilityDenied;
                };
                let effect_wire = match encode_nxef(
                    effect_token_for(runtime, generation, task_id, effect.request_id),
                    effect.capability,
                    grant.effect_flags,
                    &effect.arguments,
                ) {
                    Ok(wire) => wire,
                    Err(status) => return status,
                };
                if let Some(loaded) = state.program.as_mut() {
                    loaded.state = next_state;
                }
                if let Some(c) = updated_core {
                    state.core_state = c;
                }
                state.navigation_events.extend(events);
                state.state_revision = next_state_revision;
                state.seed_window_closed = true;
                state.async_tasks.insert(
                    task_id,
                    ActiveAsyncTask {
                        _owner: owner,
                        task,
                        effect,
                        effect_wire,
                        effect_delivered: false,
                        background: false,
                    },
                );
                state.effect_queue.push_back(task_id);
                // SAFETY: Output pointers were checked before the VM ran.
                unsafe { ptr::write_unaligned(out_task, task_token) };
                NexaFfiStatus::Ok
            }
        }
    })
}

/// Drain VM spawn-registry continuations into the FFI effect queue
/// so host pumps service spawned children through the same
/// poll/resume path as entry tasks. Spawned task ids are namespaced
/// with the top bit set to avoid entry-task collisions; the
/// background-executor flag rides along for host routing.
fn drain_spawned_into_queue(
    state: &mut RuntimeState,
    runtime: &NexaRuntime,
) -> Result<(), NexaFfiStatus> {
    let mut drained: Vec<(u64, nexa_vm::AsyncTask, nexa_vm::AsyncEffect, bool)> = Vec::new();
    {
        let Some(loaded) = state.program.as_ref() else {
            return Ok(());
        };
        for handle in loaded.vm.spawned_handles() {
            if state.effect_queue.len() + drained.len() >= MAX_ASYNC_TASKS {
                break;
            }
            let task_id = handle | (1u64 << 63);
            if state.async_tasks.contains_key(&task_id) {
                continue;
            }
            let Some((effect, _background)) = loaded.vm.peek_spawned(handle) else {
                continue;
            };
            if !state.capability_grants.contains_key(&effect.capability) {
                return Err(NexaFfiStatus::CapabilityDenied);
            }
            let Some((task, taken_effect, background)) = loaded.vm.take_spawned_parts(handle)
            else {
                continue;
            };
            drained.push((task_id, task, taken_effect, background));
        }
    }
    for (task_id, task, effect, background) in drained {
        let Some(grant) = state.capability_grants.get(&effect.capability) else {
            return Err(NexaFfiStatus::CapabilityDenied);
        };
        let effect_wire = encode_nxef(
            effect_token_for(runtime, state.generation, task_id, effect.request_id),
            effect.capability,
            grant.effect_flags,
            &effect.arguments,
        )?;
        state.async_tasks.insert(
            task_id,
            ActiveAsyncTask {
                _owner: NexaTaskOwnerV1 {
                    declaration_owner: 0,
                    mounted_instance: 0,
                    cancellation_scope: 0,
                },
                task,
                effect,
                effect_wire,
                effect_delivered: false,
                background,
            },
        );
        state.effect_queue.push_back(task_id);
    }
    Ok(())
}

/// Returns one queued effect in canonical pointer-free NXEF v1 form. A short
/// buffer leaves the request queued; a successful copy marks it delivered.
///
/// # Safety
/// `runtime` must be live. `required_length` must be writable and the output
/// buffer writable for its declared capacity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_poll_effect_v1(
    runtime: *mut NexaRuntime,
    output: *mut u8,
    output_capacity: u32,
    required_length: *mut u32,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || required_length.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        if ranges_overlap(
            output,
            output_capacity as usize,
            required_length.cast::<u8>(),
            std::mem::size_of::<u32>(),
        ) {
            return NexaFfiStatus::InvalidValue;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if let Err(status) = drain_spawned_into_queue(&mut state, runtime) {
            return status;
        }
        loop {
            let Some(task_id) = state.effect_queue.front().copied() else {
                return NexaFfiStatus::QueueEmpty;
            };
            let Some(active) = state.async_tasks.get(&task_id) else {
                state.effect_queue.pop_front();
                continue;
            };
            if active.effect_delivered {
                state.effect_queue.pop_front();
                continue;
            }
            let Ok(required) = u32::try_from(active.effect_wire.len()) else {
                return NexaFfiStatus::InvalidCount;
            };
            // SAFETY: Required-length output is writable by caller contract.
            unsafe { ptr::write_unaligned(required_length, required) };
            if output_capacity < required {
                return NexaFfiStatus::BufferTooSmall;
            }
            if required > 0 && output.is_null() {
                return NexaFfiStatus::NullArgument;
            }
            if required > 0 {
                // SAFETY: Caller provides writable output capacity.
                unsafe {
                    ptr::copy_nonoverlapping(
                        active.effect_wire.as_ptr(),
                        output,
                        active.effect_wire.len(),
                    )
                };
            }
            state.effect_queue.pop_front();
            if let Some(active) = state.async_tasks.get_mut(&task_id) {
                active.effect_delivered = true;
            }
            return NexaFfiStatus::Ok;
        }
    })
}

/// Whether a tracked task (entry or drained spawned) runs on the
/// background executor. Writes 1 for background, 0 otherwise;
/// unknown tasks return `NEXA_FFI_INVALID_TOKEN`.
///
/// # Safety
/// `runtime` must be live and `out_background` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_task_background_v1(
    runtime: *mut NexaRuntime,
    task_id: u64,
    out_background: *mut u8,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || out_background.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        let Some(active) = state.async_tasks.get(&task_id) else {
            return NexaFfiStatus::InvalidToken;
        };
        // SAFETY: Caller guarantees writable output.
        unsafe { ptr::write_unaligned(out_background, u8::from(active.background)) };
        NexaFfiStatus::Ok
    })
}

/// Returns one queued navigation-back event in canonical pointer-free
/// NXNE v1 form (`magic NXNE`, header 32 bytes: stable-id length,
/// result value tag (0 when absent), result payload length, reserved;
/// followed by stable-id UTF-8 bytes and the value's portable TLV
/// payload). A short buffer leaves the event queued; a successful copy
/// consumes it.
///
/// # Safety
/// `runtime` must be live. `required_length` must be writable and any
/// nonnull output buffer writable for its declared capacity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_poll_navigation_event_v1(
    runtime: *mut NexaRuntime,
    output: *mut u8,
    output_capacity: u32,
    required_length: *mut u32,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || required_length.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        if ranges_overlap(
            output,
            output_capacity as usize,
            required_length.cast::<u8>(),
            std::mem::size_of::<u32>(),
        ) {
            return NexaFfiStatus::InvalidValue;
        }
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        let queue = &mut state.navigation_events;
        let Some(wire) = queue.front() else {
            return NexaFfiStatus::QueueEmpty;
        };
        let required = wire.len() as u32;
        // SAFETY: Required-length output is writable by caller contract.
        unsafe { ptr::write_unaligned(required_length, required) };
        if output_capacity < required {
            return NexaFfiStatus::BufferTooSmall;
        }
        if output.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        let Some(wire) = queue.pop_front() else {
            return NexaFfiStatus::QueueEmpty;
        };
        drop(state);
        // SAFETY: Output capacity was checked and the queued frame is private.
        unsafe { ptr::copy_nonoverlapping(wire.as_ptr(), output, wire.len()) };

        NexaFfiStatus::Ok
    })
}

/// Supplies one host completion for a previously polled effect token. A bad
/// token or malformed result does not consume the pending request.
///
/// # Safety
/// `runtime` must be live. Token/result records and any result slice must be
/// readable until return; `out_completed` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_resume_async_v1(
    runtime: *mut NexaRuntime,
    effect: *const NexaEffectTokenV1,
    result: *const NexaValueV1,
    error_code: u32,
    out_completed: *mut u8,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || effect.is_null() || out_completed.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Caller guarantees readable token storage.
        let effect = unsafe { ptr::read_unaligned(effect) };
        if (error_code != 0 && !result.is_null())
            || (!result.is_null()
                && !(result as usize).is_multiple_of(std::mem::align_of::<NexaValueV1>()))
        {
            // SAFETY: The malformed result will not be read after this point.
            unsafe { ptr::write_unaligned(out_completed, 0) };
            return NexaFfiStatus::InvalidValue;
        }
        let decoded_result = if error_code == 0 {
            if result.is_null() {
                None
            } else {
                let record = unsafe { ptr::read_unaligned(result) };
                let mut byte_count = 0usize;
                match decode_vm_value(&record, &mut byte_count) {
                    Ok(value) => Some(value),
                    Err(status) => {
                        // The invalid record and any slice have been consumed;
                        // no later input is read.
                        unsafe { ptr::write_unaligned(out_completed, 0) };
                        return status;
                    }
                }
            }
        } else {
            None
        };
        // SAFETY: All borrowed token/result data has been copied by this point.
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let host_failure = if error_code == 0 {
            None
        } else {
            Some(nexa_vm::HostFailure::Message(format!(
                "native capability failed with code {error_code}"
            )))
        };
        resume_decoded(runtime, effect, decoded_result, host_failure, out_completed)
    })
}

/// Shared resume core for `nexa_runtime_resume_async_v1` and the generic
/// entry below: token validation, grant agreement, VM resume (typed
/// failure delivery included), and state/effect commit.
fn resume_decoded(
    runtime: &NexaRuntime,
    effect: NexaEffectTokenV1,
    decoded_result: Option<Value>,
    host_failure: Option<nexa_vm::HostFailure>,
    out_completed: *mut u8,
) -> NexaFfiStatus {
    // SAFETY: Output pointer was checked by the caller entry point.
    unsafe { ptr::write_unaligned(out_completed, 0) };
    {
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if effect.runtime_instance != runtime.runtime_instance
            || effect.generation != state.generation
        {
            return NexaFfiStatus::InvalidToken;
        }
        let Some(active) = state.async_tasks.get(&effect.task_id) else {
            return NexaFfiStatus::InvalidToken;
        };
        if !active.effect_delivered || active.effect.request_id != effect.request_id {
            return NexaFfiStatus::InvalidToken;
        }
        let Some(grant) = state.capability_grants.get(&active.effect.capability) else {
            return NexaFfiStatus::CapabilityDenied;
        };
        if host_failure.is_none() {
            match (&decoded_result, &grant.result) {
                (Some(value), Some(expected)) if value_matches_expected(value, expected) => {}
                (None, None) => {}
                _ => return NexaFfiStatus::TypeMismatch,
            }
        }
        if state.effect_queue.len() >= MAX_ASYNC_TASKS {
            return NexaFfiStatus::TaskLimit;
        }
        let Some(next_state_revision) = state.state_revision.checked_add(1) else {
            return NexaFfiStatus::InvalidCount;
        };
        let active = match state.async_tasks.remove(&effect.task_id) {
            Some(active) => active,
            None => return NexaFfiStatus::InvalidToken,
        };
        let task_id = effect.task_id;
        let owner = active._owner;
        let request_id = active.effect.request_id;
        let grants = state.capability_grants.clone();
        let core_snapshot = state.core_state.clone();
        let (outcome, next_state, events, updated_core) = {
            let Some(loaded) = state.program.as_mut() else {
                return NexaFfiStatus::InvalidProgram;
            };
            let mut host = RegistryCapabilityHost::with_runtime(
                &grants,
                &loaded.program.types_and_constants.types,
                core_snapshot,
            );
            let host_result = match host_failure {
                Some(failure) => Err(failure),
                None => Ok(decoded_result),
            };
            let mut next_state = loaded.state.clone();
            match loaded.vm.resume_async_typed(
                active.task,
                request_id,
                host_result,
                &mut next_state,
                &mut host,
            ) {
                Ok(outcome) => (outcome, next_state, host.navigation_events, host.core_state),
                Err(_) => return NexaFfiStatus::VmFailure,
            }
        };
        if events.len() > MAX_ASYNC_TASKS - state.navigation_events.len() {
            return NexaFfiStatus::TaskLimit;
        }
        match outcome {
            AsyncOutcome::Complete { value: None } => {
                if let Some(loaded) = state.program.as_mut() {
                    loaded.state = next_state;
                }
                if let Some(c) = updated_core {
                    state.core_state = c;
                }
                state.navigation_events.extend(events);
                state.state_revision = next_state_revision;
                state.seed_window_closed = true;
                // SAFETY: Output pointer was checked before state changes.
                unsafe { ptr::write_unaligned(out_completed, 1) };
                NexaFfiStatus::Ok
            }
            AsyncOutcome::Complete { value: Some(_) } => NexaFfiStatus::VmFailure,
            AsyncOutcome::Pending { task, effect } => {
                if effect.request_id == 0 || state.effect_queue.len() >= MAX_ASYNC_TASKS {
                    return NexaFfiStatus::TaskLimit;
                }
                let Some(grant) = grants.get(&effect.capability) else {
                    return NexaFfiStatus::CapabilityDenied;
                };
                let effect_wire = match encode_nxef(
                    effect_token_for(runtime, state.generation, task_id, effect.request_id),
                    effect.capability,
                    grant.effect_flags,
                    &effect.arguments,
                ) {
                    Ok(wire) => wire,
                    Err(status) => return status,
                };
                if let Some(loaded) = state.program.as_mut() {
                    loaded.state = next_state;
                }
                if let Some(c) = updated_core {
                    state.core_state = c;
                }
                state.navigation_events.extend(events);
                state.state_revision = next_state_revision;
                state.seed_window_closed = true;
                state.async_tasks.insert(
                    task_id,
                    ActiveAsyncTask {
                        _owner: owner,
                        task,
                        effect,
                        effect_wire,
                        effect_delivered: false,
                        background: false,
                    },
                );
                state.effect_queue.push_back(task_id);
                NexaFfiStatus::Ok
            }
        }
    }
}

/// Completion kinds for `nexa_runtime_resume_async_generic_v1`.
pub const NEXA_ASYNC_COMPLETION_VALUE: u8 = 0;
pub const NEXA_ASYNC_COMPLETION_VOID: u8 = 1;
pub const NEXA_ASYNC_COMPLETION_FAILURE_MESSAGE: u8 = 2;
pub const NEXA_ASYNC_COMPLETION_FAILURE_TYPED: u8 = 3;

/// Generic typed completion for a previously polled effect token:
/// values and typed failure payloads travel as portable TLV bytes
/// (`nexa_vm::encode_portable_value` framing: outer tag byte plus
/// payload). Message failures carry UTF-8 bytes. A bad token or
/// malformed payload does not consume the pending request.
///
/// # Safety
/// `runtime` must be live. Token record and any byte slices must be
/// readable until return; `out_completed` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_resume_async_generic_v1(
    runtime: *mut NexaRuntime,
    effect: *const NexaEffectTokenV1,
    completion_kind: u8,
    value_tag: u8,
    value_bytes: *const u8,
    value_len: u32,
    failure_tag: u8,
    failure_bytes: *const u8,
    failure_len: u32,
    out_completed: *mut u8,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || effect.is_null() || out_completed.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Caller guarantees readable token storage.
        let effect = unsafe { ptr::read_unaligned(effect) };
        let read_bytes = |ptr: *const u8, len: u32| -> Result<&[u8], NexaFfiStatus> {
            if len == 0 {
                return Ok(&[]);
            }
            if ptr.is_null() || len as usize > MAX_EFFECT_BYTES {
                return Err(NexaFfiStatus::InvalidValue);
            }
            // SAFETY: Caller guarantees readable slice of `len` bytes.
            Ok(unsafe { std::slice::from_raw_parts(ptr, len as usize) })
        };
        let (decoded_result, host_failure) = match completion_kind {
            NEXA_ASYNC_COMPLETION_VALUE => {
                let bytes = match read_bytes(value_bytes, value_len) {
                    Ok(bytes) => bytes,
                    Err(status) => {
                        // SAFETY: Output pointer was checked above.
                        unsafe { ptr::write_unaligned(out_completed, 0) };
                        return status;
                    }
                };
                match nexa_vm::decode_portable_value(value_tag, bytes) {
                    Ok(value) => (Some(value), None),
                    Err(_) => {
                        // SAFETY: Output pointer was checked above.
                        unsafe { ptr::write_unaligned(out_completed, 0) };
                        return NexaFfiStatus::InvalidValue;
                    }
                }
            }
            NEXA_ASYNC_COMPLETION_VOID => (None, None),
            NEXA_ASYNC_COMPLETION_FAILURE_MESSAGE => {
                let bytes = match read_bytes(failure_bytes, failure_len) {
                    Ok(bytes) => bytes,
                    Err(status) => {
                        // SAFETY: Output pointer was checked above.
                        unsafe { ptr::write_unaligned(out_completed, 0) };
                        return status;
                    }
                };
                match std::str::from_utf8(bytes) {
                    Ok(message) => (
                        None,
                        Some(nexa_vm::HostFailure::Message(message.to_owned())),
                    ),
                    Err(_) => {
                        // SAFETY: Output pointer was checked above.
                        unsafe { ptr::write_unaligned(out_completed, 0) };
                        return NexaFfiStatus::InvalidValue;
                    }
                }
            }
            NEXA_ASYNC_COMPLETION_FAILURE_TYPED => {
                let bytes = match read_bytes(failure_bytes, failure_len) {
                    Ok(bytes) => bytes,
                    Err(status) => {
                        // SAFETY: Output pointer was checked above.
                        unsafe { ptr::write_unaligned(out_completed, 0) };
                        return status;
                    }
                };
                match nexa_vm::decode_portable_value(failure_tag, bytes) {
                    Ok(value) => (None, Some(nexa_vm::HostFailure::Typed(value))),
                    Err(_) => {
                        // SAFETY: Output pointer was checked above.
                        unsafe { ptr::write_unaligned(out_completed, 0) };
                        return NexaFfiStatus::InvalidValue;
                    }
                }
            }
            _ => {
                // SAFETY: Output pointer was checked above.
                unsafe { ptr::write_unaligned(out_completed, 0) };
                return NexaFfiStatus::InvalidValue;
            }
        };
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        resume_decoded(runtime, effect, decoded_result, host_failure, out_completed)
    })
}

/// Cancels a task and discards any queued or delivered request it owns.
/// Already delivered native effects cannot be undone.
///
/// # Safety
/// `runtime` and `task` must be live/readable for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_cancel_task_v1(
    runtime: *mut NexaRuntime,
    task: *const NexaTaskTokenV1,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || task.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: Caller guarantees readable token storage.
        let task = unsafe { ptr::read_unaligned(task) };
        // SAFETY: Required by this function's handle contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if task.runtime_instance != runtime.runtime_instance || task.generation != state.generation
        {
            return NexaFfiStatus::InvalidToken;
        }
        let Some(active) = state.async_tasks.get(&task.task_id) else {
            return NexaFfiStatus::InvalidToken;
        };
        if active.effect_delivered {
            let Some(grant) = state.capability_grants.get(&active.effect.capability) else {
                return NexaFfiStatus::CapabilityDenied;
            };
            if grant.effect_flags & EFFECT_FLAG_INTERRUPTIBLE == 0 {
                return NexaFfiStatus::TaskLimit;
            }
        }
        state.async_tasks.remove(&task.task_id);
        state
            .effect_queue
            .retain(|task_id| *task_id != task.task_id);
        NexaFfiStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn nexa_runtime_create_v1(initial_generation: u64) -> *mut NexaRuntime {
    match catch_unwind(|| Box::into_raw(Box::new(NexaRuntime::new(initial_generation)))) {
        Ok(runtime) => runtime,
        Err(_) => ptr::null_mut(),
    }
}

/// # Safety
/// `runtime` must be null or a live, uniquely-owned pointer returned by
/// [`nexa_runtime_create_v1`]. No call may race with destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_destroy_v1(runtime: *mut NexaRuntime) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !runtime.is_null() {
            // SAFETY: Required by this function's contract.
            drop(unsafe { Box::from_raw(runtime) });
        }
    }));
}

/// Registers a binding's compiled value type. Registration is permitted only
/// before its first value is stored, preventing a live slot from changing type.
///
/// # Safety
/// `runtime` must be a live handle. No call may race with destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_define_binding_v1(
    runtime: *mut NexaRuntime,
    node_id: u64,
    binding_id: u32,
    value_tag: u8,
    nullable: u8,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        if !is_value_tag(value_tag) || nullable > 1 {
            return NexaFfiStatus::InvalidValue;
        }
        // SAFETY: Required by the function's contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        let key = BindingKey {
            node_id,
            binding_id,
        };
        if state.values.contains_key(&key) {
            return NexaFfiStatus::InvalidValue;
        }
        if state.schema.contains_key(&key) {
            return NexaFfiStatus::DuplicateBinding;
        }
        state.schema.insert(
            key,
            BindingType {
                value_tag,
                nullable: nullable != 0,
            },
        );
        NexaFfiStatus::Ok
    })
}

/// Applies the complete update batch transactionally. All tags, binding
/// contracts, limits, and borrowed slices are validated and copied before the
/// active values are changed.
///
/// # Safety
/// `runtime` must be a live handle. For nonzero `update_count`, `updates` must
/// reference an aligned, readable array of that many records. For string and
/// byte tags, each nonempty slice must point to readable memory valid until
/// this call returns. No call may race with handle destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_apply_binding_updates_v1(
    runtime: *mut NexaRuntime,
    updates: *const NexaBindingUpdate,
    update_count: u32,
    program_generation: u64,
) -> NexaFfiStatus {
    status_boundary(|| {
        if runtime.is_null() || (update_count > 0 && updates.is_null()) {
            return NexaFfiStatus::NullArgument;
        }
        if update_count > MAX_BATCH_COUNT {
            return NexaFfiStatus::InvalidCount;
        }
        let array_bytes = match (update_count as usize)
            .checked_mul(std::mem::size_of::<NexaBindingUpdate>())
        {
            Some(size)
                if size <= MAX_BATCH_COUNT as usize * std::mem::size_of::<NexaBindingUpdate>() =>
            {
                size
            }
            _ => return NexaFfiStatus::InvalidCount,
        };
        if update_count > 0
            && !(updates as usize).is_multiple_of(std::mem::align_of::<NexaBindingUpdate>())
        {
            return NexaFfiStatus::InvalidValue;
        }
        if array_bytes == 0 && update_count != 0 {
            return NexaFfiStatus::InvalidCount;
        }

        // SAFETY: Pointer readability, record count, and lifetime are caller
        // obligations documented above. Count has already been bounded.
        let borrowed = if update_count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(updates, update_count as usize) }
        };

        // SAFETY: Required by this function's contract.
        let runtime = unsafe { &*runtime };
        let mut state = match runtime.state.lock() {
            Ok(state) => state,
            Err(_) => return NexaFfiStatus::LockPoisoned,
        };
        if state.generation != program_generation {
            return NexaFfiStatus::StaleGeneration;
        }

        let mut copied = Vec::with_capacity(borrowed.len());
        let mut seen = BTreeSet::new();
        let mut byte_count = 0usize;
        for update in borrowed {
            if update.reserved != [0; 3] {
                return NexaFfiStatus::InvalidValue;
            }
            let key = BindingKey {
                node_id: update.node_id,
                binding_id: update.binding_id,
            };
            if !seen.insert(key) {
                return NexaFfiStatus::DuplicateBinding;
            }
            let binding_type = match state.schema.get(&key) {
                Some(binding_type) => binding_type,
                None => return NexaFfiStatus::UnknownBinding,
            };
            let value = match copy_value(update, &mut byte_count) {
                Ok(value) => value,
                Err(status) => return status,
            };
            let tag_matches = match &value {
                BindingValue::Null => binding_type.nullable,
                _ => binding_type.value_tag == update.value_tag,
            };
            if !tag_matches {
                return NexaFfiStatus::TypeMismatch;
            }
            copied.push((key, value));
        }

        // Build the replacement separately so even an unwind during a map
        // allocation leaves the previously visible values intact.
        let mut next_values = state.values.clone();
        next_values.extend(copied);
        state.values = next_values;
        NexaFfiStatus::Ok
    })
}

fn copy_value(
    update: &NexaBindingUpdate,
    byte_count: &mut usize,
) -> Result<BindingValue, NexaFfiStatus> {
    match update.value_tag {
        TAG_NULL => Ok(BindingValue::Null),
        TAG_BOOL => {
            // SAFETY: The union field is selected by the explicit tag.
            match unsafe { update.value.boolean_value } {
                0 => Ok(BindingValue::Bool(false)),
                1 => Ok(BindingValue::Bool(true)),
                _ => Err(NexaFfiStatus::InvalidValue),
            }
        }
        TAG_I32 => {
            // SAFETY: The union field is selected by the explicit tag.
            Ok(BindingValue::I32(unsafe { update.value.i32_value }))
        }
        TAG_I64 => {
            // SAFETY: The union field is selected by the explicit tag.
            Ok(BindingValue::I64(unsafe { update.value.i64_value }))
        }
        TAG_F32 => {
            // SAFETY: The union field is selected by the explicit tag.
            Ok(BindingValue::F32(unsafe { update.value.f32_value }))
        }
        TAG_F64 => {
            // SAFETY: The union field is selected by the explicit tag.
            Ok(BindingValue::F64(unsafe { update.value.f64_value }))
        }
        TAG_UTF8 | TAG_BYTES => {
            // SAFETY: The union field is selected by the explicit tag.
            let slice = unsafe { update.value.slice };
            if slice.length > 0 && slice.data.is_null() {
                return Err(NexaFfiStatus::InvalidValue);
            }
            *byte_count = byte_count
                .checked_add(slice.length as usize)
                .filter(|total| *total <= MAX_BATCH_BYTES)
                .ok_or(NexaFfiStatus::InvalidCount)?;
            // SAFETY: Readability and lifetime are caller obligations. Zero
            // length slices avoid `from_raw_parts`' non-null requirement.
            let bytes = if slice.length == 0 {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(slice.data, slice.length as usize) }
            };
            if update.value_tag == TAG_UTF8 {
                std::str::from_utf8(bytes)
                    .map(|value| BindingValue::Utf8(value.to_owned()))
                    .map_err(|_| NexaFfiStatus::InvalidValue)
            } else {
                Ok(BindingValue::Bytes(bytes.to_vec()))
            }
        }
        _ => Err(NexaFfiStatus::InvalidValue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_bytecode::{Constant, FunctionBody, FunctionId, Instruction, Register, RegisterType};
    use nexa_program::{
        BindingDescriptor, BindingId, CapabilityDescriptor, Manifest, RenderTemplate,
        ReplaceOrRemove, StateSchema, StateSchemaDelta, StateSlot, TemplateId, TypeDescriptor,
        TypeField, TypeKind, TypesAndConstants,
    };

    #[test]
    fn navigation_poll_is_fifo_and_short_reads_are_non_consuming() {
        let mut runtime = NexaRuntime::new(1);
        let handle = std::ptr::from_mut(&mut runtime);
        let mut len = 0;
        let mut poll = |out: &mut [u8]| {
            // SAFETY: All pointers refer to live local storage.
            let status = unsafe {
                nexa_runtime_poll_navigation_event_v1(
                    handle,
                    out.as_mut_ptr(),
                    out.len() as u32,
                    &mut len,
                )
            };
            (status, len)
        };
        assert_eq!(poll(&mut []).0, NexaFfiStatus::QueueEmpty);
        for (name, value) in [
            ("navigation.back", None),
            ("navigation.back-with-result.picker", Some(Value::I32(42))),
        ] {
            runtime
                .state
                .lock()
                .expect("lock")
                .navigation_events
                .push_back(navigation_frame(name, value.as_ref()).expect("frame"));
        }
        for (name, tag, payload) in [
            ("navigation.back", 0, &[][..]),
            ("navigation.back-with-result.picker", 2, &[42, 0, 0, 0][..]),
        ] {
            let mut expected = b"NXNE".to_vec();
            for n in [1u32, 32, 0, name.len() as u32, tag, payload.len() as u32, 0] {
                expected.extend_from_slice(&n.to_le_bytes())
            }
            expected.extend_from_slice(name.as_bytes());
            expected.extend_from_slice(payload);
            let mut out = vec![0; expected.len()];
            assert_eq!(
                poll(&mut out[1..]),
                (NexaFfiStatus::BufferTooSmall, expected.len() as u32)
            );
            assert_eq!(poll(&mut out), (NexaFfiStatus::Ok, expected.len() as u32));
            assert_eq!(out, expected);
        }
        assert_eq!(poll(&mut []).0, NexaFfiStatus::QueueEmpty);
    }

    fn portable_program() -> PortableProgram {
        PortableProgram {
            manifest: Manifest {
                app_identity: "ffi.test".into(),
                minimum_runtime_abi: 4,
                semantic_contract_version: 1,
                section_digests: Vec::new(),
            },
            types_and_constants: TypesAndConstants {
                types: vec![TypeDescriptor {
                    id: 0,
                    kind: TypeKind::I32,
                }],
                constants: vec![Constant::I32(42)],
            },
            state_schema: StateSchema {
                slots: Vec::new(),
                bindings: Vec::new(),
            },
            templates: vec![RenderTemplate {
                id: TemplateId(1),
                roots: Vec::new(),
                nodes: Vec::new(),
            }],
            functions: vec![FunctionBody {
                id: FunctionId(7),
                registers: vec![RegisterType::I32],
                instructions: vec![
                    Instruction::Const {
                        dst: Register(0),
                        value: 0,
                    },
                    Instruction::Return {
                        value: Some(Register(0)),
                    },
                ],
            }],
            capabilities: Vec::new(),
            resources: Vec::new(),
            source_map: None,
            extensions: Vec::new(),
        }
    }

    fn portable_state_program() -> PortableProgram {
        let mut program = portable_program();
        program.types_and_constants.constants.push(Constant::I32(1));
        program.state_schema = StateSchema {
            slots: vec![StateSlot {
                id: nexa_bytecode::StateId(5),
                declaration_owner: 1,
                type_fingerprint: [3; 32],
                initializer_constant: Some(0),
                dependencies: vec![BindingId(5)],
            }],
            bindings: vec![BindingDescriptor {
                id: BindingId(5),
                type_fingerprint: [3; 32],
                dependencies: vec![nexa_bytecode::StateId(5)],
            }],
        };
        program.functions[0] = FunctionBody {
            id: FunctionId(7),
            registers: vec![RegisterType::I32, RegisterType::I32],
            instructions: vec![
                Instruction::LoadState {
                    dst: Register(0),
                    state: nexa_bytecode::StateId(5),
                },
                Instruction::Const {
                    dst: Register(1),
                    value: 1,
                },
                Instruction::AddI32 {
                    dst: Register(0),
                    lhs: Register(0),
                    rhs: Register(1),
                },
                Instruction::StoreState {
                    state: nexa_bytecode::StateId(5),
                    src: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(0)),
                },
            ],
        };
        program
    }

    fn portable_async_program() -> PortableProgram {
        let mut program = portable_state_program();
        program.manifest.minimum_runtime_abi = 3;
        program.capabilities.push(CapabilityDescriptor {
            id: nexa_bytecode::CapabilityId(4),
            stable_id: "test.async".into(),
            abi_version: 1,
        });
        program.functions[0] = FunctionBody {
            id: FunctionId(7),
            registers: vec![RegisterType::I32, RegisterType::I32],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::StoreState {
                    state: nexa_bytecode::StateId(5),
                    src: Register(0),
                },
                Instruction::CallHostAsync {
                    dst: Some(Register(1)),
                    capability: nexa_bytecode::CapabilityId(4),
                    suspension_id: 77,
                    args: vec![Register(0)],
                },
                Instruction::StoreState {
                    state: nexa_bytecode::StateId(5),
                    src: Register(1),
                },
                Instruction::Return { value: None },
            ],
        };
        program
    }

    fn define_async_capability(runtime: &NexaRuntime) -> NexaFfiStatus {
        define_async_capability_with_flags(runtime, 3)
    }

    fn define_async_capability_with_flags(
        runtime: &NexaRuntime,
        effect_flags: u8,
    ) -> NexaFfiStatus {
        let stable_id = b"test.async";
        let argument_tags = [TAG_I32];
        let grant = NexaCapabilityGrantV1 {
            capability_id: 4,
            stable_id: NexaByteSlice {
                data: stable_id.as_ptr(),
                length: stable_id.len() as u32,
            },
            abi_version: 1,
            argument_tags: argument_tags.as_ptr(),
            argument_count: argument_tags.len() as u32,
            result_tag: TAG_I32,
            effect_flags,
            reserved: [0; 2],
        };
        unsafe { nexa_runtime_define_capability_v1(runtime as *const _ as *mut _, &grant) }
    }

    #[test]
    fn load_program_gate_accepts_abi15_and_rejects_abi16_without_commit() {
        let runtime = NexaRuntime::new(0);
        let runtime_ptr = &runtime as *const _ as *mut _;

        // ABI 15 adds universal OTA core capabilities, dynamic init, and extended UI nodes.
        // ABI 16 is a future feature ABI and must be rejected without committing.
        let mut future = portable_state_program();
        future.manifest.minimum_runtime_abi = 16;
        let future_bytes = future.encode().expect("encode ABI 16 program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    runtime_ptr,
                    future_bytes.as_ptr(),
                    future_bytes.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::InvalidProgram
        );

        let mut abi15 = portable_state_program();
        abi15.manifest.minimum_runtime_abi = 15;
        let abi15_bytes = abi15.encode().expect("encode ABI 15 program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    runtime_ptr,
                    abi15_bytes.as_ptr(),
                    abi15_bytes.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
    }

    #[test]
    fn core_time_and_log_capabilities_answer_deterministically() {
        let call = |id: &str, args: &[Value]| invoke_core_capability(id, args).expect("core call");
        assert_eq!(
            call("nexa.core.time.iso8601", &[Value::I64(0)]),
            Some(Value::String("1970-01-01T00:00:00Z".to_owned()))
        );
        assert_eq!(
            call(
                "nexa.core.time.iso8601-to-millis",
                &[Value::String("2026-09-27T09:41:02.123Z".to_owned())]
            ),
            Some(Value::Optional(Some(Box::new(Value::I64(1790502062123)))))
        );
        assert_eq!(
            call(
                "nexa.core.time.iso8601-to-millis",
                &[Value::String("not-a-date".to_owned())]
            ),
            Some(Value::Optional(None))
        );
        assert_eq!(
            call(
                "nexa.core.time.format",
                &[Value::I64(0), Value::String("yyyy-MM-dd HH:mm".to_owned())]
            ),
            Some(Value::String("1970-01-01 00:00".to_owned()))
        );
        assert_eq!(
            call("nexa.core.time.format-duration", &[Value::F64(65.9)]),
            Some(Value::String("01:05".to_owned()))
        );
        assert_eq!(
            call("nexa.core.time.format-duration", &[Value::F64(-3.0)]),
            Some(Value::String("00:00".to_owned()))
        );
        assert_eq!(
            call("nexa.core.time.start-of-day", &[Value::I64(90_061_000)]),
            Some(Value::I64(86_400_000))
        );
        assert_eq!(
            call(
                "nexa.core.time.add-calendar-days",
                &[Value::I64(0), Value::I32(2)]
            ),
            Some(Value::I64(172_800_000))
        );
        assert_eq!(
            call(
                "nexa.core.time.localized-long-date",
                &[Value::I64(0), Value::String("en".to_owned())]
            ),
            Some(Value::String("January 1, 1970".to_owned()))
        );
        assert_eq!(
            call("nexa.core.log.info", &[Value::String("ready".to_owned())]),
            None
        );
        // now/monotonic are live clocks: only their shapes are pinned.
        assert!(matches!(
            call("nexa.core.time.now", &[]),
            Some(Value::I64(value)) if value > 0
        ));
        let reading = call("nexa.core.time.monotonic", &[]);
        assert!(matches!(reading, Some(Value::I64(_))));
        assert!(matches!(
            call("nexa.core.time.elapsed-seconds", &[Value::I64(0)]),
            Some(Value::F64(seconds)) if seconds >= 0.0
        ));
    }

    fn program_with_materialized_value() -> PortableProgram {
        let mut program = portable_state_program();
        // Computed slot 9 starts at constant index 1 (I32 1); the
        // recompute function (extension kind 9) must overwrite it
        // with 41 during load.
        program
            .types_and_constants
            .constants
            .push(Constant::I32(41));
        program.state_schema.slots.push(StateSlot {
            id: nexa_bytecode::StateId(9),
            declaration_owner: 1,
            type_fingerprint: [9; 32],
            initializer_constant: Some(1),
            dependencies: vec![BindingId(9)],
        });
        program.state_schema.bindings.push(BindingDescriptor {
            id: BindingId(9),
            type_fingerprint: [9; 32],
            dependencies: vec![nexa_bytecode::StateId(9)],
        });
        program.functions.push(FunctionBody {
            id: FunctionId(42),
            registers: vec![RegisterType::I32],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 2,
                },
                Instruction::StoreState {
                    state: nexa_bytecode::StateId(9),
                    src: Register(0),
                },
                Instruction::Return { value: None },
            ],
        });
        program.extensions.push(nexa_program::ExtensionSection {
            kind: 9,
            payload: 42u32.to_le_bytes().to_vec(),
        });
        program
    }

    #[test]
    fn load_runs_extension9_recompute_functions_for_initial_values() {
        let runtime = NexaRuntime::new(0);
        let runtime_ptr = &runtime as *const _ as *mut _;
        let program = program_with_materialized_value();
        let bytes = program.encode().expect("encode program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 1)
            },
            NexaFfiStatus::Ok
        );
        let state = runtime.state.lock().expect("lock");
        let loaded = state.program.as_ref().expect("program loaded");
        let identity = loaded
            .vm
            .state_identity(nexa_bytecode::StateId(9))
            .expect("computed identity");
        assert_eq!(
            loaded.state.get(identity),
            Some(&nexa_vm::Value::I32(41)),
            "load-time recompute must materialize the computed slot"
        );
    }

    #[test]
    fn fork_recomputes_candidate_materialized_value_without_changing_active() {
        let active = NexaRuntime::new(0);
        let active_ptr = &active as *const _ as *mut _;
        let base = program_with_materialized_value();
        let original = base.encode().unwrap();
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    active_ptr,
                    original.as_ptr(),
                    original.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
        let mut changed = base.clone();
        changed.types_and_constants.constants[2] = Constant::I32(99);
        let delta = ProgramDelta::between(&base, &changed, 0, &BTreeMap::new(), &BTreeMap::new())
            .expect("valid delta")
            .expect("constant replacement can use the delta path");
        let locked = active.state.lock().unwrap();
        let fork = prepare_program_delta(&locked, delta, 1).unwrap();
        let read = |state: &RuntimeState| {
            let loaded = state.program.as_ref().unwrap();
            let identity = loaded.vm.state_identity(nexa_bytecode::StateId(9)).unwrap();
            loaded.state.get(identity).cloned()
        };
        assert_eq!(read(&locked), Some(Value::I32(41)));
        assert_eq!(read(&fork), Some(Value::I32(99)));
        assert_eq!(
            (fork.generation, fork.revision, fork.state_revision),
            (2, 1, 0)
        );
        assert!(fork.navigation_events.is_empty());
        assert!(fork.async_tasks.is_empty());
    }

    fn seed_snapshot_bytes(fingerprint: u8, value: i32, generation: u64, revision: u64) -> Vec<u8> {
        let mut source = portable_state_program();
        source.state_schema.slots[0].type_fingerprint = [fingerprint; 32];
        let vm = VerifiedProgram::verify(source, VmLimits::default()).expect("source program");
        let identity = vm
            .state_identity(nexa_bytecode::StateId(5))
            .expect("state identity")
            .clone();
        let mut state = VmState::new();
        state.set(identity, Value::I32(value));
        nexa_vm::encode_state_snapshot(&state, &vm, generation, revision).expect("encode seed")
    }

    fn loaded_state_value(runtime: &NexaRuntime) -> Option<Value> {
        let state = runtime.state.lock().expect("runtime lock");
        let loaded = state.program.as_ref()?;
        let identity = loaded.vm.state_identity(nexa_bytecode::StateId(5))?;
        loaded.state.get(identity).cloned()
    }

    #[test]
    fn seed_state_snapshot_applies_before_first_snapshot_and_rejects_replay() {
        let runtime = NexaRuntime::new(0);
        let runtime_ptr = &runtime as *const _ as *mut _;
        // Empty runtime: nothing loaded to seed.
        let snapshot = seed_snapshot_bytes(3, 99, 5, 7);
        assert_eq!(
            unsafe {
                nexa_runtime_seed_state_snapshot_v1(
                    runtime_ptr,
                    snapshot.as_ptr(),
                    snapshot.len() as u32,
                    5,
                    7,
                )
            },
            NexaFfiStatus::InvalidProgram
        );

        let bytes = portable_state_program()
            .encode()
            .expect("encode candidate program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_at_revision_v1(
                    runtime_ptr,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    5,
                    0,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(loaded_state_value(&runtime), Some(Value::I32(42)));

        // Generation/revision expectations and tampered bytes fail
        // atomically: the initializer state is untouched.
        for (generation, revision, expected) in [
            (4, 7, NexaFfiStatus::StaleGeneration),
            (5, 8, NexaFfiStatus::StaleState),
        ] {
            assert_eq!(
                unsafe {
                    nexa_runtime_seed_state_snapshot_v1(
                        runtime_ptr,
                        snapshot.as_ptr(),
                        snapshot.len() as u32,
                        generation,
                        revision,
                    )
                },
                expected
            );
            assert_eq!(loaded_state_value(&runtime), Some(Value::I32(42)));
        }
        let mut tampered = snapshot.clone();
        // Byte 102 is the first reserved byte of the sole record (after the
        // 40-byte header, identity fields, fingerprint, and value tag).
        tampered[102] ^= 0x01;
        assert_eq!(
            unsafe {
                nexa_runtime_seed_state_snapshot_v1(
                    runtime_ptr,
                    tampered.as_ptr(),
                    tampered.len() as u32,
                    5,
                    7,
                )
            },
            NexaFfiStatus::InvalidValue
        );
        assert_eq!(loaded_state_value(&runtime), Some(Value::I32(42)));

        // Oversized input is rejected by count before decode.
        assert_eq!(
            unsafe {
                nexa_runtime_seed_state_snapshot_v1(
                    runtime_ptr,
                    snapshot.as_ptr(),
                    (nexa_program::MAX_SNAPSHOT_TOTAL_BYTES + 1) as u32,
                    5,
                    7,
                )
            },
            NexaFfiStatus::InvalidCount
        );

        // The real seed lands before any invoke: an immediate snapshot copy
        // at the seeded revision returns the seeded value, not 42.
        assert_eq!(
            unsafe {
                nexa_runtime_seed_state_snapshot_v1(
                    runtime_ptr,
                    snapshot.as_ptr(),
                    snapshot.len() as u32,
                    5,
                    7,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(loaded_state_value(&runtime), Some(Value::I32(99)));
        let mut info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(runtime_ptr, &mut info) },
            NexaFfiStatus::Ok
        );
        assert_eq!((info.generation, info.state_revision), (5, 7));
        let mut program_out = vec![0u8; info.program_length as usize];
        let mut state_out = vec![0u8; info.state_length as usize];
        let (mut required_program, mut required_state) = (0u32, 0u32);
        assert_eq!(
            unsafe {
                nexa_runtime_copy_program_snapshot_v1(
                    runtime_ptr,
                    5,
                    7,
                    program_out.as_mut_ptr(),
                    program_out.len() as u32,
                    &mut required_program,
                    state_out.as_mut_ptr(),
                    state_out.len() as u32,
                    &mut required_state,
                )
            },
            NexaFfiStatus::Ok
        );
        let decoded = nexa_vm::decode_state_snapshot(&state_out, "ffi.test").expect("decode copy");
        assert_eq!((decoded.generation, decoded.state_revision), (5, 7));
        let identity = decoded
            .state
            .iter()
            .next()
            .map(|(identity, _)| identity.clone())
            .expect("seeded entry");
        assert_eq!(decoded.state.get(&identity), Some(&Value::I32(99)));

        // Double-seed (and seeding after the snapshot copy closed the
        // window) is rejected with state untouched.
        assert_eq!(
            unsafe {
                nexa_runtime_seed_state_snapshot_v1(
                    runtime_ptr,
                    snapshot.as_ptr(),
                    snapshot.len() as u32,
                    5,
                    7,
                )
            },
            NexaFfiStatus::InvalidValue
        );
        assert_eq!(loaded_state_value(&runtime), Some(Value::I32(99)));
    }

    #[test]
    fn seed_state_snapshot_resets_fingerprint_changed_slots_and_rejects_after_invoke() {
        // Fingerprint-changed candidate: the seeded 99 does not transfer;
        // the slot resets to the candidate initializer (42).
        let runtime = NexaRuntime::new(0);
        let runtime_ptr = &runtime as *const _ as *mut _;
        let mut candidate = portable_state_program();
        candidate.state_schema.slots[0].type_fingerprint = [4; 32];
        let bytes = candidate.encode().expect("encode candidate");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_at_revision_v1(
                    runtime_ptr,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    5,
                    0,
                )
            },
            NexaFfiStatus::Ok
        );
        let snapshot = seed_snapshot_bytes(3, 99, 5, 7);
        assert_eq!(
            unsafe {
                nexa_runtime_seed_state_snapshot_v1(
                    runtime_ptr,
                    snapshot.as_ptr(),
                    snapshot.len() as u32,
                    5,
                    7,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(loaded_state_value(&runtime), Some(Value::I32(42)));

        // After an invoke the seed window is closed on a fresh runtime.
        let runtime = NexaRuntime::new(0);
        let runtime_ptr = &runtime as *const _ as *mut _;
        let bytes = portable_state_program().encode().expect("encode program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_at_revision_v1(
                    runtime_ptr,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    5,
                    0,
                )
            },
            NexaFfiStatus::Ok
        );
        let mut result = NexaVmResult {
            value_tag: 0,
            reserved: [0; 3],
            value: NexaValuePayload { i64_value: 0 },
        };
        let mut required = 0u32;
        assert_eq!(
            unsafe {
                nexa_runtime_invoke_v1(
                    runtime_ptr,
                    7,
                    &mut result,
                    ptr::null_mut(),
                    0,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(
            unsafe {
                nexa_runtime_seed_state_snapshot_v1(
                    runtime_ptr,
                    snapshot.as_ptr(),
                    snapshot.len() as u32,
                    5,
                    7,
                )
            },
            NexaFfiStatus::InvalidValue
        );
        assert_eq!(loaded_state_value(&runtime), Some(Value::I32(43)));
    }

    #[test]
    fn async_start_classifies_sync_and_unknown_functions_without_mutation() {
        let runtime = NexaRuntime::new(0);
        let bytes = portable_state_program()
            .encode()
            .expect("encode synchronous program");
        let runtime_ptr = &runtime as *const _ as *mut _;
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 1)
            },
            NexaFfiStatus::Ok
        );

        let owner = NexaTaskOwnerV1 {
            declaration_owner: 1,
            mounted_instance: 2,
            cancellation_scope: 3,
        };
        for (function_id, expected) in [
            (7, NexaFfiStatus::NotAsync),
            (u32::MAX, NexaFfiStatus::InvalidFunction),
        ] {
            let mut task = NexaTaskTokenV1 {
                runtime_instance: 9,
                generation: 9,
                task_id: 9,
            };
            let mut completed = 9;
            assert_eq!(
                unsafe {
                    nexa_runtime_start_async_v1(
                        runtime_ptr,
                        function_id,
                        ptr::null(),
                        0,
                        &owner,
                        &mut task,
                        &mut completed,
                    )
                },
                expected
            );
            assert_eq!(task, NexaTaskTokenV1::default());
            assert_eq!(completed, 0);
        }

        let state = runtime.state.lock().expect("runtime state lock");
        assert_eq!(state.generation, 1);
        assert_eq!(state.state_revision, 0);
        assert_eq!(state.next_task_id, 0);
        assert!(state.async_tasks.is_empty());
        assert!(state.effect_queue.is_empty());
    }

    fn runtime() -> NexaRuntime {
        NexaRuntime::with_schema(
            7,
            [
                (
                    BindingKey {
                        node_id: 1,
                        binding_id: 1,
                    },
                    BindingType {
                        value_tag: TAG_I32,
                        nullable: false,
                    },
                ),
                (
                    BindingKey {
                        node_id: 1,
                        binding_id: 2,
                    },
                    BindingType {
                        value_tag: TAG_UTF8,
                        nullable: true,
                    },
                ),
            ],
        )
        .expect("schema is valid")
    }

    #[test]
    fn async_ffi_queues_typed_effect_and_resumes_once_transactionally() {
        let runtime = NexaRuntime::new(0);
        assert_eq!(define_async_capability(&runtime), NexaFfiStatus::Ok);
        let bytes = portable_async_program()
            .encode()
            .expect("encode async program");
        let runtime_ptr = &runtime as *const _ as *mut _;
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 1)
            },
            NexaFfiStatus::Ok
        );

        let owner = NexaTaskOwnerV1 {
            declaration_owner: 101,
            mounted_instance: 202,
            cancellation_scope: 303,
        };
        let mut task = NexaTaskTokenV1::default();
        let mut completed = 9;
        assert_eq!(
            unsafe {
                nexa_runtime_start_async_v1(
                    runtime_ptr,
                    7,
                    ptr::null(),
                    0,
                    &owner,
                    &mut task,
                    &mut completed,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(completed, 0);
        assert_ne!(task.runtime_instance, 0);
        assert_eq!(task.generation, 1);
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 2)
            },
            NexaFfiStatus::TaskLimit,
            "program activation waits until outstanding tasks finish or cancel"
        );
        assert_eq!(
            runtime
                .state
                .lock()
                .expect("runtime lock")
                .program
                .as_ref()
                .and_then(|loaded| {
                    loaded
                        .vm
                        .state_identity(nexa_bytecode::StateId(5))
                        .and_then(|identity| loaded.state.get(identity))
                }),
            Some(&Value::I32(42)),
            "pre-suspension writes commit atomically with the effect"
        );

        let mut required = 0;
        assert_eq!(
            unsafe { nexa_runtime_poll_effect_v1(runtime_ptr, ptr::null_mut(), 0, &mut required) },
            NexaFfiStatus::BufferTooSmall
        );
        assert_eq!(required, 76);
        let mut wire = vec![0; required as usize];
        assert_eq!(
            unsafe {
                nexa_runtime_poll_effect_v1(
                    runtime_ptr,
                    wire.as_mut_ptr(),
                    wire.len() as u32,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(&wire[..4], b"NXEF");
        assert_eq!(u32::from_le_bytes(wire[48..52].try_into().unwrap()), 4);
        assert_eq!(u32::from_le_bytes(wire[52..56].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(wire[56..60].try_into().unwrap()), 1);
        assert_eq!(wire[64], TAG_I32);
        assert_eq!(i32::from_le_bytes(wire[72..76].try_into().unwrap()), 42);
        let effect = NexaEffectTokenV1 {
            runtime_instance: u64::from_le_bytes(wire[16..24].try_into().unwrap()),
            generation: u64::from_le_bytes(wire[24..32].try_into().unwrap()),
            task_id: u64::from_le_bytes(wire[32..40].try_into().unwrap()),
            request_id: u64::from_le_bytes(wire[40..48].try_into().unwrap()),
        };
        assert_eq!(effect.runtime_instance, task.runtime_instance);
        assert_eq!(effect.generation, task.generation);
        assert_eq!(effect.task_id, task.task_id);

        let wrong_result = NexaValueV1 {
            value_tag: TAG_I64,
            reserved: [0; 3],
            value: NexaValuePayload { i64_value: 123 },
        };
        assert_eq!(
            unsafe {
                nexa_runtime_resume_async_v1(runtime_ptr, &effect, &wrong_result, 0, &mut completed)
            },
            NexaFfiStatus::TypeMismatch,
            "invalid typed results leave the delivered request available"
        );

        let result = NexaValueV1 {
            value_tag: TAG_I32,
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 123 },
        };
        assert_eq!(
            unsafe {
                nexa_runtime_resume_async_v1(runtime_ptr, &effect, &result, 0, &mut completed)
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(completed, 1);
        assert_eq!(
            runtime
                .state
                .lock()
                .expect("runtime lock")
                .program
                .as_ref()
                .and_then(|loaded| {
                    loaded
                        .vm
                        .state_identity(nexa_bytecode::StateId(5))
                        .and_then(|identity| loaded.state.get(identity))
                }),
            Some(&Value::I32(123))
        );
        assert_eq!(
            unsafe {
                nexa_runtime_resume_async_v1(runtime_ptr, &effect, &result, 0, &mut completed)
            },
            NexaFfiStatus::InvalidToken,
            "the same effect token cannot be consumed twice"
        );
        assert_eq!(
            unsafe { nexa_runtime_poll_effect_v1(runtime_ptr, ptr::null_mut(), 0, &mut required) },
            NexaFfiStatus::QueueEmpty
        );
    }

    #[test]
    fn async_ffi_cancel_discards_queued_effect_and_stales_token() {
        let runtime = NexaRuntime::new(0);
        assert_eq!(define_async_capability(&runtime), NexaFfiStatus::Ok);
        let bytes = portable_async_program()
            .encode()
            .expect("encode async program");
        let runtime_ptr = &runtime as *const _ as *mut _;
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 1)
            },
            NexaFfiStatus::Ok
        );
        let owner = NexaTaskOwnerV1::default();
        let mut task = NexaTaskTokenV1::default();
        let mut completed = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_start_async_v1(
                    runtime_ptr,
                    7,
                    ptr::null(),
                    0,
                    &owner,
                    &mut task,
                    &mut completed,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(
            unsafe { nexa_runtime_cancel_task_v1(runtime_ptr, &task) },
            NexaFfiStatus::Ok
        );
        let mut required = 0;
        assert_eq!(
            unsafe { nexa_runtime_poll_effect_v1(runtime_ptr, ptr::null_mut(), 0, &mut required) },
            NexaFfiStatus::QueueEmpty
        );
        assert_eq!(
            unsafe { nexa_runtime_cancel_task_v1(runtime_ptr, &task) },
            NexaFfiStatus::InvalidToken
        );
    }

    #[test]
    fn async_ffi_cancel_after_poll_rejects_stale_resume_without_replay() {
        let runtime = NexaRuntime::new(0);
        assert_eq!(define_async_capability(&runtime), NexaFfiStatus::Ok);
        let bytes = portable_async_program()
            .encode()
            .expect("encode async program");
        let runtime_ptr = &runtime as *const _ as *mut _;
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 1)
            },
            NexaFfiStatus::Ok
        );
        let owner = NexaTaskOwnerV1::default();
        let mut task = NexaTaskTokenV1::default();
        let mut completed = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_start_async_v1(
                    runtime_ptr,
                    7,
                    ptr::null(),
                    0,
                    &owner,
                    &mut task,
                    &mut completed,
                )
            },
            NexaFfiStatus::Ok,
            "sleep task starts and suspends on its first effect"
        );
        assert_eq!(completed, 0);

        // Deliver the effect to the host (interruptible Time.sleep-style
        // grant), then cancel the task before resuming it.
        let mut effect_bytes = [0; 128];
        let mut required = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_poll_effect_v1(
                    runtime_ptr,
                    effect_bytes.as_mut_ptr(),
                    effect_bytes.len() as u32,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        let effect = NexaEffectTokenV1 {
            runtime_instance: u64::from_le_bytes(effect_bytes[16..24].try_into().unwrap()),
            generation: u64::from_le_bytes(effect_bytes[24..32].try_into().unwrap()),
            task_id: u64::from_le_bytes(effect_bytes[32..40].try_into().unwrap()),
            request_id: u64::from_le_bytes(effect_bytes[40..48].try_into().unwrap()),
        };
        assert_eq!(effect.task_id, task.task_id);
        assert_eq!(
            u32::from_le_bytes(effect_bytes[52..56].try_into().unwrap()),
            3,
            "host grant marks the effect interruptible and idempotent"
        );
        let revision_before_cancel = {
            let state = runtime.state.lock().expect("runtime state lock");
            assert_eq!(state.async_tasks.len(), 1);
            state.state_revision
        };
        assert_eq!(
            unsafe { nexa_runtime_cancel_task_v1(runtime_ptr, &task) },
            NexaFfiStatus::Ok,
            "a delivered interruptible task can be cancelled before resume"
        );

        // The stale effect completion must not resume the continuation,
        // commit state, or be replayed.
        let result = NexaValueV1 {
            value_tag: TAG_I32,
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 6 },
        };
        completed = 9;
        assert_eq!(
            unsafe {
                nexa_runtime_resume_async_v1(runtime_ptr, &effect, &result, 0, &mut completed)
            },
            NexaFfiStatus::InvalidToken,
            "resume after cancellation is stale and rejected"
        );
        assert_eq!(
            completed, 0,
            "rejected resume neither completes nor mutates"
        );
        assert_eq!(
            unsafe { nexa_runtime_poll_effect_v1(runtime_ptr, ptr::null_mut(), 0, &mut required) },
            NexaFfiStatus::QueueEmpty,
            "the cancelled effect is never replayed to the host"
        );
        assert_eq!(
            unsafe { nexa_runtime_cancel_task_v1(runtime_ptr, &task) },
            NexaFfiStatus::InvalidToken,
            "cancelled task tokens stay invalid"
        );
        {
            let state = runtime.state.lock().expect("runtime state lock");
            assert_eq!(
                state.state_revision, revision_before_cancel,
                "stale resume after cancellation commits no state transaction"
            );
            assert!(state.async_tasks.is_empty());
            assert!(state.effect_queue.is_empty());
        }
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 2)
            },
            NexaFfiStatus::Ok,
            "cancellation unblocks program activation"
        );
    }

    #[test]
    fn delivered_noninterruptible_effect_blocks_task_cancellation_until_completion() {
        let runtime = NexaRuntime::new(0);
        assert_eq!(
            define_async_capability_with_flags(&runtime, 0),
            NexaFfiStatus::Ok
        );
        let bytes = portable_async_program()
            .encode()
            .expect("encode async program");
        let runtime_ptr = &runtime as *const _ as *mut _;
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 1)
            },
            NexaFfiStatus::Ok
        );

        let owner = NexaTaskOwnerV1::default();
        let mut task = NexaTaskTokenV1::default();
        let mut completed = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_start_async_v1(
                    runtime_ptr,
                    7,
                    ptr::null(),
                    0,
                    &owner,
                    &mut task,
                    &mut completed,
                )
            },
            NexaFfiStatus::Ok
        );

        let mut effect_bytes = [0; 128];
        let mut required = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_poll_effect_v1(
                    runtime_ptr,
                    effect_bytes.as_mut_ptr(),
                    effect_bytes.len() as u32,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(
            u32::from_le_bytes(effect_bytes[52..56].try_into().unwrap()),
            0,
            "the host grant controls noninterruptible behavior"
        );
        let effect = NexaEffectTokenV1 {
            runtime_instance: u64::from_le_bytes(effect_bytes[16..24].try_into().unwrap()),
            generation: u64::from_le_bytes(effect_bytes[24..32].try_into().unwrap()),
            task_id: u64::from_le_bytes(effect_bytes[32..40].try_into().unwrap()),
            request_id: u64::from_le_bytes(effect_bytes[40..48].try_into().unwrap()),
        };
        assert_eq!(effect.task_id, task.task_id);
        assert_eq!(
            unsafe { nexa_runtime_cancel_task_v1(runtime_ptr, &task) },
            NexaFfiStatus::TaskLimit,
            "a delivered noninterruptible request must finish before cancellation"
        );
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 2)
            },
            NexaFfiStatus::TaskLimit
        );

        let result = NexaValueV1 {
            value_tag: TAG_I32,
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 6 },
        };
        assert_eq!(
            unsafe {
                nexa_runtime_resume_async_v1(runtime_ptr, &effect, &result, 0, &mut completed)
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(completed, 1);
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 2)
            },
            NexaFfiStatus::Ok,
            "activation proceeds after the noninterruptible effect completes"
        );
    }

    fn update(
        node_id: u64,
        binding_id: u32,
        tag: u8,
        value: NexaValuePayload,
    ) -> NexaBindingUpdate {
        NexaBindingUpdate {
            node_id,
            binding_id,
            value_tag: tag,
            reserved: [0; 3],
            value,
        }
    }

    #[test]
    fn applies_owned_batch_and_copies_borrowed_text() {
        let runtime = runtime();
        let text = String::from("copied");
        let updates = [
            update(1, 1, TAG_I32, NexaValuePayload { i32_value: 42 }),
            update(
                1,
                2,
                TAG_UTF8,
                NexaValuePayload {
                    slice: NexaByteSlice {
                        data: text.as_ptr(),
                        length: text.len() as u32,
                    },
                },
            ),
        ];
        let status = unsafe {
            nexa_runtime_apply_binding_updates_v1(
                &runtime as *const _ as *mut _,
                updates.as_ptr(),
                updates.len() as u32,
                7,
            )
        };
        assert_eq!(status, NexaFfiStatus::Ok);
        drop(text);
        let values = runtime.snapshot().expect("snapshot");
        assert_eq!(
            values.get(&BindingKey {
                node_id: 1,
                binding_id: 1
            }),
            Some(&BindingValue::I32(42))
        );
        assert_eq!(
            values.get(&BindingKey {
                node_id: 1,
                binding_id: 2
            }),
            Some(&BindingValue::Utf8("copied".into()))
        );
    }

    #[test]
    fn rejects_bad_late_update_without_partial_commit() {
        let runtime = runtime();
        let updates = [
            update(1, 1, TAG_I32, NexaValuePayload { i32_value: 42 }),
            update(1, 2, TAG_I32, NexaValuePayload { i32_value: 9 }),
        ];
        let status = unsafe {
            nexa_runtime_apply_binding_updates_v1(
                &runtime as *const _ as *mut _,
                updates.as_ptr(),
                updates.len() as u32,
                7,
            )
        };
        assert_eq!(status, NexaFfiStatus::TypeMismatch);
        assert!(runtime.snapshot().expect("snapshot").is_empty());
    }

    #[test]
    fn rejects_stale_generation_before_commit() {
        let runtime = runtime();
        let value = update(1, 1, TAG_I32, NexaValuePayload { i32_value: 9 });
        let status = unsafe {
            nexa_runtime_apply_binding_updates_v1(&runtime as *const _ as *mut _, &value, 1, 6)
        };
        assert_eq!(status, NexaFfiStatus::StaleGeneration);
        assert!(runtime.snapshot().expect("snapshot").is_empty());
    }

    #[test]
    fn rejects_invalid_utf8_and_oversized_count() {
        let runtime = runtime();
        let invalid = [0xff];
        let value = update(
            1,
            2,
            TAG_UTF8,
            NexaValuePayload {
                slice: NexaByteSlice {
                    data: invalid.as_ptr(),
                    length: 1,
                },
            },
        );
        let invalid_status = unsafe {
            nexa_runtime_apply_binding_updates_v1(&runtime as *const _ as *mut _, &value, 1, 7)
        };
        assert_eq!(invalid_status, NexaFfiStatus::InvalidValue);
        let count_status = unsafe {
            nexa_runtime_apply_binding_updates_v1(
                &runtime as *const _ as *mut _,
                ptr::NonNull::<NexaBindingUpdate>::dangling().as_ptr(),
                MAX_BATCH_COUNT + 1,
                7,
            )
        };
        assert_eq!(count_status, NexaFfiStatus::InvalidCount);
        assert!(runtime.snapshot().expect("snapshot").is_empty());
    }

    #[test]
    fn rejects_duplicate_and_unknown_slots() {
        let runtime = runtime();
        let duplicate = [
            update(1, 1, TAG_I32, NexaValuePayload { i32_value: 1 }),
            update(1, 1, TAG_I32, NexaValuePayload { i32_value: 2 }),
        ];
        let duplicate_status = unsafe {
            nexa_runtime_apply_binding_updates_v1(
                &runtime as *const _ as *mut _,
                duplicate.as_ptr(),
                2,
                7,
            )
        };
        assert_eq!(duplicate_status, NexaFfiStatus::DuplicateBinding);
        let unknown = update(99, 1, TAG_I32, NexaValuePayload { i32_value: 1 });
        let unknown_status = unsafe {
            nexa_runtime_apply_binding_updates_v1(&runtime as *const _ as *mut _, &unknown, 1, 7)
        };
        assert_eq!(unknown_status, NexaFfiStatus::UnknownBinding);
        assert!(runtime.snapshot().expect("snapshot").is_empty());
    }

    #[test]
    fn catches_panics_at_boundary() {
        assert_eq!(
            status_boundary(|| panic!("contained")),
            NexaFfiStatus::Panic
        );
    }

    #[test]
    fn ffi_load_verifies_before_activation_and_executes_vm_function() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_program().encode().expect("portable program");
        let load = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                encoded.as_ptr(),
                encoded.len() as u32,
                1,
            )
        };
        assert_eq!(load, NexaFfiStatus::Ok);

        let mut info = NexaRuntimeProgramInfo::default();
        let info_status =
            unsafe { nexa_runtime_program_info_v1(&runtime as *const _ as *mut _, &mut info) };
        assert_eq!(info_status, NexaFfiStatus::Ok);
        assert_eq!(info.generation, 1);
        assert_eq!(info.app_identity_length, "ffi.test".len() as u32);
        assert_eq!(info.template_count, 1);
        assert_eq!(info.function_count, 1);

        let mut required = 0;
        let mut identity = [0; 8];
        let identity_status = unsafe {
            nexa_runtime_copy_app_identity_v1(
                &runtime as *const _ as *mut _,
                identity.as_mut_ptr(),
                identity.len() as u32,
                &mut required,
            )
        };
        assert_eq!(identity_status, NexaFfiStatus::Ok);
        assert_eq!(&identity, b"ffi.test");

        let mut result = NexaVmResult {
            value_tag: TAG_NULL,
            reserved: [0; 3],
            value: NexaValuePayload { i64_value: 0 },
        };
        let mut required = 0;
        let invoke_status = unsafe {
            nexa_runtime_invoke_v1(
                &runtime as *const _ as *mut _,
                7,
                &mut result,
                ptr::null_mut(),
                0,
                &mut required,
            )
        };
        assert_eq!(invoke_status, NexaFfiStatus::Ok);
        assert_eq!(result.value_tag, TAG_I32);
        assert_eq!(unsafe { result.value.i32_value }, 42);
    }

    #[test]
    fn snapshot_info_and_copy_return_consistent_program_and_nxvs_state() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_state_program().encode().expect("portable program");
        let load = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                encoded.as_ptr(),
                encoded.len() as u32,
                1,
            )
        };
        assert_eq!(load, NexaFfiStatus::Ok);

        let mut info = NexaRuntimeSnapshotInfo::default();
        let info_status = unsafe {
            nexa_runtime_program_snapshot_info_v1(&runtime as *const _ as *mut _, &mut info)
        };
        assert_eq!(info_status, NexaFfiStatus::Ok);
        assert_eq!(info.generation, 1);
        assert_eq!(info.state_revision, 0);
        assert_eq!(info.program_length as usize, encoded.len());
        assert_eq!(info.state_length, 113); // 40-byte header + one 73-byte v2 entry.

        let mut program = vec![0; info.program_length as usize];
        let mut state = vec![0; info.state_length as usize];
        let mut required_program = 0;
        let mut required_state = 0;
        let copy_status = unsafe {
            nexa_runtime_copy_program_snapshot_v1(
                &runtime as *const _ as *mut _,
                info.generation,
                info.state_revision,
                program.as_mut_ptr(),
                program.len() as u32,
                &mut required_program,
                state.as_mut_ptr(),
                state.len() as u32,
                &mut required_state,
            )
        };
        assert_eq!(copy_status, NexaFfiStatus::Ok);
        assert_eq!(required_program as usize, encoded.len());
        assert_eq!(required_state as usize, state.len());
        assert_eq!(program, encoded);
        assert_eq!(&state[..4], b"NXVS");
        assert_eq!(u16::from_le_bytes(state[4..6].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(state[6..8].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(state[8..12].try_into().unwrap()), 40);
        assert_eq!(u64::from_le_bytes(state[16..24].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(state[24..32].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(state[32..36].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(state[36..40].try_into().unwrap()), 113);
        assert_eq!(u32::from_le_bytes(state[40..44].try_into().unwrap()), 5);
        assert_eq!(u32::from_le_bytes(state[44..48].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(state[48..56].try_into().unwrap()), 0);
        assert_eq!(state[56], 0); // no collection item key
        assert_eq!(u32::from_le_bytes(state[57..61].try_into().unwrap()), 8);
        assert_eq!(&state[61..69], b"ffi.test");
        assert_eq!(&state[69..101], &[3; 32]);
        assert_eq!(state[101], TAG_I32);
        assert_eq!(&state[102..105], &[0; 3]);
        assert_eq!(u32::from_le_bytes(state[105..109].try_into().unwrap()), 4);
        assert_eq!(i32::from_le_bytes(state[109..113].try_into().unwrap()), 42);
        let decoded =
            nexa_vm::decode_state_snapshot(&state, "ffi.test").expect("v2 snapshot decodes");
        assert_eq!(decoded.generation, 1);
        assert_eq!(decoded.state.iter().count(), 1);
    }

    #[test]
    fn snapshot_rejects_state_values_over_the_per_value_bound() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_state_program().encode().expect("portable program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    &runtime as *const _ as *mut _,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
        {
            let mut state = runtime.state.lock().expect("runtime state lock");
            let loaded = state.program.as_mut().expect("loaded program");
            let identity = loaded
                .vm
                .state_identity(nexa_bytecode::StateId(5))
                .expect("declared state identity")
                .clone();
            loaded.state.set(
                identity,
                Value::String("x".repeat(nexa_program::MAX_STATE_VALUE_BYTES + 1)),
            );
        }
        assert_eq!(
            encode_program_snapshot(&mut runtime.state.lock().expect("runtime state lock"))
                .expect_err("oversized state must be rejected"),
            NexaFfiStatus::InvalidCount
        );
    }

    #[test]
    fn snapshot_copy_reports_both_sizes_without_partial_write_when_short() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_program().encode().expect("portable program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    &runtime as *const _ as *mut _,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
        let mut info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe {
                nexa_runtime_program_snapshot_info_v1(&runtime as *const _ as *mut _, &mut info)
            },
            NexaFfiStatus::Ok
        );
        let mut program = vec![0xaa; info.program_length as usize];
        let mut state = vec![0xbb; info.state_length as usize];
        let mut required_program = 0;
        let mut required_state = 0;
        let status = unsafe {
            nexa_runtime_copy_program_snapshot_v1(
                &runtime as *const _ as *mut _,
                info.generation,
                info.state_revision,
                program.as_mut_ptr(),
                info.program_length - 1,
                &mut required_program,
                state.as_mut_ptr(),
                info.state_length,
                &mut required_state,
            )
        };
        assert_eq!(status, NexaFfiStatus::BufferTooSmall);
        assert_eq!(required_program, info.program_length);
        assert_eq!(required_state, info.state_length);
        assert!(program.iter().all(|byte| *byte == 0xaa));
        assert!(state.iter().all(|byte| *byte == 0xbb));
    }

    #[test]
    fn successful_invoke_advances_state_revision_and_stales_old_snapshot_token() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_state_program().encode().expect("portable program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    &runtime as *const _ as *mut _,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
        let mut before = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe {
                nexa_runtime_program_snapshot_info_v1(&runtime as *const _ as *mut _, &mut before)
            },
            NexaFfiStatus::Ok
        );

        let mut result = NexaVmResult {
            value_tag: TAG_NULL,
            reserved: [0; 3],
            value: NexaValuePayload { i64_value: 0 },
        };
        let mut required = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_invoke_v1(
                    &runtime as *const _ as *mut _,
                    7,
                    &mut result,
                    ptr::null_mut(),
                    0,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        let mut stale_program = vec![0; before.program_length as usize];
        let mut stale_state = vec![0; before.state_length as usize];
        let mut required_program = 0;
        let mut required_state = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_copy_program_snapshot_v1(
                    &runtime as *const _ as *mut _,
                    before.generation,
                    before.state_revision,
                    stale_program.as_mut_ptr(),
                    stale_program.len() as u32,
                    &mut required_program,
                    stale_state.as_mut_ptr(),
                    stale_state.len() as u32,
                    &mut required_state,
                )
            },
            NexaFfiStatus::StaleState
        );
        assert!(stale_program.iter().all(|byte| *byte == 0));
        assert!(stale_state.iter().all(|byte| *byte == 0));

        let mut after = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe {
                nexa_runtime_program_snapshot_info_v1(&runtime as *const _ as *mut _, &mut after)
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(after.generation, before.generation);
        assert_eq!(after.state_revision, before.state_revision + 1);
    }

    #[test]
    fn invalid_or_stale_program_does_not_replace_active_generation() {
        let runtime = NexaRuntime::new(0);
        let valid = portable_program().encode().expect("portable program");
        let status = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                valid.as_ptr(),
                valid.len() as u32,
                5,
            )
        };
        assert_eq!(status, NexaFfiStatus::Ok);

        let mut invalid_vm = portable_program();
        invalid_vm.functions[0].registers = vec![RegisterType::ValueType(0)];
        invalid_vm.functions[0].instructions = vec![Instruction::Return { value: None }];
        let invalid_vm = invalid_vm.encode().expect("structurally valid NXB");
        let invalid_status = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                invalid_vm.as_ptr(),
                invalid_vm.len() as u32,
                6,
            )
        };
        assert_eq!(invalid_status, NexaFfiStatus::InvalidProgram);

        let stale_status = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                valid.as_ptr(),
                valid.len() as u32,
                5,
            )
        };
        assert_eq!(stale_status, NexaFfiStatus::StaleGeneration);
        let mut info = NexaRuntimeProgramInfo::default();
        let info_status =
            unsafe { nexa_runtime_program_info_v1(&runtime as *const _ as *mut _, &mut info) };
        assert_eq!(info_status, NexaFfiStatus::Ok);
        assert_eq!(info.generation, 5);
    }

    #[test]
    fn load_at_revision_seeds_nxpd_base_only_after_verified_load() {
        let runtime = NexaRuntime::new(0);
        let runtime_ptr = &runtime as *const _ as *mut _;
        let invalid = b"not an NXB";
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_at_revision_v1(
                    runtime_ptr,
                    invalid.as_ptr(),
                    invalid.len() as u32,
                    1,
                    73,
                )
            },
            NexaFfiStatus::InvalidProgram
        );
        let mut info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(runtime_ptr, &mut info) },
            NexaFfiStatus::InvalidProgram
        );

        let encoded = portable_program().encode().expect("portable program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_at_revision_v1(
                    runtime_ptr,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    1,
                    73,
                )
            },
            NexaFfiStatus::Ok
        );
        let mut revision = u64::MAX;
        assert_eq!(
            unsafe { nexa_runtime_program_revision_v1(runtime_ptr, &mut revision) },
            NexaFfiStatus::Ok
        );
        assert_eq!(revision, 73);

        let mut delta = ProgramDelta {
            base_revision: 73,
            next_revision: 74,
            functions: ReplaceOrRemove::default(),
            templates: ReplaceOrRemove::default(),
            declarations: ReplaceOrRemove::default(),
            state_schema: StateSchemaDelta::default(),
            resources: ReplaceOrRemove::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        delta.functions.replace(
            FunctionId(7),
            FunctionBody {
                id: FunctionId(7),
                registers: vec![],
                instructions: vec![Instruction::Return { value: None }],
            },
        );
        let delta = delta.encode().expect("valid NXPD");
        assert_eq!(
            unsafe {
                nexa_runtime_apply_program_delta_v1(
                    runtime_ptr,
                    delta.as_ptr(),
                    delta.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(
            unsafe { nexa_runtime_program_revision_v1(runtime_ptr, &mut revision) },
            NexaFfiStatus::Ok
        );
        assert_eq!(revision, 74);
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(runtime_ptr, &mut info) },
            NexaFfiStatus::Ok
        );
        assert_eq!(info.generation, 2);
        assert_eq!(info.state_revision, 0);
    }

    #[test]
    fn refuses_programs_with_unavailable_capabilities_before_activation() {
        let runtime = NexaRuntime::new(0);
        let mut program = portable_program();
        program.capabilities.push(CapabilityDescriptor {
            id: nexa_bytecode::CapabilityId(1),
            stable_id: "network.fetch".into(),
            abi_version: 1,
        });
        let encoded = program.encode().expect("structurally valid NXB");
        let status = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                encoded.as_ptr(),
                encoded.len() as u32,
                1,
            )
        };
        assert_eq!(status, NexaFfiStatus::CapabilityDenied);
        let mut info = NexaRuntimeProgramInfo::default();
        let info_status =
            unsafe { nexa_runtime_program_info_v1(&runtime as *const _ as *mut _, &mut info) };
        assert_eq!(info_status, NexaFfiStatus::InvalidProgram);
    }

    #[test]
    fn applies_verified_program_delta_and_advances_generation_separately() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_program().encode().expect("portable program");
        let load = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                encoded.as_ptr(),
                encoded.len() as u32,
                1,
            )
        };
        assert_eq!(load, NexaFfiStatus::Ok);

        let mut delta = ProgramDelta {
            base_revision: 0,
            next_revision: 1,
            functions: ReplaceOrRemove::default(),
            templates: ReplaceOrRemove::default(),
            declarations: ReplaceOrRemove::default(),
            state_schema: StateSchemaDelta::default(),
            resources: ReplaceOrRemove::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        delta.functions.replace(
            FunctionId(7),
            FunctionBody {
                id: FunctionId(7),
                registers: vec![RegisterType::I32],
                instructions: vec![Instruction::Return { value: None }],
            },
        );
        let delta_bytes = delta.encode().expect("valid delta");
        let apply_status = unsafe {
            nexa_runtime_apply_program_delta_v1(
                &runtime as *const _ as *mut _,
                delta_bytes.as_ptr(),
                delta_bytes.len() as u32,
                1,
            )
        };
        assert_eq!(apply_status, NexaFfiStatus::Ok);

        let mut revision = u64::MAX;
        let revision_status = unsafe {
            nexa_runtime_program_revision_v1(&runtime as *const _ as *mut _, &mut revision)
        };
        assert_eq!(revision_status, NexaFfiStatus::Ok);
        assert_eq!(revision, 1);
        let mut info = NexaRuntimeProgramInfo::default();
        let info_status =
            unsafe { nexa_runtime_program_info_v1(&runtime as *const _ as *mut _, &mut info) };
        assert_eq!(info_status, NexaFfiStatus::Ok);
        assert_eq!(info.generation, 2);

        let mut result = NexaVmResult {
            value_tag: TAG_I32,
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 42 },
        };
        let mut required = u32::MAX;
        let invoke_status = unsafe {
            nexa_runtime_invoke_v1(
                &runtime as *const _ as *mut _,
                7,
                &mut result,
                ptr::null_mut(),
                0,
                &mut required,
            )
        };
        assert_eq!(invoke_status, NexaFfiStatus::Ok);
        assert_eq!(result.value_tag, TAG_NULL);
        assert_eq!(required, 0);

        // The same old base token and generation cannot reactivate the patch.
        let stale_status = unsafe {
            nexa_runtime_apply_program_delta_v1(
                &runtime as *const _ as *mut _,
                delta_bytes.as_ptr(),
                delta_bytes.len() as u32,
                1,
            )
        };
        assert_eq!(stale_status, NexaFfiStatus::StaleGeneration);
        let mut after_stale = u64::MAX;
        let after_stale_status = unsafe {
            nexa_runtime_program_revision_v1(&runtime as *const _ as *mut _, &mut after_stale)
        };
        assert_eq!(after_stale_status, NexaFfiStatus::Ok);
        assert_eq!(after_stale, 1);
    }

    #[test]
    fn invalid_delta_candidate_is_rejected_without_advancing_runtime() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_program().encode().expect("portable program");
        let load = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                encoded.as_ptr(),
                encoded.len() as u32,
                1,
            )
        };
        assert_eq!(load, NexaFfiStatus::Ok);

        let mut delta = ProgramDelta {
            base_revision: 0,
            next_revision: 1,
            functions: ReplaceOrRemove::default(),
            templates: ReplaceOrRemove::default(),
            declarations: ReplaceOrRemove::default(),
            state_schema: StateSchemaDelta::default(),
            resources: ReplaceOrRemove::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        delta.functions.replace(
            FunctionId(7),
            FunctionBody {
                id: FunctionId(7),
                registers: vec![RegisterType::ValueType(0)],
                instructions: vec![Instruction::Return { value: None }],
            },
        );
        let invalid = delta.encode().expect("structurally valid delta");
        let status = unsafe {
            nexa_runtime_apply_program_delta_v1(
                &runtime as *const _ as *mut _,
                invalid.as_ptr(),
                invalid.len() as u32,
                1,
            )
        };
        assert_eq!(status, NexaFfiStatus::InvalidProgram);
        let mut info = NexaRuntimeProgramInfo::default();
        let info_status =
            unsafe { nexa_runtime_program_info_v1(&runtime as *const _ as *mut _, &mut info) };
        assert_eq!(info_status, NexaFfiStatus::Ok);
        assert_eq!(info.generation, 1);
    }

    #[test]
    fn program_delta_transfers_matching_typed_state_before_commit() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_state_program()
            .encode()
            .expect("portable state program");
        let load = unsafe {
            nexa_runtime_load_program_v1(
                &runtime as *const _ as *mut _,
                encoded.as_ptr(),
                encoded.len() as u32,
                1,
            )
        };
        assert_eq!(load, NexaFfiStatus::Ok);

        let mut result = NexaVmResult {
            value_tag: TAG_I32,
            reserved: [0; 3],
            value: NexaValuePayload { i32_value: 0 },
        };
        let mut required = 0;
        let invoke = unsafe {
            nexa_runtime_invoke_v1(
                &runtime as *const _ as *mut _,
                7,
                &mut result,
                ptr::null_mut(),
                0,
                &mut required,
            )
        };
        assert_eq!(invoke, NexaFfiStatus::Ok);
        assert_eq!(unsafe { result.value.i32_value }, 43);

        let mut delta = ProgramDelta {
            base_revision: 0,
            next_revision: 1,
            functions: ReplaceOrRemove::default(),
            templates: ReplaceOrRemove::default(),
            declarations: ReplaceOrRemove::default(),
            state_schema: StateSchemaDelta::default(),
            resources: ReplaceOrRemove::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        delta.functions.replace(
            FunctionId(7),
            FunctionBody {
                id: FunctionId(7),
                registers: vec![RegisterType::I32],
                instructions: vec![
                    Instruction::LoadState {
                        dst: Register(0),
                        state: nexa_bytecode::StateId(5),
                    },
                    Instruction::Return {
                        value: Some(Register(0)),
                    },
                ],
            },
        );
        let bytes = delta.encode().expect("valid delta");
        let apply = unsafe {
            nexa_runtime_apply_program_delta_v1(
                &runtime as *const _ as *mut _,
                bytes.as_ptr(),
                bytes.len() as u32,
                1,
            )
        };
        assert_eq!(apply, NexaFfiStatus::Ok);
        let invoke_after = unsafe {
            nexa_runtime_invoke_v1(
                &runtime as *const _ as *mut _,
                7,
                &mut result,
                ptr::null_mut(),
                0,
                &mut required,
            )
        };
        assert_eq!(invoke_after, NexaFfiStatus::Ok);
        assert_eq!(unsafe { result.value.i32_value }, 43);
    }

    #[test]
    fn forked_delta_transfers_matching_state_without_mutating_active_runtime() {
        let active = NexaRuntime::new(0);
        let encoded = portable_state_program().encode().expect("portable program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    &active as *const _ as *mut _,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
        let mut result = NexaVmResult {
            value_tag: TAG_NULL,
            reserved: [0; 3],
            value: NexaValuePayload { i64_value: 0 },
        };
        let mut required = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_invoke_v1(
                    &active as *const _ as *mut _,
                    7,
                    &mut result,
                    ptr::null_mut(),
                    0,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(unsafe { result.value.i32_value }, 43);

        let mut delta = ProgramDelta {
            base_revision: 0,
            next_revision: 1,
            functions: ReplaceOrRemove::default(),
            templates: ReplaceOrRemove::default(),
            declarations: ReplaceOrRemove::default(),
            state_schema: StateSchemaDelta::default(),
            resources: ReplaceOrRemove::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        delta.functions.replace(
            FunctionId(7),
            FunctionBody {
                id: FunctionId(7),
                registers: vec![RegisterType::I32],
                instructions: vec![
                    Instruction::LoadState {
                        dst: Register(0),
                        state: nexa_bytecode::StateId(5),
                    },
                    Instruction::Return {
                        value: Some(Register(0)),
                    },
                ],
            },
        );
        let delta_bytes = delta.encode().expect("valid delta");
        let mut candidate = ptr::dangling_mut::<NexaRuntime>();
        let fork_status = unsafe {
            nexa_runtime_fork_program_delta_v1(
                &active as *const _ as *mut _,
                delta_bytes.as_ptr(),
                delta_bytes.len() as u32,
                1,
                &mut candidate,
            )
        };
        assert_eq!(fork_status, NexaFfiStatus::Ok);
        assert!(!candidate.is_null());

        let mut active_info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe {
                nexa_runtime_program_snapshot_info_v1(
                    &active as *const _ as *mut _,
                    &mut active_info,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(active_info.generation, 1);
        assert_eq!(active_info.state_revision, 1);
        let mut candidate_info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(candidate, &mut candidate_info) },
            NexaFfiStatus::Ok
        );
        assert_eq!(candidate_info.generation, 2);
        assert_eq!(candidate_info.state_revision, 0);
        let mut patch_revision = 0;
        assert_eq!(
            unsafe { nexa_runtime_program_revision_v1(candidate, &mut patch_revision) },
            NexaFfiStatus::Ok
        );
        assert_eq!(patch_revision, 1);

        let mut program = vec![0; candidate_info.program_length as usize];
        let mut state = vec![0; candidate_info.state_length as usize];
        let mut required_program = 0;
        let mut required_state = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_copy_program_snapshot_v1(
                    candidate,
                    candidate_info.generation,
                    candidate_info.state_revision,
                    program.as_mut_ptr(),
                    program.len() as u32,
                    &mut required_program,
                    state.as_mut_ptr(),
                    state.len() as u32,
                    &mut required_state,
                )
            },
            NexaFfiStatus::Ok
        );
        let decoded =
            nexa_vm::decode_state_snapshot(&state, "ffi.test").expect("candidate NXVS v2 snapshot");
        let values: Vec<_> = decoded
            .state
            .iter()
            .map(|(_, value)| value.clone())
            .collect();
        assert_eq!(values, vec![Value::I32(43)]);

        // The active VM continues independently; the candidate retained 43.
        assert_eq!(
            unsafe {
                nexa_runtime_invoke_v1(
                    &active as *const _ as *mut _,
                    7,
                    &mut result,
                    ptr::null_mut(),
                    0,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(unsafe { result.value.i32_value }, 44);
        assert_eq!(
            unsafe {
                nexa_runtime_invoke_v1(candidate, 7, &mut result, ptr::null_mut(), 0, &mut required)
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(unsafe { result.value.i32_value }, 43);
        unsafe { nexa_runtime_destroy_v1(candidate) };
    }

    fn composite_state_value() -> Value {
        Value::Record {
            type_id: 4,
            fields: vec![
                Value::I32(7),
                Value::List(vec![
                    Value::Enum {
                        type_id: 5,
                        variant: 0,
                        payload: Some(Box::new(Value::I32(3))),
                    },
                    Value::Enum {
                        type_id: 5,
                        variant: 1,
                        payload: None,
                    },
                ]),
            ],
        }
    }

    fn set_composite_state(runtime: &NexaRuntime, value: Value) {
        let mut state = runtime.state.lock().expect("runtime state lock");
        let loaded = state.program.as_mut().expect("loaded program");
        let identity = loaded
            .vm
            .state_identity(nexa_bytecode::StateId(5))
            .expect("declared state identity")
            .clone();
        loaded.state.set(identity, value);
    }

    fn copy_snapshot(runtime: *mut NexaRuntime) -> Vec<u8> {
        let mut info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(runtime, &mut info) },
            NexaFfiStatus::Ok
        );
        let mut program = vec![0; info.program_length as usize];
        let mut state = vec![0; info.state_length as usize];
        let mut required_program = 0;
        let mut required_state = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_copy_program_snapshot_v1(
                    runtime,
                    info.generation,
                    info.state_revision,
                    program.as_mut_ptr(),
                    program.len() as u32,
                    &mut required_program,
                    state.as_mut_ptr(),
                    state.len() as u32,
                    &mut required_state,
                )
            },
            NexaFfiStatus::Ok
        );
        state
    }

    #[test]
    fn snapshot_copy_round_trips_composite_state() {
        let runtime = NexaRuntime::new(0);
        let encoded = portable_state_program().encode().expect("portable program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    &runtime as *const _ as *mut _,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
        let composite = composite_state_value();
        set_composite_state(&runtime, composite.clone());

        let runtime_ptr = &runtime as *const _ as *mut _;
        let state = copy_snapshot(runtime_ptr);
        assert_eq!(&state[..4], b"NXVS");
        assert_eq!(u16::from_le_bytes(state[4..6].try_into().unwrap()), 2);
        let decoded =
            nexa_vm::decode_state_snapshot(&state, "ffi.test").expect("composite NXVS v2 decodes");
        let values: Vec<_> = decoded
            .state
            .iter()
            .map(|(_, value)| value.clone())
            .collect();
        assert_eq!(values, vec![composite]);
        // A second copy under the same generation/revision is byte-identical.
        assert_eq!(copy_snapshot(runtime_ptr), state);
    }

    fn portable_composite_state_program() -> PortableProgram {
        let mut program = portable_state_program();
        program.types_and_constants.types = vec![
            TypeDescriptor {
                id: 0,
                kind: TypeKind::I32,
            },
            TypeDescriptor {
                id: 1,
                kind: TypeKind::List(0),
            },
            TypeDescriptor {
                id: 2,
                kind: TypeKind::Record(vec![
                    TypeField {
                        name: "count".into(),
                        type_id: 0,
                    },
                    TypeField {
                        name: "items".into(),
                        type_id: 1,
                    },
                ]),
            },
        ];
        program.state_schema.slots[0].initializer_constant = None;
        program.functions[0] = FunctionBody {
            id: FunctionId(7),
            registers: vec![RegisterType::ValueType(2)],
            instructions: vec![
                Instruction::LoadState {
                    dst: Register(0),
                    state: nexa_bytecode::StateId(5),
                },
                Instruction::Return {
                    value: Some(Register(0)),
                },
            ],
        };
        program
    }

    #[test]
    fn forked_delta_preserves_composite_state() {
        let active = NexaRuntime::new(0);
        let encoded = portable_composite_state_program()
            .encode()
            .expect("portable composite program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(
                    &active as *const _ as *mut _,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::Ok
        );
        let composite = Value::Record {
            type_id: 2,
            fields: vec![
                Value::I32(42),
                Value::List(vec![Value::I32(1), Value::I32(2)]),
            ],
        };
        set_composite_state(&active, composite.clone());

        let mut delta = ProgramDelta {
            base_revision: 0,
            next_revision: 1,
            functions: ReplaceOrRemove::default(),
            templates: ReplaceOrRemove::default(),
            declarations: ReplaceOrRemove::default(),
            state_schema: StateSchemaDelta::default(),
            resources: ReplaceOrRemove::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        delta.functions.replace(
            FunctionId(7),
            FunctionBody {
                id: FunctionId(7),
                registers: vec![RegisterType::ValueType(2)],
                instructions: vec![
                    Instruction::LoadState {
                        dst: Register(0),
                        state: nexa_bytecode::StateId(5),
                    },
                    Instruction::Return {
                        value: Some(Register(0)),
                    },
                ],
            },
        );
        let delta_bytes = delta.encode().expect("valid delta");
        let mut candidate = ptr::dangling_mut::<NexaRuntime>();
        assert_eq!(
            unsafe {
                nexa_runtime_fork_program_delta_v1(
                    &active as *const _ as *mut _,
                    delta_bytes.as_ptr(),
                    delta_bytes.len() as u32,
                    1,
                    &mut candidate,
                )
            },
            NexaFfiStatus::Ok
        );
        assert!(!candidate.is_null());

        let candidate_state = copy_snapshot(candidate);
        let decoded = nexa_vm::decode_state_snapshot(&candidate_state, "ffi.test")
            .expect("candidate composite NXVS v2 snapshot");
        let values: Vec<_> = decoded
            .state
            .iter()
            .map(|(_, value)| value.clone())
            .collect();
        assert_eq!(values, vec![composite.clone()]);

        // The active runtime is untouched by the fork.
        let active_state = copy_snapshot(&active as *const _ as *mut _);
        let active_decoded =
            nexa_vm::decode_state_snapshot(&active_state, "ffi.test").expect("active snapshot");
        let active_values: Vec<_> = active_decoded
            .state
            .iter()
            .map(|(_, value)| value.clone())
            .collect();
        assert_eq!(active_values, vec![composite]);
        unsafe { nexa_runtime_destroy_v1(candidate) };
    }

    #[test]
    fn stale_or_invalid_delta_leaves_active_generation_program_and_state_usable() {
        let active = NexaRuntime::new(0);
        let active_ptr = &active as *const _ as *mut _;
        let encoded = portable_state_program()
            .encode()
            .expect("portable state program");
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_at_revision_v1(
                    active_ptr,
                    encoded.as_ptr(),
                    encoded.len() as u32,
                    1,
                    5,
                )
            },
            NexaFfiStatus::Ok
        );

        let mut result = NexaVmResult {
            value_tag: TAG_NULL,
            reserved: [0; 3],
            value: NexaValuePayload { i64_value: 0 },
        };
        let mut required = 0;
        assert_eq!(
            unsafe {
                nexa_runtime_invoke_v1(
                    active_ptr,
                    7,
                    &mut result,
                    ptr::null_mut(),
                    0,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(unsafe { result.value.i32_value }, 43);

        let before_state = copy_snapshot(active_ptr);
        let mut before_info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(active_ptr, &mut before_info) },
            NexaFfiStatus::Ok
        );
        assert_eq!(before_info.generation, 1);
        assert_eq!(before_info.state_revision, 1);
        let mut before_revision = u64::MAX;
        assert_eq!(
            unsafe { nexa_runtime_program_revision_v1(active_ptr, &mut before_revision) },
            NexaFfiStatus::Ok
        );
        assert_eq!(before_revision, 5);

        let delta = |base_revision, next_revision| {
            let mut delta = ProgramDelta {
                base_revision,
                next_revision,
                functions: ReplaceOrRemove::default(),
                templates: ReplaceOrRemove::default(),
                declarations: ReplaceOrRemove::default(),
                state_schema: StateSchemaDelta::default(),
                resources: ReplaceOrRemove::default(),
                required_capabilities: BTreeSet::new(),
                types_and_constants: None,
            };
            delta.functions.replace(
                FunctionId(7),
                FunctionBody {
                    id: FunctionId(7),
                    registers: vec![RegisterType::I32],
                    instructions: vec![Instruction::Return { value: None }],
                },
            );
            delta
        };

        // A delta against a stale base yields no candidate.
        let stale = delta(4, 5).encode().expect("valid stale NXPD");
        let mut candidate = ptr::dangling_mut::<NexaRuntime>();
        assert_eq!(
            unsafe {
                nexa_runtime_fork_program_delta_v1(
                    active_ptr,
                    stale.as_ptr(),
                    stale.len() as u32,
                    1,
                    &mut candidate,
                )
            },
            NexaFfiStatus::StaleGeneration
        );
        assert!(candidate.is_null());

        // A structurally valid delta with an invalid candidate also yields no
        // candidate.
        let mut invalid_delta = delta(5, 6);
        invalid_delta.functions.replace(
            FunctionId(7),
            FunctionBody {
                id: FunctionId(7),
                registers: vec![RegisterType::ValueType(0)],
                instructions: vec![Instruction::Return { value: None }],
            },
        );
        let invalid = invalid_delta.encode().expect("structurally valid NXPD");
        candidate = ptr::dangling_mut::<NexaRuntime>();
        assert_eq!(
            unsafe {
                nexa_runtime_fork_program_delta_v1(
                    active_ptr,
                    invalid.as_ptr(),
                    invalid.len() as u32,
                    1,
                    &mut candidate,
                )
            },
            NexaFfiStatus::InvalidProgram
        );
        assert!(candidate.is_null());

        // Direct application reports the stale base and commits nothing.
        assert_eq!(
            unsafe {
                nexa_runtime_apply_program_delta_v1(
                    active_ptr,
                    stale.as_ptr(),
                    stale.len() as u32,
                    1,
                )
            },
            NexaFfiStatus::StaleGeneration
        );

        assert_eq!(copy_snapshot(active_ptr), before_state, "state untouched");
        let mut after_info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(active_ptr, &mut after_info) },
            NexaFfiStatus::Ok
        );
        assert_eq!(after_info.generation, before_info.generation);
        assert_eq!(after_info.state_revision, before_info.state_revision);
        assert_eq!(after_info.program_length, before_info.program_length);
        let mut after_revision = u64::MAX;
        assert_eq!(
            unsafe { nexa_runtime_program_revision_v1(active_ptr, &mut after_revision) },
            NexaFfiStatus::Ok
        );
        assert_eq!(after_revision, 5);

        // The retained program and state still execute.
        assert_eq!(
            unsafe {
                nexa_runtime_invoke_v1(
                    active_ptr,
                    7,
                    &mut result,
                    ptr::null_mut(),
                    0,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(unsafe { result.value.i32_value }, 44);

        // A delta against the retained base still forks a usable candidate.
        let valid = delta(5, 6).encode().expect("valid NXPD");
        candidate = ptr::dangling_mut::<NexaRuntime>();
        assert_eq!(
            unsafe {
                nexa_runtime_fork_program_delta_v1(
                    active_ptr,
                    valid.as_ptr(),
                    valid.len() as u32,
                    1,
                    &mut candidate,
                )
            },
            NexaFfiStatus::Ok
        );
        assert!(!candidate.is_null());
        let mut candidate_info = NexaRuntimeSnapshotInfo::default();
        assert_eq!(
            unsafe { nexa_runtime_program_snapshot_info_v1(candidate, &mut candidate_info) },
            NexaFfiStatus::Ok
        );
        assert_eq!(candidate_info.generation, 2);
        let mut candidate_revision = 0;
        assert_eq!(
            unsafe { nexa_runtime_program_revision_v1(candidate, &mut candidate_revision) },
            NexaFfiStatus::Ok
        );
        assert_eq!(candidate_revision, 6);
        unsafe { nexa_runtime_destroy_v1(candidate) };
    }

    fn generic_codec_program(with_handler: bool) -> PortableProgram {
        let mut program = portable_program();
        program.manifest.minimum_runtime_abi = 9;
        program.types_and_constants.types.push(TypeDescriptor {
            id: 9,
            kind: TypeKind::Record(vec![TypeField {
                name: "n".to_owned(),
                type_id: 0,
            }]),
        });
        program
            .types_and_constants
            .constants
            .push(Constant::Record {
                type_id: 9,
                fields: vec![Constant::I32(1)],
            });
        program.capabilities.push(CapabilityDescriptor {
            id: nexa_bytecode::CapabilityId(4),
            stable_id: "plugin.store.swap".into(),
            abi_version: 1,
        });
        if with_handler {
            program.state_schema = StateSchema {
                slots: vec![StateSlot {
                    id: nexa_bytecode::StateId(5),
                    declaration_owner: 1,
                    type_fingerprint: [3; 32],
                    initializer_constant: Some(0),
                    dependencies: vec![BindingId(5)],
                }],
                bindings: vec![BindingDescriptor {
                    id: BindingId(5),
                    type_fingerprint: [3; 32],
                    dependencies: vec![nexa_bytecode::StateId(5)],
                }],
            };
            program.functions[0] = FunctionBody {
                id: FunctionId(7),
                registers: vec![
                    RegisterType::ValueType(9),
                    RegisterType::ValueType(9),
                    RegisterType::String,
                    RegisterType::I32,
                ],
                instructions: vec![
                    Instruction::Const {
                        dst: Register(0),
                        value: 1,
                    },
                    Instruction::EnterTry {
                        catch_target: 6,
                        error_dst: Register(2),
                    },
                    Instruction::CallHostAsync {
                        dst: Some(Register(1)),
                        capability: nexa_bytecode::CapabilityId(4),
                        suspension_id: 77,
                        args: vec![Register(0)],
                    },
                    Instruction::ExitTry,
                    Instruction::Const {
                        dst: Register(3),
                        value: 0,
                    },
                    Instruction::Jump { target: 8 },
                    Instruction::Const {
                        dst: Register(3),
                        value: 0,
                    },
                    Instruction::Jump { target: 8 },
                    Instruction::StoreState {
                        state: nexa_bytecode::StateId(5),
                        src: Register(3),
                    },
                    Instruction::Return { value: None },
                ],
            };
            // Catch stores 7 via a dedicated constant slot: reuse index 0
            // is 42, so overwrite the catch const destination value by
            // pointing it at a pushed constant.
            program.types_and_constants.constants.push(Constant::I32(7));
            program.functions[0].instructions[6] = Instruction::Const {
                dst: Register(3),
                value: 2,
            };
        } else {
            program.state_schema = StateSchema {
                slots: vec![StateSlot {
                    id: nexa_bytecode::StateId(5),
                    declaration_owner: 1,
                    type_fingerprint: [9; 32],
                    initializer_constant: Some(1),
                    dependencies: vec![BindingId(5)],
                }],
                bindings: vec![BindingDescriptor {
                    id: BindingId(5),
                    type_fingerprint: [9; 32],
                    dependencies: vec![nexa_bytecode::StateId(5)],
                }],
            };
            program.functions[0] = FunctionBody {
                id: FunctionId(7),
                registers: vec![RegisterType::ValueType(9), RegisterType::ValueType(9)],
                instructions: vec![
                    Instruction::Const {
                        dst: Register(0),
                        value: 1,
                    },
                    Instruction::CallHostAsync {
                        dst: Some(Register(1)),
                        capability: nexa_bytecode::CapabilityId(4),
                        suspension_id: 77,
                        args: vec![Register(0)],
                    },
                    Instruction::StoreState {
                        state: nexa_bytecode::StateId(5),
                        src: Register(1),
                    },
                    Instruction::Return { value: None },
                ],
            };
        }
        program
    }

    fn define_typed_plugin_grant(runtime: &NexaRuntime, abi_version: u32) -> NexaFfiStatus {
        let stable_id = b"plugin.store.swap";
        // ValueType(9) argument and result.
        let argument_types = [9u8, 9, 0, 0, 0];
        let result_types = [9u8, 9, 0, 0, 0];
        unsafe {
            nexa_runtime_define_capability_typed_v1(
                runtime as *const _ as *mut _,
                4,
                stable_id.as_ptr(),
                stable_id.len() as u32,
                abi_version,
                argument_types.as_ptr(),
                argument_types.len() as u32,
                result_types.as_ptr(),
                result_types.len() as u32,
                0,
            )
        }
    }

    fn start_and_poll(runtime: &NexaRuntime, runtime_ptr: *mut NexaRuntime) -> NexaEffectTokenV1 {
        let owner = NexaTaskOwnerV1 {
            declaration_owner: 1,
            mounted_instance: 0,
            cancellation_scope: 0,
        };
        let mut task = NexaTaskTokenV1::default();
        let mut completed = 9u8;
        assert_eq!(
            unsafe {
                nexa_runtime_start_async_v1(
                    runtime_ptr,
                    7,
                    ptr::null(),
                    0,
                    &owner,
                    &mut task,
                    &mut completed,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(completed, 0);
        let mut required = 0u32;
        assert_eq!(
            unsafe { nexa_runtime_poll_effect_v1(runtime_ptr, ptr::null_mut(), 0, &mut required) },
            NexaFfiStatus::BufferTooSmall
        );
        let mut wire = vec![0u8; required as usize];
        assert_eq!(
            unsafe {
                nexa_runtime_poll_effect_v1(
                    runtime_ptr,
                    wire.as_mut_ptr(),
                    wire.len() as u32,
                    &mut required,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(&wire[..4], b"NXEF");
        // Composite argument rides the generic TLV extension tag.
        assert_eq!(wire[64], 8, "composite effect argument uses TAG_COMPOSITE");
        let _ = runtime;
        NexaEffectTokenV1 {
            runtime_instance: u64::from_le_bytes(wire[16..24].try_into().unwrap()),
            generation: u64::from_le_bytes(wire[24..32].try_into().unwrap()),
            task_id: u64::from_le_bytes(wire[32..40].try_into().unwrap()),
            request_id: u64::from_le_bytes(wire[40..48].try_into().unwrap()),
        }
    }

    fn loaded_state(runtime: &NexaRuntime) -> Option<Value> {
        let state = runtime.state.lock().expect("lock");
        let loaded = state.program.as_ref()?;
        let identity = loaded.vm.state_identity(nexa_bytecode::StateId(5))?;
        loaded.state.get(identity).cloned()
    }

    #[test]
    fn generic_resume_delivers_composite_value_through_typed_plugin_grant() {
        let runtime = NexaRuntime::new(0);
        assert_eq!(define_typed_plugin_grant(&runtime, 1), NexaFfiStatus::Ok);
        let bytes = generic_codec_program(false).encode().expect("encode");
        let runtime_ptr = &runtime as *const _ as *mut _;
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 1)
            },
            NexaFfiStatus::Ok
        );
        let effect = start_and_poll(&runtime, runtime_ptr);
        let delivered = Value::Record {
            type_id: 9,
            fields: vec![Value::I32(123)],
        };
        let (tag, payload) = nexa_vm::encode_portable_value(&delivered).expect("encode value");
        let mut completed = 9u8;
        assert_eq!(
            unsafe {
                nexa_runtime_resume_async_generic_v1(
                    runtime_ptr,
                    &effect,
                    NEXA_ASYNC_COMPLETION_VALUE,
                    tag,
                    payload.as_ptr(),
                    payload.len() as u32,
                    0,
                    ptr::null(),
                    0,
                    &mut completed,
                )
            },
            NexaFfiStatus::Ok
        );
        assert_eq!(completed, 1);
        assert_eq!(loaded_state(&runtime), Some(delivered));
    }

    #[test]
    fn generic_resume_typed_and_message_failures_reach_persisted_handler() {
        for (kind, tag, bytes) in [
            (
                NEXA_ASYNC_COMPLETION_FAILURE_TYPED,
                {
                    let (tag, _) =
                        nexa_vm::encode_portable_value(&Value::String("boom".to_owned()))
                            .expect("encode failure");
                    tag
                },
                nexa_vm::encode_portable_value(&Value::String("boom".to_owned()))
                    .expect("encode failure")
                    .1,
            ),
            (
                NEXA_ASYNC_COMPLETION_FAILURE_MESSAGE,
                0u8,
                b"native failure".to_vec(),
            ),
        ] {
            let runtime = NexaRuntime::new(0);
            assert_eq!(define_typed_plugin_grant(&runtime, 1), NexaFfiStatus::Ok);
            let prog_bytes = generic_codec_program(true).encode().expect("encode");
            let runtime_ptr = &runtime as *const _ as *mut _;
            assert_eq!(
                unsafe {
                    nexa_runtime_load_program_v1(
                        runtime_ptr,
                        prog_bytes.as_ptr(),
                        prog_bytes.len() as u32,
                        1,
                    )
                },
                NexaFfiStatus::Ok,
                "handler program loads"
            );
            let effect = start_and_poll(&runtime, runtime_ptr);
            let mut completed = 9u8;
            assert_eq!(
                unsafe {
                    nexa_runtime_resume_async_generic_v1(
                        runtime_ptr,
                        &effect,
                        kind,
                        0,
                        ptr::null(),
                        0,
                        tag,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                        &mut completed,
                    )
                },
                NexaFfiStatus::Ok,
                "failure completion accepted kind={kind}"
            );
            assert_eq!(
                loaded_state(&runtime),
                Some(Value::I32(7)),
                "catch stored 7"
            );
        }
    }

    #[test]
    fn plugin_grant_abi_mismatch_denies_program_load() {
        let runtime = NexaRuntime::new(0);
        assert_eq!(define_typed_plugin_grant(&runtime, 1), NexaFfiStatus::Ok);
        let mut program = generic_codec_program(false);
        program.capabilities[0].abi_version = 2;
        let bytes = program.encode().expect("encode");
        let runtime_ptr = &runtime as *const _ as *mut _;
        assert_eq!(
            unsafe {
                nexa_runtime_load_program_v1(runtime_ptr, bytes.as_ptr(), bytes.len() as u32, 1)
            },
            NexaFfiStatus::CapabilityDenied,
            "manifest ABI 2 capability requires an ABI 2 grant"
        );
    }

    #[test]
    fn failed_fork_nulls_candidate_output() {
        let active = NexaRuntime::new(0);
        let invalid_delta = [0xff];
        let mut candidate = ptr::dangling_mut::<NexaRuntime>();
        let status = unsafe {
            nexa_runtime_fork_program_delta_v1(
                &active as *const _ as *mut _,
                invalid_delta.as_ptr(),
                invalid_delta.len() as u32,
                0,
                &mut candidate,
            )
        };
        assert_eq!(status, NexaFfiStatus::InvalidProgram);
        assert!(candidate.is_null());
    }
}
