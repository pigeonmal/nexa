//! Narrow portable lowering from typed Nexa IR to `.nxb` program v1.

use std::collections::{BTreeMap, BTreeSet};

use nexa_bytecode::{
    CapabilityId, Constant, FunctionBody, FunctionId, Instruction, Register, RegisterType, StateId,
};
use nexa_diagnostics::CompileError;
#[path = "portable_widgets.rs"]
mod portable_widgets;
use nexa_ir::{
    Action, Alignment, ArithmeticOp, BinaryOp, ButtonShape, ButtonSize, ButtonStyle, ColorValue,
    Component, Expr, FontWeight, Function, HorizontalArrangement, IconSource, ImageScale,
    ImageSource, InterpolatedPart, LayoutKind, ListAxis, ListPlan, MemberKind, Module,
    NavigationCommand, NavigationPresentation, NavigationTitleAlignment, NavigationTitleMode, Node,
    NodeKind, NumberExpression, NumericType, PermissionOpKind, PropertyValue, Screen,
    TaskExecutor, TextAlignment, TextStyle, TimeMethod, Type, ViewEffects, ViewStyle,
    ui_semantics::component_contract,
};
use nexa_program::{
    BindingDescriptor, BindingId, BindingMode, BuiltinNodeKind, CapabilityDescriptor, Declaration,
    DeclarationId, EnumVariant, ExtractionStep, FAST_LIST_EXTENDED_RUNTIME_ABI,
    MAX_CONTENT_CATALOG_BYTES, MAX_POOL_ENTRIES, Manifest, NodeId, PortableProgram,
    RICH_NAVIGATION_LINK_RUNTIME_ABI, RenderNode, RenderTemplate, ResourceDescriptor, ResourceId,
    StateSchema, StateSlot, StyleButtonShape, StyleColor, StyleShadow, StyleSpec, TemplateId,
    TypeDescriptor, TypeField, TypeFingerprint, TypeKind, TypedNodeValue, TypesAndConstants,
    UNIVERSAL_OTA_RUNTIME_ABI, navigation_link,
    route_handoff::{RouteCatalogV1, RouteParameterV1, RouteScreenV1},
    style_fields,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PortableUnsupportedConstruct {
    pub path: String,
    pub construct: String,
    pub reason: String,
}

#[derive(Debug)]
pub enum PortableCompileError {
    Source(CompileError),
    Unsupported(PortableUnsupportedConstruct),
    InvalidProgram(String),
}

impl std::fmt::Display for PortableCompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Source(error) => write!(f, "{error}"),
            Self::Unsupported(item) => write!(
                f,
                "{}: unsupported {}: {}",
                item.path, item.construct, item.reason
            ),
            Self::InvalidProgram(message) => {
                write!(f, "portable program validation failed: {message}")
            }
        }
    }
}
impl std::error::Error for PortableCompileError {}

/// A portable program plus the development-only declaration identities needed
/// to diff successive compiler results. The registry is deliberately excluded
/// from `.nxb`; production program bytes stay independent of source names.
#[derive(Clone, Debug, PartialEq)]
pub struct PortableCompilation {
    pub program: PortableProgram,
    pub declarations: BTreeMap<DeclarationId, Declaration>,
}

/// Metadata for a packaged `Image(asset: ...)` used by the portable renderer.
/// Bytes remain with the build/OTA layer; the compiler includes only the
/// descriptor in `.nxb` and binds the render node to its stable resource ID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PortableImageResource {
    pub byte_length: u64,
    pub sha256: [u8; 32],
}

/// Which bounded JSON content catalog a [`PortableContentResource`] is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PortableContentKind {
    Strings,
    Theme,
}

impl PortableContentKind {
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Strings => nexa_program::STRING_CATALOG_MEDIA_TYPE,
            Self::Theme => nexa_program::THEME_CATALOG_MEDIA_TYPE,
        }
    }
}

/// Metadata for a packaged content catalog (translations/theme tokens).
/// Bytes remain with the build/OTA layer; the compiler includes only the
/// descriptor in `.nxb` section 7, exactly like images. Content catalogs are
/// intentionally allowed to be unreferenced by render nodes: template-level
/// consumption is a separate seam, while descriptor + NXRS plumbing lets a
/// content-only candidate install/resolve/roll back per artifact today.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PortableContentResource {
    pub kind: PortableContentKind,
    pub byte_length: u64,
    pub sha256: [u8; 32],
}

/// Section-2 type registry for the portable subset.
///
/// Primitive descriptors keep their historical IDs (1 String, 2 Bool,
/// 3 Int32, 4 Int64, 5 Float64). User records and enums receive stable IDs
/// from 6 upward in sorted-name order, and list descriptors are allocated
/// on demand. Allocation order is fully determined by the module, so
/// compiled programs are deterministic. Enum cases may declare one typed
/// payload (`EnumDecl.case_payloads`, parallel to the cases); payload-less
/// cases keep `payload_type: None` in their descriptor.
struct PortableTypes {
    descriptors: Vec<TypeDescriptor>,
    struct_ids: BTreeMap<String, u32>,
    struct_fields: BTreeMap<u32, Vec<(String, Type)>>,
    enum_ids: BTreeMap<String, u32>,
    enum_cases: BTreeMap<u32, Vec<String>>,
    /// Declared payload type per case (parallel to `enum_cases`); `None`
    /// for payload-less variants.
    enum_payloads: BTreeMap<u32, Vec<Option<Type>>>,
    list_ids: BTreeMap<u32, u32>,
    /// ABI 8 synthetic pair-record descriptors keyed by
    /// `(key_type_id, value_type_id)`; the pair record's fields are named
    /// `key`/`value` and map values are lists of these records.
    pair_ids: BTreeMap<(u32, u32), u32>,
    /// ABI 8 set/map descriptor caches by element / key-value descriptor.
    set_ids: BTreeMap<u32, u32>,
    map_ids: BTreeMap<(u32, u32), u32>,
    /// ABI 9 synthetic triple-record descriptors keyed by field types.
    triple_ids: BTreeMap<(u32, u32, u32), u32>,
    /// ABI 9 synthetic result-enum descriptors keyed by (ok, err) types.
    result_ids: BTreeMap<(u32, u32), u32>,
    task_handle_id: Option<u32>,
    /// ABI 11 Bytes descriptor (wire kind tag 6).
    bytes_id: Option<u32>,
    /// ABI 12 RegexMatch/Range synthetic record descriptors.
    regex_match_id: Option<u32>,
    regex_range_id: Option<u32>,
    /// ComponentRef handle descriptor (one synthetic record shape).
    component_ref_id: Option<u32>,
    icon_id: Option<u32>,
    network_response_id: Option<u32>,
    plugin_handle_id: Option<u32>,
    /// `ComponentRefError<Failure>` enum descriptors keyed by failure
    /// descriptor ID (0 = payload-less failure).
    component_ref_error_ids: BTreeMap<u32, u32>,
    /// Plugin error enum descriptors synthesized from typed catch arms,
    /// keyed by namespace/type/arm signature.
    plugin_error_ids: BTreeMap<String, u32>,
    /// Synthetic record descriptors keyed by (field name, type ID) lists.
    synthetic_record_ids: BTreeMap<Vec<(String, u32)>, u32>,
    /// ABI 10 managed-heap class descriptors keyed by class name, plus
    /// their declared (name, IR type) fields for member lowering.
    class_ids: BTreeMap<String, u32>,
    class_fields: BTreeMap<u32, Vec<(String, Type)>>,
    /// Stored-property initializer expressions per class (from the
    /// semantic class_initializers attached to each method), keyed by
    /// class name, in field declaration order.
    class_initializers: BTreeMap<String, Vec<nexa_ir::FunctionLocal>>,
    next_id: u32,
}

impl PortableTypes {
    fn build(module: &Module) -> Result<Self, PortableCompileError> {
        let mut types = Self {
            descriptors: primitive_type_descriptors(),
            struct_ids: BTreeMap::new(),
            struct_fields: BTreeMap::new(),
            enum_ids: BTreeMap::new(),
            enum_cases: BTreeMap::new(),
            enum_payloads: BTreeMap::new(),
            list_ids: BTreeMap::new(),
            pair_ids: BTreeMap::new(),
            set_ids: BTreeMap::new(),
            map_ids: BTreeMap::new(),
            triple_ids: BTreeMap::new(),
            result_ids: BTreeMap::new(),
            task_handle_id: None,
            bytes_id: None,
            regex_match_id: None,
            regex_range_id: None,
            component_ref_id: None,
            icon_id: None,
            network_response_id: None,
            plugin_handle_id: None,
            component_ref_error_ids: BTreeMap::new(),
            plugin_error_ids: BTreeMap::new(),
            synthetic_record_ids: BTreeMap::new(),
            class_ids: BTreeMap::new(),
            class_fields: BTreeMap::new(),
            class_initializers: BTreeMap::new(),
            next_id: 6,
        };
        for function in &module.functions {
            if let Some(Type::Class { name, .. }) = &function.receiver
                && !function.class_initializers.is_empty()
            {
                types
                    .class_initializers
                    .entry(name.clone())
                    .or_insert_with(|| function.class_initializers.clone());
            }
        }
        let mut names = BTreeSet::new();
        for decl in &module.structs {
            if !names.insert(decl.name.as_str()) {
                return Err(unsupported(
                    "module",
                    "record declaration",
                    &format!("duplicate type name `{}`", decl.name),
                ));
            }
            let field_names: BTreeSet<_> = decl.fields.iter().map(|f| f.name.as_str()).collect();
            if field_names.len() != decl.fields.len() {
                return Err(unsupported(
                    &format!("struct `{}`", decl.name),
                    "record field",
                    "duplicate field name",
                ));
            }
        }
        for decl in &module.enums {
            if !names.insert(decl.name.as_str()) {
                return Err(unsupported(
                    "module",
                    "enum declaration",
                    &format!("duplicate type name `{}`", decl.name),
                ));
            }
            if decl.cases.is_empty() {
                return Err(unsupported(
                    &format!("enum `{}`", decl.name),
                    "enum cases",
                    "enum must declare at least one case",
                ));
            }
            let case_names: BTreeSet<_> = decl.cases.iter().map(String::as_str).collect();
            if case_names.len() != decl.cases.len() {
                return Err(unsupported(
                    &format!("enum `{}`", decl.name),
                    "enum cases",
                    "duplicate case name",
                ));
            }
        }
        let mut structs: Vec<_> = module.structs.iter().collect();
        structs.sort_by(|a, b| a.name.cmp(&b.name));
        for decl in &structs {
            let id = types.next_id;
            types.next_id += 1;
            types.struct_ids.insert(decl.name.clone(), id);
            types.struct_fields.insert(
                id,
                decl.fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.clone()))
                    .collect(),
            );
        }
        let mut enums: Vec<_> = module.enums.iter().collect();
        enums.sort_by(|a, b| a.name.cmp(&b.name));
        for decl in &enums {
            let id = types.next_id;
            types.next_id += 1;
            types.enum_ids.insert(decl.name.clone(), id);
            types.enum_cases.insert(id, decl.cases.clone());
            let payloads = if decl.case_payloads.is_empty() {
                vec![None; decl.cases.len()]
            } else if decl.case_payloads.len() == decl.cases.len() {
                decl.case_payloads.clone()
            } else {
                return Err(unsupported(
                    &format!("enum `{}`", decl.name),
                    "enum case payloads",
                    "payload declarations must include exactly one entry per case",
                ));
            };
            types.enum_payloads.insert(id, payloads);
        }
        // Materialize record/enum descriptors now that every nominal ID is
        // allocated, so list descriptors allocated below never reuse them.
        let mut materialized: Vec<TypeDescriptor> = Vec::new();
        for decl in &structs {
            let id = types.struct_ids[&decl.name];
            let mut fields = Vec::with_capacity(decl.fields.len());
            for field in &decl.fields {
                let type_id = types.descriptor_id(&field.ty).ok_or_else(|| {
                    unsupported(
                        &format!("struct `{}`", decl.name),
                        "record field type",
                        &format!(
                            "field `{}` type is outside the portable subset (Bool, String, Int32, Int64, Float64, Array, records, and enums are supported)",
                            field.name
                        ),
                    )
                })?;
                fields.push(TypeField {
                    name: field.name.clone(),
                    type_id,
                });
            }
            materialized.push(TypeDescriptor {
                id,
                kind: TypeKind::Record(fields),
            });
        }
        for decl in &enums {
            let id = types.enum_ids[&decl.name];
            let payloads = types.enum_payloads.get(&id).cloned().unwrap_or_default();
            let mut variants = Vec::with_capacity(decl.cases.len());
            for (case_name, payload_ty) in decl.cases.iter().zip(payloads.iter()) {
                let payload_type = match payload_ty {
                    None => None,
                    Some(ty) => Some(types.descriptor_id(ty).ok_or_else(|| {
                        unsupported(
                            &format!("enum `{}`", decl.name),
                            "enum case payload type",
                            &format!(
                                "case `{case_name}` payload type is outside the portable subset (Bool, String, Int32, Int64, Float64, Array, records, and enums are supported)"
                            ),
                        )
                    })?),
                };
                variants.push(EnumVariant {
                    name: case_name.clone(),
                    payload_type,
                });
            }
            materialized.push(TypeDescriptor {
                id,
                kind: TypeKind::Enum(variants),
            });
        }
        materialized.sort_by_key(|d| d.id);
        types.descriptors.extend(materialized);
        Ok(types)
    }

    /// Descriptor ID for a source type, allocating list descriptors on
    /// demand. `None` means the type is outside the portable subset.
    fn descriptor_id(&mut self, ty: &Type) -> Option<u32> {
        match ty {
            Type::String => Some(1),
            Type::Bool => Some(2),
            // ABI 11 narrow numerics ride canonical descriptors:
            // Int8/Int16 sign-extend into I32, UInt8/16/32 zero-extend
            // into I64, UInt64 rides I64 bit patterns, Float32 rounds
            // into F64. Wrap opcodes at producers keep every narrow
            // value in range (see `wrap_numeric_value`).
            Type::Numeric(NumericType::Int8 | NumericType::Int16 | NumericType::Int32) => Some(3),
            Type::Numeric(
                NumericType::Int64
                | NumericType::UInt8
                | NumericType::UInt16
                | NumericType::UInt32
                | NumericType::UInt64,
            ) => Some(4),
            Type::Numeric(NumericType::Float32 | NumericType::Float64) => Some(5),
            Type::Struct { name, fields } => {
                if let Some(id) = self.struct_ids.get(name).copied() {
                    return Some(id);
                }
                let mut resolved_fields = Vec::with_capacity(fields.len());
                for (fname, fty) in fields {
                    resolved_fields.push((fname.clone(), self.descriptor_id(fty)?));
                }
                let id = self.synthetic_record(&resolved_fields);
                self.struct_ids.insert(name.clone(), id);
                self.struct_fields.insert(id, fields.clone());
                Some(id)
            }
            Type::Enum(name) => self
                .enum_ids
                .get(name)
                .copied()
                .or_else(|| self.ensure_builtin_enum(name)),
            Type::Icon => Some(self.icon_descriptor()),
            Type::NetworkResponse => Some(self.network_response_descriptor()),
            Type::Signal(inner) => self.descriptor_id(inner),
            Type::TypeParam(_) => Some(1),
            Type::Array(element) => {
                let element_id = self.descriptor_id(element)?;
                if let Some(existing) = self.list_ids.get(&element_id) {
                    return Some(*existing);
                }
                let id = self.next_id;
                self.next_id += 1;
                self.list_ids.insert(element_id, id);
                self.descriptors.push(TypeDescriptor {
                    id,
                    kind: TypeKind::List(element_id),
                });
                Some(id)
            }
            // ABI 8: task handles, sets, maps, and pairs allocate
            // dedicated descriptors (wire tags 11/12/13 and a synthetic
            // pair record). Their register representations are I64
            // tokens / lists / lists of pair records respectively.
            Type::TaskHandle => Some(self.task_handle_descriptor()),
            Type::Bytes => Some(self.bytes_descriptor()),
            // ABI 12: Regex values ride String registers (the
            // pattern, flags already encoded as `(?ims)` by the
            // parser); matches are synthetic records.
            Type::Plugin { namespace, name } if namespace == "Regex" => match name.as_str() {
                "Regex" => Some(1),
                "RegexMatch" => Some(self.regex_match_descriptor()),
                "Range" => Some(self.regex_range_descriptor()),
                _ => Some(self.plugin_handle_descriptor()),
            },
            Type::Plugin { name, .. } => self.enum_ids.get(name).copied().or(Some(4)),
            Type::ComponentRef { .. } => Some(self.component_ref_descriptor()),
            Type::ComponentRefError(inner) => {
                let failure_id = if **inner == Type::Void {
                    0
                } else if let Type::Plugin { namespace, name } = inner.as_ref() {
                    // Plugin failure enums imported into the module
                    // resolve to their declared enum descriptor; other
                    // plugin types get one cached synthetic descriptor
                    // (the host contract for variant indexes is the
                    // IDL declaration order, which portable hosts
                    // construct against the program's type section).
                    match self.enum_ids.get(name).copied() {
                        Some(id) => id,
                        None => self.plugin_type_placeholder(namespace, name),
                    }
                } else {
                    self.descriptor_id(inner)?
                };
                Some(self.component_ref_error_descriptor(failure_id))
            }
            Type::Optional(inner) => {
                let inner_id = self.descriptor_id(inner)?;
                self.optional_descriptor(inner_id)
            }
            Type::Set(element) => {
                let element_id = self.descriptor_id(element)?;
                if let Some(existing) = self.set_ids.get(&element_id) {
                    return Some(*existing);
                }
                let id = self.next_id;
                self.next_id += 1;
                self.set_ids.insert(element_id, id);
                self.descriptors.push(TypeDescriptor {
                    id,
                    kind: TypeKind::Set(element_id),
                });
                Some(id)
            }
            Type::Map(key, value) => {
                let key_id = self.descriptor_id(key)?;
                let value_id = self.descriptor_id(value)?;
                if let Some(existing) = self.map_ids.get(&(key_id, value_id)) {
                    return Some(*existing);
                }
                let pair_id = self.pair_descriptor(key_id, value_id);
                let id = self.next_id;
                self.next_id += 1;
                self.map_ids.insert((key_id, value_id), id);
                self.descriptors.push(TypeDescriptor {
                    id,
                    kind: TypeKind::Map {
                        key: key_id,
                        value: value_id,
                        pair: pair_id,
                    },
                });
                Some(id)
            }
            Type::Pair(first, second) => {
                let first_id = self.descriptor_id(first)?;
                let second_id = self.descriptor_id(second)?;
                Some(self.pair_descriptor(first_id, second_id))
            }
            Type::Triple(first, second, third) => {
                let first_id = self.descriptor_id(first)?;
                let second_id = self.descriptor_id(second)?;
                let third_id = self.descriptor_id(third)?;
                Some(self.triple_descriptor(first_id, second_id, third_id))
            }
            Type::Result(ok, err) => {
                let ok_id = if **ok == Type::Void {
                    self.synthetic_record(&[])
                } else {
                    self.descriptor_id(ok)?
                };
                let err_id = self.descriptor_id(err)?;
                Some(self.result_descriptor(ok_id, err_id))
            }
            // ABI 10: user classes allocate managed-heap descriptors.
            // The ID is reserved before field types resolve so a
            // self-referential field type terminates on the cache.
            Type::Class { name, fields, .. } => {
                if let Some(existing) = self.class_ids.get(name) {
                    return Some(*existing);
                }
                let id = self.next_id;
                self.next_id += 1;
                self.class_ids.insert(name.clone(), id);
                self.class_fields.insert(id, fields.clone());
                let mut declared = Vec::with_capacity(fields.len());
                for (field_name, field_ty) in fields {
                    let field_id = self.descriptor_id(field_ty)?;
                    declared.push(TypeField {
                        name: field_name.clone(),
                        type_id: field_id,
                    });
                }
                self.descriptors.push(TypeDescriptor {
                    id,
                    kind: TypeKind::Class(declared),
                });
                Some(id)
            }
            _ => None,
        }
    }

    fn regex_range_descriptor(&mut self) -> u32 {
        if let Some(id) = self.regex_range_id {
            return id;
        }
        let fields = vec![
            ("lowerBound".to_owned(), 4u32),
            ("upperBound".to_owned(), 4u32),
        ];
        let id = self.synthetic_record(&fields);
        self.regex_range_id = Some(id);
        id
    }

    fn regex_match_descriptor(&mut self) -> u32 {
        if let Some(id) = self.regex_match_id {
            return id;
        }
        let range_id = self.regex_range_descriptor();
        let groups_id = self
            .descriptor_id(&Type::Array(Box::new(Type::Optional(Box::new(
                Type::String,
            )))))
            .expect("regex groups descriptor");
        let fields = vec![
            ("value".to_owned(), 1u32),
            ("range".to_owned(), range_id),
            ("groups".to_owned(), groups_id),
        ];
        let id = self.synthetic_record(&fields);
        self.regex_match_id = Some(id);
        id
    }

    fn bytes_descriptor(&mut self) -> u32 {
        if let Some(id) = self.bytes_id {
            return id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.bytes_id = Some(id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Bytes,
        });
        id
    }

    fn task_handle_descriptor(&mut self) -> u32 {
        if let Some(id) = self.task_handle_id {
            return id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.task_handle_id = Some(id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::TaskHandle,
        });
        id
    }

    /// ComponentRef handle descriptor: a synthetic one-field record
    /// (`handle: Int64`). Values ride I64 registers as stable tokens
    /// derived from the creation identity (see `component_ref_token`);
    /// 0 is reserved for "no handle". This representation is
    /// heap-independent: it does not require 1B's managed-heap object
    /// store, and a future heap-backed handle can migrate the token
    /// space without changing call sites.
    fn component_ref_descriptor(&mut self) -> u32 {
        if let Some(id) = self.component_ref_id {
            return id;
        }
        let fields = vec![("handle".to_owned(), 4u32)];
        let id = self.synthetic_record(&fields);
        self.component_ref_id = Some(id);
        id
    }

    fn plugin_handle_descriptor(&mut self) -> u32 {
        if let Some(id) = self.plugin_handle_id {
            return id;
        }
        let fields = vec![("pluginHandle".to_owned(), 4u32)];
        let id = self.synthetic_record(&fields);
        self.plugin_handle_id = Some(id);
        id
    }

    fn icon_descriptor(&mut self) -> u32 {
        if let Some(id) = self.icon_id {
            return id;
        }
        let fields = vec![
            ("kind".to_owned(), 1u32),
            ("set".to_owned(), 1u32),
            ("name".to_owned(), 1u32),
            ("color".to_owned(), 1u32),
            ("size".to_owned(), 5u32),
        ];
        let id = self.synthetic_record(&fields);
        self.icon_id = Some(id);
        id
    }

    fn network_response_descriptor(&mut self) -> u32 {
        if let Some(id) = self.network_response_id {
            return id;
        }
        let headers_id = self
            .descriptor_id(&Type::Map(Box::new(Type::String), Box::new(Type::String)))
            .expect("NetworkResponse headers map descriptor");
        let fields = vec![
            ("statusCode".to_owned(), 3u32),
            ("body".to_owned(), 1u32),
            ("headers".to_owned(), headers_id),
        ];
        let id = self.synthetic_record(&fields);
        self.network_response_id = Some(id);
        id
    }

    fn ensure_builtin_enum(&mut self, name: &str) -> Option<u32> {
        if let Some(&id) = self.enum_ids.get(name) {
            return Some(id);
        }
        let cases: Vec<String> = match name {
            "PermissionStatus" => vec![
                "granted",
                "limited",
                "provisional",
                "denied",
                "permanentlyDenied",
                "restricted",
                "notDetermined",
            ],
            "Permission" => vec![
                "Camera",
                "Microphone",
                "Photos",
                "Location",
                "Notifications",
                "Contacts",
                "Calendar",
                "Bluetooth",
                "Motion",
            ],
            "JsonError" => vec![
                "invalidJson",
                "typeMismatch",
                "missingField",
                "invalidValue",
            ],
            _ => return None,
        }
        .into_iter()
        .map(str::to_owned)
        .collect();
        let id = self.next_id;
        self.next_id += 1;
        let variants = cases
            .iter()
            .map(|c| EnumVariant {
                name: c.clone(),
                payload_type: None,
            })
            .collect();
        self.enum_ids.insert(name.to_owned(), id);
        self.enum_cases.insert(id, cases.clone());
        self.enum_payloads.insert(id, vec![None; cases.len()]);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Enum(variants),
        });
        Some(id)
    }

    /// `ComponentRefError<Failure>` enum descriptor: variant 0
    /// `notAttached` (no payload), variant 1 `failure` (payload is the
    /// failure descriptor, payload-less for `Void` failures).
    fn component_ref_error_descriptor(&mut self, failure_id: u32) -> u32 {
        if let Some(id) = self.component_ref_error_ids.get(&failure_id) {
            return *id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.component_ref_error_ids.insert(failure_id, id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Enum(vec![
                nexa_program::EnumVariant {
                    name: "notAttached".to_owned(),
                    payload_type: None,
                },
                nexa_program::EnumVariant {
                    name: "failure".to_owned(),
                    payload_type: if failure_id == 0 {
                        None
                    } else {
                        Some(failure_id)
                    },
                },
            ]),
        });
        id
    }

    /// Synthetic record descriptor for `(field name, type ID)` lists,
    /// allocated once per distinct shape.
    fn synthetic_record(&mut self, fields: &[(String, u32)]) -> u32 {
        let key: Vec<(String, u32)> = fields.to_vec();
        if let Some(id) = self.synthetic_record_ids.get(&key) {
            return *id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.synthetic_record_ids.insert(key, id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Record(
                fields
                    .iter()
                    .map(|(name, type_id)| TypeField {
                        name: name.clone(),
                        type_id: *type_id,
                    })
                    .collect(),
            ),
        });
        id
    }

    /// Plugin error enum descriptor synthesized from typed catch arms:
    /// variants in arm order, each payload the arm's parameter record
    /// (payload-less when the arm binds no parameters). Cached per
    /// namespace/type/arm signature so every handler for one logical
    /// error type shares one descriptor ID; hosts delivering typed
    /// failures construct enum values against this descriptor (variant
    /// names and field order are the contract).
    fn plugin_error_descriptor(
        &mut self,
        namespace: &str,
        error_type: &str,
        arms: &[(String, Vec<(String, Type)>)],
    ) -> Option<u32> {
        let mut resolved: Vec<(String, Option<u32>)> = Vec::with_capacity(arms.len());
        for (variant, parameters) in arms {
            if parameters.is_empty() {
                resolved.push((variant.clone(), None));
                continue;
            }
            let mut fields = Vec::with_capacity(parameters.len());
            for (name, ty) in parameters {
                fields.push((name.clone(), self.descriptor_id(ty)?));
            }
            resolved.push((variant.clone(), Some(self.synthetic_record(&fields))));
        }
        let mut key = format!("{namespace}.{error_type}");
        for (variant, payload) in &resolved {
            key.push_str(&format!("|{variant}:{payload:?}"));
        }
        if let Some(id) = self.plugin_error_ids.get(&key) {
            return Some(*id);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.plugin_error_ids.insert(key, id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Enum(
                resolved
                    .into_iter()
                    .map(|(name, payload_type)| nexa_program::EnumVariant { name, payload_type })
                    .collect(),
            ),
        });
        Some(id)
    }

    /// Cached synthetic descriptor for a plugin type with no module
    /// enum declaration (single placeholder variant; see the
    /// `ComponentRefError` resolution note in `descriptor_id`).
    fn plugin_type_placeholder(&mut self, namespace: &str, name: &str) -> u32 {
        let key = format!("plugin-type::{namespace}.{name}");
        if let Some(id) = self.plugin_error_ids.get(&key) {
            return *id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.plugin_error_ids.insert(key, id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Enum(vec![nexa_program::EnumVariant {
                name: "unknown".to_owned(),
                payload_type: None,
            }]),
        });
        id
    }

    fn optional_descriptor(&mut self, inner_id: u32) -> Option<u32> {
        let existing = self
            .descriptors
            .iter()
            .find(|descriptor| descriptor.kind == TypeKind::Optional(inner_id))
            .map(|descriptor| descriptor.id);
        if let Some(id) = existing {
            return Some(id);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Optional(inner_id),
        });
        Some(id)
    }

    /// Synthetic pair-record descriptor for map entries and `Pair`
    /// values: fields `key` then `value`.
    fn pair_descriptor(&mut self, key_id: u32, value_id: u32) -> u32 {
        if let Some(existing) = self.pair_ids.get(&(key_id, value_id)) {
            return *existing;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.pair_ids.insert((key_id, value_id), id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Record(vec![
                TypeField {
                    name: "key".to_owned(),
                    type_id: key_id,
                },
                TypeField {
                    name: "value".to_owned(),
                    type_id: value_id,
                },
            ]),
        });
        id
    }

    /// Synthetic triple-record descriptor: fields `first`, `second`,
    /// `third` (ABI 9; mirrors the pair record for `Type::Pair`).
    fn triple_descriptor(&mut self, first_id: u32, second_id: u32, third_id: u32) -> u32 {
        if let Some(existing) = self.triple_ids.get(&(first_id, second_id, third_id)) {
            return *existing;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.triple_ids.insert((first_id, second_id, third_id), id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Record(vec![
                TypeField {
                    name: "first".to_owned(),
                    type_id: first_id,
                },
                TypeField {
                    name: "second".to_owned(),
                    type_id: second_id,
                },
                TypeField {
                    name: "third".to_owned(),
                    type_id: third_id,
                },
            ]),
        });
        id
    }

    /// Synthetic result-enum descriptor: variant 0 `Ok` carries the Ok
    /// payload type, variant 1 `Err` carries the Err payload type
    /// (ABI 9). Values ride ordinary `MakeEnum`/`GetEnumVariant`/
    /// `GetEnumPayload` bytecode.
    fn result_descriptor(&mut self, ok_id: u32, err_id: u32) -> u32 {
        if let Some(existing) = self.result_ids.get(&(ok_id, err_id)) {
            return *existing;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.result_ids.insert((ok_id, err_id), id);
        self.descriptors.push(TypeDescriptor {
            id,
            kind: TypeKind::Enum(vec![
                nexa_program::EnumVariant {
                    name: "Ok".to_owned(),
                    payload_type: Some(ok_id),
                },
                nexa_program::EnumVariant {
                    name: "Err".to_owned(),
                    payload_type: Some(err_id),
                },
            ]),
        });
        id
    }

    /// Register types of every field of a record descriptor, in
    /// declaration order, or `None` when `type_id` is not a record.
    fn record_field_types(&self, type_id: u32) -> Option<Vec<RegisterType>> {
        let kind = self
            .descriptors
            .iter()
            .find(|descriptor| descriptor.id == type_id)
            .map(|descriptor| descriptor.kind.clone())?;
        let TypeKind::Record(fields) = kind else {
            return None;
        };
        fields
            .iter()
            .map(|field| descriptor_id_to_register_type(field.type_id, &self.descriptors, 0))
            .collect()
    }

    fn register_type(&mut self, ty: &Type) -> Option<RegisterType> {
        // ABI 8 handle representation: `TaskHandle` and `TaskHandle?`
        // both ride I64 spawn-token registers (0 = no task).
        if matches!(ty, Type::TaskHandle)
            || matches!(ty, Type::Optional(inner) if **inner == Type::TaskHandle)
        {
            self.descriptor_id(ty)?;
            return Some(RegisterType::I64);
        }
        // ComponentRef and Plugin instance handles ride I64 token registers.
        if matches!(ty, Type::ComponentRef { .. }) {
            self.descriptor_id(ty)?;
            return Some(RegisterType::I64);
        }
        if let Type::Plugin { namespace, name } = ty
            && namespace != "Regex"
            && !self.enum_ids.contains_key(name)
        {
            self.descriptor_id(ty)?;
            return Some(RegisterType::I64);
        }
        let id = self.descriptor_id(ty)?;
        descriptor_id_to_register_type(id, &self.descriptors, 0)
    }

    /// `(key, value)` register types of a synthetic pair record
    /// descriptor, or `None` when `pair_id` is not a two-field record.
    fn pair_field_types(&mut self, pair_id: u32) -> Option<(RegisterType, RegisterType)> {
        let kind = self
            .descriptors
            .iter()
            .find(|descriptor| descriptor.id == pair_id)
            .map(|descriptor| descriptor.kind.clone())?;
        let TypeKind::Record(fields) = kind else {
            return None;
        };
        if fields.len() != 2 {
            return None;
        }
        let key = descriptor_id_to_register_type(fields[0].type_id, &self.descriptors, 0)?;
        let value = descriptor_id_to_register_type(fields[1].type_id, &self.descriptors, 0)?;
        Some((key, value))
    }

    /// Resolve `(type_id, variant_index, declared payload type)` for one
    /// enum case name, or `None` when the enum or case is not declared.
    fn enum_variant(&self, enum_name: &str, case_name: &str) -> Option<(u32, u32, Option<Type>)> {
        let type_id = *self.enum_ids.get(enum_name)?;
        let variant = self
            .enum_cases
            .get(&type_id)?
            .iter()
            .position(|case| case == case_name)?;
        let payload_ty = self
            .enum_payloads
            .get(&type_id)
            .and_then(|payloads| payloads.get(variant))
            .cloned()
            .unwrap_or_default();
        Some((type_id, u32::try_from(variant).ok()?, payload_ty))
    }

    /// Ensure a list descriptor exists tracking `register_type` (used for
    /// array literals whose element type comes from the items).
    fn ensure_list_descriptor(&mut self, ty: &RegisterType) {
        if let RegisterType::List(element) = ty {
            let element_id = self.descriptor_id_for_register_type(element);
            if !self.list_ids.contains_key(&element_id) {
                let id = self.next_id;
                self.next_id += 1;
                self.list_ids.insert(element_id, id);
                self.descriptors.push(TypeDescriptor {
                    id,
                    kind: TypeKind::List(element_id),
                });
            }
        }
    }

    fn descriptor_id_for_register_type(&mut self, ty: &RegisterType) -> u32 {
        match ty {
            RegisterType::String => 1,
            RegisterType::Bool => 2,
            RegisterType::I32 => 3,
            RegisterType::I64 => 4,
            RegisterType::F64 => 5,
            RegisterType::ValueType(id) => *id,
            RegisterType::List(element) => {
                let element_id = self.descriptor_id_for_register_type(element);
                if let Some(existing) = self.list_ids.get(&element_id) {
                    return *existing;
                }
                let id = self.next_id;
                self.next_id += 1;
                self.list_ids.insert(element_id, id);
                self.descriptors.push(TypeDescriptor {
                    id,
                    kind: TypeKind::List(element_id),
                });
                id
            }
            RegisterType::Object(id) => *id,
            RegisterType::Optional(inner) => {
                let inner_id = self.descriptor_id_for_register_type(inner);
                self.optional_descriptor(inner_id).unwrap_or(0)
            }
            RegisterType::Bytes => self.bytes_descriptor(),
            // Closures are never allocated by this registry; mapping to
            // an unallocated sentinel keeps callers fail-closed.
            RegisterType::Closure(_) => 0,
        }
    }
}

fn descriptor_id_to_register_type(
    id: u32,
    descriptors: &[TypeDescriptor],
    depth: u8,
) -> Option<RegisterType> {
    if depth > 16 {
        return None;
    }
    match &descriptors.iter().find(|d| d.id == id)?.kind {
        TypeKind::String => Some(RegisterType::String),
        TypeKind::Bool => Some(RegisterType::Bool),
        TypeKind::I32 => Some(RegisterType::I32),
        TypeKind::I64 => Some(RegisterType::I64),
        TypeKind::F64 => Some(RegisterType::F64),
        TypeKind::Record(_) | TypeKind::Enum(_) => Some(RegisterType::ValueType(id)),
        TypeKind::List(element) => Some(RegisterType::List(Box::new(
            descriptor_id_to_register_type(*element, descriptors, depth + 1)?,
        ))),
        // ABI 8 representations (mirrors the program validator).
        TypeKind::TaskHandle => Some(RegisterType::I64),
        TypeKind::Set(element) => Some(RegisterType::List(Box::new(
            descriptor_id_to_register_type(*element, descriptors, depth + 1)?,
        ))),
        TypeKind::Map { pair, .. } => {
            Some(RegisterType::List(Box::new(RegisterType::ValueType(*pair))))
        }
        TypeKind::Optional(inner) => {
            // `Optional<TaskHandle>` rides an I64 token register; every
            // other optional maps to the general optional register type
            // (ABI 10 heap-era optional values).
            match &descriptors.iter().find(|d| d.id == *inner)?.kind {
                TypeKind::TaskHandle => Some(RegisterType::I64),
                _ => Some(RegisterType::Optional(Box::new(
                    descriptor_id_to_register_type(*inner, descriptors, depth + 1)?,
                ))),
            }
        }
        TypeKind::Bytes => Some(RegisterType::Bytes),
        // ABI 10: class descriptors ride managed-heap object handles.
        TypeKind::Class(_) => Some(RegisterType::Object(id)),
    }
}

#[derive(Clone)]
struct StateInfo {
    id: StateId,
    binding: BindingId,
    register_type: RegisterType,
    /// Section-2 descriptor ID of the declared state type.
    type_id: u32,
}

#[derive(Default, Debug)]
struct NavigationTable {
    names: BTreeMap<u64, String>,
    returns: BTreeMap<String, Type>,
    parameters: BTreeMap<u64, Vec<StateId>>,
}

/// Compile-time inline scope for render lowering (custom components and
/// screen-local state).
///
/// * `props`: component parameter name -> call-site expression, with direct
///   outer-prop reads already substituted by the enclosing component's
///   props. Deeper references inside compound expressions are not rewritten
///   and fail closed when they cannot resolve in the inner scope.
/// * `locals`: screen-local and per-instance component-local states by
///   source name. These resolve before app-global states of the same name.
/// * `content`: caller children for `Node::Content`, cloned with the
///   caller's scope so they evaluate in the caller's environment.
/// * `depth`: component inlining depth (bounded at 32).
///
/// Per-instance identity scheme: every component instance site mints one
/// section-3 `StateSlot` per declared local state. The slot ID is
/// `stable_u32("{app}::component-state::{instance render path}::{component}::{state}")`,
/// its `declaration_owner` is
/// `stable_u32("{app}::owner::component::{component}")`, and its canonical
/// snapshot identity (`mounted_instance=0`) is therefore distinct per site
/// through `state_declaration`. Screen-local slots analogously use
/// `"{app}::screen-state::{screen}::{state}"` with owner
/// `"{app}::owner::screen::{screen}"`.
#[derive(Clone, Default)]
struct RenderScope {
    props: BTreeMap<String, Expr>,
    locals: BTreeMap<String, StateInfo>,
    component_instance: Option<std::sync::Arc<str>>,
    content: Option<Box<ContentScope>>,
    depth: u32,
    /// ABI 8 collection-row context (FastList `items:`/`sections:`,
    /// ForEach): reads of `item` resolve to item-keyed extractions over
    /// the collection state path; reads of `index`/`section` resolve to
    /// row/section index values.
    row_item: Option<RowItemScope>,
    /// ABI 8 section-header context: reads of this name resolve to the
    /// section index value against the named collection state.
    section_name: Option<(String, StateInfo)>,
    /// Enclosing screen name for navigation-result lowering
    /// (`Navigation.back(result:)`), set at screen-template roots.
    screen_name: Option<String>,
    /// Screen ID -> screen name for `Navigation.pushForResult`
    /// destination resolution at every lowering site.
    navigation: std::sync::Arc<NavigationTable>,
    /// Derived-slot recompute functions visible in this scope
    /// (binding id -> recompute function id), for statement reads
    /// inside synthesized action/component functions.
    deriveds: BTreeMap<BindingId, FunctionId>,
}

#[derive(Clone)]
struct RowItemScope {
    name: String,
    index_name: Option<String>,
    section_name: Option<String>,
    collection_state: StateInfo,
    collection_steps: Vec<ExtractionStep>,
    element_type: RegisterType,
    /// Source element type, used only to name synthetic row-action
    /// parameters (ABI 9 row-argument channel); register typing rides
    /// `element_type`/`FunctionInfo.arguments`.
    element_ir_type: Type,
    element_type_id: u32,
    mode: BindingMode,
}

/// Best-effort inverse of `register_type` for naming synthetic
/// row-action parameters. Falls back to `Void` for shapes the
/// registry cannot name; parameter *typing* decisions always use
/// register types from `FunctionInfo.arguments`, never this value.
fn ir_type_for_register_type(types: &PortableTypes, ty: &RegisterType) -> Type {
    match ty {
        RegisterType::Bool => Type::Bool,
        RegisterType::I32 => Type::Numeric(NumericType::Int32),
        RegisterType::I64 => Type::Numeric(NumericType::Int64),
        RegisterType::F64 => Type::Numeric(NumericType::Float64),
        RegisterType::String => Type::String,
        RegisterType::Bytes => Type::Bytes,
        RegisterType::Optional(inner) => {
            Type::Optional(Box::new(ir_type_for_register_type(types, inner)))
        }
        RegisterType::List(element) => {
            Type::Array(Box::new(ir_type_for_register_type(types, element)))
        }
        RegisterType::ValueType(id) => {
            if let Some(fields) = types.struct_fields.get(id) {
                let name = types
                    .struct_ids
                    .iter()
                    .find(|(_, struct_id)| *struct_id == id)
                    .map(|(name, _)| name.clone())
                    .unwrap_or_default();
                return Type::Struct {
                    name,
                    fields: fields.clone(),
                };
            }
            if let Some((name, _)) = types.enum_ids.iter().find(|(_, enum_id)| *enum_id == id) {
                return Type::Enum(name.clone());
            }
            if let Some(fields) = types.record_field_types(*id) {
                let ir_fields: Vec<Type> = fields
                    .iter()
                    .map(|field| ir_type_for_register_type(types, field))
                    .collect();
                return match ir_fields.as_slice() {
                    [first, second] => {
                        Type::Pair(Box::new(first.clone()), Box::new(second.clone()))
                    }
                    [first, second, third] => Type::Triple(
                        Box::new(first.clone()),
                        Box::new(second.clone()),
                        Box::new(third.clone()),
                    ),
                    _ => Type::Void,
                };
            }
            if let Some(descriptor) = types.descriptors.iter().find(|d| d.id == *id)
                && let TypeKind::Enum(variants) = &descriptor.kind
                && variants.len() == 2
                && variants[0].name == "Ok"
                && variants[1].name == "Err"
            {
                let payload = |index: usize| {
                    variants[index]
                        .payload_type
                        .and_then(|payload_id| {
                            descriptor_id_to_register_type(payload_id, &types.descriptors, 0)
                        })
                        .map(|reg| ir_type_for_register_type(types, &reg))
                        .unwrap_or(Type::Void)
                };
                return Type::Result(Box::new(payload(0)), Box::new(payload(1)));
            }
            Type::Void
        }
        // Heap/closure registers have no IR name in this best-effort
        // inverse mapping; fall back to `Void` like unrecognized shapes.
        RegisterType::Object(_) | RegisterType::Closure(_) => Type::Void,
    }
}

#[derive(Clone)]
struct ContentScope {
    nodes: Vec<Node>,
    scope: RenderScope,
}

/// Registry for ABI 6 extraction bindings minted during render lowering.
/// Each distinct `(base state, mode, path, fallback)` gets one stable
/// section-3 binding descriptor whose fingerprint is the extracted scalar
/// type; the base slot gains the binding as an additional dependency.
/// A `derived` state whose value is materialized into its slot by a
/// synthesized recompute function (see the computed-slot pipeline in
/// `lower_portable_with_declarations_and_all_resources`).
#[derive(Clone)]
struct PendingDerived {
    function: nexa_ir::Function,
    function_id: FunctionId,
    slot: StateInfo,
    binding: BindingId,
    scoped_locals: BTreeMap<String, StateInfo>,
    props: BTreeMap<String, Expr>,
    /// Owning scope tag: empty for app-level, screen name for
    /// screen-scoped, instance path for component-scoped deriveds.
    scope_tag: String,
    /// When `true`, evaluate once at load time (dynamic non-constant `state`
    /// initializer) and do not recompute on mutating exits.
    init_only: bool,
}

/// A computed render-position expression materialized into a hidden
/// state slot by a synthesized recompute function.
#[derive(Clone)]
struct PendingComputed {
    key: String,
    function: nexa_ir::Function,
    function_id: FunctionId,
    binding: BindingId,
    result_ty: Type,
    register_ty: RegisterType,
    type_id: u32,
    scoped_locals: BTreeMap<String, StateInfo>,
    props: BTreeMap<String, Expr>,
}

#[derive(Default)]
struct ExtractionRegistry {
    by_key: BTreeMap<String, BindingId>,
    descriptors: Vec<BindingDescriptor>,
    result_types: BTreeMap<BindingId, RegisterType>,
    fallback_indices: BTreeMap<BindingId, Option<u32>>,
    slot_additions: BTreeMap<StateId, Vec<BindingId>>,
    used_ids: BTreeSet<BindingId>,
    /// Derived/computed materialization state (Wave 1 computed
    /// bindings): derived slots recompute on read in statement
    /// contexts and land here for post-template lowering.
    derived_pending: Vec<PendingDerived>,
    derived_bindings: BTreeSet<BindingId>,
    row_computed_pending: Vec<PendingComputed>,
    row_fn_result_types: BTreeMap<FunctionId, RegisterType>,
    computed_pending: Vec<PendingComputed>,
    computed_by_key: BTreeMap<String, BindingId>,
}

impl ExtractionRegistry {
    fn new(canonical_bindings: impl Iterator<Item = BindingId>) -> Self {
        Self {
            used_ids: canonical_bindings.collect(),
            ..Self::default()
        }
    }

    fn result_type(&self, binding: BindingId) -> Option<&RegisterType> {
        self.result_types.get(&binding)
    }

    #[allow(clippy::too_many_arguments)]
    fn register(
        &mut self,
        state: &StateInfo,
        mode: BindingMode,
        path: &[ExtractionStep],
        fallback: Option<Constant>,
        result_type: RegisterType,
        result_type_id: u32,
        constants: &mut Vec<Constant>,
        render_path: &str,
    ) -> Result<(TypedNodeValue, BindingId), PortableCompileError> {
        let mut key = format!("extraction:{}:{:?}", state.id.0, mode);
        for step in path {
            key.push_str(&format!(":{step:?}"));
        }
        key.push_str(&format!(":fallback={fallback:?}"));
        if let Some(binding) = self.by_key.get(&key).copied() {
            return Ok((
                TypedNodeValue::Extraction {
                    binding,
                    mode,
                    path: path.to_vec(),
                    fallback: self.fallback_indices.get(&binding).copied().flatten(),
                },
                binding,
            ));
        }
        let mut attempt = 0u32;
        let binding = loop {
            let candidate_key = if attempt == 0 {
                key.clone()
            } else {
                format!("{key}#{attempt}")
            };
            let candidate = BindingId(stable_u32(&candidate_key));
            if candidate.0 != 0 && !self.used_ids.contains(&candidate) {
                break candidate;
            }
            attempt += 1;
        };
        self.used_ids.insert(binding);
        self.by_key.insert(key, binding);
        let fallback_index = match &fallback {
            Some(constant) => Some(push_constant(constants, constant.clone(), render_path)?),
            None => None,
        };
        self.result_types.insert(binding, result_type);
        self.descriptors.push(BindingDescriptor {
            id: binding,
            type_fingerprint: fingerprint(result_type_id),
            dependencies: vec![state.id],
        });
        let additions = self.slot_additions.entry(state.id).or_default();
        if !additions.contains(&binding) {
            additions.push(binding);
        }
        self.fallback_indices.insert(binding, fallback_index);
        Ok((
            TypedNodeValue::Extraction {
                binding,
                mode,
                path: path.to_vec(),
                fallback: fallback_index,
            },
            binding,
        ))
    }

    /// Register a computed render expression for materialization
    /// into a hidden slot (lowered after templates; see the
    /// recompute pipeline in the main portable lowering).
    fn register_computed(
        &mut self,
        expr: Expr,
        result_ty: Type,
        register_ty: RegisterType,
        type_id: u32,
        scope: &RenderScope,
    ) -> BindingId {
        let key = computed_key(&expr, &result_ty);
        // The text of the expression can be identical in scopes that bind
        // different state slots or substitute different component props.
        let key = if let Some(instance) = &scope.component_instance {
            format!("computed-scope-v1:component:{instance:?}:{key}")
        } else if let Some(screen) = &scope.screen_name {
            format!("computed-scope-v1:screen:{screen:?}:{key}")
        } else {
            key
        };
        if let Some(existing) = self.computed_by_key.get(&key).copied() {
            return existing;
        }
        let mut attempt = 0u32;
        let binding = loop {
            let candidate_key = if attempt == 0 {
                format!("computed-binding::{key}")
            } else {
                format!("computed-binding::{key}#{attempt}")
            };
            let candidate = BindingId(stable_u32(&candidate_key));
            if candidate.0 != 0 && !self.used_ids.contains(&candidate) {
                break candidate;
            }
            attempt += 1;
        };
        self.used_ids.insert(binding);
        self.computed_by_key.insert(key.clone(), binding);
        self.result_types.insert(binding, register_ty.clone());
        self.fallback_indices.insert(binding, None);
        let function_name = format!("__portable_computed_{}", binding.0);
        self.computed_pending.push(PendingComputed {
            key,
            function: nexa_ir::Function {
                name: function_name,
                receiver: None,
                class_initializers: Vec::new(),
                is_async: false,
                is_throwing: false,
                failure_type: None,
                parameters: Vec::new(),
                locals: Vec::new(),
                return_type: result_ty.clone(),
                body: expr,
                body_actions: None,
            },
            function_id: FunctionId(stable_u32(&format!("computed-function::{}", binding.0))),
            binding,
            result_ty,
            register_ty,
            type_id,
            scoped_locals: scope.locals.clone(),
            props: scope.props.clone(),
        });
        binding
    }

    fn register_row_computed(
        &mut self,
        expr: Expr,
        result_ty: Type,
        register_ty: RegisterType,
        type_id: u32,
        scope: &RenderScope,
        row_item: &RowItemScope,
    ) -> FunctionId {
        let idx = self.row_computed_pending.len();
        let raw_key = format!(
            "row-computed:{}:{}:{}",
            idx,
            computed_key(&expr, &result_ty),
            row_item.index_name.as_deref().unwrap_or("")
        );
        let fn_id = FunctionId(stable_u32(&raw_key));
        let mut parameters = Vec::new();
        if !row_item.name.is_empty() {
            parameters.push(nexa_ir::FunctionParameter {
                name: row_item.name.clone(),
                ty: row_item.element_ir_type.clone(),
            });
        }
        if let Some(index_name) = &row_item.index_name {
            parameters.push(nexa_ir::FunctionParameter {
                name: index_name.clone(),
                ty: Type::Numeric(NumericType::Int32),
            });
        }
        if let Some(section_name) = &row_item.section_name {
            parameters.push(nexa_ir::FunctionParameter {
                name: section_name.clone(),
                ty: Type::Numeric(NumericType::Int32),
            });
        }
        let function_name = format!("__portable_row_computed_{}", fn_id.0);
        self.row_fn_result_types.insert(fn_id, register_ty.clone());
        self.row_computed_pending.push(PendingComputed {
            key: raw_key,
            function: nexa_ir::Function {
                name: function_name,
                receiver: None,
                class_initializers: Vec::new(),
                is_async: false,
                is_throwing: false,
                failure_type: None,
                parameters,
                locals: Vec::new(),
                return_type: result_ty.clone(),
                body: expr,
                body_actions: None,
            },
            function_id: fn_id,
            binding: BindingId(0),
            result_ty,
            register_ty,
            type_id,
            scoped_locals: scope.locals.clone(),
            props: scope.props.clone(),
        });
        fn_id
    }
}

#[derive(Clone)]
struct FunctionInfo {
    id: FunctionId,
    arguments: Vec<RegisterType>,
    result: Option<RegisterType>,
    /// ABI 9: typed failure payload register type for `throws`
    /// functions (synchronous only; async throwing stays blocked).
    failure: Option<RegisterType>,
    /// For synthesized `Task.launch` bodies (ABI 8): the launched action
    /// list this function was minted for, so launch sites can find their
    /// `SpawnTask` target by body equality.
    task_body: Option<Vec<Action>>,
}

/// Compile `.nx` source and lower the resulting typed IR to the implemented
/// portable subset. Unsupported source constructs return a structured error.
pub fn compile_portable(source: &str) -> Result<PortableProgram, PortableCompileError> {
    compile_portable_with_declarations(source).map(|compilation| compilation.program)
}

/// Compile `.nx` source and preserve a separate declaration registry for
/// development `ProgramDelta` generation and validation.
pub fn compile_portable_with_declarations(
    source: &str,
) -> Result<PortableCompilation, PortableCompileError> {
    let app = nexa_syntax::parse(source).map_err(PortableCompileError::Source)?;
    let (module, _, _) =
        crate::semantic::lower_with_portable_async_roots(app, crate::Target::All, None)
            .map_err(PortableCompileError::Source)?;
    lower_portable_with_declarations(&module)
}

/// Lower a typed module without changing or bypassing the existing AOT paths.
pub fn lower_portable(module: &Module) -> Result<PortableProgram, PortableCompileError> {
    lower_portable_with_declarations(module).map(|compilation| compilation.program)
}

/// Lower a typed module and retain its development-only declaration registry.
pub fn lower_portable_with_declarations(
    module: &Module,
) -> Result<PortableCompilation, PortableCompileError> {
    lower_portable_with_declarations_and_resources(module, &BTreeMap::new())
}

/// Lower a typed module with the packaged image metadata discovered by the
/// project/OTA build layer. Asset keys are the normalized filenames used by
/// `Image(asset: ...)` (for example `hero.png`).
pub fn lower_portable_with_declarations_and_resources(
    module: &Module,
    image_resources: &BTreeMap<String, PortableImageResource>,
) -> Result<PortableCompilation, PortableCompileError> {
    lower_portable_with_declarations_and_all_resources(module, image_resources, &BTreeMap::new())
}

/// Opt-in compiler projection for typed route handoff design. Returns the
/// exact portable compilation and a separate in-memory catalog; ordinary
/// lowering, encoded `.nxb` bytes, and runtime ABI remain unchanged. The
/// catalog describes only ordinary links present in the portable render tree,
/// not native, modal, or capability-triggered navigation.
pub fn lower_portable_with_route_catalog_v1(
    module: &Module,
    image_resources: &BTreeMap<String, PortableImageResource>,
    content_resources: &BTreeMap<String, PortableContentResource>,
) -> Result<(PortableCompilation, Option<RouteCatalogV1>), PortableCompileError> {
    let compilation = lower_portable_with_declarations_and_all_resources(
        module,
        image_resources,
        content_resources,
    )?;
    if module.screens.is_empty() {
        return Ok((compilation, None));
    }
    let catalog = project_route_catalog_v1(module, &compilation)?;
    Ok((compilation, Some(catalog)))
}

/// Lower a typed module with packaged image metadata plus content catalogs.
/// Catalog keys are stable logical names (for example `en.strings.json` or
/// `default.theme.json`); unlike images they need no render-node reference.
pub fn lower_portable_with_declarations_and_all_resources(
    module: &Module,
    image_resources: &BTreeMap<String, PortableImageResource>,
    content_resources: &BTreeMap<String, PortableContentResource>,
) -> Result<PortableCompilation, PortableCompileError> {
    validate_module_scope(module)?;
    let screens = portable_screen_order(module)?;
    let hook_functions = synthetic_hook_functions(module, screens.as_deref())?;
    let mut image_ids = BTreeMap::<u32, &str>::new();
    for name in image_resources.keys() {
        let id = portable_image_resource_id(&module.app_name, name).0;
        if image_ids
            .insert(id, name)
            .is_some_and(|existing| existing != name)
        {
            return Err(unsupported(
                "portable resources",
                "image resource identity",
                "stable ResourceId collision",
            ));
        }
    }

    let mut all_resource_ids = image_ids
        .iter()
        .map(|(id, name)| (*id, format!("image:{name}")))
        .collect::<BTreeMap<_, _>>();
    for (name, resource) in content_resources {
        if name.is_empty()
            || name.len() > 255
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        {
            return Err(unsupported(
                "portable resources",
                "content catalog name",
                "catalog names must be 1..=255 bytes of [A-Za-z0-9._-]",
            ));
        }
        if resource.byte_length == 0 || resource.byte_length > MAX_CONTENT_CATALOG_BYTES {
            return Err(unsupported(
                "portable resources",
                "content catalog size",
                "content catalog byte length must be within the bounded catalog limit",
            ));
        }
        let id = portable_content_resource_id(&module.app_name, resource.kind, name).0;
        if all_resource_ids
            .insert(id, format!("content:{name}"))
            .is_some()
        {
            return Err(unsupported(
                "portable resources",
                "content resource identity",
                "stable ResourceId collision",
            ));
        }
    }

    let mut portable_types = PortableTypes::build(module)?;
    // ABI 8: synthesize one spawnable function per distinct
    // `Task.launch` body in the module (functions, hooks, and node
    // callbacks), then collect capability descriptors for `Time.sleep`
    // and every receiver-less plugin `NativeCall`.
    let awaited = awaited_async_names(module, &hook_functions);
    let mut all_hook_functions = hook_functions.clone();
    all_hook_functions.extend(collect_task_launch_functions(module, &hook_functions)?);
    let function_infos =
        collect_function_info(module, &all_hook_functions, &mut portable_types, &awaited)?;
    let mut capabilities = {
        let mut every_function: Vec<Function> = module.functions.clone();
        every_function.extend(all_hook_functions.iter().cloned());
        collect_capabilities(module, &every_function, &awaited)?
    };
    let mut constants = Vec::new();
    let mut states = BTreeMap::<String, StateInfo>::new();
    let mut state_slots = Vec::new();
    let mut bindings = Vec::new();
    let mut resource_descriptors = BTreeMap::new();
    let mut requires_abi4 = false;

    let mut state_ids = BTreeSet::new();
    // Created before state allocation so derived/computed
    // materialization can register into it from every scope; seeded
    // with app bindings as they are allocated below.
    let mut extractions = ExtractionRegistry::new(std::iter::empty());
    for state in module.states.iter().chain(module.globals.iter()) {
        let path = format!("state `{}`", state.name);
        if states.contains_key(&state.name) {
            return Err(unsupported(
                &path,
                "state declaration",
                "duplicate app state name",
            ));
        }
        // ABI 8: `TaskHandle?` state slots register as I64 spawn tokens
        // (0 = no task) under a TaskHandle/Optional descriptor
        // fingerprint; `SpawnTask`/`CancelTask` opcodes mint and cancel
        // the tokens the VM spawn registry keys on.
        // Scalar, record, enum, and list slots all resolve through the
        // section-2 registry; aggregate initializers are section-2
        // aggregate constants referenced by the existing slot index.
        let type_id = match portable_types.descriptor_id(&state.ty) {
            Some(id) => id,
            None => {
                return Err(unsupported(
                    &path,
                    "state type",
                    "only Bool, String, Int32, Int64, Float64, record, enum, and list state slots are supported",
                ));
            }
        };
        let register_type = portable_types.register_type(&state.ty).ok_or_else(|| {
            unsupported(
                &path,
                "state type",
                "state type is outside the portable subset",
            )
        })?;
        let raw_id = stable_u32(&format!("{}::state::{}", module.app_name, state.name));
        let id = StateId(raw_id);
        if !state_ids.insert(id) {
            return Err(unsupported(
                &path,
                "state identity",
                "stable state ID collision",
            ));
        }
        let binding = BindingId(raw_id);
        // Derived states materialize through recompute functions
        // (see `allocate_scoped_state`); the slot starts at the type
        // default and statement reads recompute on demand.
        let (initializer, needs_startup_init) = if matches!(state.ty, Type::ComponentRef { .. }) {
            (
                Some((
                    Constant::I64(component_ref_state_token(id.0)),
                    RegisterType::I64,
                )),
                false,
            )
        } else if state.derived {
            (
                zero_constant_for(&state.ty, &mut portable_types).map(|c| (c, register_type.clone())),
                false,
            )
        } else {
            match lower_constant_expr(&state.initial, &mut portable_types, &state.ty) {
                Ok(val) => (val, false),
                Err(_) => (
                    zero_constant_for(&state.ty, &mut portable_types)
                        .map(|c| (c, register_type.clone())),
                    true,
                ),
            }
        };
        // The lowered register type is authoritative: `value_type` cannot
        // recover the element type of an empty list constant.
        if initializer
            .as_ref()
            .is_some_and(|(_, ty)| ty != &register_type)
        {
            return Err(unsupported(
                &path,
                "state initializer",
                "initializer type does not match the state type",
            ));
        }
        let initializer_constant = match initializer {
            Some((constant, _)) => Some(push_constant(&mut constants, constant, &path)?),
            None => None,
        };
        let type_fingerprint = fingerprint(type_id);
        state_slots.push(StateSlot {
            id,
            declaration_owner: stable_u32(&format!("{}::owner::app", module.app_name)),
            type_fingerprint,
            initializer_constant,
            dependencies: vec![binding],
        });
        bindings.push(BindingDescriptor {
            id: binding,
            type_fingerprint,
            dependencies: vec![id],
        });
        let info = StateInfo {
            id,
            binding,
            register_type: register_type.clone(),
            type_id,
        };
        states.insert(state.name.clone(), info.clone());
        extractions.used_ids.insert(binding);
        if state.derived || needs_startup_init {
            if state.derived {
                extractions.derived_bindings.insert(binding);
            }
            let prefix = if state.derived {
                "__portable_derived_"
            } else {
                "__portable_init_"
            };
            let function_name = format!("{prefix}{}", stable_u32(&state.name));
            extractions.derived_pending.push(PendingDerived {
                function: nexa_ir::Function {
                    name: function_name,
                    receiver: None,
                    class_initializers: Vec::new(),
                    is_async: false,
                    is_throwing: false,
                    failure_type: None,
                    parameters: Vec::new(),
                    locals: Vec::new(),
                    return_type: state.ty.clone(),
                    body: state.initial.clone(),
                    body_actions: None,
                },
                function_id: FunctionId(stable_u32(&format!(
                    "{}::function::{prefix}{}",
                    module.app_name,
                    stable_u32(&state.name)
                ))),
                slot: info,
                binding,
                scoped_locals: BTreeMap::new(),
                props: BTreeMap::new(),
                scope_tag: String::new(),
                init_only: needs_startup_init,
            });
        }
    }

    // ABI 12: hidden RNG seed slot (deterministic LCG state for
    // shuffled()/random()), allocated only when the module uses
    // them so other programs keep their exact slot layout.
    {
        let mut uses_rng = false;
        let mut visit_expr = |expr: &Expr| {
            if matches!(
                expr,
                Expr::CollectionUtility {
                    operation: nexa_ir::CollectionUtilityKind::Random
                        | nexa_ir::CollectionUtilityKind::Shuffled,
                    ..
                }
            ) {
                uses_rng = true;
            }
        };
        for function in module.functions.iter().chain(all_hook_functions.iter()) {
            nexa_ir::walk::walk_expression(&function.body, &mut visit_expr);
            for local in &function.locals {
                nexa_ir::walk::walk_expression(&local.initial, &mut visit_expr);
            }
            if let Some(actions) = &function.body_actions {
                nexa_ir::walk::walk_actions(actions, &mut visit_expr);
            }
        }
        for nodes in std::iter::once(module.body.as_slice())
            .chain(module.screens.iter().map(|screen| screen.body.as_slice()))
            .chain(
                module
                    .components
                    .iter()
                    .map(|component| component.body.as_slice()),
            )
        {
            nexa_ir::walk::walk_ir(nodes, &mut |_| {}, &mut visit_expr);
            nexa_ir::walk::walk_callback_actions(nodes, &mut |actions| {
                nexa_ir::walk::walk_actions(actions, &mut visit_expr);
            });
        }
        if uses_rng {
            let raw_id = stable_u32(&format!("{}::state::__portable_rng_seed", module.app_name));
            let id = StateId(raw_id);
            let binding = BindingId(raw_id);
            if !state_ids.insert(id) || bindings.iter().any(|existing| existing.id == binding) {
                return Err(unsupported(
                    "random seed slot",
                    "state identity",
                    "stable random seed identity collision",
                ));
            }
            let initializer_constant =
                push_constant(&mut constants, Constant::I64(0), "random seed slot")?;
            state_slots.push(StateSlot {
                id,
                declaration_owner: stable_u32(&format!("{}::owner::app", module.app_name)),
                type_fingerprint: fingerprint(4),
                initializer_constant: Some(initializer_constant),
                dependencies: vec![binding],
            });
            bindings.push(BindingDescriptor {
                id: binding,
                type_fingerprint: fingerprint(4),
                dependencies: vec![id],
            });
            states.insert(
                "__portable_rng_seed".to_owned(),
                StateInfo {
                    id,
                    binding,
                    register_type: RegisterType::I64,
                    type_id: 4,
                },
            );
            extractions.used_ids.insert(binding);
        }
    }

    // ABI 8: root NavigationStack arguments (when present) are the
    // root screen parameter initializers.
    let root_screen_arguments: BTreeMap<String, Vec<Expr>> = match module.body.as_slice() {
        [
            Node::NavigationStack {
                root, arguments, ..
            },
        ] => module
            .screens
            .iter()
            .find(|screen| screen.id == *root)
            .filter(|_| !arguments.is_empty())
            .map(|screen| (screen.name.clone(), arguments.clone()))
            .into_iter()
            .collect(),
        _ => BTreeMap::new(),
    };
    // Screen-local states: one scoped slot per declared screen state,
    // owned by the screen declaration (see `RenderScope`).
    let mut screen_states: BTreeMap<String, BTreeMap<String, StateInfo>> = BTreeMap::new();
    let mut used_binding_ids: BTreeSet<BindingId> =
        bindings.iter().map(|binding| binding.id).collect();
    if let Some(screen_list) = screens.as_deref() {
        for screen in screen_list {
            // Navigation result channel: the declared return type must
            // have a portable register representation so
            // `back(result:)` / `pushForResult` values can ride the
            // typed capability channel.
            if let Some(return_type) = &screen.return_type
                && portable_types.register_type(return_type).is_none()
            {
                return Err(unsupported(
                    &format!("screen `{}`", screen.name),
                    "screen return type",
                    "screen return type is outside the portable subset; the navigation result channel carries Bool, String, Int32, Int64, Float64, record, enum, list, and optional values",
                ));
            }
            let owner = screen_state_owner(&module.app_name, &screen.name).0;
            let mut locals = BTreeMap::new();
            let derived_start = extractions.derived_pending.len();
            for state in &screen.states {
                let path = format!("screen `{}` state `{}`", screen.name, state.name);
                if locals.contains_key(&state.name) {
                    return Err(unsupported(
                        &path,
                        "screen-local state",
                        "duplicate screen state name",
                    ));
                }
                let info = allocate_scoped_state(
                    state,
                    owner,
                    &screen_state_key(&module.app_name, &screen.name, &state.name),
                    &format!(
                        "{}::screen-binding::{}::{}",
                        module.app_name, screen.name, state.name
                    ),
                    &mut portable_types,
                    &mut constants,
                    &mut state_slots,
                    &mut bindings,
                    &mut state_ids,
                    &mut used_binding_ids,
                    &mut extractions,
                    &path,
                )?;
                extractions.used_ids.insert(info.binding);
                locals.insert(state.name.clone(), info);
            }
            // ABI 8 screen parameters: state-like slots in the same
            // per-screen namespace. Ids reuse the screen-state derivation
            // so hosts address navigation values through the canonical
            // slot identities; zero/default initializers apply until a
            // navigation argument overwrites the slot before mount.
            for (parameter_index, parameter) in screen.parameters.iter().enumerate() {
                let path = format!("screen `{}` parameter `{}`", screen.name, parameter.name);
                if locals.contains_key(&parameter.name) {
                    return Err(unsupported(
                        &path,
                        "screen parameters",
                        "duplicate screen state/parameter name",
                    ));
                }
                let initial = root_screen_arguments
                    .get(&screen.name)
                    .and_then(|args| args.get(parameter_index))
                    .cloned()
                    .or_else(|| zero_expr_for(&parameter.ty, &portable_types));
                let synthetic_state = nexa_ir::State {
                    name: parameter.name.clone(),
                    ty: parameter.ty.clone(),
                    initial: initial.ok_or_else(|| {
                        unsupported(
                            &path,
                            "screen parameters",
                            "parameter type has no portable default value",
                        )
                    })?,
                    mutable: false,
                    derived: false,
                };
                let info = allocate_scoped_state(
                    &synthetic_state,
                    owner,
                    &screen_state_key(&module.app_name, &screen.name, &parameter.name),
                    &format!(
                        "{}::screen-binding::{}::{}",
                        module.app_name, screen.name, parameter.name
                    ),
                    &mut portable_types,
                    &mut constants,
                    &mut state_slots,
                    &mut bindings,
                    &mut state_ids,
                    &mut used_binding_ids,
                    &mut extractions,
                    &path,
                )?;
                extractions.used_ids.insert(info.binding);
                locals.insert(parameter.name.clone(), info);
            }
            for pending in &mut extractions.derived_pending[derived_start..] {
                pending.scoped_locals = locals.clone();
                pending.scope_tag = screen.name.clone();
            }
            screen_states.insert(screen.name.clone(), locals);
        }
    }

    let navigation = std::sync::Arc::new(NavigationTable {
        names: module
            .screens
            .iter()
            .map(|s| (s.id.0 as u64, s.name.clone()))
            .collect(),
        returns: module
            .screens
            .iter()
            .filter_map(|s| s.return_type.clone().map(|t| (s.name.clone(), t)))
            .collect(),
        parameters: module
            .screens
            .iter()
            .map(|s| {
                (
                    s.id.0 as u64,
                    s.parameters
                        .iter()
                        .filter_map(|p| {
                            screen_states.get(&s.name)?.get(&p.name).map(|info| info.id)
                        })
                        .collect(),
                )
            })
            .collect(),
    });
    // App-level derived recompute functions visible to every
    // statement context; screen hooks additionally merge their
    // screen's deriveds below.
    let app_derived_by_binding: BTreeMap<BindingId, FunctionId> = extractions
        .derived_pending
        .iter()
        .filter(|pending| pending.scope_tag.is_empty() && !pending.init_only)
        .map(|pending| (pending.binding, pending.function_id))
        .collect();
    let mut functions = Vec::with_capacity(module.functions.len() + all_hook_functions.len());
    for function in module.functions.iter().chain(all_hook_functions.iter()) {
        let info = function_infos.get(&function.name).ok_or_else(|| {
            unsupported(
                &format!("function `{}`", function.name),
                "function",
                "function identity was not resolved",
            )
        })?;
        let mut lowerer = FunctionLowerer::new(
            function,
            info,
            &function_infos,
            &states,
            &module.app_name,
            &mut constants,
            &mut portable_types,
        )?;
        // Screen lifecycle hooks resolve screen-local state by source name.
        lowerer.navigation = navigation.clone();
        lowerer.derived_by_binding = app_derived_by_binding.clone();
        if let Some(rest) = function.name.strip_prefix("__portable_screen_") {
            for (screen_name, locals) in &screen_states {
                if rest.starts_with(&format!("{screen_name}_on_"))
                    || rest.starts_with(&format!("{screen_name}::"))
                {
                    lowerer.scoped_states = locals.clone();
                    lowerer.current_screen = Some(screen_name.clone());
                    for pending in &extractions.derived_pending {
                        if &pending.scope_tag == screen_name {
                            lowerer
                                .derived_by_binding
                                .insert(pending.binding, pending.function_id);
                        }
                    }
                    break;
                }
            }
        }
        functions.push(lowerer.lower()?);
        functions.extend(lowerer.extra_functions);
    }

    // `extractions` was created before state allocation (derived /
    // computed materialization registers into it from every scope).
    let mut requires_abi2 = screens.is_some();
    let mut templates = Vec::new();
    let mut node_ids = BTreeSet::new();
    if let Some(screens) = screens {
        for screen in &screens {
            let screen_id = u32::try_from(screen.id.0).map_err(|_| {
                unsupported(
                    &format!("screen `{}`", screen.name),
                    "screen identity",
                    "ScreenId cannot be represented by the portable TemplateId",
                )
            })?;
            let mut nodes = Vec::new();
            let mut roots = Vec::new();
            for (index, node) in screen.body.iter().enumerate() {
                let path = format!("screen `{}`[{}].body[{index}]", screen.name, screen.id.0);
                roots.push(lower_render_node(
                    node,
                    &path,
                    &module.app_name,
                    &states,
                    &function_infos,
                    &mut constants,
                    &mut functions,
                    &mut nodes,
                    &mut node_ids,
                    &mut requires_abi2,
                    &mut requires_abi4,
                    image_resources,
                    &mut resource_descriptors,
                    &screens,
                    &mut portable_types,
                    &mut extractions,
                    false,
                    &module.components,
                    &RenderScope {
                        locals: screen_states.get(&screen.name).cloned().unwrap_or_default(),
                        screen_name: Some(screen.name.clone()),
                        navigation: navigation.clone(),
                        ..RenderScope::default()
                    },
                    &mut state_slots,
                    &mut bindings,
                    &mut state_ids,
                    &mut used_binding_ids,
                )?);
            }
            // ABI 12 screen presentation markers (Other tags 28/29):
            // hosts extract them from the template into per-screen
            // presentation state and render the marker as nothing.
            let screen_scope = RenderScope {
                locals: screen_states.get(&screen.name).cloned().unwrap_or_default(),
                screen_name: Some(screen.name.clone()),
                navigation: navigation.clone(),
                ..RenderScope::default()
            };
            if let Some(status_bar) = &screen.status_bar {
                let marker_path = format!("screen `{}` status bar", screen.name);
                let id = NodeId(stable_u64(&format!(
                    "{}::screen-presentation::{}::statusbar",
                    module.app_name, screen.name
                )));
                if !node_ids.insert(id) {
                    return Err(unsupported(
                        &marker_path,
                        "screen presentation",
                        "marker identity collision",
                    ));
                }
                let style_code = match status_bar.style {
                    nexa_ir::StatusBarStyle::Default => 0,
                    nexa_ir::StatusBarStyle::Light => 1,
                    nexa_ir::StatusBarStyle::Dark => 2,
                };
                let mut arguments = vec![
                    TypedNodeValue::I64(28),
                    TypedNodeValue::I64(style_code),
                    TypedNodeValue::Bool(status_bar.hidden),
                ];
                for color in [
                    &status_bar.background,
                    &status_bar.navigation_bar_background,
                ] {
                    let encoded = color.as_ref().map(encode_color_value).unwrap_or_default();
                    arguments.push(TypedNodeValue::Constant(push_constant(
                        &mut constants,
                        Constant::String(encoded),
                        &marker_path,
                    )?));
                }
                roots.push(id);
                nodes.push(RenderNode {
                    id,
                    kind: BuiltinNodeKind::Other,
                    arguments,
                    child_slots: vec![],
                    bindings: vec![],
                    functions: vec![],
                });
            }
            if let Some(nav_title) = &screen.navigation_title {
                let marker_path = format!("screen `{}` navigation title", screen.name);
                let id = NodeId(stable_u64(&format!(
                    "{}::screen-presentation::{}::navtitle",
                    module.app_name, screen.name
                )));
                if !node_ids.insert(id) {
                    return Err(unsupported(
                        &marker_path,
                        "screen presentation",
                        "marker identity collision",
                    ));
                }
                let mut arguments: Vec<TypedNodeValue> =
                    vec![TypedNodeValue::I64(29), TypedNodeValue::I64(0)];
                let mut mask: i64 = 0;
                let mut marker_bindings: Vec<BindingId> = Vec::new();
                macro_rules! text_field {
                    ($expr:expr, $bit:expr) => {{
                        if let Some(expr) = $expr {
                            mask |= $bit;
                            let (value, field_bindings) = lower_single_render_value(
                                expr,
                                &Type::String,
                                &marker_path,
                                &states,
                                &function_infos,
                                &mut constants,
                                &mut portable_types,
                                &mut extractions,
                                &screen_scope,
                            )?;
                            arguments.push(value);
                            marker_bindings.extend(field_bindings);
                        } else {
                            arguments.push(TypedNodeValue::Constant(push_constant(
                                &mut constants,
                                Constant::String(String::new()),
                                &marker_path,
                            )?));
                        }
                    }};
                }
                let mut marker_functions = Vec::new();
                text_field!(&nav_title.title, 1);
                text_field!(&nav_title.subtitle, 2);
                text_field!(&nav_title.back_title, 8);
                match &nav_title.hide_back_button {
                    nexa_ir::PropertyValue::Static(hidden) => {
                        mask |= 32;
                        arguments.push(TypedNodeValue::Bool(*hidden));
                    }
                    nexa_ir::PropertyValue::Dynamic(expr) => {
                        mask |= 32;
                        let (value, field_bindings) = lower_single_render_value(
                            expr,
                            &Type::Bool,
                            &marker_path,
                            &states,
                            &function_infos,
                            &mut constants,
                            &mut portable_types,
                            &mut extractions,
                            &screen_scope,
                        )?;
                        arguments.push(value);
                        marker_bindings.extend(field_bindings);
                    }
                }
                macro_rules! color_field {
                    ($expr:expr, $bit:expr) => {{
                        match $expr {
                            Some(nexa_ir::PropertyValue::Static(value)) => {
                                mask |= $bit;
                                arguments.push(TypedNodeValue::Constant(push_constant(
                                    &mut constants,
                                    Constant::String(encode_color_value(value)),
                                    &marker_path,
                                )?));
                            }
                            Some(nexa_ir::PropertyValue::Dynamic(expr)) => {
                                mask |= $bit;
                                let (value, field_bindings) = lower_single_render_value(
                                    expr,
                                    &Type::String,
                                    &marker_path,
                                    &states,
                                    &function_infos,
                                    &mut constants,
                                    &mut portable_types,
                                    &mut extractions,
                                    &screen_scope,
                                )?;
                                arguments.push(value);
                                marker_bindings.extend(field_bindings);
                            }
                            None => {
                                arguments.push(TypedNodeValue::Constant(push_constant(
                                    &mut constants,
                                    Constant::String(String::new()),
                                    &marker_path,
                                )?));
                            }
                        }
                    }};
                }
                color_field!(&nav_title.background, 64);
                color_field!(&nav_title.tint, 128);
                let mode_code = match &nav_title.mode {
                    Some(nexa_ir::NavigationTitleMode::Large) => 1,
                    _ => 0,
                };
                if nav_title.mode.is_some() {
                    mask |= 256;
                }
                arguments.push(TypedNodeValue::I64(mode_code));
                let alignment_code = match &nav_title.alignment {
                    Some(nexa_ir::NavigationTitleAlignment::Leading) => 1,
                    Some(nexa_ir::NavigationTitleAlignment::Center) => 2,
                    _ => 0,
                };
                if nav_title.alignment.is_some() {
                    mask |= 512;
                }
                arguments.push(TypedNodeValue::I64(alignment_code));
                if nav_title.searchable.is_some() || nav_title.search_prompt.is_some() {
                    if let Some(searchable_var) = &nav_title.searchable {
                        mask |= 1024;
                        let search_expr = Expr::State(searchable_var.clone(), Type::String);
                        let (value, field_bindings) = lower_single_render_value(
                            &search_expr,
                            &Type::String,
                            &marker_path,
                            &states,
                            &function_infos,
                            &mut constants,
                            &mut portable_types,
                            &mut extractions,
                            &screen_scope,
                        )?;
                        arguments.push(value);
                        marker_bindings.extend(field_bindings);
                        let setter_name =
                            format!("__portable_screen_{}_on_search_change", screen.name);
                        let setter = function_infos.get(&setter_name).ok_or_else(|| {
                            unsupported(
                                &marker_path,
                                "screen presentation",
                                "missing searchable setter function",
                            )
                        })?;
                        marker_functions.push(setter.id);
                    } else {
                        arguments.push(TypedNodeValue::Constant(push_constant(
                            &mut constants,
                            Constant::String(String::new()),
                            &marker_path,
                        )?));
                    }
                    text_field!(&nav_title.search_prompt, 2048);
                }
                let child_slots =
                    if !nav_title.custom_content.is_empty() || !nav_title.toolbars.is_empty() {
                        let mut principal_ids = Vec::new();
                        for (idx, child) in nav_title.custom_content.iter().enumerate() {
                            let child_path = format!("{marker_path}.custom_content[{idx}]");
                            principal_ids.push(lower_render_node(
                                child,
                                &child_path,
                                &module.app_name,
                                &states,
                                &function_infos,
                                &mut constants,
                                &mut functions,
                                &mut nodes,
                                &mut node_ids,
                                &mut requires_abi2,
                                &mut requires_abi4,
                                image_resources,
                                &mut resource_descriptors,
                                &screens,
                                &mut portable_types,
                                &mut extractions,
                                false,
                                &module.components,
                                &screen_scope,
                                &mut state_slots,
                                &mut bindings,
                                &mut state_ids,
                                &mut used_binding_ids,
                            )?);
                        }
                        let mut leading_ids = Vec::new();
                        let mut trailing_ids = Vec::new();
                        for (tb_idx, toolbar) in nav_title.toolbars.iter().enumerate() {
                            let Node::Toolbar {
                                placement,
                                children,
                            } = toolbar
                            else {
                                return Err(unsupported(
                                    &marker_path,
                                    "screen presentation",
                                    "expected Toolbar node in NavigationTitle toolbars",
                                ));
                            };
                            let target = match placement {
                                nexa_ir::ToolbarPlacement::Leading => &mut leading_ids,
                                nexa_ir::ToolbarPlacement::Trailing => &mut trailing_ids,
                            };
                            for (child_idx, child) in children.iter().enumerate() {
                                let child_path =
                                    format!("{marker_path}.toolbars[{tb_idx}][{child_idx}]");
                                target.push(lower_render_node(
                                    child,
                                    &child_path,
                                    &module.app_name,
                                    &states,
                                    &function_infos,
                                    &mut constants,
                                    &mut functions,
                                    &mut nodes,
                                    &mut node_ids,
                                    &mut requires_abi2,
                                    &mut requires_abi4,
                                    image_resources,
                                    &mut resource_descriptors,
                                    &screens,
                                    &mut portable_types,
                                    &mut extractions,
                                    false,
                                    &module.components,
                                    &screen_scope,
                                    &mut state_slots,
                                    &mut bindings,
                                    &mut state_ids,
                                    &mut used_binding_ids,
                                )?);
                            }
                        }
                        vec![principal_ids, leading_ids, trailing_ids]
                    } else {
                        Vec::new()
                    };
                arguments[1] = TypedNodeValue::I64(mask);
                roots.push(id);
                nodes.push(RenderNode {
                    id,
                    kind: BuiltinNodeKind::Other,
                    arguments,
                    child_slots,
                    bindings: marker_bindings,
                    functions: marker_functions,
                });
            }
            // Screen hooks use the ABI 8 lifecycle marker without a child
            // slot, distinct from node/component markers that own a slot.
            if screen.on_appear.is_some()
                && capabilities
                    .iter()
                    .any(|c| c.stable_id.starts_with("navigation.push-for-result."))
            {
                let name = format!("__portable_screen_{}_on_appear", screen.name);
                let hook = function_infos
                    .get(&name)
                    .ok_or_else(|| unsupported(&name, "screen hook", "missing function"))?;
                let id = NodeId(stable_u64(&format!(
                    "{}::screen-hook::{name}",
                    module.app_name
                )));
                if !node_ids.insert(id) {
                    return Err(unsupported(&name, "screen hook", "node identity collision"));
                }
                roots.push(id);
                nodes.push(RenderNode {
                    id,
                    kind: BuiltinNodeKind::Other,
                    arguments: vec![TypedNodeValue::I64(if screen.on_appear_async {
                        21
                    } else {
                        20
                    })],
                    child_slots: vec![],
                    bindings: vec![],
                    functions: vec![hook.id],
                });
            }
            templates.push(RenderTemplate {
                id: TemplateId(screen_id),
                roots,
                nodes,
            });
        }
    } else {
        let mut nodes = Vec::new();
        let mut roots = Vec::new();
        for (index, node) in module.body.iter().enumerate() {
            let path = format!("module.body[{index}]");
            roots.push(lower_render_node(
                node,
                &path,
                &module.app_name,
                &states,
                &function_infos,
                &mut constants,
                &mut functions,
                &mut nodes,
                &mut node_ids,
                &mut requires_abi2,
                &mut requires_abi4,
                image_resources,
                &mut resource_descriptors,
                &[],
                &mut portable_types,
                &mut extractions,
                false,
                &module.components,
                &RenderScope::default(),
                &mut state_slots,
                &mut bindings,
                &mut state_ids,
                &mut used_binding_ids,
            )?);
        }
        templates.push(RenderTemplate {
            id: TemplateId(stable_u32(&format!("{}::template::root", module.app_name))),
            roots,
            nodes,
        });
    }
    if let Some(root_template) = templates.first_mut() {
        for task in &module.background_tasks {
            let fn_name = format!("__portable_background_task_{}", task.name);
            let task_fn = function_infos
                .get(&fn_name)
                .ok_or_else(|| unsupported(&fn_name, "background task", "missing function"))?;
            let id = NodeId(stable_u64(&format!(
                "{}::background-task::{}",
                module.app_name, task.name
            )));
            if !node_ids.insert(id) {
                return Err(unsupported(
                    &fn_name,
                    "background task",
                    "node identity collision",
                ));
            }
            let identifier_const = push_constant(
                &mut constants,
                Constant::String(task.identifier.clone()),
                &fn_name,
            )?;
            let name_const = push_constant(
                &mut constants,
                Constant::String(task.name.clone()),
                &fn_name,
            )?;
            root_template.roots.push(id);
            root_template.nodes.push(RenderNode {
                id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![
                    TypedNodeValue::I64(31),
                    TypedNodeValue::Constant(identifier_const),
                    TypedNodeValue::I64(i64::from(task.interval_minutes)),
                    TypedNodeValue::Constant(name_const),
                ],
                child_slots: vec![],
                bindings: vec![],
                functions: vec![task_fn.id],
            });
        }
        if let Some(direction) = &module.direction {
            let id = NodeId(stable_u64(&format!(
                "{}::module-marker::direction",
                module.app_name
            )));
            if !node_ids.insert(id) {
                return Err(unsupported(
                    "module.direction",
                    "layout direction",
                    "node identity collision",
                ));
            }
            let is_rtl = matches!(direction.style, nexa_ir::DirectionStyle::Rtl);
            root_template.roots.push(id);
            root_template.nodes.push(RenderNode {
                id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![TypedNodeValue::I64(67), TypedNodeValue::Bool(is_rtl)],
                child_slots: vec![],
                bindings: vec![],
                functions: vec![],
            });
        }
        if let Some(status_bar) = &module.status_bar {
            let id = NodeId(stable_u64(&format!(
                "{}::module-marker::status_bar",
                module.app_name
            )));
            if !node_ids.insert(id) {
                return Err(unsupported(
                    "module.status_bar",
                    "status bar",
                    "node identity collision",
                ));
            }
            let style_code = match status_bar.style {
                nexa_ir::StatusBarStyle::Default => 0i64,
                nexa_ir::StatusBarStyle::Light => 1,
                nexa_ir::StatusBarStyle::Dark => 2,
            };
            root_template.roots.push(id);
            root_template.nodes.push(RenderNode {
                id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![
                    TypedNodeValue::I64(77),
                    TypedNodeValue::I64(style_code),
                    TypedNodeValue::Bool(status_bar.hidden),
                ],
                child_slots: vec![],
                bindings: vec![],
                functions: vec![],
            });
        }
        for widget in &module.widgets {
            let id = NodeId(stable_u64(&format!(
                "{}::module-marker::widget::{}",
                module.app_name, widget.name
            )));
            if !node_ids.insert(id) {
                return Err(unsupported(
                    "module.widgets",
                    "widget",
                    "node identity collision",
                ));
            }
            let wname = push_constant(
                &mut constants,
                Constant::String(widget.name.clone()),
                "module.widgets",
            )?;
            let wdisp = push_constant(
                &mut constants,
                Constant::String(widget.display_name.clone().unwrap_or_default()),
                "module.widgets",
            )?;
            root_template.roots.push(id);
            root_template.nodes.push(RenderNode {
                id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![
                    TypedNodeValue::I64(78),
                    TypedNodeValue::Constant(wname),
                    TypedNodeValue::Constant(wdisp),
                    TypedNodeValue::I64(0),
                ],
                child_slots: vec![],
                bindings: vec![],
                functions: vec![],
            });
        }
        if let [
            Node::NavigationStack {
                show_navigation_bar,
                title_mode,
                title_alignment,
                transition,
                animation,
                ..
            },
        ] = module.body.as_slice()
            && (!*show_navigation_bar
                || *title_mode != NavigationTitleMode::Inline
                || *title_alignment != NavigationTitleAlignment::Automatic
                || transition.is_some()
                || animation.is_some())
        {
            let id = NodeId(stable_u64(&format!(
                "{}::module-marker::navigation_stack",
                module.app_name
            )));
            if !node_ids.insert(id) {
                return Err(unsupported(
                    "module.body[0]",
                    "NavigationStack",
                    "node identity collision",
                ));
            }
            let mode_code = match title_mode {
                NavigationTitleMode::Inline => 0i64,
                NavigationTitleMode::Large => 1,
            };
            let align_code = match title_alignment {
                NavigationTitleAlignment::Automatic => 0i64,
                NavigationTitleAlignment::Leading => 1,
                NavigationTitleAlignment::Center => 2,
            };
            let trans_str = transition
                .map(|t| format!("{t:?}").to_lowercase())
                .unwrap_or_default();
            let anim_str = animation
                .as_ref()
                .map(|a| format!("{a:?}"))
                .unwrap_or_default();
            let trans_c = push_constant(&mut constants, Constant::String(trans_str), "NavigationStack")?;
            let anim_c = push_constant(&mut constants, Constant::String(anim_str), "NavigationStack")?;
            root_template.roots.push(id);
            root_template.nodes.push(RenderNode {
                id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![
                    TypedNodeValue::I64(82),
                    TypedNodeValue::Bool(*show_navigation_bar),
                    TypedNodeValue::I64(mode_code),
                    TypedNodeValue::I64(align_code),
                    TypedNodeValue::Constant(trans_c),
                    TypedNodeValue::Constant(anim_c),
                ],
                child_slots: vec![],
                bindings: vec![],
                functions: vec![],
            });
        }
    }

    // Wave 1 computed/derived materialization: allocate computed
    // slots, lower synthesized recompute functions (derived +
    // render-computed), insert recompute calls at every mutating
    // function exit, and patch binding dependencies. Recompute
    // function ids ride the program extensions (kind 1) so the FFI
    // delta path can re-run them after a hot-reload patch.
    let derived_pending = std::mem::take(&mut extractions.derived_pending);
    let computed_pending = std::mem::take(&mut extractions.computed_pending);
    let row_computed_pending = std::mem::take(&mut extractions.row_computed_pending);
    let mut recompute_function_ids: Vec<FunctionId> = Vec::new();
    let mut startup_init_ids: Vec<FunctionId> = Vec::new();
    let mut materialized: Vec<(BindingId, StateId, FunctionId)> = Vec::new();
    for pending in &computed_pending {
        let slot_id = StateId(stable_u32(&format!(
            "{}::state::__portable_computed::{}",
            module.app_name, pending.key
        )));
        if !state_ids.insert(slot_id) {
            return Err(unsupported(
                "computed slot identity",
                "computed state",
                "stable computed state ID collision",
            ));
        }
        if !used_binding_ids.insert(pending.binding) {
            return Err(unsupported(
                "computed slot identity",
                "computed state",
                "stable computed binding ID collision",
            ));
        }
        let initializer_constant = match zero_expr_for(&pending.result_ty, &portable_types) {
            Some(zero) => {
                let (constant, _) =
                    lower_constant_expr(&zero, &mut portable_types, &pending.result_ty)
                        .map_err(|why| unsupported("computed slot", "state initializer", &why))?
                        .ok_or_else(|| {
                            unsupported("computed slot", "state initializer", "no constant default")
                        })?;
                Some(push_constant(&mut constants, constant, "computed slot")?)
            }
            None => None,
        };
        state_slots.push(StateSlot {
            id: slot_id,
            declaration_owner: stable_u32(&format!("{}::owner::app", module.app_name)),
            type_fingerprint: fingerprint(pending.type_id),
            initializer_constant,
            dependencies: vec![pending.binding],
        });
        bindings.push(BindingDescriptor {
            id: pending.binding,
            type_fingerprint: fingerprint(pending.type_id),
            dependencies: Vec::new(),
        });
        materialized.push((pending.binding, slot_id, pending.function_id));
    }
    for pending in &derived_pending {
        if !pending.init_only {
            materialized.push((pending.binding, pending.slot.id, pending.function_id));
        }
    }
    let mut all_infos = function_infos.clone();
    for pending in &derived_pending {
        all_infos.insert(
            pending.function.name.clone(),
            FunctionInfo {
                id: pending.function_id,
                arguments: Vec::new(),
                result: Some(pending.slot.register_type.clone()),
                failure: None,
                task_body: None,
            },
        );
    }
    for pending in &computed_pending {
        all_infos.insert(
            pending.function.name.clone(),
            FunctionInfo {
                id: pending.function_id,
                arguments: Vec::new(),
                result: Some(pending.register_ty.clone()),
                failure: None,
                task_body: None,
            },
        );
    }
    for pending in &row_computed_pending {
        let mut arg_regs = Vec::with_capacity(pending.function.parameters.len());
        for param in &pending.function.parameters {
            let reg = portable_types.register_type(&param.ty).ok_or_else(|| {
                unsupported("row computed", "parameter type", "row parameter is not portable")
            })?;
            arg_regs.push(reg);
        }
        all_infos.insert(
            pending.function.name.clone(),
            FunctionInfo {
                id: pending.function_id,
                arguments: arg_regs,
                result: Some(pending.register_ty.clone()),
                failure: None,
                task_body: None,
            },
        );
    }
    let global_derived_by_binding: BTreeMap<BindingId, FunctionId> = derived_pending
        .iter()
        .filter(|pending| !pending.init_only)
        .map(|pending| (pending.binding, pending.function_id))
        .collect();
    for pending in &derived_pending {
        let info = all_infos
            .get(&pending.function.name)
            .expect("derived recompute info registered")
            .clone();
        let mut lowerer = FunctionLowerer::new(
            &pending.function,
            &info,
            &all_infos,
            &states,
            &module.app_name,
            &mut constants,
            &mut portable_types,
        )?;
        lowerer.scoped_states = pending.scoped_locals.clone();
        lowerer.props = pending.props.clone();
        lowerer.derived_by_binding = global_derived_by_binding.clone();
        lowerer.navigation = navigation.clone();
        let mut body = lowerer.lower()?;
        let spawned = lowerer.extra_functions;
        materialize_store(&mut body, pending.slot.id, &pending.function.name)?;
        functions.push(body);
        functions.extend(spawned);
        if pending.init_only {
            startup_init_ids.push(pending.function_id);
        } else {
            recompute_function_ids.push(pending.function_id);
        }
    }
    for pending in &computed_pending {
        let slot_id = materialized
            .iter()
            .find(|(binding, _, _)| *binding == pending.binding)
            .map(|(_, slot, _)| *slot)
            .expect("computed slot allocated above");
        let info = all_infos
            .get(&pending.function.name)
            .expect("computed recompute info registered")
            .clone();
        let mut lowerer = FunctionLowerer::new(
            &pending.function,
            &info,
            &all_infos,
            &states,
            &module.app_name,
            &mut constants,
            &mut portable_types,
        )?;
        lowerer.scoped_states = pending.scoped_locals.clone();
        lowerer.props = pending.props.clone();
        lowerer.derived_by_binding = global_derived_by_binding.clone();
        lowerer.navigation = navigation.clone();
        let mut body = lowerer.lower()?;
        let spawned = lowerer.extra_functions;
        materialize_store(&mut body, slot_id, &pending.function.name)?;
        functions.push(body);
        functions.extend(spawned);
        recompute_function_ids.push(pending.function_id);
    }
    for pending in &row_computed_pending {
        let info = all_infos
            .get(&pending.function.name)
            .expect("row computed info registered")
            .clone();
        let mut lowerer = FunctionLowerer::new(
            &pending.function,
            &info,
            &all_infos,
            &states,
            &module.app_name,
            &mut constants,
            &mut portable_types,
        )?;
        for param in &pending.function.parameters {
            lowerer.used_parameters.insert(param.name.clone());
        }
        lowerer.scoped_states = pending.scoped_locals.clone();
        lowerer.props = pending.props.clone();
        lowerer.derived_by_binding = global_derived_by_binding.clone();
        lowerer.navigation = navigation.clone();
        let body = lowerer.lower()?;
        let spawned = lowerer.extra_functions;
        functions.push(body);
        functions.extend(spawned);
    }
    let materialized_slots: BTreeSet<StateId> =
        materialized.iter().map(|(_, slot, _)| *slot).collect();
    insert_recompute_calls(&mut functions, &recompute_function_ids, &materialized_slots)?;
    patch_materialized_dependencies(&functions, &materialized, &mut bindings, &mut state_slots);

    // Button action functions are synthesized during render lowering, so add
    // their capability after every node callback has been lowered.
    let contains_async_entry = functions.iter().any(|function| {
        function
            .instructions
            .iter()
            .any(|instruction| matches!(instruction, Instruction::CallHostAsync { .. }))
    });
    if contains_async_entry {
        let capability = time_sleep_capability("portable async entry")?;
        if !capabilities.contains(&capability) {
            capabilities.push(capability);
            capabilities.sort_by_key(|capability| capability.id);
        }
    }
    let requires_abi3 = !capabilities.is_empty();
    if resource_descriptors.len() != image_resources.len() {
        return Err(unsupported(
            "portable resources",
            "image resource catalog",
            "every supplied image resource must be referenced by a supported Image node",
        ));
    }
    // Content catalogs are descriptor-only in this slice: they may be
    // unreferenced by templates, and their bytes travel in NXRS per
    // selected artifact. Insert after the image-reference check above.
    for (name, resource) in content_resources {
        let resource_id = portable_content_resource_id(&module.app_name, resource.kind, name).0;
        let descriptor = ResourceDescriptor {
            id: ResourceId(resource_id),
            media_type: resource.kind.media_type().to_owned(),
            byte_length: resource.byte_length,
            sha256: resource.sha256,
        };
        if let Some(previous) = resource_descriptors.insert(resource_id, descriptor.clone())
            && previous != descriptor
        {
            return Err(unsupported(
                "portable resources",
                "content resource identity",
                "stable ResourceId collision",
            ));
        }
    }

    let requires_abi5 = functions.iter().any(|function| {
        function.instructions.iter().any(|instruction| {
            matches!(
                instruction,
                Instruction::MakeRecord { .. }
                    | Instruction::GetField { .. }
                    | Instruction::MakeEnum { .. }
                    | Instruction::MakeList { .. }
                    | Instruction::ListLen { .. }
                    | Instruction::ListGet { .. }
                    | Instruction::GetEnumVariant { .. }
                    | Instruction::GetEnumPayload { .. }
            )
        })
    });
    // ABI 6: aggregate section-2 constants (state initializers),
    // payload-enum extraction opcodes, and section-4 extraction bindings.
    let requires_abi6 = constants.iter().any(Constant::is_aggregate)
        || templates.iter().any(|template| {
            template.nodes.iter().any(|node| {
                node.arguments
                    .iter()
                    .any(|arg| matches!(arg, TypedNodeValue::Extraction { .. }))
            })
        })
        || functions.iter().any(|function| {
            function.instructions.iter().any(|instruction| {
                matches!(
                    instruction,
                    Instruction::GetEnumVariant { .. } | Instruction::GetEnumPayload { .. }
                )
            })
        });
    // Merge extraction binding descriptors and their slot dependency edges
    // minted during render lowering into the section-3 schema.
    for slot in &mut state_slots {
        if let Some(additions) = extractions.slot_additions.get(&slot.id) {
            for binding in additions {
                if !slot.dependencies.contains(binding) {
                    slot.dependencies.push(*binding);
                }
            }
        }
    }
    bindings.extend(extractions.descriptors);
    // ABI 7: Style constants, ConcatString/comparison/extended-arithmetic
    // opcodes, and `Other`-kind conditional/component wrapper nodes.
    let requires_abi7 = constants
        .iter()
        .any(|constant| matches!(constant, Constant::Style(_)))
        || functions.iter().any(|function| {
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
        || templates.iter().any(|template| {
            template
                .nodes
                .iter()
                .any(|node| node.kind == BuiltinNodeKind::Other)
        });
    // ABI 8: range/set/map construction and access opcodes, spawn/cancel
    // task opcodes, TaskHandle/Set/Map descriptors, dynamic StyleField
    // arguments, item/section-item extraction modes, and the ABI 8
    // Other/FastList collection tags. Mirrors the program validator.
    let requires_abi8 = portable_types
        .descriptors
        .iter()
        .any(|descriptor| {
            matches!(
                descriptor.kind,
                TypeKind::TaskHandle | TypeKind::Set(_) | TypeKind::Map { .. }
            )
        })
        || capabilities
            .iter()
            .any(|capability| capability.stable_id.starts_with("plugin."))
        || functions.iter().any(|function| {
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
        || templates.iter().any(|template| {
            template.nodes.iter().any(|node| {
                fn arg_uses_abi8(value: &TypedNodeValue) -> bool {
                    match value {
                        TypedNodeValue::StyleField { .. } => true,
                        TypedNodeValue::Extraction { mode, .. } => matches!(
                            mode,
                            BindingMode::Item
                                | BindingMode::SectionItem
                                | BindingMode::RowIndexValue
                                | BindingMode::SectionIndexValue
                        ),
                        _ => false,
                    }
                }
                let tagged = matches!(node.kind, BuiltinNodeKind::Other)
                    && node.arguments.iter().any(|arg| {
                        matches!(arg, TypedNodeValue::I64(tag) if (10..=13).contains(tag) || (20..=27).contains(tag))
                    });
                let fastlist_tagged = matches!(node.kind, BuiltinNodeKind::FastList)
                    && node
                        .arguments
                        .get(1)
                        .is_some_and(|arg| matches!(arg, TypedNodeValue::I64(12 | 13)));
                tagged || fastlist_tagged || node.arguments.iter().any(arg_uses_abi8)
            })
        });
    // ABI 9: ListAppend (46) and throw/catch opcodes (47..=49), plus
    // the synthetic triple/result descriptors they ride with (record/
    // enum machinery is ABI 5/6, so the opcode scan is the gate), and
    // conditional dynamic style-field values (node-value tag 9).
    // Mirrors the program validator.
    fn arg_uses_conditional(value: &TypedNodeValue) -> bool {
        match value {
            TypedNodeValue::Conditional { .. } => true,
            TypedNodeValue::StyleField { value, .. } => arg_uses_conditional(value),
            _ => false,
        }
    }
    let requires_abi9 = functions.iter().any(|function| {
        function.instructions.iter().any(|instruction| {
            matches!(
                instruction,
                Instruction::ListAppend { .. }
                    | Instruction::Throw { .. }
                    | Instruction::EnterTry { .. }
                    | Instruction::ExitTry
            )
        })
    }) || templates.iter().any(|template| {
        template
            .nodes
            .iter()
            .any(|node| node.arguments.iter().any(arg_uses_conditional))
    });
    // ABI 10: optional values, sort/group by parallel keys, closure
    // values, and managed-heap objects (opcodes 50..=59), plus the
    // Class descriptors that ride them. Mirrors the program validator.
    let requires_abi10 = portable_types
        .descriptors
        .iter()
        .any(|descriptor| matches!(descriptor.kind, TypeKind::Class(_)))
        || functions.iter().any(|function| {
            function.instructions.iter().any(|instruction| {
                matches!(
                    instruction,
                    Instruction::MakeOptional { .. }
                        | Instruction::UnwrapOptional { .. }
                        | Instruction::OptionalIsSome { .. }
                        | Instruction::SortList { .. }
                        | Instruction::GroupList { .. }
                        | Instruction::MakeClosure { .. }
                        | Instruction::CallClosure { .. }
                        | Instruction::MakeObject { .. }
                        | Instruction::GetObjectField { .. }
                        | Instruction::SetObjectField { .. }
                )
            })
        });
    // ABI 11: pure String method opcodes and scalar display
    // conversions (opcodes 60..=70). Mirrors the program validator.
    let requires_abi11 = functions.iter().any(|function| {
        function.instructions.iter().any(|instruction| {
            matches!(
                instruction,
                Instruction::StringTrim { .. }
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
            )
        })
    });
    // ABI 12: Regex opcodes (87..=91). Mirrors the program validator.
    let requires_abi12 = functions.iter().any(|function| {
        function.instructions.iter().any(|instruction| {
            matches!(
                instruction,
                Instruction::RegexMatches { .. }
                    | Instruction::RegexFind { .. }
                    | Instruction::RegexFindAll { .. }
                    | Instruction::RegexFindAllStrings { .. }
                    | Instruction::RegexReplace { .. }
                    | Instruction::ShuffleList { .. }
                    | Instruction::RandomElement { .. }
                    | Instruction::SpawnTaskBackground { .. }
            )
        })
    }) || templates.iter().any(|template| {
        template.nodes.iter().any(|node| {
            (node.kind == BuiltinNodeKind::FastList
                && node
                    .arguments
                    .iter()
                    .any(|arg| matches!(arg, TypedNodeValue::I64(14 | 15))))
                || (node.kind == BuiltinNodeKind::Other
                    && matches!(node.arguments.first(), Some(TypedNodeValue::I64(28..=31))))
                || (node.kind == BuiltinNodeKind::Image
                    && (!node.child_slots.is_empty()
                        || !matches!(
                            node.arguments.first(),
                            Some(TypedNodeValue::Constant(idx))
                                if matches!(
                                    constants.get(*idx as usize),
                                    Some(Constant::String(s)) if s.starts_with("resource-")
                                )
                        )))
        })
    });
    // ABI 13 keeps tag 9 and its existing one-root child slot. A host must
    // render the labelled subtree, rather than flatten it to the old Text.
    let requires_abi13 = templates.iter().any(|template| {
        let link_labels: BTreeSet<_> = template
            .nodes
            .iter()
            .filter(|node| node.kind == BuiltinNodeKind::NavigationLink)
            .flat_map(|node| node.child_slots.iter().flatten().copied())
            .collect();
        template.nodes.iter().any(|node| {
            link_labels.contains(&node.id) && navigation_link::requires_rich_label(node, &constants)
        })
    });
    fn node_val_is_abi15(value: &TypedNodeValue) -> bool {
        match value {
            TypedNodeValue::Function(_) => true,
            TypedNodeValue::StyleField { value, .. } => node_val_is_abi15(value),
            TypedNodeValue::Conditional {
                condition,
                then_value,
                else_value,
            } => node_val_is_abi15(condition)
                || node_val_is_abi15(then_value)
                || node_val_is_abi15(else_value),
            _ => false,
        }
    }
    let requires_abi15 = !startup_init_ids.is_empty()
        || capabilities.iter().any(|capability| {
            let s = capability.stable_id.as_str();
            s.starts_with("nexa.core.")
                && !s.starts_with("nexa.core.time.")
                && !s.starts_with("nexa.core.log.")
        })
        || constants.iter().any(|c| {
            matches!(
                c,
                Constant::Style(s)
                    if [s.width, s.height, s.min_width, s.max_width, s.min_height, s.max_height]
                        .into_iter()
                        .flatten()
                        .any(|v| v < 0.0)
            )
        })
        || templates.iter().any(|template| {
            template.nodes.iter().any(|node| {
                node.arguments.iter().any(node_val_is_abi15)
                    || match node.kind {
                        BuiltinNodeKind::Other => {
                            matches!(
                                node.arguments.first(),
                                Some(TypedNodeValue::I64(tag)) if (40..=79).contains(tag) || *tag == 82
                            ) || (node.arguments.len() >= 3
                                && matches!(
                                    node.arguments.get(node.arguments.len() - 3),
                                    Some(TypedNodeValue::I64(84))
                                ))
                        }
                        BuiltinNodeKind::Button => node
                            .arguments
                            .iter()
                            .any(|a| matches!(a, TypedNodeValue::I64(80))),
                        BuiltinNodeKind::NavigationLink => node
                            .arguments
                            .iter()
                            .any(|a| matches!(a, TypedNodeValue::I64(81))),
                        BuiltinNodeKind::Image => node
                            .arguments
                            .iter()
                            .any(|a| matches!(a, TypedNodeValue::I64(83))),
                        BuiltinNodeKind::FastList => {
                            node.arguments.iter().any(|a| matches!(a, TypedNodeValue::I64(17)))
                                || node.arguments.windows(2).any(|pair| {
                                    matches!(
                                        pair,
                                        [TypedNodeValue::I64(16), TypedNodeValue::Constant(idx)]
                                            if matches!(constants.get(*idx as usize), Some(Constant::String(s)) if s.contains(";axis="))
                                    )
                                })
                        }
                        _ => false,
                    }
            })
        });
    let requires_abi14 = !requires_abi15
        && (capabilities.iter().any(|capability| {
            capability
                .stable_id
                .starts_with("component-ref.nexa-fast-list-ref.")
        }) || templates.iter().any(|template| {
            template.nodes.iter().any(|node| {
                node.kind == BuiltinNodeKind::FastList
                    && node.arguments.windows(2).any(|pair| {
                        matches!(pair, [TypedNodeValue::I64(16), TypedNodeValue::Constant(_)])
                    })
            })
        }));
    let types_and_constants = TypesAndConstants {
        types: std::mem::take(&mut portable_types.descriptors),
        constants,
    };
    let mut extensions = Vec::new();
    if !recompute_function_ids.is_empty() {
        extensions.push(nexa_program::ExtensionSection {
            kind: 9,
            payload: recompute_function_ids
                .iter()
                .flat_map(|id| id.0.to_le_bytes())
                .collect(),
        });
    }
    if !startup_init_ids.is_empty() {
        extensions.push(nexa_program::ExtensionSection {
            kind: 10,
            payload: startup_init_ids
                .iter()
                .flat_map(|id| id.0.to_le_bytes())
                .collect(),
        });
    }
    let program = PortableProgram {
        manifest: Manifest {
            app_identity: module.app_name.clone(),
            minimum_runtime_abi: if requires_abi15 {
                UNIVERSAL_OTA_RUNTIME_ABI
            } else if requires_abi14 {
                FAST_LIST_EXTENDED_RUNTIME_ABI
            } else if requires_abi13 {
                RICH_NAVIGATION_LINK_RUNTIME_ABI
            } else if requires_abi12 {
                12
            } else if requires_abi11 {
                11
            } else if requires_abi10 {
                10
            } else if requires_abi9 {
                9
            } else if requires_abi8 {
                8
            } else if requires_abi7 {
                7
            } else if requires_abi6 {
                6
            } else if requires_abi5 {
                5
            } else if requires_abi4 {
                4
            } else if requires_abi3 {
                3
            } else if requires_abi2 {
                2
            } else {
                1
            },
            semantic_contract_version: 1,
            section_digests: Vec::new(),
        },
        types_and_constants,
        state_schema: StateSchema {
            slots: state_slots,
            bindings,
        },
        templates,
        functions,
        capabilities,
        resources: resource_descriptors.into_values().collect(),
        source_map: None,
        extensions,
    };
    program
        .validate()
        .map_err(|error| PortableCompileError::InvalidProgram(error.to_string()))?;
    let declarations = declaration_registry(module, &program)?;
    program
        .validate_declarations(&declarations)
        .map_err(|error| PortableCompileError::InvalidProgram(error.to_string()))?;
    Ok(PortableCompilation {
        program,
        declarations,
    })
}

/// Produce a zero/default `Constant` directly for any portable IR type.
fn zero_constant_for(ty: &Type, types: &mut PortableTypes) -> Option<Constant> {
    match ty {
        Type::String => Some(Constant::String(String::new())),
        Type::Bool => Some(Constant::Bool(false)),
        Type::Bytes => Some(Constant::Bytes(Vec::new())),
        Type::Numeric(n) => Some(zero_constant(*n)),
        Type::Array(_) | Type::Set(_) | Type::Map(_, _) => Some(Constant::List(Vec::new())),
        Type::Optional(inner) if **inner == Type::TaskHandle => Some(Constant::I64(0)),
        Type::Optional(_) => Some(Constant::Optional(None)),
        Type::TaskHandle | Type::ComponentRef { .. } => Some(Constant::I64(0)),
        Type::Plugin { namespace, name } if namespace == "Regex" && name == "Regex" => {
            Some(Constant::String(String::new()))
        }
        Type::Plugin { name, .. } if !types.enum_ids.contains_key(name) => Some(Constant::I64(0)),
        Type::Enum(name) => {
            let type_id = types.descriptor_id(&Type::Enum(name.clone()))?;
            let payloads = types.enum_payloads.get(&type_id).cloned().unwrap_or_default();
            if let Some((idx, _)) = payloads.iter().enumerate().find(|(_, p)| p.is_none()) {
                return Some(Constant::Enum {
                    type_id,
                    variant: idx as u32,
                    payload: None,
                });
            }
            let first_payload_ty = payloads.first()?.as_ref()?.clone();
            let payload_val = zero_constant_for(&first_payload_ty, types)?;
            Some(Constant::Enum {
                type_id,
                variant: 0,
                payload: Some(Box::new(payload_val)),
            })
        }
        Type::Struct { name, fields } => {
            let type_id = *types.struct_ids.get(name)?;
            let mut out = Vec::with_capacity(fields.len());
            for (_, fty) in fields {
                out.push(zero_constant_for(fty, types)?);
            }
            Some(Constant::Record {
                type_id,
                fields: out,
            })
        }
        Type::Icon => {
            let type_id = types.icon_descriptor();
            Some(Constant::Record {
                type_id,
                fields: vec![
                    Constant::String("system".to_owned()),
                    Constant::String(String::new()),
                    Constant::String(String::new()),
                    Constant::String(String::new()),
                    Constant::F64(0.0),
                ],
            })
        }
        Type::NetworkResponse => {
            let type_id = types.network_response_descriptor();
            Some(Constant::Record {
                type_id,
                fields: vec![
                    Constant::I32(0),
                    Constant::String(String::new()),
                    Constant::List(Vec::new()),
                ],
            })
        }
        Type::Pair(a, b) => {
            let aid = types.descriptor_id(a)?;
            let bid = types.descriptor_id(b)?;
            let pair_id = types.pair_descriptor(aid, bid);
            Some(Constant::Record {
                type_id: pair_id,
                fields: vec![zero_constant_for(a, types)?, zero_constant_for(b, types)?],
            })
        }
        Type::Triple(a, b, c) => {
            let aid = types.descriptor_id(a)?;
            let bid = types.descriptor_id(b)?;
            let cid = types.descriptor_id(c)?;
            let triple_id = types.triple_descriptor(aid, bid, cid);
            Some(Constant::Record {
                type_id: triple_id,
                fields: vec![
                    zero_constant_for(a, types)?,
                    zero_constant_for(b, types)?,
                    zero_constant_for(c, types)?,
                ],
            })
        }
        Type::Result(ok, err) => {
            let ok_id = types.descriptor_id(ok)?;
            let err_id = types.descriptor_id(err)?;
            let result_id = types.result_descriptor(ok_id, err_id);
            Some(Constant::Enum {
                type_id: result_id,
                variant: 0,
                payload: Some(Box::new(zero_constant_for(ok, types)?)),
            })
        }
        Type::Signal(inner) => zero_constant_for(inner, types),
        _ => None,
    }
}

/// Zero/default constant expression for a type, used as the initializer
/// of screen-parameter slots (navigation arguments overwrite them).
fn zero_expr_for(ty: &Type, types: &PortableTypes) -> Option<Expr> {
    match ty {
        Type::String => Some(Expr::String(String::new())),
        Type::Bool => Some(Expr::Bool(false)),
        Type::Numeric(NumericType::Int32) => Some(Expr::Number {
            raw: "0".to_owned(),
            ty: NumericType::Int32,
        }),
        Type::Numeric(NumericType::Int64) => Some(Expr::Number {
            raw: "0".to_owned(),
            ty: NumericType::Int64,
        }),
        Type::Numeric(NumericType::Float64) => Some(Expr::Number {
            raw: "0.0".to_owned(),
            ty: NumericType::Float64,
        }),
        Type::Array(_) => Some(Expr::Array(Vec::new())),
        Type::Set(_) => Some(Expr::Set(Vec::new())),
        Type::Map(_, _) => Some(Expr::Map(Vec::new())),
        Type::TaskHandle => Some(Expr::Null(Type::TaskHandle)),
        Type::Optional(_) => Some(Expr::Null(ty.clone())),
        Type::Bytes => Some(Expr::BytesFromArray {
            values: Box::new(Expr::Array(Vec::new())),
        }),
        Type::Icon => Some(Expr::Icon(Box::new(nexa_ir::IconSpec {
            source: IconSource::System(nexa_ir::SystemIcon::Shared("add".to_owned())),
            description: None,
            size: None,
            color: None,
            layer_colors: Vec::new(),
        }))),
        Type::Enum(name) => {
            let type_id = *types.enum_ids.get(name)?;
            let first_case = types.enum_cases.get(&type_id)?.first()?.clone();
            if types
                .enum_payloads
                .get(&type_id)
                .and_then(|payloads| payloads.first())
                .cloned()
                .flatten()
                .is_some()
            {
                return None;
            }
            Some(Expr::EnumValue {
                enum_name: name.clone(),
                case_name: first_case,
            })
        }
        Type::Struct { name, fields } => {
            let mut arguments = Vec::with_capacity(fields.len());
            for (_, field_ty) in fields {
                arguments.push(zero_expr_for(field_ty, types)?);
            }
            Some(Expr::Call {
                name: name.clone(),
                arguments,
                return_type: ty.clone(),
                is_async: false,
                is_throwing: false,
                is_constructor: true,
            })
        }
        Type::Pair(first, second) => Some(Expr::Pair(
            Box::new(zero_expr_for(first, types)?),
            Box::new(zero_expr_for(second, types)?),
        )),
        Type::Triple(first, second, third) => Some(Expr::Triple(
            Box::new(zero_expr_for(first, types)?),
            Box::new(zero_expr_for(second, types)?),
            Box::new(zero_expr_for(third, types)?),
        )),
        Type::Result(ok, err) => Some(Expr::ResultOk {
            value: Box::new(zero_expr_for(ok, types)?),
            value_type: (**ok).clone(),
            error_type: (**err).clone(),
        }),
        _ => None,
    }
}

/// Allocate one screen-local or component-instance-local state slot.
/// `id_key`/`binding_key` are the full stable-hash inputs documented on
/// [`RenderScope`]; `owner` is the declaration-owner hash shared by every
/// instance of the declaring screen/component.
#[allow(clippy::too_many_arguments)]
fn allocate_scoped_state(
    state: &nexa_ir::State,
    owner: u32,
    id_key: &str,
    binding_key: &str,
    types: &mut PortableTypes,
    constants: &mut Vec<Constant>,
    slots: &mut Vec<StateSlot>,
    bindings: &mut Vec<BindingDescriptor>,
    used_state_ids: &mut BTreeSet<StateId>,
    used_binding_ids: &mut BTreeSet<BindingId>,
    registry: &mut ExtractionRegistry,
    path: &str,
) -> Result<StateInfo, PortableCompileError> {
    let type_id = types.descriptor_id(&state.ty).ok_or_else(|| {
        unsupported(
            path,
            "scoped state type",
            "only Bool, String, Int32, Int64, Float64, record, enum, and list state slots are supported",
        )
    })?;
    let register_type = types.register_type(&state.ty).ok_or_else(|| {
        unsupported(
            path,
            "scoped state type",
            "state type is outside the portable subset",
        )
    })?;
    let id = StateId(stable_u32(id_key));
    if !used_state_ids.insert(id) {
        return Err(unsupported(
            path,
            "scoped state identity",
            "stable scoped state ID collision",
        ));
    }
    let binding = BindingId(stable_u32(binding_key));
    if binding.0 == 0 || !used_binding_ids.insert(binding) {
        return Err(unsupported(
            path,
            "scoped state identity",
            "stable scoped binding ID collision",
        ));
    }
    // Derived states materialize through a synthesized recompute
    // function (Wave 1 computed bindings): the slot starts at the
    // type default and the recompute function overwrites it on every
    // mutating-function exit and on every statement read.
    let (initializer, needs_startup_init) = if matches!(state.ty, Type::ComponentRef { .. }) {
        (
            Some((
                Constant::I64(component_ref_state_token(id.0)),
                RegisterType::I64,
            )),
            false,
        )
    } else if state.derived {
        (
            zero_constant_for(&state.ty, types).map(|c| (c, register_type.clone())),
            false,
        )
    } else {
        match lower_constant_expr(&state.initial, types, &state.ty) {
            Ok(val) => (val, false),
            Err(_) => (
                zero_constant_for(&state.ty, types).map(|c| (c, register_type.clone())),
                true,
            ),
        }
    };
    if initializer
        .as_ref()
        .is_some_and(|(_, ty)| ty != &register_type)
    {
        return Err(unsupported(
            path,
            "scoped state initializer",
            "initializer type does not match the state type",
        ));
    }
    let initializer_constant = match initializer {
        Some((constant, _)) => Some(push_constant(constants, constant, path)?),
        None => None,
    };
    let type_fingerprint = fingerprint(type_id);
    slots.push(StateSlot {
        id,
        declaration_owner: owner,
        type_fingerprint,
        initializer_constant,
        dependencies: vec![binding],
    });
    bindings.push(BindingDescriptor {
        id: binding,
        type_fingerprint,
        dependencies: vec![id],
    });
    let info = StateInfo {
        id,
        binding,
        register_type,
        type_id,
    };
    if state.derived || needs_startup_init {
        if state.derived {
            registry.derived_bindings.insert(binding);
        }
        registry.used_ids.insert(binding);
        let prefix = if state.derived {
            "__portable_derived_"
        } else {
            "__portable_init_"
        };
        let function_name = format!("{prefix}{}", stable_u32(id_key));
        registry.derived_pending.push(PendingDerived {
            function: nexa_ir::Function {
                name: function_name,
                receiver: None,
                class_initializers: Vec::new(),
                is_async: false,
                is_throwing: false,
                failure_type: None,
                parameters: Vec::new(),
                locals: Vec::new(),
                return_type: state.ty.clone(),
                body: state.initial.clone(),
                body_actions: None,
            },
            function_id: FunctionId(stable_u32(&format!("derived-function::{id_key}::{prefix}"))),
            slot: info.clone(),
            binding,
            scoped_locals: BTreeMap::new(),
            props: BTreeMap::new(),
            scope_tag: String::new(),
            init_only: needs_startup_init,
        });
    }
    Ok(info)
}

fn screen_state_owner(app: &str, screen: &str) -> DeclarationId {
    DeclarationId(stable_u32(&format!("{app}::owner::screen::{screen}")))
}

fn screen_state_key(app: &str, screen: &str, name: &str) -> String {
    format!("{app}::screen-state::{screen}::{name}")
}

fn declaration_registry(
    module: &Module,
    program: &PortableProgram,
) -> Result<BTreeMap<DeclarationId, Declaration>, PortableCompileError> {
    let mut declarations = BTreeMap::new();
    let app = &module.app_name;

    for function in &program.functions {
        let declaration_id = DeclarationId(stable_u32(&format!(
            "{app}::declaration::function::{}",
            function.id.0
        )));
        insert_declaration(
            &mut declarations,
            declaration_id,
            Declaration::Function(function.id),
            format!("function id {}", function.id.0),
        )?;
    }

    for template in &program.templates {
        let name = if module.screens.is_empty() {
            "root"
        } else {
            module
                .screens
                .iter()
                .find(|screen| u32::try_from(screen.id.0).is_ok_and(|id| id == template.id.0))
                .map(|screen| screen.name.as_str())
                .ok_or_else(|| {
                    unsupported(
                        "portable template registry",
                        "template identity",
                        "portable template does not map to a declared screen",
                    )
                })?
        };
        let declaration_id =
            DeclarationId(stable_u32(&format!("{app}::declaration::template::{name}")));
        insert_declaration(
            &mut declarations,
            declaration_id,
            Declaration::Template(template.id),
            format!("template `{name}`"),
        )?;
    }

    for state in module.states.iter().chain(module.globals.iter()) {
        let state_id = StateId(stable_u32(&format!("{app}::state::{}", state.name)));
        let declaration_id = DeclarationId(stable_u32(&format!(
            "{app}::declaration::state::{}",
            state.name
        )));
        insert_declaration(
            &mut declarations,
            declaration_id,
            Declaration::State(state_id),
            format!("state `{}`", state.name),
        )?;
    }

    // Screen-local states (component-instance states are site-minted during
    // render lowering and are identified by their section-3 slots; the
    // dev registry only carries declaration-stable identities).
    for screen in &module.screens {
        // ABI 8 screen parameters share the screen-state identity scheme.
        for parameter in &screen.parameters {
            let state_id = StateId(stable_u32(&screen_state_key(
                app,
                &screen.name,
                &parameter.name,
            )));
            let declaration_id = DeclarationId(stable_u32(&format!(
                "{app}::declaration::state::screen::{}::{}",
                screen.name, parameter.name
            )));
            insert_declaration(
                &mut declarations,
                declaration_id,
                Declaration::State(state_id),
                format!("screen `{}` parameter `{}`", screen.name, parameter.name),
            )?;
        }
        for state in &screen.states {
            let state_id = StateId(stable_u32(&screen_state_key(
                app,
                &screen.name,
                &state.name,
            )));
            let declaration_id = DeclarationId(stable_u32(&format!(
                "{app}::declaration::state::screen::{}::{}",
                screen.name, state.name
            )));
            insert_declaration(
                &mut declarations,
                declaration_id,
                Declaration::State(state_id),
                format!("screen `{}` state `{}`", screen.name, state.name),
            )?;
        }
    }

    Ok(declarations)
}

fn project_route_catalog_v1(
    module: &Module,
    compilation: &PortableCompilation,
) -> Result<RouteCatalogV1, PortableCompileError> {
    let invalid =
        |reason: &str| PortableCompileError::InvalidProgram(format!("route catalog: {reason}"));
    let [Node::NavigationStack { root, .. }] = module.body.as_slice() else {
        return Err(invalid("typed screen module has no root stack"));
    };
    let declaration_by_template: BTreeMap<_, _> = compilation
        .declarations
        .iter()
        .filter_map(|(id, entry)| match entry {
            Declaration::Template(template) => Some((*template, *id)),
            _ => None,
        })
        .collect();
    let root_template =
        TemplateId(u32::try_from(root.0).map_err(|_| invalid("root template ID is out of range"))?);
    let root = *declaration_by_template
        .get(&root_template)
        .ok_or_else(|| invalid("root template has no stable declaration"))?;
    let state_slots: BTreeMap<_, _> = compilation
        .program
        .state_schema
        .slots
        .iter()
        .map(|slot| (slot.id, slot))
        .collect();
    let mut screens = BTreeMap::new();
    for screen in &module.screens {
        let template = TemplateId(
            u32::try_from(screen.id.0)
                .map_err(|_| invalid("screen template ID is out of range"))?,
        );
        let screen_declaration = *declaration_by_template
            .get(&template)
            .ok_or_else(|| invalid("screen template has no stable declaration"))?;
        let owner = screen_state_owner(&module.app_name, &screen.name);
        let mut parameters = Vec::with_capacity(screen.parameters.len());
        for parameter in &screen.parameters {
            let declaration = StateId(stable_u32(&screen_state_key(
                &module.app_name,
                &screen.name,
                &parameter.name,
            )));
            let slot = state_slots
                .get(&declaration)
                .filter(|slot| slot.declaration_owner == owner.0)
                .ok_or_else(|| invalid("screen parameter has no matching compiled state slot"))?;
            parameters.push(RouteParameterV1 {
                owner,
                declaration,
                fingerprint: TypeFingerprint(slot.type_fingerprint),
            });
        }
        screens.insert(
            screen_declaration,
            RouteScreenV1 {
                template,
                parameters,
            },
        );
    }
    let mut allowed_edges = BTreeSet::new();
    for template in &compilation.program.templates {
        let source = *declaration_by_template
            .get(&template.id)
            .ok_or_else(|| invalid("link source template has no stable declaration"))?;
        for link in template
            .nodes
            .iter()
            .filter(|node| node.kind == BuiltinNodeKind::NavigationLink)
        {
            let Some(TypedNodeValue::I64(destination)) = link.arguments.first() else {
                return Err(invalid("link destination does not encode a template ID"));
            };
            let target_template = TemplateId(
                u32::try_from(*destination)
                    .map_err(|_| invalid("link destination template ID is out of range"))?,
            );
            let target = *declaration_by_template
                .get(&target_template)
                .ok_or_else(|| invalid("link destination template has no stable declaration"))?;
            allowed_edges.insert((source, target));
        }
    }
    let catalog = RouteCatalogV1 {
        app_identity: module.app_name.clone(),
        root,
        screens,
        allowed_edges,
    };
    catalog
        .validate()
        .map_err(|error| invalid(&format!("invalid structure: {error:?}")))?;
    Ok(catalog)
}

fn insert_declaration(
    declarations: &mut BTreeMap<DeclarationId, Declaration>,
    id: DeclarationId,
    declaration: Declaration,
    path: String,
) -> Result<(), PortableCompileError> {
    if declarations.insert(id, declaration).is_some() {
        return Err(unsupported(
            &path,
            "declaration identity",
            "stable declaration ID collision",
        ));
    }
    Ok(())
}

fn validate_module_scope(_module: &Module) -> Result<(), PortableCompileError> {
    Ok(())
}

fn portable_screen_order(module: &Module) -> Result<Option<Vec<&Screen>>, PortableCompileError> {
    if module.screens.is_empty() {
        return Ok(None);
    }

    let (root, stack_configuration_supported) = match module.body.as_slice() {
        [
            Node::NavigationStack {
                root,
                arguments,
                ..
            },
        ] => (
            *root,
            // ABI 8/15: root-screen arguments match screen parameters,
            // and extended stack chrome rides an ABI 15 root marker node.
            arguments.is_empty()
                || module
                    .screens
                    .iter()
                    .find(|screen| screen.id == *root)
                    .is_some_and(|screen| screen.parameters.len() == arguments.len()),
        ),
        _ => {
            return Err(unsupported(
                "module.body",
                "NavigationStack",
                "screen programs require exactly one top-level NavigationStack",
            ));
        }
    };

    let mut screens = module.screens.iter().collect::<Vec<_>>();
    let mut ids = BTreeSet::new();
    for screen in &screens {
        let path = format!("screen `{}`", screen.name);
        let id = u32::try_from(screen.id.0).map_err(|_| {
            unsupported(
                &path,
                "screen identity",
                "ScreenId cannot be represented by the portable TemplateId",
            )
        })?;
        if !ids.insert(id) {
            return Err(unsupported(&path, "screen identity", "duplicate ScreenId"));
        }
        // ABI 8: screen parameters lower to per-screen state-like slots
        // (zero/default initializers; navigation arguments overwrite
        // them through the host session before the screen mounts).
        // Screen onFocus/onBlur lower to entry functions alongside
        // onAppear/onDisappear in `synthetic_hook_functions`.
        // Screen return values ride a typed navigation result channel
        // (`navigation.push-for-result.<screen>` /
        // `navigation.back-with-result.<screen>` capabilities, ABI 1):
        // `Navigation.pushForResult` suspends the caller on the push
        // capability; `Navigation.back(result:)` on the destination
        // delivers the typed value through the host session to the
        // suspended continuation as an `Optional` result. The declared
        // return type's register representability is validated during
        // screen-state allocation in `lower_portable_with_declarations_and_all_resources`.
        // ABI 12: status-bar / navigation-title configuration rides
        // screen-template marker nodes (Other tags 28/29) emitted
        // during template assembly below.
    }
    if !stack_configuration_supported {
        return Err(unsupported(
            "module.body[0]",
            "NavigationStack configuration",
            "only the default NavigationStack configuration is supported (root screen parameters take their default slot values)",
        ));
    }
    let root_id = u32::try_from(root.0).map_err(|_| {
        unsupported(
            "module.body[0]",
            "NavigationStack root",
            "root ScreenId cannot be represented by the portable TemplateId",
        )
    })?;
    if !ids.contains(&root_id) {
        return Err(unsupported(
            "module.body[0]",
            "NavigationStack root",
            "root ScreenId does not identify a declared screen",
        ));
    }
    screens.sort_by_key(|screen| screen.id.0);
    let Some(root_index) = screens.iter().position(|screen| screen.id == root) else {
        return Err(unsupported(
            "module.body[0]",
            "NavigationStack root",
            "root ScreenId does not identify a declared screen",
        ));
    };
    let root_screen = screens.remove(root_index);
    screens.insert(0, root_screen);
    Ok(Some(screens))
}

/// Lower app/screen `onAppear`/`onDisappear` bodies to ordinary portable
/// entry functions. Render-template wire records have no lifecycle slots, so
/// hooks stay unreferenced functions with the same stable-ID derivation as
/// named functions (`{app}::function::{synthetic name}`); hosts invoke them
/// at mount/unmount through the normal VM entry boundary. Async `onAppear`
/// reuses the generalized async-entry lowering; other hook actions remain
/// bounded by the sync/async validators and fail closed there.
fn synthetic_hook_functions(
    module: &Module,
    screens: Option<&[&Screen]>,
) -> Result<Vec<Function>, PortableCompileError> {
    fn hook(name: String, is_async: bool, actions: &[Action]) -> Function {
        Function {
            name,
            receiver: None,
            class_initializers: Vec::new(),
            is_async,
            is_throwing: false,
            failure_type: None,
            parameters: Vec::new(),
            locals: Vec::new(),
            return_type: Type::Void,
            body: Expr::Bool(false),
            body_actions: Some(actions.to_vec()),
        }
    }
    let mut out = Vec::new();
    if let Some(actions) = &module.on_appear {
        out.push(hook(
            "__portable_app_on_appear".to_owned(),
            module.on_appear_async,
            actions,
        ));
    }
    if let Some(actions) = &module.on_disappear {
        out.push(hook(
            "__portable_app_on_disappear".to_owned(),
            false,
            actions,
        ));
    }
    // Module lifecycle hooks lower to ordinary synchronous entry functions
    // invoked by the host at the corresponding app-lifecycle transition,
    // exactly like onAppear/onDisappear above. Their actions are bounded
    // by the same sync action subset and fail closed outside it.
    if let Some(actions) = &module.on_active {
        out.push(hook("__portable_app_on_active".to_owned(), false, actions));
    }
    if let Some(actions) = &module.on_inactive {
        out.push(hook(
            "__portable_app_on_inactive".to_owned(),
            false,
            actions,
        ));
    }
    if let Some(actions) = &module.on_background {
        out.push(hook(
            "__portable_app_on_background".to_owned(),
            false,
            actions,
        ));
    }
    for task in &module.background_tasks {
        out.push(hook(
            format!("__portable_background_task_{}", task.name),
            false,
            &task.actions,
        ));
    }
    if let Some(screens) = screens {
        for screen in screens {
            if let Some(actions) = &screen.on_appear {
                out.push(hook(
                    format!("__portable_screen_{}_on_appear", screen.name),
                    screen.on_appear_async,
                    actions,
                ));
            }
            if let Some(actions) = &screen.on_disappear {
                out.push(hook(
                    format!("__portable_screen_{}_on_disappear", screen.name),
                    false,
                    actions,
                ));
            }
            if let Some(actions) = &screen.on_focus {
                out.push(hook(
                    format!("__portable_screen_{}_on_focus", screen.name),
                    false,
                    actions,
                ));
            }
            if let Some(actions) = &screen.on_blur {
                out.push(hook(
                    format!("__portable_screen_{}_on_blur", screen.name),
                    false,
                    actions,
                ));
            }
            if let Some(nav_title) = &screen.navigation_title
                && let Some(searchable_var) = &nav_title.searchable
            {
                out.push(Function {
                    name: format!("__portable_screen_{}_on_search_change", screen.name),
                    receiver: None,
                    class_initializers: Vec::new(),
                    is_async: false,
                    is_throwing: false,
                    failure_type: None,
                    parameters: vec![nexa_ir::FunctionParameter {
                        name: "__value".to_owned(),
                        ty: Type::String,
                    }],
                    locals: Vec::new(),
                    return_type: Type::Void,
                    body: Expr::Bool(false),
                    body_actions: Some(vec![Action::Assign {
                        name: searchable_var.clone(),
                        value: Expr::Local("__value".to_owned(), Type::String),
                    }]),
                });
            }
        }
    }
    Ok(out)
}

fn collect_function_info(
    module: &Module,
    hook_functions: &[Function],
    types: &mut PortableTypes,
    awaited: &BTreeSet<String>,
) -> Result<BTreeMap<String, FunctionInfo>, PortableCompileError> {
    let mut output = BTreeMap::new();
    let mut ids = BTreeSet::new();
    let declared_count = module.functions.len();
    for (index, function) in module
        .functions
        .iter()
        .chain(hook_functions.iter())
        .enumerate()
    {
        let path = format!("function `{}`", function.name);
        let is_awaited_helper = awaited.contains(&function.name);
        // Declared async functions are only ever invoked by `await`
        // from other functions, never by the host directly, so the
        // startable-entry restrictions (Void result, scalar-only
        // parameters, at least one suspension) apply solely to the
        // synthesized hook/task-launch entries. An uncalled declared
        // async function is dead code and must not reject the whole
        // program — AOT compiles it freely.
        let synthesized_entry = index >= declared_count;
        let helper_treatment = !synthesized_entry || is_awaited_helper;
        if function.is_async {
            validate_async_body(function, helper_treatment)?;
        }
        // ABI 10/11: user-class methods (sync or async) lower with
        // the receiver as register 0 (a managed-heap handle) that the
        // VM call-stack suspension preserves across awaits; stored-
        // property initializers evaluate at construction. Other
        // receiver forms remain precise blockers.
        let user_class_method = matches!(function.receiver, Some(Type::Class { .. }));
        if (function.receiver.is_some() && !user_class_method)
            || (function.is_async && synthesized_entry && !function.locals.is_empty())
        {
            return Err(unsupported(
                &path,
                "function form",
                "only functions without receivers (or user-class methods with the receiver as register 0) are supported; async entries remain the scalar subset, while awaited async helpers may use the full register types",
            ));
        }
        // Throwing functions (sync and async) carry a typed failure
        // payload register type that catch handlers bind.
        let failure = if function.is_throwing {
            // Untyped `throws` (the free-function form) carries a
            // String failure payload by convention: typed failure
            // types exist only on component-ref methods, which this
            // subset rejects for their receiver form anyway.
            let failure_type = function.failure_type.as_ref().unwrap_or(&Type::String);
            Some(types.register_type(failure_type).ok_or_else(|| {
                unsupported(
                    &path,
                    "failure type",
                    "failure payload type is outside the portable subset",
                )
            })?)
        } else {
            None
        };
        let mut arguments = Vec::with_capacity(function.parameters.len() + 1);
        // ABI 10: a user-class receiver binds register 0; declared
        // parameters follow it (see `FunctionLowerer::new`).
        if let Some(receiver) = &function.receiver {
            let receiver_ty = types.register_type(receiver).ok_or_else(|| {
                unsupported(
                    &path,
                    "receiver type",
                    "receiver type is outside the portable subset",
                )
            })?;
            arguments.push(receiver_ty);
        }
        for parameter in &function.parameters {
            // Startable async entries keep the scalar-only parameter
            // subset; synchronous functions, declared async functions,
            // and awaited async helpers accept the full ABI 5/8
            // register types.
            let resolved = if function.is_async && synthesized_entry {
                portable_type(&parameter.ty).map(|(ty, _)| ty)
            } else {
                types.register_type(&parameter.ty)
            };
            let Some(ty) = resolved else {
                return Err(unsupported(
                    &path,
                    "parameter type",
                    &format!(
                        "parameter `{}` type is outside the portable subset",
                        parameter.name
                    ),
                ));
            };
            arguments.push(ty);
        }
        let result = if function.return_type == Type::Void {
            None
        } else {
            let resolved = if function.is_async && synthesized_entry {
                portable_type(&function.return_type).map(|(ty, _)| ty)
            } else {
                types.register_type(&function.return_type)
            };
            let Some(result) = resolved else {
                return Err(unsupported(
                    &path,
                    "return type",
                    if function.is_async && synthesized_entry {
                        "startable async entries must return Void"
                    } else {
                        "result type is outside the portable subset"
                    },
                ));
            };
            Some(result)
        };
        let id = FunctionId(stable_u32(&format!(
            "{}::function::{}",
            module.app_name, function.name
        )));
        if !ids.insert(id) {
            return Err(unsupported(
                &path,
                "function identity",
                "stable function ID collision",
            ));
        }
        let task_body = if function.name.contains("task_launch_")
            || function.name.contains("event_callback_")
        {
            function.body_actions.clone()
        } else {
            None
        };
        if output
            .insert(
                function.name.clone(),
                FunctionInfo {
                    id,
                    arguments,
                    result,
                    failure,
                    task_body,
                },
            )
            .is_some()
        {
            return Err(unsupported(
                &path,
                "function declaration",
                "duplicate function name",
            ));
        }
    }
    Ok(output)
}

/// Synthesize one spawnable function per distinct `Task.launch` body
/// (ABI 8). Bodies are matched back to launch sites by action-list
/// equality in `FunctionInfo::task_body`. Non-Main executors fail here
/// with a precise diagnostic; launches capturing enclosing locals fail
/// at their lowering site, where the lexical scope is known.
fn infer_event_param_type(actions: &[Action], param: &str) -> Type {
    let mut found = None;
    nexa_ir::walk::walk_actions(actions, &mut |expr| {
        if found.is_none()
            && let Expr::Local(name, ty) | Expr::State(name, ty) = expr
            && name == param
        {
            found = Some(ty.clone());
        }
    });
    found.unwrap_or(Type::String)
}

fn collect_task_launch_functions(
    module: &Module,
    hook_functions: &[Function],
) -> Result<Vec<Function>, PortableCompileError> {
    let mut bodies: Vec<(Option<String>, Vec<Action>)> = Vec::new();
    let mut event_callbacks: Vec<(Option<String>, Vec<(String, Type)>, Vec<Action>)> = Vec::new();
    let visit_actions = |screen: Option<String>,
                         actions: &[Action],
                         bodies: &mut Vec<(Option<String>, Vec<Action>)>,
                         events: &mut Vec<(Option<String>, Vec<(String, Type)>, Vec<Action>)>| {
        nexa_ir::walk::walk_action_tree(actions, &mut |action| match action {
            Action::TaskLaunch { actions, .. } => {
                if !bodies
                    .iter()
                    .any(|(s, existing)| s == &screen && existing == actions)
                {
                    bodies.push((screen.clone(), actions.clone()));
                }
            }
            Action::NetworkStatusSubscribe { parameter, actions } => {
                let params = vec![(parameter.clone(), Type::Bool)];
                if !events
                    .iter()
                    .any(|(s, _, existing)| s == &screen && existing == actions)
                {
                    events.push((screen.clone(), params, actions.clone()));
                }
            }
            Action::NativeEventSubscribe {
                parameters,
                actions,
                ..
            } => {
                let params = parameters
                    .iter()
                    .map(|p| (p.clone(), infer_event_param_type(actions, p)))
                    .collect();
                if !events
                    .iter()
                    .any(|(s, _, existing)| s == &screen && existing == actions)
                {
                    events.push((screen.clone(), params, actions.clone()));
                }
            }
            _ => {}
        });
    };
    let screen_names: Vec<String> = module.screens.iter().map(|s| s.name.clone()).collect();
    for function in module.functions.iter().chain(hook_functions.iter()) {
        if let Some(actions) = &function.body_actions {
            let screen = function
                .name
                .strip_prefix("__portable_screen_")
                .and_then(|rest| {
                    screen_names
                        .iter()
                        .find(|name| rest.starts_with(&format!("{name}_on_")))
                        .cloned()
                });
            visit_actions(screen, actions, &mut bodies, &mut event_callbacks);
        }
    }
    for actions in [
        module.on_appear.as_deref(),
        module.on_disappear.as_deref(),
        module.on_active.as_deref(),
        module.on_inactive.as_deref(),
        module.on_background.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        visit_actions(None, actions, &mut bodies, &mut event_callbacks);
    }
    let mut node_lists: Vec<(Option<String>, &[Node])> = vec![(None, &module.body)];
    for screen in &module.screens {
        node_lists.push((Some(screen.name.clone()), &screen.body));
    }
    for component in &module.components {
        node_lists.push((None, &component.body));
    }
    for (screen, nodes) in node_lists {
        nexa_ir::walk::walk_callback_actions(nodes, &mut |actions| {
            visit_actions(screen.clone(), actions, &mut bodies, &mut event_callbacks);
        });
    }
    let mut out = Vec::with_capacity(bodies.len() + event_callbacks.len());
    for (index, (screen, body)) in bodies.into_iter().enumerate() {
        let name = match screen {
            Some(screen) => format!("__portable_screen_{screen}::task_launch_{index}"),
            None => format!("__portable_task_launch_{index}"),
        };
        out.push(Function {
            name,
            receiver: None,
            class_initializers: Vec::new(),
            is_async: action_tree_has_suspension(&body),
            is_throwing: false,
            failure_type: None,
            parameters: Vec::new(),
            locals: Vec::new(),
            return_type: Type::Void,
            body: Expr::Bool(false),
            body_actions: Some(body),
        });
    }
    for (index, (screen, params, body)) in event_callbacks.into_iter().enumerate() {
        let name = match screen {
            Some(screen) => format!("__portable_screen_{screen}::event_callback_{index}"),
            None => format!("__portable_event_callback_{index}"),
        };
        out.push(Function {
            name,
            receiver: None,
            class_initializers: Vec::new(),
            is_async: action_tree_has_suspension(&body),
            is_throwing: false,
            failure_type: None,
            parameters: params
                .into_iter()
                .map(|(name, ty)| nexa_ir::FunctionParameter { name, ty })
                .collect(),
            locals: Vec::new(),
            return_type: Type::Void,
            body: Expr::Bool(false),
            body_actions: Some(body),
        });
    }
    Ok(out)
}

fn is_core_capability_namespace(namespace: &str) -> bool {
    matches!(
        namespace,
        "Crypto"
            | "Json"
            | "Number"
            | "Locale"
            | "Storage"
            | "SecureStorage"
            | "Clipboard"
            | "Haptics"
            | "Network"
            | "Path"
            | "File"
            | "Keyboard"
            | "Screen"
            | "AppIcon"
            | "Permissions"
    )
}

fn core_capability_stable_id(namespace: &str, name: &str) -> String {
    format!(
        "nexa.core.{}.{}",
        stable_id_segment(namespace),
        stable_id_segment(name)
    )
}

/// Deterministic portable capability identity for a receiver-less
/// plugin `NativeCall` (ABI 8): `plugin.<namespace>.<name>` with each
/// segment camelCase-normalized to kebab-case and lowercased, matching
/// the section-6 stable-ID charset. The ABI version comes from the
/// plugin manifest (`abi:`, threaded through `nexa_ir::Plugin::abi`;
/// absent means 1).
fn stable_id_segment(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_ascii_uppercase() {
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('-');
        }
    }
    out
}

fn plugin_capability_stable_id(namespace: &str, name: &str) -> String {
    format!(
        "plugin.{}.{}",
        stable_id_segment(namespace),
        stable_id_segment(name)
    )
}

/// Navigation result-channel capabilities (ABI 1). The push capability
/// suspends the caller (`CallHostAsync`); the back capability is a
/// synchronous host call on the destination screen delivering the typed
/// result to the suspended caller's continuation.
const NAVIGATION_BACK_STABLE_ID: &str = "navigation.back";

fn push_for_result_stable_id(screen_name: &str) -> String {
    format!(
        "navigation.push-for-result.{}",
        stable_id_segment(screen_name)
    )
}

fn back_with_result_stable_id(screen_name: &str) -> String {
    format!(
        "navigation.back-with-result.{}",
        stable_id_segment(screen_name)
    )
}

fn navigation_capability_descriptor(
    stable_id: &str,
    abi_version: u32,
    path: &str,
) -> Result<CapabilityDescriptor, PortableCompileError> {
    if stable_id.len() > 128 {
        return Err(unsupported(
            path,
            "navigation capability identity",
            &format!("stable capability ID `{stable_id}` exceeds 128 bytes"),
        ));
    }
    let id = CapabilityId(stable_u32(stable_id));
    if id.0 == 0 {
        return Err(unsupported(
            path,
            "navigation capability identity",
            "stable capability ID must not be zero",
        ));
    }
    Ok(CapabilityDescriptor {
        id,
        stable_id: stable_id.to_owned(),
        abi_version,
    })
}

/// Stable identity token for a `ComponentRef` creation site.
fn component_ref_token(namespace: &str, name: &str, identity: &str) -> i64 {
    let raw = stable_u64(&format!("component-ref::{namespace}.{name}::{identity}"));
    let token = raw as i64;
    if token == 0 { 1 } else { token }
}

/// Whether an expression denotes a component handle (the receiver
/// shape of portable ref-method calls).
fn is_component_ref_expr(expression: &Expr) -> bool {
    match expression {
        Expr::Located { expression, .. } => is_component_ref_expr(expression),
        Expr::State(_, ty) | Expr::Local(_, ty) => matches!(ty, Type::ComponentRef { .. }),
        Expr::ComponentRefCreate { .. } => true,
        _ => false,
    }
}

fn expr_plugin_namespace(expression: &Expr) -> Option<String> {
    match expression {
        Expr::Located { expression, .. } => expr_plugin_namespace(expression),
        Expr::State(_, Type::Plugin { namespace, .. })
        | Expr::Local(_, Type::Plugin { namespace, .. })
        | Expr::This(Type::Plugin { namespace, .. })
        | Expr::Call {
            return_type: Type::Plugin { namespace, .. },
            ..
        }
        | Expr::Member {
            field_type: Type::Plugin { namespace, .. },
            ..
        } => Some(namespace.clone()),
        Expr::NativeCall {
            namespace,
            return_type: Type::Plugin { .. },
            ..
        } => Some(namespace.clone()),
        _ => None,
    }
}

fn plugin_capability_descriptor(
    namespace: &str,
    name: &str,
    abi_version: u32,
    path: &str,
) -> Result<CapabilityDescriptor, PortableCompileError> {
    let stable_id = plugin_capability_stable_id(namespace, name);
    if stable_id.len() > 128 {
        return Err(unsupported(
            path,
            "plugin capability identity",
            &format!("stable capability ID `{stable_id}` exceeds 128 bytes"),
        ));
    }
    let id = CapabilityId(stable_u32(&stable_id));
    if id.0 == 0 {
        return Err(unsupported(
            path,
            "plugin capability identity",
            "stable capability ID must not be zero",
        ));
    }
    Ok(CapabilityDescriptor {
        id,
        stable_id,
        abi_version,
    })
}

/// Manifest ABI for one plugin namespace from the module's plugin
/// table (1 when the namespace is not declared there).
fn plugin_abi_for(module: &Module, namespace: &str) -> u32 {
    module
        .plugins
        .iter()
        .find(|plugin| plugin.namespace == namespace)
        .map_or(1, |plugin| u32::from(plugin.abi))
}

/// Collect every capability descriptor the program references:
/// `Time.sleep` when any async body sleeps, plus one deterministic
/// descriptor per distinct receiver-less plugin `NativeCall`.
fn collect_capabilities(
    module: &Module,
    all_functions: &[Function],
    _awaited: &BTreeSet<String>,
) -> Result<Vec<CapabilityDescriptor>, PortableCompileError> {
    let mut by_id = BTreeMap::<CapabilityId, CapabilityDescriptor>::new();
    let insert = |capability: CapabilityDescriptor,
                  by_id: &mut BTreeMap<CapabilityId, CapabilityDescriptor>|
     -> Result<(), PortableCompileError> {
        if let Some(existing) = by_id.get(&capability.id) {
            if existing != &capability {
                return Err(unsupported(
                    "host capability identity",
                    "stable capability ID collision",
                    &format!(
                        "stable capability IDs `{}` and `{}` collide",
                        existing.stable_id, capability.stable_id
                    ),
                ));
            }
        } else {
            by_id.insert(capability.id, capability);
        }
        Ok(())
    };
    let needs_sleep = all_functions.iter().any(|function| {
        function.is_async
            && function
                .body_actions
                .as_deref()
                .is_some_and(action_tree_has_sleep)
    });
    if needs_sleep {
        let capability = time_sleep_capability("portable async entry")?;
        insert(capability, &mut by_id)?;
    }
    let mut plugin_calls: BTreeSet<(String, String)> = BTreeSet::new();
    let mut ref_calls: BTreeSet<(String, String)> = BTreeSet::new();
    let mut push_destinations: BTreeSet<u64> = BTreeSet::new();
    let mut core_calls: BTreeSet<String> = BTreeSet::new();
    let mut nav_back_used = false;
    let visit = |expr: &Expr,
                 calls: &mut BTreeSet<(String, String)>,
                 refs: &mut BTreeSet<(String, String)>,
                 pushes: &mut BTreeSet<u64>,
                 core_calls: &mut BTreeSet<String>| {
        // ABI 12: synchronous Time reads / Log writes mint core
        // capability descriptors answered by the FFI host.
        match expr {
            Expr::TimeCall { method, .. } if *method != nexa_ir::TimeMethod::Sleep => {
                core_calls.insert(format!(
                    "nexa.core.time.{}",
                    stable_id_segment(method.idl_name())
                ));
            }
            Expr::LogCall { method, .. } => {
                core_calls.insert(format!(
                    "nexa.core.log.{}",
                    match method {
                        nexa_ir::LogMethod::Info => "info",
                        nexa_ir::LogMethod::Warning => "warning",
                        nexa_ir::LogMethod::Error => "error",
                    }
                ));
            }
            Expr::PathJoin { .. } => {
                core_calls.insert("nexa.core.path.join".to_owned());
            }
            Expr::FileExists { .. } => {
                core_calls.insert("nexa.core.file.exists".to_owned());
            }
            Expr::FileReadText { .. } => {
                core_calls.insert("nexa.core.file.read-text".to_owned());
            }
            Expr::FileReadBytes { .. } => {
                core_calls.insert("nexa.core.file.read-bytes".to_owned());
            }
            Expr::FileWriteText { .. } => {
                core_calls.insert("nexa.core.file.write-text".to_owned());
            }
            Expr::FileWriteBytes { .. } => {
                core_calls.insert("nexa.core.file.write-bytes".to_owned());
            }
            Expr::FileDelete { .. } => {
                core_calls.insert("nexa.core.file.delete".to_owned());
            }
            Expr::NetworkFetch(_) => {
                core_calls.insert("nexa.core.network.fetch".to_owned());
            }
            Expr::NetworkDownload { .. } => {
                core_calls.insert("nexa.core.network.download".to_owned());
            }
            Expr::PermissionOp { op, .. } => {
                core_calls.insert(match op {
                    PermissionOpKind::Status => "nexa.core.permissions.status".to_owned(),
                    PermissionOpKind::Request => "nexa.core.permissions.request".to_owned(),
                });
            }
            Expr::AdaptiveColor { .. } => {
                core_calls.insert("nexa.core.ui.adaptive-color".to_owned());
            }
            Expr::IsRegularWidth => {
                core_calls.insert("nexa.core.env.is-regular-width".to_owned());
            }
            Expr::IsCompactWidth => {
                core_calls.insert("nexa.core.env.is-compact-width".to_owned());
            }
            Expr::IsRegularHeight => {
                core_calls.insert("nexa.core.env.is-regular-height".to_owned());
            }
            Expr::IsCompactHeight => {
                core_calls.insert("nexa.core.env.is-compact-height".to_owned());
            }
            Expr::ScreenWidth => {
                core_calls.insert("nexa.core.env.screen-width".to_owned());
            }
            Expr::ScreenHeight => {
                core_calls.insert("nexa.core.env.screen-height".to_owned());
            }
            Expr::SystemInset(_) => {
                core_calls.insert("nexa.core.env.system-inset".to_owned());
            }
            Expr::NavigationCanGoBack => {
                core_calls.insert("nexa.core.env.navigation-can-go-back".to_owned());
            }
            Expr::Member {
                base_type: Type::Plugin { namespace, .. },
                kind: MemberKind::PluginField(field_name),
                ..
            } => {
                calls.insert((namespace.clone(), format!("get-{field_name}")));
            }
            Expr::Call {
                name,
                is_constructor: true,
                return_type: Type::Plugin { namespace, .. },
                ..
            } => {
                calls.insert((namespace.clone(), format!("ctor-{name}")));
            }
            _ => {}
        }
        if let Expr::NativeCall {
            namespace,
            name,
            receiver,
            ..
        } = expr
        {
            if namespace == "__NexaNetworkResponse" {
                core_calls.insert(format!(
                    "nexa.core.network-response.{}",
                    stable_id_segment(name)
                ));
            } else if is_core_capability_namespace(namespace) {
                core_calls.insert(core_capability_stable_id(namespace, name));
            } else if !namespace.starts_with("__") && namespace != "Regex" {
                match receiver {
                    None => {
                        calls.insert((namespace.clone(), name.clone()));
                    }
                    Some(receiver) if is_component_ref_expr(receiver) => {
                        refs.insert((namespace.clone(), name.clone()));
                    }
                    Some(_) => {
                        calls.insert((namespace.clone(), name.clone()));
                    }
                }
            }
        }
        if let Expr::NavigationPushForResult { destination, .. } = expr {
            pushes.insert(destination.0 as u64);
        }
    };
    let visit_actions_for_nav = |actions: &[Action], used: &mut bool, core_calls: &mut BTreeSet<String>, calls: &mut BTreeSet<(String, String)>| {
        nexa_ir::walk::walk_action_tree(actions, &mut |action| match action {
            Action::NavigationBack => *used = true,
            Action::WithAnimation { .. } => {
                core_calls.insert("nexa.core.ui.animation-begin".to_owned());
                core_calls.insert("nexa.core.ui.animation-end".to_owned());
            }
            Action::NativeEventSubscribe { .. } | Action::NetworkStatusSubscribe { .. } => {
                core_calls.insert("nexa.core.event.subscribe".to_owned());
            }
            Action::NavigationCommand(cmd) => {
                let op = match cmd.as_ref() {
                    NavigationCommand::Push { .. } => "push",
                    NavigationCommand::Pop { .. } => "pop",
                    NavigationCommand::PopCount { .. } => "pop-count",
                    NavigationCommand::PopToRoot { .. } => "pop-to-root",
                    NavigationCommand::PopTo { .. } => "pop-to",
                    NavigationCommand::PopToRoute { .. } => "pop-to-route",
                    NavigationCommand::ReplaceTop { .. } => "replace-top",
                    NavigationCommand::Reset { .. } => "reset",
                    NavigationCommand::SelectTab { .. } => "select-tab",
                    NavigationCommand::SelectTabIndex { .. } => "select-tab-index",
                    NavigationCommand::OpenExternalRoute { .. } => "open-external-route",
                };
                core_calls.insert(format!("nexa.core.navigation.{op}"));
            }
            Action::NativePropertyAssign {
                receiver, property, ..
            } => {
                if let Expr::State(_, Type::Plugin { namespace, .. })
                | Expr::Local(_, Type::Plugin { namespace, .. }) = receiver
                {
                    calls.insert((namespace.clone(), format!("set-{property}")));
                }
            }
            _ => {}
        });
    };
    for state in module
        .states
        .iter()
        .chain(module.globals.iter())
        .chain(module.screens.iter().flat_map(|s| s.states.iter()))
        .chain(module.components.iter().flat_map(|c| c.states.iter()))
    {
        nexa_ir::walk::walk_expression(&state.initial, &mut |expr| {
            visit(
                expr,
                &mut plugin_calls,
                &mut ref_calls,
                &mut push_destinations,
                &mut core_calls,
            )
        });
    }
    for function in all_functions {
        nexa_ir::walk::walk_expression(&function.body, &mut |expr| {
            visit(
                expr,
                &mut plugin_calls,
                &mut ref_calls,
                &mut push_destinations,
                &mut core_calls,
            )
        });
        for local in &function.locals {
            nexa_ir::walk::walk_expression(&local.initial, &mut |expr| {
                visit(
                    expr,
                    &mut plugin_calls,
                    &mut ref_calls,
                    &mut push_destinations,
                    &mut core_calls,
                )
            });
        }
        if let Some(actions) = &function.body_actions {
            nexa_ir::walk::walk_actions(actions, &mut |expr| {
                visit(
                    expr,
                    &mut plugin_calls,
                    &mut ref_calls,
                    &mut push_destinations,
                    &mut core_calls,
                )
            });
            visit_actions_for_nav(actions, &mut nav_back_used, &mut core_calls, &mut plugin_calls);
        }
    }
    for component in &module.components {
        for actions in [
            component.on_appear.as_deref(),
            component.on_disappear.as_deref(),
            component.on_focus.as_deref(),
            component.on_blur.as_deref(),
            component.on_active.as_deref(),
            component.on_inactive.as_deref(),
            component.on_background.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            nexa_ir::walk::walk_actions(actions, &mut |expr| {
                visit(
                    expr,
                    &mut plugin_calls,
                    &mut ref_calls,
                    &mut push_destinations,
                    &mut core_calls,
                )
            });
            visit_actions_for_nav(actions, &mut nav_back_used, &mut core_calls, &mut plugin_calls);
        }
    }
    let mut node_lists: Vec<&[Node]> = vec![&module.body];
    for screen in &module.screens {
        node_lists.push(&screen.body);
    }
    for component in &module.components {
        node_lists.push(&component.body);
    }
    for nodes in node_lists {
        nexa_ir::walk::walk_ir(nodes, &mut |_| {}, &mut |expr| {
            visit(
                expr,
                &mut plugin_calls,
                &mut ref_calls,
                &mut push_destinations,
                &mut core_calls,
            )
        });
        nexa_ir::walk::walk_callback_actions(nodes, &mut |actions| {
            nexa_ir::walk::walk_actions(actions, &mut |expr| {
                visit(
                    expr,
                    &mut plugin_calls,
                    &mut ref_calls,
                    &mut push_destinations,
                    &mut core_calls,
                )
            });
            visit_actions_for_nav(actions, &mut nav_back_used, &mut core_calls, &mut plugin_calls);
        });
    }
    for (namespace, name) in plugin_calls {
        let path = format!("plugin capability `{namespace}.{name}`");
        let abi = plugin_abi_for(module, &namespace);
        let capability = plugin_capability_descriptor(&namespace, &name, abi, &path)?;
        insert(capability, &mut by_id)?;
    }
    // ABI 12: synchronous Time/Log core capabilities (auto-granted
    // and answered by the FFI host at load).
    for stable_id in core_calls {
        let capability = navigation_capability_descriptor(
            &stable_id,
            1,
            &format!("core capability `{stable_id}`"),
        )?;
        insert(capability, &mut by_id)?;
    }
    // ComponentRef method capabilities: the handle token rides as the
    // first argument; hosts resolve token -> attached native view.
    for (namespace, name) in ref_calls {
        let stable_id = format!(
            "component-ref.{}.{}",
            stable_id_segment(&namespace),
            stable_id_segment(&name)
        );
        let path = format!("component ref capability `{namespace}.{name}`");
        let abi = plugin_abi_for(module, &namespace);
        let capability = navigation_capability_descriptor(&stable_id, abi, &path)?;
        insert(capability, &mut by_id)?;
    }
    // Navigation result channel: one back-with-result descriptor per
    // screen declaring a return type, one push-for-result descriptor
    // per awaited destination, and the plain back descriptor when a
    // `Navigation.back()` action appears anywhere.
    for screen in &module.screens {
        if screen.return_type.is_some() {
            let stable_id = back_with_result_stable_id(&screen.name);
            let path = format!("screen `{}` return channel", screen.name);
            let capability = navigation_capability_descriptor(&stable_id, 1, &path)?;
            insert(capability, &mut by_id)?;
        }
    }
    for destination in push_destinations {
        let Some(screen) = module.screens.iter().find(|s| s.id.0 as u64 == destination) else {
            return Err(unsupported(
                "navigation result channel",
                "pushForResult destination",
                "destination ScreenId does not identify a declared screen",
            ));
        };
        let stable_id = push_for_result_stable_id(&screen.name);
        let path = format!("screen `{}` push-for-result channel", screen.name);
        let capability = navigation_capability_descriptor(&stable_id, 1, &path)?;
        insert(capability, &mut by_id)?;
    }
    if nav_back_used {
        let capability =
            navigation_capability_descriptor(NAVIGATION_BACK_STABLE_ID, 1, "navigation back")?;
        insert(capability, &mut by_id)?;
    }
    // Button-action async entries synthesized during render lowering
    // may add a Time.sleep reference after this collection; the render
    // pass re-adds it (see the contains-async-entry merge below).
    Ok(by_id.into_values().collect())
}

/// CapabilityId for `Time.sleep` from its pinned core-API metadata.
fn time_sleep_capability_for(path: &str) -> Result<CapabilityId, PortableCompileError> {
    Ok(time_sleep_capability(path)?.id)
}

fn time_sleep_capability(path: &str) -> Result<CapabilityDescriptor, PortableCompileError> {
    let Some(api) = crate::semantic::core_api::lookup("Time.sleep") else {
        return Err(unsupported(
            path,
            "host capability metadata",
            "the canonical `Time.sleep` API metadata is missing",
        ));
    };
    let Some(metadata) = api.portable_capability else {
        return Err(unsupported(
            path,
            "host capability metadata",
            "`Time.sleep` has no portable stable capability ID and ABI version",
        ));
    };
    let id = CapabilityId(stable_u32(metadata.stable_id));
    if id.0 == 0 {
        return Err(unsupported(
            path,
            "host capability identity",
            "stable capability ID must not be zero",
        ));
    }
    Ok(CapabilityDescriptor {
        id,
        stable_id: metadata.stable_id.to_owned(),
        abi_version: metadata.abi_version,
    })
}

/// Names of async functions called (awaited) anywhere in the module:
/// in function bodies, hooks, screen/component bodies, and node
/// callbacks. Value-returning async functions are supported exactly
/// when they appear here (awaited helpers); uncalled async functions
/// are startable entries and must return Void (ABI 8 precision rule,
/// mirrored by the VM verifier's `AsyncResultMustBeVoid`).
fn awaited_async_names(module: &Module, hook_functions: &[Function]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let visit_expr = |expr: &Expr, names: &mut BTreeSet<String>| {
        if let Expr::Call {
            name,
            is_async: true,
            ..
        } = expr
        {
            names.insert(name.clone());
        }
    };
    for function in module.functions.iter().chain(hook_functions.iter()) {
        nexa_ir::walk::walk_expression(&function.body, &mut |expr| visit_expr(expr, &mut names));
        for local in &function.locals {
            nexa_ir::walk::walk_expression(&local.initial, &mut |expr| {
                visit_expr(expr, &mut names)
            });
        }
        if let Some(actions) = &function.body_actions {
            nexa_ir::walk::walk_actions(actions, &mut |expr| visit_expr(expr, &mut names));
        }
    }
    for actions in [
        module.on_appear.as_deref(),
        module.on_disappear.as_deref(),
        module.on_active.as_deref(),
        module.on_inactive.as_deref(),
        module.on_background.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        nexa_ir::walk::walk_actions(actions, &mut |expr| visit_expr(expr, &mut names));
    }
    for component in &module.components {
        for actions in [
            component.on_appear.as_deref(),
            component.on_disappear.as_deref(),
            component.on_focus.as_deref(),
            component.on_blur.as_deref(),
            component.on_active.as_deref(),
            component.on_inactive.as_deref(),
            component.on_background.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            nexa_ir::walk::walk_actions(actions, &mut |expr| {
                visit(
                    expr,
                    &mut plugin_calls,
                    &mut ref_calls,
                    &mut push_destinations,
                    &mut core_calls,
                )
            });
            visit_actions_for_nav(actions, &mut nav_back_used, &mut core_calls, &mut plugin_calls);
        }
    }
    let mut node_lists: Vec<&[Node]> = vec![&module.body];
    for screen in &module.screens {
        node_lists.push(&screen.body);
        for actions in [
            screen.on_appear.as_deref(),
            screen.on_disappear.as_deref(),
            screen.on_focus.as_deref(),
            screen.on_blur.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            nexa_ir::walk::walk_actions(actions, &mut |expr| visit_expr(expr, &mut names));
        }
    }
    for component in &module.components {
        node_lists.push(&component.body);
        for method in &component.ref_methods {
            nexa_ir::walk::walk_expression(&method.body, &mut |expr| visit_expr(expr, &mut names));
            if let Some(actions) = &method.body_actions {
                nexa_ir::walk::walk_actions(actions, &mut |expr| visit_expr(expr, &mut names));
            }
        }
        for actions in [
            component.on_appear.as_deref(),
            component.on_disappear.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            nexa_ir::walk::walk_actions(actions, &mut |expr| visit_expr(expr, &mut names));
        }
    }
    for nodes in node_lists {
        nexa_ir::walk::walk_ir(nodes, &mut |_| {}, &mut |expr| visit_expr(expr, &mut names));
        nexa_ir::walk::walk_callback_actions(nodes, &mut |actions| {
            nexa_ir::walk::walk_actions(actions, &mut |expr| visit_expr(expr, &mut names));
        });
    }
    names
}

/// Whether an action tree contains a suspension site: an awaited
/// `Time.sleep`, an awaited async-function call, or an awaited plugin
/// capability call (ABI 8 `CallHostAsync` sites).
fn action_tree_has_suspension(actions: &[Action]) -> bool {
    let mut found = false;
    nexa_ir::walk::walk_actions(actions, &mut |expr| {
        found |= matches!(
            expr,
            Expr::TimeCall {
                method: TimeMethod::Sleep,
                is_async: true,
                ..
            } | Expr::Call { is_async: true, .. }
                | Expr::NavigationPushForResult { .. }
                | Expr::NativeCall { is_async: true, .. }
                | Expr::NetworkFetch(_)
                | Expr::NetworkDownload { .. }
                | Expr::FileReadText { .. }
                | Expr::FileReadBytes { .. }
                | Expr::FileWriteText { .. }
                | Expr::FileWriteBytes { .. }
                | Expr::FileDelete { .. }
                | Expr::PermissionOp { .. }
        );
    });
    found
}

/// Whether an action tree contains an awaited `Time.sleep` (the only
/// core capability the portable compiler mints by default).
fn action_tree_has_sleep(actions: &[Action]) -> bool {
    let mut found = false;
    nexa_ir::walk::walk_actions(actions, &mut |expr| {
        found |= matches!(
            expr,
            Expr::TimeCall {
                method: TimeMethod::Sleep,
                ..
            }
        );
    });
    found
}

/// Validate an async function body for portable lowering.
///
/// Startable entries (`allow_return_value == false`: uncalled async
/// functions, async hooks, sole-action Button launches) must return
/// Void and contain at least one suspension. Awaited helpers
/// (`allow_return_value == true`) may return a value and may be pure
/// (no suspension). Branches, loops, and try/catch around suspension
/// are supported by the unified action lowering plus the VM's
/// handler-persisting call-stack frames; the remaining precise
/// restrictions are non-Main task executors and action kinds outside
/// the portable subset.
fn validate_async_body(
    function: &Function,
    allow_return_value: bool,
) -> Result<(), PortableCompileError> {
    let path = format!("function `{}`", function.name);
    if function.return_type != Type::Void && !allow_return_value {
        return Err(unsupported(
            &path,
            "async return type",
            "startable async entries must return Void; value-returning async functions must be awaited helpers",
        ));
    }
    let Some(actions) = function.body_actions.as_deref() else {
        // Expression-bodied async functions lower like synchronous
        // functions returning their body value; entries with an
        // expression body cannot suspend, so a Void one is an ordinary
        // synchronous entry to the host.
        return Ok(());
    };
    validate_async_actions(actions, &path)?;
    if !allow_return_value && !action_tree_has_suspension(actions) {
        return Err(unsupported(
            &path,
            "async function body",
            "startable async entries require at least one suspension (`try { await Time.sleep(...) } catch { }` or an awaited async/plugin call); pure async functions must be awaited helpers",
        ));
    }
    Ok(())
}

fn validate_async_actions(actions: &[Action], path: &str) -> Result<(), PortableCompileError> {
    for (index, action) in actions.iter().enumerate() {
        let action_path = format!("{path}[{index}]");
        match action {
            Action::TryCatch {
                body,
                error_catches,
                catch_body,
            } => {
                // General try/catch in async bodies: handlers persist
                // across suspension in the VM executor, so bodies,
                // flat catches, and typed arms all recurse freely.
                validate_async_actions(body, &action_path)?;
                for arm in error_catches {
                    validate_async_actions(&arm.body, &action_path)?;
                }
                if let Some(catch) = catch_body {
                    validate_async_actions(catch, &action_path)?;
                }
            }
            Action::TaskLaunch {
                executor: TaskExecutor::Main | TaskExecutor::Background,
                actions: launched,
                ..
            } => {
                validate_async_actions(launched, &action_path)?;
            }
            Action::TaskCancel { .. } => {}
            Action::If {
                then_branch,
                else_branch,
                ..
            } => {
                validate_async_actions(then_branch, &action_path)?;
                if let Some(else_branch) = else_branch {
                    validate_async_actions(else_branch, &action_path)?;
                }
            }
            Action::While { body, .. }
            | Action::For { body, .. }
            | Action::WithAnimation { actions: body, .. } => {
                validate_async_actions(body, &action_path)?;
            }
            Action::ForMap { body, .. } => {
                validate_async_actions(body, &action_path)?;
            }
            Action::Assign { .. }
            | Action::Expression(_)
            | Action::Return { .. }
            | Action::Let { .. }
            | Action::Break
            | Action::Continue
            | Action::CollectionMutation { .. }
            | Action::NavigationPush { .. }
            | Action::NavigationBack
            | Action::NavigationBackWithResult { .. }
            | Action::NavigationCommand(_)
            | Action::NativePropertyAssign { .. }
            | Action::NativeEventSubscribe { .. }
            | Action::NetworkStatusSubscribe { .. } => {}
        }
    }
    Ok(())
}

struct FunctionLowerer<'a> {
    function: &'a Function,
    info: &'a FunctionInfo,
    function_infos: &'a BTreeMap<String, FunctionInfo>,
    states: &'a BTreeMap<String, StateInfo>,
    app_name: &'a str,
    constants: &'a mut Vec<Constant>,
    types: &'a mut PortableTypes,
    registers: Vec<RegisterType>,
    instructions: Vec<Instruction>,
    parameters: BTreeMap<String, Register>,
    used_parameters: BTreeSet<String>,
    /// Lexical scopes for `let` bindings and loop variables, innermost last.
    /// Each `lower_actions` call pushes one scope, so branch-local bindings
    /// cannot leak into sibling action lists.
    scopes: Vec<BTreeMap<String, (Register, RegisterType)>>,
    loop_stack: Vec<LoopContext>,
    /// Screen-local / component-instance-local states by source name,
    /// resolved after parameters and before app-global states.
    scoped_states: BTreeMap<String, StateInfo>,
    /// Component props by source name (call-site expressions). Reads
    /// substitute the prop expression; assignments are rejected.
    props: BTreeMap<String, Expr>,
    /// True while lowering an async function body: `TryCatch` sleep
    /// statements and awaited calls emit `CallHostAsync`/`Call`
    /// suspensions instead of failing closed.
    async_mode: bool,
    /// Per-function suspension-site counter for stable suspension IDs.
    suspension_site: usize,
    /// Enclosing screen for `Navigation.back(result:)` lowering.
    current_screen: Option<String>,
    /// Screen ID -> name for `pushForResult` destination resolution.
    navigation: std::sync::Arc<NavigationTable>,
    /// ABI 10: register 0 holds the user-class receiver handle in
    /// class-method bodies (`Expr::This`); declared parameters follow.
    receiver_register: Option<Register>,
    /// Whether any lowering site read the receiver handle (see the
    /// unused-parameter entry reads in `lower`).
    receiver_used: bool,
    /// Derived-slot recompute functions visible here (binding id ->
    /// recompute function id). Statement reads of a derived slot
    /// recompute first, matching AOT derived-on-read semantics.
    derived_by_binding: BTreeMap<BindingId, FunctionId>,
    /// Scalar app/scoped states promoted to registers for the duration of a
    /// pure `while` loop: `StateId -> (register, register_type, dirty)`.
    promoted_states: BTreeMap<StateId, (Register, RegisterType, bool)>,
    /// Scalar constants pre-loaded in a `while` loop preheader so repeated
    /// iterations reuse the hoisted register instead of emitting `Const`.
    hoisted_constants: Vec<(Constant, Register, RegisterType)>,
    /// Spawned task functions synthesized on demand during lowering.
    extra_functions: Vec<FunctionBody>,
}

#[derive(Default)]
struct LoopContext {
    breaks: Vec<usize>,
    /// `continue` jumps whose target is only known after the loop body
    /// (the increment step of a `for` loop); patched when the loop closes.
    continues: Vec<usize>,
}

impl<'a> FunctionLowerer<'a> {
    fn new(
        function: &'a Function,
        info: &'a FunctionInfo,
        function_infos: &'a BTreeMap<String, FunctionInfo>,
        states: &'a BTreeMap<String, StateInfo>,
        app_name: &'a str,
        constants: &'a mut Vec<Constant>,
        types: &'a mut PortableTypes,
    ) -> Result<Self, PortableCompileError> {
        let mut registers = Vec::with_capacity(info.arguments.len());
        let mut parameters = BTreeMap::new();
        // ABI 10: user-class receiver occupies register 0.
        let receiver_offset = usize::from(function.receiver.is_some());
        let receiver_register = if receiver_offset == 1 {
            let receiver_ty = info.arguments.first().cloned().ok_or_else(|| {
                unsupported(
                    &format!("function `{}`", function.name),
                    "parameter list",
                    "resolved receiver type is missing",
                )
            })?;
            registers.push(receiver_ty);
            Some(Register(0))
        } else {
            None
        };
        for (index, parameter) in function.parameters.iter().enumerate() {
            let register_index = u16::try_from(index + receiver_offset).map_err(|_| {
                unsupported(
                    &format!("function `{}`", function.name),
                    "parameter list",
                    "register index limit exceeded",
                )
            })?;
            let register = Register(register_index);
            let ty = info
                .arguments
                .get(index + receiver_offset)
                .ok_or_else(|| {
                    unsupported(
                        &format!("function `{}`", function.name),
                        "parameter list",
                        "resolved parameter type is missing",
                    )
                })?
                .clone();
            registers.push(ty);
            if parameters
                .insert(parameter.name.clone(), register)
                .is_some()
            {
                return Err(unsupported(
                    &format!("function `{}`", function.name),
                    "parameter list",
                    "duplicate parameter name",
                ));
            }
        }
        Ok(Self {
            function,
            info,
            function_infos,
            states,
            app_name,
            constants,
            types,
            registers,
            instructions: Vec::new(),
            parameters,
            used_parameters: BTreeSet::new(),
            scopes: vec![BTreeMap::new()],
            loop_stack: Vec::new(),
            scoped_states: BTreeMap::new(),
            props: BTreeMap::new(),
            async_mode: false,
            suspension_site: 0,
            current_screen: None,
            navigation: Default::default(),
            receiver_register,
            receiver_used: false,
            derived_by_binding: BTreeMap::new(),
            promoted_states: BTreeMap::new(),
            hoisted_constants: Vec::new(),
            extra_functions: Vec::new(),
        })
    }

    /// Attach navigation metadata from a render scope (screen name and
    /// the module's screen tables).
    fn with_scope_navigation(&mut self, scope: &RenderScope) {
        self.current_screen = scope.screen_name.clone();
        self.navigation = scope.navigation.clone();
    }

    fn lookup_local(&self, name: &str) -> Option<(Register, RegisterType)> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }

    fn bind_local(
        &mut self,
        name: &str,
        register: Register,
        ty: RegisterType,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        let scope = self
            .scopes
            .last_mut()
            .ok_or_else(|| unsupported(path, "local binding", "no lexical scope is active"))?;
        if scope.insert(name.to_owned(), (register, ty)).is_some() {
            return Err(unsupported(
                path,
                "local binding",
                &format!("duplicate local binding `{name}` in one scope"),
            ));
        }
        Ok(())
    }

    fn lower_locals(&mut self) -> Result<(), PortableCompileError> {
        let locals = self.function.locals.clone();
        for local in &locals {
            let path = format!("function `{}`.local `{}`", self.function.name, local.name);
            let expected = self.types.register_type(&local.ty).ok_or_else(|| {
                unsupported(
                    &path,
                    "local binding",
                    "local type is outside the portable subset",
                )
            })?;
            let (register, ty) = self.lower_expr(&local.initial, &path)?;
            let (register, ty) = if ty != expected {
                let wrapped = self.wrap_present(register, &ty, &expected, &path)?;
                if wrapped == register {
                    return Err(unsupported(
                        &path,
                        "local binding",
                        "local initializer type does not match its declaration",
                    ));
                }
                (wrapped, expected.clone())
            } else {
                (register, ty)
            };
            self.bind_local(&local.name, register, ty, &path)?;
        }
        Ok(())
    }

    fn lower(&mut self) -> Result<FunctionBody, PortableCompileError> {
        // Unified action lowering (ABI 8): async entries and awaited
        // async helpers share the synchronous action walker; suspension
        // sites inside simply emit `CallHostAsync`/`Call` instructions
        // the VM suspends on. Expression-bodied async helpers take the
        // synchronous expression path below.
        self.async_mode = self.function.is_async;
        if let Some(actions) = &self.function.body_actions {
            self.lower_locals()?;
            let falls_through =
                self.lower_actions(actions, &format!("function `{}`.body", self.function.name))?;
            if falls_through {
                if self.info.result.is_some() {
                    return Err(unsupported(
                        &format!("function `{}`.body", self.function.name),
                        "function control flow",
                        "body can reach its end without returning a value",
                    ));
                }
                self.instructions.push(Instruction::Return { value: None });
            }
        } else {
            self.lower_locals()?;
            let Some(result_type) = self.info.result.clone() else {
                return Err(unsupported(
                    &format!("function `{}`.body", self.function.name),
                    "function body",
                    "void portable functions require a statement body",
                ));
            };
            let (result, ty) = self.lower_expr_with_expected_reg(
                &self.function.body,
                &result_type,
                &format!("function `{}`.body", self.function.name),
            )?;
            let result = self.wrap_return_value(
                result,
                &ty,
                &result_type,
                &self.function.return_type,
                &format!("function `{}`.body", self.function.name),
            )?;
            self.instructions.push(Instruction::Return {
                value: Some(result),
            });
        }
        // Unused parameters (and an unused class receiver) cannot be
        // represented in an inferred-arity prefix signature: the VM
        // infers arity from the read-before-write register prefix, so
        // a hole would truncate the signature. Emit a dead read of
        // each unused slot into a scratch register at the function
        // entry — the read makes the slot part of the input prefix
        // without changing observable behavior. Jump targets shift by
        // the prefix length.
        let mut unused_slots: Vec<(Register, RegisterType)> = Vec::new();
        if let Some(receiver) = self.receiver_register
            && !self.receiver_used
        {
            unused_slots.push((receiver, self.registers[receiver.0 as usize].clone()));
        }
        for (name, register) in &self.parameters {
            if !self.used_parameters.contains(name) {
                unused_slots.push((*register, self.registers[register.0 as usize].clone()));
            }
        }
        if !unused_slots.is_empty() {
            let path = format!("function `{}`", self.function.name);
            let mut prefix = Vec::with_capacity(unused_slots.len());
            for (src, ty) in &unused_slots {
                let scratch = self.allocate(ty.clone(), &path)?;
                prefix.push(Instruction::Move {
                    dst: scratch,
                    src: *src,
                });
            }
            let shift = u32::try_from(prefix.len()).map_err(|_| {
                unsupported(
                    &path,
                    "register allocation",
                    "register index limit exceeded",
                )
            })?;
            for instruction in &mut self.instructions {
                match instruction {
                    Instruction::Jump { target } | Instruction::JumpIf { target, .. } => {
                        *target += shift;
                    }
                    Instruction::EnterTry { catch_target, .. } => {
                        *catch_target += shift;
                    }
                    _ => {}
                }
            }
            prefix.append(&mut self.instructions);
            self.instructions = prefix;
        }
        let body = FunctionBody {
            id: self.info.id,
            registers: std::mem::take(&mut self.registers),
            instructions: std::mem::take(&mut self.instructions),
        };
        body.validate().map_err(|error| {
            unsupported(
                &format!("function `{}`", self.function.name),
                "bytecode",
                &error.to_string(),
            )
        })?;
        Ok(body)
    }

    /// Allocate the next suspension ID for one await site. The first
    /// `Time.sleep` site in a function keeps the pre-ABI-8 derivation so
    /// existing single-sleep programs encode byte-identically.
    fn next_suspension_id(&mut self, stable_id: &str) -> u32 {
        let site = self.suspension_site;
        self.suspension_site += 1;
        if site == 0 {
            stable_u32(&format!(
                "{}::function::{}::suspension::{}",
                self.app_name, self.function.name, stable_id
            ))
        } else {
            stable_u32(&format!(
                "{}::function::{}::suspension::{}::{}",
                self.app_name, self.function.name, stable_id, site
            ))
        }
    }

    /// Emit one awaited `Time.sleep(milliseconds:)` suspension.
    fn emit_time_sleep(&mut self, argument: &Expr, path: &str) -> Result<(), PortableCompileError> {
        let capability = time_sleep_capability_for(path)?;
        let (argument, argument_type) = self.lower_expr(argument, path)?;
        if argument_type != RegisterType::I64 {
            return Err(unsupported(
                path,
                "async capability argument type",
                "`Time.sleep(milliseconds:)` requires one Int64 register",
            ));
        }
        let suspension_id = self.next_suspension_id("nexa.core.time.sleep");
        self.instructions.push(Instruction::CallHostAsync {
            dst: None,
            capability,
            suspension_id,
            args: vec![argument],
        });
        Ok(())
    }

    /// Emit one awaited `Navigation.pushForResult` suspension: the
    /// caller suspends on the per-destination push capability with the
    /// destination argument registers; the host session pushes the
    /// screen and resumes with an `Optional<result>` value (`None` on
    /// cancel via plain `Navigation.back()`).
    fn emit_navigation_push_for_result(
        &mut self,
        destination: nexa_ir::ScreenId,
        arguments: &[Expr],
        result_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        if !self.async_mode {
            return Err(unsupported(
                path,
                "navigation push for result",
                "`Navigation.pushForResult` must be awaited inside an async portable body",
            ));
        }
        let Some(screen_name) = self.navigation.names.get(&(destination.0 as u64)).cloned() else {
            return Err(unsupported(
                path,
                "navigation push for result",
                "destination ScreenId does not identify a declared screen",
            ));
        };
        let inner_ty = self.types.register_type(result_type).ok_or_else(|| {
            unsupported(
                path,
                "screen return type",
                "destination screen return type is outside the portable subset",
            )
        })?;
        // Argument 0 is the destination screen's template ID (the
        // stable ScreenId), so host sessions can route the push and
        // match the later back event without reversing the capability
        // hash; destination parameters follow in declaration order.
        let destination_id = u32::try_from(destination.0).map_err(|_| {
            unsupported(
                path,
                "navigation push for result",
                "destination ScreenId cannot be represented as a portable template ID",
            )
        })?;
        let (destination_register, _) =
            self.emit_constant(Constant::I64(i64::from(destination_id)), RegisterType::I64)?;
        let mut registers = Vec::with_capacity(arguments.len() + 1);
        registers.push(destination_register);
        for argument in arguments {
            let (register, _) = self.lower_expr(argument, path)?;
            registers.push(register);
        }
        // Publish the evaluated arguments to the destination's typed slots
        // in the same VM transaction that suspends the caller.
        let parameters = self
            .navigation
            .parameters
            .get(&(destination.0 as u64))
            .ok_or_else(|| unsupported(path, "screen parameters", "unknown destination"))?;
        if parameters.len() != arguments.len() {
            return Err(unsupported(
                path,
                "screen parameters",
                "destination arity mismatch",
            ));
        }
        for (&state, &src) in parameters.iter().zip(&registers[1..]) {
            self.instructions
                .push(Instruction::StoreState { state, src });
        }
        let stable_id = push_for_result_stable_id(&screen_name);
        let descriptor = navigation_capability_descriptor(&stable_id, 1, path)?;
        let result_ty = RegisterType::Optional(Box::new(inner_ty));
        let dst = self.allocate(result_ty.clone(), path)?;
        let suspension_id = self.next_suspension_id(&stable_id);
        self.instructions.push(Instruction::CallHostAsync {
            dst: Some(dst),
            capability: descriptor.id,
            suspension_id,
            args: registers,
        });
        Ok((dst, result_ty))
    }

    /// Lower `Task.launch` (ABI 8): spawn the synthesized body function
    /// and, when a handle is named, store the I64 spawn token into it.
    fn lower_task_launch(
        &mut self,
        handle: Option<&str>,
        executor: &TaskExecutor,
        actions: &[Action],
        path: &str,
    ) -> Result<(), PortableCompileError> {
        let background = matches!(executor, TaskExecutor::Background);
        let mut capture_names: Vec<String> = Vec::new();
        nexa_ir::walk::walk_actions(actions, &mut |expr| {
            let name = match expr {
                Expr::Local(name, _)
                | Expr::State(name, _)
                    if self.lookup_local(name).is_some()
                        || self.parameters.contains_key(name)
                        || self.props.contains_key(name) =>
                {
                    Some(name.clone())
                }
                _ => None,
            };
            if let Some(name) = name
                && !capture_names.contains(&name)
            {
                capture_names.push(name);
            }
        });
        let mut mutates_capture: Option<String> = None;
        nexa_ir::walk::walk_action_tree(actions, &mut |act| match act {
            Action::Assign { name, .. }
            | Action::CollectionMutation { name, .. }
                if capture_names.contains(name) =>
            {
                if mutates_capture.is_none() {
                    mutates_capture = Some(name.clone());
                }
            }
            _ => {}
        });
        if let Some(name) = &mutates_capture {
            return Err(unsupported(
                path,
                "task launch",
                &format!(
                    "task launch body mutates captured local/parameter/prop `{name}`; use mutable @State instead"
                ),
            ));
        }

        let (function_id, spawn_args) = if capture_names.is_empty()
            && let Some(info) = self
                .function_infos
                .values()
                .find(|info| info.task_body.as_deref() == Some(actions))
        {
            (info.id, Vec::new())
        } else {
            let mut param_defs: Vec<nexa_ir::FunctionParameter> = Vec::new();
            let mut param_regs: Vec<RegisterType> = Vec::new();
            let mut arg_regs: Vec<Register> = Vec::new();
            for name in &capture_names {
                let (reg, reg_ty) = if let Some((r, ty)) = self.lookup_local(name) {
                    (r, ty)
                } else if let Some(&r) = self.parameters.get(name) {
                    self.used_parameters.insert(name.clone());
                    (r, self.registers[r.0 as usize].clone())
                } else if let Some(prop_expr) = self.props.get(name).cloned() {
                    self.lower_expr(&prop_expr, path)?
                } else {
                    continue;
                };
                let ir_ty = ir_type_for_register_type(self.types, &reg_ty);
                param_defs.push(nexa_ir::FunctionParameter {
                    name: name.clone(),
                    ty: ir_ty,
                });
                param_regs.push(reg_ty);
                arg_regs.push(reg);
            }
            let spawn_name = format!(
                "{}::spawn::{}::{}",
                self.app_name,
                self.function.name,
                self.extra_functions.len()
            );
            let spawn_id = FunctionId(stable_u32(&format!("{}::function::{spawn_name}", self.app_name)));
            let is_async = action_tree_has_suspension(actions);
            let spawn_func = Function {
                name: spawn_name,
                receiver: None,
                class_initializers: Vec::new(),
                is_async,
                is_throwing: false,
                failure_type: None,
                parameters: param_defs,
                locals: Vec::new(),
                return_type: Type::Void,
                body: Expr::Bool(false),
                body_actions: Some(actions.to_vec()),
            };
            if is_async {
                validate_async_body(&spawn_func, false)?;
            }
            let spawn_info = FunctionInfo {
                id: spawn_id,
                arguments: param_regs,
                result: None,
                failure: None,
                task_body: None,
            };
            let mut child_lowerer = FunctionLowerer::new(
                &spawn_func,
                &spawn_info,
                self.function_infos,
                self.states,
                self.app_name,
                self.constants,
                self.types,
            )?;
            for name in &capture_names {
                child_lowerer.used_parameters.insert(name.clone());
            }
            child_lowerer.scoped_states = self.scoped_states.clone();
            child_lowerer.derived_by_binding = self.derived_by_binding.clone();
            child_lowerer.navigation = self.navigation.clone();
            child_lowerer.current_screen = self.current_screen.clone();
            let child_body = child_lowerer.lower()?;
            self.extra_functions.extend(child_lowerer.extra_functions);
            self.extra_functions.push(child_body);
            (spawn_id, arg_regs)
        };
        let spawn = |dst: Option<Register>| {
            if background {
                Instruction::SpawnTaskBackground {
                    dst,
                    function: function_id,
                    args: spawn_args.clone(),
                }
            } else {
                Instruction::SpawnTask {
                    dst,
                    function: function_id,
                    args: spawn_args.clone(),
                }
            }
        };
        match handle {
            Some(name) => {
                let token = self.allocate(RegisterType::I64, path)?;
                self.instructions.push(spawn(Some(token)));
                self.assign_register_to_name(name, token, RegisterType::I64, path)?;
            }
            None => {
                self.instructions.push(spawn(None));
            }
        }
        Ok(())
    }

    /// Store an already-typed register into a local, parameter, scoped
    /// state, or app state by source name (assignment target rules
    /// mirror `lower_assign`).
    fn assign_register_to_name(
        &mut self,
        name: &str,
        src: Register,
        ty: RegisterType,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        if let Some((dst, dst_ty)) = self.lookup_local(name) {
            if dst_ty != ty {
                return Err(unsupported(
                    path,
                    "assignment",
                    "assigned value type does not match the local binding",
                ));
            }
            self.instructions.push(Instruction::Move { dst, src });
            return Ok(());
        }
        if self.parameters.contains_key(name) {
            let dst = self.parameters[name];
            let dst_ty = self.registers[dst.0 as usize].clone();
            if dst_ty != ty {
                return Err(unsupported(
                    path,
                    "assignment",
                    "assigned value type does not match the parameter binding",
                ));
            }
            self.used_parameters.insert(name.to_owned());
            self.instructions.push(Instruction::Move { dst, src });
            return Ok(());
        }
        if self.props.contains_key(name) {
            return Err(unsupported(
                path,
                "assignment",
                &format!("component prop `{name}` is immutable and cannot be assigned"),
            ));
        }
        let scoped = self.scoped_states.get(name).cloned();
        let Some(state) = scoped.as_ref().or_else(|| self.states.get(name)) else {
            return Err(unsupported(
                path,
                "assignment",
                "only app state, scoped (screen/component-local) state, and local assignment are supported in portable functions",
            ));
        };
        if state.register_type != ty {
            return Err(unsupported(
                path,
                "assignment",
                "assigned value type does not match app state",
            ));
        }
        self.store_state_register(state.id, src);
        Ok(())
    }

    /// Read a task-handle token (I64) from a local, parameter, scoped
    /// state, or app state by source name.
    fn read_handle_token(
        &mut self,
        name: &str,
        path: &str,
    ) -> Result<Register, PortableCompileError> {
        if let Some((register, ty)) = self.lookup_local(name) {
            if ty != RegisterType::I64 {
                return Err(unsupported(
                    path,
                    "task cancellation",
                    "task handle must be a `TaskHandle?`/`TaskHandle` (I64 token) binding",
                ));
            }
            return Ok(register);
        }
        if let Some(register) = self.parameters.get(name).copied() {
            self.used_parameters.insert(name.to_owned());
            if self.registers[register.0 as usize] != RegisterType::I64 {
                return Err(unsupported(
                    path,
                    "task cancellation",
                    "task handle must be a `TaskHandle?`/`TaskHandle` (I64 token) binding",
                ));
            }
            return Ok(register);
        }
        if self.props.contains_key(name) {
            return Err(unsupported(
                path,
                "task cancellation",
                &format!("component prop `{name}` cannot be used as a task handle"),
            ));
        }
        let scoped = self.scoped_states.get(name).cloned();
        let Some(state) = scoped.as_ref().or_else(|| self.states.get(name)) else {
            return Err(unsupported(
                path,
                "task cancellation",
                &format!("task handle `{name}` is not a portable state or local binding"),
            ));
        };
        if state.register_type != RegisterType::I64 {
            return Err(unsupported(
                path,
                "task cancellation",
                "task handle must be a `TaskHandle?`/`TaskHandle` (I64 token) state",
            ));
        }
        let register = self.allocate(RegisterType::I64, path)?;
        self.instructions.push(Instruction::LoadState {
            dst: register,
            state: state.id,
        });
        Ok(register)
    }

    fn lower_assign(
        &mut self,
        name: &str,
        value: &Expr,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        if let Some((dst, dst_ty)) = self.lookup_local(name) {
            let (src, ty) = self.lower_expr_with_expected_reg(value, &dst_ty, path)?;
            if ty != dst_ty {
                // ABI 10: present-value assignment to an optional
                // local wraps, mirroring the state path below.
                if let RegisterType::Optional(inner) = &dst_ty
                    && ty == **inner
                {
                    self.instructions.push(Instruction::MakeOptional {
                        dst,
                        src: Some(src),
                    });
                    return Ok(());
                }
                return Err(unsupported(
                    path,
                    "assignment",
                    "assigned value type does not match the local binding",
                ));
            }
            self.instructions.push(Instruction::Move { dst, src });
            return Ok(());
        }
        if self.props.contains_key(name) {
            return Err(unsupported(
                path,
                "assignment",
                &format!("component prop `{name}` is immutable and cannot be assigned"),
            ));
        }
        // ABI 10: bare receiver-field assignment inside a class
        // method mutates the heap object (visible through aliases).
        if let Some(receiver) = self.receiver_register
            && let Some(RegisterType::Object(type_id)) =
                self.registers.get(receiver.0 as usize).cloned()
            && let Some(declared) = self.types.class_fields.get(&type_id).cloned()
            && let Some((position, (_, declared_ty))) = declared
                .iter()
                .enumerate()
                .find(|(_, (field, _))| field == name)
        {
            self.receiver_used = true;
            let expected_ty = self.types.register_type(declared_ty).ok_or_else(|| {
                unsupported(
                    path,
                    "assignment",
                    "receiver field type is outside the portable subset",
                )
            })?;
            let (src, ty) = self.lower_expr_with_expected_reg(value, &expected_ty, path)?;
            if ty != expected_ty {
                return Err(unsupported(
                    path,
                    "assignment",
                    "assigned value type does not match the receiver field",
                ));
            }
            let field_index = u16::try_from(position)
                .map_err(|_| unsupported(path, "assignment", "field index limit exceeded"))?;
            self.instructions.push(Instruction::SetObjectField {
                object: receiver,
                field: field_index,
                src,
            });
            return Ok(());
        }
        let scoped = self.scoped_states.get(name).cloned();
        let Some(state) = scoped.as_ref().or_else(|| self.states.get(name)) else {
            return Err(unsupported(
                path,
                "assignment",
                "only app state, scoped (screen/component-local) state, and local assignment are supported in portable functions",
            ));
        };
        let state_ty = state.register_type.clone();
        let (src, ty) = self.lower_expr_with_expected_reg(value, &state_ty, path)?;
        if ty != state.register_type {
            // ABI 10: assigning a present value to an optional slot
            // wraps it (source-level optional assignment semantics).
            if let RegisterType::Optional(inner) = &state.register_type
                && ty == **inner
            {
                let wrapped = self.allocate(state.register_type.clone(), path)?;
                self.instructions.push(Instruction::MakeOptional {
                    dst: wrapped,
                    src: Some(src),
                });
                self.instructions.push(Instruction::StoreState {
                    state: state.id,
                    src: wrapped,
                });
                return Ok(());
            }
            return Err(unsupported(
                path,
                "assignment",
                "assigned value type does not match app state",
            ));
        }
        self.store_state_register(state.id, src);
        Ok(())
    }

    /// ABI 9 collection-state mutations. Portable values are
    /// immutable, so every operation rebuilds the target list
    /// (opcode 46 `ListAppend`) and stores the result back, matching
    /// the headless oracle in `testing.rs::mutate_collection`
    /// exactly, including first-position map replacement and the
    /// subset-move cursor walk.
    fn lower_collection_mutation(
        &mut self,
        name: &str,
        operation: nexa_ir::CollectionMutation,
        arguments: &[Expr],
        path: &str,
    ) -> Result<(), PortableCompileError> {
        use nexa_ir::CollectionMutation as Mutation;
        // Resolve the target and its current register type.
        enum Target {
            Bound(Register),
            State(StateInfo),
        }
        let (target, current_ty) = if let Some((register, ty)) = self.lookup_local(name) {
            (Target::Bound(register), ty)
        } else if let Some(register) = self.parameters.get(name).copied() {
            let ty = self.registers[register.0 as usize].clone();
            (Target::Bound(register), ty)
        } else {
            let scoped = self.scoped_states.get(name).cloned();
            let Some(state) = scoped.as_ref().or_else(|| self.states.get(name)) else {
                return Err(unsupported(
                    path,
                    "collection mutation",
                    &format!("`{name}` is not a portable state or local collection binding"),
                ));
            };
            (Target::State(state.clone()), state.register_type.clone())
        };
        let RegisterType::List(element_ty) = current_ty.clone() else {
            return Err(unsupported(
                path,
                "collection mutation",
                "mutation target must be a portable collection value",
            ));
        };
        let element_ty = *element_ty;
        let load_current = |lowerer: &mut Self| -> Result<Register, PortableCompileError> {
            let dst = lowerer.allocate(current_ty.clone(), path)?;
            match &target {
                Target::Bound(register) => {
                    lowerer.instructions.push(Instruction::Move {
                        dst,
                        src: *register,
                    });
                }
                Target::State(state) => {
                    lowerer.instructions.push(Instruction::LoadState {
                        dst,
                        state: state.id,
                    });
                }
            }
            Ok(dst)
        };
        let store_result = |lowerer: &mut Self, src: Register| match &target {
            Target::Bound(register) => {
                lowerer.instructions.push(Instruction::Move {
                    dst: *register,
                    src,
                });
            }
            Target::State(state) => {
                lowerer.instructions.push(Instruction::StoreState {
                    state: state.id,
                    src,
                });
            }
        };
        let arg = |index: usize| -> Result<&Expr, PortableCompileError> {
            arguments.get(index).ok_or_else(|| {
                unsupported(path, "collection mutation", "missing mutation argument")
            })
        };
        match operation {
            Mutation::Replace => {
                let (src, ty) = self.lower_expr(arg(0)?, path)?;
                if ty != current_ty {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "replacement value type does not match the collection state type",
                    ));
                }
                store_result(self, src);
                Ok(())
            }
            Mutation::ArrayAppend => {
                let (item_reg, item_ty) = self.lower_expr(arg(0)?, path)?;
                if item_ty != element_ty {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "appended item type does not match the element type",
                    ));
                }
                let current = load_current(self)?;
                let dst = self.allocate(current_ty.clone(), path)?;
                self.instructions.push(Instruction::ListAppend {
                    dst,
                    list: current,
                    item: item_reg,
                });
                store_result(self, dst);
                Ok(())
            }
            Mutation::ArrayRemoveAt => {
                let (index_reg, index_ty) = self.lower_expr(arg(0)?, path)?;
                if index_ty != RegisterType::I32 {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "remove index must have Int32 type",
                    ));
                }
                let current = load_current(self)?;
                let len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst: len,
                    list: current,
                });
                let zero = self.const_i32(0, path)?;
                let one = self.const_i32(1, path)?;
                // Trap (oracle errors) when index is negative or >= len.
                let false_reg = self.allocate(RegisterType::Bool, path)?;
                let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: false_reg,
                    value: false_index,
                });
                let is_negative = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: is_negative,
                    lhs: index_reg,
                    rhs: zero,
                });
                let trap_a = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_negative,
                    target: 0,
                });
                let in_bounds = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: in_bounds,
                    lhs: index_reg,
                    rhs: len,
                });
                let is_out = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_out,
                    lhs: in_bounds,
                    rhs: false_reg,
                });
                let trap_b = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_out,
                    target: 0,
                });
                let proceed = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let trap_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(trap_a, trap_target, path)?;
                self.patch_jump_if(trap_b, trap_target, path)?;
                let dummy = self.allocate(element_ty.clone(), path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: dummy,
                    list: current,
                    index: len,
                });
                let proceed_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(proceed, proceed_target, path)?;
                let (result_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let element_reg = self.allocate(element_ty.clone(), path)?;
                let (index, _len2, loop_head, exit_jump) =
                    self.emit_list_loop_header(current, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: current,
                    index,
                });
                let is_removed = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_removed,
                    lhs: index,
                    rhs: index_reg,
                });
                let skip = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_removed,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: element_reg,
                });
                let step_start = instruction_target(self.instructions.len(), path)?;
                self.emit_loop_step(index, one, loop_head, path)?;
                self.patch_jump_if(skip, step_start, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                store_result(self, result_reg);
                Ok(())
            }
            Mutation::ArrayMove => {
                let (from_reg, from_ty) = self.lower_expr(arg(0)?, path)?;
                let (to_reg, to_ty) = self.lower_expr(arg(1)?, path)?;
                if from_ty != RegisterType::I32 || to_ty != RegisterType::I32 {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "move indexes must have Int32 type",
                    ));
                }
                let current = load_current(self)?;
                let len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst: len,
                    list: current,
                });
                let zero = self.const_i32(0, path)?;
                let one = self.const_i32(1, path)?;
                let false_reg = self.allocate(RegisterType::Bool, path)?;
                let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: false_reg,
                    value: false_index,
                });
                // Oracle: out-of-bounds or equal indexes are a no-op.
                let mut bad_jumps: Vec<usize> = Vec::new();
                let mut emit_bad_if =
                    |lowerer: &mut Self, condition: Register| -> Result<(), PortableCompileError> {
                        let at = lowerer.instructions.len();
                        lowerer.instructions.push(Instruction::JumpIf {
                            condition,
                            target: 0,
                        });
                        bad_jumps.push(at);
                        Ok(())
                    };
                let from_negative = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: from_negative,
                    lhs: from_reg,
                    rhs: zero,
                });
                emit_bad_if(self, from_negative)?;
                let from_in = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: from_in,
                    lhs: from_reg,
                    rhs: len,
                });
                let from_out = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: from_out,
                    lhs: from_in,
                    rhs: false_reg,
                });
                emit_bad_if(self, from_out)?;
                let to_negative = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: to_negative,
                    lhs: to_reg,
                    rhs: zero,
                });
                emit_bad_if(self, to_negative)?;
                let to_in = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: to_in,
                    lhs: to_reg,
                    rhs: len,
                });
                let to_out = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: to_out,
                    lhs: to_in,
                    rhs: false_reg,
                });
                emit_bad_if(self, to_out)?;
                let equal = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: equal,
                    lhs: from_reg,
                    rhs: to_reg,
                });
                emit_bad_if(self, equal)?;
                let proceed = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                // Unchanged block: store the current value back.
                let bad_target = instruction_target(self.instructions.len(), path)?;
                for at in &bad_jumps {
                    self.patch_jump_if(*at, bad_target, path)?;
                }
                store_result(self, current);
                let done_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let proceed_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(proceed, proceed_target, path)?;
                let moved = self.allocate(element_ty.clone(), path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: moved,
                    list: current,
                    index: from_reg,
                });
                // Two-phase move matching the oracle: first copy the
                // list without `from`, then insert `moved` at `to`.
                let (tmp_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let element_reg = self.allocate(element_ty.clone(), path)?;
                let (index, _len2, loop_head, exit_jump) =
                    self.emit_list_loop_header(current, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: current,
                    index,
                });
                let is_from = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_from,
                    lhs: index,
                    rhs: from_reg,
                });
                let skip_from = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_from,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: tmp_reg,
                    list: tmp_reg,
                    item: element_reg,
                });
                let step_start = instruction_target(self.instructions.len(), path)?;
                self.emit_loop_step(index, one, loop_head, path)?;
                self.patch_jump_if(skip_from, step_start, path)?;
                let phase1_end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, phase1_end, path)?;
                let (result_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let (index2, _len3, loop2_head, exit2_jump) =
                    self.emit_list_loop_header(tmp_reg, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: tmp_reg,
                    index: index2,
                });
                let is_to = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_to,
                    lhs: index2,
                    rhs: to_reg,
                });
                let not_to = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: not_to,
                    lhs: is_to,
                    rhs: false_reg,
                });
                let skip_insert = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: not_to,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: moved,
                });
                let append_elem = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_insert, append_elem, path)?;
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: element_reg,
                });
                self.emit_loop_step(index2, one, loop2_head, path)?;
                let end2 = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit2_jump, end2, path)?;
                // `to == len - 1` inserts at the end (index == tmp len).
                let tmp_len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::SubI32 {
                    dst: tmp_len,
                    lhs: len,
                    rhs: one,
                });
                let at_end = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: at_end,
                    lhs: to_reg,
                    rhs: tmp_len,
                });
                let skip_append = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: at_end,
                    target: 0,
                });
                let store_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let append_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_append, append_target, path)?;
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: moved,
                });
                let store_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(store_jump, store_target, path)?;
                store_result(self, result_reg);
                let final_end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(done_jump, final_end, path)?;
                Ok(())
            }
            Mutation::ArrayMoveSubset => {
                let (from_reg, from_ty) = self.lower_expr(arg(0)?, path)?;
                let (to_reg, to_ty) = self.lower_expr(arg(1)?, path)?;
                let (subset_reg, subset_ty) = self.lower_expr(arg(2)?, path)?;
                if from_ty != RegisterType::I32 || to_ty != RegisterType::I32 {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "moveSubset indexes must have Int32 type",
                    ));
                }
                if subset_ty != current_ty {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "moveSubset subset type does not match the collection type",
                    ));
                }
                let current = load_current(self)?;
                let subset_len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst: subset_len,
                    list: subset_reg,
                });
                let zero = self.const_i32(0, path)?;
                let one = self.const_i32(1, path)?;
                let false_reg = self.allocate(RegisterType::Bool, path)?;
                let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: false_reg,
                    value: false_index,
                });
                let mut bad_jumps: Vec<usize> = Vec::new();
                let mut emit_bad_if =
                    |lowerer: &mut Self, condition: Register| -> Result<(), PortableCompileError> {
                        let at = lowerer.instructions.len();
                        lowerer.instructions.push(Instruction::JumpIf {
                            condition,
                            target: 0,
                        });
                        bad_jumps.push(at);
                        Ok(())
                    };
                let from_negative = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: from_negative,
                    lhs: from_reg,
                    rhs: zero,
                });
                emit_bad_if(self, from_negative)?;
                let from_in = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: from_in,
                    lhs: from_reg,
                    rhs: subset_len,
                });
                let from_out = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: from_out,
                    lhs: from_in,
                    rhs: false_reg,
                });
                emit_bad_if(self, from_out)?;
                let to_negative = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: to_negative,
                    lhs: to_reg,
                    rhs: zero,
                });
                emit_bad_if(self, to_negative)?;
                let to_in = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: to_in,
                    lhs: to_reg,
                    rhs: subset_len,
                });
                let to_out = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: to_out,
                    lhs: to_in,
                    rhs: false_reg,
                });
                emit_bad_if(self, to_out)?;
                let equal = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: equal,
                    lhs: from_reg,
                    rhs: to_reg,
                });
                emit_bad_if(self, equal)?;
                let proceed = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let bad_target = instruction_target(self.instructions.len(), path)?;
                for at in &bad_jumps {
                    self.patch_jump_if(*at, bad_target, path)?;
                }
                store_result(self, current);
                let done_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let proceed_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(proceed, proceed_target, path)?;
                // Reordered subset: move(from -> to) over `subset`.
                let moved = self.allocate(element_ty.clone(), path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: moved,
                    list: subset_reg,
                    index: from_reg,
                });
                let subset_element = self.allocate(element_ty.clone(), path)?;
                // Phase 1: subset without `from`.
                let (tmp_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let (sub_index, _sub_len, sub_head, sub_exit) =
                    self.emit_list_loop_header(subset_reg, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: subset_element,
                    list: subset_reg,
                    index: sub_index,
                });
                let is_from = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_from,
                    lhs: sub_index,
                    rhs: from_reg,
                });
                let skip_from = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_from,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: tmp_reg,
                    list: tmp_reg,
                    item: subset_element,
                });
                let step_start = instruction_target(self.instructions.len(), path)?;
                self.emit_loop_step(sub_index, one, sub_head, path)?;
                self.patch_jump_if(skip_from, step_start, path)?;
                let phase1_end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(sub_exit, phase1_end, path)?;
                // Phase 2: insert `moved` at `to`.
                let (reordered_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let (index2, _len3, loop2_head, exit2_jump) =
                    self.emit_list_loop_header(tmp_reg, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: subset_element,
                    list: tmp_reg,
                    index: index2,
                });
                let is_to = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_to,
                    lhs: index2,
                    rhs: to_reg,
                });
                let not_to = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: not_to,
                    lhs: is_to,
                    rhs: false_reg,
                });
                let skip_insert = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: not_to,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: reordered_reg,
                    list: reordered_reg,
                    item: moved,
                });
                let append_elem = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_insert, append_elem, path)?;
                self.instructions.push(Instruction::ListAppend {
                    dst: reordered_reg,
                    list: reordered_reg,
                    item: subset_element,
                });
                self.emit_loop_step(index2, one, loop2_head, path)?;
                let end2 = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit2_jump, end2, path)?;
                let tmp_len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::SubI32 {
                    dst: tmp_len,
                    lhs: subset_len,
                    rhs: one,
                });
                let at_end = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: at_end,
                    lhs: to_reg,
                    rhs: tmp_len,
                });
                let skip_append = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: at_end,
                    target: 0,
                });
                let cursor_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let append_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_append, append_target, path)?;
                self.instructions.push(Instruction::ListAppend {
                    dst: reordered_reg,
                    list: reordered_reg,
                    item: moved,
                });
                let cursor_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(cursor_jump, cursor_target, path)?;
                // Cursor walk over the backing list (oracle order).
                let (result_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let cursor = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::Move {
                    dst: cursor,
                    src: zero,
                });
                let element_reg = self.allocate(element_ty.clone(), path)?;
                let (index, _len2, loop_head, exit_jump) =
                    self.emit_list_loop_header(current, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: current,
                    index,
                });
                let cursor_in = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: cursor_in,
                    lhs: cursor,
                    rhs: subset_len,
                });
                let cursor_out = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: cursor_out,
                    lhs: cursor_in,
                    rhs: false_reg,
                });
                let use_backing_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: cursor_out,
                    target: 0,
                });
                let subset_at_cursor = self.allocate(element_ty.clone(), path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: subset_at_cursor,
                    list: subset_reg,
                    index: cursor,
                });
                let matches = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: matches,
                    lhs: element_reg,
                    rhs: subset_at_cursor,
                });
                let use_backing2 = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: matches,
                    target: 0,
                });
                let backing_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let replace_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(use_backing2, replace_target, path)?;
                let reordered_at_cursor = self.allocate(element_ty.clone(), path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: reordered_at_cursor,
                    list: reordered_reg,
                    index: cursor,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: reordered_at_cursor,
                });
                self.instructions.push(Instruction::AddI32 {
                    dst: cursor,
                    lhs: cursor,
                    rhs: one,
                });
                let after_replace = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let backing_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(use_backing_jump, backing_target, path)?;
                self.patch_jump(backing_jump, backing_target, path)?;
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: element_reg,
                });
                let step_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(after_replace, step_target, path)?;
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                store_result(self, result_reg);
                let final_end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(done_jump, final_end, path)?;
                Ok(())
            }
            Mutation::SetInsert | Mutation::SetRemove => {
                let (item_reg, item_ty) = self.lower_expr(arg(0)?, path)?;
                if item_ty != element_ty {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "set item type does not match the element type",
                    ));
                }
                let current = load_current(self)?;
                let one = self.const_i32(1, path)?;
                let element_reg = self.allocate(element_ty.clone(), path)?;
                let found = self.allocate(RegisterType::Bool, path)?;
                let (result_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let (index, _len, loop_head, exit_jump) =
                    self.emit_list_loop_header(current, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: current,
                    index,
                });
                let is_item = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_item,
                    lhs: element_reg,
                    rhs: item_reg,
                });
                // found registers OR-accumulation via Move under branch.
                let skip_set = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_item,
                    target: 0,
                });
                let set_found = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let set_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_set, set_target, path)?;
                let true_reg = self.allocate(RegisterType::Bool, path)?;
                let true_index = push_constant(self.constants, Constant::Bool(true), path)?;
                self.instructions.push(Instruction::Const {
                    dst: true_reg,
                    value: true_index,
                });
                self.instructions.push(Instruction::Move {
                    dst: found,
                    src: true_reg,
                });
                let after_set = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(set_found, after_set, path)?;
                if matches!(operation, Mutation::SetRemove) {
                    let skip_append = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: is_item,
                        target: 0,
                    });
                    self.instructions.push(Instruction::ListAppend {
                        dst: result_reg,
                        list: result_reg,
                        item: element_reg,
                    });
                    let after_append = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(skip_append, after_append, path)?;
                } else {
                    self.instructions.push(Instruction::ListAppend {
                        dst: result_reg,
                        list: result_reg,
                        item: element_reg,
                    });
                }
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                // `found` starts uninitialized; initialize before loop
                // would be needed for the insert check below. The loop
                // above only writes it on a hit; when no hit occurred
                // the register is unreadable, so record the search by
                // re-deriving membership from the result list instead:
                // for insert, append when the result lacks the item.
                if matches!(operation, Mutation::SetInsert) {
                    let _ = found;
                    let present = self.allocate(RegisterType::Bool, path)?;
                    let present_reg = self.allocate(RegisterType::Bool, path)?;
                    let false_reg = self.allocate(RegisterType::Bool, path)?;
                    let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                    self.instructions.push(Instruction::Const {
                        dst: false_reg,
                        value: false_index,
                    });
                    self.instructions.push(Instruction::Move {
                        dst: present_reg,
                        src: false_reg,
                    });
                    let scan_element = self.allocate(element_ty.clone(), path)?;
                    let (scan_index, _scan_len, scan_head, scan_exit) =
                        self.emit_list_loop_header(result_reg, path)?;
                    self.instructions.push(Instruction::ListGet {
                        dst: scan_element,
                        list: result_reg,
                        index: scan_index,
                    });
                    let is_item = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(Instruction::Equal {
                        dst: is_item,
                        lhs: scan_element,
                        rhs: item_reg,
                    });
                    let skip_set = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: is_item,
                        target: 0,
                    });
                    let set_present = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    let set_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(skip_set, set_target, path)?;
                    let true_reg = self.allocate(RegisterType::Bool, path)?;
                    let true_index = push_constant(self.constants, Constant::Bool(true), path)?;
                    self.instructions.push(Instruction::Const {
                        dst: true_reg,
                        value: true_index,
                    });
                    self.instructions.push(Instruction::Move {
                        dst: present_reg,
                        src: true_reg,
                    });
                    let after_set = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump(set_present, after_set, path)?;
                    let _ = present;
                    self.emit_loop_step(scan_index, one, scan_head, path)?;
                    let scan_end = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(scan_exit, scan_end, path)?;
                    let skip_append = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: present_reg,
                        target: 0,
                    });
                    self.instructions.push(Instruction::ListAppend {
                        dst: result_reg,
                        list: result_reg,
                        item: item_reg,
                    });
                    let after_append = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(skip_append, after_append, path)?;
                }
                store_result(self, result_reg);
                Ok(())
            }
            Mutation::MapSet => {
                let (key_reg, key_ty) = self.lower_expr(arg(0)?, path)?;
                let (value_reg, value_ty) = self.lower_expr(arg(1)?, path)?;
                let RegisterType::ValueType(pair_id) = &element_ty else {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "map set requires a portable map value",
                    ));
                };
                let (expected_key_ty, expected_value_ty) =
                    self.types.pair_field_types(*pair_id).ok_or_else(|| {
                        unsupported(
                            path,
                            "collection mutation",
                            "map pair descriptor is malformed",
                        )
                    })?;
                if key_ty != expected_key_ty || value_ty != expected_value_ty {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "map set key/value types do not match the map type",
                    ));
                }
                let pair_id = *pair_id;
                let new_pair = self.allocate(RegisterType::ValueType(pair_id), path)?;
                self.instructions.push(Instruction::MakeRecord {
                    dst: new_pair,
                    fields: vec![key_reg, value_reg],
                });
                let current = load_current(self)?;
                let one = self.const_i32(1, path)?;
                let (result_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let pair_reg = self.allocate(RegisterType::ValueType(pair_id), path)?;
                let entry_key = self.allocate(expected_key_ty.clone(), path)?;
                let replaced = self.allocate(RegisterType::Bool, path)?;
                let false_reg = self.allocate(RegisterType::Bool, path)?;
                let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: false_reg,
                    value: false_index,
                });
                self.instructions.push(Instruction::Move {
                    dst: replaced,
                    src: false_reg,
                });
                let (index, _len, loop_head, exit_jump) =
                    self.emit_list_loop_header(current, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: pair_reg,
                    list: current,
                    index,
                });
                self.instructions.push(Instruction::GetField {
                    dst: entry_key,
                    record: pair_reg,
                    field: 0,
                });
                let is_key = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_key,
                    lhs: entry_key,
                    rhs: key_reg,
                });
                let skip_replace = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_key,
                    target: 0,
                });
                let do_replace = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let replace_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_replace, replace_target, path)?;
                let true_reg = self.allocate(RegisterType::Bool, path)?;
                let true_index = push_constant(self.constants, Constant::Bool(true), path)?;
                self.instructions.push(Instruction::Const {
                    dst: true_reg,
                    value: true_index,
                });
                self.instructions.push(Instruction::Move {
                    dst: replaced,
                    src: true_reg,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: new_pair,
                });
                let after_replace = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(do_replace, after_replace, path)?;
                let skip_append = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_key,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: pair_reg,
                });
                let after_append = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_append, after_append, path)?;
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                let skip_new = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: replaced,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: new_pair,
                });
                let after_new = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_new, after_new, path)?;
                store_result(self, result_reg);
                Ok(())
            }
            Mutation::MapRemove => {
                let (key_reg, key_ty) = self.lower_expr(arg(0)?, path)?;
                let RegisterType::ValueType(pair_id) = &element_ty else {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "map remove requires a portable map value",
                    ));
                };
                let (expected_key_ty, _) =
                    self.types.pair_field_types(*pair_id).ok_or_else(|| {
                        unsupported(
                            path,
                            "collection mutation",
                            "map pair descriptor is malformed",
                        )
                    })?;
                if key_ty != expected_key_ty {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "map remove key type does not match the map key type",
                    ));
                }
                let pair_id = *pair_id;
                let current = load_current(self)?;
                let one = self.const_i32(1, path)?;
                let (result_reg, _) = self.empty_list(element_ty.clone(), path)?;
                let pair_reg = self.allocate(RegisterType::ValueType(pair_id), path)?;
                let entry_key = self.allocate(expected_key_ty, path)?;
                let (index, _len, loop_head, exit_jump) =
                    self.emit_list_loop_header(current, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: pair_reg,
                    list: current,
                    index,
                });
                self.instructions.push(Instruction::GetField {
                    dst: entry_key,
                    record: pair_reg,
                    field: 0,
                });
                let is_key = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_key,
                    lhs: entry_key,
                    rhs: key_reg,
                });
                let skip = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_key,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: pair_reg,
                });
                let after = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip, after, path)?;
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                store_result(self, result_reg);
                Ok(())
            }
            Mutation::MapClear => {
                if !arguments.is_empty() {
                    return Err(unsupported(
                        path,
                        "collection mutation",
                        "map clear expects no arguments",
                    ));
                }
                let (result_reg, _) = self.empty_list(element_ty.clone(), path)?;
                store_result(self, result_reg);
                Ok(())
            }
        }
    }

    fn lower_actions(
        &mut self,
        actions: &[Action],
        path: &str,
    ) -> Result<bool, PortableCompileError> {
        self.scopes.push(BTreeMap::new());
        let mut falls_through = true;
        for (index, action) in actions.iter().enumerate() {
            if !falls_through {
                return Err(unsupported(
                    path,
                    "unreachable action",
                    "actions after an unconditional return or loop transfer are not supported",
                ));
            }
            let action_path = format!("{path}[{index}]");
            falls_through = match action {
                Action::Return { value } => {
                    let Some(result_type) = self.info.result.clone() else {
                        return Err(unsupported(
                            &action_path,
                            "return",
                            "void portable callbacks cannot return a value",
                        ));
                    };
                    let (register, ty) =
                        self.lower_expr_with_expected_reg(value, &result_type, &action_path)?;
                    let register = self.wrap_return_value(
                        register,
                        &ty,
                        &result_type,
                        &self.function.return_type,
                        &action_path,
                    )?;
                    self.instructions.push(Instruction::Return {
                        value: Some(register),
                    });
                    false
                }
                Action::If {
                    condition,
                    then_branch,
                    else_branch,
                } => {
                    let (condition, ty) = self.lower_expr(condition, &action_path)?;
                    if ty != RegisterType::Bool {
                        return Err(unsupported(
                            &action_path,
                            "if condition",
                            "condition must have Bool type",
                        ));
                    }
                    let branch_to_then = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition,
                        target: 0,
                    });
                    let else_falls = if let Some(branch) = else_branch {
                        self.lower_actions(branch, &format!("{action_path}.else"))?
                    } else {
                        true
                    };
                    let jump_to_end = if else_falls {
                        let at = self.instructions.len();
                        self.instructions.push(Instruction::Jump { target: 0 });
                        Some(at)
                    } else {
                        None
                    };
                    let then_target = instruction_target(self.instructions.len(), &action_path)?;
                    self.patch_jump_if(branch_to_then, then_target, &action_path)?;
                    let then_falls =
                        self.lower_actions(then_branch, &format!("{action_path}.then"))?;
                    let end_target = instruction_target(self.instructions.len(), &action_path)?;
                    if let Some(at) = jump_to_end {
                        self.patch_jump(at, end_target, &action_path)?;
                    }
                    else_falls || then_falls
                }
                Action::While { condition, body } => {
                    let preheader_guards =
                        self.prepare_while_loop_preheader(condition, body, &action_path)?;
                    let condition_target =
                        instruction_target(self.instructions.len(), &action_path)?;
                    let (condition, ty) = self.lower_expr(condition, &action_path)?;
                    if ty != RegisterType::Bool {
                        self.restore_while_loop_guards(preheader_guards);
                        return Err(unsupported(
                            &action_path,
                            "while condition",
                            "condition must have Bool type",
                        ));
                    }
                    let body_branch = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition,
                        target: 0,
                    });
                    let exit_jump = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    let body_target = instruction_target(self.instructions.len(), &action_path)?;
                    self.patch_jump_if(body_branch, body_target, &action_path)?;
                    self.loop_stack.push(LoopContext {
                        breaks: Vec::new(),
                        continues: Vec::new(),
                    });
                    let body_falls = match self.lower_actions(body, &format!("{action_path}.body"))
                    {
                        Ok(falls) => falls,
                        Err(err) => {
                            self.restore_while_loop_guards(preheader_guards);
                            return Err(err);
                        }
                    };
                    if body_falls {
                        self.instructions.push(Instruction::Jump {
                            target: condition_target,
                        });
                    }
                    let loop_context = self.loop_stack.pop().ok_or_else(|| {
                        unsupported(&action_path, "while loop", "loop context was lost")
                    })?;
                    let exit_target = instruction_target(self.instructions.len(), &action_path)?;
                    self.patch_jump(exit_jump, exit_target, &action_path)?;
                    for at in loop_context.breaks {
                        self.patch_jump(at, exit_target, &action_path)?;
                    }
                    for at in loop_context.continues {
                        self.patch_jump(at, condition_target, &action_path)?;
                    }
                    self.finish_while_loop_epilogue(preheader_guards);
                    true
                }
                Action::Break => {
                    let at = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    let Some(context) = self.loop_stack.last_mut() else {
                        return Err(unsupported(
                            &action_path,
                            "break",
                            "break must be inside a supported loop",
                        ));
                    };
                    context.breaks.push(at);
                    false
                }
                Action::Continue => {
                    let at = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    let Some(context) = self.loop_stack.last_mut() else {
                        return Err(unsupported(
                            &action_path,
                            "continue",
                            "continue must be inside a supported loop",
                        ));
                    };
                    context.continues.push(at);
                    false
                }
                Action::Let { name, ty, value } => {
                    let expected = self.types.register_type(ty).ok_or_else(|| {
                        unsupported(
                            &action_path,
                            "local binding",
                            &format!("let binding `{name}` type is outside the portable subset"),
                        )
                    })?;
                    let (register, register_ty) =
                        self.lower_expr_with_expected_reg(value, &expected, &action_path)?;
                    // Present-wrap into an optional declaration
                    // (`let x: Int32? = 41`), mirroring return sites.
                    let (register, register_ty) = if register_ty != expected {
                        let wrapped =
                            self.wrap_present(register, &register_ty, &expected, &action_path)?;
                        if wrapped == register {
                            return Err(unsupported(
                                &action_path,
                                "local binding",
                                "let value type does not match its declaration",
                            ));
                        }
                        (wrapped, expected.clone())
                    } else {
                        (register, register_ty)
                    };
                    self.bind_local(name, register, register_ty, &action_path)?;
                    true
                }
                Action::For {
                    name,
                    iterable,
                    body,
                } => {
                    let (list, list_ty) = self.lower_expr(iterable, &action_path)?;
                    let RegisterType::List(element) = &list_ty else {
                        return Err(unsupported(
                            &action_path,
                            "for loop",
                            "portable for loops iterate list values; ranges, maps, and sets are unsupported",
                        ));
                    };
                    let element_ty = (**element).clone();
                    let index = self.allocate(RegisterType::I32, &action_path)?;
                    let zero = push_constant(self.constants, Constant::I32(0), &action_path)?;
                    self.instructions.push(Instruction::Const {
                        dst: index,
                        value: zero,
                    });
                    let one = self.allocate(RegisterType::I32, &action_path)?;
                    let one_index = push_constant(self.constants, Constant::I32(1), &action_path)?;
                    self.instructions.push(Instruction::Const {
                        dst: one,
                        value: one_index,
                    });
                    let len = self.allocate(RegisterType::I32, &action_path)?;
                    self.instructions
                        .push(Instruction::ListLen { dst: len, list });
                    let condition_target =
                        instruction_target(self.instructions.len(), &action_path)?;
                    let flag = self.allocate(RegisterType::Bool, &action_path)?;
                    self.instructions.push(Instruction::Equal {
                        dst: flag,
                        lhs: index,
                        rhs: len,
                    });
                    let exit_branch = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: flag,
                        target: 0,
                    });
                    let item = self.allocate(element_ty.clone(), &action_path)?;
                    self.instructions.push(Instruction::ListGet {
                        dst: item,
                        list,
                        index,
                    });
                    self.loop_stack.push(LoopContext {
                        breaks: Vec::new(),
                        continues: Vec::new(),
                    });
                    self.scopes.push(BTreeMap::new());
                    self.bind_local(name, item, element_ty, &action_path)?;
                    let _body_falls = self.lower_actions(body, &format!("{action_path}.body"))?;
                    self.scopes.pop();
                    let increment_target =
                        instruction_target(self.instructions.len(), &action_path)?;
                    self.instructions.push(Instruction::AddI32 {
                        dst: index,
                        lhs: index,
                        rhs: one,
                    });
                    self.instructions.push(Instruction::Jump {
                        target: condition_target,
                    });
                    let exit_target = instruction_target(self.instructions.len(), &action_path)?;
                    self.patch_jump_if(exit_branch, exit_target, &action_path)?;
                    let loop_context = self.loop_stack.pop().ok_or_else(|| {
                        unsupported(&action_path, "for loop", "loop context was lost")
                    })?;
                    for at in loop_context.breaks {
                        self.patch_jump(at, exit_target, &action_path)?;
                    }
                    for at in loop_context.continues {
                        self.patch_jump(at, increment_target, &action_path)?;
                    }
                    true
                }
                Action::Assign { name, value } => {
                    self.lower_assign(name, value, &action_path)?;
                    true
                }
                Action::ForMap {
                    key_name,
                    value_name,
                    iterable,
                    body,
                } => {
                    // ABI 8: iterate a map register (list of pair
                    // records), binding key/value names to fields 0/1.
                    let (list, list_ty) = self.lower_expr(iterable, &action_path)?;
                    let RegisterType::List(element) = &list_ty else {
                        return Err(unsupported(
                            &action_path,
                            "for loop",
                            "portable for-map loops iterate map values; the iterable must have a Map type",
                        ));
                    };
                    let RegisterType::ValueType(pair_id) = **element else {
                        return Err(unsupported(
                            &action_path,
                            "for loop",
                            "portable for-map loops iterate map values (lists of pair records)",
                        ));
                    };
                    let (key_ty, value_ty) =
                        self.types.pair_field_types(pair_id).ok_or_else(|| {
                            unsupported(
                                &action_path,
                                "for loop",
                                "map pair descriptor is not a declared pair record",
                            )
                        })?;
                    let index = self.allocate(RegisterType::I32, &action_path)?;
                    let zero = push_constant(self.constants, Constant::I32(0), &action_path)?;
                    self.instructions.push(Instruction::Const {
                        dst: index,
                        value: zero,
                    });
                    let one = self.allocate(RegisterType::I32, &action_path)?;
                    let one_index = push_constant(self.constants, Constant::I32(1), &action_path)?;
                    self.instructions.push(Instruction::Const {
                        dst: one,
                        value: one_index,
                    });
                    let len = self.allocate(RegisterType::I32, &action_path)?;
                    self.instructions
                        .push(Instruction::ListLen { dst: len, list });
                    let condition_target =
                        instruction_target(self.instructions.len(), &action_path)?;
                    let flag = self.allocate(RegisterType::Bool, &action_path)?;
                    self.instructions.push(Instruction::Equal {
                        dst: flag,
                        lhs: index,
                        rhs: len,
                    });
                    let exit_branch = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: flag,
                        target: 0,
                    });
                    let pair = self.allocate(RegisterType::ValueType(pair_id), &action_path)?;
                    self.instructions.push(Instruction::ListGet {
                        dst: pair,
                        list,
                        index,
                    });
                    let key_register = self.allocate(key_ty.clone(), &action_path)?;
                    self.instructions.push(Instruction::GetField {
                        dst: key_register,
                        record: pair,
                        field: 0,
                    });
                    let value_register = self.allocate(value_ty.clone(), &action_path)?;
                    self.instructions.push(Instruction::GetField {
                        dst: value_register,
                        record: pair,
                        field: 1,
                    });
                    self.loop_stack.push(LoopContext {
                        breaks: Vec::new(),
                        continues: Vec::new(),
                    });
                    self.scopes.push(BTreeMap::new());
                    self.bind_local(key_name, key_register, key_ty, &action_path)?;
                    self.bind_local(value_name, value_register, value_ty, &action_path)?;
                    let _ = self.lower_actions(body, &format!("{action_path}.body"))?;
                    self.scopes.pop();
                    let increment_target =
                        instruction_target(self.instructions.len(), &action_path)?;
                    self.instructions.push(Instruction::AddI32 {
                        dst: index,
                        lhs: index,
                        rhs: one,
                    });
                    self.instructions.push(Instruction::Jump {
                        target: condition_target,
                    });
                    let exit_target = instruction_target(self.instructions.len(), &action_path)?;
                    self.patch_jump_if(exit_branch, exit_target, &action_path)?;
                    let loop_context = self.loop_stack.pop().ok_or_else(|| {
                        unsupported(&action_path, "for loop", "loop context was lost")
                    })?;
                    for at in loop_context.breaks {
                        self.patch_jump(at, exit_target, &action_path)?;
                    }
                    for at in loop_context.continues {
                        self.patch_jump(at, increment_target, &action_path)?;
                    }
                    true
                }
                Action::TaskLaunch {
                    handle,
                    executor,
                    actions: launched,
                } => {
                    self.lower_task_launch(handle.as_deref(), executor, launched, &action_path)?;
                    true
                }
                Action::TaskCancel { handle } => {
                    let token = self.read_handle_token(handle, &action_path)?;
                    self.instructions
                        .push(Instruction::CancelTask { src: token });
                    true
                }
                Action::Expression(expression) => {
                    // Statement expressions (awaited calls whose value is
                    // discarded) lower and drop their result register.
                    self.lower_expr(expression, &action_path)?;
                    true
                }
                Action::TryCatch {
                    body,
                    error_catches,
                    catch_body,
                } => {
                    // Legacy ABI 3 shape (`try { await <one suspension> }
                    // catch { }` in async bodies) keeps its historical
                    // handler-free encoding byte-identically; every other
                    // try/catch uses the unified handler lowering below.
                    if self.async_mode
                        && error_catches.is_empty()
                        && matches!(catch_body.as_deref(), Some([]))
                        && matches!(body.as_slice(), [Action::Expression(expr)] if matches!(
                            match expr {
                                Expr::TryAwait(inner) | Expr::Await(inner) => inner.as_ref(),
                                other => other,
                            },
                            Expr::TimeCall { method: TimeMethod::Sleep, .. }
                        ))
                    {
                        let [Action::Expression(awaited)] = body.as_slice() else {
                            unreachable!("legacy shape checked above");
                        };
                        let inner = match awaited {
                            Expr::TryAwait(inner) | Expr::Await(inner) => inner.as_ref(),
                            other => other,
                        };
                        match inner {
                            Expr::TimeCall {
                                method: TimeMethod::Sleep,
                                arguments,
                                ..
                            } => {
                                let [argument] = arguments.as_slice() else {
                                    return Err(unsupported(
                                        &action_path,
                                        "async capability arguments",
                                        "`Time.sleep` requires exactly one scalar Int64 argument",
                                    ));
                                };
                                self.emit_time_sleep(argument, &action_path)?;
                            }
                            _ => {
                                self.lower_expr(inner, &action_path)?;
                            }
                        }
                        true
                    } else {
                        // Unified sync/async try/catch (ABI 9 + typed arms):
                        // EnterTry/ExitTry around the body; a thrown payload
                        // lands in the catch block. Handlers persist across
                        // suspension in the VM executor, so async bodies use
                        // this same lowering. Flat catches bind no payload;
                        // typed plugin-error arms bind the synthesized error
                        // enum register and dispatch per variant with
                        // parameter-field extraction.
                        let typed_descriptor: Option<u32> = if error_catches.is_empty() {
                            None
                        } else {
                            let first = &error_catches[0];
                            let mut seen_variants = BTreeSet::new();
                            for arm in error_catches {
                                if arm.namespace != first.namespace
                                    || arm.error_type != first.error_type
                                {
                                    return Err(unsupported(
                                        &action_path,
                                        "try/catch",
                                        "typed catch arms must all match one plugin error type",
                                    ));
                                }
                                if !seen_variants.insert(arm.variant.clone()) {
                                    return Err(unsupported(
                                        &action_path,
                                        "try/catch",
                                        &format!(
                                            "duplicate typed catch arm for variant `{}`",
                                            arm.variant
                                        ),
                                    ));
                                }
                            }
                            let arms: Vec<(String, Vec<(String, Type)>)> = error_catches
                                .iter()
                                .map(|arm| {
                                    (
                                        arm.variant.clone(),
                                        arm.parameters
                                            .iter()
                                            .map(|(name, _, ty)| (name.clone(), ty.clone()))
                                            .collect(),
                                    )
                                })
                                .collect();
                            Some(
                            self.types
                                .plugin_error_descriptor(
                                    &first.namespace,
                                    &first.error_type,
                                    &arms,
                                )
                                .ok_or_else(|| {
                                    unsupported(
                                        &action_path,
                                        "try/catch",
                                        &format!(
                                            "typed catch arm payload type for `{}.{}` is outside the portable subset",
                                            first.namespace, first.error_type
                                        ),
                                    )
                                })?,
                        )
                        };
                        struct FailureScan<'a> {
                            infos: &'a BTreeMap<String, FunctionInfo>,
                            types: &'a mut PortableTypes,
                            failures: Vec<RegisterType>,
                        }
                        impl nexa_ir::walk::IrVisitor for FailureScan<'_> {
                            fn visit_expr(&mut self, expr: &Expr) {
                                match expr {
                                    Expr::Call {
                                        name,
                                        is_throwing: true,
                                        ..
                                    } => {
                                        if let Some(failure) = self
                                            .infos
                                            .get(name)
                                            .and_then(|info| info.failure.clone())
                                        {
                                            self.failures.push(failure);
                                        }
                                    }
                                    Expr::Try { error_type, .. } => {
                                        if let Some(failure) = self.types.register_type(error_type)
                                        {
                                            self.failures.push(failure);
                                        }
                                    }
                                    // Throwing plugin calls and awaited
                                    // sleeps fail through the message
                                    // channel: their payload register is
                                    // String-typed for flat catches.
                                    Expr::NativeCall {
                                        is_throwing: true, ..
                                    }
                                    | Expr::TimeCall {
                                        method: TimeMethod::Sleep,
                                        ..
                                    }
                                    | Expr::NetworkFetch(_)
                                    | Expr::NetworkDownload { .. }
                                    | Expr::FileReadText { .. }
                                    | Expr::FileReadBytes { .. }
                                    | Expr::FileWriteText { .. }
                                    | Expr::FileWriteBytes { .. }
                                    | Expr::FileDelete { .. } => {
                                        self.failures.push(RegisterType::String);
                                    }
                                    _ => {}
                                }
                                nexa_ir::walk::walk_expr_children(expr, self);
                            }
                        }
                        use nexa_ir::walk::IrVisitor as _;
                        let infos = self.function_infos;
                        let mut scan = FailureScan {
                            infos,
                            types: &mut *self.types,
                            failures: Vec::new(),
                        };
                        for action in body.iter() {
                            scan.visit_action(action);
                        }
                        let failure_ty = if let Some(descriptor_id) = typed_descriptor {
                            RegisterType::ValueType(descriptor_id)
                        } else {
                            let mut failure_ty = RegisterType::I32;
                            for failure in &scan.failures {
                                if failure != &failure_ty {
                                    failure_ty = failure.clone();
                                    break;
                                }
                            }
                            if scan.failures.iter().any(|f| f != &failure_ty) {
                                return Err(unsupported(
                                    &action_path,
                                    "try/catch",
                                    "try body throws more than one failure type; portable catch handlers bind one typed payload register",
                                ));
                            }
                            failure_ty
                        };
                        drop(scan);
                        let error_reg = self.allocate(failure_ty, &action_path)?;
                        let enter_at = self.instructions.len();
                        self.instructions.push(Instruction::EnterTry {
                            catch_target: 0,
                            error_dst: error_reg,
                        });
                        let body_falls = self.lower_actions(body, &action_path)?;
                        self.instructions.push(Instruction::ExitTry);
                        let mut end_jump = None;
                        if body_falls {
                            let at = self.instructions.len();
                            self.instructions.push(Instruction::Jump { target: 0 });
                            end_jump = Some(at);
                        }
                        let catch_target =
                            instruction_target(self.instructions.len(), &action_path)?;
                        match self.instructions.get_mut(enter_at) {
                            Some(Instruction::EnterTry {
                                catch_target: slot, ..
                            }) => *slot = catch_target,
                            _ => {
                                return Err(unsupported(
                                    &action_path,
                                    "try/catch",
                                    "catch handler instruction is unavailable",
                                ));
                            }
                        }
                        let catch_falls = if let Some(descriptor_id) = typed_descriptor {
                            // Typed plugin-error arms: dispatch on the
                            // synthesized enum variant, extract each
                            // arm's payload record fields into its
                            // parameter bindings, then run the arm body.
                            // Unmatched variants fall to the flat catch
                            // body when present, else rethrow.
                            let payload_ids: Vec<Option<u32>> = {
                                let descriptor = self
                                    .types
                                    .descriptors
                                    .iter()
                                    .find(|d| d.id == descriptor_id)
                                    .ok_or_else(|| {
                                        unsupported(
                                            &action_path,
                                            "try/catch",
                                            "synthesized plugin error descriptor is unavailable",
                                        )
                                    })?;
                                match &descriptor.kind {
                                    TypeKind::Enum(variants) => {
                                        variants.iter().map(|v| v.payload_type).collect()
                                    }
                                    _ => {
                                        return Err(unsupported(
                                            &action_path,
                                            "try/catch",
                                            "synthesized plugin error descriptor is not an enum",
                                        ));
                                    }
                                }
                            };
                            let variant_reg = self.allocate(RegisterType::I32, &action_path)?;
                            self.instructions.push(Instruction::GetEnumVariant {
                                dst: variant_reg,
                                source: error_reg,
                            });
                            let mut arm_jumps = Vec::with_capacity(error_catches.len());
                            for index in 0..error_catches.len() {
                                let constant = self.const_i32(index as i32, &action_path)?;
                                let equal = self.allocate(RegisterType::Bool, &action_path)?;
                                self.instructions.push(Instruction::Equal {
                                    dst: equal,
                                    lhs: variant_reg,
                                    rhs: constant,
                                });
                                let at = self.instructions.len();
                                self.instructions.push(Instruction::JumpIf {
                                    condition: equal,
                                    target: 0,
                                });
                                arm_jumps.push(at);
                            }
                            let mut end_jumps: Vec<usize> = Vec::new();
                            let fallback_falls = match catch_body {
                                Some(actions) => self.lower_actions(actions, &action_path)?,
                                None => {
                                    self.instructions
                                        .push(Instruction::Throw { src: error_reg });
                                    false
                                }
                            };
                            if fallback_falls {
                                let at = self.instructions.len();
                                self.instructions.push(Instruction::Jump { target: 0 });
                                end_jumps.push(at);
                            }
                            let mut any_arm_falls = false;
                            for (index, arm) in error_catches.iter().enumerate() {
                                let target =
                                    instruction_target(self.instructions.len(), &action_path)?;
                                self.patch_jump_if(arm_jumps[index], target, &action_path)?;
                                self.scopes.push(BTreeMap::new());
                                if let Some(payload_id) = payload_ids.get(index).copied().flatten()
                                {
                                    let payload_reg = self.allocate(
                                        RegisterType::ValueType(payload_id),
                                        &action_path,
                                    )?;
                                    self.instructions.push(Instruction::GetEnumPayload {
                                        dst: payload_reg,
                                        source: error_reg,
                                        variant: index as u32,
                                    });
                                    for (field, (param_name, _, param_ty)) in
                                        arm.parameters.iter().enumerate()
                                    {
                                        let expected =
                                            self.types.register_type(param_ty).ok_or_else(|| {
                                                unsupported(
                                                    &action_path,
                                                    "try/catch",
                                                    &format!(
                                                        "catch parameter `{param_name}` type is outside the portable subset"
                                                    ),
                                                )
                                            })?;
                                        let field_reg =
                                            self.allocate(expected.clone(), &action_path)?;
                                        self.instructions.push(Instruction::GetField {
                                            dst: field_reg,
                                            record: payload_reg,
                                            field: field as u16,
                                        });
                                        self.bind_local(
                                            param_name,
                                            field_reg,
                                            expected,
                                            &action_path,
                                        )?;
                                    }
                                }
                                let arm_falls = self.lower_actions(&arm.body, &action_path)?;
                                self.scopes.pop();
                                any_arm_falls |= arm_falls;
                                if arm_falls {
                                    let at = self.instructions.len();
                                    self.instructions.push(Instruction::Jump { target: 0 });
                                    end_jumps.push(at);
                                }
                            }
                            let end = instruction_target(self.instructions.len(), &action_path)?;
                            for at in end_jumps {
                                self.patch_jump(at, end, &action_path)?;
                            }
                            fallback_falls || any_arm_falls
                        } else {
                            match catch_body {
                                Some(actions) => self.lower_actions(actions, &action_path)?,
                                None => true,
                            }
                        };
                        if let Some(at) = end_jump {
                            let end = instruction_target(self.instructions.len(), &action_path)?;
                            self.patch_jump(at, end, &action_path)?;
                        }
                        body_falls || catch_falls
                    }
                }
                Action::CollectionMutation {
                    name,
                    operation,
                    arguments,
                } => {
                    self.lower_collection_mutation(name, *operation, arguments, &action_path)?;
                    true
                }
                Action::NavigationBack => {
                    // Typed result channel, cancel form: the host pops
                    // and (for an awaiting caller) resumes it with a
                    // null optional result.
                    let descriptor = navigation_capability_descriptor(
                        NAVIGATION_BACK_STABLE_ID,
                        1,
                        &action_path,
                    )?;
                    self.instructions.push(Instruction::CallHost {
                        dst: None,
                        capability: descriptor.id,
                        args: vec![],
                    });
                    true
                }
                Action::NavigationBackWithResult { value } => {
                    let Some(screen_name) = self.current_screen.clone() else {
                        return Err(unsupported(
                            &action_path,
                            "navigation back with result",
                            "the enclosing screen could not be resolved for the typed result channel",
                        ));
                    };
                    let Some(expected) = self.navigation.returns.get(&screen_name).cloned() else {
                        return Err(unsupported(
                            &action_path,
                            "navigation back with result",
                            &format!(
                                "screen `{screen_name}` does not declare a return type for `Navigation.back(result:)`"
                            ),
                        ));
                    };
                    let expected_ty = self.types.register_type(&expected).ok_or_else(|| {
                        unsupported(
                            &action_path,
                            "screen return type",
                            "screen return type is outside the portable subset",
                        )
                    })?;
                    let (register, register_ty) = self.lower_expr(value, &action_path)?;
                    if register_ty != expected_ty {
                        return Err(unsupported(
                            &action_path,
                            "navigation back with result",
                            "result value type does not match the enclosing screen's declared return type",
                        ));
                    }
                    let stable_id = back_with_result_stable_id(&screen_name);
                    let descriptor = navigation_capability_descriptor(&stable_id, 1, &action_path)?;
                    self.instructions.push(Instruction::CallHost {
                        dst: None,
                        capability: descriptor.id,
                        args: vec![register],
                    });
                    true
                }
                // ABI 10: heap field mutation through any object alias
                // (`obj.field = value` on a user class). Plugin/native
                // property writes stay precise blockers.
                Action::NativePropertyAssign {
                    receiver,
                    property,
                    value,
                } => {
                    let (receiver_reg, receiver_ty) = self.lower_expr(receiver, &action_path)?;
                    if receiver_ty == RegisterType::I64
                        && let Some(namespace) = expr_plugin_namespace(receiver)
                    {
                        let op = format!("set-{property}");
                        let descriptor = plugin_capability_descriptor(&namespace, &op, 1, &action_path)?;
                        let (val_reg, _) = self.lower_expr(value, &action_path)?;
                        self.instructions.push(Instruction::CallHost {
                            dst: None,
                            capability: descriptor.id,
                            args: vec![receiver_reg, val_reg],
                        });
                        true
                    } else {
                        let RegisterType::Object(type_id) = &receiver_ty else {
                            return Err(unsupported(
                                &action_path,
                                "native property assignment",
                                "portable property assignment requires a user-class heap object or plugin handle",
                            ));
                        };
                        let Some(declared) = self.types.class_fields.get(type_id).cloned() else {
                            return Err(unsupported(
                                &action_path,
                                "native property assignment",
                                "property assignment requires a declared class value",
                            ));
                        };
                        let Some((position, (_, declared_ty))) = declared
                            .iter()
                            .enumerate()
                            .find(|(_, (field, _))| field == property)
                        else {
                            return Err(unsupported(
                                &action_path,
                                "native property assignment",
                                &format!("class has no field `{property}`"),
                            ));
                        };
                        let expected_ty = self.types.register_type(declared_ty).ok_or_else(|| {
                            unsupported(
                                &action_path,
                                "native property assignment",
                                "field type is outside the portable subset",
                            )
                        })?;
                        let (value_reg, value_ty) = self.lower_expr(value, &action_path)?;
                        if value_ty != expected_ty {
                            return Err(unsupported(
                                &action_path,
                                "native property assignment",
                                "assigned value type does not match the declared field",
                            ));
                        }
                        let field_index = u16::try_from(position).map_err(|_| {
                            unsupported(
                                &action_path,
                                "native property assignment",
                                "field index limit exceeded",
                            )
                        })?;
                        self.instructions.push(Instruction::SetObjectField {
                            object: receiver_reg,
                            field: field_index,
                            src: value_reg,
                        });
                        true
                    }
                }
                Action::WithAnimation {
                    animation,
                    actions: body,
                    ..
                } => {
                    let begin_cap = navigation_capability_descriptor(
                        "nexa.core.ui.animation-begin",
                        1,
                        &action_path,
                    )?;
                    let end_cap = navigation_capability_descriptor(
                        "nexa.core.ui.animation-end",
                        1,
                        &action_path,
                    )?;
                    let (spec_reg, _) = self.emit_constant(
                        Constant::String(encode_animation_spec(animation)),
                        RegisterType::String,
                    )?;
                    self.instructions.push(Instruction::CallHost {
                        dst: None,
                        capability: begin_cap.id,
                        args: vec![spec_reg],
                    });
                    let body_falls = self.lower_actions(body, &format!("{action_path}.animation"))?;
                    self.instructions.push(Instruction::CallHost {
                        dst: None,
                        capability: end_cap.id,
                        args: Vec::new(),
                    });
                    body_falls
                }
                Action::NetworkStatusSubscribe { actions, .. } => {
                    let callee = self
                        .function_infos
                        .values()
                        .find(|info| info.task_body.as_deref() == Some(actions.as_slice()))
                        .ok_or_else(|| {
                            unsupported(
                                &action_path,
                                "network status subscription",
                                "synthesized callback body is unavailable",
                            )
                        })?
                        .id;
                    let cap = navigation_capability_descriptor(
                        "nexa.core.event.subscribe",
                        1,
                        &action_path,
                    )?;
                    let (zero_tok, _) = self.emit_constant(Constant::I64(0), RegisterType::I64)?;
                    let (ev_name, _) = self.emit_constant(
                        Constant::String("network-status".to_owned()),
                        RegisterType::String,
                    )?;
                    let (fn_reg, _) = self.emit_constant(
                        Constant::I64(i64::from(callee.0)),
                        RegisterType::I64,
                    )?;
                    self.instructions.push(Instruction::CallHost {
                        dst: None,
                        capability: cap.id,
                        args: vec![zero_tok, ev_name, fn_reg],
                    });
                    true
                }
                Action::NativeEventSubscribe {
                    receiver,
                    property,
                    actions,
                    ..
                } => {
                    let (recv_reg, recv_ty) = self.lower_expr(receiver, &action_path)?;
                    if recv_ty != RegisterType::I64 {
                        return Err(unsupported(
                            &action_path,
                            "native event subscription",
                            "event receiver must be a native handle",
                        ));
                    }
                    let callee = self
                        .function_infos
                        .values()
                        .find(|info| info.task_body.as_deref() == Some(actions.as_slice()))
                        .ok_or_else(|| {
                            unsupported(
                                &action_path,
                                "native event subscription",
                                "synthesized callback body is unavailable",
                            )
                        })?
                        .id;
                    let cap = navigation_capability_descriptor(
                        "nexa.core.event.subscribe",
                        1,
                        &action_path,
                    )?;
                    let (ev_name, _) = self.emit_constant(
                        Constant::String(property.clone()),
                        RegisterType::String,
                    )?;
                    let (fn_reg, _) = self.emit_constant(
                        Constant::I64(i64::from(callee.0)),
                        RegisterType::I64,
                    )?;
                    self.instructions.push(Instruction::CallHost {
                        dst: None,
                        capability: cap.id,
                        args: vec![recv_reg, ev_name, fn_reg],
                    });
                    true
                }
                Action::NavigationCommand(cmd) => {
                    let (op, args): (&str, Vec<Register>) = match cmd.as_ref() {
                        NavigationCommand::Push {
                            navigator,
                            route,
                            arguments,
                            presentation,
                            ..
                        } => {
                            let mut regs = vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                                self.emit_constant(
                                    Constant::String(route.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                                self.emit_constant(
                                    Constant::String(format!("{presentation:?}")),
                                    RegisterType::String,
                                )?
                                .0,
                            ];
                            for arg in arguments {
                                regs.push(self.lower_expr(arg, &action_path)?.0);
                            }
                            ("push", regs)
                        }
                        NavigationCommand::Pop { navigator } => (
                            "pop",
                            vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                            ],
                        ),
                        NavigationCommand::PopCount { navigator, count } => (
                            "pop-count",
                            vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                                self.lower_expr(count, &action_path)?.0,
                            ],
                        ),
                        NavigationCommand::PopToRoot { navigator } => (
                            "pop-to-root",
                            vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                            ],
                        ),
                        NavigationCommand::PopTo {
                            navigator,
                            entry,
                            inclusive,
                        } => (
                            "pop-to",
                            vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                                self.emit_constant(
                                    Constant::String(entry.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                                self.emit_constant(
                                    Constant::Bool(*inclusive),
                                    RegisterType::Bool,
                                )?
                                .0,
                            ],
                        ),
                        NavigationCommand::PopToRoute { navigator, route } => (
                            "pop-to-route",
                            vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                                self.emit_constant(
                                    Constant::String(route.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                            ],
                        ),
                        NavigationCommand::ReplaceTop {
                            navigator,
                            route,
                            arguments,
                        } => {
                            let mut regs = vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                                self.emit_constant(
                                    Constant::String(route.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                            ];
                            for arg in arguments {
                                regs.push(self.lower_expr(arg, &action_path)?.0);
                            }
                            ("replace-top", regs)
                        }
                        NavigationCommand::Reset {
                            navigator,
                            route,
                            arguments,
                        } => {
                            let mut regs = vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                                self.emit_constant(
                                    Constant::String(route.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                            ];
                            for arg in arguments {
                                regs.push(self.lower_expr(arg, &action_path)?.0);
                            }
                            ("reset", regs)
                        }
                        NavigationCommand::SelectTab { navigator } => (
                            "select-tab",
                            vec![
                                self.emit_constant(
                                    Constant::String(navigator.0.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                            ],
                        ),
                        NavigationCommand::SelectTabIndex { index } => (
                            "select-tab-index",
                            vec![self.lower_expr(index, &action_path)?.0],
                        ),
                        NavigationCommand::OpenExternalRoute { uri } => (
                            "open-external-route",
                            vec![
                                self.emit_constant(
                                    Constant::String(uri.clone()),
                                    RegisterType::String,
                                )?
                                .0,
                            ],
                        ),
                    };
                    let stable_id = format!("nexa.core.navigation.{op}");
                    let cap = navigation_capability_descriptor(&stable_id, 1, &action_path)?;
                    self.instructions.push(Instruction::CallHost {
                        dst: None,
                        capability: cap.id,
                        args,
                    });
                    true
                }
                _ => {
                    return Err(unsupported(
                        &action_path,
                        action_name(action),
                        "only return, if, while, for, break, continue, let, and assignment are currently supported in function bodies",
                    ));
                }
            };
        }
        self.scopes.pop();
        Ok(falls_through)
    }

    fn patch_jump(
        &mut self,
        at: usize,
        target: u32,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        match self.instructions.get_mut(at) {
            Some(Instruction::Jump { target: slot }) => {
                *slot = target;
                Ok(())
            }
            _ => Err(unsupported(
                path,
                "branch patch",
                "jump instruction is unavailable",
            )),
        }
    }

    fn patch_jump_if(
        &mut self,
        at: usize,
        target: u32,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        match self.instructions.get_mut(at) {
            Some(Instruction::JumpIf { target: slot, .. }) => {
                *slot = target;
                Ok(())
            }
            _ => Err(unsupported(
                path,
                "branch patch",
                "conditional jump instruction is unavailable",
            )),
        }
    }

    fn lower_expr_with_expected_reg(
        &mut self,
        expression: &Expr,
        expected: &RegisterType,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let unwrapped = match expression {
            Expr::Located { expression, .. } => expression.as_ref(),
            other => other,
        };
        let target_list = match expected {
            RegisterType::List(_) => Some(expected.clone()),
            RegisterType::Optional(inner) if matches!(**inner, RegisterType::List(_)) => {
                Some((**inner).clone())
            }
            _ => None,
        };
        if let Some(RegisterType::List(elem_ty)) = target_list {
            let is_empty_collection = matches!(unwrapped, Expr::Array(items) if items.is_empty())
                || matches!(unwrapped, Expr::Set(items) if items.is_empty())
                || matches!(unwrapped, Expr::Map(entries) if entries.is_empty());
            if is_empty_collection {
                let list_ty = RegisterType::List(elem_ty.clone());
                self.types.ensure_list_descriptor(&list_ty);
                let (dst, _) = self.empty_list(*elem_ty, path)?;
                return if matches!(expected, RegisterType::Optional(_)) {
                    let opt = self.allocate(expected.clone(), path)?;
                    self.instructions.push(Instruction::MakeOptional {
                        dst: opt,
                        src: Some(dst),
                    });
                    Ok((opt, expected.clone()))
                } else {
                    Ok((dst, list_ty))
                };
            }
        }
        self.lower_expr(expression, path)
    }

    fn lower_expr(
        &mut self,
        expression: &Expr,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        match expression {
            Expr::Located { expression, .. } => self.lower_expr(expression, path),
            Expr::String(value) => {
                self.emit_constant(Constant::String(value.clone()), RegisterType::String)
            }
            Expr::Bool(value) => self.emit_constant(Constant::Bool(*value), RegisterType::Bool),
            Expr::Number { raw, ty } => {
                let register_type = numeric_register_type(*ty).ok_or_else(|| {
                    unsupported(path, "numeric literal", "numeric type is not represented")
                })?;
                let value = canonical_numeric_constant(raw, *ty)
                    .map_err(|why| unsupported(path, "numeric literal", &why))?;
                self.emit_constant(value, register_type)
            }
            Expr::Local(name, ty) => {
                if let Some((register, local_ty)) = self.lookup_local(name) {
                    let expected = self.types.register_type(ty).ok_or_else(|| {
                        unsupported(
                            path,
                            "local value",
                            "local type is outside the portable subset",
                        )
                    })?;
                    if local_ty != expected {
                        return Err(unsupported(
                            path,
                            "local value",
                            "local expression type does not match its declaration",
                        ));
                    }
                    return Ok((register, local_ty));
                }
                if let Some(prop) = self.props.get(name).cloned() {
                    return self.lower_expr(&prop, path);
                }
                let Some(register) = self.parameters.get(name).copied() else {
                    return Err(unsupported(
                        path,
                        "local value",
                        &format!("local `{name}` is not a function parameter or let binding"),
                    ));
                };
                self.used_parameters.insert(name.clone());
                let register_ty = self
                    .registers
                    .get(register.0 as usize)
                    .cloned()
                    .ok_or_else(|| {
                        unsupported(path, "local value", "parameter register is unavailable")
                    })?;
                Ok((register, register_ty))
            }
            Expr::State(name, ty) => {
                if let Some((register, local_ty)) = self.lookup_local(name) {
                    let expected = self.types.register_type(ty).ok_or_else(|| {
                        unsupported(
                            path,
                            "local read",
                            "local type is outside the portable subset",
                        )
                    })?;
                    if local_ty != expected {
                        return Err(unsupported(
                            path,
                            "local read",
                            "local expression type does not match its declaration",
                        ));
                    }
                    return Ok((register, local_ty));
                }
                if let Some(register) = self.parameters.get(name).copied() {
                    let Some(declared_type) = self.types.register_type(ty) else {
                        return Err(unsupported(
                            path,
                            "parameter read",
                            "parameter type is outside the portable subset",
                        ));
                    };
                    let register_type = self
                        .registers
                        .get(register.0 as usize)
                        .cloned()
                        .ok_or_else(|| {
                            unsupported(path, "parameter read", "parameter register is unavailable")
                        })?;
                    if register_type != declared_type {
                        return Err(unsupported(
                            path,
                            "parameter read",
                            "parameter expression type does not match its declaration",
                        ));
                    }
                    self.used_parameters.insert(name.clone());
                    return Ok((register, register_type));
                }
                // ABI 10: bare receiver-field reads inside class
                // methods arrive as `State` reads (semantic binds
                // constructor fields into the method scope); resolve
                // them against the receiver handle. Parameters and
                // locals above shadow fields, mirroring semantic.
                if let Some(receiver) = self.receiver_register
                    && let Some(RegisterType::Object(type_id)) =
                        self.registers.get(receiver.0 as usize).cloned()
                    && let Some(declared) = self.types.class_fields.get(&type_id).cloned()
                    && let Some((position, (_, declared_ty))) = declared
                        .iter()
                        .enumerate()
                        .find(|(_, (field, _))| field == name)
                {
                    self.receiver_used = true;
                    let field_ty = self.types.register_type(declared_ty).ok_or_else(|| {
                        unsupported(
                            path,
                            "state read",
                            "receiver field type is outside the portable subset",
                        )
                    })?;
                    if self.types.register_type(ty).as_ref() != Some(&field_ty) {
                        return Err(unsupported(
                            path,
                            "state read",
                            "receiver field expression type does not match its declaration",
                        ));
                    }
                    let field_index = u16::try_from(position).map_err(|_| {
                        unsupported(path, "state read", "field index limit exceeded")
                    })?;
                    let dst = self.allocate(field_ty.clone(), path)?;
                    self.instructions.push(Instruction::GetObjectField {
                        dst,
                        object: receiver,
                        field: field_index,
                    });
                    return Ok((dst, field_ty));
                }
                if let Some(prop) = self.props.get(name).cloned()
                    && !matches!(&prop, Expr::State(prop_name, _) if prop_name == name)
                {
                    return self.lower_expr(&prop, path);
                }
                if let Some(state) = self.scoped_states.get(name).cloned() {
                    if self.types.register_type(ty).as_ref() != Some(&state.register_type) {
                        return Err(unsupported(
                            path,
                            "scoped state read",
                            "state expression type does not match its declaration",
                        ));
                    }
                    if let Some(recompute) = self.derived_by_binding.get(&state.binding).copied() {
                        self.instructions.push(Instruction::Call {
                            dst: None,
                            function: recompute,
                            args: Vec::new(),
                        });
                    }
                    let register =
                        self.load_state_register(state.id, state.register_type.clone(), path)?;
                    return Ok((register, state.register_type));
                }
                let Some(state) = self.states.get(name) else {
                    return Err(unsupported(
                        path,
                        "state read",
                        &format!("state `{name}` is not a portable app state"),
                    ));
                };
                if self.types.register_type(ty).as_ref() != Some(&state.register_type) {
                    return Err(unsupported(
                        path,
                        "state read",
                        "state expression type does not match its declaration",
                    ));
                }
                if let Some(recompute) = self.derived_by_binding.get(&state.binding).copied() {
                    self.instructions.push(Instruction::Call {
                        dst: None,
                        function: recompute,
                        args: Vec::new(),
                    });
                }
                let register =
                    self.load_state_register(state.id, state.register_type.clone(), path)?;
                Ok((register, state.register_type.clone()))
            }
            Expr::Add(lhs, rhs, ty) => {
                let register_type = numeric_register_type(*ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "addition",
                        "only Int32, Int64, and Float64 addition is representable",
                    )
                })?;
                let (lhs, lhs_type) = self.lower_expr(lhs, path)?;
                let (rhs, rhs_type) = self.lower_expr(rhs, path)?;
                if lhs_type != register_type || rhs_type != register_type {
                    return Err(unsupported(
                        path,
                        "addition",
                        "operand types do not match the typed IR addition",
                    ));
                }
                let dst = self.allocate(register_type.clone(), path)?;
                // ABI 11: narrow types ride canonical registers;
                // UInt64 uses wrapping bit-pattern addition.
                self.instructions.push(match ty {
                    NumericType::Int8 | NumericType::Int16 | NumericType::Int32 => {
                        Instruction::AddI32 { dst, lhs, rhs }
                    }
                    NumericType::Int64
                    | NumericType::UInt8
                    | NumericType::UInt16
                    | NumericType::UInt32 => Instruction::AddI64 { dst, lhs, rhs },
                    NumericType::UInt64 => Instruction::WrappingAddI64 { dst, lhs, rhs },
                    NumericType::Float32 | NumericType::Float64 => {
                        Instruction::AddF64 { dst, lhs, rhs }
                    }
                });
                self.wrap_numeric_value(dst, *ty, path)
            }
            Expr::Binary { op, left, right } => self.lower_binary(*op, left, right, path),
            Expr::Not(value) => {
                let (inner, inner_ty) = self.lower_expr(value, path)?;
                if inner_ty != RegisterType::Bool {
                    return Err(unsupported(
                        path,
                        "logical negation",
                        "operand must have Bool type",
                    ));
                }
                let false_reg = self.allocate(RegisterType::Bool, path)?;
                let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: false_reg,
                    value: false_index,
                });
                let dst = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst,
                    lhs: inner,
                    rhs: false_reg,
                });
                Ok((dst, RegisterType::Bool))
            }
            Expr::Negate { value, ty } => {
                let register_type = numeric_register_type(*ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "negation",
                        "only Int32, Int64, and Float64 negation is representable",
                    )
                })?;
                let (inner, inner_ty) = self.lower_expr(value, path)?;
                if inner_ty != register_type {
                    return Err(unsupported(
                        path,
                        "negation",
                        "operand type does not match the typed IR negation",
                    ));
                }
                let zero = self
                    .emit_constant(zero_constant(*ty), register_type.clone())?
                    .0;
                let dst = self.allocate(register_type.clone(), path)?;
                self.instructions.push(match ty {
                    NumericType::Int8 | NumericType::Int16 | NumericType::Int32 => {
                        Instruction::SubI32 {
                            dst,
                            lhs: zero,
                            rhs: inner,
                        }
                    }
                    NumericType::Int64
                    | NumericType::UInt8
                    | NumericType::UInt16
                    | NumericType::UInt32 => Instruction::SubI64 {
                        dst,
                        lhs: zero,
                        rhs: inner,
                    },
                    NumericType::UInt64 => Instruction::WrappingSubI64 {
                        dst,
                        lhs: zero,
                        rhs: inner,
                    },
                    NumericType::Float32 | NumericType::Float64 => Instruction::SubF64 {
                        dst,
                        lhs: zero,
                        rhs: inner,
                    },
                });
                self.wrap_numeric_value(dst, *ty, path)
            }
            Expr::LocalizedText { value, .. } => self.lower_expr(value, path),
            // ABI 11: pure Bytes constructors/count (opcodes 71..=73).
            Expr::BytesFromText { text } => {
                let (text_reg, text_ty) = self.lower_expr(text, path)?;
                if text_ty != RegisterType::String {
                    return Err(unsupported(
                        path,
                        "Bytes.fromText call",
                        "`Bytes.fromText` requires a String argument",
                    ));
                }
                let dst = self.allocate(RegisterType::Bytes, path)?;
                self.instructions
                    .push(Instruction::BytesFromText { dst, src: text_reg });
                Ok((dst, RegisterType::Bytes))
            }
            Expr::BytesFromArray { values } => {
                let (values_reg, values_ty) = self.lower_expr(values, path)?;
                let valid = matches!(
                    &values_ty,
                    RegisterType::List(element)
                        if matches!(**element, RegisterType::I32 | RegisterType::I64)
                );
                if !valid {
                    return Err(unsupported(
                        path,
                        "Bytes.fromArray call",
                        "`Bytes.fromArray` requires an integer array argument",
                    ));
                }
                let dst = self.allocate(RegisterType::Bytes, path)?;
                self.instructions.push(Instruction::BytesFromArray {
                    dst,
                    src: values_reg,
                });
                Ok((dst, RegisterType::Bytes))
            }
            Expr::BytesCount { bytes } => {
                let (bytes_reg, bytes_ty) = self.lower_expr(bytes, path)?;
                if bytes_ty != RegisterType::Bytes {
                    return Err(unsupported(
                        path,
                        "Bytes.count call",
                        "`Bytes.count` requires a Bytes argument",
                    ));
                }
                let dst = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::BytesCount {
                    dst,
                    src: bytes_reg,
                });
                Ok((dst, RegisterType::I32))
            }
            // ABI 12: synchronous Time.* reads and Log.* writes lower
            // to typed core capabilities answered by the FFI host
            // (auto-granted at load, like navigation). Sleep stays on
            // the pinned async effect path in the Await arm.
            Expr::TimeCall {
                method,
                arguments,
                return_type,
                ..
            } => {
                if *method == nexa_ir::TimeMethod::Sleep {
                    return Err(unsupported(
                        path,
                        "Time API call",
                        "`Time.sleep` must be awaited",
                    ));
                }
                let stable_id = format!("nexa.core.time.{}", stable_id_segment(method.idl_name()));
                self.emit_core_capability(&stable_id, arguments, return_type, path)
            }
            Expr::LogCall { method, message } => {
                let level = match method {
                    nexa_ir::LogMethod::Info => "info",
                    nexa_ir::LogMethod::Warning => "warning",
                    nexa_ir::LogMethod::Error => "error",
                };
                let stable_id = format!("nexa.core.log.{level}");
                let descriptor = navigation_capability_descriptor(&stable_id, 1, path)?;
                let (message_reg, message_ty) = self.lower_expr(message, path)?;
                if message_ty != RegisterType::String {
                    return Err(unsupported(
                        path,
                        "log call",
                        "log message must have String type",
                    ));
                }
                self.instructions.push(Instruction::CallHost {
                    dst: None,
                    capability: descriptor.id,
                    args: vec![message_reg],
                });
                self.emit_constant(Constant::Bool(false), RegisterType::Bool)
            }
            Expr::Interpolation(parts) => self.lower_interpolation(parts, path),
            Expr::AnimatedState(name, ty) => {
                self.lower_expr(&Expr::State(name.clone(), ty.clone()), path)
            }
            Expr::Contains {
                value,
                collection,
                collection_type,
                ..
            } => self.lower_contains(value, collection, collection_type, path),
            Expr::Await(inner) | Expr::TryAwait(inner) => {
                match inner.as_ref() {
                    Expr::TimeCall {
                        method: TimeMethod::Sleep,
                        arguments,
                        ..
                    } => {
                        let [argument] = arguments.as_slice() else {
                            return Err(unsupported(
                                path,
                                "async capability arguments",
                                "`Time.sleep` requires exactly one scalar Int64 argument",
                            ));
                        };
                        self.emit_time_sleep(argument, path)?;
                        // Void suspension: hand back a dummy Bool register
                        // for statement-shaped uses; value uses of an
                        // awaited sleep are rejected by the typed IR.
                        self.emit_constant(Constant::Bool(false), RegisterType::Bool)
                    }
                    other => self.lower_expr(other, path),
                }
            }
            Expr::NavigationPushForResult {
                destination,
                arguments,
                result_type,
            } => self.emit_navigation_push_for_result(*destination, arguments, result_type, path),
            Expr::ComponentRefCreate {
                namespace,
                name,
                identity,
            } => {
                let token = component_ref_token(namespace, name, identity);
                self.emit_constant(Constant::I64(token), RegisterType::I64)
            }
            Expr::NativeCall {
                receiver,
                namespace,
                name,
                arguments,
                codecs,
                return_type,
                is_async,
                is_throwing,
                ..
            } => self.lower_native_call(
                receiver.as_deref(),
                namespace,
                name,
                arguments,
                codecs,
                return_type,
                *is_async,
                *is_throwing,
                path,
            ),
            Expr::Range {
                start,
                end,
                inclusive,
                step,
            } => {
                let (start_reg, start_ty) = self.lower_expr(start, path)?;
                let (end_reg, end_ty) = self.lower_expr(end, path)?;
                if start_ty != RegisterType::I32 && start_ty != RegisterType::I64 {
                    return Err(unsupported(
                        path,
                        "range expression",
                        "range bounds must have Int32 or Int64 type",
                    ));
                }
                if end_ty != start_ty {
                    return Err(unsupported(
                        path,
                        "range expression",
                        "range bounds must share one integer type",
                    ));
                }
                let step_reg = match step {
                    Some(step) => {
                        let (register, ty) = self.lower_expr(step, path)?;
                        if ty != start_ty {
                            return Err(unsupported(
                                path,
                                "range expression",
                                "range step must match the bound type",
                            ));
                        }
                        Some(register)
                    }
                    None => None,
                };
                let list_ty = RegisterType::List(Box::new(start_ty));
                self.types.ensure_list_descriptor(&list_ty);
                let dst = self.allocate(list_ty.clone(), path)?;
                self.instructions.push(Instruction::MakeRange {
                    dst,
                    start: start_reg,
                    end: end_reg,
                    step: step_reg,
                    inclusive: *inclusive,
                });
                Ok((dst, list_ty))
            }
            Expr::Set(items) => {
                if items.is_empty() {
                    return Err(unsupported(
                        path,
                        "set expression",
                        "empty set literals have no portable element type without an expected-type context",
                    ));
                }
                let mut registers = Vec::with_capacity(items.len());
                let mut element_ty: Option<RegisterType> = None;
                for item in items {
                    let (register, ty) = self.lower_expr(item, path)?;
                    match &element_ty {
                        None => element_ty = Some(ty),
                        Some(expected) if *expected == ty => {}
                        Some(_) => {
                            return Err(unsupported(
                                path,
                                "set expression",
                                "set elements must share one portable type",
                            ));
                        }
                    }
                    registers.push(register);
                }
                let list_ty = RegisterType::List(Box::new(
                    element_ty.expect("non-empty set literal element type"),
                ));
                self.types.ensure_list_descriptor(&list_ty);
                let dst = self.allocate(list_ty.clone(), path)?;
                self.instructions.push(Instruction::MakeSet {
                    dst,
                    items: registers,
                });
                Ok((dst, list_ty))
            }
            Expr::Pair(first, second) => {
                let (first_reg, first_ty) = self.lower_expr(first, path)?;
                let (second_reg, second_ty) = self.lower_expr(second, path)?;
                let pair_id = {
                    let key_id = self.types.descriptor_id_for_register_type(&first_ty);
                    let value_id = self.types.descriptor_id_for_register_type(&second_ty);
                    self.types.pair_descriptor(key_id, value_id)
                };
                let pair_ty = RegisterType::ValueType(pair_id);
                let dst = self.allocate(pair_ty.clone(), path)?;
                self.instructions.push(Instruction::MakeRecord {
                    dst,
                    fields: vec![first_reg, second_reg],
                });
                Ok((dst, pair_ty))
            }
            Expr::Map(entries) => {
                let mut pairs = Vec::with_capacity(entries.len());
                let mut pair_ty: Option<RegisterType> = None;
                let mut pair_id: Option<u32> = None;
                for (key_expr, value_expr) in entries {
                    let (key_reg, key_ty) = self.lower_expr(key_expr, path)?;
                    let (value_reg, value_ty) = self.lower_expr(value_expr, path)?;
                    let this_pair_id = {
                        let key_id = self.types.descriptor_id_for_register_type(&key_ty);
                        let value_id = self.types.descriptor_id_for_register_type(&value_ty);
                        self.types.pair_descriptor(key_id, value_id)
                    };
                    match pair_id {
                        None => {
                            pair_id = Some(this_pair_id);
                            pair_ty = Some(RegisterType::ValueType(this_pair_id));
                        }
                        Some(expected) if expected == this_pair_id => {}
                        Some(_) => {
                            return Err(unsupported(
                                path,
                                "map expression",
                                "map entries must share one key/value type pair",
                            ));
                        }
                    }
                    let pair_reg = self.allocate(RegisterType::ValueType(this_pair_id), path)?;
                    self.instructions.push(Instruction::MakeRecord {
                        dst: pair_reg,
                        fields: vec![key_reg, value_reg],
                    });
                    pairs.push(pair_reg);
                }
                let Some(pair_id) = pair_id else {
                    return Err(unsupported(
                        path,
                        "map expression",
                        "empty map literals have no portable key/value types without an expected-type context",
                    ));
                };
                let _ = pair_ty;
                let list_ty = RegisterType::List(Box::new(RegisterType::ValueType(pair_id)));
                self.types.ensure_list_descriptor(&list_ty);
                let dst = self.allocate(list_ty.clone(), path)?;
                self.instructions.push(Instruction::MakeMap { dst, pairs });
                Ok((dst, list_ty))
            }
            Expr::Triple(first, second, third) => {
                // ABI 9: triples ride synthetic three-field records
                // (`first`/`second`/`third`), mirroring pair records.
                let (first_reg, first_ty) = self.lower_expr(first, path)?;
                let (second_reg, second_ty) = self.lower_expr(second, path)?;
                let (third_reg, third_ty) = self.lower_expr(third, path)?;
                let triple_id = {
                    let first_id = self.types.descriptor_id_for_register_type(&first_ty);
                    let second_id = self.types.descriptor_id_for_register_type(&second_ty);
                    let third_id = self.types.descriptor_id_for_register_type(&third_ty);
                    self.types.triple_descriptor(first_id, second_id, third_id)
                };
                let triple_ty = RegisterType::ValueType(triple_id);
                let dst = self.allocate(triple_ty.clone(), path)?;
                self.instructions.push(Instruction::MakeRecord {
                    dst,
                    fields: vec![first_reg, second_reg, third_reg],
                });
                Ok((dst, triple_ty))
            }
            Expr::CollectionTransform {
                operation,
                collection,
                initial,
                closure,
            } => self.lower_collection_transform(
                *operation,
                collection,
                initial.as_deref(),
                closure,
                path,
            ),
            Expr::CollectionUtility {
                operation,
                collection,
                start,
                end,
                inclusive,
                element_type,
            } => self.lower_collection_utility(
                *operation,
                collection,
                start.as_deref(),
                end.as_deref(),
                *inclusive,
                element_type,
                path,
            ),
            Expr::Closure { .. } => Err(unsupported(
                path,
                "closure expression",
                "standalone closure values cannot be typed by the current IR (closure parameter types are not carried on Expr::Closure and semantic lowering only admits closures as collection-transform callbacks); ABI 10 closure values (MakeClosure/CallClosure) are supported at the VM level and collection transforms accept closure-valued callbacks — see lower_collection_transform",
            )),
            // ABI 10: the class-method receiver handle.
            Expr::This(receiver_ty) => {
                let Some(receiver) = self.receiver_register else {
                    return Err(unsupported(
                        path,
                        "this expression",
                        "`this` is only available inside a user-class method body",
                    ));
                };
                self.receiver_used = true;
                let expected = self.types.register_type(receiver_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "this expression",
                        "receiver type is outside the portable subset",
                    )
                })?;
                if self.registers[receiver.0 as usize] != expected {
                    return Err(unsupported(
                        path,
                        "this expression",
                        "receiver register type does not match its declaration",
                    ));
                }
                Ok((receiver, expected))
            }
            // ABI 10: nil optional literals (and the legacy TaskHandle
            // null-token path, which registers as I64 0).
            Expr::Null(ty) => {
                if matches!(ty, Type::Optional(inner) if **inner == Type::TaskHandle)
                    || matches!(ty, Type::TaskHandle)
                {
                    // TaskHandle nil rides the I64 token 0 (ABI 8).
                    let dst = self.allocate(RegisterType::I64, path)?;
                    let index = push_constant(self.constants, Constant::I64(0), path)?;
                    self.instructions
                        .push(Instruction::Const { dst, value: index });
                    return Ok((dst, RegisterType::I64));
                }
                let expected = self.types.register_type(ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "null literal",
                        "null type is outside the portable subset",
                    )
                })?;
                let RegisterType::Optional(_) = &expected else {
                    return Err(unsupported(
                        path,
                        "null literal",
                        "only optional null literals have a portable representation",
                    ));
                };
                let dst = self.allocate(expected.clone(), path)?;
                self.instructions
                    .push(Instruction::MakeOptional { dst, src: None });
                Ok((dst, expected))
            }
            Expr::Coalesce(lhs, rhs) => {
                // Map-index optionals (`map[key] ?? default`) lower
                // through a nil-on-absent scan over the pair list, so
                // an absent key yields the fallback exactly like AOT
                // (the previous `MapGet` lowering trapped on absent
                // keys). The scan uses only ABI 8 opcodes, keeping
                // these programs at minimum ABI 8. All other lhs
                // shapes use the general path below.
                let lhs_expr = match lhs.as_ref() {
                    Expr::Located { expression, .. } => expression.as_ref(),
                    other => other,
                };
                if let Expr::Index {
                    collection,
                    index,
                    collection_type: Type::Map(_, _),
                    optional,
                    ..
                } = lhs_expr
                    && !*optional
                {
                    let (collection_reg, collection_ty) = self.lower_expr(collection, path)?;
                    let RegisterType::List(element) = &collection_ty else {
                        return Err(unsupported(
                            path,
                            "coalesce",
                            "map coalesce requires a portable map value",
                        ));
                    };
                    let RegisterType::ValueType(pair_id) = **element else {
                        return Err(unsupported(
                            path,
                            "coalesce",
                            "map coalesce requires a portable map value",
                        ));
                    };
                    let (key_ty, value_ty) =
                        self.types.pair_field_types(pair_id).ok_or_else(|| {
                            unsupported(path, "coalesce", "map pair descriptor is malformed")
                        })?;
                    let (key_reg, key_register_ty) = self.lower_expr(index, path)?;
                    if key_register_ty != key_ty {
                        return Err(unsupported(
                            path,
                            "coalesce",
                            "map key type does not match the map key type",
                        ));
                    }
                    let dst = self.allocate(value_ty.clone(), path)?;
                    let one = self.const_i32(1, path)?;
                    let pair_reg = self.allocate(RegisterType::ValueType(pair_id), path)?;
                    let pair_key = self.allocate(key_ty.clone(), path)?;
                    let (loop_index, _len, loop_head, exit_jump) =
                        self.emit_list_loop_header(collection_reg, path)?;
                    self.instructions.push(Instruction::ListGet {
                        dst: pair_reg,
                        list: collection_reg,
                        index: loop_index,
                    });
                    self.instructions.push(Instruction::GetField {
                        dst: pair_key,
                        record: pair_reg,
                        field: 0,
                    });
                    let equal = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(Instruction::Equal {
                        dst: equal,
                        lhs: pair_key,
                        rhs: key_reg,
                    });
                    let match_jump = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: equal,
                        target: 0,
                    });
                    self.emit_loop_step(loop_index, one, loop_head, path)?;
                    // Absent key: evaluate the fallback (lazy, like
                    // the general coalesce) and finish.
                    let absent_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(exit_jump, absent_target, path)?;
                    let (rhs_reg, rhs_ty) =
                        self.lower_expr_with_expected_reg(rhs, &value_ty, path)?;
                    if rhs_ty != value_ty {
                        return Err(unsupported(
                            path,
                            "coalesce",
                            "coalesce fallback type does not match the map value type",
                        ));
                    }
                    self.instructions
                        .push(Instruction::Move { dst, src: rhs_reg });
                    let end_jump = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    // Present key: deliver the entry value.
                    let match_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(match_jump, match_target, path)?;
                    self.instructions.push(Instruction::GetField {
                        dst,
                        record: pair_reg,
                        field: 1,
                    });
                    let end_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump(end_jump, end_target, path)?;
                    return Ok((dst, value_ty));
                }
                let (lhs_reg, lhs_ty) = self.lower_expr(lhs, path)?;
                // ABI 10: general optional coalesce — the fallback is
                // evaluated only on the nil path (oracle laziness).
                // (TaskHandle optionals ride I64 tokens, so they never
                // reach this branch and keep the identity path below.)
                if let RegisterType::Optional(inner) = lhs_ty.clone() {
                    let dst = self.allocate((*inner).clone(), path)?;
                    let is_some = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(Instruction::OptionalIsSome {
                        dst: is_some,
                        src: lhs_reg,
                    });
                    let present_jump = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: is_some,
                        target: 0,
                    });
                    let (rhs_reg, rhs_ty) =
                        self.lower_expr_with_expected_reg(rhs, &inner, path)?;
                    if rhs_ty != *inner {
                        return Err(unsupported(
                            path,
                            "coalesce",
                            "coalesce fallback type does not match the optional inner type",
                        ));
                    }
                    self.instructions
                        .push(Instruction::Move { dst, src: rhs_reg });
                    let end_jump = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    let present_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(present_jump, present_target, path)?;
                    self.instructions
                        .push(Instruction::UnwrapOptional { dst, src: lhs_reg });
                    let end_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump(end_jump, end_target, path)?;
                    return Ok((dst, (*inner).clone()));
                }
                let (rhs_reg, rhs_ty) = self.lower_expr(rhs, path)?;
                if lhs_ty != rhs_ty {
                    return Err(unsupported(
                        path,
                        "coalesce",
                        "non-optional coalesce operands must share one type",
                    ));
                }
                let _ = rhs_reg;
                Ok((lhs_reg, lhs_ty))
            }
            Expr::Conditional {
                condition,
                then_value,
                else_value,
                value_type,
            } => {
                let expected = self.types.register_type(value_type).ok_or_else(|| {
                    unsupported(
                        path,
                        "conditional expression",
                        "result type is outside the portable subset",
                    )
                })?;
                let (condition, condition_type) = self.lower_expr(condition, path)?;
                if condition_type != RegisterType::Bool {
                    return Err(unsupported(
                        path,
                        "conditional expression",
                        "condition must have Bool type",
                    ));
                }
                let dst = self.allocate(expected.clone(), path)?;
                let branch_to_then = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition,
                    target: 0,
                });
                let (else_value, else_type) = self.lower_expr(else_value, path)?;
                if else_type != expected {
                    return Err(unsupported(
                        path,
                        "conditional expression",
                        "else value type does not match result type",
                    ));
                }
                self.instructions.push(Instruction::Move {
                    dst,
                    src: else_value,
                });
                let jump_to_end = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let then_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(branch_to_then, then_target, path)?;
                let (then_value, then_type) = self.lower_expr(then_value, path)?;
                if then_type != expected {
                    return Err(unsupported(
                        path,
                        "conditional expression",
                        "then value type does not match result type",
                    ));
                }
                self.instructions.push(Instruction::Move {
                    dst,
                    src: then_value,
                });
                let end_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(jump_to_end, end_target, path)?;
                Ok((dst, expected))
            }
            Expr::Call {
                name,
                arguments,
                return_type,
                is_async: _,
                is_throwing: _,
                is_constructor,
            } => {
                // ABI 9: synchronous throwing calls emit an ordinary
                // `Call`; a thrown payload unwinds through the VM to
                // the nearest `EnterTry` handler (or propagates to the
                // entry boundary as `VmError::Thrown`). Semantic
                // lowering guarantees the call sits inside a try or a
                // throwing function.
                // ABI 8: awaited async calls emit an ordinary `Call`;
                // when the callee suspends, the VM carries the caller
                // frame under the callee frame and delivers the return
                // value on resume. Synchronization is enforced by the
                // verifier's async-capable fixpoint, not here.
                if *is_constructor {
                    return self.lower_record_construction(name, arguments, return_type, path);
                }
                let Some(callee) = self.function_infos.get(name) else {
                    return Err(unsupported(
                        path,
                        "function call",
                        &format!(
                            "`{name}` is not a supported local scalar function; capabilities and built-in APIs are not emitted"
                        ),
                    ));
                };
                if arguments.len() != callee.arguments.len() {
                    return Err(unsupported(
                        path,
                        "function call",
                        "argument count does not match the target function",
                    ));
                }
                let expected_args = callee.arguments.clone();
                let callee_result = callee.result.clone();
                let callee_id = callee.id;
                let mut registers = Vec::with_capacity(arguments.len());
                for (index, argument) in arguments.iter().enumerate() {
                    let (register, register_type) = if let Some(expected) = expected_args.get(index) {
                        self.lower_expr_with_expected_reg(argument, expected, path)?
                    } else {
                        self.lower_expr(argument, path)?
                    };
                    // ABI 10: present values wrap into optional parameters.
                    let register = match expected_args.get(index) {
                        Some(expected) => {
                            self.wrap_present(register, &register_type, expected, path)?
                        }
                        None => register,
                    };
                    let effective_ty = match expected_args.get(index) {
                        Some(expected) if matches!(expected, RegisterType::Optional(inner) if **inner == register_type) => {
                            expected.clone()
                        }
                        _ => register_type.clone(),
                    };
                    if expected_args.get(index) != Some(&effective_ty) {
                        return Err(unsupported(
                            path,
                            "function call",
                            "argument type does not match the target function",
                        ));
                    }
                    registers.push(register);
                }
                if *return_type == Type::Void {
                    if callee_result.is_some() {
                        return Err(unsupported(
                            path,
                            "function call",
                            "resolved call result does not match the target function",
                        ));
                    }
                    self.instructions.push(Instruction::Call {
                        dst: None,
                        function: callee_id,
                        args: registers,
                    });
                    let dummy = self.allocate(RegisterType::Bool, path)?;
                    return Ok((dummy, RegisterType::Bool));
                }
                let Some(result_type) = self.types.register_type(return_type) else {
                    return Err(unsupported(
                        path,
                        "function call",
                        "return type is not represented by the portable subset",
                    ));
                };
                if callee_result.as_ref() != Some(&result_type) {
                    return Err(unsupported(
                        path,
                        "function call",
                        "resolved call result does not match the target function",
                    ));
                }
                let dst = self.allocate(result_type.clone(), path)?;
                self.instructions.push(Instruction::Call {
                    dst: Some(dst),
                    function: callee_id,
                    args: registers,
                });
                Ok((dst, result_type))
            }
            Expr::EnumValue {
                enum_name,
                case_name,
            } => {
                self.types.ensure_builtin_enum(enum_name);
                let Some((type_id, variant, payload_ty)) =
                    self.types.enum_variant(enum_name, case_name)
                else {
                    return Err(unsupported(
                        path,
                        "enum value",
                        &format!("`{enum_name}.{case_name}` is not a declared case"),
                    ));
                };
                if payload_ty.is_some() {
                    return Err(unsupported(
                        path,
                        "enum value",
                        &format!(
                            "`{enum_name}.{case_name}` requires a payload value; \
                             payload-less construction is rejected by the enum descriptor"
                        ),
                    ));
                }
                let dst = self.allocate(RegisterType::ValueType(type_id), path)?;
                self.instructions.push(Instruction::MakeEnum {
                    dst,
                    variant,
                    payload: None,
                });
                Ok((dst, RegisterType::ValueType(type_id)))
            }
            Expr::EnumPayloadValue {
                enum_name,
                case_name,
                payload,
            } => {
                self.types.ensure_builtin_enum(enum_name);
                let Some((type_id, variant, payload_ty)) =
                    self.types.enum_variant(enum_name, case_name)
                else {
                    return Err(unsupported(
                        path,
                        "enum value",
                        &format!("`{enum_name}.{case_name}` is not a declared case"),
                    ));
                };
                let Some(payload_ty) = payload_ty else {
                    return Err(unsupported(
                        path,
                        "enum value",
                        &format!("`{enum_name}.{case_name}` is not a payload-bearing case"),
                    ));
                };
                let expected = self.types.register_type(&payload_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "enum value",
                        "enum payload type is outside the portable subset",
                    )
                })?;
                let (payload_reg, payload_reg_ty) = self.lower_expr(payload, path)?;
                if payload_reg_ty != expected {
                    return Err(unsupported(
                        path,
                        "enum value",
                        "payload expression type does not match the declared case payload",
                    ));
                }
                let dst = self.allocate(RegisterType::ValueType(type_id), path)?;
                self.instructions.push(Instruction::MakeEnum {
                    dst,
                    variant,
                    payload: Some(payload_reg),
                });
                Ok((dst, RegisterType::ValueType(type_id)))
            }
            Expr::ResultOk {
                value,
                value_type,
                error_type,
            } => {
                let (payload_reg, payload_ty) = self.lower_expr(value, path)?;
                let ok_id = self.types.descriptor_id_for_register_type(&payload_ty);
                let err_id = match self.types.register_type(error_type) {
                    Some(err_ty) => self.types.descriptor_id_for_register_type(&err_ty),
                    None => {
                        return Err(unsupported(
                            path,
                            "result expression",
                            "Err payload type is outside the portable subset",
                        ));
                    }
                };
                if self.types.register_type(value_type).as_ref() != Some(&payload_ty) {
                    return Err(unsupported(
                        path,
                        "result expression",
                        "Ok payload type does not match its declaration",
                    ));
                }
                let result_id = self.types.result_descriptor(ok_id, err_id);
                let dst = self.allocate(RegisterType::ValueType(result_id), path)?;
                self.instructions.push(Instruction::MakeEnum {
                    dst,
                    variant: 0,
                    payload: Some(payload_reg),
                });
                Ok((dst, RegisterType::ValueType(result_id)))
            }
            Expr::ResultErr {
                error,
                value_type,
                error_type,
            } => {
                let (payload_reg, payload_ty) = self.lower_expr(error, path)?;
                let err_id = self.types.descriptor_id_for_register_type(&payload_ty);
                let ok_id = match self.types.register_type(value_type) {
                    Some(ok_ty) => self.types.descriptor_id_for_register_type(&ok_ty),
                    None => {
                        return Err(unsupported(
                            path,
                            "result expression",
                            "Ok payload type is outside the portable subset",
                        ));
                    }
                };
                if self.types.register_type(error_type).as_ref() != Some(&payload_ty) {
                    return Err(unsupported(
                        path,
                        "result expression",
                        "Err payload type does not match its declaration",
                    ));
                }
                let result_id = self.types.result_descriptor(ok_id, err_id);
                let dst = self.allocate(RegisterType::ValueType(result_id), path)?;
                self.instructions.push(Instruction::MakeEnum {
                    dst,
                    variant: 1,
                    payload: Some(payload_reg),
                });
                Ok((dst, RegisterType::ValueType(result_id)))
            }
            Expr::Try {
                expr,
                value_type,
                error_type,
            } => {
                // ABI 9 postfix `?`: an `Err` payload throws (opcode
                // 47) toward the nearest EnterTry handler; `Ok`
                // delivers its payload as the expression value.
                let (result_reg, result_ty) = self.lower_expr(expr, path)?;
                let RegisterType::ValueType(result_id) = &result_ty else {
                    return Err(unsupported(
                        path,
                        "result expression",
                        "postfix `?` requires a Result value",
                    ));
                };
                let ok_ty = self.types.register_type(value_type).ok_or_else(|| {
                    unsupported(
                        path,
                        "result expression",
                        "Ok type is outside the portable subset",
                    )
                })?;
                let err_ty = self.types.register_type(error_type).ok_or_else(|| {
                    unsupported(
                        path,
                        "result expression",
                        "Err type is outside the portable subset",
                    )
                })?;
                let expected_id = {
                    let ok_id = self.types.descriptor_id_for_register_type(&ok_ty);
                    let err_id = self.types.descriptor_id_for_register_type(&err_ty);
                    self.types.result_descriptor(ok_id, err_id)
                };
                if *result_id != expected_id {
                    return Err(unsupported(
                        path,
                        "result expression",
                        "postfix `?` result type does not match its declaration",
                    ));
                }
                let variant = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::GetEnumVariant {
                    dst: variant,
                    source: result_reg,
                });
                let one = self.const_i32(1, path)?;
                let is_err = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_err,
                    lhs: variant,
                    rhs: one,
                });
                let throw_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_err,
                    target: 0,
                });
                let dst = self.allocate(ok_ty.clone(), path)?;
                self.instructions.push(Instruction::GetEnumPayload {
                    dst,
                    source: result_reg,
                    variant: 0,
                });
                let done_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let throw_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(throw_jump, throw_target, path)?;
                let err_reg = self.allocate(err_ty, path)?;
                self.instructions.push(Instruction::GetEnumPayload {
                    dst: err_reg,
                    source: result_reg,
                    variant: 1,
                });
                self.instructions.push(Instruction::Throw { src: err_reg });
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(done_jump, end, path)?;
                Ok((dst, ok_ty))
            }
            Expr::Member {
                base,
                name,
                kind,
                field_type,
                optional,
                ..
            } => self.lower_member(base, name, kind, field_type, *optional, path),
            Expr::Array(items) => {
                if items.is_empty() {
                    return Err(unsupported(
                        path,
                        "array literal",
                        "empty array literals have no portable element type without an expected-type context",
                    ));
                }
                let mut registers = Vec::with_capacity(items.len());
                let mut element_ty: Option<RegisterType> = None;
                for item in items {
                    let (register, ty) = self.lower_expr(item, path)?;
                    match &element_ty {
                        None => element_ty = Some(ty),
                        Some(expected) if *expected == ty => {}
                        Some(_) => {
                            return Err(unsupported(
                                path,
                                "array literal",
                                "array elements must share one portable type",
                            ));
                        }
                    }
                    registers.push(register);
                }
                let list_ty = RegisterType::List(Box::new(
                    element_ty.expect("non-empty array literal element type"),
                ));
                self.types.ensure_list_descriptor(&list_ty);
                let dst = self.allocate(list_ty.clone(), path)?;
                self.instructions.push(Instruction::MakeList {
                    dst,
                    items: registers,
                });
                Ok((dst, list_ty))
            }
            Expr::Index {
                collection,
                index,
                optional,
                element_type,
                collection_type,
                ..
            } => {
                // A Map subscript is optional even when the map itself is
                // not (`map[key]` has type V?). Use the same nontrapping
                // lookup as optional indexing. The direct coalesce fast
                // path above still uses only ABI 8 instructions.
                if *optional || matches!(collection_type, Type::Map(_, _)) {
                    return self.lower_optional_index(
                        collection,
                        index,
                        collection_type,
                        element_type,
                        path,
                    );
                }
                let (collection_reg, collection_ty) = self.lower_expr(collection, path)?;
                let RegisterType::List(element) = &collection_ty else {
                    return Err(unsupported(
                        path,
                        "index",
                        "portable indexing reads list values only",
                    ));
                };
                let element_ty = (**element).clone();
                let (index_reg, index_ty) = self.lower_expr(index, path)?;
                if index_ty != RegisterType::I32 {
                    return Err(unsupported(
                        path,
                        "index",
                        "list index must have Int32 type",
                    ));
                }
                let expected = self.types.register_type(element_type).ok_or_else(|| {
                    unsupported(path, "index", "element type is outside the portable subset")
                })?;
                if expected != element_ty {
                    return Err(unsupported(
                        path,
                        "index",
                        "element type does not match the collection type",
                    ));
                }
                let dst = self.allocate(element_ty.clone(), path)?;
                self.instructions.push(Instruction::ListGet {
                    dst,
                    list: collection_reg,
                    index: index_reg,
                });
                Ok((dst, element_ty))
            }
            Expr::Selection {
                value,
                cases,
                else_value,
                value_type,
            } => self.lower_selection(value, cases, else_value.as_deref(), value_type, path),
            Expr::Concat(lhs, rhs) => {
                let (lhs, lhs_ty) = self.lower_expr(lhs, path)?;
                let (rhs, rhs_ty) = self.lower_expr(rhs, path)?;
                if lhs_ty != RegisterType::String || rhs_ty != RegisterType::String {
                    return Err(unsupported(
                        path,
                        "string concatenation",
                        "both operands must have String type",
                    ));
                }
                let dst = self.allocate(RegisterType::String, path)?;
                self.instructions
                    .push(Instruction::ConcatString { dst, lhs, rhs });
                Ok((dst, RegisterType::String))
            }
            Expr::Arithmetic {
                op,
                left,
                right,
                ty,
            } => {
                let register_type = numeric_register_type(*ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "arithmetic expression",
                        "only Int32, Int64, and Float64 arithmetic is representable",
                    )
                })?;
                let (lhs, lhs_ty) = self.lower_expr(left, path)?;
                let (rhs, rhs_ty) = self.lower_expr(right, path)?;
                if lhs_ty != register_type || rhs_ty != register_type {
                    return Err(unsupported(
                        path,
                        "arithmetic expression",
                        "operand types do not match the typed IR arithmetic",
                    ));
                }
                let dst = self.allocate(register_type.clone(), path)?;
                // ABI 11: narrow types ride canonical registers;
                // UInt64 uses wrapping/unsigned bit-pattern ops.
                let instruction = match (op, ty) {
                    (ArithmeticOp::Subtract, NumericType::Int8)
                    | (ArithmeticOp::Subtract, NumericType::Int16)
                    | (ArithmeticOp::Subtract, NumericType::Int32) => {
                        Instruction::SubI32 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Subtract, NumericType::Int64)
                    | (ArithmeticOp::Subtract, NumericType::UInt8)
                    | (ArithmeticOp::Subtract, NumericType::UInt16)
                    | (ArithmeticOp::Subtract, NumericType::UInt32) => {
                        Instruction::SubI64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Subtract, NumericType::UInt64) => {
                        Instruction::WrappingSubI64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Subtract, NumericType::Float32)
                    | (ArithmeticOp::Subtract, NumericType::Float64) => {
                        Instruction::SubF64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Multiply, NumericType::Int8)
                    | (ArithmeticOp::Multiply, NumericType::Int16)
                    | (ArithmeticOp::Multiply, NumericType::Int32) => {
                        Instruction::MulI32 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Multiply, NumericType::Int64)
                    | (ArithmeticOp::Multiply, NumericType::UInt8)
                    | (ArithmeticOp::Multiply, NumericType::UInt16)
                    | (ArithmeticOp::Multiply, NumericType::UInt32) => {
                        Instruction::MulI64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Multiply, NumericType::UInt64) => {
                        Instruction::WrappingMulI64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Multiply, NumericType::Float32)
                    | (ArithmeticOp::Multiply, NumericType::Float64) => {
                        Instruction::MulF64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Divide, NumericType::Int8)
                    | (ArithmeticOp::Divide, NumericType::Int16)
                    | (ArithmeticOp::Divide, NumericType::Int32) => {
                        Instruction::DivI32 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Divide, NumericType::Int64)
                    | (ArithmeticOp::Divide, NumericType::UInt8)
                    | (ArithmeticOp::Divide, NumericType::UInt16)
                    | (ArithmeticOp::Divide, NumericType::UInt32) => {
                        Instruction::DivI64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Divide, NumericType::UInt64) => {
                        Instruction::DivU64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Divide, NumericType::Float32)
                    | (ArithmeticOp::Divide, NumericType::Float64) => {
                        Instruction::DivF64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Remainder, NumericType::Int8)
                    | (ArithmeticOp::Remainder, NumericType::Int16)
                    | (ArithmeticOp::Remainder, NumericType::Int32) => {
                        Instruction::RemI32 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Remainder, NumericType::Int64)
                    | (ArithmeticOp::Remainder, NumericType::UInt8)
                    | (ArithmeticOp::Remainder, NumericType::UInt16)
                    | (ArithmeticOp::Remainder, NumericType::UInt32) => {
                        Instruction::RemI64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Remainder, NumericType::UInt64) => {
                        Instruction::RemU64 { dst, lhs, rhs }
                    }
                    (ArithmeticOp::Remainder, NumericType::Float32)
                    | (ArithmeticOp::Remainder, NumericType::Float64) => {
                        Instruction::RemF64 { dst, lhs, rhs }
                    }
                };
                self.instructions.push(instruction);
                self.wrap_numeric_value(dst, *ty, path)
            }
            Expr::AdaptiveColor { light, dark } => {
                let light_str = encode_color_value(&nexa_ir::ColorValue::Static(*light));
                let dark_str = encode_color_value(&nexa_ir::ColorValue::Static(*dark));
                let cap = navigation_capability_descriptor("nexa.core.ui.adaptive-color", 1, path)?;
                let light_reg = self
                    .emit_constant(Constant::String(light_str), RegisterType::String)?
                    .0;
                let dark_reg = self
                    .emit_constant(Constant::String(dark_str), RegisterType::String)?
                    .0;
                let dst = self.allocate(RegisterType::String, path)?;
                self.instructions.push(Instruction::CallHost {
                    dst: Some(dst),
                    capability: cap.id,
                    args: vec![light_reg, dark_reg],
                });
                Ok((dst, RegisterType::String))
            }
            Expr::Icon(spec) => {
                let (kind, set, name) = match &spec.source {
                    IconSource::System(nexa_ir::SystemIcon::Shared(n)) => {
                        ("system".to_owned(), String::new(), n.clone())
                    }
                    IconSource::FontGlyph {
                        font_family,
                        font_resource,
                        glyph,
                        ..
                    } => (
                        "font".to_owned(),
                        format!("{font_family}:{font_resource}"),
                        glyph.to_string(),
                    ),
                };
                let color_reg = match &spec.color {
                    Some(PropertyValue::Static(c)) => {
                        self.emit_constant(
                            Constant::String(encode_color_value(c)),
                            RegisterType::String,
                        )?
                        .0
                    }
                    Some(PropertyValue::Dynamic(expr)) => self.lower_expr(expr, path)?.0,
                    None => {
                        self.emit_constant(Constant::String(String::new()), RegisterType::String)?
                            .0
                    }
                };
                let size_reg = self
                    .emit_constant(
                        Constant::F64(spec.size.map(f64::from).unwrap_or(0.0)),
                        RegisterType::F64,
                    )?
                    .0;
                let kind_reg = self
                    .emit_constant(Constant::String(kind), RegisterType::String)?
                    .0;
                let set_reg = self
                    .emit_constant(Constant::String(set), RegisterType::String)?
                    .0;
                let name_reg = self
                    .emit_constant(Constant::String(name), RegisterType::String)?
                    .0;
                let type_id = self.types.icon_descriptor();
                let ty = RegisterType::ValueType(type_id);
                let dst = self.allocate(ty.clone(), path)?;
                self.instructions.push(Instruction::MakeRecord {
                    dst,
                    fields: vec![kind_reg, set_reg, name_reg, color_reg, size_reg],
                });
                Ok((dst, ty))
            }
            Expr::IconWith {
                base, size, color, ..
            } => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                let type_id = self.types.icon_descriptor();
                let icon_ty = RegisterType::ValueType(type_id);
                if base_ty != icon_ty {
                    return Err(unsupported(path, "icon expression", "expected an Icon value"));
                }
                let kind_reg = self.allocate(RegisterType::String, path)?;
                let set_reg = self.allocate(RegisterType::String, path)?;
                let name_reg = self.allocate(RegisterType::String, path)?;
                self.instructions.push(Instruction::GetField {
                    dst: kind_reg,
                    record: base_reg,
                    field: 0,
                });
                self.instructions.push(Instruction::GetField {
                    dst: set_reg,
                    record: base_reg,
                    field: 1,
                });
                self.instructions.push(Instruction::GetField {
                    dst: name_reg,
                    record: base_reg,
                    field: 2,
                });
                let color_reg = match color {
                    Some(PropertyValue::Static(c)) => {
                        self.emit_constant(
                            Constant::String(encode_color_value(c)),
                            RegisterType::String,
                        )?
                        .0
                    }
                    Some(PropertyValue::Dynamic(expr)) => self.lower_expr(expr, path)?.0,
                    None => {
                        let dst = self.allocate(RegisterType::String, path)?;
                        self.instructions.push(Instruction::GetField {
                            dst,
                            record: base_reg,
                            field: 3,
                        });
                        dst
                    }
                };
                let size_reg = match size {
                    Some(PropertyValue::Static(v)) => {
                        self.emit_constant(Constant::F64(f64::from(*v)), RegisterType::F64)?
                            .0
                    }
                    Some(PropertyValue::Dynamic(expr)) => {
                        let (r, ty) = self.lower_expr(expr, path)?;
                        if ty != RegisterType::F64 {
                            return Err(unsupported(
                                path,
                                "icon expression",
                                "dynamic icon size must evaluate to Float64",
                            ));
                        }
                        r
                    }
                    None => {
                        let dst = self.allocate(RegisterType::F64, path)?;
                        self.instructions.push(Instruction::GetField {
                            dst,
                            record: base_reg,
                            field: 4,
                        });
                        dst
                    }
                };
                let dst = self.allocate(icon_ty.clone(), path)?;
                self.instructions.push(Instruction::MakeRecord {
                    dst,
                    fields: vec![kind_reg, set_reg, name_reg, color_reg, size_reg],
                });
                Ok((dst, icon_ty))
            }
            Expr::PathJoin { path: base, component } => {
                self.emit_core_capability(
                    "nexa.core.path.join",
                    &[*base.clone(), *component.clone()],
                    &Type::String,
                    path,
                )
            }
            Expr::FileExists { path: target } => {
                self.emit_core_capability(
                    "nexa.core.file.exists",
                    &[*target.clone()],
                    &Type::Bool,
                    path,
                )
            }
            Expr::FileReadText { path: target } => self.emit_core_capability_async(
                "nexa.core.file.read-text",
                &[*target.clone()],
                &Type::String,
                path,
            ),
            Expr::FileReadBytes { path: target } => self.emit_core_capability_async(
                "nexa.core.file.read-bytes",
                &[*target.clone()],
                &Type::Bytes,
                path,
            ),
            Expr::FileWriteText { path: target, contents } => self.emit_core_capability_async(
                "nexa.core.file.write-text",
                &[*target.clone(), *contents.clone()],
                &Type::Bool,
                path,
            ),
            Expr::FileWriteBytes { path: target, contents } => self.emit_core_capability_async(
                "nexa.core.file.write-bytes",
                &[*target.clone(), *contents.clone()],
                &Type::Bool,
                path,
            ),
            Expr::FileDelete { path: target } => self.emit_core_capability_async(
                "nexa.core.file.delete",
                &[*target.clone()],
                &Type::Bool,
                path,
            ),
            Expr::NetworkFetch(req) => {
                let net_id = self.types.network_response_descriptor();
                let net_ty = RegisterType::ValueType(net_id);
                let args = self.lower_network_request_args(None, req, None, net_id, path)?;
                let cap = navigation_capability_descriptor("nexa.core.network.fetch", 1, path)?;
                let suspension_id = self.next_suspension_id("nexa.core.network.fetch");
                let dst = self.allocate(net_ty.clone(), path)?;
                self.instructions.push(Instruction::CallHostAsync {
                    dst: Some(dst),
                    capability: cap.id,
                    suspension_id,
                    args,
                });
                Ok((dst, net_ty))
            }
            Expr::NetworkDownload {
                destination,
                request,
                append_on_206,
            } => {
                let net_id = self.types.network_response_descriptor();
                let net_ty = RegisterType::ValueType(net_id);
                let args = self.lower_network_request_args(
                    Some(destination),
                    request,
                    Some(append_on_206),
                    net_id,
                    path,
                )?;
                let cap = navigation_capability_descriptor("nexa.core.network.download", 1, path)?;
                let suspension_id = self.next_suspension_id("nexa.core.network.download");
                let dst = self.allocate(net_ty.clone(), path)?;
                self.instructions.push(Instruction::CallHostAsync {
                    dst: Some(dst),
                    capability: cap.id,
                    suspension_id,
                    args,
                });
                Ok((dst, net_ty))
            }
            Expr::PermissionOp { op, permission } => {
                let stable_id = match op {
                    PermissionOpKind::Status => "nexa.core.permissions.status",
                    PermissionOpKind::Request => "nexa.core.permissions.request",
                };
                let cap = navigation_capability_descriptor(stable_id, 1, path)?;
                let (perm_reg, _) = self.lower_expr(permission, path)?;
                let status_type_id = self
                    .types
                    .ensure_builtin_enum("PermissionStatus")
                    .expect("PermissionStatus enum descriptor");
                let type_const = self
                    .emit_constant(Constant::I64(i64::from(status_type_id)), RegisterType::I64)?
                    .0;
                let result_ty = RegisterType::ValueType(status_type_id);
                let dst = self.allocate(result_ty.clone(), path)?;
                let suspension_id = self.next_suspension_id(stable_id);
                self.instructions.push(Instruction::CallHostAsync {
                    dst: Some(dst),
                    capability: cap.id,
                    suspension_id,
                    args: vec![perm_reg, type_const],
                });
                Ok((dst, result_ty))
            }
            Expr::IsRegularWidth => self.emit_core_capability(
                "nexa.core.env.is-regular-width",
                &[],
                &Type::Bool,
                path,
            ),
            Expr::IsCompactWidth => self.emit_core_capability(
                "nexa.core.env.is-compact-width",
                &[],
                &Type::Bool,
                path,
            ),
            Expr::IsRegularHeight => self.emit_core_capability(
                "nexa.core.env.is-regular-height",
                &[],
                &Type::Bool,
                path,
            ),
            Expr::IsCompactHeight => self.emit_core_capability(
                "nexa.core.env.is-compact-height",
                &[],
                &Type::Bool,
                path,
            ),
            Expr::ScreenWidth => self.emit_core_capability(
                "nexa.core.env.screen-width",
                &[],
                &Type::Numeric(NumericType::Float64),
                path,
            ),
            Expr::ScreenHeight => self.emit_core_capability(
                "nexa.core.env.screen-height",
                &[],
                &Type::Numeric(NumericType::Float64),
                path,
            ),
            Expr::SystemInset(edge) => {
                let code = match edge {
                    nexa_ir::adaptive_layout::LayoutEdge::Top => 0,
                    nexa_ir::adaptive_layout::LayoutEdge::Bottom => 1,
                    nexa_ir::adaptive_layout::LayoutEdge::Leading => 2,
                    nexa_ir::adaptive_layout::LayoutEdge::Trailing => 3,
                };
                self.emit_core_capability(
                    "nexa.core.env.system-inset",
                    &[Expr::Number {
                        raw: code.to_string(),
                        ty: NumericType::Int32,
                    }],
                    &Type::Numeric(NumericType::Float64),
                    path,
                )
            }
            Expr::NavigationCanGoBack => self.emit_core_capability(
                "nexa.core.env.navigation-can-go-back",
                &[],
                &Type::Bool,
                path,
            ),
            Expr::PluginEnumValue {
                namespace,
                enum_name,
                case_name,
            } => {
                let op = format!("enum-{enum_name}-{case_name}");
                let desc = plugin_capability_descriptor(namespace, &op, 1, path)?;
                let dst = self.allocate(RegisterType::I64, path)?;
                self.instructions.push(Instruction::CallHost {
                    dst: Some(dst),
                    capability: desc.id,
                    args: Vec::new(),
                });
                Ok((dst, RegisterType::I64))
            }
            Expr::PluginEnumConstructor {
                namespace,
                enum_name,
                case_name,
                arguments,
                ..
            } => {
                let op = format!("enum-{enum_name}-{case_name}");
                let desc = plugin_capability_descriptor(namespace, &op, 1, path)?;
                let mut regs = Vec::with_capacity(arguments.len());
                for arg in arguments {
                    regs.push(self.lower_expr(arg, path)?.0);
                }
                let dst = self.allocate(RegisterType::I64, path)?;
                self.instructions.push(Instruction::CallHost {
                    dst: Some(dst),
                    capability: desc.id,
                    args: regs,
                });
                Ok((dst, RegisterType::I64))
            }
            Expr::PluginEnumOptionalConstructor {
                namespace,
                enum_name,
                case_name,
                null_case_name,
                value,
                ..
            } => {
                let op_some = format!("enum-{enum_name}-{case_name}");
                let op_null = format!("enum-{enum_name}-{null_case_name}");
                let desc_some = plugin_capability_descriptor(namespace, &op_some, 1, path)?;
                let desc_null = plugin_capability_descriptor(namespace, &op_null, 1, path)?;
                let (val_reg, val_ty) = self.lower_expr(value, path)?;
                let dst = self.allocate(RegisterType::I64, path)?;
                if let RegisterType::Optional(inner_ty) = val_ty {
                    let is_some = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(Instruction::OptionalIsSome {
                        dst: is_some,
                        src: val_reg,
                    });
                    let some_jump = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: is_some,
                        target: 0,
                    });
                    self.instructions.push(Instruction::CallHost {
                        dst: Some(dst),
                        capability: desc_null.id,
                        args: Vec::new(),
                    });
                    let end_jump = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    let some_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(some_jump, some_target, path)?;
                    let unwrapped = self.allocate(*inner_ty, path)?;
                    self.instructions.push(Instruction::UnwrapOptional {
                        dst: unwrapped,
                        src: val_reg,
                    });
                    self.instructions.push(Instruction::CallHost {
                        dst: Some(dst),
                        capability: desc_some.id,
                        args: vec![unwrapped],
                    });
                    let end_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump(end_jump, end_target, path)?;
                } else {
                    self.instructions.push(Instruction::CallHost {
                        dst: Some(dst),
                        capability: desc_some.id,
                        args: vec![val_reg],
                    });
                }
                Ok((dst, RegisterType::I64))
            }
        }
    }

    /// ABI 11: wrap a canonical-register value into its narrow
    /// numeric range (Int8/Int16 sign-extension, UInt8/16/32
    /// zero-extension, Float32 rounding). Canonical types (Int32,
    /// Int64, UInt64 bit patterns, Float64) pass through unchanged.
    /// Producers call this so every narrow-typed value is in range at
    /// every use site, matching the AOT wrap-at-width semantics.
    fn wrap_numeric_value(
        &mut self,
        register: Register,
        ty: NumericType,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let (dst_ty, opcode) = match ty {
            NumericType::Int8 => (RegisterType::I32, 0),
            NumericType::Int16 => (RegisterType::I32, 1),
            NumericType::UInt8 => (RegisterType::I64, 2),
            NumericType::UInt16 => (RegisterType::I64, 3),
            NumericType::UInt32 => (RegisterType::I64, 4),
            NumericType::Float32 => (RegisterType::F64, 5),
            NumericType::Int32
            | NumericType::Int64
            | NumericType::UInt64
            | NumericType::Float64 => {
                return Ok((
                    register,
                    numeric_register_type(ty).expect("canonical numeric type"),
                ));
            }
        };
        let dst = self.allocate(dst_ty.clone(), path)?;
        self.instructions.push(match opcode {
            0 => Instruction::WrapI8 { dst, src: register },
            1 => Instruction::WrapI16 { dst, src: register },
            2 => Instruction::WrapU8 { dst, src: register },
            3 => Instruction::WrapU16 { dst, src: register },
            4 => Instruction::WrapU32 { dst, src: register },
            _ => Instruction::RoundF32 { dst, src: register },
        });
        Ok((dst, dst_ty))
    }

    /// Prepare a return value for the declared function result:
    /// narrow-numeric wrap for numeric results (including the inner
    /// type of optional results), then present-wrap into an optional
    /// result when the value register is the inner type. Mismatches
    /// fail with the caller's `return` construct wording via the
    /// returned error from the check below.
    fn wrap_return_value(
        &mut self,
        register: Register,
        ty: &RegisterType,
        result_ty: &RegisterType,
        ir_return_type: &Type,
        path: &str,
    ) -> Result<Register, PortableCompileError> {
        let numeric_ty = match ir_return_type {
            Type::Numeric(numeric_ty) => Some(*numeric_ty),
            Type::Optional(inner) => match &**inner {
                Type::Numeric(numeric_ty) => Some(*numeric_ty),
                _ => None,
            },
            _ => None,
        };
        let mut register = register;
        if let Some(numeric_ty) = numeric_ty
            && numeric_register_type(numeric_ty).as_ref() == Some(ty)
        {
            register = self.wrap_numeric_value(register, numeric_ty, path)?.0;
        }
        if ty == result_ty {
            return Ok(register);
        }
        if let RegisterType::Optional(inner) = result_ty
            && ty == inner.as_ref()
        {
            return self.wrap_present(register, ty, result_ty, path);
        }
        Err(unsupported(
            path,
            "return",
            "returned value type does not match function result",
        ))
    }

    /// ABI 10: if `actual_ty` is the present inner type of an optional
    /// `expected_ty`, wrap `register` into a fresh optional register;
    /// otherwise return the register unchanged (callers re-check).
    fn wrap_present(
        &mut self,
        register: Register,
        actual_ty: &RegisterType,
        expected_ty: &RegisterType,
        path: &str,
    ) -> Result<Register, PortableCompileError> {
        if actual_ty == expected_ty {
            return Ok(register);
        }
        if let RegisterType::Optional(inner) = expected_ty
            && actual_ty == inner.as_ref()
        {
            let wrapped = self.allocate(expected_ty.clone(), path)?;
            self.instructions.push(Instruction::MakeOptional {
                dst: wrapped,
                src: Some(register),
            });
            return Ok(wrapped);
        }
        Ok(register)
    }

    fn lower_record_construction(
        &mut self,
        name: &str,
        arguments: &[Expr],
        return_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        // ABI 10/11: user-class construction allocates a managed-heap
        // object. Constructor parameters bind first (in the caller's
        // scope), then stored-property initializers evaluate in
        // declaration order with earlier fields bound, matching AOT
        // initialization order.
        if let Type::Class {
            name: class_name,
            fields: declared_fields,
            constructor_parameter_count,
        } = return_type
        {
            if class_name != name {
                return Err(unsupported(
                    path,
                    "class construction",
                    "constructor name does not match its declared class type",
                ));
            }
            if arguments.len() != *constructor_parameter_count {
                return Err(unsupported(
                    path,
                    "class construction",
                    "argument count does not match the class constructor parameters",
                ));
            }
            let type_id = self.types.descriptor_id(return_type).ok_or_else(|| {
                unsupported(
                    path,
                    "class construction",
                    "class type is outside the portable subset",
                )
            })?;
            let canonical = self
                .types
                .class_fields
                .get(&type_id)
                .cloned()
                .unwrap_or_default();
            if canonical != *declared_fields {
                return Err(unsupported(
                    path,
                    "class construction",
                    "constructor fields do not match the declared class",
                ));
            }
            let object_ty = RegisterType::Object(type_id);
            let initializers = self
                .types
                .class_initializers
                .get(class_name)
                .cloned()
                .unwrap_or_default();
            let mut fields = Vec::with_capacity(canonical.len());
            // Constructor arguments evaluate in the caller scope.
            for (argument, (_, field_ty)) in arguments.iter().zip(canonical.iter()) {
                let expected = self.types.register_type(field_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "class construction",
                        "constructor parameter type is outside the portable subset",
                    )
                })?;
                let (register, register_ty) = self.lower_expr_with_expected_reg(argument, &expected, path)?;
                let register = self.wrap_present(register, &register_ty, &expected, path)?;
                if register_ty != expected
                    && !matches!(&expected, RegisterType::Optional(inner) if **inner == register_ty)
                {
                    return Err(unsupported(
                        path,
                        "class construction",
                        "argument type does not match the constructor parameter",
                    ));
                }
                fields.push(register);
            }
            // Stored-property initializers run in declaration order
            // with constructor parameters and earlier fields bound.
            self.scopes.push(BTreeMap::new());
            for (index, (field_name, field_ty)) in canonical.iter().enumerate() {
                if index < *constructor_parameter_count {
                    let expected = self.types.register_type(field_ty).ok_or_else(|| {
                        unsupported(
                            path,
                            "class construction",
                            "constructor parameter type is outside the portable subset",
                        )
                    })?;
                    self.bind_local(field_name, fields[index], expected, path)?;
                    continue;
                }
                let expected = self.types.register_type(field_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "class construction",
                        "stored property type is outside the portable subset",
                    )
                })?;
                let Some(initializer) = initializers.iter().find(|local| &local.name == field_name)
                else {
                    self.scopes.pop();
                    return Err(unsupported(
                        path,
                        "class construction",
                        &format!("stored property `{field_name}` has no initializer"),
                    ));
                };
                let initial = initializer.initial.clone();
                let (register, register_ty) = match self.lower_expr_with_expected_reg(&initial, &expected, path) {
                    Ok(value) => value,
                    Err(error) => {
                        self.scopes.pop();
                        return Err(error);
                    }
                };
                let register = if let Type::Numeric(numeric_ty) = field_ty {
                    match self.wrap_numeric_value(register, *numeric_ty, path) {
                        Ok((wrapped, _)) => wrapped,
                        Err(error) => {
                            self.scopes.pop();
                            return Err(error);
                        }
                    }
                } else {
                    register
                };
                let register = self.wrap_present(register, &register_ty, &expected, path)?;
                if register_ty != expected
                    && !matches!(&expected, RegisterType::Optional(inner) if **inner == register_ty)
                {
                    self.scopes.pop();
                    return Err(unsupported(
                        path,
                        "class construction",
                        "stored property initializer type does not match the field type",
                    ));
                }
                if let Err(error) = self.bind_local(field_name, register, expected, path) {
                    self.scopes.pop();
                    return Err(error);
                }
                fields.push(register);
            }
            self.scopes.pop();
            let dst = self.allocate(object_ty.clone(), path)?;
            self.instructions
                .push(Instruction::MakeObject { dst, fields });
            return Ok((dst, object_ty));
        }
        if let Type::Plugin { namespace, .. } = return_type {
            let ctor_op = format!("ctor-{name}");
            let descriptor = plugin_capability_descriptor(namespace, &ctor_op, 1, path)?;
            let mut args = Vec::with_capacity(arguments.len());
            for arg in arguments {
                args.push(self.lower_expr(arg, path)?.0);
            }
            let dst = self.allocate(RegisterType::I64, path)?;
            self.instructions.push(Instruction::CallHost {
                dst: Some(dst),
                capability: descriptor.id,
                args,
            });
            return Ok((dst, RegisterType::I64));
        }
        let Type::Struct {
            name: struct_name,
            fields: declared_fields,
        } = return_type
        else {
            return Err(unsupported(
                path,
                "constructor call",
                "only record (struct), plugin, and user-class construction are portable",
            ));
        };
        if struct_name != name {
            return Err(unsupported(
                path,
                "record construction",
                "constructor name does not match its declared record type",
            ));
        }
        let Some(&type_id) = self.types.struct_ids.get(struct_name) else {
            return Err(unsupported(
                path,
                "record construction",
                &format!("`{struct_name}` is not a declared portable record"),
            ));
        };
        let canonical = self
            .types
            .struct_fields
            .get(&type_id)
            .cloned()
            .unwrap_or_default();
        if canonical != *declared_fields {
            return Err(unsupported(
                path,
                "record construction",
                "constructor fields do not match the declared record",
            ));
        }
        if arguments.len() != canonical.len() {
            return Err(unsupported(
                path,
                "record construction",
                "argument count does not match the record fields",
            ));
        }
        let mut fields = Vec::with_capacity(arguments.len());
        for (argument, (_, field_ty)) in arguments.iter().zip(canonical.iter()) {
            let expected = self.types.register_type(field_ty).ok_or_else(|| {
                unsupported(
                    path,
                    "record construction",
                    "record field type is outside the portable subset",
                )
            })?;
            let (register, register_ty) = self.lower_expr(argument, path)?;
            let register = self.wrap_present(register, &register_ty, &expected, path)?;
            if register_ty != expected
                && !matches!(&expected, RegisterType::Optional(inner) if **inner == register_ty)
            {
                return Err(unsupported(
                    path,
                    "record construction",
                    "argument type does not match the record field",
                ));
            }
            fields.push(register);
        }
        let dst = self.allocate(RegisterType::ValueType(type_id), path)?;
        self.instructions
            .push(Instruction::MakeRecord { dst, fields });
        Ok((dst, RegisterType::ValueType(type_id)))
    }

    /// ABI 10 optional-result indexing (`collection?[index]` or `map[key]`):
    /// nil on out-of-bounds/negative list index or absent map key, otherwise
    /// the element wrapped as `Optional<elem>`.
    fn lower_optional_index(
        &mut self,
        collection: &Expr,
        index: &Expr,
        collection_type: &Type,
        element_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        // The inner element register type, whether the IR element type
        // already carries the optional layer or not.
        let inner_from_element_type = |lowerer: &mut Self| -> Option<RegisterType> {
            match lowerer.types.register_type(element_type) {
                Some(RegisterType::Optional(inner)) => Some(*inner),
                other => other,
            }
        };
        if matches!(collection_type, Type::Map(_, _))
            || matches!(
                collection_type,
                Type::Optional(inner) if matches!(**inner, Type::Map(_, _))
            )
        {
            let (mut collection_reg, collection_ty) = self.lower_expr(collection, path)?;
            // `map?[k]` carries an optional map: unwrap on the present
            // path (guard emitted after the accumulator init below).
            let (element, map_is_optional) = match &collection_ty {
                RegisterType::List(element) => (element.clone(), false),
                RegisterType::Optional(inner) => match &**inner {
                    RegisterType::List(element) => (element.clone(), true),
                    _ => {
                        return Err(unsupported(
                            path,
                            "optional index",
                            "map optional index requires a portable map value",
                        ));
                    }
                },
                _ => {
                    return Err(unsupported(
                        path,
                        "optional index",
                        "map optional index requires a portable map value",
                    ));
                }
            };
            let RegisterType::ValueType(pair_id) = *element else {
                return Err(unsupported(
                    path,
                    "optional index",
                    "map optional index requires a portable map value",
                ));
            };
            let (key_ty, value_ty) = self.types.pair_field_types(pair_id).ok_or_else(|| {
                unsupported(path, "optional index", "map pair descriptor is malformed")
            })?;
            let inner_ty = inner_from_element_type(self).ok_or_else(|| {
                unsupported(
                    path,
                    "optional index",
                    "element type is outside the portable subset",
                )
            })?;
            if inner_ty != value_ty {
                return Err(unsupported(
                    path,
                    "optional index",
                    "element type does not match the map value type",
                ));
            }
            let (key_reg, key_register_ty) = self.lower_expr(index, path)?;
            if key_register_ty != key_ty {
                return Err(unsupported(
                    path,
                    "optional index",
                    "map key type does not match the map key type",
                ));
            }
            let result_ty = RegisterType::Optional(Box::new(value_ty.clone()));
            let dst = self.allocate(result_ty.clone(), path)?;
            self.instructions
                .push(Instruction::MakeOptional { dst, src: None });
            // Nil optional map: skip the scan (accumulator stays nil).
            let mut nil_map_jump: Option<usize> = None;
            if map_is_optional {
                let is_some = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::OptionalIsSome {
                    dst: is_some,
                    src: collection_reg,
                });
                let false_reg = self.allocate(RegisterType::Bool, path)?;
                let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: false_reg,
                    value: false_index,
                });
                let is_none = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_none,
                    lhs: is_some,
                    rhs: false_reg,
                });
                nil_map_jump = Some(self.instructions.len());
                self.instructions.push(Instruction::JumpIf {
                    condition: is_none,
                    target: 0,
                });
                let list_ty = RegisterType::List(Box::new(RegisterType::ValueType(pair_id)));
                let inner_list = self.allocate(list_ty, path)?;
                self.instructions.push(Instruction::UnwrapOptional {
                    dst: inner_list,
                    src: collection_reg,
                });
                collection_reg = inner_list;
            }
            let one = self.const_i32(1, path)?;
            let pair_reg = self.allocate(RegisterType::ValueType(pair_id), path)?;
            let pair_key = self.allocate(key_ty.clone(), path)?;
            let (loop_index, _len, loop_head, exit_jump) =
                self.emit_list_loop_header(collection_reg, path)?;
            self.instructions.push(Instruction::ListGet {
                dst: pair_reg,
                list: collection_reg,
                index: loop_index,
            });
            self.instructions.push(Instruction::GetField {
                dst: pair_key,
                record: pair_reg,
                field: 0,
            });
            let equal = self.allocate(RegisterType::Bool, path)?;
            self.instructions.push(Instruction::Equal {
                dst: equal,
                lhs: pair_key,
                rhs: key_reg,
            });
            let false_reg = self.allocate(RegisterType::Bool, path)?;
            let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
            self.instructions.push(Instruction::Const {
                dst: false_reg,
                value: false_index,
            });
            let not_equal = self.allocate(RegisterType::Bool, path)?;
            self.instructions.push(Instruction::Equal {
                dst: not_equal,
                lhs: equal,
                rhs: false_reg,
            });
            let skip_jump = self.instructions.len();
            self.instructions.push(Instruction::JumpIf {
                condition: not_equal,
                target: 0,
            });
            // First match wins (mirrors `MapGet`).
            let already = self.allocate(RegisterType::Bool, path)?;
            self.instructions.push(Instruction::OptionalIsSome {
                dst: already,
                src: dst,
            });
            let matched_jump = self.instructions.len();
            self.instructions.push(Instruction::JumpIf {
                condition: already,
                target: 0,
            });
            let value_reg = self.allocate(value_ty.clone(), path)?;
            self.instructions.push(Instruction::GetField {
                dst: value_reg,
                record: pair_reg,
                field: 1,
            });
            self.instructions.push(Instruction::MakeOptional {
                dst,
                src: Some(value_reg),
            });
            let after_match = instruction_target(self.instructions.len(), path)?;
            self.patch_jump_if(matched_jump, after_match, path)?;
            self.patch_jump_if(skip_jump, after_match, path)?;
            self.emit_loop_step(loop_index, one, loop_head, path)?;
            let end = instruction_target(self.instructions.len(), path)?;
            self.patch_jump_if(exit_jump, end, path)?;
            if let Some(jump) = nil_map_jump {
                self.patch_jump_if(jump, end, path)?;
            }
            return Ok((dst, result_ty));
        }
        let (mut collection_reg, collection_ty) = self.lower_expr(collection, path)?;
        // Semantic `?[i]` requires an optional collection: unwrap the
        // list on the present path, nil when the collection itself is
        // nil (all nil paths converge on the shared MakeOptional-None
        // block below). A bare list base is also accepted defensively.
        let (element_ty, collection_is_optional) = match &collection_ty {
            RegisterType::List(element) => ((**element).clone(), false),
            RegisterType::Optional(inner) => match &**inner {
                RegisterType::List(element) => ((**element).clone(), true),
                other => {
                    return Err(unsupported(
                        path,
                        "optional index",
                        &format!(
                            "portable optional indexing reads list values only, found {other:?}"
                        ),
                    ));
                }
            },
            other => {
                return Err(unsupported(
                    path,
                    "optional index",
                    &format!("portable optional indexing reads list values only, found {other:?}"),
                ));
            }
        };
        let inner_ty = inner_from_element_type(self).ok_or_else(|| {
            unsupported(
                path,
                "optional index",
                "element type is outside the portable subset",
            )
        })?;
        if inner_ty != element_ty {
            return Err(unsupported(
                path,
                "optional index",
                "element type does not match the collection type",
            ));
        }
        let (index_reg, index_ty) = self.lower_expr(index, path)?;
        if index_ty != RegisterType::I32 {
            return Err(unsupported(
                path,
                "optional index",
                "list index must have Int32 type",
            ));
        }
        let result_ty = RegisterType::Optional(Box::new(element_ty.clone()));
        let dst = self.allocate(result_ty.clone(), path)?;
        let mut nil_jumps: Vec<usize> = Vec::new();
        if collection_is_optional {
            let is_some = self.allocate(RegisterType::Bool, path)?;
            self.instructions.push(Instruction::OptionalIsSome {
                dst: is_some,
                src: collection_reg,
            });
            let false_reg = self.allocate(RegisterType::Bool, path)?;
            let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
            self.instructions.push(Instruction::Const {
                dst: false_reg,
                value: false_index,
            });
            let is_none = self.allocate(RegisterType::Bool, path)?;
            self.instructions.push(Instruction::Equal {
                dst: is_none,
                lhs: is_some,
                rhs: false_reg,
            });
            nil_jumps.push(self.instructions.len());
            self.instructions.push(Instruction::JumpIf {
                condition: is_none,
                target: 0,
            });
            let list_ty = RegisterType::List(Box::new(element_ty.clone()));
            let inner_list = self.allocate(list_ty, path)?;
            self.instructions.push(Instruction::UnwrapOptional {
                dst: inner_list,
                src: collection_reg,
            });
            collection_reg = inner_list;
        }
        let len = self.allocate(RegisterType::I32, path)?;
        self.instructions.push(Instruction::ListLen {
            dst: len,
            list: collection_reg,
        });
        let zero = self.const_i32(0, path)?;
        let is_negative = self.allocate(RegisterType::Bool, path)?;
        self.instructions.push(Instruction::Less {
            dst: is_negative,
            lhs: index_reg,
            rhs: zero,
        });
        let negative_jump = self.instructions.len();
        self.instructions.push(Instruction::JumpIf {
            condition: is_negative,
            target: 0,
        });
        let out_of_bounds = self.allocate(RegisterType::Bool, path)?;
        self.instructions.push(Instruction::GreaterEqual {
            dst: out_of_bounds,
            lhs: index_reg,
            rhs: len,
        });
        let bounds_jump = self.instructions.len();
        self.instructions.push(Instruction::JumpIf {
            condition: out_of_bounds,
            target: 0,
        });
        let element_reg = self.allocate(element_ty.clone(), path)?;
        self.instructions.push(Instruction::ListGet {
            dst: element_reg,
            list: collection_reg,
            index: index_reg,
        });
        self.instructions.push(Instruction::MakeOptional {
            dst,
            src: Some(element_reg),
        });
        let end_jump = self.instructions.len();
        self.instructions.push(Instruction::Jump { target: 0 });
        let nil_target = instruction_target(self.instructions.len(), path)?;
        self.patch_jump_if(negative_jump, nil_target, path)?;
        self.patch_jump_if(bounds_jump, nil_target, path)?;
        for jump in nil_jumps {
            self.patch_jump_if(jump, nil_target, path)?;
        }
        self.instructions
            .push(Instruction::MakeOptional { dst, src: None });
        let end_target = instruction_target(self.instructions.len(), path)?;
        self.patch_jump(end_jump, end_target, path)?;
        Ok((dst, result_ty))
    }

    /// Field read against an already-lowered base register (the
    /// optional-chain path in `lower_member` unwraps into this shape).
    /// Covers struct fields, ABI 10 class fields, and tuple indexes.
    fn lower_field_get(
        &mut self,
        base_reg: Register,
        base_ty: &RegisterType,
        _name: &str,
        kind: &MemberKind,
        field_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        match kind {
            MemberKind::StructField(field_name) => {
                let RegisterType::ValueType(type_id) = base_ty else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "field access requires a record value",
                    ));
                };
                let Some(declared) = self.types.struct_fields.get(type_id).cloned() else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "field access requires a declared record value",
                    ));
                };
                let Some((position, (_, declared_ty))) = declared
                    .iter()
                    .enumerate()
                    .find(|(_, (field, _))| field == field_name)
                else {
                    return Err(unsupported(
                        path,
                        "member access",
                        &format!("record has no field `{field_name}`"),
                    ));
                };
                let field_ty = self.types.register_type(declared_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "field type is outside the portable subset",
                    )
                })?;
                if self.types.register_type(field_type).as_ref() != Some(&field_ty) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "field expression type does not match the declared field",
                    ));
                }
                let field_index = u16::try_from(position).map_err(|_| {
                    unsupported(path, "member access", "field index limit exceeded")
                })?;
                let dst = self.allocate(field_ty.clone(), path)?;
                self.instructions.push(Instruction::GetField {
                    dst,
                    record: base_reg,
                    field: field_index,
                });
                Ok((dst, field_ty))
            }
            // ABI 10: class field reads go to the managed heap.
            MemberKind::ClassField(field_name) => {
                let RegisterType::Object(type_id) = base_ty else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "class field access requires a heap object value",
                    ));
                };
                let Some(declared) = self.types.class_fields.get(type_id).cloned() else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "class field access requires a declared class value",
                    ));
                };
                let Some((position, (_, declared_ty))) = declared
                    .iter()
                    .enumerate()
                    .find(|(_, (field, _))| field == field_name)
                else {
                    return Err(unsupported(
                        path,
                        "member access",
                        &format!("class has no field `{field_name}`"),
                    ));
                };
                let field_ty = self.types.register_type(declared_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "field type is outside the portable subset",
                    )
                })?;
                if self.types.register_type(field_type).as_ref() != Some(&field_ty) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "field expression type does not match the declared field",
                    ));
                }
                let field_index = u16::try_from(position).map_err(|_| {
                    unsupported(path, "member access", "field index limit exceeded")
                })?;
                let dst = self.allocate(field_ty.clone(), path)?;
                self.instructions.push(Instruction::GetObjectField {
                    dst,
                    object: base_reg,
                    field: field_index,
                });
                Ok((dst, field_ty))
            }
            MemberKind::TupleIndex(position) => {
                let field_index = match position {
                    nexa_ir::TuplePosition::First => 0u16,
                    nexa_ir::TuplePosition::Second => 1u16,
                    nexa_ir::TuplePosition::Third => 2u16,
                };
                let RegisterType::ValueType(type_id) = base_ty else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "tuple access requires a pair or triple value",
                    ));
                };
                let fields = self.types.record_field_types(*type_id).ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "tuple access requires a pair or triple value",
                    )
                })?;
                let field_ty = fields.get(field_index as usize).cloned().ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "tuple access requires a pair or triple value",
                    )
                })?;
                if self.types.register_type(field_type).as_ref() != Some(&field_ty) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "tuple element type does not match the declared field",
                    ));
                }
                let dst = self.allocate(field_ty.clone(), path)?;
                self.instructions.push(Instruction::GetField {
                    dst,
                    record: base_reg,
                    field: field_index,
                });
                Ok((dst, field_ty))
            }
            _ => Err(unsupported(
                path,
                "member access",
                "optional member access is only supported for struct, class, and tuple fields",
            )),
        }
    }

    fn lower_member(
        &mut self,
        base: &Expr,
        name: &str,
        kind: &MemberKind,
        field_type: &Type,
        optional: bool,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        // ABI 10: optional-chained field access (`base?.field`) guards
        // on presence, unwraps once, reads the field, and rewraps —
        // nil stays nil with no field read executed.
        if optional
            && matches!(
                kind,
                MemberKind::StructField(_) | MemberKind::ClassField(_) | MemberKind::TupleIndex(_)
            )
        {
            let Type::Optional(inner_field_type) = field_type else {
                return Err(unsupported(
                    path,
                    "member access",
                    "optional member access must carry an optional field type",
                ));
            };
            let (base_reg, base_ty) = self.lower_expr(base, path)?;
            let RegisterType::Optional(inner_base_ty) = &base_ty else {
                return Err(unsupported(
                    path,
                    "member access",
                    "optional member access requires an optional base value",
                ));
            };
            let inner_base_ty = (**inner_base_ty).clone();
            let result_ty = self.types.register_type(field_type).ok_or_else(|| {
                unsupported(
                    path,
                    "member access",
                    "field type is outside the portable subset",
                )
            })?;
            let dst = self.allocate(result_ty.clone(), path)?;
            let is_some = self.allocate(RegisterType::Bool, path)?;
            self.instructions.push(Instruction::OptionalIsSome {
                dst: is_some,
                src: base_reg,
            });
            let false_reg = self.allocate(RegisterType::Bool, path)?;
            let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
            self.instructions.push(Instruction::Const {
                dst: false_reg,
                value: false_index,
            });
            let is_none = self.allocate(RegisterType::Bool, path)?;
            self.instructions.push(Instruction::Equal {
                dst: is_none,
                lhs: is_some,
                rhs: false_reg,
            });
            let nil_jump = self.instructions.len();
            self.instructions.push(Instruction::JumpIf {
                condition: is_none,
                target: 0,
            });
            let inner_base = self.allocate(inner_base_ty.clone(), path)?;
            self.instructions.push(Instruction::UnwrapOptional {
                dst: inner_base,
                src: base_reg,
            });
            let (field_reg, _field_ty) = self.lower_field_get(
                inner_base,
                &inner_base_ty,
                name,
                kind,
                inner_field_type,
                path,
            )?;
            self.instructions.push(Instruction::MakeOptional {
                dst,
                src: Some(field_reg),
            });
            let end_jump = self.instructions.len();
            self.instructions.push(Instruction::Jump { target: 0 });
            let nil_target = instruction_target(self.instructions.len(), path)?;
            self.patch_jump_if(nil_jump, nil_target, path)?;
            self.instructions
                .push(Instruction::MakeOptional { dst, src: None });
            let end_target = instruction_target(self.instructions.len(), path)?;
            self.patch_jump(end_jump, end_target, path)?;
            return Ok((dst, result_ty));
        }
        match kind {
            MemberKind::StructField(field_name) => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                let RegisterType::ValueType(type_id) = &base_ty else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "field access requires a record value",
                    ));
                };
                let Some(declared) = self.types.struct_fields.get(type_id).cloned() else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "field access requires a declared record value",
                    ));
                };
                let Some((position, (_, declared_ty))) = declared
                    .iter()
                    .enumerate()
                    .find(|(_, (field, _))| field == field_name)
                else {
                    return Err(unsupported(
                        path,
                        "member access",
                        &format!("record has no field `{field_name}`"),
                    ));
                };
                let field_ty = self.types.register_type(declared_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "field type is outside the portable subset",
                    )
                })?;
                if self.types.register_type(field_type).as_ref() != Some(&field_ty) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "field expression type does not match the declared field",
                    ));
                }
                let field_index = u16::try_from(position).map_err(|_| {
                    unsupported(path, "member access", "field index limit exceeded")
                })?;
                let dst = self.allocate(field_ty.clone(), path)?;
                self.instructions.push(Instruction::GetField {
                    dst,
                    record: base_reg,
                    field: field_index,
                });
                Ok((dst, field_ty))
            }
            // ABI 10: heap-backed class field reads.
            MemberKind::ClassField(_) => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                self.lower_field_get(base_reg, &base_ty, name, kind, field_type, path)
            }
            // Class statics are module globals (`Class::field` slots in
            // the states map); the Member base is the class type marker
            // and is never evaluated.
            MemberKind::ClassStaticField(field) => {
                let Expr::State(
                    _,
                    Type::Class {
                        name: class_name, ..
                    },
                ) = base
                else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "class static access requires a class type marker",
                    ));
                };
                let global_name = format!("{class_name}::{field}");
                let Some(info) = self.states.get(&global_name) else {
                    return Err(unsupported(
                        path,
                        "member access",
                        &format!("class static `{global_name}` has no portable global slot"),
                    ));
                };
                if self.types.register_type(field_type) != Some(info.register_type.clone()) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "class static field type does not match its global slot",
                    ));
                }
                let dst = self.allocate(info.register_type.clone(), path)?;
                self.instructions.push(Instruction::LoadState {
                    dst,
                    state: info.id,
                });
                Ok((dst, info.register_type.clone()))
            }
            // ABI 11: `.trimmed` is sugar for the `trim()` String method.
            MemberKind::StringTrimmed => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                if base_ty != RegisterType::String || *field_type != Type::String {
                    return Err(unsupported(
                        path,
                        "member access",
                        "`.trimmed` requires a String value in the portable subset",
                    ));
                }
                let dst = self.allocate(RegisterType::String, path)?;
                self.instructions
                    .push(Instruction::StringTrim { dst, src: base_reg });
                Ok((dst, RegisterType::String))
            }
            // ABI 12: RegexMatch/Range plugin fields ride synthetic
            // record descriptors; read by descriptor field name.
            // Optional bases (`m?.value`) guard/unwrap/rewrap like
            // struct-field optional chains.
            MemberKind::PluginField(field_name) => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                if base_ty == RegisterType::I64
                    && let Some(namespace) = expr_plugin_namespace(base)
                {
                    let op = format!("get-{field_name}");
                    let descriptor = plugin_capability_descriptor(&namespace, &op, 1, path)?;
                    let result_ty = self.types.register_type(field_type).ok_or_else(|| {
                        unsupported(path, "member access", "plugin field type is outside the portable subset")
                    })?;
                    let dst = self.allocate(result_ty.clone(), path)?;
                    self.instructions.push(Instruction::CallHost {
                        dst: Some(dst),
                        capability: descriptor.id,
                        args: vec![base_reg],
                    });
                    return Ok((dst, result_ty));
                }
                // Normalize optional bases: guard + unwrap here; the
                // nil jump is patched to the MakeOptional(None) tail.
                let (type_id, read_reg, nil_jump): (u32, Register, Option<usize>) = match &base_ty {
                    RegisterType::ValueType(type_id) => (*type_id, base_reg, None),
                    RegisterType::Optional(inner) => {
                        let RegisterType::ValueType(type_id) = &**inner else {
                            return Err(unsupported(
                                path,
                                "member access",
                                &format!("member `{name}` is outside the portable subset"),
                            ));
                        };
                        let inner_ty = RegisterType::ValueType(*type_id);
                        let is_some = self.allocate(RegisterType::Bool, path)?;
                        self.instructions.push(Instruction::OptionalIsSome {
                            dst: is_some,
                            src: base_reg,
                        });
                        let false_reg = self.allocate(RegisterType::Bool, path)?;
                        let false_index =
                            push_constant(self.constants, Constant::Bool(false), path)?;
                        self.instructions.push(Instruction::Const {
                            dst: false_reg,
                            value: false_index,
                        });
                        let is_none = self.allocate(RegisterType::Bool, path)?;
                        self.instructions.push(Instruction::Equal {
                            dst: is_none,
                            lhs: is_some,
                            rhs: false_reg,
                        });
                        let nil_jump = self.instructions.len();
                        self.instructions.push(Instruction::JumpIf {
                            condition: is_none,
                            target: 0,
                        });
                        let inner_reg = self.allocate(inner_ty, path)?;
                        self.instructions.push(Instruction::UnwrapOptional {
                            dst: inner_reg,
                            src: base_reg,
                        });
                        (*type_id, inner_reg, Some(nil_jump))
                    }
                    _ => {
                        return Err(unsupported(
                            path,
                            "member access",
                            &format!("member `{name}` is outside the portable subset"),
                        ));
                    }
                };
                let declared = self
                    .types
                    .descriptors
                    .iter()
                    .find(|descriptor| descriptor.id == type_id)
                    .and_then(|descriptor| match &descriptor.kind {
                        TypeKind::Record(fields) => Some(fields.clone()),
                        _ => None,
                    });
                let Some(declared) = declared else {
                    return Err(unsupported(
                        path,
                        "member access",
                        &format!("member `{name}` is outside the portable subset"),
                    ));
                };
                let Some((position, declared_field)) = declared
                    .iter()
                    .enumerate()
                    .find(|(_, field)| &field.name == field_name)
                else {
                    return Err(unsupported(
                        path,
                        "member access",
                        &format!("member `{name}` is outside the portable subset"),
                    ));
                };
                let field_ty = descriptor_id_to_register_type(
                    declared_field.type_id,
                    &self.types.descriptors,
                    0,
                )
                .ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "field type is outside the portable subset",
                    )
                })?;
                let declared_register = self.types.register_type(field_type);
                if declared_register.as_ref() != Some(&field_ty)
                    && declared_register != Some(RegisterType::Optional(Box::new(field_ty.clone())))
                {
                    return Err(unsupported(
                        path,
                        "member access",
                        "field type does not match its declaration",
                    ));
                }
                let field_index = u16::try_from(position).map_err(|_| {
                    unsupported(path, "member access", "field index limit exceeded")
                })?;
                let dst = self.allocate(field_ty.clone(), path)?;
                self.instructions.push(Instruction::GetField {
                    dst,
                    record: read_reg,
                    field: field_index,
                });
                if let Some(nil_jump) = nil_jump {
                    let result_ty = RegisterType::Optional(Box::new(field_ty));
                    let result = self.allocate(result_ty.clone(), path)?;
                    self.instructions.push(Instruction::MakeOptional {
                        dst: result,
                        src: Some(dst),
                    });
                    let end_jump = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    let nil_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(nil_jump, nil_target, path)?;
                    self.instructions.push(Instruction::MakeOptional {
                        dst: result,
                        src: None,
                    });
                    let end_target = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump(end_jump, end_target, path)?;
                    Ok((result, result_ty))
                } else {
                    Ok((dst, field_ty))
                }
            }
            MemberKind::CollectionCount => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                if !matches!(base_ty, RegisterType::List(_)) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "`.count` requires a list value in the portable subset",
                    ));
                }
                if self.types.register_type(field_type) != Some(RegisterType::I32) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "`.count` must have Int32 type in the portable subset",
                    ));
                }
                let dst = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst,
                    list: base_reg,
                });
                Ok((dst, RegisterType::I32))
            }
            MemberKind::CollectionIsEmpty => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                if !matches!(base_ty, RegisterType::List(_)) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "`.isEmpty` requires a list value in the portable subset",
                    ));
                }
                let len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst: len,
                    list: base_reg,
                });
                let zero = self.allocate(RegisterType::I32, path)?;
                let zero_index = push_constant(self.constants, Constant::I32(0), path)?;
                self.instructions.push(Instruction::Const {
                    dst: zero,
                    value: zero_index,
                });
                let dst = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst,
                    lhs: len,
                    rhs: zero,
                });
                Ok((dst, RegisterType::Bool))
            }
            MemberKind::TupleIndex(position) => {
                // ABI 8/9: `Pair.first`/`second` read fields 0/1 of the
                // synthetic pair record; `Triple.third` reads field 2
                // of the synthetic triple record.
                let field_index = match position {
                    nexa_ir::TuplePosition::First => 0u16,
                    nexa_ir::TuplePosition::Second => 1u16,
                    nexa_ir::TuplePosition::Third => 2u16,
                };
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                let RegisterType::ValueType(type_id) = &base_ty else {
                    return Err(unsupported(
                        path,
                        "member access",
                        "tuple access requires a pair or triple value",
                    ));
                };
                let fields = self.types.record_field_types(*type_id).ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "tuple access requires a pair or triple value",
                    )
                })?;
                let field_ty = fields.get(field_index as usize).cloned().ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "tuple access requires a pair or triple value",
                    )
                })?;
                if self.types.register_type(field_type).as_ref() != Some(&field_ty) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "tuple element type does not match the declared field",
                    ));
                }
                let dst = self.allocate(field_ty.clone(), path)?;
                self.instructions.push(Instruction::GetField {
                    dst,
                    record: base_reg,
                    field: field_index,
                });
                Ok((dst, field_ty))
            }
            MemberKind::ResultIsSuccess => {
                // ABI 9: variant 0 (`Ok`) is success on the synthetic
                // result enum.
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                if !matches!(base_ty, RegisterType::ValueType(_)) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "`.isSuccess` requires a Result value",
                    ));
                }
                if self.types.register_type(field_type) != Some(RegisterType::Bool) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "`.isSuccess` must have Bool type",
                    ));
                }
                let variant = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::GetEnumVariant {
                    dst: variant,
                    source: base_reg,
                });
                let zero = self.const_i32(0, path)?;
                let dst = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst,
                    lhs: variant,
                    rhs: zero,
                });
                Ok((dst, RegisterType::Bool))
            }
            MemberKind::ResultValue | MemberKind::ResultError => {
                // ABI 10: `.value`/`.error` deliver the matching
                // variant's payload as an optional (nil on the other
                // variant), guarded so the payload read never traps.
                let (want_variant, label) = if matches!(kind, MemberKind::ResultValue) {
                    (0u32, "value")
                } else {
                    (1u32, "error")
                };
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                let RegisterType::ValueType(_) = &base_ty else {
                    return Err(unsupported(
                        path,
                        "member access",
                        &format!("Result `.{label}` requires a Result value"),
                    ));
                };
                let Type::Optional(inner_ty) = field_type else {
                    return Err(unsupported(
                        path,
                        "member access",
                        &format!("Result `.{label}` must have an optional field type"),
                    ));
                };
                let inner_reg_ty = self.types.register_type(inner_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "member access",
                        "field type is outside the portable subset",
                    )
                })?;
                let result_ty = RegisterType::Optional(Box::new(inner_reg_ty.clone()));
                let dst = self.allocate(result_ty.clone(), path)?;
                let variant = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::GetEnumVariant {
                    dst: variant,
                    source: base_reg,
                });
                let wanted = self.const_i32(want_variant as i32, path)?;
                let is_wanted = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_wanted,
                    lhs: variant,
                    rhs: wanted,
                });
                let false_reg = self.allocate(RegisterType::Bool, path)?;
                let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: false_reg,
                    value: false_index,
                });
                let is_other = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_other,
                    lhs: is_wanted,
                    rhs: false_reg,
                });
                let nil_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_other,
                    target: 0,
                });
                let payload = self.allocate(inner_reg_ty.clone(), path)?;
                self.instructions.push(Instruction::GetEnumPayload {
                    dst: payload,
                    source: base_reg,
                    variant: want_variant,
                });
                self.instructions.push(Instruction::MakeOptional {
                    dst,
                    src: Some(payload),
                });
                let end_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let nil_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(nil_jump, nil_target, path)?;
                self.instructions
                    .push(Instruction::MakeOptional { dst, src: None });
                let end_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(end_jump, end_target, path)?;
                Ok((dst, result_ty))
            }
            MemberKind::NetworkStatusCode => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                let net_id = self.types.network_response_descriptor();
                if base_ty != RegisterType::ValueType(net_id) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "`.statusCode` requires a NetworkResponse value",
                    ));
                }
                let dst = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::GetField {
                    dst,
                    record: base_reg,
                    field: 0,
                });
                Ok((dst, RegisterType::I32))
            }
            MemberKind::NetworkBody => {
                let (base_reg, base_ty) = self.lower_expr(base, path)?;
                let net_id = self.types.network_response_descriptor();
                if base_ty != RegisterType::ValueType(net_id) {
                    return Err(unsupported(
                        path,
                        "member access",
                        "`.body` requires a NetworkResponse value",
                    ));
                }
                let dst = self.allocate(RegisterType::String, path)?;
                self.instructions.push(Instruction::GetField {
                    dst,
                    record: base_reg,
                    field: 1,
                });
                Ok((dst, RegisterType::String))
            }
            MemberKind::SignalValue => self.lower_expr(base, path),
        }
    }

    #[allow(clippy::type_complexity)]
    fn lower_selection(
        &mut self,
        value: &Expr,
        cases: &[nexa_ir::SelectionCase],
        else_value: Option<&Expr>,
        value_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let expected = self.types.register_type(value_type).ok_or_else(|| {
            unsupported(
                path,
                "selection",
                "selection result type is outside the portable subset",
            )
        })?;
        let (selector, selector_ty) = self.lower_expr(value, path)?;
        let dst = self.allocate(expected.clone(), path)?;
        // Without an else, only an exhaustive enum dispatch is portable: the
        // final case then becomes the unconditional default, which is sound
        // exactly when the cases are distinct enum tags covering every
        // variant of the selector's enum.
        let exhaustive_default =
            else_value.is_none() && selection_is_exhaustive_enum(&selector_ty, cases, self.types);
        if else_value.is_none() && !exhaustive_default {
            return Err(unsupported(
                path,
                "selection",
                "portable selection requires an else value or exhaustive enum cases",
            ));
        }
        let compared = if exhaustive_default {
            &cases[..cases.len().saturating_sub(1)]
        } else {
            cases
        };
        // Payload-bearing enum patterns dispatch on the variant tag
        // (GetEnumVariant); the payload is extracted inside the matched
        // branch (GetEnumPayload) when the case binds it. Payload-value
        // patterns keep exact equality (variant + payload) semantics.
        let mut tag_register: Option<Register> = None;
        let mut case_branches: Vec<(usize, &Expr, Option<(String, u32, Type)>)> =
            Vec::with_capacity(compared.len());
        for case in compared {
            match selection_dispatch(self.types, &selector_ty, case, path)? {
                SelectionDispatch::Equal(value) => {
                    let (case_reg, case_ty) = self.lower_expr(value, path)?;
                    if case_ty != selector_ty {
                        return Err(unsupported(
                            path,
                            "selection",
                            "case value type does not match the selector",
                        ));
                    }
                    let flag = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(Instruction::Equal {
                        dst: flag,
                        lhs: selector,
                        rhs: case_reg,
                    });
                    let at = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: flag,
                        target: 0,
                    });
                    case_branches.push((at, &case.result, None));
                    continue;
                }
                SelectionDispatch::Tag {
                    variant,
                    extraction,
                } => {
                    let tag = match tag_register {
                        Some(tag) => tag,
                        None => {
                            let tag = self.allocate(RegisterType::I32, path)?;
                            self.instructions.push(Instruction::GetEnumVariant {
                                dst: tag,
                                source: selector,
                            });
                            tag_register = Some(tag);
                            tag
                        }
                    };
                    let variant_reg = self.allocate(RegisterType::I32, path)?;
                    let variant_index =
                        push_constant(self.constants, Constant::I32(variant as i32), path)?;
                    self.instructions.push(Instruction::Const {
                        dst: variant_reg,
                        value: variant_index,
                    });
                    let flag = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(Instruction::Equal {
                        dst: flag,
                        lhs: tag,
                        rhs: variant_reg,
                    });
                    let at = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf {
                        condition: flag,
                        target: 0,
                    });
                    let extraction =
                        extraction.map(|(binding, payload_ty)| (binding, variant, payload_ty));
                    case_branches.push((at, &case.result, extraction));
                    continue;
                }
            };
        }
        // Default path: the else value, or the final exhaustive enum case.
        // In the exhaustive case the fallthrough guarantees the final
        // variant, so a binding payload extraction is sound there too.
        let default_extraction = if exhaustive_default {
            match selection_dispatch(self.types, &selector_ty, &cases[cases.len() - 1], path)? {
                SelectionDispatch::Tag {
                    variant,
                    extraction,
                } => extraction.map(|(binding, payload_ty)| (binding, variant, payload_ty)),
                SelectionDispatch::Equal(_) => None,
            }
        } else {
            None
        };
        let default_expr = match else_value {
            Some(expr) => expr,
            None => &cases[cases.len() - 1].result,
        };
        let (default_reg, default_ty) =
            if let Some((binding, variant, payload_ty)) = &default_extraction {
                let payload_reg_ty = self.types.register_type(payload_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "selection",
                        "enum payload type is outside the portable subset",
                    )
                })?;
                let payload_reg = self.allocate(payload_reg_ty.clone(), path)?;
                self.instructions.push(Instruction::GetEnumPayload {
                    dst: payload_reg,
                    source: selector,
                    variant: *variant,
                });
                self.scopes.push(BTreeMap::new());
                let bound = self.bind_local(binding, payload_reg, payload_reg_ty, path);
                let lowered = bound.and_then(|()| self.lower_expr(default_expr, path));
                self.scopes.pop();
                lowered?
            } else {
                self.lower_expr(default_expr, path)?
            };
        if default_ty != expected {
            return Err(unsupported(
                path,
                "selection",
                "default value type does not match the selection result",
            ));
        }
        self.instructions.push(Instruction::Move {
            dst,
            src: default_reg,
        });
        let mut end_jumps = vec![self.instructions.len()];
        self.instructions.push(Instruction::Jump { target: 0 });
        let branch_count = case_branches.len();
        for (index, (at, result, extraction)) in case_branches.into_iter().enumerate() {
            let target = instruction_target(self.instructions.len(), path)?;
            self.patch_jump_if(at, target, path)?;
            let (result_reg, result_ty) = if let Some((binding, variant, payload_ty)) = &extraction
            {
                let payload_reg_ty = self.types.register_type(payload_ty).ok_or_else(|| {
                    unsupported(
                        path,
                        "selection",
                        "enum payload type is outside the portable subset",
                    )
                })?;
                let payload_reg = self.allocate(payload_reg_ty.clone(), path)?;
                self.instructions.push(Instruction::GetEnumPayload {
                    dst: payload_reg,
                    source: selector,
                    variant: *variant,
                });
                self.scopes.push(BTreeMap::new());
                let bound = self.bind_local(binding, payload_reg, payload_reg_ty, path);
                let lowered = bound.and_then(|()| self.lower_expr(result, path));
                self.scopes.pop();
                lowered?
            } else {
                self.lower_expr(result, path)?
            };
            if result_ty != expected {
                return Err(unsupported(
                    path,
                    "selection",
                    "case result type does not match the selection result",
                ));
            }
            self.instructions.push(Instruction::Move {
                dst,
                src: result_reg,
            });
            if index + 1 < branch_count {
                end_jumps.push(self.instructions.len());
                self.instructions.push(Instruction::Jump { target: 0 });
            }
        }
        let end_target = instruction_target(self.instructions.len(), path)?;
        for at in end_jumps {
            self.patch_jump(at, end_target, path)?;
        }
        Ok((dst, expected))
    }

    fn lower_binary(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        match op {
            BinaryOp::And => {
                let (lhs, lhs_ty) = self.lower_expr(left, path)?;
                if lhs_ty != RegisterType::Bool {
                    return Err(unsupported(
                        path,
                        "logical and",
                        "left operand must have Bool type",
                    ));
                }
                let dst = self.allocate(RegisterType::Bool, path)?;
                let (false_reg, _) =
                    self.emit_constant(Constant::Bool(false), RegisterType::Bool)?;
                self.instructions.push(Instruction::Move {
                    dst,
                    src: false_reg,
                });
                let rhs_branch = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: lhs,
                    target: 0,
                });
                let end_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let rhs_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(rhs_branch, rhs_target, path)?;
                let (rhs, rhs_ty) = self.lower_expr(right, path)?;
                if rhs_ty != RegisterType::Bool {
                    return Err(unsupported(
                        path,
                        "logical and",
                        "right operand must have Bool type",
                    ));
                }
                self.instructions.push(Instruction::Move { dst, src: rhs });
                let end_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(end_jump, end_target, path)?;
                Ok((dst, RegisterType::Bool))
            }
            BinaryOp::Or => {
                let (lhs, lhs_ty) = self.lower_expr(left, path)?;
                if lhs_ty != RegisterType::Bool {
                    return Err(unsupported(
                        path,
                        "logical or",
                        "left operand must have Bool type",
                    ));
                }
                let dst = self.allocate(RegisterType::Bool, path)?;
                let (true_reg, _) = self.emit_constant(Constant::Bool(true), RegisterType::Bool)?;
                self.instructions
                    .push(Instruction::Move { dst, src: true_reg });
                let end_branch = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: lhs,
                    target: 0,
                });
                let (rhs, rhs_ty) = self.lower_expr(right, path)?;
                if rhs_ty != RegisterType::Bool {
                    return Err(unsupported(
                        path,
                        "logical or",
                        "right operand must have Bool type",
                    ));
                }
                self.instructions.push(Instruction::Move { dst, src: rhs });
                let end_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(end_branch, end_target, path)?;
                Ok((dst, RegisterType::Bool))
            }
            BinaryOp::Equal | BinaryOp::NotEqual => {
                let (lhs, lhs_ty) = self.lower_expr(left, path)?;
                let (rhs, rhs_ty) = self.lower_expr(right, path)?;
                if lhs_ty != rhs_ty {
                    return Err(unsupported(path, "equality", "operand types do not match"));
                }
                let equal = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: equal,
                    lhs,
                    rhs,
                });
                if op == BinaryOp::Equal {
                    return Ok((equal, RegisterType::Bool));
                }
                let (false_reg, _) =
                    self.emit_constant(Constant::Bool(false), RegisterType::Bool)?;
                let dst = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst,
                    lhs: equal,
                    rhs: false_reg,
                });
                Ok((dst, RegisterType::Bool))
            }
            BinaryOp::Less | BinaryOp::LessEqual | BinaryOp::Greater | BinaryOp::GreaterEqual => {
                let (lhs, lhs_ty) = self.lower_expr(left, path)?;
                let (rhs, rhs_ty) = self.lower_expr(right, path)?;
                let orderable = matches!(
                    lhs_ty,
                    RegisterType::I32
                        | RegisterType::I64
                        | RegisterType::F64
                        | RegisterType::String
                );
                if lhs_ty != rhs_ty || !orderable {
                    return Err(unsupported(
                        path,
                        "ordered comparison",
                        "operands must share one orderable type (Int32, Int64, Float64, or String)",
                    ));
                }
                let dst = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(match op {
                    BinaryOp::Less => Instruction::Less { dst, lhs, rhs },
                    BinaryOp::LessEqual => Instruction::LessEqual { dst, lhs, rhs },
                    BinaryOp::Greater => Instruction::Greater { dst, lhs, rhs },
                    _ => Instruction::GreaterEqual { dst, lhs, rhs },
                });
                Ok((dst, RegisterType::Bool))
            }
            BinaryOp::Contains => Err(unsupported(
                path,
                "membership operator",
                "the infix membership form has no portable mapping; use list `contains` membership (`Expr::Contains`), which lowers to a bounded scan",
            )),
        }
    }

    fn lower_interpolation(
        &mut self,
        parts: &[InterpolatedPart],
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let (mut acc, _) =
            self.emit_constant(Constant::String(String::new()), RegisterType::String)?;
        for part in parts {
            let part_reg = match part {
                InterpolatedPart::Literal(text) => {
                    self.emit_constant(Constant::String(text.clone()), RegisterType::String)?
                        .0
                }
                InterpolatedPart::Value(expr) => {
                    let (register, ty) = self.lower_expr(expr, path)?;
                    // ABI 11: scalar display conversions (opcodes
                    // 67..=70, 85) render interpolated Bool/Int32/
                    // Int64/Float64/UInt64 values exactly like AOT
                    // string interpolation of the same value. UInt64
                    // shares the I64 register, so its IR type is
                    // recovered best-effort from typed IR nodes.
                    match ty {
                        RegisterType::String => register,
                        RegisterType::Bool
                        | RegisterType::I32
                        | RegisterType::I64
                        | RegisterType::F64 => {
                            let dst = self.allocate(RegisterType::String, path)?;
                            self.instructions.push(match ty {
                                RegisterType::Bool => {
                                    Instruction::DisplayBool { dst, src: register }
                                }
                                RegisterType::I32 => Instruction::DisplayI32 { dst, src: register },
                                RegisterType::I64
                                    if interpolated_numeric_type(expr)
                                        == Some(NumericType::UInt64) =>
                                {
                                    Instruction::DisplayU64 { dst, src: register }
                                }
                                RegisterType::I64 => Instruction::DisplayI64 { dst, src: register },
                                _ => Instruction::DisplayF64 { dst, src: register },
                            });
                            dst
                        }
                        RegisterType::ValueType(type_id) => {
                            // ABI 11: payload-less enum display is the
                            // variant name (String-backed Swift enums
                            // and Kotlin enum toString agree).
                            let payload_less_enum = self
                                .types
                                .descriptors
                                .iter()
                                .find(|descriptor| descriptor.id == type_id)
                                .is_some_and(|descriptor| {
                                    matches!(&descriptor.kind, TypeKind::Enum(variants) if variants.iter().all(|variant| variant.payload_type.is_none()))
                                });
                            if !payload_less_enum {
                                return Err(unsupported(
                                    path,
                                    "interpolated value",
                                    "portable interpolation values must have String, Bool, Int32, Int64, Float64, or payload-less enum type",
                                ));
                            }
                            let dst = self.allocate(RegisterType::String, path)?;
                            self.instructions
                                .push(Instruction::DisplayEnum { dst, src: register });
                            dst
                        }
                        _ => {
                            return Err(unsupported(
                                path,
                                "interpolated value",
                                "portable interpolation values must have String, Bool, Int32, Int64, Float64, or payload-less enum type",
                            ));
                        }
                    }
                }
            };
            let dst = self.allocate(RegisterType::String, path)?;
            self.instructions.push(Instruction::ConcatString {
                dst,
                lhs: acc,
                rhs: part_reg,
            });
            acc = dst;
        }
        Ok((acc, RegisterType::String))
    }

    fn lower_contains(
        &mut self,
        value: &Expr,
        collection: &Expr,
        collection_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        if matches!(collection_type, Type::String) {
            let (src, src_ty) = self.lower_expr(collection, path)?;
            let (needle, needle_ty) = self.lower_expr(value, path)?;
            if src_ty != RegisterType::String || needle_ty != RegisterType::String {
                return Err(unsupported(
                    path,
                    "contains membership",
                    "String `contains` requires String operands",
                ));
            }
            let dst = self.allocate(RegisterType::Bool, path)?;
            self.instructions
                .push(Instruction::StringContains { dst, src, needle });
            return Ok((dst, RegisterType::Bool));
        }
        // ABI 8: map membership scans pair keys.
        if matches!(collection_type, Type::Map(_, _)) {
            let (list, list_ty) = self.lower_expr(collection, path)?;
            let RegisterType::List(element) = &list_ty else {
                return Err(unsupported(
                    path,
                    "contains membership",
                    "map membership requires a portable map value",
                ));
            };
            let RegisterType::ValueType(pair_id) = **element else {
                return Err(unsupported(
                    path,
                    "contains membership",
                    "map membership requires a portable map value",
                ));
            };
            let (key_ty, _) = self.types.pair_field_types(pair_id).ok_or_else(|| {
                unsupported(
                    path,
                    "contains membership",
                    "map pair descriptor is malformed",
                )
            })?;
            let (needle, needle_ty) = self.lower_expr(value, path)?;
            if needle_ty != key_ty {
                return Err(unsupported(
                    path,
                    "contains membership",
                    "value type does not match the map key type",
                ));
            }
            let dst = self.lower_pair_key_contains(list, pair_id, needle, key_ty, path)?;
            return Ok((dst, RegisterType::Bool));
        }
        let expected_element = self.types.register_type(collection_type).and_then(|ty| {
            if let RegisterType::List(element) = ty {
                Some((*element).clone())
            } else {
                None
            }
        });
        let Some(element_ty) = expected_element else {
            return Err(unsupported(
                path,
                "contains membership",
                "portable contains membership reads list/set values (maps scan pair keys); String membership has no portable mapping",
            ));
        };
        let (list, list_ty) = self.lower_expr(collection, path)?;
        if list_ty != RegisterType::List(Box::new(element_ty.clone())) {
            return Err(unsupported(
                path,
                "contains membership",
                "collection type does not match the declared list type",
            ));
        }
        let (needle, needle_ty) = self.lower_expr(value, path)?;
        if needle_ty != element_ty {
            return Err(unsupported(
                path,
                "contains membership",
                "value type does not match the list element type",
            ));
        }
        let dst = self.allocate(RegisterType::Bool, path)?;
        let (false_reg, _) = self.emit_constant(Constant::Bool(false), RegisterType::Bool)?;
        self.instructions.push(Instruction::Move {
            dst,
            src: false_reg,
        });
        let index = self.allocate(RegisterType::I32, path)?;
        let zero = push_constant(self.constants, Constant::I32(0), path)?;
        self.instructions.push(Instruction::Const {
            dst: index,
            value: zero,
        });
        let one = self.allocate(RegisterType::I32, path)?;
        let one_index = push_constant(self.constants, Constant::I32(1), path)?;
        self.instructions.push(Instruction::Const {
            dst: one,
            value: one_index,
        });
        let len = self.allocate(RegisterType::I32, path)?;
        self.instructions
            .push(Instruction::ListLen { dst: len, list });
        let loop_head = instruction_target(self.instructions.len(), path)?;
        let at_end = self.allocate(RegisterType::Bool, path)?;
        self.instructions.push(Instruction::Equal {
            dst: at_end,
            lhs: index,
            rhs: len,
        });
        let exit_branch = self.instructions.len();
        self.instructions.push(Instruction::JumpIf {
            condition: at_end,
            target: 0,
        });
        let item = self.allocate(element_ty, path)?;
        self.instructions.push(Instruction::ListGet {
            dst: item,
            list,
            index,
        });
        let hit = self.allocate(RegisterType::Bool, path)?;
        self.instructions.push(Instruction::Equal {
            dst: hit,
            lhs: item,
            rhs: needle,
        });
        let found_branch = self.instructions.len();
        self.instructions.push(Instruction::JumpIf {
            condition: hit,
            target: 0,
        });
        self.instructions.push(Instruction::AddI32 {
            dst: index,
            lhs: index,
            rhs: one,
        });
        self.instructions
            .push(Instruction::Jump { target: loop_head });
        let found_target = instruction_target(self.instructions.len(), path)?;
        self.patch_jump_if(found_branch, found_target, path)?;
        let (true_reg, _) = self.emit_constant(Constant::Bool(true), RegisterType::Bool)?;
        self.instructions
            .push(Instruction::Move { dst, src: true_reg });
        let end_target = instruction_target(self.instructions.len(), path)?;
        self.patch_jump_if(exit_branch, end_target, path)?;
        Ok((dst, RegisterType::Bool))
    }

    /// Scan a pair-record list for `key`, writing the Bool result to a
    /// fresh register (shared by map `contains` membership).
    fn lower_pair_key_contains(
        &mut self,
        list: Register,
        pair_id: u32,
        key: Register,
        key_ty: RegisterType,
        path: &str,
    ) -> Result<Register, PortableCompileError> {
        let dst = self.allocate(RegisterType::Bool, path)?;
        let (false_reg, _) = self.emit_constant(Constant::Bool(false), RegisterType::Bool)?;
        self.instructions.push(Instruction::Move {
            dst,
            src: false_reg,
        });
        let index = self.allocate(RegisterType::I32, path)?;
        let zero = push_constant(self.constants, Constant::I32(0), path)?;
        self.instructions.push(Instruction::Const {
            dst: index,
            value: zero,
        });
        let one = self.allocate(RegisterType::I32, path)?;
        let one_index = push_constant(self.constants, Constant::I32(1), path)?;
        self.instructions.push(Instruction::Const {
            dst: one,
            value: one_index,
        });
        let len = self.allocate(RegisterType::I32, path)?;
        self.instructions
            .push(Instruction::ListLen { dst: len, list });
        let loop_head = instruction_target(self.instructions.len(), path)?;
        let at_end = self.allocate(RegisterType::Bool, path)?;
        self.instructions.push(Instruction::Equal {
            dst: at_end,
            lhs: index,
            rhs: len,
        });
        let exit_branch = self.instructions.len();
        self.instructions.push(Instruction::JumpIf {
            condition: at_end,
            target: 0,
        });
        let pair = self.allocate(RegisterType::ValueType(pair_id), path)?;
        self.instructions.push(Instruction::ListGet {
            dst: pair,
            list,
            index,
        });
        let entry_key = self.allocate(key_ty, path)?;
        self.instructions.push(Instruction::GetField {
            dst: entry_key,
            record: pair,
            field: 0,
        });
        let hit = self.allocate(RegisterType::Bool, path)?;
        self.instructions.push(Instruction::Equal {
            dst: hit,
            lhs: entry_key,
            rhs: key,
        });
        let found_branch = self.instructions.len();
        self.instructions.push(Instruction::JumpIf {
            condition: hit,
            target: 0,
        });
        self.instructions.push(Instruction::AddI32 {
            dst: index,
            lhs: index,
            rhs: one,
        });
        self.instructions
            .push(Instruction::Jump { target: loop_head });
        let found_target = instruction_target(self.instructions.len(), path)?;
        self.patch_jump_if(found_branch, found_target, path)?;
        let (true_reg, _) = self.emit_constant(Constant::Bool(true), RegisterType::Bool)?;
        self.instructions
            .push(Instruction::Move { dst, src: true_reg });
        let end_target = instruction_target(self.instructions.len(), path)?;
        self.patch_jump_if(exit_branch, end_target, path)?;
        Ok(dst)
    }

    // ---- ABI 9 collection transforms/utilities -------------------------
    //
    // Closure scheme (the one consistent scheme for this ABI): a
    // `CollectionTransform` closure is never a first-class value. The
    // compiler inlines the closure body exactly once inside a
    // generated loop, binding the closure parameter(s) to
    // loop-element registers in a fresh lexical scope. Captures of
    // enclosing locals and state therefore need no closure object:
    // the inlined body reads the same registers/state slots as the
    // enclosing code would. Result lists materialize through the
    // ABI 9 `ListAppend` opcode (46). Standalone `Expr::Closure`
    // values (stored or passed) remain a precise blocker.

    fn const_i32(&mut self, value: i32, path: &str) -> Result<Register, PortableCompileError> {
        let dst = self.allocate(RegisterType::I32, path)?;
        let index = push_constant(self.constants, Constant::I32(value), path)?;
        self.instructions
            .push(Instruction::Const { dst, value: index });
        Ok(dst)
    }

    fn empty_list(
        &mut self,
        element_ty: RegisterType,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let list_ty = RegisterType::List(Box::new(element_ty));
        self.types.ensure_list_descriptor(&list_ty);
        let dst = self.allocate(list_ty.clone(), path)?;
        self.instructions.push(Instruction::MakeList {
            dst,
            items: Vec::new(),
        });
        Ok((dst, list_ty))
    }

    /// Lower `body` once against scratch state to learn its register
    /// type, then roll back every emitted instruction/register/
    /// constant so the real lowering inside the loop is the only one
    /// that survives. `bindings` are (name, register, type) triples
    /// for the closure parameters.
    fn probe_expr_register_type(
        &mut self,
        body: &Expr,
        bindings: &[(String, Register, RegisterType)],
        path: &str,
    ) -> Result<RegisterType, PortableCompileError> {
        let saved_instructions = self.instructions.len();
        let saved_registers = self.registers.len();
        let saved_constants = self.constants.len();
        self.scopes.push(BTreeMap::new());
        for (name, register, ty) in bindings {
            let _ = self.bind_local(name, *register, ty.clone(), path);
        }
        let result = self.lower_expr(body, path);
        self.scopes.pop();
        self.instructions.truncate(saved_instructions);
        self.registers.truncate(saved_registers);
        self.constants.truncate(saved_constants);
        result.map(|(_, ty)| ty)
    }

    /// Emit the shared list-loop header: `len = ListLen(list)`,
    /// `index = 0`, then the exit test. Returns
    /// `(index, len, loop_head)`; the caller patches the returned
    /// exit-jump instruction index to the loop end.
    fn emit_list_loop_header(
        &mut self,
        list: Register,
        path: &str,
    ) -> Result<(Register, Register, usize, usize), PortableCompileError> {
        let index = self.allocate(RegisterType::I32, path)?;
        let zero = self.const_i32(0, path)?;
        self.instructions.push(Instruction::Move {
            dst: index,
            src: zero,
        });
        let len = self.allocate(RegisterType::I32, path)?;
        self.instructions
            .push(Instruction::ListLen { dst: len, list });
        let loop_head = self.instructions.len();
        let at_end = self.allocate(RegisterType::Bool, path)?;
        self.instructions.push(Instruction::Equal {
            dst: at_end,
            lhs: len,
            rhs: index,
        });
        let exit_jump = self.instructions.len();
        self.instructions.push(Instruction::JumpIf {
            condition: at_end,
            target: 0,
        });
        Ok((index, len, loop_head, exit_jump))
    }

    fn emit_loop_step(
        &mut self,
        index: Register,
        one: Register,
        loop_head: usize,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        self.instructions.push(Instruction::AddI32 {
            dst: index,
            lhs: index,
            rhs: one,
        });
        let target = instruction_target(loop_head, path)?;
        self.instructions.push(Instruction::Jump { target });
        Ok(())
    }

    fn lower_list_operands(
        &mut self,
        collection: &Expr,
        path: &str,
        what: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let (register, ty) = self.lower_expr(collection, path)?;
        let RegisterType::List(element) = ty.clone() else {
            return Err(unsupported(
                path,
                what,
                "collection must resolve to a portable list value",
            ));
        };
        let _ = element;
        Ok((register, ty))
    }

    /// ABI 10: materialize the inline selector's key list over
    /// `collection_reg` (the Map loop shape with a probed key type),
    /// for the `SortList`/`GroupList` opcodes.
    #[allow(clippy::too_many_arguments)]
    fn lower_key_list(
        &mut self,
        collection_reg: Register,
        element_reg: Register,
        element_ty: &RegisterType,
        parameter: &str,
        body: &Expr,
        key_ty: RegisterType,
        one: Register,
        path: &str,
    ) -> Result<Register, PortableCompileError> {
        let (keys_reg, _keys_ty) = self.empty_list(key_ty.clone(), path)?;
        let (index, _len, loop_head, exit_jump) =
            self.emit_list_loop_header(collection_reg, path)?;
        self.instructions.push(Instruction::ListGet {
            dst: element_reg,
            list: collection_reg,
            index,
        });
        self.scopes.push(BTreeMap::new());
        self.bind_local(parameter, element_reg, element_ty.clone(), path)?;
        let lowered = self.lower_expr(body, path);
        self.scopes.pop();
        let (key_reg, key_reg_ty) = lowered?;
        if key_reg_ty != key_ty {
            return Err(unsupported(
                path,
                "collection transform",
                "closure body type does not match its declared result",
            ));
        }
        self.instructions.push(Instruction::ListAppend {
            dst: keys_reg,
            list: keys_reg,
            item: key_reg,
        });
        self.emit_loop_step(index, one, loop_head, path)?;
        let end = instruction_target(self.instructions.len(), path)?;
        self.patch_jump_if(exit_jump, end, path)?;
        Ok(keys_reg)
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_collection_transform(
        &mut self,
        operation: nexa_ir::CollectionTransform,
        collection: &Expr,
        initial: Option<&Expr>,
        closure: &Expr,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        use nexa_ir::CollectionTransform as Transform;
        let Expr::Closure { parameters, body } = closure else {
            return Err(unsupported(
                path,
                "collection transform",
                "collection transforms require an inline closure in the portable subset; closure-valued callbacks cannot be typed by the current IR (no function/closure type carries the callback signature), even though the VM executes ABI 10 closure values",
            ));
        };
        let (collection_reg, collection_ty) =
            self.lower_list_operands(collection, path, "collection transform")?;
        let RegisterType::List(element_ty) = collection_ty.clone() else {
            unreachable!("lower_list_operands guarantees a list type");
        };
        let element_ty = *element_ty;
        let element_reg = self.allocate(element_ty.clone(), path)?;
        let one = self.const_i32(1, path)?;
        match operation {
            Transform::Map | Transform::FlatMap => {
                let [parameter] = parameters.as_slice() else {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "map/flatMap closures must take exactly one parameter",
                    ));
                };
                let mapped_ty = self.probe_expr_register_type(
                    body,
                    &[(parameter.clone(), element_reg, element_ty.clone())],
                    path,
                )?;
                let (result_element_ty, flat_map_element_ty) = match operation {
                    Transform::Map => (mapped_ty.clone(), None),
                    _ => {
                        let RegisterType::List(inner) = mapped_ty.clone() else {
                            return Err(unsupported(
                                path,
                                "collection transform",
                                "flatMap closures must return a list value",
                            ));
                        };
                        ((*inner).clone(), Some((*inner).clone()))
                    }
                };
                let _ = flat_map_element_ty;
                let (result_reg, result_ty) = self.empty_list(result_element_ty.clone(), path)?;
                let (index, _len, loop_head, exit_jump) =
                    self.emit_list_loop_header(collection_reg, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: collection_reg,
                    index,
                });
                self.scopes.push(BTreeMap::new());
                self.bind_local(parameter, element_reg, element_ty.clone(), path)?;
                let lowered = self.lower_expr(body, path);
                self.scopes.pop();
                let (mapped_reg, mapped_rt) = lowered?;
                if mapped_rt != mapped_ty {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "closure body type does not match its declared result",
                    ));
                }
                if matches!(operation, Transform::Map) {
                    self.instructions.push(Instruction::ListAppend {
                        dst: result_reg,
                        list: result_reg,
                        item: mapped_reg,
                    });
                } else {
                    let inner_element = self.allocate(result_element_ty.clone(), path)?;
                    let (inner_index, _inner_len, inner_head, inner_exit) =
                        self.emit_list_loop_header(mapped_reg, path)?;
                    self.instructions.push(Instruction::ListGet {
                        dst: inner_element,
                        list: mapped_reg,
                        index: inner_index,
                    });
                    self.instructions.push(Instruction::ListAppend {
                        dst: result_reg,
                        list: result_reg,
                        item: inner_element,
                    });
                    self.emit_loop_step(inner_index, one, inner_head, path)?;
                    let inner_end = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(inner_exit, inner_end, path)?;
                }
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                Ok((result_reg, result_ty))
            }
            Transform::Filter => {
                let [parameter] = parameters.as_slice() else {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "filter closures must take exactly one parameter",
                    ));
                };
                let (result_reg, result_ty) = self.empty_list(element_ty.clone(), path)?;
                let (index, _len, loop_head, exit_jump) =
                    self.emit_list_loop_header(collection_reg, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: collection_reg,
                    index,
                });
                self.scopes.push(BTreeMap::new());
                self.bind_local(parameter, element_reg, element_ty.clone(), path)?;
                let lowered = self.lower_expr(body, path);
                self.scopes.pop();
                let (condition_reg, condition_ty) = lowered?;
                if condition_ty != RegisterType::Bool {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "filter closures must return Bool",
                    ));
                }
                let false_reg = self.allocate(RegisterType::Bool, path)?;
                let false_index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: false_reg,
                    value: false_index,
                });
                let is_false = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_false,
                    lhs: condition_reg,
                    rhs: false_reg,
                });
                let skip_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_false,
                    target: 0,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: element_reg,
                });
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(skip_jump, end, path)?;
                self.emit_loop_step(index, one, loop_head, path)?;
                let loop_end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, loop_end, path)?;
                Ok((result_reg, result_ty))
            }
            Transform::Reduce => {
                let [accumulator_parameter, value_parameter] = parameters.as_slice() else {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "reduce closures must take exactly two parameters",
                    ));
                };
                let Some(initial) = initial else {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "reduce requires an initial value",
                    ));
                };
                let (initial_reg, acc_ty) = self.lower_expr(initial, path)?;
                let acc_reg = self.allocate(acc_ty.clone(), path)?;
                self.instructions.push(Instruction::Move {
                    dst: acc_reg,
                    src: initial_reg,
                });
                let (index, _len, loop_head, exit_jump) =
                    self.emit_list_loop_header(collection_reg, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: collection_reg,
                    index,
                });
                self.scopes.push(BTreeMap::new());
                self.bind_local(accumulator_parameter, acc_reg, acc_ty.clone(), path)?;
                self.bind_local(value_parameter, element_reg, element_ty.clone(), path)?;
                let lowered = self.lower_expr(body, path);
                self.scopes.pop();
                let (body_reg, body_ty) = lowered?;
                if body_ty != acc_ty {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "reduce closure body type does not match the accumulator type",
                    ));
                }
                self.instructions.push(Instruction::Move {
                    dst: acc_reg,
                    src: body_reg,
                });
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                Ok((acc_reg, acc_ty))
            }
            // ABI 10: keys materialize inline, ordering lives in the
            // VM (`SortList` stable ascending; `GroupList` first-key-
            // seen), matching the oracle's semantics exactly.
            Transform::SortedBy => {
                let [parameter] = parameters.as_slice() else {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "sortedBy closures must take exactly one parameter",
                    ));
                };
                let key_ty = self.probe_expr_register_type(
                    body,
                    &[(parameter.clone(), element_reg, element_ty.clone())],
                    path,
                )?;
                if !matches!(
                    key_ty,
                    RegisterType::I32
                        | RegisterType::I64
                        | RegisterType::F64
                        | RegisterType::String
                ) {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "sortedBy keys must be String or numeric values",
                    ));
                }
                let keys_reg = self.lower_key_list(
                    collection_reg,
                    element_reg,
                    &element_ty,
                    parameter,
                    body,
                    key_ty,
                    one,
                    path,
                )?;
                let result_ty = RegisterType::List(Box::new(element_ty.clone()));
                let result_reg = self.allocate(result_ty.clone(), path)?;
                self.instructions.push(Instruction::SortList {
                    dst: result_reg,
                    list: collection_reg,
                    keys: keys_reg,
                });
                Ok((result_reg, result_ty))
            }
            Transform::GroupedBy => {
                let [parameter] = parameters.as_slice() else {
                    return Err(unsupported(
                        path,
                        "collection transform",
                        "groupedBy closures must take exactly one parameter",
                    ));
                };
                let key_ty = self.probe_expr_register_type(
                    body,
                    &[(parameter.clone(), element_reg, element_ty.clone())],
                    path,
                )?;
                let keys_reg = self.lower_key_list(
                    collection_reg,
                    element_reg,
                    &element_ty,
                    parameter,
                    body,
                    key_ty,
                    one,
                    path,
                )?;
                let result_ty =
                    RegisterType::List(Box::new(RegisterType::List(Box::new(element_ty))));
                self.types.ensure_list_descriptor(&result_ty);
                let result_reg = self.allocate(result_ty.clone(), path)?;
                self.instructions.push(Instruction::GroupList {
                    dst: result_reg,
                    list: collection_reg,
                    keys: keys_reg,
                });
                Ok((result_reg, result_ty))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rng_seed_info(&self, path: &str) -> Result<StateInfo, PortableCompileError> {
        self.states
            .get("__portable_rng_seed")
            .cloned()
            .ok_or_else(|| unsupported(path, "collection utility", "random seed slot is missing"))
    }

    fn load_rng_seed(
        &mut self,
        seed_info: &StateInfo,
        path: &str,
    ) -> Result<Register, PortableCompileError> {
        let register = self.allocate(RegisterType::I64, path)?;
        self.instructions.push(Instruction::LoadState {
            dst: register,
            state: seed_info.id,
        });
        Ok(register)
    }

    fn advance_rng_seed(
        &mut self,
        seed_info: &StateInfo,
        seed_reg: Register,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        let multiplier = self
            .emit_constant(Constant::I64(6364136223846793005), RegisterType::I64)?
            .0;
        let scaled = self.allocate(RegisterType::I64, path)?;
        self.instructions.push(Instruction::MulI64 {
            dst: scaled,
            lhs: seed_reg,
            rhs: multiplier,
        });
        let increment = self
            .emit_constant(Constant::I64(1442695040888963407), RegisterType::I64)?
            .0;
        let next = self.allocate(RegisterType::I64, path)?;
        self.instructions.push(Instruction::AddI64 {
            dst: next,
            lhs: scaled,
            rhs: increment,
        });
        self.instructions.push(Instruction::StoreState {
            state: seed_info.id,
            src: next,
        });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_collection_utility(
        &mut self,
        operation: nexa_ir::CollectionUtilityKind,
        collection: &Expr,
        start: Option<&Expr>,
        end: Option<&Expr>,
        inclusive: bool,
        element_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        use nexa_ir::CollectionUtilityKind as Utility;
        match operation {
            // ABI 10: first/last return Optional<elem> (nil when empty);
            // lowered in the main utility match below. ABI 12:
            // shuffled/random lower to deterministic LCG opcodes
            // driven by the hidden RNG seed slot (also below).
            Utility::First | Utility::Last => {}
            _ => {}
        }
        let (collection_reg, collection_ty) =
            self.lower_list_operands(collection, path, "collection utility")?;
        let RegisterType::List(element_ty) = collection_ty.clone() else {
            unreachable!("lower_list_operands guarantees a list type");
        };
        let element_ty = *element_ty;
        if self.types.register_type(element_type).as_ref() != Some(&element_ty) {
            return Err(unsupported(
                path,
                "collection utility",
                "utility element type does not match the collection type",
            ));
        }
        let element_reg = self.allocate(element_ty.clone(), path)?;
        let one = self.const_i32(1, path)?;
        match operation {
            Utility::Shuffled => {
                let seed_info = self.rng_seed_info(path)?;
                let seed_reg = self.load_rng_seed(&seed_info, path)?;
                let dst = self.allocate(collection_ty.clone(), path)?;
                self.instructions.push(Instruction::ShuffleList {
                    dst,
                    list: collection_reg,
                    seed: seed_reg,
                });
                self.advance_rng_seed(&seed_info, seed_reg, path)?;
                Ok((dst, collection_ty.clone()))
            }
            Utility::Random => {
                let seed_info = self.rng_seed_info(path)?;
                let seed_reg = self.load_rng_seed(&seed_info, path)?;
                let dst_ty = RegisterType::Optional(Box::new(element_ty.clone()));
                let dst = self.allocate(dst_ty.clone(), path)?;
                self.instructions.push(Instruction::RandomElement {
                    dst,
                    list: collection_reg,
                    seed: seed_reg,
                });
                self.advance_rng_seed(&seed_info, seed_reg, path)?;
                Ok((dst, dst_ty))
            }
            Utility::Reverse => {
                let (result_reg, result_ty) = self.empty_list(element_ty.clone(), path)?;
                let len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst: len,
                    list: collection_reg,
                });
                let index = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::Move {
                    dst: index,
                    src: len,
                });
                let zero = self.const_i32(0, path)?;
                let loop_head = self.instructions.len();
                let at_start = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: at_start,
                    lhs: index,
                    rhs: zero,
                });
                let exit_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: at_start,
                    target: 0,
                });
                self.instructions.push(Instruction::SubI32 {
                    dst: index,
                    lhs: index,
                    rhs: one,
                });
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: collection_reg,
                    index,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: element_reg,
                });
                let target = instruction_target(loop_head, path)?;
                self.instructions.push(Instruction::Jump { target });
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                Ok((result_reg, result_ty))
            }
            Utility::Take => {
                let Some(end) = end else {
                    return Err(unsupported(
                        path,
                        "collection utility",
                        "take requires a count argument",
                    ));
                };
                let (count_reg, count_ty) = self.lower_expr(end, path)?;
                if count_ty != RegisterType::I32 {
                    return Err(unsupported(
                        path,
                        "collection utility",
                        "take count must have Int32 type",
                    ));
                }
                let (result_reg, result_ty) = self.empty_list(element_ty.clone(), path)?;
                let len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst: len,
                    list: collection_reg,
                });
                let limit = self.allocate(RegisterType::I32, path)?;
                let below = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: below,
                    lhs: count_reg,
                    rhs: len,
                });
                let take_count_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: below,
                    target: 0,
                });
                self.instructions.push(Instruction::Move {
                    dst: limit,
                    src: len,
                });
                let done_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let take_count = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(take_count_jump, take_count, path)?;
                self.instructions.push(Instruction::Move {
                    dst: limit,
                    src: count_reg,
                });
                let limit_done = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(done_jump, limit_done, path)?;
                // A negative count takes nothing (oracle clamps to 0).
                let zero = self.const_i32(0, path)?;
                let negative = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: negative,
                    lhs: limit,
                    rhs: zero,
                });
                let clamp_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: negative,
                    target: 0,
                });
                let index = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::Move {
                    dst: index,
                    src: zero,
                });
                let skip_body_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let clamp_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(clamp_jump, clamp_target, path)?;
                self.instructions.push(Instruction::Move {
                    dst: limit,
                    src: zero,
                });
                self.instructions.push(Instruction::Move {
                    dst: index,
                    src: zero,
                });
                let body_start = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(skip_body_jump, body_start, path)?;
                let loop_head = self.instructions.len();
                let at_end = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: at_end,
                    lhs: index,
                    rhs: limit,
                });
                let exit_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: at_end,
                    target: 0,
                });
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: collection_reg,
                    index,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: element_reg,
                });
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                Ok((result_reg, result_ty))
            }
            Utility::Slice => {
                let len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst: len,
                    list: collection_reg,
                });
                let start_reg = match start {
                    Some(expr) => {
                        let (reg, ty) = self.lower_expr(expr, path)?;
                        if ty != RegisterType::I32 {
                            return Err(unsupported(
                                path,
                                "collection utility",
                                "slice start must have Int32 type",
                            ));
                        }
                        reg
                    }
                    None => self.const_i32(0, path)?,
                };
                let end_reg = match end {
                    Some(expr) => {
                        let (reg, ty) = self.lower_expr(expr, path)?;
                        if ty != RegisterType::I32 {
                            return Err(unsupported(
                                path,
                                "collection utility",
                                "slice end must have Int32 type",
                            ));
                        }
                        reg
                    }
                    None => len,
                };
                let end_exclusive = if inclusive {
                    let adjusted = self.allocate(RegisterType::I32, path)?;
                    self.instructions.push(Instruction::AddI32 {
                        dst: adjusted,
                        lhs: end_reg,
                        rhs: one,
                    });
                    adjusted
                } else {
                    end_reg
                };
                // Oracle traps when start > end (or a bound is
                // negative/out of range); the trap is a ListGet at
                // index `len`, which is always out of bounds here.
                let inverted = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Greater {
                    dst: inverted,
                    lhs: start_reg,
                    rhs: end_exclusive,
                });
                let trap_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: inverted,
                    target: 0,
                });
                let zero = self.const_i32(0, path)?;
                let negative = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Less {
                    dst: negative,
                    lhs: start_reg,
                    rhs: zero,
                });
                let neg_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: negative,
                    target: 0,
                });
                let proceed_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let trap_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(trap_jump, trap_target, path)?;
                self.patch_jump_if(neg_jump, trap_target, path)?;
                let dummy = self.allocate(element_ty.clone(), path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: dummy,
                    list: collection_reg,
                    index: len,
                });
                let proceed = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(proceed_jump, proceed, path)?;
                let (result_reg, result_ty) = self.empty_list(element_ty.clone(), path)?;
                let index = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::Move {
                    dst: index,
                    src: start_reg,
                });
                let loop_head = self.instructions.len();
                let at_end = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: at_end,
                    lhs: index,
                    rhs: end_exclusive,
                });
                let exit_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: at_end,
                    target: 0,
                });
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: collection_reg,
                    index,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: element_reg,
                });
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                Ok((result_reg, result_ty))
            }
            Utility::Appending => {
                let Some(end) = end else {
                    return Err(unsupported(
                        path,
                        "collection utility",
                        "appending requires an item argument",
                    ));
                };
                let (item_reg, item_ty) = self.lower_expr(end, path)?;
                if item_ty != element_ty {
                    return Err(unsupported(
                        path,
                        "collection utility",
                        "appended item type does not match the collection element type",
                    ));
                }
                let (result_reg, result_ty) = self.empty_list(element_ty.clone(), path)?;
                let (index, _len, loop_head, exit_jump) =
                    self.emit_list_loop_header(collection_reg, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: collection_reg,
                    index,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: element_reg,
                });
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: item_reg,
                });
                Ok((result_reg, result_ty))
            }
            // ABI 10: first/last deliver Optional<elem>, nil when empty.
            Utility::First | Utility::Last => {
                let result_ty = RegisterType::Optional(Box::new(element_ty.clone()));
                let dst = self.allocate(result_ty.clone(), path)?;
                let len = self.allocate(RegisterType::I32, path)?;
                self.instructions.push(Instruction::ListLen {
                    dst: len,
                    list: collection_reg,
                });
                let zero = self.const_i32(0, path)?;
                let is_empty = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal {
                    dst: is_empty,
                    lhs: len,
                    rhs: zero,
                });
                let nil_jump = self.instructions.len();
                self.instructions.push(Instruction::JumpIf {
                    condition: is_empty,
                    target: 0,
                });
                let index = if matches!(operation, Utility::Last) {
                    let last_index = self.allocate(RegisterType::I32, path)?;
                    self.instructions.push(Instruction::SubI32 {
                        dst: last_index,
                        lhs: len,
                        rhs: one,
                    });
                    last_index
                } else {
                    zero
                };
                self.instructions.push(Instruction::ListGet {
                    dst: element_reg,
                    list: collection_reg,
                    index,
                });
                self.instructions.push(Instruction::MakeOptional {
                    dst,
                    src: Some(element_reg),
                });
                let end_jump = self.instructions.len();
                self.instructions.push(Instruction::Jump { target: 0 });
                let nil_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(nil_jump, nil_target, path)?;
                self.instructions
                    .push(Instruction::MakeOptional { dst, src: None });
                let end_target = instruction_target(self.instructions.len(), path)?;
                self.patch_jump(end_jump, end_target, path)?;
                Ok((dst, result_ty))
            }
        }
    }

    /// Lower a plugin `NativeCall` (ABI 8): receiver-less calls mint a
    /// deterministic capability (`plugin.<namespace>.<name>`, manifest
    /// ABI) collected in `collect_capabilities` and dispatch through
    /// `CallHost`/`CallHostAsync` with typed registers. Throwing calls
    /// dispatch like ordinary calls: the VM delivers host failures to
    /// the nearest `EnterTry` handler (semantic lowering guarantees a
    /// handler or a throwing enclosing function). Generic codecs ride
    /// the same typed registers when every codec type is representable.
    /// `ComponentRef` receivers dispatch through
    /// `component-ref.<namespace>.<name>` capabilities with the handle
    /// token as the first argument. The internal `__NexaMap`
    /// get/contains forms lower to map opcodes; other `__*` pure APIs
    /// and plugin instance-method calls remain precise blockers.
    #[allow(clippy::too_many_arguments)]
    fn lower_native_call(
        &mut self,
        receiver: Option<&Expr>,
        namespace: &str,
        name: &str,
        arguments: &[(String, Expr)],
        codecs: &[nexa_ir::PluginCodec],
        return_type: &Type,
        is_async: bool,
        is_throwing: bool,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let _ = is_throwing;
        if namespace == "__NexaMap" {
            let Some(receiver) = receiver else {
                return Err(unsupported(
                    path,
                    "plugin capability call",
                    "internal `__NexaMap` call without a map receiver",
                ));
            };
            let (map_reg, map_ty) = self.lower_expr(receiver, path)?;
            let RegisterType::List(element) = &map_ty else {
                return Err(unsupported(
                    path,
                    "plugin capability call",
                    "`__NexaMap` receiver is not a portable map value",
                ));
            };
            let RegisterType::ValueType(pair_id) = **element else {
                return Err(unsupported(
                    path,
                    "plugin capability call",
                    "`__NexaMap` receiver is not a portable map value",
                ));
            };
            let (key_ty, value_ty) = self.types.pair_field_types(pair_id).ok_or_else(|| {
                unsupported(
                    path,
                    "plugin capability call",
                    "map pair descriptor is malformed",
                )
            })?;
            // ABI 9: `keys()`/`values()` projections materialize a list
            // by walking the pair records (field 0/1) — no key argument.
            if matches!(name, "keys" | "values") && arguments.is_empty() {
                let field = if name == "keys" { 0u16 } else { 1u16 };
                let projected_ty = if field == 0 {
                    key_ty.clone()
                } else {
                    value_ty.clone()
                };
                if self.types.register_type(return_type).as_ref()
                    != Some(&RegisterType::List(Box::new(projected_ty.clone())))
                {
                    return Err(unsupported(
                        path,
                        "plugin capability call",
                        &format!(
                            "`__NexaMap.{name}` result type does not match the projection type"
                        ),
                    ));
                }
                let (result_reg, result_ty) = self.empty_list(projected_ty.clone(), path)?;
                let pair_reg = self.allocate(RegisterType::ValueType(pair_id), path)?;
                let projected_reg = self.allocate(projected_ty.clone(), path)?;
                let (index, _len, loop_head, exit_jump) =
                    self.emit_list_loop_header(map_reg, path)?;
                let one = self.const_i32(1, path)?;
                self.instructions.push(Instruction::ListGet {
                    dst: pair_reg,
                    list: map_reg,
                    index,
                });
                self.instructions.push(Instruction::GetField {
                    dst: projected_reg,
                    record: pair_reg,
                    field,
                });
                self.instructions.push(Instruction::ListAppend {
                    dst: result_reg,
                    list: result_reg,
                    item: projected_reg,
                });
                self.emit_loop_step(index, one, loop_head, path)?;
                let end = instruction_target(self.instructions.len(), path)?;
                self.patch_jump_if(exit_jump, end, path)?;
                let _ = result_ty;
                return Ok((result_reg, RegisterType::List(Box::new(projected_ty))));
            }
            let Some((_, key_expr)) = arguments.first() else {
                return Err(unsupported(
                    path,
                    "plugin capability call",
                    &format!("`__NexaMap.{name}` requires a key argument"),
                ));
            };
            let (key_reg, key_register_ty) = self.lower_expr(key_expr, path)?;
            if key_register_ty != key_ty {
                return Err(unsupported(
                    path,
                    "plugin capability call",
                    "`__NexaMap` key type does not match the map key type",
                ));
            }
            return match name {
                "get" => {
                    if self.types.register_type(return_type).as_ref() != Some(&value_ty)
                        && !matches!(return_type, Type::Optional(_))
                    {
                        // Optional map-get results still deliver the
                        // value register type; absence traps in MapGet.
                        // Keep the precise blocker for mismatched types.
                        if self.types.register_type(return_type) != Some(value_ty.clone()) {
                            return Err(unsupported(
                                path,
                                "plugin capability call",
                                "`__NexaMap.get` result type does not match the map value type",
                            ));
                        }
                    }
                    let dst = self.allocate(value_ty.clone(), path)?;
                    self.instructions.push(Instruction::MapGet {
                        dst,
                        map: map_reg,
                        key: key_reg,
                    });
                    Ok((dst, value_ty))
                }
                "contains" => {
                    let dst =
                        self.lower_pair_key_contains(map_reg, pair_id, key_reg, key_ty, path)?;
                    Ok((dst, RegisterType::Bool))
                }
                _ => Err(unsupported(
                    path,
                    "plugin capability call",
                    &format!("internal `__NexaMap.{name}` form is outside the portable subset"),
                )),
            };
        }
        // ABI 11: pure String methods lower to dedicated String opcodes
        // (60..=66) instead of host capabilities, matching the headless
        // oracle semantics in testing.rs exactly.
        if namespace == "__NexaString" {
            let Some(receiver) = receiver else {
                return Err(unsupported(
                    path,
                    "string method call",
                    "internal `__NexaString` call without a string receiver",
                ));
            };
            let (receiver_reg, receiver_ty) = self.lower_expr(receiver, path)?;
            if receiver_ty != RegisterType::String {
                return Err(unsupported(
                    path,
                    "string method call",
                    "`__NexaString` receiver is not a portable String value",
                ));
            }
            return match name {
                "trim" | "toLowercase" | "toUppercase" => {
                    if !arguments.is_empty() || *return_type != Type::String {
                        return Err(unsupported(
                            path,
                            "string method call",
                            &format!("`__NexaString.{name}` form is outside the portable subset"),
                        ));
                    }
                    let dst = self.allocate(RegisterType::String, path)?;
                    self.instructions.push(match name {
                        "trim" => Instruction::StringTrim {
                            dst,
                            src: receiver_reg,
                        },
                        "toLowercase" => Instruction::StringLowercase {
                            dst,
                            src: receiver_reg,
                        },
                        _ => Instruction::StringUppercase {
                            dst,
                            src: receiver_reg,
                        },
                    });
                    Ok((dst, RegisterType::String))
                }
                "contains" | "startsWith" | "endsWith" => {
                    let Some((_, argument)) = arguments.first() else {
                        return Err(unsupported(
                            path,
                            "string method call",
                            &format!("`__NexaString.{name}` requires an argument"),
                        ));
                    };
                    if arguments.len() != 1 || *return_type != Type::Bool {
                        return Err(unsupported(
                            path,
                            "string method call",
                            &format!("`__NexaString.{name}` form is outside the portable subset"),
                        ));
                    }
                    let (arg_reg, arg_ty) = self.lower_expr(argument, path)?;
                    if arg_ty != RegisterType::String {
                        return Err(unsupported(
                            path,
                            "string method call",
                            &format!("`__NexaString.{name}` argument is not a portable String"),
                        ));
                    }
                    let dst = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(match name {
                        "contains" => Instruction::StringContains {
                            dst,
                            src: receiver_reg,
                            needle: arg_reg,
                        },
                        "startsWith" => Instruction::StringStartsWith {
                            dst,
                            src: receiver_reg,
                            prefix: arg_reg,
                        },
                        _ => Instruction::StringEndsWith {
                            dst,
                            src: receiver_reg,
                            suffix: arg_reg,
                        },
                    });
                    Ok((dst, RegisterType::Bool))
                }
                "split" => {
                    let Some((_, argument)) = arguments.first() else {
                        return Err(unsupported(
                            path,
                            "string method call",
                            "`__NexaString.split` requires a delimiter argument",
                        ));
                    };
                    if arguments.len() != 1 || *return_type != Type::Array(Box::new(Type::String)) {
                        return Err(unsupported(
                            path,
                            "string method call",
                            "`__NexaString.split` form is outside the portable subset",
                        ));
                    }
                    let (arg_reg, arg_ty) = self.lower_expr(argument, path)?;
                    if arg_ty != RegisterType::String {
                        return Err(unsupported(
                            path,
                            "string method call",
                            "`__NexaString.split` delimiter is not a portable String",
                        ));
                    }
                    let dst_ty = RegisterType::List(Box::new(RegisterType::String));
                    let dst = self.allocate(dst_ty.clone(), path)?;
                    self.instructions.push(Instruction::StringSplit {
                        dst,
                        src: receiver_reg,
                        delimiter: arg_reg,
                    });
                    Ok((dst, dst_ty))
                }
                _ => Err(unsupported(
                    path,
                    "string method call",
                    &format!("`__NexaString.{name}` is outside the portable subset"),
                )),
            };
        }
        // ABI 12: Regex construction/methods/statics lower to VM
        // regex opcodes (pattern rides a String register).
        if namespace == "Regex" {
            return self.lower_regex_call(receiver, name, arguments, return_type, path);
        }
        // ABI 10: user-class method calls arrive as NativeCalls under
        // the `__NexaUserClass:<Class>` namespace with the receiver as
        // a separate operand; they lower to direct `Call`s with the
        // heap handle as register 0 (plugin instance methods stay
        // blocked below — FFI handle exposure is a follow-up).
        if let Some(class_name) = namespace.strip_prefix("__NexaUserClass:") {
            let Some(receiver) = receiver else {
                return Err(unsupported(
                    path,
                    "class method call",
                    &format!("user-class method `{class_name}.{name}` requires a receiver"),
                ));
            };
            let qualified = format!("{class_name}.{name}");
            let Some(callee) = self.function_infos.get(&qualified).cloned() else {
                return Err(unsupported(
                    path,
                    "class method call",
                    &format!(
                        "`{qualified}` is not a supported user-class method; async class methods and classes with stored-property initializers remain blocked"
                    ),
                ));
            };
            let (receiver_reg, receiver_ty) = self.lower_expr(receiver, path)?;
            if callee.arguments.first() != Some(&receiver_ty) {
                return Err(unsupported(
                    path,
                    "class method call",
                    "receiver type does not match the class method receiver",
                ));
            }
            let callee_arg_tys = callee.arguments.clone();
            let mut registers = vec![receiver_reg];
            for (index, (_, argument)) in arguments.iter().enumerate() {
                let (register, register_ty) = if let Some(expected) = callee_arg_tys.get(index + 1) {
                    self.lower_expr_with_expected_reg(argument, expected, path)?
                } else {
                    self.lower_expr(argument, path)?
                };
                if callee_arg_tys.get(index + 1) != Some(&register_ty) {
                    return Err(unsupported(
                        path,
                        "class method call",
                        "argument type does not match the class method",
                    ));
                }
                registers.push(register);
            }
            if arguments.len() + 1 != callee.arguments.len() {
                return Err(unsupported(
                    path,
                    "class method call",
                    "argument count does not match the class method",
                ));
            }
            if *return_type == Type::Void {
                self.instructions.push(Instruction::Call {
                    dst: None,
                    function: callee.id,
                    args: registers,
                });
                // Expression position still needs a register; a dead
                // Bool constant is unobservable for void statements.
                let dummy = self.allocate(RegisterType::Bool, path)?;
                let index = push_constant(self.constants, Constant::Bool(false), path)?;
                self.instructions.push(Instruction::Const {
                    dst: dummy,
                    value: index,
                });
                return Ok((dummy, RegisterType::Bool));
            }
            let result_ty = callee.result.clone().ok_or_else(|| {
                unsupported(
                    path,
                    "class method call",
                    "class method result is not represented by the portable subset",
                )
            })?;
            if self.types.register_type(return_type).as_ref() != Some(&result_ty) {
                return Err(unsupported(
                    path,
                    "class method call",
                    "result type does not match the class method",
                ));
            }
            let dst = self.allocate(result_ty.clone(), path)?;
            self.instructions.push(Instruction::Call {
                dst: Some(dst),
                function: callee.id,
                args: registers,
            });
            return Ok((dst, result_ty));
        }
        if namespace == "__NexaNetworkResponse" {
            let Some(receiver_expr) = receiver else {
                return Err(unsupported(
                    path,
                    "network response call",
                    "`__NexaNetworkResponse` requires a receiver",
                ));
            };
            let (recv_reg, _) = self.lower_expr(receiver_expr, path)?;
            let stable_id = format!(
                "nexa.core.network-response.{}",
                stable_id_segment(name)
            );
            let descriptor = navigation_capability_descriptor(&stable_id, 1, path)?;
            let mut registers = Vec::with_capacity(arguments.len() + 1);
            registers.push(recv_reg);
            for (_, argument) in arguments {
                registers.push(self.lower_expr(argument, path)?.0);
            }
            let result_ty = self.types.register_type(return_type).ok_or_else(|| {
                unsupported(path, "network response call", "result type is outside the portable subset")
            })?;
            let dst = self.allocate(result_ty.clone(), path)?;
            self.instructions.push(Instruction::CallHost {
                dst: Some(dst),
                capability: descriptor.id,
                args: registers,
            });
            return Ok((dst, result_ty));
        }
        if namespace.starts_with("__") {
            return Err(unsupported(
                path,
                "plugin capability call",
                &format!(
                    "pure built-in API `{namespace}.{name}` has no portable capability grant; only receiver-less plugin calls mint portable capabilities"
                ),
            ));
        }
        // Generic codecs: argument/result values already ride typed
        // registers across the VM host boundary, so a codec is honored
        // exactly when its bound type has a portable register
        // representation. Unrepresentable codec types stay a precise
        // blocker naming the type.
        for codec in codecs {
            if self.types.register_type(&codec.ty).is_none() {
                return Err(unsupported(
                    path,
                    "plugin capability call",
                    &format!(
                        "generic plugin call `{namespace}.{name}` codec type `{:?}` is outside the portable subset",
                        codec.ty
                    ),
                ));
            }
        }
        let is_core = is_core_capability_namespace(namespace);
        // Only capability IDs are consumed here; descriptor ABIs are
        // minted once in `collect_capabilities` from the module's
        // plugin table (`plugin_abi_for`).
        let (capability, stable_id, mut registers) = match receiver {
            None => {
                if is_core {
                    let sid = core_capability_stable_id(namespace, name);
                    let descriptor = navigation_capability_descriptor(&sid, 1, path)?;
                    (
                        descriptor.id,
                        descriptor.stable_id.clone(),
                        Vec::with_capacity(arguments.len() + 3),
                    )
                } else {
                    let descriptor = plugin_capability_descriptor(namespace, name, 1, path)?;
                    (
                        descriptor.id,
                        descriptor.stable_id.clone(),
                        Vec::with_capacity(arguments.len()),
                    )
                }
            }
            Some(receiver_expr) if is_component_ref_expr(receiver_expr) => {
                let (token, token_ty) = self.lower_expr(receiver_expr, path)?;
                if token_ty != RegisterType::I64 {
                    return Err(unsupported(
                        path,
                        "plugin capability call",
                        &format!(
                            "component ref call `{namespace}.{name}` receiver is not a portable handle token"
                        ),
                    ));
                }
                let stable_id = format!(
                    "component-ref.{}.{}",
                    stable_id_segment(namespace),
                    stable_id_segment(name)
                );
                let descriptor = navigation_capability_descriptor(&stable_id, 1, path)?;
                let mut regs = Vec::with_capacity(arguments.len() + 1);
                regs.push(token);
                (descriptor.id, stable_id, regs)
            }
            Some(receiver_expr) => {
                let (handle_reg, handle_ty) = self.lower_expr(receiver_expr, path)?;
                if handle_ty != RegisterType::I64 {
                    return Err(unsupported(
                        path,
                        "plugin capability call",
                        &format!(
                            "plugin instance method `{namespace}.{name}` receiver is not a portable handle token"
                        ),
                    ));
                }
                let descriptor = plugin_capability_descriptor(namespace, name, 1, path)?;
                let mut regs = Vec::with_capacity(arguments.len() + 1);
                regs.push(handle_reg);
                (descriptor.id, descriptor.stable_id.clone(), regs)
            }
        };
        for (_, argument) in arguments {
            let (register, _) = self.lower_expr(argument, path)?;
            registers.push(register);
        }
        // Pass explicit descriptor type IDs for typed JSON / Storage helpers.
        if stable_id == "nexa.core.json.parse"
            && let Type::Result(ok_ty, _) = return_type
            && let (Some(ok_id), Some(res_id)) = (
                self.types.descriptor_id(ok_ty),
                self.types.descriptor_id(return_type),
            )
        {
            let err_id = self.types.ensure_builtin_enum("JsonError").unwrap_or(0);
            registers.push(self.emit_constant(Constant::I64(i64::from(ok_id)), RegisterType::I64)?.0);
            registers.push(self.emit_constant(Constant::I64(i64::from(res_id)), RegisterType::I64)?.0);
            registers.push(self.emit_constant(Constant::I64(i64::from(err_id)), RegisterType::I64)?.0);
        } else if stable_id == "nexa.core.storage.get"
            && let Type::Optional(inner_ty) = return_type
            && let Some(val_id) = self.types.descriptor_id(inner_ty)
        {
            registers.push(self.emit_constant(Constant::I64(i64::from(val_id)), RegisterType::I64)?.0);
        } else if stable_id == "nexa.core.storage.set"
            && let Some(codec) = codecs.first()
            && let Some(val_id) = self.types.descriptor_id(&codec.ty)
        {
            registers.push(self.emit_constant(Constant::I64(i64::from(val_id)), RegisterType::I64)?.0);
        }
        if *return_type == Type::Void || stable_id.starts_with("component-ref.nexa-fast-list-ref.")
        {
            if is_async {
                let suspension_id = self.next_suspension_id(&stable_id);
                self.instructions.push(Instruction::CallHostAsync {
                    dst: None,
                    capability,
                    suspension_id,
                    args: registers,
                });
            } else {
                self.instructions.push(Instruction::CallHost {
                    dst: None,
                    capability,
                    args: registers,
                });
            }
            // Statement-shaped Void calls hand back a dummy register.
            return self.emit_constant(Constant::Bool(false), RegisterType::Bool);
        }
        let result_ty = self.types.register_type(return_type).ok_or_else(|| {
            unsupported(
                path,
                "plugin capability call",
                &format!(
                    "plugin call `{namespace}.{name}` result type is outside the portable subset"
                ),
            )
        })?;
        let dst = self.allocate(result_ty.clone(), path)?;
        if is_async {
            let suspension_id = self.next_suspension_id(&stable_id);
            self.instructions.push(Instruction::CallHostAsync {
                dst: Some(dst),
                capability,
                suspension_id,
                args: registers,
            });
        } else {
            self.instructions.push(Instruction::CallHost {
                dst: Some(dst),
                capability,
                args: registers,
            });
        }
        Ok((dst, result_ty))
    }

    fn emit_core_capability_async(
        &mut self,
        stable_id: &str,
        arguments: &[Expr],
        return_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let descriptor = navigation_capability_descriptor(stable_id, 1, path)?;
        let mut registers = Vec::with_capacity(arguments.len());
        for argument in arguments {
            registers.push(self.lower_expr(argument, path)?.0);
        }
        let result_ty = self.types.register_type(return_type).ok_or_else(|| {
            unsupported(
                path,
                "core async capability call",
                &format!("`{stable_id}` result type is outside the portable subset"),
            )
        })?;
        let dst = self.allocate(result_ty.clone(), path)?;
        let suspension_id = self.next_suspension_id(stable_id);
        self.instructions.push(Instruction::CallHostAsync {
            dst: Some(dst),
            capability: descriptor.id,
            suspension_id,
            args: registers,
        });
        Ok((dst, result_ty))
    }

    fn lower_network_request_args(
        &mut self,
        destination: Option<&Expr>,
        req: &nexa_ir::NetworkRequest,
        append_on_206: Option<&Expr>,
        net_response_id: u32,
        path: &str,
    ) -> Result<Vec<Register>, PortableCompileError> {
        let mut args = Vec::with_capacity(12);
        if let Some(dest) = destination {
            args.push(self.lower_expr(dest, path)?.0);
        }
        args.push(self.lower_expr(&req.url, path)?.0);
        args.push(self.lower_expr(&req.method, path)?.0);
        let headers_ty = RegisterType::List(Box::new(RegisterType::ValueType(
            self.types.pair_descriptor(1, 1),
        )));
        args.push(
            self.lower_expr_with_expected_reg(&req.headers, &headers_ty, path)?
                .0,
        );
        args.push(self.lower_expr(&req.timeout, path)?.0);
        args.push(self.lower_expr(&req.cache_policy, path)?.0);
        args.push(self.lower_expr(&req.follow_redirects, path)?.0);
        args.push(self.lower_expr(&req.max_response_bytes, path)?.0);
        let pins_ty = RegisterType::List(Box::new(RegisterType::String));
        args.push(
            self.lower_expr_with_expected_reg(&req.certificate_pins, &pins_ty, path)?
                .0,
        );
        match &req.body {
            Some(body) => {
                let (reg, ty) = self.lower_expr(body, path)?;
                if ty == RegisterType::String {
                    args.push(reg);
                } else if matches!(ty, RegisterType::Optional(inner) if *inner == RegisterType::String) {
                    let is_some = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(Instruction::OptionalIsSome { dst: is_some, src: reg });
                    let false_reg = self.emit_constant(Constant::Bool(false), RegisterType::Bool)?.0;
                    let is_none = self.allocate(RegisterType::Bool, path)?;
                    self.instructions.push(Instruction::Equal { dst: is_none, lhs: is_some, rhs: false_reg });
                    let nil_jmp = self.instructions.len();
                    self.instructions.push(Instruction::JumpIf { condition: is_none, target: 0 });
                    let out = self.allocate(RegisterType::String, path)?;
                    self.instructions.push(Instruction::UnwrapOptional { dst: out, src: reg });
                    let end_jmp = self.instructions.len();
                    self.instructions.push(Instruction::Jump { target: 0 });
                    let nil_t = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump_if(nil_jmp, nil_t, path)?;
                    let empty = self.emit_constant(Constant::String(String::new()), RegisterType::String)?.0;
                    self.instructions.push(Instruction::Move { dst: out, src: empty });
                    let end_t = instruction_target(self.instructions.len(), path)?;
                    self.patch_jump(end_jmp, end_t, path)?;
                    args.push(out);
                } else {
                    args.push(self.emit_constant(Constant::String(String::new()), RegisterType::String)?.0);
                }
            }
            None => {
                args.push(self.emit_constant(Constant::String(String::new()), RegisterType::String)?.0);
            }
        }
        if let Some(append) = append_on_206 {
            args.push(self.lower_expr(append, path)?.0);
        }
        let pair_id = self.types.pair_descriptor(1, 1);
        args.push(
            self.emit_constant(Constant::I64(i64::from(net_response_id)), RegisterType::I64)?
                .0,
        );
        args.push(
            self.emit_constant(Constant::I64(i64::from(pair_id)), RegisterType::I64)?
                .0,
        );
        Ok(args)
    }
    /// Emit a synchronous core-capability call whose descriptor was minted in `collect_capabilities`.
    fn emit_core_capability(
        &mut self,
        stable_id: &str,
        arguments: &[Expr],
        return_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let descriptor = navigation_capability_descriptor(stable_id, 1, path)?;
        let mut registers = Vec::with_capacity(arguments.len());
        for argument in arguments {
            registers.push(self.lower_expr(argument, path)?.0);
        }
        if *return_type == Type::Void || stable_id.starts_with("component-ref.nexa-fast-list-ref.")
        {
            self.instructions.push(Instruction::CallHost {
                dst: None,
                capability: descriptor.id,
                args: registers,
            });
            return self.emit_constant(Constant::Bool(false), RegisterType::Bool);
        }
        let result_ty = self.types.register_type(return_type).ok_or_else(|| {
            unsupported(
                path,
                "core capability call",
                &format!("`{stable_id}` result type is outside the portable subset"),
            )
        })?;
        let dst = self.allocate(result_ty.clone(), path)?;
        self.instructions.push(Instruction::CallHost {
            dst: Some(dst),
            capability: descriptor.id,
            args: registers,
        });
        Ok((dst, result_ty))
    }

    /// ABI 12: Regex calls. Receiver-less `new` returns the pattern
    /// register; instance methods take the pattern from the receiver;
    /// statics take it as argument 0. Invalid patterns are inert in
    /// the VM, matching AOT.
    fn lower_regex_call(
        &mut self,
        receiver: Option<&Expr>,
        name: &str,
        arguments: &[(String, Expr)],
        return_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        fn string_arg(
            lowerer: &mut FunctionLowerer<'_>,
            expr: &Expr,
            path: &str,
            what: &str,
        ) -> Result<Register, PortableCompileError> {
            let (register, ty) = lowerer.lower_expr(expr, path)?;
            if ty != RegisterType::String {
                return Err(unsupported(
                    path,
                    "Regex call",
                    &format!("`Regex.{what}` requires String registers"),
                ));
            }
            Ok(register)
        }
        let form_error = || {
            unsupported(
                path,
                "plugin capability call",
                &format!("`Regex.{name}` form is outside the portable subset"),
            )
        };
        let (pattern_reg, rest): (Register, Vec<&Expr>) = match receiver {
            Some(receiver_expr) => {
                let (register, ty) = self.lower_expr(receiver_expr, path)?;
                if ty != RegisterType::String {
                    return Err(form_error());
                }
                (register, arguments.iter().map(|(_, expr)| expr).collect())
            }
            None => {
                let Some((_, pattern_expr)) = arguments.first() else {
                    return Err(form_error());
                };
                let register = string_arg(self, pattern_expr, path, name)?;
                (
                    register,
                    arguments[1..].iter().map(|(_, expr)| expr).collect(),
                )
            }
        };
        macro_rules! arg {
            ($index:expr) => {{
                let Some(expr) = rest.get($index) else {
                    return Err(form_error());
                };
                string_arg(self, expr, path, name)?
            }};
        }
        match (receiver.is_some(), name) {
            (false, "new") => {
                if self.types.register_type(return_type) != Some(RegisterType::String) {
                    return Err(form_error());
                }
                Ok((pattern_reg, RegisterType::String))
            }
            (true, "matches") | (false, "isMatch") => {
                let text = arg!(0);
                let dst = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::RegexMatches {
                    dst,
                    pattern: pattern_reg,
                    text,
                });
                Ok((dst, RegisterType::Bool))
            }
            (false, "matches") => {
                let text = arg!(0);
                let dst_ty = RegisterType::List(Box::new(RegisterType::String));
                let dst = self.allocate(dst_ty.clone(), path)?;
                self.instructions.push(Instruction::RegexFindAllStrings {
                    dst,
                    pattern: pattern_reg,
                    text,
                });
                Ok((dst, dst_ty))
            }
            (true, "find") => {
                let text = arg!(0);
                let dst_ty = self.types.register_type(return_type).ok_or_else(|| {
                    unsupported(path, "Regex call", "find result type is outside the subset")
                })?;
                let dst = self.allocate(dst_ty.clone(), path)?;
                self.instructions.push(Instruction::RegexFind {
                    dst,
                    pattern: pattern_reg,
                    text,
                });
                Ok((dst, dst_ty))
            }
            (true, "findAll") => {
                let text = arg!(0);
                let dst_ty = self.types.register_type(return_type).ok_or_else(|| {
                    unsupported(
                        path,
                        "Regex call",
                        "findAll result type is outside the subset",
                    )
                })?;
                let dst = self.allocate(dst_ty.clone(), path)?;
                self.instructions.push(Instruction::RegexFindAll {
                    dst,
                    pattern: pattern_reg,
                    text,
                });
                Ok((dst, dst_ty))
            }
            (_, "replace") => {
                let text = arg!(0);
                let replacement = arg!(1);
                let dst = self.allocate(RegisterType::String, path)?;
                self.instructions.push(Instruction::RegexReplace {
                    dst,
                    pattern: pattern_reg,
                    text,
                    replacement,
                });
                Ok((dst, RegisterType::String))
            }
            _ => Err(form_error()),
        }
    }

    fn emit_constant(
        &mut self,
        constant: Constant,
        ty: RegisterType,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        if let Some((_, register, cached_ty)) = self
            .hoisted_constants
            .iter()
            .find(|(cached, _, cached_ty)| *cached == constant && *cached_ty == ty)
        {
            return Ok((*register, cached_ty.clone()));
        }
        let index = push_constant(
            self.constants,
            constant,
            &format!("function `{}`", self.function.name),
        )?;
        let register = self.allocate(ty.clone(), &format!("function `{}`", self.function.name))?;
        self.instructions.push(Instruction::Const {
            dst: register,
            value: index,
        });
        Ok((register, ty))
    }

    fn load_state_register(
        &mut self,
        state_id: StateId,
        ty: RegisterType,
        path: &str,
    ) -> Result<Register, PortableCompileError> {
        if let Some(&(register, _, _)) = self.promoted_states.get(&state_id) {
            return Ok(register);
        }
        let register = self.allocate(ty, path)?;
        self.instructions.push(Instruction::LoadState {
            dst: register,
            state: state_id,
        });
        Ok(register)
    }

    fn store_state_register(&mut self, state_id: StateId, src: Register) {
        if let Some((register, _, dirty)) = self.promoted_states.get_mut(&state_id) {
            if *register != src {
                self.instructions.push(Instruction::Move {
                    dst: *register,
                    src,
                });
            }
            *dirty = true;
            return;
        }
        self.instructions.push(Instruction::StoreState {
            state: state_id,
            src,
        });
    }

    fn prepare_while_loop_preheader(
        &mut self,
        condition: &Expr,
        body: &[Action],
        path: &str,
    ) -> Result<(bool, bool), PortableCompileError> {
        let hoist_consts = self.hoisted_constants.is_empty();
        if hoist_consts {
            let mut candidates: Vec<(Constant, RegisterType)> = Vec::new();
            let mut visit_const = |expr: &Expr| {
                if candidates.len() >= 16 {
                    return;
                }
                if let Some(constant) = scalar_constant(expr) {
                    let ty = match &constant {
                        Constant::Bool(_) => Some(RegisterType::Bool),
                        Constant::I32(_) => Some(RegisterType::I32),
                        Constant::I64(_) => Some(RegisterType::I64),
                        Constant::F64(_) => Some(RegisterType::F64),
                        _ => None,
                    };
                    if let Some(ty) = ty
                        && !candidates
                            .iter()
                            .any(|(c, cty)| *c == constant && *cty == ty)
                    {
                        candidates.push((constant, ty));
                    }
                }
            };
            nexa_ir::walk::walk_expression(condition, &mut visit_const);
            nexa_ir::walk::walk_actions(body, &mut visit_const);
            let mut hoisted = Vec::with_capacity(candidates.len());
            for (constant, ty) in candidates {
                let (reg, rty) = self.emit_constant(constant.clone(), ty)?;
                hoisted.push((constant, reg, rty));
            }
            self.hoisted_constants = hoisted;
        }

        let promote_states = self.promoted_states.is_empty() && is_pure_while_body(body);
        if promote_states {
            let mut expr_pure = true;
            let mut referenced_names = BTreeSet::new();
            let mut visit_expr = |expr: &Expr| {
                if !expr_is_pure_for_loop(expr, &mut referenced_names) {
                    expr_pure = false;
                }
            };
            nexa_ir::walk::walk_expression(condition, &mut visit_expr);
            nexa_ir::walk::walk_actions(body, &mut visit_expr);
            if expr_pure {
                collect_assigned_names(body, &mut referenced_names);
                for name in referenced_names {
                    if self.parameters.contains_key(&name)
                        || self.props.contains_key(&name)
                        || self.scopes.iter().any(|s| s.contains_key(&name))
                    {
                        continue;
                    }
                    let info = self
                        .scoped_states
                        .get(&name)
                        .or_else(|| self.states.get(&name))
                        .cloned();
                    let Some(info) = info else {
                        continue;
                    };
                    if self.derived_by_binding.contains_key(&info.binding)
                        || !matches!(
                            info.register_type,
                            RegisterType::Bool
                                | RegisterType::I32
                                | RegisterType::I64
                                | RegisterType::F64
                        )
                    {
                        continue;
                    }
                    if self.promoted_states.contains_key(&info.id) {
                        continue;
                    }
                    let reg = self.allocate(info.register_type.clone(), path)?;
                    self.instructions.push(Instruction::LoadState {
                        dst: reg,
                        state: info.id,
                    });
                    self.promoted_states
                        .insert(info.id, (reg, info.register_type, false));
                }
            }
        }
        Ok((hoist_consts, promote_states))
    }

    fn restore_while_loop_guards(&mut self, (hoist_consts, promote_states): (bool, bool)) {
        if hoist_consts {
            self.hoisted_constants.clear();
        }
        if promote_states {
            self.promoted_states.clear();
        }
    }

    fn finish_while_loop_epilogue(&mut self, (hoist_consts, promote_states): (bool, bool)) {
        if hoist_consts {
            self.hoisted_constants.clear();
        }
        if promote_states {
            let promoted = std::mem::take(&mut self.promoted_states);
            for (state, (src, _, dirty)) in promoted {
                if dirty {
                    self.instructions
                        .push(Instruction::StoreState { state, src });
                }
            }
        }
    }

    fn allocate(&mut self, ty: RegisterType, path: &str) -> Result<Register, PortableCompileError> {
        let index = u16::try_from(self.registers.len()).map_err(|_| {
            unsupported(path, "register allocation", "register index limit exceeded")
        })?;
        self.registers.push(ty);
        Ok(Register(index))
    }
}

// ---- ABI 7 style-spec lowering -------------------------------------------
//
// Authored style/modifier values become section-2 `Constant::Style`
// entries referenced as the trailing argument of the styled render node
// (Layout: after gap; Text: after value arguments; Button: after label;
// Image: after description). Only static values encode; dynamic
// (state-driven) style values fail closed with a precise diagnostic
// because StyleSpec carries canonical static values only. Theme-token
// references appear as `StyleColor::Token` for non-hex dynamic string
// literals; static colors are already resolved values in IR.

fn style_color(
    value: &nexa_ir::ColorExpression,
    path: &str,
    what: &str,
) -> Result<StyleColor, PortableCompileError> {
    match value {
        PropertyValue::Static(ColorValue::Static(color)) => Ok(StyleColor::Rgba([
            color.red,
            color.green,
            color.blue,
            color.alpha,
        ])),
        PropertyValue::Static(ColorValue::Adaptive { light, dark }) => Ok(StyleColor::Adaptive {
            light: [light.red, light.green, light.blue, light.alpha],
            dark: [dark.red, dark.green, dark.blue, dark.alpha],
        }),
        PropertyValue::Dynamic(expr) => match expr.as_ref() {
            Expr::String(text) => match style_color_from_text(text) {
                Some(color) => Ok(color),
                None => Err(unsupported(
                    path,
                    what,
                    &format!(
                        "dynamic color literal `{text}` is neither a hex color nor a theme-token name"
                    ),
                )),
            },
            _ => Err(unsupported(
                path,
                what,
                "dynamic style colors are not represented in StyleSpec; only static colors and literal hex/theme-token strings encode",
            )),
        },
    }
}

fn style_color_from_text(text: &str) -> Option<StyleColor> {
    if let Some(hex) = text.strip_prefix('#') {
        if hex.len() != 6 && hex.len() != 8 {
            return None;
        }
        let component = |start: usize| u8::from_str_radix(&hex[start..start + 2], 16).ok();
        let rgba = [
            component(0)?,
            component(2)?,
            component(4)?,
            if hex.len() == 8 { component(6)? } else { 0xff },
        ];
        return Some(StyleColor::Rgba(rgba));
    }
    if !text.is_empty()
        && text.len() <= 256
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
    {
        return Some(StyleColor::Token(text.to_owned()));
    }
    None
}

/// One runtime-evaluated style field (ABI 8): the field code plus the
/// source expression the host substitutes on every render.
#[derive(Clone)]
struct StyleFieldBinding {
    field: u8,
    expr: Expr,
}

fn style_number_field(
    value: &NumberExpression,
    out: &mut Vec<StyleFieldBinding>,
    field: u8,
    spec: &mut Option<f64>,
    path: &str,
    what: &str,
) -> Result<(), PortableCompileError> {
    match value {
        PropertyValue::Static(v) if v.is_finite() && v.abs() <= 1_000_000.0 => {
            *spec = Some(f64::from(*v));
            Ok(())
        }
        PropertyValue::Static(_) => Err(unsupported(
            path,
            what,
            "style number must be finite and within portable bounds",
        )),
        PropertyValue::Dynamic(expr) => {
            out.push(StyleFieldBinding {
                field,
                expr: (**expr).clone(),
            });
            Ok(())
        }
    }
}

fn style_dimension_field(
    value: &nexa_ir::DimensionExpression,
    out: &mut Vec<StyleFieldBinding>,
    field: u8,
    spec: &mut Option<f64>,
    _path: &str,
    _what: &str,
) -> Result<(), PortableCompileError> {
    match value {
        PropertyValue::Static(dim) => {
            *spec = Some(portable_widgets::encode_dimension_f64(*dim));
            Ok(())
        }
        PropertyValue::Dynamic(expr) => {
            out.push(StyleFieldBinding {
                field,
                expr: (**expr).clone(),
            });
            Ok(())
        }
    }
}

fn style_color_field(
    value: &nexa_ir::ColorExpression,
    out: &mut Vec<StyleFieldBinding>,
    field: u8,
    spec: &mut Option<StyleColor>,
    path: &str,
    what: &str,
) -> Result<(), PortableCompileError> {
    match value {
        PropertyValue::Static(_) => {
            *spec = Some(style_color(value, path, what)?);
            Ok(())
        }
        PropertyValue::Dynamic(expr) => match expr.as_ref() {
            Expr::String(text) => match style_color_from_text(text) {
                Some(color) => {
                    *spec = Some(color);
                    Ok(())
                }
                None => Err(unsupported(
                    path,
                    what,
                    &format!(
                        "dynamic color literal `{text}` is neither a hex color nor a theme-token name"
                    ),
                )),
            },
            _ => {
                out.push(StyleFieldBinding {
                    field,
                    expr: (**expr).clone(),
                });
                Ok(())
            }
        },
    }
}

fn style_bool_field(
    value: &nexa_ir::BoolExpression,
    out: &mut Vec<StyleFieldBinding>,
    field: u8,
    spec: &mut bool,
    path: &str,
    what: &str,
) -> Result<(), PortableCompileError> {
    match value {
        PropertyValue::Static(v) => {
            *spec = *v;
            Ok(())
        }
        PropertyValue::Dynamic(expr) => {
            out.push(StyleFieldBinding {
                field,
                expr: (**expr).clone(),
            });
            let _ = (path, what);
            Ok(())
        }
    }
}

fn style_int_field(
    value: &nexa_ir::IntExpression,
    out: &mut Vec<StyleFieldBinding>,
    field: u8,
    spec: &mut Option<i32>,
    expr: &Expr,
) {
    match value {
        PropertyValue::Static(v) => *spec = Some(*v),
        PropertyValue::Dynamic(dynamic) => {
            out.push(StyleFieldBinding {
                field,
                expr: (**dynamic).clone(),
            });
            let _ = expr;
        }
    }
}

/// Pinned textual encoding for `AnimationSpec` constants carried by
/// `StyleField` code 50/53: `spring:<response>:<damping>`,
/// `tween:<duration>:<delay>:<easing-debug>`, or a bare easing name.
fn encode_animation_spec(spec: &nexa_ir::AnimationSpec) -> String {
    match spec {
        nexa_ir::AnimationSpec::Spring { response, damping } => {
            format!("spring:{response}:{damping}")
        }
        nexa_ir::AnimationSpec::Tween {
            duration,
            delay,
            easing,
        } => format!("tween:{duration}:{delay}:{easing:?}"),
        nexa_ir::AnimationSpec::EaseIn => "easeIn".to_owned(),
        nexa_ir::AnimationSpec::EaseOut => "easeOut".to_owned(),
        nexa_ir::AnimationSpec::EaseInOut => "easeInOut".to_owned(),
        nexa_ir::AnimationSpec::Linear => "linear".to_owned(),
    }
}

fn style_effects(
    spec: &mut StyleSpec,
    effects: &ViewEffects,
    path: &str,
    out: &mut Vec<StyleFieldBinding>,
) -> Result<(), PortableCompileError> {
    if let Some(v) = &effects.scale {
        style_number_field(v, out, style_fields::SCALE, &mut spec.scale, path, "scale")?;
    }
    if let Some(v) = &effects.scale_y {
        style_number_field(
            v,
            out,
            style_fields::SCALE_Y,
            &mut spec.scale_y,
            path,
            "scale_y",
        )?;
    }
    if let Some(v) = &effects.offset_y {
        style_number_field(
            v,
            out,
            style_fields::OFFSET_Y,
            &mut spec.offset_y,
            path,
            "offset_y",
        )?;
    }
    if let Some(v) = &effects.rotation {
        style_number_field(
            v,
            out,
            style_fields::ROTATION,
            &mut spec.rotation,
            path,
            "rotation",
        )?;
    }
    if let Some(v) = &effects.blur {
        style_number_field(v, out, style_fields::BLUR, &mut spec.blur, path, "blur")?;
    }
    if let Some(v) = effects.clip_rounded {
        if !v.is_finite() {
            return Err(unsupported(
                path,
                "clip rounded",
                "clip radius must be finite",
            ));
        }
        spec.clip_rounded = Some(f64::from(v));
    }
    if let Some(v) = &effects.z_index {
        style_int_field(
            v,
            out,
            style_fields::Z_INDEX,
            &mut spec.z_index,
            &Expr::Bool(false),
        );
    }
    if let Some(shadow) = &effects.shadow {
        // ABI 9: dynamic shadow parts ride StyleField codes 61..=64
        // over a static placeholder shadow (hosts substitute on every
        // render). Fully static shadows encode exactly as before.
        let mut shadow_color: Option<StyleColor> = None;
        style_color_field(
            &shadow.color,
            out,
            style_fields::SHADOW_COLOR,
            &mut shadow_color,
            path,
            "shadow color",
        )?;
        let mut shadow_radius: Option<f64> = None;
        style_number_field(
            &shadow.radius,
            out,
            style_fields::SHADOW_RADIUS,
            &mut shadow_radius,
            path,
            "shadow radius",
        )?;
        let mut shadow_x: Option<f64> = None;
        style_number_field(
            &shadow.x,
            out,
            style_fields::SHADOW_X,
            &mut shadow_x,
            path,
            "shadow x",
        )?;
        let mut shadow_y: Option<f64> = None;
        style_number_field(
            &shadow.y,
            out,
            style_fields::SHADOW_Y,
            &mut shadow_y,
            path,
            "shadow y",
        )?;
        spec.shadow = Some(Box::new(StyleShadow {
            color: shadow_color.unwrap_or(StyleColor::Rgba([0, 0, 0, 255])),
            radius: shadow_radius.unwrap_or(0.0),
            x: shadow_x.unwrap_or(0.0),
            y: shadow_y.unwrap_or(0.0),
        }));
    }
    if let Some(glass) = &effects.glass {
        spec.glass = true;
        if let Some(tint) = &glass.tint {
            style_color_field(
                tint,
                out,
                style_fields::GLASS_TINT,
                &mut spec.tint,
                path,
                "glass tint",
            )?;
        }
        if let nexa_ir::GlassShape::Rounded(radius) = glass.shape
            && spec.corner_radius.is_none()
        {
            spec.corner_radius = Some(f64::from(radius));
        }
    }
    Ok(())
}

#[allow(clippy::field_reassign_with_default)]
fn view_style_spec(
    style: &ViewStyle,
    path: &str,
    out: &mut Vec<StyleFieldBinding>,
) -> Result<StyleSpec, PortableCompileError> {
    let mut spec = StyleSpec::default();
    spec.alignment = style.alignment.map(|a| match a {
        Alignment::Start => 0,
        Alignment::Center => 1,
        Alignment::End => 2,
    });
    spec.horizontal_arrangement = style.horizontal_arrangement.map(|a| match a {
        HorizontalArrangement::Start => 0,
        HorizontalArrangement::Center => 1,
        HorizontalArrangement::End => 2,
    });
    if let Some(v) = &style.width {
        style_dimension_field(v, out, style_fields::WIDTH, &mut spec.width, path, "width")?;
    }
    if let Some(v) = &style.height {
        style_dimension_field(
            v,
            out,
            style_fields::HEIGHT,
            &mut spec.height,
            path,
            "height",
        )?;
    }
    if let Some(v) = &style.min_width {
        style_dimension_field(
            v,
            out,
            style_fields::MIN_WIDTH,
            &mut spec.min_width,
            path,
            "min width",
        )?;
    }
    if let Some(v) = &style.max_width {
        style_dimension_field(
            v,
            out,
            style_fields::MAX_WIDTH,
            &mut spec.max_width,
            path,
            "max width",
        )?;
    }
    if let Some(v) = &style.min_height {
        style_dimension_field(
            v,
            out,
            style_fields::MIN_HEIGHT,
            &mut spec.min_height,
            path,
            "min height",
        )?;
    }
    if let Some(v) = &style.max_height {
        style_dimension_field(
            v,
            out,
            style_fields::MAX_HEIGHT,
            &mut spec.max_height,
            path,
            "max height",
        )?;
    }
    if let Some(v) = &style.background {
        style_color_field(
            v,
            out,
            style_fields::BACKGROUND,
            &mut spec.background,
            path,
            "background color",
        )?;
    }
    if let Some(v) = &style.corner_radius {
        style_number_field(
            v,
            out,
            style_fields::CORNER_RADIUS,
            &mut spec.corner_radius,
            path,
            "corner radius",
        )?;
    }
    if let Some(v) = &style.corner_radius_bottom {
        style_number_field(
            v,
            out,
            style_fields::CORNER_RADIUS_BOTTOM,
            &mut spec.corner_radius_bottom,
            path,
            "corner radius bottom",
        )?;
    }
    if let Some(v) = &style.border_color {
        style_color_field(
            v,
            out,
            style_fields::BORDER_COLOR,
            &mut spec.border_color,
            path,
            "border color",
        )?;
    }
    if let Some(v) = &style.border_width {
        style_number_field(
            v,
            out,
            style_fields::BORDER_WIDTH,
            &mut spec.border_width,
            path,
            "border width",
        )?;
    }
    if let Some(v) = &style.opacity {
        style_number_field(
            v,
            out,
            style_fields::OPACITY,
            &mut spec.opacity,
            path,
            "opacity",
        )?;
    }
    style_effects(&mut spec, &style.effects, path, out)?;
    if let Some(animation) = &style.animation {
        out.push(StyleFieldBinding {
            field: style_fields::ANIMATION,
            expr: Expr::String(encode_animation_spec(animation)),
        });
    }
    if let Some(marquee) = &style.marquee {
        // Pinned encoding: `speed:<f>:gap:<f>:delay:<f>:edgeFade:<f>`
        // plus `playing:<bool>` when the playing expression is a
        // literal; dynamic playing rides as its own StyleField (54).
        let (constant_text, playing_expr) = match marquee.playing.as_ref() {
            Expr::Bool(value) => (
                format!(
                    "speed:{}:gap:{}:delay:{}:edgeFade:{}:playing:{value}",
                    marquee.speed, marquee.gap, marquee.delay, marquee.edge_fade
                ),
                None,
            ),
            other => (
                format!(
                    "speed:{}:gap:{}:delay:{}:edgeFade:{}",
                    marquee.speed, marquee.gap, marquee.delay, marquee.edge_fade
                ),
                Some(other.clone()),
            ),
        };
        out.push(StyleFieldBinding {
            field: style_fields::MARQUEE,
            expr: Expr::String(constant_text),
        });
        if let Some(playing) = playing_expr {
            out.push(StyleFieldBinding {
                field: style_fields::MARQUEE_PLAYING,
                expr: playing,
            });
        }
    }
    Ok(spec)
}

#[allow(clippy::field_reassign_with_default)]
fn text_style_spec(
    style: &TextStyle,
    path: &str,
    out: &mut Vec<StyleFieldBinding>,
) -> Result<StyleSpec, PortableCompileError> {
    let mut spec = StyleSpec::default();
    spec.alignment = style.alignment.map(|a| match a {
        TextAlignment::Leading => 0,
        TextAlignment::Center => 1,
        TextAlignment::Trailing => 2,
    });
    if let Some(v) = &style.color {
        style_color_field(
            v,
            out,
            style_fields::TEXT_COLOR,
            &mut spec.text_color,
            path,
            "text color",
        )?;
    }
    if let Some(v) = &style.font_size {
        style_number_field(
            v,
            out,
            style_fields::FONT_SIZE,
            &mut spec.font_size,
            path,
            "font size",
        )?;
    }
    spec.font_style = style.font_style.map(|f| f as u8);
    spec.font_design = style.font_design.map(|d| d as u8);
    spec.font_family = style.font_family.clone();
    spec.font_weight = style.font_weight.map(|w| match w {
        FontWeight::Normal => 0,
        FontWeight::Medium => 1,
        FontWeight::Semibold => 2,
        FontWeight::Bold => 3,
    });
    if let Some(v) = &style.opacity {
        style_number_field(
            v,
            out,
            style_fields::OPACITY,
            &mut spec.opacity,
            path,
            "opacity",
        )?;
    }
    if let Some(v) = &style.line_limit {
        style_int_field(
            v,
            out,
            style_fields::LINE_LIMIT,
            &mut spec.line_limit,
            &Expr::Bool(false),
        );
    }
    if let Some(v) = &style.line_height {
        style_number_field(
            v,
            out,
            style_fields::LINE_HEIGHT,
            &mut spec.line_height,
            path,
            "line height",
        )?;
    }
    if let Some(v) = &style.letter_spacing {
        style_number_field(
            v,
            out,
            style_fields::LETTER_SPACING,
            &mut spec.letter_spacing,
            path,
            "letter spacing",
        )?;
    }
    style_bool_field(
        &style.strikethrough,
        out,
        style_fields::STRIKETHROUGH,
        &mut spec.strikethrough,
        path,
        "strikethrough",
    )?;
    style_bool_field(
        &style.italic,
        out,
        style_fields::ITALIC,
        &mut spec.italic,
        path,
        "italic",
    )?;
    style_bool_field(
        &style.underline,
        out,
        style_fields::UNDERLINE,
        &mut spec.underline,
        path,
        "underline",
    )?;
    spec.selectable = style.selectable;
    style_effects(&mut spec, &style.effects, path, out)?;
    if let Some(reveal) = &style.reveal {
        // Pinned encoding: timing constants ride the code-52 string;
        // active/playing/enabled/segments/position/seek expressions
        // ride their own StyleField codes when they are not literals.
        out.push(StyleFieldBinding {
            field: style_fields::TEXT_REVEAL,
            expr: Expr::String({
                let segment_text = format!("{:?}", reveal.segment_type);
                format!(
                    "dimOpacity:{}:leadTime:{}:targetOffset:{}:smoothingDuration:{}:{}",
                    reveal.dim_opacity,
                    reveal.lead_time,
                    reveal.target_offset,
                    reveal.smoothing_duration,
                    segment_text
                )
            }),
        });
        out.push(StyleFieldBinding {
            field: style_fields::REVEAL_ACTIVE,
            expr: reveal.is_active.clone(),
        });
        out.push(StyleFieldBinding {
            field: style_fields::REVEAL_PLAYING,
            expr: reveal.is_playing.clone(),
        });
        out.push(StyleFieldBinding {
            field: style_fields::REVEAL_ENABLED,
            expr: reveal.reveal_enabled.clone(),
        });
        out.push(StyleFieldBinding {
            field: style_fields::REVEAL_SEGMENTS,
            expr: reveal.segments.clone(),
        });
        out.push(StyleFieldBinding {
            field: style_fields::REVEAL_POSITION,
            expr: reveal.position.clone(),
        });
        out.push(StyleFieldBinding {
            field: style_fields::REVEAL_SEEK_REVISION,
            expr: reveal.seek_revision.clone(),
        });
    }
    if let Some(flow) = &style.number_flow {
        out.push(StyleFieldBinding {
            field: style_fields::NUMBER_FLOW,
            expr: Expr::String(format!(
                "format:{:?}:currency:{}:minDigits:{}:maxDigits:{}:anim:{}",
                flow.format,
                flow.currency_code.as_deref().unwrap_or(""),
                flow.minimum_fraction_digits.map_or(-1, i16::from),
                flow.maximum_fraction_digits.map_or(-1, i16::from),
                encode_animation_spec(&flow.animation)
            )),
        });
    }
    Ok(spec)
}

/// Push a style constant when `spec` is non-default; returns its pool index.
fn style_argument(
    spec: &StyleSpec,
    constants: &mut Vec<Constant>,
    path: &str,
) -> Result<Option<TypedNodeValue>, PortableCompileError> {
    if spec.is_default() {
        return Ok(None);
    }
    spec.validate()
        .map_err(|why| unsupported(path, "style", why))?;
    Ok(Some(TypedNodeValue::Constant(push_constant(
        constants,
        Constant::Style(spec.clone()),
        path,
    )?)))
}

/// Lower one dynamic style-field expression to exactly one scalar
/// render value. A `Conditional` (the computed-color shape,
/// `cond ? a : b`) lowers to the ABI 9 `Conditional` node value with
/// each arm lowered recursively, so hosts evaluate the arm per render;
/// every other shape delegates to `lower_render_value` unchanged.
#[allow(clippy::too_many_arguments)]
fn lower_style_field_value(
    expression: &Expr,
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    mode: BindingMode,
    scope: &RenderScope,
) -> Result<(TypedNodeValue, Vec<BindingId>), PortableCompileError> {
    match expression {
        Expr::Located { expression, .. } => lower_style_field_value(
            expression,
            path,
            states,
            function_infos,
            constants,
            types,
            extractions,
            mode,
            scope,
        ),
        Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            let (condition_value, mut ids) = lower_style_field_value(
                condition,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            let (then, then_ids) = lower_style_field_value(
                then_value,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            let (else_value, else_ids) = lower_style_field_value(
                else_value,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            for id in then_ids.into_iter().chain(else_ids) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            Ok((
                TypedNodeValue::Conditional {
                    condition: Box::new(condition_value),
                    then_value: Box::new(then),
                    else_value: Box::new(else_value),
                },
                ids,
            ))
        }
        _ => {
            let (values, value_bindings, _) = lower_render_value(
                expression,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            let [value] = values.as_slice() else {
                return Err(unsupported(
                    path,
                    "dynamic style value",
                    "dynamic style expressions must lower to exactly one scalar render value",
                ));
            };
            Ok((value.clone(), value_bindings))
        }
    }
}

/// Lower collected dynamic style fields to trailing `StyleField`
/// node arguments (ABI 8), returning arguments and binding ids to
/// merge into the styled node.
#[allow(clippy::too_many_arguments)]
fn lower_style_field_arguments(
    bindings: &[StyleFieldBinding],
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    mode: BindingMode,
    scope: &RenderScope,
) -> Result<(Vec<TypedNodeValue>, Vec<BindingId>), PortableCompileError> {
    let mut arguments = Vec::with_capacity(bindings.len());
    let mut ids = Vec::new();
    for binding in bindings {
        let (value, value_bindings) = lower_style_field_value(
            &binding.expr,
            path,
            states,
            function_infos,
            constants,
            types,
            extractions,
            mode,
            scope,
        )?;
        arguments.push(TypedNodeValue::StyleField {
            field: binding.field,
            value: Box::new(value),
        });
        for id in value_bindings {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    Ok((arguments, ids))
}

fn merged_states(
    states: &BTreeMap<String, StateInfo>,
    scope: &RenderScope,
) -> BTreeMap<String, StateInfo> {
    let mut merged = states.clone();
    merged.extend(
        scope
            .locals
            .iter()
            .map(|(name, info)| (name.clone(), info.clone())),
    );
    merged
}

/// Stable token for a ComponentRef stored in a state slot: derived
/// from the slot identity so state initializers and render-node
/// attachment agree without threading creation expressions through
/// render lowering.
fn component_ref_state_token(state_id: u32) -> i64 {
    let token = stable_u64(&format!("component-ref-state::{state_id}")) as i64;
    if token == 0 { 1 } else { token }
}

/// Resolve a `ref:` expression to its trailing render-token argument.
fn component_ref_render_token(
    expression: &Expr,
    states: &BTreeMap<String, StateInfo>,
    scope: &RenderScope,
    constants: &mut Vec<Constant>,
    path: &str,
) -> Result<TypedNodeValue, PortableCompileError> {
    let token = match expression {
        Expr::Located { expression, .. } => {
            return component_ref_render_token(expression, states, scope, constants, path);
        }
        Expr::State(name, _) => {
            let merged = merged_states(states, scope);
            let info = merged.get(name).ok_or_else(|| {
                unsupported(
                    path,
                    "component handle",
                    &format!("component handle state `{name}` is not declared"),
                )
            })?;
            component_ref_state_token(info.id.0)
        }
        Expr::Local(name, _) => match scope.props.get(name) {
            Some(prop) => {
                return component_ref_render_token(prop, states, scope, constants, path);
            }
            None => {
                return Err(unsupported(
                    path,
                    "component handle",
                    &format!(
                        "component handle local `{name}` has no portable render token; handles must originate from a declared state or a creation site"
                    ),
                ));
            }
        },
        Expr::ComponentRefCreate {
            namespace,
            name,
            identity,
        } => component_ref_token(namespace, name, identity),
        _ => {
            return Err(unsupported(
                path,
                "component handle",
                "component handle expression has no portable render token",
            ));
        }
    };
    Ok(TypedNodeValue::Constant(push_constant(
        constants,
        Constant::I64(token),
        path,
    )?))
}

/// Substitute a direct outer-prop read (possibly `Located`-wrapped) with
/// the outer prop's call-site expression. Compound expressions are cloned
/// unchanged and fail closed at their inner use site if unresolved.
fn substitute_outer_prop(expression: &Expr, scope: &RenderScope) -> Expr {
    match expression {
        Expr::State(name, _) => match scope.props.get(name) {
            Some(prop) if !matches!(prop, Expr::State(p, _) if p == name) => prop.clone(),
            _ => expression.clone(),
        },
        Expr::Located {
            source_file,
            source_span,
            expression: inner,
        } => Expr::Located {
            source_file: source_file.clone(),
            source_span: *source_span,
            expression: Box::new(substitute_outer_prop(inner, scope)),
        },
        other => other.clone(),
    }
}

/// Edge insets with dynamic edges collected as StyleField bindings
/// (ABI 8 codes `base..base+3`); dynamic edges contribute 0.0 to the
/// static array and are overridden per-edge by the host.
fn edge_insets_fields(
    insets: &nexa_ir::EdgeInsets,
    base_code: u8,
    out: &mut Vec<StyleFieldBinding>,
    path: &str,
) -> Result<[f64; 4], PortableCompileError> {
    fn edge(
        value: &Option<NumberExpression>,
        code: u8,
        out: &mut Vec<StyleFieldBinding>,
        path: &str,
        what: &str,
    ) -> Result<f64, PortableCompileError> {
        match value {
            Some(NumberExpression::Static(v)) if v.is_finite() && v.abs() <= 1_000_000.0 => {
                Ok(f64::from(*v))
            }
            Some(NumberExpression::Static(_)) => Err(unsupported(
                path,
                what,
                "style number must be finite and within portable bounds",
            )),
            Some(NumberExpression::Dynamic(expr)) => {
                out.push(StyleFieldBinding {
                    field: code,
                    expr: (**expr).clone(),
                });
                Ok(0.0)
            }
            None => Ok(0.0),
        }
    }
    Ok([
        edge(&insets.top, base_code, out, path, "inset top")?,
        edge(&insets.bottom, base_code + 1, out, path, "inset bottom")?,
        edge(&insets.leading, base_code + 2, out, path, "inset leading")?,
        edge(&insets.trailing, base_code + 3, out, path, "inset trailing")?,
    ])
}

/// Synthesize one lifecycle hook entry function (ABI 8): node-level
/// OnAppear/OnDisappear/OnFocus/OnBlur/OnActive/OnInactive/OnBackground
/// markers and per-instance component hooks. The function is referenced
/// from an `Other` lifecycle-tagged template node (tags 20..=27) so
/// hosts can discover it per instance; bodies resolve through the
/// current render scope (props + scoped locals).
#[allow(clippy::too_many_arguments)]
fn synthesize_render_hook(
    name: String,
    is_async: bool,
    actions: &[Action],
    path: &str,
    app_name: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    functions: &mut Vec<FunctionBody>,
    types: &mut PortableTypes,
    scope: &RenderScope,
) -> Result<FunctionId, PortableCompileError> {
    synthesize_render_hook_with_params(
        name,
        is_async,
        Vec::new(),
        actions,
        path,
        app_name,
        states,
        function_infos,
        constants,
        functions,
        types,
        scope,
    )
}

#[allow(clippy::too_many_arguments)]
fn synthesize_render_hook_with_params(
    name: String,
    is_async: bool,
    parameters: Vec<nexa_ir::FunctionParameter>,
    actions: &[Action],
    path: &str,
    app_name: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    functions: &mut Vec<FunctionBody>,
    types: &mut PortableTypes,
    scope: &RenderScope,
) -> Result<FunctionId, PortableCompileError> {
    let hook_id = FunctionId(stable_u32(&format!("{app_name}::function::{name}")));
    if function_infos.values().any(|info| info.id == hook_id)
        || functions.iter().any(|existing| existing.id == hook_id)
    {
        return Err(unsupported(
            path,
            "lifecycle hook identity",
            "stable function ID collision",
        ));
    }
    let (resolved_async, resolved_actions) = if is_async {
        (true, actions.to_vec())
    } else if let [
        Action::TaskLaunch {
            handle: None,
            executor: TaskExecutor::Main,
            actions: launched_actions,
        },
    ] = actions
    {
        (true, launched_actions.clone())
    } else {
        (false, actions.to_vec())
    };
    let function = Function {
        name: name.clone(),
        receiver: None,
        class_initializers: Vec::new(),
        is_async: resolved_async,
        is_throwing: false,
        failure_type: None,
        parameters: parameters.clone(),
        locals: Vec::new(),
        return_type: Type::Void,
        body: Expr::Bool(false),
        body_actions: Some(resolved_actions),
    };
    if resolved_async {
        validate_async_body(&function, false)?;
    }
    let mut arg_regs = Vec::with_capacity(parameters.len());
    for param in &parameters {
        let reg = types.register_type(&param.ty).ok_or_else(|| {
            unsupported(path, "hook parameter", "parameter type is not portable")
        })?;
        arg_regs.push(reg);
    }
    let info = FunctionInfo {
        id: hook_id,
        arguments: arg_regs,
        result: None,
        failure: None,
        task_body: None,
    };
    let mut lowerer = FunctionLowerer::new(
        &function,
        &info,
        function_infos,
        states,
        app_name,
        constants,
        types,
    )?;
    for param in &parameters {
        lowerer.used_parameters.insert(param.name.clone());
    }
    lowerer.scoped_states = scope.locals.clone();
    lowerer.props = scope.props.clone();
    lowerer.derived_by_binding = scope.deriveds.clone();
    lowerer.with_scope_navigation(scope);
    functions.push(lowerer.lower()?);
    functions.extend(lowerer.extra_functions);
    Ok(hook_id)
}

/// Resolve a FastList/ForEach collection expression to its
/// state-rooted list path (direct state, prop, or field/index path).
/// Collections that do not resolve to a state path (computed lists,
/// function results) fail closed: row extractions need a base slot.
fn collection_state_path(
    collection: &Expr,
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    types: &mut PortableTypes,
    scope: &RenderScope,
) -> Result<ResolvedStatePath, PortableCompileError> {
    let resolved = resolve_state_path(collection, states, types, path, scope)?
        .filter(|resolved| matches!(resolved.result_type, RegisterType::List(_)))
        .ok_or_else(|| {
            unsupported(
                path,
                "collection binding",
                "collection must resolve to a state-rooted list (direct state, component prop, or field/index read from state)",
            )
        })?;
    Ok(resolved)
}

/// The extraction argument + binding carrying a whole collection value
/// for FastList items/sections and ForEach nodes (ABI 8 tags 12/13/10).
fn collection_argument(
    resolved: &ResolvedStatePath,
    constants: &mut Vec<Constant>,
    extractions: &mut ExtractionRegistry,
    path: &str,
) -> Result<(TypedNodeValue, BindingId), PortableCompileError> {
    extractions.register(
        &resolved.state,
        BindingMode::Canonical,
        &resolved.steps,
        None,
        resolved.result_type.clone(),
        resolved.result_type_id,
        constants,
        path,
    )
}

/// Sectioned-list options supported by the portable subset (ABI 8):
/// defaults only, mirroring `validate_count_list_common`.
fn validate_section_list_common(
    common: &nexa_ir::SectionedListCommon,
    path: &str,
) -> Result<(), PortableCompileError> {
    if let Some(extent) = common.item_extent
        && !(extent.is_finite() && extent > 0.0)
    {
        return Err(unsupported(
            path,
            "FastList sections options",
            "dynamic or non-positive rowHeight/itemExtent is not supported in the portable render ABI",
        ));
    }
    if let NumberExpression::Static(v) = &common.gap
        && !(v.is_finite() && *v >= 0.0)
    {
        return Err(unsupported(
            path,
            "FastList sections options",
            "negative FastList gap is not supported in the portable render ABI",
        ));
    }
    Ok(())
}

/// Whether `expr` reads the factored SelectionScope binding (possibly
/// `Located`-wrapped).
fn selection_reads_binding(expr: &Expr, binding: &str) -> bool {
    match expr {
        Expr::Located { expression, .. } => selection_reads_binding(expression, binding),
        Expr::Local(name, _) | Expr::State(name, _) => name == binding,
        _ => false,
    }
}

/// Rewrite scalar `Selection` leaves over one factored binding into
/// `When` conditional templates (ABI 8). Only Text/Button render values
/// and Layout children are rewritten; anything else is returned
/// unchanged and fails closed at its own lowering site.
fn transform_selection_nodes(node: &Node, binding: &str, selector: &Expr) -> Vec<Node> {
    fn selection_parts<'a>(
        value: &'a Expr,
        binding: &str,
    ) -> Option<(&'a [nexa_ir::SelectionCase], Option<&'a Expr>)> {
        let unwrapped = match value {
            Expr::Located { expression, .. } => expression.as_ref(),
            other => other,
        };
        let Expr::Selection {
            value: selector_value,
            cases,
            else_value,
            ..
        } = unwrapped
        else {
            return None;
        };
        if !selection_reads_binding(selector_value, binding) {
            return None;
        }
        if cases.iter().any(|case| case.binding.is_some()) {
            return None;
        }
        Some((cases, else_value.as_deref()))
    }
    match node {
        Node::Text { value, style } => {
            if let Some((cases, else_value)) = selection_parts(value, binding) {
                let mut when_cases = Vec::with_capacity(cases.len());
                for case in cases.iter() {
                    when_cases.push(nexa_ir::WhenCase {
                        value: case.value.clone(),
                        body: vec![Node::Text {
                            value: case.result.clone(),
                            style: style.clone(),
                        }],
                    });
                }
                vec![Node::When {
                    value: selector.clone(),
                    cases: when_cases,
                    else_body: else_value.map(|else_expr| {
                        vec![Node::Text {
                            value: else_expr.clone(),
                            style: style.clone(),
                        }]
                    }),
                    transition: None,
                    transition_animation: None,
                }]
            } else {
                vec![node.clone()]
            }
        }
        Node::Button { label, .. } => {
            if let Some((cases, else_value)) = selection_parts(label, binding) {
                let mut when_cases = Vec::with_capacity(cases.len());
                for case in cases.iter() {
                    let mut button = node.clone();
                    if let Node::Button { label: target, .. } = &mut button {
                        *target = case.result.clone();
                    }
                    when_cases.push(nexa_ir::WhenCase {
                        value: case.value.clone(),
                        body: vec![button],
                    });
                }
                let else_body = else_value.map(|else_expr| {
                    let mut button = node.clone();
                    if let Node::Button { label: target, .. } = &mut button {
                        *target = else_expr.clone();
                    }
                    vec![button]
                });
                vec![Node::When {
                    value: selector.clone(),
                    cases: when_cases,
                    else_body,
                    transition: None,
                    transition_animation: None,
                }]
            } else {
                vec![node.clone()]
            }
        }
        Node::Layout {
            kind,
            gap,
            style,
            children,
        } => {
            let mut transformed = Vec::new();
            for child in children {
                transformed.extend(transform_selection_nodes(child, binding, selector));
            }
            vec![Node::Layout {
                kind: *kind,
                gap: gap.clone(),
                style: style.clone(),
                children: transformed,
            }]
        }
        _ => vec![node.clone()],
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_render_node(
    node: &Node,
    path: &str,
    app_name: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    functions: &mut Vec<FunctionBody>,
    output: &mut Vec<RenderNode>,
    node_ids: &mut BTreeSet<NodeId>,
    requires_abi2: &mut bool,
    requires_abi4: &mut bool,
    image_resources: &BTreeMap<String, PortableImageResource>,
    resource_descriptors: &mut BTreeMap<u32, ResourceDescriptor>,
    screens: &[&Screen],
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    row_indexed: bool,
    components: &[Component],
    scope: &RenderScope,
    slot_sink: &mut Vec<StateSlot>,
    binding_sink: &mut Vec<BindingDescriptor>,
    used_state_ids: &mut BTreeSet<StateId>,
    used_binding_ids: &mut BTreeSet<BindingId>,
) -> Result<NodeId, PortableCompileError> {
    let mode = if row_indexed {
        BindingMode::RowIndex
    } else {
        BindingMode::Canonical
    };
    let node_id = NodeId(stable_u64(&format!("{app_name}::{path}")));
    if !node_ids.insert(node_id) {
        return Err(unsupported(
            path,
            "render node identity",
            "stable node identity collision",
        ));
    }
    let rendered = match node {
        Node::Layout {
            kind,
            gap,
            style,
            children,
        } => {
            let mut style_field_bindings: Vec<StyleFieldBinding> = Vec::new();
            let style_spec = view_style_spec(style, path, &mut style_field_bindings)?;
            // Both native AOT backends ignore Stack spacing. Preserve that
            // canonical behavior in .nxb instead of emitting a value that the
            // portable host cannot represent.
            let spacing = if *kind == LayoutKind::Stack {
                0.0
            } else {
                match gap {
                    NumberExpression::Static(value) if value.is_finite() && *value >= 0.0 => {
                        *value as f64
                    }
                    NumberExpression::Static(_) => {
                        return Err(unsupported(
                            path,
                            "layout gap",
                            "gap must be a finite non-negative value",
                        ));
                    }
                    NumberExpression::Dynamic(expr) => {
                        style_field_bindings.push(StyleFieldBinding {
                            field: style_fields::GAP,
                            expr: (**expr).clone(),
                        });
                        0.0
                    }
                }
            };
            let constant = push_constant(constants, Constant::F64(spacing), path)?;
            let child_path_ids = children
                .iter()
                .enumerate()
                .map(|(index, child)| {
                    lower_render_node(
                        child,
                        &format!("{path}.children[{index}]"),
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        row_indexed,
                        components,
                        scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut arguments = vec![TypedNodeValue::Constant(constant)];
            if let Some(style_arg) = style_argument(&style_spec, constants, path)? {
                arguments.push(style_arg);
            }
            let (field_args, field_bindings) = lower_style_field_arguments(
                &style_field_bindings,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            arguments.extend(field_args);
            RenderNode {
                id: node_id,
                kind: match kind {
                    LayoutKind::Column => BuiltinNodeKind::Column,
                    LayoutKind::Row => BuiltinNodeKind::Row,
                    LayoutKind::Stack => BuiltinNodeKind::Stack,
                },
                arguments,
                child_slots: vec![child_path_ids],
                bindings: field_bindings,
                functions: vec![],
            }
        }
        Node::Text { value, style } => {
            let mut style_field_bindings: Vec<StyleFieldBinding> = Vec::new();
            let style_spec = text_style_spec(style, path, &mut style_field_bindings)?;
            let (mut arguments, mut bindings, functions) = lower_render_value(
                value,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            if let Some(style_arg) = style_argument(&style_spec, constants, path)? {
                arguments.push(style_arg);
            }
            let (field_args, field_bindings) = lower_style_field_arguments(
                &style_field_bindings,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            arguments.extend(field_args);
            for binding in field_bindings {
                if !bindings.contains(&binding) {
                    bindings.push(binding);
                }
            }
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Text,
                arguments,
                child_slots: vec![],
                bindings,
                functions,
            }
        }
        Node::Button {
            label,
            icon,
            loading,
            disabled,
            style,
            size,
            shape,
            tint,
            glass,
            accessibility_label,
            actions,
        } => {
            let mut button_field_bindings: Vec<StyleFieldBinding> = Vec::new();
            let button_tint = match tint {
                Some(tint_color) => {
                    let mut tint_spec: Option<StyleColor> = None;
                    style_color_field(
                        tint_color,
                        &mut button_field_bindings,
                        style_fields::TINT,
                        &mut tint_spec,
                        path,
                        "Button tint",
                    )?;
                    tint_spec
                }
                None => None,
            };
            let button_spec = StyleSpec {
                button_style: style.map(|s| match s {
                    ButtonStyle::BorderedProminent => 0,
                    ButtonStyle::Bordered => 1,
                    ButtonStyle::Borderless => 2,
                    ButtonStyle::Plain => 3,
                }),
                button_size: size.map(|s| match s {
                    ButtonSize::Small => 0,
                    ButtonSize::Regular => 1,
                    ButtonSize::Large => 2,
                }),
                button_shape: shape.map(|s| match s {
                    ButtonShape::Capsule => StyleButtonShape::Capsule,
                    ButtonShape::Circle => StyleButtonShape::Circle,
                    ButtonShape::Rounded(radius) => StyleButtonShape::Rounded(f64::from(radius)),
                }),
                tint: button_tint,
                glass: *glass,
                ..StyleSpec::default()
            };
            let contract = component_contract(NodeKind::Button);
            if contract.arguments.first().map(|argument| argument.name) != Some("label")
                || contract.bindings.len() != 1
                || contract.bindings.first().map(|binding| binding.property) != Some("actions")
                || contract
                    .bindings
                    .first()
                    .is_some_and(|binding| !binding.parameters.is_empty())
            {
                return Err(PortableCompileError::InvalidProgram(
                    "Button contract must declare `label` first and its zero-argument `actions` event binding".to_owned(),
                ));
            }
            let (mut arguments, mut bindings) = if mode == BindingMode::Canonical {
                let (v, b) = lower_single_render_value(
                    label,
                    &Type::String,
                    path,
                    states,
                    function_infos,
                    constants,
                    types,
                    extractions,
                    scope,
                )?;
                (vec![v], b)
            } else {
                let (v, b, _) = lower_render_value(
                    label,
                    path,
                    states,
                    function_infos,
                    constants,
                    types,
                    extractions,
                    mode,
                    scope,
                )?;
                (v, b)
            };
            let merged = merged_states(states, scope);
            if arguments.len() != 1
                || !render_value_matches(
                    &arguments[0],
                    &RegisterType::String,
                    &merged,
                    constants,
                    extractions,
                )
            {
                return Err(unsupported(
                    path,
                    "Button label",
                    "label must be a String constant, direct String app-state binding, or scalar extraction binding",
                ));
            }
            if icon.is_some()
                || loading.is_some()
                || disabled.is_some()
                || accessibility_label.is_some()
            {
                let mut mask = 0i64;
                let icon_val = if let Some(icon_expr) = icon {
                    mask |= 1;
                    let unwrapped = match icon_expr {
                        Expr::Located { expression, .. } => expression.as_ref(),
                        other => other,
                    };
                    if let Expr::Icon(spec) = unwrapped {
                        let c = push_constant(
                            constants,
                            Constant::String(portable_widgets::encode_icon_spec_string(spec)),
                            &format!("{path}.icon"),
                        )?;
                        TypedNodeValue::Constant(c)
                    } else {
                        let (v, b) = lower_single_render_value(
                            icon_expr,
                            &Type::Icon,
                            &format!("{path}.icon"),
                            states,
                            function_infos,
                            constants,
                            types,
                            extractions,
                            scope,
                        )?;
                        for bid in b {
                            if !bindings.contains(&bid) {
                                bindings.push(bid);
                            }
                        }
                        v
                    }
                } else {
                    let c = push_constant(constants, Constant::String(String::new()), path)?;
                    TypedNodeValue::Constant(c)
                };
                let loading_val = if let Some(loading_expr) = loading {
                    mask |= 2;
                    let (v, b) = lower_bool_expr(
                        loading_expr,
                        &format!("{path}.loading"),
                        states,
                        function_infos,
                        constants,
                        types,
                        extractions,
                        scope,
                    )?;
                    for bid in b {
                        if !bindings.contains(&bid) {
                            bindings.push(bid);
                        }
                    }
                    v
                } else {
                    TypedNodeValue::Bool(false)
                };
                let disabled_val = if let Some(disabled_expr) = disabled {
                    mask |= 4;
                    let (v, b) = lower_bool_expr(
                        disabled_expr,
                        &format!("{path}.disabled"),
                        states,
                        function_infos,
                        constants,
                        types,
                        extractions,
                        scope,
                    )?;
                    for bid in b {
                        if !bindings.contains(&bid) {
                            bindings.push(bid);
                        }
                    }
                    v
                } else {
                    TypedNodeValue::Bool(false)
                };
                let a11y_val = if let Some(a11y_expr) = accessibility_label {
                    mask |= 8;
                    let (v, b) = lower_single_render_value(
                        a11y_expr,
                        &Type::String,
                        &format!("{path}.accessibility_label"),
                        states,
                        function_infos,
                        constants,
                        types,
                        extractions,
                        scope,
                    )?;
                    for bid in b {
                        if !bindings.contains(&bid) {
                            bindings.push(bid);
                        }
                    }
                    v
                } else {
                    let c = push_constant(constants, Constant::String(String::new()), path)?;
                    TypedNodeValue::Constant(c)
                };
                arguments.extend([
                    TypedNodeValue::I64(80),
                    TypedNodeValue::I64(mask),
                    icon_val,
                    loading_val,
                    disabled_val,
                    a11y_val,
                ]);
            }
            if let Some(style_arg) = style_argument(&button_spec, constants, path)? {
                arguments.push(style_arg);
            }
            let (field_args, field_bindings) = lower_style_field_arguments(
                &button_field_bindings,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            arguments.extend(field_args);
            for binding in field_bindings {
                if !bindings.contains(&binding) {
                    bindings.push(binding);
                }
            }

            let action_name = format!("{app_name}::button-action::{path}");
            let action_id = FunctionId(stable_u32(&action_name));
            if function_infos.values().any(|info| info.id == action_id)
                || functions.iter().any(|existing| existing.id == action_id)
            {
                return Err(unsupported(
                    path,
                    "Button action identity",
                    "stable function ID collision",
                ));
            }
            // ABI 9 row-argument channel (host dispatch convention):
            // a Button action lowered inside a collection row declares
            // hidden parameters in this exact order — [row item,
            // row index (when bound), section index (sections only)] —
            // typed by the section-5 function signature. Hosts invoking
            // the function for a rendered row MUST supply the row
            // element value, the row index, and the section index in
            // that order (FastList `items:`/ForEach: item+index;
            // `sections:`: item+index+section). Buttons outside rows
            // keep the historical zero-argument entry shape.
            let row_parameters: Vec<(String, Type, RegisterType)> = match &scope.row_item {
                Some(row) => {
                    let mut parameters = Vec::new();
                    if !row.name.is_empty() {
                        parameters.push((
                            row.name.clone(),
                            row.element_ir_type.clone(),
                            row.element_type.clone(),
                        ));
                    }
                    if let Some(index_name) = &row.index_name {
                        parameters.push((
                            index_name.clone(),
                            Type::Numeric(NumericType::Int32),
                            RegisterType::I32,
                        ));
                    }
                    if let Some(section_name) = &row.section_name {
                        parameters.push((
                            section_name.clone(),
                            Type::Numeric(NumericType::Int32),
                            RegisterType::I32,
                        ));
                    }
                    parameters
                }
                None => Vec::new(),
            };
            let row_function_parameters: Vec<nexa_ir::FunctionParameter> = row_parameters
                .iter()
                .map(|(name, ty, _)| nexa_ir::FunctionParameter {
                    name: name.clone(),
                    ty: ty.clone(),
                })
                .collect();
            let (action_is_async, action_body) = match actions.as_slice() {
                [
                    Action::TaskLaunch {
                        handle: None,
                        executor: TaskExecutor::Main,
                        actions: launched_actions,
                    },
                ] => {
                    let candidate = Function {
                        name: action_name.clone(),
                        receiver: None,
                        class_initializers: Vec::new(),
                        is_async: true,
                        is_throwing: false,
                        failure_type: None,
                        parameters: row_function_parameters.clone(),
                        locals: Vec::new(),
                        return_type: Type::Void,
                        body: Expr::Bool(false),
                        body_actions: Some(launched_actions.clone()),
                    };
                    validate_async_body(&candidate, false)?;
                    (true, launched_actions.clone())
                }
                // ABI 8: sole handle/non-Main launches and launches
                // among other actions fall through to the synchronous
                // action path, which lowers them through `SpawnTask`
                // (non-Main executors fail precisely there). The
                // historical sole handle-less Main launch above stays
                // an async entry function for wire compatibility.
                _ => (false, actions.clone()),
            };
            let action_function = Function {
                name: action_name,
                receiver: None,
                class_initializers: Vec::new(),
                is_async: action_is_async,
                is_throwing: false,
                failure_type: None,
                parameters: row_function_parameters,
                locals: Vec::new(),
                return_type: Type::Void,
                body: Expr::Bool(false),
                body_actions: Some(action_body),
            };
            let action_info = FunctionInfo {
                id: action_id,
                arguments: row_parameters.iter().map(|(_, _, ty)| ty.clone()).collect(),
                result: None,
                failure: None,
                task_body: None,
            };
            let mut action_lowerer = FunctionLowerer::new(
                &action_function,
                &action_info,
                function_infos,
                states,
                app_name,
                constants,
                types,
            )?;
            // Row parameters are host-supplied, not source parameters:
            // reading them is optional, so the unused-parameter gate
            // must not reject actions that ignore index/section.
            for (name, _, _) in &row_parameters {
                action_lowerer.used_parameters.insert(name.clone());
            }
            action_lowerer.scoped_states = scope.locals.clone();
            action_lowerer.props = scope.props.clone();
            action_lowerer.derived_by_binding = scope.deriveds.clone();
            action_lowerer.with_scope_navigation(scope);
            let body = action_lowerer.lower()?;
            let spawned = action_lowerer.extra_functions;
            functions.push(body);
            functions.extend(spawned);
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Button,
                arguments,
                child_slots: vec![],
                bindings,
                // The label path above accepts only constants or direct state
                // bindings, so this is the node's only function dependency:
                // its zero-argument `actions` event handler.
                functions: vec![action_id],
            }
        }
        Node::NavigationLink {
            destination,
            arguments,
            guard,
            presentation,
            detents,
            transition,
            animation,
            children,
        } => {
            *requires_abi2 = true;
            // ABI 8: destination arguments ride as trailing render
            // values after the destination I64, in destination-parameter
            // declaration order (the order semantic lowering emits).
            // The host session resolves them into the destination
            // screen's parameter slots before mount.
            if !arguments.is_empty()
                && arguments.len()
                    != screens
                        .iter()
                        .find(|screen| screen.id == *destination)
                        .map(|screen| screen.parameters.len())
                        .unwrap_or(usize::MAX)
            {
                return Err(unsupported(
                    path,
                    "NavigationLink arguments",
                    "navigation argument count does not match the destination screen parameters",
                ));
            }
            let mut nav_arguments = vec![TypedNodeValue::I64(i64::from(
                u32::try_from(destination.0).unwrap_or(u32::MAX),
            ))];
            let mut nav_bindings = Vec::new();
            let has_extended_nav = guard.is_some()
                || *presentation != NavigationPresentation::Card
                || !detents.is_empty()
                || transition.is_some()
                || animation.is_some();
            if has_extended_nav {
                let guard_val = if let Some(g) = guard {
                    let (v, b) = lower_bool_expr(
                        g,
                        &format!("{path}.guard"),
                        states,
                        function_infos,
                        constants,
                        types,
                        extractions,
                        scope,
                    )?;
                    for bid in b {
                        if !nav_bindings.contains(&bid) {
                            nav_bindings.push(bid);
                        }
                    }
                    v
                } else {
                    TypedNodeValue::Bool(true)
                };
                let pres_code = match presentation {
                    NavigationPresentation::Card => 0i64,
                    NavigationPresentation::Sheet => 1,
                    NavigationPresentation::FullScreen => 2,
                };
                let detents_csv = detents
                    .iter()
                    .map(|d| format!("{d:?}").to_lowercase())
                    .collect::<Vec<_>>()
                    .join(",");
                let detents_c = push_constant(constants, Constant::String(detents_csv), path)?;
                let trans_str = transition
                    .map(|t| format!("{t:?}").to_lowercase())
                    .unwrap_or_default();
                let trans_c = push_constant(constants, Constant::String(trans_str), path)?;
                let anim_str = animation
                    .as_ref()
                    .map(|a| format!("{a:?}"))
                    .unwrap_or_default();
                let anim_c = push_constant(constants, Constant::String(anim_str), path)?;
                nav_arguments.extend([
                    TypedNodeValue::I64(81),
                    guard_val,
                    TypedNodeValue::I64(pres_code),
                    TypedNodeValue::Constant(detents_c),
                    TypedNodeValue::Constant(trans_c),
                    TypedNodeValue::Constant(anim_c),
                ]);
            }
            for (index, argument) in arguments.iter().enumerate() {
                let (values, bindings, _) = lower_render_value(
                    argument,
                    &format!("{path}.argument[{index}]"),
                    states,
                    function_infos,
                    constants,
                    types,
                    extractions,
                    mode,
                    scope,
                )?;
                nav_arguments.extend(values);
                for binding in bindings {
                    if !nav_bindings.contains(&binding) {
                        nav_bindings.push(binding);
                    }
                }
            }
            let Some(screen) = screens.iter().find(|screen| screen.id == *destination) else {
                return Err(unsupported(
                    path,
                    "NavigationLink destination",
                    "destination ScreenId does not identify a declared screen",
                ));
            };
            let destination_id = u32::try_from(screen.id.0).map_err(|_| {
                unsupported(
                    path,
                    "NavigationLink destination",
                    "destination ScreenId cannot be represented by the portable TemplateId",
                )
            })?;
            let [label_root] = children.as_slice() else {
                return Err(unsupported(
                    path,
                    "NavigationLink label",
                    "the portable NavigationLink requires one label root; wrap multiple label views in a Row, Column, or Stack",
                ));
            };
            let label_start = output.len();
            let label = lower_render_node(
                label_root,
                &format!("{path}.label"),
                app_name,
                states,
                function_infos,
                constants,
                functions,
                output,
                node_ids,
                requires_abi2,
                requires_abi4,
                image_resources,
                resource_descriptors,
                screens,
                types,
                extractions,
                row_indexed,
                components,
                scope,
                slot_sink,
                binding_sink,
                used_state_ids,
                used_binding_ids,
            )?;
            // The navigation control must remain the only hit target.
            if output[label_start..].iter().any(|node| {
                !navigation_link::is_inert_label_node_for_abi(
                    node,
                    constants,
                    UNIVERSAL_OTA_RUNTIME_ABI,
                )
            }) {
                return Err(unsupported(
                    &format!("{path}.label"),
                    "NavigationLink label",
                    "portable labels allow non-interactive visual content; move interactive controls outside the link",
                ));
            }
            let _ = destination_id;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::NavigationLink,
                arguments: nav_arguments,
                child_slots: vec![vec![label]],
                bindings: nav_bindings,
                functions: vec![],
            }
        }
        Node::FastList { plan } => {
            *requires_abi2 = true;
            // ABI 8 collection/section plans: wire shape is
            // FastList arguments [collection extraction, I64(12|13)]
            // with the row template in child_slots[0] (sections pin the
            // header template in child_slots[0] and rows in [1]). Row
            // item reads resolve through item/section-item extractions.
            match plan.as_ref() {
                ListPlan::Items {
                    collection,
                    element_type,
                    item,
                    common,
                } => {
                    validate_count_list_common_key(common, path, true)?;
                    if common.children.len() != 1 {
                        return Err(unsupported(
                            path,
                            "FastList row template",
                            "a collection FastList requires exactly one row-template root",
                        ));
                    }
                    let resolved = collection_state_path(collection, path, states, types, scope)?;
                    let RegisterType::List(element_ty) = resolved.result_type.clone() else {
                        return Err(unsupported(
                            path,
                            "FastList items",
                            "collection must resolve to a list value",
                        ));
                    };
                    let element_type_id = types
                        .descriptor_id(element_type)
                        .unwrap_or_else(|| types.descriptor_id_for_register_type(&element_ty));
                    let (collection_arg, collection_binding) =
                        collection_argument(&resolved, constants, extractions, path)?;
                    let mut row_scope = scope.clone();
                    row_scope.row_item = Some(RowItemScope {
                        name: item.clone(),
                        index_name: Some(common.index.clone()),
                        section_name: None,
                        collection_state: resolved.state.clone(),
                        collection_steps: resolved.steps.clone(),
                        element_type: *element_ty,
                        element_ir_type: element_type.clone(),
                        element_type_id,
                        mode: BindingMode::Item,
                    });
                    let row = lower_render_node(
                        &common.children[0],
                        &format!("{path}.row"),
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        true,
                        components,
                        &row_scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                    )?;
                    // ABI 12 tags: 12 items-vertical, 14 items-horizontal.
                    let items_tag = if matches!(common.axis, ListAxis::Horizontal) {
                        14
                    } else {
                        12
                    };
                    let mut list_arguments = vec![collection_arg, TypedNodeValue::I64(items_tag)];
                    let mut list_bindings = vec![collection_binding];
                    let mut list_functions = Vec::new();
                    let mut list_slots = vec![vec![row]];
                    append_fast_list_options_arguments(
                        common,
                        &mut list_arguments,
                        constants,
                        path,
                    )?;
                    if let Some(component_ref) = &common.component_ref {
                        list_arguments.push(component_ref_render_token(
                            component_ref,
                            states,
                            scope,
                            constants,
                            path,
                        )?);
                    }
                    let ext_input = FastListExtInput {
                        scroll_enabled: common.scroll_enabled.as_ref(),
                        gap: &common.gap,
                        scroll_position: common.scroll_position.as_deref(),
                        on_end_reached: common.on_end_reached.as_deref(),
                        on_scroll: common.on_scroll.as_deref(),
                        on_scroll_begin_drag: common.on_scroll_begin_drag.as_deref(),
                        on_move: common.on_move.as_ref(),
                        swipe_actions: common.swipe_actions.as_ref(),
                        sticky_header: common.sticky_header.as_deref(),
                        refresh: common.refresh.as_ref(),
                    };
                    append_fast_list_extended_options(
                        &ext_input,
                        &mut list_arguments,
                        &mut list_bindings,
                        &mut list_functions,
                        &mut list_slots,
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        components,
                        scope,
                        &row_scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                        path,
                    )?;
                    output.push(RenderNode {
                        id: node_id,
                        kind: BuiltinNodeKind::FastList,
                        arguments: list_arguments,
                        child_slots: list_slots,
                        bindings: list_bindings,
                        functions: list_functions,
                    });
                    return Ok(node_id);
                }
                ListPlan::Sections {
                    collection,
                    element_type,
                    section,
                    item,
                    common,
                } => {
                    validate_section_list_common(common, path)?;
                    if common.children.len() != 1 {
                        return Err(unsupported(
                            path,
                            "FastList row template",
                            "a sectioned FastList requires exactly one row-template root",
                        ));
                    }
                    let resolved = collection_state_path(collection, path, states, types, scope)?;
                    let RegisterType::List(section_ty) = resolved.result_type.clone() else {
                        return Err(unsupported(
                            path,
                            "FastList sections",
                            "section collection must resolve to a list of lists",
                        ));
                    };
                    let RegisterType::List(row_ty) = *section_ty else {
                        return Err(unsupported(
                            path,
                            "FastList sections",
                            "section collection must resolve to a list of lists",
                        ));
                    };
                    let row_type_id = types.descriptor_id_for_register_type(&row_ty);
                    let (collection_arg, collection_binding) =
                        collection_argument(&resolved, constants, extractions, path)?;
                    // Header template (child slot 0): section binding
                    // reads resolve to the section index value.
                    let mut header_scope = scope.clone();
                    header_scope.section_name = Some((section.clone(), resolved.state.clone()));
                    let mut header_ids = Vec::new();
                    if let Some(header_children) = &common.section_header {
                        for (index, child) in header_children.iter().enumerate() {
                            header_ids.push(lower_render_node(
                                child,
                                &format!("{path}.section_header[{index}]"),
                                app_name,
                                states,
                                function_infos,
                                constants,
                                functions,
                                output,
                                node_ids,
                                requires_abi2,
                                requires_abi4,
                                image_resources,
                                resource_descriptors,
                                screens,
                                types,
                                extractions,
                                false,
                                components,
                                &header_scope,
                                slot_sink,
                                binding_sink,
                                used_state_ids,
                                used_binding_ids,
                            )?);
                        }
                    }
                    let mut row_scope = scope.clone();
                    row_scope.row_item = Some(RowItemScope {
                        name: item.clone(),
                        index_name: Some(common.index.clone()),
                        section_name: Some(section.clone()),
                        collection_state: resolved.state.clone(),
                        collection_steps: resolved.steps.clone(),
                        element_type: *row_ty,
                        element_ir_type: element_type.clone(),
                        element_type_id: row_type_id,
                        mode: BindingMode::SectionItem,
                    });
                    let row = lower_render_node(
                        &common.children[0],
                        &format!("{path}.row"),
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        true,
                        components,
                        &row_scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                    )?;
                    let mut list_arguments = vec![collection_arg, TypedNodeValue::I64(13)];
                    let mut list_bindings = vec![collection_binding];
                    let mut list_functions = Vec::new();
                    let mut list_slots = vec![header_ids, vec![row]];
                    append_section_list_options_arguments(
                        common,
                        &mut list_arguments,
                        constants,
                        path,
                    )?;
                    if let Some(component_ref) = &common.component_ref {
                        list_arguments.push(component_ref_render_token(
                            component_ref,
                            states,
                            scope,
                            constants,
                            path,
                        )?);
                    }
                    let ext_input = FastListExtInput {
                        scroll_enabled: common.scroll_enabled.as_ref(),
                        gap: &common.gap,
                        scroll_position: None,
                        on_end_reached: None,
                        on_scroll: None,
                        on_scroll_begin_drag: None,
                        on_move: None,
                        swipe_actions: common.swipe_actions.as_ref(),
                        sticky_header: None,
                        refresh: common.refresh.as_ref(),
                    };
                    append_fast_list_extended_options(
                        &ext_input,
                        &mut list_arguments,
                        &mut list_bindings,
                        &mut list_functions,
                        &mut list_slots,
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        components,
                        scope,
                        &row_scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                        path,
                    )?;
                    output.push(RenderNode {
                        id: node_id,
                        kind: BuiltinNodeKind::FastList,
                        arguments: list_arguments,
                        child_slots: list_slots,
                        bindings: list_bindings,
                        functions: list_functions,
                    });
                    return Ok(node_id);
                }
                ListPlan::Count { count, common } => {
                    let _ = (count, common);
                }
            }
            let ListPlan::Count { count, common } = plan.as_ref() else {
                unreachable!("non-count plans returned above");
            };
            validate_count_list_common(common, path)?;
            if common.children.len() != 1 {
                return Err(unsupported(
                    path,
                    "FastList row template",
                    "a count-based FastList requires exactly one row-template root",
                ));
            }
            let (mut arguments, mut bindings, value_functions) = lower_render_value(
                count,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            let merged = merged_states(states, scope);
            if arguments.len() != 1
                || !render_value_matches(
                    &arguments[0],
                    &RegisterType::I32,
                    &merged,
                    constants,
                    extractions,
                )
                || !value_functions.is_empty()
            {
                return Err(unsupported(
                    path,
                    "FastList count",
                    "count must be an Int32 constant, direct Int32 app-state binding, or Int32 extraction binding",
                ));
            }
            if let TypedNodeValue::Constant(index) = &arguments[0] {
                let Some(Constant::I32(count)) = constants.get(*index as usize) else {
                    return Err(unsupported(
                        path,
                        "FastList count",
                        "count must be an Int32 constant or direct Int32 app-state binding",
                    ));
                };
                if !(0..=100_000).contains(count) {
                    return Err(unsupported(
                        path,
                        "FastList count",
                        "constant count must be between 0 and 100,000",
                    ));
                }
            }
            let anchor_state = if let Some(s) = scope
                .locals
                .values()
                .next()
                .or_else(|| states.values().next())
                .cloned()
            {
                s
            } else {
                let anchor_id = StateId(stable_u32(&format!("{app_name}::__portable_row_anchor")));
                let anchor_binding =
                    BindingId(stable_u32(&format!("{app_name}::__portable_row_anchor::binding")));
                if used_binding_ids.insert(anchor_binding) {
                    binding_sink.push(BindingDescriptor {
                        id: anchor_binding,
                        type_fingerprint: [3u8; 32],
                        dependencies: vec![anchor_id],
                    });
                }
                if used_state_ids.insert(anchor_id) {
                    let c_idx = push_constant(constants, Constant::I32(0), path)?;
                    slot_sink.push(StateSlot {
                        id: anchor_id,
                        declaration_owner: stable_u32(&format!("{app_name}::owner::app")),
                        type_fingerprint: [3u8; 32],
                        initializer_constant: Some(c_idx),
                        dependencies: vec![anchor_binding],
                    });
                }
                StateInfo {
                    id: anchor_id,
                    binding: anchor_binding,
                    type_id: 3,
                    register_type: RegisterType::I32,
                }
            };
            let mut row_scope = scope.clone();
            row_scope.row_item = Some(RowItemScope {
                name: String::new(),
                index_name: Some(common.index.clone()),
                section_name: None,
                collection_state: anchor_state,
                collection_steps: Vec::new(),
                element_type: RegisterType::I32,
                element_ir_type: Type::Numeric(NumericType::Int32),
                element_type_id: 3,
                mode: BindingMode::RowIndexValue,
            });
            let row = lower_render_node(
                &common.children[0],
                &format!("{path}.row"),
                app_name,
                states,
                function_infos,
                constants,
                functions,
                output,
                node_ids,
                requires_abi2,
                requires_abi4,
                image_resources,
                resource_descriptors,
                screens,
                types,
                extractions,
                true,
                components,
                &row_scope,
                slot_sink,
                binding_sink,
                used_state_ids,
                used_binding_ids,
            )?;
            // ABI 12: horizontal count lists append tag 15 after the
            // count argument (before any component-ref token).
            if matches!(common.axis, ListAxis::Horizontal) {
                arguments.push(TypedNodeValue::I64(15));
            }
            append_fast_list_options_arguments(common, &mut arguments, constants, path)?;
            if let Some(component_ref) = &common.component_ref {
                arguments.push(component_ref_render_token(
                    component_ref,
                    states,
                    scope,
                    constants,
                    path,
                )?);
            }
            let mut list_functions = Vec::new();
            let mut list_slots = vec![vec![row]];
            let ext_input = FastListExtInput {
                scroll_enabled: common.scroll_enabled.as_ref(),
                gap: &common.gap,
                scroll_position: common.scroll_position.as_deref(),
                on_end_reached: common.on_end_reached.as_deref(),
                on_scroll: common.on_scroll.as_deref(),
                on_scroll_begin_drag: common.on_scroll_begin_drag.as_deref(),
                on_move: common.on_move.as_ref(),
                swipe_actions: common.swipe_actions.as_ref(),
                sticky_header: common.sticky_header.as_deref(),
                refresh: common.refresh.as_ref(),
            };
            append_fast_list_extended_options(
                &ext_input,
                &mut arguments,
                &mut bindings,
                &mut list_functions,
                &mut list_slots,
                app_name,
                states,
                function_infos,
                constants,
                functions,
                output,
                node_ids,
                requires_abi2,
                requires_abi4,
                image_resources,
                resource_descriptors,
                screens,
                types,
                extractions,
                components,
                scope,
                &row_scope,
                slot_sink,
                binding_sink,
                used_state_ids,
                used_binding_ids,
                path,
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::FastList,
                arguments,
                child_slots: list_slots,
                bindings,
                functions: list_functions,
            }
        }
        Node::Image {
            source,
            description,
            fit,
            placeholder,
            show_loading_indicator: _,
            style,
            shared_element,
            ..
        } => {
            let mut image_field_bindings: Vec<StyleFieldBinding> = Vec::new();
            let style_spec = view_style_spec(style, path, &mut image_field_bindings)?;
            let mut source_bindings = Vec::new();
            let source_arg = match source {
                ImageSource::Asset(asset) => {
                    if placeholder.is_some() {
                        return Err(unsupported(
                            path,
                            "Image options",
                            "Image `placeholder` is only supported with a remote URL",
                        ));
                    }
                    let media_type = image_media_type(asset).ok_or_else(|| {
                        unsupported(
                            path,
                            "Image asset",
                            "portable OTA images support PNG, JPEG, and WebP files",
                        )
                    })?;
                    let metadata = image_resources.get(asset).ok_or_else(|| {
                        unsupported(
                            path,
                            "Image asset",
                            "the project image is missing from the portable resource catalog",
                        )
                    })?;
                    if metadata.byte_length == 0 {
                        return Err(unsupported(
                            path,
                            "Image asset",
                            "portable image resource bytes must not be empty",
                        ));
                    }
                    let resource_id = portable_image_resource_id(app_name, asset).0;
                    let descriptor = ResourceDescriptor {
                        id: ResourceId(resource_id),
                        media_type: media_type.to_owned(),
                        byte_length: metadata.byte_length,
                        sha256: metadata.sha256,
                    };
                    if let Some(previous) =
                        resource_descriptors.insert(resource_id, descriptor.clone())
                        && previous != descriptor
                    {
                        return Err(unsupported(
                            path,
                            "Image resource identity",
                            "stable ResourceId collision",
                        ));
                    }
                    *requires_abi4 = true;
                    let resource_key = push_constant(
                        constants,
                        Constant::String(format!("resource-{resource_id}")),
                        path,
                    )?;
                    TypedNodeValue::Constant(resource_key)
                }
                ImageSource::RemoteUrl(url_expr) | ImageSource::LocalFile(url_expr) => {
                    let is_remote = matches!(source, ImageSource::RemoteUrl(_));
                    if let Expr::String(url) = url_expr {
                        let valid_scheme = if is_remote {
                            url.starts_with("https://")
                        } else {
                            url.starts_with("file://")
                        };
                        if !valid_scheme {
                            return Err(unsupported(
                                path,
                                "Image source",
                                if is_remote {
                                    "portable remote Image URL must use `https://`"
                                } else {
                                    "portable local Image file must use `file://`"
                                },
                            ));
                        }
                    }
                    *requires_abi4 = true;
                    let (value, expr_bindings) = lower_single_render_value(
                        url_expr,
                        &Type::String,
                        path,
                        states,
                        function_infos,
                        constants,
                        types,
                        extractions,
                        scope,
                    )?;
                    source_bindings.extend(expr_bindings);
                    value
                }
            };
            let fit = *fit == ImageScale::Fill;
            let description_const =
                push_constant(constants, Constant::String(description.clone()), path)?;
            let mut arguments = vec![
                source_arg,
                TypedNodeValue::Bool(fit),
                TypedNodeValue::Constant(description_const),
            ];
            if let Some(style_arg) = style_argument(&style_spec, constants, path)? {
                arguments.push(style_arg);
            }
            let (field_args, field_bindings) = lower_style_field_arguments(
                &image_field_bindings,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            arguments.extend(field_args);
            let mut bindings = source_bindings;
            bindings.extend(field_bindings);
            if let Some(shared_expr) = shared_element {
                let (se_val, se_bindings) = lower_single_render_value(
                    shared_expr,
                    &Type::String,
                    &format!("{path}.shared_element"),
                    states,
                    function_infos,
                    constants,
                    types,
                    extractions,
                    scope,
                )?;
                for bid in se_bindings {
                    if !bindings.contains(&bid) {
                        bindings.push(bid);
                    }
                }
                arguments.push(TypedNodeValue::I64(83));
                arguments.push(se_val);
            }
            let child_slots = if let Some(placeholder_asset) = placeholder {
                let placeholder_id = NodeId(stable_u64(&format!("{path}::placeholder")));
                if !node_ids.insert(placeholder_id) {
                    return Err(unsupported(
                        path,
                        "node identity",
                        "portable NodeId collision",
                    ));
                }
                if let Some(metadata) = image_resources.get(placeholder_asset)
                    && let Some(media_type) = image_media_type(placeholder_asset)
                    && metadata.byte_length > 0
                {
                    let resource_id = portable_image_resource_id(app_name, placeholder_asset).0;
                    let descriptor = ResourceDescriptor {
                        id: ResourceId(resource_id),
                        media_type: media_type.to_owned(),
                        byte_length: metadata.byte_length,
                        sha256: metadata.sha256,
                    };
                    if let Some(previous) =
                        resource_descriptors.insert(resource_id, descriptor.clone())
                        && previous != descriptor
                    {
                        return Err(unsupported(
                            path,
                            "Image resource identity",
                            "stable ResourceId collision",
                        ));
                    }
                    let resource_key = push_constant(
                        constants,
                        Constant::String(format!("resource-{resource_id}")),
                        path,
                    )?;
                    let placeholder_desc =
                        push_constant(constants, Constant::String(description.clone()), path)?;
                    output.push(RenderNode {
                        id: placeholder_id,
                        kind: BuiltinNodeKind::Image,
                        arguments: vec![
                            TypedNodeValue::Constant(resource_key),
                            TypedNodeValue::Bool(fit),
                            TypedNodeValue::Constant(placeholder_desc),
                        ],
                        child_slots: vec![],
                        bindings: vec![],
                        functions: vec![],
                    });
                } else {
                    output.push(RenderNode {
                        id: placeholder_id,
                        kind: BuiltinNodeKind::Stack,
                        arguments: vec![],
                        child_slots: vec![],
                        bindings: vec![],
                        functions: vec![],
                    });
                }
                vec![vec![placeholder_id]]
            } else {
                vec![]
            };
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Image,
                arguments,
                child_slots,
                bindings,
                functions: vec![],
            }
        }
        Node::ComponentCall {
            name,
            arguments,
            component_ref,
            children,
        } => {
            if scope.depth >= 32 {
                return Err(unsupported(
                    path,
                    "custom component",
                    "component inlining depth exceeded (32)",
                ));
            }
            let component_ref_token_arg = component_ref
                .as_ref()
                .map(|expr| component_ref_render_token(expr, states, scope, constants, path))
                .transpose()?;
            let Some(component) = components.iter().find(|c| &c.name == name) else {
                return Err(unsupported(
                    path,
                    "custom component",
                    &format!("component `{name}` is not declared in this module"),
                ));
            };
            // ABI 8: per-instance component lifecycle hooks synthesize
            // one entry function per instance site (below, after the
            // instance locals exist) and wrap the inlined body in
            // lifecycle-tagged `Other` nodes.
            let mut props = BTreeMap::new();
            for parameter in &component.parameters {
                let Some((_, arg_expr)) = arguments.iter().find(|(n, _)| n == &parameter.name)
                else {
                    return Err(unsupported(
                        path,
                        "custom component",
                        &format!(
                            "component `{name}` is missing argument `{}`",
                            parameter.name
                        ),
                    ));
                };
                if types.register_type(&parameter.ty).is_none() {
                    return Err(unsupported(
                        path,
                        "custom component",
                        &format!(
                            "component parameter `{}` type is outside the portable subset",
                            parameter.name
                        ),
                    ));
                }
                props.insert(
                    parameter.name.clone(),
                    substitute_outer_prop(arg_expr, scope),
                );
            }
            for (arg_name, _) in arguments {
                if !component
                    .parameters
                    .iter()
                    .any(|parameter| &parameter.name == arg_name)
                {
                    return Err(unsupported(
                        path,
                        "custom component",
                        &format!("component `{name}` has no parameter `{arg_name}`"),
                    ));
                }
            }
            // Per-instance local state slots (see `RenderScope` scheme).
            let mut locals = scope.locals.clone();
            let owner = stable_u32(&format!("{app_name}::owner::component::{name}"));
            let derived_start = extractions.derived_pending.len();
            for state in &component.states {
                let mut resolved_state = state.clone();
                let mut initial_ref = &state.initial;
                while let Expr::Located { expression, .. } = initial_ref {
                    initial_ref = expression;
                }
                if let Expr::Local(param_name, _) | Expr::State(param_name, _) = initial_ref
                    && let Some(prop_expr) = props.get(param_name)
                {
                    resolved_state.initial = prop_expr.clone();
                }
                let info = allocate_scoped_state(
                    &resolved_state,
                    owner,
                    &format!(
                        "{app_name}::component-state::{path}::{name}::{}",
                        state.name
                    ),
                    &format!(
                        "{app_name}::component-binding::{path}::{name}::{}",
                        state.name
                    ),
                    types,
                    constants,
                    slot_sink,
                    binding_sink,
                    used_state_ids,
                    used_binding_ids,
                    extractions,
                    path,
                )?;
                extractions.used_ids.insert(info.binding);
                locals.insert(state.name.clone(), info);
            }
            for pending in &mut extractions.derived_pending[derived_start..] {
                pending.scoped_locals = locals.clone();
                pending.props = props.clone();
            }
            let mut deriveds = scope.deriveds.clone();
            for pending in &extractions.derived_pending[derived_start..] {
                deriveds.insert(pending.binding, pending.function_id);
            }
            let inner_scope = RenderScope {
                props,
                locals,
                component_instance: Some(format!("{name}::{path}").into()),
                deriveds,
                row_item: scope.row_item.clone(),
                section_name: scope.section_name.clone(),
                screen_name: scope.screen_name.clone(),
                navigation: scope.navigation.clone(),
                content: children.as_ref().map(|nodes| {
                    Box::new(ContentScope {
                        nodes: nodes.clone(),
                        scope: scope.clone(),
                    })
                }),
                depth: scope.depth + 1,
            };
            let mut ids = Vec::new();
            for (index, child) in component.body.iter().enumerate() {
                ids.push(lower_render_node(
                    child,
                    &format!("{path}.component[{index}]"),
                    app_name,
                    states,
                    function_infos,
                    constants,
                    functions,
                    output,
                    node_ids,
                    requires_abi2,
                    requires_abi4,
                    image_resources,
                    resource_descriptors,
                    screens,
                    types,
                    extractions,
                    row_indexed,
                    components,
                    &inner_scope,
                    slot_sink,
                    binding_sink,
                    used_state_ids,
                    used_binding_ids,
                )?);
            }
            // ABI 8 per-instance lifecycle: wrap the inlined roots in
            // one lifecycle-tagged `Other` node per declared hook.
            // Each wrapper carries its own hook function (tag 20/21 =
            // onAppear sync/async, 22 = onDisappear); the innermost
            // wrapper's child slot holds the component roots.
            let mut hook_wrappers: Vec<(i64, FunctionId)> = Vec::new();
            if let Some(actions) = &component.on_appear {
                let hook_id = synthesize_render_hook(
                    format!("{app_name}::component-hook::{path}::{name}::on_appear"),
                    component.on_appear_async,
                    actions,
                    path,
                    app_name,
                    states,
                    function_infos,
                    constants,
                    functions,
                    types,
                    &inner_scope,
                )?;
                hook_wrappers.push((if component.on_appear_async { 21 } else { 20 }, hook_id));
            }
            if let Some(actions) = &component.on_disappear {
                let hook_id = synthesize_render_hook(
                    format!("{app_name}::component-hook::{path}::{name}::on_disappear"),
                    false,
                    actions,
                    path,
                    app_name,
                    states,
                    function_infos,
                    constants,
                    functions,
                    types,
                    &inner_scope,
                )?;
                hook_wrappers.push((22, hook_id));
            }
            if hook_wrappers.is_empty() {
                if let Some(token_arg) = component_ref_token_arg {
                    RenderNode {
                        id: node_id,
                        kind: BuiltinNodeKind::Other,
                        arguments: vec![TypedNodeValue::I64(30), token_arg],
                        child_slots: vec![ids],
                        bindings: vec![],
                        functions: vec![],
                    }
                } else {
                    match ids.as_slice() {
                        [single] => return Ok(*single),
                        _ => RenderNode {
                            id: node_id,
                            kind: BuiltinNodeKind::Other,
                            arguments: vec![],
                            child_slots: vec![ids],
                            bindings: vec![],
                            functions: vec![],
                        },
                    }
                }
            } else {
                // Wrap from the last hook inward so the first declared
                // hook ends up outermost.
                let mut current_ids = ids;
                let mut root_id = node_id;
                for (position, (tag, hook_id)) in hook_wrappers.iter().enumerate().rev() {
                    let wrapper_id = if position == 0 && component_ref_token_arg.is_none() {
                        node_id
                    } else {
                        NodeId(stable_u64(&format!(
                            "{app_name}::{path}.lifecycle[{position}]"
                        )))
                    };
                    if wrapper_id != node_id && !node_ids.insert(wrapper_id) {
                        return Err(unsupported(
                            path,
                            "render node identity",
                            "stable node identity collision",
                        ));
                    }
                    output.push(RenderNode {
                        id: wrapper_id,
                        kind: BuiltinNodeKind::Other,
                        arguments: vec![TypedNodeValue::I64(*tag)],
                        child_slots: vec![current_ids],
                        bindings: vec![],
                        functions: vec![*hook_id],
                    });
                    current_ids = vec![wrapper_id];
                    root_id = wrapper_id;
                }
                if let Some(token_arg) = component_ref_token_arg {
                    RenderNode {
                        id: node_id,
                        kind: BuiltinNodeKind::Other,
                        arguments: vec![TypedNodeValue::I64(30), token_arg],
                        child_slots: vec![vec![root_id]],
                        bindings: vec![],
                        functions: vec![],
                    }
                } else {
                    // The outermost wrapper id is the ComponentCall node id
                    // already reserved above; return it via the render
                    // result path by pushing nothing else.
                    return Ok(node_id);
                }
            }
        }
        Node::Content => {
            let Some(content) = &scope.content else {
                return Err(unsupported(
                    path,
                    "component content slot",
                    "`Content` appeared outside a component call's children",
                ));
            };
            let content_scope = content.scope.clone();
            let mut ids = Vec::new();
            for (index, child) in content.nodes.iter().enumerate() {
                ids.push(lower_render_node(
                    child,
                    &format!("{path}.content[{index}]"),
                    app_name,
                    states,
                    function_infos,
                    constants,
                    functions,
                    output,
                    node_ids,
                    requires_abi2,
                    requires_abi4,
                    image_resources,
                    resource_descriptors,
                    screens,
                    types,
                    extractions,
                    row_indexed,
                    components,
                    &content_scope,
                    slot_sink,
                    binding_sink,
                    used_state_ids,
                    used_binding_ids,
                )?);
            }
            match ids.as_slice() {
                [single] => return Ok(*single),
                _ => RenderNode {
                    id: node_id,
                    kind: BuiltinNodeKind::Other,
                    arguments: vec![],
                    child_slots: vec![ids],
                    bindings: vec![],
                    functions: vec![],
                },
            }
        }
        Node::If {
            condition,
            then_body,
            else_body,
            transition,
            transition_animation,
        } => {
            // ABI 7 `Other` conditional node: arguments are the condition
            // render value(s); child_slots[0] is the then branch,
            // child_slots[1] the else branch (empty when absent).
            let (mut arguments, bindings, _) = lower_render_value(
                condition,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            let mut then_ids = Vec::new();
            for (index, child) in then_body.iter().enumerate() {
                then_ids.push(lower_render_node(
                    child,
                    &format!("{path}.then[{index}]"),
                    app_name,
                    states,
                    function_infos,
                    constants,
                    functions,
                    output,
                    node_ids,
                    requires_abi2,
                    requires_abi4,
                    image_resources,
                    resource_descriptors,
                    screens,
                    types,
                    extractions,
                    row_indexed,
                    components,
                    scope,
                    slot_sink,
                    binding_sink,
                    used_state_ids,
                    used_binding_ids,
                )?);
            }
            let mut else_ids = Vec::new();
            if let Some(else_body) = else_body {
                for (index, child) in else_body.iter().enumerate() {
                    else_ids.push(lower_render_node(
                        child,
                        &format!("{path}.else[{index}]"),
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        row_indexed,
                        components,
                        scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                    )?);
                }
            }
            if transition.is_some() || transition_animation.is_some() {
                let trans_str = transition
                    .map(|t| format!("{t:?}").to_lowercase())
                    .unwrap_or_default();
                let anim_str = transition_animation
                    .as_ref()
                    .map(|a| format!("{a:?}"))
                    .unwrap_or_default();
                let trans_c = push_constant(constants, Constant::String(trans_str), path)?;
                let anim_c = push_constant(constants, Constant::String(anim_str), path)?;
                arguments.extend([
                    TypedNodeValue::I64(84),
                    TypedNodeValue::Constant(trans_c),
                    TypedNodeValue::Constant(anim_c),
                ]);
            }
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments,
                child_slots: vec![then_ids, else_ids],
                bindings,
                functions: vec![],
            }
        }
        Node::When {
            value,
            cases,
            else_body,
            transition,
            transition_animation,
        } => {
            // ABI 7 `Other` conditional node: arguments are
            // [selector render value(s), case0 value, case1 value, ...];
            // child_slots[i] is case i's body and the final slot is the
            // else body (empty when absent).
            let (mut arguments, mut bindings, _) = lower_render_value(
                value,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
                scope,
            )?;
            let mut child_slots = Vec::with_capacity(cases.len() + 1);
            for (case_index, case) in cases.iter().enumerate() {
                let (case_args, case_bindings, _) = lower_render_value(
                    &case.value,
                    &format!("{path}.case[{case_index}]"),
                    states,
                    function_infos,
                    constants,
                    types,
                    extractions,
                    mode,
                    scope,
                )?;
                arguments.extend(case_args);
                for binding in case_bindings {
                    if !bindings.contains(&binding) {
                        bindings.push(binding);
                    }
                }
                let mut ids = Vec::new();
                for (index, child) in case.body.iter().enumerate() {
                    ids.push(lower_render_node(
                        child,
                        &format!("{path}.case[{case_index}][{index}]"),
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        row_indexed,
                        components,
                        scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                    )?);
                }
                child_slots.push(ids);
            }
            let mut else_ids = Vec::new();
            if let Some(else_body) = else_body {
                for (index, child) in else_body.iter().enumerate() {
                    else_ids.push(lower_render_node(
                        child,
                        &format!("{path}.else[{index}]"),
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        row_indexed,
                        components,
                        scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                    )?);
                }
            }
            child_slots.push(else_ids);
            if transition.is_some() || transition_animation.is_some() {
                let trans_str = transition
                    .map(|t| format!("{t:?}").to_lowercase())
                    .unwrap_or_default();
                let anim_str = transition_animation
                    .as_ref()
                    .map(|a| format!("{a:?}"))
                    .unwrap_or_default();
                let trans_c = push_constant(constants, Constant::String(trans_str), path)?;
                let anim_c = push_constant(constants, Constant::String(anim_str), path)?;
                arguments.extend([
                    TypedNodeValue::I64(84),
                    TypedNodeValue::Constant(trans_c),
                    TypedNodeValue::Constant(anim_c),
                ]);
            }
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments,
                child_slots,
                bindings,
                functions: vec![],
            }
        }
        Node::ViewInsets {
            padding,
            margin,
            child,
        } => {
            let child_id = lower_render_node(
                child,
                &format!("{path}.child"),
                app_name,
                states,
                function_infos,
                constants,
                functions,
                output,
                node_ids,
                requires_abi2,
                requires_abi4,
                image_resources,
                resource_descriptors,
                screens,
                types,
                extractions,
                row_indexed,
                components,
                scope,
                slot_sink,
                binding_sink,
                used_state_ids,
                used_binding_ids,
            )?;
            let mut insets = StyleSpec::default();
            let mut inset_field_bindings: Vec<StyleFieldBinding> = Vec::new();
            if let Some(padding) = padding {
                insets.padding = Some(edge_insets_fields(
                    padding,
                    style_fields::PADDING_TOP,
                    &mut inset_field_bindings,
                    path,
                )?);
            }
            if let Some(margin) = margin {
                insets.margin = Some(edge_insets_fields(
                    margin,
                    style_fields::MARGIN_TOP,
                    &mut inset_field_bindings,
                    path,
                )?);
            }
            if !insets.is_default() || !inset_field_bindings.is_empty() {
                let target = output
                    .iter_mut()
                    .find(|candidate| candidate.id == child_id)
                    .ok_or_else(|| {
                        PortableCompileError::InvalidProgram(
                            "ViewInsets child node vanished during lowering".to_owned(),
                        )
                    })?;
                if matches!(
                    target.kind,
                    BuiltinNodeKind::FastList | BuiltinNodeKind::NavigationLink
                ) {
                    return Err(unsupported(
                        path,
                        "ViewInsets",
                        "insets around FastList/NavigationLink cannot merge into a style argument",
                    ));
                }
                // The static style constant (when present) sits before
                // any trailing ABI 8 StyleField arguments.
                let trailing_fields = target
                    .arguments
                    .iter()
                    .rev()
                    .take_while(|arg| matches!(arg, TypedNodeValue::StyleField { .. }))
                    .count();
                let style_position = target.arguments.len() - trailing_fields;
                let existing = if style_position > 0 {
                    match &target.arguments[style_position - 1] {
                        TypedNodeValue::Constant(index) => {
                            constants.get(*index as usize).and_then(|c| {
                                if let Constant::Style(spec) = c {
                                    Some((*index, spec.clone()))
                                } else {
                                    None
                                }
                            })
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                let mut merged = existing
                    .as_ref()
                    .map(|(_, spec)| spec.clone())
                    .unwrap_or_default();
                if insets.padding.is_some() {
                    if merged.padding.is_some() {
                        return Err(unsupported(
                            path,
                            "ViewInsets",
                            "duplicate padding from nested ViewInsets",
                        ));
                    }
                    merged.padding = insets.padding;
                }
                if insets.margin.is_some() {
                    if merged.margin.is_some() {
                        return Err(unsupported(
                            path,
                            "ViewInsets",
                            "duplicate margin from nested ViewInsets",
                        ));
                    }
                    merged.margin = insets.margin;
                }
                merged
                    .validate()
                    .map_err(|why| unsupported(path, "style", why))?;
                match existing {
                    Some((index, _)) => {
                        constants[index as usize] = Constant::Style(merged);
                    }
                    None => {
                        let index = push_constant(constants, Constant::Style(merged), path)?;
                        target
                            .arguments
                            .insert(style_position, TypedNodeValue::Constant(index));
                    }
                }
                let (field_args, field_bindings) = lower_style_field_arguments(
                    &inset_field_bindings,
                    path,
                    states,
                    function_infos,
                    constants,
                    types,
                    extractions,
                    mode,
                    scope,
                )?;
                target.arguments.extend(field_args);
                for binding in field_bindings {
                    if !target.bindings.contains(&binding) {
                        target.bindings.push(binding);
                    }
                }
            }
            return Ok(child_id);
        }
        Node::SelectionScope {
            binding,
            selector,
            children,
            ..
        } => {
            let mut inner_scope = scope.clone();
            if let Some(binding) = binding {
                inner_scope
                    .props
                    .insert(binding.clone(), substitute_outer_prop(selector, scope));
            }
            // ABI 8 scalar factored selections: a leaf `Selection` over
            // the factored binding in a Text/Button render value becomes
            // a `When` conditional template over the original selector
            // (the shape the optimizer factored from), so scalar
            // selectors lower exactly like authored `when` nodes.
            let transformed_children: Vec<Node> = match binding {
                Some(binding_name) => {
                    let substituted = substitute_outer_prop(selector, scope);
                    let mut out = Vec::new();
                    for child in children {
                        out.extend(transform_selection_nodes(child, binding_name, &substituted));
                    }
                    out
                }
                None => children.clone(),
            };
            let mut ids = Vec::new();
            for (index, child) in transformed_children.iter().enumerate() {
                let lowered = lower_render_node(
                    child,
                    &format!("{path}.selection[{index}]"),
                    app_name,
                    states,
                    function_infos,
                    constants,
                    functions,
                    output,
                    node_ids,
                    requires_abi2,
                    requires_abi4,
                    image_resources,
                    resource_descriptors,
                    screens,
                    types,
                    extractions,
                    row_indexed,
                    components,
                    &inner_scope,
                    slot_sink,
                    binding_sink,
                    used_state_ids,
                    used_binding_ids,
                );
                ids.push(lowered.map_err(|error| {
                    unsupported(
                        path,
                        "selection scope",
                        &format!(
                            "optimizer-factored conditional (SelectionScope) cannot lower in the portable render subset: {error}; blocker: leaf `Selection` values over a factored local selector are only supported in Text/Button render values and enum-payload state paths"
                        ),
                    )
                })?);
            }
            match ids.as_slice() {
                [single] => return Ok(*single),
                _ => RenderNode {
                    id: node_id,
                    kind: BuiltinNodeKind::Other,
                    arguments: vec![],
                    child_slots: vec![ids],
                    bindings: vec![],
                    functions: vec![],
                },
            }
        }
        Node::NativeComponentCall {
            namespace,
            name,
            arguments,
            component_ref,
            children,
            event_handlers,
        } => {
            // ABI 8 pinned plugin-adapter wire shape (documented
            // contract for host adapter views):
            //   kind=Other(255), arguments=[Constant(adapter_id),
            //     I64(11), <argument render values in declaration
            //     order>], child_slots[0]=children templates,
            //     functions=<event-handler entry functions in order>,
            //   bindings=<argument binding dependencies>.
            // adapter_id is the stable capability-style string
            // `plugin.<namespace>.<name>` (see
            // `plugin_capability_stable_id`); hosts register native
            // adapter views by that id and fall back to rendering the
            // children when no adapter is registered. A `component_ref`
            // appends one trailing I64 handle-token argument after the
            // declared arguments (see `component_ref_render_token`);
            // host sessions attach the token to the mounted native view
            // so ref-method capabilities resolve per instance.
            let adapter_id = plugin_capability_stable_id(namespace, name);
            let mut plugin_arguments = vec![
                TypedNodeValue::Constant(push_constant(
                    constants,
                    Constant::String(adapter_id),
                    path,
                )?),
                TypedNodeValue::I64(11),
            ];
            let mut plugin_bindings = Vec::new();
            for (index, (_, argument)) in arguments.iter().enumerate() {
                let (values, bindings, _) = lower_render_value(
                    argument,
                    &format!("{path}.argument[{index}]"),
                    states,
                    function_infos,
                    constants,
                    types,
                    extractions,
                    mode,
                    scope,
                )?;
                plugin_arguments.extend(values);
                for binding in bindings {
                    if !plugin_bindings.contains(&binding) {
                        plugin_bindings.push(binding);
                    }
                }
            }
            if let Some(component_ref) = component_ref {
                plugin_arguments.push(component_ref_render_token(
                    component_ref,
                    states,
                    scope,
                    constants,
                    path,
                )?);
            }
            // Fields 201..209 carry callbacks. Fields 210..255 carry values,
            // including the trailing ComponentRef when present.
            if event_handlers.len() > 9 || plugin_arguments.len() > 48 {
                return Err(unsupported(
                    path,
                    "plugin component adapter",
                    "at most 9 handlers and 46 argument slots including ComponentRef",
                ));
            }
            let mut handler_functions = Vec::with_capacity(event_handlers.len());
            for (index, handler) in event_handlers.iter().enumerate() {
                let handler_path = format!("{path}.handler[{index}]");
                let action_name =
                    format!("{app_name}::plugin-handler::{path}::{}", handler.property);
                let handler_id = FunctionId(stable_u32(&action_name));
                if function_infos.values().any(|info| info.id == handler_id)
                    || functions.iter().any(|existing| existing.id == handler_id)
                {
                    return Err(unsupported(
                        &handler_path,
                        "plugin component handler identity",
                        "stable function ID collision",
                    ));
                }
                let (handler_is_async, handler_body) = match handler.actions.as_slice() {
                    [
                        Action::TaskLaunch {
                            handle: None,
                            executor: TaskExecutor::Main,
                            actions: launched_actions,
                        },
                    ] => {
                        let candidate = Function {
                            name: action_name.clone(),
                            receiver: None,
                            class_initializers: Vec::new(),
                            is_async: true,
                            is_throwing: false,
                            failure_type: None,
                            parameters: Vec::new(),
                            locals: Vec::new(),
                            return_type: Type::Void,
                            body: Expr::Bool(false),
                            body_actions: Some(launched_actions.clone()),
                        };
                        validate_async_body(&candidate, false)?;
                        (true, launched_actions.clone())
                    }
                    _ => (false, handler.actions.clone()),
                };
                let params: Vec<nexa_ir::FunctionParameter> = handler
                    .parameters
                    .iter()
                    .map(|p| nexa_ir::FunctionParameter {
                        name: p.clone(),
                        ty: infer_event_param_type(&handler.actions, p),
                    })
                    .collect();
                let mut arg_regs = Vec::with_capacity(params.len());
                for p in &params {
                    let r = types.register_type(&p.ty).ok_or_else(|| {
                        unsupported(
                            &handler_path,
                            "plugin event handler parameter",
                            "handler parameter type is outside the portable subset",
                        )
                    })?;
                    arg_regs.push(r);
                }
                let handler_function = Function {
                    name: action_name,
                    receiver: None,
                    class_initializers: Vec::new(),
                    is_async: handler_is_async,
                    is_throwing: false,
                    failure_type: None,
                    parameters: params,
                    locals: Vec::new(),
                    return_type: Type::Void,
                    body: Expr::Bool(false),
                    body_actions: Some(handler_body),
                };
                let info = FunctionInfo {
                    id: handler_id,
                    arguments: arg_regs,
                    result: None,
                    failure: None,
                    task_body: None,
                };
                let mut lowerer = FunctionLowerer::new(
                    &handler_function,
                    &info,
                    function_infos,
                    states,
                    app_name,
                    constants,
                    types,
                )?;
                for p in &handler.parameters {
                    lowerer.used_parameters.insert(p.clone());
                }
                lowerer.scoped_states = scope.locals.clone();
                lowerer.props = scope.props.clone();
                lowerer.derived_by_binding = scope.deriveds.clone();
                lowerer.with_scope_navigation(scope);
                functions.push(lowerer.lower()?);
        functions.extend(lowerer.extra_functions);
                handler_functions.push(handler_id);
            }
            let mut child_ids = Vec::new();
            if let Some(children) = children {
                for (index, child) in children.iter().enumerate() {
                    child_ids.push(lower_render_node(
                        child,
                        &format!("{path}.children[{index}]"),
                        app_name,
                        states,
                        function_infos,
                        constants,
                        functions,
                        output,
                        node_ids,
                        requires_abi2,
                        requires_abi4,
                        image_resources,
                        resource_descriptors,
                        screens,
                        types,
                        extractions,
                        row_indexed,
                        components,
                        scope,
                        slot_sink,
                        binding_sink,
                        used_state_ids,
                        used_binding_ids,
                    )?);
                }
            }
            // Register the adapter as a capability-shaped descriptor so
            // host capability registries can key adapters by the same
            // stable id space as plugin calls. (Recorded in templates
            // only; the descriptor list is program-global, so hosts
            // discover adapters from the template argument.)

            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: plugin_arguments,
                child_slots: vec![child_ids],
                bindings: plugin_bindings,
                functions: handler_functions,
            }
        }
        // ABI 8 node-level lifecycle markers: an `Other` node tagged
        // 20..=27 carrying the hook entry function. Templates render
        // nothing for the marker itself; hosts dispatch the function at
        // the corresponding lifecycle transition (session territory).
        Node::OnAppear {
            actions,
            asynchronous,
        } => {
            let hook_id = synthesize_render_hook(
                format!("{app_name}::node-hook::{path}::on_appear"),
                *asynchronous,
                actions,
                path,
                app_name,
                states,
                function_infos,
                constants,
                functions,
                types,
                scope,
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![TypedNodeValue::I64(if *asynchronous { 21 } else { 20 })],
                child_slots: vec![vec![]],
                bindings: vec![],
                functions: vec![hook_id],
            }
        }
        Node::OnDisappear { actions } => {
            let hook_id = synthesize_render_hook(
                format!("{app_name}::node-hook::{path}::on_disappear"),
                false,
                actions,
                path,
                app_name,
                states,
                function_infos,
                constants,
                functions,
                types,
                scope,
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![TypedNodeValue::I64(22)],
                child_slots: vec![vec![]],
                bindings: vec![],
                functions: vec![hook_id],
            }
        }
        Node::OnFocus { actions } => {
            let hook_id = synthesize_render_hook(
                format!("{app_name}::node-hook::{path}::on_focus"),
                false,
                actions,
                path,
                app_name,
                states,
                function_infos,
                constants,
                functions,
                types,
                scope,
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![TypedNodeValue::I64(23)],
                child_slots: vec![vec![]],
                bindings: vec![],
                functions: vec![hook_id],
            }
        }
        Node::OnBlur { actions } => {
            let hook_id = synthesize_render_hook(
                format!("{app_name}::node-hook::{path}::on_blur"),
                false,
                actions,
                path,
                app_name,
                states,
                function_infos,
                constants,
                functions,
                types,
                scope,
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![TypedNodeValue::I64(24)],
                child_slots: vec![vec![]],
                bindings: vec![],
                functions: vec![hook_id],
            }
        }
        Node::OnActive { actions } => {
            let hook_id = synthesize_render_hook(
                format!("{app_name}::node-hook::{path}::on_active"),
                false,
                actions,
                path,
                app_name,
                states,
                function_infos,
                constants,
                functions,
                types,
                scope,
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![TypedNodeValue::I64(25)],
                child_slots: vec![vec![]],
                bindings: vec![],
                functions: vec![hook_id],
            }
        }
        Node::OnInactive { actions } => {
            let hook_id = synthesize_render_hook(
                format!("{app_name}::node-hook::{path}::on_inactive"),
                false,
                actions,
                path,
                app_name,
                states,
                function_infos,
                constants,
                functions,
                types,
                scope,
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![TypedNodeValue::I64(26)],
                child_slots: vec![vec![]],
                bindings: vec![],
                functions: vec![hook_id],
            }
        }
        Node::OnBackground { actions } => {
            let hook_id = synthesize_render_hook(
                format!("{app_name}::node-hook::{path}::on_background"),
                false,
                actions,
                path,
                app_name,
                states,
                function_infos,
                constants,
                functions,
                types,
                scope,
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![TypedNodeValue::I64(27)],
                child_slots: vec![vec![]],
                bindings: vec![],
                functions: vec![hook_id],
            }
        }
        Node::ForEach {
            collection,
            item,
            index,
            children,
        } => {
            // ABI 8: `Other` node tagged I64(10) as the final argument;
            // arguments[0] is the collection extraction and
            // child_slots[0] holds the per-item row templates. Row item
            // reads resolve through item-keyed extractions exactly like
            // FastList items rows.
            let resolved = collection_state_path(collection, path, states, types, scope)?;
            let RegisterType::List(element_ty) = resolved.result_type.clone() else {
                return Err(unsupported(
                    path,
                    "ForEach",
                    "collection must resolve to a list value",
                ));
            };
            let element_type_id = types.descriptor_id_for_register_type(&element_ty);
            let (collection_arg, collection_binding) =
                collection_argument(&resolved, constants, extractions, path)?;
            let mut row_scope = scope.clone();
            row_scope.row_item = Some(RowItemScope {
                name: item.clone(),
                index_name: Some(index.clone()),
                section_name: None,
                collection_state: resolved.state.clone(),
                collection_steps: resolved.steps.clone(),
                element_ir_type: ir_type_for_register_type(types, &element_ty),
                element_type: *element_ty,
                element_type_id,
                mode: BindingMode::Item,
            });
            let mut ids = Vec::new();
            for (child_index, child) in children.iter().enumerate() {
                ids.push(lower_render_node(
                    child,
                    &format!("{path}.row[{child_index}]"),
                    app_name,
                    states,
                    function_infos,
                    constants,
                    functions,
                    output,
                    node_ids,
                    requires_abi2,
                    requires_abi4,
                    image_resources,
                    resource_descriptors,
                    screens,
                    types,
                    extractions,
                    true,
                    components,
                    &row_scope,
                    slot_sink,
                    binding_sink,
                    used_state_ids,
                    used_binding_ids,
                )?);
            }
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Other,
                arguments: vec![collection_arg, TypedNodeValue::I64(10)],
                child_slots: vec![ids],
                bindings: vec![collection_binding],
                functions: vec![],
            }
        }
        other => {
            let mut ctx = portable_widgets::PortableRenderCtx {
                app_name,
                states,
                function_infos,
                constants,
                functions,
                output,
                node_ids,
                requires_abi2,
                requires_abi4,
                image_resources,
                resource_descriptors,
                screens,
                types,
                extractions,
                row_indexed,
                components,
                scope,
                mode,
                slot_sink,
                binding_sink,
                used_state_ids,
                used_binding_ids,
                _phantom: std::marker::PhantomData,
            };
            let rendered = portable_widgets::lower_universal_node(&mut ctx, other, node_id, path)?;
            output.push(rendered);
            return Ok(node_id);
        }
    };
    output.push(rendered);
    Ok(node_id)
}

fn validate_count_list_common(
    common: &nexa_ir::ListCommon,
    path: &str,
) -> Result<(), PortableCompileError> {
    validate_count_list_common_key(common, path, false)
}

fn validate_count_list_common_key(
    common: &nexa_ir::ListCommon,
    path: &str,
    _allow_key: bool,
) -> Result<(), PortableCompileError> {
    if let Some(extent) = common.item_extent
        && !(extent.is_finite() && extent > 0.0)
    {
        return Err(unsupported(
            path,
            "FastList options",
            "dynamic or non-positive rowHeight/itemExtent is not supported in the portable render ABI",
        ));
    }
    if let NumberExpression::Static(v) = &common.gap
        && !(v.is_finite() && *v >= 0.0)
    {
        return Err(unsupported(
            path,
            "FastList options",
            "negative FastList gap is not supported in the portable render ABI",
        ));
    }
    Ok(())
}

fn append_section_list_options_arguments(
    common: &nexa_ir::SectionedListCommon,
    arguments: &mut Vec<TypedNodeValue>,
    constants: &mut Vec<Constant>,
    path: &str,
) -> Result<(), PortableCompileError> {
    let gap = match &common.gap {
        NumberExpression::Static(v) => *v,
        _ => 0.0,
    };
    if common.item_extent.is_none()
        && gap == 0.0
        && common.show_dividers
        && !common.hide_horizontal_scrollbar
        && !common.hide_vertical_scrollbar
    {
        return Ok(());
    }
    let encoded = format!(
        "itemExtent={};gap={};reverse=0;dividers={};hideH={};hideV={};pageSnap=0",
        common.item_extent.map_or_else(String::new, |v| v.to_string()),
        gap,
        u8::from(common.show_dividers),
        u8::from(common.hide_horizontal_scrollbar),
        u8::from(common.hide_vertical_scrollbar),
    );
    let idx = push_constant(constants, Constant::String(encoded), path)?;
    arguments.push(TypedNodeValue::I64(16));
    arguments.push(TypedNodeValue::Constant(idx));
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn lower_bool_expr(
    value: &nexa_ir::BoolExpression,
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    scope: &RenderScope,
) -> Result<(TypedNodeValue, Vec<BindingId>), PortableCompileError> {
    match value {
        PropertyValue::Static(b) => Ok((TypedNodeValue::Bool(*b), Vec::new())),
        PropertyValue::Dynamic(expr) => lower_single_render_value(
            expr,
            &Type::Bool,
            path,
            states,
            function_infos,
            constants,
            types,
            extractions,
            scope,
        ),
    }
}

struct FastListExtInput<'a> {
    scroll_enabled: Option<&'a nexa_ir::BoolExpression>,
    gap: &'a NumberExpression,
    scroll_position: Option<&'a str>,
    on_end_reached: Option<&'a [Action]>,
    on_scroll: Option<&'a [Action]>,
    on_scroll_begin_drag: Option<&'a [Action]>,
    on_move: Option<&'a nexa_ir::FastListMove>,
    swipe_actions: Option<&'a nexa_ir::FastListSwipeActions>,
    sticky_header: Option<&'a [Node]>,
    refresh: Option<&'a nexa_ir::FastListRefresh>,
}

#[allow(clippy::too_many_arguments)]
fn append_fast_list_extended_options(
    ext: &FastListExtInput<'_>,
    arguments: &mut Vec<TypedNodeValue>,
    list_bindings: &mut Vec<BindingId>,
    list_functions: &mut Vec<FunctionId>,
    list_slots: &mut Vec<Vec<NodeId>>,
    app_name: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    functions: &mut Vec<FunctionBody>,
    output: &mut Vec<RenderNode>,
    node_ids: &mut BTreeSet<NodeId>,
    requires_abi2: &mut bool,
    requires_abi4: &mut bool,
    image_resources: &BTreeMap<String, PortableImageResource>,
    resource_descriptors: &mut BTreeMap<u32, ResourceDescriptor>,
    screens: &[&Screen],
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    components: &[Component],
    scope: &RenderScope,
    row_scope: &RenderScope,
    slot_sink: &mut Vec<StateSlot>,
    binding_sink: &mut Vec<BindingDescriptor>,
    used_state_ids: &mut BTreeSet<StateId>,
    used_binding_ids: &mut BTreeSet<BindingId>,
    path: &str,
) -> Result<(), PortableCompileError> {
    let has_dyn_gap = matches!(ext.gap, NumberExpression::Dynamic(_));
    if ext.scroll_enabled.is_none()
        && !has_dyn_gap
        && ext.scroll_position.is_none()
        && ext.on_end_reached.is_none()
        && ext.on_scroll.is_none()
        && ext.on_scroll_begin_drag.is_none()
        && ext.on_move.is_none()
        && ext.swipe_actions.is_none()
        && ext.sticky_header.is_none()
        && ext.refresh.is_none()
    {
        return Ok(());
    }
    let scroll_enabled_val = if let Some(se) = ext.scroll_enabled {
        let (v, b) = lower_bool_expr(
            se,
            &format!("{path}.scroll_enabled"),
            states,
            function_infos,
            constants,
            types,
            extractions,
            scope,
        )?;
        for bid in b {
            if !list_bindings.contains(&bid) {
                list_bindings.push(bid);
            }
        }
        v
    } else {
        TypedNodeValue::Bool(true)
    };
    let dyn_gap_val = if let NumberExpression::Dynamic(expr) = ext.gap {
        let (v, b) = lower_single_render_value(
            expr,
            &Type::Numeric(NumericType::Float64),
            &format!("{path}.gap"),
            states,
            function_infos,
            constants,
            types,
            extractions,
            scope,
        )?;
        for bid in b {
            if !list_bindings.contains(&bid) {
                list_bindings.push(bid);
            }
        }
        v
    } else {
        let idx = push_constant(constants, Constant::F64(0.0), path)?;
        TypedNodeValue::Constant(idx)
    };
    let scroll_pos_val = if let Some(pos_var) = ext.scroll_position {
        let expr = Expr::State(pos_var.to_owned(), Type::Numeric(NumericType::Int32));
        let (v, b) = lower_single_render_value(
            &expr,
            &Type::Numeric(NumericType::Int32),
            &format!("{path}.scroll_position"),
            states,
            function_infos,
            constants,
            types,
            extractions,
            scope,
        )?;
        for bid in b {
            if !list_bindings.contains(&bid) {
                list_bindings.push(bid);
            }
        }
        let setter_name = format!("{app_name}::fastlist::{path}::scroll_pos_setter");
        let setter_id = portable_widgets::synthesize_state_setter(
            &setter_name,
            pos_var,
            Type::Numeric(NumericType::Int32),
            "__pos",
            &[],
            app_name,
            states,
            function_infos,
            constants,
            functions,
            types,
            scope,
            path,
        )?;
        list_functions.push(setter_id);
        v
    } else {
        let idx = push_constant(constants, Constant::I32(-1), path)?;
        TypedNodeValue::Constant(idx)
    };
    let scroll_pos_fn_idx = if ext.scroll_position.is_some() {
        (list_functions.len() - 1) as i64
    } else {
        -1
    };
    let end_fn_idx = if let Some(actions) = ext.on_end_reached {
        let id = synthesize_render_hook(
            format!("{app_name}::fastlist::{path}::on_end_reached"),
            false,
            actions,
            path,
            app_name,
            states,
            function_infos,
            constants,
            functions,
            types,
            scope,
        )?;
        let idx = list_functions.len() as i64;
        list_functions.push(id);
        idx
    } else {
        -1
    };
    let scroll_fn_idx = if let Some(actions) = ext.on_scroll {
        let id = synthesize_render_hook(
            format!("{app_name}::fastlist::{path}::on_scroll"),
            false,
            actions,
            path,
            app_name,
            states,
            function_infos,
            constants,
            functions,
            types,
            scope,
        )?;
        let idx = list_functions.len() as i64;
        list_functions.push(id);
        idx
    } else {
        -1
    };
    let drag_fn_idx = if let Some(actions) = ext.on_scroll_begin_drag {
        let id = synthesize_render_hook(
            format!("{app_name}::fastlist::{path}::on_scroll_begin_drag"),
            false,
            actions,
            path,
            app_name,
            states,
            function_infos,
            constants,
            functions,
            types,
            scope,
        )?;
        let idx = list_functions.len() as i64;
        list_functions.push(id);
        idx
    } else {
        -1
    };
    let (move_enabled_val, move_fn_idx) = if let Some(mv) = ext.on_move {
        let (v, b) = lower_bool_expr(
            &mv.enabled,
            &format!("{path}.on_move.enabled"),
            states,
            function_infos,
            constants,
            types,
            extractions,
            scope,
        )?;
        for bid in b {
            if !list_bindings.contains(&bid) {
                list_bindings.push(bid);
            }
        }
        let id = synthesize_render_hook_with_params(
            format!("{app_name}::fastlist::{path}::on_move"),
            false,
            vec![
                nexa_ir::FunctionParameter {
                    name: mv.from.clone(),
                    ty: Type::Numeric(NumericType::Int32),
                },
                nexa_ir::FunctionParameter {
                    name: mv.to.clone(),
                    ty: Type::Numeric(NumericType::Int32),
                },
            ],
            &mv.actions,
            path,
            app_name,
            states,
            function_infos,
            constants,
            functions,
            types,
            scope,
        )?;
        let idx = list_functions.len() as i64;
        list_functions.push(id);
        (v, idx)
    } else {
        (TypedNodeValue::Bool(false), -1)
    };
    let (refresh_state_val, refresh_fn_idx) = if let Some(rf) = ext.refresh {
        let expr = Expr::State(rf.state.clone(), Type::Bool);
        let (v, b) = lower_single_render_value(
            &expr,
            &Type::Bool,
            &format!("{path}.refresh.state"),
            states,
            function_infos,
            constants,
            types,
            extractions,
            scope,
        )?;
        for bid in b {
            if !list_bindings.contains(&bid) {
                list_bindings.push(bid);
            }
        }
        let id = portable_widgets::synthesize_state_setter(
            &format!("{app_name}::fastlist::{path}::refresh"),
            &rf.state,
            Type::Bool,
            "__refreshing",
            &rf.actions,
            app_name,
            states,
            function_infos,
            constants,
            functions,
            types,
            scope,
            path,
        )?;
        let idx = list_functions.len() as i64;
        list_functions.push(id);
        (v, idx)
    } else {
        (TypedNodeValue::Bool(false), -1)
    };
    let sticky_slot = if let Some(sticky_nodes) = ext.sticky_header {
        let mut ids = Vec::with_capacity(sticky_nodes.len());
        for (i, n) in sticky_nodes.iter().enumerate() {
            ids.push(lower_render_node(
                n,
                &format!("{path}.sticky_header[{i}]"),
                app_name,
                states,
                function_infos,
                constants,
                functions,
                output,
                node_ids,
                requires_abi2,
                requires_abi4,
                image_resources,
                resource_descriptors,
                screens,
                types,
                extractions,
                false,
                components,
                scope,
                slot_sink,
                binding_sink,
                used_state_ids,
                used_binding_ids,
            )?);
        }
        let slot_idx = list_slots.len() as i64;
        list_slots.push(ids);
        slot_idx
    } else {
        -1
    };
    let (swipe_slot, swipe_edge, swipe_full) = if let Some(swipe) = ext.swipe_actions {
        let mut ids = Vec::with_capacity(swipe.children.len());
        for (i, n) in swipe.children.iter().enumerate() {
            ids.push(lower_render_node(
                n,
                &format!("{path}.swipe_actions[{i}]"),
                app_name,
                states,
                function_infos,
                constants,
                functions,
                output,
                node_ids,
                requires_abi2,
                requires_abi4,
                image_resources,
                resource_descriptors,
                screens,
                types,
                extractions,
                true,
                components,
                row_scope,
                slot_sink,
                binding_sink,
                used_state_ids,
                used_binding_ids,
            )?);
        }
        let slot_idx = list_slots.len() as i64;
        list_slots.push(ids);
        let edge_str = match swipe.edge {
            nexa_ir::FastListSwipeEdge::Leading => "leading",
            nexa_ir::FastListSwipeEdge::Trailing => "trailing",
        };
        (slot_idx, edge_str, u8::from(swipe.allows_full_swipe))
    } else {
        (-1, "trailing", 0)
    };
    let spec = format!(
        "hasScrollPos={};scrollPosFn={scroll_pos_fn_idx};endFn={end_fn_idx};scrollFn={scroll_fn_idx};dragFn={drag_fn_idx};moveFn={move_fn_idx};refreshFn={refresh_fn_idx};stickySlot={sticky_slot};swipeSlot={swipe_slot};swipeEdge={swipe_edge};swipeFull={swipe_full};hasDynGap={}",
        u8::from(ext.scroll_position.is_some()),
        u8::from(has_dyn_gap),
    );
    let spec_c = push_constant(constants, Constant::String(spec), path)?;
    arguments.extend([
        TypedNodeValue::I64(17),
        TypedNodeValue::Constant(spec_c),
        scroll_enabled_val,
        dyn_gap_val,
        scroll_pos_val,
        move_enabled_val,
        refresh_state_val,
    ]);
    Ok(())
}

fn append_fast_list_options_arguments(
    common: &nexa_ir::ListCommon,
    arguments: &mut Vec<TypedNodeValue>,
    constants: &mut Vec<Constant>,
    path: &str,
) -> Result<(), PortableCompileError> {
    let item_extent = common.item_extent;
    let gap = match &common.gap {
        NumberExpression::Static(v) => *v,
        _ => 0.0,
    };
    let axis_suffix = match common.axis {
        ListAxis::Vertical | ListAxis::Horizontal => None,
        ListAxis::Grid { columns } => Some(format!("grid:{columns}")),
        ListAxis::AutoGrid { min_cell_width } => Some(format!("autogrid:{min_cell_width}")),
        ListAxis::Masonry { columns } => Some(format!("masonry:{columns}")),
    };
    if item_extent.is_none()
        && gap == 0.0
        && common.show_dividers
        && !common.hide_horizontal_scrollbar
        && !common.hide_vertical_scrollbar
        && !common.reverse_layout
        && !common.page_snap
        && axis_suffix.is_none()
    {
        return Ok(());
    }
    let mut encoded = format!(
        "itemExtent={};gap={};reverse={};dividers={};hideH={};hideV={};pageSnap={}",
        item_extent.map_or_else(String::new, |v| v.to_string()),
        gap,
        u8::from(common.reverse_layout),
        u8::from(common.show_dividers),
        u8::from(common.hide_horizontal_scrollbar),
        u8::from(common.hide_vertical_scrollbar),
        u8::from(common.page_snap),
    );
    if let Some(axis) = axis_suffix {
        encoded.push_str(&format!(";axis={axis}"));
    }
    let idx = push_constant(constants, Constant::String(encoded), path)?;
    arguments.push(TypedNodeValue::I64(16));
    arguments.push(TypedNodeValue::Constant(idx));
    Ok(())
}

/// Render argument for a direct collection-row binding read (ABI 8):
/// the item itself (item/section-item extraction over the collection
/// path), the row index, or the section index.
#[allow(clippy::type_complexity)]
fn row_binding_arg(
    row_item: &RowItemScope,
    name: &str,
    path: &str,
    constants: &mut Vec<Constant>,
    extractions: &mut ExtractionRegistry,
) -> Result<(Vec<TypedNodeValue>, Vec<BindingId>, Vec<FunctionId>), PortableCompileError> {
    if row_item.name == name {
        if !matches!(
            row_item.element_type,
            RegisterType::Bool
                | RegisterType::String
                | RegisterType::I32
                | RegisterType::I64
                | RegisterType::F64
        ) || !(1..=5).contains(&row_item.element_type_id)
        {
            return Err(unsupported(
                path,
                "aggregate extraction",
                "row item extraction results must be scalar (Bool, String, Int32, Int64, or Float64)",
            ));
        }
        let mut steps = row_item.collection_steps.clone();
        steps.push(match row_item.mode {
            BindingMode::SectionItem => ExtractionStep::SectionRowElement,
            _ => ExtractionStep::RowItemElement,
        });
        let (argument, binding) = extractions.register(
            &row_item.collection_state,
            row_item.mode,
            &steps,
            None,
            row_item.element_type.clone(),
            row_item.element_type_id,
            constants,
            path,
        )?;
        return Ok((vec![argument], vec![binding], vec![]));
    }
    let mode = if row_item.section_name.as_deref() == Some(name) {
        BindingMode::SectionIndexValue
    } else {
        BindingMode::RowIndexValue
    };
    let (argument, binding) = extractions.register(
        &row_item.collection_state,
        mode,
        &[],
        None,
        RegisterType::I32,
        3,
        constants,
        path,
    )?;
    Ok((vec![argument], vec![binding], vec![]))
}

/// Render-value lowering with computed-binding fallback: shapes the
/// direct extraction path cannot represent (function calls, ternary,
/// arithmetic, coalesce, transforms in render position, ...) are
/// materialized into hidden state slots recomputed by synthesized
/// VM functions at every mutating-function exit (Wave 1 computed
/// bindings). Canonical-mode only for now; row-mode computed values
/// keep the precise diagnostic until host-side evaluation lands.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
fn lower_render_value(
    expression: &Expr,
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    mode: BindingMode,
    scope: &RenderScope,
) -> Result<(Vec<TypedNodeValue>, Vec<BindingId>, Vec<FunctionId>), PortableCompileError> {
    // Snapshot mutable registries so a failed direct lowering can be
    // rolled back before registering the computed fallback (no orphan
    // descriptors/constants from the discarded attempt).
    let constants_len = constants.len();
    let descriptors_len = extractions.descriptors.len();
    let by_key_snapshot = extractions.by_key.clone();
    let result_types_snapshot = extractions.result_types.clone();
    let fallback_snapshot = extractions.fallback_indices.clone();
    let slot_additions_snapshot = extractions.slot_additions.clone();
    let used_ids_snapshot = extractions.used_ids.clone();
    let computed_by_key_snapshot = extractions.computed_by_key.clone();
    let computed_len = extractions.computed_pending.len();
    let row_computed_len = extractions.row_computed_pending.len();
    let row_fn_snapshot = extractions.row_fn_result_types.clone();
    match lower_render_value_inner(
        expression,
        path,
        states,
        function_infos,
        constants,
        types,
        extractions,
        mode,
        scope,
    ) {
        Ok(values) => Ok(values),
        Err(original @ PortableCompileError::Unsupported(_)) => {
            if scope.row_item.is_none()
                && let Some((result_ty, register_ty, type_id)) =
                    computed_candidate(expression, types, mode)
            {
                constants.truncate(constants_len);
                extractions.descriptors.truncate(descriptors_len);
                extractions.by_key = by_key_snapshot;
                extractions.result_types = result_types_snapshot;
                extractions.fallback_indices = fallback_snapshot;
                extractions.slot_additions = slot_additions_snapshot;
                extractions.used_ids = used_ids_snapshot;
                extractions.computed_by_key = computed_by_key_snapshot;
                extractions.computed_pending.truncate(computed_len);
                extractions.row_computed_pending.truncate(row_computed_len);
                extractions.row_fn_result_types = row_fn_snapshot;
                let binding = extractions.register_computed(
                    expression.clone(),
                    result_ty,
                    register_ty,
                    type_id,
                    scope,
                );
                return Ok((
                    vec![TypedNodeValue::Binding(binding)],
                    vec![binding],
                    vec![],
                ));
            }
            if let Some(row_item) = &scope.row_item
                && let Some(result_ty) = expr_result_type(expression)
                && let Some(register_ty) = types.register_type(&result_ty)
                && let Some(type_id) = types.descriptor_id(&result_ty)
            {
                constants.truncate(constants_len);
                extractions.descriptors.truncate(descriptors_len);
                extractions.by_key = by_key_snapshot;
                extractions.result_types = result_types_snapshot;
                extractions.fallback_indices = fallback_snapshot;
                extractions.slot_additions = slot_additions_snapshot;
                extractions.used_ids = used_ids_snapshot;
                extractions.computed_by_key = computed_by_key_snapshot;
                extractions.computed_pending.truncate(computed_len);
                extractions.row_computed_pending.truncate(row_computed_len);
                extractions.row_fn_result_types = row_fn_snapshot;
                let fn_id = extractions.register_row_computed(
                    expression.clone(),
                    result_ty,
                    register_ty,
                    type_id,
                    scope,
                    row_item,
                );
                return Ok((vec![TypedNodeValue::Function(fn_id)], vec![], vec![]));
            }
            Err(original)
        }
        Err(other) => Err(other),
    }
}

/// Eligibility + result typing for computed materialization.
/// Returns `None` when the expression has no recoverable result type
/// or is not eligible (row modes, constants, direct state reads).
fn computed_candidate(
    expression: &Expr,
    types: &mut PortableTypes,
    mode: BindingMode,
) -> Option<(Type, RegisterType, u32)> {
    if mode != BindingMode::Canonical {
        return None;
    }
    if matches!(
        expression,
        Expr::String(_)
            | Expr::Bool(_)
            | Expr::Number { .. }
            | Expr::State(..)
            | Expr::Local(..)
            | Expr::Interpolation(_)
            | Expr::Located { .. }
    ) {
        return None;
    }
    let result_ty = expr_result_type(expression)?;
    if result_ty == Type::Void {
        return None;
    }
    let register_ty = types.register_type(&result_ty)?;
    let type_id = types.descriptor_id(&result_ty)?;
    Some((result_ty, register_ty, type_id))
}

fn computed_key(expression: &Expr, result_ty: &Type) -> String {
    format!("computed:{result_ty:?}:{:?}", strip_located(expression))
}

fn strip_located(expression: &Expr) -> &Expr {
    match expression {
        Expr::Located { expression, .. } => strip_located(expression),
        other => other,
    }
}

/// Best-effort typed-IR result type of an expression, used to type
/// synthesized computed-render and derived recompute functions.
fn expr_result_type(expression: &Expr) -> Option<Type> {
    match expression {
        Expr::Located { expression, .. } => expr_result_type(expression),
        Expr::String(_) => Some(Type::String),
        Expr::Bool(_) => Some(Type::Bool),
        Expr::Number { ty, .. } => Some(Type::Numeric(*ty)),
        Expr::State(_, ty) | Expr::Local(_, ty) | Expr::AnimatedState(_, ty) => Some(ty.clone()),
        Expr::This(ty) => Some(ty.clone()),
        Expr::Add(_, _, ty) => Some(Type::Numeric(*ty)),
        Expr::Arithmetic { ty, .. } => Some(Type::Numeric(*ty)),
        Expr::Negate { ty, .. } => Some(Type::Numeric(*ty)),
        Expr::Not(_) | Expr::Binary { .. } | Expr::Contains { .. } => Some(Type::Bool),
        Expr::Concat(..) | Expr::Interpolation(_) => Some(Type::String),
        Expr::LocalizedText { value, .. } => expr_result_type(value),
        Expr::Conditional { value_type, .. } => Some(value_type.clone()),
        Expr::Selection { value_type, .. } => Some(value_type.clone()),
        Expr::Coalesce(lhs, _) => expr_result_type(lhs).map(|ty| match ty {
            Type::Optional(inner) => *inner,
            other => other,
        }),
        Expr::Call { return_type, .. } => Some(return_type.clone()),
        Expr::NativeCall { return_type, .. } => Some(return_type.clone()),
        Expr::Member { field_type, .. } => Some(field_type.clone()),
        Expr::Index { element_type, .. } => Some(element_type.clone()),
        Expr::EnumValue { enum_name, .. } | Expr::EnumPayloadValue { enum_name, .. } => {
            Some(Type::Enum(enum_name.clone()))
        }
        Expr::PluginEnumValue {
            namespace,
            enum_name,
            ..
        } => Some(Type::Plugin {
            namespace: namespace.clone(),
            name: enum_name.clone(),
        }),
        Expr::Array(items) => items
            .first()
            .and_then(expr_result_type)
            .map(|ty| Type::Array(Box::new(ty))),
        Expr::Set(items) => items
            .first()
            .and_then(expr_result_type)
            .map(|ty| Type::Set(Box::new(ty))),
        Expr::Pair(first, second) => Some(Type::Pair(
            Box::new(expr_result_type(first)?),
            Box::new(expr_result_type(second)?),
        )),
        Expr::Triple(first, second, third) => Some(Type::Triple(
            Box::new(expr_result_type(first)?),
            Box::new(expr_result_type(second)?),
            Box::new(expr_result_type(third)?),
        )),
        Expr::Await(inner) | Expr::TryAwait(inner) => expr_result_type(inner),
        Expr::BytesFromText { .. } | Expr::BytesFromArray { .. } => Some(Type::Bytes),
        Expr::BytesCount { .. } => Some(Type::Numeric(NumericType::Int32)),
        Expr::TimeCall { return_type, .. } => Some(return_type.clone()),
        Expr::Range { start, .. } => expr_result_type(start).map(|ty| Type::Array(Box::new(ty))),
        Expr::NavigationPushForResult { result_type, .. } => {
            Some(Type::Optional(Box::new(result_type.clone())))
        }
        Expr::Icon(_) | Expr::IconWith { .. } => Some(Type::Icon),
        Expr::ScreenWidth | Expr::ScreenHeight | Expr::SystemInset(_) => {
            Some(Type::Numeric(NumericType::Float64))
        }
        Expr::IsRegularWidth
        | Expr::IsCompactWidth
        | Expr::IsRegularHeight
        | Expr::IsCompactHeight
        | Expr::NavigationCanGoBack => Some(Type::Bool),
        _ => None,
    }
}

/// Lower a presentation field to exactly one render value
/// (constant/binding/extraction/computed-materialized binding).
/// Multi-value shapes (interpolation templates) roll back and
/// materialize through the computed-slot pipeline instead.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
fn lower_single_render_value(
    expression: &Expr,
    expected: &Type,
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    scope: &RenderScope,
) -> Result<(TypedNodeValue, Vec<BindingId>), PortableCompileError> {
    let constants_len = constants.len();
    let descriptors_len = extractions.descriptors.len();
    let by_key_snapshot = extractions.by_key.clone();
    let result_types_snapshot = extractions.result_types.clone();
    let fallback_snapshot = extractions.fallback_indices.clone();
    let slot_additions_snapshot = extractions.slot_additions.clone();
    let used_ids_snapshot = extractions.used_ids.clone();
    let computed_by_key_snapshot = extractions.computed_by_key.clone();
    let computed_len = extractions.computed_pending.len();
    let row_computed_len = extractions.row_computed_pending.len();
    let row_fn_snapshot = extractions.row_fn_result_types.clone();
    match lower_render_value(
        expression,
        path,
        states,
        function_infos,
        constants,
        types,
        extractions,
        BindingMode::Canonical,
        scope,
    ) {
        Ok((mut values, bindings, _)) if values.len() == 1 => {
            Ok((values.pop().expect("one value"), bindings))
        }
        _ => {
            constants.truncate(constants_len);
            extractions.descriptors.truncate(descriptors_len);
            extractions.by_key = by_key_snapshot;
            extractions.result_types = result_types_snapshot;
            extractions.fallback_indices = fallback_snapshot;
            extractions.slot_additions = slot_additions_snapshot;
            extractions.used_ids = used_ids_snapshot;
            extractions.computed_by_key = computed_by_key_snapshot;
            extractions.computed_pending.truncate(computed_len);
            extractions.row_computed_pending.truncate(row_computed_len);
            extractions.row_fn_result_types = row_fn_snapshot;
            let register_ty = types.register_type(expected).ok_or_else(|| {
                unsupported(
                    path,
                    "screen presentation value",
                    "value type is outside the portable subset",
                )
            })?;
            let type_id = types.descriptor_id(expected).ok_or_else(|| {
                unsupported(
                    path,
                    "screen presentation value",
                    "value type is outside the portable subset",
                )
            })?;
            if let Some(row_item) = &scope.row_item {
                let fn_id = extractions.register_row_computed(
                    expression.clone(),
                    expected.clone(),
                    register_ty,
                    type_id,
                    scope,
                    row_item,
                );
                return Ok((TypedNodeValue::Function(fn_id), Vec::new()));
            }
            let binding = extractions.register_computed(
                expression.clone(),
                expected.clone(),
                register_ty,
                type_id,
                scope,
            );
            Ok((TypedNodeValue::Binding(binding), vec![binding]))
        }
    }
}

fn encode_color_value(value: &nexa_ir::ColorValue) -> String {
    fn hex(color: &nexa_ir::Color) -> String {
        if color.alpha == 255 {
            format!("#{:02X}{:02X}{:02X}", color.red, color.green, color.blue)
        } else {
            format!(
                "#{:02X}{:02X}{:02X}{:02X}",
                color.red, color.green, color.blue, color.alpha
            )
        }
    }
    match value {
        nexa_ir::ColorValue::Static(color) => hex(color),
        nexa_ir::ColorValue::Adaptive { light, dark } => {
            format!("adaptive:{}:{}", hex(light), hex(dark))
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
fn lower_render_value_inner(
    expression: &Expr,
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    _function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    mode: BindingMode,
    scope: &RenderScope,
) -> Result<(Vec<TypedNodeValue>, Vec<BindingId>, Vec<FunctionId>), PortableCompileError> {
    match expression {
        Expr::Located { expression, .. } => lower_render_value(
            expression,
            path,
            states,
            _function_infos,
            constants,
            types,
            extractions,
            mode,
            scope,
        ),
        Expr::LocalizedText { key, value, .. } => {
            if matches!(value.as_ref(), Expr::Interpolation(_)) {
                // Interpolated localized text (pinned ABI 7 shape): first
                // constant argument is the localization key (template),
                // followed by the interpolation binding arguments. Static
                // localized text below keeps the historical single-arg shape.
                let mut arguments = vec![TypedNodeValue::Constant(push_constant(
                    constants,
                    Constant::String(key.clone()),
                    path,
                )?)];
                let mut bindings = Vec::new();
                if let Expr::Interpolation(parts) = value.as_ref() {
                    for part in parts {
                        if let InterpolatedPart::Value(arg) = part {
                            let (arg_values, arg_bindings, _) = lower_render_value(
                                arg,
                                path,
                                states,
                                _function_infos,
                                constants,
                                types,
                                extractions,
                                mode,
                                scope,
                            )?;
                            arguments.extend(arg_values);
                            bindings.extend(arg_bindings);
                        }
                    }
                }
                Ok((arguments, bindings, vec![]))
            } else {
                lower_render_value(
                    value,
                    path,
                    states,
                    _function_infos,
                    constants,
                    types,
                    extractions,
                    mode,
                    scope,
                )
            }
        }
        Expr::Interpolation(parts) => {
            // Plain interpolation in a render value follows the same
            // template shape, with the source-derived key as template.
            let key = nexa_ir::localization::source_key(expression).ok_or_else(|| {
                unsupported(
                    path,
                    "interpolated text",
                    "interpolation has no derivable localization template key",
                )
            })?;
            let mut arguments = vec![TypedNodeValue::Constant(push_constant(
                constants,
                Constant::String(key),
                path,
            )?)];
            let mut bindings = Vec::new();
            for part in parts {
                if let InterpolatedPart::Value(arg) = part {
                    let (arg_values, arg_bindings, _) = lower_render_value(
                        arg,
                        path,
                        states,
                        _function_infos,
                        constants,
                        types,
                        extractions,
                        mode,
                        scope,
                    )?;
                    arguments.extend(arg_values);
                    bindings.extend(arg_bindings);
                }
            }
            Ok((arguments, bindings, vec![]))
        }
        Expr::Concat(lhs, rhs) => match (scalar_constant(lhs), scalar_constant(rhs)) {
            (Some(Constant::String(a)), Some(Constant::String(b))) => Ok((
                vec![TypedNodeValue::Constant(push_constant(
                    constants,
                    Constant::String(a + &b),
                    path,
                )?)],
                vec![],
                vec![],
            )),
            _ => Err(unsupported(
                path,
                "string concatenation render value",
                "only constant string concatenation folds in render values; binding concatenation needs a template interpolation shape (use an interpolated localized string)",
            )),
        },
        Expr::Local(name, ty) => {
            if let Some(row_item) = &scope.row_item
                && (row_item.name == *name
                    || row_item.index_name.as_deref() == Some(name.as_str())
                    || row_item.section_name.as_deref() == Some(name.as_str()))
            {
                row_binding_arg(row_item, name, path, constants, extractions)
            } else if let Some((section_name, state)) = &scope.section_name
                && section_name == name
            {
                let (argument, binding) = extractions.register(
                    state,
                    BindingMode::SectionIndexValue,
                    &[],
                    None,
                    RegisterType::I32,
                    3,
                    constants,
                    path,
                )?;
                Ok((vec![argument], vec![binding], vec![]))
            } else if scope.props.contains_key(name) || scope.locals.contains_key(name) {
                lower_render_value(
                    &Expr::State(name.clone(), ty.clone()),
                    path,
                    states,
                    _function_infos,
                    constants,
                    types,
                    extractions,
                    mode,
                    scope,
                )
            } else {
                Err(unsupported(
                    path,
                    "local render value",
                    &format!(
                        "local `{name}` is not a component prop or scoped state in this render scope"
                    ),
                ))
            }
        }
        Expr::String(value) => Ok((
            vec![TypedNodeValue::Constant(push_constant(
                constants,
                Constant::String(value.clone()),
                path,
            )?)],
            vec![],
            vec![],
        )),
        Expr::Bool(value) => Ok((
            vec![TypedNodeValue::Constant(push_constant(
                constants,
                Constant::Bool(*value),
                path,
            )?)],
            vec![],
            vec![],
        )),
        Expr::Number { raw, ty } => {
            let constant = canonical_numeric_constant(raw, *ty)
                .map_err(|why| unsupported(path, "text value", &why))?;
            Ok((
                vec![TypedNodeValue::Constant(push_constant(
                    constants, constant, path,
                )?)],
                vec![],
                vec![],
            ))
        }
        Expr::State(name, ty) => {
            // ABI 8 collection-row bindings shadow props and states.
            if let Some(row_item) = &scope.row_item
                && (row_item.name == *name
                    || row_item.index_name.as_deref() == Some(name.as_str())
                    || row_item.section_name.as_deref() == Some(name.as_str()))
            {
                return row_binding_arg(row_item, name, path, constants, extractions);
            }
            if let Some((section_name, state)) = &scope.section_name
                && section_name == name
            {
                let (argument, binding) = extractions.register(
                    state,
                    BindingMode::SectionIndexValue,
                    &[],
                    None,
                    RegisterType::I32,
                    3,
                    constants,
                    path,
                )?;
                return Ok((vec![argument], vec![binding], vec![]));
            }
            if let Some(prop) = scope.props.get(name).cloned()
                && !matches!(&prop, Expr::State(p, _) if p == name)
            {
                return lower_render_value(
                    &prop,
                    path,
                    states,
                    _function_infos,
                    constants,
                    types,
                    extractions,
                    mode,
                    scope,
                );
            }
            let owned_state = scope
                .locals
                .get(name)
                .cloned()
                .or_else(|| states.get(name).cloned());
            let Some(owned_state) = owned_state else {
                return Err(unsupported(
                    path,
                    "text state binding",
                    &format!("state `{name}` is not a portable app state"),
                ));
            };
            let state = &owned_state;
            if types.register_type(ty).as_ref() != Some(&state.register_type) {
                return Err(unsupported(
                    path,
                    "text state binding",
                    "state expression type does not match its declaration",
                ));
            }
            // Derived slots are canonical materialized values in
            // every row mode (recompute-on-read in statement contexts
            // keeps them fresh; render reads the slot directly).
            if extractions.derived_bindings.contains(&state.binding) {
                return Ok((
                    vec![TypedNodeValue::Binding(state.binding)],
                    vec![state.binding],
                    vec![],
                ));
            }
            // Inside a count-FastList row a scalar state read resolves
            // against the row-keyed instance, so it lowers to an empty-path
            // extraction binding instead of the canonical direct binding.
            if mode == BindingMode::RowIndex {
                let (argument, binding) = extractions.register(
                    state,
                    mode,
                    &[],
                    None,
                    state.register_type.clone(),
                    state.type_id,
                    constants,
                    path,
                )?;
                return Ok((vec![argument], vec![binding], vec![]));
            }
            Ok((
                vec![TypedNodeValue::Binding(state.binding)],
                vec![state.binding],
                vec![],
            ))
        }
        Expr::Member { .. } | Expr::Index { .. } | Expr::Selection { .. } => {
            lower_extraction_value(
                expression,
                path,
                states,
                constants,
                types,
                extractions,
                mode,
                scope,
            )
        }
        Expr::Call { .. } => Err(unsupported(
            path,
            "render function binding",
            "function calls in render values are unsupported until the native invocation ABI carries typed arguments and values",
        )),
        _ => Err(unsupported(
            path,
            expression_name(expression),
            "text values must be scalar constants, app state reads, or scalar extractions from app state",
        )),
    }
}

fn render_value_matches(
    value: &TypedNodeValue,
    expected: &RegisterType,
    states: &BTreeMap<String, StateInfo>,
    constants: &[Constant],
    extractions: &ExtractionRegistry,
) -> bool {
    match value {
        TypedNodeValue::Constant(index) => constants
            .get(*index as usize)
            .is_some_and(|constant| &value_type(constant) == expected),
        TypedNodeValue::Binding(binding) => {
            states
                .values()
                .any(|state| state.binding == *binding && &state.register_type == expected)
                || extractions.result_type(*binding) == Some(expected)
        }
        TypedNodeValue::Extraction { binding, .. } => {
            extractions.result_type(*binding) == Some(expected)
        }
        TypedNodeValue::Function(fn_id) => {
            extractions.row_fn_result_types.get(fn_id) == Some(expected)
        }
        _ => false,
    }
}

/// A state-rooted render path resolved to a scalar extraction.
struct ResolvedStatePath {
    state: StateInfo,
    steps: Vec<ExtractionStep>,
    result_type: RegisterType,
    result_type_id: u32,
    fallback: Option<Constant>,
    /// ABI 8: extraction mode for collection-row item reads; canonical
    /// everywhere else (the caller's row-index mode then applies).
    mode: BindingMode,
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
fn lower_extraction_value(
    expression: &Expr,
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    constants: &mut Vec<Constant>,
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    mode: BindingMode,
    scope: &RenderScope,
) -> Result<(Vec<TypedNodeValue>, Vec<BindingId>, Vec<FunctionId>), PortableCompileError> {
    let Some(resolved) = resolve_state_path(expression, states, types, path, scope)? else {
        return Err(unsupported(
            path,
            expression_name(expression),
            "text values must be scalar constants, app state reads, or scalar extractions from app state",
        ));
    };
    if !matches!(
        resolved.result_type,
        RegisterType::Bool
            | RegisterType::String
            | RegisterType::I32
            | RegisterType::I64
            | RegisterType::F64
    ) || !(1..=5).contains(&resolved.result_type_id)
    {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "extraction results must be scalar (Bool, String, Int32, Int64, or Float64); aggregate results fail closed",
        ));
    }
    // ABI 8 row-item modes (Item/SectionItem) ride the resolved path;
    // canonical paths keep the caller's mode (RowIndex in count rows).
    let effective_mode = if resolved.mode == BindingMode::Canonical {
        mode
    } else {
        resolved.mode
    };
    let (argument, binding) = extractions.register(
        &resolved.state,
        effective_mode,
        &resolved.steps,
        resolved.fallback,
        resolved.result_type,
        resolved.result_type_id,
        constants,
        path,
    )?;
    Ok((vec![argument], vec![binding], vec![]))
}

fn resolve_state_path(
    expression: &Expr,
    states: &BTreeMap<String, StateInfo>,
    types: &mut PortableTypes,
    path: &str,
    scope: &RenderScope,
) -> Result<Option<ResolvedStatePath>, PortableCompileError> {
    match expression {
        Expr::Located { expression, .. } => {
            resolve_state_path(expression, states, types, path, scope)
        }
        Expr::LocalizedText { value, .. } => resolve_state_path(value, states, types, path, scope),
        Expr::Local(name, ty) => {
            // ABI 8 collection-row item: resolve against the collection
            // state path under the row item/section-item mode.
            if let Some(row_item) = &scope.row_item
                && row_item.name == *name
            {
                if types.register_type(ty).as_ref() != Some(&row_item.element_type) {
                    return Err(unsupported(
                        path,
                        "aggregate extraction",
                        "row item expression type does not match the collection element type",
                    ));
                }
                let mut steps = row_item.collection_steps.clone();
                steps.push(match row_item.mode {
                    BindingMode::SectionItem => ExtractionStep::SectionRowElement,
                    _ => ExtractionStep::RowItemElement,
                });
                return Ok(Some(ResolvedStatePath {
                    state: row_item.collection_state.clone(),
                    steps,
                    result_type: row_item.element_type.clone(),
                    result_type_id: row_item.element_type_id,
                    fallback: None,
                    mode: row_item.mode,
                }));
            }
            if let Some(prop) = scope.props.get(name).cloned()
                && !matches!(&prop, Expr::Local(p, _) if p == name)
            {
                return resolve_state_path(&prop, states, types, path, scope);
            }
            if let Some(state) = scope.locals.get(name).cloned() {
                if types.register_type(ty).as_ref() != Some(&state.register_type) {
                    return Err(unsupported(
                        path,
                        "aggregate extraction",
                        "local expression type does not match its declaration",
                    ));
                }
                return Ok(Some(ResolvedStatePath {
                    state: state.clone(),
                    steps: vec![],
                    result_type: state.register_type,
                    result_type_id: state.type_id,
                    fallback: None,
                    mode: BindingMode::Canonical,
                }));
            }
            Ok(None)
        }
        Expr::State(name, ty) => {
            if let Some(row_item) = &scope.row_item
                && row_item.name == *name
            {
                if types.register_type(ty).as_ref() != Some(&row_item.element_type) {
                    return Err(unsupported(
                        path,
                        "aggregate extraction",
                        "row item expression type does not match the collection element type",
                    ));
                }
                let mut steps = row_item.collection_steps.clone();
                steps.push(match row_item.mode {
                    BindingMode::SectionItem => ExtractionStep::SectionRowElement,
                    _ => ExtractionStep::RowItemElement,
                });
                return Ok(Some(ResolvedStatePath {
                    state: row_item.collection_state.clone(),
                    steps,
                    result_type: row_item.element_type.clone(),
                    result_type_id: row_item.element_type_id,
                    fallback: None,
                    mode: row_item.mode,
                }));
            }
            if let Some(prop) = scope.props.get(name)
                && !matches!(prop, Expr::State(p, _) if p == name)
            {
                let prop = prop.clone();
                return resolve_state_path(&prop, states, types, path, scope);
            }
            let Some(state) = scope
                .locals
                .get(name)
                .cloned()
                .or_else(|| states.get(name).cloned())
            else {
                return Ok(None);
            };
            if types.register_type(ty).as_ref() != Some(&state.register_type) {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "state expression type does not match its declaration",
                ));
            }
            Ok(Some(ResolvedStatePath {
                state: state.clone(),
                steps: vec![],
                result_type: state.register_type,
                result_type_id: state.type_id,
                fallback: None,
                mode: BindingMode::Canonical,
            }))
        }
        Expr::Member {
            base,
            name,
            kind,
            field_type,
            ..
        } => {
            let Some(mut resolved) = resolve_state_path(base, states, types, path, scope)? else {
                return Ok(None);
            };
            let (step, result_type, result_type_id) =
                member_step(kind, name, field_type, &resolved.result_type, types, path)?;
            resolved.steps.push(step);
            resolved.result_type = result_type;
            resolved.result_type_id = result_type_id;
            Ok(Some(resolved))
        }
        Expr::Index {
            collection,
            index,
            optional,
            element_type,
            ..
        } => {
            if *optional {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "optional-indexed reads are outside the portable extraction subset",
                ));
            }
            let Some(mut resolved) = resolve_state_path(collection, states, types, path, scope)?
            else {
                return Ok(None);
            };
            let idx_unwrapped = match index.as_ref() {
                Expr::Located { expression, .. } => expression.as_ref(),
                other => other,
            };
            if let Some(row_item) = &scope.row_item
                && let Some(row_idx_name) = &row_item.index_name
                && matches!(
                    idx_unwrapped,
                    Expr::Local(n, _) | Expr::State(n, _) if n == row_idx_name
                )
            {
                let elem_reg = types.register_type(element_type).ok_or_else(|| {
                    unsupported(
                        path,
                        "aggregate extraction",
                        "indexed element type is outside the portable subset",
                    )
                })?;
                let elem_id = types
                    .descriptor_id(element_type)
                    .unwrap_or_else(|| types.descriptor_id_for_register_type(&elem_reg));
                resolved.steps.push(ExtractionStep::RowItemElement);
                resolved.mode = BindingMode::Item;
                resolved.result_type = elem_reg;
                resolved.result_type_id = elem_id;
                return Ok(Some(resolved));
            }
            let (step, result_type, result_type_id) =
                index_step(index, element_type, &resolved.result_type, types, path)?;
            resolved.steps.push(step);
            resolved.result_type = result_type;
            resolved.result_type_id = result_type_id;
            Ok(Some(resolved))
        }
        Expr::Selection {
            value,
            cases,
            else_value,
            value_type,
        } => {
            let Some(selector) = resolve_state_path(value, states, types, path, scope)? else {
                return Ok(None);
            };
            resolve_selection_path(
                selector,
                cases,
                else_value.as_deref(),
                value_type,
                types,
                path,
            )
        }
        _ => Ok(None),
    }
}

/// One validated member step applied to a walked value.
fn member_step(
    kind: &MemberKind,
    name: &str,
    field_type: &Type,
    base_type: &RegisterType,
    types: &mut PortableTypes,
    path: &str,
) -> Result<(ExtractionStep, RegisterType, u32), PortableCompileError> {
    match kind {
        MemberKind::StructField(field_name) => {
            let RegisterType::ValueType(type_id) = base_type else {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "field access requires a record value",
                ));
            };
            let Some(declared) = types.struct_fields.get(type_id).cloned() else {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "field access requires a declared record value",
                ));
            };
            let Some((position, (_, declared_ty))) = declared
                .iter()
                .enumerate()
                .find(|(_, (field, _))| field == field_name)
            else {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    &format!("record has no field `{field_name}`"),
                ));
            };
            let result_type = types.register_type(declared_ty).ok_or_else(|| {
                unsupported(
                    path,
                    "aggregate extraction",
                    "field type is outside the portable subset",
                )
            })?;
            if types.register_type(field_type).as_ref() != Some(&result_type) {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "field expression type does not match the declared field",
                ));
            }
            let result_type_id = types.descriptor_id(declared_ty).ok_or_else(|| {
                unsupported(
                    path,
                    "aggregate extraction",
                    "field type is outside the portable subset",
                )
            })?;
            let position = u32::try_from(position).map_err(|_| {
                unsupported(path, "aggregate extraction", "field index limit exceeded")
            })?;
            Ok((ExtractionStep::Field(position), result_type, result_type_id))
        }
        MemberKind::CollectionCount => {
            if !matches!(base_type, RegisterType::List(_)) {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "`.count` requires a list value in the portable extraction subset",
                ));
            }
            if types.register_type(field_type) != Some(RegisterType::I32) {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "`.count` must have Int32 type in the portable extraction subset",
                ));
            }
            Ok((ExtractionStep::ListLength, RegisterType::I32, 3))
        }
        _ => Err(unsupported(
            path,
            "aggregate extraction",
            &format!("member `{name}` is outside the portable extraction subset"),
        )),
    }
}

/// One validated constant-index step applied to a walked list value.
fn index_step(
    index: &Expr,
    element_type: &Type,
    base_type: &RegisterType,
    types: &mut PortableTypes,
    path: &str,
) -> Result<(ExtractionStep, RegisterType, u32), PortableCompileError> {
    let RegisterType::List(element) = base_type else {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "portable extraction indexing reads list values only",
        ));
    };
    let Some(raw) = constant_index(index) else {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "list extraction index must be a non-negative Int32 constant",
        ));
    };
    let element = (**element).clone();
    if types.register_type(element_type).as_ref() != Some(&element) {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "element type does not match the collection type",
        ));
    }
    let result_type_id = types.descriptor_id_for_register_type(&element);
    Ok((ExtractionStep::Index(raw), element, result_type_id))
}

fn constant_index(expression: &Expr) -> Option<u32> {
    match expression {
        Expr::Located { expression, .. } => constant_index(expression),
        Expr::Number {
            raw,
            ty: NumericType::Int32,
        } => {
            let value: i32 = raw.replace('_', "").parse().ok()?;
            u32::try_from(value).ok()
        }
        _ => None,
    }
}

fn is_pure_while_body(actions: &[Action]) -> bool {
    actions.iter().all(|action| match action {
        Action::Assign { .. } | Action::Expression(_) | Action::Break | Action::Continue => true,
        Action::If {
            then_branch,
            else_branch,
            ..
        } => {
            is_pure_while_body(then_branch) && else_branch.as_deref().is_none_or(is_pure_while_body)
        }
        _ => false,
    })
}

fn collect_assigned_names(actions: &[Action], out: &mut BTreeSet<String>) {
    for action in actions {
        match action {
            Action::Assign { name, .. } => {
                out.insert(name.clone());
            }
            Action::If {
                then_branch,
                else_branch,
                ..
            } => {
                collect_assigned_names(then_branch, out);
                if let Some(else_branch) = else_branch {
                    collect_assigned_names(else_branch, out);
                }
            }
            _ => {}
        }
    }
}

fn expr_is_pure_for_loop(expr: &Expr, out_idents: &mut BTreeSet<String>) -> bool {
    match expr {
        Expr::Located { .. }
        | Expr::Bool(_)
        | Expr::Number { .. }
        | Expr::String(_)
        | Expr::Local(..)
        | Expr::Add(..)
        | Expr::Arithmetic { .. }
        | Expr::Binary { .. }
        | Expr::Not(_)
        | Expr::Negate { .. }
        | Expr::Conditional { .. } => true,
        Expr::State(name, _) => {
            out_idents.insert(name.clone());
            true
        }
        _ => false,
    }
}

fn scalar_constant(expression: &Expr) -> Option<Constant> {
    match expression {
        Expr::Located { expression, .. } => scalar_constant(expression),
        Expr::String(value) => Some(Constant::String(value.clone())),
        Expr::Bool(value) => Some(Constant::Bool(*value)),
        Expr::Number { raw, ty } => {
            let raw = raw.replace('_', "");
            match ty {
                NumericType::Int32 => raw.parse().ok().map(Constant::I32),
                NumericType::Int64 => raw.parse().ok().map(Constant::I64),
                NumericType::Float64 => raw
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .map(Constant::F64),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Resolve a single-binding-case `Selection` over a state-rooted enum path:
/// the case result must walk from the bound payload local, and the else
/// value (when present) must be a scalar constant used as the extraction
/// fallback for non-matching variants.
fn resolve_selection_path(
    mut resolved: ResolvedStatePath,
    cases: &[nexa_ir::SelectionCase],
    else_value: Option<&Expr>,
    value_type: &Type,
    types: &mut PortableTypes,
    path: &str,
) -> Result<Option<ResolvedStatePath>, PortableCompileError> {
    let RegisterType::ValueType(enum_type_id) = resolved.result_type.clone() else {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "payload selection requires an enum state value",
        ));
    };
    if cases.len() != 1 {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "payload selection extraction requires exactly one binding case; multi-case dispatch fails closed",
        ));
    }
    let case = &cases[0];
    let Some(binding) = case.binding.as_ref() else {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "payload selection extraction requires a case payload binding",
        ));
    };
    let Expr::EnumValue {
        enum_name,
        case_name,
    } = &case.value
    else {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "payload selection requires an enum case pattern",
        ));
    };
    types.ensure_builtin_enum(enum_name);
    let Some((type_id, variant, payload_ty)) = types.enum_variant(enum_name, case_name) else {
        return Err(unsupported(
            path,
            "aggregate extraction",
            &format!("`{enum_name}.{case_name}` is not a declared case"),
        ));
    };
    if type_id != enum_type_id {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "selection case does not match the selector enum",
        ));
    }
    let Some(payload_ty) = payload_ty else {
        return Err(unsupported(
            path,
            "aggregate extraction",
            &format!("`{enum_name}.{case_name}` has no payload to bind"),
        ));
    };
    let payload_type = types.register_type(&payload_ty).ok_or_else(|| {
        unsupported(
            path,
            "aggregate extraction",
            "enum payload type is outside the portable subset",
        )
    })?;
    let payload_type_id = types.descriptor_id(&payload_ty).ok_or_else(|| {
        unsupported(
            path,
            "aggregate extraction",
            "enum payload type is outside the portable subset",
        )
    })?;
    let (suffix, result_type, result_type_id) = walk_payload_path(
        &case.result,
        binding,
        payload_type,
        payload_type_id,
        types,
        path,
    )?;
    if types.register_type(value_type).as_ref() != Some(&result_type) {
        return Err(unsupported(
            path,
            "aggregate extraction",
            "selection result type does not match the extracted payload type",
        ));
    }
    let fallback = match else_value {
        Some(expr) => Some(scalar_constant(expr).ok_or_else(|| {
            unsupported(
                path,
                "aggregate extraction",
                "payload selection fallback must be a scalar constant",
            )
        })?),
        None => {
            let exhaustive_single = types
                .enum_cases
                .get(&enum_type_id)
                .is_some_and(|declared| declared.len() == 1);
            if !exhaustive_single {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "payload selection without an else value requires a single-variant enum",
                ));
            }
            None
        }
    };
    resolved.steps.push(ExtractionStep::EnumPayload(variant));
    resolved.steps.extend(suffix);
    resolved.result_type = result_type;
    resolved.result_type_id = result_type_id;
    resolved.fallback = fallback;
    Ok(Some(resolved))
}

/// Walk a selection case result rooted at the bound payload local.
fn walk_payload_path(
    expression: &Expr,
    binding: &str,
    start_type: RegisterType,
    start_type_id: u32,
    types: &mut PortableTypes,
    path: &str,
) -> Result<(Vec<ExtractionStep>, RegisterType, u32), PortableCompileError> {
    match expression {
        Expr::Located { expression, .. } => {
            walk_payload_path(expression, binding, start_type, start_type_id, types, path)
        }
        Expr::LocalizedText { value, .. } => {
            walk_payload_path(value, binding, start_type, start_type_id, types, path)
        }
        Expr::Local(name, ty) => {
            if name != binding {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "selection result must read the bound payload",
                ));
            }
            if types.register_type(ty).as_ref() != Some(&start_type) {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "payload local type does not match the declared payload",
                ));
            }
            Ok((vec![], start_type, start_type_id))
        }
        Expr::Member {
            base,
            name,
            kind,
            field_type,
            ..
        } => {
            let (mut steps, base_type, _base_id) = walk_payload_path(
                base,
                binding,
                start_type.clone(),
                start_type_id,
                types,
                path,
            )?;
            let (step, result_type, result_type_id) =
                member_step(kind, name, field_type, &base_type, types, path)?;
            steps.push(step);
            Ok((steps, result_type, result_type_id))
        }
        Expr::Index {
            collection,
            index,
            optional,
            element_type,
            ..
        } => {
            if *optional {
                return Err(unsupported(
                    path,
                    "aggregate extraction",
                    "optional-indexed reads are outside the portable extraction subset",
                ));
            }
            let (mut steps, base_type, _base_id) = walk_payload_path(
                collection,
                binding,
                start_type.clone(),
                start_type_id,
                types,
                path,
            )?;
            let (step, result_type, result_type_id) =
                index_step(index, element_type, &base_type, types, path)?;
            steps.push(step);
            Ok((steps, result_type, result_type_id))
        }
        _ => Err(unsupported(
            path,
            "aggregate extraction",
            "selection result must be the bound payload or a field/index read from it",
        )),
    }
}

/// Lower a constant initializer expression against its expected type.
/// Aggregate forms (record construction, enum values, list literals)
/// become section-2 aggregate constants; the expected type supplies the
/// element/field/payload types, so empty list literals are representable
/// here even though untyped array literals are not.
/// Turn an expression-bodied recompute function (single value
/// return) into a store-to-slot function: the value return becomes
/// `StoreState` followed by a void return.
fn materialize_store(
    body: &mut nexa_bytecode::FunctionBody,
    slot: StateId,
    name: &str,
) -> Result<(), PortableCompileError> {
    let mut returns = body
        .instructions
        .iter()
        .enumerate()
        .filter_map(|(pc, instruction)| match instruction {
            Instruction::Return { value: Some(_) } => Some(pc),
            _ => None,
        });
    let Some(pc) = returns.next() else {
        return Err(unsupported(
            name,
            "computed store",
            "recompute function has no value return to materialize",
        ));
    };
    if returns.next().is_some() {
        return Err(unsupported(
            name,
            "computed store",
            "recompute function has multiple value returns",
        ));
    }
    let Instruction::Return {
        value: Some(register),
    } = body.instructions[pc]
    else {
        unreachable!("return pc identified above");
    };
    body.instructions[pc] = Instruction::Return { value: None };
    body.instructions.insert(
        pc,
        Instruction::StoreState {
            state: slot,
            src: register,
        },
    );
    body.validate()
        .map_err(|error| unsupported(name, "bytecode", &error.to_string()))
}

/// Insert recompute calls at every mutating function's exits
/// (Return / CallHostAsync suspension / Throw), skipping functions
/// reachable from the recompute functions themselves (their exits
/// would recurse). Jump targets past each insertion point shift.
fn insert_recompute_calls(
    functions: &mut [nexa_bytecode::FunctionBody],
    recompute_ids: &[FunctionId],
    materialized_slots: &BTreeSet<StateId>,
) -> Result<(), PortableCompileError> {
    if recompute_ids.is_empty() {
        return Ok(());
    }
    let recompute_set: BTreeSet<FunctionId> = recompute_ids.iter().copied().collect();
    let callees = |body: &nexa_bytecode::FunctionBody| -> Vec<FunctionId> {
        let mut out = Vec::new();
        for instruction in &body.instructions {
            match instruction {
                Instruction::Call { function, .. } => out.push(*function),
                Instruction::CallClosure { closure, .. } => {
                    if let Some(RegisterType::Closure(target)) =
                        body.registers.get(closure.0 as usize)
                    {
                        out.push(*target);
                    }
                }
                _ => {}
            }
        }
        out
    };
    // Functions reachable from recompute functions: their exits must
    // not re-trigger recomputation (infinite recursion).
    let mut reachable: BTreeSet<FunctionId> = recompute_set.clone();
    loop {
        let mut grew = false;
        for body in functions.iter() {
            if reachable.contains(&body.id) {
                for callee in callees(body) {
                    if reachable.insert(callee) {
                        grew = true;
                    }
                }
            }
        }
        if !grew {
            break;
        }
    }
    // Mutating fixpoint: direct stores to non-materialized slots,
    // propagated callee -> caller.
    let mut mutating: BTreeSet<FunctionId> = functions
        .iter()
        .filter(|body| {
            body.instructions.iter().any(|instruction| {
                matches!(instruction, Instruction::StoreState { state, .. } if !materialized_slots.contains(state))
            })
        })
        .map(|body| body.id)
        .collect();
    loop {
        let mut grew = false;
        for body in functions.iter() {
            if !mutating.contains(&body.id) && callees(body).iter().any(|c| mutating.contains(c)) {
                mutating.insert(body.id);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    for body in functions.iter_mut() {
        if recompute_set.contains(&body.id) || reachable.contains(&body.id) {
            continue;
        }
        if !mutating.contains(&body.id) {
            continue;
        }
        let pcs: Vec<usize> = body
            .instructions
            .iter()
            .enumerate()
            .filter_map(|(pc, instruction)| {
                matches!(
                    instruction,
                    Instruction::Return { .. }
                        | Instruction::CallHostAsync { .. }
                        | Instruction::Throw { .. }
                )
                .then_some(pc)
            })
            .collect();
        for pc in pcs.into_iter().rev() {
            let block_len = u32::try_from(recompute_ids.len()).unwrap_or(u32::MAX);
            for instruction in &mut body.instructions {
                match instruction {
                    Instruction::Jump { target } | Instruction::JumpIf { target, .. }
                        if *target as usize > pc =>
                    {
                        *target += block_len;
                    }
                    Instruction::EnterTry { catch_target, .. } if *catch_target as usize > pc => {
                        *catch_target += block_len;
                    }
                    _ => {}
                }
            }
            let calls: Vec<Instruction> = recompute_ids
                .iter()
                .map(|function| Instruction::Call {
                    dst: None,
                    function: *function,
                    args: Vec::new(),
                })
                .collect();
            body.instructions.splice(pc..pc, calls);
        }
        body.validate().map_err(|error| {
            unsupported(
                &format!("function {:?}", body.id),
                "bytecode",
                &error.to_string(),
            )
        })?;
    }
    Ok(())
}

/// Patch materialized (computed/derived) binding descriptors with
/// the transitive state-read dependencies of their recompute
/// functions, and register the binding on each dependency slot.
fn patch_materialized_dependencies(
    functions: &[nexa_bytecode::FunctionBody],
    materialized: &[(BindingId, StateId, FunctionId)],
    bindings: &mut [BindingDescriptor],
    slots: &mut [StateSlot],
) {
    let mut direct: BTreeMap<FunctionId, BTreeSet<StateId>> = BTreeMap::new();
    let mut edges: BTreeMap<FunctionId, Vec<FunctionId>> = BTreeMap::new();
    for body in functions {
        let mut reads = BTreeSet::new();
        let mut calls = Vec::new();
        for instruction in &body.instructions {
            match instruction {
                Instruction::LoadState { state, .. } => {
                    reads.insert(*state);
                }
                Instruction::Call { function, .. } => calls.push(*function),
                Instruction::SpawnTask { function, .. } => calls.push(*function),
                Instruction::CallClosure { closure, .. } => {
                    if let Some(RegisterType::Closure(target)) =
                        body.registers.get(closure.0 as usize)
                    {
                        calls.push(*target);
                    }
                }
                _ => {}
            }
        }
        direct.insert(body.id, reads);
        edges.insert(body.id, calls);
    }
    let mut transitive: BTreeMap<FunctionId, BTreeSet<StateId>> = direct.clone();
    loop {
        let mut grew = false;
        for (id, calls) in &edges {
            let mut merged = transitive.get(id).cloned().unwrap_or_default();
            for callee in calls {
                if let Some(deps) = transitive.get(callee) {
                    merged.extend(deps.iter().copied());
                }
            }
            let entry = transitive.entry(*id).or_default();
            if entry.len() != merged.len() {
                *entry = merged;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    for (binding, _, function_id) in materialized {
        let deps: Vec<StateId> = transitive
            .get(function_id)
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default();
        if let Some(descriptor) = bindings.iter_mut().find(|d| d.id == *binding) {
            descriptor.dependencies = deps.clone();
        }
        for dep in deps {
            if let Some(slot) = slots.iter_mut().find(|s| s.id == dep)
                && !slot.dependencies.contains(binding)
            {
                slot.dependencies.push(*binding);
            }
        }
    }
}

fn lower_constant_expr(
    expression: &Expr,
    types: &mut PortableTypes,
    expected: &Type,
) -> Result<Option<(Constant, RegisterType)>, String> {
    fn check_expected(
        types: &mut PortableTypes,
        expected: &Type,
        actual: &RegisterType,
    ) -> Result<(), String> {
        match types.register_type(expected) {
            Some(expected_ty) if &expected_ty == actual => Ok(()),
            Some(_) => Err("initializer type does not match the expected type".to_owned()),
            None => Err("initializer type is outside the portable subset".to_owned()),
        }
    }
    // ABI 10: an optional-typed slot wraps its initializer constant
    // (`null` becomes the nil optional; any inner constant becomes
    // present). TaskHandle optionals keep the I64-token path below.
    if let Type::Optional(inner) = expected
        && **inner != Type::TaskHandle
    {
        let inner_reg = types
            .register_type(inner)
            .ok_or_else(|| "optional inner type is outside the portable subset".to_owned())?;
        let unwrapped = match expression {
            Expr::Located { expression, .. } => expression.as_ref(),
            other => other,
        };
        if matches!(unwrapped, Expr::Null(_)) {
            return Ok(Some((
                Constant::Optional(None),
                RegisterType::Optional(Box::new(inner_reg)),
            )));
        }
        let (value, ty) = lower_constant_expr(expression, types, inner)?
            .ok_or_else(|| "optional initializer is not a constant".to_owned())?;
        if ty != inner_reg {
            return Err("optional initializer type does not match the inner type".to_owned());
        }
        return Ok(Some((
            Constant::Optional(Some(Box::new(value))),
            RegisterType::Optional(Box::new(inner_reg)),
        )));
    }
    let lowered: (Constant, RegisterType) = match expression {
        Expr::Located { expression, .. } => {
            return lower_constant_expr(expression, types, expected);
        }
        Expr::ComponentRefCreate {
            namespace,
            name,
            identity,
        } => (
            Constant::I64(component_ref_token(namespace, name, identity)),
            RegisterType::I64,
        ),
        Expr::String(value) => (Constant::String(value.clone()), RegisterType::String),
        Expr::Bool(value) => (Constant::Bool(*value), RegisterType::Bool),
        // ABI 12: `Regex(pattern:)` with a constant pattern is a
        // state-initializer constant (the pattern string itself).
        Expr::NativeCall {
            namespace,
            name,
            receiver: None,
            arguments,
            ..
        } if namespace == "Regex" && name == "new" => {
            let Some((_, pattern_expr)) = arguments.first() else {
                return Err("Regex.new requires a pattern argument".to_owned());
            };
            let (value, ty) = lower_constant_expr(pattern_expr, types, &Type::String)?
                .ok_or_else(|| "Regex pattern initializer is not a constant".to_owned())?;
            let Constant::String(pattern) = value else {
                return Err("Regex pattern initializer is not a string constant".to_owned());
            };
            if ty != RegisterType::String {
                return Err("Regex pattern initializer type mismatch".to_owned());
            }
            (Constant::String(pattern), RegisterType::String)
        }
        // ABI 11: literal Bytes constructors are state-initializer
        // constants (UTF-8 text / wrapping byte values).
        Expr::BytesFromText { text } => {
            let (value, ty) = lower_constant_expr(text, types, &Type::String)?
                .ok_or_else(|| "Bytes.fromText argument is not a constant".to_owned())?;
            let Constant::String(text) = value else {
                return Err("Bytes.fromText argument is not a string constant".to_owned());
            };
            if ty != RegisterType::String {
                return Err("Bytes.fromText argument type mismatch".to_owned());
            }
            (Constant::Bytes(text.into_bytes()), RegisterType::Bytes)
        }
        Expr::BytesFromArray { values } => {
            let (value, ty) = lower_constant_expr(
                values,
                types,
                &Type::Array(Box::new(Type::Numeric(NumericType::UInt8))),
            )?
            .ok_or_else(|| "Bytes.fromArray argument is not a constant".to_owned())?;
            let Constant::List(items) = value else {
                return Err("Bytes.fromArray argument is not a list constant".to_owned());
            };
            if ty != RegisterType::List(Box::new(RegisterType::I64)) {
                return Err("Bytes.fromArray argument type mismatch".to_owned());
            }
            let mut bytes = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Constant::I64(value) => bytes.push(value as u8),
                    Constant::I32(value) => bytes.push(value as u8),
                    _ => {
                        return Err("Bytes.fromArray elements must be integer constants".to_owned());
                    }
                }
            }
            (Constant::Bytes(bytes), RegisterType::Bytes)
        }
        Expr::Number { raw, ty } => {
            let register_ty = numeric_register_type(*ty)
                .ok_or_else(|| "numeric initializer is outside the portable subset".to_owned())?;
            (
                canonical_numeric_constant(raw, *ty)
                    .map_err(|why| format!("invalid numeric state initializer: {why}"))?,
                register_ty,
            )
        }
        Expr::Array(items) => {
            let Type::Array(element) = expected else {
                return Err("list initializer does not match the expected type".to_owned());
            };
            let element = (**element).clone();
            let element_reg = types
                .register_type(&element)
                .ok_or_else(|| "list element type is outside the portable subset".to_owned())?;
            let mut fields = Vec::with_capacity(items.len());
            for item in items {
                let (value, ty) = lower_constant_expr(item, types, &element)?
                    .ok_or_else(|| "list element initializer is not a constant".to_owned())?;
                if ty != element_reg {
                    return Err("list element type does not match the expected type".to_owned());
                }
                fields.push(value);
            }
            (
                Constant::List(fields),
                RegisterType::List(Box::new(element_reg)),
            )
        }
        Expr::Call {
            name,
            arguments,
            return_type,
            is_constructor: true,
            ..
        } => {
            let Type::Struct {
                name: struct_name,
                fields: declared_fields,
            } = return_type
            else {
                return Err("only record construction initializers are supported".to_owned());
            };
            if struct_name != name {
                return Err("record initializer name does not match its type".to_owned());
            }
            let Some(type_id) = types.struct_ids.get(struct_name).copied() else {
                return Err(format!("`{struct_name}` is not a declared portable record"));
            };
            let canonical = types
                .struct_fields
                .get(&type_id)
                .cloned()
                .unwrap_or_default();
            if canonical != *declared_fields {
                return Err("record initializer fields do not match the declared record".to_owned());
            }
            if arguments.len() != canonical.len() {
                return Err(
                    "record initializer argument count does not match the fields".to_owned(),
                );
            }
            let mut fields = Vec::with_capacity(arguments.len());
            for (argument, (_, field_ty)) in arguments.iter().zip(canonical.iter()) {
                let expected_reg = types
                    .register_type(field_ty)
                    .ok_or_else(|| "record field type is outside the portable subset".to_owned())?;
                let (value, ty) = lower_constant_expr(argument, types, field_ty)?
                    .ok_or_else(|| "record field initializer is not a constant".to_owned())?;
                if ty != expected_reg {
                    return Err("record field type does not match the declared field".to_owned());
                }
                fields.push(value);
            }
            (
                Constant::Record { type_id, fields },
                RegisterType::ValueType(type_id),
            )
        }
        Expr::EnumValue {
            enum_name,
            case_name,
        } => {
            types.ensure_builtin_enum(enum_name);
            let (type_id, variant, payload_ty) = types
                .enum_variant(enum_name, case_name)
                .ok_or_else(|| format!("`{enum_name}.{case_name}` is not a declared enum case"))?;
            if payload_ty.is_some() {
                return Err(format!(
                    "`{enum_name}.{case_name}` requires a payload value"
                ));
            }
            (
                Constant::Enum {
                    type_id,
                    variant,
                    payload: None,
                },
                RegisterType::ValueType(type_id),
            )
        }
        Expr::EnumPayloadValue {
            enum_name,
            case_name,
            payload,
        } => {
            types.ensure_builtin_enum(enum_name);
            let (type_id, variant, payload_ty) = types
                .enum_variant(enum_name, case_name)
                .ok_or_else(|| format!("`{enum_name}.{case_name}` is not a declared enum case"))?;
            let Some(payload_ty) = payload_ty else {
                return Err(format!(
                    "`{enum_name}.{case_name}` is not a payload-bearing enum case"
                ));
            };
            let (value, _) = lower_constant_expr(payload, types, &payload_ty)?
                .ok_or_else(|| "enum payload initializer is not a constant".to_owned())?;
            (
                Constant::Enum {
                    type_id,
                    variant,
                    payload: Some(Box::new(value)),
                },
                RegisterType::ValueType(type_id),
            )
        }
        Expr::Concat(lhs, rhs) => {
            let (left, _) = lower_constant_expr(lhs, types, &Type::String)?
                .ok_or_else(|| "concatenated initializer is not a constant".to_owned())?;
            let (right, _) = lower_constant_expr(rhs, types, &Type::String)?
                .ok_or_else(|| "concatenated initializer is not a constant".to_owned())?;
            match (left, right) {
                (Constant::String(a), Constant::String(b)) => {
                    (Constant::String(a + &b), RegisterType::String)
                }
                _ => return Err("concatenated initializer is not a string constant".to_owned()),
            }
        }
        Expr::Interpolation(parts) => {
            let mut text = String::new();
            for part in parts {
                match part {
                    InterpolatedPart::Literal(literal) => text.push_str(literal),
                    InterpolatedPart::Value(expr) => {
                        let (value, _) = lower_constant_expr(expr, types, &Type::String)?
                            .ok_or_else(|| {
                                "interpolated initializer is not a constant".to_owned()
                            })?;
                        match value {
                            Constant::String(part) => text.push_str(&part),
                            _ => {
                                return Err(
                                    "interpolated initializer is not a string constant".to_owned()
                                );
                            }
                        }
                    }
                }
            }
            (Constant::String(text), RegisterType::String)
        }
        Expr::LocalizedText { value, .. } => {
            return lower_constant_expr(value, types, expected);
        }
        Expr::Icon(spec) => {
            let (kind, set, name) = match &spec.source {
                IconSource::System(nexa_ir::SystemIcon::Shared(n)) => {
                    ("system".to_owned(), String::new(), n.clone())
                }
                IconSource::FontGlyph {
                    font_family,
                    font_resource,
                    glyph,
                    ..
                } => (
                    "font".to_owned(),
                    format!("{font_family}:{font_resource}"),
                    glyph.to_string(),
                ),
            };
            let color = match &spec.color {
                Some(PropertyValue::Static(c)) => encode_color_value(c),
                _ => String::new(),
            };
            let size = spec.size.map(f64::from).unwrap_or(0.0);
            let type_id = types.icon_descriptor();
            (
                Constant::Record {
                    type_id,
                    fields: vec![
                        Constant::String(kind),
                        Constant::String(set),
                        Constant::String(name),
                        Constant::String(color),
                        Constant::F64(size),
                    ],
                },
                RegisterType::ValueType(type_id),
            )
        }
        // ABI 8: `TaskHandle?` null initializers are the zero spawn token.
        Expr::Null(_) => {
            if matches!(expected, Type::TaskHandle)
                || matches!(expected, Type::Optional(inner) if **inner == Type::TaskHandle)
            {
                (Constant::I64(0), RegisterType::I64)
            } else {
                return Err("null initializer is outside the portable subset".to_owned());
            }
        }
        Expr::Set(items) => {
            let Type::Set(element) = expected else {
                return Err("set initializer does not match the expected type".to_owned());
            };
            let element = (**element).clone();
            let element_reg = types
                .register_type(&element)
                .ok_or_else(|| "set element type is outside the portable subset".to_owned())?;
            let mut fields: Vec<Constant> = Vec::with_capacity(items.len());
            for item in items {
                let (value, ty) = lower_constant_expr(item, types, &element)?
                    .ok_or_else(|| "set element initializer is not a constant".to_owned())?;
                if ty != element_reg {
                    return Err("set element type does not match the expected type".to_owned());
                }
                if !fields.contains(&value) {
                    fields.push(value);
                }
            }
            (
                Constant::List(fields),
                RegisterType::List(Box::new(element_reg)),
            )
        }
        Expr::Pair(first, second) => {
            let Type::Pair(key_ty, value_ty) = expected else {
                return Err("pair initializer does not match the expected type".to_owned());
            };
            let key_id = types
                .descriptor_id(key_ty)
                .ok_or_else(|| "pair key type is outside the portable subset".to_owned())?;
            let value_id = types
                .descriptor_id(value_ty)
                .ok_or_else(|| "pair value type is outside the portable subset".to_owned())?;
            let pair_id = types.pair_descriptor(key_id, value_id);
            let (key_value, _) = lower_constant_expr(first, types, key_ty)?
                .ok_or_else(|| "pair key initializer is not a constant".to_owned())?;
            let (entry_value, _) = lower_constant_expr(second, types, value_ty)?
                .ok_or_else(|| "pair value initializer is not a constant".to_owned())?;
            (
                Constant::Record {
                    type_id: pair_id,
                    fields: vec![key_value, entry_value],
                },
                RegisterType::ValueType(pair_id),
            )
        }
        Expr::Triple(first, second, third) => {
            let Type::Triple(first_ty, second_ty, third_ty) = expected else {
                return Err("triple initializer does not match the expected type".to_owned());
            };
            let first_id = types
                .descriptor_id(first_ty)
                .ok_or_else(|| "triple first type is outside the portable subset".to_owned())?;
            let second_id = types
                .descriptor_id(second_ty)
                .ok_or_else(|| "triple second type is outside the portable subset".to_owned())?;
            let third_id = types
                .descriptor_id(third_ty)
                .ok_or_else(|| "triple third type is outside the portable subset".to_owned())?;
            let triple_id = types.triple_descriptor(first_id, second_id, third_id);
            let (first_value, _) = lower_constant_expr(first, types, first_ty)?
                .ok_or_else(|| "triple first initializer is not a constant".to_owned())?;
            let (second_value, _) = lower_constant_expr(second, types, second_ty)?
                .ok_or_else(|| "triple second initializer is not a constant".to_owned())?;
            let (third_value, _) = lower_constant_expr(third, types, third_ty)?
                .ok_or_else(|| "triple third initializer is not a constant".to_owned())?;
            (
                Constant::Record {
                    type_id: triple_id,
                    fields: vec![first_value, second_value, third_value],
                },
                RegisterType::ValueType(triple_id),
            )
        }
        Expr::ResultOk {
            value,
            value_type,
            error_type,
        } => {
            let Type::Result(ok_ty, err_ty) = expected else {
                return Err("Ok initializer does not match the expected type".to_owned());
            };
            if ok_ty.as_ref() != value_type || err_ty.as_ref() != error_type {
                return Err("Ok initializer does not match the expected type".to_owned());
            }
            let ok_id = types
                .descriptor_id(ok_ty)
                .ok_or_else(|| "result Ok type is outside the portable subset".to_owned())?;
            let err_id = types
                .descriptor_id(err_ty)
                .ok_or_else(|| "result Err type is outside the portable subset".to_owned())?;
            let result_id = types.result_descriptor(ok_id, err_id);
            let (payload, _) = lower_constant_expr(value, types, value_type)?
                .ok_or_else(|| "Ok initializer is not a constant".to_owned())?;
            (
                Constant::Enum {
                    type_id: result_id,
                    variant: 0,
                    payload: Some(Box::new(payload)),
                },
                RegisterType::ValueType(result_id),
            )
        }
        Expr::ResultErr {
            error,
            value_type,
            error_type,
        } => {
            let Type::Result(ok_ty, err_ty) = expected else {
                return Err("Err initializer does not match the expected type".to_owned());
            };
            if ok_ty.as_ref() != value_type || err_ty.as_ref() != error_type {
                return Err("Err initializer does not match the expected type".to_owned());
            }
            let ok_id = types
                .descriptor_id(ok_ty)
                .ok_or_else(|| "result Ok type is outside the portable subset".to_owned())?;
            let err_id = types
                .descriptor_id(err_ty)
                .ok_or_else(|| "result Err type is outside the portable subset".to_owned())?;
            let result_id = types.result_descriptor(ok_id, err_id);
            let (payload, _) = lower_constant_expr(error, types, error_type)?
                .ok_or_else(|| "Err initializer is not a constant".to_owned())?;
            (
                Constant::Enum {
                    type_id: result_id,
                    variant: 1,
                    payload: Some(Box::new(payload)),
                },
                RegisterType::ValueType(result_id),
            )
        }
        Expr::Map(entries) => {
            let Type::Map(key_ty, value_ty) = expected else {
                return Err("map initializer does not match the expected type".to_owned());
            };
            let key_id = types
                .descriptor_id(key_ty)
                .ok_or_else(|| "map key type is outside the portable subset".to_owned())?;
            let value_id = types
                .descriptor_id(value_ty)
                .ok_or_else(|| "map value type is outside the portable subset".to_owned())?;
            let pair_id = types.pair_descriptor(key_id, value_id);
            let mut fields: Vec<Constant> = Vec::with_capacity(entries.len());
            for (key_expr, value_expr) in entries {
                let (key_value, _) = lower_constant_expr(key_expr, types, key_ty)?
                    .ok_or_else(|| "map key initializer is not a constant".to_owned())?;
                let (entry_value, _) = lower_constant_expr(value_expr, types, value_ty)?
                    .ok_or_else(|| "map value initializer is not a constant".to_owned())?;
                let record = Constant::Record {
                    type_id: pair_id,
                    fields: vec![key_value, entry_value],
                };
                if let Some(existing) = fields.iter_mut().find(|existing| {
                    matches!(existing, Constant::Record{fields: f, ..} if !f.is_empty() && f[0] == *record_key(&record))
                }) {
                    *existing = record;
                } else {
                    fields.push(record);
                }
            }
            fn record_key(record: &Constant) -> &Constant {
                match record {
                    Constant::Record { fields, .. } => &fields[0],
                    _ => unreachable!("map pair records only"),
                }
            }
            (
                Constant::List(fields),
                RegisterType::List(Box::new(RegisterType::ValueType(pair_id))),
            )
        }
        Expr::Range {
            start,
            end,
            inclusive,
            step,
        } => {
            // Constant ranges materialize as list constants when the
            // expected type is Array<Int32|Int64>; dynamic ranges lower
            // through the `MakeRange` opcode in function bodies.
            let Type::Array(element) = expected else {
                return Err("range initializer does not match the expected type".to_owned());
            };
            let parse_int = |expr: &Expr| -> Option<i128> {
                match expr {
                    Expr::Number { raw, .. } => raw.replace('_', "").parse().ok(),
                    _ => None,
                }
            };
            let bounds: Option<(i128, i128, i128)> = match step {
                Some(step_expr) => match (parse_int(start), parse_int(end), parse_int(step_expr)) {
                    (Some(a), Some(b), Some(s)) => Some((a, b, s)),
                    _ => None,
                },
                None => match (parse_int(start), parse_int(end)) {
                    (Some(a), Some(b)) => Some((a, b, if a <= b { 1 } else { -1 })),
                    _ => None,
                },
            };
            let Some((start, end, step)) = bounds.filter(|(_, _, step)| *step != 0) else {
                return Err(
                    "range initializer bounds must be non-zero-step integer constants".to_owned(),
                );
            };
            let mut items = Vec::new();
            let mut current = start;
            loop {
                let inside = if step > 0 {
                    current < end || (*inclusive && current == end)
                } else {
                    current > end || (*inclusive && current == end)
                };
                if !inside || items.len() > 100_000 {
                    break;
                }
                let constant = match **element {
                    Type::Numeric(NumericType::Int32) => Constant::I32(
                        i32::try_from(current)
                            .map_err(|_| "range initializer bound out of Int32 range".to_owned())?,
                    ),
                    Type::Numeric(NumericType::Int64) => Constant::I64(
                        i64::try_from(current)
                            .map_err(|_| "range initializer bound out of Int64 range".to_owned())?,
                    ),
                    _ => return Err("range initializer element type is unsupported".to_owned()),
                };
                items.push(constant);
                current += step;
            }
            let element_reg = types
                .register_type(element)
                .ok_or_else(|| "range element type is outside the portable subset".to_owned())?;
            (
                Constant::List(items),
                RegisterType::List(Box::new(element_reg)),
            )
        }
        _ => {
            return Err(
                "state initializers must be scalar, record, enum, or list constants".to_owned(),
            );
        }
    };
    check_expected(types, expected, &lowered.1)?;
    Ok(Some(lowered))
}

fn push_constant(
    constants: &mut Vec<Constant>,
    value: Constant,
    path: &str,
) -> Result<u32, PortableCompileError> {
    if constants.len() >= MAX_POOL_ENTRIES {
        return Err(unsupported(
            path,
            "constant pool",
            "maximum portable constant count exceeded",
        ));
    }
    let index = u32::try_from(constants.len())
        .map_err(|_| unsupported(path, "constant pool", "constant index limit exceeded"))?;
    constants.push(value);
    Ok(index)
}

fn portable_type(ty: &Type) -> Option<(RegisterType, u32)> {
    match ty {
        Type::String => Some((RegisterType::String, 1)),
        Type::Bool => Some((RegisterType::Bool, 2)),
        Type::Numeric(NumericType::Int32) => Some((RegisterType::I32, 3)),
        Type::Numeric(NumericType::Int64) => Some((RegisterType::I64, 4)),
        Type::Numeric(NumericType::Float64) => Some((RegisterType::F64, 5)),
        _ => None,
    }
}

fn zero_constant(ty: NumericType) -> Constant {
    match ty {
        NumericType::Int8 | NumericType::Int16 | NumericType::Int32 => Constant::I32(0),
        NumericType::Int64
        | NumericType::UInt8
        | NumericType::UInt16
        | NumericType::UInt32
        | NumericType::UInt64 => Constant::I64(0),
        NumericType::Float32 | NumericType::Float64 => Constant::F64(0.0),
    }
}

fn numeric_register_type(ty: NumericType) -> Option<RegisterType> {
    match ty {
        NumericType::Int8 | NumericType::Int16 | NumericType::Int32 => Some(RegisterType::I32),
        NumericType::Int64
        | NumericType::UInt8
        | NumericType::UInt16
        | NumericType::UInt32
        | NumericType::UInt64 => Some(RegisterType::I64),
        NumericType::Float32 | NumericType::Float64 => Some(RegisterType::F64),
    }
}

/// Best-effort IR numeric type of an interpolated expression, used
/// only to pick the unsigned display opcode for UInt64 values
/// (canonical I64 registers are shared with Int64). Covers the typed
/// nodes that carry their result type directly.
fn interpolated_numeric_type(expression: &Expr) -> Option<NumericType> {
    match expression {
        Expr::Located { expression, .. } => interpolated_numeric_type(expression),
        Expr::Number { ty, .. } => Some(*ty),
        Expr::Add(_, _, ty) => Some(*ty),
        Expr::Negate { ty, .. } => Some(*ty),
        Expr::Arithmetic { ty, .. } => Some(*ty),
        Expr::State(_, Type::Numeric(ty)) | Expr::Local(_, Type::Numeric(ty)) => Some(*ty),
        Expr::Member {
            field_type: Type::Numeric(ty),
            ..
        } => Some(*ty),
        Expr::Index {
            element_type: Type::Numeric(ty),
            ..
        } => Some(*ty),
        Expr::Call {
            return_type: Type::Numeric(ty),
            ..
        } => Some(*ty),
        Expr::Selection {
            value_type: Type::Numeric(ty),
            ..
        } => Some(*ty),
        Expr::Coalesce(lhs, _) => interpolated_numeric_type(lhs),
        _ => None,
    }
}

/// Parse a numeric literal into its canonical portable constant
/// (ABI 11 narrow mapping; see `descriptor_id`). Range validation
/// already happened in semantic lowering, so parse failures here are
/// defensive. Non-finite float results are rejected, matching the
/// previous Float64-only rule.
fn canonical_numeric_constant(raw: &str, ty: NumericType) -> Result<Constant, String> {
    let raw = raw.replace('_', "");
    let invalid = || "invalid numeric literal".to_owned();
    match ty {
        NumericType::Int8 => Ok(Constant::I32(i32::from(
            raw.parse::<i8>().map_err(|_| invalid())?,
        ))),
        NumericType::Int16 => Ok(Constant::I32(i32::from(
            raw.parse::<i16>().map_err(|_| invalid())?,
        ))),
        NumericType::Int32 => Ok(Constant::I32(raw.parse().map_err(|_| invalid())?)),
        NumericType::Int64 => Ok(Constant::I64(raw.parse().map_err(|_| invalid())?)),
        NumericType::UInt8 => Ok(Constant::I64(i64::from(
            raw.parse::<u8>().map_err(|_| invalid())?,
        ))),
        NumericType::UInt16 => Ok(Constant::I64(i64::from(
            raw.parse::<u16>().map_err(|_| invalid())?,
        ))),
        NumericType::UInt32 => Ok(Constant::I64(i64::from(
            raw.parse::<u32>().map_err(|_| invalid())?,
        ))),
        NumericType::UInt64 => Ok(Constant::I64(
            raw.parse::<u64>().map_err(|_| invalid())? as i64
        )),
        NumericType::Float32 => {
            let value = raw.parse::<f32>().map_err(|_| invalid())?;
            let value = f64::from(value);
            if !value.is_finite() {
                return Err("non-finite Float32 literal".to_owned());
            }
            Ok(Constant::F64(value))
        }
        NumericType::Float64 => {
            let value: f64 = raw.parse().map_err(|_| invalid())?;
            if !value.is_finite() {
                return Err("non-finite Float64 literal".to_owned());
            }
            Ok(Constant::F64(value))
        }
    }
}

fn value_type(value: &Constant) -> RegisterType {
    match value {
        Constant::Bool(_) => RegisterType::Bool,
        Constant::I32(_) => RegisterType::I32,
        Constant::I64(_) => RegisterType::I64,
        Constant::F64(_) => RegisterType::F64,
        Constant::String(_) => RegisterType::String,
        Constant::Bytes(_) => RegisterType::Bytes,
        Constant::Record { type_id, .. } => RegisterType::ValueType(*type_id),
        Constant::Enum { type_id, .. } => RegisterType::ValueType(*type_id),
        // An empty list constant carries no element type; usage sites check
        // against the expected register type instead (see VM
        // `matches_register_type`).
        Constant::List(items) => RegisterType::List(Box::new(
            items.first().map_or(RegisterType::Bool, value_type),
        )),
        // Styles are template-only and never inhabit registers; this
        // placeholder simply never matches a scalar expectation.
        Constant::Style(_) => RegisterType::Bytes,
        Constant::Optional(inner) => RegisterType::Optional(Box::new(
            inner
                .as_ref()
                .map_or(RegisterType::Bool, |inner| value_type(inner)),
        )),
    }
}

fn primitive_type_descriptors() -> Vec<TypeDescriptor> {
    vec![
        TypeDescriptor {
            id: 1,
            kind: TypeKind::String,
        },
        TypeDescriptor {
            id: 2,
            kind: TypeKind::Bool,
        },
        TypeDescriptor {
            id: 3,
            kind: TypeKind::I32,
        },
        TypeDescriptor {
            id: 4,
            kind: TypeKind::I64,
        },
        TypeDescriptor {
            id: 5,
            kind: TypeKind::F64,
        },
    ]
}

/// Dispatch strategy for one `Selection` case. Payload-bearing enum
/// patterns dispatch on the variant tag alone; when the case also binds
/// the payload, the branch extracts it after the tag test succeeds.
enum SelectionDispatch<'a> {
    Equal(&'a Expr),
    Tag {
        variant: u32,
        extraction: Option<(String, Type)>,
    },
}

fn selection_dispatch<'a>(
    types: &PortableTypes,
    selector_ty: &RegisterType,
    case: &'a nexa_ir::SelectionCase,
    path: &str,
) -> Result<SelectionDispatch<'a>, PortableCompileError> {
    if case.binding.is_some() && !matches!(&case.value, Expr::EnumValue { .. }) {
        return Err(unsupported(
            path,
            "selection binding",
            "a payload binding requires an enum case pattern",
        ));
    }
    let Expr::EnumValue {
        enum_name,
        case_name,
    } = &case.value
    else {
        return Ok(SelectionDispatch::Equal(&case.value));
    };
    let RegisterType::ValueType(selector_id) = selector_ty else {
        return Ok(SelectionDispatch::Equal(&case.value));
    };
    let Some((type_id, variant, payload_ty)) = types.enum_variant(enum_name, case_name) else {
        return Ok(SelectionDispatch::Equal(&case.value));
    };
    if type_id != *selector_id {
        return Ok(SelectionDispatch::Equal(&case.value));
    }
    match (&case.binding, payload_ty) {
        (Some(binding), Some(payload_ty)) => Ok(SelectionDispatch::Tag {
            variant,
            extraction: Some((binding.clone(), payload_ty)),
        }),
        (Some(_), None) => Err(unsupported(
            path,
            "selection binding",
            &format!("`{enum_name}.{case_name}` has no payload to bind"),
        )),
        (None, Some(_)) => Ok(SelectionDispatch::Tag {
            variant,
            extraction: None,
        }),
        (None, None) => Ok(SelectionDispatch::Equal(&case.value)),
    }
}

/// Whether `cases` are distinct `EnumValue`s of the selector's enum covering
/// every declared variant exactly once.
fn selection_is_exhaustive_enum(
    selector_ty: &RegisterType,
    cases: &[nexa_ir::SelectionCase],
    types: &PortableTypes,
) -> bool {
    let RegisterType::ValueType(type_id) = selector_ty else {
        return false;
    };
    let Some(declared) = types.enum_cases.get(type_id) else {
        return false;
    };
    if cases.len() != declared.len() {
        return false;
    }
    let mut seen = BTreeSet::new();
    for case in cases {
        let Expr::EnumValue {
            enum_name,
            case_name,
        } = &case.value
        else {
            return false;
        };
        if types.enum_ids.get(enum_name) != Some(type_id) || !declared.contains(case_name) {
            return false;
        }
        if !seen.insert(case_name.as_str()) {
            return false;
        }
    }
    seen.len() == declared.len()
}

fn fingerprint(type_id: u32) -> [u8; 32] {
    [type_id as u8; 32]
}
fn image_media_type(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" => Some(nexa_program::IMAGE_PNG_MEDIA_TYPE),
        "jpg" | "jpeg" => Some(nexa_program::IMAGE_JPEG_MEDIA_TYPE),
        "webp" => Some(nexa_program::IMAGE_WEBP_MEDIA_TYPE),
        _ => None,
    }
}
/// Stable resource identity used by both the portable compiler and OTA
/// packaging for one normalized app image filename.
pub fn portable_image_resource_id(app_identity: &str, asset_name: &str) -> ResourceId {
    ResourceId(stable_u32(&format!(
        "{app_identity}::image-resource::{asset_name}"
    )))
}
/// Stable resource identity for one named content catalog, namespaced by
/// kind so a strings catalog and a theme catalog never share an ID.
pub fn portable_content_resource_id(
    app_identity: &str,
    kind: PortableContentKind,
    catalog_name: &str,
) -> ResourceId {
    let kind_name = match kind {
        PortableContentKind::Strings => "strings",
        PortableContentKind::Theme => "theme",
    };
    ResourceId(stable_u32(&format!(
        "{app_identity}::content-resource::{kind_name}::{catalog_name}"
    )))
}
fn stable_u32(text: &str) -> u32 {
    stable_u64(text) as u32
}
fn stable_u64(text: &str) -> u64 {
    let mut value = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x100000001b3);
    }
    value
}
fn unsupported(path: &str, construct: &str, reason: &str) -> PortableCompileError {
    PortableCompileError::Unsupported(PortableUnsupportedConstruct {
        path: path.to_owned(),
        construct: construct.to_owned(),
        reason: reason.to_owned(),
    })
}

fn instruction_target(index: usize, path: &str) -> Result<u32, PortableCompileError> {
    u32::try_from(index).map_err(|_| {
        unsupported(
            path,
            "control flow",
            "instruction target exceeds the bytecode limit",
        )
    })
}

fn action_name(action: &Action) -> &'static str {
    match action {
        Action::Expression(_) => "expression statement",
        Action::NavigationPush { .. } => "navigation action",
        Action::NavigationBack => "navigation action",
        Action::NavigationBackWithResult { .. } => "navigation action",
        Action::NavigationCommand(_) => "navigation action",
        Action::Let { .. } => "local binding",
        Action::Return { .. } => "return",
        Action::Assign { .. } => "assignment",
        Action::NativePropertyAssign { .. } => "native property assignment",
        Action::NativeEventSubscribe { .. } => "native event subscription",
        Action::NetworkStatusSubscribe { .. } => "network status subscription",
        Action::CollectionMutation { .. } => "collection mutation",
        Action::TaskLaunch { .. } => "task launch",
        Action::TaskCancel { .. } => "task cancellation",
        Action::WithAnimation { .. } => "animation block",
        Action::If { .. } => "if action",
        Action::For { .. } => "for loop",
        Action::ForMap { .. } => "map loop",
        Action::While { .. } => "while loop",
        Action::TryCatch { .. } => "try/catch",
        Action::Break => "break",
        Action::Continue => "continue",
    }
}
fn node_name(node: &Node) -> &'static str {
    match node {
        Node::Layout { .. } => "layout",
        Node::Text { .. } => "text",
        _ => "node",
    }
}
fn expression_name(expression: &Expr) -> &'static str {
    match expression {
        Expr::LocalizedText { .. } => "localized text",
        Expr::Interpolation(_) => "interpolated expression",
        Expr::AdaptiveColor { .. } => "adaptive color",
        Expr::State(_, _) => "state expression",
        Expr::Local(_, _) => "local expression",
        Expr::AnimatedState(_, _) => "animated state expression",
        Expr::Array(_) => "array expression",
        Expr::Set(_) => "set expression",
        Expr::Map(_) => "map expression",
        Expr::Call { .. } => "function call",
        Expr::Arithmetic { .. } => "arithmetic expression",
        Expr::Conditional { .. } => "conditional expression",
        Expr::Binary { .. } => "binary expression",
        Expr::Concat(_, _) => "string concatenation",
        Expr::Await(_) | Expr::TryAwait(_) => "async expression",
        Expr::NativeCall { .. } => "plugin capability call",
        Expr::NetworkFetch(_) | Expr::NetworkDownload { .. } => "network call",
        Expr::PathJoin { .. } => "Path.join call",
        Expr::FileExists { .. } => "File.exists call",
        Expr::FileReadText { .. } => "File.readText call",
        Expr::FileReadBytes { .. } => "File.readBytes call",
        Expr::FileWriteText { .. } => "File.writeText call",
        Expr::FileWriteBytes { .. } => "File.writeBytes call",
        Expr::FileDelete { .. } => "File.delete call",
        Expr::BytesFromText { .. } => "Bytes.fromText call",
        Expr::BytesFromArray { .. } => "Bytes.fromArray call",
        Expr::BytesCount { .. } => "Bytes.count call",
        Expr::TimeCall { .. } => "Time API call",
        Expr::LogCall { .. } => "log call",
        Expr::PermissionOp { .. } => "permission operation",
        Expr::ResultOk { .. } | Expr::ResultErr { .. } | Expr::Try { .. } => "Result expression",
        Expr::Coalesce(_, _) => "coalesce expression",
        Expr::Null(_) => "null literal",
        Expr::PluginEnumValue { .. } | Expr::PluginEnumConstructor { .. } => "plugin enum value",
        Expr::PluginEnumOptionalConstructor { .. } => "plugin optional enum constructor",
        Expr::ComponentRefCreate { .. } => "component handle creation",
        Expr::Icon(_) | Expr::IconWith { .. } => "icon expression",
        Expr::Range { .. } => "range expression",
        Expr::Pair(_, _) => "pair expression",
        Expr::Triple(_, _, _) => "triple expression",
        Expr::Closure { .. } => "closure expression",
        Expr::CollectionTransform { .. } => "collection transform",
        Expr::CollectionUtility { .. } => "collection utility",
        Expr::Contains { .. } => "contains membership",
        Expr::IsRegularWidth
        | Expr::IsCompactWidth
        | Expr::IsRegularHeight
        | Expr::IsCompactHeight
        | Expr::ScreenWidth
        | Expr::ScreenHeight
        | Expr::SystemInset(_)
        | Expr::NavigationCanGoBack => "adaptive layout query",
        Expr::NavigationPushForResult { .. } => "navigation push for result",
        _ => "expression",
    }
}
