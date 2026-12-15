//! Bounded, candidate-bound state handoff from a generated native AOT host.
//!
//! The handoff is an in-memory adapter format, separate from the VM's `NXVS`
//! snapshot. It binds a native snapshot to its source host/schema/generation
//! and the exact verified OTA candidate that will consume it. The checksum
//! detects truncation and accidental mutation; it is not an authentication
//! mechanism and the envelope must never be treated as trusted network data.

use crate::{
    DeclarationId, PortableStateField, PortableStateSnapshot, PortableStateValue,
    PortableStateValueTag, StateIdentity, StateSnapshotEntry, StateTransferError, TypeFingerprint,
};
use sha2::{Digest, Sha256};
use std::fmt;

const MAGIC: &[u8; 4] = b"NXAH";
const VERSION: u16 = 1;
const HEADER_BYTES: usize = 12;
const DIGEST_BYTES: usize = 32;
const CHECKSUM_DOMAIN: &[u8] = b"NEXA-AOT-STATE-HANDOFF-V1\0";
const MAX_APP_ID_BYTES: usize = 255;
const MAX_HOST_ID_BYTES: usize = 255;
const MAX_STRING_BYTES: usize = 1_048_576;
const MAX_COLLECTION_ITEMS: usize = 65_536;
const MAX_VALUE_DEPTH: usize = 64;
// Keep the decoder's node cap aligned with SnapshotBudget in state_transfer.rs.
const MAX_DECODED_VALUE_NODES: usize = 1_000_000;

/// Maximum encoded native-to-portable state envelope, including its header and
/// digest. Variable-length state values use the same aggregate budget as
/// `PortableStateSnapshot`.
pub const MAX_AOT_STATE_HANDOFF_BYTES: usize = 32 * 1024 * 1024;
/// A navigation stack is bounded independently of state slots to reject
/// pathological host snapshots before allocating its route vector.
pub const MAX_AOT_STATE_NAVIGATION_ROUTES: usize = 4_096;

/// Exact identity of the installed native host and OTA candidate that will
/// participate in one state/tree activation transaction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AotStateHandoffContext {
    pub app_identity: String,
    pub host_id: String,
    pub source_release_sequence: u64,
    pub source_generation: u64,
    pub snapshot_revision: u64,
    pub source_schema_digest: [u8; 32],
    pub candidate_artifact_digest: [u8; 32],
}

/// Typed state exported by the native AOT host for a verified portable
/// candidate. Native handles, transactions, secrets, and async continuations
/// have no value representation here.
#[derive(Clone, Debug, PartialEq)]
pub struct AotStateHandoff {
    pub context: AotStateHandoffContext,
    pub navigation_path: Vec<DeclarationId>,
    pub snapshot: PortableStateSnapshot,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AotStateHandoffError {
    Invalid(&'static str),
    Limit(&'static str),
    UnsupportedVersion(u16),
    Truncated,
    TrailingBytes,
    DigestMismatch,
    StateTransfer(StateTransferError),
}

impl fmt::Display for AotStateHandoffError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => write!(formatter, "invalid AOT state handoff: {reason}"),
            Self::Limit(reason) => write!(formatter, "AOT state handoff limit exceeded: {reason}"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "unsupported AOT state handoff version {version}")
            }
            Self::Truncated => formatter.write_str("truncated AOT state handoff"),
            Self::TrailingBytes => formatter.write_str("trailing AOT state handoff bytes"),
            Self::DigestMismatch => formatter.write_str("AOT state handoff digest mismatch"),
            Self::StateTransfer(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for AotStateHandoffError {}

impl From<StateTransferError> for AotStateHandoffError {
    fn from(error: StateTransferError) -> Self {
        Self::StateTransfer(error)
    }
}

impl AotStateHandoff {
    /// Validates and binds a state snapshot to a single update activation.
    pub fn new(
        context: AotStateHandoffContext,
        navigation_path: Vec<DeclarationId>,
        snapshot: PortableStateSnapshot,
    ) -> Result<Self, AotStateHandoffError> {
        let handoff = Self {
            context,
            navigation_path,
            snapshot,
        };
        handoff.validate()?;
        Ok(handoff)
    }

    /// Encodes the canonical NXAH v1 envelope with a domain-separated digest.
    pub fn encode(&self) -> Result<Vec<u8>, AotStateHandoffError> {
        self.validate()?;
        let mut body = HandoffWriter::default();
        body.string(&self.context.app_identity, MAX_APP_ID_BYTES)?;
        body.string(&self.context.host_id, MAX_HOST_ID_BYTES)?;
        body.u64(self.context.source_release_sequence);
        body.u64(self.context.source_generation);
        body.raw(&self.context.source_schema_digest);
        body.raw(&self.context.candidate_artifact_digest);
        body.u64(self.context.snapshot_revision);
        body.count(
            self.navigation_path.len(),
            MAX_AOT_STATE_NAVIGATION_ROUTES,
            "navigation route count",
        )?;
        for route in &self.navigation_path {
            body.u32(route.0);
        }
        body.count(
            self.snapshot.slot_count(),
            crate::MAX_PORTABLE_SNAPSHOT_SLOTS,
            "state slot count",
        )?;
        for entry in self.snapshot.entries() {
            write_identity(&mut body, &entry.identity)?;
            body.raw(&entry.type_fingerprint.0);
            write_value(&mut body, &entry.value, 0)?;
        }

        let total_len = HEADER_BYTES
            .checked_add(body.bytes.len())
            .and_then(|length| length.checked_add(DIGEST_BYTES))
            .filter(|length| *length <= MAX_AOT_STATE_HANDOFF_BYTES)
            .ok_or(AotStateHandoffError::Limit("encoded handoff bytes"))?;
        let body_len = u32::try_from(body.bytes.len())
            .map_err(|_| AotStateHandoffError::Limit("encoded body bytes"))?;
        let mut encoded = Vec::with_capacity(total_len);
        encoded.extend_from_slice(MAGIC);
        encoded.extend_from_slice(&VERSION.to_le_bytes());
        encoded.extend_from_slice(&0u16.to_le_bytes());
        encoded.extend_from_slice(&body_len.to_le_bytes());
        encoded.extend_from_slice(&body.bytes);
        let mut hasher = Sha256::new();
        hasher.update(CHECKSUM_DOMAIN);
        hasher.update(&encoded);
        encoded.extend_from_slice(&hasher.finalize());
        Ok(encoded)
    }

    /// Decodes and validates an NXAH v1 envelope before returning any state.
    pub fn decode(encoded: &[u8]) -> Result<Self, AotStateHandoffError> {
        Self::decode_with_budget(encoded, &mut DecodeBudget::default())
    }

    fn decode_with_budget(
        encoded: &[u8],
        budget: &mut DecodeBudget,
    ) -> Result<Self, AotStateHandoffError> {
        if encoded.len() > MAX_AOT_STATE_HANDOFF_BYTES {
            return Err(AotStateHandoffError::Limit("encoded handoff bytes"));
        }
        if encoded.len() < HEADER_BYTES + DIGEST_BYTES {
            return Err(AotStateHandoffError::Truncated);
        }
        if &encoded[..4] != MAGIC {
            return Err(AotStateHandoffError::Invalid("magic"));
        }
        let version = u16::from_le_bytes([encoded[4], encoded[5]]);
        if version != VERSION {
            return Err(AotStateHandoffError::UnsupportedVersion(version));
        }
        if encoded[6..8] != [0, 0] {
            return Err(AotStateHandoffError::Invalid("reserved header bits"));
        }
        let body_len =
            u32::from_le_bytes([encoded[8], encoded[9], encoded[10], encoded[11]]) as usize;
        let expected_len = HEADER_BYTES
            .checked_add(body_len)
            .and_then(|length| length.checked_add(DIGEST_BYTES))
            .ok_or(AotStateHandoffError::Limit("encoded body bytes"))?;
        if expected_len != encoded.len() {
            return Err(if expected_len > encoded.len() {
                AotStateHandoffError::Truncated
            } else {
                AotStateHandoffError::TrailingBytes
            });
        }
        let checksum_offset = encoded.len() - DIGEST_BYTES;
        let mut hasher = Sha256::new();
        hasher.update(CHECKSUM_DOMAIN);
        hasher.update(&encoded[..checksum_offset]);
        let expected_digest = hasher.finalize();
        if encoded[checksum_offset..] != expected_digest[..] {
            return Err(AotStateHandoffError::DigestMismatch);
        }

        let mut reader = HandoffReader::new(&encoded[HEADER_BYTES..checksum_offset]);
        let app_identity = reader.string(MAX_APP_ID_BYTES)?;
        let host_id = reader.string(MAX_HOST_ID_BYTES)?;
        let source_release_sequence = reader.u64()?;
        let source_generation = reader.u64()?;
        let source_schema_digest = reader.array32()?;
        let candidate_artifact_digest = reader.array32()?;
        let snapshot_revision = reader.u64()?;
        let route_count =
            reader.count(MAX_AOT_STATE_NAVIGATION_ROUTES, "navigation route count")?;
        budget.reserve_collection_slots(route_count)?;
        let mut navigation_path = Vec::with_capacity(route_count);
        for _ in 0..route_count {
            navigation_path.push(DeclarationId(reader.u32()?));
        }
        let slot_count = reader.count(crate::MAX_PORTABLE_SNAPSHOT_SLOTS, "state slot count")?;
        budget.reserve_collection_slots(slot_count)?;
        let mut entries = Vec::with_capacity(slot_count);
        for _ in 0..slot_count {
            let identity = read_identity(&mut reader, budget)?;
            let type_fingerprint = TypeFingerprint(reader.array32()?);
            let value = read_value(&mut reader, 0, budget)?;
            entries.push(StateSnapshotEntry {
                identity,
                type_fingerprint,
                value,
            });
        }
        reader.finish()?;
        let snapshot = PortableStateSnapshot::new(entries)?;
        Self::new(
            AotStateHandoffContext {
                app_identity,
                host_id,
                source_release_sequence,
                source_generation,
                snapshot_revision,
                source_schema_digest,
                candidate_artifact_digest,
            },
            navigation_path,
            snapshot,
        )
    }

    /// Confirms every activation binding against host-owned values before the
    /// candidate VM is allowed to consume the snapshot.
    pub fn validate_for_activation(
        &self,
        expected: &AotStateHandoffContext,
    ) -> Result<(), AotStateHandoffError> {
        self.validate()?;
        if &self.context != expected {
            return Err(AotStateHandoffError::Invalid("activation context mismatch"));
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), AotStateHandoffError> {
        if self.context.app_identity.is_empty()
            || self.context.app_identity.len() > MAX_APP_ID_BYTES
            || !self.context.app_identity.chars().all(|ch| !ch.is_control())
        {
            return Err(AotStateHandoffError::Invalid("app identity"));
        }
        if self.context.host_id.is_empty()
            || self.context.host_id.len() > MAX_HOST_ID_BYTES
            || !self.context.host_id.chars().all(|ch| !ch.is_control())
        {
            return Err(AotStateHandoffError::Invalid("host identity"));
        }
        if self.context.source_release_sequence == 0 {
            return Err(AotStateHandoffError::Invalid("source release sequence"));
        }
        if self.context.source_generation == 0 {
            return Err(AotStateHandoffError::Invalid("source generation"));
        }
        if self.navigation_path.len() > MAX_AOT_STATE_NAVIGATION_ROUTES {
            return Err(AotStateHandoffError::Limit("navigation route count"));
        }
        // The snapshot is immutable and is only constructible through its
        // validating constructor. Iterate it without cloning the whole map
        // (and every value) merely to check the application identity binding.
        for entry in self.snapshot.entries() {
            if entry.identity.app != self.context.app_identity {
                return Err(AotStateHandoffError::Invalid("state app identity mismatch"));
            }
        }
        Ok(())
    }
}

fn write_identity(
    writer: &mut HandoffWriter,
    identity: &StateIdentity,
) -> Result<(), AotStateHandoffError> {
    writer.string(&identity.app, MAX_APP_ID_BYTES)?;
    writer.u32(identity.declaration_owner.0);
    writer.u64(identity.mounted_instance);
    match &identity.collection_item_key {
        None => writer.u8(0),
        Some(crate::CollectionItemKey::I64(value)) => {
            writer.u8(1);
            writer.i64(*value);
        }
        Some(crate::CollectionItemKey::U64(value)) => {
            writer.u8(2);
            writer.u64(*value);
        }
        Some(crate::CollectionItemKey::String(value)) => {
            writer.u8(3);
            writer.string(value, 1_024)?;
        }
    }
    writer.u32(identity.state_declaration.0);
    Ok(())
}

fn read_identity(
    reader: &mut HandoffReader<'_>,
    budget: &mut DecodeBudget,
) -> Result<StateIdentity, AotStateHandoffError> {
    let app = reader.string_with_budget(MAX_APP_ID_BYTES, budget)?;
    let declaration_owner = DeclarationId(reader.u32()?);
    let mounted_instance = reader.u64()?;
    let collection_item_key = match reader.u8()? {
        0 => None,
        1 => Some(crate::CollectionItemKey::I64(reader.i64()?)),
        2 => Some(crate::CollectionItemKey::U64(reader.u64()?)),
        3 => Some(crate::CollectionItemKey::String(
            reader.string_with_budget(1_024, budget)?,
        )),
        _ => return Err(AotStateHandoffError::Invalid("collection key tag")),
    };
    let state_declaration = crate::StateId(reader.u32()?);
    Ok(StateIdentity {
        app,
        declaration_owner,
        mounted_instance,
        collection_item_key,
        state_declaration,
    })
}

fn write_value(
    writer: &mut HandoffWriter,
    value: &PortableStateValue,
    depth: usize,
) -> Result<(), AotStateHandoffError> {
    if depth > MAX_VALUE_DEPTH {
        return Err(AotStateHandoffError::Limit("state value nesting depth"));
    }
    writer.u8(value.tag() as u8);
    match value {
        PortableStateValue::Null => {}
        PortableStateValue::Bool(value) => writer.u8(u8::from(*value)),
        PortableStateValue::I32(value) => writer.i32(*value),
        PortableStateValue::I64(value) => writer.i64(*value),
        PortableStateValue::F64(value) => writer.u64(value.to_bits()),
        PortableStateValue::String(value) => writer.string(value, MAX_STRING_BYTES)?,
        PortableStateValue::Bytes(value) => writer.bytes(value, MAX_STRING_BYTES)?,
        PortableStateValue::List(items) => {
            writer.count(items.len(), MAX_COLLECTION_ITEMS, "state list item count")?;
            for item in items {
                write_value(writer, item, depth + 1)?;
            }
        }
        PortableStateValue::Record(fields) => {
            writer.count(
                fields.len(),
                MAX_COLLECTION_ITEMS,
                "state record field count",
            )?;
            let mut previous = None;
            for field in fields {
                if previous.is_some_and(|id| id >= field.field_id) {
                    return Err(StateTransferError::InvalidRecordOrder.into());
                }
                previous = Some(field.field_id);
                writer.u32(field.field_id);
                write_value(writer, &field.value, depth + 1)?;
            }
        }
        PortableStateValue::Enum {
            variant_id,
            payload,
        } => {
            writer.u32(*variant_id);
            match payload {
                None => writer.u8(0),
                Some(payload) => {
                    writer.u8(1);
                    write_value(writer, payload, depth + 1)?;
                }
            }
        }
        // ABI 10: optional presence byte + payload, mirroring Enum.
        PortableStateValue::Optional(payload) => match payload {
            None => writer.u8(0),
            Some(payload) => {
                writer.u8(1);
                write_value(writer, payload, depth + 1)?;
            }
        },
        // ABI 10: heap object identity + fields, mirroring Record.
        PortableStateValue::HeapObject {
            type_id,
            id,
            fields,
        } => {
            writer.u32(*type_id);
            writer.u64(*id);
            writer.count(
                fields.len(),
                MAX_COLLECTION_ITEMS,
                "state heap object field count",
            )?;
            let mut previous = None;
            for field in fields {
                if previous.is_some_and(|fid| fid >= field.field_id) {
                    return Err(StateTransferError::InvalidRecordOrder.into());
                }
                previous = Some(field.field_id);
                writer.u32(field.field_id);
                write_value(writer, &field.value, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn read_value(
    reader: &mut HandoffReader<'_>,
    depth: usize,
    budget: &mut DecodeBudget,
) -> Result<PortableStateValue, AotStateHandoffError> {
    if depth > MAX_VALUE_DEPTH {
        return Err(AotStateHandoffError::Limit("state value nesting depth"));
    }
    budget.add_value_node()?;
    Ok(match reader.u8()? {
        value if value == PortableStateValueTag::Null as u8 => PortableStateValue::Null,
        value if value == PortableStateValueTag::Bool as u8 => match reader.u8()? {
            0 => PortableStateValue::Bool(false),
            1 => PortableStateValue::Bool(true),
            _ => return Err(AotStateHandoffError::Invalid("boolean value")),
        },
        value if value == PortableStateValueTag::I32 as u8 => {
            PortableStateValue::I32(reader.i32()?)
        }
        value if value == PortableStateValueTag::I64 as u8 => {
            PortableStateValue::I64(reader.i64()?)
        }
        value if value == PortableStateValueTag::F64 as u8 => {
            PortableStateValue::F64(f64::from_bits(reader.u64()?))
        }
        value if value == PortableStateValueTag::String as u8 => {
            PortableStateValue::String(reader.string_with_budget(MAX_STRING_BYTES, budget)?)
        }
        value if value == PortableStateValueTag::Bytes as u8 => {
            PortableStateValue::Bytes(reader.bytes_with_budget(MAX_STRING_BYTES, budget)?)
        }
        value if value == PortableStateValueTag::List as u8 => {
            let count = reader.count(MAX_COLLECTION_ITEMS, "state list item count")?;
            budget.reserve_collection_slots(count)?;
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(read_value(reader, depth + 1, budget)?);
            }
            PortableStateValue::List(items)
        }
        value if value == PortableStateValueTag::Record as u8 => {
            let count = reader.count(MAX_COLLECTION_ITEMS, "state record field count")?;
            budget.reserve_collection_slots(count)?;
            let mut fields = Vec::with_capacity(count);
            for _ in 0..count {
                fields.push(PortableStateField {
                    field_id: reader.u32()?,
                    value: read_value(reader, depth + 1, budget)?,
                });
            }
            PortableStateValue::Record(fields)
        }
        value if value == PortableStateValueTag::Enum as u8 => {
            let variant_id = reader.u32()?;
            let payload = match reader.u8()? {
                0 => None,
                1 => Some(Box::new(read_value(reader, depth + 1, budget)?)),
                _ => return Err(AotStateHandoffError::Invalid("enum payload tag")),
            };
            PortableStateValue::Enum {
                variant_id,
                payload,
            }
        }
        value if value == PortableStateValueTag::Optional as u8 => {
            let payload = match reader.u8()? {
                0 => None,
                1 => Some(Box::new(read_value(reader, depth + 1, budget)?)),
                _ => return Err(AotStateHandoffError::Invalid("optional payload tag")),
            };
            PortableStateValue::Optional(payload)
        }
        value if value == PortableStateValueTag::HeapObject as u8 => {
            let type_id = reader.u32()?;
            let id = reader.u64()?;
            let count = reader.count(MAX_COLLECTION_ITEMS, "state heap object field count")?;
            budget.reserve_collection_slots(count)?;
            let mut fields = Vec::with_capacity(count);
            for _ in 0..count {
                fields.push(PortableStateField {
                    field_id: reader.u32()?,
                    value: read_value(reader, depth + 1, budget)?,
                });
            }
            PortableStateValue::HeapObject {
                type_id,
                id,
                fields,
            }
        }
        _ => return Err(AotStateHandoffError::Invalid("state value tag")),
    })
}

#[derive(Default)]
struct HandoffWriter {
    bytes: Vec<u8>,
}

impl HandoffWriter {
    fn raw(&mut self, value: &[u8]) {
        self.bytes.extend_from_slice(value);
    }

    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.raw(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.raw(&value.to_le_bytes());
    }

    fn i32(&mut self, value: i32) {
        self.raw(&value.to_le_bytes());
    }

    fn i64(&mut self, value: i64) {
        self.raw(&value.to_le_bytes());
    }

    fn count(
        &mut self,
        value: usize,
        maximum: usize,
        label: &'static str,
    ) -> Result<(), AotStateHandoffError> {
        let value = u32::try_from(value)
            .ok()
            .filter(|value| *value as usize <= maximum)
            .ok_or(AotStateHandoffError::Limit(label))?;
        self.u32(value);
        Ok(())
    }

    fn bytes(&mut self, value: &[u8], maximum: usize) -> Result<(), AotStateHandoffError> {
        self.count(value.len(), maximum, "state value bytes")?;
        self.raw(value);
        Ok(())
    }

    fn string(&mut self, value: &str, maximum: usize) -> Result<(), AotStateHandoffError> {
        if value.len() > maximum {
            return Err(AotStateHandoffError::Limit("string bytes"));
        }
        self.bytes(value.as_bytes(), maximum)
    }
}

struct HandoffReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

#[derive(Clone, Copy)]
struct DecodeLimits {
    value_nodes: usize,
    variable_bytes: usize,
    collection_slots: usize,
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self {
            value_nodes: MAX_DECODED_VALUE_NODES,
            variable_bytes: crate::MAX_SNAPSHOT_TOTAL_BYTES,
            collection_slots: MAX_DECODED_VALUE_NODES,
        }
    }
}

#[derive(Default)]
struct DecodeBudget {
    limits: DecodeLimits,
    value_nodes: usize,
    variable_bytes: usize,
    collection_slots: usize,
}

impl DecodeBudget {
    #[cfg(test)]
    fn with_limits(limits: DecodeLimits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    fn add_value_node(&mut self) -> Result<(), AotStateHandoffError> {
        self.value_nodes = self
            .value_nodes
            .checked_add(1)
            .filter(|count| *count <= self.limits.value_nodes)
            .ok_or(AotStateHandoffError::Limit("state value nodes"))?;
        Ok(())
    }

    fn add_variable_bytes(&mut self, count: usize) -> Result<(), AotStateHandoffError> {
        self.variable_bytes = self
            .variable_bytes
            .checked_add(count)
            .filter(|total| *total <= self.limits.variable_bytes)
            .ok_or(AotStateHandoffError::Limit("state variable bytes"))?;
        Ok(())
    }

    fn reserve_collection_slots(&mut self, count: usize) -> Result<(), AotStateHandoffError> {
        self.collection_slots = self
            .collection_slots
            .checked_add(count)
            .filter(|total| *total <= self.limits.collection_slots)
            .ok_or(AotStateHandoffError::Limit("state collection slots"))?;
        Ok(())
    }
}

impl<'a> HandoffReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], AotStateHandoffError> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or(AotStateHandoffError::Limit("cursor position"))?;
        if end > self.bytes.len() {
            return Err(AotStateHandoffError::Truncated);
        }
        let result = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(result)
    }

    fn u8(&mut self) -> Result<u8, AotStateHandoffError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, AotStateHandoffError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, AotStateHandoffError> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn i32(&mut self) -> Result<i32, AotStateHandoffError> {
        let bytes = self.take(4)?;
        Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn i64(&mut self) -> Result<i64, AotStateHandoffError> {
        Ok(self.u64()? as i64)
    }

    fn array32(&mut self) -> Result<[u8; 32], AotStateHandoffError> {
        let bytes = self.take(32)?;
        let mut output = [0; 32];
        output.copy_from_slice(bytes);
        Ok(output)
    }

    fn count(
        &mut self,
        maximum: usize,
        label: &'static str,
    ) -> Result<usize, AotStateHandoffError> {
        let count = self.u32()? as usize;
        if count > maximum {
            return Err(AotStateHandoffError::Limit(label));
        }
        Ok(count)
    }

    fn bytes(&mut self, maximum: usize) -> Result<Vec<u8>, AotStateHandoffError> {
        let length = self.count(maximum, "byte string length")?;
        Ok(self.take(length)?.to_vec())
    }

    fn string(&mut self, maximum: usize) -> Result<String, AotStateHandoffError> {
        String::from_utf8(self.bytes(maximum)?)
            .map_err(|_| AotStateHandoffError::Invalid("UTF-8 string"))
    }

    fn bytes_with_budget(
        &mut self,
        maximum: usize,
        budget: &mut DecodeBudget,
    ) -> Result<Vec<u8>, AotStateHandoffError> {
        let length = self.count(maximum, "byte string length")?;
        budget.add_variable_bytes(length)?;
        Ok(self.take(length)?.to_vec())
    }

    fn string_with_budget(
        &mut self,
        maximum: usize,
        budget: &mut DecodeBudget,
    ) -> Result<String, AotStateHandoffError> {
        String::from_utf8(self.bytes_with_budget(maximum, budget)?)
            .map_err(|_| AotStateHandoffError::Invalid("UTF-8 string"))
    }

    fn finish(self) -> Result<(), AotStateHandoffError> {
        if self.offset == self.bytes.len() {
            Ok(())
        } else {
            Err(AotStateHandoffError::TrailingBytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CollectionItemKey, StateId};

    fn handoff() -> AotStateHandoff {
        let app_identity = "com.example.todo".to_owned();
        let snapshot = PortableStateSnapshot::new(vec![StateSnapshotEntry {
            identity: StateIdentity {
                app: app_identity.clone(),
                declaration_owner: DeclarationId(7),
                mounted_instance: 23,
                collection_item_key: Some(CollectionItemKey::String("task-α".into())),
                state_declaration: StateId(9),
            },
            type_fingerprint: TypeFingerprint([0xA5; 32]),
            value: PortableStateValue::Record(vec![
                PortableStateField {
                    field_id: 1,
                    value: PortableStateValue::Bool(true),
                },
                PortableStateField {
                    field_id: 3,
                    value: PortableStateValue::Enum {
                        variant_id: 12,
                        payload: Some(Box::new(PortableStateValue::List(vec![
                            PortableStateValue::String("ready".into()),
                            PortableStateValue::I64(-8),
                            PortableStateValue::F64(1.25),
                        ]))),
                    },
                },
            ]),
        }])
        .expect("valid typed snapshot");
        AotStateHandoff::new(
            AotStateHandoffContext {
                app_identity,
                host_id: "ios.todo.4".into(),
                source_release_sequence: 4,
                source_generation: 19,
                snapshot_revision: 41,
                source_schema_digest: [0x11; 32],
                candidate_artifact_digest: [0x22; 32],
            },
            vec![DeclarationId(7), DeclarationId(8)],
            snapshot,
        )
        .expect("valid handoff")
    }

    #[test]
    fn canonical_handoff_round_trips_typed_state_navigation_and_context() {
        let handoff = handoff();
        let encoded = handoff.encode().expect("encode");
        assert_eq!(&encoded[..4], MAGIC);
        assert_eq!(AotStateHandoff::decode(&encoded).expect("decode"), handoff);
        assert_eq!(
            AotStateHandoff::decode(&encoded)
                .expect("decode")
                .validate_for_activation(&handoff.context),
            Ok(())
        );
    }

    #[test]
    fn handoff_rejects_context_replay_and_cross_app_state() {
        let mut value = handoff();
        value.context.source_generation = 0;
        assert_eq!(
            value.encode(),
            Err(AotStateHandoffError::Invalid("source generation"))
        );
        value = handoff();
        let mut wrong_candidate = value.context.clone();
        wrong_candidate.candidate_artifact_digest[0] ^= 1;
        assert!(matches!(
            value.validate_for_activation(&wrong_candidate),
            Err(AotStateHandoffError::Invalid("activation context mismatch"))
        ));
        value.snapshot = PortableStateSnapshot::new(vec![StateSnapshotEntry {
            identity: StateIdentity {
                app: "com.attacker.other-app".into(),
                declaration_owner: DeclarationId(1),
                mounted_instance: 1,
                collection_item_key: None,
                state_declaration: StateId(1),
            },
            type_fingerprint: TypeFingerprint([0; 32]),
            value: PortableStateValue::Null,
        }])
        .expect("valid snapshot in isolation");
        assert!(matches!(
            value.encode(),
            Err(AotStateHandoffError::Invalid("state app identity mismatch"))
        ));
    }

    #[test]
    fn handoff_digest_and_lengths_are_checked_before_state_decode() {
        let mut encoded = handoff().encode().expect("encode");
        let changed = HEADER_BYTES + 2;
        encoded[changed] ^= 0x80;
        assert_eq!(
            AotStateHandoff::decode(&encoded),
            Err(AotStateHandoffError::DigestMismatch)
        );
        assert_eq!(
            AotStateHandoff::decode(&encoded[..encoded.len() - 1]),
            Err(AotStateHandoffError::Truncated)
        );
        let mut trailing = handoff().encode().expect("encode");
        trailing.push(0);
        assert_eq!(
            AotStateHandoff::decode(&trailing),
            Err(AotStateHandoffError::TrailingBytes)
        );
    }

    #[test]
    fn handoff_rejects_unknown_version_reserved_bits_and_value_tags() {
        let mut encoded = handoff().encode().expect("encode");
        encoded[4] = 2;
        assert_eq!(
            AotStateHandoff::decode(&encoded),
            Err(AotStateHandoffError::UnsupportedVersion(2))
        );
        let mut reserved = handoff().encode().expect("encode");
        reserved[6] = 1;
        assert_eq!(
            AotStateHandoff::decode(&reserved),
            Err(AotStateHandoffError::Invalid("reserved header bits"))
        );

        let mut bad_tag = handoff().encode().expect("encode");
        let checksum_offset = bad_tag.len() - DIGEST_BYTES;
        let mut reader = HandoffReader::new(&bad_tag[HEADER_BYTES..checksum_offset]);
        let _app = reader.string(MAX_APP_ID_BYTES).expect("app");
        let _host = reader.string(MAX_HOST_ID_BYTES).expect("host");
        let _release = reader.u64().expect("release sequence");
        let _generation = reader.u64().expect("generation");
        let _schema = reader.array32().expect("schema digest");
        let _candidate = reader.array32().expect("candidate digest");
        let _revision = reader.u64().expect("snapshot revision");
        let route_count = reader
            .count(MAX_AOT_STATE_NAVIGATION_ROUTES, "navigation route count")
            .expect("route count");
        for _ in 0..route_count {
            let _route = reader.u32().expect("route");
        }
        let _slots = reader
            .count(crate::MAX_PORTABLE_SNAPSHOT_SLOTS, "state slot count")
            .expect("slot count");
        let _identity = read_identity(&mut reader, &mut DecodeBudget::default()).expect("identity");
        let _fingerprint = reader.array32().expect("type fingerprint");
        let tag_offset = HEADER_BYTES + reader.offset;
        bad_tag[tag_offset] = 0xff;
        reseal(&mut bad_tag);
        assert_eq!(
            AotStateHandoff::decode(&bad_tag),
            Err(AotStateHandoffError::Invalid("state value tag"))
        );
    }

    #[test]
    fn nested_collection_claims_are_rejected_before_exceeding_decode_allocation_budget() {
        let mut encoded = handoff().encode().expect("encode");
        let checksum_offset = encoded.len() - DIGEST_BYTES;
        let mut reader = HandoffReader::new(&encoded[HEADER_BYTES..checksum_offset]);
        let _app = reader.string(MAX_APP_ID_BYTES).expect("app");
        let _host = reader.string(MAX_HOST_ID_BYTES).expect("host");
        let _release = reader.u64().expect("release sequence");
        let _generation = reader.u64().expect("generation");
        let _schema = reader.array32().expect("schema digest");
        let _candidate = reader.array32().expect("candidate digest");
        let _revision = reader.u64().expect("snapshot revision");
        for _ in 0..reader
            .count(MAX_AOT_STATE_NAVIGATION_ROUTES, "routes")
            .expect("routes")
        {
            let _route = reader.u32().expect("route");
        }
        let _slots = reader
            .count(crate::MAX_PORTABLE_SNAPSHOT_SLOTS, "slots")
            .expect("slots");
        let _identity = read_identity(&mut reader, &mut DecodeBudget::default()).expect("identity");
        let _fingerprint = reader.array32().expect("type fingerprint");
        let value_offset = HEADER_BYTES + reader.offset;

        // Two nested list headers claim more aggregate slots than this test
        // budget. The first list is small enough to allocate; the second
        // must be rejected before its Vec::with_capacity call.
        let mut body = encoded[HEADER_BYTES..value_offset].to_vec();
        body.push(PortableStateValueTag::List as u8);
        body.extend_from_slice(&(65_536u32).to_le_bytes());
        body.push(PortableStateValueTag::List as u8);
        body.extend_from_slice(&(65_536u32).to_le_bytes());
        encoded.truncate(HEADER_BYTES);
        encoded[8..12].copy_from_slice(&(body.len() as u32).to_le_bytes());
        encoded.extend_from_slice(&body);
        encoded.resize(encoded.len() + DIGEST_BYTES, 0);
        reseal(&mut encoded);

        let mut budget = DecodeBudget::with_limits(DecodeLimits {
            collection_slots: 65_539, // routes + state slot + first list
            ..DecodeLimits::default()
        });
        assert_eq!(
            AotStateHandoff::decode_with_budget(&encoded, &mut budget),
            Err(AotStateHandoffError::Limit("state collection slots"))
        );
        assert_eq!(budget.collection_slots, 65_539);
    }

    fn reseal(encoded: &mut [u8]) {
        let checksum_offset = encoded.len() - DIGEST_BYTES;
        let mut hasher = Sha256::new();
        hasher.update(CHECKSUM_DOMAIN);
        hasher.update(&encoded[..checksum_offset]);
        encoded[checksum_offset..].copy_from_slice(&hasher.finalize());
    }
}
