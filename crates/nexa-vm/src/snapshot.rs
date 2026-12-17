//! `NXVS` VM state snapshot codec and portable-state reconciliation.
//!
//! Wire format (all integers little-endian):
//!
//! - Header, 40 bytes, shared by v1 and v2: `magic[4]="NXVS"`,
//!   `major:u16`, `minor:u16=0`, `header_bytes:u32=40`, `flags:u32=0`,
//!   `generation:u64`, `state_revision:u64`, `entry_count:u32`,
//!   `total_bytes:u32`.
//! - v1 record (decode only): `state_id:u32`, `declaration_owner:u32`,
//!   `type_fingerprint[32]`, `value_tag:u8`, `reserved[3]=0`,
//!   `payload_length:u32`, payload. Records are sorted by state ID.
//! - v2 record (encode, and decode): `state_id:u32`,
//!   `declaration_owner:u32`, `mounted_instance:u64`, collection item key
//!   (`tag:u8` 0=none, 1=`i64`+8 bytes, 2=`u64`+8 bytes, 3=`u32` length +
//!   UTF-8 bytes), app identity (`u32` length + UTF-8 bytes),
//!   `type_fingerprint[32]`, `value_tag:u8`, `reserved[3]=0`,
//!   `payload_length:u32`, payload. Records are sorted by the complete
//!   `StateIdentity`.
//!
//! Value tags reuse the runtime-ffi `NexaValueTag` numbering (BOOL=1,
//! I32=2, I64=3, F64=5, UTF8=6, BYTES=7). NULL and F32 have no VM `Value`
//! representation and are rejected on decode. Encoding always emits v2;
//! decoding accepts v1 and v2. A v1 record upgrades to the canonical
//! identity (caller-supplied app, encoded owner, mounted instance 0, no
//! collection item key) — that is the only identity v1 can express.
//!
//! Composite values (v2 records only): a record/enum/list top-level value
//! uses the extension outer tag `COMPOSITE=8` (the next free value after
//! the `NexaValueTag` scalar set) and its payload is a recursive TLV
//! encoding inside the existing `payload_length` frame, so record framing
//! and digests are unchanged. Each inner node is `tag:u8` + body:
//! BOOL=1 (`u8` 0/1), I32=2 (i32 LE), I64=3 (i64 LE), F64=5 (f64 LE bits —
//! note this differs from `PortableStateValueTag`'s F64=4), UTF8=6
//! (`u32` length + UTF-8 bytes), BYTES=7 (`u32` length + bytes),
//! RECORD=8 (`type_id:u32`, `field_count:u32`, then that many nodes in
//! declaration order), ENUM=9 (`type_id:u32`, `variant:u32`,
//! `has_payload:u8` 0/1, then the payload node when present), LIST=10
//! (`count:u32`, then that many nodes). ABI 10 adds OPTIONAL=11
//! (`has_payload:u8` 0/1 then the payload node), OBJECT=12
//! (`type_id:u32`, `id:u64`, `field_count:u32`, then field nodes; the
//! object is adopted into the decoded heap under its identity so
//! aliases sharing one id in the snapshot share one object again), and
//! CLOSURE=13 (`function:u32`, `capture_count:u32`, then capture nodes).
//! The root inner tag must be RECORD/ENUM/LIST/OPTIONAL/OBJECT/CLOSURE
//! and it must consume the payload exactly. Bounds mirror
//! `nexa-program` portable validation: depth ≤64 (root is depth 0),
//! ≤65,536 elements/fields per collection, counts checked against the
//! remaining payload before allocation, per-value payload ≤1 MiB, total
//! ≤16 MiB, ≤65,536 slots. `type_id`/`variant` are carried verbatim; the
//! codec layer cannot verify them against a program's descriptors — that
//! is program/VM validation's job once a snapshot is restored into one.

use std::collections::BTreeMap;
use std::fmt;

use nexa_bytecode::RegisterType;
use nexa_program::{
    CollectionItemKey, DeclarationId, MAX_PORTABLE_SNAPSHOT_SLOTS, MAX_SNAPSHOT_TOTAL_BYTES,
    MAX_STATE_VALUE_BYTES, PortableStateField, PortableStateSnapshot, PortableStateValue,
    StateIdentity, StateSchemaEntry, StateSnapshotEntry, TypeFingerprint, TypeKind,
    route_handoff::{MountedRouteV1, RouteCatalogV1, RouteHandoffError, validate_route_handoff_v1},
};

use crate::{HeapObject, Value, VerifiedProgram, VmError, VmState};

pub const SNAPSHOT_HEADER_BYTES: usize = 40;
pub const SNAPSHOT_V1_MAJOR: u16 = 1;
pub const SNAPSHOT_V2_MAJOR: u16 = 2;

const TAG_BOOL: u8 = 1;
const TAG_I32: u8 = 2;
const TAG_I64: u8 = 3;
const TAG_F64: u8 = 5;
const TAG_UTF8: u8 = 6;
const TAG_BYTES: u8 = 7;
/// Outer record tag for composite payloads (NXVS v2 only); the payload is
/// the recursive inner encoding below. Not part of `NexaValueTag`.
const TAG_COMPOSITE: u8 = 8;
/// Inner (payload-internal) composite tags; scalar inner tags reuse the
/// `NexaValueTag` numbering above.
const INNER_TAG_RECORD: u8 = 8;
const INNER_TAG_ENUM: u8 = 9;
const INNER_TAG_LIST: u8 = 10;
/// ABI 10 inner tags (additive; v1/v2 scalar roots unchanged).
const INNER_TAG_OPTIONAL: u8 = 11;
const INNER_TAG_OBJECT: u8 = 12;
const INNER_TAG_CLOSURE: u8 = 13;

/// Maximum nesting depth of a composite state value (root = depth 0),
/// matching `MAX_VALUE_DEPTH` in `nexa-program` portable validation.
pub const MAX_SNAPSHOT_VALUE_DEPTH: usize = 64;
/// Per-collection element/field cap, matching `nexa-program`.
const MAX_SNAPSHOT_COLLECTION_ITEMS: usize = 65_536;

const MAX_APP_BYTES: u32 = 255;
const MAX_ITEM_KEY_BYTES: u32 = 1_024;

#[derive(Debug)]
pub struct DecodedStateSnapshot {
    pub generation: u64,
    pub state_revision: u64,
    pub state: VmState,
    /// Type fingerprint carried by each decoded entry, keyed by full identity.
    pub fingerprints: BTreeMap<StateIdentity, TypeFingerprint>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SnapshotCodecError {
    Invalid(&'static str),
    Limit(&'static str),
    DuplicateIdentity,
    RecordsOutOfOrder,
    MissingFingerprint(nexa_bytecode::StateId),
    UnsupportedValueTag(u8),
    UnsupportedPortableValue,
    Reconciliation(nexa_program::StateTransferError),
    /// Snapshot-seed generation expectation did not match the decoded
    /// header (or, at the FFI layer, the candidate program generation).
    GenerationMismatch {
        expected: u64,
        actual: u64,
    },
    /// Snapshot-seed state-revision expectation did not match the decoded
    /// header.
    StateRevisionMismatch {
        expected: u64,
        actual: u64,
    },
}

impl fmt::Display for SnapshotCodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => write!(formatter, "invalid NXVS snapshot: {reason}"),
            Self::Limit(reason) => write!(formatter, "NXVS snapshot limit exceeded: {reason}"),
            Self::DuplicateIdentity => formatter.write_str("duplicate state identity in snapshot"),
            Self::RecordsOutOfOrder => {
                formatter.write_str("snapshot records are not in strictly sorted order")
            }
            Self::MissingFingerprint(id) => {
                write!(
                    formatter,
                    "no type fingerprint for state declaration {id:?}"
                )
            }
            Self::UnsupportedValueTag(tag) => {
                write!(formatter, "unsupported NXVS value tag {tag}")
            }
            Self::UnsupportedPortableValue => {
                formatter.write_str("portable value has no VM representation")
            }
            Self::Reconciliation(error) => {
                write!(formatter, "state reconciliation failed: {error}")
            }
            Self::GenerationMismatch { expected, actual } => write!(
                formatter,
                "NXVS snapshot generation mismatch: expected {expected}, actual {actual}"
            ),
            Self::StateRevisionMismatch { expected, actual } => write!(
                formatter,
                "NXVS snapshot state revision mismatch: expected {expected}, actual {actual}"
            ),
        }
    }
}

impl std::error::Error for SnapshotCodecError {}

impl From<nexa_program::StateTransferError> for SnapshotCodecError {
    fn from(error: nexa_program::StateTransferError) -> Self {
        Self::Reconciliation(error)
    }
}

fn encode_inner(
    value: &Value,
    depth: usize,
    out: &mut Vec<u8>,
    heap: &BTreeMap<u64, HeapObject>,
) -> Result<(), SnapshotCodecError> {
    if depth > MAX_SNAPSHOT_VALUE_DEPTH {
        return Err(SnapshotCodecError::Limit("state value nesting depth"));
    }
    match value {
        Value::Bool(v) => {
            out.push(TAG_BOOL);
            out.push(u8::from(*v));
        }
        Value::I32(v) => {
            out.push(TAG_I32);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Value::I64(v) => {
            out.push(TAG_I64);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Value::F64(v) => {
            out.push(TAG_F64);
            out.extend_from_slice(&v.to_le_bytes());
        }
        Value::String(v) => {
            out.push(TAG_UTF8);
            let len = u32::try_from(v.len())
                .map_err(|_| SnapshotCodecError::Limit("single state value bytes"))?;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(v.as_bytes());
        }
        Value::Bytes(v) => {
            out.push(TAG_BYTES);
            let len = u32::try_from(v.len())
                .map_err(|_| SnapshotCodecError::Limit("single state value bytes"))?;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(v);
        }
        Value::Record { type_id, fields } => {
            if fields.len() > MAX_SNAPSHOT_COLLECTION_ITEMS {
                return Err(SnapshotCodecError::Limit("state record field count"));
            }
            out.push(INNER_TAG_RECORD);
            out.extend_from_slice(&type_id.to_le_bytes());
            out.extend_from_slice(&(fields.len() as u32).to_le_bytes());
            for field in fields {
                encode_inner(field, depth + 1, out, heap)?;
            }
        }
        Value::Enum {
            type_id,
            variant,
            payload,
        } => {
            out.push(INNER_TAG_ENUM);
            out.extend_from_slice(&type_id.to_le_bytes());
            out.extend_from_slice(&variant.to_le_bytes());
            match payload {
                None => out.push(0),
                Some(payload) => {
                    out.push(1);
                    encode_inner(payload, depth + 1, out, heap)?;
                }
            }
        }
        Value::List(items) => {
            if items.len() > MAX_SNAPSHOT_COLLECTION_ITEMS {
                return Err(SnapshotCodecError::Limit("state list item count"));
            }
            out.push(INNER_TAG_LIST);
            out.extend_from_slice(&(items.len() as u32).to_le_bytes());
            for item in items {
                encode_inner(item, depth + 1, out, heap)?;
            }
        }
        Value::Optional(payload) => {
            out.push(INNER_TAG_OPTIONAL);
            match payload {
                None => out.push(0),
                Some(payload) => {
                    out.push(1);
                    encode_inner(payload, depth + 1, out, heap)?;
                }
            }
        }
        Value::Object { type_id, id } => {
            // Heap objects expand inline (identity + fields). Cyclic
            // graphs fail closed at the depth bound below.
            let object = heap
                .get(id)
                .ok_or(SnapshotCodecError::Invalid("dangling heap object"))?;
            if object.type_id != *type_id {
                return Err(SnapshotCodecError::Invalid(
                    "heap object type does not match its handle",
                ));
            }
            if object.fields.len() > MAX_SNAPSHOT_COLLECTION_ITEMS {
                return Err(SnapshotCodecError::Limit("state object field count"));
            }
            out.push(INNER_TAG_OBJECT);
            out.extend_from_slice(&type_id.to_le_bytes());
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&(object.fields.len() as u32).to_le_bytes());
            for field in &object.fields {
                encode_inner(field, depth + 1, out, heap)?;
            }
        }
        Value::Closure { function, captures } => {
            if captures.len() > MAX_SNAPSHOT_COLLECTION_ITEMS {
                return Err(SnapshotCodecError::Limit("closure capture count"));
            }
            out.push(INNER_TAG_CLOSURE);
            out.extend_from_slice(&function.0.to_le_bytes());
            out.extend_from_slice(&(captures.len() as u32).to_le_bytes());
            for capture in captures {
                encode_inner(capture, depth + 1, out, heap)?;
            }
        }
    }
    Ok(())
}

fn append_payload(
    value: &Value,
    heap: &BTreeMap<u64, HeapObject>,
    out: &mut Vec<u8>,
) -> Result<u8, SnapshotCodecError> {
    let tag = match value {
        Value::Bool(v) => {
            out.push(u8::from(*v));
            TAG_BOOL
        }
        Value::I32(v) => {
            out.extend_from_slice(&v.to_le_bytes());
            TAG_I32
        }
        Value::I64(v) => {
            out.extend_from_slice(&v.to_le_bytes());
            TAG_I64
        }
        Value::F64(v) => {
            out.extend_from_slice(&v.to_le_bytes());
            TAG_F64
        }
        Value::String(v) => {
            out.extend_from_slice(v.as_bytes());
            TAG_UTF8
        }
        Value::Bytes(v) => {
            out.extend_from_slice(v);
            TAG_BYTES
        }
        _ => {
            encode_inner(value, 0, out, heap)?;
            TAG_COMPOSITE
        }
    };
    Ok(tag)
}

/// Append the payload to a caller-owned frame, returning the outer value tag.
pub fn append_portable_value(value: &Value, out: &mut Vec<u8>) -> Result<u8, SnapshotCodecError> {
    append_payload(value, &BTreeMap::new(), out)
}

fn decode_inner(
    tag: u8,
    reader: &mut Reader<'_>,
    depth: usize,
    heap: &mut BTreeMap<u64, HeapObject>,
) -> Result<Value, SnapshotCodecError> {
    if depth > MAX_SNAPSHOT_VALUE_DEPTH {
        return Err(SnapshotCodecError::Limit("state value nesting depth"));
    }
    match tag {
        TAG_BOOL => match reader.u8()? {
            0 => Ok(Value::Bool(false)),
            1 => Ok(Value::Bool(true)),
            _ => Err(SnapshotCodecError::Invalid("bool payload")),
        },
        TAG_I32 => {
            let bytes: [u8; 4] = reader.take(4)?.try_into().expect("4 bytes");
            Ok(Value::I32(i32::from_le_bytes(bytes)))
        }
        TAG_I64 => {
            let bytes: [u8; 8] = reader.take(8)?.try_into().expect("8 bytes");
            Ok(Value::I64(i64::from_le_bytes(bytes)))
        }
        TAG_F64 => {
            let bytes: [u8; 8] = reader.take(8)?.try_into().expect("8 bytes");
            Ok(Value::F64(f64::from_le_bytes(bytes)))
        }
        TAG_UTF8 => {
            let len = reader.u32()? as usize;
            if len > MAX_STATE_VALUE_BYTES {
                return Err(SnapshotCodecError::Limit("single state value bytes"));
            }
            let text = std::str::from_utf8(reader.take(len)?)
                .map_err(|_| SnapshotCodecError::Invalid("utf8 payload"))?;
            Ok(Value::String(text.to_owned()))
        }
        TAG_BYTES => {
            let len = reader.u32()? as usize;
            if len > MAX_STATE_VALUE_BYTES {
                return Err(SnapshotCodecError::Limit("single state value bytes"));
            }
            Ok(Value::Bytes(reader.take(len)?.to_vec()))
        }
        INNER_TAG_RECORD => {
            let type_id = reader.u32()?;
            let count = reader.u32()? as usize;
            if count > MAX_SNAPSHOT_COLLECTION_ITEMS {
                return Err(SnapshotCodecError::Limit("state record field count"));
            }
            // Every field carries at least a tag byte; reject impossible
            // counts before allocating for them.
            if count > reader.remaining() {
                return Err(SnapshotCodecError::Invalid(
                    "record field count exceeds payload",
                ));
            }
            let mut fields = Vec::with_capacity(count);
            for _ in 0..count {
                let field_tag = reader.u8()?;
                fields.push(decode_inner(field_tag, reader, depth + 1, heap)?);
            }
            Ok(Value::Record { type_id, fields })
        }
        INNER_TAG_ENUM => {
            let type_id = reader.u32()?;
            let variant = reader.u32()?;
            let payload = match reader.u8()? {
                0 => None,
                1 => {
                    let payload_tag = reader.u8()?;
                    Some(Box::new(decode_inner(
                        payload_tag,
                        reader,
                        depth + 1,
                        heap,
                    )?))
                }
                _ => return Err(SnapshotCodecError::Invalid("enum payload tag")),
            };
            Ok(Value::Enum {
                type_id,
                variant,
                payload,
            })
        }
        INNER_TAG_LIST => {
            let count = reader.u32()? as usize;
            if count > MAX_SNAPSHOT_COLLECTION_ITEMS {
                return Err(SnapshotCodecError::Limit("state list item count"));
            }
            if count > reader.remaining() {
                return Err(SnapshotCodecError::Invalid("list count exceeds payload"));
            }
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                let item_tag = reader.u8()?;
                items.push(decode_inner(item_tag, reader, depth + 1, heap)?);
            }
            Ok(Value::List(items))
        }
        INNER_TAG_OPTIONAL => {
            let payload = match reader.u8()? {
                0 => None,
                1 => {
                    let payload_tag = reader.u8()?;
                    Some(Box::new(decode_inner(
                        payload_tag,
                        reader,
                        depth + 1,
                        heap,
                    )?))
                }
                _ => return Err(SnapshotCodecError::Invalid("optional payload tag")),
            };
            Ok(Value::Optional(payload))
        }
        INNER_TAG_OBJECT => {
            let type_id = reader.u32()?;
            let id = reader.u64()?;
            let count = reader.u32()? as usize;
            if id == 0 {
                return Err(SnapshotCodecError::Invalid("heap object identity zero"));
            }
            if count > MAX_SNAPSHOT_COLLECTION_ITEMS {
                return Err(SnapshotCodecError::Limit("state object field count"));
            }
            if count > reader.remaining() {
                return Err(SnapshotCodecError::Invalid(
                    "object field count exceeds payload",
                ));
            }
            let mut fields = Vec::with_capacity(count);
            for _ in 0..count {
                let field_tag = reader.u8()?;
                fields.push(decode_inner(field_tag, reader, depth + 1, heap)?);
            }
            // Aliasing: the first encoding of an identity wins; later
            // repeats decode their fields (to stay in frame) but do
            // not replace the adopted object.
            if !heap.contains_key(&id) {
                if heap.len() >= crate::MAX_HEAP_OBJECTS {
                    return Err(SnapshotCodecError::Limit("snapshot heap object count"));
                }
                heap.insert(id, HeapObject { type_id, fields });
            }
            Ok(Value::Object { type_id, id })
        }
        INNER_TAG_CLOSURE => {
            let function = nexa_bytecode::FunctionId(reader.u32()?);
            let count = reader.u32()? as usize;
            if count > crate::MAX_CLOSURE_CAPTURES {
                return Err(SnapshotCodecError::Limit("closure capture count"));
            }
            if count > reader.remaining() {
                return Err(SnapshotCodecError::Invalid(
                    "closure capture count exceeds payload",
                ));
            }
            let mut captures = Vec::with_capacity(count);
            for _ in 0..count {
                let capture_tag = reader.u8()?;
                captures.push(decode_inner(capture_tag, reader, depth + 1, heap)?);
            }
            Ok(Value::Closure { function, captures })
        }
        other => Err(SnapshotCodecError::UnsupportedValueTag(other)),
    }
}

fn decode_value(
    tag: u8,
    payload: &[u8],
    allow_composite: bool,
    heap: &mut BTreeMap<u64, HeapObject>,
) -> Result<Value, SnapshotCodecError> {
    match tag {
        TAG_BOOL => match payload {
            [0] => Ok(Value::Bool(false)),
            [1] => Ok(Value::Bool(true)),
            _ => Err(SnapshotCodecError::Invalid("bool payload")),
        },
        TAG_I32 => {
            let bytes: [u8; 4] = payload
                .try_into()
                .map_err(|_| SnapshotCodecError::Invalid("i32 payload length"))?;
            Ok(Value::I32(i32::from_le_bytes(bytes)))
        }
        TAG_I64 => {
            let bytes: [u8; 8] = payload
                .try_into()
                .map_err(|_| SnapshotCodecError::Invalid("i64 payload length"))?;
            Ok(Value::I64(i64::from_le_bytes(bytes)))
        }
        TAG_F64 => {
            let bytes: [u8; 8] = payload
                .try_into()
                .map_err(|_| SnapshotCodecError::Invalid("f64 payload length"))?;
            Ok(Value::F64(f64::from_le_bytes(bytes)))
        }
        TAG_UTF8 => {
            let text = std::str::from_utf8(payload)
                .map_err(|_| SnapshotCodecError::Invalid("utf8 payload"))?;
            Ok(Value::String(text.to_owned()))
        }
        TAG_BYTES => Ok(Value::Bytes(payload.to_vec())),
        TAG_COMPOSITE if allow_composite => {
            let mut reader = Reader {
                bytes: payload,
                offset: 0,
            };
            let root_tag = reader.u8()?;
            // Canonical composite payloads root at a composite node and
            // consume the payload exactly; scalar roots belong under
            // their scalar outer tags.
            if !matches!(
                root_tag,
                INNER_TAG_RECORD
                    | INNER_TAG_ENUM
                    | INNER_TAG_LIST
                    | INNER_TAG_OPTIONAL
                    | INNER_TAG_OBJECT
                    | INNER_TAG_CLOSURE
            ) {
                return Err(SnapshotCodecError::Invalid("composite payload root tag"));
            }
            let value = decode_inner(root_tag, &mut reader, 0, heap)?;
            if !reader.done() {
                return Err(SnapshotCodecError::Invalid(
                    "composite payload trailing bytes",
                ));
            }
            Ok(value)
        }
        other => Err(SnapshotCodecError::UnsupportedValueTag(other)),
    }
}

/// Encode one value with the generic portable TLV codec (scalar tags
/// plus the composite extension), for FFI/native marshalling of typed
/// plugin arguments, results, and failure payloads. Heap objects and
/// closures cannot cross this boundary (no heap store is supplied).
pub fn encode_portable_value(value: &Value) -> Result<(u8, Vec<u8>), SnapshotCodecError> {
    let mut out = Vec::new();
    let tag = append_portable_value(value, &mut out)?;
    Ok((tag, out))
}

/// Decode one value encoded by [`encode_portable_value`].
pub fn decode_portable_value(tag: u8, payload: &[u8]) -> Result<Value, SnapshotCodecError> {
    decode_value(tag, payload, true, &mut BTreeMap::new())
}

/// Encode the current VM state as NXVS v2. Every entry must belong to a
/// declaration of `program` (for its type fingerprint); entries are emitted
/// sorted by complete `StateIdentity`, so distinct mounted instances and
/// collection items of one declaration never collide.
pub fn encode_state_snapshot(
    state: &VmState,
    program: &VerifiedProgram,
    generation: u64,
    state_revision: u64,
) -> Result<Vec<u8>, SnapshotCodecError> {
    if state.len() > MAX_PORTABLE_SNAPSHOT_SLOTS {
        return Err(SnapshotCodecError::Limit("snapshot slot count"));
    }
    let mut out = Vec::with_capacity(SNAPSHOT_HEADER_BYTES + state.len() * 61);
    out.extend_from_slice(b"NXVS");
    out.extend_from_slice(&SNAPSHOT_V2_MAJOR.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(SNAPSHOT_HEADER_BYTES as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(&state_revision.to_le_bytes());
    out.extend_from_slice(&(state.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // patched total length

    for (identity, value) in state.iter() {
        identity.validate().map_err(|error| match error {
            nexa_program::StateTransferError::Limit(reason) => SnapshotCodecError::Limit(reason),
            other => SnapshotCodecError::Reconciliation(other),
        })?;
        let Some(fingerprint) = program.state_fingerprint(identity.state_declaration) else {
            return Err(SnapshotCodecError::MissingFingerprint(
                identity.state_declaration,
            ));
        };
        fn checked_len(current: usize, extra: usize) -> Result<(), SnapshotCodecError> {
            let next = current
                .checked_add(extra)
                .ok_or(SnapshotCodecError::Limit("snapshot total bytes"))?;
            if next > MAX_SNAPSHOT_TOTAL_BYTES {
                return Err(SnapshotCodecError::Limit("snapshot total bytes"));
            }
            Ok(())
        }
        checked_len(out.len(), 4 + 4 + 8)?;
        out.extend_from_slice(&identity.state_declaration.0.to_le_bytes());
        out.extend_from_slice(&identity.declaration_owner.0.to_le_bytes());
        out.extend_from_slice(&identity.mounted_instance.to_le_bytes());
        match &identity.collection_item_key {
            None => out.push(0),
            Some(CollectionItemKey::I64(v)) => {
                out.push(1);
                out.extend_from_slice(&v.to_le_bytes());
            }
            Some(CollectionItemKey::U64(v)) => {
                out.push(2);
                out.extend_from_slice(&v.to_le_bytes());
            }
            Some(CollectionItemKey::String(v)) => {
                out.push(3);
                out.extend_from_slice(&(v.len() as u32).to_le_bytes());
                out.extend_from_slice(v.as_bytes());
            }
        }
        checked_len(out.len(), 4 + identity.app.len())?;
        out.extend_from_slice(&(identity.app.len() as u32).to_le_bytes());
        out.extend_from_slice(identity.app.as_bytes());
        checked_len(out.len(), 40)?;
        out.extend_from_slice(&fingerprint.0);
        let start = out.len();
        out.extend_from_slice(&[0; 8]);
        let tag = append_payload(value, state.heap_map(), &mut out)?;
        let len = out.len() - start - 8;
        if len > MAX_STATE_VALUE_BYTES {
            return Err(SnapshotCodecError::Limit("single state value bytes"));
        }
        checked_len(out.len(), 0)?;
        out[start] = tag;
        out[start + 4..start + 8].copy_from_slice(&(len as u32).to_le_bytes());
    }
    if out.len() > MAX_SNAPSHOT_TOTAL_BYTES {
        return Err(SnapshotCodecError::Limit("snapshot total bytes"));
    }
    let total =
        u32::try_from(out.len()).map_err(|_| SnapshotCodecError::Limit("snapshot bytes"))?;
    out[36..SNAPSHOT_HEADER_BYTES].copy_from_slice(&total.to_le_bytes());
    Ok(out)
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], SnapshotCodecError> {
        let end = self
            .offset
            .checked_add(count)
            .ok_or(SnapshotCodecError::Invalid("length overflow"))?;
        let slice = self
            .bytes
            .get(self.offset..end)
            .ok_or(SnapshotCodecError::Invalid("truncated snapshot"))?;
        self.offset = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, SnapshotCodecError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, SnapshotCodecError> {
        let bytes: [u8; 2] = self.take(2)?.try_into().expect("2 bytes");
        Ok(u16::from_le_bytes(bytes))
    }
    fn u32(&mut self) -> Result<u32, SnapshotCodecError> {
        let bytes: [u8; 4] = self.take(4)?.try_into().expect("4 bytes");
        Ok(u32::from_le_bytes(bytes))
    }
    fn u64(&mut self) -> Result<u64, SnapshotCodecError> {
        let bytes: [u8; 8] = self.take(8)?.try_into().expect("8 bytes");
        Ok(u64::from_le_bytes(bytes))
    }
    fn i64(&mut self) -> Result<i64, SnapshotCodecError> {
        let bytes: [u8; 8] = self.take(8)?.try_into().expect("8 bytes");
        Ok(i64::from_le_bytes(bytes))
    }
    fn utf8(&mut self, max: u32) -> Result<String, SnapshotCodecError> {
        let length = self.u32()?;
        if length > max {
            return Err(SnapshotCodecError::Limit("identity string bytes"));
        }
        let bytes = self.take(length as usize)?;
        let text = std::str::from_utf8(bytes)
            .map_err(|_| SnapshotCodecError::Invalid("identity string utf8"))?;
        Ok(text.to_owned())
    }
    fn done(&self) -> bool {
        self.offset == self.bytes.len()
    }
    fn remaining(&self) -> usize {
        self.bytes.len() - self.offset
    }
}

/// Decode an NXVS v1 or v2 snapshot. `app_identity` supplies the app
/// component for v1 records, upgraded to the canonical identity
/// (mounted instance 0, no collection item key); v2 records carry their own.
pub fn decode_state_snapshot(
    bytes: &[u8],
    app_identity: &str,
) -> Result<DecodedStateSnapshot, SnapshotCodecError> {
    if bytes.len() > MAX_SNAPSHOT_TOTAL_BYTES {
        return Err(SnapshotCodecError::Limit("snapshot total bytes"));
    }
    let mut reader = Reader { bytes, offset: 0 };
    if reader.take(4)? != b"NXVS" {
        return Err(SnapshotCodecError::Invalid("magic"));
    }
    let major = reader.u16()?;
    if reader.u16()? != 0 {
        return Err(SnapshotCodecError::Invalid("minor version"));
    }
    if major != SNAPSHOT_V1_MAJOR && major != SNAPSHOT_V2_MAJOR {
        return Err(SnapshotCodecError::Invalid("major version"));
    }
    if reader.u32()? as usize != SNAPSHOT_HEADER_BYTES {
        return Err(SnapshotCodecError::Invalid("header size"));
    }
    if reader.u32()? != 0 {
        return Err(SnapshotCodecError::Invalid("flags"));
    }
    let generation = reader.u64()?;
    let state_revision = reader.u64()?;
    let entry_count = reader.u32()? as usize;
    if entry_count > MAX_PORTABLE_SNAPSHOT_SLOTS {
        return Err(SnapshotCodecError::Limit("snapshot slot count"));
    }
    if reader.u32()? as usize != bytes.len() {
        return Err(SnapshotCodecError::Invalid("total length"));
    }

    let mut state = VmState::new();
    // ABI 10 heap objects decoded from records adopt into the restored
    // store after the loop (identities preserved for aliasing).
    let mut decoded_heap: BTreeMap<u64, HeapObject> = BTreeMap::new();
    let mut fingerprints = BTreeMap::new();
    let mut previous_v1: Option<nexa_bytecode::StateId> = None;
    let mut previous_v2: Option<StateIdentity> = None;
    for _ in 0..entry_count {
        let (identity, fingerprint, value) = if major == SNAPSHOT_V1_MAJOR {
            let state_declaration = nexa_bytecode::StateId(reader.u32()?);
            let declaration_owner = DeclarationId(reader.u32()?);
            let fp_bytes: [u8; 32] = reader.take(32)?.try_into().expect("32 bytes");
            let tag = reader.u8()?;
            if reader.take(3)? != [0, 0, 0] {
                return Err(SnapshotCodecError::Invalid("reserved bytes"));
            }
            let payload_length = reader.u32()? as usize;
            if payload_length > MAX_STATE_VALUE_BYTES {
                return Err(SnapshotCodecError::Limit("single state value bytes"));
            }
            let value = decode_value(tag, reader.take(payload_length)?, false, &mut decoded_heap)?;
            if previous_v1.is_some_and(|prev| prev >= state_declaration) {
                return Err(SnapshotCodecError::RecordsOutOfOrder);
            }
            previous_v1 = Some(state_declaration);
            (
                StateIdentity {
                    app: app_identity.to_owned(),
                    declaration_owner,
                    mounted_instance: 0,
                    collection_item_key: None,
                    state_declaration,
                },
                TypeFingerprint(fp_bytes),
                value,
            )
        } else {
            let state_declaration = nexa_bytecode::StateId(reader.u32()?);
            let declaration_owner = DeclarationId(reader.u32()?);
            let mounted_instance = reader.u64()?;
            let collection_item_key = match reader.u8()? {
                0 => None,
                1 => Some(CollectionItemKey::I64(reader.i64()?)),
                2 => Some(CollectionItemKey::U64(reader.u64()?)),
                3 => Some(CollectionItemKey::String(reader.utf8(MAX_ITEM_KEY_BYTES)?)),
                _ => return Err(SnapshotCodecError::Invalid("collection item key tag")),
            };
            let app = reader.utf8(MAX_APP_BYTES)?;
            let fp_bytes: [u8; 32] = reader.take(32)?.try_into().expect("32 bytes");
            let tag = reader.u8()?;
            if reader.take(3)? != [0, 0, 0] {
                return Err(SnapshotCodecError::Invalid("reserved bytes"));
            }
            let payload_length = reader.u32()? as usize;
            if payload_length > MAX_STATE_VALUE_BYTES {
                return Err(SnapshotCodecError::Limit("single state value bytes"));
            }
            let value = decode_value(tag, reader.take(payload_length)?, true, &mut decoded_heap)?;
            let identity = StateIdentity {
                app,
                declaration_owner,
                mounted_instance,
                collection_item_key,
                state_declaration,
            };
            match &previous_v2 {
                Some(prev) if prev == &identity => {
                    return Err(SnapshotCodecError::DuplicateIdentity);
                }
                Some(prev) if prev > &identity => {
                    return Err(SnapshotCodecError::RecordsOutOfOrder);
                }
                _ => {}
            }
            previous_v2 = Some(identity.clone());
            (identity, TypeFingerprint(fp_bytes), value)
        };
        identity.validate().map_err(SnapshotCodecError::from)?;
        if fingerprints.insert(identity.clone(), fingerprint).is_some() {
            return Err(SnapshotCodecError::DuplicateIdentity);
        }
        state.set(identity, value);
    }
    if !reader.done() {
        return Err(SnapshotCodecError::Invalid("trailing bytes"));
    }
    for (id, object) in decoded_heap {
        state.heap_adopt(id, object);
    }
    Ok(DecodedStateSnapshot {
        generation,
        state_revision,
        state,
        fingerprints,
    })
}

/// Mirrors the failure conditions of [`value_to_portable_inner`] (nesting
/// depth and record field count) without converting, so the reconcile fast
/// path can prove the portable round-trip would have succeeded.
fn portable_conversion_within_limits(
    value: &Value,
    depth: usize,
    heap: &BTreeMap<u64, HeapObject>,
) -> bool {
    if depth > MAX_SNAPSHOT_VALUE_DEPTH {
        return false;
    }
    match value {
        Value::Record { fields, .. } => {
            u32::try_from(fields.len()).is_ok()
                && fields
                    .iter()
                    .all(|field| portable_conversion_within_limits(field, depth + 1, heap))
        }
        Value::Enum { payload, .. } => payload
            .as_ref()
            .is_none_or(|payload| portable_conversion_within_limits(payload, depth + 1, heap)),
        Value::List(items) => items
            .iter()
            .all(|item| portable_conversion_within_limits(item, depth + 1, heap)),
        Value::Optional(inner) => inner
            .as_ref()
            .is_none_or(|inner| portable_conversion_within_limits(inner, depth + 1, heap)),
        Value::Object { id, .. } => heap.get(id).is_some_and(|object| {
            u32::try_from(object.fields.len()).is_ok()
                && object
                    .fields
                    .iter()
                    .all(|field| portable_conversion_within_limits(field, depth + 1, heap))
        }),
        // Closures have no portable representation; the round-trip
        // would fail, so the fast path must not claim identity.
        Value::Closure { .. } => false,
        _ => true,
    }
}

fn value_to_portable_inner(
    value: &Value,
    depth: usize,
    heap: &BTreeMap<u64, HeapObject>,
) -> Result<PortableStateValue, SnapshotCodecError> {
    // `PortableStateValue` identifies record/enum types by the slot's type
    // fingerprint plus declaration-order field/variant indexes, not by the
    // VM's program-local descriptor `type_id`. Conversion out therefore
    // enumerates record fields (field_id = declaration index) and keeps
    // the enum variant index; the reverse conversion re-derives `type_id`
    // type-awarely from the receiving program's descriptors (below), which
    // also adapts values to a candidate program whose descriptor IDs moved
    // while its canonical type (fingerprint) stayed the same.
    if depth > MAX_SNAPSHOT_VALUE_DEPTH {
        return Err(SnapshotCodecError::Limit("state value nesting depth"));
    }
    match value {
        Value::Bool(v) => Ok(PortableStateValue::Bool(*v)),
        Value::I32(v) => Ok(PortableStateValue::I32(*v)),
        Value::I64(v) => Ok(PortableStateValue::I64(*v)),
        Value::F64(v) => Ok(PortableStateValue::F64(*v)),
        Value::String(v) => Ok(PortableStateValue::String(v.clone())),
        Value::Bytes(v) => Ok(PortableStateValue::Bytes(v.clone())),
        Value::Record { fields, .. } => {
            let mut portable = Vec::with_capacity(fields.len());
            for (index, field) in fields.iter().enumerate() {
                let field_id = u32::try_from(index)
                    .map_err(|_| SnapshotCodecError::Limit("state record field count"))?;
                portable.push(PortableStateField {
                    field_id,
                    value: value_to_portable_inner(field, depth + 1, heap)?,
                });
            }
            Ok(PortableStateValue::Record(portable))
        }
        Value::Enum {
            variant, payload, ..
        } => Ok(PortableStateValue::Enum {
            variant_id: *variant,
            payload: portable_payload(payload, depth, heap)?,
        }),
        Value::List(items) => {
            let mut portable = Vec::with_capacity(items.len());
            for item in items {
                portable.push(value_to_portable_inner(item, depth + 1, heap)?);
            }
            Ok(PortableStateValue::List(portable))
        }
        Value::Optional(inner) => Ok(PortableStateValue::Optional(match inner {
            None => None,
            Some(inner) => Some(Box::new(value_to_portable_inner(inner, depth + 1, heap)?)),
        })),
        Value::Object { type_id, id } => {
            let object = heap
                .get(id)
                .ok_or(SnapshotCodecError::UnsupportedPortableValue)?;
            let mut fields = Vec::with_capacity(object.fields.len());
            for (index, field) in object.fields.iter().enumerate() {
                let field_id = u32::try_from(index)
                    .map_err(|_| SnapshotCodecError::Limit("state object field count"))?;
                fields.push(PortableStateField {
                    field_id,
                    value: value_to_portable_inner(field, depth + 1, heap)?,
                });
            }
            Ok(PortableStateValue::HeapObject {
                type_id: *type_id,
                id: *id,
                fields,
            })
        }
        // Closures deliberately have no portable snapshot form (they
        // capture host-program functions); NXVS carries them instead.
        Value::Closure { .. } => Err(SnapshotCodecError::UnsupportedPortableValue),
    }
}

fn portable_payload(
    payload: &Option<Box<Value>>,
    depth: usize,
    heap: &BTreeMap<u64, HeapObject>,
) -> Result<Option<Box<PortableStateValue>>, SnapshotCodecError> {
    match payload {
        None => Ok(None),
        Some(payload) => Ok(Some(Box::new(value_to_portable_inner(
            payload,
            depth + 1,
            heap,
        )?))),
    }
}

fn value_to_portable(
    value: &Value,
    heap: &BTreeMap<u64, HeapObject>,
) -> Result<PortableStateValue, SnapshotCodecError> {
    value_to_portable_inner(value, 0, heap)
}

fn check_scalar_expected(
    expected: Option<&RegisterType>,
    scalar: RegisterType,
) -> Result<(), SnapshotCodecError> {
    match expected {
        None => Ok(()),
        Some(RegisterType::Optional(_)) => Err(SnapshotCodecError::UnsupportedPortableValue),
        Some(actual) if *actual == scalar => Ok(()),
        Some(_) => Err(SnapshotCodecError::Invalid("portable value type mismatch")),
    }
}

fn value_from_portable_typed(
    value: &PortableStateValue,
    expected: Option<&RegisterType>,
    types: &std::collections::BTreeMap<u32, TypeKind>,
    depth: usize,
    heap: &mut BTreeMap<u64, HeapObject>,
) -> Result<Value, SnapshotCodecError> {
    if depth > MAX_SNAPSHOT_VALUE_DEPTH {
        return Err(SnapshotCodecError::Limit("state value nesting depth"));
    }
    match value {
        // Legacy nulls restore only as nil optionals; bare nulls have
        // no VM representation and fail closed as before.
        PortableStateValue::Null => match expected {
            Some(RegisterType::Optional(_)) => Ok(Value::Optional(None)),
            _ => Err(SnapshotCodecError::UnsupportedPortableValue),
        },
        PortableStateValue::Optional(payload) => {
            let inner_expected: Option<RegisterType> = match expected {
                Some(RegisterType::Optional(inner)) => Some((**inner).clone()),
                Some(_) => {
                    return Err(SnapshotCodecError::Invalid("portable value type mismatch"));
                }
                None => None,
            };
            match payload {
                None => Ok(Value::Optional(None)),
                Some(payload) => Ok(Value::Optional(Some(Box::new(value_from_portable_typed(
                    payload,
                    inner_expected.as_ref(),
                    types,
                    depth + 1,
                    heap,
                )?)))),
            }
        }
        PortableStateValue::HeapObject { id, fields, .. } => {
            // The receiving program's class descriptor (from the slot's
            // expected type) is authoritative for the handle's type_id;
            // the encoding program's id is not trusted across programs.
            let Some(RegisterType::Object(type_id)) = expected else {
                return match expected {
                    Some(RegisterType::Optional(_)) => {
                        Err(SnapshotCodecError::UnsupportedPortableValue)
                    }
                    Some(_) => Err(SnapshotCodecError::Invalid("portable value type mismatch")),
                    None => Err(SnapshotCodecError::UnsupportedPortableValue),
                };
            };
            if *id == 0 {
                return Err(SnapshotCodecError::Invalid("heap object identity zero"));
            }
            let Some(TypeKind::Class(declared)) = types.get(type_id) else {
                return Err(SnapshotCodecError::UnsupportedPortableValue);
            };
            if fields.len() != declared.len() {
                return Err(SnapshotCodecError::Invalid("object field count mismatch"));
            }
            let mut converted = Vec::with_capacity(fields.len());
            for (field, declared_field) in fields.iter().zip(declared.iter()) {
                let field_expected =
                    crate::descriptor_register_type(declared_field.type_id, types, 0)
                        .ok_or(SnapshotCodecError::UnsupportedPortableValue)?;
                converted.push(value_from_portable_typed(
                    &field.value,
                    Some(&field_expected),
                    types,
                    depth + 1,
                    heap,
                )?);
            }
            // Aliasing: first adoption of an identity wins.
            heap.entry(*id).or_insert(HeapObject {
                type_id: *type_id,
                fields: converted,
            });
            Ok(Value::Object {
                type_id: *type_id,
                id: *id,
            })
        }
        PortableStateValue::Bool(v) => {
            check_scalar_expected(expected, RegisterType::Bool)?;
            Ok(Value::Bool(*v))
        }
        PortableStateValue::I32(v) => {
            check_scalar_expected(expected, RegisterType::I32)?;
            Ok(Value::I32(*v))
        }
        PortableStateValue::I64(v) => {
            check_scalar_expected(expected, RegisterType::I64)?;
            Ok(Value::I64(*v))
        }
        PortableStateValue::F64(v) => {
            check_scalar_expected(expected, RegisterType::F64)?;
            Ok(Value::F64(*v))
        }
        PortableStateValue::String(v) => {
            check_scalar_expected(expected, RegisterType::String)?;
            Ok(Value::String(v.clone()))
        }
        PortableStateValue::Bytes(v) => {
            check_scalar_expected(expected, RegisterType::Bytes)?;
            Ok(Value::Bytes(v.clone()))
        }
        PortableStateValue::List(items) => {
            let element_expected = match expected {
                None => None,
                Some(RegisterType::List(element)) => Some(element.as_ref()),
                Some(RegisterType::Optional(_)) => {
                    return Err(SnapshotCodecError::UnsupportedPortableValue);
                }
                Some(_) => {
                    return Err(SnapshotCodecError::Invalid("portable value type mismatch"));
                }
            };
            let mut converted = Vec::with_capacity(items.len());
            for item in items {
                converted.push(value_from_portable_typed(
                    item,
                    element_expected,
                    types,
                    depth + 1,
                    heap,
                )?);
            }
            Ok(Value::List(converted))
        }
        PortableStateValue::Record(fields) => {
            // Without a nominal expected type there is no descriptor
            // `type_id` to assign, so the value is genuinely
            // unrepresentable as a VM value.
            let Some(RegisterType::ValueType(type_id)) = expected else {
                return match expected {
                    Some(RegisterType::Optional(_)) => {
                        Err(SnapshotCodecError::UnsupportedPortableValue)
                    }
                    Some(_) => Err(SnapshotCodecError::Invalid("portable value type mismatch")),
                    None => Err(SnapshotCodecError::UnsupportedPortableValue),
                };
            };
            let Some(TypeKind::Record(declared)) = types.get(type_id) else {
                return Err(SnapshotCodecError::UnsupportedPortableValue);
            };
            if fields.len() != declared.len() {
                return Err(SnapshotCodecError::Invalid("record field count mismatch"));
            }
            let mut converted = Vec::with_capacity(fields.len());
            for (field, declared_field) in fields.iter().zip(declared.iter()) {
                let field_expected =
                    crate::descriptor_register_type(declared_field.type_id, types, 0)
                        .ok_or(SnapshotCodecError::UnsupportedPortableValue)?;
                converted.push(value_from_portable_typed(
                    &field.value,
                    Some(&field_expected),
                    types,
                    depth + 1,
                    heap,
                )?);
            }
            Ok(Value::Record {
                type_id: *type_id,
                fields: converted,
            })
        }
        PortableStateValue::Enum {
            variant_id,
            payload,
        } => {
            let Some(RegisterType::ValueType(type_id)) = expected else {
                return match expected {
                    Some(RegisterType::Optional(_)) => {
                        Err(SnapshotCodecError::UnsupportedPortableValue)
                    }
                    Some(_) => Err(SnapshotCodecError::Invalid("portable value type mismatch")),
                    None => Err(SnapshotCodecError::UnsupportedPortableValue),
                };
            };
            let Some(TypeKind::Enum(variants)) = types.get(type_id) else {
                return Err(SnapshotCodecError::UnsupportedPortableValue);
            };
            let variant = variants
                .get(*variant_id as usize)
                .ok_or(SnapshotCodecError::Invalid("enum variant out of range"))?;
            let converted_payload = match (&variant.payload_type, payload) {
                (None, None) => None,
                (Some(payload_type), Some(payload)) => {
                    let payload_expected = crate::descriptor_register_type(*payload_type, types, 0)
                        .ok_or(SnapshotCodecError::UnsupportedPortableValue)?;
                    Some(Box::new(value_from_portable_typed(
                        payload,
                        Some(&payload_expected),
                        types,
                        depth + 1,
                        heap,
                    )?))
                }
                _ => return Err(SnapshotCodecError::Invalid("enum payload mismatch")),
            };
            Ok(Value::Enum {
                type_id: *type_id,
                variant: *variant_id,
                payload: converted_payload,
            })
        }
    }
}

/// Candidate preparation stops before any navigation, state mutation, or
/// lifecycle execution. The caller must not install a partial route result.
#[derive(Debug)]
pub enum RouteParameterPreparationError {
    Contract(RouteHandoffError),
    UnverifiedSlot(nexa_bytecode::StateId),
    IncompatibleSlot(nexa_bytecode::StateId),
    UnsupportedType(nexa_bytecode::StateId),
    Snapshot(SnapshotCodecError),
}

impl VerifiedProgram {
    /// Validate route staging without mutating either active VM state or a
    /// native navigation stack. The returned state contains only the checked
    /// scalar parameters keyed by their noncanonical mount IDs. Composite and
    /// heap-backed arguments need a separate frozen-value policy. This is not
    /// a full replacement for candidate state. The caller must supply catalogs
    /// bound to the exact verified programs.
    pub fn prepare_route_parameters_v1(
        &self,
        source: &RouteCatalogV1,
        candidate: &RouteCatalogV1,
        path: &[MountedRouteV1],
        snapshot: &PortableStateSnapshot,
    ) -> Result<VmState, RouteParameterPreparationError> {
        let parameters = validate_route_handoff_v1(source, candidate, path, snapshot)
            .map_err(RouteParameterPreparationError::Contract)?;
        let mut state = VmState::new();
        for parameter in parameters {
            let id = parameter.identity.state_declaration;
            let canonical = self
                .state_identity(id)
                .ok_or(RouteParameterPreparationError::UnverifiedSlot(id))?;
            let expected = self
                .state_type(id)
                .ok_or(RouteParameterPreparationError::UnverifiedSlot(id))?;
            if canonical.app != parameter.identity.app
                || canonical.declaration_owner != parameter.identity.declaration_owner
                || self.state_fingerprint(id) != Some(parameter.fingerprint)
            {
                return Err(RouteParameterPreparationError::IncompatibleSlot(id));
            }
            if !matches!(
                expected,
                RegisterType::Bool
                    | RegisterType::I32
                    | RegisterType::I64
                    | RegisterType::F64
                    | RegisterType::String
                    | RegisterType::Bytes
            ) {
                return Err(RouteParameterPreparationError::UnsupportedType(id));
            }
            let value = value_from_portable_typed(
                parameter.value,
                Some(expected),
                &self.types,
                0,
                &mut BTreeMap::new(),
            )
            .map_err(RouteParameterPreparationError::Snapshot)?;
            state.set(parameter.identity, value);
        }
        Ok(state)
    }

    /// Project VM state onto the portable snapshot contract using this
    /// program's fingerprints. Entries whose declaration is not declared by
    /// this program are omitted: they cannot transfer into it.
    pub fn portable_snapshot(
        &self,
        state: &VmState,
    ) -> Result<PortableStateSnapshot, SnapshotCodecError> {
        let mut entries = Vec::new();
        for (identity, value) in state.iter() {
            let Some(fingerprint) = self.state_fingerprint(identity.state_declaration) else {
                continue;
            };
            entries.push(StateSnapshotEntry {
                identity: identity.clone(),
                type_fingerprint: fingerprint,
                value: value_to_portable(value, state.heap_map())?,
            });
        }
        Ok(PortableStateSnapshot::new(entries)?)
    }

    /// Restore VM state from a portable snapshot. Scalars convert
    /// directly; record/enum values are reconstructed type-awarely from
    /// this program's descriptors for the slot's declared type (the
    /// portable form carries declaration-order field/variant indexes,
    /// not program-local descriptor IDs). Composite entries whose slot
    /// type is unknown to this program, and bare `Null` values outside
    /// optional slots, fail closed with `UnsupportedPortableValue`.
    /// ABI 10 optional and heap-object values convert type-awarely;
    /// heap objects adopt into the restored store under their encoded
    /// identities so snapshot aliases stay aliases.
    pub fn state_from_portable(
        &self,
        snapshot: &PortableStateSnapshot,
    ) -> Result<VmState, SnapshotCodecError> {
        let mut state = VmState::new();
        let mut heap: BTreeMap<u64, HeapObject> = BTreeMap::new();
        for entry in snapshot.entries() {
            let expected = self.state_types.get(&entry.identity.state_declaration);
            let value =
                value_from_portable_typed(&entry.value, expected, &self.types, 0, &mut heap)?;
            state.set(entry.identity, value);
        }
        for (id, object) in heap {
            state.heap_adopt(id, object);
        }
        Ok(state)
    }

    /// Reconcile `active` (owned by `previous`) into this program by exact
    /// full-identity and type-fingerprint match, via
    /// `PortableStateSnapshot::prepare_reconciliation`. New or
    /// type-changed canonical slots take this program's declared
    /// initializers; entries only in `active` are dropped.
    pub fn reconcile_state(
        &self,
        previous: &VerifiedProgram,
        active: &VmState,
    ) -> Result<VmState, SnapshotCodecError> {
        // Fork fast path: when this program and `previous` declare identical
        // state identities, fingerprints, register types, and type
        // descriptors, the portable round-trip below is the identity on
        // values (nominal type ids cannot move, scalar expectations cannot
        // differ), so reconcile directly on VM values. Canonical slots
        // transfer by identity or take this program's initializer;
        // non-canonical entries of a surviving declaration carry through;
        // entries of undeclared declarations drop. This mirrors
        // `candidate_schema_for` + `prepare_reconciliation` exactly under
        // the identity guards; any doubt (including the portable depth
        // limit) falls back to the general path.
        if self.state_identities == previous.state_identities
            && self.state_fingerprints == previous.state_fingerprints
            && self.state_types == previous.state_types
            && self.types == previous.types
            && active
                .iter()
                .all(|(_, value)| portable_conversion_within_limits(value, 0, active.heap_map()))
        {
            // Preserve the in-process allocation watermark. Any sweep or
            // write makes this candidate's heap copy-on-write.
            let mut state = VmState {
                heap: active.heap.clone(),
                heap_bytes: active.heap_bytes,
                next_heap_id: active.next_heap_id,
                ..VmState::new()
            };
            for identity in self.state_identities.values() {
                match active.get(identity) {
                    Some(value) => state.set(identity.clone(), value.clone()),
                    None => {
                        if let Some(initializer) = self.state_initializers.get(identity) {
                            state.set(identity.clone(), initializer.clone());
                        }
                    }
                }
            }
            for (identity, value) in active.iter() {
                let is_canonical =
                    self.state_identities.get(&identity.state_declaration) == Some(identity);
                if !is_canonical
                    && self
                        .state_fingerprints
                        .contains_key(&identity.state_declaration)
                {
                    state.set(identity.clone(), value.clone());
                }
            }
            state.collect_garbage();
            return Ok(state);
        }
        let active_snapshot = previous.portable_snapshot(active)?;
        let schema = self.candidate_schema_for(&active_snapshot)?;
        let prepared = active_snapshot.prepare_reconciliation(&schema)?;
        self.state_from_portable(prepared.candidate())
    }

    /// Atomically seed this (candidate) program's state from a decoded NXVS
    /// snapshot, for a runtime that has just loaded this program and has not
    /// yet executed or rendered. Returns the complete replacement state; the
    /// caller swaps it in only on success, so any failure leaves the current
    /// state untouched.
    ///
    /// When `expected_generation` / `expected_state_revision` are supplied,
    /// the decoded header must match them exactly. Reconciliation then
    /// follows the same rules as [`Self::reconcile_state`]: exact
    /// full-`StateIdentity` plus type-fingerprint matches transfer (including
    /// per-instance entries whose declaration survives unchanged),
    /// fingerprint-changed or new canonical slots take this program's
    /// declared initializers, and entries with no candidate counterpart are
    /// dropped. A decoded value this program cannot represent fails the
    /// whole seed.
    pub fn seed_state_from_decoded(
        &self,
        decoded: &DecodedStateSnapshot,
        expected_generation: Option<u64>,
        expected_state_revision: Option<u64>,
    ) -> Result<VmState, SnapshotCodecError> {
        if let Some(expected) = expected_generation
            && expected != decoded.generation
        {
            return Err(SnapshotCodecError::GenerationMismatch {
                expected,
                actual: decoded.generation,
            });
        }
        if let Some(expected) = expected_state_revision
            && expected != decoded.state_revision
        {
            return Err(SnapshotCodecError::StateRevisionMismatch {
                expected,
                actual: decoded.state_revision,
            });
        }
        let mut entries = Vec::with_capacity(decoded.state.len());
        for (identity, value) in decoded.state.iter() {
            let fingerprint = decoded.fingerprints.get(identity).ok_or(
                SnapshotCodecError::MissingFingerprint(identity.state_declaration),
            )?;
            entries.push(StateSnapshotEntry {
                identity: identity.clone(),
                type_fingerprint: *fingerprint,
                value: value_to_portable(value, decoded.state.heap_map())?,
            });
        }
        let source = PortableStateSnapshot::new(entries)?;
        let schema = self.candidate_schema_for(&source)?;
        let prepared = source.prepare_reconciliation(&schema)?;
        self.state_from_portable(prepared.candidate())
    }

    /// Decode `bytes` as NXVS v1/v2 and seed from it in one step; see
    /// [`Self::seed_state_from_decoded`]. The app identity used to upgrade
    /// v1 records is this program's manifest identity (derived from its
    /// canonical state identities; empty when the program declares no
    /// state, in which case no v1 entry can transfer).
    pub fn seed_state_from_snapshot_bytes(
        &self,
        bytes: &[u8],
        expected_generation: Option<u64>,
        expected_state_revision: Option<u64>,
    ) -> Result<VmState, SnapshotCodecError> {
        let app_identity = self
            .state_identities
            .values()
            .next()
            .map(|identity| identity.app.clone())
            .unwrap_or_default();
        let decoded = decode_state_snapshot(bytes, &app_identity)?;
        self.seed_state_from_decoded(&decoded, expected_generation, expected_state_revision)
    }

    /// Candidate schema for reconciliation/seeding: canonical slots with
    /// their declared initializers, plus non-canonical source entries whose
    /// declaration survives in this program with a matching fingerprint.
    fn candidate_schema_for(
        &self,
        source: &PortableStateSnapshot,
    ) -> Result<Vec<StateSchemaEntry>, SnapshotCodecError> {
        let mut schema = Vec::new();
        let mut declared_fingerprints = std::collections::BTreeMap::new();
        for (identity, fingerprint) in self.state_schema_identities() {
            declared_fingerprints.insert(identity.state_declaration, fingerprint);
            let initializer = match self.initializers().get(identity) {
                // Declared initializers come from section-2 constants,
                // which cannot reference heap objects.
                Some(value) => Some(value_to_portable(value, &BTreeMap::new())?),
                None => None,
            };
            schema.push(StateSchemaEntry {
                identity: identity.clone(),
                type_fingerprint: fingerprint,
                initializer,
            });
        }
        // Per-instance entries (mounted instances, collection items) are not
        // declared in the canonical schema, but they belong to the same state
        // declaration. Carry them through when the declaration survives with
        // an unchanged fingerprint; no initializer exists for a non-canonical
        // instance, so a type change drops the entry and the runtime re-creates
        // it from the canonical initializer on next mount.
        let canonical: std::collections::BTreeSet<_> =
            schema.iter().map(|entry| entry.identity.clone()).collect();
        for entry in source.entries() {
            if canonical.contains(&entry.identity) {
                continue;
            }
            let Some(fingerprint) = declared_fingerprints.get(&entry.identity.state_declaration)
            else {
                continue;
            };
            if *fingerprint != entry.type_fingerprint {
                continue;
            }
            schema.push(StateSchemaEntry {
                identity: entry.identity,
                type_fingerprint: *fingerprint,
                initializer: None,
            });
        }
        Ok(schema)
    }

    fn initializers(&self) -> &VmState {
        &self.state_initializers
    }
}

impl From<SnapshotCodecError> for VmError {
    fn from(error: SnapshotCodecError) -> Self {
        VmError::InvalidProgram(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_bytecode::{FunctionBody, Instruction, Register, StateId};
    use nexa_program::{
        Constant, EnumVariant, Manifest, PortableProgram, PortableStateField, StateSchema,
        StateSlot, TypeDescriptor, TypeField, TypesAndConstants,
    };

    fn identity(mounted_instance: u64, item: Option<CollectionItemKey>) -> StateIdentity {
        StateIdentity {
            app: "snapshot.test".into(),
            declaration_owner: DeclarationId(1),
            mounted_instance,
            collection_item_key: item,
            state_declaration: StateId(5),
        }
    }

    fn state_program(fingerprint: u8) -> PortableProgram {
        PortableProgram {
            manifest: Manifest {
                app_identity: "snapshot.test".into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: TypesAndConstants {
                types: vec![],
                constants: vec![Constant::I32(7)],
            },
            state_schema: StateSchema {
                slots: vec![StateSlot {
                    id: StateId(5),
                    declaration_owner: 1,
                    type_fingerprint: [fingerprint; 32],
                    initializer_constant: Some(0),
                    dependencies: vec![],
                }],
                bindings: vec![],
            },
            templates: vec![],
            functions: vec![FunctionBody {
                id: nexa_bytecode::FunctionId(1),
                registers: vec![],
                instructions: vec![Instruction::Return { value: None }],
            }],
            capabilities: vec![],
            resources: vec![],
            source_map: None,
            extensions: vec![],
        }
    }

    fn verified(fingerprint: u8) -> VerifiedProgram {
        VerifiedProgram::verify(state_program(fingerprint), crate::VmLimits::default())
            .expect("valid test program")
    }

    #[test]
    fn route_preparation_checks_verified_type_without_resetting_scoped_arguments() {
        use nexa_program::TemplateId;
        use nexa_program::route_handoff::{RouteParameterV1, RouteScreenV1};
        use std::{collections::BTreeSet, num::NonZeroU64};

        let vm = verified(3);
        let home = DeclarationId(10);
        let detail = DeclarationId(11);
        let fingerprint = TypeFingerprint([3; 32]);
        let contract = RouteCatalogV1 {
            app_identity: "snapshot.test".into(),
            root: home,
            screens: BTreeMap::from([
                (
                    home,
                    RouteScreenV1 {
                        template: TemplateId(1),
                        parameters: vec![],
                    },
                ),
                (
                    detail,
                    RouteScreenV1 {
                        template: TemplateId(2),
                        parameters: vec![RouteParameterV1 {
                            owner: DeclarationId(1),
                            declaration: StateId(5),
                            fingerprint,
                        }],
                    },
                ),
            ]),
            allowed_edges: BTreeSet::from([(home, detail), (detail, detail)]),
        };
        let entry = |screen, id| MountedRouteV1 {
            screen,
            mount: NonZeroU64::new(id).unwrap(),
        };
        let path = [entry(home, 1), entry(detail, 2), entry(detail, 3)];
        let snapshot = |second: PortableStateValue| {
            PortableStateSnapshot::new(vec![
                StateSnapshotEntry {
                    identity: identity(2, None),
                    type_fingerprint: fingerprint,
                    value: PortableStateValue::I32(17),
                },
                StateSnapshotEntry {
                    identity: identity(3, None),
                    type_fingerprint: fingerprint,
                    value: second,
                },
            ])
            .expect("valid snapshot structure")
        };

        let prepared = vm
            .prepare_route_parameters_v1(
                &contract,
                &contract,
                &path,
                &snapshot(PortableStateValue::I32(29)),
            )
            .expect("verify both visits");
        assert_eq!(prepared.get(&identity(2, None)), Some(&Value::I32(17)));
        assert_eq!(prepared.get(&identity(3, None)), Some(&Value::I32(29)));
        assert!(prepared.get(&identity(0, None)).is_none());

        assert!(matches!(
            vm.prepare_route_parameters_v1(
                &contract,
                &contract,
                &path,
                &snapshot(PortableStateValue::String("wrong type".into()))
            ),
            Err(RouteParameterPreparationError::Snapshot(_))
        ));
    }

    /// Fork-path micro-benchmark: `verify` (per-function analysis) plus
    /// `reconcile_state` (candidate isolation) over a program shaped like a
    /// full-feature hot-reload edit (~200 functions, string constants, and
    /// string/list state). Ignored by default; run with `--ignored`.
    #[test]
    #[ignore = "fork micro-benchmark (manual timing)"]
    fn fork_microbenchmark() {
        use std::time::Instant;
        let mut program = state_program(3);
        program.types_and_constants.constants = (0..512)
            .map(|index| {
                if index % 2 == 0 {
                    Constant::I32(index)
                } else {
                    Constant::String(format!("constant-{index}-{}", "x".repeat(64)))
                }
            })
            .collect();
        program.state_schema.slots = vec![StateSlot {
            id: StateId(5),
            declaration_owner: 1,
            type_fingerprint: [3; 32],
            initializer_constant: Some(0),
            dependencies: vec![],
        }];
        program.functions = (0..200u32)
            .map(|index| FunctionBody {
                id: nexa_bytecode::FunctionId(index + 1),
                registers: vec![RegisterType::I32, RegisterType::String],
                instructions: (0..48)
                    .map(|step| Instruction::Const {
                        dst: Register((step % 2) as u16),
                        value: (step % 512) as u32,
                    })
                    .chain(std::iter::once(Instruction::Return { value: None }))
                    .collect(),
            })
            .collect();
        let previous =
            VerifiedProgram::verify(program.clone(), crate::VmLimits::default()).expect("verify");
        let mut active = VmState::new();
        active.set(identity(0, None), Value::I32(99));
        active.set(identity(7, None), Value::I32(55));
        const ITERATIONS: usize = 300;
        let started = Instant::now();
        for _ in 0..ITERATIONS {
            // Mirrors the FFI fork: clone candidate program, verify, reconcile.
            let candidate = VerifiedProgram::verify(program.clone(), crate::VmLimits::default())
                .expect("verify");
            let reconciled = candidate
                .reconcile_state(&previous, &active)
                .expect("reconcile");
            assert_eq!(reconciled.get(&identity(0, None)), Some(&Value::I32(99)));
        }
        let elapsed = started.elapsed();
        eprintln!(
            "fork microbenchmark: {ITERATIONS} iterations in {elapsed:?} ({:.1} us/iter)",
            elapsed.as_micros() as f64 / ITERATIONS as f64
        );
        // Stage split: program clone vs verify vs reconcile.
        let started = Instant::now();
        for _ in 0..ITERATIONS {
            std::hint::black_box(program.clone());
        }
        eprintln!(
            "  clone only: {:.1} us/iter",
            started.elapsed().as_micros() as f64 / ITERATIONS as f64
        );
        let started = Instant::now();
        let mut sink = 0usize;
        for _ in 0..ITERATIONS {
            let candidate = VerifiedProgram::verify(program.clone(), crate::VmLimits::default())
                .expect("verify");
            sink += candidate.functions.len();
        }
        eprintln!(
            "  clone+verify: {:.1} us/iter (sink {sink})",
            started.elapsed().as_micros() as f64 / ITERATIONS as f64
        );
        // Fork path: unchanged candidate reuses previous bodies/analyses;
        // one changed function re-analyzes only that body. The program
        // clone above remains (FFI fork-site cost) until hosts move
        // sections instead of cloning the candidate program.
        let started = Instant::now();
        let mut sink = 0usize;
        for _ in 0..ITERATIONS {
            let candidate = VerifiedProgram::verify_fork(
                &previous,
                program.clone(),
                crate::VmLimits::default(),
            )
            .expect("verify_fork");
            sink += candidate.functions.len();
            assert!(std::sync::Arc::ptr_eq(
                &candidate.functions[&nexa_bytecode::FunctionId(1)],
                &previous.functions[&nexa_bytecode::FunctionId(1)]
            ));
        }
        eprintln!(
            "  clone+verify_fork (unchanged): {:.1} us/iter (sink {sink})",
            started.elapsed().as_micros() as f64 / ITERATIONS as f64
        );
        let mut changed_program = program.clone();
        changed_program.functions[0].instructions[0] = Instruction::Const {
            dst: nexa_bytecode::Register(1),
            value: 1,
        };
        let started = Instant::now();
        let mut sink = 0usize;
        for _ in 0..ITERATIONS {
            let candidate = VerifiedProgram::verify_fork(
                &previous,
                changed_program.clone(),
                crate::VmLimits::default(),
            )
            .expect("verify_fork changed");
            sink += candidate.functions.len();
        }
        eprintln!(
            "  clone+verify_fork (1 changed fn): {:.1} us/iter (sink {sink})",
            started.elapsed().as_micros() as f64 / ITERATIONS as f64
        );
        let started = Instant::now();
        for _ in 0..ITERATIONS {
            let reconciled = previous
                .reconcile_state(&previous, &active)
                .expect("reconcile");
            assert_eq!(reconciled.get(&identity(0, None)), Some(&Value::I32(99)));
        }
        eprintln!(
            "  reconcile only: {:.1} us/iter",
            started.elapsed().as_micros() as f64 / ITERATIONS as f64
        );
    }

    #[test]
    fn v2_round_trip_keeps_instances_of_one_declaration_distinct() {
        let vm = verified(3);
        let mut state = VmState::new();
        // Insert out of order; several entries share StateId 5 and owner 1.
        state.set(
            identity(7, Some(CollectionItemKey::String("row-a".into()))),
            Value::I32(3),
        );
        state.set(identity(0, None), Value::I32(1));
        state.set(
            identity(7, Some(CollectionItemKey::U64(9))),
            Value::Bool(true),
        );
        state.set(identity(7, None), Value::I32(2));
        state.set(identity(7, Some(CollectionItemKey::I64(-1))), Value::I32(4));

        let encoded = encode_state_snapshot(&state, &vm, 11, 23).expect("encode v2");
        assert_eq!(&encoded[..4], b"NXVS");
        assert_eq!(u16::from_le_bytes(encoded[4..6].try_into().unwrap()), 2);

        let decoded = decode_state_snapshot(&encoded, "snapshot.test").expect("decode v2");
        assert_eq!(decoded.generation, 11);
        assert_eq!(decoded.state_revision, 23);
        assert_eq!(decoded.state.len(), 5);
        assert_eq!(decoded.state.get(&identity(0, None)), Some(&Value::I32(1)));
        assert_eq!(decoded.state.get(&identity(7, None)), Some(&Value::I32(2)));
        assert_eq!(
            decoded.state.get(&identity(
                7,
                Some(CollectionItemKey::String("row-a".into()))
            )),
            Some(&Value::I32(3))
        );
        assert_eq!(
            decoded
                .state
                .get(&identity(7, Some(CollectionItemKey::I64(-1)))),
            Some(&Value::I32(4))
        );
        assert_eq!(
            decoded
                .state
                .get(&identity(7, Some(CollectionItemKey::U64(9)))),
            Some(&Value::Bool(true))
        );
        // Snapshot -> restore -> snapshot is byte-identical.
        let reencoded = encode_state_snapshot(&decoded.state, &vm, 11, 23).expect("re-encode v2");
        assert_eq!(reencoded, encoded);
    }

    #[test]
    fn v1_decode_upgrades_to_canonical_identity() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"NXVS");
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&40u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&9u64.to_le_bytes());
        bytes.extend_from_slice(&4u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&92u32.to_le_bytes());
        bytes.extend_from_slice(&5u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[3u8; 32]);
        bytes.push(TAG_I32);
        bytes.extend_from_slice(&[0; 3]);
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&42i32.to_le_bytes());
        assert_eq!(bytes.len(), 92);

        let decoded = decode_state_snapshot(&bytes, "snapshot.test").expect("decode v1");
        assert_eq!(decoded.generation, 9);
        assert_eq!(decoded.state_revision, 4);
        let canonical = identity(0, None);
        assert_eq!(decoded.state.get(&canonical), Some(&Value::I32(42)));
        assert_eq!(
            decoded.fingerprints.get(&canonical),
            Some(&TypeFingerprint([3; 32]))
        );

        // Duplicate state IDs in v1 are rejected rather than merged.
        let mut duplicate = Vec::new();
        duplicate.extend_from_slice(&bytes[..40]);
        duplicate[32..36].copy_from_slice(&2u32.to_le_bytes());
        duplicate.extend_from_slice(&bytes[40..]);
        duplicate.extend_from_slice(&bytes[40..]);
        let duplicate_len = duplicate.len() as u32;
        duplicate[36..40].copy_from_slice(&duplicate_len.to_le_bytes());
        assert!(matches!(
            decode_state_snapshot(&duplicate, "snapshot.test"),
            Err(SnapshotCodecError::RecordsOutOfOrder)
        ));
    }

    #[test]
    fn delta_reconciliation_transfers_only_exact_identity_and_fingerprint() {
        let previous = verified(3);
        let mut active = VmState::new();
        active.set(identity(0, None), Value::I32(99));
        active.set(identity(7, None), Value::I32(55));

        // Same fingerprint: the canonical slot transfers and the
        // non-canonical mounted instance of the same declaration survives.
        let same = verified(3);
        let reconciled = same
            .reconcile_state(&previous, &active)
            .expect("reconcile same fingerprint");
        assert_eq!(reconciled.get(&identity(0, None)), Some(&Value::I32(99)));
        assert_eq!(reconciled.get(&identity(7, None)), Some(&Value::I32(55)));

        // Changed fingerprint: the canonical slot resets to its declared
        // initializer and the mounted instance (no initializer of its own) is
        // dropped so the runtime re-creates it on next mount.
        let changed = verified(4);
        let reset = changed
            .reconcile_state(&previous, &active)
            .expect("reconcile changed fingerprint");
        assert_eq!(reset.get(&identity(0, None)), Some(&Value::I32(7)));
        assert_eq!(reset.get(&identity(7, None)), None);
    }

    #[test]
    fn seed_from_snapshot_bytes_transfers_and_resets_by_fingerprint() {
        // Source state encoded by a same-schema program at generation 9 /
        // revision 4: canonical 99 and a mounted instance 55.
        let source_vm = verified(3);
        let mut source_state = VmState::new();
        source_state.set(identity(0, None), Value::I32(99));
        source_state.set(identity(7, None), Value::I32(55));
        let bytes = encode_state_snapshot(&source_state, &source_vm, 9, 4).expect("encode");

        // Matching candidate: seeded values land before any execution.
        let candidate = verified(3);
        let seeded = candidate
            .seed_state_from_snapshot_bytes(&bytes, Some(9), Some(4))
            .expect("seed same fingerprint");
        assert_eq!(seeded.get(&identity(0, None)), Some(&Value::I32(99)));
        assert_eq!(seeded.get(&identity(7, None)), Some(&Value::I32(55)));

        // Fingerprint-changed candidate: canonical resets to its declared
        // initializer (7) and the per-instance entry drops, exactly like
        // delta reconciliation.
        let changed = verified(4);
        let seeded = changed
            .seed_state_from_snapshot_bytes(&bytes, Some(9), Some(4))
            .expect("seed changed fingerprint");
        assert_eq!(seeded.get(&identity(0, None)), Some(&Value::I32(7)));
        assert_eq!(seeded.get(&identity(7, None)), None);

        // Generation / revision expectations are enforced atomically.
        assert!(matches!(
            candidate.seed_state_from_snapshot_bytes(&bytes, Some(8), Some(4)),
            Err(SnapshotCodecError::GenerationMismatch {
                expected: 8,
                actual: 9
            })
        ));
        assert!(matches!(
            candidate.seed_state_from_snapshot_bytes(&bytes, Some(9), Some(3)),
            Err(SnapshotCodecError::StateRevisionMismatch {
                expected: 3,
                actual: 4
            })
        ));
        // Tampered bytes fail decoding; no state is produced.
        let mut tampered = bytes.clone();
        tampered[20] ^= 0x01;
        assert!(
            candidate
                .seed_state_from_snapshot_bytes(&tampered, Some(9), Some(4))
                .is_err()
        );
    }

    #[test]
    fn seed_from_decoded_without_expectations_matches_reconcile_rules() {
        let previous = verified(3);
        let mut active = VmState::new();
        active.set(identity(0, None), Value::I32(42));
        let encoded = encode_state_snapshot(&active, &previous, 2, 7).expect("encode");
        let decoded = decode_state_snapshot(&encoded, "snapshot.test").expect("decode");
        let seeded = verified(3)
            .seed_state_from_decoded(&decoded, None, None)
            .expect("seed without expectations");
        assert_eq!(seeded.get(&identity(0, None)), Some(&Value::I32(42)));
    }

    fn nested_list(lists: usize, leaf: Value) -> Value {
        let mut value = leaf;
        for _ in 0..lists {
            value = Value::List(vec![value]);
        }
        value
    }

    /// Hand-build a one-entry NXVS snapshot with a raw payload/tag so
    /// decode-side validation can be exercised with payloads the encoder
    /// would never emit.
    fn snapshot_with_payload(major: u16, tag: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"NXVS");
        bytes.extend_from_slice(&major.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&40u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes()); // total, patched below
        bytes.extend_from_slice(&5u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        if major == SNAPSHOT_V2_MAJOR {
            bytes.extend_from_slice(&0u64.to_le_bytes()); // mounted instance
            bytes.push(0); // no collection item key
            bytes.extend_from_slice(&13u32.to_le_bytes());
            bytes.extend_from_slice(b"snapshot.test");
        }
        bytes.extend_from_slice(&[3u8; 32]);
        bytes.push(tag);
        bytes.extend_from_slice(&[0; 3]);
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(payload);
        let total = bytes.len() as u32;
        bytes[36..40].copy_from_slice(&total.to_le_bytes());
        bytes
    }

    fn inner_nested_list(lists: usize) -> Vec<u8> {
        let mut payload = vec![TAG_I32, 7, 0, 0, 0];
        for _ in 0..lists {
            let mut wrapped = vec![INNER_TAG_LIST];
            wrapped.extend_from_slice(&1u32.to_le_bytes());
            wrapped.extend_from_slice(&payload);
            payload = wrapped;
        }
        payload
    }

    #[test]
    fn v2_composite_values_round_trip_byte_identically() {
        let vm = verified(3);
        let record = Value::Record {
            type_id: 4,
            fields: vec![
                Value::I32(7),
                Value::String("ready".into()),
                Value::List(vec![Value::Bool(true), Value::F64(1.25)]),
            ],
        };
        let enum_with_payload = Value::Enum {
            type_id: 5,
            variant: 2,
            payload: Some(Box::new(Value::List(vec![Value::I64(-8)]))),
        };
        let enum_without_payload = Value::Enum {
            type_id: 5,
            variant: 0,
            payload: None,
        };
        let record_in_list = Value::List(vec![
            Value::Record {
                type_id: 4,
                fields: vec![Value::Bytes(vec![1, 2, 3])],
            },
            Value::Record {
                type_id: 6,
                fields: vec![],
            },
        ]);
        let list_of_enums = Value::List(vec![
            enum_without_payload.clone(),
            enum_with_payload.clone(),
        ]);
        let at_cap = nested_list(MAX_SNAPSHOT_VALUE_DEPTH, Value::I32(1));

        let mut state = VmState::new();
        state.set(identity(0, None), record.clone());
        state.set(identity(7, None), enum_with_payload.clone());
        state.set(
            identity(7, Some(CollectionItemKey::I64(-1))),
            enum_without_payload.clone(),
        );
        state.set(
            identity(7, Some(CollectionItemKey::U64(9))),
            record_in_list.clone(),
        );
        state.set(
            identity(7, Some(CollectionItemKey::String("row".into()))),
            list_of_enums.clone(),
        );
        state.set(identity(9, None), at_cap.clone());
        state.set(identity(10, None), Value::List(vec![]));

        let encoded = encode_state_snapshot(&state, &vm, 3, 4).expect("encode composites");
        let decoded = decode_state_snapshot(&encoded, "snapshot.test").expect("decode composites");
        assert_eq!(decoded.state.get(&identity(0, None)), Some(&record));
        assert_eq!(
            decoded.state.get(&identity(7, None)),
            Some(&enum_with_payload)
        );
        assert_eq!(
            decoded
                .state
                .get(&identity(7, Some(CollectionItemKey::I64(-1)))),
            Some(&enum_without_payload)
        );
        assert_eq!(
            decoded
                .state
                .get(&identity(7, Some(CollectionItemKey::U64(9)))),
            Some(&record_in_list)
        );
        assert_eq!(
            decoded
                .state
                .get(&identity(7, Some(CollectionItemKey::String("row".into())))),
            Some(&list_of_enums)
        );
        assert_eq!(decoded.state.get(&identity(9, None)), Some(&at_cap));
        assert_eq!(
            decoded.state.get(&identity(10, None)),
            Some(&Value::List(vec![]))
        );
        // Snapshot -> restore -> snapshot is byte-identical for composites.
        let reencoded = encode_state_snapshot(&decoded.state, &vm, 3, 4).expect("re-encode");
        assert_eq!(reencoded, encoded);
        // Top-level composite records carry the extension outer tag.
        assert!(encoded.windows(1).any(|w| w[0] == TAG_COMPOSITE));
    }

    #[test]
    fn composite_depth_and_count_caps_fail_closed_on_encode_and_decode() {
        let vm = verified(3);
        // One list past the cap: the leaf sits at depth 65.
        let mut over_cap = VmState::new();
        over_cap.set(
            identity(0, None),
            nested_list(MAX_SNAPSHOT_VALUE_DEPTH + 1, Value::I32(1)),
        );
        assert!(matches!(
            encode_state_snapshot(&over_cap, &vm, 0, 0),
            Err(SnapshotCodecError::Limit("state value nesting depth"))
        ));

        // Over-deep hand-built payloads are rejected on decode, while the
        // at-cap payload decodes.
        let at_cap_bytes = snapshot_with_payload(
            SNAPSHOT_V2_MAJOR,
            TAG_COMPOSITE,
            &inner_nested_list(MAX_SNAPSHOT_VALUE_DEPTH),
        );
        let decoded = decode_state_snapshot(&at_cap_bytes, "snapshot.test").expect("decode at cap");
        assert_eq!(
            decoded.state.get(&identity(0, None)),
            Some(&nested_list(MAX_SNAPSHOT_VALUE_DEPTH, Value::I32(7)))
        );
        let over_cap_bytes = snapshot_with_payload(
            SNAPSHOT_V2_MAJOR,
            TAG_COMPOSITE,
            &inner_nested_list(MAX_SNAPSHOT_VALUE_DEPTH + 1),
        );
        assert!(matches!(
            decode_state_snapshot(&over_cap_bytes, "snapshot.test"),
            Err(SnapshotCodecError::Limit("state value nesting depth"))
        ));

        // A list claiming more elements than the collection cap is a limit
        // error; a claim exceeding the remaining payload is invalid — both
        // are rejected before allocation.
        let mut huge_count = vec![INNER_TAG_LIST];
        huge_count.extend_from_slice(
            &(u32::try_from(MAX_SNAPSHOT_COLLECTION_ITEMS + 1).unwrap()).to_le_bytes(),
        );
        assert!(matches!(
            decode_state_snapshot(
                &snapshot_with_payload(SNAPSHOT_V2_MAJOR, TAG_COMPOSITE, &huge_count),
                "snapshot.test"
            ),
            Err(SnapshotCodecError::Limit("state list item count"))
        ));
        let mut short_count = vec![INNER_TAG_LIST];
        short_count.extend_from_slice(&5u32.to_le_bytes());
        assert!(matches!(
            decode_state_snapshot(
                &snapshot_with_payload(SNAPSHOT_V2_MAJOR, TAG_COMPOSITE, &short_count),
                "snapshot.test"
            ),
            Err(SnapshotCodecError::Invalid("list count exceeds payload"))
        ));
    }

    #[test]
    fn composite_decode_rejects_malformed_payloads() {
        // Unknown inner tag.
        let mut unknown = vec![INNER_TAG_LIST];
        unknown.extend_from_slice(&1u32.to_le_bytes());
        unknown.push(0xff);
        assert!(matches!(
            decode_state_snapshot(
                &snapshot_with_payload(SNAPSHOT_V2_MAJOR, TAG_COMPOSITE, &unknown),
                "snapshot.test"
            ),
            Err(SnapshotCodecError::UnsupportedValueTag(0xff))
        ));
        // Trailing bytes after the root composite node.
        let mut trailing = inner_nested_list(1);
        trailing.push(0);
        assert!(matches!(
            decode_state_snapshot(
                &snapshot_with_payload(SNAPSHOT_V2_MAJOR, TAG_COMPOSITE, &trailing),
                "snapshot.test"
            ),
            Err(SnapshotCodecError::Invalid(
                "composite payload trailing bytes"
            ))
        ));
        // Scalar root under the composite tag is non-canonical.
        assert!(matches!(
            decode_state_snapshot(
                &snapshot_with_payload(SNAPSHOT_V2_MAJOR, TAG_COMPOSITE, &[TAG_I32, 1, 0, 0, 0]),
                "snapshot.test"
            ),
            Err(SnapshotCodecError::Invalid("composite payload root tag"))
        ));
        // The composite tag is a v2 extension; v1 records reject it.
        assert!(matches!(
            decode_state_snapshot(
                &snapshot_with_payload(SNAPSHOT_V1_MAJOR, TAG_COMPOSITE, &inner_nested_list(1)),
                "snapshot.test"
            ),
            Err(SnapshotCodecError::UnsupportedValueTag(TAG_COMPOSITE))
        ));
        // Invalid enum payload-presence byte.
        let mut bad_enum = vec![INNER_TAG_ENUM];
        bad_enum.extend_from_slice(&5u32.to_le_bytes());
        bad_enum.extend_from_slice(&0u32.to_le_bytes());
        bad_enum.push(2);
        assert!(matches!(
            decode_state_snapshot(
                &snapshot_with_payload(SNAPSHOT_V2_MAJOR, TAG_COMPOSITE, &bad_enum),
                "snapshot.test"
            ),
            Err(SnapshotCodecError::Invalid("enum payload tag"))
        ));
    }

    fn composite_program(fingerprint: u8) -> PortableProgram {
        PortableProgram {
            manifest: Manifest {
                app_identity: "snapshot.test".into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: TypesAndConstants {
                types: vec![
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
                        kind: TypeKind::List(1),
                    },
                    TypeDescriptor {
                        id: 4,
                        kind: TypeKind::Record(vec![
                            TypeField {
                                name: "count".into(),
                                type_id: 1,
                            },
                            TypeField {
                                name: "items".into(),
                                type_id: 3,
                            },
                        ]),
                    },
                    TypeDescriptor {
                        id: 5,
                        kind: TypeKind::Enum(vec![
                            EnumVariant {
                                name: "ready".into(),
                                payload_type: Some(3),
                            },
                            EnumVariant {
                                name: "empty".into(),
                                payload_type: None,
                            },
                        ]),
                    },
                ],
                constants: vec![Constant::I32(7)],
            },
            state_schema: StateSchema {
                slots: vec![StateSlot {
                    id: StateId(5),
                    declaration_owner: 1,
                    type_fingerprint: [fingerprint; 32],
                    initializer_constant: None,
                    dependencies: vec![],
                }],
                bindings: vec![],
            },
            templates: vec![],
            functions: vec![FunctionBody {
                id: nexa_bytecode::FunctionId(1),
                registers: vec![RegisterType::ValueType(4)],
                instructions: vec![
                    Instruction::LoadState {
                        dst: nexa_bytecode::Register(0),
                        state: StateId(5),
                    },
                    Instruction::Return {
                        value: Some(nexa_bytecode::Register(0)),
                    },
                ],
            }],
            capabilities: vec![],
            resources: vec![],
            source_map: None,
            extensions: vec![],
        }
    }

    fn composite_verified(fingerprint: u8) -> VerifiedProgram {
        VerifiedProgram::verify(composite_program(fingerprint), crate::VmLimits::default())
            .expect("valid composite test program")
    }

    fn composite_record_and_enum() -> (Value, Value) {
        (
            Value::Record {
                type_id: 4,
                fields: vec![
                    Value::I32(7),
                    Value::List(vec![Value::I32(1), Value::I32(2)]),
                ],
            },
            Value::Enum {
                type_id: 5,
                variant: 0,
                payload: Some(Box::new(Value::List(vec![Value::I32(3)]))),
            },
        )
    }

    #[test]
    fn portable_conversion_round_trips_composites_type_awarely() {
        let (record, enum_value) = composite_record_and_enum();
        let vm = composite_verified(3);
        let mut state = VmState::new();
        state.set(identity(0, None), record.clone());
        // A second mounted instance of the same (record-typed) declaration.
        let record_instance = Value::Record {
            type_id: 4,
            fields: vec![Value::I32(8), Value::List(vec![])],
        };
        state.set(identity(7, None), record_instance.clone());

        let portable = vm.portable_snapshot(&state).expect("to portable");
        let canonical = portable.get(&identity(0, None)).expect("canonical entry").1;
        assert_eq!(
            canonical,
            &PortableStateValue::Record(vec![
                PortableStateField {
                    field_id: 0,
                    value: PortableStateValue::I32(7),
                },
                PortableStateField {
                    field_id: 1,
                    value: PortableStateValue::List(vec![
                        PortableStateValue::I32(1),
                        PortableStateValue::I32(2),
                    ]),
                },
            ])
        );
        let restored = vm.state_from_portable(&portable).expect("from portable");
        assert_eq!(restored.get(&identity(0, None)), Some(&record));
        assert_eq!(restored.get(&identity(7, None)), Some(&record_instance));

        // Enum-typed slots (with and without payloads) round-trip through
        // the portable form under a program that types the slot as the
        // enum descriptor.
        let mut enum_program = composite_program(3);
        enum_program.functions[0].registers = vec![RegisterType::ValueType(5)];
        let enum_vm = VerifiedProgram::verify(enum_program, crate::VmLimits::default())
            .expect("enum program");
        let mut enum_state = VmState::new();
        enum_state.set(identity(0, None), enum_value.clone());
        enum_state.set(
            identity(7, None),
            Value::Enum {
                type_id: 5,
                variant: 1,
                payload: None,
            },
        );
        let enum_portable = enum_vm
            .portable_snapshot(&enum_state)
            .expect("enum to portable");
        let enum_restored = enum_vm
            .state_from_portable(&enum_portable)
            .expect("enum from portable");
        assert_eq!(enum_restored.get(&identity(0, None)), Some(&enum_value));
        assert_eq!(
            enum_restored.get(&identity(7, None)),
            Some(&Value::Enum {
                type_id: 5,
                variant: 1,
                payload: None,
            })
        );

        // Reconciliation transfers the composite on fingerprint match and
        // drops the slot (no initializer is representable for it) when the
        // fingerprint changes.
        let same = composite_verified(3);
        let reconciled = same
            .reconcile_state(&vm, &state)
            .expect("reconcile composites");
        assert_eq!(reconciled.get(&identity(0, None)), Some(&record));
        let changed = composite_verified(4);
        let reset = changed
            .reconcile_state(&vm, &state)
            .expect("reconcile changed fingerprint");
        assert_eq!(reset.get(&identity(0, None)), None);
    }

    #[test]
    fn portable_conversion_fails_closed_for_unrepresentable_values() {
        let vm = composite_verified(3);
        // Null has no VM representation.
        let null_snapshot = PortableStateSnapshot::new(vec![StateSnapshotEntry {
            identity: identity(0, None),
            type_fingerprint: TypeFingerprint([3; 32]),
            value: PortableStateValue::Null,
        }])
        .expect("valid portable snapshot");
        assert!(matches!(
            vm.state_from_portable(&null_snapshot),
            Err(SnapshotCodecError::UnsupportedPortableValue)
        ));
        // A record for a declaration this program does not type fails
        // closed rather than inventing a descriptor ID.
        let mut unknown_identity = identity(0, None);
        unknown_identity.state_declaration = StateId(99);
        let unknown_snapshot = PortableStateSnapshot::new(vec![StateSnapshotEntry {
            identity: unknown_identity,
            type_fingerprint: TypeFingerprint([3; 32]),
            value: PortableStateValue::Record(vec![]),
        }])
        .expect("valid portable snapshot");
        assert!(matches!(
            vm.state_from_portable(&unknown_snapshot),
            Err(SnapshotCodecError::UnsupportedPortableValue)
        ));
        // Encoded composites over the depth cap fail the portable
        // projection as well.
        let mut deep_state = VmState::new();
        deep_state.set(
            identity(0, None),
            nested_list(MAX_SNAPSHOT_VALUE_DEPTH + 1, Value::I32(1)),
        );
        assert!(matches!(
            vm.portable_snapshot(&deep_state),
            Err(SnapshotCodecError::UnsupportedPortableValue)
                | Err(SnapshotCodecError::Limit("state value nesting depth"))
                | Err(SnapshotCodecError::Reconciliation(_))
        ));
    }

    fn abi10_snapshot_program() -> PortableProgram {
        PortableProgram {
            manifest: Manifest {
                app_identity: "snapshot.test".into(),
                minimum_runtime_abi: 10,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: TypesAndConstants {
                types: vec![
                    TypeDescriptor {
                        id: 3,
                        kind: nexa_program::TypeKind::I32,
                    },
                    TypeDescriptor {
                        id: 6,
                        kind: nexa_program::TypeKind::Class(vec![TypeField {
                            name: "n".into(),
                            type_id: 3,
                        }]),
                    },
                    TypeDescriptor {
                        id: 7,
                        kind: nexa_program::TypeKind::Optional(3),
                    },
                ],
                constants: vec![],
            },
            state_schema: StateSchema {
                slots: vec![
                    StateSlot {
                        id: StateId(5),
                        declaration_owner: 1,
                        type_fingerprint: [1; 32],
                        initializer_constant: None,
                        dependencies: vec![],
                    },
                    StateSlot {
                        id: StateId(6),
                        declaration_owner: 1,
                        type_fingerprint: [2; 32],
                        initializer_constant: None,
                        dependencies: vec![],
                    },
                    StateSlot {
                        id: StateId(7),
                        declaration_owner: 1,
                        type_fingerprint: [2; 32],
                        initializer_constant: None,
                        dependencies: vec![],
                    },
                ],
                bindings: vec![],
            },
            templates: vec![],
            // Loads bind the slots' register types for the verifier's
            // state-type table (portable restore is type-aware).
            functions: vec![FunctionBody {
                id: nexa_bytecode::FunctionId(1),
                registers: vec![
                    RegisterType::Object(6),
                    RegisterType::Optional(Box::new(RegisterType::I32)),
                    RegisterType::Object(6),
                ],
                instructions: vec![
                    Instruction::LoadState {
                        dst: Register(0),
                        state: StateId(6),
                    },
                    Instruction::LoadState {
                        dst: Register(1),
                        state: StateId(5),
                    },
                    Instruction::LoadState {
                        dst: Register(2),
                        state: StateId(7),
                    },
                    Instruction::Return { value: None },
                ],
            }],
            capabilities: vec![],
            resources: vec![],
            source_map: None,
            extensions: vec![],
        }
    }

    #[test]
    fn exact_reconciliation_retains_heap_watermark_and_isolates_candidate_sweep() {
        let vm =
            VerifiedProgram::verify(abi10_snapshot_program(), crate::VmLimits::default()).unwrap();
        let identity = vm.state_identity(StateId(6)).unwrap();
        let mut active = VmState::new();
        for id in [9, 41] {
            assert!(active.heap_adopt(
                id,
                HeapObject {
                    type_id: 6,
                    fields: vec![Value::I32(1)],
                }
            ));
        }
        active.set(identity.clone(), Value::Object { type_id: 6, id: 9 });
        active.collect_garbage();
        assert!(active.heap_object(41).is_none());
        assert_eq!(active.next_heap_id, 42);

        let mut candidate = vm.reconcile_state(&vm, &active).unwrap();
        assert_eq!(candidate.next_heap_id, 42);
        assert_eq!(candidate.heap_bytes(), active.heap_bytes());
        assert!(std::sync::Arc::ptr_eq(&candidate.heap, &active.heap));

        candidate.remove(&identity);
        candidate.collect_garbage();
        assert!(candidate.heap_object(9).is_none());
        assert!(active.heap_object(9).is_some());
        assert_eq!(candidate.heap_bytes(), 0);
        assert_eq!(candidate.next_heap_id, 42);
    }

    #[test]
    fn abi10_optional_and_heap_state_snapshot_round_trip() {
        let vm = VerifiedProgram::verify(abi10_snapshot_program(), crate::VmLimits::default())
            .expect("ABI 10 snapshot program verifies");
        let optional_id = vm.state_identity(StateId(5)).expect("optional slot");
        let object_id = vm.state_identity(StateId(6)).expect("object slot");
        let alias_id = vm.state_identity(StateId(7)).expect("alias slot");

        let mut state = VmState::new();
        state.set(
            optional_id.clone(),
            Value::Optional(Some(Box::new(Value::I32(41)))),
        );
        state.set(object_id.clone(), Value::Object { type_id: 6, id: 9 });
        state.set(alias_id.clone(), Value::Object { type_id: 6, id: 9 });
        assert!(state.heap_adopt(
            9,
            HeapObject {
                type_id: 6,
                fields: vec![Value::I32(1)],
            }
        ));

        // NXVS v2 round-trip: optional payload, heap identity, and
        // aliasing all survive; the object adopts once.
        let bytes = encode_state_snapshot(&state, &vm, 7, 3).expect("encode ABI 10 state");
        let decoded = decode_state_snapshot(&bytes, "snapshot.test").expect("decode NXVS");
        assert_eq!(
            decoded.state.get(optional_id),
            Some(&Value::Optional(Some(Box::new(Value::I32(41)))))
        );
        assert_eq!(
            decoded.state.get(object_id),
            Some(&Value::Object { type_id: 6, id: 9 })
        );
        assert_eq!(
            decoded.state.get(object_id),
            decoded.state.get(alias_id),
            "both slots still alias one heap identity after restore"
        );
        assert_eq!(decoded.state.heap_len(), 1);
        assert_eq!(
            decoded
                .state
                .heap_object(9)
                .map(|object| object.fields.clone()),
            Some(vec![Value::I32(1)])
        );

        // Nil optionals stay nil (distinct from a missing slot).
        state.set(optional_id.clone(), Value::Optional(None));
        let bytes = encode_state_snapshot(&state, &vm, 7, 4).expect("encode nil optional");
        let decoded = decode_state_snapshot(&bytes, "snapshot.test").expect("decode nil");
        assert_eq!(decoded.state.get(optional_id), Some(&Value::Optional(None)));

        // Portable (NXAH-style) round-trip carries the same values.
        state.set(
            optional_id.clone(),
            Value::Optional(Some(Box::new(Value::I32(41)))),
        );
        let snapshot = vm.portable_snapshot(&state).expect("portable snapshot");
        let restored = vm.state_from_portable(&snapshot).expect("restore portable");
        assert_eq!(
            restored.get(optional_id),
            Some(&Value::Optional(Some(Box::new(Value::I32(41)))))
        );
        assert_eq!(restored.get(object_id), restored.get(alias_id));
        assert_eq!(restored.heap_len(), 1);
        assert_eq!(
            restored.heap_object(9).map(|object| object.fields.clone()),
            Some(vec![Value::I32(1)])
        );
    }

    #[test]
    fn abi10_deep_optionals_fail_closed_at_snapshot_depth_cap() {
        let vm = VerifiedProgram::verify(abi10_snapshot_program(), crate::VmLimits::default())
            .expect("ABI 10 snapshot program verifies");
        let optional_id = vm
            .state_identity(StateId(5))
            .expect("optional slot")
            .clone();
        // 70 nested optionals exceed MAX_SNAPSHOT_VALUE_DEPTH (64):
        // encoding must fail closed, never truncate.
        let mut deep = Value::I32(1);
        for _ in 0..70 {
            deep = Value::Optional(Some(Box::new(deep)));
        }
        let mut state = VmState::new();
        state.set(optional_id, deep);
        assert_eq!(
            encode_state_snapshot(&state, &vm, 1, 1),
            Err(SnapshotCodecError::Limit("state value nesting depth"))
        );
        // The portable projection enforces the same bound.
        assert!(vm.portable_snapshot(&state).is_err());
    }
}
