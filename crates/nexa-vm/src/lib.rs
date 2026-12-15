//! Verified, capability-restricted interpreter for Nexa portable programs.
//!
//! This initial VM supports scalar bool, i32, i64, f64, string, and byte values;
//! typed register moves, constants, state access, integer/floating addition,
//! equality, branches, direct function calls, explicit host capability calls,
//! resumable async host effects, and returns. ABI 5 adds immutable record,
//! enum, and list values (`MakeRecord`/`GetField`/`MakeEnum`/`MakeList`/
//! `ListLen`/`ListGet`) with descriptor-checked construction and bounds-checked
//! list reads. Async support is limited to
//! async entry functions that suspend directly on host capabilities; local
//! async calls and arbitrary async/await are not implemented. Optional values,
//! navigation/render execution, plugin object handles,
//! and source-level effect semantics are also unsupported. Unsupported
//! register types are rejected during verification. The VM has no ambient
//! filesystem, network, native symbol, JIT, or pointer access: external effects
//! can only pass through an explicitly declared `CapabilityHost`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use nexa_bytecode::{
    CapabilityId, Constant, FunctionBody, FunctionId, Instruction, Register, RegisterType, StateId,
};
use nexa_program::{
    CapabilityDescriptor, DeclarationId, PortableProgram, StateIdentity, StateSlot,
    TypeFingerprint, TypeKind,
};

mod snapshot;

pub use snapshot::{
    DecodedStateSnapshot, MAX_SNAPSHOT_VALUE_DEPTH, SnapshotCodecError, decode_state_snapshot,
    encode_state_snapshot,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    I32(i32),
    I64(i64),
    F64(f64),
    String(String),
    Bytes(Vec<u8>),
    /// Immutable record value: section-2 descriptor ID plus field values in
    /// declaration order (ABI 5 `MakeRecord`/`GetField`).
    Record {
        type_id: u32,
        fields: Vec<Value>,
    },
    /// Immutable enum value: descriptor ID, declaration-order variant index,
    /// and an optional payload (ABI 5 `MakeEnum`).
    Enum {
        type_id: u32,
        variant: u32,
        payload: Option<Box<Value>>,
    },
    /// Immutable list value (ABI 5 `MakeList`/`ListGet`/`ListLen`). The
    /// element register type is not stored in the value; an empty list
    /// therefore matches any `RegisterType::List` (see
    /// `matches_register_type`), and non-empty lists check every element.
    List(Vec<Value>),
}

impl Value {
    fn register_type(&self) -> RegisterType {
        match self {
            Self::Bool(_) => RegisterType::Bool,
            Self::I32(_) => RegisterType::I32,
            Self::I64(_) => RegisterType::I64,
            Self::F64(_) => RegisterType::F64,
            Self::String(_) => RegisterType::String,
            Self::Bytes(_) => RegisterType::Bytes,
            Self::Record { type_id, .. } => RegisterType::ValueType(*type_id),
            Self::Enum { type_id, .. } => RegisterType::ValueType(*type_id),
            // An empty list carries no observable element type; this
            // approximation is only used where no expected register type is
            // available (state-type inference from scalar constants never
            // produces lists). All boundary checks use
            // `matches_register_type` instead.
            Self::List(items) => RegisterType::List(Box::new(
                items
                    .first()
                    .map_or(RegisterType::Bool, Value::register_type),
            )),
        }
    }
    /// Whether this value may inhabit a register declared `expected`.
    /// Lists match element-wise so empty lists are valid for any element
    /// type; every other value compares its nominal register type.
    fn matches_register_type(&self, expected: &RegisterType) -> bool {
        match (self, expected) {
            (Self::List(items), RegisterType::List(element)) => {
                items.iter().all(|item| item.matches_register_type(element))
            }
            (Self::List(_), _) => false,
            _ => &self.register_type() == expected,
        }
    }
    fn byte_len(&self) -> usize {
        match self {
            Self::String(s) => s.len(),
            Self::Bytes(b) => b.len(),
            Self::Record { fields, .. } => fields
                .iter()
                .fold(fields.len().saturating_mul(8), |total, field| {
                    total.saturating_add(field.byte_len())
                }),
            Self::Enum { payload, .. } => payload
                .as_ref()
                .map_or(8, |payload| 8usize.saturating_add(payload.byte_len())),
            Self::List(items) => items
                .iter()
                .fold(items.len().saturating_mul(8), |total, item| {
                    total.saturating_add(item.byte_len())
                }),
            _ => 0,
        }
    }
    /// `byte_len` of `from_constant(value)` without converting: measuring
    /// a cloned string/record per constant on every verify (each fork)
    /// was pure waste.
    fn constant_byte_len(value: &Constant) -> usize {
        match value {
            Constant::String(v) => v.len(),
            Constant::Bytes(v) => v.len(),
            Constant::Record { fields, .. } => fields
                .iter()
                .fold(fields.len().saturating_mul(8), |total, field| {
                    total.saturating_add(Self::constant_byte_len(field))
                }),
            Constant::Enum { payload, .. } => payload.as_ref().map_or(8, |payload| {
                8usize.saturating_add(Self::constant_byte_len(payload))
            }),
            Constant::List(items) => items
                .iter()
                .fold(items.len().saturating_mul(8), |total, item| {
                    total.saturating_add(Self::constant_byte_len(item))
                }),
            _ => 0,
        }
    }
    fn from_constant(value: &Constant) -> Self {
        match value {
            Constant::Bool(v) => Self::Bool(*v),
            Constant::I32(v) => Self::I32(*v),
            Constant::I64(v) => Self::I64(*v),
            Constant::F64(v) => Self::F64(*v),
            Constant::String(v) => Self::String(v.clone()),
            Constant::Bytes(v) => Self::Bytes(v.clone()),
            Constant::Record { type_id, fields } => Self::Record {
                type_id: *type_id,
                fields: fields.iter().map(Self::from_constant).collect(),
            },
            Constant::Enum {
                type_id,
                variant,
                payload,
            } => Self::Enum {
                type_id: *type_id,
                variant: *variant,
                payload: payload
                    .as_ref()
                    .map(|payload| Box::new(Self::from_constant(payload))),
            },
            Constant::List(items) => Self::List(items.iter().map(Self::from_constant).collect()),
            // Style constants are template-only (ABI 7) and never inhabit
            // registers; program validation rejects `Const` uses, so this
            // arm is unreachable for verified programs. Map to empty bytes
            // instead of panicking so defensive callers stay total.
            Constant::Style(_) => Self::Bytes(Vec::new()),
        }
    }
}

/// Canonical full identity for one `.nxb` section-3 state slot.
///
/// The portable schema declares state once per declaration; a single app
/// instance owns it, so the canonical mounted instance is `0` and there is
/// no collection item key. Runtime instances created later (mounted
/// instances, collection rows, AOT handoff entries) carry their own full
/// [`StateIdentity`] and coexist with the canonical entry without colliding.
pub fn canonical_state_identity(app_identity: &str, slot: &StateSlot) -> StateIdentity {
    StateIdentity {
        app: app_identity.to_owned(),
        declaration_owner: DeclarationId(slot.declaration_owner),
        mounted_instance: 0,
        collection_item_key: None,
        state_declaration: slot.id,
    }
}

/// VM state store keyed by the complete frozen [`StateIdentity`]:
/// `(app, declaration_owner, mounted_instance, collection_item_key,
/// state_declaration)`. Two mounted instances or two collection items that
/// share one `StateId` declaration hold independent values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VmState {
    values: BTreeMap<StateIdentity, Value>,
}

impl VmState {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn get(&self, identity: &StateIdentity) -> Option<&Value> {
        self.values.get(identity)
    }
    pub fn value_type(&self, identity: &StateIdentity) -> Option<RegisterType> {
        self.values.get(identity).map(Value::register_type)
    }
    pub fn set(&mut self, identity: StateIdentity, value: Value) {
        self.values.insert(identity, value);
    }
    pub fn remove(&mut self, identity: &StateIdentity) -> Option<Value> {
        self.values.remove(identity)
    }
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&StateIdentity, &Value)> {
        self.values.iter()
    }
    /// Every entry for one state declaration, across mounted instances and
    /// collection items. Bytecode execution never uses this: it resolves the
    /// canonical identity through [`VerifiedProgram::state_identity`].
    pub fn iter_declaration(
        &self,
        declaration: StateId,
    ) -> impl Iterator<Item = (&StateIdentity, &Value)> {
        self.values
            .iter()
            .filter(move |(identity, _)| identity.state_declaration == declaration)
    }
}

/// Artifact-scoped content catalogs (translations / theme tokens) supplied by
/// the host for exactly one selected OTA artifact.
///
/// Portable bytecode carries no localized-text marker: a static localized
/// `Text` lowers to a plain string constant whose value is its own
/// localization key. Hosts therefore resolve template constants through
/// [`ContentCatalogs::localized_text`] at render time —
/// `catalog["key"] ?? compiledConstant` — so a content-only update changes
/// displayed strings without touching any bytecode function. With no catalog
/// installed (the default), resolution returns the compiled constant
/// unchanged and execution behavior is byte-identical.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContentCatalogs {
    strings: BTreeMap<String, String>,
    theme: BTreeMap<String, String>,
}

impl ContentCatalogs {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Build from pre-parsed catalog entries, enforcing the same bounded
    /// caps the native catalog parsers enforce (8192 entries, 256-byte keys,
    /// 4096-byte values per catalog kind). Oversized inputs fail closed
    /// instead of being silently truncated.
    pub fn try_new(
        strings: BTreeMap<String, String>,
        theme: BTreeMap<String, String>,
    ) -> Result<Self, VmError> {
        for entries in [&strings, &theme] {
            if entries.len() > nexa_program::MAX_CONTENT_CATALOG_ENTRIES {
                return Err(VmError::InvalidProgram(
                    "content catalog entry limit exceeded".into(),
                ));
            }
            for (key, value) in entries {
                if key.is_empty() || key.len() > nexa_program::MAX_CONTENT_CATALOG_KEY_BYTES {
                    return Err(VmError::InvalidProgram("content catalog key limit".into()));
                }
                if value.len() > nexa_program::MAX_CONTENT_CATALOG_VALUE_BYTES {
                    return Err(VmError::InvalidProgram(
                        "content catalog value limit".into(),
                    ));
                }
            }
        }
        Ok(Self { strings, theme })
    }

    /// Resolve one static localized string: the catalog entry for `key`, or
    /// the compiled `fallback` (the constant itself) when absent.
    pub fn localized_text(&self, key: &str, fallback: &str) -> String {
        self.strings
            .get(key)
            .cloned()
            .unwrap_or_else(|| fallback.to_owned())
    }

    /// Raw string-catalog entry, when present.
    pub fn string_entry(&self, key: &str) -> Option<&str> {
        self.strings.get(key).map(String::as_str)
    }

    /// Raw theme-token value (for example `color.primary`), when present.
    pub fn theme_token(&self, name: &str) -> Option<&str> {
        self.theme.get(name).map(String::as_str)
    }

    /// Theme token value, or `fallback` when the token is absent.
    pub fn theme_value(&self, name: &str, fallback: &str) -> String {
        self.theme
            .get(name)
            .cloned()
            .unwrap_or_else(|| fallback.to_owned())
    }

    /// Parse a theme token as a `#rrggbb` / `#rrggbbaa` color, returning
    /// `(red, green, blue, alpha)` bytes. Absent tokens and malformed values
    /// return `None` so callers apply their compiled/default color.
    pub fn theme_color(&self, name: &str) -> Option<(u8, u8, u8, u8)> {
        parse_theme_color(self.theme.get(name)?)
    }

    pub fn strings(&self) -> &BTreeMap<String, String> {
        &self.strings
    }

    pub fn theme(&self) -> &BTreeMap<String, String> {
        &self.theme
    }

    pub fn is_empty(&self) -> bool {
        self.strings.is_empty() && self.theme.is_empty()
    }
}

/// Parse `#rrggbb` / `#rrggbbaa` hex color strings (the theme fixture
/// convention). Anything else returns `None`.
pub fn parse_theme_color(value: &str) -> Option<(u8, u8, u8, u8)> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    let component = |start: usize| u8::from_str_radix(&hex[start..start + 2], 16).ok();
    let red = component(0)?;
    let green = component(2)?;
    let blue = component(4)?;
    let alpha = if hex.len() == 8 { component(6)? } else { 0xff };
    Some((red, green, blue, alpha))
}

/// Resolve a localized string through an optional catalog set:
/// `lookup(key) ?? inner value`. `None` (the default) is the identity.
pub fn resolve_localized_text(
    catalogs: Option<&ContentCatalogs>,
    key: &str,
    inner_value: &str,
) -> String {
    match catalogs {
        Some(catalogs) => catalogs.localized_text(key, inner_value),
        None => inner_value.to_owned(),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VmLimits {
    pub max_steps: u64,
    pub max_call_depth: usize,
    pub max_registers_per_function: usize,
    pub max_instructions_per_function: usize,
    pub max_arguments: usize,
    pub max_value_bytes: usize,
    pub max_total_value_bytes: usize,
    /// Maximum in-memory typed register frame retained for one suspension.
    pub max_continuation_bytes: usize,
    pub max_analysis_cells: usize,
}

impl Default for VmLimits {
    fn default() -> Self {
        Self {
            max_steps: 100_000,
            max_call_depth: 64,
            max_registers_per_function: 4_096,
            max_instructions_per_function: 65_536,
            max_arguments: 256,
            max_value_bytes: 1 << 20,
            max_total_value_bytes: 16 << 20,
            max_continuation_bytes: 16 << 20,
            max_analysis_cells: 1_000_000,
        }
    }
}

/// A capability host is the only route from portable code to external effects.
/// Implementations must explicitly allow IDs and validate their own typed input.
pub trait CapabilityHost {
    fn signature(&self, capability: &CapabilityDescriptor) -> Option<CapabilitySignature>;
    fn invoke(
        &mut self,
        capability: &CapabilityDescriptor,
        arguments: &[Value],
    ) -> Result<Option<Value>, String>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapabilitySignature {
    pub abi_version: u32,
    pub arguments: Vec<RegisterType>,
    pub result: Option<RegisterType>,
}

/// A typed host effect yielded by an async entry. Arguments are owned copies;
/// the VM retains no host pointers while the effect is being handled.
#[derive(Clone, PartialEq)]
pub struct AsyncEffect {
    pub request_id: u64,
    pub capability: CapabilityId,
    pub suspension_id: u32,
    pub arguments: Vec<Value>,
}

impl fmt::Debug for AsyncEffect {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AsyncEffect")
            .field("request_id", &self.request_id)
            .field("capability", &self.capability)
            .field("suspension_id", &self.suspension_id)
            .field("argument_count", &self.arguments.len())
            .finish()
    }
}

/// One suspended caller frame below the frame that yielded the pending
/// host effect (ABI 8 call-stack suspension): when the callee frame
/// completes, its return value is written to `result_dst` in this frame
/// and execution resumes at `resume_pc`.
#[derive(Clone)]
struct CallerFrame {
    function: FunctionId,
    registers: Vec<Option<Value>>,
    resume_pc: usize,
    result_dst: Option<Register>,
    result_type: Option<RegisterType>,
}

/// An opaque, single-use continuation returned by [`AsyncOutcome::Pending`].
/// It is intentionally not `Clone`; resume consumes it.
pub struct AsyncTask {
    program_instance_id: u64,
    entry: FunctionId,
    resume_pc: usize,
    registers: Vec<Option<Value>>,
    result_dst: Option<Register>,
    result_type: Option<RegisterType>,
    capability: CapabilityId,
    request_id: u64,
    next_request_id: u64,
    /// Suspended caller frames, immediate caller first (ABI 8).
    callers: Vec<CallerFrame>,
}

/// A spawned task retained in the VM spawn registry (ABI 8 `SpawnTask`):
/// the host drives it with [`VerifiedProgram::take_spawned`] /
/// [`VerifiedProgram::resume_spawned`] and cancels it with
/// [`VerifiedProgram::cancel_spawned`] or the `CancelTask` opcode.
pub struct SpawnedTask {
    pub handle: u64,
    pub effect: AsyncEffect,
    task: AsyncTask,
}

impl fmt::Debug for SpawnedTask {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SpawnedTask")
            .field("handle", &self.handle)
            .field("effect", &self.effect)
            .finish_non_exhaustive()
    }
}

/// Outcome of resuming one spawned task.
pub enum SpawnedOutcome {
    Complete { handle: u64, value: Option<Value> },
    Pending { handle: u64, effect: AsyncEffect },
}

impl fmt::Debug for SpawnedOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Complete { handle, .. } => formatter
                .debug_struct("SpawnedOutcome::Complete")
                .field("handle", handle)
                .finish_non_exhaustive(),
            Self::Pending { handle, effect } => formatter
                .debug_struct("SpawnedOutcome::Pending")
                .field("handle", handle)
                .field("effect", effect)
                .finish_non_exhaustive(),
        }
    }
}

struct StoredSpawn {
    task: AsyncTask,
    effect: AsyncEffect,
}

struct PendingSpawn {
    handle: u64,
    frame: SuspendedFrame,
}

impl fmt::Debug for AsyncTask {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AsyncTask")
            .field("entry", &self.entry)
            .field("resume_pc", &self.resume_pc)
            .field("capability", &self.capability)
            .field("request_id", &self.request_id)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub enum AsyncOutcome {
    Complete {
        value: Option<Value>,
    },
    Pending {
        task: AsyncTask,
        effect: AsyncEffect,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum VmError {
    InvalidProgram(String),
    DuplicateFunction(FunctionId),
    UnknownFunction(FunctionId),
    UnknownCapability(CapabilityId),
    UnsupportedCapability(CapabilityId),
    UnsupportedAsyncCall,
    AsyncResultMustBeVoid(FunctionId),
    AsyncTaskProgramMismatch,
    AsyncRequestMismatch {
        expected: u64,
        actual: u64,
    },
    ContinuationLimitExceeded,
    RequestIdExhausted,
    ProgramIdentityExhausted,
    UnsupportedRegisterType(FunctionId),
    CallSignatureMismatch(FunctionId),
    ReturnTypeMismatch(FunctionId),
    EntryArgumentCount {
        expected: usize,
        actual: usize,
    },
    EntryArgumentType {
        index: usize,
    },
    RegisterTypeMismatch {
        function: FunctionId,
        register: Register,
    },
    RegisterUninitialized {
        function: FunctionId,
        register: Register,
    },
    MissingState(StateId),
    StateTypeMismatch(StateId),
    InvalidConstant(u32),
    InvalidProgramCounter {
        function: FunctionId,
        pc: usize,
    },
    StepLimitExceeded,
    CallDepthExceeded,
    RegisterLimitExceeded(FunctionId),
    InstructionLimitExceeded(FunctionId),
    VerifierLimitExceeded(FunctionId),
    UninitializedRead {
        function: FunctionId,
        register: Register,
    },
    ArgumentLimitExceeded,
    ValueLimitExceeded,
    TotalValueLimitExceeded,
    IntegerOverflow,
    DivisionByZero,
    ComparisonUndefined,
    IndexOutOfBounds,
    EnumVariantMismatch,
    MissingReturn(FunctionId),
    HostFailure(String),
    HostPanicked,
    /// ABI 9 typed throw that reached the entry boundary without an
    /// enclosing `EnterTry` handler. The payload is the thrown value
    /// (its register type is the throwing function's failure type).
    Thrown(Value),
}

#[derive(Clone, Debug)]
struct Signature {
    arguments: Option<Vec<RegisterType>>,
    result: Option<RegisterType>,
}

pub struct VerifiedProgram {
    instance_id: u64,
    /// Function bodies behind `Arc` so a fork (`verify_fork`) can reuse the
    /// previous generation's unchanged bodies (and their cached analyses)
    /// instead of re-cloning and re-analyzing every function per edit.
    functions: BTreeMap<FunctionId, std::sync::Arc<FunctionBody>>,
    async_entries: BTreeSet<FunctionId>,
    function_arities: BTreeMap<FunctionId, usize>,
    /// Per-function return-register type (the `Signature.result` computed at
    /// verify time), retained so `verify_fork` can reuse it for unchanged
    /// bodies without rescanning their return instructions.
    function_results: BTreeMap<FunctionId, Option<RegisterType>>,
    constants: std::sync::Arc<Vec<Constant>>,
    capabilities: std::sync::Arc<BTreeMap<CapabilityId, CapabilityDescriptor>>,
    state_types: BTreeMap<StateId, RegisterType>,
    /// `StateId` -> canonical full identity derived from the state schema.
    /// Program validation requires every bytecode state access to name a
    /// declared slot, so this map is total over reachable state IDs.
    state_identities: BTreeMap<StateId, StateIdentity>,
    state_fingerprints: BTreeMap<StateId, TypeFingerprint>,
    state_initializers: VmState,
    required_state_ids: BTreeSet<StateId>,
    /// Section-2 type descriptors by ID, retained so portable values can be
    /// reconstructed into nominal VM record/enum values type-awarely (see
    /// `snapshot::VerifiedProgram::state_from_portable`).
    types: std::sync::Arc<BTreeMap<u32, TypeKind>>,
    limits: VmLimits,
    /// Host-supplied content catalogs for this artifact only. Empty by
    /// default; never consulted by bytecode execution.
    content_catalogs: ContentCatalogs,
    /// Spawned-task continuations keyed by handle token (ABI 8). Spawned
    /// children commit here only when the spawning execution commits, so
    /// a rolled-back execution never leaks a live continuation.
    spawn_registry: Mutex<BTreeMap<u64, StoredSpawn>>,
    next_spawn_handle: AtomicU64,
    next_spawn_request_id: AtomicU64,
}

static NEXT_PROGRAM_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

struct ExecutionContext<'a, H: CapabilityHost> {
    state: &'a mut VmState,
    state_identities: &'a BTreeMap<StateId, StateIdentity>,
    host: &'a mut H,
    host_signatures: &'a BTreeMap<CapabilityId, CapabilitySignature>,
    capabilities: &'a BTreeMap<CapabilityId, CapabilityDescriptor>,
    meter: &'a mut Meter,
    frames: &'a mut usize,
    /// Spawned child continuations produced during this execution; they
    /// commit to the spawn registry only when the execution commits.
    spawned: Vec<PendingSpawn>,
    /// Handle tokens cancelled during this execution.
    cancelled: Vec<u64>,
}

enum FrameOutcome {
    Complete(Option<Value>),
    Pending(SuspendedFrame),
}

struct SuspendedFrame {
    function: FunctionId,
    resume_pc: usize,
    registers: Vec<Option<Value>>,
    result_dst: Option<Register>,
    result_type: Option<RegisterType>,
    capability: CapabilityId,
    suspension_id: u32,
    request_id: u64,
    arguments: Vec<Value>,
    /// Suspended caller frames below this frame, immediate caller first
    /// (ABI 8 call-stack suspension through `Call`).
    callers: Vec<CallerFrame>,
}

/// Verify stage shared by [`VerifiedProgram::verify`] and
/// [`VerifiedProgram::verify_fork`]: every call edge (direct, host, async,
/// spawn) plus per-instruction aggregate checks, in the same function and
/// instruction order both entry points have always used.
fn check_call_edges(
    functions: &BTreeMap<FunctionId, std::sync::Arc<FunctionBody>>,
    signatures: &mut BTreeMap<FunctionId, Signature>,
    function_arities: &BTreeMap<FunctionId, usize>,
    async_entries: &BTreeSet<FunctionId>,
    capabilities: &BTreeMap<CapabilityId, CapabilityDescriptor>,
    types: &BTreeMap<u32, TypeKind>,
    limits: VmLimits,
) -> Result<(), VmError> {
    for function in functions.values() {
        for instruction in &function.instructions {
            if let Instruction::Call {
                function: callee_id,
                args,
                ..
            } = instruction
            {
                // ABI 8: an async-capable callee may be awaited only
                // from an async-capable caller (the call-stack
                // suspension carries the caller frame). A purely
                // synchronous caller may not suspend transitively;
                // rejecting the first synchronous edge into the
                // async-capable subgraph also rejects transitive
                // paths at that edge.
                if async_entries.contains(callee_id) && !async_entries.contains(&function.id) {
                    return Err(VmError::UnsupportedAsyncCall);
                }
                let callee = functions
                    .get(callee_id)
                    .ok_or(VmError::UnknownFunction(*callee_id))?;
                let callee_arity = function_arities
                    .get(callee_id)
                    .copied()
                    .ok_or(VmError::UnknownFunction(*callee_id))?;
                if args.len() != callee_arity || args.len() > limits.max_arguments {
                    return Err(VmError::CallSignatureMismatch(*callee_id));
                }
                let mut argument_types = Vec::with_capacity(args.len());
                for register in args {
                    argument_types.push(
                        function
                            .registers
                            .get(register.0 as usize)
                            .ok_or_else(|| {
                                VmError::InvalidProgram(
                                    "call argument register out of bounds".into(),
                                )
                            })?
                            .clone(),
                    );
                }
                // Both mismatches below report the same error for this
                // callee, so storing the first-seen argument types after
                // the register zip check is unobservable versus storing
                // them first (and saves a clone per distinct callee).
                let signature = signatures
                    .get_mut(callee_id)
                    .ok_or(VmError::UnknownFunction(*callee_id))?;
                let mut store_arguments = false;
                if let Some(existing) = &signature.arguments {
                    if existing != &argument_types {
                        return Err(VmError::CallSignatureMismatch(*callee_id));
                    }
                } else {
                    store_arguments = true;
                }
                if argument_types
                    .iter()
                    .zip(&callee.registers)
                    .any(|(argument, register)| argument != register)
                {
                    return Err(VmError::CallSignatureMismatch(*callee_id));
                }
                if store_arguments {
                    signature.arguments = Some(argument_types);
                }
                if let Instruction::Call { dst: Some(dst), .. } = instruction
                    && signature.result.as_ref() != function.registers.get(dst.0 as usize)
                {
                    return Err(VmError::ReturnTypeMismatch(*callee_id));
                }
            }
            if let Instruction::CallHost { capability, .. } = instruction
                && !capabilities.contains_key(capability)
            {
                return Err(VmError::UnknownCapability(*capability));
            }
            if let Instruction::CallHost { args, .. } = instruction
                && args.len() > limits.max_arguments
            {
                return Err(VmError::ArgumentLimitExceeded);
            }
            if let Instruction::CallHostAsync { args, .. } = instruction
                && args.len() > limits.max_arguments
            {
                return Err(VmError::ArgumentLimitExceeded);
            }
            if let Instruction::SpawnTask {
                function: callee_id,
                args,
                ..
            } = instruction
            {
                let callee = functions
                    .get(callee_id)
                    .ok_or(VmError::UnknownFunction(*callee_id))?;
                if args.len() != function_arities.get(callee_id).copied().unwrap_or(0)
                    || args.len() > limits.max_arguments
                {
                    return Err(VmError::CallSignatureMismatch(*callee_id));
                }
                for (register, expected) in args.iter().zip(&callee.registers) {
                    let actual = function.registers.get(register.0 as usize).ok_or_else(|| {
                        VmError::InvalidProgram("spawn argument register out of bounds".into())
                    })?;
                    if actual != expected {
                        return Err(VmError::CallSignatureMismatch(*callee_id));
                    }
                }
            }
            verify_aggregate_instruction(function, instruction, types)?;
        }
    }
    Ok(())
}

/// Verify stage shared by `verify`/`verify_fork`: canonical state identities,
/// fingerprints, initializer values (+ their type merge into `state_types`),
/// and the constant size bound, in the original order.
#[allow(clippy::type_complexity)]
fn build_state_maps(
    app_identity: &str,
    state_schema: &nexa_program::StateSchema,
    constants: &[Constant],
    limits: VmLimits,
    state_types: &mut BTreeMap<StateId, RegisterType>,
) -> Result<
    (
        BTreeMap<StateId, StateIdentity>,
        BTreeMap<StateId, TypeFingerprint>,
        VmState,
    ),
    VmError,
> {
    let mut state_identities = BTreeMap::new();
    let mut state_fingerprints = BTreeMap::new();
    for slot in &state_schema.slots {
        state_identities.insert(slot.id, canonical_state_identity(app_identity, slot));
        state_fingerprints.insert(slot.id, TypeFingerprint(slot.type_fingerprint));
    }
    let mut state_initializers = VmState::new();
    for slot in &state_schema.slots {
        if let Some(index) = slot.initializer_constant {
            let constant = constants
                .get(index as usize)
                .ok_or(VmError::InvalidConstant(index))?;
            let value = Value::from_constant(constant);
            if value.byte_len() > limits.max_value_bytes {
                return Err(VmError::ValueLimitExceeded);
            }
            state_initializers.set(canonical_state_identity(app_identity, slot), value);
        }
    }
    for (identity, value) in state_initializers.iter() {
        let state_id = identity.state_declaration;
        match state_types.get(&state_id) {
            Some(expected) if !value.matches_register_type(expected) => {
                return Err(VmError::StateTypeMismatch(state_id));
            }
            Some(_) => {}
            None => {
                state_types.insert(state_id, value.register_type());
            }
        }
    }
    for constant in constants {
        if Value::constant_byte_len(constant) > limits.max_value_bytes {
            return Err(VmError::ValueLimitExceeded);
        }
    }
    Ok((state_identities, state_fingerprints, state_initializers))
}

impl VerifiedProgram {
    /// Validate the complete program before exposing it to the executor.
    pub fn verify(program: PortableProgram, limits: VmLimits) -> Result<Self, VmError> {
        program
            .validate()
            .map_err(|error| VmError::InvalidProgram(error.to_string()))?;
        // Move (do not clone) the descriptor tables: `verify` owns the
        // program, and every fork candidate re-verifies a cloned program
        // through this path, so per-descriptor clones dominated fork cost.
        let capabilities: BTreeMap<_, _> = program
            .capabilities
            .into_iter()
            .map(|descriptor| (descriptor.id, descriptor))
            .collect();
        let types: BTreeMap<u32, TypeKind> = program
            .types_and_constants
            .types
            .into_iter()
            .map(|descriptor| (descriptor.id, descriptor.kind))
            .collect();
        let mut functions = BTreeMap::new();
        let mut direct_async = BTreeSet::new();
        let mut called_by_call: BTreeSet<FunctionId> = BTreeSet::new();
        let mut callers: BTreeMap<FunctionId, Vec<FunctionId>> = BTreeMap::new();
        for function in program.functions {
            // No per-function `validate()` here: `program.validate()` above
            // already validated every function body (it runs before any
            // per-function limit/type check below can be reached), so the
            // former second full scan was unreachable dead work per fork.
            let is_async_entry = function
                .instructions
                .iter()
                .any(|instruction| matches!(instruction, Instruction::CallHostAsync { .. }));
            if is_async_entry {
                direct_async.insert(function.id);
            }
            // Collect call edges during the build scan (the former separate
            // pass over every instruction only fed the two sets below).
            for instruction in &function.instructions {
                if let Instruction::Call {
                    function: callee, ..
                } = instruction
                {
                    called_by_call.insert(*callee);
                    callers.entry(*callee).or_default().push(function.id);
                }
            }
            if function.registers.len() > limits.max_registers_per_function {
                return Err(VmError::RegisterLimitExceeded(function.id));
            }
            if function.instructions.len() > limits.max_instructions_per_function {
                return Err(VmError::InstructionLimitExceeded(function.id));
            }
            if function
                .registers
                .iter()
                .any(|ty| !is_supported_type(ty, &types))
            {
                return Err(VmError::UnsupportedRegisterType(function.id));
            }
            if !matches!(
                function.instructions.last(),
                Some(Instruction::Return { .. } | Instruction::Jump { .. })
            ) {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} can fall through",
                    function.id
                )));
            }
            // `function` is already owned (moved out of the program), so
            // wrapping it in an `Arc` (one allocation, no body clone) lets a
            // later fork reuse this exact body for unchanged functions.
            let function_id = function.id;
            if functions
                .insert(function_id, std::sync::Arc::new(function))
                .is_some()
            {
                return Err(VmError::DuplicateFunction(function_id));
            }
        }
        // ABI 8 async-capability fixpoint: a function is async-capable
        // when it suspends directly (`CallHostAsync`) or calls an
        // async-capable function. Awaited async helpers may return
        // values (their caller receives the resume value); the Void
        // requirement applies precisely to functions nobody calls —
        // the startable entries hosts launch directly. The fixpoint runs
        // as a reverse-edge worklist over the edges collected above
        // instead of rescanning every instruction per growth round.
        for function_id in &direct_async {
            let function = &functions[function_id];
            if function_result_type(function)?.is_some() && !called_by_call.contains(function_id) {
                return Err(VmError::AsyncResultMustBeVoid(*function_id));
            }
        }
        let mut async_entries = direct_async;
        let mut async_work: std::collections::VecDeque<FunctionId> =
            async_entries.iter().copied().collect();
        while let Some(callee) = async_work.pop_front() {
            if let Some(callers_of_callee) = callers.get(&callee) {
                for caller in callers_of_callee {
                    if async_entries.insert(*caller) {
                        async_work.push_back(*caller);
                    }
                }
            }
        }
        let mut signatures = BTreeMap::new();
        let mut function_arities = BTreeMap::new();
        let mut function_results = BTreeMap::new();
        let mut state_types = BTreeMap::new();
        let mut required_state_ids = BTreeSet::new();
        for function in functions.values() {
            let result = function_result_type(function)?;
            let arity = infer_function_arity(function, limits.max_analysis_cells)?;
            function_arities.insert(function.id, arity);
            function_results.insert(function.id, result.clone());
            signatures.insert(
                function.id,
                Signature {
                    arguments: None,
                    result,
                },
            );
            for instruction in &function.instructions {
                match instruction {
                    Instruction::LoadState { dst, state } => {
                        required_state_ids.insert(*state);
                        let register_type =
                            function.registers.get(dst.0 as usize).ok_or_else(|| {
                                VmError::InvalidProgram("state load register out of bounds".into())
                            })?;
                        merge_state_type(&mut state_types, *state, register_type)?;
                    }
                    Instruction::StoreState { state, src } => {
                        let register_type =
                            function.registers.get(src.0 as usize).ok_or_else(|| {
                                VmError::InvalidProgram("state store register out of bounds".into())
                            })?;
                        merge_state_type(&mut state_types, *state, register_type)?;
                    }
                    _ => {}
                }
            }
        }
        check_call_edges(
            &functions,
            &mut signatures,
            &function_arities,
            &async_entries,
            &capabilities,
            &types,
            limits,
        )?;
        let (state_identities, state_fingerprints, state_initializers) = build_state_maps(
            &program.manifest.app_identity,
            &program.state_schema,
            &program.types_and_constants.constants,
            limits,
            &mut state_types,
        )?;
        let instance_id = NEXT_PROGRAM_INSTANCE_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| VmError::ProgramIdentityExhausted)?;
        Ok(Self {
            instance_id,
            functions,
            async_entries,
            function_arities,
            function_results,
            constants: std::sync::Arc::new(program.types_and_constants.constants),
            capabilities: std::sync::Arc::new(capabilities),
            state_types,
            state_identities,
            state_fingerprints,
            state_initializers,
            required_state_ids,
            types: std::sync::Arc::new(types),
            limits,
            content_catalogs: ContentCatalogs::empty(),
            spawn_registry: Mutex::new(BTreeMap::new()),
            next_spawn_handle: AtomicU64::new(1),
            next_spawn_request_id: AtomicU64::new(1 << 32),
        })
    }

    /// Verify a program and every host capability signature before activation.
    /// This is the preferred entry point for hosts with a fixed capability
    /// registry. `verify` remains useful for runtimes that validate their host
    /// registry immediately before executing an entry.
    pub fn verify_with_host(
        program: PortableProgram,
        limits: VmLimits,
        host: &impl CapabilityHost,
    ) -> Result<Self, VmError> {
        let verified = Self::verify(program, limits)?;
        verified.validate_capability_signatures(host)?;
        Ok(verified)
    }

    /// Fork-aware verification of a delta candidate against the previous
    /// generation: same validation stages and error precedence as
    /// [`Self::verify`], but functions whose bodies are unchanged from
    /// `previous` reuse the previous `Arc<FunctionBody>` and its cached
    /// arity/result analyses instead of being re-cloned by the caller into
    /// fresh bodies and re-analyzed (the per-function definite-assignment
    /// dataflow was ~98% of full-verify cost on hot-reload-shaped
    /// programs). Changed and new functions are analyzed exactly as in
    /// `verify`; with different `limits` nothing is reused. Hosts that
    /// retain the active program in an `Arc` can skip the candidate clone
    /// entirely by moving sections here as they adopt this entry point —
    /// the FFI fork site (`prepare_program_delta` in nexa-runtime-ffi)
    /// currently clones `candidate.program` into `verify_with_host`.
    pub fn verify_fork(
        previous: &VerifiedProgram,
        program: PortableProgram,
        limits: VmLimits,
    ) -> Result<Self, VmError> {
        program
            .validate()
            .map_err(|error| VmError::InvalidProgram(error.to_string()))?;
        let capabilities: BTreeMap<_, _> = program
            .capabilities
            .into_iter()
            .map(|descriptor| (descriptor.id, descriptor))
            .collect();
        let types: BTreeMap<u32, TypeKind> = program
            .types_and_constants
            .types
            .into_iter()
            .map(|descriptor| (descriptor.id, descriptor.kind))
            .collect();
        let reuse_analyses = previous.limits == limits;
        let mut functions = BTreeMap::new();
        let mut reused: BTreeSet<FunctionId> = BTreeSet::new();
        let mut direct_async = BTreeSet::new();
        let mut called_by_call: BTreeSet<FunctionId> = BTreeSet::new();
        let mut callers: BTreeMap<FunctionId, Vec<FunctionId>> = BTreeMap::new();
        for function in program.functions {
            let is_async_entry = function
                .instructions
                .iter()
                .any(|instruction| matches!(instruction, Instruction::CallHostAsync { .. }));
            if is_async_entry {
                direct_async.insert(function.id);
            }
            for instruction in &function.instructions {
                if let Instruction::Call {
                    function: callee, ..
                } = instruction
                {
                    called_by_call.insert(*callee);
                    callers.entry(*callee).or_default().push(function.id);
                }
            }
            if function.registers.len() > limits.max_registers_per_function {
                return Err(VmError::RegisterLimitExceeded(function.id));
            }
            if function.instructions.len() > limits.max_instructions_per_function {
                return Err(VmError::InstructionLimitExceeded(function.id));
            }
            if function
                .registers
                .iter()
                .any(|ty| !is_supported_type(ty, &types))
            {
                return Err(VmError::UnsupportedRegisterType(function.id));
            }
            if !matches!(
                function.instructions.last(),
                Some(Instruction::Return { .. } | Instruction::Jump { .. })
            ) {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} can fall through",
                    function.id
                )));
            }
            let function_id = function.id;
            let body = if reuse_analyses {
                match previous.functions.get(&function_id) {
                    Some(previous_body) if **previous_body == function => {
                        reused.insert(function_id);
                        std::sync::Arc::clone(previous_body)
                    }
                    _ => std::sync::Arc::new(function),
                }
            } else {
                std::sync::Arc::new(function)
            };
            if functions.insert(function_id, body).is_some() {
                return Err(VmError::DuplicateFunction(function_id));
            }
        }
        for function_id in &direct_async {
            let function = &functions[function_id];
            let result = if reused.contains(function_id) {
                match previous.function_results.get(function_id) {
                    Some(result) => result.clone(),
                    None => function_result_type(function)?,
                }
            } else {
                function_result_type(function)?
            };
            if result.is_some() && !called_by_call.contains(function_id) {
                return Err(VmError::AsyncResultMustBeVoid(*function_id));
            }
        }
        let mut async_entries = direct_async;
        let mut async_work: std::collections::VecDeque<FunctionId> =
            async_entries.iter().copied().collect();
        while let Some(callee) = async_work.pop_front() {
            if let Some(callers_of_callee) = callers.get(&callee) {
                for caller in callers_of_callee {
                    if async_entries.insert(*caller) {
                        async_work.push_back(*caller);
                    }
                }
            }
        }
        let mut signatures = BTreeMap::new();
        let mut function_arities = BTreeMap::new();
        let mut function_results = BTreeMap::new();
        let mut state_types = BTreeMap::new();
        let mut required_state_ids = BTreeSet::new();
        for function in functions.values() {
            let cached = if reused.contains(&function.id) {
                match (
                    previous.function_arities.get(&function.id),
                    previous.function_results.get(&function.id),
                ) {
                    (Some(arity), Some(result)) => Some((*arity, result.clone())),
                    _ => None,
                }
            } else {
                None
            };
            let (result, arity) = match cached {
                Some((arity, result)) => (result, arity),
                None => {
                    let result = function_result_type(function)?;
                    let arity = infer_function_arity(function, limits.max_analysis_cells)?;
                    (result, arity)
                }
            };
            function_arities.insert(function.id, arity);
            function_results.insert(function.id, result.clone());
            signatures.insert(
                function.id,
                Signature {
                    arguments: None,
                    result,
                },
            );
            for instruction in &function.instructions {
                match instruction {
                    Instruction::LoadState { dst, state } => {
                        required_state_ids.insert(*state);
                        let register_type =
                            function.registers.get(dst.0 as usize).ok_or_else(|| {
                                VmError::InvalidProgram("state load register out of bounds".into())
                            })?;
                        merge_state_type(&mut state_types, *state, register_type)?;
                    }
                    Instruction::StoreState { state, src } => {
                        let register_type =
                            function.registers.get(src.0 as usize).ok_or_else(|| {
                                VmError::InvalidProgram("state store register out of bounds".into())
                            })?;
                        merge_state_type(&mut state_types, *state, register_type)?;
                    }
                    _ => {}
                }
            }
        }
        check_call_edges(
            &functions,
            &mut signatures,
            &function_arities,
            &async_entries,
            &capabilities,
            &types,
            limits,
        )?;
        let (state_identities, state_fingerprints, state_initializers) = build_state_maps(
            &program.manifest.app_identity,
            &program.state_schema,
            &program.types_and_constants.constants,
            limits,
            &mut state_types,
        )?;
        let instance_id = NEXT_PROGRAM_INSTANCE_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| VmError::ProgramIdentityExhausted)?;
        Ok(Self {
            instance_id,
            functions,
            async_entries,
            function_arities,
            function_results,
            constants: std::sync::Arc::new(program.types_and_constants.constants),
            capabilities: std::sync::Arc::new(capabilities),
            state_types,
            state_identities,
            state_fingerprints,
            state_initializers,
            required_state_ids,
            types: std::sync::Arc::new(types),
            limits,
            content_catalogs: ContentCatalogs::empty(),
            spawn_registry: Mutex::new(BTreeMap::new()),
            next_spawn_handle: AtomicU64::new(1),
            next_spawn_request_id: AtomicU64::new(1 << 32),
        })
    }

    /// [`Self::verify_fork`] plus host capability-signature validation.
    pub fn verify_fork_with_host(
        previous: &VerifiedProgram,
        program: PortableProgram,
        limits: VmLimits,
        host: &impl CapabilityHost,
    ) -> Result<Self, VmError> {
        let verified = Self::verify_fork(previous, program, limits)?;
        verified.validate_capability_signatures(host)?;
        Ok(verified)
    }

    /// Attach the content catalogs of exactly this artifact. Hosts resolve
    /// static localized template constants through
    /// [`VerifiedProgram::localized_text`]; bytecode execution is unaffected.
    pub fn with_content_catalogs(mut self, catalogs: ContentCatalogs) -> Self {
        self.content_catalogs = catalogs;
        self
    }

    pub fn content_catalogs(&self) -> &ContentCatalogs {
        &self.content_catalogs
    }

    /// Resolve a static localized string constant for rendering:
    /// catalog entry for `key`, else the compiled `fallback` constant.
    pub fn localized_text(&self, key: &str, fallback: &str) -> String {
        self.content_catalogs.localized_text(key, fallback)
    }

    /// Validate signatures for all sync and async capability instructions,
    /// including cold paths, before any entry can produce an effect.
    pub fn validate_capability_signatures(
        &self,
        host: &impl CapabilityHost,
    ) -> Result<(), VmError> {
        self.collect_capability_signatures(host).map(|_| ())
    }

    fn collect_capability_signatures(
        &self,
        host: &impl CapabilityHost,
    ) -> Result<BTreeMap<CapabilityId, CapabilitySignature>, VmError> {
        let mut host_signatures = BTreeMap::<CapabilityId, CapabilitySignature>::new();
        for function in self.functions.values() {
            for instruction in &function.instructions {
                let (capability, args, dst) = match instruction {
                    Instruction::CallHost {
                        capability,
                        args,
                        dst,
                    }
                    | Instruction::CallHostAsync {
                        capability,
                        args,
                        dst,
                        ..
                    } => (*capability, args, *dst),
                    _ => continue,
                };
                let descriptor = self
                    .capabilities
                    .get(&capability)
                    .ok_or(VmError::UnknownCapability(capability))?;
                let signature = match host_signatures.get(&capability) {
                    Some(signature) => signature,
                    None => {
                        let signature =
                            catch_unwind(AssertUnwindSafe(|| host.signature(descriptor)))
                                .map_err(|_| VmError::HostPanicked)?
                                .ok_or(VmError::UnsupportedCapability(capability))?;
                        if signature.abi_version != descriptor.abi_version {
                            return Err(VmError::UnsupportedCapability(capability));
                        }
                        host_signatures.insert(capability, signature);
                        host_signatures
                            .get(&capability)
                            .ok_or(VmError::UnsupportedCapability(capability))?
                    }
                };
                if args.len() != signature.arguments.len() {
                    return Err(VmError::UnsupportedCapability(capability));
                }
                for (argument, expected) in args.iter().zip(&signature.arguments) {
                    if function.registers.get(argument.0 as usize) != Some(expected) {
                        return Err(VmError::UnsupportedCapability(capability));
                    }
                }
                let result_type = if let Some(register) = dst {
                    Some(
                        function
                            .registers
                            .get(register.0 as usize)
                            .ok_or(VmError::UnsupportedCapability(capability))?
                            .clone(),
                    )
                } else {
                    None
                };
                if result_type != signature.result {
                    return Err(VmError::UnsupportedCapability(capability));
                }
            }
        }
        Ok(host_signatures)
    }

    /// Initialize declared state slots from their portable constants.
    pub fn initial_state(program: &PortableProgram) -> VmState {
        let mut state = VmState::new();
        for slot in &program.state_schema.slots {
            if let Some(index) = slot.initializer_constant
                && let Some(value) = program.types_and_constants.constants.get(index as usize)
            {
                state.set(
                    canonical_state_identity(&program.manifest.app_identity, slot),
                    Value::from_constant(value),
                );
            }
        }
        state
    }

    /// Returns the verified portable type of a state slot, if the program
    /// declares and references that slot.
    pub fn state_type(&self, id: StateId) -> Option<&RegisterType> {
        self.state_types.get(&id)
    }

    /// Canonical full identity for a declared state slot. Bytecode
    /// `LoadState`/`StoreState` resolve through this identity; other mounted
    /// instances or collection items of the same declaration are addressed
    /// by their own full identities in the store.
    pub fn state_identity(&self, id: StateId) -> Option<&StateIdentity> {
        self.state_identities.get(&id)
    }

    /// Declared portable type fingerprint for a state slot.
    pub fn state_fingerprint(&self, id: StateId) -> Option<TypeFingerprint> {
        self.state_fingerprints.get(&id).copied()
    }

    /// Declared canonical identities paired with their slot fingerprints.
    pub fn state_schema_identities(
        &self,
    ) -> impl Iterator<Item = (&StateIdentity, TypeFingerprint)> {
        self.state_identities
            .iter()
            .filter_map(|(id, identity)| self.state_fingerprint(*id).map(|fp| (identity, fp)))
    }

    /// Returns whether a verified function is a startable async entry.
    /// Unknown function IDs return `None`; a synchronous function returns
    /// `Some(false)` so hosts can select invocation without probing execution.
    pub fn async_entry_kind(&self, id: FunctionId) -> Option<bool> {
        self.functions
            .contains_key(&id)
            .then(|| self.async_entries.contains(&id))
    }

    /// Execute an entry function. State writes commit only if execution returns
    /// successfully. The complete bytecode and capability allowlist are checked
    /// before the first host call.
    pub fn execute(
        &self,
        entry: FunctionId,
        arguments: &[Value],
        state: &mut VmState,
        host: &mut impl CapabilityHost,
    ) -> Result<Option<Value>, VmError> {
        if self.async_entries.contains(&entry) {
            return Err(VmError::UnsupportedAsyncCall);
        }
        let function = self
            .functions
            .get(&entry)
            .ok_or(VmError::UnknownFunction(entry))?;
        let expected_arity = *self
            .function_arities
            .get(&entry)
            .ok_or(VmError::UnknownFunction(entry))?;
        if arguments.len() != expected_arity {
            return Err(VmError::EntryArgumentCount {
                expected: expected_arity,
                actual: arguments.len(),
            });
        }
        if arguments.len() > self.limits.max_arguments {
            return Err(VmError::ArgumentLimitExceeded);
        }
        for (index, (argument, expected)) in arguments.iter().zip(&function.registers).enumerate() {
            self.check_value(argument)?;
            if !argument.matches_register_type(expected) {
                return Err(VmError::EntryArgumentType { index });
            }
        }
        // Check every capability in every function before entering the VM. A
        // malformed or unsupported cold path cannot follow an earlier effect.
        let host_signatures = self.collect_capability_signatures(host)?;
        self.check_state(state)?;
        let mut working_state = state.clone();
        for (identity, value) in self.state_initializers.iter() {
            if working_state.get(identity).is_none() {
                working_state.set(identity.clone(), value.clone());
            }
        }
        for id in &self.required_state_ids {
            let present = self
                .state_identities
                .get(id)
                .is_some_and(|identity| working_state.get(identity).is_some());
            if !present {
                return Err(VmError::MissingState(*id));
            }
        }
        self.check_state(&working_state)?;
        let mut meter = Meter {
            steps: 0,
            limits: self.limits,
        };
        let mut frames = 0usize;
        let mut context = ExecutionContext {
            state: &mut working_state,
            state_identities: &self.state_identities,
            host,
            host_signatures: &host_signatures,
            capabilities: &self.capabilities,
            meter: &mut meter,
            frames: &mut frames,
            spawned: Vec::new(),
            cancelled: Vec::new(),
        };
        let value = self.run_function(entry, arguments, &mut context)?;
        let spawned = std::mem::take(&mut context.spawned);
        let cancelled = std::mem::take(&mut context.cancelled);
        drop(context);
        self.check_state(&working_state)?;
        self.commit_spawned(spawned, cancelled);
        *state = working_state;
        Ok(value)
    }

    /// Begin an async entry and run it until completion or its first host
    /// effect. State mutations are committed only at completion or when a
    /// typed effect and its continuation are both ready to return.
    pub fn start_async(
        &self,
        entry: FunctionId,
        arguments: &[Value],
        state: &mut VmState,
        host: &mut impl CapabilityHost,
    ) -> Result<AsyncOutcome, VmError> {
        if !self.async_entries.contains(&entry) {
            return Err(VmError::UnsupportedAsyncCall);
        }
        let function = self
            .functions
            .get(&entry)
            .ok_or(VmError::UnknownFunction(entry))?;
        // Startable entries must return Void (ABI 8): value-returning
        // async functions are awaited helpers, reachable only through a
        // caller frame, never started directly by a host.
        if function_result_type(function)?.is_some() {
            return Err(VmError::AsyncResultMustBeVoid(entry));
        }
        self.validate_entry_arguments(entry, arguments, function)?;
        let host_signatures = self.collect_capability_signatures(host)?;
        let mut working_state = self.begin_state_transaction(state)?;
        let registers = self.make_registers(entry, arguments, function)?;
        let mut meter = Meter {
            steps: 0,
            limits: self.limits,
        };
        let mut frames = 1;
        let mut context = ExecutionContext {
            state: &mut working_state,
            state_identities: &self.state_identities,
            host,
            host_signatures: &host_signatures,
            capabilities: &self.capabilities,
            meter: &mut meter,
            frames: &mut frames,
            spawned: Vec::new(),
            cancelled: Vec::new(),
        };
        let outcome = self.run_frame_from(entry, 0, registers, true, 1, &mut context)?;
        let spawned = std::mem::take(&mut context.spawned);
        let cancelled = std::mem::take(&mut context.cancelled);
        drop(context);
        let outcome = self.commit_async_outcome(entry, outcome, working_state, state)?;
        self.commit_spawned(spawned, cancelled);
        Ok(outcome)
    }

    /// Consume one pending continuation with a host completion and run the
    /// next transaction until it completes or yields another typed effect.
    /// A host failure terminates the task without committing resumed writes.
    pub fn resume_async(
        &self,
        task: AsyncTask,
        request_id: u64,
        result: Result<Option<Value>, String>,
        state: &mut VmState,
        host: &mut impl CapabilityHost,
    ) -> Result<AsyncOutcome, VmError> {
        if task.program_instance_id != self.instance_id {
            return Err(VmError::AsyncTaskProgramMismatch);
        }
        if request_id != task.request_id {
            return Err(VmError::AsyncRequestMismatch {
                expected: task.request_id,
                actual: request_id,
            });
        }
        let Some(function) = self.functions.get(&task.entry) else {
            return Err(VmError::UnknownFunction(task.entry));
        };
        if !self.async_entries.contains(&task.entry) {
            return Err(VmError::UnsupportedAsyncCall);
        }
        let host_signatures = self.collect_capability_signatures(host)?;
        let signature = host_signatures
            .get(&task.capability)
            .ok_or(VmError::UnsupportedCapability(task.capability))?;
        if signature.result != task.result_type {
            return Err(VmError::UnsupportedCapability(task.capability));
        }
        let result = result.map_err(VmError::HostFailure)?;
        if !option_matches_register_type(result.as_ref(), task.result_type.as_ref()) {
            return Err(VmError::UnsupportedCapability(task.capability));
        }
        if let Some(value) = &result {
            self.check_value(value)?;
        }

        let mut working_state = self.begin_state_transaction(state)?;
        let mut registers = task.registers;
        if let Some(dst) = task.result_dst {
            let value = result.ok_or(VmError::UnsupportedCapability(task.capability))?;
            self.write_register(task.entry, dst, value, function, &mut registers)?;
        } else if result.is_some() {
            return Err(VmError::UnsupportedCapability(task.capability));
        }
        let mut meter = Meter {
            steps: 0,
            limits: self.limits,
        };
        let mut frames = 1;
        let mut context = ExecutionContext {
            state: &mut working_state,
            state_identities: &self.state_identities,
            host,
            host_signatures: &host_signatures,
            capabilities: &self.capabilities,
            meter: &mut meter,
            frames: &mut frames,
            spawned: Vec::new(),
            cancelled: Vec::new(),
        };
        // ABI 8 call-stack resume: run the top frame; when it completes
        // and caller frames remain, deliver its return value into the
        // immediate caller's result register and continue there. A new
        // suspension re-attaches the remaining caller queue below the
        // suspending frame's own callers.
        let mut below: Vec<CallerFrame> = task.callers;
        let mut current_function = task.entry;
        let mut current_pc = task.resume_pc;
        let mut current_registers = registers;
        let outcome = loop {
            match self.run_frame_from(
                current_function,
                current_pc,
                current_registers,
                true,
                task.next_request_id,
                &mut context,
            )? {
                FrameOutcome::Pending(mut frame) => {
                    frame.callers.extend(below);
                    break FrameOutcome::Pending(frame);
                }
                FrameOutcome::Complete(value) => {
                    if below.is_empty() {
                        break FrameOutcome::Complete(value);
                    }
                    let caller = below.remove(0);
                    let caller_body = self
                        .functions
                        .get(&caller.function)
                        .ok_or(VmError::UnknownFunction(caller.function))?;
                    let mut caller_registers = caller.registers;
                    match (caller.result_dst, value) {
                        (Some(dst), Some(returned)) => {
                            self.write_register(
                                caller.function,
                                dst,
                                returned,
                                caller_body,
                                &mut caller_registers,
                            )?;
                        }
                        (None, None) => {}
                        _ => return Err(VmError::ReturnTypeMismatch(caller.function)),
                    }
                    current_function = caller.function;
                    current_pc = caller.resume_pc;
                    current_registers = caller_registers;
                }
            }
        };
        let spawned = std::mem::take(&mut context.spawned);
        let cancelled = std::mem::take(&mut context.cancelled);
        let entry = task.entry;
        drop(context);
        let outcome = self.commit_async_outcome(entry, outcome, working_state, state)?;
        self.commit_spawned(spawned, cancelled);
        Ok(outcome)
    }

    /// Convert a suspended frame into a resumable task plus its pending
    /// effect (shared by top-level entries and spawned children).
    fn frame_to_task(&self, frame: SuspendedFrame) -> Result<(AsyncTask, AsyncEffect), VmError> {
        let next_request_id = frame
            .request_id
            .checked_add(1)
            .ok_or(VmError::RequestIdExhausted)?;
        let effect = AsyncEffect {
            request_id: frame.request_id,
            capability: frame.capability,
            suspension_id: frame.suspension_id,
            arguments: frame.arguments,
        };
        let task = AsyncTask {
            program_instance_id: self.instance_id,
            entry: frame.function,
            resume_pc: frame.resume_pc,
            registers: frame.registers,
            result_dst: frame.result_dst,
            result_type: frame.result_type,
            capability: frame.capability,
            request_id: frame.request_id,
            next_request_id,
            callers: frame.callers,
        };
        Ok((task, effect))
    }

    /// Commit spawned children and cancellations produced by one
    /// execution whose state transaction succeeded.
    fn commit_spawned(&self, spawned: Vec<PendingSpawn>, cancelled: Vec<u64>) {
        let mut registry = self
            .spawn_registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for handle in &cancelled {
            registry.remove(handle);
        }
        for pending in spawned {
            if cancelled.contains(&pending.handle) {
                continue;
            }
            if let Ok((task, effect)) = self.frame_to_task(pending.frame) {
                registry.insert(pending.handle, StoredSpawn { task, effect });
            }
        }
    }

    fn allocate_spawn_handle(&self) -> u64 {
        loop {
            let handle = self.next_spawn_handle.fetch_add(1, Ordering::Relaxed);
            if handle != 0 && handle != u64::MAX {
                return handle;
            }
        }
    }

    /// Handle tokens with a live spawned continuation.
    pub fn spawned_handles(&self) -> Vec<u64> {
        let registry = self
            .spawn_registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.keys().copied().collect()
    }

    /// Take one live spawned continuation out of the registry. The
    /// caller must resume it with [`VerifiedProgram::resume_spawned`]
    /// (or drop it to abandon the task).
    pub fn take_spawned(&self, handle: u64) -> Option<SpawnedTask> {
        let mut registry = self
            .spawn_registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.remove(&handle).map(|stored| SpawnedTask {
            handle,
            effect: stored.effect,
            task: stored.task,
        })
    }

    /// Cancel one live spawned task; returns whether one was live.
    pub fn cancel_spawned(&self, handle: u64) -> bool {
        let mut registry = self
            .spawn_registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.remove(&handle).is_some()
    }

    /// Resume one spawned task with its pending effect's result. A task
    /// that suspends again is re-registered under the same handle.
    pub fn resume_spawned(
        &self,
        spawned: SpawnedTask,
        request_id: u64,
        result: Result<Option<Value>, String>,
        state: &mut VmState,
        host: &mut impl CapabilityHost,
    ) -> Result<SpawnedOutcome, VmError> {
        let SpawnedTask {
            handle,
            effect,
            task,
        } = spawned;
        if request_id != effect.request_id {
            return Err(VmError::AsyncRequestMismatch {
                expected: effect.request_id,
                actual: request_id,
            });
        }
        match self.resume_async(task, request_id, result, state, host)? {
            AsyncOutcome::Complete { value } => Ok(SpawnedOutcome::Complete { handle, value }),
            AsyncOutcome::Pending { task, effect } => {
                let mut registry = self
                    .spawn_registry
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                registry.insert(
                    handle,
                    StoredSpawn {
                        task,
                        effect: effect.clone(),
                    },
                );
                Ok(SpawnedOutcome::Pending { handle, effect })
            }
        }
    }

    fn commit_async_outcome(
        &self,
        entry: FunctionId,
        outcome: FrameOutcome,
        mut working_state: VmState,
        state: &mut VmState,
    ) -> Result<AsyncOutcome, VmError> {
        self.check_state(&working_state)?;
        match outcome {
            FrameOutcome::Complete(value) => {
                *state = working_state;
                Ok(AsyncOutcome::Complete { value })
            }
            FrameOutcome::Pending(frame) => {
                let function = self
                    .functions
                    .get(&frame.function)
                    .ok_or(VmError::UnknownFunction(frame.function))?;
                self.check_suspended_frame(function, &frame)?;
                let _ = entry;
                let (task, effect) = self.frame_to_task(frame)?;
                // The caller observes both together. The state commit occurs
                // only after every continuation/effect bound has been checked.
                *state = std::mem::take(&mut working_state);
                Ok(AsyncOutcome::Pending { task, effect })
            }
        }
    }

    fn validate_entry_arguments(
        &self,
        entry: FunctionId,
        arguments: &[Value],
        function: &FunctionBody,
    ) -> Result<(), VmError> {
        let expected_arity = *self
            .function_arities
            .get(&entry)
            .ok_or(VmError::UnknownFunction(entry))?;
        if arguments.len() != expected_arity {
            return Err(VmError::EntryArgumentCount {
                expected: expected_arity,
                actual: arguments.len(),
            });
        }
        if arguments.len() > self.limits.max_arguments {
            return Err(VmError::ArgumentLimitExceeded);
        }
        for (index, (argument, expected)) in arguments.iter().zip(&function.registers).enumerate() {
            self.check_value(argument)?;
            if !argument.matches_register_type(expected) {
                return Err(VmError::EntryArgumentType { index });
            }
        }
        Ok(())
    }

    fn make_registers(
        &self,
        entry: FunctionId,
        arguments: &[Value],
        function: &FunctionBody,
    ) -> Result<Vec<Option<Value>>, VmError> {
        let mut registers = vec![None; function.registers.len()];
        for (index, value) in arguments.iter().enumerate() {
            let expected = function
                .registers
                .get(index)
                .ok_or(VmError::EntryArgumentCount {
                    expected: function.registers.len(),
                    actual: arguments.len(),
                })?;
            if !value.matches_register_type(expected) {
                return Err(VmError::EntryArgumentType { index });
            }
            *registers
                .get_mut(index)
                .ok_or(VmError::EntryArgumentCount {
                    expected: function.registers.len(),
                    actual: arguments.len(),
                })? = Some(value.clone());
        }
        if registers.len() > self.limits.max_registers_per_function {
            return Err(VmError::RegisterLimitExceeded(entry));
        }
        Ok(registers)
    }

    fn begin_state_transaction(&self, state: &VmState) -> Result<VmState, VmError> {
        self.check_state(state)?;
        let mut working_state = state.clone();
        for (identity, value) in self.state_initializers.iter() {
            if working_state.get(identity).is_none() {
                working_state.set(identity.clone(), value.clone());
            }
        }
        for id in &self.required_state_ids {
            let present = self
                .state_identities
                .get(id)
                .is_some_and(|identity| working_state.get(identity).is_some());
            if !present {
                return Err(VmError::MissingState(*id));
            }
        }
        self.check_state(&working_state)?;
        Ok(working_state)
    }

    fn check_suspended_frame(
        &self,
        function: &FunctionBody,
        frame: &SuspendedFrame,
    ) -> Result<(), VmError> {
        if frame.registers.len() != function.registers.len() {
            return Err(VmError::ContinuationLimitExceeded);
        }
        let mut frame_bytes = frame
            .registers
            .len()
            .checked_mul(std::mem::size_of::<Option<Value>>())
            .ok_or(VmError::ContinuationLimitExceeded)?;
        let mut total_value_bytes = 0usize;
        for (index, value) in frame.registers.iter().enumerate() {
            if let Some(value) = value {
                let expected = function
                    .registers
                    .get(index)
                    .ok_or(VmError::ContinuationLimitExceeded)?;
                if !value.matches_register_type(expected) {
                    return Err(VmError::RegisterTypeMismatch {
                        function: function.id,
                        register: Register(index as u16),
                    });
                }
                self.check_value(value)?;
                frame_bytes = frame_bytes
                    .checked_add(value.byte_len())
                    .ok_or(VmError::ContinuationLimitExceeded)?;
                total_value_bytes = total_value_bytes
                    .checked_add(value.byte_len())
                    .ok_or(VmError::TotalValueLimitExceeded)?;
            }
        }
        if let (Some(dst), Some(result_type)) = (frame.result_dst, &frame.result_type) {
            if function.registers.get(dst.0 as usize) != Some(result_type) {
                return Err(VmError::RegisterTypeMismatch {
                    function: function.id,
                    register: dst,
                });
            }
        } else if frame.result_dst.is_some() != frame.result_type.is_some() {
            return Err(VmError::UnsupportedCapability(frame.capability));
        }
        if frame.arguments.len() > self.limits.max_arguments {
            return Err(VmError::ArgumentLimitExceeded);
        }
        for value in &frame.arguments {
            self.check_value(value)?;
            total_value_bytes = total_value_bytes
                .checked_add(value.byte_len())
                .ok_or(VmError::TotalValueLimitExceeded)?;
        }
        // Suspended caller frames (ABI 8): bound the whole stack by the
        // same continuation/value limits as the top frame.
        if frame.callers.len() > self.limits.max_call_depth {
            return Err(VmError::ContinuationLimitExceeded);
        }
        for caller in &frame.callers {
            let caller_body = self
                .functions
                .get(&caller.function)
                .ok_or(VmError::UnknownFunction(caller.function))?;
            if caller.registers.len() != caller_body.registers.len()
                || caller.resume_pc >= caller_body.instructions.len()
            {
                return Err(VmError::ContinuationLimitExceeded);
            }
            frame_bytes = frame_bytes
                .checked_add(
                    caller
                        .registers
                        .len()
                        .checked_mul(std::mem::size_of::<Option<Value>>())
                        .ok_or(VmError::ContinuationLimitExceeded)?,
                )
                .ok_or(VmError::ContinuationLimitExceeded)?;
            for (index, value) in caller.registers.iter().enumerate() {
                if let Some(value) = value {
                    let expected = &caller_body.registers[index];
                    if !value.matches_register_type(expected) {
                        return Err(VmError::RegisterTypeMismatch {
                            function: caller.function,
                            register: Register(index as u16),
                        });
                    }
                    self.check_value(value)?;
                    frame_bytes = frame_bytes
                        .checked_add(value.byte_len())
                        .ok_or(VmError::ContinuationLimitExceeded)?;
                    total_value_bytes = total_value_bytes
                        .checked_add(value.byte_len())
                        .ok_or(VmError::TotalValueLimitExceeded)?;
                }
            }
            match (caller.result_dst, &caller.result_type) {
                (Some(dst), Some(result_type)) => {
                    if caller_body.registers.get(dst.0 as usize) != Some(result_type) {
                        return Err(VmError::RegisterTypeMismatch {
                            function: caller.function,
                            register: dst,
                        });
                    }
                }
                (None, None) => {}
                _ => return Err(VmError::ReturnTypeMismatch(caller.function)),
            }
        }
        if total_value_bytes > self.limits.max_total_value_bytes {
            return Err(VmError::TotalValueLimitExceeded);
        }
        if frame_bytes > self.limits.max_continuation_bytes {
            return Err(VmError::ContinuationLimitExceeded);
        }
        Ok(())
    }

    fn run_function(
        &self,
        id: FunctionId,
        arguments: &[Value],
        context: &mut ExecutionContext<'_, impl CapabilityHost>,
    ) -> Result<Option<Value>, VmError> {
        match self.run_function_outcome(id, arguments, context, false)? {
            FrameOutcome::Complete(value) => Ok(value),
            FrameOutcome::Pending(_) => Err(VmError::UnsupportedAsyncCall),
        }
    }

    /// Run a callee and surface a suspension instead of discarding it
    /// (ABI 8): the caller frame is appended by the `Call` site.
    fn run_function_outcome(
        &self,
        id: FunctionId,
        arguments: &[Value],
        context: &mut ExecutionContext<'_, impl CapabilityHost>,
        allow_suspension: bool,
    ) -> Result<FrameOutcome, VmError> {
        *context.frames = context
            .frames
            .checked_add(1)
            .ok_or(VmError::CallDepthExceeded)?;
        if *context.frames > self.limits.max_call_depth {
            *context.frames -= 1;
            return Err(VmError::CallDepthExceeded);
        }
        let result = self.run_frame_outcome(id, arguments, context, allow_suspension);
        *context.frames -= 1;
        result
    }

    fn run_frame_outcome(
        &self,
        id: FunctionId,
        arguments: &[Value],
        context: &mut ExecutionContext<'_, impl CapabilityHost>,
        allow_suspension: bool,
    ) -> Result<FrameOutcome, VmError> {
        let function = self
            .functions
            .get(&id)
            .ok_or(VmError::UnknownFunction(id))?;
        let registers = self.make_registers(id, arguments, function)?;
        let request_id = if allow_suspension {
            self.next_spawn_request_id.fetch_add(1, Ordering::Relaxed)
        } else {
            0
        };
        self.run_frame_from(id, 0, registers, allow_suspension, request_id, context)
    }

    fn run_frame_from(
        &self,
        id: FunctionId,
        start_pc: usize,
        mut registers: Vec<Option<Value>>,
        allow_suspension: bool,
        request_id: u64,
        context: &mut ExecutionContext<'_, impl CapabilityHost>,
    ) -> Result<FrameOutcome, VmError> {
        let function = self
            .functions
            .get(&id)
            .ok_or(VmError::UnknownFunction(id))?;
        if registers.len() != function.registers.len() {
            return Err(VmError::InvalidProgramCounter {
                function: id,
                pc: start_pc,
            });
        }
        let mut pc = start_pc;
        // ABI 9 catch-handler stack for this frame (innermost last).
        // Handlers are frame-local: the compiler only emits them in
        // synchronous bodies that cannot suspend, so no handler is
        // ever live at a `CallHostAsync`/`Call`-pending suspension.
        let mut handlers: Vec<(usize, Register)> = Vec::new();
        while let Some(instruction) = function.instructions.get(pc) {
            context.meter.tick()?;
            match instruction {
                Instruction::Const { dst, value } => {
                    let constant = self
                        .constants
                        .get(*value as usize)
                        .ok_or(VmError::InvalidConstant(*value))?;
                    self.write_register(
                        id,
                        *dst,
                        Value::from_constant(constant),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::Move { dst, src } => {
                    let value = self.read_register(id, *src, function, &registers)?.clone();
                    self.write_register(id, *dst, value, function, &mut registers)?;
                }
                Instruction::LoadState {
                    dst,
                    state: state_id,
                } => {
                    let identity = context
                        .state_identities
                        .get(state_id)
                        .ok_or(VmError::MissingState(*state_id))?;
                    let value = context
                        .state
                        .get(identity)
                        .ok_or(VmError::MissingState(*state_id))?
                        .clone();
                    self.write_register(id, *dst, value, function, &mut registers)?;
                }
                Instruction::StoreState {
                    state: state_id,
                    src,
                } => {
                    let value = self.read_register(id, *src, function, &registers)?.clone();
                    let identity =
                        context
                            .state_identities
                            .get(state_id)
                            .cloned()
                            .ok_or_else(|| {
                                VmError::InvalidProgram("state store outside schema".into())
                            })?;
                    context.state.set(identity, value);
                }
                Instruction::AddI32 { dst, lhs, rhs } => {
                    let a = as_i32(self.read_register(id, *lhs, function, &registers)?)?;
                    let b = as_i32(self.read_register(id, *rhs, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::I32(a.checked_add(b).ok_or(VmError::IntegerOverflow)?),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::AddI64 { dst, lhs, rhs } => {
                    let a = as_i64(self.read_register(id, *lhs, function, &registers)?)?;
                    let b = as_i64(self.read_register(id, *rhs, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::I64(a.checked_add(b).ok_or(VmError::IntegerOverflow)?),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::AddF64 { dst, lhs, rhs } => {
                    let a = as_f64(self.read_register(id, *lhs, function, &registers)?)?;
                    let b = as_f64(self.read_register(id, *rhs, function, &registers)?)?;
                    self.write_register(id, *dst, Value::F64(a + b), function, &mut registers)?;
                }
                Instruction::Equal { dst, lhs, rhs } => {
                    let a = self.read_register(id, *lhs, function, &registers)?;
                    let b = self.read_register(id, *rhs, function, &registers)?;
                    self.write_register(id, *dst, Value::Bool(a == b), function, &mut registers)?;
                }
                Instruction::ConcatString { dst, lhs, rhs } => {
                    let Value::String(a) = self.read_register(id, *lhs, function, &registers)?
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *lhs,
                        });
                    };
                    let Value::String(b) = self.read_register(id, *rhs, function, &registers)?
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *rhs,
                        });
                    };
                    if a.len()
                        .checked_add(b.len())
                        .is_none_or(|total| total > self.limits.max_value_bytes)
                    {
                        return Err(VmError::ValueLimitExceeded);
                    }
                    let mut joined = String::with_capacity(a.len() + b.len());
                    joined.push_str(a);
                    joined.push_str(b);
                    self.write_register(id, *dst, Value::String(joined), function, &mut registers)?;
                }
                Instruction::Less { dst, lhs, rhs }
                | Instruction::LessEqual { dst, lhs, rhs }
                | Instruction::Greater { dst, lhs, rhs }
                | Instruction::GreaterEqual { dst, lhs, rhs } => {
                    let op = match instruction {
                        Instruction::Less { .. } => 0,
                        Instruction::LessEqual { .. } => 1,
                        Instruction::Greater { .. } => 2,
                        _ => 3,
                    };
                    let a = self.read_register(id, *lhs, function, &registers)?.clone();
                    let b = self.read_register(id, *rhs, function, &registers)?.clone();
                    let ordering = match (&a, &b) {
                        (Value::I32(x), Value::I32(y)) => Some(x.cmp(y)),
                        (Value::I64(x), Value::I64(y)) => Some(x.cmp(y)),
                        (Value::F64(x), Value::F64(y)) => x.partial_cmp(y),
                        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
                        _ => None,
                    }
                    .ok_or(VmError::ComparisonUndefined)?;
                    let result = match op {
                        0 => ordering.is_lt(),
                        1 => !ordering.is_gt(),
                        2 => ordering.is_gt(),
                        _ => !ordering.is_lt(),
                    };
                    self.write_register(id, *dst, Value::Bool(result), function, &mut registers)?;
                }
                Instruction::SubI32 { dst, lhs, rhs }
                | Instruction::SubI64 { dst, lhs, rhs }
                | Instruction::SubF64 { dst, lhs, rhs }
                | Instruction::MulI32 { dst, lhs, rhs }
                | Instruction::MulI64 { dst, lhs, rhs }
                | Instruction::MulF64 { dst, lhs, rhs }
                | Instruction::DivI32 { dst, lhs, rhs }
                | Instruction::DivI64 { dst, lhs, rhs }
                | Instruction::DivF64 { dst, lhs, rhs }
                | Instruction::RemI32 { dst, lhs, rhs }
                | Instruction::RemI64 { dst, lhs, rhs }
                | Instruction::RemF64 { dst, lhs, rhs } => {
                    let (kind, dst, lhs, rhs) = match instruction {
                        Instruction::SubI32 { dst, lhs, rhs } => (0, *dst, *lhs, *rhs),
                        Instruction::SubI64 { dst, lhs, rhs } => (1, *dst, *lhs, *rhs),
                        Instruction::SubF64 { dst, lhs, rhs } => (2, *dst, *lhs, *rhs),
                        Instruction::MulI32 { dst, lhs, rhs } => (3, *dst, *lhs, *rhs),
                        Instruction::MulI64 { dst, lhs, rhs } => (4, *dst, *lhs, *rhs),
                        Instruction::MulF64 { dst, lhs, rhs } => (5, *dst, *lhs, *rhs),
                        Instruction::DivI32 { dst, lhs, rhs } => (6, *dst, *lhs, *rhs),
                        Instruction::DivI64 { dst, lhs, rhs } => (7, *dst, *lhs, *rhs),
                        Instruction::DivF64 { dst, lhs, rhs } => (8, *dst, *lhs, *rhs),
                        Instruction::RemI32 { dst, lhs, rhs } => (9, *dst, *lhs, *rhs),
                        Instruction::RemI64 { dst, lhs, rhs } => (10, *dst, *lhs, *rhs),
                        _ => (11, *dst, *lhs, *rhs),
                    };
                    let _ = (dst, lhs, rhs);
                    let value = match kind {
                        0 | 3 | 6 | 9 => {
                            let a = as_i32(self.read_register(id, lhs, function, &registers)?)?;
                            let b = as_i32(self.read_register(id, rhs, function, &registers)?)?;
                            let r = match kind {
                                0 => a.checked_sub(b),
                                3 => a.checked_mul(b),
                                6 => {
                                    if b == 0 {
                                        return Err(VmError::DivisionByZero);
                                    }
                                    a.checked_div(b)
                                }
                                _ => {
                                    if b == 0 {
                                        return Err(VmError::DivisionByZero);
                                    }
                                    a.checked_rem(b)
                                }
                            }
                            .ok_or(VmError::IntegerOverflow)?;
                            Value::I32(r)
                        }
                        2 | 5 | 8 | 11 => {
                            let a = as_f64(self.read_register(id, lhs, function, &registers)?)?;
                            let b = as_f64(self.read_register(id, rhs, function, &registers)?)?;
                            Value::F64(match kind {
                                2 => a - b,
                                5 => a * b,
                                8 => a / b,
                                _ => a % b,
                            })
                        }
                        _ => {
                            let a = as_i64(self.read_register(id, lhs, function, &registers)?)?;
                            let b = as_i64(self.read_register(id, rhs, function, &registers)?)?;
                            let r = match kind {
                                1 => a.checked_sub(b),
                                4 => a.checked_mul(b),
                                7 => {
                                    if b == 0 {
                                        return Err(VmError::DivisionByZero);
                                    }
                                    a.checked_div(b)
                                }
                                _ => {
                                    if b == 0 {
                                        return Err(VmError::DivisionByZero);
                                    }
                                    a.checked_rem(b)
                                }
                            }
                            .ok_or(VmError::IntegerOverflow)?;
                            Value::I64(r)
                        }
                    };
                    self.write_register(id, dst, value, function, &mut registers)?;
                }
                Instruction::Jump { target } => {
                    pc = *target as usize;
                    continue;
                }
                Instruction::JumpIf { condition, target } => {
                    let condition =
                        as_bool(self.read_register(id, *condition, function, &registers)?)?;
                    if condition {
                        pc = *target as usize;
                        continue;
                    }
                }
                Instruction::Call {
                    dst,
                    function: callee,
                    args,
                } => {
                    let values = self.read_arguments(id, args, function, &registers)?;
                    // ABI 9: a thrown payload from the callee unwinds
                    // to this frame's innermost handler when one is
                    // active; otherwise it keeps propagating.
                    let call_outcome =
                        self.run_function_outcome(*callee, &values, context, allow_suspension);
                    match call_outcome {
                        Err(VmError::Thrown(payload)) => match handlers.pop() {
                            Some((catch_target, error_dst)) => {
                                self.write_register(
                                    id,
                                    error_dst,
                                    payload,
                                    function,
                                    &mut registers,
                                )?;
                                pc = catch_target;
                                continue;
                            }
                            None => return Err(VmError::Thrown(payload)),
                        },
                        Err(error) => return Err(error),
                        Ok(FrameOutcome::Complete(returned)) => {
                            if let (Some(dst), Some(value)) = (dst, returned) {
                                self.write_register(id, *dst, value, function, &mut registers)?;
                            } else if dst.is_some() {
                                return Err(VmError::ReturnTypeMismatch(*callee));
                            }
                        }
                        Ok(FrameOutcome::Pending(mut frame)) => {
                            // ABI 8: suspend the caller below the callee
                            // frame; resume delivers the callee's return
                            // value into `dst` (see `resume_async`).
                            let resume_pc = pc
                                .checked_add(1)
                                .ok_or(VmError::InvalidProgramCounter { function: id, pc })?;
                            let result_type = match dst {
                                Some(register) => Some(
                                    function
                                        .registers
                                        .get(register.0 as usize)
                                        .ok_or(VmError::RegisterTypeMismatch {
                                            function: id,
                                            register: *register,
                                        })?
                                        .clone(),
                                ),
                                None => None,
                            };
                            frame.callers.push(CallerFrame {
                                function: id,
                                registers,
                                resume_pc,
                                result_dst: *dst,
                                result_type,
                            });
                            return Ok(FrameOutcome::Pending(frame));
                        }
                    }
                }
                Instruction::CallHost {
                    dst,
                    capability,
                    args,
                } => {
                    let values = self.read_arguments(id, args, function, &registers)?;
                    let signature = context
                        .host_signatures
                        .get(capability)
                        .ok_or(VmError::UnsupportedCapability(*capability))?;
                    let descriptor = context
                        .capabilities
                        .get(capability)
                        .ok_or(VmError::UnknownCapability(*capability))?;
                    let response = catch_unwind(AssertUnwindSafe(|| {
                        context.host.invoke(descriptor, &values)
                    }))
                    .map_err(|_| VmError::HostPanicked)?
                    .map_err(VmError::HostFailure)?;
                    if !option_matches_register_type(response.as_ref(), signature.result.as_ref()) {
                        return Err(VmError::UnsupportedCapability(*capability));
                    }
                    if let (Some(dst), Some(value)) = (dst, response) {
                        self.write_register(id, *dst, value, function, &mut registers)?;
                    } else if let Some(dst) = dst {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *dst,
                        });
                    }
                }
                Instruction::CallHostAsync {
                    dst,
                    capability,
                    suspension_id,
                    args,
                } => {
                    if !allow_suspension {
                        return Err(VmError::UnsupportedAsyncCall);
                    }
                    let values = self.read_arguments(id, args, function, &registers)?;
                    let signature = context
                        .host_signatures
                        .get(capability)
                        .ok_or(VmError::UnsupportedCapability(*capability))?;
                    if values.len() != signature.arguments.len()
                        || values
                            .iter()
                            .zip(&signature.arguments)
                            .any(|(value, expected)| !value.matches_register_type(expected))
                    {
                        return Err(VmError::UnsupportedCapability(*capability));
                    }
                    let result_type = if let Some(dst) = dst {
                        Some(
                            function
                                .registers
                                .get(dst.0 as usize)
                                .ok_or(VmError::RegisterTypeMismatch {
                                    function: id,
                                    register: *dst,
                                })?
                                .clone(),
                        )
                    } else {
                        None
                    };
                    if result_type != signature.result {
                        return Err(VmError::UnsupportedCapability(*capability));
                    }
                    let resume_pc = pc
                        .checked_add(1)
                        .ok_or(VmError::InvalidProgramCounter { function: id, pc })?;
                    let frame = SuspendedFrame {
                        function: id,
                        resume_pc,
                        registers,
                        result_dst: *dst,
                        result_type,
                        capability: *capability,
                        suspension_id: *suspension_id,
                        request_id,
                        arguments: values,
                        callers: Vec::new(),
                    };
                    self.check_suspended_frame(function, &frame)?;
                    return Ok(FrameOutcome::Pending(frame));
                }
                Instruction::Return { value } => {
                    let returned = value
                        .map(|register| {
                            self.read_register(id, register, function, &registers)
                                .cloned()
                        })
                        .transpose()?;
                    return Ok(FrameOutcome::Complete(returned));
                }
                Instruction::MakeRecord { dst, fields } => {
                    let type_id =
                        value_type_id(function, *dst).ok_or(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *dst,
                        })?;
                    let mut values = Vec::with_capacity(fields.len());
                    for field in fields {
                        values.push(
                            self.read_register(id, *field, function, &registers)?
                                .clone(),
                        );
                    }
                    self.write_register(
                        id,
                        *dst,
                        Value::Record {
                            type_id,
                            fields: values,
                        },
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::GetField { dst, record, field } => {
                    let value = match self.read_register(id, *record, function, &registers)? {
                        Value::Record { fields, .. } => fields
                            .get(usize::from(*field))
                            .cloned()
                            .ok_or(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *record,
                            })?,
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *record,
                            });
                        }
                    };
                    self.write_register(id, *dst, value, function, &mut registers)?;
                }
                Instruction::MakeEnum {
                    dst,
                    variant,
                    payload,
                } => {
                    let type_id =
                        value_type_id(function, *dst).ok_or(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *dst,
                        })?;
                    let payload = payload
                        .map(|register| {
                            self.read_register(id, register, function, &registers)
                                .cloned()
                        })
                        .transpose()?;
                    self.write_register(
                        id,
                        *dst,
                        Value::Enum {
                            type_id,
                            variant: *variant,
                            payload: payload.map(Box::new),
                        },
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::MakeList { dst, items } => {
                    let mut values = Vec::with_capacity(items.len());
                    for item in items {
                        values.push(self.read_register(id, *item, function, &registers)?.clone());
                    }
                    self.write_register(id, *dst, Value::List(values), function, &mut registers)?;
                }
                Instruction::ListLen { dst, list } => {
                    let len = match self.read_register(id, *list, function, &registers)? {
                        Value::List(items) => items.len(),
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *list,
                            });
                        }
                    };
                    let len = i32::try_from(len).map_err(|_| VmError::ValueLimitExceeded)?;
                    self.write_register(id, *dst, Value::I32(len), function, &mut registers)?;
                }
                Instruction::ListGet { dst, list, index } => {
                    let index_value =
                        as_i32(self.read_register(id, *index, function, &registers)?)?;
                    let value = match self.read_register(id, *list, function, &registers)? {
                        Value::List(items) => usize::try_from(index_value)
                            .ok()
                            .and_then(|position| items.get(position))
                            .cloned()
                            .ok_or(VmError::IndexOutOfBounds)?,
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *list,
                            });
                        }
                    };
                    self.write_register(id, *dst, value, function, &mut registers)?;
                }
                Instruction::GetEnumVariant { dst, source } => {
                    let variant = match self.read_register(id, *source, function, &registers)? {
                        Value::Enum { variant, .. } => *variant,
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *source,
                            });
                        }
                    };
                    let variant =
                        i32::try_from(variant).map_err(|_| VmError::ValueLimitExceeded)?;
                    self.write_register(id, *dst, Value::I32(variant), function, &mut registers)?;
                }
                Instruction::GetEnumPayload {
                    dst,
                    source,
                    variant,
                } => {
                    let payload = match self.read_register(id, *source, function, &registers)? {
                        Value::Enum {
                            variant: actual,
                            payload,
                            ..
                        } if actual == variant => payload
                            .as_ref()
                            .map(|payload| (**payload).clone())
                            .ok_or(VmError::EnumVariantMismatch)?,
                        Value::Enum { .. } => return Err(VmError::EnumVariantMismatch),
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *source,
                            });
                        }
                    };
                    self.write_register(id, *dst, payload, function, &mut registers)?;
                }
                Instruction::MakeRange {
                    dst,
                    start,
                    end,
                    step,
                    inclusive,
                } => {
                    let start_value = self
                        .read_register(id, *start, function, &registers)?
                        .clone();
                    let end_value = self.read_register(id, *end, function, &registers)?.clone();
                    let step_value = match step {
                        Some(step) => {
                            Some(self.read_register(id, *step, function, &registers)?.clone())
                        }
                        None => None,
                    };
                    let items = make_range_values(start_value, end_value, step_value, *inclusive)?;
                    self.write_register(id, *dst, Value::List(items), function, &mut registers)?;
                }
                Instruction::MakeSet { dst, items } => {
                    let mut values: Vec<Value> = Vec::with_capacity(items.len());
                    for item in items {
                        let value = self.read_register(id, *item, function, &registers)?.clone();
                        if !values.contains(&value) {
                            values.push(value);
                        }
                    }
                    self.write_register(id, *dst, Value::List(values), function, &mut registers)?;
                }
                Instruction::MakeMap { dst, pairs } => {
                    let mut entries: Vec<Value> = Vec::with_capacity(pairs.len());
                    for pair in pairs {
                        let value = self.read_register(id, *pair, function, &registers)?.clone();
                        let Value::Record { fields, .. } = &value else {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *pair,
                            });
                        };
                        if fields.len() != 2 {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *pair,
                            });
                        }
                        if let Some(existing) = entries.iter_mut().find(|existing| {
                            matches!(existing, Value::Record{fields: f, ..} if f[0] == fields[0])
                        }) {
                            *existing = value;
                        } else {
                            entries.push(value);
                        }
                    }
                    self.write_register(id, *dst, Value::List(entries), function, &mut registers)?;
                }
                Instruction::MapGet { dst, map, key } => {
                    let key_value = self.read_register(id, *key, function, &registers)?.clone();
                    let found = match self.read_register(id, *map, function, &registers)? {
                        Value::List(pairs) => pairs.iter().find_map(|pair| match pair {
                            Value::Record { fields, .. }
                                if fields.len() == 2 && fields[0] == key_value =>
                            {
                                Some(fields[1].clone())
                            }
                            _ => None,
                        }),
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *map,
                            });
                        }
                    };
                    let value = found.ok_or(VmError::IndexOutOfBounds)?;
                    self.write_register(id, *dst, value, function, &mut registers)?;
                }
                Instruction::ListAppend { dst, list, item } => {
                    let item_value = self.read_register(id, *item, function, &registers)?.clone();
                    let mut items = match self.read_register(id, *list, function, &registers)? {
                        Value::List(items) => items.clone(),
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *list,
                            });
                        }
                    };
                    if items.len() >= 100_000 {
                        return Err(VmError::ValueLimitExceeded);
                    }
                    items.push(item_value);
                    self.write_register(id, *dst, Value::List(items), function, &mut registers)?;
                }
                Instruction::Throw { src } => {
                    let payload = self.read_register(id, *src, function, &registers)?.clone();
                    return Err(VmError::Thrown(payload));
                }
                Instruction::EnterTry {
                    catch_target,
                    error_dst,
                } => {
                    let target = *catch_target as usize;
                    if target >= function.instructions.len() {
                        return Err(VmError::InvalidProgramCounter {
                            function: id,
                            pc: target,
                        });
                    }
                    if handlers.len() >= 64 {
                        return Err(VmError::InvalidProgram(
                            "try handler nesting limit exceeded".to_owned(),
                        ));
                    }
                    handlers.push((target, *error_dst));
                }
                Instruction::ExitTry => {
                    if handlers.pop().is_none() {
                        return Err(VmError::InvalidProgram(
                            "ExitTry without a matching EnterTry".to_owned(),
                        ));
                    }
                }
                Instruction::SpawnTask {
                    dst,
                    function: callee,
                    args,
                } => {
                    let values = self.read_arguments(id, args, function, &registers)?;
                    let handle = self.allocate_spawn_handle();
                    match self.run_function_outcome(*callee, &values, context, true)? {
                        FrameOutcome::Complete(_) => {}
                        FrameOutcome::Pending(frame) => {
                            let frame_function = self
                                .functions
                                .get(&frame.function)
                                .ok_or(VmError::UnknownFunction(frame.function))?;
                            self.check_suspended_frame(frame_function, &frame)?;
                            if frame.request_id.checked_add(1).is_none() {
                                return Err(VmError::RequestIdExhausted);
                            }
                            context.spawned.push(PendingSpawn { handle, frame });
                        }
                    }
                    if let Some(dst) = dst {
                        self.write_register(
                            id,
                            *dst,
                            Value::I64(i64::try_from(handle).unwrap_or(i64::MAX)),
                            function,
                            &mut registers,
                        )?;
                    }
                }
                Instruction::CancelTask { src } => {
                    let token = match self.read_register(id, *src, function, &registers)? {
                        Value::I64(value) => *value,
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *src,
                            });
                        }
                    };
                    if token > 0 {
                        context.cancelled.push(token as u64);
                    }
                }
            }
            pc = pc
                .checked_add(1)
                .ok_or(VmError::InvalidProgramCounter { function: id, pc })?;
        }
        Err(VmError::MissingReturn(id))
    }

    fn read_arguments(
        &self,
        id: FunctionId,
        args: &[Register],
        function: &FunctionBody,
        registers: &[Option<Value>],
    ) -> Result<Vec<Value>, VmError> {
        let mut values = Vec::with_capacity(args.len());
        for reg in args {
            values.push(self.read_register(id, *reg, function, registers)?.clone());
        }
        Ok(values)
    }
    fn read_register<'a>(
        &self,
        id: FunctionId,
        register: Register,
        function: &FunctionBody,
        registers: &'a [Option<Value>],
    ) -> Result<&'a Value, VmError> {
        let expected =
            function
                .registers
                .get(register.0 as usize)
                .ok_or(VmError::RegisterTypeMismatch {
                    function: id,
                    register,
                })?;
        let value = registers
            .get(register.0 as usize)
            .and_then(Option::as_ref)
            .ok_or(VmError::RegisterUninitialized {
                function: id,
                register,
            })?;
        if !value.matches_register_type(expected) {
            return Err(VmError::RegisterTypeMismatch {
                function: id,
                register,
            });
        }
        Ok(value)
    }
    fn write_register(
        &self,
        id: FunctionId,
        register: Register,
        value: Value,
        function: &FunctionBody,
        registers: &mut [Option<Value>],
    ) -> Result<(), VmError> {
        let expected =
            function
                .registers
                .get(register.0 as usize)
                .ok_or(VmError::RegisterTypeMismatch {
                    function: id,
                    register,
                })?;
        if !value.matches_register_type(expected) {
            return Err(VmError::RegisterTypeMismatch {
                function: id,
                register,
            });
        }
        self.check_value(&value)?;
        *registers
            .get_mut(register.0 as usize)
            .ok_or(VmError::RegisterTypeMismatch {
                function: id,
                register,
            })? = Some(value);
        Ok(())
    }
    fn check_value(&self, value: &Value) -> Result<(), VmError> {
        if value.byte_len() > self.limits.max_value_bytes {
            return Err(VmError::ValueLimitExceeded);
        }
        Ok(())
    }
    fn check_state(&self, state: &VmState) -> Result<(), VmError> {
        let mut total = 0usize;
        for (identity, value) in state.iter() {
            self.check_value(value)?;
            total = total
                .checked_add(value.byte_len())
                .ok_or(VmError::TotalValueLimitExceeded)?;
            if total > self.limits.max_total_value_bytes {
                return Err(VmError::TotalValueLimitExceeded);
            }
            let id = identity.state_declaration;
            if let Some(expected) = self.state_types.get(&id)
                && !value.matches_register_type(expected)
            {
                return Err(VmError::StateTypeMismatch(id));
            }
        }
        Ok(())
    }
}

struct Meter {
    steps: u64,
    limits: VmLimits,
}
impl Meter {
    fn tick(&mut self) -> Result<(), VmError> {
        self.steps = self
            .steps
            .checked_add(1)
            .ok_or(VmError::StepLimitExceeded)?;
        if self.steps > self.limits.max_steps {
            return Err(VmError::StepLimitExceeded);
        }
        Ok(())
    }
}

fn is_supported_type(ty: &RegisterType, types: &BTreeMap<u32, TypeKind>) -> bool {
    match ty {
        RegisterType::Bool
        | RegisterType::I32
        | RegisterType::I64
        | RegisterType::F64
        | RegisterType::String
        | RegisterType::Bytes => true,
        RegisterType::ValueType(id) => {
            matches!(types.get(id), Some(TypeKind::Record(_) | TypeKind::Enum(_)))
        }
        RegisterType::List(element) => is_supported_type(element, types),
        RegisterType::Optional(_) => false,
    }
}

/// Convert a section-2 descriptor ID to its register type for aggregate
/// verification. Mirrors the program validator: records/enums are nominal,
/// lists recurse, optionals stay optional (and are rejected elsewhere).
fn descriptor_register_type(
    type_id: u32,
    types: &BTreeMap<u32, TypeKind>,
    depth: u8,
) -> Option<RegisterType> {
    if depth > 16 {
        return None;
    }
    match types.get(&type_id)? {
        TypeKind::Bool => Some(RegisterType::Bool),
        TypeKind::I32 => Some(RegisterType::I32),
        TypeKind::I64 => Some(RegisterType::I64),
        TypeKind::F64 => Some(RegisterType::F64),
        TypeKind::String => Some(RegisterType::String),
        TypeKind::Bytes => Some(RegisterType::Bytes),
        TypeKind::Record(_) | TypeKind::Enum(_) => Some(RegisterType::ValueType(type_id)),
        TypeKind::List(element) => Some(RegisterType::List(Box::new(descriptor_register_type(
            *element,
            types,
            depth + 1,
        )?))),
        TypeKind::Optional(inner) => Some(RegisterType::Optional(Box::new(
            descriptor_register_type(*inner, types, depth + 1)?,
        ))),
        // ABI 8 representations mirror the program validator.
        TypeKind::TaskHandle => Some(RegisterType::I64),
        TypeKind::Set(element) => Some(RegisterType::List(Box::new(descriptor_register_type(
            *element,
            types,
            depth + 1,
        )?))),
        TypeKind::Map { pair, .. } => {
            Some(RegisterType::List(Box::new(RegisterType::ValueType(*pair))))
        }
    }
}

/// Materialize a bounded integer range (ABI 8 `MakeRange`). At most
/// 100,000 elements, matching the FastList count bound.
fn make_range_values(
    start: Value,
    end: Value,
    step: Option<Value>,
    inclusive: bool,
) -> Result<Vec<Value>, VmError> {
    const MAX_RANGE_ITEMS: usize = 100_000;
    match (start, end, step) {
        (Value::I32(start), Value::I32(end), step) => {
            let step = match step {
                Some(Value::I32(step)) => step,
                Some(_) => return Err(VmError::InvalidProgram("range step type".into())),
                // Oracle default: step toward the end bound.
                None if start <= end => 1,
                None => -1,
            };
            if step == 0 {
                return Err(VmError::InvalidProgram(
                    "range step must be non-zero".into(),
                ));
            }
            let mut items = Vec::new();
            let mut current = i64::from(start);
            let end = i64::from(end);
            loop {
                let inside = if step > 0 {
                    current < end || (inclusive && current == end)
                } else {
                    current > end || (inclusive && current == end)
                };
                if !inside {
                    break;
                }
                if items.len() >= MAX_RANGE_ITEMS {
                    return Err(VmError::ValueLimitExceeded);
                }
                items.push(Value::I32(current as i32));
                current = current
                    .checked_add(i64::from(step))
                    .ok_or(VmError::IntegerOverflow)?;
            }
            Ok(items)
        }
        (Value::I64(start), Value::I64(end), step) => {
            let step = match step {
                Some(Value::I64(step)) => step,
                Some(_) => return Err(VmError::InvalidProgram("range step type".into())),
                // Oracle default: step toward the end bound.
                None if start <= end => 1,
                None => -1,
            };
            if step == 0 {
                return Err(VmError::InvalidProgram(
                    "range step must be non-zero".into(),
                ));
            }
            let mut items = Vec::new();
            let mut current = start;
            loop {
                let inside = if step > 0 {
                    current < end || (inclusive && current == end)
                } else {
                    current > end || (inclusive && current == end)
                };
                if !inside {
                    break;
                }
                if items.len() >= MAX_RANGE_ITEMS {
                    return Err(VmError::ValueLimitExceeded);
                }
                items.push(Value::I64(current));
                current = current.checked_add(step).ok_or(VmError::IntegerOverflow)?;
            }
            Ok(items)
        }
        _ => Err(VmError::InvalidProgram(
            "range bounds must share I32/I64 type".into(),
        )),
    }
}

/// Descriptor-level checks for ABI 5 aggregate instructions. Register-shape
/// checks live in `FunctionBody::validate`; this layer binds the nominal
/// `ValueType` registers to their section-2 record/enum descriptors.
fn verify_aggregate_instruction(
    function: &FunctionBody,
    instruction: &Instruction,
    types: &BTreeMap<u32, TypeKind>,
) -> Result<(), VmError> {
    let register_type =
        |register: Register| -> Result<RegisterType, VmError> {
            function.registers.get(register.0 as usize).cloned().ok_or(
                VmError::RegisterTypeMismatch {
                    function: function.id,
                    register,
                },
            )
        };
    let mismatch = |register: Register| VmError::RegisterTypeMismatch {
        function: function.id,
        register,
    };
    match instruction {
        Instruction::MakeRecord { dst, fields } => {
            let RegisterType::ValueType(type_id) = register_type(*dst)? else {
                return Err(mismatch(*dst));
            };
            let Some(TypeKind::Record(declared)) = types.get(&type_id) else {
                return Err(mismatch(*dst));
            };
            if fields.len() != declared.len() {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} record field count does not match its descriptor",
                    function.id
                )));
            }
            for (field_register, declared_field) in fields.iter().zip(declared.iter()) {
                let expected = descriptor_register_type(declared_field.type_id, types, 0)
                    .ok_or_else(|| mismatch(*field_register))?;
                if register_type(*field_register)? != expected {
                    return Err(mismatch(*field_register));
                }
            }
        }
        Instruction::GetField { dst, record, field } => {
            let RegisterType::ValueType(type_id) = register_type(*record)? else {
                return Err(mismatch(*record));
            };
            let Some(TypeKind::Record(declared)) = types.get(&type_id) else {
                return Err(mismatch(*record));
            };
            let Some(declared_field) = declared.get(usize::from(*field)) else {
                return Err(mismatch(*record));
            };
            let expected = descriptor_register_type(declared_field.type_id, types, 0)
                .ok_or_else(|| mismatch(*dst))?;
            if register_type(*dst)? != expected {
                return Err(mismatch(*dst));
            }
        }
        Instruction::MakeEnum {
            dst,
            variant,
            payload,
        } => {
            let RegisterType::ValueType(type_id) = register_type(*dst)? else {
                return Err(mismatch(*dst));
            };
            let Some(TypeKind::Enum(variants)) = types.get(&type_id) else {
                return Err(mismatch(*dst));
            };
            let Some(declared) = variants.get(*variant as usize) else {
                return Err(mismatch(*dst));
            };
            match declared.payload_type {
                None => {
                    if payload.is_some() {
                        return Err(VmError::InvalidProgram(format!(
                            "function {:?} enum payload on a payload-less variant",
                            function.id
                        )));
                    }
                }
                Some(payload_type) => {
                    let Some(payload_register) = payload else {
                        return Err(VmError::InvalidProgram(format!(
                            "function {:?} enum variant is missing its payload",
                            function.id
                        )));
                    };
                    let expected = descriptor_register_type(payload_type, types, 0)
                        .ok_or_else(|| mismatch(*payload_register))?;
                    if register_type(*payload_register)? != expected {
                        return Err(mismatch(*payload_register));
                    }
                }
            }
        }
        Instruction::GetEnumVariant { dst, source } => {
            let RegisterType::ValueType(type_id) = register_type(*source)? else {
                return Err(mismatch(*source));
            };
            if !matches!(types.get(&type_id), Some(TypeKind::Enum(_))) {
                return Err(mismatch(*source));
            }
            if register_type(*dst)? != RegisterType::I32 {
                return Err(mismatch(*dst));
            }
        }
        Instruction::GetEnumPayload {
            dst,
            source,
            variant,
        } => {
            let RegisterType::ValueType(type_id) = register_type(*source)? else {
                return Err(mismatch(*source));
            };
            let Some(TypeKind::Enum(variants)) = types.get(&type_id) else {
                return Err(mismatch(*source));
            };
            let Some(declared) = variants.get(*variant as usize) else {
                return Err(mismatch(*source));
            };
            let Some(payload_type) = declared.payload_type else {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} enum payload on a payload-less variant",
                    function.id
                )));
            };
            let expected =
                descriptor_register_type(payload_type, types, 0).ok_or_else(|| mismatch(*dst))?;
            if register_type(*dst)? != expected {
                return Err(mismatch(*dst));
            }
        }
        Instruction::MakeMap { dst, pairs } => {
            let RegisterType::List(element) = register_type(*dst)? else {
                return Err(mismatch(*dst));
            };
            let RegisterType::ValueType(pair_id) = *element else {
                return Err(mismatch(*dst));
            };
            let Some(TypeKind::Record(declared)) = types.get(&pair_id) else {
                return Err(mismatch(*dst));
            };
            if declared.len() != 2 {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} map pair must declare key and value fields",
                    function.id
                )));
            }
            for pair in pairs {
                if register_type(*pair)? != RegisterType::ValueType(pair_id) {
                    return Err(mismatch(*pair));
                }
            }
        }
        Instruction::MapGet { dst, map, key } => {
            let RegisterType::List(element) = register_type(*map)? else {
                return Err(mismatch(*map));
            };
            let RegisterType::ValueType(pair_id) = *element else {
                return Err(mismatch(*map));
            };
            let Some(TypeKind::Record(declared)) = types.get(&pair_id) else {
                return Err(mismatch(*map));
            };
            if declared.len() != 2 {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} map pair must declare key and value fields",
                    function.id
                )));
            }
            let key_expected = descriptor_register_type(declared[0].type_id, types, 0)
                .ok_or_else(|| mismatch(*key))?;
            if register_type(*key)? != key_expected {
                return Err(mismatch(*key));
            }
            let value_expected = descriptor_register_type(declared[1].type_id, types, 0)
                .ok_or_else(|| mismatch(*dst))?;
            if register_type(*dst)? != value_expected {
                return Err(mismatch(*dst));
            }
        }
        _ => {}
    }
    Ok(())
}

fn infer_function_arity(function: &FunctionBody, max_cells: usize) -> Result<usize, VmError> {
    let first_missing = definite_assignment(function, 0, max_cells)?;
    let inferred = first_missing
        .map(|register| usize::from(register.0) + 1)
        .unwrap_or(0);
    if inferred == 0 {
        // The confirmation pass below would rerun the identical fixpoint
        // (same argument count) and return the same `None`; skip it. This
        // was half of every verify/fork's analysis cost for the common
        // zero-argument function shape.
        return Ok(0);
    }
    if let Some(register) = definite_assignment(function, inferred, max_cells)? {
        return Err(VmError::UninitializedRead {
            function: function.id,
            register,
        });
    }
    Ok(inferred)
}

/// Infer the positional input prefix, then require every other register read to
/// be definitely assigned on every reachable path before execution.
fn definite_assignment(
    function: &FunctionBody,
    argument_count: usize,
    max_cells: usize,
) -> Result<Option<Register>, VmError> {
    let instruction_count = function.instructions.len();
    let register_count = function.registers.len();
    let cells = instruction_count
        .checked_mul(register_count)
        .ok_or(VmError::VerifierLimitExceeded(function.id))?;
    if cells > max_cells {
        return Err(VmError::VerifierLimitExceeded(function.id));
    }
    if argument_count > register_count {
        return Err(VmError::EntryArgumentCount {
            expected: register_count,
            actual: argument_count,
        });
    }
    // Successors are stored flat (at most a jump target plus fallthrough per
    // pc) and predecessors in CSR form: the previous Vec<Vec<_>> graph plus
    // per-visit Vec allocations made this analysis dominate verify/fork cost.
    // Bounds are checked in the same pc/successor order, so the first
    // fall-through error is unchanged.
    let mut successors = vec![[u32::MAX; 2]; instruction_count];
    let mut successor_counts = vec![0u8; instruction_count];
    let mut predecessor_counts = vec![0usize; instruction_count];
    for (pc, instruction) in function.instructions.iter().enumerate() {
        let mut next = [pc + 1, usize::MAX];
        let mut next_len = 1usize;
        match instruction {
            Instruction::Return { .. } | Instruction::Throw { .. } => next_len = 0,
            Instruction::Jump { target } => next[0] = *target as usize,
            Instruction::JumpIf { target, .. } => {
                next[0] = *target as usize;
                next[1] = pc + 1;
                next_len = 2;
            }
            _ => {}
        }
        for &successor in &next[..next_len] {
            if successor >= instruction_count {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} can fall through",
                    function.id
                )));
            }
            successors[pc][successor_counts[pc] as usize] = successor as u32;
            successor_counts[pc] += 1;
            predecessor_counts[successor] += 1;
        }
    }
    let mut predecessor_offsets = vec![0usize; instruction_count + 1];
    for pc in 0..instruction_count {
        predecessor_offsets[pc + 1] = predecessor_offsets[pc] + predecessor_counts[pc];
    }
    let mut predecessors = vec![0u32; predecessor_offsets[instruction_count]];
    let mut predecessor_cursor = predecessor_offsets[..instruction_count].to_vec();
    for (pc, row) in successors.iter().enumerate() {
        for &successor in &row[..successor_counts[pc] as usize] {
            let successor = successor as usize;
            predecessors[predecessor_cursor[successor]] = pc as u32;
            predecessor_cursor[successor] += 1;
        }
    }
    let successors_of = |pc: usize| &successors[pc][..successor_counts[pc] as usize];
    let predecessors_of =
        |pc: usize| &predecessors[predecessor_offsets[pc]..predecessor_offsets[pc + 1]];
    let mut reachable = vec![false; instruction_count];
    let mut queue = std::collections::VecDeque::from([0usize]);
    reachable[0] = true;
    while let Some(pc) = queue.pop_front() {
        for successor in successors_of(pc) {
            let successor = *successor as usize;
            if !reachable[successor] {
                reachable[successor] = true;
                queue.push_back(successor);
            }
        }
    }

    // Must-analysis starts at the lattice top. The initial function entry is
    // an additional predecessor containing only positional arguments. Sets are
    // flat rows (pc * register_count) with reused scratch rows.
    let mut outgoing = vec![true; instruction_count * register_count];
    let mut incoming = vec![true; instruction_count * register_count];
    let mut next_in = vec![false; register_count];
    let mut next_out = vec![false; register_count];
    let mut work =
        std::collections::VecDeque::from_iter((0..instruction_count).filter(|pc| reachable[*pc]));
    let mut queued = reachable.clone();
    while let Some(pc) = work.pop_front() {
        queued[pc] = false;
        if pc == 0 {
            next_in.fill(false);
            next_in[..argument_count].fill(true);
        } else {
            next_in.fill(true);
        }
        let mut has_predecessor = pc == 0;
        for predecessor in predecessors_of(pc) {
            let predecessor = *predecessor as usize;
            if !reachable[predecessor] {
                continue;
            }
            has_predecessor = true;
            let base = predecessor * register_count;
            for (slot, definitely_set) in next_in
                .iter_mut()
                .zip(&outgoing[base..base + register_count])
            {
                *slot &= *definitely_set;
            }
        }
        if !has_predecessor {
            continue;
        }
        next_out.copy_from_slice(&next_in);
        for_each_written_register(&function.instructions[pc], |register| {
            if (register.0 as usize) < register_count {
                next_out[register.0 as usize] = true;
            }
        });
        let row = pc * register_count..(pc + 1) * register_count;
        let changed = incoming[row.clone()] != next_in[..] || outgoing[row.clone()] != next_out[..];
        incoming[row.clone()].copy_from_slice(&next_in);
        outgoing[row].copy_from_slice(&next_out);
        if changed {
            for successor in successors_of(pc) {
                let successor = *successor as usize;
                if reachable[successor] && !queued[successor] {
                    queued[successor] = true;
                    work.push_back(successor);
                }
            }
        }
    }
    let mut first_missing = None;
    for (pc, instruction) in function.instructions.iter().enumerate() {
        if !reachable[pc] {
            continue;
        }
        let base = pc * register_count;
        for_each_read_register(instruction, |register| {
            let definitely_set =
                (register.0 as usize) < register_count && incoming[base + register.0 as usize];
            if !definitely_set
                && first_missing.is_none_or(|current: Register| current.0 < register.0)
            {
                first_missing = Some(register);
            }
        });
    }
    Ok(first_missing)
}

fn for_each_read_register<F: FnMut(Register)>(instruction: &Instruction, mut f: F) {
    match instruction {
        Instruction::Const { .. } | Instruction::LoadState { .. } | Instruction::Jump { .. } => {}
        Instruction::Move { src, .. } | Instruction::StoreState { src, .. } => f(*src),
        Instruction::AddI32 { lhs, rhs, .. }
        | Instruction::AddI64 { lhs, rhs, .. }
        | Instruction::AddF64 { lhs, rhs, .. }
        | Instruction::SubI32 { lhs, rhs, .. }
        | Instruction::SubI64 { lhs, rhs, .. }
        | Instruction::SubF64 { lhs, rhs, .. }
        | Instruction::MulI32 { lhs, rhs, .. }
        | Instruction::MulI64 { lhs, rhs, .. }
        | Instruction::MulF64 { lhs, rhs, .. }
        | Instruction::DivI32 { lhs, rhs, .. }
        | Instruction::DivI64 { lhs, rhs, .. }
        | Instruction::DivF64 { lhs, rhs, .. }
        | Instruction::RemI32 { lhs, rhs, .. }
        | Instruction::RemI64 { lhs, rhs, .. }
        | Instruction::RemF64 { lhs, rhs, .. }
        | Instruction::ConcatString { lhs, rhs, .. }
        | Instruction::Less { lhs, rhs, .. }
        | Instruction::LessEqual { lhs, rhs, .. }
        | Instruction::Greater { lhs, rhs, .. }
        | Instruction::GreaterEqual { lhs, rhs, .. }
        | Instruction::Equal { lhs, rhs, .. } => {
            f(*lhs);
            f(*rhs);
        }
        Instruction::JumpIf { condition, .. } => f(*condition),
        Instruction::Call { args, .. }
        | Instruction::CallHost { args, .. }
        | Instruction::CallHostAsync { args, .. } => args.iter().for_each(|arg| f(*arg)),
        Instruction::MakeRecord { fields, .. } => fields.iter().for_each(|field| f(*field)),
        Instruction::GetField { record, .. } => f(*record),
        Instruction::MakeEnum { payload, .. } => payload.iter().for_each(|item| f(*item)),
        Instruction::GetEnumVariant { source, .. } => f(*source),
        Instruction::GetEnumPayload { source, .. } => f(*source),
        Instruction::MakeList { items, .. } | Instruction::MakeSet { items, .. } => {
            items.iter().for_each(|item| f(*item))
        }
        Instruction::MakeMap { pairs, .. } => pairs.iter().for_each(|pair| f(*pair)),
        Instruction::MakeRange {
            start, end, step, ..
        } => {
            f(*start);
            f(*end);
            step.iter().for_each(|item| f(*item));
        }
        Instruction::SpawnTask { args, .. } => args.iter().for_each(|arg| f(*arg)),
        Instruction::CancelTask { src } => f(*src),
        Instruction::MapGet { map, key, .. } => {
            f(*map);
            f(*key);
        }
        Instruction::ListAppend { list, item, .. } => {
            f(*list);
            f(*item);
        }
        Instruction::Throw { src } => f(*src),
        Instruction::EnterTry { .. } | Instruction::ExitTry => {}
        Instruction::ListLen { list, .. } => f(*list),
        Instruction::ListGet { list, index, .. } => {
            f(*list);
            f(*index);
        }
        Instruction::Return { value } => value.iter().for_each(|item| f(*item)),
    }
}

fn for_each_written_register<F: FnMut(Register)>(instruction: &Instruction, mut f: F) {
    match instruction {
        Instruction::Const { dst, .. }
        | Instruction::LoadState { dst, .. }
        | Instruction::Move { dst, .. }
        | Instruction::AddI32 { dst, .. }
        | Instruction::AddI64 { dst, .. }
        | Instruction::AddF64 { dst, .. }
        | Instruction::SubI32 { dst, .. }
        | Instruction::SubI64 { dst, .. }
        | Instruction::SubF64 { dst, .. }
        | Instruction::MulI32 { dst, .. }
        | Instruction::MulI64 { dst, .. }
        | Instruction::MulF64 { dst, .. }
        | Instruction::DivI32 { dst, .. }
        | Instruction::DivI64 { dst, .. }
        | Instruction::DivF64 { dst, .. }
        | Instruction::RemI32 { dst, .. }
        | Instruction::RemI64 { dst, .. }
        | Instruction::RemF64 { dst, .. }
        | Instruction::ConcatString { dst, .. }
        | Instruction::Less { dst, .. }
        | Instruction::LessEqual { dst, .. }
        | Instruction::Greater { dst, .. }
        | Instruction::GreaterEqual { dst, .. }
        | Instruction::Equal { dst, .. }
        | Instruction::MakeRecord { dst, .. }
        | Instruction::GetField { dst, .. }
        | Instruction::MakeEnum { dst, .. }
        | Instruction::GetEnumVariant { dst, .. }
        | Instruction::GetEnumPayload { dst, .. }
        | Instruction::MakeList { dst, .. }
        | Instruction::MakeSet { dst, .. }
        | Instruction::MakeMap { dst, .. }
        | Instruction::MakeRange { dst, .. }
        | Instruction::MapGet { dst, .. }
        | Instruction::ListAppend { dst, .. }
        | Instruction::ListLen { dst, .. }
        | Instruction::ListGet { dst, .. } => f(*dst),
        Instruction::Call { dst, .. }
        | Instruction::CallHost { dst, .. }
        | Instruction::CallHostAsync { dst, .. }
        | Instruction::SpawnTask { dst, .. } => dst.iter().for_each(|item| f(*item)),
        Instruction::CancelTask { .. }
        | Instruction::Throw { .. }
        | Instruction::EnterTry { .. }
        | Instruction::ExitTry
        | Instruction::StoreState { .. }
        | Instruction::Jump { .. }
        | Instruction::JumpIf { .. }
        | Instruction::Return { .. } => {}
    }
}
fn function_result_type(function: &FunctionBody) -> Result<Option<RegisterType>, VmError> {
    let mut result = None;
    let mut saw_void = false;
    for instruction in &function.instructions {
        if let Instruction::Return { value } = instruction {
            match value {
                Some(register) => {
                    let ty = function
                        .registers
                        .get(register.0 as usize)
                        .ok_or(VmError::InvalidProgram(
                            "return register out of range".into(),
                        ))?
                        .clone();
                    if saw_void || result.as_ref().is_some_and(|existing| existing != &ty) {
                        return Err(VmError::ReturnTypeMismatch(function.id));
                    }
                    result = Some(ty);
                }
                None => {
                    if result.is_some() {
                        return Err(VmError::ReturnTypeMismatch(function.id));
                    }
                    saw_void = true;
                }
            }
        }
    }
    Ok(result)
}
fn merge_state_type(
    types: &mut BTreeMap<StateId, RegisterType>,
    id: StateId,
    ty: &RegisterType,
) -> Result<(), VmError> {
    if let Some(existing) = types.get(&id) {
        if existing != ty {
            return Err(VmError::StateTypeMismatch(id));
        }
    } else {
        types.insert(id, ty.clone());
    }
    Ok(())
}
fn value_type_id(function: &FunctionBody, register: Register) -> Option<u32> {
    match function.registers.get(register.0 as usize) {
        Some(RegisterType::ValueType(type_id)) => Some(*type_id),
        _ => None,
    }
}

fn option_matches_register_type(value: Option<&Value>, expected: Option<&RegisterType>) -> bool {
    match (value, expected) {
        (None, None) => true,
        (Some(value), Some(expected)) => value.matches_register_type(expected),
        _ => false,
    }
}

fn as_bool(value: &Value) -> Result<bool, VmError> {
    match value {
        Value::Bool(v) => Ok(*v),
        _ => Err(VmError::InvalidProgram("expected bool register".into())),
    }
}
fn as_i32(value: &Value) -> Result<i32, VmError> {
    match value {
        Value::I32(v) => Ok(*v),
        _ => Err(VmError::InvalidProgram("expected i32 register".into())),
    }
}
fn as_i64(value: &Value) -> Result<i64, VmError> {
    match value {
        Value::I64(v) => Ok(*v),
        _ => Err(VmError::InvalidProgram("expected i64 register".into())),
    }
}
fn as_f64(value: &Value) -> Result<f64, VmError> {
    match value {
        Value::F64(v) => Ok(*v),
        _ => Err(VmError::InvalidProgram("expected f64 register".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_bytecode::{Instruction, Register};
    use nexa_program::{Manifest, StateSchema, StateSlot, TypesAndConstants};

    struct NoCapabilities;
    impl CapabilityHost for NoCapabilities {
        fn signature(&self, _: &CapabilityDescriptor) -> Option<CapabilitySignature> {
            None
        }
        fn invoke(
            &mut self,
            _: &CapabilityDescriptor,
            _: &[Value],
        ) -> Result<Option<Value>, String> {
            Err("no capability installed".into())
        }
    }

    struct CountingHost {
        calls: usize,
    }
    impl CapabilityHost for CountingHost {
        fn signature(&self, capability: &CapabilityDescriptor) -> Option<CapabilitySignature> {
            if capability.stable_id != "test.effect" {
                return None;
            }
            Some(CapabilitySignature {
                abi_version: capability.abi_version,
                arguments: vec![],
                result: None,
            })
        }
        fn invoke(
            &mut self,
            capability: &CapabilityDescriptor,
            _: &[Value],
        ) -> Result<Option<Value>, String> {
            if capability.stable_id != "test.effect" {
                return Err("unapproved capability".into());
            }
            self.calls += 1;
            Ok(None)
        }
    }

    struct AsyncRegistryHost {
        sync_invocations: usize,
    }
    impl CapabilityHost for AsyncRegistryHost {
        fn signature(&self, capability: &CapabilityDescriptor) -> Option<CapabilitySignature> {
            if capability.stable_id != "test.async" {
                return None;
            }
            Some(CapabilitySignature {
                abi_version: capability.abi_version,
                arguments: vec![RegisterType::I32],
                result: Some(RegisterType::I64),
            })
        }
        fn invoke(
            &mut self,
            _: &CapabilityDescriptor,
            _: &[Value],
        ) -> Result<Option<Value>, String> {
            self.sync_invocations += 1;
            Err("async capabilities are completed by the host poller".into())
        }
    }

    fn program(
        functions: Vec<FunctionBody>,
        constants: Vec<Constant>,
        capabilities: Vec<nexa_program::CapabilityDescriptor>,
    ) -> PortableProgram {
        PortableProgram {
            manifest: Manifest {
                app_identity: "vm.test".into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: TypesAndConstants {
                types: vec![],
                constants,
            },
            state_schema: StateSchema {
                slots: vec![],
                bindings: vec![],
            },
            templates: vec![],
            functions,
            capabilities,
            resources: vec![],
            source_map: None,
            extensions: vec![],
        }
    }

    fn async_program(functions: Vec<FunctionBody>, constants: Vec<Constant>) -> PortableProgram {
        let mut portable = program(
            functions,
            constants,
            vec![nexa_program::CapabilityDescriptor {
                id: CapabilityId(4),
                stable_id: "test.async".into(),
                abi_version: 1,
            }],
        );
        portable.manifest.minimum_runtime_abi = 3;
        portable
    }

    #[test]
    fn executes_typed_arithmetic_and_direct_calls() {
        let callee = FunctionBody {
            id: FunctionId(2),
            registers: vec![RegisterType::I64, RegisterType::I64],
            instructions: vec![
                Instruction::AddI64 {
                    dst: Register(1),
                    lhs: Register(0),
                    rhs: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        let entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I64, RegisterType::I64],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::Call {
                    dst: Some(Register(1)),
                    function: FunctionId(2),
                    args: vec![Register(0)],
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        let vm = VerifiedProgram::verify(
            program(vec![entry, callee], vec![Constant::I64(21)], vec![]),
            VmLimits::default(),
        )
        .unwrap();
        let mut state = VmState::new();
        let result = vm
            .execute(FunctionId(1), &[], &mut state, &mut NoCapabilities)
            .unwrap();
        assert_eq!(result, Some(Value::I64(42)));
    }

    fn aggregate_types() -> Vec<nexa_program::TypeDescriptor> {
        use nexa_program::{EnumVariant, TypeDescriptor, TypeField};
        vec![
            TypeDescriptor {
                id: 3,
                kind: TypeKind::I32,
            },
            TypeDescriptor {
                id: 6,
                kind: TypeKind::Record(vec![
                    TypeField {
                        name: "x".into(),
                        type_id: 3,
                    },
                    TypeField {
                        name: "y".into(),
                        type_id: 3,
                    },
                ]),
            },
            TypeDescriptor {
                id: 7,
                kind: TypeKind::Enum(vec![
                    EnumVariant {
                        name: "a".into(),
                        payload_type: None,
                    },
                    EnumVariant {
                        name: "b".into(),
                        payload_type: None,
                    },
                ]),
            },
        ]
    }

    #[test]
    fn executes_records_enums_and_lists_with_typed_registers() {
        let entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![
                RegisterType::ValueType(6),                      // 0 record param
                RegisterType::ValueType(6), // (unused slot keeps param prefix simple)
                RegisterType::I32,          // 2 x
                RegisterType::ValueType(7), // 3 enum
                RegisterType::List(Box::new(RegisterType::I32)), // 4 list
                RegisterType::I32,          // 5 len
                RegisterType::I32,          // 6 x + len
                RegisterType::I32,          // 7 list[0]
                RegisterType::I32,          // 8 const 0
                RegisterType::I32,          // 9 total
            ],
            instructions: vec![
                Instruction::GetField {
                    dst: Register(2),
                    record: Register(0),
                    field: 0,
                },
                Instruction::MakeEnum {
                    dst: Register(3),
                    variant: 1,
                    payload: None,
                },
                Instruction::MakeList {
                    dst: Register(4),
                    items: vec![Register(2)],
                },
                Instruction::ListLen {
                    dst: Register(5),
                    list: Register(4),
                },
                Instruction::AddI32 {
                    dst: Register(6),
                    lhs: Register(2),
                    rhs: Register(5),
                },
                Instruction::Const {
                    dst: Register(8),
                    value: 0,
                },
                Instruction::ListGet {
                    dst: Register(7),
                    list: Register(4),
                    index: Register(8),
                },
                Instruction::AddI32 {
                    dst: Register(9),
                    lhs: Register(6),
                    rhs: Register(7),
                },
                Instruction::Return {
                    value: Some(Register(9)),
                },
            ],
        };
        let dispatch = FunctionBody {
            id: FunctionId(2),
            registers: vec![
                RegisterType::ValueType(7),
                RegisterType::ValueType(7),
                RegisterType::Bool,
                RegisterType::I32,
            ],
            instructions: vec![
                Instruction::MakeEnum {
                    dst: Register(1),
                    variant: 0,
                    payload: None,
                },
                Instruction::Equal {
                    dst: Register(2),
                    lhs: Register(0),
                    rhs: Register(1),
                },
                Instruction::JumpIf {
                    condition: Register(2),
                    target: 5,
                },
                Instruction::Const {
                    dst: Register(3),
                    value: 1,
                },
                Instruction::Jump { target: 6 },
                Instruction::Const {
                    dst: Register(3),
                    value: 2,
                },
                Instruction::Return {
                    value: Some(Register(3)),
                },
            ],
        };
        let mut portable = program(
            vec![entry, dispatch],
            vec![Constant::I32(0), Constant::I32(30), Constant::I32(10)],
            vec![],
        );
        portable.types_and_constants.types = aggregate_types();
        portable.manifest.minimum_runtime_abi = 5;
        // constants: index0=0 (list index), index1=30 (dispatch else), index2=10 (dispatch then)
        let vm = VerifiedProgram::verify(portable, VmLimits::default()).unwrap();
        let mut state = VmState::new();
        // Entry arity is inferred from the first missing register (reg 1 is
        // read nowhere, so the inferred prefix is just the record param);
        // pass exactly one record argument.
        let record = Value::Record {
            type_id: 6,
            fields: vec![Value::I32(10), Value::I32(20)],
        };
        let result = vm
            .execute(FunctionId(1), &[record], &mut state, &mut NoCapabilities)
            .unwrap();
        assert_eq!(result, Some(Value::I32(21)));

        for (variant, expected) in [(0u32, 10), (1u32, 30)] {
            let result = vm
                .execute(
                    FunctionId(2),
                    &[Value::Enum {
                        type_id: 7,
                        variant,
                        payload: None,
                    }],
                    &mut state,
                    &mut NoCapabilities,
                )
                .unwrap();
            assert_eq!(result, Some(Value::I32(expected)));
        }
    }

    #[test]
    fn verifier_rejects_record_shape_mismatch_and_execution_rejects_bad_index() {
        let bad_record = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::ValueType(6), RegisterType::I32],
            instructions: vec![
                Instruction::MakeRecord {
                    dst: Register(0),
                    fields: vec![Register(1)],
                },
                Instruction::Return {
                    value: Some(Register(0)),
                },
            ],
        };
        let mut portable = program(vec![bad_record], vec![], vec![]);
        portable.types_and_constants.types = aggregate_types();
        portable.manifest.minimum_runtime_abi = 5;
        assert!(matches!(
            VerifiedProgram::verify(portable, VmLimits::default()),
            Err(VmError::InvalidProgram(_))
        ));

        let bad_index = FunctionBody {
            id: FunctionId(1),
            registers: vec![
                RegisterType::List(Box::new(RegisterType::I32)),
                RegisterType::I32,
                RegisterType::I32,
            ],
            instructions: vec![
                Instruction::Const {
                    dst: Register(1),
                    value: 0,
                },
                Instruction::ListGet {
                    dst: Register(2),
                    list: Register(0),
                    index: Register(1),
                },
                Instruction::Return {
                    value: Some(Register(2)),
                },
            ],
        };
        let mut portable = program(vec![bad_index], vec![Constant::I32(5)], vec![]);
        portable.types_and_constants.types = aggregate_types();
        portable.manifest.minimum_runtime_abi = 5;
        let vm = VerifiedProgram::verify(portable, VmLimits::default()).unwrap();
        let mut state = VmState::new();
        assert_eq!(
            vm.execute(
                FunctionId(1),
                &[Value::List(vec![Value::I32(1)])],
                &mut state,
                &mut NoCapabilities
            ),
            Err(VmError::IndexOutOfBounds)
        );
    }

    #[test]
    fn verifier_rejects_state_access_missing_from_portable_schema() {
        let function = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I64],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::StoreState {
                    state: StateId(9),
                    src: Register(0),
                },
                Instruction::Return { value: None },
            ],
        };

        let result = VerifiedProgram::verify(
            program(vec![function], vec![Constant::I64(10)], vec![]),
            VmLimits::default(),
        );
        assert!(
            matches!(
                &result,
                Err(VmError::InvalidProgram(message)) if message.contains("state index")
            ),
            "unexpected verifier error: {:?}",
            result.err()
        );
    }

    #[test]
    fn rejects_type_mismatch_before_execution() {
        let invalid = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I64, RegisterType::I32, RegisterType::I64],
            instructions: vec![
                Instruction::AddI64 {
                    dst: Register(2),
                    lhs: Register(0),
                    rhs: Register(1),
                },
                Instruction::Return {
                    value: Some(Register(2)),
                },
            ],
        };
        let result =
            VerifiedProgram::verify(program(vec![invalid], vec![], vec![]), VmLimits::default());
        assert!(matches!(result, Err(VmError::InvalidProgram(_))));
    }

    #[test]
    fn malformed_cold_function_is_rejected_before_host_side_effects() {
        let effectful = FunctionBody {
            id: FunctionId(1),
            registers: vec![],
            instructions: vec![
                Instruction::CallHost {
                    dst: None,
                    capability: CapabilityId(4),
                    args: vec![],
                },
                Instruction::Return { value: None },
            ],
        };
        let malformed = FunctionBody {
            id: FunctionId(2),
            registers: vec![RegisterType::I32, RegisterType::I64],
            instructions: vec![
                Instruction::AddI64 {
                    dst: Register(1),
                    lhs: Register(0),
                    rhs: Register(1),
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        let result = VerifiedProgram::verify(
            program(
                vec![effectful, malformed],
                vec![],
                vec![nexa_program::CapabilityDescriptor {
                    id: CapabilityId(4),
                    stable_id: "test.effect".into(),
                    abi_version: 1,
                }],
            ),
            VmLimits::default(),
        );
        assert!(matches!(result, Err(VmError::InvalidProgram(_))));
        let host = CountingHost { calls: 0 };
        assert_eq!(host.calls, 0);
    }

    #[test]
    fn verify_fork_reuses_unchanged_bodies_and_matches_verify() {
        let make = || {
            program(
                vec![
                    FunctionBody {
                        id: FunctionId(1),
                        registers: vec![RegisterType::I64],
                        instructions: vec![
                            Instruction::Const {
                                dst: Register(0),
                                value: 0,
                            },
                            Instruction::Return {
                                value: Some(Register(0)),
                            },
                        ],
                    },
                    FunctionBody {
                        id: FunctionId(2),
                        registers: vec![RegisterType::I64, RegisterType::I64],
                        instructions: vec![
                            Instruction::AddI64 {
                                dst: Register(1),
                                lhs: Register(0),
                                rhs: Register(0),
                            },
                            Instruction::Return {
                                value: Some(Register(1)),
                            },
                        ],
                    },
                ],
                vec![Constant::I64(1), Constant::I64(2)],
                vec![],
            )
        };
        let previous = VerifiedProgram::verify(make(), VmLimits::default()).expect("verify");
        // Unchanged candidate: previous bodies and analyses are reused.
        let forked =
            VerifiedProgram::verify_fork(&previous, make(), VmLimits::default()).expect("fork");
        assert!(std::sync::Arc::ptr_eq(
            &forked.functions[&FunctionId(1)],
            &previous.functions[&FunctionId(1)]
        ));
        assert_eq!(forked.function_arities, previous.function_arities);
        assert_eq!(forked.function_results, previous.function_results);
        // One changed body: fresh Arc for it, reuse for the other, and the
        // same analyses a fresh verify computes.
        let mut changed = make();
        changed.functions[1].instructions[0] = Instruction::Const {
            dst: Register(1),
            value: 1,
        };
        let forked = VerifiedProgram::verify_fork(&previous, changed.clone(), VmLimits::default())
            .expect("fork changed");
        let fresh = VerifiedProgram::verify(changed, VmLimits::default()).expect("verify changed");
        assert!(std::sync::Arc::ptr_eq(
            &forked.functions[&FunctionId(1)],
            &previous.functions[&FunctionId(1)]
        ));
        assert!(!std::sync::Arc::ptr_eq(
            &forked.functions[&FunctionId(2)],
            &previous.functions[&FunctionId(2)]
        ));
        assert_eq!(forked.function_arities, fresh.function_arities);
        assert_eq!(forked.function_results, fresh.function_results);
        // Invalid changed body: fork and verify report the same error.
        let mut invalid = make();
        invalid.functions[1].registers = vec![RegisterType::I32];
        let fork_err =
            VerifiedProgram::verify_fork(&previous, invalid.clone(), VmLimits::default()).err();
        let fresh_err = VerifiedProgram::verify(invalid, VmLimits::default()).err();
        assert!(matches!(fork_err, Some(VmError::InvalidProgram(_))));
        assert_eq!(format!("{fork_err:?}"), format!("{fresh_err:?}"));
    }

    #[test]
    fn async_entry_suspends_resumes_and_commits_each_state_transaction() {
        let helper = FunctionBody {
            id: FunctionId(2),
            registers: vec![RegisterType::I32, RegisterType::I32],
            instructions: vec![
                Instruction::Move {
                    dst: Register(1),
                    src: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        let function = FunctionBody {
            id: FunctionId(1),
            registers: vec![
                RegisterType::I32,
                RegisterType::I32,
                RegisterType::I64,
                RegisterType::I64,
                RegisterType::I64,
            ],
            instructions: vec![
                Instruction::Call {
                    dst: Some(Register(1)),
                    function: FunctionId(2),
                    args: vec![Register(0)],
                },
                Instruction::Const {
                    dst: Register(2),
                    value: 0,
                },
                Instruction::StoreState {
                    state: StateId(9),
                    src: Register(2),
                },
                Instruction::CallHostAsync {
                    dst: Some(Register(3)),
                    capability: CapabilityId(4),
                    suspension_id: 7,
                    args: vec![Register(1)],
                },
                Instruction::StoreState {
                    state: StateId(9),
                    src: Register(3),
                },
                Instruction::CallHostAsync {
                    dst: Some(Register(4)),
                    capability: CapabilityId(4),
                    suspension_id: 8,
                    args: vec![Register(1)],
                },
                Instruction::StoreState {
                    state: StateId(9),
                    src: Register(4),
                },
                Instruction::Return { value: None },
            ],
        };
        let mut portable = async_program(vec![function, helper], vec![Constant::I64(10)]);
        portable.state_schema.slots.push(StateSlot {
            id: StateId(9),
            declaration_owner: 1,
            type_fingerprint: [1; 32],
            initializer_constant: Some(0),
            dependencies: vec![],
        });
        let mut host = AsyncRegistryHost {
            sync_invocations: 0,
        };
        let vm = VerifiedProgram::verify_with_host(portable, VmLimits::default(), &host).unwrap();
        let mut state = VmState::new();
        assert!(matches!(
            vm.execute(FunctionId(1), &[Value::I32(5)], &mut state, &mut host),
            Err(VmError::UnsupportedAsyncCall)
        ));

        let (task, effect) = match vm
            .start_async(FunctionId(1), &[Value::I32(5)], &mut state, &mut host)
            .unwrap()
        {
            AsyncOutcome::Pending { task, effect } => (task, effect),
            AsyncOutcome::Complete { .. } => panic!("expected a host effect"),
        };
        assert_eq!(effect.request_id, 1);
        assert_eq!(effect.capability, CapabilityId(4));
        assert_eq!(effect.suspension_id, 7);
        assert_eq!(effect.arguments, vec![Value::I32(5)]);
        assert_eq!(
            state.get(vm.state_identity(StateId(9)).unwrap()),
            Some(&Value::I64(10))
        );
        assert_eq!(host.sync_invocations, 0);

        let (task, effect) = match vm
            .resume_async(
                task,
                effect.request_id,
                Ok(Some(Value::I64(21))),
                &mut state,
                &mut host,
            )
            .unwrap()
        {
            AsyncOutcome::Pending { task, effect } => (task, effect),
            AsyncOutcome::Complete { .. } => panic!("expected a second host effect"),
        };
        assert_eq!(effect.request_id, 2);
        assert_eq!(effect.suspension_id, 8);
        assert_eq!(
            state.get(vm.state_identity(StateId(9)).unwrap()),
            Some(&Value::I64(21))
        );
        let outcome = vm
            .resume_async(
                task,
                effect.request_id,
                Ok(Some(Value::I64(42))),
                &mut state,
                &mut host,
            )
            .unwrap();
        assert!(matches!(outcome, AsyncOutcome::Complete { value: None }));
        assert_eq!(
            state.get(vm.state_identity(StateId(9)).unwrap()),
            Some(&Value::I64(42))
        );
        assert_eq!(host.sync_invocations, 0);
    }

    #[test]
    fn verifier_gates_async_callers_to_start_async_and_rejects_uncalled_value_returns() {
        let async_entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I32, RegisterType::I64],
            instructions: vec![
                Instruction::CallHostAsync {
                    dst: Some(Register(1)),
                    capability: CapabilityId(4),
                    suspension_id: 1,
                    args: vec![Register(0)],
                },
                Instruction::Return { value: None },
            ],
        };
        let sync_caller = FunctionBody {
            id: FunctionId(3),
            registers: vec![RegisterType::I32],
            instructions: vec![
                Instruction::Call {
                    dst: None,
                    function: FunctionId(1),
                    args: vec![Register(0)],
                },
                Instruction::Return { value: None },
            ],
        };
        // ABI 8: a caller of an async entry becomes async-capable
        // transitively, so verification accepts it — but synchronous
        // `execute` refuses it (only `start_async` may run it), which
        // is where the old blanket rejection now precisely lives.
        let vm = VerifiedProgram::verify(
            async_program(vec![async_entry.clone(), sync_caller.clone()], vec![]),
            VmLimits::default(),
        )
        .expect("transitively async caller verifies");
        assert_eq!(vm.async_entry_kind(FunctionId(3)), Some(true));
        let mut state = VmState::new();
        let mut host = AsyncRegistryHost {
            sync_invocations: 0,
        };
        assert!(matches!(
            vm.execute(FunctionId(3), &[Value::I32(5)], &mut state, &mut host),
            Err(VmError::UnsupportedAsyncCall)
        ));

        let returning_entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I32, RegisterType::I64],
            instructions: vec![
                Instruction::CallHostAsync {
                    dst: Some(Register(1)),
                    capability: CapabilityId(4),
                    suspension_id: 1,
                    args: vec![Register(0)],
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        assert!(matches!(
            VerifiedProgram::verify(
                async_program(vec![returning_entry], vec![]),
                VmLimits::default()
            ),
            Err(VmError::AsyncResultMustBeVoid(FunctionId(1)))
        ));
    }

    #[test]
    fn verifier_rejects_uninitialized_suspension_args_and_bad_host_signatures() {
        let uninitialized_helper = FunctionBody {
            id: FunctionId(2),
            registers: vec![RegisterType::I32, RegisterType::I32],
            instructions: vec![
                Instruction::AddI32 {
                    dst: Register(0),
                    lhs: Register(1),
                    rhs: Register(1),
                },
                Instruction::Return {
                    value: Some(Register(0)),
                },
            ],
        };
        assert_eq!(
            definite_assignment(&uninitialized_helper, 1, 1_000).unwrap(),
            Some(Register(1))
        );
        let async_entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I32, RegisterType::I64],
            instructions: vec![
                Instruction::Call {
                    dst: None,
                    function: FunctionId(2),
                    args: vec![Register(0)],
                },
                Instruction::CallHostAsync {
                    dst: Some(Register(1)),
                    capability: CapabilityId(4),
                    suspension_id: 2,
                    args: vec![Register(0)],
                },
                Instruction::Return { value: None },
            ],
        };
        assert_eq!(
            VerifiedProgram::verify(
                async_program(vec![async_entry, uninitialized_helper], vec![]),
                VmLimits::default()
            )
            .err(),
            Some(VmError::CallSignatureMismatch(FunctionId(2)))
        );

        let wrong_result = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I32, RegisterType::I32],
            instructions: vec![
                Instruction::CallHostAsync {
                    dst: Some(Register(1)),
                    capability: CapabilityId(4),
                    suspension_id: 3,
                    args: vec![Register(0)],
                },
                Instruction::Return { value: None },
            ],
        };
        let host = AsyncRegistryHost {
            sync_invocations: 0,
        };
        assert!(matches!(
            VerifiedProgram::verify_with_host(
                async_program(vec![wrong_result], vec![]),
                VmLimits::default(),
                &host
            ),
            Err(VmError::UnsupportedCapability(CapabilityId(4)))
        ));
    }

    #[test]
    fn async_entry_rejects_continuations_over_limits_without_committing_state() {
        let function = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I32, RegisterType::I64],
            instructions: vec![
                Instruction::Const {
                    dst: Register(1),
                    value: 0,
                },
                Instruction::StoreState {
                    state: StateId(9),
                    src: Register(1),
                },
                Instruction::CallHostAsync {
                    dst: Some(Register(1)),
                    capability: CapabilityId(4),
                    suspension_id: 4,
                    args: vec![Register(0)],
                },
                Instruction::Return { value: None },
            ],
        };
        let mut portable = async_program(vec![function], vec![Constant::I64(10)]);
        portable.state_schema.slots.push(StateSlot {
            id: StateId(9),
            declaration_owner: 1,
            type_fingerprint: [1; 32],
            initializer_constant: Some(0),
            dependencies: vec![],
        });
        let mut host = AsyncRegistryHost {
            sync_invocations: 0,
        };
        let vm = VerifiedProgram::verify_with_host(
            portable,
            VmLimits {
                max_continuation_bytes: 0,
                ..VmLimits::default()
            },
            &host,
        )
        .unwrap();
        let mut state = VmState::new();
        state.set(
            vm.state_identity(StateId(9)).unwrap().clone(),
            Value::I64(2),
        );
        assert!(matches!(
            vm.start_async(FunctionId(1), &[Value::I32(5)], &mut state, &mut host),
            Err(VmError::ContinuationLimitExceeded)
        ));
        assert_eq!(
            state.get(vm.state_identity(StateId(9)).unwrap()),
            Some(&Value::I64(2))
        );
    }

    #[test]
    fn declared_capability_is_dispatched_through_typed_host_contract() {
        let function = FunctionBody {
            id: FunctionId(1),
            registers: vec![],
            instructions: vec![
                Instruction::CallHost {
                    dst: None,
                    capability: CapabilityId(4),
                    args: vec![],
                },
                Instruction::Return { value: None },
            ],
        };
        let portable = program(
            vec![function],
            vec![],
            vec![nexa_program::CapabilityDescriptor {
                id: CapabilityId(4),
                stable_id: "test.effect".into(),
                abi_version: 1,
            }],
        );
        let vm = VerifiedProgram::verify(portable, VmLimits::default()).unwrap();
        let mut state = VmState::new();
        let mut host = CountingHost { calls: 0 };
        vm.execute(FunctionId(1), &[], &mut state, &mut host)
            .unwrap();
        assert_eq!(host.calls, 1);
    }

    #[test]
    fn enforces_step_and_register_resource_limits() {
        let function = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::I64],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::Move {
                    dst: Register(0),
                    src: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(0)),
                },
            ],
        };
        let limited = VmLimits {
            max_steps: 1,
            ..VmLimits::default()
        };
        let vm = VerifiedProgram::verify(
            program(vec![function.clone()], vec![Constant::I64(1)], vec![]),
            limited,
        )
        .unwrap();
        let mut state = VmState::new();
        assert_eq!(
            vm.execute(FunctionId(1), &[], &mut state, &mut NoCapabilities),
            Err(VmError::StepLimitExceeded)
        );

        let limited = VmLimits {
            max_registers_per_function: 0,
            ..VmLimits::default()
        };
        assert!(matches!(
            VerifiedProgram::verify(
                program(vec![function], vec![Constant::I64(1)], vec![]),
                limited
            ),
            Err(VmError::RegisterLimitExceeded(FunctionId(1)))
        ));
    }

    /// A function returning the static localized-text constant "hello":
    /// execution is catalog-independent, render resolution overlays the
    /// active artifact's catalog and falls back to the compiled constant.
    #[test]
    fn localized_text_resolves_through_catalog_with_compiled_fallback() {
        let entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![RegisterType::String],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::Return {
                    value: Some(Register(0)),
                },
            ],
        };
        let base = || {
            program(
                vec![entry.clone()],
                vec![Constant::String("hello".into())],
                vec![],
            )
        };

        // Default (no catalog): execution and resolution are the identity.
        let vm = VerifiedProgram::verify(base(), VmLimits::default()).unwrap();
        assert!(vm.content_catalogs().is_empty());
        let mut state = VmState::new();
        assert_eq!(
            vm.execute(FunctionId(1), &[], &mut state, &mut NoCapabilities)
                .unwrap(),
            Some(Value::String("hello".into()))
        );
        assert_eq!(vm.localized_text("hello", "hello"), "hello");
        assert_eq!(
            resolve_localized_text(None, "hello", "hello"),
            "hello".to_owned()
        );

        // Artifact catalog: key present -> catalog value; execution unchanged.
        let catalogs = ContentCatalogs::try_new(
            BTreeMap::from([("hello".to_owned(), "Bonjour".to_owned())]),
            BTreeMap::from([("color.primary".to_owned(), "#112233".to_owned())]),
        )
        .unwrap();
        let vm = VerifiedProgram::verify(base(), VmLimits::default())
            .unwrap()
            .with_content_catalogs(catalogs.clone());
        let mut state = VmState::new();
        assert_eq!(
            vm.execute(FunctionId(1), &[], &mut state, &mut NoCapabilities)
                .unwrap(),
            Some(Value::String("hello".into())),
            "bytecode execution ignores catalogs"
        );
        assert_eq!(vm.localized_text("hello", "hello"), "Bonjour");
        // Key absent -> compiled constant fallback.
        assert_eq!(vm.localized_text("goodbye", "goodbye"), "goodbye");
        assert_eq!(
            resolve_localized_text(Some(&catalogs), "goodbye", "goodbye"),
            "goodbye".to_owned()
        );

        // Theme tokens: lookup, fallback, and #rrggbb(aa) parsing.
        assert_eq!(catalogs.theme_token("color.primary"), Some("#112233"));
        assert_eq!(catalogs.theme_value("color.missing", "#000000"), "#000000");
        assert_eq!(
            catalogs.theme_color("color.primary"),
            Some((0x11, 0x22, 0x33, 0xff))
        );
        assert_eq!(catalogs.theme_color("color.missing"), None);
        assert_eq!(
            parse_theme_color("#11223380"),
            Some((0x11, 0x22, 0x33, 0x80))
        );
        assert_eq!(parse_theme_color("#12345"), None);
        assert_eq!(parse_theme_color("red"), None);
        assert_eq!(parse_theme_color("#gggggg"), None);

        // Per-artifact isolation: a second program's catalogs never leak
        // into the first (and vice versa).
        let other = ContentCatalogs::try_new(
            BTreeMap::from([("hello".to_owned(), "Hola".to_owned())]),
            BTreeMap::new(),
        )
        .unwrap();
        let vm_other = VerifiedProgram::verify(base(), VmLimits::default())
            .unwrap()
            .with_content_catalogs(other);
        assert_eq!(vm_other.localized_text("hello", "hello"), "Hola");
        assert_eq!(vm.localized_text("hello", "hello"), "Bonjour");

        // Bounded caps fail closed.
        let oversized = BTreeMap::from([(
            "k".repeat(nexa_program::MAX_CONTENT_CATALOG_KEY_BYTES + 1),
            "v".to_owned(),
        )]);
        assert!(ContentCatalogs::try_new(oversized, BTreeMap::new()).is_err());
        let oversized_value = BTreeMap::from([(
            "hello".to_owned(),
            "v".repeat(nexa_program::MAX_CONTENT_CATALOG_VALUE_BYTES + 1),
        )]);
        assert!(ContentCatalogs::try_new(oversized_value, BTreeMap::new()).is_err());
    }
}
