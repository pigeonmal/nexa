//! Portable program schema, `.nxb` v1 encoding, and transactional update deltas.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use nexa_bytecode::{
    CapabilityId, Constant, FunctionBody, FunctionId, Instruction, Register, RegisterType, StateId,
    StyleButtonShape, StyleColor, StyleShadow, StyleSpec, canonical_style_f64,
};
use sha2::{Digest, Sha256};

mod aot_state_handoff;
mod native_compatibility;
pub mod navigation_link;
pub mod route_handoff;
mod state_transfer;

pub use aot_state_handoff::{
    AotStateHandoff, AotStateHandoffContext, AotStateHandoffError, MAX_AOT_STATE_HANDOFF_BYTES,
    MAX_AOT_STATE_NAVIGATION_ROUTES,
};

pub use native_compatibility::NativeFunctionCompatibility;

pub use state_transfer::{
    AotStateActivationError, CollectionItemKey, IncompatibleStateSlot, MAX_PORTABLE_SNAPSHOT_SLOTS,
    MAX_SNAPSHOT_TOTAL_BYTES, MAX_STATE_VALUE_BYTES, PortableStateField, PortableStateSnapshot,
    PortableStateValue, PortableStateValueTag, PreparedStateTransfer, ReconcileReport,
    ResetStateReason, ResetStateSlot, StateIdentity, StateSchemaEntry, StateSnapshotEntry,
    StateSnapshotStore, StateTransferError, TypeFingerprint,
};

pub const FORMAT_MAJOR: u16 = 1;
pub const FORMAT_MINOR: u16 = 0;
pub const HEADER_SIZE: usize = 32;
pub const SECTION_TABLE_ENTRY_SIZE: usize = 24;
pub const MAX_PROGRAM_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_SECTIONS: usize = 64;
pub const MAX_POOL_ENTRIES: usize = 1_000_000;
pub const MAX_RECORD_ITEMS: usize = 65_536;
/// Maximum steps in one extraction binding path (section-4 wire tag 7).
pub const MAX_EXTRACTION_PATH_STEPS: usize = 64;
/// Maximum encoded development delta size (including its 12-byte envelope).
pub const MAX_DELTA_BYTES: usize = 32 * 1024 * 1024;
/// Raster image media types accepted for packaged `Image` resources. The
/// descriptor is the only place the media type is recorded (`.nxb` section
/// 7); NXRS v1 carries id+length+digest+bytes per entry and is unchanged.
pub const IMAGE_PNG_MEDIA_TYPE: &str = "image/png";
pub const IMAGE_JPEG_MEDIA_TYPE: &str = "image/jpeg";
pub const IMAGE_WEBP_MEDIA_TYPE: &str = "image/webp";
/// Bounded JSON string catalog: `{"format":1,"kind":"strings","locale":..,"entries":{..}}`.
pub const STRING_CATALOG_MEDIA_TYPE: &str = "application/x-nexa-strings+json";
/// Bounded JSON theme catalog: `{"format":1,"kind":"theme","name":..,"tokens":{..}}`.
pub const THEME_CATALOG_MEDIA_TYPE: &str = "application/x-nexa-theme+json";
/// Per-resource cap matching the NXRS installers' per-entry bound.
pub const MAX_IMAGE_RESOURCE_BYTES: u64 = 256 * 1024 * 1024;
/// Content catalogs are small text payloads, not media: 1 MiB per catalog.
pub const MAX_CONTENT_CATALOG_BYTES: u64 = 1024 * 1024;
/// Maximum entries/tokens in one content catalog (mirrored by native parsers).
pub const MAX_CONTENT_CATALOG_ENTRIES: usize = 8192;
/// Maximum UTF-8 bytes of one catalog key (mirrored by native parsers).
pub const MAX_CONTENT_CATALOG_KEY_BYTES: usize = 256;
/// Maximum UTF-8 bytes of one catalog value (mirrored by native parsers).
pub const MAX_CONTENT_CATALOG_VALUE_BYTES: usize = 4096;

pub fn is_image_media_type(media_type: &str) -> bool {
    matches!(
        media_type,
        IMAGE_PNG_MEDIA_TYPE | IMAGE_JPEG_MEDIA_TYPE | IMAGE_WEBP_MEDIA_TYPE
    )
}

pub fn is_content_catalog_media_type(media_type: &str) -> bool {
    matches!(
        media_type,
        STRING_CATALOG_MEDIA_TYPE | THEME_CATALOG_MEDIA_TYPE
    )
}
const DELTA_MAGIC: &[u8; 4] = b"NXPD";
const DELTA_CODEC_VERSION: u16 = 1;
const SECTION_OPTIONAL: u16 = 1;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TemplateId(pub u32);
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DeclarationId(pub u32);
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NodeId(pub u64);
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct BindingId(pub u32);
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ResourceId(pub u32);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[repr(u16)]
pub enum SectionKind {
    Manifest = 1,
    TypesAndConstants = 2,
    StateSchema = 3,
    RenderTemplates = 4,
    Bytecode = 5,
    Capabilities = 6,
    Resources = 7,
    SourceMap = 8,
}

impl SectionKind {
    fn from_raw(value: u16) -> Option<Self> {
        Some(match value {
            1 => Self::Manifest,
            2 => Self::TypesAndConstants,
            3 => Self::StateSchema,
            4 => Self::RenderTemplates,
            5 => Self::Bytecode,
            6 => Self::Capabilities,
            7 => Self::Resources,
            8 => Self::SourceMap,
            _ => return None,
        })
    }
    fn required(self) -> bool {
        (self as u16) <= 6
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SectionDigest {
    pub kind: u16,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Manifest {
    pub app_identity: String,
    pub minimum_runtime_abi: u32,
    pub semantic_contract_version: u32,
    pub section_digests: Vec<SectionDigest>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TypeKind {
    Bool,
    I32,
    I64,
    F64,
    String,
    Bytes,
    Optional(u32),
    List(u32),
    Record(Vec<TypeField>),
    Enum(Vec<EnumVariant>),
    /// ABI 8 (wire tag 11): a native task-cancellation handle. Values ride
    /// in I64 registers as VM-issued spawn tokens (0 = no task); the
    /// descriptor exists so state fingerprints distinguish handle slots
    /// from plain Int64 slots.
    TaskHandle,
    /// ABI 8 (wire tag 12): a set of the element descriptor. Values ride
    /// in List registers (deduplicated by `MakeSet`).
    Set(u32),
    /// ABI 8 (wire tag 13): a map from `key` to `value` descriptors.
    /// Values ride in List<ValueType(pair)> registers: a list of pair
    /// records (fields `key`, `value`) built by `MakeMap`; `pair` names
    /// that synthetic record descriptor.
    Map {
        key: u32,
        value: u32,
        pair: u32,
    },
    /// ABI 10 (wire tag 14): a user class descriptor; fields in
    /// declaration order. Values ride `RegisterType::Object(id)`
    /// managed-heap handles in the VM.
    Class(Vec<TypeField>),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TypeField {
    pub name: String,
    pub type_id: u32,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnumVariant {
    pub name: String,
    pub payload_type: Option<u32>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct TypesAndConstants {
    pub types: Vec<TypeDescriptor>,
    pub constants: Vec<Constant>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TypeDescriptor {
    pub id: u32,
    pub kind: TypeKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StateSchema {
    pub slots: Vec<StateSlot>,
    pub bindings: Vec<BindingDescriptor>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StateSlot {
    pub id: StateId,
    pub declaration_owner: u32,
    pub type_fingerprint: [u8; 32],
    pub initializer_constant: Option<u32>,
    pub dependencies: Vec<BindingId>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BindingDescriptor {
    pub id: BindingId,
    pub type_fingerprint: [u8; 32],
    pub dependencies: Vec<StateId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum BuiltinNodeKind {
    Text = 1,
    Button = 2,
    Column = 3,
    Row = 4,
    Stack = 5,
    Image = 6,
    TextInput = 7,
    FastList = 8,
    NavigationLink = 9,
    Other = 255,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TypedNodeValue {
    Constant(u32),
    Binding(BindingId),
    Function(FunctionId),
    Type(u32),
    Bool(bool),
    I64(i64),
    /// ABI 6 aggregate-extraction binding (wire tag 7): reads a scalar out of
    /// the composite value behind `binding` (a section-3 binding whose single
    /// dependency is the base state slot) by walking `path`. An empty path is
    /// a direct scalar read. `fallback` is a section-2 scalar constant used
    /// when a step cannot be taken (enum variant mismatch, list index out of
    /// bounds); without it such a value fails closed in the native decoder.
    Extraction {
        binding: BindingId,
        mode: BindingMode,
        path: Vec<ExtractionStep>,
        fallback: Option<u32>,
    },
    /// ABI 8 (wire tag 8): one runtime-evaluated style field carried as a
    /// trailing argument of a styled render node, after the optional
    /// static `Constant::Style` argument. `field` codes follow
    /// `STYLE_FIELD_*` constants below; `value` is the nested scalar
    /// render value (constant/binding/extraction) the host substitutes
    /// into that style field on every render. Static-field programs are
    /// byte-identical to ABI 7 (no tag 8 values are emitted).
    StyleField {
        field: u8,
        value: Box<TypedNodeValue>,
    },
    /// ABI 9 (wire tag 9): a Bool-conditioned choice between two nested
    /// scalar render values (a lowered `Expr::Conditional`), used as the
    /// nested value of a `StyleField` so hosts evaluate computed dynamic
    /// colors per render. `condition` must resolve to a Bool binding /
    /// extraction / constant; `then_value` / `else_value` are the two
    /// branches in declaration order. Static-field programs never emit
    /// this tag, so their encoding stays byte-identical.
    Conditional {
        condition: Box<TypedNodeValue>,
        then_value: Box<TypedNodeValue>,
        else_value: Box<TypedNodeValue>,
    },
}

/// ABI 8 dynamic style-field codes carried by
/// [`TypedNodeValue::StyleField`]. Numeric fields accept I32/I64/F64
/// binding values; color fields accept String binding values containing a
/// hex color or theme-token name; Bool fields accept Bool bindings.
pub mod style_fields {
    pub const WIDTH: u8 = 1;
    pub const HEIGHT: u8 = 2;
    pub const MIN_WIDTH: u8 = 3;
    pub const MAX_WIDTH: u8 = 4;
    pub const MIN_HEIGHT: u8 = 5;
    pub const MAX_HEIGHT: u8 = 6;
    pub const BACKGROUND: u8 = 7;
    pub const BORDER_COLOR: u8 = 8;
    pub const BORDER_WIDTH: u8 = 9;
    pub const CORNER_RADIUS: u8 = 10;
    pub const CORNER_RADIUS_BOTTOM: u8 = 11;
    pub const OPACITY: u8 = 12;
    pub const FONT_SIZE: u8 = 13;
    pub const LINE_HEIGHT: u8 = 14;
    pub const LETTER_SPACING: u8 = 15;
    pub const TEXT_COLOR: u8 = 16;
    pub const TINT: u8 = 17;
    pub const Z_INDEX: u8 = 18;
    pub const LINE_LIMIT: u8 = 19;
    pub const SCALE: u8 = 20;
    pub const SCALE_Y: u8 = 21;
    pub const OFFSET_Y: u8 = 22;
    pub const ROTATION: u8 = 23;
    pub const BLUR: u8 = 24;
    pub const PADDING_TOP: u8 = 25;
    pub const PADDING_BOTTOM: u8 = 26;
    pub const PADDING_LEADING: u8 = 27;
    pub const PADDING_TRAILING: u8 = 28;
    pub const MARGIN_TOP: u8 = 29;
    pub const MARGIN_BOTTOM: u8 = 30;
    pub const MARGIN_LEADING: u8 = 31;
    pub const MARGIN_TRAILING: u8 = 32;
    pub const ITALIC: u8 = 33;
    pub const UNDERLINE: u8 = 34;
    pub const STRIKETHROUGH: u8 = 35;
    /// Layout gap override (trailing argument of a Layout node).
    pub const GAP: u8 = 40;
    /// Glass effect tint color (String binding); presence also sets the
    /// static `glass` flag consumption on hosts that support it.
    pub const GLASS_TINT: u8 = 41;
    /// Animation/marquee/reveal/number-flow specifications ride as
    /// String constants in the nested value (pinned textual encodings
    /// documented at the compiler lowering sites); hosts parse them into
    /// native animation parameters.
    pub const ANIMATION: u8 = 50;
    pub const MARQUEE: u8 = 51;
    pub const TEXT_REVEAL: u8 = 52;
    pub const NUMBER_FLOW: u8 = 53;
    /// Marquee `playing` Bool binding (constants ride in code 51).
    pub const MARQUEE_PLAYING: u8 = 54;
    /// Text-reveal runtime state bindings (constants ride in code 52):
    /// active flag, playing flag, enabled flag, segments, position,
    /// seek revision.
    pub const REVEAL_ACTIVE: u8 = 55;
    pub const REVEAL_PLAYING: u8 = 56;
    pub const REVEAL_ENABLED: u8 = 57;
    pub const REVEAL_SEGMENTS: u8 = 58;
    pub const REVEAL_POSITION: u8 = 59;
    pub const REVEAL_SEEK_REVISION: u8 = 60;
    /// ABI 9 dynamic shadow parts (String binding for the color code,
    /// numeric bindings for the rest), applied over the static
    /// `StyleSpec.shadow` placeholder by hosts on every render.
    pub const SHADOW_COLOR: u8 = 61;
    pub const SHADOW_RADIUS: u8 = 62;
    pub const SHADOW_X: u8 = 63;
    pub const SHADOW_Y: u8 = 64;
}

/// Which state instance an extraction binding resolves against.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum BindingMode {
    /// The canonical instance (`mounted_instance=0`, no collection item key).
    Canonical = 0,
    /// The instance keyed by the enclosing count-FastList row index
    /// (`collection_item_key = I64(row_index)`), falling back to canonical
    /// when no item-keyed entry exists.
    RowIndex = 1,
    /// ABI 8: the element at the enclosing collection row index of the
    /// base list value (FastList `items:` / ForEach rows). The host takes
    /// `base[row_index]` first, then applies `path`. Requires ABI 8.
    Item = 2,
    /// ABI 8: the element at `[section_index][row_index]` of the base
    /// list-of-lists value (FastList `sections:` rows). Requires ABI 8.
    SectionItem = 3,
    /// ABI 8: the enclosing collection row index itself (FastList/ForEach
    /// `index` binding), as an I32 value at `[0]`-element decode fallback.
    /// The `path` must be empty; hosts substitute the live row index.
    RowIndexValue = 4,
    /// ABI 8: the enclosing section index itself (FastList `sections:`
    /// section binding). The `path` must be empty.
    SectionIndexValue = 5,
}

impl BindingMode {
    fn from_raw(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Canonical,
            1 => Self::RowIndex,
            2 => Self::Item,
            3 => Self::SectionItem,
            4 => Self::RowIndexValue,
            5 => Self::SectionIndexValue,
            _ => return None,
        })
    }
}

/// One step of an [`TypedNodeValue::Extraction`] path, applied to the base
/// state value in order. Wire tags: 1 Field, 2 Index, 3 ListLength,
/// 4 EnumPayload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExtractionStep {
    /// Record field by declaration-order index.
    Field(u32),
    /// List element by constant index.
    Index(u32),
    /// List length (yields an Int32 scalar).
    ListLength,
    /// Payload of the given enum variant; fails when the value's variant
    /// differs (the extraction `fallback` then applies).
    EnumPayload(u32),
    /// ABI 8 (wire tag 5): the current collection row's element —
    /// `current[row_index]` where `current` is the list reached by the
    /// preceding steps. Compilers pin row-item extractions as
    /// `collectionSteps + [RowItemElement] + suffix`.
    RowItemElement,
    /// ABI 8 (wire tag 6): the current section row's element —
    /// `current[section_index][row_index]`.
    SectionRowElement,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderNode {
    pub id: NodeId,
    pub kind: BuiltinNodeKind,
    pub arguments: Vec<TypedNodeValue>,
    pub child_slots: Vec<Vec<NodeId>>,
    pub bindings: Vec<BindingId>,
    pub functions: Vec<FunctionId>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderTemplate {
    pub id: TemplateId,
    pub roots: Vec<NodeId>,
    pub nodes: Vec<RenderNode>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapabilityDescriptor {
    /// Bytecode-local ID referenced by `CallHost` instructions.
    pub id: CapabilityId,
    /// Stable host capability ID included in the signed OTA manifest.
    pub stable_id: String,
    pub abi_version: u32,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourceDescriptor {
    pub id: ResourceId,
    pub media_type: String,
    pub byte_length: u64,
    pub sha256: [u8; 32],
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExtensionSection {
    pub kind: u16,
    pub payload: Vec<u8>,
}

/// First portable host ABI supporting a rich NavigationLink label.
pub const RICH_NAVIGATION_LINK_RUNTIME_ABI: u32 = 13;

/// First portable host ABI supporting extended FastList options (rowHeight/gap/etc.)
/// and ComponentRef<FastList> scroll commands.
pub const FAST_LIST_EXTENDED_RUNTIME_ABI: u32 = 14;

/// First portable host ABI supporting universal Nexa language parity (all core APIs,
/// dynamic state initialization, adaptive colors/dimensions, animations, and UI nodes).
pub const UNIVERSAL_OTA_RUNTIME_ABI: u32 = 15;

#[derive(Clone, Debug, PartialEq)]
pub struct PortableProgram {
    pub manifest: Manifest,
    pub types_and_constants: TypesAndConstants,
    pub state_schema: StateSchema,
    pub templates: Vec<RenderTemplate>,
    pub functions: Vec<FunctionBody>,
    pub capabilities: Vec<CapabilityDescriptor>,
    pub resources: Vec<ResourceDescriptor>,
    pub source_map: Option<Vec<u8>>,
    /// Unknown sections are retained only when the wire format marks them optional.
    pub extensions: Vec<ExtensionSection>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Declaration {
    Template(TemplateId),
    Function(FunctionId),
    State(StateId),
}

/// A sorted typed set of replacements/removals. `None` denotes removal.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplaceOrRemove<K: Ord, V>(pub BTreeMap<K, Option<V>>);
impl<K: Ord, V> Default for ReplaceOrRemove<K, V> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}
impl<K: Ord, V> ReplaceOrRemove<K, V> {
    pub fn replace(&mut self, key: K, value: V) {
        self.0.insert(key, Some(value));
    }
    pub fn remove(&mut self, key: K) {
        self.0.insert(key, None);
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Default)]
pub struct StateSchemaDelta {
    pub upsert: Vec<StateSlot>,
    pub remove: Vec<StateId>,
    pub bindings_upsert: Vec<BindingDescriptor>,
    pub bindings_remove: Vec<BindingId>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramDelta {
    pub base_revision: u64,
    pub next_revision: u64,
    pub functions: ReplaceOrRemove<FunctionId, FunctionBody>,
    pub templates: ReplaceOrRemove<TemplateId, RenderTemplate>,
    pub declarations: ReplaceOrRemove<DeclarationId, Declaration>,
    pub state_schema: StateSchemaDelta,
    pub resources: ReplaceOrRemove<ResourceId, ResourceDescriptor>,
    pub required_capabilities: BTreeSet<CapabilityId>,
    /// Full replacement for the type/constant pool (codec v2), present only
    /// when the pool changed. Ordinary literal edits change the pool, so
    /// without this a delta could never represent them. `None` keeps the
    /// v1 encoding byte-identical.
    pub types_and_constants: Option<TypesAndConstants>,
}

/// A fully validated candidate produced by applying one delta. Revision and
/// declaration ownership are update-session metadata, not `.nxb` sections.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramCandidate {
    pub program: PortableProgram,
    pub revision: u64,
    pub declarations: BTreeMap<DeclarationId, Declaration>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DeltaApplyError {
    Sequence(DeltaError),
    Program(ProgramError),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeltaError {
    RevisionOverflow,
    NonConsecutive { base: u64, next: u64 },
    BaseMismatch { expected: u64, actual: u64 },
}
impl ProgramDelta {
    /// Build the unique single-revision delta from `base` to `next` when the
    /// change is representable by the frozen `ProgramDelta` v1 fields.
    ///
    /// Returns `Ok(None)` when a full baseline is required (for example when
    /// the manifest contract, capability registry, extension sections, or
    /// delta size changes incompatibly). Type/constant pool changes are
    /// carried as a full replacement section (codec v2); source-map changes
    /// alone do not force a baseline — source maps are dev-diagnostic
    /// metadata the delta does not carry, so the candidate keeps the base
    /// source map until the next full baseline. Invalid input programs and
    /// declaration registries return `Err`.
    pub fn between(
        base: &PortableProgram,
        next: &PortableProgram,
        base_revision: u64,
        base_declarations: &BTreeMap<DeclarationId, Declaration>,
        next_declarations: &BTreeMap<DeclarationId, Declaration>,
    ) -> Result<Option<Self>, ProgramError> {
        base.validate()?;
        next.validate()?;
        base.validate_declarations(base_declarations)?;
        next.validate_declarations(next_declarations)?;

        if base.manifest.app_identity != next.manifest.app_identity
            || base.manifest.minimum_runtime_abi != next.manifest.minimum_runtime_abi
            || base.manifest.semantic_contract_version != next.manifest.semantic_contract_version
            || base.capabilities != next.capabilities
            || base.extensions != next.extensions
        {
            return Ok(None);
        }

        let Some(next_revision) = base_revision.checked_add(1) else {
            return Ok(None);
        };

        let delta = Self {
            base_revision,
            next_revision,
            functions: ReplaceOrRemove(diff_records(&base.functions, &next.functions, |v| v.id)),
            templates: ReplaceOrRemove(diff_records(&base.templates, &next.templates, |v| v.id)),
            declarations: ReplaceOrRemove(diff_maps(base_declarations, next_declarations)),
            state_schema: diff_state_schema(&base.state_schema, &next.state_schema),
            resources: ReplaceOrRemove(diff_records(&base.resources, &next.resources, |v| v.id)),
            required_capabilities: base.capabilities.iter().map(|value| value.id).collect(),
            types_and_constants: if base.types_and_constants == next.types_and_constants {
                None
            } else {
                Some(next.types_and_constants.clone())
            },
        };

        if delta_is_empty(&delta) {
            return Ok(None);
        }
        if delta.encode().is_err() {
            return Ok(None);
        }

        // Verify that the delta reconstructs exactly the target container.
        // Comparing canonical bytes intentionally ignores stale in-memory
        // section digest caches; `encode` recomputes them from the payload.
        let candidate = match delta.apply_to(base, base_revision, base_declarations) {
            Ok(candidate) => candidate,
            Err(DeltaApplyError::Program(error)) => return Err(error),
            Err(DeltaApplyError::Sequence(_)) => return Ok(None),
        };
        // The candidate intentionally keeps the base source map (deltas do
        // not carry source maps). `encode` recomputes section digests from
        // the payloads, so encode-equality against `next` normalized to the
        // base source map is exactly field equality modulo the stale digest
        // cache; compare fields directly instead of cloning `next` and
        // encoding (validate + hash) both programs on every hot-reload edit.
        if candidate.declarations != *next_declarations
            || !program_matches_delta_target(&candidate.program, next, base)?
        {
            return Ok(None);
        }

        // Keep explicit sequencing validation adjacent to the public result.
        if delta.validate_sequence().is_err() {
            return Ok(None);
        }
        Ok(Some(delta))
    }

    /// Apply this update atomically to a portable program and its declaration
    /// registry. The base is never mutated; only a completely validated
    /// candidate is returned.
    pub fn apply_to(
        &self,
        base: &PortableProgram,
        active_revision: u64,
        active_declarations: &BTreeMap<DeclarationId, Declaration>,
    ) -> Result<ProgramCandidate, DeltaApplyError> {
        self.check_base(active_revision)
            .map_err(DeltaApplyError::Sequence)?;
        let mut candidate = base.clone();
        let mut declarations = active_declarations.clone();

        if let Some(types_and_constants) = &self.types_and_constants {
            candidate.types_and_constants = types_and_constants.clone();
        }
        apply_collection(&mut candidate.functions, &self.functions.0, |item| item.id);
        apply_collection(&mut candidate.templates, &self.templates.0, |item| item.id);
        apply_collection(&mut candidate.resources, &self.resources.0, |item| item.id);
        apply_collection_refs(
            &mut candidate.state_schema.slots,
            &self
                .state_schema
                .upsert
                .iter()
                .map(|v| (v.id, Some(v)))
                .chain(self.state_schema.remove.iter().map(|id| (*id, None)))
                .collect(),
            |item| item.id,
        );
        apply_collection_refs(
            &mut candidate.state_schema.bindings,
            &self
                .state_schema
                .bindings_upsert
                .iter()
                .map(|v| (v.id, Some(v)))
                .chain(
                    self.state_schema
                        .bindings_remove
                        .iter()
                        .map(|id| (*id, None)),
                )
                .collect(),
            |item| item.id,
        );
        for (id, value) in &self.declarations.0 {
            match value {
                Some(value) => {
                    declarations.insert(*id, value.clone());
                }
                None => {
                    declarations.remove(id);
                }
            }
        }

        let available_capabilities: BTreeSet<_> = candidate
            .capabilities
            .iter()
            .map(|capability| capability.id)
            .collect();
        if self
            .required_capabilities
            .iter()
            .any(|id| !available_capabilities.contains(id))
        {
            return Err(DeltaApplyError::Program(ProgramError::InvalidPayload(
                "delta requires unavailable capability",
            )));
        }
        candidate
            .capabilities
            .retain(|capability| self.required_capabilities.contains(&capability.id));
        candidate.validate().map_err(DeltaApplyError::Program)?;
        candidate
            .validate_declarations(&declarations)
            .map_err(DeltaApplyError::Program)?;
        Ok(ProgramCandidate {
            program: candidate,
            revision: self.next_revision,
            declarations,
        })
    }

    /// Encode a deterministic, versioned development delta frame.
    pub fn encode(&self) -> Result<Vec<u8>, ProgramError> {
        validate_delta(self)?;
        // Codec v2 carries the optional type/constant-pool replacement;
        // constant-free deltas keep the byte-identical v1 encoding.
        let version: u16 = if self.types_and_constants.is_some() {
            2
        } else {
            DELTA_CODEC_VERSION
        };
        let body = payload(|w| {
            w.u64(self.base_revision);
            w.u64(self.next_revision);
            write_delta_map(w, &self.functions.0, |v| {
                encode_functions(std::slice::from_ref(v))
            })?;
            write_delta_map(w, &self.templates.0, |v| {
                encode_templates(std::slice::from_ref(v))
            })?;
            w.count(self.declarations.0.len())?;
            for (id, value) in &self.declarations.0 {
                w.u32(id.0);
                match value {
                    None => w.u8(0),
                    Some(Declaration::Template(v)) => {
                        w.u8(1);
                        w.u32(v.0);
                    }
                    Some(Declaration::Function(v)) => {
                        w.u8(2);
                        w.u32(v.0);
                    }
                    Some(Declaration::State(v)) => {
                        w.u8(3);
                        w.u32(v.0);
                    }
                }
            }
            write_delta_state(w, &self.state_schema)?;
            write_delta_map(w, &self.resources.0, |v| {
                encode_resources(std::slice::from_ref(v))
            })?;
            w.count(self.required_capabilities.len())?;
            for id in &self.required_capabilities {
                w.u32(id.0);
            }
            if let Some(types_and_constants) = &self.types_and_constants {
                w.u8(1);
                w.bytes(&encode_types_constants(types_and_constants)?)?;
            }
            Ok(())
        })?;
        let total = 12usize
            .checked_add(body.len())
            .ok_or(ProgramError::LimitExceeded("delta size"))?;
        if total > MAX_DELTA_BYTES {
            return Err(ProgramError::LimitExceeded("delta size"));
        }
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(DELTA_MAGIC);
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        Ok(out)
    }

    /// Decode and structurally validate a versioned delta frame.
    pub fn decode(bytes: &[u8]) -> Result<Self, ProgramError> {
        if bytes.len() > MAX_DELTA_BYTES {
            return Err(ProgramError::LimitExceeded("delta size"));
        }
        if bytes.len() < 12 {
            return Err(ProgramError::Truncated);
        }
        if &bytes[..4] != DELTA_MAGIC {
            return Err(ProgramError::InvalidHeader("delta magic"));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != DELTA_CODEC_VERSION && version != 2 {
            return Err(ProgramError::InvalidHeader("delta version"));
        }
        if bytes[6..8] != [0, 0] {
            return Err(ProgramError::InvalidHeader("delta flags"));
        }
        let length = u32::from_le_bytes(
            bytes[8..12]
                .try_into()
                .map_err(|_| ProgramError::Truncated)?,
        ) as usize;
        if length != bytes.len() - 12 {
            return Err(ProgramError::InvalidPayload("delta length"));
        }
        let delta = parse(&bytes[12..], |r| {
            let base_revision = r.u64()?;
            let next_revision = r.u64()?;
            let functions = read_delta_map(r, decode_functions)?;
            let templates = read_delta_map(r, decode_templates)?;
            let n = r.count()?;
            let mut declarations = BTreeMap::new();
            let mut previous = None;
            for _ in 0..n {
                let id = DeclarationId(r.u32()?);
                if previous.is_some_and(|p| p >= id) {
                    return Err(ProgramError::InvalidPayload(
                        "delta declarations must be sorted and unique",
                    ));
                }
                previous = Some(id);
                let value = match r.u8()? {
                    0 => None,
                    1 => Some(Declaration::Template(TemplateId(r.u32()?))),
                    2 => Some(Declaration::Function(FunctionId(r.u32()?))),
                    3 => Some(Declaration::State(StateId(r.u32()?))),
                    _ => return Err(ProgramError::InvalidPayload("delta declaration kind")),
                };
                declarations.insert(id, value);
            }
            let state_schema = read_delta_state(r)?;
            let resources = read_delta_map(r, decode_resources)?;
            let n = r.count()?;
            let mut required_capabilities = BTreeSet::new();
            let mut last = None;
            for _ in 0..n {
                let id = CapabilityId(r.u32()?);
                if last.is_some_and(|p| p >= id) {
                    return Err(ProgramError::InvalidPayload(
                        "delta capabilities must be sorted and unique",
                    ));
                }
                last = Some(id);
                required_capabilities.insert(id);
            }
            let types_and_constants = if version == 2 {
                match r.u8()? {
                    0 => None,
                    1 => Some(decode_types_constants(&r.bytes()?)?),
                    _ => return Err(ProgramError::InvalidPayload("delta constants tag")),
                }
            } else {
                None
            };
            Ok(ProgramDelta {
                base_revision,
                next_revision,
                functions: ReplaceOrRemove(functions),
                templates: ReplaceOrRemove(templates),
                declarations: ReplaceOrRemove(declarations),
                state_schema,
                resources: ReplaceOrRemove(resources),
                required_capabilities,
                types_and_constants,
            })
        })?;
        validate_delta(&delta)?;
        Ok(delta)
    }

    pub fn validate_sequence(&self) -> Result<(), DeltaError> {
        let next = self
            .base_revision
            .checked_add(1)
            .ok_or(DeltaError::RevisionOverflow)?;
        if self.next_revision != next {
            return Err(DeltaError::NonConsecutive {
                base: self.base_revision,
                next: self.next_revision,
            });
        }
        Ok(())
    }
    /// Check the sequence and base before any candidate state is prepared.
    pub fn check_base(&self, active_revision: u64) -> Result<u64, DeltaError> {
        self.validate_sequence()?;
        if self.base_revision != active_revision {
            return Err(DeltaError::BaseMismatch {
                expected: self.base_revision,
                actual: active_revision,
            });
        }
        Ok(self.next_revision)
    }
}

fn apply_collection<K: Ord + Copy, V: Clone>(
    values: &mut Vec<V>,
    changes: &BTreeMap<K, Option<V>>,
    key: impl Fn(&V) -> K,
) {
    // One map probe per retained element (the previous form probed twice).
    values.retain(|value| !matches!(changes.get(&key(value)), Some(None)));
    for (id, value) in changes {
        if let Some(value) = value {
            if let Some(existing) = values.iter_mut().find(|existing| key(existing) == *id) {
                *existing = value.clone();
            } else {
                values.push(value.clone());
            }
        }
    }
}

/// Reference form of [`apply_collection`]: the change map borrows the delta's
/// values, so each changed record is cloned exactly once into the candidate
/// (the previous state-schema path cloned every upsert into a temporary map
/// and again into the candidate).
fn apply_collection_refs<K: Ord + Copy, V: Clone>(
    values: &mut Vec<V>,
    changes: &BTreeMap<K, Option<&V>>,
    key: impl Fn(&V) -> K,
) {
    values.retain(|value| !matches!(changes.get(&key(value)), Some(None)));
    for (id, value) in changes {
        if let Some(value) = value {
            if let Some(existing) = values.iter_mut().find(|existing| key(existing) == *id) {
                *existing = (*value).clone();
            } else {
                values.push((*value).clone());
            }
        }
    }
}

/// Fieldwise reconstruction check behind [`ProgramDelta::between`]: the
/// candidate `encode`s to `next` (with the base source map) iff these fields
/// match. Manifest section digests are excluded because `encode` recomputes
/// them from the payloads. Extension-kind errors mirror `encode`, whose
/// checks `validate` does not perform.
fn program_matches_delta_target(
    candidate: &PortableProgram,
    next: &PortableProgram,
    base: &PortableProgram,
) -> Result<bool, ProgramError> {
    let mut extension_kinds = BTreeSet::new();
    for extension in &candidate.extensions {
        if SectionKind::from_raw(extension.kind).is_some() || extension.kind == 0 {
            return Err(ProgramError::InvalidSection(
                "extension collides with reserved kind",
            ));
        }
        if !extension_kinds.insert(extension.kind) {
            return Err(ProgramError::InvalidSection("duplicate extension kind"));
        }
    }
    Ok(
        candidate.manifest.app_identity == next.manifest.app_identity
            && candidate.manifest.minimum_runtime_abi == next.manifest.minimum_runtime_abi
            && candidate.manifest.semantic_contract_version
                == next.manifest.semantic_contract_version
            && candidate.types_and_constants == next.types_and_constants
            && candidate.state_schema == next.state_schema
            && candidate.templates == next.templates
            && candidate.functions == next.functions
            && candidate.capabilities == next.capabilities
            && candidate.resources == next.resources
            && candidate.extensions == next.extensions
            && candidate.source_map == base.source_map,
    )
}

fn diff_records<K, V>(base: &[V], next: &[V], key: impl Fn(&V) -> K) -> BTreeMap<K, Option<V>>
where
    K: Copy + Ord,
    V: Clone + PartialEq,
{
    // Index by reference: unchanged records are compared in place and only
    // changed/new records are cloned into the delta (the previous form
    // deep-cloned both whole programs before diffing them).
    let base: BTreeMap<K, &V> = base.iter().map(|value| (key(value), value)).collect();
    let next: BTreeMap<K, &V> = next.iter().map(|value| (key(value), value)).collect();
    diff_maps_ref(&base, &next)
}

fn diff_maps<K, V>(base: &BTreeMap<K, V>, next: &BTreeMap<K, V>) -> BTreeMap<K, Option<V>>
where
    K: Copy + Ord,
    V: Clone + PartialEq,
{
    let base: BTreeMap<K, &V> = base.iter().map(|(key, value)| (*key, value)).collect();
    let next: BTreeMap<K, &V> = next.iter().map(|(key, value)| (*key, value)).collect();
    diff_maps_ref(&base, &next)
}

fn diff_maps_ref<K, V>(base: &BTreeMap<K, &V>, next: &BTreeMap<K, &V>) -> BTreeMap<K, Option<V>>
where
    K: Copy + Ord,
    V: Clone + PartialEq,
{
    let mut diff = BTreeMap::new();
    let mut base_iter = base.iter().peekable();
    let mut next_iter = next.iter().peekable();
    loop {
        let base_head = base_iter.peek().map(|(key, value)| (**key, **value));
        let next_head = next_iter.peek().map(|(key, value)| (**key, **value));
        match (base_head, next_head) {
            (Some((base_key, before)), Some((next_key, after))) => {
                if base_key == next_key {
                    if before != after {
                        diff.insert(next_key, Some(after.clone()));
                    }
                    base_iter.next();
                    next_iter.next();
                } else if base_key < next_key {
                    diff.insert(base_key, None);
                    base_iter.next();
                } else {
                    diff.insert(next_key, Some(after.clone()));
                    next_iter.next();
                }
            }
            (Some((base_key, _)), None) => {
                diff.insert(base_key, None);
                base_iter.next();
            }
            (None, Some((next_key, after))) => {
                diff.insert(next_key, Some(after.clone()));
                next_iter.next();
            }
            (None, None) => break,
        }
    }
    diff
}

fn diff_state_schema(base: &StateSchema, next: &StateSchema) -> StateSchemaDelta {
    let slots = diff_records(&base.slots, &next.slots, |value| value.id);
    let bindings = diff_records(&base.bindings, &next.bindings, |value| value.id);
    StateSchemaDelta {
        upsert: slots.values().filter_map(Clone::clone).collect(),
        remove: slots
            .iter()
            .filter_map(|(id, value)| value.is_none().then_some(*id))
            .collect(),
        bindings_upsert: bindings.values().filter_map(Clone::clone).collect(),
        bindings_remove: bindings
            .iter()
            .filter_map(|(id, value)| value.is_none().then_some(*id))
            .collect(),
    }
}

fn delta_is_empty(delta: &ProgramDelta) -> bool {
    delta.functions.0.is_empty()
        && delta.templates.0.is_empty()
        && delta.declarations.0.is_empty()
        && delta.state_schema.upsert.is_empty()
        && delta.state_schema.remove.is_empty()
        && delta.state_schema.bindings_upsert.is_empty()
        && delta.state_schema.bindings_remove.is_empty()
        && delta.resources.0.is_empty()
        && delta.types_and_constants.is_none()
}

fn validate_declarations(
    program: &PortableProgram,
    declarations: &BTreeMap<DeclarationId, Declaration>,
) -> Result<(), ProgramError> {
    let functions: BTreeSet<_> = program.functions.iter().map(|value| value.id).collect();
    let templates: BTreeSet<_> = program.templates.iter().map(|value| value.id).collect();
    let states: BTreeSet<_> = program
        .state_schema
        .slots
        .iter()
        .map(|value| value.id)
        .collect();
    for declaration in declarations.values() {
        let valid = match declaration {
            Declaration::Function(id) => functions.contains(id),
            Declaration::Template(id) => templates.contains(id),
            Declaration::State(id) => states.contains(id),
        };
        if !valid {
            return Err(ProgramError::InvalidPayload(
                "declaration references missing item",
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProgramError {
    Truncated,
    BadMagic,
    UnsupportedVersion(u16, u16),
    InvalidHeader(&'static str),
    InvalidSection(&'static str),
    MissingSection(u16),
    UnknownRequiredSection(u16),
    LimitExceeded(&'static str),
    InvalidPayload(&'static str),
    DigestMismatch(u16),
    InvalidBytecode(String),
}
impl fmt::Display for ProgramError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid portable program: {self:?}")
    }
}
impl std::error::Error for ProgramError {}

impl PortableProgram {
    /// Validate update-session declaration metadata against the program's
    /// current function, template, and state tables. Declarations are kept
    /// outside `.nxb` so development patch identities do not alter the v1
    /// production container.
    pub fn validate_declarations(
        &self,
        declarations: &BTreeMap<DeclarationId, Declaration>,
    ) -> Result<(), ProgramError> {
        validate_declarations(self, declarations)
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProgramError> {
        self.validate()?;
        self.encode_validated()
    }

    /// Encode a program the caller has just validated (for example a
    /// [`ProgramDelta::apply_to`] candidate, which validates before
    /// returning), skipping the redundant full re-validation `encode`
    /// performs. The produced bytes are identical to [`Self::encode`].
    pub fn encode_validated(&self) -> Result<Vec<u8>, ProgramError> {
        self.encode_validated_with_prefix(0)
    }

    /// Reserve zeroed transport header space without copying the finished
    /// program. All NXB offsets remain relative to the program start.
    pub fn encode_validated_with_prefix(&self, prefix: usize) -> Result<Vec<u8>, ProgramError> {
        if prefix > MAX_PROGRAM_BYTES {
            return Err(ProgramError::LimitExceeded("transport prefix"));
        }
        let mut payloads = SectionPayloads::new();
        payloads.insert(
            2,
            (0, encode_types_constants(&self.types_and_constants)?.into()),
        );
        payloads.insert(3, (0, encode_state_schema(&self.state_schema)?.into()));
        payloads.insert(4, (0, encode_templates(&self.templates)?.into()));
        payloads.insert(5, (0, encode_functions(&self.functions)?.into()));
        payloads.insert(6, (0, encode_capabilities(&self.capabilities)?.into()));
        if !self.resources.is_empty() {
            payloads.insert(
                7,
                (SECTION_OPTIONAL, encode_resources(&self.resources)?.into()),
            );
        }
        if let Some(map) = &self.source_map {
            payloads.insert(8, (SECTION_OPTIONAL, map.as_slice().into()));
        }
        let mut extension_kinds = BTreeSet::new();
        for extension in &self.extensions {
            if SectionKind::from_raw(extension.kind).is_some() || extension.kind == 0 {
                return Err(ProgramError::InvalidSection(
                    "extension collides with reserved kind",
                ));
            }
            if !extension_kinds.insert(extension.kind) {
                return Err(ProgramError::InvalidSection("duplicate extension kind"));
            }
            payloads.insert(
                extension.kind,
                (SECTION_OPTIONAL, extension.payload.as_slice().into()),
            );
        }
        let manifest_payload = encode_manifest(&self.manifest, &payloads)?;
        payloads.insert(1, (0, manifest_payload.into()));
        encode_container(payloads, prefix)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ProgramError> {
        let sections = decode_container(bytes)?;
        let manifest = decode_manifest(sections.get(&1).ok_or(ProgramError::MissingSection(1))?)?;
        for digest in &manifest.section_digests {
            if digest.kind == 1 {
                return Err(ProgramError::InvalidPayload(
                    "manifest may not digest itself",
                ));
            }
            let payload = sections
                .get(&digest.kind)
                .ok_or(ProgramError::MissingSection(digest.kind))?;
            if sha256(payload) != digest.sha256 {
                return Err(ProgramError::DigestMismatch(digest.kind));
            }
        }
        if manifest.section_digests.len() != sections.len().saturating_sub(1) {
            return Err(ProgramError::InvalidPayload(
                "manifest digest set does not cover every section",
            ));
        }
        for kind in sections.keys().copied().filter(|kind| *kind != 1) {
            if !manifest
                .section_digests
                .iter()
                .any(|digest| digest.kind == kind)
            {
                return Err(ProgramError::InvalidPayload(
                    "manifest digest set does not cover every section",
                ));
            }
        }
        let mut program = Self {
            manifest,
            types_and_constants: decode_types_constants(
                sections.get(&2).ok_or(ProgramError::MissingSection(2))?,
            )?,
            state_schema: decode_state_schema(
                sections.get(&3).ok_or(ProgramError::MissingSection(3))?,
            )?,
            templates: decode_templates(sections.get(&4).ok_or(ProgramError::MissingSection(4))?)?,
            functions: decode_functions(sections.get(&5).ok_or(ProgramError::MissingSection(5))?)?,
            capabilities: decode_capabilities(
                sections.get(&6).ok_or(ProgramError::MissingSection(6))?,
            )?,
            resources: sections
                .get(&7)
                .map(|p| decode_resources(p))
                .transpose()?
                .unwrap_or_default(),
            source_map: sections.get(&8).map(|p| p.to_vec()),
            extensions: Vec::new(),
        };
        for (kind, payload) in sections {
            if SectionKind::from_raw(kind).is_none() {
                program.extensions.push(ExtensionSection {
                    kind,
                    payload: payload.to_vec(),
                });
            }
        }
        program.validate()?;
        Ok(program)
    }

    pub fn validate(&self) -> Result<(), ProgramError> {
        if self.manifest.app_identity.is_empty() || self.manifest.app_identity.len() > 4096 {
            return Err(ProgramError::InvalidPayload("app identity length"));
        }
        let tc = &self.types_and_constants;
        bounded(tc.types.len(), MAX_POOL_ENTRIES, "type count")?;
        bounded(tc.constants.len(), MAX_POOL_ENTRIES, "constant count")?;
        let type_ids: BTreeSet<_> = tc.types.iter().map(|t| t.id).collect();
        if type_ids.len() != tc.types.len() {
            return Err(ProgramError::InvalidPayload("duplicate type id"));
        }
        let types_by_id: BTreeMap<u32, &TypeKind> =
            tc.types.iter().map(|t| (t.id, &t.kind)).collect();
        for descriptor in &tc.types {
            validate_type(&descriptor.kind, &type_ids)?;
        }
        for constant in &tc.constants {
            validate_constant(constant, &types_by_id, 0)?;
        }
        for function in &self.functions {
            for register_type in &function.registers {
                validate_register_type_ids(register_type, &type_ids, 0)?;
            }
        }
        let state_ids: BTreeSet<_> = self.state_schema.slots.iter().map(|s| s.id).collect();
        if state_ids.len() != self.state_schema.slots.len() {
            return Err(ProgramError::InvalidPayload("duplicate state id"));
        }
        for slot in &self.state_schema.slots {
            if slot
                .initializer_constant
                .is_some_and(|i| i as usize >= tc.constants.len())
            {
                return Err(ProgramError::InvalidPayload(
                    "state initializer constant index",
                ));
            }
            if slot
                .initializer_constant
                .is_some_and(|i| matches!(tc.constants.get(i as usize), Some(Constant::Style(_))))
            {
                return Err(ProgramError::InvalidPayload(
                    "state initializer must not be a style constant",
                ));
            }
        }
        let binding_ids: BTreeSet<_> = self.state_schema.bindings.iter().map(|b| b.id).collect();
        if binding_ids.len() != self.state_schema.bindings.len() {
            return Err(ProgramError::InvalidPayload("duplicate binding id"));
        }
        for binding in &self.state_schema.bindings {
            if binding
                .dependencies
                .iter()
                .any(|id| !state_ids.contains(id))
            {
                return Err(ProgramError::InvalidPayload(
                    "binding references unknown state",
                ));
            }
        }
        for slot in &self.state_schema.slots {
            if slot.dependencies.iter().any(|id| !binding_ids.contains(id)) {
                return Err(ProgramError::InvalidPayload(
                    "state slot references unknown binding",
                ));
            }
        }
        let function_ids: BTreeSet<_> = self.functions.iter().map(|f| f.id).collect();
        if function_ids.len() != self.functions.len() {
            return Err(ProgramError::InvalidPayload("duplicate function id"));
        }
        for function in &self.functions {
            function
                .validate()
                .map_err(|e| ProgramError::InvalidBytecode(e.to_string()))?;
            for instruction in &function.instructions {
                if let Instruction::Const { dst, value } = instruction {
                    let constant = tc
                        .constants
                        .get(*value as usize)
                        .ok_or(ProgramError::InvalidPayload("constant index"))?;
                    let register_type = function.registers.get(dst.0 as usize).ok_or(
                        ProgramError::InvalidPayload("constant destination register"),
                    )?;
                    if !constant_matches_register(constant, register_type, &types_by_id) {
                        return Err(ProgramError::InvalidPayload(
                            "constant and register types differ",
                        ));
                    }
                }
            }
            validate_function_indexes(
                function,
                tc.constants.len(),
                &function_ids,
                &state_ids,
                &self.capabilities,
                &types_by_id,
            )?;
        }
        let template_ids: BTreeSet<_> = self.templates.iter().map(|t| t.id).collect();
        if template_ids.len() != self.templates.len() {
            return Err(ProgramError::InvalidPayload("duplicate template id"));
        }
        let requires_runtime_abi2 = self.templates.len() > 1
            || self.templates.iter().any(|template| {
                template.nodes.iter().any(|node| {
                    matches!(
                        node.kind,
                        BuiltinNodeKind::FastList | BuiltinNodeKind::NavigationLink
                    )
                })
            });
        if requires_runtime_abi2 && self.manifest.minimum_runtime_abi < 2 {
            return Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for render features",
            ));
        }
        let requires_runtime_abi3 = self.functions.iter().any(|function| {
            function
                .instructions
                .iter()
                .any(|instruction| matches!(instruction, Instruction::CallHostAsync { .. }))
        });
        if requires_runtime_abi3 && self.manifest.minimum_runtime_abi < 3 {
            return Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for async host calls",
            ));
        }
        bounded(
            self.resources.len(),
            MAX_RECORD_ITEMS,
            "resource descriptor count",
        )?;
        let mut resources_by_id = BTreeMap::new();
        for resource in &self.resources {
            validate_resource_descriptor(resource)?;
            if resources_by_id.insert(resource.id, resource).is_some() {
                return Err(ProgramError::InvalidPayload("duplicate resource id"));
            }
        }
        let requires_runtime_abi4 = self.templates.iter().any(|template| {
            template
                .nodes
                .iter()
                .any(|node| node.kind == BuiltinNodeKind::Image)
        });
        if requires_runtime_abi4 && self.manifest.minimum_runtime_abi < 4 {
            return Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for packaged image nodes",
            ));
        }
        // ABI 5 aggregate opcodes (MakeRecord/GetField/MakeEnum/MakeList/
        // ListLen/ListGet, wire opcodes 15..=20 in section 5) follow the
        // opcode-14 precedent: .nxb stays v1.0 and the manifest ABI gates.
        let requires_runtime_abi5 = self.functions.iter().any(|function| {
            function.instructions.iter().any(|instruction| {
                matches!(
                    instruction,
                    Instruction::MakeRecord { .. }
                        | Instruction::GetField { .. }
                        | Instruction::MakeEnum { .. }
                        | Instruction::MakeList { .. }
                        | Instruction::ListLen { .. }
                        | Instruction::ListGet { .. }
                )
            })
        });
        if requires_runtime_abi5 && self.manifest.minimum_runtime_abi < 5 {
            return Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for record/enum/list bytecode",
            ));
        }
        // ABI 6 adds payload-enum extraction opcodes (21/22) and aggregate
        // section-2 constants (record/enum/list), which section-3 state
        // slots reference through the unchanged initializer index. The
        // container stays .nxb v1.0 and the manifest ABI gates, following
        // the ABI 5 precedent.
        let requires_runtime_abi6 = tc.constants.iter().any(Constant::is_aggregate)
            // ABI 6 also gates the section-4 extraction binding tag (7):
            // hosts below ABI 6 reject the unknown tag, and the manifest
            // check here keeps hand-built programs fail-closed too.
            || self.templates.iter().any(|template| {
                template.nodes.iter().any(|node| {
                    node.arguments
                        .iter()
                        .any(|arg| matches!(arg, TypedNodeValue::Extraction { .. }))
                })
            })
            || self.functions.iter().any(|function| {
                function.instructions.iter().any(|instruction| {
                    matches!(
                        instruction,
                        Instruction::GetEnumVariant { .. } | Instruction::GetEnumPayload { .. }
                    )
                })
            });
        if requires_runtime_abi6 && self.manifest.minimum_runtime_abi < 6 {
            return Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for aggregate constants or payload-enum extraction",
            ));
        }
        // ABI 7 adds Style section-2 constants (tag 10), the ConcatString /
        // ordered-comparison / extended-arithmetic opcodes (23..=39), and
        // `Other`-kind conditional template nodes. The container stays
        // .nxb v1.0 and the manifest ABI gates, following the ABI 5/6
        // precedent.
        let requires_runtime_abi7 = tc
            .constants
            .iter()
            .any(|constant| matches!(constant, Constant::Style(_)))
            || self.functions.iter().any(|function| {
                function.instructions.iter().any(|instruction| {
                    matches!(
                        instruction,
                        Instruction::ConcatString { .. }
                            | Instruction::Less { .. }
                            | Instruction::LessEqual { .. }
                            | Instruction::Greater { .. }
                            | Instruction::GreaterEqual { .. }
                            | Instruction::SubI32 { .. }
                            | Instruction::SubI64 { .. }
                            | Instruction::SubF64 { .. }
                            | Instruction::MulI32 { .. }
                            | Instruction::MulI64 { .. }
                            | Instruction::MulF64 { .. }
                            | Instruction::DivI32 { .. }
                            | Instruction::DivI64 { .. }
                            | Instruction::DivF64 { .. }
                            | Instruction::RemI32 { .. }
                            | Instruction::RemI64 { .. }
                            | Instruction::RemF64 { .. }
                    )
                })
            })
            || self.templates.iter().any(|template| {
                template
                    .nodes
                    .iter()
                    .any(|node| node.kind == BuiltinNodeKind::Other)
            });
        if requires_runtime_abi7 && self.manifest.minimum_runtime_abi < 7 {
            return Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for style constants or ABI 7 bytecode",
            ));
        }
        // ABI 8 adds range/set/map construction and access opcodes
        // (40..=45), spawn/cancel task opcodes, TaskHandle/Set/Map
        // section-2 descriptors, dynamic `StyleField` node values
        // (tag 8), item/section-item extraction modes, and the ABI 8
        // `Other`-node shapes (ForEach tag 10, plugin component tag 11,
        // FastList items/sections tags 12/13, lifecycle tags 20..=25)
        // plus FastList collection-binding shapes. The container stays
        // .nxb v1.0 and the manifest ABI gates, following ABI 7.
        fn node_value_uses_abi8(value: &TypedNodeValue) -> bool {
            match value {
                TypedNodeValue::StyleField { .. } => true,
                TypedNodeValue::Extraction { mode, .. } => {
                    matches!(
                        mode,
                        BindingMode::Item
                            | BindingMode::SectionItem
                            | BindingMode::RowIndexValue
                            | BindingMode::SectionIndexValue
                    )
                }
                _ => false,
            }
        }
        fn abi8_other_tag(node: &RenderNode) -> bool {
            let tagged = |value: &i64| (10..=13).contains(value) || (20..=27).contains(value);
            match node.kind {
                BuiltinNodeKind::Other => node
                    .arguments
                    .iter()
                    .any(|arg| matches!(arg, TypedNodeValue::I64(tag) if tagged(tag))),
                BuiltinNodeKind::FastList => node.arguments.get(1).is_some_and(
                    |arg| matches!(arg, TypedNodeValue::I64(tag) if *tag == 12 || *tag == 13),
                ),
                _ => false,
            }
        }
        let requires_runtime_abi8 = tc.types.iter().any(|descriptor| {
            matches!(
                descriptor.kind,
                TypeKind::TaskHandle | TypeKind::Set(_) | TypeKind::Map { .. }
            )
        }) || self
            .capabilities
            .iter()
            .any(|capability| capability.stable_id.starts_with("plugin."))
            || self.functions.iter().any(|function| {
                function.instructions.iter().any(|instruction| {
                    matches!(
                        instruction,
                        Instruction::MakeRange { .. }
                            | Instruction::MakeSet { .. }
                            | Instruction::MakeMap { .. }
                            | Instruction::SpawnTask { .. }
                            | Instruction::CancelTask { .. }
                            | Instruction::MapGet { .. }
                    )
                })
            })
            || self.templates.iter().any(|template| {
                template.nodes.iter().any(|node| {
                    abi8_other_tag(node) || node.arguments.iter().any(node_value_uses_abi8)
                })
            });
        if requires_runtime_abi8 && self.manifest.minimum_runtime_abi < 8 {
            return Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for ABI 8 collections, task handles, dynamic styles, or collection bindings",
            ));
        }
        let requires_runtime_abi14 = self.capabilities.iter().any(|capability| {
            capability
                .stable_id
                .starts_with("component-ref.nexa-fast-list-ref.")
        }) || self.templates.iter().any(|template| {
            template.nodes.iter().any(|node| {
                node.kind == BuiltinNodeKind::FastList
                    && node.arguments.windows(2).any(|pair| {
                        matches!(pair, [TypedNodeValue::I64(16), TypedNodeValue::Constant(_)])
                    })
            })
        });
        if requires_runtime_abi14
            && self.manifest.minimum_runtime_abi < FAST_LIST_EXTENDED_RUNTIME_ABI
        {
            return Err(ProgramError::InvalidPayload(
                "extended FastList options and FastList ComponentRef require minimum runtime ABI 14",
            ));
        }
        // ABI 9 adds the list-append opcode (46) and the typed
        // throw/catch opcodes (47..=49) used by collection transforms
        // and throwing bodies. The container stays .nxb v1.0 and the
        // manifest ABI gates, following ABI 8. Hosts whose runtime ABI
        // ceiling is 8 (FFI gate, native decoder ceilings) must raise
        // their ceiling to 9 to mount these programs; the gate here is
        // the producer-side mirror of that contract.
        fn node_value_uses_conditional(value: &TypedNodeValue) -> bool {
            match value {
                TypedNodeValue::Conditional { .. } => true,
                TypedNodeValue::StyleField { value, .. } => node_value_uses_conditional(value),
                _ => false,
            }
        }
        let requires_runtime_abi9 = self.functions.iter().any(|function| {
            function.instructions.iter().any(|instruction| {
                matches!(
                    instruction,
                    Instruction::ListAppend { .. }
                        | Instruction::Throw { .. }
                        | Instruction::EnterTry { .. }
                        | Instruction::ExitTry
                )
            })
        }) || self.templates.iter().any(|template| {
            template
                .nodes
                .iter()
                .any(|node| node.arguments.iter().any(node_value_uses_conditional))
        });
        if requires_runtime_abi9 && self.manifest.minimum_runtime_abi < 9 {
            return Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for ABI 9 list-append or throw/catch bytecode",
            ));
        }
        for template in &self.templates {
            validate_template(
                template,
                &tc.constants,
                &function_ids,
                &binding_ids,
                &resources_by_id,
                self.manifest.minimum_runtime_abi,
            )?;
        }
        let cap_ids: BTreeSet<_> = self.capabilities.iter().map(|c| c.id).collect();
        if cap_ids.len() != self.capabilities.len() {
            return Err(ProgramError::InvalidPayload("duplicate capability id"));
        }
        let mut stable_capability_ids = BTreeSet::new();
        for capability in &self.capabilities {
            if capability.stable_id.is_empty()
                || capability.stable_id.len() > 128
                || !capability.stable_id.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'.' | b'-' | b'_' | b':')
                })
            {
                return Err(ProgramError::InvalidPayload("invalid stable capability ID"));
            }
            if capability.abi_version == 0 {
                return Err(ProgramError::InvalidPayload("zero capability ABI version"));
            }
            if !stable_capability_ids.insert(capability.stable_id.as_str()) {
                return Err(ProgramError::InvalidPayload(
                    "duplicate stable capability ID",
                ));
            }
        }
        Ok(())
    }
}

fn validate_register_type_ids(
    register_type: &RegisterType,
    type_ids: &BTreeSet<u32>,
    depth: u8,
) -> Result<(), ProgramError> {
    if depth > 16 {
        return Err(ProgramError::LimitExceeded("register type depth"));
    }
    match register_type {
        RegisterType::ValueType(id) | RegisterType::Object(id) if !type_ids.contains(id) => {
            return Err(ProgramError::InvalidPayload("unknown register value type"));
        }
        RegisterType::Optional(inner) | RegisterType::List(inner) => {
            validate_register_type_ids(inner, type_ids, depth + 1)?
        }
        _ => {}
    }
    Ok(())
}

fn constant_matches_register(
    constant: &Constant,
    register_type: &RegisterType,
    types_by_id: &BTreeMap<u32, &TypeKind>,
) -> bool {
    constant_matches_register_depth(constant, register_type, types_by_id, 0)
}

fn constant_matches_register_depth(
    constant: &Constant,
    register_type: &RegisterType,
    types_by_id: &BTreeMap<u32, &TypeKind>,
    depth: u8,
) -> bool {
    if depth > MAX_CONSTANT_DEPTH {
        return false;
    }
    match (constant, register_type) {
        (Constant::Bool(_), RegisterType::Bool)
        | (Constant::I32(_), RegisterType::I32)
        | (Constant::I64(_), RegisterType::I64)
        | (Constant::F64(_), RegisterType::F64)
        | (Constant::String(_), RegisterType::String)
        | (Constant::Bytes(_), RegisterType::Bytes) => true,
        (Constant::Record { type_id, fields }, RegisterType::ValueType(id)) => {
            id == type_id
                && matches!(types_by_id.get(type_id), Some(TypeKind::Record(declared)) if declared.len() == fields.len()
                && declared.iter().zip(fields.iter()).all(|(field, value)| {
                    constant_matches_type_id(value, field.type_id, types_by_id, depth + 1)
                }))
        }
        (
            Constant::Enum {
                type_id,
                variant,
                payload,
            },
            RegisterType::ValueType(id),
        ) => {
            id == type_id
                && matches!(types_by_id.get(type_id), Some(TypeKind::Enum(variants)) if variants.get(*variant as usize).is_some_and(|declared| {
                    match (declared.payload_type, payload) {
                        (None, None) => true,
                        (Some(payload_type), Some(payload)) => constant_matches_type_id(
                            payload,
                            payload_type,
                            types_by_id,
                            depth + 1,
                        ),
                        _ => false,
                    }
                }))
        }
        (Constant::List(items), RegisterType::List(element)) => items
            .iter()
            .all(|item| constant_matches_register_depth(item, element, types_by_id, depth + 1)),
        (Constant::Optional(None), RegisterType::Optional(_)) => true,
        (Constant::Optional(Some(payload)), RegisterType::Optional(inner)) => {
            constant_matches_register_depth(payload, inner, types_by_id, depth + 1)
        }
        _ => false,
    }
}

/// Whether `constant` is a well-formed value of the descriptor `type_id`.
fn constant_matches_type_id(
    constant: &Constant,
    type_id: u32,
    types_by_id: &BTreeMap<u32, &TypeKind>,
    depth: u8,
) -> bool {
    if depth > MAX_CONSTANT_DEPTH {
        return false;
    }
    let Some(register_type) = descriptor_register_type(type_id, types_by_id, 0) else {
        return false;
    };
    constant_matches_register_depth(constant, &register_type, types_by_id, depth)
}

/// Intrinsic well-formedness of one section-2 constant against the type
/// descriptors: record/enum shapes must match their descriptors exactly;
/// list elements must be well-formed (element-type agreement is enforced
/// at each use site: `Const` registers and state initializers).
fn validate_constant(
    constant: &Constant,
    types_by_id: &BTreeMap<u32, &TypeKind>,
    depth: u8,
) -> Result<(), ProgramError> {
    if depth > MAX_CONSTANT_DEPTH {
        return Err(ProgramError::InvalidPayload("constant depth"));
    }
    match constant {
        Constant::Record { type_id, fields } => {
            let Some(TypeKind::Record(declared)) = types_by_id.get(type_id) else {
                return Err(ProgramError::InvalidPayload("record constant descriptor"));
            };
            if declared.len() != fields.len() {
                return Err(ProgramError::InvalidPayload("record constant field count"));
            }
            for (value, field) in fields.iter().zip(declared.iter()) {
                if !constant_matches_type_id(value, field.type_id, types_by_id, depth + 1) {
                    return Err(ProgramError::InvalidPayload("record constant field type"));
                }
                validate_constant(value, types_by_id, depth + 1)?;
            }
        }
        Constant::Enum {
            type_id,
            variant,
            payload,
        } => {
            let Some(TypeKind::Enum(variants)) = types_by_id.get(type_id) else {
                return Err(ProgramError::InvalidPayload("enum constant descriptor"));
            };
            let Some(declared) = variants.get(*variant as usize) else {
                return Err(ProgramError::InvalidPayload("enum constant variant index"));
            };
            match (declared.payload_type, payload) {
                (None, None) => {}
                (Some(payload_type), Some(payload)) => {
                    if !constant_matches_type_id(payload, payload_type, types_by_id, depth + 1) {
                        return Err(ProgramError::InvalidPayload("enum constant payload type"));
                    }
                    validate_constant(payload, types_by_id, depth + 1)?;
                }
                _ => return Err(ProgramError::InvalidPayload("enum constant payload")),
            }
        }
        Constant::List(items) => {
            bounded(items.len(), MAX_RECORD_ITEMS, "list constant element count")?;
            for item in items {
                validate_constant(item, types_by_id, depth + 1)?;
            }
        }
        Constant::Style(spec) => {
            spec.validate().map_err(ProgramError::InvalidPayload)?;
        }
        Constant::Optional(Some(payload)) => {
            validate_constant(payload, types_by_id, depth + 1)?;
        }
        Constant::Optional(None) => {}
        _ => {}
    }
    Ok(())
}

fn validate_type(kind: &TypeKind, ids: &BTreeSet<u32>) -> Result<(), ProgramError> {
    match kind {
        TypeKind::Optional(i) | TypeKind::List(i) | TypeKind::Set(i) => {
            if !ids.contains(i) {
                return Err(ProgramError::InvalidPayload("unknown referenced type"));
            }
        }
        TypeKind::Map { key, value, pair } => {
            if !ids.contains(key) || !ids.contains(value) || !ids.contains(pair) {
                return Err(ProgramError::InvalidPayload("unknown referenced type"));
            }
        }
        TypeKind::Record(fields) | TypeKind::Class(fields) => {
            bounded(fields.len(), MAX_RECORD_ITEMS, "record field count")?;
            for f in fields {
                if !ids.contains(&f.type_id) {
                    return Err(ProgramError::InvalidPayload("unknown field type"));
                }
            }
        }
        TypeKind::Enum(variants) => {
            bounded(variants.len(), MAX_RECORD_ITEMS, "enum variant count")?;
            for v in variants {
                if v.payload_type.is_some_and(|i| !ids.contains(&i)) {
                    return Err(ProgramError::InvalidPayload("unknown enum payload type"));
                }
            }
        }
        _ => {}
    }
    Ok(())
}
fn validate_function_indexes(
    f: &FunctionBody,
    constants: usize,
    functions: &BTreeSet<FunctionId>,
    states: &BTreeSet<StateId>,
    caps: &[CapabilityDescriptor],
    types_by_id: &BTreeMap<u32, &TypeKind>,
) -> Result<(), ProgramError> {
    let register_type = |register: Register| -> Result<&RegisterType, ProgramError> {
        f.registers
            .get(register.0 as usize)
            .ok_or(ProgramError::InvalidPayload(
                "aggregate register out of bounds",
            ))
    };
    for i in &f.instructions {
        match i {
            Instruction::Const { value, .. } if *value as usize >= constants => {
                return Err(ProgramError::InvalidPayload("constant index"));
            }
            Instruction::LoadState { state, .. } | Instruction::StoreState { state, .. }
                if !states.contains(state) =>
            {
                return Err(ProgramError::InvalidPayload("state index"));
            }
            Instruction::Call { function, .. } if !functions.contains(function) => {
                return Err(ProgramError::InvalidPayload("function index"));
            }
            Instruction::CallHost { capability, .. }
            | Instruction::CallHostAsync { capability, .. }
                if !caps.iter().any(|c| c.id == *capability) =>
            {
                return Err(ProgramError::InvalidPayload("capability index"));
            }
            Instruction::MakeRecord { dst, fields } => {
                let RegisterType::ValueType(type_id) = register_type(*dst)? else {
                    return Err(ProgramError::InvalidPayload("record destination type"));
                };
                let Some(TypeKind::Record(declared)) = types_by_id.get(type_id) else {
                    return Err(ProgramError::InvalidPayload(
                        "record destination descriptor",
                    ));
                };
                if fields.len() != declared.len() {
                    return Err(ProgramError::InvalidPayload("record field count"));
                }
                for (field_register, declared_field) in fields.iter().zip(declared.iter()) {
                    let expected = descriptor_register_type(declared_field.type_id, types_by_id, 0)
                        .ok_or(ProgramError::InvalidPayload("record field type"))?;
                    if register_type(*field_register)? != &expected {
                        return Err(ProgramError::InvalidPayload("record field type"));
                    }
                }
            }
            Instruction::GetField { dst, record, field } => {
                let RegisterType::ValueType(type_id) = register_type(*record)? else {
                    return Err(ProgramError::InvalidPayload("field record type"));
                };
                let Some(TypeKind::Record(declared)) = types_by_id.get(type_id) else {
                    return Err(ProgramError::InvalidPayload("field record descriptor"));
                };
                let Some(declared_field) = declared.get(usize::from(*field)) else {
                    return Err(ProgramError::InvalidPayload("field index"));
                };
                let expected = descriptor_register_type(declared_field.type_id, types_by_id, 0)
                    .ok_or(ProgramError::InvalidPayload("field type"))?;
                if register_type(*dst)? != &expected {
                    return Err(ProgramError::InvalidPayload("field type"));
                }
            }
            Instruction::MakeEnum {
                dst,
                variant,
                payload,
            } => {
                let RegisterType::ValueType(type_id) = register_type(*dst)? else {
                    return Err(ProgramError::InvalidPayload("enum destination type"));
                };
                let Some(TypeKind::Enum(variants)) = types_by_id.get(type_id) else {
                    return Err(ProgramError::InvalidPayload("enum destination descriptor"));
                };
                let Some(declared) = variants.get(*variant as usize) else {
                    return Err(ProgramError::InvalidPayload("enum variant index"));
                };
                match declared.payload_type {
                    None => {
                        if payload.is_some() {
                            return Err(ProgramError::InvalidPayload("enum payload"));
                        }
                    }
                    Some(payload_type) => {
                        let Some(payload_register) = payload else {
                            return Err(ProgramError::InvalidPayload("enum payload"));
                        };
                        let expected = descriptor_register_type(payload_type, types_by_id, 0)
                            .ok_or(ProgramError::InvalidPayload("enum payload type"))?;
                        if register_type(*payload_register)? != &expected {
                            return Err(ProgramError::InvalidPayload("enum payload type"));
                        }
                    }
                }
            }
            Instruction::MakeList { .. }
            | Instruction::ListLen { .. }
            | Instruction::ListGet { .. } => {
                // Element/destination register shapes are enforced by
                // FunctionBody::validate; descriptor consistency for nested
                // value types is enforced by the VM verifier.
            }
            Instruction::SpawnTask { function, .. }
            | Instruction::SpawnTaskBackground { function, .. }
                if !functions.contains(function) =>
            {
                return Err(ProgramError::InvalidPayload("spawn function index"));
            }
            Instruction::MakeMap { dst, pairs } => {
                let RegisterType::List(element) = register_type(*dst)? else {
                    return Err(ProgramError::InvalidPayload("map destination type"));
                };
                let RegisterType::ValueType(pair_id) = **element else {
                    return Err(ProgramError::InvalidPayload("map pair type"));
                };
                let Some(TypeKind::Record(declared)) = types_by_id.get(&pair_id) else {
                    return Err(ProgramError::InvalidPayload("map pair descriptor"));
                };
                if declared.len() != 2 {
                    return Err(ProgramError::InvalidPayload("map pair field count"));
                }
                for pair_register in pairs {
                    if register_type(*pair_register)? != &RegisterType::ValueType(pair_id) {
                        return Err(ProgramError::InvalidPayload("map pair register type"));
                    }
                }
            }
            Instruction::MapGet { dst, map, key } => {
                let RegisterType::List(element) = register_type(*map)? else {
                    return Err(ProgramError::InvalidPayload("map source type"));
                };
                let RegisterType::ValueType(pair_id) = **element else {
                    return Err(ProgramError::InvalidPayload("map pair type"));
                };
                let Some(TypeKind::Record(declared)) = types_by_id.get(&pair_id) else {
                    return Err(ProgramError::InvalidPayload("map pair descriptor"));
                };
                if declared.len() != 2 {
                    return Err(ProgramError::InvalidPayload("map pair field count"));
                }
                let key_expected = descriptor_register_type(declared[0].type_id, types_by_id, 0)
                    .ok_or(ProgramError::InvalidPayload("map key type"))?;
                if register_type(*key)? != &key_expected {
                    return Err(ProgramError::InvalidPayload("map key type"));
                }
                let value_expected = descriptor_register_type(declared[1].type_id, types_by_id, 0)
                    .ok_or(ProgramError::InvalidPayload("map value type"))?;
                if register_type(*dst)? != &value_expected {
                    return Err(ProgramError::InvalidPayload("map value type"));
                }
            }
            Instruction::MakeRange { .. }
            | Instruction::MakeSet { .. }
            | Instruction::CancelTask { .. }
            | Instruction::ListAppend { .. }
            | Instruction::Throw { .. }
            | Instruction::EnterTry { .. }
            | Instruction::ExitTry
            | Instruction::MakeOptional { .. }
            | Instruction::UnwrapOptional { .. }
            | Instruction::OptionalIsSome { .. }
            | Instruction::SortList { .. }
            | Instruction::GroupList { .. }
            | Instruction::StringTrim { .. }
            | Instruction::StringLowercase { .. }
            | Instruction::StringUppercase { .. }
            | Instruction::StringContains { .. }
            | Instruction::StringStartsWith { .. }
            | Instruction::StringEndsWith { .. }
            | Instruction::StringSplit { .. }
            | Instruction::DisplayI32 { .. }
            | Instruction::DisplayI64 { .. }
            | Instruction::DisplayF64 { .. }
            | Instruction::DisplayBool { .. }
            | Instruction::BytesFromText { .. }
            | Instruction::BytesFromArray { .. }
            | Instruction::BytesCount { .. }
            | Instruction::WrapI8 { .. }
            | Instruction::WrapI16 { .. }
            | Instruction::WrapU8 { .. }
            | Instruction::WrapU16 { .. }
            | Instruction::WrapU32 { .. }
            | Instruction::RoundF32 { .. }
            | Instruction::WrappingAddI64 { .. }
            | Instruction::WrappingSubI64 { .. }
            | Instruction::WrappingMulI64 { .. }
            | Instruction::DivU64 { .. }
            | Instruction::RemU64 { .. }
            | Instruction::DisplayU64 { .. }
            | Instruction::DisplayEnum { .. }
            | Instruction::RegexMatches { .. }
            | Instruction::RegexFind { .. }
            | Instruction::RegexFindAll { .. }
            | Instruction::RegexFindAllStrings { .. }
            | Instruction::RegexReplace { .. }
            | Instruction::ShuffleList { .. }
            | Instruction::RandomElement { .. } => {
                // Register shapes are enforced by FunctionBody::validate.
            }
            // ABI 10: closure targets must name declared functions.
            Instruction::MakeClosure { function, .. } if !functions.contains(function) => {
                return Err(ProgramError::InvalidPayload("closure function index"));
            }
            Instruction::CallClosure { .. } => {}
            Instruction::MakeClosure { dst, .. } => {
                let RegisterType::Closure(target) = register_type(*dst)? else {
                    return Err(ProgramError::InvalidPayload("closure destination type"));
                };
                if !functions.contains(target) {
                    return Err(ProgramError::InvalidPayload("closure function index"));
                }
            }
            Instruction::MakeObject { dst, fields } => {
                let RegisterType::Object(type_id) = register_type(*dst)? else {
                    return Err(ProgramError::InvalidPayload("object destination type"));
                };
                let Some(TypeKind::Class(declared)) = types_by_id.get(type_id) else {
                    return Err(ProgramError::InvalidPayload(
                        "object destination descriptor",
                    ));
                };
                if fields.len() != declared.len() {
                    return Err(ProgramError::InvalidPayload("object field count"));
                }
                for (field_register, declared_field) in fields.iter().zip(declared.iter()) {
                    let expected = descriptor_register_type(declared_field.type_id, types_by_id, 0)
                        .ok_or(ProgramError::InvalidPayload("object field type"))?;
                    if register_type(*field_register)? != &expected {
                        return Err(ProgramError::InvalidPayload("object field type"));
                    }
                }
            }
            Instruction::GetObjectField { dst, object, field } => {
                let RegisterType::Object(type_id) = register_type(*object)? else {
                    return Err(ProgramError::InvalidPayload("object source type"));
                };
                let Some(TypeKind::Class(declared)) = types_by_id.get(type_id) else {
                    return Err(ProgramError::InvalidPayload("object source descriptor"));
                };
                let Some(declared_field) = declared.get(usize::from(*field)) else {
                    return Err(ProgramError::InvalidPayload("object field index"));
                };
                let expected = descriptor_register_type(declared_field.type_id, types_by_id, 0)
                    .ok_or(ProgramError::InvalidPayload("object field type"))?;
                if register_type(*dst)? != &expected {
                    return Err(ProgramError::InvalidPayload("object field type"));
                }
            }
            Instruction::SetObjectField { object, field, src } => {
                let RegisterType::Object(type_id) = register_type(*object)? else {
                    return Err(ProgramError::InvalidPayload("object source type"));
                };
                let Some(TypeKind::Class(declared)) = types_by_id.get(type_id) else {
                    return Err(ProgramError::InvalidPayload("object source descriptor"));
                };
                let Some(declared_field) = declared.get(usize::from(*field)) else {
                    return Err(ProgramError::InvalidPayload("object field index"));
                };
                let expected = descriptor_register_type(declared_field.type_id, types_by_id, 0)
                    .ok_or(ProgramError::InvalidPayload("object field type"))?;
                if register_type(*src)? != &expected {
                    return Err(ProgramError::InvalidPayload("object field type"));
                }
            }
            Instruction::GetEnumVariant { dst, source } => {
                let RegisterType::ValueType(type_id) = register_type(*source)? else {
                    return Err(ProgramError::InvalidPayload("enum variant source type"));
                };
                if !matches!(types_by_id.get(type_id), Some(TypeKind::Enum(_))) {
                    return Err(ProgramError::InvalidPayload(
                        "enum variant source descriptor",
                    ));
                }
                if register_type(*dst)? != &RegisterType::I32 {
                    return Err(ProgramError::InvalidPayload(
                        "enum variant destination type",
                    ));
                }
            }
            Instruction::GetEnumPayload {
                dst,
                source,
                variant,
            } => {
                let RegisterType::ValueType(type_id) = register_type(*source)? else {
                    return Err(ProgramError::InvalidPayload("enum payload source type"));
                };
                let Some(TypeKind::Enum(variants)) = types_by_id.get(type_id) else {
                    return Err(ProgramError::InvalidPayload(
                        "enum payload source descriptor",
                    ));
                };
                let Some(declared) = variants.get(*variant as usize) else {
                    return Err(ProgramError::InvalidPayload("enum payload variant index"));
                };
                let Some(payload_type) = declared.payload_type else {
                    return Err(ProgramError::InvalidPayload(
                        "enum payload on a payload-less variant",
                    ));
                };
                let expected = descriptor_register_type(payload_type, types_by_id, 0)
                    .ok_or(ProgramError::InvalidPayload("enum payload type"))?;
                if register_type(*dst)? != &expected {
                    return Err(ProgramError::InvalidPayload(
                        "enum payload destination type",
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Convert a section-2 descriptor ID to the register type that carries it.
/// Records/enums are nominal (`ValueType`); lists recurse; optionals map to
/// `RegisterType::Optional` for validation purposes (the VM still rejects
/// optional registers as unsupported).
fn descriptor_register_type(
    type_id: u32,
    types_by_id: &BTreeMap<u32, &TypeKind>,
    depth: u8,
) -> Option<RegisterType> {
    if depth > 16 {
        return None;
    }
    match types_by_id.get(&type_id)? {
        TypeKind::Bool => Some(RegisterType::Bool),
        TypeKind::I32 => Some(RegisterType::I32),
        TypeKind::I64 => Some(RegisterType::I64),
        TypeKind::F64 => Some(RegisterType::F64),
        TypeKind::String => Some(RegisterType::String),
        TypeKind::Bytes => Some(RegisterType::Bytes),
        TypeKind::Record(_) | TypeKind::Enum(_) => Some(RegisterType::ValueType(type_id)),
        TypeKind::List(element) => Some(RegisterType::List(Box::new(descriptor_register_type(
            *element,
            types_by_id,
            depth + 1,
        )?))),
        TypeKind::Optional(inner) => Some(RegisterType::Optional(Box::new(
            descriptor_register_type(*inner, types_by_id, depth + 1)?,
        ))),
        // ABI 8 representations: handles ride I64 registers, sets ride
        // List registers, maps ride List<ValueType(pair)> registers.
        TypeKind::TaskHandle => Some(RegisterType::I64),
        TypeKind::Set(element) => Some(RegisterType::List(Box::new(descriptor_register_type(
            *element,
            types_by_id,
            depth + 1,
        )?))),
        TypeKind::Map { pair, .. } => {
            Some(RegisterType::List(Box::new(RegisterType::ValueType(*pair))))
        }
        // ABI 10: class descriptors ride managed-heap object handles.
        TypeKind::Class(_) => Some(RegisterType::Object(type_id)),
    }
}
fn validate_node_value(
    arg: &TypedNodeValue,
    constants: &[Constant],
    functions: &BTreeSet<FunctionId>,
    bindings: &BTreeSet<BindingId>,
) -> Result<(), ProgramError> {
    match arg {
        TypedNodeValue::Constant(i) if *i as usize >= constants.len() => {
            Err(ProgramError::InvalidPayload("render constant index"))
        }
        TypedNodeValue::Binding(b) if !bindings.contains(b) => {
            Err(ProgramError::InvalidPayload("render binding index"))
        }
        TypedNodeValue::Extraction {
            binding,
            path,
            fallback,
            ..
        } => {
            if !bindings.contains(binding) {
                return Err(ProgramError::InvalidPayload("render binding index"));
            }
            if path.len() > MAX_EXTRACTION_PATH_STEPS {
                return Err(ProgramError::InvalidPayload("extraction path length"));
            }
            if fallback.is_some_and(|i| i as usize >= constants.len()) {
                return Err(ProgramError::InvalidPayload(
                    "extraction fallback constant index",
                ));
            }
            Ok(())
        }
        TypedNodeValue::Function(f) if !functions.contains(f) => {
            Err(ProgramError::InvalidPayload("render function index"))
        }
        TypedNodeValue::StyleField { value, .. } => {
            validate_node_value(value, constants, functions, bindings)
        }
        TypedNodeValue::Conditional {
            condition,
            then_value,
            else_value,
        } => {
            validate_node_value(condition, constants, functions, bindings)?;
            validate_node_value(then_value, constants, functions, bindings)?;
            validate_node_value(else_value, constants, functions, bindings)
        }
        _ => Ok(()),
    }
}

fn validate_template(
    t: &RenderTemplate,
    constants: &[Constant],
    functions: &BTreeSet<FunctionId>,
    bindings: &BTreeSet<BindingId>,
    resources: &BTreeMap<ResourceId, &ResourceDescriptor>,
    minimum_runtime_abi: u32,
) -> Result<(), ProgramError> {
    bounded(t.nodes.len(), MAX_POOL_ENTRIES, "render node count")?;
    let nodes_by_id: BTreeMap<_, _> = t.nodes.iter().map(|n| (n.id, n)).collect();
    let mut rich_labels = Vec::new();
    if nodes_by_id.len() != t.nodes.len() {
        return Err(ProgramError::InvalidPayload("duplicate render node id"));
    }
    for root in &t.roots {
        if !nodes_by_id.contains_key(root) {
            return Err(ProgramError::InvalidPayload("unknown template root"));
        }
    }
    for node in &t.nodes {
        if minimum_runtime_abi >= RICH_NAVIGATION_LINK_RUNTIME_ABI
            && node.kind == BuiltinNodeKind::NavigationLink
            && (!matches!(node.child_slots.as_slice(), [slot] if slot.len() == 1)
                || !node.functions.is_empty()
                || !matches!(node.arguments.first(), Some(TypedNodeValue::I64(id)) if *id >= 0))
        {
            return Err(ProgramError::InvalidPayload(
                "invalid NavigationLink label or destination shape",
            ));
        }
        for slot in &node.child_slots {
            for child in slot {
                let label = nodes_by_id
                    .get(child)
                    .ok_or(ProgramError::InvalidPayload("unknown child node"))?;
                // Older hosts accept a Text title and ignore the Text node's
                // styling. Keep these older bundles compatible, but prevent a
                // non-Text label from being sent to a legacy decoder.
                if node.kind == BuiltinNodeKind::NavigationLink {
                    if minimum_runtime_abi < RICH_NAVIGATION_LINK_RUNTIME_ABI {
                        if label.kind != BuiltinNodeKind::Text {
                            return Err(ProgramError::InvalidPayload(
                                "non-Text NavigationLink label requires minimum runtime ABI 13",
                            ));
                        }
                    } else if navigation_link::requires_rich_label(label, constants) {
                        if minimum_runtime_abi < UNIVERSAL_OTA_RUNTIME_ABI
                            && !node.arguments[1..]
                                .iter()
                                .all(|arg| navigation_link::is_visual_style_argument(arg, constants))
                        {
                            return Err(ProgramError::InvalidPayload(
                                "rich NavigationLink route arguments are not supported",
                            ));
                        }
                        rich_labels.push(*child);
                    }
                }
            }
        }
        for binding in &node.bindings {
            if !bindings.contains(binding) {
                return Err(ProgramError::InvalidPayload("render binding index"));
            }
        }
        for arg in &node.arguments {
            validate_node_value(arg, constants, functions, bindings)?;
        }
        for f in &node.functions {
            if !functions.contains(f) {
                return Err(ProgramError::InvalidPayload("render function index"));
            }
        }
        if node.kind == BuiltinNodeKind::Image {
            validate_image_render_node(node, constants, resources, minimum_runtime_abi)?;
        }
    }
    if !rich_labels.is_empty() {
        validate_rich_navigation_labels(
            rich_labels,
            &nodes_by_id,
            constants,
            minimum_runtime_abi,
        )?;
    }
    Ok(())
}

/// A NavigationLink tap target may contain styled visual content, but not
/// interactive controls, effect hooks, or dynamic adapter/control metadata.
fn validate_rich_navigation_labels(
    mut labels: Vec<NodeId>,
    nodes_by_id: &BTreeMap<NodeId, &RenderNode>,
    constants: &[Constant],
    minimum_runtime_abi: u32,
) -> Result<(), ProgramError> {
    let mut visited = BTreeSet::new();
    while let Some(id) = labels.pop() {
        if !visited.insert(id) {
            continue;
        }
        let node = nodes_by_id[&id];
        if !navigation_link::is_inert_label_node_for_abi(node, constants, minimum_runtime_abi) {
            return Err(ProgramError::InvalidPayload(
                "rich NavigationLink label must be noninteractive visual content",
            ));
        }
        labels.extend(node.child_slots.iter().flatten().copied());
    }
    Ok(())
}

/// Descriptor-level resource rules shared by full programs and delta
/// candidates. Recognised image and content-catalog media types get their
/// stricter caps; other well-formed media types stay opaque generic
/// resources (never parsed as images or catalogs by native resolvers), so
/// pre-existing generic descriptors (for example `application/octet-stream`
/// in CLI packaging fixtures) keep validating under `.nxb` v1.
fn validate_resource_descriptor(resource: &ResourceDescriptor) -> Result<(), ProgramError> {
    let media_type = resource.media_type.as_str();
    let well_formed = !media_type.is_empty()
        && media_type.len() <= 128
        && media_type.contains('/')
        && media_type.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'/' | b'.' | b'-' | b'+' | b'_')
        });
    if !well_formed {
        return Err(ProgramError::InvalidPayload("resource media type"));
    }
    let cap = if is_content_catalog_media_type(media_type) {
        MAX_CONTENT_CATALOG_BYTES
    } else {
        MAX_IMAGE_RESOURCE_BYTES
    };
    if resource.byte_length == 0 || resource.byte_length > cap {
        return Err(ProgramError::InvalidPayload(
            "resource byte length exceeds its media bound",
        ));
    }
    Ok(())
}

fn validate_image_render_node(
    node: &RenderNode,
    constants: &[Constant],
    resources: &BTreeMap<ResourceId, &ResourceDescriptor>,
    minimum_runtime_abi: u32,
) -> Result<(), ProgramError> {
    // ABI 7: an optional fourth argument carries a Style constant.
    // ABI 8: trailing StyleField arguments may follow it.
    // ABI 15: optional trailing `[I64(83), <shared-element-id>]` pair.
    let args_without_shared = if minimum_runtime_abi >= UNIVERSAL_OTA_RUNTIME_ABI
        && node.arguments.len() >= 5
        && matches!(
            node.arguments.get(node.arguments.len() - 2),
            Some(TypedNodeValue::I64(83))
        ) {
        &node.arguments[..node.arguments.len() - 2]
    } else {
        node.arguments.as_slice()
    };
    let trailing_start = if args_without_shared.len() > 3
        && matches!(
            &args_without_shared[3],
            TypedNodeValue::Constant(style_index)
                if matches!(constants.get(*style_index as usize), Some(Constant::Style(_)))
        ) {
        4
    } else {
        3
    };
    if args_without_shared.len() < 3
        || node.child_slots.len() > 1
        || !node.functions.is_empty()
        || args_without_shared
            .iter()
            .skip(trailing_start)
            .any(|arg| !matches!(arg, TypedNodeValue::StyleField { .. }))
        || args_without_shared.len() > 3
            && trailing_start == 3
            && !matches!(&args_without_shared[3], TypedNodeValue::StyleField { .. })
    {
        return Err(ProgramError::InvalidPayload("packaged Image node shape"));
    }
    let Some(TypedNodeValue::Bool(_)) = node.arguments.get(1) else {
        return Err(ProgramError::InvalidPayload(
            "packaged Image arguments must be constants",
        ));
    };
    let Some(TypedNodeValue::Constant(description_index)) = node.arguments.get(2) else {
        return Err(ProgramError::InvalidPayload(
            "packaged Image arguments must be constants",
        ));
    };
    if !matches!(
        constants.get(*description_index as usize),
        Some(Constant::String(_))
    ) {
        return Err(ProgramError::InvalidPayload("packaged Image description"));
    }
    match &node.arguments[0] {
        TypedNodeValue::Constant(resource_index) => {
            let Some(Constant::String(source_str)) = constants.get(*resource_index as usize) else {
                return Err(ProgramError::InvalidPayload("packaged Image resource key"));
            };
            if let Some(raw_id) = source_str.strip_prefix("resource-") {
                if !node.child_slots.is_empty() {
                    return Err(ProgramError::InvalidPayload("packaged Image node shape"));
                }
                let resource_id = raw_id
                    .parse::<u32>()
                    .ok()
                    .filter(|id| raw_id == id.to_string())
                    .map(ResourceId)
                    .ok_or(ProgramError::InvalidPayload("packaged Image resource key"))?;
                let Some(resource) = resources.get(&resource_id) else {
                    return Err(ProgramError::InvalidPayload(
                        "packaged Image resource descriptor",
                    ));
                };
                if resource.byte_length == 0 || !is_image_media_type(&resource.media_type) {
                    return Err(ProgramError::InvalidPayload(
                        "packaged Image resource format",
                    ));
                }
            } else if source_str.starts_with("https://") || source_str.starts_with("file://") {
                // ABI 12 remote/local-file image URL with optional placeholder slot.
            } else {
                return Err(ProgramError::InvalidPayload("packaged Image resource key"));
            }
        }
        TypedNodeValue::Binding(_) | TypedNodeValue::Extraction { .. } => {
            // ABI 12 dynamic remote/local-file image URL with optional placeholder slot.
        }
        _ => {
            return Err(ProgramError::InvalidPayload(
                "packaged Image arguments must be constants",
            ));
        }
    }
    Ok(())
}

// ---- wire container -------------------------------------------------------
#[derive(Clone)]
struct Section {
    kind: u16,
    flags: u16,
    offset: usize,
    length: usize,
    alignment: u32,
}
type SectionPayloads<'a> = BTreeMap<u16, (u16, std::borrow::Cow<'a, [u8]>)>;

fn encode_container(payloads: SectionPayloads<'_>, prefix: usize) -> Result<Vec<u8>, ProgramError> {
    if payloads.len() < 6 || payloads.len() > MAX_SECTIONS {
        return Err(ProgramError::LimitExceeded("section count"));
    }
    let table_bytes = payloads
        .len()
        .checked_mul(SECTION_TABLE_ENTRY_SIZE)
        .ok_or(ProgramError::InvalidHeader("table overflow"))?;
    let mut cursor = align_up(
        HEADER_SIZE
            .checked_add(table_bytes)
            .ok_or(ProgramError::InvalidHeader("header overflow"))?,
        8,
    )?;
    let mut entries = Vec::with_capacity(payloads.len());
    for (kind, (flags, payload)) in &payloads {
        cursor = align_up(cursor, 8)?;
        entries.push(Section {
            kind: *kind,
            flags: *flags,
            offset: cursor,
            length: payload.len(),
            alignment: 8,
        });
        cursor = cursor
            .checked_add(payload.len())
            .ok_or(ProgramError::InvalidHeader("file size overflow"))?;
    }
    if cursor > MAX_PROGRAM_BYTES {
        return Err(ProgramError::LimitExceeded("program size"));
    }
    let mut frame = vec![0u8; prefix + cursor];
    let out = &mut frame[prefix..];
    out[0..4].copy_from_slice(b"NXB\0");
    put_u16(out, 4, FORMAT_MAJOR);
    put_u16(out, 6, FORMAT_MINOR);
    put_u32(out, 8, HEADER_SIZE as u32);
    put_u32(out, 12, entries.len() as u32);
    put_u32(out, 16, 0);
    put_u64(out, 20, cursor as u64);
    put_u32(out, 28, HEADER_SIZE as u32);
    let mut p = HEADER_SIZE;
    for e in &entries {
        put_u16(out, p, e.kind);
        put_u16(out, p + 2, e.flags);
        put_u64(out, p + 4, e.offset as u64);
        put_u64(out, p + 12, e.length as u64);
        put_u32(out, p + 20, e.alignment);
        p += SECTION_TABLE_ENTRY_SIZE;
    }
    for ((_, (_, bytes)), e) in payloads.iter().zip(&entries) {
        out[e.offset..e.offset + e.length].copy_from_slice(bytes);
    }
    Ok(frame)
}
fn decode_container(bytes: &[u8]) -> Result<BTreeMap<u16, &[u8]>, ProgramError> {
    if bytes.len() < HEADER_SIZE {
        return Err(ProgramError::Truncated);
    }
    if bytes.len() > MAX_PROGRAM_BYTES {
        return Err(ProgramError::LimitExceeded("program size"));
    }
    if &bytes[..4] != b"NXB\0" {
        return Err(ProgramError::BadMagic);
    }
    let major = get_u16(bytes, 4)?;
    let minor = get_u16(bytes, 6)?;
    if major != FORMAT_MAJOR || minor > FORMAT_MINOR {
        return Err(ProgramError::UnsupportedVersion(major, minor));
    }
    if get_u32(bytes, 8)? as usize != HEADER_SIZE {
        return Err(ProgramError::InvalidHeader("header size"));
    }
    let count = get_u32(bytes, 12)? as usize;
    if !(1..=MAX_SECTIONS).contains(&count) {
        return Err(ProgramError::InvalidHeader("section count"));
    }
    if get_u32(bytes, 16)? != 0 {
        return Err(ProgramError::InvalidHeader("v1 flags must be zero"));
    }
    if get_u64(bytes, 20)? != bytes.len() as u64 {
        return Err(ProgramError::InvalidHeader("file size mismatch"));
    }
    let table_offset = get_u32(bytes, 28)? as usize;
    if table_offset != HEADER_SIZE {
        return Err(ProgramError::InvalidHeader("section table offset"));
    }
    let table_end = table_offset
        .checked_add(
            count
                .checked_mul(SECTION_TABLE_ENTRY_SIZE)
                .ok_or(ProgramError::InvalidHeader("table overflow"))?,
        )
        .ok_or(ProgramError::InvalidHeader("table overflow"))?;
    if table_end > bytes.len() {
        return Err(ProgramError::Truncated);
    }
    let mut entries = Vec::with_capacity(count);
    let mut last_kind = 0;
    // `prev_end` is the end of the previous extent (section table for the
    // first entry). Bytes between extents are alignment padding: the
    // canonical encoder emits zeros there, and the decoder requires them
    // so padding flips cannot produce a second valid container.
    let mut prev_end = table_end;
    let mut prior_end = align_up(table_end, 8)?;
    for i in 0..count {
        let p = table_offset + i * SECTION_TABLE_ENTRY_SIZE;
        let kind = get_u16(bytes, p)?;
        let flags = get_u16(bytes, p + 2)?;
        let offset = u64_to_usize(get_u64(bytes, p + 4)?)?;
        let length = u64_to_usize(get_u64(bytes, p + 12)?)?;
        let alignment = get_u32(bytes, p + 20)?;
        if kind <= last_kind {
            return Err(ProgramError::InvalidSection(
                "entries must be sorted and unique",
            ));
        }
        last_kind = kind;
        if flags & !SECTION_OPTIONAL != 0 {
            return Err(ProgramError::InvalidSection("unknown section flags"));
        }
        if SectionKind::from_raw(kind).is_none() && flags & SECTION_OPTIONAL == 0 {
            return Err(ProgramError::UnknownRequiredSection(kind));
        }
        if SectionKind::from_raw(kind).is_some_and(SectionKind::required) && flags != 0 {
            return Err(ProgramError::InvalidSection(
                "required section marked optional",
            ));
        }
        if alignment < 8 || !alignment.is_power_of_two() || offset % alignment as usize != 0 {
            return Err(ProgramError::InvalidSection("invalid alignment"));
        }
        let end = offset
            .checked_add(length)
            .ok_or(ProgramError::InvalidSection("offset overflow"))?;
        if offset < prior_end || end > bytes.len() {
            return Err(ProgramError::InvalidSection("overlap or out-of-file range"));
        }
        if bytes[prev_end..offset].iter().any(|byte| *byte != 0) {
            return Err(ProgramError::InvalidSection("non-zero alignment padding"));
        }
        prev_end = end;
        prior_end = end;
        entries.push(Section {
            kind,
            flags,
            offset,
            length,
            alignment,
        });
    }
    for kind in 1..=6 {
        if !entries.iter().any(|e| e.kind == kind && e.flags == 0) {
            return Err(ProgramError::MissingSection(kind));
        }
    }
    // The canonical layout ends at the last section; only zero padding
    // may follow it.
    if bytes[prev_end..].iter().any(|byte| *byte != 0) {
        return Err(ProgramError::InvalidSection("non-zero trailing padding"));
    }
    let mut out = BTreeMap::new();
    for e in entries {
        out.insert(e.kind, &bytes[e.offset..e.offset + e.length]);
    }
    Ok(out)
}

// ---- bounded payload codecs ----------------------------------------------
struct Writer(Vec<u8>);
impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v)
    }
    fn u16(&mut self, v: u16) {
        self.0.extend(v.to_le_bytes())
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes())
    }
    fn u64(&mut self, v: u64) {
        self.0.extend(v.to_le_bytes())
    }
    fn i32(&mut self, v: i32) {
        self.0.extend(v.to_le_bytes())
    }
    fn i64(&mut self, v: i64) {
        self.0.extend(v.to_le_bytes())
    }
    fn f64(&mut self, v: f64) {
        self.0.extend(v.to_le_bytes())
    }
    fn raw(&mut self, v: &[u8]) {
        self.0.extend(v)
    }
    fn count(&mut self, n: usize) -> Result<(), ProgramError> {
        bounded(n, MAX_POOL_ENTRIES, "payload count")?;
        self.u32(n as u32);
        Ok(())
    }
    fn bytes(&mut self, v: &[u8]) -> Result<(), ProgramError> {
        if v.len() > MAX_PROGRAM_BYTES {
            return Err(ProgramError::LimitExceeded("payload byte string"));
        }
        self.u32(v.len() as u32);
        self.raw(v);
        Ok(())
    }
    fn string(&mut self, v: &str) -> Result<(), ProgramError> {
        self.bytes(v.as_bytes())
    }
}
struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ProgramError> {
        let e = self
            .p
            .checked_add(n)
            .ok_or(ProgramError::InvalidPayload("cursor overflow"))?;
        if e > self.b.len() {
            return Err(ProgramError::Truncated);
        }
        let s = &self.b[self.p..e];
        self.p = e;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, ProgramError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, ProgramError> {
        Ok(u16::from_le_bytes(
            self.take(2)?
                .try_into()
                .map_err(|_| ProgramError::Truncated)?,
        ))
    }
    fn u32(&mut self) -> Result<u32, ProgramError> {
        Ok(u32::from_le_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| ProgramError::Truncated)?,
        ))
    }
    fn u64(&mut self) -> Result<u64, ProgramError> {
        Ok(u64::from_le_bytes(
            self.take(8)?
                .try_into()
                .map_err(|_| ProgramError::Truncated)?,
        ))
    }
    fn i32(&mut self) -> Result<i32, ProgramError> {
        Ok(i32::from_le_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| ProgramError::Truncated)?,
        ))
    }
    fn i64(&mut self) -> Result<i64, ProgramError> {
        Ok(i64::from_le_bytes(
            self.take(8)?
                .try_into()
                .map_err(|_| ProgramError::Truncated)?,
        ))
    }
    fn f64(&mut self) -> Result<f64, ProgramError> {
        Ok(f64::from_le_bytes(
            self.take(8)?
                .try_into()
                .map_err(|_| ProgramError::Truncated)?,
        ))
    }
    fn count(&mut self) -> Result<usize, ProgramError> {
        self.count_with_minimum(1)
    }
    /// Reject a truncated fixed-prefix collection before reserving its
    /// decoded entries. Use a wire minimum, not the in-memory type size:
    /// Rust container layout is not part of the .nxb encoding.
    fn count_with_minimum(&mut self, min_wire_bytes: usize) -> Result<usize, ProgramError> {
        debug_assert!(min_wire_bytes > 0);
        let n = self.u32()? as usize;
        bounded(n, MAX_POOL_ENTRIES, "payload count")?;
        if n.checked_mul(min_wire_bytes)
            .is_none_or(|required| required > self.b.len() - self.p)
        {
            return Err(ProgramError::Truncated);
        }
        Ok(n)
    }
    fn bytes(&mut self) -> Result<Vec<u8>, ProgramError> {
        let n = self.u32()? as usize;
        bounded(n, MAX_PROGRAM_BYTES, "payload bytes")?;
        Ok(self.take(n)?.to_vec())
    }
    fn string(&mut self) -> Result<String, ProgramError> {
        String::from_utf8(self.bytes()?).map_err(|_| ProgramError::InvalidPayload("invalid UTF-8"))
    }
    fn finish(self) -> Result<(), ProgramError> {
        if self.p == self.b.len() {
            Ok(())
        } else {
            Err(ProgramError::InvalidPayload("trailing payload bytes"))
        }
    }
}
fn payload<F>(f: F) -> Result<Vec<u8>, ProgramError>
where
    F: FnOnce(&mut Writer) -> Result<(), ProgramError>,
{
    let mut w = Writer(Vec::new());
    f(&mut w)?;
    Ok(w.0)
}

trait DeltaKey: Copy + Ord {
    fn raw(self) -> u32;
    fn from_raw(value: u32) -> Self;
}
impl DeltaKey for FunctionId {
    fn raw(self) -> u32 {
        self.0
    }
    fn from_raw(v: u32) -> Self {
        Self(v)
    }
}
impl DeltaKey for TemplateId {
    fn raw(self) -> u32 {
        self.0
    }
    fn from_raw(v: u32) -> Self {
        Self(v)
    }
}
impl DeltaKey for ResourceId {
    fn raw(self) -> u32 {
        self.0
    }
    fn from_raw(v: u32) -> Self {
        Self(v)
    }
}

fn write_delta_map<K: DeltaKey, V>(
    w: &mut Writer,
    map: &BTreeMap<K, Option<V>>,
    encode: impl Fn(&V) -> Result<Vec<u8>, ProgramError>,
) -> Result<(), ProgramError> {
    w.count(map.len())?;
    for (key, value) in map {
        w.u32(key.raw());
        match value {
            None => w.u8(0),
            Some(value) => {
                w.u8(1);
                w.bytes(&encode(value)?)?;
            }
        }
    }
    Ok(())
}
fn read_delta_map<K: DeltaKey, V>(
    r: &mut Reader<'_>,
    decode: impl Fn(&[u8]) -> Result<Vec<V>, ProgramError>,
) -> Result<BTreeMap<K, Option<V>>, ProgramError> {
    let n = r.count()?;
    let mut map = BTreeMap::new();
    let mut previous = None;
    for _ in 0..n {
        let key = K::from_raw(r.u32()?);
        if previous.is_some_and(|p| p >= key) {
            return Err(ProgramError::InvalidPayload(
                "delta entries must be sorted and unique",
            ));
        }
        previous = Some(key);
        let value = match r.u8()? {
            0 => None,
            1 => {
                let mut values = decode(&r.bytes()?)?;
                if values.len() != 1 {
                    return Err(ProgramError::InvalidPayload("delta entry cardinality"));
                }
                Some(values.remove(0))
            }
            _ => return Err(ProgramError::InvalidPayload("delta entry tag")),
        };
        map.insert(key, value);
    }
    Ok(map)
}
fn write_delta_state(w: &mut Writer, state: &StateSchemaDelta) -> Result<(), ProgramError> {
    let bytes = encode_state_schema(&StateSchema {
        slots: state.upsert.clone(),
        bindings: state.bindings_upsert.clone(),
    })?;
    w.bytes(&bytes)?;
    w.count(state.remove.len())?;
    for id in &state.remove {
        w.u32(id.0);
    }
    w.count(state.bindings_remove.len())?;
    for id in &state.bindings_remove {
        w.u32(id.0);
    }
    Ok(())
}
fn read_delta_state(r: &mut Reader<'_>) -> Result<StateSchemaDelta, ProgramError> {
    let schema = decode_state_schema(&r.bytes()?)?;
    let n = r.count()?;
    let mut remove = Vec::with_capacity(n);
    for _ in 0..n {
        remove.push(StateId(r.u32()?));
    }
    let n = r.count()?;
    let mut bindings_remove = Vec::with_capacity(n);
    for _ in 0..n {
        bindings_remove.push(BindingId(r.u32()?));
    }
    Ok(StateSchemaDelta {
        upsert: schema.slots,
        remove,
        bindings_upsert: schema.bindings,
        bindings_remove,
    })
}
fn validate_delta(delta: &ProgramDelta) -> Result<(), ProgramError> {
    delta
        .validate_sequence()
        .map_err(|_| ProgramError::InvalidPayload("delta revision sequence"))?;
    bounded(
        delta.functions.0.len(),
        MAX_RECORD_ITEMS,
        "delta function count",
    )?;
    bounded(
        delta.templates.0.len(),
        MAX_RECORD_ITEMS,
        "delta template count",
    )?;
    bounded(
        delta.declarations.0.len(),
        MAX_RECORD_ITEMS,
        "delta declaration count",
    )?;
    bounded(
        delta.resources.0.len(),
        MAX_RECORD_ITEMS,
        "delta resource count",
    )?;
    if let Some(types_and_constants) = &delta.types_and_constants {
        bounded(
            types_and_constants.types.len(),
            MAX_RECORD_ITEMS,
            "delta type count",
        )?;
        bounded(
            types_and_constants.constants.len(),
            MAX_RECORD_ITEMS,
            "delta constant count",
        )?;
    }
    if delta
        .functions
        .0
        .iter()
        .any(|(id, body)| body.as_ref().is_some_and(|body| body.id != *id))
    {
        return Err(ProgramError::InvalidPayload("delta function key mismatch"));
    }
    for function in delta.functions.0.values().flatten() {
        function
            .validate()
            .map_err(|e| ProgramError::InvalidBytecode(e.to_string()))?;
    }
    if delta
        .templates
        .0
        .iter()
        .any(|(id, template)| template.as_ref().is_some_and(|template| template.id != *id))
    {
        return Err(ProgramError::InvalidPayload("delta template key mismatch"));
    }
    if delta
        .resources
        .0
        .iter()
        .any(|(id, resource)| resource.as_ref().is_some_and(|resource| resource.id != *id))
    {
        return Err(ProgramError::InvalidPayload("delta resource key mismatch"));
    }
    bounded(
        delta.state_schema.upsert.len(),
        MAX_RECORD_ITEMS,
        "delta state upsert count",
    )?;
    bounded(
        delta.state_schema.remove.len(),
        MAX_RECORD_ITEMS,
        "delta state removal count",
    )?;
    bounded(
        delta.state_schema.bindings_upsert.len(),
        MAX_RECORD_ITEMS,
        "delta binding upsert count",
    )?;
    bounded(
        delta.state_schema.bindings_remove.len(),
        MAX_RECORD_ITEMS,
        "delta binding removal count",
    )?;
    let upsert_states: BTreeSet<_> = delta.state_schema.upsert.iter().map(|s| s.id).collect();
    let removed_states: BTreeSet<_> = delta.state_schema.remove.iter().copied().collect();
    let upsert_bindings: BTreeSet<_> = delta
        .state_schema
        .bindings_upsert
        .iter()
        .map(|b| b.id)
        .collect();
    let removed_bindings: BTreeSet<_> =
        delta.state_schema.bindings_remove.iter().copied().collect();
    if upsert_states.len() != delta.state_schema.upsert.len()
        || removed_states.len() != delta.state_schema.remove.len()
        || upsert_bindings.len() != delta.state_schema.bindings_upsert.len()
        || removed_bindings.len() != delta.state_schema.bindings_remove.len()
    {
        return Err(ProgramError::InvalidPayload(
            "duplicate delta state schema id",
        ));
    }
    if !upsert_states.is_disjoint(&removed_states)
        || !upsert_bindings.is_disjoint(&removed_bindings)
    {
        return Err(ProgramError::InvalidPayload(
            "delta state schema upsert/remove overlap",
        ));
    }
    Ok(())
}
fn parse<T, F>(b: &[u8], f: F) -> Result<T, ProgramError>
where
    F: FnOnce(&mut Reader<'_>) -> Result<T, ProgramError>,
{
    let mut r = Reader { b, p: 0 };
    let v = f(&mut r)?;
    r.finish()?;
    Ok(v)
}
fn encode_manifest(m: &Manifest, sections: &SectionPayloads<'_>) -> Result<Vec<u8>, ProgramError> {
    payload(|w| {
        w.string(&m.app_identity)?;
        w.u32(m.minimum_runtime_abi);
        w.u32(m.semantic_contract_version);
        w.count(sections.len())?;
        for (kind, (_, bytes)) in sections {
            w.u16(*kind);
            w.raw(&sha256(bytes));
        }
        Ok(())
    })
}
fn decode_manifest(b: &[u8]) -> Result<Manifest, ProgramError> {
    parse(b, |r| {
        let app_identity = r.string()?;
        let minimum_runtime_abi = r.u32()?;
        let semantic_contract_version = r.u32()?;
        let n = r.count()?;
        let mut section_digests = Vec::with_capacity(n);
        let mut last = 0;
        for _ in 0..n {
            let kind = r.u16()?;
            if kind <= last {
                return Err(ProgramError::InvalidPayload(
                    "manifest digests must be sorted and unique",
                ));
            }
            last = kind;
            section_digests.push(SectionDigest {
                kind,
                sha256: r
                    .take(32)?
                    .try_into()
                    .map_err(|_| ProgramError::Truncated)?,
            })
        }
        Ok(Manifest {
            app_identity,
            minimum_runtime_abi,
            semantic_contract_version,
            section_digests,
        })
    })
}

fn encode_types_constants(v: &TypesAndConstants) -> Result<Vec<u8>, ProgramError> {
    payload(|w| {
        w.count(v.types.len())?;
        for t in &v.types {
            w.u32(t.id);
            write_type(w, &t.kind)?
        }
        w.count(v.constants.len())?;
        for c in &v.constants {
            write_constant(w, c)?
        }
        Ok(())
    })
}
fn decode_types_constants(b: &[u8]) -> Result<TypesAndConstants, ProgramError> {
    parse(b, |r| {
        let n = r.count()?;
        let mut types = Vec::with_capacity(n);
        for _ in 0..n {
            types.push(TypeDescriptor {
                id: r.u32()?,
                kind: read_type(r)?,
            })
        }
        let n = r.count()?;
        let mut constants = Vec::with_capacity(n);
        for _ in 0..n {
            constants.push(read_constant(r)?)
        }
        Ok(TypesAndConstants { types, constants })
    })
}
fn write_type(w: &mut Writer, t: &TypeKind) -> Result<(), ProgramError> {
    match t {
        TypeKind::Bool => w.u8(1),
        TypeKind::I32 => w.u8(2),
        TypeKind::I64 => w.u8(3),
        TypeKind::F64 => w.u8(4),
        TypeKind::String => w.u8(5),
        TypeKind::Bytes => w.u8(6),
        TypeKind::Optional(i) => {
            w.u8(7);
            w.u32(*i)
        }
        TypeKind::List(i) => {
            w.u8(8);
            w.u32(*i)
        }
        TypeKind::Record(fields) => {
            w.u8(9);
            w.count(fields.len())?;
            for f in fields {
                w.string(&f.name)?;
                w.u32(f.type_id)
            }
        }
        TypeKind::Enum(variants) => {
            w.u8(10);
            w.count(variants.len())?;
            for v in variants {
                w.string(&v.name)?;
                w.u8(v.payload_type.is_some() as u8);
                if let Some(i) = v.payload_type {
                    w.u32(i)
                }
            }
        }
        // ABI 8 descriptor tags.
        TypeKind::TaskHandle => w.u8(11),
        TypeKind::Set(i) => {
            w.u8(12);
            w.u32(*i)
        }
        TypeKind::Map { key, value, pair } => {
            w.u8(13);
            w.u32(*key);
            w.u32(*value);
            w.u32(*pair)
        }
        // ABI 10 class descriptor (tag 14); same field encoding as Record.
        TypeKind::Class(fields) => {
            w.u8(14);
            w.count(fields.len())?;
            for f in fields {
                w.string(&f.name)?;
                w.u32(f.type_id)
            }
        }
    }
    Ok(())
}
fn read_type(r: &mut Reader<'_>) -> Result<TypeKind, ProgramError> {
    Ok(match r.u8()? {
        1 => TypeKind::Bool,
        2 => TypeKind::I32,
        3 => TypeKind::I64,
        4 => TypeKind::F64,
        5 => TypeKind::String,
        6 => TypeKind::Bytes,
        7 => TypeKind::Optional(r.u32()?),
        8 => TypeKind::List(r.u32()?),
        9 => {
            let n = r.count()?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(TypeField {
                    name: r.string()?,
                    type_id: r.u32()?,
                })
            }
            TypeKind::Record(v)
        }
        10 => {
            let n = r.count()?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                let name = r.string()?;
                let payload_type = match r.u8()? {
                    0 => None,
                    1 => Some(r.u32()?),
                    _ => return Err(ProgramError::InvalidPayload("enum option tag")),
                };
                v.push(EnumVariant { name, payload_type })
            }
            TypeKind::Enum(v)
        }
        // ABI 8 descriptor tags.
        11 => TypeKind::TaskHandle,
        12 => TypeKind::Set(r.u32()?),
        13 => {
            let key = r.u32()?;
            let value = r.u32()?;
            let pair = r.u32()?;
            TypeKind::Map { key, value, pair }
        }
        14 => {
            let n = r.count()?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(TypeField {
                    name: r.string()?,
                    type_id: r.u32()?,
                })
            }
            TypeKind::Class(v)
        }
        _ => return Err(ProgramError::InvalidPayload("unknown type kind")),
    })
}
/// Maximum nesting depth of an aggregate section-2 constant. Matches the
/// descriptor/register-type recursion cap used elsewhere in the format.
pub const MAX_CONSTANT_DEPTH: u8 = 16;

fn write_constant(w: &mut Writer, c: &Constant) -> Result<(), ProgramError> {
    write_constant_depth(w, c, 0)
}

fn write_constant_depth(w: &mut Writer, c: &Constant, depth: u8) -> Result<(), ProgramError> {
    if depth > MAX_CONSTANT_DEPTH {
        return Err(ProgramError::InvalidPayload("constant depth"));
    }
    match c {
        Constant::Bool(v) => {
            w.u8(1);
            w.u8(*v as u8)
        }
        Constant::I32(v) => {
            w.u8(2);
            w.i32(*v)
        }
        Constant::I64(v) => {
            w.u8(3);
            w.i64(*v)
        }
        Constant::F64(v) => {
            w.u8(4);
            w.f64(*v)
        }
        Constant::String(v) => {
            w.u8(5);
            w.string(v)?
        }
        Constant::Bytes(v) => {
            w.u8(6);
            w.bytes(v)?
        }
        // ABI 6 aggregate constants (tags 7..=9) follow the scalar tags;
        // scalar programs encode byte-identically to earlier revisions.
        Constant::Record { type_id, fields } => {
            w.u8(7);
            w.u32(*type_id);
            w.count(fields.len())?;
            for field in fields {
                write_constant_depth(w, field, depth + 1)?;
            }
        }
        Constant::Enum {
            type_id,
            variant,
            payload,
        } => {
            w.u8(8);
            w.u32(*type_id);
            w.u32(*variant);
            w.u8(payload.is_some() as u8);
            if let Some(payload) = payload {
                write_constant_depth(w, payload, depth + 1)?;
            }
        }
        Constant::List(items) => {
            w.u8(9);
            w.count(items.len())?;
            for item in items {
                write_constant_depth(w, item, depth + 1)?;
            }
        }
        // ABI 7 style constant (tag 10). Encoding is canonical (see
        // `StyleSpec`): fields in declaration order, presence bytes,
        // `-0.0` normalized to `0.0`.
        Constant::Style(spec) => {
            w.u8(10);
            write_style_spec(w, spec)?;
        }
        // ABI 10 optional constant (tag 11).
        Constant::Optional(payload) => {
            w.u8(11);
            w.u8(payload.is_some() as u8);
            if let Some(payload) = payload {
                write_constant_depth(w, payload, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn write_style_f64(w: &mut Writer, value: Option<f64>) {
    match value {
        None => w.u8(0),
        Some(v) => {
            w.u8(1);
            w.f64(canonical_style_f64(v));
        }
    }
}

fn write_style_color(w: &mut Writer, value: &Option<StyleColor>) -> Result<(), ProgramError> {
    match value {
        None => w.u8(0),
        Some(StyleColor::Rgba(rgba)) => {
            w.u8(1);
            w.u8(1);
            w.raw(rgba);
        }
        Some(StyleColor::Adaptive { light, dark }) => {
            w.u8(1);
            w.u8(2);
            w.raw(light);
            w.raw(dark);
        }
        Some(StyleColor::Token(token)) => {
            w.u8(1);
            w.u8(3);
            w.string(token)?;
        }
    }
    Ok(())
}

fn write_style_spec(w: &mut Writer, spec: &StyleSpec) -> Result<(), ProgramError> {
    fn edge(w: &mut Writer, value: &Option<[f64; 4]>) {
        match value {
            None => w.u8(0),
            Some(v) => {
                w.u8(1);
                for n in v {
                    w.f64(canonical_style_f64(*n));
                }
            }
        }
    }
    fn opt_u8(w: &mut Writer, value: Option<u8>) {
        match value {
            None => w.u8(0),
            Some(v) => {
                w.u8(1);
                w.u8(v);
            }
        }
    }
    fn opt_i32(w: &mut Writer, value: Option<i32>) {
        match value {
            None => w.u8(0),
            Some(v) => {
                w.u8(1);
                w.i32(v);
            }
        }
    }
    edge(w, &spec.padding);
    edge(w, &spec.margin);
    write_style_f64(w, spec.width);
    write_style_f64(w, spec.height);
    write_style_f64(w, spec.min_width);
    write_style_f64(w, spec.max_width);
    write_style_f64(w, spec.min_height);
    write_style_f64(w, spec.max_height);
    write_style_color(w, &spec.background)?;
    write_style_color(w, &spec.border_color)?;
    write_style_f64(w, spec.border_width);
    write_style_f64(w, spec.corner_radius);
    write_style_f64(w, spec.corner_radius_bottom);
    write_style_f64(w, spec.opacity);
    opt_u8(w, spec.alignment);
    opt_u8(w, spec.horizontal_arrangement);
    match &spec.shadow {
        None => w.u8(0),
        Some(shadow) => {
            w.u8(1);
            write_style_color(w, &Some(shadow.color.clone()))?;
            w.f64(canonical_style_f64(shadow.radius));
            w.f64(canonical_style_f64(shadow.x));
            w.f64(canonical_style_f64(shadow.y));
        }
    }
    write_style_f64(w, spec.scale);
    write_style_f64(w, spec.scale_y);
    write_style_f64(w, spec.offset_y);
    write_style_f64(w, spec.rotation);
    write_style_f64(w, spec.blur);
    write_style_f64(w, spec.clip_rounded);
    opt_i32(w, spec.z_index);
    write_style_color(w, &spec.text_color)?;
    write_style_f64(w, spec.font_size);
    opt_u8(w, spec.font_weight);
    opt_u8(w, spec.font_style);
    opt_u8(w, spec.font_design);
    match &spec.font_family {
        None => w.u8(0),
        Some(family) => {
            w.u8(1);
            w.string(family)?;
        }
    }
    opt_i32(w, spec.line_limit);
    write_style_f64(w, spec.line_height);
    write_style_f64(w, spec.letter_spacing);
    w.u8(spec.italic as u8);
    w.u8(spec.underline as u8);
    w.u8(spec.strikethrough as u8);
    w.u8(spec.selectable as u8);
    opt_u8(w, spec.button_style);
    opt_u8(w, spec.button_size);
    match spec.button_shape {
        None => w.u8(0),
        Some(StyleButtonShape::Capsule) => {
            w.u8(1);
            w.u8(1);
        }
        Some(StyleButtonShape::Circle) => {
            w.u8(1);
            w.u8(2);
        }
        Some(StyleButtonShape::Rounded(radius)) => {
            w.u8(1);
            w.u8(3);
            w.f64(canonical_style_f64(radius));
        }
    }
    write_style_color(w, &spec.tint)?;
    w.u8(spec.glass as u8);
    Ok(())
}

fn read_style_f64(r: &mut Reader<'_>) -> Result<Option<f64>, ProgramError> {
    match r.u8()? {
        0 => Ok(None),
        1 => {
            let v = r.f64()?;
            if !v.is_finite() || (v == 0.0 && v.is_sign_negative()) {
                return Err(ProgramError::InvalidPayload("non-canonical style float"));
            }
            Ok(Some(v))
        }
        _ => Err(ProgramError::InvalidPayload("style option tag")),
    }
}

fn read_style_color(r: &mut Reader<'_>) -> Result<Option<StyleColor>, ProgramError> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(match r.u8()? {
            1 => {
                let b = r.take(4)?;
                StyleColor::Rgba([b[0], b[1], b[2], b[3]])
            }
            2 => {
                let light = r.take(4)?;
                let dark = r.take(4)?;
                StyleColor::Adaptive {
                    light: [light[0], light[1], light[2], light[3]],
                    dark: [dark[0], dark[1], dark[2], dark[3]],
                }
            }
            3 => {
                let token = r.string()?;
                if token.is_empty() || token.len() > 256 {
                    return Err(ProgramError::InvalidPayload("style color token length"));
                }
                StyleColor::Token(token)
            }
            _ => return Err(ProgramError::InvalidPayload("style color tag")),
        })),
        _ => Err(ProgramError::InvalidPayload("style color option tag")),
    }
}

fn read_style_spec(r: &mut Reader<'_>) -> Result<StyleSpec, ProgramError> {
    fn edge(r: &mut Reader<'_>) -> Result<Option<[f64; 4]>, ProgramError> {
        match r.u8()? {
            0 => Ok(None),
            1 => {
                let mut out = [0.0f64; 4];
                for slot in &mut out {
                    let v = r.f64()?;
                    if !v.is_finite() || (v == 0.0 && v.is_sign_negative()) {
                        return Err(ProgramError::InvalidPayload("non-canonical style float"));
                    }
                    *slot = v;
                }
                Ok(Some(out))
            }
            _ => Err(ProgramError::InvalidPayload("style option tag")),
        }
    }
    fn opt_u8(r: &mut Reader<'_>) -> Result<Option<u8>, ProgramError> {
        match r.u8()? {
            0 => Ok(None),
            1 => Ok(Some(r.u8()?)),
            _ => Err(ProgramError::InvalidPayload("style option tag")),
        }
    }
    fn opt_i32(r: &mut Reader<'_>) -> Result<Option<i32>, ProgramError> {
        match r.u8()? {
            0 => Ok(None),
            1 => Ok(Some(r.i32()?)),
            _ => Err(ProgramError::InvalidPayload("style option tag")),
        }
    }
    fn bool_byte(r: &mut Reader<'_>) -> Result<bool, ProgramError> {
        match r.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ProgramError::InvalidPayload("style bool tag")),
        }
    }
    fn plain_f64(r: &mut Reader<'_>) -> Result<f64, ProgramError> {
        let v = r.f64()?;
        if !v.is_finite() || (v == 0.0 && v.is_sign_negative()) {
            return Err(ProgramError::InvalidPayload("non-canonical style float"));
        }
        Ok(v)
    }
    let padding = edge(r)?;
    let margin = edge(r)?;
    let spec = StyleSpec {
        padding,
        margin,
        width: read_style_f64(r)?,
        height: read_style_f64(r)?,
        min_width: read_style_f64(r)?,
        max_width: read_style_f64(r)?,
        min_height: read_style_f64(r)?,
        max_height: read_style_f64(r)?,
        background: read_style_color(r)?,
        border_color: read_style_color(r)?,
        border_width: read_style_f64(r)?,
        corner_radius: read_style_f64(r)?,
        corner_radius_bottom: read_style_f64(r)?,
        opacity: read_style_f64(r)?,
        alignment: opt_u8(r)?,
        horizontal_arrangement: opt_u8(r)?,
        shadow: match r.u8()? {
            0 => None,
            1 => Some(Box::new(StyleShadow {
                color: read_style_color(r)?
                    .ok_or(ProgramError::InvalidPayload("style shadow color"))?,
                radius: plain_f64(r)?,
                x: plain_f64(r)?,
                y: plain_f64(r)?,
            })),
            _ => return Err(ProgramError::InvalidPayload("style option tag")),
        },
        scale: read_style_f64(r)?,
        scale_y: read_style_f64(r)?,
        offset_y: read_style_f64(r)?,
        rotation: read_style_f64(r)?,
        blur: read_style_f64(r)?,
        clip_rounded: read_style_f64(r)?,
        z_index: opt_i32(r)?,
        text_color: read_style_color(r)?,
        font_size: read_style_f64(r)?,
        font_weight: opt_u8(r)?,
        font_style: opt_u8(r)?,
        font_design: opt_u8(r)?,
        font_family: match r.u8()? {
            0 => None,
            1 => {
                let family = r.string()?;
                if family.is_empty() || family.len() > 256 {
                    return Err(ProgramError::InvalidPayload("style font family length"));
                }
                Some(family)
            }
            _ => return Err(ProgramError::InvalidPayload("style option tag")),
        },
        line_limit: opt_i32(r)?,
        line_height: read_style_f64(r)?,
        letter_spacing: read_style_f64(r)?,
        italic: bool_byte(r)?,
        underline: bool_byte(r)?,
        strikethrough: bool_byte(r)?,
        selectable: bool_byte(r)?,
        button_style: opt_u8(r)?,
        button_size: opt_u8(r)?,
        button_shape: match r.u8()? {
            0 => None,
            1 => Some(match r.u8()? {
                1 => StyleButtonShape::Capsule,
                2 => StyleButtonShape::Circle,
                3 => StyleButtonShape::Rounded(plain_f64(r)?),
                _ => return Err(ProgramError::InvalidPayload("style button shape tag")),
            }),
            _ => return Err(ProgramError::InvalidPayload("style option tag")),
        },
        tint: read_style_color(r)?,
        glass: bool_byte(r)?,
    };
    spec.validate().map_err(ProgramError::InvalidPayload)?;
    Ok(spec)
}
fn read_constant(r: &mut Reader<'_>) -> Result<Constant, ProgramError> {
    read_constant_depth(r, 0)
}

fn read_constant_depth(r: &mut Reader<'_>, depth: u8) -> Result<Constant, ProgramError> {
    if depth > MAX_CONSTANT_DEPTH {
        return Err(ProgramError::InvalidPayload("constant depth"));
    }
    Ok(match r.u8()? {
        1 => Constant::Bool(match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(ProgramError::InvalidPayload("bool constant")),
        }),
        2 => Constant::I32(r.i32()?),
        3 => Constant::I64(r.i64()?),
        4 => Constant::F64(r.f64()?),
        5 => Constant::String(r.string()?),
        6 => Constant::Bytes(r.bytes()?),
        7 => {
            let type_id = r.u32()?;
            let n = r.count()?;
            bounded(n, MAX_RECORD_ITEMS, "record constant field count")?;
            let mut fields = Vec::with_capacity(n);
            for _ in 0..n {
                fields.push(read_constant_depth(r, depth + 1)?);
            }
            Constant::Record { type_id, fields }
        }
        8 => {
            let type_id = r.u32()?;
            let variant = r.u32()?;
            let payload = match r.u8()? {
                0 => None,
                1 => Some(Box::new(read_constant_depth(r, depth + 1)?)),
                _ => return Err(ProgramError::InvalidPayload("enum constant payload tag")),
            };
            Constant::Enum {
                type_id,
                variant,
                payload,
            }
        }
        9 => {
            let n = r.count()?;
            bounded(n, MAX_RECORD_ITEMS, "list constant element count")?;
            let mut items = Vec::with_capacity(n);
            for _ in 0..n {
                items.push(read_constant_depth(r, depth + 1)?);
            }
            Constant::List(items)
        }
        10 => Constant::Style(read_style_spec(r)?),
        11 => {
            let payload = match r.u8()? {
                0 => None,
                1 => Some(Box::new(read_constant_depth(r, depth + 1)?)),
                _ => {
                    return Err(ProgramError::InvalidPayload(
                        "optional constant payload tag",
                    ));
                }
            };
            Constant::Optional(payload)
        }
        _ => return Err(ProgramError::InvalidPayload("constant kind")),
    })
}

fn encode_state_schema(v: &StateSchema) -> Result<Vec<u8>, ProgramError> {
    payload(|w| {
        w.count(v.slots.len())?;
        for s in &v.slots {
            w.u32(s.id.0);
            w.u32(s.declaration_owner);
            w.raw(&s.type_fingerprint);
            opt_u32(w, s.initializer_constant);
            w.count(s.dependencies.len())?;
            for d in &s.dependencies {
                w.u32(d.0)
            }
        }
        w.count(v.bindings.len())?;
        for b in &v.bindings {
            w.u32(b.id.0);
            w.raw(&b.type_fingerprint);
            w.count(b.dependencies.len())?;
            for d in &b.dependencies {
                w.u32(d.0)
            }
        }
        Ok(())
    })
}
fn decode_state_schema(b: &[u8]) -> Result<StateSchema, ProgramError> {
    parse(b, |r| {
        // ID, owner, fingerprint, option tag and dependency count.
        let n = r.count_with_minimum(4 + 4 + 32 + 1 + 4)?;
        let mut slots = Vec::with_capacity(n);
        for _ in 0..n {
            let id = StateId(r.u32()?);
            let declaration_owner = r.u32()?;
            let type_fingerprint = r
                .take(32)?
                .try_into()
                .map_err(|_| ProgramError::Truncated)?;
            let initializer_constant = read_opt_u32(r)?;
            let c = r.count_with_minimum(4)?;
            let mut dependencies = Vec::with_capacity(c);
            for _ in 0..c {
                dependencies.push(BindingId(r.u32()?))
            }
            slots.push(StateSlot {
                id,
                declaration_owner,
                type_fingerprint,
                initializer_constant,
                dependencies,
            })
        }
        // ID, fingerprint and dependency count.
        let n = r.count_with_minimum(4 + 32 + 4)?;
        let mut bindings = Vec::with_capacity(n);
        for _ in 0..n {
            let id = BindingId(r.u32()?);
            let type_fingerprint = r
                .take(32)?
                .try_into()
                .map_err(|_| ProgramError::Truncated)?;
            let c = r.count_with_minimum(4)?;
            let mut dependencies = Vec::with_capacity(c);
            for _ in 0..c {
                dependencies.push(StateId(r.u32()?))
            }
            bindings.push(BindingDescriptor {
                id,
                type_fingerprint,
                dependencies,
            })
        }
        Ok(StateSchema { slots, bindings })
    })
}
fn encode_templates(v: &[RenderTemplate]) -> Result<Vec<u8>, ProgramError> {
    payload(|w| {
        w.count(v.len())?;
        for t in v {
            w.u32(t.id.0);
            w.count(t.roots.len())?;
            for x in &t.roots {
                w.u64(x.0)
            }
            w.count(t.nodes.len())?;
            for n in &t.nodes {
                w.u64(n.id.0);
                w.u16(n.kind as u16);
                w.count(n.arguments.len())?;
                for a in &n.arguments {
                    write_node_value(w, a)
                }
                w.count(n.child_slots.len())?;
                for s in &n.child_slots {
                    w.count(s.len())?;
                    for x in s {
                        w.u64(x.0)
                    }
                }
                w.count(n.bindings.len())?;
                for b in &n.bindings {
                    w.u32(b.0)
                }
                w.count(n.functions.len())?;
                for f in &n.functions {
                    w.u32(f.0)
                }
            }
        }
        Ok(())
    })
}
fn decode_templates(b: &[u8]) -> Result<Vec<RenderTemplate>, ProgramError> {
    parse(b, |r| {
        // Template ID and the root/node counts.
        let n = r.count_with_minimum(4 + 4 + 4)?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let id = TemplateId(r.u32()?);
            let c = r.count_with_minimum(8)?;
            let mut roots = Vec::with_capacity(c);
            for _ in 0..c {
                roots.push(NodeId(r.u64()?))
            }
            // Node ID, kind and four vector counts.
            let c = r.count_with_minimum(8 + 2 + 4 * 4)?;
            let mut nodes = Vec::with_capacity(c);
            for _ in 0..c {
                let id = NodeId(r.u64()?);
                let kind = match r.u16()? {
                    1 => BuiltinNodeKind::Text,
                    2 => BuiltinNodeKind::Button,
                    3 => BuiltinNodeKind::Column,
                    4 => BuiltinNodeKind::Row,
                    5 => BuiltinNodeKind::Stack,
                    6 => BuiltinNodeKind::Image,
                    7 => BuiltinNodeKind::TextInput,
                    8 => BuiltinNodeKind::FastList,
                    9 => BuiltinNodeKind::NavigationLink,
                    255 => BuiltinNodeKind::Other,
                    _ => return Err(ProgramError::InvalidPayload("node kind")),
                };
                let c = r.count()?;
                let mut arguments = Vec::with_capacity(c);
                for _ in 0..c {
                    arguments.push(read_node_value(r)?)
                }
                // Even an empty child slot carries a four-byte count.
                let c = r.count_with_minimum(4)?;
                let mut child_slots = Vec::with_capacity(c);
                for _ in 0..c {
                    let n = r.count_with_minimum(8)?;
                    let mut slot = Vec::with_capacity(n);
                    for _ in 0..n {
                        slot.push(NodeId(r.u64()?))
                    }
                    child_slots.push(slot)
                }
                let c = r.count_with_minimum(4)?;
                let mut bindings = Vec::with_capacity(c);
                for _ in 0..c {
                    bindings.push(BindingId(r.u32()?))
                }
                let c = r.count_with_minimum(4)?;
                let mut functions = Vec::with_capacity(c);
                for _ in 0..c {
                    functions.push(FunctionId(r.u32()?))
                }
                nodes.push(RenderNode {
                    id,
                    kind,
                    arguments,
                    child_slots,
                    bindings,
                    functions,
                })
            }
            out.push(RenderTemplate { id, roots, nodes })
        }
        Ok(out)
    })
}
fn write_node_value(w: &mut Writer, v: &TypedNodeValue) {
    match v {
        TypedNodeValue::Constant(i) => {
            w.u8(1);
            w.u32(*i)
        }
        TypedNodeValue::Binding(i) => {
            w.u8(2);
            w.u32(i.0)
        }
        TypedNodeValue::Function(i) => {
            w.u8(3);
            w.u32(i.0)
        }
        TypedNodeValue::Type(i) => {
            w.u8(4);
            w.u32(*i)
        }
        TypedNodeValue::Bool(v) => {
            w.u8(5);
            w.u8(*v as u8)
        }
        TypedNodeValue::I64(v) => {
            w.u8(6);
            w.i64(*v)
        }
        TypedNodeValue::Extraction {
            binding,
            mode,
            path,
            fallback,
        } => {
            w.u8(7);
            w.u32(binding.0);
            w.u8(*mode as u8);
            match fallback {
                Some(index) => {
                    w.u8(1);
                    w.u32(*index)
                }
                None => w.u8(0),
            }
            // `validate` bounds the path before encoding; the decoder
            // re-checks the count against MAX_EXTRACTION_PATH_STEPS.
            w.u32(path.len() as u32);
            for step in path {
                match step {
                    ExtractionStep::Field(index) => {
                        w.u8(1);
                        w.u32(*index)
                    }
                    ExtractionStep::Index(index) => {
                        w.u8(2);
                        w.u32(*index)
                    }
                    ExtractionStep::ListLength => w.u8(3),
                    ExtractionStep::EnumPayload(variant) => {
                        w.u8(4);
                        w.u32(*variant)
                    }
                    ExtractionStep::RowItemElement => w.u8(5),
                    ExtractionStep::SectionRowElement => w.u8(6),
                }
            }
        }
        // ABI 8 dynamic style field (tag 8): field code u8, then the
        // nested node value recursively.
        TypedNodeValue::StyleField { field, value } => {
            w.u8(8);
            w.u8(*field);
            write_node_value(w, value);
        }
        // ABI 9 conditional style-field value (tag 9): condition, then
        // branch, else branch, each a nested node value recursively.
        TypedNodeValue::Conditional {
            condition,
            then_value,
            else_value,
        } => {
            w.u8(9);
            write_node_value(w, condition);
            write_node_value(w, then_value);
            write_node_value(w, else_value);
        }
    }
}
fn read_node_value(r: &mut Reader<'_>) -> Result<TypedNodeValue, ProgramError> {
    Ok(match r.u8()? {
        1 => TypedNodeValue::Constant(r.u32()?),
        2 => TypedNodeValue::Binding(BindingId(r.u32()?)),
        3 => TypedNodeValue::Function(FunctionId(r.u32()?)),
        4 => TypedNodeValue::Type(r.u32()?),
        5 => TypedNodeValue::Bool(match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(ProgramError::InvalidPayload("bool node value")),
        }),
        6 => TypedNodeValue::I64(r.i64()?),
        7 => {
            let binding = BindingId(r.u32()?);
            let mode = BindingMode::from_raw(r.u8()?)
                .ok_or(ProgramError::InvalidPayload("extraction binding mode"))?;
            let fallback = match r.u8()? {
                0 => None,
                1 => Some(r.u32()?),
                _ => return Err(ProgramError::InvalidPayload("extraction fallback tag")),
            };
            let step_count = r.count()?;
            if step_count > MAX_EXTRACTION_PATH_STEPS {
                return Err(ProgramError::LimitExceeded("extraction path length"));
            }
            let mut path = Vec::with_capacity(step_count);
            for _ in 0..step_count {
                path.push(match r.u8()? {
                    1 => ExtractionStep::Field(r.u32()?),
                    2 => ExtractionStep::Index(r.u32()?),
                    3 => ExtractionStep::ListLength,
                    4 => ExtractionStep::EnumPayload(r.u32()?),
                    5 => ExtractionStep::RowItemElement,
                    6 => ExtractionStep::SectionRowElement,
                    _ => return Err(ProgramError::InvalidPayload("extraction step tag")),
                });
            }
            TypedNodeValue::Extraction {
                binding,
                mode,
                path,
                fallback,
            }
        }
        // ABI 8 dynamic style field (tag 8).
        8 => {
            let field = r.u8()?;
            let value = read_node_value(r)?;
            TypedNodeValue::StyleField {
                field,
                value: Box::new(value),
            }
        }
        // ABI 9 conditional style-field value (tag 9).
        9 => {
            let condition = read_node_value(r)?;
            let then_value = read_node_value(r)?;
            let else_value = read_node_value(r)?;
            TypedNodeValue::Conditional {
                condition: Box::new(condition),
                then_value: Box::new(then_value),
                else_value: Box::new(else_value),
            }
        }
        _ => return Err(ProgramError::InvalidPayload("node value kind")),
    })
}

fn encode_functions(v: &[FunctionBody]) -> Result<Vec<u8>, ProgramError> {
    payload(|w| {
        // IDs and counts are fixed-width. Each register/instruction needs at least one tag.
        w.0.reserve(
            4 + v
                .iter()
                .map(|f| 12 + f.registers.len() + f.instructions.len())
                .sum::<usize>(),
        );
        w.count(v.len())?;
        for f in v {
            f.validate()
                .map_err(|e| ProgramError::InvalidBytecode(e.to_string()))?;
            w.u32(f.id.0);
            w.count(f.registers.len())?;
            for t in &f.registers {
                write_register_type(w, t, 0)?
            }
            w.count(f.instructions.len())?;
            for i in &f.instructions {
                write_instruction(w, i)?
            }
        }
        Ok(())
    })
}
fn decode_functions(b: &[u8]) -> Result<Vec<FunctionBody>, ProgramError> {
    parse(b, |r| {
        // Function ID and the register/instruction counts.
        let n = r.count_with_minimum(4 + 4 + 4)?;
        let mut fs = Vec::with_capacity(n);
        for _ in 0..n {
            let id = FunctionId(r.u32()?);
            let n = r.count()?;
            if n > u16::MAX as usize + 1 {
                return Err(ProgramError::LimitExceeded("register count"));
            }
            let mut registers = Vec::with_capacity(n);
            for _ in 0..n {
                registers.push(read_register_type(r, 0)?)
            }
            let n = r.count()?;
            let mut instructions = Vec::with_capacity(n);
            for _ in 0..n {
                instructions.push(read_instruction(r)?)
            }
            let f = FunctionBody {
                id,
                registers,
                instructions,
            };
            f.validate()
                .map_err(|e| ProgramError::InvalidBytecode(e.to_string()))?;
            fs.push(f)
        }
        Ok(fs)
    })
}
fn write_register_type(w: &mut Writer, t: &RegisterType, depth: u8) -> Result<(), ProgramError> {
    if depth > 16 {
        return Err(ProgramError::LimitExceeded("register type depth"));
    }
    match t {
        RegisterType::Bool => w.u8(1),
        RegisterType::I32 => w.u8(2),
        RegisterType::I64 => w.u8(3),
        RegisterType::F64 => w.u8(4),
        RegisterType::String => w.u8(5),
        RegisterType::Bytes => w.u8(6),
        RegisterType::ValueType(i) => {
            w.u8(7);
            w.u32(*i)
        }
        RegisterType::Optional(x) => {
            w.u8(8);
            write_register_type(w, x, depth + 1)?
        }
        RegisterType::List(x) => {
            w.u8(9);
            write_register_type(w, x, depth + 1)?
        }
        // ABI 10 register types: 10 = Object(type_id), 11 = Closure(function).
        RegisterType::Object(i) => {
            w.u8(10);
            w.u32(*i)
        }
        RegisterType::Closure(function) => {
            w.u8(11);
            w.u32(function.0)
        }
    }
    Ok(())
}
fn read_register_type(r: &mut Reader<'_>, depth: u8) -> Result<RegisterType, ProgramError> {
    if depth > 16 {
        return Err(ProgramError::LimitExceeded("register type depth"));
    }
    Ok(match r.u8()? {
        1 => RegisterType::Bool,
        2 => RegisterType::I32,
        3 => RegisterType::I64,
        4 => RegisterType::F64,
        5 => RegisterType::String,
        6 => RegisterType::Bytes,
        7 => RegisterType::ValueType(r.u32()?),
        8 => RegisterType::Optional(Box::new(read_register_type(r, depth + 1)?)),
        9 => RegisterType::List(Box::new(read_register_type(r, depth + 1)?)),
        10 => RegisterType::Object(r.u32()?),
        11 => RegisterType::Closure(nexa_bytecode::FunctionId(r.u32()?)),
        _ => return Err(ProgramError::InvalidPayload("register type")),
    })
}
fn write_instruction(w: &mut Writer, i: &Instruction) -> Result<(), ProgramError> {
    match i {
        Instruction::Const { dst, value } => {
            w.u8(1);
            reg(w, *dst);
            w.u32(*value)
        }
        Instruction::Move { dst, src } => {
            w.u8(2);
            reg(w, *dst);
            reg(w, *src)
        }
        Instruction::LoadState { dst, state } => {
            w.u8(3);
            reg(w, *dst);
            w.u32(state.0)
        }
        Instruction::StoreState { state, src } => {
            w.u8(4);
            w.u32(state.0);
            reg(w, *src)
        }
        Instruction::AddI32 { dst, lhs, rhs } => {
            w.u8(5);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::AddI64 { dst, lhs, rhs } => {
            w.u8(6);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::AddF64 { dst, lhs, rhs } => {
            w.u8(7);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::Equal { dst, lhs, rhs } => {
            w.u8(8);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::Jump { target } => {
            w.u8(9);
            w.u32(*target)
        }
        Instruction::JumpIf { condition, target } => {
            w.u8(10);
            reg(w, *condition);
            w.u32(*target)
        }
        Instruction::Call {
            dst,
            function,
            args,
        } => {
            w.u8(11);
            opt_reg(w, *dst);
            w.u32(function.0);
            write_regs(w, args)?
        }
        Instruction::CallHost {
            dst,
            capability,
            args,
        } => {
            w.u8(12);
            opt_reg(w, *dst);
            w.u32(capability.0);
            write_regs(w, args)?
        }
        Instruction::CallHostAsync {
            dst,
            capability,
            suspension_id,
            args,
        } => {
            w.u8(14);
            opt_reg(w, *dst);
            w.u32(capability.0);
            w.u32(*suspension_id);
            write_regs(w, args)?
        }
        Instruction::Return { value } => {
            w.u8(13);
            opt_reg(w, *value)
        }
        // ABI 5 aggregate opcodes (15..=20) live in bytecode section 5; the
        // container stays .nxb v1.0 and hosts gate on minimum_runtime_abi.
        Instruction::MakeRecord { dst, fields } => {
            w.u8(15);
            reg(w, *dst);
            write_regs(w, fields)?
        }
        Instruction::GetField { dst, record, field } => {
            w.u8(16);
            reg(w, *dst);
            reg(w, *record);
            w.u16(*field)
        }
        Instruction::MakeEnum {
            dst,
            variant,
            payload,
        } => {
            w.u8(17);
            reg(w, *dst);
            w.u32(*variant);
            opt_reg(w, *payload)
        }
        Instruction::MakeList { dst, items } => {
            w.u8(18);
            reg(w, *dst);
            write_regs(w, items)?
        }
        Instruction::ListLen { dst, list } => {
            w.u8(19);
            reg(w, *dst);
            reg(w, *list)
        }
        Instruction::ListGet { dst, list, index } => {
            w.u8(20);
            reg(w, *dst);
            reg(w, *list);
            reg(w, *index)
        }
        // ABI 6 payload-enum extraction opcodes (21/22).
        Instruction::GetEnumVariant { dst, source } => {
            w.u8(21);
            reg(w, *dst);
            reg(w, *source)
        }
        Instruction::GetEnumPayload {
            dst,
            source,
            variant,
        } => {
            w.u8(22);
            reg(w, *dst);
            reg(w, *source);
            w.u32(*variant)
        }
        // ABI 7 opcodes (23..=39): three-register shapes like Add/Equal.
        Instruction::ConcatString { dst, lhs, rhs } => {
            w.u8(23);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::Less { dst, lhs, rhs } => {
            w.u8(24);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::LessEqual { dst, lhs, rhs } => {
            w.u8(25);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::Greater { dst, lhs, rhs } => {
            w.u8(26);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::GreaterEqual { dst, lhs, rhs } => {
            w.u8(27);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::SubI32 { dst, lhs, rhs } => {
            w.u8(28);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::SubI64 { dst, lhs, rhs } => {
            w.u8(29);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::SubF64 { dst, lhs, rhs } => {
            w.u8(30);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::MulI32 { dst, lhs, rhs } => {
            w.u8(31);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::MulI64 { dst, lhs, rhs } => {
            w.u8(32);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::MulF64 { dst, lhs, rhs } => {
            w.u8(33);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::DivI32 { dst, lhs, rhs } => {
            w.u8(34);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::DivI64 { dst, lhs, rhs } => {
            w.u8(35);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::DivF64 { dst, lhs, rhs } => {
            w.u8(36);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::RemI32 { dst, lhs, rhs } => {
            w.u8(37);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::RemI64 { dst, lhs, rhs } => {
            w.u8(38);
            three_reg(w, *dst, *lhs, *rhs)
        }
        Instruction::RemF64 { dst, lhs, rhs } => {
            w.u8(39);
            three_reg(w, *dst, *lhs, *rhs)
        }
        // ABI 8 opcodes (40..=45).
        Instruction::MakeRange {
            dst,
            start,
            end,
            step,
            inclusive,
        } => {
            w.u8(40);
            reg(w, *dst);
            reg(w, *start);
            reg(w, *end);
            w.u8(*inclusive as u8);
            opt_reg(w, *step);
        }
        Instruction::MakeSet { dst, items } => {
            w.u8(41);
            reg(w, *dst);
            write_regs(w, items)?
        }
        Instruction::MakeMap { dst, pairs } => {
            w.u8(42);
            reg(w, *dst);
            write_regs(w, pairs)?
        }
        Instruction::SpawnTask {
            dst,
            function,
            args,
        } => {
            w.u8(43);
            opt_reg(w, *dst);
            w.u32(function.0);
            write_regs(w, args)?
        }
        Instruction::SpawnTaskBackground {
            dst,
            function,
            args,
        } => {
            w.u8(94);
            opt_reg(w, *dst);
            w.u32(function.0);
            write_regs(w, args)?
        }
        Instruction::CancelTask { src } => {
            w.u8(44);
            reg(w, *src)
        }
        Instruction::MapGet { dst, map, key } => {
            w.u8(45);
            three_reg(w, *dst, *map, *key)
        }
        // ABI 9 opcodes (46..=49). ListAppend shares the three-register
        // shape; Throw carries one register; EnterTry carries a catch
        // target plus the error register; ExitTry is operand-free.
        Instruction::ListAppend { dst, list, item } => {
            w.u8(46);
            three_reg(w, *dst, *list, *item)
        }
        Instruction::Throw { src } => {
            w.u8(47);
            reg(w, *src)
        }
        Instruction::EnterTry {
            catch_target,
            error_dst,
        } => {
            w.u8(48);
            w.u32(*catch_target);
            reg(w, *error_dst)
        }
        Instruction::ExitTry => {
            w.u8(49);
        }
        // ABI 10 opcodes (50..=59).
        Instruction::MakeOptional { dst, src } => {
            w.u8(50);
            reg(w, *dst);
            opt_reg(w, *src);
        }
        Instruction::UnwrapOptional { dst, src } | Instruction::OptionalIsSome { dst, src } => {
            w.u8(if matches!(i, Instruction::UnwrapOptional { .. }) {
                51
            } else {
                52
            });
            reg(w, *dst);
            reg(w, *src)
        }
        Instruction::SortList { dst, list, keys } | Instruction::GroupList { dst, list, keys } => {
            w.u8(if matches!(i, Instruction::SortList { .. }) {
                53
            } else {
                54
            });
            three_reg(w, *dst, *list, *keys)
        }
        Instruction::MakeClosure {
            dst,
            function,
            captures,
        } => {
            w.u8(55);
            reg(w, *dst);
            w.u32(function.0);
            w.count(captures.len())?;
            for capture in captures {
                reg(w, *capture);
            }
        }
        Instruction::CallClosure { dst, closure, args } => {
            w.u8(56);
            opt_reg(w, *dst);
            reg(w, *closure);
            w.count(args.len())?;
            for arg in args {
                reg(w, *arg);
            }
        }
        Instruction::MakeObject { dst, fields } => {
            w.u8(57);
            reg(w, *dst);
            w.count(fields.len())?;
            for field in fields {
                reg(w, *field);
            }
        }
        Instruction::GetObjectField { dst, object, field } => {
            w.u8(58);
            reg(w, *dst);
            reg(w, *object);
            w.u16(*field)
        }
        Instruction::SetObjectField { object, field, src } => {
            w.u8(59);
            reg(w, *object);
            w.u16(*field);
            reg(w, *src)
        }
        // ABI 11 opcodes (60..=70).
        Instruction::StringTrim { dst, src }
        | Instruction::StringLowercase { dst, src }
        | Instruction::StringUppercase { dst, src }
        | Instruction::DisplayI32 { dst, src }
        | Instruction::DisplayI64 { dst, src }
        | Instruction::DisplayF64 { dst, src }
        | Instruction::DisplayBool { dst, src } => {
            let opcode = match i {
                Instruction::StringTrim { .. } => 60,
                Instruction::StringLowercase { .. } => 61,
                Instruction::StringUppercase { .. } => 62,
                Instruction::DisplayI32 { .. } => 67,
                Instruction::DisplayI64 { .. } => 68,
                Instruction::DisplayF64 { .. } => 69,
                _ => 70,
            };
            w.u8(opcode);
            reg(w, *dst);
            reg(w, *src)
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
            let opcode = match i {
                Instruction::StringContains { .. } => 63,
                Instruction::StringStartsWith { .. } => 64,
                _ => 65,
            };
            w.u8(opcode);
            reg(w, *dst);
            reg(w, *src);
            reg(w, *needle)
        }
        Instruction::StringSplit {
            dst,
            src,
            delimiter,
        } => {
            w.u8(66);
            reg(w, *dst);
            reg(w, *src);
            reg(w, *delimiter)
        }
        Instruction::BytesFromText { dst, src } => {
            w.u8(71);
            reg(w, *dst);
            reg(w, *src)
        }
        Instruction::BytesFromArray { dst, src } => {
            w.u8(72);
            reg(w, *dst);
            reg(w, *src)
        }
        Instruction::BytesCount { dst, src } => {
            w.u8(73);
            reg(w, *dst);
            reg(w, *src)
        }
        Instruction::WrapI8 { dst, src }
        | Instruction::WrapI16 { dst, src }
        | Instruction::WrapU8 { dst, src }
        | Instruction::WrapU16 { dst, src }
        | Instruction::WrapU32 { dst, src }
        | Instruction::RoundF32 { dst, src }
        | Instruction::DisplayU64 { dst, src }
        | Instruction::DisplayEnum { dst, src } => {
            let opcode = match i {
                Instruction::WrapI8 { .. } => 74,
                Instruction::WrapI16 { .. } => 75,
                Instruction::WrapU8 { .. } => 76,
                Instruction::WrapU16 { .. } => 77,
                Instruction::WrapU32 { .. } => 78,
                Instruction::RoundF32 { .. } => 79,
                Instruction::DisplayU64 { .. } => 85,
                _ => 86,
            };
            w.u8(opcode);
            reg(w, *dst);
            reg(w, *src)
        }
        Instruction::RegexMatches { dst, pattern, text }
        | Instruction::RegexFind { dst, pattern, text }
        | Instruction::RegexFindAll { dst, pattern, text }
        | Instruction::RegexFindAllStrings { dst, pattern, text } => {
            let opcode = match i {
                Instruction::RegexMatches { .. } => 87,
                Instruction::RegexFind { .. } => 88,
                Instruction::RegexFindAll { .. } => 89,
                _ => 90,
            };
            w.u8(opcode);
            three_reg(w, *dst, *pattern, *text)
        }
        Instruction::RegexReplace {
            dst,
            pattern,
            text,
            replacement,
        } => {
            w.u8(91);
            reg(w, *dst);
            reg(w, *pattern);
            reg(w, *text);
            reg(w, *replacement)
        }
        Instruction::ShuffleList { dst, list, seed } => {
            w.u8(92);
            three_reg(w, *dst, *list, *seed)
        }
        Instruction::RandomElement { dst, list, seed } => {
            w.u8(93);
            three_reg(w, *dst, *list, *seed)
        }
        Instruction::WrappingAddI64 { dst, lhs, rhs }
        | Instruction::WrappingSubI64 { dst, lhs, rhs }
        | Instruction::WrappingMulI64 { dst, lhs, rhs }
        | Instruction::DivU64 { dst, lhs, rhs }
        | Instruction::RemU64 { dst, lhs, rhs } => {
            let opcode = match i {
                Instruction::WrappingAddI64 { .. } => 80,
                Instruction::WrappingSubI64 { .. } => 81,
                Instruction::WrappingMulI64 { .. } => 82,
                Instruction::DivU64 { .. } => 83,
                _ => 84,
            };
            w.u8(opcode);
            three_reg(w, *dst, *lhs, *rhs)
        }
    }
    Ok(())
}
fn read_instruction(r: &mut Reader<'_>) -> Result<Instruction, ProgramError> {
    Ok(match r.u8()? {
        1 => Instruction::Const {
            dst: read_reg(r)?,
            value: r.u32()?,
        },
        2 => Instruction::Move {
            dst: read_reg(r)?,
            src: read_reg(r)?,
        },
        3 => Instruction::LoadState {
            dst: read_reg(r)?,
            state: StateId(r.u32()?),
        },
        4 => Instruction::StoreState {
            state: StateId(r.u32()?),
            src: read_reg(r)?,
        },
        5..=8 => {
            let tag = r.b[r.p - 1];
            let dst = read_reg(r)?;
            let lhs = read_reg(r)?;
            let rhs = read_reg(r)?;
            match tag {
                5 => Instruction::AddI32 { dst, lhs, rhs },
                6 => Instruction::AddI64 { dst, lhs, rhs },
                7 => Instruction::AddF64 { dst, lhs, rhs },
                _ => Instruction::Equal { dst, lhs, rhs },
            }
        }
        9 => Instruction::Jump { target: r.u32()? },
        10 => Instruction::JumpIf {
            condition: read_reg(r)?,
            target: r.u32()?,
        },
        11 => Instruction::Call {
            dst: read_opt_reg(r)?,
            function: FunctionId(r.u32()?),
            args: read_regs(r)?,
        },
        12 => Instruction::CallHost {
            dst: read_opt_reg(r)?,
            capability: CapabilityId(r.u32()?),
            args: read_regs(r)?,
        },
        14 => Instruction::CallHostAsync {
            dst: read_opt_reg(r)?,
            capability: CapabilityId(r.u32()?),
            suspension_id: r.u32()?,
            args: read_regs(r)?,
        },
        13 => Instruction::Return {
            value: read_opt_reg(r)?,
        },
        15 => Instruction::MakeRecord {
            dst: read_reg(r)?,
            fields: read_regs(r)?,
        },
        16 => Instruction::GetField {
            dst: read_reg(r)?,
            record: read_reg(r)?,
            field: r.u16()?,
        },
        17 => Instruction::MakeEnum {
            dst: read_reg(r)?,
            variant: r.u32()?,
            payload: read_opt_reg(r)?,
        },
        18 => Instruction::MakeList {
            dst: read_reg(r)?,
            items: read_regs(r)?,
        },
        19 => Instruction::ListLen {
            dst: read_reg(r)?,
            list: read_reg(r)?,
        },
        20 => Instruction::ListGet {
            dst: read_reg(r)?,
            list: read_reg(r)?,
            index: read_reg(r)?,
        },
        21 => Instruction::GetEnumVariant {
            dst: read_reg(r)?,
            source: read_reg(r)?,
        },
        22 => Instruction::GetEnumPayload {
            dst: read_reg(r)?,
            source: read_reg(r)?,
            variant: r.u32()?,
        },
        // ABI 7 three-register opcodes (23..=39). Tags 5..=8 use the same
        // shape above; keep this arm explicit so the mapping stays auditable.
        23..=39 => {
            let tag = r.b[r.p - 1];
            let dst = read_reg(r)?;
            let lhs = read_reg(r)?;
            let rhs = read_reg(r)?;
            match tag {
                23 => Instruction::ConcatString { dst, lhs, rhs },
                24 => Instruction::Less { dst, lhs, rhs },
                25 => Instruction::LessEqual { dst, lhs, rhs },
                26 => Instruction::Greater { dst, lhs, rhs },
                27 => Instruction::GreaterEqual { dst, lhs, rhs },
                28 => Instruction::SubI32 { dst, lhs, rhs },
                29 => Instruction::SubI64 { dst, lhs, rhs },
                30 => Instruction::SubF64 { dst, lhs, rhs },
                31 => Instruction::MulI32 { dst, lhs, rhs },
                32 => Instruction::MulI64 { dst, lhs, rhs },
                33 => Instruction::MulF64 { dst, lhs, rhs },
                34 => Instruction::DivI32 { dst, lhs, rhs },
                35 => Instruction::DivI64 { dst, lhs, rhs },
                36 => Instruction::DivF64 { dst, lhs, rhs },
                37 => Instruction::RemI32 { dst, lhs, rhs },
                38 => Instruction::RemI64 { dst, lhs, rhs },
                _ => Instruction::RemF64 { dst, lhs, rhs },
            }
        }
        // ABI 8 opcodes (40..=45).
        40 => {
            let dst = read_reg(r)?;
            let start = read_reg(r)?;
            let end = read_reg(r)?;
            let inclusive = match r.u8()? {
                0 => false,
                1 => true,
                _ => return Err(ProgramError::InvalidPayload("range inclusive tag")),
            };
            Instruction::MakeRange {
                dst,
                start,
                end,
                step: read_opt_reg(r)?,
                inclusive,
            }
        }
        41 => Instruction::MakeSet {
            dst: read_reg(r)?,
            items: read_regs(r)?,
        },
        42 => Instruction::MakeMap {
            dst: read_reg(r)?,
            pairs: read_regs(r)?,
        },
        43 => Instruction::SpawnTask {
            dst: read_opt_reg(r)?,
            function: FunctionId(r.u32()?),
            args: read_regs(r)?,
        },
        94 => Instruction::SpawnTaskBackground {
            dst: read_opt_reg(r)?,
            function: FunctionId(r.u32()?),
            args: read_regs(r)?,
        },
        44 => Instruction::CancelTask { src: read_reg(r)? },
        45 => {
            let dst = read_reg(r)?;
            let map = read_reg(r)?;
            let key = read_reg(r)?;
            Instruction::MapGet { dst, map, key }
        }
        // ABI 9 opcodes (46..=49).
        46 => {
            let dst = read_reg(r)?;
            let list = read_reg(r)?;
            let item = read_reg(r)?;
            Instruction::ListAppend { dst, list, item }
        }
        47 => Instruction::Throw { src: read_reg(r)? },
        48 => {
            let catch_target = r.u32()?;
            let error_dst = read_reg(r)?;
            Instruction::EnterTry {
                catch_target,
                error_dst,
            }
        }
        49 => Instruction::ExitTry,
        // ABI 10 opcodes (50..=59).
        50 => Instruction::MakeOptional {
            dst: read_reg(r)?,
            src: read_opt_reg(r)?,
        },
        51 => {
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            Instruction::UnwrapOptional { dst, src }
        }
        52 => {
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            Instruction::OptionalIsSome { dst, src }
        }
        53 => {
            let dst = read_reg(r)?;
            let list = read_reg(r)?;
            let keys = read_reg(r)?;
            Instruction::SortList { dst, list, keys }
        }
        54 => {
            let dst = read_reg(r)?;
            let list = read_reg(r)?;
            let keys = read_reg(r)?;
            Instruction::GroupList { dst, list, keys }
        }
        55 => {
            let dst = read_reg(r)?;
            let function = FunctionId(r.u32()?);
            let n = r.count()?;
            let mut captures = Vec::with_capacity(n);
            for _ in 0..n {
                captures.push(read_reg(r)?);
            }
            Instruction::MakeClosure {
                dst,
                function,
                captures,
            }
        }
        56 => {
            let dst = read_opt_reg(r)?;
            let closure = read_reg(r)?;
            let n = r.count()?;
            let mut args = Vec::with_capacity(n);
            for _ in 0..n {
                args.push(read_reg(r)?);
            }
            Instruction::CallClosure { dst, closure, args }
        }
        57 => {
            let dst = read_reg(r)?;
            let n = r.count()?;
            let mut fields = Vec::with_capacity(n);
            for _ in 0..n {
                fields.push(read_reg(r)?);
            }
            Instruction::MakeObject { dst, fields }
        }
        58 => {
            let dst = read_reg(r)?;
            let object = read_reg(r)?;
            let field = r.u16()?;
            Instruction::GetObjectField { dst, object, field }
        }
        59 => {
            let object = read_reg(r)?;
            let field = r.u16()?;
            let src = read_reg(r)?;
            Instruction::SetObjectField { object, field, src }
        }
        // ABI 11 opcodes (60..=70).
        60..=62 | 67..=70 => {
            let tag = r.b[r.p - 1];
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            match tag {
                60 => Instruction::StringTrim { dst, src },
                61 => Instruction::StringLowercase { dst, src },
                62 => Instruction::StringUppercase { dst, src },
                67 => Instruction::DisplayI32 { dst, src },
                68 => Instruction::DisplayI64 { dst, src },
                69 => Instruction::DisplayF64 { dst, src },
                _ => Instruction::DisplayBool { dst, src },
            }
        }
        63..=65 => {
            let tag = r.b[r.p - 1];
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            let third = read_reg(r)?;
            match tag {
                63 => Instruction::StringContains {
                    dst,
                    src,
                    needle: third,
                },
                64 => Instruction::StringStartsWith {
                    dst,
                    src,
                    prefix: third,
                },
                _ => Instruction::StringEndsWith {
                    dst,
                    src,
                    suffix: third,
                },
            }
        }
        66 => {
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            let delimiter = read_reg(r)?;
            Instruction::StringSplit {
                dst,
                src,
                delimiter,
            }
        }
        71 => {
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            Instruction::BytesFromText { dst, src }
        }
        72 => {
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            Instruction::BytesFromArray { dst, src }
        }
        73 => {
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            Instruction::BytesCount { dst, src }
        }
        74..=79 | 85..=86 => {
            let tag = r.b[r.p - 1];
            let dst = read_reg(r)?;
            let src = read_reg(r)?;
            match tag {
                74 => Instruction::WrapI8 { dst, src },
                75 => Instruction::WrapI16 { dst, src },
                76 => Instruction::WrapU8 { dst, src },
                77 => Instruction::WrapU16 { dst, src },
                78 => Instruction::WrapU32 { dst, src },
                79 => Instruction::RoundF32 { dst, src },
                85 => Instruction::DisplayU64 { dst, src },
                _ => Instruction::DisplayEnum { dst, src },
            }
        }
        87..=90 => {
            let tag = r.b[r.p - 1];
            let dst = read_reg(r)?;
            let pattern = read_reg(r)?;
            let text = read_reg(r)?;
            match tag {
                87 => Instruction::RegexMatches { dst, pattern, text },
                88 => Instruction::RegexFind { dst, pattern, text },
                89 => Instruction::RegexFindAll { dst, pattern, text },
                _ => Instruction::RegexFindAllStrings { dst, pattern, text },
            }
        }
        91 => {
            let dst = read_reg(r)?;
            let pattern = read_reg(r)?;
            let text = read_reg(r)?;
            let replacement = read_reg(r)?;
            Instruction::RegexReplace {
                dst,
                pattern,
                text,
                replacement,
            }
        }
        92..=93 => {
            let tag = r.b[r.p - 1];
            let dst = read_reg(r)?;
            let list = read_reg(r)?;
            let seed = read_reg(r)?;
            if tag == 92 {
                Instruction::ShuffleList { dst, list, seed }
            } else {
                Instruction::RandomElement { dst, list, seed }
            }
        }
        80..=84 => {
            let tag = r.b[r.p - 1];
            let dst = read_reg(r)?;
            let lhs = read_reg(r)?;
            let rhs = read_reg(r)?;
            match tag {
                80 => Instruction::WrappingAddI64 { dst, lhs, rhs },
                81 => Instruction::WrappingSubI64 { dst, lhs, rhs },
                82 => Instruction::WrappingMulI64 { dst, lhs, rhs },
                83 => Instruction::DivU64 { dst, lhs, rhs },
                _ => Instruction::RemU64 { dst, lhs, rhs },
            }
        }
        _ => return Err(ProgramError::InvalidPayload("instruction opcode")),
    })
}
fn reg(w: &mut Writer, r: Register) {
    w.u16(r.0)
}
fn read_reg(r: &mut Reader<'_>) -> Result<Register, ProgramError> {
    Ok(Register(r.u16()?))
}
fn three_reg(w: &mut Writer, a: Register, b: Register, c: Register) {
    reg(w, a);
    reg(w, b);
    reg(w, c)
}
fn opt_reg(w: &mut Writer, r: Option<Register>) {
    w.u8(r.is_some() as u8);
    if let Some(r) = r {
        reg(w, r)
    }
}
fn read_opt_reg(r: &mut Reader<'_>) -> Result<Option<Register>, ProgramError> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(read_reg(r)?)),
        _ => Err(ProgramError::InvalidPayload("register option tag")),
    }
}
fn write_regs(w: &mut Writer, v: &[Register]) -> Result<(), ProgramError> {
    w.count(v.len())?;
    for r in v {
        reg(w, *r)
    }
    Ok(())
}
fn read_regs(r: &mut Reader<'_>) -> Result<Vec<Register>, ProgramError> {
    let n = r.count()?;
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(read_reg(r)?)
    }
    Ok(v)
}

fn encode_capabilities(v: &[CapabilityDescriptor]) -> Result<Vec<u8>, ProgramError> {
    payload(|w| {
        w.count(v.len())?;
        for c in v {
            w.u32(c.id.0);
            w.string(&c.stable_id)?;
            w.u32(c.abi_version)
        }
        Ok(())
    })
}
fn decode_capabilities(b: &[u8]) -> Result<Vec<CapabilityDescriptor>, ProgramError> {
    parse(b, |r| {
        // Capability ID, string length and ABI version.
        let n = r.count_with_minimum(4 + 4 + 4)?;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(CapabilityDescriptor {
                id: CapabilityId(r.u32()?),
                stable_id: r.string()?,
                abi_version: r.u32()?,
            })
        }
        Ok(v)
    })
}
fn encode_resources(v: &[ResourceDescriptor]) -> Result<Vec<u8>, ProgramError> {
    payload(|w| {
        w.count(v.len())?;
        for x in v {
            w.u32(x.id.0);
            w.string(&x.media_type)?;
            w.u64(x.byte_length);
            w.raw(&x.sha256)
        }
        Ok(())
    })
}
fn decode_resources(b: &[u8]) -> Result<Vec<ResourceDescriptor>, ProgramError> {
    parse(b, |r| {
        // Resource ID, media-type length, byte length and digest.
        let n = r.count_with_minimum(4 + 4 + 8 + 32)?;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(ResourceDescriptor {
                id: ResourceId(r.u32()?),
                media_type: r.string()?,
                byte_length: r.u64()?,
                sha256: r
                    .take(32)?
                    .try_into()
                    .map_err(|_| ProgramError::Truncated)?,
            })
        }
        Ok(v)
    })
}
fn opt_u32(w: &mut Writer, v: Option<u32>) {
    w.u8(v.is_some() as u8);
    if let Some(x) = v {
        w.u32(x)
    }
}
fn read_opt_u32(r: &mut Reader<'_>) -> Result<Option<u32>, ProgramError> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(r.u32()?)),
        _ => Err(ProgramError::InvalidPayload("u32 option tag")),
    }
}
fn bounded(n: usize, max: usize, name: &'static str) -> Result<(), ProgramError> {
    if n > max {
        Err(ProgramError::LimitExceeded(name))
    } else {
        Ok(())
    }
}
fn align_up(value: usize, alignment: usize) -> Result<usize, ProgramError> {
    let add = alignment
        .checked_sub(1)
        .ok_or(ProgramError::InvalidHeader("alignment"))?;
    Ok(value
        .checked_add(add)
        .ok_or(ProgramError::InvalidHeader("alignment overflow"))?
        & !add)
}
fn u64_to_usize(v: u64) -> Result<usize, ProgramError> {
    usize::try_from(v).map_err(|_| ProgramError::InvalidSection("offset does not fit host"))
}
fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
fn put_u16(b: &mut [u8], p: usize, v: u16) {
    b[p..p + 2].copy_from_slice(&v.to_le_bytes())
}
fn put_u32(b: &mut [u8], p: usize, v: u32) {
    b[p..p + 4].copy_from_slice(&v.to_le_bytes())
}
fn put_u64(b: &mut [u8], p: usize, v: u64) {
    b[p..p + 8].copy_from_slice(&v.to_le_bytes())
}
fn get_u16(b: &[u8], p: usize) -> Result<u16, ProgramError> {
    Ok(u16::from_le_bytes(
        b.get(p..p + 2)
            .ok_or(ProgramError::Truncated)?
            .try_into()
            .map_err(|_| ProgramError::Truncated)?,
    ))
}
fn get_u32(b: &[u8], p: usize) -> Result<u32, ProgramError> {
    Ok(u32::from_le_bytes(
        b.get(p..p + 4)
            .ok_or(ProgramError::Truncated)?
            .try_into()
            .map_err(|_| ProgramError::Truncated)?,
    ))
}
fn get_u64(b: &[u8], p: usize) -> Result<u64, ProgramError> {
    Ok(u64::from_le_bytes(
        b.get(p..p + 8)
            .ok_or(ProgramError::Truncated)?
            .try_into()
            .map_err(|_| ProgramError::Truncated)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> PortableProgram {
        PortableProgram {
            manifest: Manifest {
                app_identity: "demo.app".into(),
                minimum_runtime_abi: 1,
                semantic_contract_version: 1,
                section_digests: vec![],
            },
            types_and_constants: TypesAndConstants {
                types: vec![TypeDescriptor {
                    id: 1,
                    kind: TypeKind::I64,
                }],
                constants: vec![Constant::I64(4)],
            },
            state_schema: StateSchema {
                slots: vec![StateSlot {
                    id: StateId(2),
                    declaration_owner: 1,
                    type_fingerprint: [7; 32],
                    initializer_constant: Some(0),
                    dependencies: vec![],
                }],
                bindings: vec![],
            },
            templates: vec![RenderTemplate {
                id: TemplateId(3),
                roots: vec![NodeId(10)],
                nodes: vec![RenderNode {
                    id: NodeId(10),
                    kind: BuiltinNodeKind::Text,
                    arguments: vec![TypedNodeValue::Constant(0)],
                    child_slots: vec![],
                    bindings: vec![],
                    functions: vec![],
                }],
            }],
            functions: vec![FunctionBody {
                id: FunctionId(1),
                registers: vec![RegisterType::I64],
                instructions: vec![
                    Instruction::LoadState {
                        dst: Register(0),
                        state: StateId(2),
                    },
                    Instruction::Return {
                        value: Some(Register(0)),
                    },
                ],
            }],
            capabilities: vec![],
            resources: vec![],
            source_map: None,
            extensions: vec![],
        }
    }

    #[test]
    fn wire_count_uses_fixed_entry_footprint() {
        let wire = payload(|w| {
            w.count(2)?;
            w.u64(3);
            w.u64(7);
            Ok(())
        })
        .expect("encode IDs");
        let mut exact = Reader { b: &wire, p: 0 };
        assert_eq!(exact.count_with_minimum(8).unwrap(), 2);
        assert_eq!((exact.u64().unwrap(), exact.u64().unwrap()), (3, 7));
        assert!(exact.finish().is_ok());

        let mut shortened = Reader {
            b: &wire[..wire.len() - 1],
            p: 0,
        };
        assert!(matches!(
            shortened.count_with_minimum(8),
            Err(ProgramError::Truncated)
        ));
    }

    #[test]
    fn fixed_prefix_template_and_state_sections_round_trip() {
        let mut program = sample();
        // Exercise both an empty slot and one with a fixed-width node ID.
        program.templates[0].nodes[0].child_slots = vec![vec![], vec![NodeId(11)]];
        program.templates[0].nodes.push(RenderNode {
            id: NodeId(11),
            kind: BuiltinNodeKind::Text,
            arguments: vec![TypedNodeValue::Constant(0)],
            child_slots: vec![],
            bindings: vec![],
            functions: vec![],
        });
        let templates = encode_templates(&program.templates).unwrap();
        assert_eq!(decode_templates(&templates).unwrap(), program.templates);
        let schema = encode_state_schema(&program.state_schema).unwrap();
        assert_eq!(decode_state_schema(&schema).unwrap(), program.state_schema);
    }

    fn sample_declarations() -> BTreeMap<DeclarationId, Declaration> {
        BTreeMap::from([
            (DeclarationId(1), Declaration::Function(FunctionId(1))),
            (DeclarationId(2), Declaration::Template(TemplateId(3))),
            (DeclarationId(3), Declaration::State(StateId(2))),
        ])
    }

    #[test]
    fn program_delta_between_reconstructs_next_program_and_declarations() {
        let mut base = sample();
        base.state_schema.slots[0].dependencies.push(BindingId(9));
        base.state_schema.slots.push(StateSlot {
            id: StateId(8),
            declaration_owner: 6,
            type_fingerprint: [10; 32],
            initializer_constant: Some(0),
            dependencies: vec![],
        });
        base.state_schema.bindings.push(BindingDescriptor {
            id: BindingId(9),
            type_fingerprint: [10; 32],
            dependencies: vec![StateId(2)],
        });
        base.resources.push(ResourceDescriptor {
            id: ResourceId(9),
            media_type: "text/plain".into(),
            byte_length: 1,
            sha256: [9; 32],
        });
        let mut next = base.clone();
        next.functions[0].instructions = vec![
            Instruction::Const {
                dst: Register(0),
                value: 0,
            },
            Instruction::Return {
                value: Some(Register(0)),
            },
        ];
        next.functions.push(FunctionBody {
            id: FunctionId(2),
            registers: vec![],
            instructions: vec![Instruction::Return { value: None }],
        });
        next.templates[0].roots = vec![NodeId(11)];
        next.templates[0].nodes[0].id = NodeId(11);
        next.state_schema.slots[0].dependencies.clear();
        next.state_schema.slots.retain(|slot| slot.id != StateId(8));
        next.state_schema.slots.push(StateSlot {
            id: StateId(5),
            declaration_owner: 4,
            type_fingerprint: [9; 32],
            initializer_constant: Some(0),
            dependencies: vec![BindingId(7)],
        });
        next.state_schema.bindings.push(BindingDescriptor {
            id: BindingId(7),
            type_fingerprint: [9; 32],
            dependencies: vec![StateId(2)],
        });
        next.state_schema
            .bindings
            .retain(|binding| binding.id != BindingId(9));
        next.resources
            .retain(|resource| resource.id != ResourceId(9));
        next.resources.push(ResourceDescriptor {
            id: ResourceId(6),
            media_type: "text/plain".into(),
            byte_length: 1,
            sha256: [6; 32],
        });
        let mut base_declarations = sample_declarations();
        base_declarations.insert(DeclarationId(6), Declaration::State(StateId(8)));
        let next_declarations = BTreeMap::from([
            (DeclarationId(1), Declaration::Function(FunctionId(1))),
            (DeclarationId(2), Declaration::Template(TemplateId(3))),
            (DeclarationId(3), Declaration::State(StateId(2))),
            (DeclarationId(4), Declaration::Function(FunctionId(2))),
            (DeclarationId(5), Declaration::State(StateId(5))),
        ]);

        let delta = ProgramDelta::between(&base, &next, 40, &base_declarations, &next_declarations)
            .expect("valid diff inputs")
            .expect("delta-representable changes");
        assert_eq!(delta.base_revision, 40);
        assert_eq!(delta.next_revision, 41);
        assert_eq!(
            delta.encode().unwrap(),
            ProgramDelta::decode(&delta.encode().unwrap())
                .unwrap()
                .encode()
                .unwrap()
        );

        let candidate = delta
            .apply_to(&base, 40, &base_declarations)
            .expect("apply generated delta");
        assert_eq!(candidate.declarations, next_declarations);
        assert_eq!(candidate.program.encode().unwrap(), next.encode().unwrap());
    }

    #[test]
    fn program_delta_between_fails_closed_for_full_baseline_changes() {
        let base = sample();
        let declarations = sample_declarations();
        let mut candidates = Vec::new();

        let mut manifest_abi = base.clone();
        manifest_abi.manifest.minimum_runtime_abi += 1;
        candidates.push(manifest_abi);

        let mut contract = base.clone();
        contract.manifest.semantic_contract_version += 1;
        candidates.push(contract);

        // Constant-pool-only changes now delta via the v2 replacement
        // section; see delta_carries_constant_pool_replacement_for_literal_edits.

        let mut capabilities = base.clone();
        capabilities.capabilities.push(CapabilityDescriptor {
            id: CapabilityId(7),
            stable_id: "sample.new".into(),
            abi_version: 1,
        });
        candidates.push(capabilities);

        let mut source_map = base.clone();
        source_map.source_map = Some(vec![1]);
        candidates.push(source_map);

        let mut extension = base.clone();
        extension.extensions.push(ExtensionSection {
            kind: 9,
            payload: vec![1],
        });
        candidates.push(extension);

        for candidate in candidates {
            assert_eq!(
                ProgramDelta::between(&base, &candidate, 0, &declarations, &declarations)
                    .expect("both programs and registries are valid"),
                None
            );
        }
    }

    #[test]
    fn program_delta_between_omits_noop_and_revision_overflow() {
        let base = sample();
        let declarations = sample_declarations();
        assert_eq!(
            ProgramDelta::between(&base, &base, 2, &declarations, &declarations)
                .expect("valid no-op inputs"),
            None
        );
        let mut next = base.clone();
        next.functions[0].instructions[0] = Instruction::Const {
            dst: Register(0),
            value: 0,
        };
        assert_eq!(
            ProgramDelta::between(&base, &next, u64::MAX, &declarations, &declarations)
                .expect("valid overflow inputs"),
            None
        );
    }

    #[test]
    fn nxb_roundtrip_is_deterministic_and_digested() {
        let p = sample();
        let a = p.encode().unwrap();
        let b = p.encode().unwrap();
        assert_eq!(a, b);
        let decoded = PortableProgram::decode(&a).unwrap();
        assert_eq!(decoded.encode().unwrap(), a);
        assert!(!decoded.manifest.section_digests.is_empty());
    }

    #[test]
    fn async_opcode_14_roundtrips_and_requires_runtime_abi_3() {
        let mut program = sample();
        program.manifest.minimum_runtime_abi = 3;
        program.capabilities.push(CapabilityDescriptor {
            id: CapabilityId(9),
            stable_id: "sample.network.fetch".into(),
            abi_version: 1,
        });
        program.functions[0].instructions = vec![
            Instruction::CallHostAsync {
                dst: Some(Register(0)),
                capability: CapabilityId(9),
                suspension_id: 0x1020_3040,
                args: vec![],
            },
            Instruction::Return {
                value: Some(Register(0)),
            },
        ];
        let encoded = program.encode().unwrap();
        let decoded = PortableProgram::decode(&encoded).unwrap();
        assert_eq!(
            decoded.functions[0].instructions,
            program.functions[0].instructions
        );
        assert_eq!(decoded.manifest.minimum_runtime_abi, 3);

        program.manifest.minimum_runtime_abi = 2;
        assert!(matches!(
            program.encode(),
            Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for async host calls"
            ))
        ));
    }

    #[test]
    fn extraction_bindings_roundtrip_and_require_runtime_abi_6() {
        let mut program = sample();
        program.manifest.minimum_runtime_abi = 6;
        program.state_schema.slots[0].dependencies = vec![BindingId(9)];
        program.state_schema.bindings = vec![BindingDescriptor {
            id: BindingId(9),
            type_fingerprint: [3; 32],
            dependencies: vec![StateId(2)],
        }];
        program.types_and_constants.constants = vec![Constant::I32(0), Constant::I32(99)];
        program.functions.clear();
        program.templates[0].nodes[0].arguments = vec![TypedNodeValue::Extraction {
            binding: BindingId(9),
            mode: BindingMode::RowIndex,
            path: vec![ExtractionStep::Field(1), ExtractionStep::EnumPayload(2)],
            fallback: Some(1),
        }];
        program.templates[0].nodes[0].bindings = vec![BindingId(9)];
        let encoded = program.encode().unwrap();
        let decoded = PortableProgram::decode(&encoded).unwrap();
        assert_eq!(
            decoded.templates[0].nodes[0].arguments,
            program.templates[0].nodes[0].arguments
        );
        assert_eq!(decoded.encode().unwrap(), encoded);

        program.manifest.minimum_runtime_abi = 5;
        assert!(matches!(
            program.validate(),
            Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for aggregate constants or payload-enum extraction"
            ))
        ));

        // Unknown fallback constant and unknown binding fail validation.
        program.manifest.minimum_runtime_abi = 6;
        program.templates[0].nodes[0].arguments = vec![TypedNodeValue::Extraction {
            binding: BindingId(9),
            mode: BindingMode::Canonical,
            path: vec![],
            fallback: Some(99),
        }];
        assert!(program.validate().is_err());
    }

    /// ABI 6 section-4 extraction fixture: both binding modes, every path
    /// step kind, and a section-2 fallback constant.
    fn extraction_abi6_fixture() -> PortableProgram {
        let mut program = sample();
        program.manifest.minimum_runtime_abi = 6;
        program.state_schema.slots[0].dependencies = vec![BindingId(9)];
        program.state_schema.bindings = vec![BindingDescriptor {
            id: BindingId(9),
            type_fingerprint: [3; 32],
            dependencies: vec![StateId(2)],
        }];
        program.types_and_constants.constants = vec![Constant::I64(4), Constant::I32(99)];
        program.functions.clear();
        program.templates[0].nodes[0].arguments = vec![
            TypedNodeValue::Extraction {
                binding: BindingId(9),
                mode: BindingMode::Canonical,
                path: vec![
                    ExtractionStep::Field(3),
                    ExtractionStep::Index(7),
                    ExtractionStep::ListLength,
                    ExtractionStep::EnumPayload(2),
                ],
                fallback: Some(1),
            },
            TypedNodeValue::Extraction {
                binding: BindingId(9),
                mode: BindingMode::RowIndex,
                path: vec![
                    ExtractionStep::EnumPayload(1),
                    ExtractionStep::ListLength,
                    ExtractionStep::Index(4),
                    ExtractionStep::Field(0),
                ],
                fallback: Some(0),
            },
        ];
        program.templates[0].nodes[0].bindings = vec![BindingId(9)];
        program
    }

    fn decode_hex(hex: &str) -> Vec<u8> {
        let digits = hex
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .map(|byte| match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                _ => panic!("invalid fixture hex digit"),
            })
            .collect::<Vec<_>>();
        assert_eq!(digits.len() % 2, 0, "fixture hex has whole bytes");
        digits
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| (pair[0] << 4) | pair[1])
            .collect()
    }

    /// Pinned ABI 6 extraction wire bytes. Regenerate with
    /// `NEXA_UPDATE_SNAPSHOTS=1 cargo test -p nexa-program extraction_abi6`.
    const EXTRACTION_ABI6_FIXTURE_HEX: &str = "\
4e584200010000002000000006000000000000008c0200000000000020000000
01000000b000000000000000c200000000000000080000000200000078010000
000000001b000000000000000800000003000000980100000000000069000000
0000000008000000040000000802000000000000740000000000000008000000
0500000080020000000000000400000000000000080000000600000088020000
000000000400000000000000080000000800000064656d6f2e61707006000000
010000000500000002009edd27e579e189ea31d4d7c12671aebb13af1c5fa1c6
db510a8162bab31092d703004d628b1398f908b58dba4d12cf889d91921e7e80
3fdd54003778cc5aa38ed1f50400b6274ae8d67baaf4062c3f3d4d4d9681f6cc
5843d9706486087c2545da7d71350500df3f619804a92fdb4057192dc43dd748
ea778adc52bc498ce80524c014b811190600df3f619804a92fdb4057192dc43d
d748ea778adc52bc498ce80524c014b811190000000000000100000001000000
0302000000030400000000000000026300000000000000000100000002000000
0100000007070707070707070707070707070707070707070707070707070707
0707070701000000000100000009000000010000000900000003030303030303
0303030303030303030303030303030303030303030303030301000000020000
00000000000000000100000003000000010000000a0000000000000001000000
0a00000000000000010002000000070900000000010100000004000000010300
0000020700000003040200000007090000000101000000000400000004010000
0003020400000001000000000000000001000000090000000000000000000000
000000000000000000000000";

    #[test]
    fn extraction_abi6_wire_fixture_is_byte_exact_and_exported() {
        use std::path::Path;

        let program = extraction_abi6_fixture();
        let bytes = program.encode().expect("encode extraction fixture");
        assert_eq!(
            bytes,
            decode_hex(EXTRACTION_ABI6_FIXTURE_HEX),
            "ABI 6 extraction wire bytes changed; update the pinned hex and .nxb fixture (actual hex: {})",
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        let decoded = PortableProgram::decode(&bytes).expect("decode extraction fixture");
        assert_eq!(decoded.templates, program.templates);
        assert_eq!(decoded.manifest.minimum_runtime_abi, 6);
        assert_eq!(decoded.encode().expect("re-encode"), bytes);

        // Committed byte fixture shared with native Swift/Kotlin decoder
        // parity tests. It lives beside the compiler's portable fixtures.
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nexa-compiler/tests/fixtures/portable-extraction-abi6.nxb");
        if std::env::var_os("NEXA_UPDATE_SNAPSHOTS").is_some() {
            std::fs::create_dir_all(fixture.parent().expect("fixture parent")).unwrap();
            std::fs::write(&fixture, &bytes).unwrap();
        }
        assert_eq!(
            std::fs::read(&fixture).expect("committed ABI 6 extraction .nxb fixture"),
            bytes
        );
    }

    #[test]
    fn extraction_bindings_reject_low_abi_and_oversized_paths() {
        let mut program = extraction_abi6_fixture();
        program.manifest.minimum_runtime_abi = 5;
        assert!(matches!(
            program.encode(),
            Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for aggregate constants or payload-enum extraction"
            ))
        ));

        // A native host can receive a program whose manifest was produced by
        // an older compiler; the decoder applies the same ABI gate.
        let mut bytes = extraction_abi6_fixture().encode().expect("encode fixture");
        let identity = b"demo.app";
        let abi_offset = bytes
            .windows(identity.len())
            .position(|window| window == identity)
            .expect("app identity in manifest")
            + identity.len();
        bytes[abi_offset..abi_offset + 4].copy_from_slice(&5u32.to_le_bytes());
        assert!(matches!(
            PortableProgram::decode(&bytes),
            Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for aggregate constants or payload-enum extraction"
            ))
        ));

        let mut program = extraction_abi6_fixture();
        let TypedNodeValue::Extraction { path, .. } =
            &mut program.templates[0].nodes[0].arguments[0]
        else {
            panic!("fixture argument is an extraction");
        };
        *path = vec![ExtractionStep::Field(0); MAX_EXTRACTION_PATH_STEPS + 1];
        assert!(matches!(
            program.encode(),
            Err(ProgramError::InvalidPayload("extraction path length"))
        ));

        // The decoder enforces the same bound before allocating the path.
        let mut raw = vec![7u8];
        raw.extend_from_slice(&9u32.to_le_bytes());
        raw.push(BindingMode::Canonical as u8);
        raw.push(0);
        raw.extend_from_slice(&((MAX_EXTRACTION_PATH_STEPS as u32) + 1).to_le_bytes());
        for _ in 0..=MAX_EXTRACTION_PATH_STEPS {
            raw.push(1);
            raw.extend_from_slice(&0u32.to_le_bytes());
        }
        let mut reader = Reader { b: &raw, p: 0 };
        assert!(matches!(
            read_node_value(&mut reader),
            Err(ProgramError::LimitExceeded("extraction path length"))
        ));
    }

    #[test]
    fn aggregate_constants_roundtrip_and_require_runtime_abi_6() {
        let mut program = sample();
        program.manifest.minimum_runtime_abi = 6;
        program.types_and_constants.types = vec![
            TypeDescriptor {
                id: 1,
                kind: TypeKind::I64,
            },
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
                        name: "none".into(),
                        payload_type: None,
                    },
                    EnumVariant {
                        name: "some".into(),
                        payload_type: Some(6),
                    },
                ]),
            },
        ];
        program.types_and_constants.constants = vec![
            Constant::Enum {
                type_id: 7,
                variant: 1,
                payload: Some(Box::new(Constant::Record {
                    type_id: 6,
                    fields: vec![Constant::I32(3), Constant::I32(4)],
                })),
            },
            Constant::List(vec![Constant::I32(1), Constant::I32(2)]),
        ];
        program.functions[0].registers = vec![RegisterType::ValueType(7)];
        let encoded = program.encode().unwrap();
        let decoded = PortableProgram::decode(&encoded).unwrap();
        assert_eq!(
            decoded.types_and_constants.constants,
            program.types_and_constants.constants
        );
        assert_eq!(decoded.manifest.minimum_runtime_abi, 6);

        program.manifest.minimum_runtime_abi = 5;
        assert!(matches!(
            program.validate(),
            Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for aggregate constants or payload-enum extraction"
            ))
        ));

        // Unknown state initializer constant reference.
        program.manifest.minimum_runtime_abi = 6;
        program.state_schema.slots[0].initializer_constant = Some(99);
        assert!(matches!(
            program.validate(),
            Err(ProgramError::InvalidPayload(
                "state initializer constant index"
            ))
        ));

        // Record constant whose field count disagrees with its descriptor.
        program.state_schema.slots[0].initializer_constant = Some(0);
        program.types_and_constants.constants[0] = Constant::Record {
            type_id: 6,
            fields: vec![Constant::I32(1)],
        };
        assert!(program.validate().is_err());

        // Excessively nested aggregate constant.
        let mut deep = Constant::I32(0);
        for _ in 0..(MAX_CONSTANT_DEPTH + 2) {
            deep = Constant::List(vec![deep]);
        }
        program.types_and_constants.constants[0] = deep;
        assert!(matches!(
            program.validate(),
            Err(ProgramError::InvalidPayload("constant depth"))
        ));
    }

    #[test]
    fn navigation_link_uses_wire_kind_nine_without_changing_container_version() {
        let mut p = sample();
        p.manifest.minimum_runtime_abi = 2;
        p.types_and_constants
            .constants
            .push(Constant::String("Open".into()));
        let template = &mut p.templates[0];
        template.nodes[0].kind = BuiltinNodeKind::NavigationLink;
        template.nodes[0].arguments = vec![TypedNodeValue::I64(9)];
        template.nodes[0].child_slots = vec![vec![NodeId(11)]];
        template.nodes.push(RenderNode {
            id: NodeId(11),
            kind: BuiltinNodeKind::Text,
            arguments: vec![TypedNodeValue::Constant(1)],
            child_slots: vec![],
            bindings: vec![],
            functions: vec![],
        });

        let encoded = p.encode().unwrap();
        assert_eq!(get_u16(&encoded, 4).unwrap(), 1, "container major stays 1");
        assert_eq!(get_u16(&encoded, 6).unwrap(), 0, "container minor stays 0");
        let decoded = PortableProgram::decode(&encoded).unwrap();
        assert_eq!(decoded.manifest.minimum_runtime_abi, 2);
        assert_eq!(
            decoded.templates[0].nodes[0].kind,
            BuiltinNodeKind::NavigationLink
        );
        assert_eq!(
            decoded.templates[0].nodes[0].arguments,
            vec![TypedNodeValue::I64(9)]
        );

        p.manifest.minimum_runtime_abi = 1;
        assert!(matches!(
            p.validate(),
            Err(ProgramError::InvalidPayload(
                "minimum runtime ABI is too low for render features"
            ))
        ));

        p.templates[0].nodes[1].kind = BuiltinNodeKind::Column;
        p.templates[0].nodes[1].arguments.clear();
        p.manifest.minimum_runtime_abi = 12;
        assert!(matches!(
            p.validate(),
            Err(ProgramError::InvalidPayload(
                "non-Text NavigationLink label requires minimum runtime ABI 13"
            ))
        ));
        p.manifest.minimum_runtime_abi = RICH_NAVIGATION_LINK_RUNTIME_ABI;
        let encoded = p.encode().unwrap();
        assert_eq!(get_u16(&encoded, 4).unwrap(), 1);
        assert_eq!(get_u16(&encoded, 6).unwrap(), 0);
        let decoded = PortableProgram::decode(&encoded).unwrap();
        assert_eq!(decoded.templates[0].nodes[1].kind, BuiltinNodeKind::Column);

        // Gate effects even when they are nested below an allowed label root.
        let mut nested = p.templates[0].nodes[1].clone();
        nested.id = NodeId(12);
        nested.kind = BuiltinNodeKind::Button;
        p.templates[0].nodes[1].child_slots = vec![vec![nested.id]];
        p.templates[0].nodes.push(nested);
        assert!(matches!(
            p.validate(),
            Err(ProgramError::InvalidPayload(
                "rich NavigationLink label must be noninteractive visual content"
            ))
        ));
        p.templates[0].nodes[2].kind = BuiltinNodeKind::Text;
        p.types_and_constants
            .constants
            .push(Constant::Style(StyleSpec {
                selectable: true,
                ..StyleSpec::default()
            }));
        p.templates[0].nodes[2].arguments =
            vec![TypedNodeValue::Constant(1), TypedNodeValue::Constant(2)];
        assert!(p.validate().is_err());
        p.templates[0].nodes[2].arguments.pop();
        p.templates[0].nodes[2]
            .arguments
            .push(TypedNodeValue::StyleField {
                field: 200,
                value: Box::new(TypedNodeValue::I64(1)),
            });
        assert!(p.validate().is_err());
        p.templates[0].nodes[2].arguments.pop();
        assert!(p.validate().is_ok());

        p.templates[0].nodes[0]
            .arguments
            .push(TypedNodeValue::I64(5));
        assert!(matches!(
            p.validate(),
            Err(ProgramError::InvalidPayload(
                "rich NavigationLink route arguments are not supported"
            ))
        ));
    }

    #[test]
    fn capability_descriptors_require_unique_stable_names_and_nonzero_abis() {
        let mut p = sample();
        p.capabilities = vec![
            CapabilityDescriptor {
                id: CapabilityId(1),
                stable_id: "network.fetch".into(),
                abi_version: 1,
            },
            CapabilityDescriptor {
                id: CapabilityId(2),
                stable_id: "network.fetch".into(),
                abi_version: 1,
            },
        ];
        assert!(matches!(
            p.validate(),
            Err(ProgramError::InvalidPayload(
                "duplicate stable capability ID"
            ))
        ));

        p.capabilities.truncate(1);
        p.capabilities[0].stable_id = "Network.Fetch".into();
        assert!(matches!(
            p.validate(),
            Err(ProgramError::InvalidPayload("invalid stable capability ID"))
        ));

        p.capabilities[0].stable_id = "network.fetch".into();
        p.capabilities[0].abi_version = 0;
        assert!(matches!(
            p.validate(),
            Err(ProgramError::InvalidPayload("zero capability ABI version"))
        ));
    }

    #[test]
    fn retains_optional_extension_sections() {
        let mut program = sample();
        program.extensions.push(ExtensionSection {
            kind: 77,
            payload: vec![1, 2, 3],
        });
        let encoded = program.encode().unwrap();
        let decoded = PortableProgram::decode(&encoded).unwrap();
        assert_eq!(decoded.extensions, program.extensions);
        assert_eq!(decoded.encode().unwrap(), encoded);
    }
    #[test]
    fn rejects_bad_header_table_overlap_and_digest() {
        let bytes = sample().encode().unwrap();
        let mut bad = bytes.clone();
        bad[16] = 1;
        assert!(matches!(
            PortableProgram::decode(&bad),
            Err(ProgramError::InvalidHeader(_))
        ));
        let mut bad = bytes.clone();
        bad[36] = 1;
        assert!(PortableProgram::decode(&bad).is_err());
        let mut bad = bytes;
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(matches!(
            PortableProgram::decode(&bad),
            Err(ProgramError::DigestMismatch(_))
        ));
    }
    #[test]
    fn delta_requires_consecutive_matching_base_before_commit() {
        let mut d = ProgramDelta {
            base_revision: 8,
            next_revision: 9,
            functions: Default::default(),
            templates: Default::default(),
            declarations: Default::default(),
            state_schema: Default::default(),
            resources: Default::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        assert_eq!(d.check_base(8), Ok(9));
        assert!(matches!(
            d.check_base(7),
            Err(DeltaError::BaseMismatch { .. })
        ));
        d.next_revision = 10;
        assert!(matches!(
            d.check_base(8),
            Err(DeltaError::NonConsecutive { .. })
        ));
    }

    fn sample_delta() -> ProgramDelta {
        let p = sample();
        let mut delta = ProgramDelta {
            base_revision: 20,
            next_revision: 21,
            functions: Default::default(),
            templates: Default::default(),
            declarations: Default::default(),
            state_schema: Default::default(),
            resources: Default::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        delta
            .functions
            .replace(FunctionId(1), p.functions[0].clone());
        delta
            .templates
            .replace(TemplateId(3), p.templates[0].clone());
        delta
            .declarations
            .replace(DeclarationId(8), Declaration::Function(FunctionId(1)));
        delta
            .state_schema
            .upsert
            .push(p.state_schema.slots[0].clone());
        delta.resources.replace(
            ResourceId(4),
            ResourceDescriptor {
                id: ResourceId(4),
                media_type: "text/plain".into(),
                byte_length: 1,
                sha256: [0; 32],
            },
        );
        delta.required_capabilities.insert(CapabilityId(2));
        delta
    }

    #[test]
    fn delta_carries_constant_pool_replacement_for_literal_edits() {
        // Regression: an ordinary literal edit changes only the constant
        // pool (and nothing else). between() must produce a codec-v2 delta
        // carrying the replacement pool instead of requiring a baseline.
        let base = sample();
        let mut next = base.clone();
        next.types_and_constants.constants[0] = Constant::I64(99);
        let declarations = sample_declarations();
        let delta = ProgramDelta::between(&base, &next, 3, &declarations, &declarations)
            .expect("valid diff inputs")
            .expect("constant-only edit must delta");
        assert!(delta.types_and_constants.is_some());
        let encoded = delta.encode().unwrap();
        assert_eq!(u16::from_le_bytes([encoded[4], encoded[5]]), 2);
        let decoded = ProgramDelta::decode(&encoded).unwrap();
        assert_eq!(decoded, delta);
        let candidate = decoded
            .apply_to(&base, 3, &declarations)
            .expect("delta applies");
        assert_eq!(candidate.program.encode().unwrap(), next.encode().unwrap());
        // A constant-free delta keeps the byte-identical v1 encoding.
        let mut plain = ProgramDelta {
            base_revision: 3,
            next_revision: 4,
            functions: Default::default(),
            templates: Default::default(),
            declarations: Default::default(),
            state_schema: Default::default(),
            resources: Default::default(),
            required_capabilities: BTreeSet::new(),
            types_and_constants: None,
        };
        plain
            .templates
            .replace(TemplateId(3), base.templates[0].clone());
        let plain_encoded = plain.encode().unwrap();
        assert_eq!(
            u16::from_le_bytes([plain_encoded[4], plain_encoded[5]]),
            DELTA_CODEC_VERSION
        );
        assert_eq!(ProgramDelta::decode(&plain_encoded).unwrap(), plain);
    }

    #[test]
    fn program_delta_codec_is_versioned_deterministic_and_round_trips() {
        let delta = sample_delta();
        let encoded = delta.encode().unwrap();
        assert_eq!(&encoded[..4], DELTA_MAGIC);
        assert_eq!(encoded, delta.encode().unwrap());
        assert_eq!(ProgramDelta::decode(&encoded).unwrap(), delta);
    }

    #[test]
    fn program_delta_codec_rejects_bad_versions_trailing_data_and_oversize() {
        let encoded = sample_delta().encode().unwrap();
        let mut bad = encoded.clone();
        bad[4] = 2;
        assert!(ProgramDelta::decode(&bad).is_err());
        let mut trailing = encoded;
        trailing.push(0);
        let body_len = (trailing.len() - 12) as u32;
        trailing[8..12].copy_from_slice(&body_len.to_le_bytes());
        assert!(matches!(
            ProgramDelta::decode(&trailing),
            Err(ProgramError::InvalidPayload("trailing payload bytes"))
        ));
        assert!(matches!(
            ProgramDelta::decode(&vec![0; MAX_DELTA_BYTES + 1]),
            Err(ProgramError::LimitExceeded("delta size"))
        ));
    }

    #[test]
    fn program_delta_codec_validates_sequence_and_state_schema_structure() {
        let mut delta = sample_delta();
        delta.next_revision += 1;
        assert!(matches!(
            delta.encode(),
            Err(ProgramError::InvalidPayload("delta revision sequence"))
        ));
        let mut delta = sample_delta();
        delta.state_schema.remove.push(StateId(2));
        assert!(matches!(
            delta.encode(),
            Err(ProgramError::InvalidPayload(
                "delta state schema upsert/remove overlap"
            ))
        ));
        let mut delta = sample_delta();
        delta.functions.replace(
            FunctionId(1),
            FunctionBody {
                id: FunctionId(99),
                registers: vec![],
                instructions: vec![],
            },
        );
        assert!(matches!(
            delta.encode(),
            Err(ProgramError::InvalidPayload("delta function key mismatch"))
        ));
    }

    #[test]
    fn apply_delta_returns_complete_candidate_without_mutating_base() {
        let mut base = sample();
        base.capabilities.push(CapabilityDescriptor {
            id: CapabilityId(2),
            stable_id: "network.fetch".into(),
            abi_version: 1,
        });
        let base_before = base.clone();
        let declarations = BTreeMap::new();
        let candidate = sample_delta()
            .apply_to(&base, 20, &declarations)
            .expect("valid candidate");
        assert_eq!(candidate.revision, 21);
        assert_eq!(candidate.program.functions.len(), 1);
        assert_eq!(candidate.program.templates.len(), 1);
        assert_eq!(candidate.program.resources.len(), 1);
        assert_eq!(
            candidate.declarations.get(&DeclarationId(8)),
            Some(&Declaration::Function(FunctionId(1)))
        );
        assert_eq!(base, base_before);
    }

    #[test]
    fn apply_delta_rejects_base_mismatch_and_invalid_candidate_atomically() {
        let mut base = sample();
        base.capabilities.push(CapabilityDescriptor {
            id: CapabilityId(2),
            stable_id: "network.fetch".into(),
            abi_version: 1,
        });
        let declarations = BTreeMap::new();
        assert!(matches!(
            sample_delta().apply_to(&base, 19, &declarations),
            Err(DeltaApplyError::Sequence(DeltaError::BaseMismatch { .. }))
        ));

        let mut delta = sample_delta();
        delta.state_schema.upsert[0]
            .dependencies
            .push(BindingId(999));
        let before = base.clone();
        assert!(matches!(
            delta.apply_to(&base, 20, &declarations),
            Err(DeltaApplyError::Program(ProgramError::InvalidPayload(
                "state slot references unknown binding"
            )))
        ));
        assert_eq!(base, before);

        let mut delta = sample_delta();
        delta.required_capabilities.insert(CapabilityId(99));
        assert!(matches!(
            delta.apply_to(&base, 20, &declarations),
            Err(DeltaApplyError::Program(ProgramError::InvalidPayload(
                "delta requires unavailable capability"
            )))
        ));
        assert_eq!(base, before);
    }

    #[test]
    fn bounded_deterministic_nxb_mutation_corpus_never_panics_or_returns_unverified_programs() {
        fn exercise(bytes: &[u8]) {
            if let Ok(program) = PortableProgram::decode(bytes) {
                program.validate().expect("decoded program must validate");
                let canonical = program.encode().expect("validated program must encode");
                assert_eq!(PortableProgram::decode(&canonical), Ok(program));
            }
        }

        let seed = sample().encode().expect("sample program encodes");
        // Every truncation and three deterministic single-byte mutations of
        // every byte exercise section boundaries, hashes, and payload parsing.
        for length in 0..seed.len() {
            exercise(&seed[..length]);
        }
        for index in 0..seed.len() {
            for mask in [0x01, 0x80, 0xff] {
                let mut mutated = seed.clone();
                mutated[index] ^= mask;
                exercise(&mutated);
            }
        }

        // A fixed xorshift stream adds bounded arbitrary inputs while keeping
        // this regression gate reproducible and cheap enough for CI.
        let mut state = 0x7a31_9d2bu32;
        for round in 0..128usize {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let length = (state as usize) % 512;
            let mut input = Vec::with_capacity(length);
            for _ in 0..length {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                input.push((state as u8).wrapping_add(round as u8));
            }
            exercise(&input);
        }
    }

    fn image_program(media_type: &str, byte_length: u64) -> PortableProgram {
        let mut program = sample();
        program.manifest.minimum_runtime_abi = 4;
        program
            .types_and_constants
            .constants
            .push(Constant::String("resource-9".into()));
        program
            .types_and_constants
            .constants
            .push(Constant::String("description".into()));
        let node = &mut program.templates[0].nodes[0];
        node.kind = BuiltinNodeKind::Image;
        node.arguments = vec![
            TypedNodeValue::Constant(1),
            TypedNodeValue::Bool(true),
            TypedNodeValue::Constant(2),
        ];
        program.resources.push(ResourceDescriptor {
            id: ResourceId(9),
            media_type: media_type.into(),
            byte_length,
            sha256: [9; 32],
        });
        program
    }

    #[test]
    fn image_descriptors_accept_png_jpeg_and_webp_and_reject_other_rasters() {
        for media_type in [
            IMAGE_PNG_MEDIA_TYPE,
            IMAGE_JPEG_MEDIA_TYPE,
            IMAGE_WEBP_MEDIA_TYPE,
        ] {
            let program = image_program(media_type, 128);
            assert_eq!(program.validate(), Ok(()), "{media_type}");
            let encoded = program.encode().expect("image program encodes");
            let decoded = PortableProgram::decode(&encoded).expect("image program decodes");
            assert_eq!(decoded.resources, program.resources);
            assert_eq!(decoded.encode().expect("decoded re-encodes"), encoded);
        }
        for media_type in ["image/gif", "image/svg+xml", "application/octet-stream"] {
            assert!(
                image_program(media_type, 128).validate().is_err(),
                "{media_type} must not satisfy an Image node"
            );
        }
        assert!(image_program(IMAGE_PNG_MEDIA_TYPE, 0).validate().is_err());
        assert!(
            image_program(IMAGE_JPEG_MEDIA_TYPE, MAX_IMAGE_RESOURCE_BYTES + 1)
                .validate()
                .is_err()
        );
    }

    #[test]
    fn content_catalog_descriptors_are_bounded_and_fail_closed_on_bad_media() {
        for media_type in [STRING_CATALOG_MEDIA_TYPE, THEME_CATALOG_MEDIA_TYPE] {
            let mut program = sample();
            program.resources.push(ResourceDescriptor {
                id: ResourceId(11),
                media_type: media_type.into(),
                byte_length: MAX_CONTENT_CATALOG_BYTES,
                sha256: [11; 32],
            });
            assert_eq!(program.validate(), Ok(()), "{media_type} at cap");
            program.resources[0].byte_length = MAX_CONTENT_CATALOG_BYTES + 1;
            assert!(program.validate().is_err(), "{media_type} over cap");
            program.resources[0].byte_length = 0;
            assert!(program.validate().is_err(), "{media_type} empty");
        }
        // Legacy generic descriptors remain opaque and valid when non-empty.
        let mut program = sample();
        program.resources.push(ResourceDescriptor {
            id: ResourceId(12),
            media_type: "application/octet-stream".into(),
            byte_length: 3,
            sha256: [12; 32],
        });
        assert_eq!(program.validate(), Ok(()));

        for bad in ["", "IMAGE/PNG", "image png", "image/png;evil", "no-slash"] {
            let mut program = sample();
            program.resources.push(ResourceDescriptor {
                id: ResourceId(13),
                media_type: bad.into(),
                byte_length: 3,
                sha256: [13; 32],
            });
            assert!(program.validate().is_err(), "{bad:?} rejected");
        }
        let mut duplicate = sample();
        for _ in 0..2 {
            duplicate.resources.push(ResourceDescriptor {
                id: ResourceId(14),
                media_type: STRING_CATALOG_MEDIA_TYPE.into(),
                byte_length: 3,
                sha256: [14; 32],
            });
        }
        assert!(duplicate.validate().is_err(), "duplicate resource id");
    }

    #[test]
    fn content_only_delta_changes_only_the_catalog_descriptor_atomically() {
        let mut base = sample();
        base.resources.push(ResourceDescriptor {
            id: ResourceId(21),
            media_type: STRING_CATALOG_MEDIA_TYPE.into(),
            byte_length: 40,
            sha256: [21; 32],
        });
        let mut next = base.clone();
        next.resources[0].byte_length = 41;
        next.resources[0].sha256 = [22; 32];
        let declarations = sample_declarations();
        let base_before = base.clone();
        let delta = ProgramDelta::between(&base, &next, 7, &declarations, &declarations)
            .expect("content-only diff is valid")
            .expect("content-only diff is delta-representable");
        let candidate = delta
            .apply_to(&base, 7, &declarations)
            .expect("content-only candidate applies");
        assert_eq!(candidate.program.encode().unwrap(), next.encode().unwrap());
        assert_eq!(candidate.program.templates, base.templates);
        assert_eq!(candidate.program.functions, base.functions);
        assert_eq!(base, base_before, "base is never mutated by a candidate");

        // An oversized catalog in the next program fails closed at diff time
        // and leaves the base program usable as last-known-good.
        let mut oversized = base.clone();
        oversized.resources[0].byte_length = MAX_CONTENT_CATALOG_BYTES + 1;
        assert!(ProgramDelta::between(&base, &oversized, 7, &declarations, &declarations).is_err());
        assert_eq!(base, base_before);
    }
}
