//! Typed, bounded state snapshots for AOT-to-portable activation.
//!
//! The snapshot deliberately has no representation for native object handles,
//! open transactions, or opaque asynchronous continuations. Reconciliation is
//! based on exact stable identity and exact type fingerprint only.

use crate::{
    AotStateHandoff, AotStateHandoffContext, AotStateHandoffError, DeclarationId, StateId,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub const MAX_PORTABLE_SNAPSHOT_SLOTS: usize = 65_536;
pub const MAX_STATE_VALUE_BYTES: usize = 1_048_576;
pub const MAX_SNAPSHOT_TOTAL_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_APP_ID_BYTES: usize = 255;
const MAX_ITEM_KEY_BYTES: usize = 1_024;
const MAX_COLLECTION_ITEMS: usize = 65_536;
const MAX_VALUE_DEPTH: usize = 64;
const MAX_SNAPSHOT_VALUE_NODES: usize = 1_000_000;

/// A stable type identity hash over canonical type bytes.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TypeFingerprint(pub [u8; 32]);

impl TypeFingerprint {
    /// Hashes the compiler's canonical type encoding with a versioned domain.
    pub fn of_canonical_type(canonical_type: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"NEXA-PORTABLE-STATE-TYPE-V1\0");
        hasher.update(canonical_type);
        Self(hasher.finalize().into())
    }
}

/// A collection item identity component. Its variant is part of identity.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum CollectionItemKey {
    I64(i64),
    U64(u64),
    String(String),
}

/// Stable state ownership key shared by AOT export and portable import.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct StateIdentity {
    pub app: String,
    pub declaration_owner: DeclarationId,
    pub mounted_instance: u64,
    pub collection_item_key: Option<CollectionItemKey>,
    pub state_declaration: StateId,
}

impl StateIdentity {
    pub fn validate(&self) -> Result<usize, StateTransferError> {
        if self.app.is_empty() || self.app.len() > MAX_APP_ID_BYTES {
            return Err(StateTransferError::InvalidIdentity("app identity length"));
        }
        let mut bytes = self.app.len();
        if let Some(CollectionItemKey::String(key)) = &self.collection_item_key {
            if key.len() > MAX_ITEM_KEY_BYTES {
                return Err(StateTransferError::Limit("collection item key bytes"));
            }
            bytes = bytes
                .checked_add(key.len())
                .ok_or(StateTransferError::Limit("snapshot byte count"))?;
        }
        Ok(bytes)
    }
}

/// Explicit tags used by snapshots and native adapters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum PortableStateValueTag {
    Null = 0,
    Bool = 1,
    I32 = 2,
    I64 = 3,
    F64 = 4,
    String = 5,
    Bytes = 6,
    List = 7,
    Record = 8,
    Enum = 9,
    /// ABI 10: an optional value (`None` wraps nothing).
    Optional = 10,
    /// ABI 10: a managed-heap object snapshot (class fields by ID).
    HeapObject = 11,
}

/// Closed portable value set. Platform handles, transactions and opaque tasks
/// cannot be represented or transferred through this type.
#[derive(Clone, Debug, PartialEq)]
pub enum PortableStateValue {
    Null,
    Bool(bool),
    I32(i32),
    I64(i64),
    F64(f64),
    String(String),
    Bytes(Vec<u8>),
    List(Vec<PortableStateValue>),
    Record(Vec<PortableStateField>),
    Enum {
        variant_id: u32,
        payload: Option<Box<PortableStateValue>>,
    },
    /// ABI 10: an optional value; `None` is the nil optional. Distinct
    /// from `Null` so snapshot consumers can tell an absent optional
    /// slot payload from a legacy null.
    Optional(Option<Box<PortableStateValue>>),
    /// ABI 10: a managed-heap object: class descriptor ID, heap-local
    /// identity (stable across snapshot/restore so aliases that shared
    /// one object before the snapshot share one again), and field
    /// values in declaration order (field IDs are declaration indexes).
    HeapObject {
        type_id: u32,
        id: u64,
        fields: Vec<PortableStateField>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PortableStateField {
    pub field_id: u32,
    pub value: PortableStateValue,
}

impl PortableStateValue {
    pub const fn tag(&self) -> PortableStateValueTag {
        match self {
            Self::Null => PortableStateValueTag::Null,
            Self::Bool(_) => PortableStateValueTag::Bool,
            Self::I32(_) => PortableStateValueTag::I32,
            Self::I64(_) => PortableStateValueTag::I64,
            Self::F64(_) => PortableStateValueTag::F64,
            Self::String(_) => PortableStateValueTag::String,
            Self::Bytes(_) => PortableStateValueTag::Bytes,
            Self::List(_) => PortableStateValueTag::List,
            Self::Record(_) => PortableStateValueTag::Record,
            Self::Enum { .. } => PortableStateValueTag::Enum,
            Self::Optional(_) => PortableStateValueTag::Optional,
            Self::HeapObject { .. } => PortableStateValueTag::HeapObject,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateSnapshotEntry {
    pub identity: StateIdentity,
    pub type_fingerprint: TypeFingerprint,
    pub value: PortableStateValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateSchemaEntry {
    pub identity: StateIdentity,
    pub type_fingerprint: TypeFingerprint,
    pub initializer: Option<PortableStateValue>,
}

/// Bounded, duplicate-free portable state snapshot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PortableStateSnapshot {
    slots: BTreeMap<StateIdentity, (TypeFingerprint, PortableStateValue)>,
}

impl PortableStateSnapshot {
    pub fn new(entries: Vec<StateSnapshotEntry>) -> Result<Self, StateTransferError> {
        if entries.len() > MAX_PORTABLE_SNAPSHOT_SLOTS {
            return Err(StateTransferError::Limit("snapshot slot count"));
        }
        let mut slots = BTreeMap::new();
        let mut budget = SnapshotBudget::default();
        for entry in entries {
            budget.add_bytes(entry.identity.validate()?)?;
            validate_value(&entry.value, 0, &mut budget)?;
            if slots
                .insert(entry.identity, (entry.type_fingerprint, entry.value))
                .is_some()
            {
                return Err(StateTransferError::DuplicateIdentity);
            }
        }
        Ok(Self { slots })
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub fn get(&self, identity: &StateIdentity) -> Option<(&TypeFingerprint, &PortableStateValue)> {
        self.slots
            .get(identity)
            .map(|(fingerprint, value)| (fingerprint, value))
    }

    pub fn entries(&self) -> impl Iterator<Item = StateSnapshotEntry> + '_ {
        self.slots
            .iter()
            .map(|(identity, (type_fingerprint, value))| StateSnapshotEntry {
                identity: identity.clone(),
                type_fingerprint: *type_fingerprint,
                value: value.clone(),
            })
    }

    fn validate(&self) -> Result<(), StateTransferError> {
        if self.slots.len() > MAX_PORTABLE_SNAPSHOT_SLOTS {
            return Err(StateTransferError::Limit("snapshot slot count"));
        }
        let mut budget = SnapshotBudget::default();
        for (identity, (_, value)) in &self.slots {
            budget.add_bytes(identity.validate()?)?;
            validate_value(value, 0, &mut budget)?;
        }
        Ok(())
    }

    pub fn prepare_reconciliation(
        &self,
        new_schema: &[StateSchemaEntry],
    ) -> Result<PreparedStateTransfer, StateTransferError> {
        self.validate()?;
        if new_schema.len() > MAX_PORTABLE_SNAPSHOT_SLOTS {
            return Err(StateTransferError::Limit("state schema slot count"));
        }
        let mut schema_identities = BTreeSet::new();
        let mut budget = SnapshotBudget::default();
        for slot in new_schema {
            budget.add_bytes(slot.identity.validate()?)?;
            if let Some(initializer) = &slot.initializer {
                validate_value(initializer, 0, &mut budget)?;
            }
            if !schema_identities.insert(slot.identity.clone()) {
                return Err(StateTransferError::DuplicateSchemaIdentity);
            }
        }

        let mut candidate = Vec::with_capacity(new_schema.len());
        let mut report = ReconcileReport::default();
        for slot in new_schema {
            match self.slots.get(&slot.identity) {
                Some((old_fingerprint, old_value)) if *old_fingerprint == slot.type_fingerprint => {
                    candidate.push(StateSnapshotEntry {
                        identity: slot.identity.clone(),
                        type_fingerprint: slot.type_fingerprint,
                        value: old_value.clone(),
                    });
                    report.transferred.push(slot.identity.clone());
                }
                Some((old_fingerprint, _)) => {
                    report.reset.push(ResetStateSlot {
                        identity: slot.identity.clone(),
                        reason: ResetStateReason::TypeChanged,
                    });
                    report.incompatible.push(IncompatibleStateSlot {
                        identity: slot.identity.clone(),
                        previous_type: *old_fingerprint,
                        next_type: slot.type_fingerprint,
                    });
                    if let Some(initializer) = &slot.initializer {
                        candidate.push(StateSnapshotEntry {
                            identity: slot.identity.clone(),
                            type_fingerprint: slot.type_fingerprint,
                            value: initializer.clone(),
                        });
                    }
                }
                None => {
                    report.reset.push(ResetStateSlot {
                        identity: slot.identity.clone(),
                        reason: ResetStateReason::NewSlot,
                    });
                    if let Some(initializer) = &slot.initializer {
                        candidate.push(StateSnapshotEntry {
                            identity: slot.identity.clone(),
                            type_fingerprint: slot.type_fingerprint,
                            value: initializer.clone(),
                        });
                    }
                }
            }
        }

        for identity in self.slots.keys() {
            if !schema_identities.contains(identity) {
                report.removed.push(identity.clone());
            }
        }
        report.transferred.sort();
        report
            .reset
            .sort_by(|left, right| left.identity.cmp(&right.identity));
        report
            .incompatible
            .sort_by(|left, right| left.identity.cmp(&right.identity));
        report.removed.sort();

        let candidate_snapshot = PortableStateSnapshot::new(candidate)?;
        Ok(PreparedStateTransfer {
            candidate: candidate_snapshot,
            report,
            base_revision: None,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ResetStateReason {
    NewSlot,
    TypeChanged,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResetStateSlot {
    pub identity: StateIdentity,
    pub reason: ResetStateReason,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IncompatibleStateSlot {
    pub identity: StateIdentity,
    pub previous_type: TypeFingerprint,
    pub next_type: TypeFingerprint,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReconcileReport {
    pub transferred: Vec<StateIdentity>,
    pub reset: Vec<ResetStateSlot>,
    pub incompatible: Vec<IncompatibleStateSlot>,
    pub removed: Vec<StateIdentity>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedStateTransfer {
    candidate: PortableStateSnapshot,
    report: ReconcileReport,
    base_revision: Option<u64>,
}

impl PreparedStateTransfer {
    pub fn candidate(&self) -> &PortableStateSnapshot {
        &self.candidate
    }

    pub fn report(&self) -> &ReconcileReport {
        &self.report
    }
}

/// Mutable owner for the active snapshot. Reconciliation is prepared fully,
/// validated, then committed by a single snapshot replacement.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateSnapshotStore {
    active: PortableStateSnapshot,
    revision: u64,
}

impl StateSnapshotStore {
    pub fn new(active: PortableStateSnapshot) -> Result<Self, StateTransferError> {
        active.validate()?;
        Ok(Self {
            active,
            revision: 0,
        })
    }

    pub fn active(&self) -> &PortableStateSnapshot {
        &self.active
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn prepare(
        &self,
        next_schema: &[StateSchemaEntry],
    ) -> Result<PreparedStateTransfer, StateTransferError> {
        let mut prepared = self.active.prepare_reconciliation(next_schema)?;
        prepared.base_revision = Some(self.revision);
        Ok(prepared)
    }

    /// Validates and stages a native AOT snapshot for one exact, already
    /// verified OTA candidate. The existing active snapshot is left untouched
    /// until the returned preparation is committed. A failed context or
    /// schema check cannot advance this store's revision.
    pub fn prepare_aot_handoff(
        &self,
        handoff: &AotStateHandoff,
        expected_context: &AotStateHandoffContext,
        candidate_schema: &[StateSchemaEntry],
    ) -> Result<PreparedStateTransfer, AotStateActivationError> {
        handoff.validate_for_activation(expected_context)?;
        if candidate_schema
            .iter()
            .any(|slot| slot.identity.app != expected_context.app_identity)
        {
            return Err(AotStateActivationError::InvalidCandidateSchemaApp);
        }
        let mut prepared = handoff.snapshot.prepare_reconciliation(candidate_schema)?;
        prepared.base_revision = Some(self.revision);
        Ok(prepared)
    }

    /// Decodes, authenticates structurally, context-checks, and stages an
    /// encoded NXAH envelope for one exact verified candidate. This is the
    /// preferred receiver entry point because malformed bytes cannot produce
    /// a preparation, let alone mutate the active store.
    pub fn prepare_aot_handoff_bytes(
        &self,
        encoded: &[u8],
        expected_context: &AotStateHandoffContext,
        candidate_schema: &[StateSchemaEntry],
    ) -> Result<PreparedStateTransfer, AotStateActivationError> {
        let handoff = AotStateHandoff::decode(encoded)?;
        self.prepare_aot_handoff(&handoff, expected_context, candidate_schema)
    }

    pub fn commit(
        &mut self,
        prepared: PreparedStateTransfer,
    ) -> Result<ReconcileReport, StateTransferError> {
        if prepared.base_revision != Some(self.revision) {
            return Err(StateTransferError::StalePreparedTransfer);
        }
        prepared.candidate.validate()?;
        let next_revision = self
            .revision
            .checked_add(1)
            .ok_or(StateTransferError::RevisionOverflow)?;
        self.active = prepared.candidate;
        self.revision = next_revision;
        Ok(prepared.report)
    }

    pub fn reconcile_and_commit(
        &mut self,
        next_schema: &[StateSchemaEntry],
    ) -> Result<ReconcileReport, StateTransferError> {
        let prepared = self.prepare(next_schema)?;
        self.commit(prepared)
    }
}

/// Failure while validating or preparing an NXAH v1 state transfer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AotStateActivationError {
    Handoff(AotStateHandoffError),
    StateTransfer(StateTransferError),
    InvalidCandidateSchemaApp,
}

impl fmt::Display for AotStateActivationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Handoff(error) => write!(formatter, "{error}"),
            Self::StateTransfer(error) => write!(formatter, "{error}"),
            Self::InvalidCandidateSchemaApp => {
                formatter.write_str("candidate state schema belongs to another app")
            }
        }
    }
}

impl std::error::Error for AotStateActivationError {}

impl From<AotStateHandoffError> for AotStateActivationError {
    fn from(error: AotStateHandoffError) -> Self {
        Self::Handoff(error)
    }
}

impl From<StateTransferError> for AotStateActivationError {
    fn from(error: StateTransferError) -> Self {
        Self::StateTransfer(error)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StateTransferError {
    InvalidIdentity(&'static str),
    DuplicateIdentity,
    DuplicateSchemaIdentity,
    InvalidRecordOrder,
    Limit(&'static str),
    StalePreparedTransfer,
    RevisionOverflow,
}

impl fmt::Display for StateTransferError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidIdentity(reason) => write!(formatter, "invalid state identity: {reason}"),
            Self::DuplicateIdentity => formatter.write_str("duplicate identity in state snapshot"),
            Self::DuplicateSchemaIdentity => {
                formatter.write_str("duplicate identity in next state schema")
            }
            Self::InvalidRecordOrder => {
                formatter.write_str("record state fields must have sorted unique IDs")
            }
            Self::Limit(reason) => write!(formatter, "state transfer limit exceeded: {reason}"),
            Self::StalePreparedTransfer => {
                formatter.write_str("prepared state transfer is stale or unbound")
            }
            Self::RevisionOverflow => formatter.write_str("state transfer revision overflow"),
        }
    }
}

impl std::error::Error for StateTransferError {}

#[derive(Default)]
struct SnapshotBudget {
    bytes: usize,
    values: usize,
}

impl SnapshotBudget {
    fn add_bytes(&mut self, count: usize) -> Result<(), StateTransferError> {
        self.bytes = self
            .bytes
            .checked_add(count)
            .filter(|total| *total <= MAX_SNAPSHOT_TOTAL_BYTES)
            .ok_or(StateTransferError::Limit("snapshot total bytes"))?;
        Ok(())
    }

    fn add_value(&mut self, depth: usize) -> Result<(), StateTransferError> {
        if depth > MAX_VALUE_DEPTH {
            return Err(StateTransferError::Limit("state value nesting depth"));
        }
        self.values = self
            .values
            .checked_add(1)
            .filter(|total| *total <= MAX_SNAPSHOT_VALUE_NODES)
            .ok_or(StateTransferError::Limit("state value node count"))?;
        Ok(())
    }
}

fn validate_value(
    value: &PortableStateValue,
    depth: usize,
    budget: &mut SnapshotBudget,
) -> Result<(), StateTransferError> {
    budget.add_value(depth)?;
    match value {
        PortableStateValue::String(value) => {
            if value.len() > MAX_STATE_VALUE_BYTES {
                return Err(StateTransferError::Limit("single state string bytes"));
            }
            budget.add_bytes(value.len())?;
        }
        PortableStateValue::Bytes(value) => {
            if value.len() > MAX_STATE_VALUE_BYTES {
                return Err(StateTransferError::Limit("single state byte value"));
            }
            budget.add_bytes(value.len())?;
        }
        PortableStateValue::List(items) => {
            validate_collection_len(items.len())?;
            for item in items {
                validate_value(item, depth + 1, budget)?;
            }
        }
        PortableStateValue::Record(fields) => {
            validate_collection_len(fields.len())?;
            let mut previous = None;
            for field in fields {
                if previous.is_some_and(|id| id >= field.field_id) {
                    return Err(StateTransferError::InvalidRecordOrder);
                }
                previous = Some(field.field_id);
                validate_value(&field.value, depth + 1, budget)?;
            }
        }
        PortableStateValue::Enum { payload, .. } => {
            if let Some(payload) = payload {
                validate_value(payload, depth + 1, budget)?;
            }
        }
        PortableStateValue::Optional(payload) => {
            if let Some(payload) = payload {
                validate_value(payload, depth + 1, budget)?;
            }
        }
        PortableStateValue::HeapObject { fields, .. } => {
            validate_collection_len(fields.len())?;
            let mut previous = None;
            for field in fields {
                if previous.is_some_and(|id| id >= field.field_id) {
                    return Err(StateTransferError::InvalidRecordOrder);
                }
                previous = Some(field.field_id);
                validate_value(&field.value, depth + 1, budget)?;
            }
        }
        PortableStateValue::Null
        | PortableStateValue::Bool(_)
        | PortableStateValue::I32(_)
        | PortableStateValue::I64(_)
        | PortableStateValue::F64(_) => {}
    }
    Ok(())
}

fn validate_collection_len(length: usize) -> Result<(), StateTransferError> {
    if length > MAX_COLLECTION_ITEMS {
        return Err(StateTransferError::Limit("state collection item count"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fingerprint(byte: u8) -> TypeFingerprint {
        TypeFingerprint([byte; 32])
    }

    fn identity(
        mounted_instance: u64,
        item_key: Option<CollectionItemKey>,
        declaration: u32,
    ) -> StateIdentity {
        StateIdentity {
            app: "com.example.app".into(),
            declaration_owner: DeclarationId(10),
            mounted_instance,
            collection_item_key: item_key,
            state_declaration: StateId(declaration),
        }
    }

    fn entry(
        identity: StateIdentity,
        type_fingerprint: TypeFingerprint,
        value: PortableStateValue,
    ) -> StateSnapshotEntry {
        StateSnapshotEntry {
            identity,
            type_fingerprint,
            value,
        }
    }

    fn schema(
        identity: StateIdentity,
        type_fingerprint: TypeFingerprint,
        initializer: Option<PortableStateValue>,
    ) -> StateSchemaEntry {
        StateSchemaEntry {
            identity,
            type_fingerprint,
            initializer,
        }
    }

    #[test]
    fn transfers_only_exact_identity_and_matching_type_fingerprint() {
        let state = identity(1, None, 7);
        let active = PortableStateSnapshot::new(vec![entry(
            state.clone(),
            fingerprint(1),
            PortableStateValue::I64(12),
        )])
        .expect("valid snapshot");
        let prepared = active
            .prepare_reconciliation(&[schema(state.clone(), fingerprint(1), None)])
            .expect("compatible schema");
        assert_eq!(
            prepared.candidate().get(&state),
            Some((&fingerprint(1), &PortableStateValue::I64(12)))
        );
        assert_eq!(prepared.report().transferred, vec![state]);
        assert!(prepared.report().reset.is_empty());
        assert!(prepared.report().incompatible.is_empty());
    }

    #[test]
    fn type_change_resets_initializer_and_reports_incompatibility() {
        let state = identity(1, None, 7);
        let active = PortableStateSnapshot::new(vec![entry(
            state.clone(),
            fingerprint(1),
            PortableStateValue::I64(12),
        )])
        .expect("valid snapshot");
        let prepared = active
            .prepare_reconciliation(&[schema(
                state.clone(),
                fingerprint(2),
                Some(PortableStateValue::String("fresh".into())),
            )])
            .expect("changed schema");
        assert_eq!(
            prepared.candidate().get(&state),
            Some((&fingerprint(2), &PortableStateValue::String("fresh".into())))
        );
        assert_eq!(
            prepared.report().reset,
            vec![ResetStateSlot {
                identity: state.clone(),
                reason: ResetStateReason::TypeChanged,
            }]
        );
        assert_eq!(
            prepared.report().incompatible,
            vec![IncompatibleStateSlot {
                identity: state,
                previous_type: fingerprint(1),
                next_type: fingerprint(2),
            }]
        );
    }

    #[test]
    fn remounted_instance_does_not_inherit_state() {
        let previous = identity(1, None, 7);
        let remounted = identity(2, None, 7);
        let active = PortableStateSnapshot::new(vec![entry(
            previous.clone(),
            fingerprint(1),
            PortableStateValue::I32(44),
        )])
        .expect("valid snapshot");
        let prepared = active
            .prepare_reconciliation(&[schema(
                remounted.clone(),
                fingerprint(1),
                Some(PortableStateValue::I32(0)),
            )])
            .expect("remounted schema");
        assert_eq!(
            prepared.candidate().get(&remounted),
            Some((&fingerprint(1), &PortableStateValue::I32(0)))
        );
        assert_eq!(
            prepared.report().reset,
            vec![ResetStateSlot {
                identity: remounted,
                reason: ResetStateReason::NewSlot,
            }]
        );
        assert_eq!(prepared.report().removed, vec![previous]);
        assert!(prepared.report().transferred.is_empty());
    }

    #[test]
    fn collection_item_keys_isolate_state_between_rows() {
        let first = identity(9, Some(CollectionItemKey::String("row-a".into())), 4);
        let second = identity(9, Some(CollectionItemKey::String("row-b".into())), 4);
        let active = PortableStateSnapshot::new(vec![entry(
            first.clone(),
            fingerprint(3),
            PortableStateValue::Bool(true),
        )])
        .expect("valid snapshot");
        let prepared = active
            .prepare_reconciliation(&[
                schema(first.clone(), fingerprint(3), None),
                schema(
                    second.clone(),
                    fingerprint(3),
                    Some(PortableStateValue::Bool(false)),
                ),
            ])
            .expect("keyed schema");
        assert_eq!(
            prepared.candidate().get(&first),
            Some((&fingerprint(3), &PortableStateValue::Bool(true)))
        );
        assert_eq!(
            prepared.candidate().get(&second),
            Some((&fingerprint(3), &PortableStateValue::Bool(false)))
        );
        assert_eq!(prepared.report().transferred, vec![first]);
        assert_eq!(prepared.report().reset[0].identity, second);
    }

    #[test]
    fn snapshot_rejects_malformed_bounds_before_allocating_active_state() {
        let too_many = (0..=MAX_PORTABLE_SNAPSHOT_SLOTS)
            .map(|index| {
                entry(
                    identity(index as u64, None, index as u32),
                    fingerprint(1),
                    PortableStateValue::Null,
                )
            })
            .collect();
        assert_eq!(
            PortableStateSnapshot::new(too_many),
            Err(StateTransferError::Limit("snapshot slot count"))
        );

        let too_large_value = PortableStateSnapshot::new(vec![entry(
            identity(1, None, 1),
            fingerprint(1),
            PortableStateValue::Bytes(vec![0; MAX_STATE_VALUE_BYTES + 1]),
        )]);
        assert_eq!(
            too_large_value,
            Err(StateTransferError::Limit("single state byte value"))
        );
    }

    #[test]
    fn failed_reconciliation_does_not_partially_commit() {
        let original_identity = identity(1, None, 7);
        let original_value = PortableStateValue::I64(12);
        let active = PortableStateSnapshot::new(vec![entry(
            original_identity.clone(),
            fingerprint(1),
            original_value.clone(),
        )])
        .expect("valid snapshot");
        let mut store = StateSnapshotStore::new(active.clone()).expect("valid store");
        let duplicate_schema = [
            schema(original_identity.clone(), fingerprint(1), None),
            schema(original_identity.clone(), fingerprint(1), None),
        ];
        assert_eq!(
            store.reconcile_and_commit(&duplicate_schema),
            Err(StateTransferError::DuplicateSchemaIdentity)
        );
        assert_eq!(store.active(), &active);
        assert_eq!(
            store.active().get(&original_identity),
            Some((&fingerprint(1), &original_value))
        );
    }

    #[test]
    fn stale_or_unbound_preparations_cannot_replace_the_active_snapshot() {
        let active = PortableStateSnapshot::default();
        let mut store = StateSnapshotStore::new(active.clone()).expect("valid store");
        let target_identity = identity(1, None, 7);
        let first = store
            .prepare(&[schema(
                target_identity.clone(),
                fingerprint(1),
                Some(PortableStateValue::I32(1)),
            )])
            .expect("first preparation");
        let stale = store
            .prepare(&[schema(
                target_identity.clone(),
                fingerprint(1),
                Some(PortableStateValue::I32(2)),
            )])
            .expect("second preparation from same revision");

        store.commit(first).expect("first candidate commits");
        let committed = store.active().clone();
        assert_eq!(store.revision(), 1);
        assert_eq!(
            store.commit(stale),
            Err(StateTransferError::StalePreparedTransfer)
        );
        assert_eq!(store.active(), &committed);
        assert_eq!(store.revision(), 1);

        let unbound = store
            .active()
            .prepare_reconciliation(&[schema(
                target_identity,
                fingerprint(1),
                Some(PortableStateValue::I32(3)),
            )])
            .expect("unbound preparation");
        assert_eq!(
            store.commit(unbound),
            Err(StateTransferError::StalePreparedTransfer)
        );
        assert_eq!(store.active(), &committed);
        assert_eq!(store.revision(), 1);
    }

    fn aot_context() -> AotStateHandoffContext {
        AotStateHandoffContext {
            app_identity: "com.example.app".into(),
            host_id: "ios.host.1".into(),
            source_release_sequence: 4,
            source_generation: 19,
            snapshot_revision: 23,
            source_schema_digest: [0x31; 32],
            candidate_artifact_digest: [0x72; 32],
        }
    }

    fn aot_handoff(
        context: AotStateHandoffContext,
        entries: Vec<StateSnapshotEntry>,
    ) -> AotStateHandoff {
        AotStateHandoff::new(
            context,
            vec![DeclarationId(10)],
            PortableStateSnapshot::new(entries).expect("valid AOT state snapshot"),
        )
        .expect("valid AOT state handoff")
    }

    #[test]
    fn aot_handoff_is_reconciled_against_candidate_schema_before_atomic_commit() {
        let retained = identity(1, None, 7);
        let added = identity(2, None, 8);
        let handoff = aot_handoff(
            aot_context(),
            vec![entry(
                retained.clone(),
                fingerprint(1),
                PortableStateValue::I64(42),
            )],
        );
        let encoded = handoff.encode().expect("encode");
        let mut store =
            StateSnapshotStore::new(PortableStateSnapshot::default()).expect("valid store");
        let prepared = store
            .prepare_aot_handoff_bytes(
                &encoded,
                &handoff.context,
                &[
                    schema(retained.clone(), fingerprint(1), None),
                    schema(
                        added.clone(),
                        fingerprint(2),
                        Some(PortableStateValue::I32(0)),
                    ),
                ],
            )
            .expect("candidate-bound handoff preparation");

        // Preparation only creates a private candidate; native state remains
        // unchanged until the transaction's explicit commit point.
        assert_eq!(store.active(), &PortableStateSnapshot::default());
        assert_eq!(store.revision(), 0);
        assert_eq!(
            prepared.candidate().get(&retained),
            Some((&fingerprint(1), &PortableStateValue::I64(42)))
        );
        assert_eq!(
            prepared.candidate().get(&added),
            Some((&fingerprint(2), &PortableStateValue::I32(0)))
        );
        assert_eq!(prepared.report().transferred, vec![retained.clone()]);
        assert_eq!(prepared.report().reset[0].identity, added.clone());

        store
            .commit(prepared)
            .expect("commit verified candidate state");
        assert_eq!(store.revision(), 1);
        assert_eq!(
            store.active().get(&retained),
            Some((&fingerprint(1), &PortableStateValue::I64(42)))
        );
        assert_eq!(
            store.active().get(&added),
            Some((&fingerprint(2), &PortableStateValue::I32(0)))
        );
    }

    #[test]
    fn rejected_aot_handoffs_and_schemas_leave_active_state_unchanged() {
        let existing = identity(9, None, 99);
        let active = PortableStateSnapshot::new(vec![entry(
            existing.clone(),
            fingerprint(9),
            PortableStateValue::I32(99),
        )])
        .expect("active snapshot");
        let store = StateSnapshotStore::new(active.clone()).expect("valid store");
        let context = aot_context();
        let imported = identity(1, None, 7);
        let handoff = aot_handoff(
            context.clone(),
            vec![entry(
                imported.clone(),
                fingerprint(1),
                PortableStateValue::I64(42),
            )],
        );
        let encoded = handoff.encode().expect("encode");
        let good_schema = [schema(imported.clone(), fingerprint(1), None)];

        let mut wrong_candidate = context.clone();
        wrong_candidate.candidate_artifact_digest[0] ^= 1;
        assert!(matches!(
            store.prepare_aot_handoff_bytes(&encoded, &wrong_candidate, &good_schema),
            Err(AotStateActivationError::Handoff(
                AotStateHandoffError::Invalid("activation context mismatch")
            ))
        ));

        let duplicate_schema = [good_schema[0].clone(), good_schema[0].clone()];
        assert!(matches!(
            store.prepare_aot_handoff_bytes(&encoded, &context, &duplicate_schema),
            Err(AotStateActivationError::StateTransfer(
                StateTransferError::DuplicateSchemaIdentity
            ))
        ));

        let foreign_app_schema = [schema(
            StateIdentity {
                app: "com.attacker.app".into(),
                ..imported
            },
            fingerprint(1),
            None,
        )];
        assert_eq!(
            store.prepare_aot_handoff_bytes(&encoded, &context, &foreign_app_schema),
            Err(AotStateActivationError::InvalidCandidateSchemaApp)
        );

        let mut corrupt = encoded;
        corrupt[12 + 2] ^= 1;
        assert_eq!(
            store.prepare_aot_handoff_bytes(&corrupt, &context, &good_schema),
            Err(AotStateActivationError::Handoff(
                AotStateHandoffError::DigestMismatch
            ))
        );

        // Even when a caller hands us an in-memory object rather than encoded
        // bytes, the context and single-app state invariant are rechecked.
        let mut cross_app = handoff.clone();
        cross_app.snapshot = PortableStateSnapshot::new(vec![entry(
            StateIdentity {
                app: "com.attacker.app".into(),
                declaration_owner: DeclarationId(1),
                mounted_instance: 1,
                collection_item_key: None,
                state_declaration: StateId(1),
            },
            fingerprint(1),
            PortableStateValue::Null,
        )])
        .expect("valid foreign snapshot in isolation");
        assert!(matches!(
            store.prepare_aot_handoff(&cross_app, &context, &good_schema),
            Err(AotStateActivationError::Handoff(
                AotStateHandoffError::Invalid("state app identity mismatch")
            ))
        ));

        assert_eq!(store.active(), &active);
        assert_eq!(store.revision(), 0);
    }
}
