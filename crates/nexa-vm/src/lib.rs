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
//! async calls and arbitrary async/await are not implemented. ABI 10 adds
//! optional values (`MakeOptional`/`UnwrapOptional`/`OptionalIsSome`),
//! stable sort/group by parallel key lists, first-class closure values
//! (`MakeClosure`/`CallClosure`), and a bounded managed heap for class
//! instances (`MakeObject`/`GetObjectField`/`SetObjectField`; handles are
//! `Value::Object` identities into the heap carried by `VmState`).
//! Navigation/render execution, plugin object handles (FFI exposure is a
//! follow-up; the heap API is designed for it), and source-level effect
//! semantics are also unsupported. Unsupported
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

mod native;
mod snapshot;

pub use native::NativeFunction;

pub use snapshot::{
    DecodedStateSnapshot, MAX_SNAPSHOT_VALUE_DEPTH, RouteParameterPreparationError,
    SnapshotCodecError, append_portable_value, decode_portable_value, decode_state_snapshot,
    encode_portable_value, encode_state_snapshot,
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
    /// Optional value (ABI 10): `None` is nil. The inner register type is
    /// not stored; `None` matches any `RegisterType::Optional` (see
    /// `matches_register_type`).
    Optional(Option<Box<Value>>),
    /// Managed-heap object handle (ABI 10): class descriptor ID plus a
    /// heap-local identity that is never reused within one store's
    /// lifetime. Aliases share identity, so mutations through one alias
    /// are visible through every other. Heap contents live in
    /// `VmState`'s heap store, not in this (copyable) handle value.
    Object {
        type_id: u32,
        id: u64,
    },
    /// First-class closure value (ABI 10): the synthesized function to
    /// invoke plus capture values copied at creation time.
    Closure {
        function: FunctionId,
        captures: Vec<Value>,
    },
}

/// One managed-heap object (ABI 10): class descriptor ID plus field
/// values in declaration order. Stored in `VmState`'s heap store keyed
/// by the handle identity carried in [`Value::Object`].
#[derive(Clone, Debug, PartialEq)]
pub struct HeapObject {
    pub type_id: u32,
    pub fields: Vec<Value>,
}

/// Maximum live managed-heap objects in one `VmState` (fail-closed).
pub const MAX_HEAP_OBJECTS: usize = 100_000;
/// Maximum total field bytes across the managed heap (fail-closed).
pub const MAX_HEAP_BYTES: usize = 16 << 20;
/// Maximum captures in one closure value (fail-closed).
pub const MAX_CLOSURE_CAPTURES: usize = 256;
/// Maximum elements a `SortList`/`GroupList` may process (fail-closed),
/// matching the existing range/list materialization bound.
pub const MAX_SORT_GROUP_ITEMS: usize = 100_000;

// Group keys borrow distinct list positions. Identity supplies reflexivity
// for NaN while two separately encountered NaNs remain distinct groups.
struct GroupKey<'a>(&'a Value);
impl PartialEq for GroupKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0) || self.0 == other.0
    }
}
impl Eq for GroupKey<'_> {}
impl std::hash::Hash for GroupKey<'_> {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        std::mem::discriminant(self.0).hash(h);
        match self.0 {
            Value::Bool(v) => v.hash(h),
            Value::I32(v) => v.hash(h),
            Value::I64(v) => v.hash(h),
            Value::F64(v) => {
                if *v == 0.0 {
                    0u64.hash(h)
                } else {
                    v.to_bits().hash(h)
                }
            }
            Value::String(v) => v.hash(h),
            Value::Bytes(v) => v.hash(h),
            Value::Object { type_id, id } => (type_id, id).hash(h),
            Value::Optional(payload) => payload.as_deref().map(GroupKey).hash(h),
            Value::Enum {
                type_id,
                variant,
                payload,
            } => (type_id, variant, payload.as_deref().map(GroupKey)).hash(h),
            Value::Record { fields, .. }
            | Value::List(fields)
            | Value::Closure {
                captures: fields, ..
            } => {
                if let Value::Record { type_id, .. } = self.0 {
                    type_id.hash(h)
                }
                if let Value::Closure { function, .. } = self.0 {
                    function.hash(h)
                }
                fields.len().hash(h);
                for field in fields {
                    GroupKey(field).hash(h)
                }
            }
        }
    }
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
            Self::Optional(inner) => RegisterType::Optional(Box::new(
                inner
                    .as_ref()
                    .map_or(RegisterType::Bool, |value| value.register_type()),
            )),
            Self::Object { type_id, .. } => RegisterType::Object(*type_id),
            Self::Closure { function, .. } => RegisterType::Closure(*function),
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
            // A nil optional carries no inner type; a present one must
            // match the declared inner type (recursively, so nested
            // optionals and empty lists inside behave identically).
            (Self::Optional(None), RegisterType::Optional(_)) => true,
            (Self::Optional(Some(inner)), RegisterType::Optional(expected_inner)) => {
                inner.matches_register_type(expected_inner)
            }
            (Self::Optional(_), _) => false,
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
            Self::Optional(inner) => inner
                .as_ref()
                .map_or(8, |value| 8usize.saturating_add(value.byte_len())),
            // Handles are small; the referenced heap object's field
            // bytes are accounted by the heap store itself.
            Self::Object { .. } => 16,
            Self::Closure { captures, .. } => captures.iter().fold(
                8usize.saturating_add(captures.len().saturating_mul(8)),
                |total, cap| total.saturating_add(cap.byte_len()),
            ),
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
            Constant::Optional(payload) => payload.as_ref().map_or(8, |payload| {
                8usize.saturating_add(Self::constant_byte_len(payload))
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
            Constant::Optional(payload) => Self::Optional(
                payload
                    .as_ref()
                    .map(|payload| Box::new(Self::from_constant(payload))),
            ),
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
#[derive(Clone, Debug, PartialEq)]
pub struct VmState {
    values: std::sync::Arc<BTreeMap<StateIdentity, Value>>,
    /// Managed heap (ABI 10): live objects keyed by handle identity.
    /// Part of the transactional state clone, so rolled-back executions
    /// never leak allocations into the committed store.
    heap: std::sync::Arc<BTreeMap<u64, HeapObject>>,
    /// Running total of heap field bytes (kept in sync on every
    /// allocation, field write, reclamation, and snapshot restore).
    heap_bytes: usize,
    /// Next handle identity to mint; monotonic, never reused while this
    /// store lives (snapshot restore resumes above the largest seen).
    next_heap_id: u64,
}

impl Default for VmState {
    fn default() -> Self {
        Self {
            values: Default::default(),
            heap: Default::default(),
            heap_bytes: 0,
            next_heap_id: 1,
        }
    }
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
        std::sync::Arc::make_mut(&mut self.values).insert(identity, value);
    }
    pub fn remove(&mut self, identity: &StateIdentity) -> Option<Value> {
        std::sync::Arc::make_mut(&mut self.values).remove(identity)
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

    /// Look up one live managed-heap object by handle identity. This is
    /// the API surface a future FFI/plugin-handle exposure should build
    /// on: handles are plain `(type_id, id)` identities, never pointers.
    pub fn heap_object(&self, id: u64) -> Option<&HeapObject> {
        self.heap.get(&id)
    }

    /// Number of live managed-heap objects.
    pub fn heap_len(&self) -> usize {
        self.heap.len()
    }

    /// Total field bytes held by the managed heap.
    pub fn heap_bytes(&self) -> usize {
        self.heap_bytes
    }

    /// Mark-and-sweep reclamation (ABI 10): every object reachable from
    /// a state-slot value (transitively through heap-object fields,
    /// lists, records, enums, optionals, and closure captures) survives;
    /// everything else is reclaimed and its bytes released. Called at
    /// successful transaction boundaries (`execute` completion and
    /// async completion — never while a continuation is suspended, so
    /// handles held only in suspended registers stay live by virtue of
    /// the caller retaining the same store).
    pub fn collect_garbage(&mut self) {
        if self.heap.is_empty() {
            return;
        }
        let mut live = BTreeSet::new();
        // Keep only pending siblings, not the whole frontier. A chain of
        // single fields needs no traversal stack.
        let mut siblings: Vec<std::slice::Iter<'_, Value>> = Vec::new();
        for root in self.values.values() {
            let mut current = Some(root);
            while let Some(value) = current.take().or_else(|| {
                while let Some(sibling_iter) = siblings.last_mut() {
                    if let Some(sibling) = sibling_iter.next() {
                        return Some(sibling);
                    }
                    siblings.pop();
                }
                None
            }) {
                let children: &[Value] = match value {
                    Value::Object { id, .. } => {
                        if live.insert(*id)
                            && let Some(object) = self.heap.get(id)
                        {
                            &object.fields
                        } else {
                            &[]
                        }
                    }
                    Value::List(items) => items,
                    Value::Record { fields, .. } => fields,
                    Value::Enum {
                        payload: Some(inner),
                        ..
                    }
                    | Value::Optional(Some(inner)) => std::slice::from_ref(inner.as_ref()),
                    Value::Closure { captures, .. } => captures,
                    _ => &[],
                };
                if let Some((first, rest)) = children.split_first() {
                    current = Some(first);
                    if !rest.is_empty() {
                        siblings.push(rest.iter());
                    }
                }
            }
        }
        let mut reclaimed_bytes = 0usize;
        if self.heap.keys().all(|id| live.contains(id)) {
            return;
        }
        std::sync::Arc::make_mut(&mut self.heap).retain(|id, object| {
            if live.contains(id) {
                true
            } else {
                reclaimed_bytes = reclaimed_bytes
                    .saturating_add(object.fields.iter().map(Value::byte_len).sum::<usize>());
                false
            }
        });
        self.heap_bytes = self.heap_bytes.saturating_sub(reclaimed_bytes);
    }

    /// Insert (or adopt, on snapshot restore) one heap object under an
    /// explicit identity. Returns `false` when the identity is already
    /// present (snapshot aliasing: the first encoding wins). Crate-only:
    /// allocation through bytecode mints fresh identities instead.
    /// Raw heap map for the snapshot codec (same crate only).
    pub(crate) fn heap_map(&self) -> &BTreeMap<u64, HeapObject> {
        &self.heap
    }

    pub(crate) fn heap_adopt(&mut self, id: u64, object: HeapObject) -> bool {
        if id == 0 || self.heap.contains_key(&id) {
            return false;
        }
        self.heap_bytes = self
            .heap_bytes
            .saturating_add(object.fields.iter().map(Value::byte_len).sum::<usize>());
        std::sync::Arc::make_mut(&mut self.heap).insert(id, object);
        if id >= self.next_heap_id {
            self.next_heap_id = id.saturating_add(1).max(1);
        }
        true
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
            max_steps: u64::MAX,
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

/// One catch handler in a frame: `(catch pc, error register)`.
pub type TryHandler = (usize, Register);

/// Typed host failure delivered to the nearest `EnterTry` handler.
/// `Message` is the legacy string channel (deliverable to String-typed
/// catch registers); `Typed` carries a payload value whose register
/// type must match the handler's error register (plugin error enums).
#[derive(Clone, Debug)]
pub enum HostFailure {
    Message(String),
    Typed(Value),
}

impl HostFailure {
    pub fn message(&self) -> String {
        match self {
            HostFailure::Message(message) => message.clone(),
            HostFailure::Typed(value) => format!("typed host failure: {value:?}"),
        }
    }

    /// Coerce this failure into a payload for a handler whose error
    /// register has type `expected`, when the channel shape allows it.
    fn into_payload(self, expected: &RegisterType) -> Option<Value> {
        match self {
            HostFailure::Typed(value) => Some(value),
            HostFailure::Message(message) => match expected {
                RegisterType::String => Some(Value::String(message)),
                _ => None,
            },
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

    /// Typed-failure variant of [`CapabilityHost::invoke`]; the default
    /// maps the legacy string channel onto [`HostFailure::Message`].
    fn invoke_typed(
        &mut self,
        capability: &CapabilityDescriptor,
        arguments: &[Value],
    ) -> Result<Option<Value>, HostFailure> {
        self.invoke(capability, arguments)
            .map_err(HostFailure::Message)
    }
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
    /// Live `EnterTry` handlers at suspension; they persist across the
    /// suspension so a throw in the resumed callee (or a host failure
    /// delivered on resume) unwinds into this frame's catch block.
    handlers: Vec<TryHandler>,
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
    /// Live `EnterTry` handlers of the suspended frame; they survive
    /// suspension so resume-time failures and post-resume throws unwind
    /// into the catch block.
    handlers: Vec<TryHandler>,
}

/// A spawned task retained in the VM spawn registry (ABI 8 `SpawnTask`):
/// the host drives it with [`VerifiedProgram::take_spawned`] /
/// [`VerifiedProgram::resume_spawned`] and cancels it with
/// [`VerifiedProgram::cancel_spawned`] or the `CancelTask` opcode.
pub struct SpawnedTask {
    pub handle: u64,
    pub effect: AsyncEffect,
    /// Whether this spawn was launched on the background executor
    /// (`SpawnTaskBackground`); hosts may drive its continuations
    /// off the main executor.
    pub background: bool,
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
    background: bool,
}

struct PendingSpawn {
    handle: u64,
    frame: SuspendedFrame,
    background: bool,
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
    /// ABI 10: `UnwrapOptional` executed on a nil optional.
    OptionalUnwrapNone,
    /// ABI 10: managed-heap object/byte caps exceeded (fail-closed).
    HeapLimitExceeded,
    /// ABI 10: a heap handle whose object no longer exists (dangling).
    DanglingObject(u64),
}

#[derive(Clone, Debug)]
struct Signature {
    arguments: Option<Vec<RegisterType>>,
    result: Option<RegisterType>,
}

// Floating-point equality conflates signed zero. Compare payload bits even inside aggregates.
fn same_constant(a: &Constant, b: &Constant) -> bool {
    match (a, b) {
        (Constant::F64(x), Constant::F64(y)) => x.to_bits() == y.to_bits(),
        (Constant::List(x), Constant::List(y))
        | (Constant::Record { fields: x, .. }, Constant::Record { fields: y, .. })
            if std::mem::discriminant(a) == std::mem::discriminant(b) =>
        {
            if let (Constant::Record { type_id: l, .. }, Constant::Record { type_id: r, .. }) =
                (a, b)
                && l != r
            {
                return false;
            }
            x.len() == y.len() && x.iter().zip(y).all(|(l, r)| same_constant(l, r))
        }
        (Constant::Optional(Some(x)), Constant::Optional(Some(y))) => same_constant(x, y),
        (
            Constant::Enum {
                type_id: l,
                variant: i,
                payload: Some(x),
            },
            Constant::Enum {
                type_id: r,
                variant: j,
                payload: Some(y),
            },
        ) => l == r && i == j && same_constant(x, y),
        _ => a == b,
    }
}

pub struct VerifiedProgram {
    native: Option<Box<native::NativeDispatch>>,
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
    // Immutable instruction positions only; host signatures are transaction-local.
    host_call_sites: BTreeMap<FunctionId, Vec<usize>>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExecutionEffects<'a> {
    Normal,
    Materialize(&'a BTreeMap<FunctionId, (usize, StateId)>),
}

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
    effects: ExecutionEffects<'a>,
}

impl<H: CapabilityHost> ExecutionContext<'_, H> {
    fn require_effects(&self) -> Result<(), VmError> {
        if self.effects != ExecutionEffects::Normal {
            // Do not surface this as a host exception that bytecode can catch.
            return Err(VmError::InvalidProgram(
                "effects are unavailable during state-only execution".into(),
            ));
        }
        Ok(())
    }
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
    /// Live `EnterTry` handlers of this frame at suspension.
    handlers: Vec<TryHandler>,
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
            }
            | Instruction::SpawnTaskBackground {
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
            verify_aggregate_instruction(function, instruction, types, functions, async_entries)?;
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
        Self::verify_with_native_functions(program, limits, &[])
    }

    /// Verify normally and bind only compatible, trusted AOT implementations.
    /// Forked programs inherit the host registry, not its resolved bindings.
    pub fn verify_with_native_functions(
        program: PortableProgram,
        limits: VmLimits,
        registry: &[NativeFunction],
    ) -> Result<Self, VmError> {
        program
            .validate()
            .map_err(|error| VmError::InvalidProgram(error.to_string()))?;
        let native = (!registry.is_empty())
            .then(|| Box::new(native::NativeDispatch::bind(&program, registry.into())));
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
        let mut host_call_sites = BTreeMap::<FunctionId, Vec<usize>>::new();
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
            for (pc, instruction) in function.instructions.iter().enumerate() {
                match instruction {
                    Instruction::CallHost { .. } | Instruction::CallHostAsync { .. } => {
                        host_call_sites.entry(function.id).or_default().push(pc);
                    }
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
            native,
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
            host_call_sites,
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
    /// retain the candidate can use `verify_fork_ref_with_host` to borrow
    /// it and share unchanged immutable sections with the active generation.
    pub fn verify_fork(
        previous: &VerifiedProgram,
        program: PortableProgram,
        limits: VmLimits,
    ) -> Result<Self, VmError> {
        Self::verify_fork_ref(previous, &program, limits)
    }

    fn verify_fork_ref(
        previous: &Self,
        program: &PortableProgram,
        limits: VmLimits,
    ) -> Result<Self, VmError> {
        program
            .validate()
            .map_err(|error| VmError::InvalidProgram(error.to_string()))?;
        let capabilities = if previous.capabilities.len() == program.capabilities.len()
            && program
                .capabilities
                .iter()
                .all(|cap| previous.capabilities.get(&cap.id) == Some(cap))
        {
            previous.capabilities.clone()
        } else {
            std::sync::Arc::new(
                program
                    .capabilities
                    .iter()
                    .map(|cap| (cap.id, cap.clone()))
                    .collect(),
            )
        };
        let pool = &program.types_and_constants;
        let types = if previous.types.len() == pool.types.len()
            && pool
                .types
                .iter()
                .all(|ty| previous.types.get(&ty.id) == Some(&ty.kind))
        {
            previous.types.clone()
        } else {
            std::sync::Arc::new(
                pool.types
                    .iter()
                    .map(|ty| (ty.id, ty.kind.clone()))
                    .collect(),
            )
        };
        let reuse_analyses = previous.limits == limits;
        let mut functions = BTreeMap::new();
        let mut reused: BTreeSet<FunctionId> = BTreeSet::new();
        let mut direct_async = BTreeSet::new();
        let mut called_by_call: BTreeSet<FunctionId> = BTreeSet::new();
        let mut callers: BTreeMap<FunctionId, Vec<FunctionId>> = BTreeMap::new();
        for function in &program.functions {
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
                    Some(previous_body) if previous_body.as_ref() == function => {
                        reused.insert(function_id);
                        std::sync::Arc::clone(previous_body)
                    }
                    _ => std::sync::Arc::new(function.clone()),
                }
            } else {
                std::sync::Arc::new(function.clone())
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
        let mut host_call_sites = BTreeMap::<FunctionId, Vec<usize>>::new();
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
            for (pc, instruction) in function.instructions.iter().enumerate() {
                match instruction {
                    Instruction::CallHost { .. } | Instruction::CallHostAsync { .. } => {
                        host_call_sites.entry(function.id).or_default().push(pc);
                    }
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
            native: previous
                .native
                .as_ref()
                .map(|native| Box::new(native.rebind(program))),
            instance_id,
            functions,
            async_entries,
            function_arities,
            function_results,
            constants: if previous.constants.len() == pool.constants.len()
                && previous
                    .constants
                    .iter()
                    .zip(&pool.constants)
                    .all(|(a, b)| same_constant(a, b))
            {
                previous.constants.clone()
            } else {
                std::sync::Arc::new(pool.constants.clone())
            },
            capabilities,
            state_types,
            state_identities,
            state_fingerprints,
            state_initializers,
            required_state_ids,
            host_call_sites,
            types,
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
        Self::verify_fork_ref_with_host(previous, &program, limits, host)
    }

    /// Borrow the retained program so unchanged sections never need a deep copy.
    pub fn verify_fork_ref_with_host(
        previous: &Self,
        program: &PortableProgram,
        limits: VmLimits,
        host: &impl CapabilityHost,
    ) -> Result<Self, VmError> {
        let verified = Self::verify_fork_ref(previous, program, limits)?;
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
        for (function_id, call_sites) in &self.host_call_sites {
            let function = self
                .functions
                .get(function_id)
                .ok_or(VmError::UnknownFunction(*function_id))?;
            for &pc in call_sites {
                let instruction = &function.instructions[pc];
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
                    _ => unreachable!("verified host call index"),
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
        let mut meter = Meter::new(self.limits);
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
            effects: ExecutionEffects::Normal,
        };
        let value = self.run_function(entry, arguments, &mut context)?;
        let spawned = std::mem::take(&mut context.spawned);
        let cancelled = std::mem::take(&mut context.cancelled);
        drop(context);
        self.check_state(&working_state)?;
        // ABI 10 generation boundary: objects unreachable from state
        // after this commit are reclaimed before the store is handed back.
        working_state.collect_garbage();
        self.commit_spawned(spawned, cancelled);
        *state = working_state;
        Ok(value)
    }

    /// Runs synchronous bytecode entries as one private state transaction.
    ///
    /// The host provides verified signatures only. Native callbacks, host
    /// invocation, and task operations do not run, including through nested
    /// calls. If any entry fails, including budget exhaustion, the caller's
    /// state is unchanged. Listed materializers (including called
    /// dependencies) may write only at their terminal StoreState; other
    /// callees may not write state. Heap field mutation is disallowed.
    /// This does not classify legacy slot metadata as derived by itself.
    pub fn execute_state_only_batch(
        &self,
        entries: &[FunctionId],
        state: &mut VmState,
        host: &mut impl CapabilityHost,
    ) -> Result<(), VmError> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut targets = BTreeMap::new();
        for &id in entries {
            if self.async_entries.contains(&id) {
                return Err(VmError::UnsupportedAsyncCall);
            }
            let function = self
                .functions
                .get(&id)
                .ok_or(VmError::UnknownFunction(id))?;
            self.validate_entry_arguments(id, &[], function)?;
            let [
                ..,
                Instruction::StoreState { state: slot, .. },
                Instruction::Return { value: None },
            ] = function.instructions.as_slice()
            else {
                return Err(VmError::InvalidProgram(
                    "invalid materialization entry".into(),
                ));
            };
            if targets
                .insert(id, (function.instructions.len() - 2, *slot))
                .is_some()
            {
                return Err(VmError::InvalidProgram(
                    "duplicate materialization entry".into(),
                ));
            }
        }
        let signatures = self.collect_capability_signatures(host)?;
        let mut working = self.begin_state_transaction(state)?;
        let mut meter = Meter::new(self.limits);
        let mut frames = 0;
        let mut context = ExecutionContext {
            state: &mut working,
            state_identities: &self.state_identities,
            host,
            host_signatures: &signatures,
            capabilities: &self.capabilities,
            meter: &mut meter,
            frames: &mut frames,
            spawned: Vec::new(),
            cancelled: Vec::new(),
            effects: ExecutionEffects::Materialize(&targets),
        };
        for &id in entries {
            self.run_function(id, &[], &mut context)?;
        }
        debug_assert!(context.spawned.is_empty() && context.cancelled.is_empty());
        drop(context);
        self.check_state(&working)?;
        working.collect_garbage();
        *state = working;
        Ok(())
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
        let mut meter = Meter::new(self.limits);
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
            effects: ExecutionEffects::Normal,
        };
        let outcome =
            self.run_frame_from(entry, 0, registers, true, 1, Vec::new(), &mut context)?;
        let spawned = std::mem::take(&mut context.spawned);
        let cancelled = std::mem::take(&mut context.cancelled);
        drop(context);
        let outcome = self.commit_async_outcome(entry, outcome, working_state, state)?;
        self.commit_spawned(spawned, cancelled);
        Ok(outcome)
    }

    /// Consume one pending continuation with a host completion and run the
    /// next transaction until it completes or yields another typed effect.
    /// A host failure terminates the task without committing resumed writes,
    /// unless a live `EnterTry` handler accepts the failure payload, in
    /// which case execution resumes in its catch block.
    pub fn resume_async(
        &self,
        task: AsyncTask,
        request_id: u64,
        result: Result<Option<Value>, String>,
        state: &mut VmState,
        host: &mut impl CapabilityHost,
    ) -> Result<AsyncOutcome, VmError> {
        self.resume_async_typed(
            task,
            request_id,
            result.map_err(HostFailure::Message),
            state,
            host,
        )
    }

    /// Typed-failure variant of [`VerifiedProgram::resume_async`]: a
    /// [`HostFailure::Typed`] payload is delivered to the suspended
    /// frame's nearest handler (handlers persist across suspension); with
    /// no accepting handler it surfaces as [`VmError::Thrown`].
    pub fn resume_async_typed(
        &self,
        task: AsyncTask,
        request_id: u64,
        result: Result<Option<Value>, HostFailure>,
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
        if let Ok(Some(value)) = &result {
            self.check_value(value)?;
        }

        let mut working_state = self.begin_state_transaction(state)?;
        let mut registers = task.registers;
        let mut handlers = task.handlers;
        let mut start_pc = task.resume_pc;
        let mut pending_throw = None;
        match result {
            Ok(result) => {
                if !option_matches_register_type(result.as_ref(), task.result_type.as_ref()) {
                    return Err(VmError::UnsupportedCapability(task.capability));
                }
                if let Some(dst) = task.result_dst {
                    let value = result.ok_or(VmError::UnsupportedCapability(task.capability))?;
                    self.write_register(task.entry, dst, value, function, &mut registers)?;
                } else if result.is_some() {
                    return Err(VmError::UnsupportedCapability(task.capability));
                }
            }
            Err(failure) => {
                // Suspension failure/cancel delivers to the nearest live
                // handler; handlers persisted across the suspension in
                // the task. Unaccepted typed payloads surface as Thrown.
                let expected = handlers
                    .last()
                    .and_then(|(_, dst)| function.registers.get(dst.0 as usize))
                    .cloned()
                    .unwrap_or(RegisterType::String);
                let was_typed = matches!(failure, HostFailure::Typed(_));
                let message = failure.message();
                let Some(payload) = failure.into_payload(&expected) else {
                    return Err(VmError::HostFailure(message));
                };
                match self.deliver_to_handler(
                    task.entry,
                    function,
                    &mut registers,
                    &mut handlers,
                    &payload,
                )? {
                    Some(catch_target) => start_pc = catch_target,
                    None if was_typed => pending_throw = Some(payload),
                    None => return Err(VmError::HostFailure(message)),
                }
            }
        }
        let mut meter = Meter::new(self.limits);
        let mut frames = 0;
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
            effects: ExecutionEffects::Normal,
        };
        // ABI 8 call-stack resume: run the top frame; when it completes
        // and caller frames remain, deliver its return value into the
        // immediate caller's result register and continue there. A new
        // suspension re-attaches the remaining caller queue below the
        // suspending frame's own callers.
        let mut below = task.callers.into_iter();
        let mut current_function = task.entry;
        let mut current_pc = start_pc;
        let mut current_registers = registers;
        let mut current_handlers = handlers;
        let outcome = loop {
            // Suspended callers still occupy logical call-depth slots.
            // Recompute after completing or unwinding a frame.
            *context.frames = below
                .len()
                .checked_add(1)
                .ok_or(VmError::CallDepthExceeded)?;
            if *context.frames > self.limits.max_call_depth {
                return Err(VmError::CallDepthExceeded);
            }
            // A typed error from the host at the suspension point uses
            // the same caller stack as a throw from resumed bytecode.
            let execution = if let Some(payload) = pending_throw.take() {
                Err(VmError::Thrown(payload))
            } else {
                self.run_frame_from(
                    current_function,
                    current_pc,
                    std::mem::take(&mut current_registers),
                    true,
                    task.next_request_id,
                    std::mem::take(&mut current_handlers),
                    &mut context,
                )
            };
            match execution {
                Ok(FrameOutcome::Pending(mut frame)) => {
                    frame.callers.extend(below);
                    break FrameOutcome::Pending(frame);
                }
                Ok(FrameOutcome::Complete(value)) => {
                    let Some(caller) = below.next() else {
                        break FrameOutcome::Complete(value);
                    };
                    let caller_body = self
                        .functions
                        .get(&caller.function)
                        .ok_or(VmError::UnknownFunction(caller.function))?;
                    let caller_handlers = caller.handlers;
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
                    current_handlers = caller_handlers;
                }
                Err(VmError::Thrown(payload)) => {
                    // Unwind through suspended caller frames: the first
                    // caller with a live handler (handlers persisted
                    // across the suspension) catches the payload. With
                    // none, the throw surfaces as a VM error — never a
                    // panic — and resumed writes stay uncommitted.
                    let mut delivered = false;
                    for caller in below.by_ref() {
                        let caller_body = self
                            .functions
                            .get(&caller.function)
                            .ok_or(VmError::UnknownFunction(caller.function))?;
                        let mut caller_handlers = caller.handlers;
                        let mut caller_registers = caller.registers;
                        if let Some(catch_target) = self.deliver_to_handler(
                            caller.function,
                            caller_body,
                            &mut caller_registers,
                            &mut caller_handlers,
                            &payload,
                        )? {
                            current_function = caller.function;
                            current_pc = catch_target;
                            current_registers = caller_registers;
                            current_handlers = caller_handlers;
                            delivered = true;
                            break;
                        }
                    }
                    if !delivered {
                        return Err(VmError::Thrown(payload));
                    }
                }
                Err(error) => return Err(error),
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
            handlers: frame.handlers,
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
                registry.insert(
                    pending.handle,
                    StoredSpawn {
                        task,
                        effect,
                        background: pending.background,
                    },
                );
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
            background: stored.background,
            task: stored.task,
        })
    }

    /// Take one live spawned continuation's parts (task, pending
    /// effect, background flag) for host registries that track
    /// continuations themselves (the FFI effect queue).
    pub fn take_spawned_parts(&self, handle: u64) -> Option<(AsyncTask, AsyncEffect, bool)> {
        let mut registry = self
            .spawn_registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry
            .remove(&handle)
            .map(|stored| (stored.task, stored.effect, stored.background))
    }

    /// Peek a live spawned continuation's pending effect and
    /// executor without taking it (hosts decide serviceability
    /// before committing to resume).
    pub fn peek_spawned(&self, handle: u64) -> Option<(AsyncEffect, bool)> {
        let registry = self
            .spawn_registry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry
            .get(&handle)
            .map(|stored| (stored.effect.clone(), stored.background))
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
        self.resume_spawned_typed(
            spawned,
            request_id,
            result.map_err(HostFailure::Message),
            state,
            host,
        )
    }

    /// Typed-failure variant of [`VerifiedProgram::resume_spawned`].
    pub fn resume_spawned_typed(
        &self,
        spawned: SpawnedTask,
        request_id: u64,
        result: Result<Option<Value>, HostFailure>,
        state: &mut VmState,
        host: &mut impl CapabilityHost,
    ) -> Result<SpawnedOutcome, VmError> {
        let SpawnedTask {
            handle,
            effect,
            background,
            task,
        } = spawned;
        if request_id != effect.request_id {
            return Err(VmError::AsyncRequestMismatch {
                expected: effect.request_id,
                actual: request_id,
            });
        }
        match self.resume_async_typed(task, request_id, result, state, host)? {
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
                        background,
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
                // ABI 10 generation boundary (see `execute`); the
                // Pending arm below deliberately does not collect,
                // since suspended registers may hold the only handles.
                let mut working_state = working_state;
                working_state.collect_garbage();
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
        // Persisted catch handlers: bounded count, in-range targets.
        if frame.handlers.len() > 64 {
            return Err(VmError::ContinuationLimitExceeded);
        }
        for (catch_target, error_dst) in &frame.handlers {
            if *catch_target >= function.instructions.len()
                || error_dst.0 as usize >= function.registers.len()
            {
                return Err(VmError::ContinuationLimitExceeded);
            }
        }
        frame_bytes = frame_bytes
            .checked_add(
                frame
                    .handlers
                    .len()
                    .checked_mul(std::mem::size_of::<TryHandler>())
                    .ok_or(VmError::ContinuationLimitExceeded)?,
            )
            .ok_or(VmError::ContinuationLimitExceeded)?;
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
        if frame.callers.len() >= self.limits.max_call_depth {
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
            if caller.handlers.len() > 64 {
                return Err(VmError::ContinuationLimitExceeded);
            }
            for (catch_target, error_dst) in &caller.handlers {
                if *catch_target >= caller_body.instructions.len()
                    || error_dst.0 as usize >= caller_body.registers.len()
                {
                    return Err(VmError::ContinuationLimitExceeded);
                }
            }
            frame_bytes = frame_bytes
                .checked_add(
                    caller
                        .handlers
                        .len()
                        .checked_mul(std::mem::size_of::<TryHandler>())
                        .ok_or(VmError::ContinuationLimitExceeded)?,
                )
                .ok_or(VmError::ContinuationLimitExceeded)?;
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
        // Keep suspension request IDs observable by the host identical.
        // Async ancestry also permits nested calls to consume request IDs,
        // so only shortcut frames entered synchronously.
        if context.effects == ExecutionEffects::Normal
            && !allow_suspension
            && self.native.is_some()
            && let Some(value) = self.try_native(id, function, arguments, context)
        {
            return Ok(FrameOutcome::Complete(Some(value)));
        }
        let registers = self.make_registers(id, arguments, function)?;
        let request_id = if allow_suspension {
            context.require_effects()?;
            self.next_spawn_request_id.fetch_add(1, Ordering::Relaxed)
        } else {
            0
        };
        self.run_frame_from(
            id,
            0,
            registers,
            allow_suspension,
            request_id,
            Vec::new(),
            context,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_frame_from(
        &self,
        id: FunctionId,
        start_pc: usize,
        mut registers: Vec<Option<Value>>,
        allow_suspension: bool,
        request_id: u64,
        initial_handlers: Vec<TryHandler>,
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
        let materialization_target = match context.effects {
            ExecutionEffects::Normal => None,
            ExecutionEffects::Materialize(targets) => targets.get(&id).copied(),
        };
        let mut materialized = false;
        // Catch-handler stack for this frame (innermost last). Handlers
        // persist across suspension: they ride in `SuspendedFrame` /
        // `CallerFrame` / `AsyncTask` and are restored here on resume.
        let mut handlers: Vec<TryHandler> = initial_handlers;
        // Cache one accumulator without allocating a side table per frame.
        // Calls and throws can also assign a catch register implicitly.
        let mut accumulator: Option<(Register, usize)> = None;
        while let Some(instruction) = function.instructions.get(pc) {
            context.meter.tick()?;
            if let Some((cached, _)) = accumulator {
                match instruction {
                    Instruction::ListAppend { dst, list, .. } if dst == list => {}
                    Instruction::Throw { .. }
                    | Instruction::Call { .. }
                    | Instruction::CallClosure { .. }
                    | Instruction::CallHost { .. }
                    | Instruction::CallHostAsync { .. } => accumulator = None,
                    _ => for_each_written_register(instruction, |written| {
                        if written == cached {
                            accumulator = None;
                        }
                    }),
                }
            }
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
                    if matches!(context.effects, ExecutionEffects::Materialize(_))
                        && materialization_target != Some((pc, *state_id))
                    {
                        return Err(VmError::InvalidProgram(
                            "materialization wrote outside its destination".into(),
                        ));
                    }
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
                    materialized = materialization_target.is_some();
                }
                // Integer arithmetic wraps at the declared width,
                // matching the language guide and both AOT backends
                // (Swift `&+`/`&-`/`&*`, Kotlin wrapping operators).
                Instruction::AddI32 { dst, lhs, rhs } => {
                    let a = as_i32(self.read_register(id, *lhs, function, &registers)?)?;
                    let b = as_i32(self.read_register(id, *rhs, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::I32(a.wrapping_add(b)),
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
                        Value::I64(a.wrapping_add(b)),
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
                // ABI 11: pure String methods and display conversions.
                // Semantics mirror the headless oracle in
                // nexa-compiler's testing.rs (`trim`, `to_lowercase`,
                // `to_uppercase`, `split`, `contains`, `starts_with`,
                // `ends_with`); empty split delimiters split into
                // characters.
                Instruction::StringTrim { dst, src }
                | Instruction::StringLowercase { dst, src }
                | Instruction::StringUppercase { dst, src } => {
                    let Value::String(text) =
                        self.read_register(id, *src, function, &registers)?.clone()
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    let transformed = match instruction {
                        Instruction::StringTrim { .. } => text.trim().to_owned(),
                        Instruction::StringLowercase { .. } => text.to_lowercase(),
                        _ => text.to_uppercase(),
                    };
                    self.write_register(
                        id,
                        *dst,
                        Value::String(transformed),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::StringContains { dst, src, needle }
                | Instruction::StringStartsWith {
                    dst,
                    src,
                    prefix: needle,
                }
                | Instruction::StringEndsWith {
                    dst,
                    src,
                    suffix: needle,
                } => {
                    let text = self.read_register(id, *src, function, &registers)?.clone();
                    let needle_value = self
                        .read_register(id, *needle, function, &registers)?
                        .clone();
                    let (Value::String(text), Value::String(needle)) = (text, needle_value) else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    let result = match instruction {
                        Instruction::StringContains { .. } => text.contains(&needle),
                        Instruction::StringStartsWith { .. } => text.starts_with(&needle),
                        _ => text.ends_with(&needle),
                    };
                    self.write_register(id, *dst, Value::Bool(result), function, &mut registers)?;
                }
                Instruction::StringSplit {
                    dst,
                    src,
                    delimiter,
                } => {
                    let text = self.read_register(id, *src, function, &registers)?;
                    let delimiter_value =
                        self.read_register(id, *delimiter, function, &registers)?;
                    let (Value::String(text), Value::String(delimiter)) = (text, delimiter_value)
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    let parts = split_string_values(text, delimiter, self.limits.max_value_bytes)?;
                    self.write_register(id, *dst, Value::List(parts), function, &mut registers)?;
                }
                Instruction::DisplayI32 { dst, src } => {
                    let value = as_i32(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::String(value.to_string()),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::DisplayI64 { dst, src } => {
                    let value = as_i64(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::String(value.to_string()),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::DisplayF64 { dst, src } => {
                    let value = as_f64(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::String(format!("{value:?}")),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::DisplayBool { dst, src } => {
                    let Value::Bool(value) =
                        self.read_register(id, *src, function, &registers)?.clone()
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    self.write_register(
                        id,
                        *dst,
                        Value::String(value.to_string()),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::BytesFromText { dst, src } => {
                    let Value::String(text) =
                        self.read_register(id, *src, function, &registers)?.clone()
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    if text.len() > self.limits.max_value_bytes {
                        return Err(VmError::ValueLimitExceeded);
                    }
                    self.write_register(
                        id,
                        *dst,
                        Value::Bytes(text.into_bytes()),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::BytesFromArray { dst, src } => {
                    let Value::List(items) =
                        self.read_register(id, *src, function, &registers)?.clone()
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    let mut bytes = Vec::with_capacity(items.len());
                    for item in &items {
                        let value = match item {
                            Value::I32(value) => i64::from(*value),
                            Value::I64(value) => *value,
                            _ => {
                                return Err(VmError::RegisterTypeMismatch {
                                    function: id,
                                    register: *src,
                                });
                            }
                        };
                        bytes.push(value as u8);
                    }
                    self.write_register(id, *dst, Value::Bytes(bytes), function, &mut registers)?;
                }
                Instruction::BytesCount { dst, src } => {
                    let Value::Bytes(bytes) =
                        self.read_register(id, *src, function, &registers)?.clone()
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    let count =
                        i32::try_from(bytes.len()).map_err(|_| VmError::ValueLimitExceeded)?;
                    self.write_register(id, *dst, Value::I32(count), function, &mut registers)?;
                }
                // ABI 11: narrow-numeric wraps and UInt64 bit-pattern
                // arithmetic/display. Canonical registers carry narrow
                // values (Int8/16 sign-extended in I32, UInt8/16/32
                // zero-extended in I64, UInt64 as I64 bits, Float32
                // rounded in F64); producers wrap results here so every
                // narrow value is in range at every use site.
                Instruction::WrapI8 { dst, src } => {
                    let value = as_i32(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::I32(i32::from(value as i8)),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::WrapI16 { dst, src } => {
                    let value = as_i32(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::I32(i32::from(value as i16)),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::WrapU8 { dst, src } => {
                    let value = as_i64(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::I64(i64::from(value as u8)),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::WrapU16 { dst, src } => {
                    let value = as_i64(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::I64(i64::from(value as u16)),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::WrapU32 { dst, src } => {
                    let value = as_i64(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::I64(i64::from(value as u32)),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::RoundF32 { dst, src } => {
                    let value = as_f64(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::F64(f64::from(value as f32)),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::WrappingAddI64 { dst, lhs, rhs }
                | Instruction::WrappingSubI64 { dst, lhs, rhs }
                | Instruction::WrappingMulI64 { dst, lhs, rhs } => {
                    let a = as_i64(self.read_register(id, *lhs, function, &registers)?)?;
                    let b = as_i64(self.read_register(id, *rhs, function, &registers)?)?;
                    let result = match instruction {
                        Instruction::WrappingAddI64 { .. } => a.wrapping_add(b),
                        Instruction::WrappingSubI64 { .. } => a.wrapping_sub(b),
                        _ => a.wrapping_mul(b),
                    };
                    self.write_register(id, *dst, Value::I64(result), function, &mut registers)?;
                }
                Instruction::DivU64 { dst, lhs, rhs } | Instruction::RemU64 { dst, lhs, rhs } => {
                    let a = as_i64(self.read_register(id, *lhs, function, &registers)?)? as u64;
                    let b = as_i64(self.read_register(id, *rhs, function, &registers)?)? as u64;
                    if b == 0 {
                        return Err(VmError::DivisionByZero);
                    }
                    let result = if matches!(instruction, Instruction::DivU64 { .. }) {
                        a / b
                    } else {
                        a % b
                    };
                    self.write_register(
                        id,
                        *dst,
                        Value::I64(result as i64),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::DisplayU64 { dst, src } => {
                    let value = as_i64(self.read_register(id, *src, function, &registers)?)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::String((value as u64).to_string()),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::DisplayEnum { dst, src } => {
                    let value = self.read_register(id, *src, function, &registers)?.clone();
                    let Value::Enum {
                        type_id, variant, ..
                    } = value
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    let Some(TypeKind::Enum(variants)) = self.types.get(&type_id) else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    let Some(variant_decl) = variants.get(variant as usize) else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    };
                    self.write_register(
                        id,
                        *dst,
                        Value::String(variant_decl.name.clone()),
                        function,
                        &mut registers,
                    )?;
                }
                // ABI 12: Regex opcodes. Invalid patterns are inert
                // (no match / unchanged text), matching AOT's
                // Regex(pattern:) contract. Match ranges are UTF-16
                // code-unit offsets, per the language guide.
                Instruction::RegexMatches { dst, pattern, text } => {
                    let (pattern, text) =
                        read_regex_operands(id, *pattern, *text, function, &registers, self)?;
                    let result = regex_compile(&pattern).is_some_and(|compiled| {
                        compiled.find(&text).is_some_and(|matched| {
                            matched.start() == 0 && matched.end() == text.len()
                        })
                    });
                    self.write_register(id, *dst, Value::Bool(result), function, &mut registers)?;
                }
                Instruction::RegexFind { dst, pattern, text } => {
                    let (pattern, text) =
                        read_regex_operands(id, *pattern, *text, function, &registers, self)?;
                    let match_type_id = match &function.registers[dst.0 as usize] {
                        RegisterType::Optional(inner) => match &**inner {
                            RegisterType::ValueType(type_id) => Some(*type_id),
                            _ => None,
                        },
                        _ => None,
                    };
                    let value = match (regex_compile(&pattern), match_type_id) {
                        (Some(compiled), Some(type_id)) => compiled
                            .captures(&text)
                            .map(|captures| {
                                regex_match_value(
                                    &self.types,
                                    type_id,
                                    &captures,
                                    &text,
                                    &mut RegexUtf16Offsets::default(),
                                )
                            })
                            .map(|record| Value::Optional(Some(Box::new(record)))),
                        _ => None,
                    };
                    self.write_register(
                        id,
                        *dst,
                        value.unwrap_or(Value::Optional(None)),
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::RegexFindAll { dst, pattern, text } => {
                    let (pattern, text) =
                        read_regex_operands(id, *pattern, *text, function, &registers, self)?;
                    let match_type_id = match &function.registers[dst.0 as usize] {
                        RegisterType::List(element) => match &**element {
                            RegisterType::ValueType(type_id) => Some(*type_id),
                            _ => None,
                        },
                        _ => None,
                    };
                    let items = match (regex_compile(&pattern), match_type_id) {
                        (Some(compiled), Some(type_id)) => {
                            // Group 0 ranges from captures_iter are ordered and non-overlapping.
                            let mut offsets = RegexUtf16Offsets::default();
                            let mut items = Vec::new();
                            for captures in compiled.captures_iter(&text) {
                                if items.len() >= 100_000 {
                                    return Err(VmError::ValueLimitExceeded);
                                }
                                items.push(regex_match_value(
                                    &self.types,
                                    type_id,
                                    &captures,
                                    &text,
                                    &mut offsets,
                                ));
                            }
                            items
                        }
                        _ => Vec::new(),
                    };
                    self.write_register(id, *dst, Value::List(items), function, &mut registers)?;
                }
                Instruction::RegexFindAllStrings { dst, pattern, text } => {
                    let (pattern, text) =
                        read_regex_operands(id, *pattern, *text, function, &registers, self)?;
                    let mut matches = BoundedStringValues::default();
                    if let Some(compiled) = regex_compile(&pattern) {
                        for matched in compiled.find_iter(&text) {
                            matches.push(matched.as_str(), self.limits.max_value_bytes)?;
                        }
                    }
                    let items = matches.items;
                    self.write_register(id, *dst, Value::List(items), function, &mut registers)?;
                }
                Instruction::RegexReplace {
                    dst,
                    pattern,
                    text,
                    replacement,
                } => {
                    let pattern = read_string_register(id, *pattern, function, &registers, self)?;
                    let text = read_string_register(id, *text, function, &registers, self)?;
                    let replacement =
                        read_string_register(id, *replacement, function, &registers, self)?;
                    let replaced = regex_compile(&pattern)
                        .map(|compiled| {
                            compiled
                                .replace_all(&text, replacement.as_str())
                                .into_owned()
                        })
                        .unwrap_or(text);
                    if replaced.len() > self.limits.max_value_bytes {
                        return Err(VmError::ValueLimitExceeded);
                    }
                    self.write_register(
                        id,
                        *dst,
                        Value::String(replaced),
                        function,
                        &mut registers,
                    )?;
                }
                // ABI 12: deterministic shuffle/random driven by the
                // seed register (LCG advance is also returned via the
                // compiler-managed seed slot; these opcodes consume
                // the current seed value only).
                Instruction::ShuffleList { dst, list, seed } => {
                    let seed_value = as_i64(self.read_register(id, *seed, function, &registers)?)?;
                    let Value::List(mut items) =
                        self.read_register(id, *list, function, &registers)?.clone()
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *list,
                        });
                    };
                    let mut state = seed_value as u64;
                    let mut next = move || {
                        state = state
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        state
                    };
                    if items.len() > 1 {
                        for index in (1..items.len()).rev() {
                            let choice = (next() % (index as u64 + 1)) as usize;
                            items.swap(index, choice);
                        }
                    }
                    self.write_register(id, *dst, Value::List(items), function, &mut registers)?;
                }
                Instruction::RandomElement { dst, list, seed } => {
                    let seed_value = as_i64(self.read_register(id, *seed, function, &registers)?)?;
                    let Value::List(items) =
                        self.read_register(id, *list, function, &registers)?.clone()
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *list,
                        });
                    };
                    let value = if items.is_empty() {
                        Value::Optional(None)
                    } else {
                        let next = (seed_value as u64)
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        let choice = (next % items.len() as u64) as usize;
                        Value::Optional(Some(Box::new(items[choice].clone())))
                    };
                    self.write_register(id, *dst, value, function, &mut registers)?;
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
                    let a = self.read_register(id, *lhs, function, &registers)?;
                    let b = self.read_register(id, *rhs, function, &registers)?;
                    let ordering = match (a, b) {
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
                            // Wrap at width (guide/AOT): MIN / -1 wraps
                            // to MIN and MIN % -1 is 0; only division
                            // and remainder by zero fail.
                            let r = match kind {
                                0 => a.wrapping_sub(b),
                                3 => a.wrapping_mul(b),
                                6 => {
                                    if b == 0 {
                                        return Err(VmError::DivisionByZero);
                                    }
                                    a.wrapping_div(b)
                                }
                                _ => {
                                    if b == 0 {
                                        return Err(VmError::DivisionByZero);
                                    }
                                    a.wrapping_rem(b)
                                }
                            };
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
                                1 => a.wrapping_sub(b),
                                4 => a.wrapping_mul(b),
                                7 => {
                                    if b == 0 {
                                        return Err(VmError::DivisionByZero);
                                    }
                                    a.wrapping_div(b)
                                }
                                _ => {
                                    if b == 0 {
                                        return Err(VmError::DivisionByZero);
                                    }
                                    a.wrapping_rem(b)
                                }
                            };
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
                        Err(VmError::Thrown(payload)) => {
                            match self.deliver_to_handler(
                                id,
                                function,
                                &mut registers,
                                &mut handlers,
                                &payload,
                            )? {
                                Some(catch_target) => {
                                    pc = catch_target;
                                    continue;
                                }
                                None => return Err(VmError::Thrown(payload)),
                            }
                        }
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
                                handlers: handlers.clone(),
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
                    context.require_effects()?;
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
                        context.host.invoke_typed(descriptor, &values)
                    }))
                    .map_err(|_| VmError::HostPanicked);
                    let response = match response {
                        Ok(Ok(response)) => response,
                        Ok(Err(failure)) => {
                            // Typed/message host failures unwind to the
                            // innermost handler when the payload shape
                            // matches its error register; a typed payload
                            // with no handler surfaces as `Thrown`.
                            let expected = handlers
                                .last()
                                .and_then(|(_, dst)| function.registers.get(dst.0 as usize))
                                .cloned()
                                .unwrap_or(RegisterType::String);
                            let was_typed = matches!(failure, HostFailure::Typed(_));
                            let message = failure.message();
                            match failure.into_payload(&expected) {
                                Some(payload) => {
                                    match self.deliver_to_handler(
                                        id,
                                        function,
                                        &mut registers,
                                        &mut handlers,
                                        &payload,
                                    )? {
                                        Some(catch_target) => {
                                            pc = catch_target;
                                            continue;
                                        }
                                        None => {
                                            return Err(if was_typed {
                                                VmError::Thrown(payload)
                                            } else {
                                                VmError::HostFailure(message)
                                            });
                                        }
                                    }
                                }
                                None => {
                                    return Err(VmError::HostFailure(message));
                                }
                            }
                        }
                        Err(error) => return Err(error),
                    };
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
                    context.require_effects()?;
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
                        handlers,
                    };
                    self.check_suspended_frame(function, &frame)?;
                    return Ok(FrameOutcome::Pending(frame));
                }
                Instruction::Return { value } => {
                    if materialization_target.is_some() && !materialized {
                        return Err(VmError::InvalidProgram(
                            "materialization returned without storing its destination".into(),
                        ));
                    }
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
                    let values =
                        self.read_composite_registers(id, fields, function, &registers, 0)?;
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
                    let values =
                        self.read_composite_registers(id, items, function, &registers, 0)?;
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
                    let mut unique: Vec<&Value> = Vec::with_capacity(items.len());
                    for item in items {
                        let value = self.read_register(id, *item, function, &registers)?;
                        if !unique.contains(&value) {
                            unique.push(value);
                        }
                    }
                    let values =
                        self.clone_composite_values(unique.len(), 0, unique.into_iter().map(Ok))?;
                    self.write_register(id, *dst, Value::List(values), function, &mut registers)?;
                }
                Instruction::MakeMap { dst, pairs } => {
                    // Preserve insertion order and last-write-wins, but take
                    // ownership only of entries that survive duplicate keys.
                    let mut entries: Vec<&Value> = Vec::with_capacity(pairs.len());
                    for pair in pairs {
                        let value = self.read_register(id, *pair, function, &registers)?;
                        let Value::Record { fields, .. } = value else {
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
                    let values =
                        self.clone_composite_values(entries.len(), 0, entries.into_iter().map(Ok))?;
                    self.write_register(id, *dst, Value::List(values), function, &mut registers)?;
                }
                Instruction::MapGet { dst, map, key } => {
                    let key_value = self.read_register(id, *key, function, &registers)?;
                    let found = match self.read_register(id, *map, function, &registers)? {
                        Value::List(pairs) => pairs.iter().find_map(|pair| match pair {
                            Value::Record { fields, .. }
                                if fields.len() == 2 && &fields[0] == key_value =>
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
                    if dst == list {
                        let mismatch = || VmError::RegisterTypeMismatch {
                            function: id,
                            register: *dst,
                        };
                        let Some(RegisterType::List(element)) =
                            function.registers.get(dst.0 as usize)
                        else {
                            return Err(mismatch());
                        };
                        if !item_value.matches_register_type(element) {
                            return Err(mismatch());
                        }
                        let value = registers
                            .get_mut(dst.0 as usize)
                            .and_then(Option::as_mut)
                            .ok_or(VmError::RegisterUninitialized {
                                function: id,
                                register: *dst,
                            })?;
                        let bytes = match accumulator {
                            Some((cached, bytes)) if cached == *dst => bytes,
                            _ => value.byte_len(),
                        }
                        .saturating_add(8)
                        .saturating_add(item_value.byte_len());
                        let Value::List(items) = value else {
                            return Err(mismatch());
                        };
                        if items.len() >= 100_000 || bytes > self.limits.max_value_bytes {
                            return Err(VmError::ValueLimitExceeded);
                        }
                        items.push(item_value);
                        accumulator = Some((*dst, bytes));
                        pc += 1;
                        continue;
                    }
                    let source = self.read_register(id, *list, function, &registers)?.clone();
                    let mut items = match source {
                        Value::List(items) => items,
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
                    match self.deliver_to_handler(
                        id,
                        function,
                        &mut registers,
                        &mut handlers,
                        &payload,
                    )? {
                        Some(catch_target) => {
                            pc = catch_target;
                            continue;
                        }
                        None => return Err(VmError::Thrown(payload)),
                    }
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
                }
                | Instruction::SpawnTaskBackground {
                    dst,
                    function: callee,
                    args,
                } => {
                    context.require_effects()?;
                    let background = matches!(instruction, Instruction::SpawnTaskBackground { .. });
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
                            context.spawned.push(PendingSpawn {
                                handle,
                                frame,
                                background,
                            });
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
                    context.require_effects()?;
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
                // ABI 10 optional instructions.
                Instruction::MakeOptional { dst, src } => {
                    let wrapped = match src {
                        Some(src) => {
                            let value = self.read_register(id, *src, function, &registers)?.clone();
                            Value::Optional(Some(Box::new(value)))
                        }
                        None => Value::Optional(None),
                    };
                    self.write_register(id, *dst, wrapped, function, &mut registers)?;
                }
                Instruction::UnwrapOptional { dst, src } => {
                    let value = match self.read_register(id, *src, function, &registers)? {
                        Value::Optional(Some(inner)) => (**inner).clone(),
                        Value::Optional(None) => return Err(VmError::OptionalUnwrapNone),
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *src,
                            });
                        }
                    };
                    self.write_register(id, *dst, value, function, &mut registers)?;
                }
                Instruction::OptionalIsSome { dst, src } => {
                    let present = match self.read_register(id, *src, function, &registers)? {
                        Value::Optional(inner) => inner.is_some(),
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *src,
                            });
                        }
                    };
                    self.write_register(id, *dst, Value::Bool(present), function, &mut registers)?;
                }
                Instruction::SortList { dst, list, keys } => {
                    let items = match self.read_register(id, *list, function, &registers)? {
                        Value::List(items) => items,
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *list,
                            });
                        }
                    };
                    let sort_keys = match self.read_register(id, *keys, function, &registers)? {
                        Value::List(keys) => keys,
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *keys,
                            });
                        }
                    };
                    if items.len() != sort_keys.len() {
                        return Err(VmError::InvalidProgram(
                            "sort keys length does not match list".into(),
                        ));
                    }
                    if items.len() > MAX_SORT_GROUP_ITEMS {
                        return Err(VmError::ValueLimitExceeded);
                    }
                    // Stable ascending order by the same key comparison
                    // the headless oracle uses (String/numeric; NaN and
                    // mixed key types fail closed). Each comparison is
                    // metered so the step cap bounds total sort work.
                    let mut order: Vec<usize> = (0..items.len()).collect();
                    let mut compare_error: Option<VmError> = None;
                    {
                        let meter = &mut *context.meter;
                        order.sort_by(|&left, &right| {
                            if compare_error.is_some() {
                                return std::cmp::Ordering::Equal;
                            }
                            if let Err(error) = meter.tick() {
                                compare_error = Some(error);
                                return std::cmp::Ordering::Equal;
                            }
                            let ordering = match (&sort_keys[left], &sort_keys[right]) {
                                (Value::I32(a), Value::I32(b)) => Some(a.cmp(b)),
                                (Value::I64(a), Value::I64(b)) => Some(a.cmp(b)),
                                (Value::F64(a), Value::F64(b)) => a.partial_cmp(b),
                                (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
                                _ => None,
                            };
                            match ordering {
                                Some(ordering) => ordering,
                                None => {
                                    compare_error = Some(VmError::ComparisonUndefined);
                                    std::cmp::Ordering::Equal
                                }
                            }
                        });
                    }
                    if let Some(error) = compare_error {
                        return Err(error);
                    }
                    let mut sorted = Vec::with_capacity(items.len());
                    for index in order {
                        sorted.push(items[index].clone());
                    }
                    self.write_register(id, *dst, Value::List(sorted), function, &mut registers)?;
                }
                Instruction::GroupList { dst, list, keys } => {
                    let items = match self.read_register(id, *list, function, &registers)? {
                        Value::List(items) => items,
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *list,
                            });
                        }
                    };
                    let group_keys = match self.read_register(id, *keys, function, &registers)? {
                        Value::List(keys) => keys,
                        _ => {
                            return Err(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *keys,
                            });
                        }
                    };
                    if items.len() != group_keys.len() {
                        return Err(VmError::InvalidProgram(
                            "group keys length does not match list".into(),
                        ));
                    }
                    if items.len() > MAX_SORT_GROUP_ITEMS {
                        return Err(VmError::ValueLimitExceeded);
                    }
                    // Borrow keys, allocate each group on first encounter, and
                    // preserve both encounter orders independent of hash order.
                    let mut positions = std::collections::HashMap::with_capacity(items.len());
                    let mut groups: Vec<Vec<Value>> = Vec::new();
                    for (item, key) in items.iter().zip(group_keys) {
                        context.meter.tick()?;
                        let index = *positions.entry(GroupKey(key)).or_insert_with(|| {
                            groups.push(Vec::new());
                            groups.len() - 1
                        });
                        groups[index].push(item.clone());
                    }
                    let grouped = groups.into_iter().map(Value::List).collect();
                    self.write_register(id, *dst, Value::List(grouped), function, &mut registers)?;
                }
                // ABI 10 closure values.
                Instruction::MakeClosure {
                    dst,
                    function: target,
                    captures,
                } => {
                    if captures.len() > MAX_CLOSURE_CAPTURES {
                        return Err(VmError::ValueLimitExceeded);
                    }
                    let values =
                        self.read_composite_registers(id, captures, function, &registers, 8)?;
                    self.write_register(
                        id,
                        *dst,
                        Value::Closure {
                            function: *target,
                            captures: values,
                        },
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::CallClosure { dst, closure, args } => {
                    let (target, mut values) =
                        match self.read_register(id, *closure, function, &registers)? {
                            Value::Closure { function, captures } => (*function, captures.clone()),
                            _ => {
                                return Err(VmError::RegisterTypeMismatch {
                                    function: id,
                                    register: *closure,
                                });
                            }
                        };
                    values.extend(self.read_arguments(id, args, function, &registers)?);
                    // Verifier rejects async-capable targets, so this
                    // call never suspends; thrown payloads unwind to
                    // this frame's handlers exactly like `Call`.
                    match self.run_function_outcome(target, &values, context, allow_suspension) {
                        Err(VmError::Thrown(payload)) => {
                            match self.deliver_to_handler(
                                id,
                                function,
                                &mut registers,
                                &mut handlers,
                                &payload,
                            )? {
                                Some(catch_target) => {
                                    pc = catch_target;
                                    continue;
                                }
                                None => return Err(VmError::Thrown(payload)),
                            }
                        }
                        Err(error) => return Err(error),
                        Ok(FrameOutcome::Complete(returned)) => {
                            if let (Some(dst), Some(value)) = (dst, returned) {
                                self.write_register(id, *dst, value, function, &mut registers)?;
                            } else if dst.is_some() {
                                return Err(VmError::ReturnTypeMismatch(target));
                            }
                        }
                        Ok(FrameOutcome::Pending(_)) => {
                            return Err(VmError::UnsupportedAsyncCall);
                        }
                    }
                }
                // ABI 10 managed-heap objects.
                Instruction::MakeObject { dst, fields } => {
                    let RegisterType::Object(type_id) =
                        function.registers.get(dst.0 as usize).cloned().ok_or(
                            VmError::RegisterTypeMismatch {
                                function: id,
                                register: *dst,
                            },
                        )?
                    else {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *dst,
                        });
                    };
                    if context.state.heap.len() >= MAX_HEAP_OBJECTS {
                        return Err(VmError::HeapLimitExceeded);
                    }
                    let remaining_heap_bytes = MAX_HEAP_BYTES
                        .checked_sub(context.state.heap_bytes)
                        .ok_or(VmError::HeapLimitExceeded)?;
                    let mut values = Vec::new();
                    values
                        .try_reserve_exact(fields.len())
                        .map_err(|_| VmError::HeapLimitExceeded)?;
                    let mut bytes = 0usize;
                    for field in fields {
                        let value = self.read_register(id, *field, function, &registers)?;
                        let size = value.byte_len();
                        if size > self.limits.max_value_bytes {
                            return Err(VmError::ValueLimitExceeded);
                        }
                        bytes = bytes
                            .checked_add(size)
                            .filter(|total| *total <= remaining_heap_bytes)
                            .ok_or(VmError::HeapLimitExceeded)?;
                        values.push(value.clone());
                    }
                    let object_id = context.state.next_heap_id;
                    context.state.next_heap_id =
                        object_id.checked_add(1).ok_or(VmError::HeapLimitExceeded)?;
                    context.state.heap_bytes = context.state.heap_bytes.saturating_add(bytes);
                    std::sync::Arc::make_mut(&mut context.state.heap).insert(
                        object_id,
                        HeapObject {
                            type_id,
                            fields: values,
                        },
                    );
                    self.write_register(
                        id,
                        *dst,
                        Value::Object {
                            type_id,
                            id: object_id,
                        },
                        function,
                        &mut registers,
                    )?;
                }
                Instruction::GetObjectField { dst, object, field } => {
                    let (type_id, object_id) =
                        match self.read_register(id, *object, function, &registers)? {
                            Value::Object { type_id, id } => (*type_id, *id),
                            _ => {
                                return Err(VmError::RegisterTypeMismatch {
                                    function: id,
                                    register: *object,
                                });
                            }
                        };
                    let heap_object = context
                        .state
                        .heap
                        .get(&object_id)
                        .ok_or(VmError::DanglingObject(object_id))?;
                    if heap_object.type_id != type_id {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *object,
                        });
                    }
                    let value = heap_object.fields.get(usize::from(*field)).cloned().ok_or(
                        VmError::RegisterTypeMismatch {
                            function: id,
                            register: *object,
                        },
                    )?;
                    self.write_register(id, *dst, value, function, &mut registers)?;
                }
                Instruction::SetObjectField { object, field, src } => {
                    context.require_effects()?;
                    let (type_id, object_id) =
                        match self.read_register(id, *object, function, &registers)? {
                            Value::Object { type_id, id } => (*type_id, *id),
                            _ => {
                                return Err(VmError::RegisterTypeMismatch {
                                    function: id,
                                    register: *object,
                                });
                            }
                        };
                    let value = self.read_register(id, *src, function, &registers)?;
                    self.check_value(value)?;
                    let expected = match self.types.get(&type_id) {
                        Some(TypeKind::Class(declared)) => declared
                            .get(usize::from(*field))
                            .and_then(|f| descriptor_register_type(f.type_id, &self.types, 0)),
                        _ => None,
                    }
                    .ok_or(VmError::RegisterTypeMismatch {
                        function: id,
                        register: *object,
                    })?;
                    if !value.matches_register_type(&expected) {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *src,
                        });
                    }
                    let heap_object = context
                        .state
                        .heap
                        .get(&object_id)
                        .ok_or(VmError::DanglingObject(object_id))?;
                    if heap_object.type_id != type_id {
                        return Err(VmError::RegisterTypeMismatch {
                            function: id,
                            register: *object,
                        });
                    }
                    let field = usize::from(*field);
                    let slot =
                        heap_object
                            .fields
                            .get(field)
                            .ok_or(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *object,
                            })?;
                    let new_total = context
                        .state
                        .heap_bytes
                        .saturating_sub(slot.byte_len())
                        .saturating_add(value.byte_len());
                    if new_total > MAX_HEAP_BYTES {
                        return Err(VmError::HeapLimitExceeded);
                    }
                    // Validate using the shared heap before its transactional COW.
                    let heap_object = std::sync::Arc::make_mut(&mut context.state.heap)
                        .get_mut(&object_id)
                        .ok_or(VmError::DanglingObject(object_id))?;
                    let slot =
                        heap_object
                            .fields
                            .get_mut(field)
                            .ok_or(VmError::RegisterTypeMismatch {
                                function: id,
                                register: *object,
                            })?;
                    *slot = value.clone();
                    context.state.heap_bytes = new_total;
                }
            }
            pc = pc
                .checked_add(1)
                .ok_or(VmError::InvalidProgramCounter { function: id, pc })?;
        }
        Err(VmError::MissingReturn(id))
    }

    /// Pop the innermost handler and bind `payload` into its error
    /// register. Returns the catch pc when delivered; `None` when no
    /// handler is live or the payload type does not match the handler
    /// register (the payload keeps unwinding to the next frame).
    fn deliver_to_handler(
        &self,
        id: FunctionId,
        function: &FunctionBody,
        registers: &mut [Option<Value>],
        handlers: &mut Vec<TryHandler>,
        payload: &Value,
    ) -> Result<Option<usize>, VmError> {
        let Some((catch_target, error_dst)) = handlers.pop() else {
            return Ok(None);
        };
        match self.write_register(id, error_dst, payload.clone(), function, registers) {
            Ok(()) => Ok(Some(catch_target)),
            Err(VmError::RegisterTypeMismatch { .. }) => Ok(None),
            Err(error) => Err(error),
        }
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
    fn read_composite_registers(
        &self,
        id: FunctionId,
        inputs: &[Register],
        function: &FunctionBody,
        registers: &[Option<Value>],
        fixed_bytes: usize,
    ) -> Result<Vec<Value>, VmError> {
        self.clone_composite_values(
            inputs.len(),
            fixed_bytes,
            inputs
                .iter()
                .map(|reg| self.read_register(id, *reg, function, registers)),
        )
    }

    /// The container's accounted size is monotonic for this final slot list.
    /// Check it before allocating slots and before each potentially deep clone.
    fn clone_composite_values<'a>(
        &self,
        count: usize,
        fixed_bytes: usize,
        values: impl Iterator<Item = Result<&'a Value, VmError>>,
    ) -> Result<Vec<Value>, VmError> {
        let limit = self.limits.max_value_bytes;
        let mut bytes = count
            .checked_mul(8)
            .and_then(|bytes| bytes.checked_add(fixed_bytes))
            .filter(|bytes| *bytes <= limit)
            .ok_or(VmError::ValueLimitExceeded)?;
        let mut copied = Vec::new();
        copied
            .try_reserve_exact(count)
            .map_err(|_| VmError::ValueLimitExceeded)?;
        for value in values {
            let value = value?;
            bytes = bytes
                .checked_add(value.byte_len())
                .filter(|bytes| *bytes <= limit)
                .ok_or(VmError::ValueLimitExceeded)?;
            copied.push(value.clone());
        }
        Ok(copied)
    }

    fn read_register<'a>(
        &self,
        id: FunctionId,
        register: Register,
        function: &FunctionBody,
        registers: &'a [Option<Value>],
    ) -> Result<&'a Value, VmError> {
        // make_registers, write_register and continuation validation establish
        // the type invariant. Rechecking a whole List on every ListGet would
        // make a single indexed traversal quadratic.
        debug_assert_eq!(function.registers.len(), registers.len());
        registers
            .get(register.0 as usize)
            .and_then(Option::as_ref)
            .ok_or(VmError::RegisterUninitialized {
                function: id,
                register,
            })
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
        // ABI 10 heap bounds + field value limits (fail-closed).
        if state.heap.len() > MAX_HEAP_OBJECTS || state.heap_bytes > MAX_HEAP_BYTES {
            return Err(VmError::HeapLimitExceeded);
        }
        for object in state.heap.values() {
            for field in &object.fields {
                self.check_value(field)?;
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
    fn new(limits: VmLimits) -> Self {
        Self { steps: 0, limits }
    }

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
        // ABI 10: optionals recurse; objects must name a class
        // descriptor; closure registers are checked against the
        // function table by the aggregate verifier.
        RegisterType::Optional(inner) => is_supported_type(inner, types),
        RegisterType::Object(id) => matches!(types.get(id), Some(TypeKind::Class(_))),
        RegisterType::Closure(_) => true,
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
        // ABI 10: class descriptors ride managed-heap handles.
        TypeKind::Class(_) => Some(RegisterType::Object(type_id)),
    }
}

#[derive(Default)]
struct BoundedStringValues {
    items: Vec<Value>,
    bytes: usize,
}

impl BoundedStringValues {
    fn push(&mut self, part: &str, byte_limit: usize) -> Result<(), VmError> {
        if self.items.len() >= 100_000 {
            return Err(VmError::ValueLimitExceeded);
        }
        // Keep this in sync with the per-element overhead in Value::byte_len.
        let bytes = self
            .bytes
            .checked_add(8)
            .and_then(|total| total.checked_add(part.len()))
            .filter(|total| *total <= byte_limit)
            .ok_or(VmError::ValueLimitExceeded)?;
        self.items
            .try_reserve(1)
            .map_err(|_| VmError::ValueLimitExceeded)?;
        let mut owned = String::new();
        owned
            .try_reserve_exact(part.len())
            .map_err(|_| VmError::ValueLimitExceeded)?;
        owned.push_str(part);
        self.items.push(Value::String(owned));
        self.bytes = bytes;
        Ok(())
    }
}

fn split_string_values(
    text: &str,
    delimiter: &str,
    byte_limit: usize,
) -> Result<Vec<Value>, VmError> {
    let mut parts = BoundedStringValues::default();
    if delimiter.is_empty() {
        let mut utf8 = [0; 4];
        for ch in text.chars() {
            parts.push(ch.encode_utf8(&mut utf8), byte_limit)?;
        }
    } else {
        for part in text.split(delimiter) {
            parts.push(part, byte_limit)?;
        }
    }
    Ok(parts.items)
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
    functions: &BTreeMap<FunctionId, std::sync::Arc<FunctionBody>>,
    async_entries: &BTreeSet<FunctionId>,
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
        // ABI 10 optional instructions.
        Instruction::MakeOptional { dst, src } => {
            let RegisterType::Optional(inner) = register_type(*dst)? else {
                return Err(mismatch(*dst));
            };
            if let Some(src) = src
                && register_type(*src)? != *inner
            {
                return Err(mismatch(*src));
            }
        }
        Instruction::UnwrapOptional { dst, src } => {
            let RegisterType::Optional(inner) = register_type(*src)? else {
                return Err(mismatch(*src));
            };
            if register_type(*dst)? != *inner {
                return Err(mismatch(*dst));
            }
        }
        Instruction::OptionalIsSome { dst, src } => {
            if register_type(*dst)? != RegisterType::Bool
                || !matches!(register_type(*src)?, RegisterType::Optional(_))
            {
                return Err(mismatch(*dst));
            }
        }
        // ABI 10 stable sort / first-seen grouping over parallel keys.
        Instruction::SortList { dst, list, keys } => {
            let RegisterType::List(element) = register_type(*list)? else {
                return Err(mismatch(*list));
            };
            if register_type(*dst)? != RegisterType::List(element.clone()) {
                return Err(mismatch(*dst));
            }
            match register_type(*keys)? {
                RegisterType::List(key_ty)
                    if matches!(
                        *key_ty,
                        RegisterType::I32
                            | RegisterType::I64
                            | RegisterType::F64
                            | RegisterType::String
                    ) => {}
                _ => return Err(mismatch(*keys)),
            }
        }
        Instruction::GroupList { dst, list, keys } => {
            let RegisterType::List(element) = register_type(*list)? else {
                return Err(mismatch(*list));
            };
            let expected_dst = RegisterType::List(Box::new(RegisterType::List(element)));
            if register_type(*dst)? != expected_dst {
                return Err(mismatch(*dst));
            }
            if !matches!(register_type(*keys)?, RegisterType::List(_)) {
                return Err(mismatch(*keys));
            }
        }
        // ABI 10 closures: captures bind the synthesized function's
        // leading registers; call arguments bind the remainder.
        Instruction::MakeClosure {
            dst,
            function: target,
            captures,
        } => {
            let RegisterType::Closure(named) = register_type(*dst)? else {
                return Err(mismatch(*dst));
            };
            if named != *target {
                return Err(mismatch(*dst));
            }
            let callee = functions
                .get(target)
                .ok_or(VmError::UnknownFunction(*target))?;
            if captures.len() > MAX_CLOSURE_CAPTURES || captures.len() > callee.registers.len() {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} closure capture count exceeds the target signature",
                    function.id
                )));
            }
            for (capture, expected) in captures.iter().zip(callee.registers.iter()) {
                if register_type(*capture)? != *expected {
                    return Err(mismatch(*capture));
                }
            }
        }
        Instruction::CallClosure { dst, closure, args } => {
            let RegisterType::Closure(target) = register_type(*closure)? else {
                return Err(mismatch(*closure));
            };
            let callee = functions
                .get(&target)
                .ok_or(VmError::UnknownFunction(target))?;
            // Async closure targets cannot suspend through this opcode:
            // the caller-frame machinery is defined for direct `Call`.
            if async_entries.contains(&target) {
                return Err(VmError::UnsupportedAsyncCall);
            }
            if args.len() > callee.registers.len() {
                return Err(VmError::CallSignatureMismatch(target));
            }
            let capture_count = callee.registers.len() - args.len();
            if capture_count > MAX_CLOSURE_CAPTURES {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} closure capture count exceeds the bound",
                    function.id
                )));
            }
            for (arg, expected) in args.iter().zip(callee.registers.iter().skip(capture_count)) {
                if register_type(*arg)? != *expected {
                    return Err(mismatch(*arg));
                }
            }
            let result = function_result_type(callee)?;
            match (result, dst) {
                (Some(expected), Some(dst)) => {
                    if register_type(*dst)? != expected {
                        return Err(mismatch(*dst));
                    }
                }
                (None, None) => {}
                _ => return Err(VmError::ReturnTypeMismatch(target)),
            }
        }
        // ABI 10 managed-heap objects bind to class descriptors.
        Instruction::MakeObject { dst, fields } => {
            let RegisterType::Object(type_id) = register_type(*dst)? else {
                return Err(mismatch(*dst));
            };
            let Some(TypeKind::Class(declared)) = types.get(&type_id) else {
                return Err(mismatch(*dst));
            };
            if fields.len() != declared.len() {
                return Err(VmError::InvalidProgram(format!(
                    "function {:?} object field count does not match its descriptor",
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
        Instruction::GetObjectField { dst, object, field } => {
            let RegisterType::Object(type_id) = register_type(*object)? else {
                return Err(mismatch(*object));
            };
            let Some(TypeKind::Class(declared)) = types.get(&type_id) else {
                return Err(mismatch(*object));
            };
            let Some(declared_field) = declared.get(usize::from(*field)) else {
                return Err(mismatch(*object));
            };
            let expected = descriptor_register_type(declared_field.type_id, types, 0)
                .ok_or_else(|| mismatch(*dst))?;
            if register_type(*dst)? != expected {
                return Err(mismatch(*dst));
            }
        }
        Instruction::SetObjectField { object, field, src } => {
            let RegisterType::Object(type_id) = register_type(*object)? else {
                return Err(mismatch(*object));
            };
            let Some(TypeKind::Class(declared)) = types.get(&type_id) else {
                return Err(mismatch(*object));
            };
            let Some(declared_field) = declared.get(usize::from(*field)) else {
                return Err(mismatch(*object));
            };
            let expected = descriptor_register_type(declared_field.type_id, types, 0)
                .ok_or_else(|| mismatch(*src))?;
            if register_type(*src)? != expected {
                return Err(mismatch(*src));
            }
        }
        // ABI 11: String methods and display conversions.
        Instruction::StringTrim { dst, src }
        | Instruction::StringLowercase { dst, src }
        | Instruction::StringUppercase { dst, src } => {
            if register_type(*dst)? != RegisterType::String
                || register_type(*src)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::StringContains { dst, src, needle }
        | Instruction::StringStartsWith {
            dst,
            src,
            prefix: needle,
        }
        | Instruction::StringEndsWith {
            dst,
            src,
            suffix: needle,
        } => {
            if register_type(*dst)? != RegisterType::Bool
                || register_type(*src)? != RegisterType::String
                || register_type(*needle)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::StringSplit {
            dst,
            src,
            delimiter,
        } => {
            let expected_dst = RegisterType::List(Box::new(RegisterType::String));
            if register_type(*dst)? != expected_dst
                || register_type(*src)? != RegisterType::String
                || register_type(*delimiter)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::DisplayI32 { dst, src } => {
            if register_type(*dst)? != RegisterType::String
                || register_type(*src)? != RegisterType::I32
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::DisplayI64 { dst, src } => {
            if register_type(*dst)? != RegisterType::String
                || register_type(*src)? != RegisterType::I64
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::DisplayF64 { dst, src } => {
            if register_type(*dst)? != RegisterType::String
                || register_type(*src)? != RegisterType::F64
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::DisplayBool { dst, src } => {
            if register_type(*dst)? != RegisterType::String
                || register_type(*src)? != RegisterType::Bool
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::BytesFromText { dst, src } => {
            if register_type(*dst)? != RegisterType::Bytes
                || register_type(*src)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::BytesFromArray { dst, src } => {
            let valid_src = matches!(
                register_type(*src)?,
                RegisterType::List(element)
                    if matches!(*element, RegisterType::I32 | RegisterType::I64)
            );
            if register_type(*dst)? != RegisterType::Bytes || !valid_src {
                return Err(mismatch(*dst));
            }
        }
        Instruction::BytesCount { dst, src } => {
            if register_type(*dst)? != RegisterType::I32
                || register_type(*src)? != RegisterType::Bytes
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::WrapI8 { dst, src } | Instruction::WrapI16 { dst, src } => {
            if register_type(*dst)? != RegisterType::I32
                || register_type(*src)? != RegisterType::I32
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::WrapU8 { dst, src }
        | Instruction::WrapU16 { dst, src }
        | Instruction::WrapU32 { dst, src } => {
            if register_type(*dst)? != RegisterType::I64
                || register_type(*src)? != RegisterType::I64
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::RoundF32 { dst, src } => {
            if register_type(*dst)? != RegisterType::F64
                || register_type(*src)? != RegisterType::F64
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::WrappingAddI64 { dst, lhs, rhs }
        | Instruction::WrappingSubI64 { dst, lhs, rhs }
        | Instruction::WrappingMulI64 { dst, lhs, rhs }
        | Instruction::DivU64 { dst, lhs, rhs }
        | Instruction::RemU64 { dst, lhs, rhs } => {
            if register_type(*dst)? != RegisterType::I64
                || register_type(*lhs)? != RegisterType::I64
                || register_type(*rhs)? != RegisterType::I64
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::DisplayU64 { dst, src } => {
            if register_type(*dst)? != RegisterType::String
                || register_type(*src)? != RegisterType::I64
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::DisplayEnum { dst, src } => {
            let is_enum = matches!(
                register_type(*src)?,
                RegisterType::ValueType(type_id) if matches!(types.get(&type_id), Some(TypeKind::Enum(_)))
            );
            if register_type(*dst)? != RegisterType::String || !is_enum {
                return Err(mismatch(*dst));
            }
        }
        // ABI 12 regex opcodes: pattern/text are String registers;
        // match-record destinations must name record descriptors.
        Instruction::RegexMatches { dst, pattern, text } => {
            if register_type(*dst)? != RegisterType::Bool
                || register_type(*pattern)? != RegisterType::String
                || register_type(*text)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::RegexFind { dst, pattern, text } => {
            let is_match_record = matches!(
                register_type(*dst)?,
                RegisterType::Optional(inner)
                    if matches!(&*inner, RegisterType::ValueType(type_id) if matches!(types.get(type_id), Some(TypeKind::Record(_))))
            );
            if !is_match_record
                || register_type(*pattern)? != RegisterType::String
                || register_type(*text)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::RegexFindAll { dst, pattern, text } => {
            let is_match_list = matches!(
                register_type(*dst)?,
                RegisterType::List(element)
                    if matches!(&*element, RegisterType::ValueType(type_id) if matches!(types.get(type_id), Some(TypeKind::Record(_))))
            );
            if !is_match_list
                || register_type(*pattern)? != RegisterType::String
                || register_type(*text)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::RegexFindAllStrings { dst, pattern, text } => {
            let expected_dst = RegisterType::List(Box::new(RegisterType::String));
            if register_type(*dst)? != expected_dst
                || register_type(*pattern)? != RegisterType::String
                || register_type(*text)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::RegexReplace {
            dst,
            pattern,
            text,
            replacement,
        } => {
            if register_type(*dst)? != RegisterType::String
                || register_type(*pattern)? != RegisterType::String
                || register_type(*text)? != RegisterType::String
                || register_type(*replacement)? != RegisterType::String
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::ShuffleList { dst, list, seed } => {
            if register_type(*dst)? != register_type(*list)?
                || !matches!(register_type(*list)?, RegisterType::List(_))
                || register_type(*seed)? != RegisterType::I64
            {
                return Err(mismatch(*dst));
            }
        }
        Instruction::RandomElement { dst, list, seed } => {
            let valid_dst = match (register_type(*list)?, register_type(*dst)?) {
                (RegisterType::List(element), RegisterType::Optional(inner)) => *inner == *element,
                _ => false,
            };
            if !valid_dst || register_type(*seed)? != RegisterType::I64 {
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
        Instruction::SpawnTask { args, .. } | Instruction::SpawnTaskBackground { args, .. } => {
            args.iter().for_each(|arg| f(*arg))
        }
        Instruction::CancelTask { src } => f(*src),
        Instruction::MapGet { map, key, .. } => {
            f(*map);
            f(*key);
        }
        Instruction::ListAppend { list, item, .. } => {
            f(*list);
            f(*item);
        }
        Instruction::MakeOptional { src, .. } => src.iter().for_each(|item| f(*item)),
        Instruction::UnwrapOptional { src, .. } | Instruction::OptionalIsSome { src, .. } => {
            f(*src)
        }
        Instruction::SortList { list, keys, .. } | Instruction::GroupList { list, keys, .. } => {
            f(*list);
            f(*keys);
        }
        Instruction::MakeClosure { captures, .. } => captures.iter().for_each(|item| f(*item)),
        Instruction::CallClosure { closure, args, .. } => {
            f(*closure);
            args.iter().for_each(|arg| f(*arg));
        }
        Instruction::MakeObject { fields, .. } => fields.iter().for_each(|item| f(*item)),
        Instruction::GetObjectField { object, .. } => f(*object),
        Instruction::SetObjectField { object, src, .. } => {
            f(*object);
            f(*src);
        }
        Instruction::StringTrim { src, .. }
        | Instruction::StringLowercase { src, .. }
        | Instruction::StringUppercase { src, .. }
        | Instruction::DisplayI32 { src, .. }
        | Instruction::DisplayI64 { src, .. }
        | Instruction::DisplayF64 { src, .. }
        | Instruction::DisplayBool { src, .. }
        | Instruction::BytesFromText { src, .. }
        | Instruction::BytesFromArray { src, .. }
        | Instruction::BytesCount { src, .. }
        | Instruction::WrapI8 { src, .. }
        | Instruction::WrapI16 { src, .. }
        | Instruction::WrapU8 { src, .. }
        | Instruction::WrapU16 { src, .. }
        | Instruction::WrapU32 { src, .. }
        | Instruction::RoundF32 { src, .. }
        | Instruction::DisplayU64 { src, .. }
        | Instruction::DisplayEnum { src, .. } => f(*src),
        Instruction::WrappingAddI64 { lhs, rhs, .. }
        | Instruction::WrappingSubI64 { lhs, rhs, .. }
        | Instruction::WrappingMulI64 { lhs, rhs, .. }
        | Instruction::DivU64 { lhs, rhs, .. }
        | Instruction::RemU64 { lhs, rhs, .. } => {
            f(*lhs);
            f(*rhs);
        }
        Instruction::StringContains { src, needle, .. }
        | Instruction::StringStartsWith {
            src,
            prefix: needle,
            ..
        }
        | Instruction::StringEndsWith {
            src,
            suffix: needle,
            ..
        } => {
            f(*src);
            f(*needle);
        }
        Instruction::StringSplit { src, delimiter, .. } => {
            f(*src);
            f(*delimiter);
        }
        Instruction::RegexMatches { pattern, text, .. }
        | Instruction::RegexFind { pattern, text, .. }
        | Instruction::RegexFindAll { pattern, text, .. }
        | Instruction::RegexFindAllStrings { pattern, text, .. } => {
            f(*pattern);
            f(*text);
        }
        Instruction::RegexReplace {
            pattern,
            text,
            replacement,
            ..
        } => {
            f(*pattern);
            f(*text);
            f(*replacement);
        }
        Instruction::ShuffleList { list, seed, .. }
        | Instruction::RandomElement { list, seed, .. } => {
            f(*list);
            f(*seed);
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
        | Instruction::MakeOptional { dst, .. }
        | Instruction::UnwrapOptional { dst, .. }
        | Instruction::OptionalIsSome { dst, .. }
        | Instruction::SortList { dst, .. }
        | Instruction::GroupList { dst, .. }
        | Instruction::MakeClosure { dst, .. }
        | Instruction::MakeObject { dst, .. }
        | Instruction::GetObjectField { dst, .. }
        | Instruction::StringTrim { dst, .. }
        | Instruction::StringLowercase { dst, .. }
        | Instruction::StringUppercase { dst, .. }
        | Instruction::StringContains { dst, .. }
        | Instruction::StringStartsWith { dst, .. }
        | Instruction::StringEndsWith { dst, .. }
        | Instruction::StringSplit { dst, .. }
        | Instruction::DisplayI32 { dst, .. }
        | Instruction::DisplayI64 { dst, .. }
        | Instruction::DisplayF64 { dst, .. }
        | Instruction::DisplayBool { dst, .. }
        | Instruction::BytesFromText { dst, .. }
        | Instruction::BytesFromArray { dst, .. }
        | Instruction::BytesCount { dst, .. }
        | Instruction::WrapI8 { dst, .. }
        | Instruction::WrapI16 { dst, .. }
        | Instruction::WrapU8 { dst, .. }
        | Instruction::WrapU16 { dst, .. }
        | Instruction::WrapU32 { dst, .. }
        | Instruction::RoundF32 { dst, .. }
        | Instruction::DisplayU64 { dst, .. }
        | Instruction::DisplayEnum { dst, .. }
        | Instruction::RegexMatches { dst, .. }
        | Instruction::RegexFind { dst, .. }
        | Instruction::RegexFindAll { dst, .. }
        | Instruction::RegexFindAllStrings { dst, .. }
        | Instruction::RegexReplace { dst, .. }
        | Instruction::ShuffleList { dst, .. }
        | Instruction::RandomElement { dst, .. }
        | Instruction::ListGet { dst, .. } => f(*dst),
        Instruction::WrappingAddI64 { dst, .. }
        | Instruction::WrappingSubI64 { dst, .. }
        | Instruction::WrappingMulI64 { dst, .. }
        | Instruction::DivU64 { dst, .. }
        | Instruction::RemU64 { dst, .. } => f(*dst),
        Instruction::Call { dst, .. }
        | Instruction::CallHost { dst, .. }
        | Instruction::CallHostAsync { dst, .. }
        | Instruction::CallClosure { dst, .. }
        | Instruction::SpawnTask { dst, .. }
        | Instruction::SpawnTaskBackground { dst, .. } => dst.iter().for_each(|item| f(*item)),
        Instruction::SetObjectField { .. } => {}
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
fn regex_compile(pattern: &str) -> Option<regex::Regex> {
    regex::Regex::new(pattern).ok()
}

fn read_string_register(
    id: FunctionId,
    register: Register,
    function: &nexa_bytecode::FunctionBody,
    registers: &[Option<Value>],
    program: &VerifiedProgram,
) -> Result<String, VmError> {
    match program.read_register(id, register, function, registers)? {
        Value::String(text) => Ok(text.clone()),
        _ => Err(VmError::RegisterTypeMismatch {
            function: id,
            register,
        }),
    }
}

fn read_regex_operands(
    id: FunctionId,
    pattern: Register,
    text: Register,
    function: &nexa_bytecode::FunctionBody,
    registers: &[Option<Value>],
    program: &VerifiedProgram,
) -> Result<(String, String), VmError> {
    Ok((
        read_string_register(id, pattern, function, registers, program)?,
        read_string_register(id, text, function, registers, program)?,
    ))
}

#[derive(Default)]
struct RegexUtf16Offsets {
    byte: usize,
    code_units: i64,
}

impl RegexUtf16Offsets {
    fn advance(&mut self, text: &str, byte_index: usize) -> i64 {
        self.code_units += text[self.byte..byte_index].encode_utf16().count() as i64;
        self.byte = byte_index;
        self.code_units
    }
}

/// Build a RegexMatch record value: fields are (value, range, groups)
/// per the compiler's synthetic descriptor; range is a
/// (lowerBound, upperBound) record in UTF-16 code units.
fn regex_match_value(
    types: &std::collections::BTreeMap<u32, TypeKind>,
    match_type_id: u32,
    captures: &regex::Captures<'_>,
    text: &str,
    offsets: &mut RegexUtf16Offsets,
) -> Value {
    let whole = captures.get(0);
    let (lower, upper) = whole
        .map(|matched| {
            (
                offsets.advance(text, matched.start()),
                offsets.advance(text, matched.end()),
            )
        })
        .unwrap_or((0, 0));
    let range_type_id = match types.get(&match_type_id) {
        Some(TypeKind::Record(fields)) if fields.len() == 3 => fields[1].type_id,
        _ => 0,
    };
    let groups: Vec<Value> = captures
        .iter()
        .skip(1)
        .map(|group| match group {
            Some(matched) => {
                Value::Optional(Some(Box::new(Value::String(matched.as_str().to_owned()))))
            }
            None => Value::Optional(None),
        })
        .collect();
    Value::Record {
        type_id: match_type_id,
        fields: vec![
            Value::String(whole.map_or_else(String::new, |matched| matched.as_str().to_owned())),
            Value::Record {
                type_id: range_type_id,
                fields: vec![Value::I64(lower), Value::I64(upper)],
            },
            Value::List(groups),
        ],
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
    mod native_dispatch;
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
    fn typed_async_failure_unwinds_to_suspended_caller_handler() {
        let root = FunctionId(1);
        let helper = FunctionId(2);
        let slot = StateId(9);
        for catches in [false, true] {
            let mut instructions = vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::Const {
                    dst: Register(1),
                    value: 1,
                },
            ];
            if catches {
                instructions.push(Instruction::EnterTry {
                    catch_target: 6,
                    error_dst: Register(1),
                });
            }
            instructions.push(Instruction::Call {
                dst: None,
                function: helper,
                args: vec![Register(0)],
            });
            if catches {
                instructions.push(Instruction::ExitTry);
            }
            instructions.push(Instruction::Return { value: None });
            if catches {
                instructions.extend([
                    Instruction::StoreState {
                        state: slot,
                        src: Register(1),
                    },
                    Instruction::Return { value: None },
                ]);
            }
            let mut portable = async_program(
                vec![
                    FunctionBody {
                        id: root,
                        registers: vec![RegisterType::I32, RegisterType::I64],
                        instructions,
                    },
                    FunctionBody {
                        id: helper,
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
                    },
                ],
                vec![Constant::I32(1), Constant::I64(0)],
            );
            portable.manifest.minimum_runtime_abi = 9;
            portable.state_schema.slots.push(StateSlot {
                id: slot,
                declaration_owner: 1,
                type_fingerprint: [1; 32],
                initializer_constant: Some(1),
                dependencies: vec![],
            });
            let vm = VerifiedProgram::verify(portable, VmLimits::default()).unwrap();
            let mut state = VmState::new();
            let mut host = AsyncRegistryHost {
                sync_invocations: 0,
            };
            let AsyncOutcome::Pending { task, effect } =
                vm.start_async(root, &[], &mut state, &mut host).unwrap()
            else {
                panic!("expected helper to suspend");
            };
            let identity = vm.state_identity(slot).unwrap();
            assert_eq!(state.get(identity), Some(&Value::I64(0)));
            let resumed = vm.resume_async_typed(
                task,
                effect.request_id,
                Err(HostFailure::Typed(Value::I64(7))),
                &mut state,
                &mut host,
            );
            if catches {
                assert!(matches!(
                    resumed,
                    Ok(AsyncOutcome::Complete { value: None })
                ));
                assert_eq!(state.get(identity), Some(&Value::I64(7)));
            } else {
                assert!(matches!(resumed, Err(VmError::Thrown(Value::I64(7)))));
                assert_eq!(state.get(identity), Some(&Value::I64(0)));
            }
        }
    }

    #[test]
    fn async_resume_preserves_call_depth_until_the_caller_is_restored() {
        let root = FunctionId(1);
        let helper = FunctionId(2);
        let leaf = FunctionId(3);
        let call_leaf = Instruction::Call {
            dst: None,
            function: leaf,
            args: vec![],
        };
        for (call_in_helper, max_call_depth, rejects) in
            [(true, 2, true), (true, 3, false), (false, 2, false)]
        {
            let entry = FunctionBody {
                id: root,
                registers: vec![RegisterType::I32],
                instructions: vec![
                    Instruction::Call {
                        dst: None,
                        function: helper,
                        args: vec![Register(0)],
                    },
                    call_leaf.clone(),
                    Instruction::Return { value: None },
                ],
            };
            let mut body = vec![Instruction::CallHostAsync {
                dst: Some(Register(1)),
                capability: CapabilityId(4),
                suspension_id: 1,
                args: vec![Register(0)],
            }];
            if call_in_helper {
                body.push(call_leaf.clone());
            }
            body.push(Instruction::Return { value: None });
            let mut portable = async_program(
                vec![
                    entry,
                    FunctionBody {
                        id: helper,
                        registers: vec![RegisterType::I32, RegisterType::I64],
                        instructions: body,
                    },
                    FunctionBody {
                        id: leaf,
                        registers: vec![],
                        instructions: vec![Instruction::Return { value: None }],
                    },
                ],
                vec![],
            );
            portable.manifest.minimum_runtime_abi = 8;
            let vm = VerifiedProgram::verify(
                portable,
                VmLimits {
                    max_call_depth,
                    ..VmLimits::default()
                },
            )
            .unwrap();
            let mut state = VmState::new();
            let mut host = AsyncRegistryHost {
                sync_invocations: 0,
            };
            let AsyncOutcome::Pending { task, effect } = vm
                .start_async(root, &[Value::I32(1)], &mut state, &mut host)
                .unwrap()
            else {
                panic!("expected helper to suspend");
            };
            let resumed = vm.resume_async(
                task,
                effect.request_id,
                Ok(Some(Value::I64(2))),
                &mut state,
                &mut host,
            );
            if rejects {
                assert!(matches!(resumed, Err(VmError::CallDepthExceeded)));
            } else {
                assert!(matches!(
                    resumed,
                    Ok(AsyncOutcome::Complete { value: None })
                ));
            }
        }
    }

    #[test]
    fn cold_capability_preflight_rebuilds_index_across_forks() {
        let id = FunctionId(1);
        let entry = FunctionBody {
            id,
            registers: vec![],
            instructions: vec![Instruction::Return { value: None }],
        };
        let cold = FunctionBody {
            id: FunctionId(2),
            registers: vec![],
            instructions: vec![
                Instruction::CallHostAsync {
                    dst: None,
                    capability: CapabilityId(4),
                    suspension_id: 1,
                    args: vec![],
                },
                Instruction::Return { value: None },
            ],
        };
        let limits = VmLimits::default();
        let pure = async_program(vec![entry.clone()], vec![]);
        let before = VerifiedProgram::verify(pure.clone(), limits).unwrap();
        let with_cold = async_program(vec![cold, entry], vec![]);
        let added = VerifiedProgram::verify_fork(&before, with_cold.clone(), limits).unwrap();
        let unchanged = VerifiedProgram::verify_fork(&added, with_cold, limits).unwrap();
        let removed = VerifiedProgram::verify_fork(&unchanged, pure, limits).unwrap();
        let run =
            |vm: &VerifiedProgram| vm.execute(id, &[], &mut VmState::new(), &mut NoCapabilities);
        assert_eq!(run(&before), Ok(None));
        assert_eq!(
            run(&added),
            Err(VmError::UnsupportedCapability(CapabilityId(4)))
        );
        assert_eq!(
            run(&unchanged),
            Err(VmError::UnsupportedCapability(CapabilityId(4)))
        );
        assert_eq!(run(&removed), Ok(None));
    }

    #[test]
    fn gc_traces_a_long_cyclic_object_chain_and_reclaims_unreferenced_bytes() {
        const CHAIN: u64 = 16_384;
        let class_id = 6;
        let mut state = VmState::new();
        for id in 1..=CHAIN {
            let next = if id == CHAIN { 1 } else { id + 1 };
            assert!(state.heap_adopt(
                id,
                HeapObject {
                    type_id: class_id,
                    fields: vec![Value::Object {
                        type_id: class_id,
                        id: next
                    }],
                }
            ));
        }
        assert!(state.heap_adopt(
            CHAIN + 1,
            HeapObject {
                type_id: class_id,
                fields: vec![Value::String("unreachable".into())],
            }
        ));
        state.set(
            StateIdentity {
                app: "vm.test".into(),
                declaration_owner: DeclarationId(1),
                mounted_instance: 0,
                collection_item_key: None,
                state_declaration: StateId(1),
            },
            Value::Optional(Some(Box::new(Value::Object {
                type_id: class_id,
                id: 1,
            }))),
        );
        state.collect_garbage();
        assert_eq!(state.heap_len(), CHAIN as usize);
        assert!(state.heap_object(CHAIN).is_some());
        assert!(state.heap_object(CHAIN + 1).is_none());
        assert_eq!(state.heap_bytes(), CHAIN as usize * 16);
    }

    #[test]
    fn regex_find_all_strings_applies_list_budget_and_keeps_empty_matches() {
        let id = FunctionId(1);
        let mut portable = program(
            vec![FunctionBody {
                id,
                registers: vec![
                    RegisterType::String,
                    RegisterType::String,
                    RegisterType::List(Box::new(RegisterType::String)),
                ],
                instructions: vec![
                    Instruction::RegexFindAllStrings {
                        dst: Register(2),
                        pattern: Register(0),
                        text: Register(1),
                    },
                    Instruction::Return {
                        value: Some(Register(2)),
                    },
                ],
            }],
            vec![],
            vec![],
        );
        portable.manifest.minimum_runtime_abi = 12;
        for (pattern, limit, expected) in [
            (
                "é|$",
                18,
                Ok(Some(Value::List(vec![
                    Value::String("é".into()),
                    Value::String(String::new()),
                ]))),
            ),
            ("é|$", 17, Err(VmError::ValueLimitExceeded)),
            ("(", 17, Ok(Some(Value::List(vec![])))),
        ] {
            let vm = VerifiedProgram::verify(
                portable.clone(),
                VmLimits {
                    max_value_bytes: limit,
                    ..VmLimits::default()
                },
            )
            .expect("regex list program verifies");
            assert_eq!(
                vm.execute(
                    id,
                    &[Value::String(pattern.into()), Value::String("éx".into())],
                    &mut VmState::new(),
                    &mut NoCapabilities,
                ),
                expected
            );
        }
    }

    #[test]
    fn regex_match_ranges_increment_utf16_across_non_bmp_and_empty_matches() {
        let text = "😀a🧪b";
        for (regex, expected) in [(r"a|b", [(2, 3), (5, 6)]), (r"a|$", [(2, 3), (6, 6)])] {
            let pattern = regex::Regex::new(regex).unwrap();
            let mut offsets = RegexUtf16Offsets::default();
            let actual: Vec<_> = pattern
                .find_iter(text)
                .map(|m| {
                    (
                        offsets.advance(text, m.start()),
                        offsets.advance(text, m.end()),
                    )
                })
                .collect();
            assert_eq!(actual.as_slice(), &expected);
        }
    }

    #[test]
    fn string_split_applies_list_budget_before_copying_parts() {
        let expected = vec![Value::String("é".into()), Value::String("".into())];
        assert_eq!(split_string_values("é,", ",", 18), Ok(expected));
        assert_eq!(
            split_string_values("é,", ",", 17),
            Err(VmError::ValueLimitExceeded)
        );
        assert_eq!(
            split_string_values("é🦀", "", 22),
            Ok(vec![Value::String("é".into()), Value::String("🦀".into())])
        );
        assert_eq!(split_string_values("", "", 0), Ok(vec![]));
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
        assert!(std::sync::Arc::ptr_eq(
            &forked.constants,
            &previous.constants
        ));
        assert!(std::sync::Arc::ptr_eq(&forked.types, &previous.types));
        assert!(std::sync::Arc::ptr_eq(
            &forked.capabilities,
            &previous.capabilities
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
    fn state_only_batch_discards_earlier_writes_if_nested_host_call_is_reached() {
        let value_slot = StateId(8);
        let dependent_slot = StateId(9);
        let write = FunctionId(1);
        let nested = FunctionId(2);
        let effect = FunctionId(3);
        let dependent = FunctionId(5);
        let skipped = FunctionId(6);
        let capability = CapabilityId(4);
        let mut program = program(
            vec![
                FunctionBody {
                    id: write,
                    registers: vec![RegisterType::I32],
                    instructions: vec![
                        Instruction::Const {
                            dst: Register(0),
                            value: 1,
                        },
                        Instruction::StoreState {
                            state: value_slot,
                            src: Register(0),
                        },
                        Instruction::Return { value: None },
                    ],
                },
                FunctionBody {
                    id: nested,
                    registers: vec![RegisterType::I32],
                    instructions: vec![
                        Instruction::Call {
                            dst: None,
                            function: effect,
                            args: vec![],
                        },
                        Instruction::Const {
                            dst: Register(0),
                            value: 1,
                        },
                        Instruction::StoreState {
                            state: value_slot,
                            src: Register(0),
                        },
                        Instruction::Return { value: None },
                    ],
                },
                FunctionBody {
                    id: effect,
                    registers: vec![],
                    instructions: vec![
                        Instruction::CallHost {
                            dst: None,
                            capability,
                            args: vec![],
                        },
                        Instruction::Return { value: None },
                    ],
                },
                FunctionBody {
                    id: dependent,
                    registers: vec![RegisterType::I32],
                    instructions: vec![
                        Instruction::Call {
                            dst: None,
                            function: write,
                            args: vec![],
                        },
                        Instruction::LoadState {
                            dst: Register(0),
                            state: value_slot,
                        },
                        Instruction::StoreState {
                            state: dependent_slot,
                            src: Register(0),
                        },
                        Instruction::Return { value: None },
                    ],
                },
                FunctionBody {
                    id: skipped,
                    registers: vec![RegisterType::I32],
                    instructions: vec![
                        Instruction::Const {
                            dst: Register(0),
                            value: 1,
                        },
                        Instruction::Jump { target: 3 },
                        Instruction::StoreState {
                            state: dependent_slot,
                            src: Register(0),
                        },
                        Instruction::Return { value: None },
                    ],
                },
            ],
            vec![Constant::I32(1), Constant::I32(41)],
            vec![CapabilityDescriptor {
                id: capability,
                stable_id: "test.effect".into(),
                abi_version: 1,
            }],
        );
        program.state_schema.slots.push(StateSlot {
            id: value_slot,
            declaration_owner: 1,
            type_fingerprint: [1; 32],
            initializer_constant: Some(0),
            dependencies: vec![],
        });
        program.state_schema.slots.push(StateSlot {
            id: dependent_slot,
            declaration_owner: 2,
            type_fingerprint: [1; 32],
            initializer_constant: Some(0),
            dependencies: vec![],
        });
        let vm = VerifiedProgram::verify(program, VmLimits::default()).unwrap();
        let identity = vm.state_identity(value_slot).unwrap();
        let mut state = VmState::new();
        state.set(identity.clone(), Value::I32(1));
        let dependent_identity = vm.state_identity(dependent_slot).unwrap();
        state.set(dependent_identity.clone(), Value::I32(1));
        let mut host = CountingHost { calls: 0 };
        assert!(matches!(
            vm.execute_state_only_batch(&[write, nested], &mut state, &mut host),
            Err(VmError::InvalidProgram(_))
        ));
        assert_eq!(host.calls, 0);
        assert_eq!(state.get(identity), Some(&Value::I32(1)));
        assert!(matches!(
            vm.execute_state_only_batch(&[write, skipped], &mut state, &mut host),
            Err(VmError::InvalidProgram(_))
        ));
        assert_eq!(state.get(identity), Some(&Value::I32(1)));
        vm.execute_state_only_batch(&[dependent, write], &mut state, &mut host)
            .unwrap();
        assert_eq!(state.get(identity), Some(&Value::I32(41)));
        assert_eq!(state.get(dependent_identity), Some(&Value::I32(41)));
        vm.execute(nested, &[], &mut state, &mut host).unwrap();
        assert_eq!(host.calls, 1);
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

    fn abi10_program(
        functions: Vec<FunctionBody>,
        constants: Vec<Constant>,
        types: Vec<nexa_program::TypeDescriptor>,
    ) -> PortableProgram {
        let mut portable = program(functions, constants, vec![]);
        portable.types_and_constants.types = types;
        portable.manifest.minimum_runtime_abi = 10;
        portable
    }

    #[test]
    fn composite_construction_respects_budget_after_deduplication() {
        let input = Register(0);
        let output = Register(1);
        let string = Value::String("abc".into());
        for (make, limit, expected) in [
            (
                Instruction::MakeList {
                    dst: output,
                    items: vec![input, input],
                },
                21,
                Err(VmError::ValueLimitExceeded),
            ),
            (
                Instruction::MakeList {
                    dst: output,
                    items: vec![input, input],
                },
                22,
                Ok(Some(Value::List(vec![string.clone(); 2]))),
            ),
            (
                Instruction::MakeSet {
                    dst: output,
                    items: vec![input; 64],
                },
                11,
                Ok(Some(Value::List(vec![string.clone()]))),
            ),
        ] {
            let vm = VerifiedProgram::verify(
                abi10_program(
                    vec![FunctionBody {
                        id: FunctionId(1),
                        registers: vec![
                            RegisterType::String,
                            RegisterType::List(Box::new(RegisterType::String)),
                        ],
                        instructions: vec![
                            make,
                            Instruction::Return {
                                value: Some(output),
                            },
                        ],
                    }],
                    vec![],
                    vec![],
                ),
                VmLimits {
                    max_value_bytes: limit,
                    ..VmLimits::default()
                },
            )
            .expect("verify");
            assert_eq!(
                vm.execute(
                    FunctionId(1),
                    std::slice::from_ref(&string),
                    &mut VmState::new(),
                    &mut NoCapabilities
                ),
                expected
            );
        }
    }

    #[test]
    fn map_budget_counts_only_final_entries_and_preserves_key_order() {
        use nexa_program::{TypeDescriptor, TypeField};
        let pair_type = RegisterType::ValueType(3);
        let vm = VerifiedProgram::verify(
            abi10_program(
                vec![FunctionBody {
                    id: FunctionId(1),
                    registers: vec![
                        pair_type.clone(),
                        pair_type.clone(),
                        pair_type.clone(),
                        RegisterType::List(Box::new(pair_type)),
                    ],
                    instructions: vec![
                        Instruction::MakeMap {
                            dst: Register(3),
                            pairs: vec![Register(0), Register(1), Register(2)],
                        },
                        Instruction::Return {
                            value: Some(Register(3)),
                        },
                    ],
                }],
                vec![],
                vec![
                    TypeDescriptor {
                        id: 1,
                        kind: TypeKind::I32,
                    },
                    TypeDescriptor {
                        id: 2,
                        kind: TypeKind::String,
                    },
                    TypeDescriptor {
                        id: 3,
                        kind: TypeKind::Record(vec![
                            TypeField {
                                name: "key".into(),
                                type_id: 1,
                            },
                            TypeField {
                                name: "value".into(),
                                type_id: 2,
                            },
                        ]),
                    },
                ],
            ),
            VmLimits {
                max_value_bytes: 50,
                ..VmLimits::default()
            },
        )
        .expect("verify");
        let pair = |key, value: &str| Value::Record {
            type_id: 3,
            fields: vec![Value::I32(key), Value::String(value.into())],
        };
        let args = [
            pair(1, "can be safely replaced"),
            pair(2, "b"),
            pair(1, "a"),
        ];
        assert_eq!(
            vm.execute(
                FunctionId(1),
                &args,
                &mut VmState::new(),
                &mut NoCapabilities
            ),
            Ok(Some(Value::List(vec![pair(1, "a"), pair(2, "b")]))),
        );
    }

    #[test]
    fn list_append_charges_nested_bytes_and_invalidates_on_overwrite() {
        let list = Register(1);
        let item = Register(0);
        let append = Instruction::ListAppend {
            dst: list,
            list,
            item,
        };
        let entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![
                RegisterType::String,
                RegisterType::List(Box::new(RegisterType::String)),
            ],
            instructions: vec![
                Instruction::MakeList {
                    dst: list,
                    items: vec![],
                },
                append.clone(),
                Instruction::MakeList {
                    dst: list,
                    items: vec![item, item],
                },
                append.clone(),
                append,
                Instruction::Return { value: Some(list) },
            ],
        };
        for limit in [43, 44] {
            let vm = VerifiedProgram::verify(
                abi10_program(vec![entry.clone()], vec![], vec![]),
                VmLimits {
                    max_value_bytes: limit,
                    ..VmLimits::default()
                },
            )
            .expect("verify");
            let value = Value::String("abc".into());
            let result = vm.execute(
                FunctionId(1),
                std::slice::from_ref(&value),
                &mut VmState::new(),
                &mut NoCapabilities,
            );
            if limit == 43 {
                assert!(matches!(result, Err(VmError::ValueLimitExceeded)));
            } else {
                assert_eq!(result.expect("append"), Some(Value::List(vec![value; 4])));
            }
        }
    }

    #[test]
    fn abi10_optional_wrap_unwrap_and_nil() {
        let present = FunctionBody {
            id: FunctionId(1),
            registers: vec![
                RegisterType::I32,
                RegisterType::Optional(Box::new(RegisterType::I32)),
                RegisterType::I32,
            ],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::MakeOptional {
                    dst: Register(1),
                    src: Some(Register(0)),
                },
                Instruction::UnwrapOptional {
                    dst: Register(2),
                    src: Register(1),
                },
                Instruction::AddI32 {
                    dst: Register(2),
                    lhs: Register(2),
                    rhs: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(2)),
                },
            ],
        };
        let absent = FunctionBody {
            id: FunctionId(2),
            registers: vec![
                RegisterType::Optional(Box::new(RegisterType::I32)),
                RegisterType::Bool,
            ],
            instructions: vec![
                Instruction::MakeOptional {
                    dst: Register(0),
                    src: None,
                },
                Instruction::OptionalIsSome {
                    dst: Register(1),
                    src: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        let unwrap_nil = FunctionBody {
            id: FunctionId(3),
            registers: vec![
                RegisterType::Optional(Box::new(RegisterType::I32)),
                RegisterType::I32,
            ],
            instructions: vec![
                Instruction::MakeOptional {
                    dst: Register(0),
                    src: None,
                },
                Instruction::UnwrapOptional {
                    dst: Register(1),
                    src: Register(0),
                },
                Instruction::Return {
                    value: Some(Register(1)),
                },
            ],
        };
        let vm = VerifiedProgram::verify(
            abi10_program(
                vec![present, absent, unwrap_nil],
                vec![Constant::I32(7)],
                vec![],
            ),
            VmLimits::default(),
        )
        .expect("ABI 10 optional program verifies");
        let mut state = VmState::new();
        let mut host = NoCapabilities;
        assert_eq!(
            vm.execute(FunctionId(1), &[], &mut state, &mut host),
            Ok(Some(Value::I32(14)))
        );
        assert_eq!(
            vm.execute(FunctionId(2), &[], &mut state, &mut host),
            Ok(Some(Value::Bool(false)))
        );
        assert_eq!(
            vm.execute(FunctionId(3), &[], &mut state, &mut host),
            Err(VmError::OptionalUnwrapNone)
        );
    }

    fn sort_group_function(id: FunctionId, grouped: bool) -> FunctionBody {
        let list_i32 = RegisterType::List(Box::new(RegisterType::I32));
        FunctionBody {
            id,
            registers: vec![
                list_i32.clone(),
                list_i32.clone(),
                RegisterType::List(Box::new(RegisterType::I32)),
                RegisterType::List(Box::new(RegisterType::List(Box::new(RegisterType::I32)))),
            ],
            instructions: Vec::new(),
        }
        // Replaced below by explicit construction (kept simple for audit).
        .with_sort_group_instructions(grouped)
    }

    trait SortGroupCtor {
        fn with_sort_group_instructions(self, grouped: bool) -> FunctionBody;
    }
    impl SortGroupCtor for FunctionBody {
        fn with_sort_group_instructions(mut self, grouped: bool) -> FunctionBody {
            // Scratch registers 4..=9 hold item/key constants:
            // items [10,20,30] (consts 0,1,2), keys [2,1,2] (consts 3,4,5).
            self.registers.extend([
                RegisterType::I32,
                RegisterType::I32,
                RegisterType::I32,
                RegisterType::I32,
                RegisterType::I32,
                RegisterType::I32,
            ]);
            for (slot, constant) in [(4u16, 0u32), (5, 1), (6, 2), (7, 3), (8, 4), (9, 5)] {
                self.instructions.push(Instruction::Const {
                    dst: Register(slot),
                    value: constant,
                });
            }
            self.instructions.push(Instruction::MakeList {
                dst: Register(0),
                items: vec![Register(4), Register(5), Register(6)],
            });
            self.instructions.push(Instruction::MakeList {
                dst: Register(1),
                items: vec![Register(7), Register(8), Register(9)],
            });
            if grouped {
                self.instructions.push(Instruction::GroupList {
                    dst: Register(3),
                    list: Register(0),
                    keys: Register(1),
                });
                self.instructions.push(Instruction::Return {
                    value: Some(Register(3)),
                });
            } else {
                self.instructions.push(Instruction::SortList {
                    dst: Register(2),
                    list: Register(0),
                    keys: Register(1),
                });
                self.instructions.push(Instruction::Return {
                    value: Some(Register(2)),
                });
            }
            self
        }
    }

    #[test]
    fn abi10_sort_is_stable_and_group_is_first_seen() {
        let vm = VerifiedProgram::verify(
            abi10_program(
                vec![
                    sort_group_function(FunctionId(1), false),
                    sort_group_function(FunctionId(2), true),
                ],
                vec![
                    Constant::I32(10),
                    Constant::I32(20),
                    Constant::I32(30),
                    Constant::I32(2),
                    Constant::I32(1),
                    Constant::I32(2),
                ],
                vec![],
            ),
            VmLimits::default(),
        )
        .expect("sort/group program verifies");
        let mut state = VmState::new();
        let mut host = NoCapabilities;
        // Keys [2,1,2]: stable ascending keeps 10 before 30.
        assert_eq!(
            vm.execute(FunctionId(1), &[], &mut state, &mut host),
            Ok(Some(Value::List(vec![
                Value::I32(20),
                Value::I32(10),
                Value::I32(30),
            ])))
        );
        assert_eq!(
            vm.execute(FunctionId(2), &[], &mut state, &mut host),
            Ok(Some(Value::List(vec![
                Value::List(vec![Value::I32(10), Value::I32(30)]),
                Value::List(vec![Value::I32(20)]),
            ])))
        );
    }

    #[test]
    fn abi10_closure_captures_copy_and_calls() {
        let callee = FunctionBody {
            id: FunctionId(2),
            registers: vec![RegisterType::I32, RegisterType::I32, RegisterType::I32],
            instructions: vec![
                Instruction::AddI32 {
                    dst: Register(2),
                    lhs: Register(0),
                    rhs: Register(1),
                },
                Instruction::Return {
                    value: Some(Register(2)),
                },
            ],
        };
        let entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![
                RegisterType::I32,
                RegisterType::Closure(FunctionId(2)),
                RegisterType::I32,
                RegisterType::I32,
            ],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::MakeClosure {
                    dst: Register(1),
                    function: FunctionId(2),
                    captures: vec![Register(0)],
                },
                Instruction::Const {
                    dst: Register(0),
                    value: 1,
                },
                Instruction::CallClosure {
                    dst: Some(Register(3)),
                    closure: Register(1),
                    args: vec![Register(0)],
                },
                Instruction::Return {
                    value: Some(Register(3)),
                },
            ],
        };
        let vm = VerifiedProgram::verify(
            abi10_program(
                vec![entry, callee],
                vec![Constant::I32(10), Constant::I32(5)],
                vec![],
            ),
            VmLimits::default(),
        )
        .expect("closure program verifies");
        let mut state = VmState::new();
        let mut host = NoCapabilities;
        // Capture copied 10 at creation (register 0 later holds 5 as the
        // argument); call result is capture + argument = 15.
        assert_eq!(
            vm.execute(FunctionId(1), &[], &mut state, &mut host),
            Ok(Some(Value::I32(15)))
        );
    }

    #[test]
    fn abi10_heap_and_sort_caps_fail_closed() {
        // Heap object-count cap at the state boundary.
        let vm = VerifiedProgram::verify(
            abi10_program(
                vec![FunctionBody {
                    id: FunctionId(1),
                    registers: vec![],
                    instructions: vec![Instruction::Return { value: None }],
                }],
                vec![],
                vec![],
            ),
            VmLimits::default(),
        )
        .expect("cap test program verifies");
        let mut state = VmState::new();
        for id in 1..=MAX_HEAP_OBJECTS as u64 {
            assert!(state.heap_adopt(
                id,
                HeapObject {
                    type_id: 6,
                    fields: vec![],
                }
            ));
        }
        assert_eq!(vm.check_state(&state), Ok(()));
        assert!(state.heap_adopt(
            MAX_HEAP_OBJECTS as u64 + 1,
            HeapObject {
                type_id: 6,
                fields: vec![Value::Bytes(vec![0; 64])],
            }
        ));
        assert_eq!(
            vm.check_state(&state),
            Err(VmError::HeapLimitExceeded),
            "one object past the cap fails the transaction boundary"
        );

        // SortList element cap: a 100,001-element list fails closed
        // before any comparison runs.
        let list_i32 = RegisterType::List(Box::new(RegisterType::I32));
        let sort_fn = FunctionBody {
            id: FunctionId(2),
            registers: vec![list_i32.clone(), list_i32.clone(), list_i32],
            instructions: vec![
                Instruction::SortList {
                    dst: Register(2),
                    list: Register(0),
                    keys: Register(1),
                },
                Instruction::Return {
                    value: Some(Register(2)),
                },
            ],
        };
        let vm = VerifiedProgram::verify(
            abi10_program(vec![sort_fn], vec![], vec![]),
            VmLimits::default(),
        )
        .expect("sort cap program verifies");
        let oversized = Value::List(vec![Value::I32(0); MAX_SORT_GROUP_ITEMS + 1]);
        let mut state = VmState::new();
        assert_eq!(
            vm.execute(
                FunctionId(2),
                &[oversized.clone(), oversized],
                &mut state,
                &mut NoCapabilities,
            ),
            Err(VmError::ValueLimitExceeded)
        );
    }

    #[test]
    fn object_field_write_at_heap_cap_rejects_growth_without_publishing() {
        let id = FunctionId(1);
        let class_id = 6;
        let mut portable = abi10_program(
            vec![FunctionBody {
                id,
                registers: vec![RegisterType::Object(class_id), RegisterType::Bytes],
                instructions: vec![
                    Instruction::SetObjectField {
                        object: Register(0),
                        field: 0,
                        src: Register(1),
                    },
                    Instruction::Return { value: None },
                ],
            }],
            vec![],
            vec![
                nexa_program::TypeDescriptor {
                    id: 3,
                    kind: TypeKind::Bytes,
                },
                nexa_program::TypeDescriptor {
                    id: class_id,
                    kind: TypeKind::Class(vec![nexa_program::TypeField {
                        name: "payload".into(),
                        type_id: 3,
                    }]),
                },
            ],
        );
        portable.state_schema.slots.push(StateSlot {
            id: StateId(1),
            declaration_owner: 1,
            type_fingerprint: [1; 32],
            initializer_constant: None,
            dependencies: vec![],
        });
        let limits = VmLimits::default();
        let block = limits.max_value_bytes;
        let vm = VerifiedProgram::verify(portable, limits).unwrap();
        let identity = vm.state_identity(StateId(1)).unwrap();
        let mut state = VmState::new();
        let mut remaining = MAX_HEAP_BYTES;
        let mut next = 1u64;
        while remaining > 0 {
            let len = if next == 1 { 1 } else { remaining.min(block) };
            assert!(state.heap_adopt(
                next,
                HeapObject {
                    type_id: class_id,
                    fields: vec![Value::Bytes(vec![0; len])],
                }
            ));
            state.set(
                StateIdentity {
                    mounted_instance: next - 1,
                    ..identity.clone()
                },
                Value::Object {
                    type_id: class_id,
                    id: next,
                },
            );
            remaining -= len;
            next += 1;
        }
        let original_heap = state.heap.clone();
        let object = Value::Object {
            type_id: class_id,
            id: 1,
        };
        assert_eq!(
            vm.execute(
                id,
                &[object.clone(), Value::Bytes(vec![1, 2])],
                &mut state,
                &mut NoCapabilities
            ),
            Err(VmError::HeapLimitExceeded)
        );
        assert!(std::sync::Arc::ptr_eq(&state.heap, &original_heap));
        assert_eq!(
            state.heap_object(1).unwrap().fields,
            vec![Value::Bytes(vec![0])]
        );
        assert_eq!(
            vm.execute(
                id,
                &[object, Value::Bytes(vec![9])],
                &mut state,
                &mut NoCapabilities
            ),
            Ok(None)
        );
        assert_eq!(state.heap_bytes(), MAX_HEAP_BYTES);
        assert_eq!(
            state.heap_object(1).unwrap().fields,
            vec![Value::Bytes(vec![9])]
        );
    }

    #[test]
    fn abi10_heap_aliasing_mutation_and_churn_reclamation() {
        let class_id = 6u32;
        let types = vec![
            nexa_program::TypeDescriptor {
                id: 3,
                kind: TypeKind::I32,
            },
            nexa_program::TypeDescriptor {
                id: class_id,
                kind: TypeKind::Class(vec![nexa_program::TypeField {
                    name: "n".into(),
                    type_id: 3,
                }]),
            },
        ];
        let object_ty = RegisterType::Object(class_id);
        // Registers: 0 counter, 1 limit, 2 cond, 3 obj, 4 alias, 5 val, 6 one.
        let entry = FunctionBody {
            id: FunctionId(1),
            registers: vec![
                RegisterType::I32,
                RegisterType::I32,
                RegisterType::Bool,
                object_ty.clone(),
                object_ty.clone(),
                RegisterType::I32,
                RegisterType::I32,
            ],
            instructions: vec![
                Instruction::Const {
                    dst: Register(0),
                    value: 0,
                },
                Instruction::Const {
                    dst: Register(1),
                    value: 1,
                },
                Instruction::Const {
                    dst: Register(6),
                    value: 2,
                },
                Instruction::MakeObject {
                    dst: Register(3),
                    fields: vec![Register(0)],
                },
                // loop head (index 4)
                Instruction::Less {
                    dst: Register(2),
                    lhs: Register(0),
                    rhs: Register(1),
                },
                Instruction::JumpIf {
                    condition: Register(2),
                    target: 7,
                },
                Instruction::Jump { target: 10 },
                // body (index 7)
                Instruction::MakeObject {
                    dst: Register(3),
                    fields: vec![Register(0)],
                },
                Instruction::AddI32 {
                    dst: Register(0),
                    lhs: Register(0),
                    rhs: Register(6),
                },
                Instruction::Jump { target: 4 },
                // exit (index 10)
                Instruction::StoreState {
                    state: StateId(1),
                    src: Register(3),
                },
                Instruction::Move {
                    dst: Register(4),
                    src: Register(3),
                },
                Instruction::Const {
                    dst: Register(5),
                    value: 3,
                },
                Instruction::SetObjectField {
                    object: Register(4),
                    field: 0,
                    src: Register(5),
                },
                Instruction::GetObjectField {
                    dst: Register(5),
                    object: Register(3),
                    field: 0,
                },
                Instruction::Return {
                    value: Some(Register(5)),
                },
            ],
        };
        let mut portable = abi10_program(
            vec![entry],
            vec![
                Constant::I32(0),
                Constant::I32(1000),
                Constant::I32(1),
                Constant::I32(42),
            ],
            types,
        );
        portable.state_schema.slots = vec![StateSlot {
            id: StateId(1),
            declaration_owner: 1,
            type_fingerprint: [9; 32],
            initializer_constant: None,
            dependencies: vec![],
        }];
        let vm =
            VerifiedProgram::verify(portable, VmLimits::default()).expect("heap program verifies");
        let mut state = VmState::new();
        let mut host = NoCapabilities;
        assert_eq!(
            vm.execute(FunctionId(1), &[], &mut state, &mut host),
            Ok(Some(Value::I32(42))),
            "mutation through the alias is visible through the original handle"
        );
        // Churn: 1000 temporary objects were allocated and dropped; only
        // the object reachable from state survives the commit boundary.
        assert_eq!(state.heap_len(), 1);
        let identity = vm.state_identity(StateId(1)).expect("state identity");
        let stored = state.get(identity).expect("stored object handle");
        assert!(matches!(stored, Value::Object { .. }));
        if let Value::Object { id, .. } = stored {
            assert_eq!(
                state.heap_object(*id).map(|object| object.fields.clone()),
                Some(vec![Value::I32(42)])
            );
        }
    }
}
