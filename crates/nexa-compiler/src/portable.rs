//! Narrow portable lowering from typed Nexa IR to `.nxb` program v1.

use std::collections::{BTreeMap, BTreeSet};

use nexa_bytecode::{
    CapabilityId, Constant, FunctionBody, FunctionId, Instruction, Register, RegisterType, StateId,
};
use nexa_diagnostics::CompileError;
use nexa_ir::{
    Action, ArithmeticOp, BinaryOp, Expr, Function, ImageScale, ImageSource, LayoutKind, ListAxis,
    ListPlan, MemberKind, Module, NavigationPresentation, NavigationTitleAlignment,
    NavigationTitleMode, Node, NodeKind, NumberExpression, NumericType, Screen, TaskExecutor,
    TextStyle, TimeMethod, Type, ViewStyle, ui_semantics::component_contract,
};
use nexa_program::{
    BindingDescriptor, BindingId, BindingMode, BuiltinNodeKind, CapabilityDescriptor, Declaration,
    DeclarationId, EnumVariant, ExtractionStep, MAX_CONTENT_CATALOG_BYTES, MAX_POOL_ENTRIES,
    Manifest, NodeId, PortableProgram, RenderNode, RenderTemplate, ResourceDescriptor, ResourceId,
    StateSchema, StateSlot, TemplateId, TypeDescriptor, TypeField, TypeKind, TypedNodeValue,
    TypesAndConstants,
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
            next_id: 6,
        };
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
            Type::Numeric(NumericType::Int32) => Some(3),
            Type::Numeric(NumericType::Int64) => Some(4),
            Type::Numeric(NumericType::Float64) => Some(5),
            Type::Struct { name, .. } => self.struct_ids.get(name).copied(),
            Type::Enum(name) => self.enum_ids.get(name).copied(),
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
            _ => None,
        }
    }

    fn register_type(&mut self, ty: &Type) -> Option<RegisterType> {
        let id = self.descriptor_id(ty)?;
        descriptor_id_to_register_type(id, &self.descriptors, 0)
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
            // Optionals/bytes are never allocated by this registry; mapping
            // to an unallocated sentinel keeps callers fail-closed.
            RegisterType::Optional(_) | RegisterType::Bytes => 0,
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
        TypeKind::Optional(_) | TypeKind::Bytes => None,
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

/// Registry for ABI 6 extraction bindings minted during render lowering.
/// Each distinct `(base state, mode, path, fallback)` gets one stable
/// section-3 binding descriptor whose fingerprint is the extracted scalar
/// type; the base slot gains the binding as an additional dependency.
#[derive(Default)]
struct ExtractionRegistry {
    by_key: BTreeMap<String, BindingId>,
    descriptors: Vec<BindingDescriptor>,
    result_types: BTreeMap<BindingId, RegisterType>,
    fallback_indices: BTreeMap<BindingId, Option<u32>>,
    slot_additions: BTreeMap<StateId, Vec<BindingId>>,
    used_ids: BTreeSet<BindingId>,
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
}

#[derive(Clone)]
struct FunctionInfo {
    id: FunctionId,
    arguments: Vec<RegisterType>,
    result: Option<RegisterType>,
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
    let module = crate::semantic::lower_with_portable_async_roots(app, crate::Target::All)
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
    let function_infos = collect_function_info(module, &hook_functions, &mut portable_types)?;
    let mut capabilities = collect_async_capabilities(module)?;
    let mut constants = Vec::new();
    let mut states = BTreeMap::<String, StateInfo>::new();
    let mut state_slots = Vec::new();
    let mut bindings = Vec::new();
    let mut resource_descriptors = BTreeMap::new();
    let mut requires_abi4 = false;

    let mut state_ids = BTreeSet::new();
    for state in module.states.iter().chain(module.globals.iter()) {
        let path = format!("state `{}`", state.name);
        if states.contains_key(&state.name) {
            return Err(unsupported(
                &path,
                "state declaration",
                "duplicate app state name",
            ));
        }
        if matches!(&state.ty, Type::Optional(inner) if **inner == Type::TaskHandle) {
            return Err(unsupported(
                &path,
                "task handle state",
                "`TaskHandle?` has no ABI 3 register/value or host-token association; \
                 portable tasks are host-started entries cancelled with \
                 `nexa_runtime_cancel_task_v1`, and only handle-less `Task.launch` on \
                 `TaskExecutor.Main` (Button actions, async entries, async lifecycle hooks) lowers",
            ));
        }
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
        let initializer = lower_constant_expr(&state.initial, &mut portable_types, &state.ty)
            .map_err(|why| unsupported(&path, "state initializer", &why))?;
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
        states.insert(
            state.name.clone(),
            StateInfo {
                id,
                binding,
                register_type,
                type_id,
            },
        );
    }

    let mut functions = Vec::with_capacity(module.functions.len() + hook_functions.len());
    for function in module.functions.iter().chain(hook_functions.iter()) {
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
        functions.push(lowerer.lower()?);
    }

    let mut extractions = ExtractionRegistry::new(states.values().map(|state| state.binding));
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
                )?);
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
            )?);
        }
        templates.push(RenderTemplate {
            id: TemplateId(stable_u32(&format!("{}::template::root", module.app_name))),
            roots,
            nodes,
        });
    }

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
    let types_and_constants = TypesAndConstants {
        types: std::mem::take(&mut portable_types.descriptors),
        constants,
    };
    let program = PortableProgram {
        manifest: Manifest {
            app_identity: module.app_name.clone(),
            minimum_runtime_abi: if requires_abi6 {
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
        extensions: Vec::new(),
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

    Ok(declarations)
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

fn validate_module_scope(module: &Module) -> Result<(), PortableCompileError> {
    for (active, construct) in [
        (!module.plugins.is_empty(), "native plugin declarations"),
        (!module.plugin_assets.is_empty(), "plugin assets"),
        (!module.background_tasks.is_empty(), "background tasks"),
        (!module.widgets.is_empty(), "widgets"),
        (!module.components.is_empty(), "custom components"),
        (module.status_bar.is_some(), "status bar configuration"),
        (module.direction.is_some(), "layout direction configuration"),
        (
            module.on_active.is_some()
                || module.on_inactive.is_some()
                || module.on_background.is_some(),
            "application lifecycle hooks",
        ),
    ] {
        if active {
            return Err(unsupported(
                "module",
                construct,
                "this construct is outside the current portable compiler slice",
            ));
        }
    }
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
                show_navigation_bar,
                title_mode,
                title_alignment,
                transition,
                animation,
            },
        ] => (
            *root,
            arguments.is_empty()
                && *show_navigation_bar
                && *title_mode == NavigationTitleMode::Inline
                && *title_alignment == NavigationTitleAlignment::Automatic
                && transition.is_none()
                && animation.is_none(),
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
        if !screen.parameters.is_empty() {
            return Err(unsupported(
                &path,
                "screen parameters",
                "screen parameters are not represented in the portable render ABI",
            ));
        }
        if screen.return_type.is_some() {
            return Err(unsupported(
                &path,
                "screen return type",
                "screen return values are not represented in the portable render ABI",
            ));
        }
        if !screen.states.is_empty() {
            return Err(unsupported(
                &path,
                "screen-local state",
                "only shared app state is represented in the portable render ABI",
            ));
        }
        if screen.on_focus.is_some() || screen.on_blur.is_some() {
            return Err(unsupported(
                &path,
                "screen lifecycle hooks",
                "screen onFocus/onBlur hooks are not represented in the portable render ABI; \
                 sync/async onAppear and sync onDisappear lower to portable entry functions",
            ));
        }
        if screen.status_bar.is_some() || screen.navigation_title.is_some() {
            return Err(unsupported(
                &path,
                "screen presentation configuration",
                "screen status bar and custom navigation title configuration are not represented in the portable render ABI",
            ));
        }
    }
    if !stack_configuration_supported {
        return Err(unsupported(
            "module.body[0]",
            "NavigationStack configuration",
            "only the default NavigationStack rooted at a screen without parameters is supported",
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
        }
    }
    Ok(out)
}

fn collect_function_info(
    module: &Module,
    hook_functions: &[Function],
    types: &mut PortableTypes,
) -> Result<BTreeMap<String, FunctionInfo>, PortableCompileError> {
    let mut output = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for function in module.functions.iter().chain(hook_functions.iter()) {
        let path = format!("function `{}`", function.name);
        if function.is_async {
            async_sleep_arguments(function)?;
        }
        if function.receiver.is_some()
            || function.is_throwing
            || (function.is_async && !function.locals.is_empty())
            || !function.class_initializers.is_empty()
        {
            return Err(unsupported(
                &path,
                "function form",
                "only synchronous functions without receivers, throws, or class initialization are supported; async entries remain the straight-line scalar subset",
            ));
        }
        let mut arguments = Vec::with_capacity(function.parameters.len());
        for parameter in &function.parameters {
            // Async entries keep the ABI 3 scalar-only parameter subset;
            // synchronous functions accept the full ABI 5 register types.
            let resolved = if function.is_async {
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
            let resolved = if function.is_async {
                portable_type(&function.return_type).map(|(ty, _)| ty)
            } else {
                types.register_type(&function.return_type)
            };
            let Some(result) = resolved else {
                return Err(unsupported(
                    &path,
                    "return type",
                    if function.is_async {
                        "ABI 3 async entries must return Void"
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
        if output
            .insert(
                function.name.clone(),
                FunctionInfo {
                    id,
                    arguments,
                    result,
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

fn collect_async_capabilities(
    module: &Module,
) -> Result<Vec<CapabilityDescriptor>, PortableCompileError> {
    let mut by_id = BTreeMap::<CapabilityId, CapabilityDescriptor>::new();
    for function in module.functions.iter().filter(|function| function.is_async) {
        let path = format!("function `{}`", function.name);
        async_sleep_arguments(function)?;
        let capability = time_sleep_capability(&path)?;
        let id = capability.id;
        if let Some(existing) = by_id.get(&id) {
            if existing != &capability {
                return Err(unsupported(
                    &path,
                    "host capability identity",
                    "stable capability ID collision",
                ));
            }
        } else {
            by_id.insert(id, capability);
        }
    }
    Ok(by_id.into_values().collect())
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

/// Validate a straight-line ABI 3 async body and return the `Time.sleep`
/// argument expressions in suspension order. Supported statements are
/// app-state assignments and `try { await Time.sleep(ms) } catch { }` with
/// an explicitly empty catch; at least one suspension is required. The VM
/// verifier already requires a unique `suspension_id` per function, and the
/// lowerer allocates one distinct ID per site below.
fn async_sleep_arguments(function: &Function) -> Result<Vec<&Expr>, PortableCompileError> {
    let path = format!("function `{}`", function.name);
    if function.is_throwing {
        return Err(unsupported(
            &path,
            "async error handling",
            "throwing async functions are unsupported by the initial portable async subset",
        ));
    }
    if function.return_type != Type::Void {
        return Err(unsupported(
            &path,
            "async return type",
            "ABI 3 startable async entries must return Void",
        ));
    }
    let Some(actions) = function.body_actions.as_deref() else {
        return Err(unsupported(
            &path,
            "async function body",
            "ABI 3 async entries require a straight-line statement body of awaited `Time.sleep` statements and app-state assignments",
        ));
    };
    for (index, action) in actions.iter().enumerate() {
        let action_path = format!("{path}.body[{index}]");
        match action {
            Action::TryCatch { .. } => {}
            Action::TaskLaunch { .. } => {
                return Err(unsupported(
                    &action_path,
                    "task launch",
                    "nested task launch is unsupported; ABI 3 has no spawn opcode, so a task \
                     can only be launched as a sole handle-less `Task.launch` on \
                     `TaskExecutor.Main` in a Button action, or as an async entry / async \
                     lifecycle hook started by the host",
                ));
            }
            Action::TaskCancel { .. } => {
                return Err(unsupported(
                    &action_path,
                    "task cancellation",
                    "task cancellation has no ABI 3 handle register or opcode; hosts cancel a \
                     started portable task with `nexa_runtime_cancel_task_v1`",
                ));
            }
            Action::If { .. }
            | Action::For { .. }
            | Action::ForMap { .. }
            | Action::While { .. }
            | Action::Break
            | Action::Continue => {
                return Err(unsupported(
                    &action_path,
                    "async control flow",
                    "branches and loops around suspension are unsupported by the initial portable async subset",
                ));
            }
            _ => {}
        }
    }
    let mut sleep_arguments = Vec::new();
    for (index, action) in actions.iter().enumerate() {
        let action_path = format!("{path}.body[{index}]");
        match action {
            Action::TryCatch {
                body,
                error_catches,
                catch_body,
            } => {
                if !error_catches.is_empty() || !matches!(catch_body.as_deref(), Some([])) {
                    return Err(unsupported(
                        &action_path,
                        "async error handling",
                        "only an explicitly empty catch body without typed error arms is supported for `Time.sleep` cancellation",
                    ));
                }
                let [Action::Expression(Expr::TryAwait(awaited))] = body.as_slice() else {
                    return Err(unsupported(
                        &action_path,
                        "async function body",
                        "the supported async body contains only `try { await Time.sleep(...) } catch { }` suspensions and straight-line app-state assignments",
                    ));
                };
                let Expr::TimeCall {
                    method: TimeMethod::Sleep,
                    arguments,
                    return_type: Type::Void,
                    is_async: true,
                } = awaited.as_ref()
                else {
                    return Err(unsupported(
                        &action_path,
                        "async capability call",
                        "only a direct awaited `Time.sleep(milliseconds: Int64)` call is supported; plugins and other APIs need explicit portable capability metadata",
                    ));
                };
                if arguments.len() != 1 {
                    return Err(unsupported(
                        &action_path,
                        "async capability arguments",
                        "`Time.sleep` requires exactly one scalar Int64 argument",
                    ));
                }
                sleep_arguments.push(&arguments[0]);
            }
            Action::Assign { .. } => {}
            _ => {
                return Err(unsupported(
                    &action_path,
                    "async function body",
                    &format!(
                        "straight-line ABI 3 async bodies support only app-state assignments and \
                         `try {{ await Time.sleep(...) }} catch {{ }}` statements; found `{}`",
                        action_name(action)
                    ),
                ));
            }
        }
    }
    if sleep_arguments.is_empty() {
        return Err(unsupported(
            &path,
            "async function body",
            "ABI 3 async bodies require at least one `try { await Time.sleep(milliseconds: Int64) } catch { }` statement",
        ));
    }
    Ok(sleep_arguments)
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
        for (index, parameter) in function.parameters.iter().enumerate() {
            let register_index = u16::try_from(index).map_err(|_| {
                unsupported(
                    &format!("function `{}`", function.name),
                    "parameter list",
                    "register index limit exceeded",
                )
            })?;
            let register = Register(register_index);
            let ty = info
                .arguments
                .get(index)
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
        })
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
            if ty != expected {
                return Err(unsupported(
                    &path,
                    "local binding",
                    "local initializer type does not match its declaration",
                ));
            }
            self.bind_local(&local.name, register, ty, &path)?;
        }
        Ok(())
    }

    fn lower(&mut self) -> Result<FunctionBody, PortableCompileError> {
        if self.function.is_async {
            self.lower_async_sleep()?;
        } else if let Some(actions) = &self.function.body_actions {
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
            let Some(result_type) = self.info.result.as_ref() else {
                return Err(unsupported(
                    &format!("function `{}`.body", self.function.name),
                    "function body",
                    "void portable functions require a statement body",
                ));
            };
            let (result, ty) = self.lower_expr(
                &self.function.body,
                &format!("function `{}`.body", self.function.name),
            )?;
            if &ty != result_type {
                return Err(unsupported(
                    &format!("function `{}`.body", self.function.name),
                    "function result",
                    "expression type does not match declared result type",
                ));
            }
            self.instructions.push(Instruction::Return {
                value: Some(result),
            });
        }
        if self.used_parameters.len() != self.parameters.len() {
            let unused = self
                .parameters
                .keys()
                .find(|name| !self.used_parameters.contains(*name))
                .cloned()
                .unwrap_or_default();
            return Err(unsupported(
                &format!("function `{}`", self.function.name),
                "unused parameter",
                &format!(
                    "parameter `{unused}` cannot be represented in the current bytecode function signature"
                ),
            ));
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

    fn lower_async_sleep(&mut self) -> Result<(), PortableCompileError> {
        let path = format!("function `{}`.body", self.function.name);
        let mut sleep_arguments = async_sleep_arguments(self.function)?.into_iter();
        let Some(api) = crate::semantic::core_api::lookup("Time.sleep") else {
            return Err(unsupported(
                &path,
                "host capability metadata",
                "the canonical `Time.sleep` API metadata is missing",
            ));
        };
        let Some(metadata) = api.portable_capability else {
            return Err(unsupported(
                &path,
                "host capability metadata",
                "`Time.sleep` has no portable stable capability ID and ABI version",
            ));
        };
        let capability = CapabilityId(stable_u32(metadata.stable_id));
        if capability.0 == 0 {
            return Err(unsupported(
                &path,
                "host capability identity",
                "stable capability ID must not be zero",
            ));
        }
        let Some(actions) = self.function.body_actions.as_deref() else {
            return Err(unsupported(
                &path,
                "async function body",
                "ABI 3 async entries require a straight-line statement body; validation was bypassed",
            ));
        };
        // One distinct suspension_id per await site (verifier-enforced unique
        // per function). Site 0 keeps the pre-generalization derivation so
        // existing single-sleep programs encode byte-identically.
        let mut site = 0usize;
        for (index, action) in actions.iter().enumerate() {
            let action_path = format!("{path}[{index}]");
            match action {
                Action::TryCatch { .. } => {
                    let Some(argument) = sleep_arguments.next() else {
                        return Err(unsupported(
                            &action_path,
                            "async capability arguments",
                            "`Time.sleep` requires exactly one scalar Int64 argument",
                        ));
                    };
                    let (argument, argument_type) = self.lower_expr(argument, &action_path)?;
                    if argument_type != RegisterType::I64 {
                        return Err(unsupported(
                            &action_path,
                            "async capability argument type",
                            "`Time.sleep(milliseconds:)` requires one Int64 register",
                        ));
                    }
                    let suspension_id = if site == 0 {
                        stable_u32(&format!(
                            "{}::function::{}::suspension::{}",
                            self.app_name, self.function.name, metadata.stable_id
                        ))
                    } else {
                        stable_u32(&format!(
                            "{}::function::{}::suspension::{}::{}",
                            self.app_name, self.function.name, metadata.stable_id, site
                        ))
                    };
                    self.instructions.push(Instruction::CallHostAsync {
                        dst: None,
                        capability,
                        suspension_id,
                        args: vec![argument],
                    });
                    site += 1;
                }
                Action::Assign { name, value } => {
                    self.lower_assign(name, value, &action_path)?;
                }
                _ => {
                    return Err(unsupported(
                        &action_path,
                        "async function body",
                        "straight-line ABI 3 async bodies support only app-state assignments and awaited `Time.sleep` statements; validation was bypassed",
                    ));
                }
            }
        }
        self.instructions.push(Instruction::Return { value: None });
        Ok(())
    }

    fn lower_assign(
        &mut self,
        name: &str,
        value: &Expr,
        path: &str,
    ) -> Result<(), PortableCompileError> {
        if let Some((dst, dst_ty)) = self.lookup_local(name) {
            let (src, ty) = self.lower_expr(value, path)?;
            if ty != dst_ty {
                return Err(unsupported(
                    path,
                    "assignment",
                    "assigned value type does not match the local binding",
                ));
            }
            self.instructions.push(Instruction::Move { dst, src });
            return Ok(());
        }
        let Some(state) = self.states.get(name) else {
            return Err(unsupported(
                path,
                "assignment",
                "only app state and local assignment are supported in portable functions",
            ));
        };
        let (src, ty) = self.lower_expr(value, path)?;
        if ty != state.register_type {
            return Err(unsupported(
                path,
                "assignment",
                "assigned value type does not match app state",
            ));
        }
        self.instructions.push(Instruction::StoreState {
            state: state.id,
            src,
        });
        Ok(())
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
                    let Some(result_type) = self.info.result.as_ref() else {
                        return Err(unsupported(
                            &action_path,
                            "return",
                            "void portable callbacks cannot return a value",
                        ));
                    };
                    let (register, ty) = self.lower_expr(value, &action_path)?;
                    if &ty != result_type {
                        return Err(unsupported(
                            &action_path,
                            "return",
                            "returned value type does not match function result",
                        ));
                    }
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
                    let condition_target =
                        instruction_target(self.instructions.len(), &action_path)?;
                    let (condition, ty) = self.lower_expr(condition, &action_path)?;
                    if ty != RegisterType::Bool {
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
                    let body_falls = self.lower_actions(body, &format!("{action_path}.body"))?;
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
                    let (register, register_ty) = self.lower_expr(value, &action_path)?;
                    if register_ty != expected {
                        return Err(unsupported(
                            &action_path,
                            "local binding",
                            "let value type does not match its declaration",
                        ));
                    }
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
                Action::TaskLaunch { handle, .. } => {
                    return Err(unsupported(
                        &action_path,
                        "task launch",
                        if handle.is_some() {
                            "task launch with a handle is unsupported; `TaskHandle?` has no ABI 3 \
                             register/value or host-token association (see the `task handle state` \
                             diagnostic), and ABI 3 has no spawn opcode"
                        } else {
                            "task launch inside a synchronous function is unsupported; ABI 3 has no \
                             spawn opcode, so tasks only launch as a sole handle-less \
                             `Task.launch` on `TaskExecutor.Main` in a Button action, or as an \
                             async entry / async lifecycle hook started by the host"
                        },
                    ));
                }
                Action::TaskCancel { .. } => {
                    return Err(unsupported(
                        &action_path,
                        "task cancellation",
                        "task cancellation has no ABI 3 handle register or opcode; hosts cancel a \
                         started portable task with `nexa_runtime_cancel_task_v1`",
                    ));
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
                let Some(register_type) = numeric_register_type(*ty) else {
                    return Err(unsupported(
                        path,
                        "numeric literal",
                        "only Int32, Int64, and Float64 literals are supported",
                    ));
                };
                let raw = raw.replace('_', "");
                let value = match ty {
                    NumericType::Int32 => Constant::I32(raw.parse().map_err(|_| {
                        unsupported(path, "numeric literal", "invalid Int32 literal")
                    })?),
                    NumericType::Int64 => Constant::I64(raw.parse().map_err(|_| {
                        unsupported(path, "numeric literal", "invalid Int64 literal")
                    })?),
                    NumericType::Float64 => {
                        let number: f64 = raw.parse().map_err(|_| {
                            unsupported(path, "numeric literal", "invalid Float64 literal")
                        })?;
                        if !number.is_finite() {
                            return Err(unsupported(
                                path,
                                "numeric literal",
                                "non-finite Float64 literals are not portable",
                            ));
                        }
                        Constant::F64(number)
                    }
                    _ => {
                        return Err(unsupported(
                            path,
                            "numeric literal",
                            "numeric type is not represented by the current bytecode",
                        ));
                    }
                };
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
                let register = self.allocate(state.register_type.clone(), path)?;
                self.instructions.push(Instruction::LoadState {
                    dst: register,
                    state: state.id,
                });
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
                self.instructions.push(match ty {
                    NumericType::Int32 => Instruction::AddI32 { dst, lhs, rhs },
                    NumericType::Int64 => Instruction::AddI64 { dst, lhs, rhs },
                    NumericType::Float64 => Instruction::AddF64 { dst, lhs, rhs },
                    _ => {
                        return Err(unsupported(
                            path,
                            "addition",
                            "numeric type is not represented by the current bytecode",
                        ));
                    }
                });
                Ok((dst, register_type))
            }
            Expr::Binary {
                op: BinaryOp::Equal,
                left,
                right,
            } => {
                let (lhs, lhs_type) = self.lower_expr(left, path)?;
                let (rhs, rhs_type) = self.lower_expr(right, path)?;
                if lhs_type != rhs_type {
                    return Err(unsupported(path, "equality", "operand types do not match"));
                }
                let dst = self.allocate(RegisterType::Bool, path)?;
                self.instructions.push(Instruction::Equal { dst, lhs, rhs });
                Ok((dst, RegisterType::Bool))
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
                is_async,
                is_throwing,
                is_constructor,
            } => {
                if *is_async || *is_throwing {
                    return Err(unsupported(
                        path,
                        "function call",
                        "async and throwing calls are outside the portable subset",
                    ));
                }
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
                let mut registers = Vec::with_capacity(arguments.len());
                for (index, argument) in arguments.iter().enumerate() {
                    let (register, register_type) = self.lower_expr(argument, path)?;
                    if callee.arguments.get(index) != Some(&register_type) {
                        return Err(unsupported(
                            path,
                            "function call",
                            "argument type does not match the target function",
                        ));
                    }
                    registers.push(register);
                }
                let Some(result_type) = self.types.register_type(return_type) else {
                    return Err(unsupported(
                        path,
                        "function call",
                        "return type is not represented by the portable subset",
                    ));
                };
                if callee.result.as_ref() != Some(&result_type) {
                    return Err(unsupported(
                        path,
                        "function call",
                        "resolved call result does not match the target function",
                    ));
                }
                let dst = self.allocate(result_type.clone(), path)?;
                self.instructions.push(Instruction::Call {
                    dst: Some(dst),
                    function: callee.id,
                    args: registers,
                });
                Ok((dst, result_type))
            }
            Expr::EnumValue {
                enum_name,
                case_name,
            } => {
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
            Expr::Member {
                base,
                name,
                kind,
                field_type,
                ..
            } => self.lower_member(base, name, kind, field_type, path),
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
                ..
            } => {
                if *optional {
                    return Err(unsupported(
                        path,
                        "optional index",
                        "optional-indexed reads are outside the portable subset",
                    ));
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
            Expr::Concat(_, _) => Err(unsupported(
                path,
                "string concatenation",
                "the current bytecode has no string concatenation instruction",
            )),
            Expr::Arithmetic {
                op:
                    ArithmeticOp::Subtract
                    | ArithmeticOp::Multiply
                    | ArithmeticOp::Divide
                    | ArithmeticOp::Remainder,
                ..
            } => Err(unsupported(
                path,
                "arithmetic expression",
                "only addition is represented by the current bytecode",
            )),
            _ => Err(unsupported(
                path,
                expression_name(expression),
                "expression is outside the current portable bytecode subset",
            )),
        }
    }

    fn lower_record_construction(
        &mut self,
        name: &str,
        arguments: &[Expr],
        return_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
        let Type::Struct {
            name: struct_name,
            fields: declared_fields,
        } = return_type
        else {
            return Err(unsupported(
                path,
                "constructor call",
                "only record (struct) construction is portable; class and plugin constructors are unsupported",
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
            if register_ty != expected {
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

    fn lower_member(
        &mut self,
        base: &Expr,
        name: &str,
        kind: &MemberKind,
        field_type: &Type,
        path: &str,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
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
            _ => Err(unsupported(
                path,
                "member access",
                &format!("member `{name}` is outside the portable subset"),
            )),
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

    fn emit_constant(
        &mut self,
        constant: Constant,
        ty: RegisterType,
    ) -> Result<(Register, RegisterType), PortableCompileError> {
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

    fn allocate(&mut self, ty: RegisterType, path: &str) -> Result<Register, PortableCompileError> {
        let index = u16::try_from(self.registers.len()).map_err(|_| {
            unsupported(path, "register allocation", "register index limit exceeded")
        })?;
        self.registers.push(ty);
        Ok(Register(index))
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
            if style != &ViewStyle::default() {
                return Err(unsupported(
                    path,
                    "layout style",
                    "only unstyled layout containers are supported",
                ));
            }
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
                    NumberExpression::Dynamic(_) => {
                        return Err(unsupported(
                            path,
                            "layout gap",
                            "dynamic layout gaps are not represented in this portable slice",
                        ));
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
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            RenderNode {
                id: node_id,
                kind: match kind {
                    LayoutKind::Column => BuiltinNodeKind::Column,
                    LayoutKind::Row => BuiltinNodeKind::Row,
                    LayoutKind::Stack => BuiltinNodeKind::Stack,
                },
                arguments: vec![TypedNodeValue::Constant(constant)],
                child_slots: vec![child_path_ids],
                bindings: vec![],
                functions: vec![],
            }
        }
        Node::Text { value, style } => {
            if style != &TextStyle::default() {
                return Err(unsupported(
                    path,
                    "text style",
                    "only default Text styling is represented in this portable slice",
                ));
            }
            let (arguments, bindings, functions) = lower_render_value(
                value,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
            )?;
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
            if icon.is_some()
                || loading.is_some()
                || disabled.is_some()
                || style.is_some()
                || size.is_some()
                || shape.is_some()
                || tint.is_some()
                || *glass
                || accessibility_label.is_some()
            {
                return Err(unsupported(
                    path,
                    "Button arguments",
                    "only the required label and native default Button appearance are represented in this portable slice",
                ));
            }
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
            let (arguments, bindings, _) = lower_render_value(
                label,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
            )?;
            if arguments.len() != 1
                || !render_value_matches(
                    &arguments[0],
                    &RegisterType::String,
                    states,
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
                        parameters: Vec::new(),
                        locals: Vec::new(),
                        return_type: Type::Void,
                        body: Expr::Bool(false),
                        body_actions: Some(launched_actions.clone()),
                    };
                    async_sleep_arguments(&candidate)?;
                    (true, launched_actions.clone())
                }
                [Action::TaskLaunch { .. }] => {
                    return Err(unsupported(
                        path,
                        "Button task launch",
                        "portable async Button actions require one handle-less `Task.launch` on \
                         `TaskExecutor.Main` as the sole action, whose body is the supported \
                         straight-line `Time.sleep` awaits; background executors, task handles, \
                         and trailing actions fail closed (ABI 3 has no spawn opcode or \
                         `TaskHandle?` register, and hosts cancel started tasks with \
                         `nexa_runtime_cancel_task_v1`)",
                    ));
                }
                _ => (false, actions.clone()),
            };
            let action_function = Function {
                name: action_name,
                receiver: None,
                class_initializers: Vec::new(),
                is_async: action_is_async,
                is_throwing: false,
                failure_type: None,
                parameters: Vec::new(),
                locals: Vec::new(),
                return_type: Type::Void,
                body: Expr::Bool(false),
                body_actions: Some(action_body),
            };
            let action_info = FunctionInfo {
                id: action_id,
                arguments: Vec::new(),
                result: None,
            };
            let body = FunctionLowerer::new(
                &action_function,
                &action_info,
                function_infos,
                states,
                app_name,
                constants,
                types,
            )?
            .lower()?;
            functions.push(body);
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
            if !arguments.is_empty()
                || guard.is_some()
                || *presentation != NavigationPresentation::Card
                || !detents.is_empty()
                || transition.is_some()
                || animation.is_some()
            {
                return Err(unsupported(
                    path,
                    "NavigationLink configuration",
                    "only a default card NavigationLink without destination parameters or guards is supported",
                ));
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
            let [Node::Text { .. }] = children.as_slice() else {
                return Err(unsupported(
                    path,
                    "NavigationLink label",
                    "the portable NavigationLink requires exactly one Text label node",
                ));
            };
            let label = lower_render_node(
                &children[0],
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
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::NavigationLink,
                arguments: vec![TypedNodeValue::I64(i64::from(destination_id))],
                child_slots: vec![vec![label]],
                bindings: vec![],
                functions: vec![],
            }
        }
        Node::FastList { plan } => {
            *requires_abi2 = true;
            let ListPlan::Count { count, common } = plan.as_ref() else {
                return Err(unsupported(
                    path,
                    "FastList plan",
                    "only count-based FastList is supported; collection and section plans are unsupported",
                ));
            };
            validate_count_list_common(common, path)?;
            if common.children.len() != 1 {
                return Err(unsupported(
                    path,
                    "FastList row template",
                    "a count-based FastList requires exactly one row-template root",
                ));
            }
            let (arguments, bindings, value_functions) = lower_render_value(
                count,
                path,
                states,
                function_infos,
                constants,
                types,
                extractions,
                mode,
            )?;
            if arguments.len() != 1
                || !render_value_matches(
                    &arguments[0],
                    &RegisterType::I32,
                    states,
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
            )?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::FastList,
                arguments,
                child_slots: vec![vec![row]],
                bindings,
                functions: vec![],
            }
        }
        Node::Image {
            source,
            description,
            fit,
            placeholder,
            show_loading_indicator,
            style,
            shared_element,
            ..
        } => {
            let ImageSource::Asset(asset) = source else {
                return Err(unsupported(
                    path,
                    "Image source",
                    "portable images require a packaged static `asset`; URLs and local files are unsupported",
                ));
            };
            if style != &ViewStyle::default()
                || placeholder.is_some()
                || *show_loading_indicator
                || shared_element.is_some()
            {
                return Err(unsupported(
                    path,
                    "Image options",
                    "portable images require default style without placeholder, loading indicator, or shared-element transition",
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
            if let Some(previous) = resource_descriptors.insert(resource_id, descriptor.clone())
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
            let fit = *fit == ImageScale::Fill;
            let description =
                push_constant(constants, Constant::String(description.clone()), path)?;
            RenderNode {
                id: node_id,
                kind: BuiltinNodeKind::Image,
                arguments: vec![
                    TypedNodeValue::Constant(resource_key),
                    TypedNodeValue::Bool(fit),
                    TypedNodeValue::Constant(description),
                ],
                child_slots: vec![],
                bindings: vec![],
                functions: vec![],
            }
        }
        _ => {
            return Err(unsupported(
                path,
                node_name(node),
                "only Column/Row/Stack, Text, and default Button render nodes are supported",
            ));
        }
    };
    output.push(rendered);
    Ok(node_id)
}

fn validate_count_list_common(
    common: &nexa_ir::ListCommon,
    path: &str,
) -> Result<(), PortableCompileError> {
    if common.axis != ListAxis::Vertical
        || !common.show_dividers
        || common.hide_horizontal_scrollbar
        || common.hide_vertical_scrollbar
        || common.reverse_layout
        || common.page_snap
        || common.item_extent.is_some()
        || common.gap != NumberExpression::Static(0.0)
        || common.scroll_enabled.is_some()
        || common.key.is_some()
        || common.scroll_position.is_some()
        || common.component_ref.is_some()
        || common.on_end_reached.is_some()
        || common.on_scroll.is_some()
        || common.on_scroll_begin_drag.is_some()
        || common.on_move.is_some()
        || common.swipe_actions.is_some()
        || common.sticky_header.is_some()
        || common.refresh.is_some()
    {
        return Err(unsupported(
            path,
            "FastList options",
            "only default vertical count FastList options are represented in the portable render ABI",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
fn lower_render_value(
    expression: &Expr,
    path: &str,
    states: &BTreeMap<String, StateInfo>,
    _function_infos: &BTreeMap<String, FunctionInfo>,
    constants: &mut Vec<Constant>,
    types: &mut PortableTypes,
    extractions: &mut ExtractionRegistry,
    mode: BindingMode,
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
        ),
        Expr::LocalizedText { value, .. } => lower_render_value(
            value,
            path,
            states,
            _function_infos,
            constants,
            types,
            extractions,
            mode,
        ),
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
            let raw = raw.replace('_', "");
            let constant = match ty {
                NumericType::Int32 => Constant::I32(
                    raw.parse()
                        .map_err(|_| unsupported(path, "text value", "invalid Int32 literal"))?,
                ),
                NumericType::Int64 => Constant::I64(
                    raw.parse()
                        .map_err(|_| unsupported(path, "text value", "invalid Int64 literal"))?,
                ),
                NumericType::Float64 => {
                    let value: f64 = raw
                        .parse()
                        .map_err(|_| unsupported(path, "text value", "invalid Float64 literal"))?;
                    if !value.is_finite() {
                        return Err(unsupported(
                            path,
                            "text value",
                            "non-finite Float64 literals are not portable",
                        ));
                    }
                    Constant::F64(value)
                }
                _ => {
                    return Err(unsupported(
                        path,
                        "text value",
                        "only Int32, Int64, and Float64 literals are supported",
                    ));
                }
            };
            Ok((
                vec![TypedNodeValue::Constant(push_constant(
                    constants, constant, path,
                )?)],
                vec![],
                vec![],
            ))
        }
        Expr::State(name, ty) => {
            let Some(state) = states.get(name) else {
                return Err(unsupported(
                    path,
                    "text state binding",
                    &format!("state `{name}` is not a portable app state"),
                ));
            };
            if portable_type(ty)
                .as_ref()
                .map(|(register_type, _)| register_type)
                != Some(&state.register_type)
            {
                return Err(unsupported(
                    path,
                    "text state binding",
                    "state expression type does not match its declaration",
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
        TypedNodeValue::Binding(binding) => states
            .values()
            .any(|state| state.binding == *binding && &state.register_type == expected),
        TypedNodeValue::Extraction { binding, .. } => {
            extractions.result_type(*binding) == Some(expected)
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
) -> Result<(Vec<TypedNodeValue>, Vec<BindingId>, Vec<FunctionId>), PortableCompileError> {
    let Some(resolved) = resolve_state_path(expression, states, types, path)? else {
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
    let (argument, binding) = extractions.register(
        &resolved.state,
        mode,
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
) -> Result<Option<ResolvedStatePath>, PortableCompileError> {
    match expression {
        Expr::Located { expression, .. } => resolve_state_path(expression, states, types, path),
        Expr::LocalizedText { value, .. } => resolve_state_path(value, states, types, path),
        Expr::State(name, ty) => {
            let Some(state) = states.get(name).cloned() else {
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
            }))
        }
        Expr::Member {
            base,
            name,
            kind,
            field_type,
            ..
        } => {
            let Some(mut resolved) = resolve_state_path(base, states, types, path)? else {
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
            let Some(mut resolved) = resolve_state_path(collection, states, types, path)? else {
                return Ok(None);
            };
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
            let Some(selector) = resolve_state_path(value, states, types, path)? else {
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
    let lowered: (Constant, RegisterType) = match expression {
        Expr::Located { expression, .. } => {
            return lower_constant_expr(expression, types, expected);
        }
        Expr::String(value) => (Constant::String(value.clone()), RegisterType::String),
        Expr::Bool(value) => (Constant::Bool(*value), RegisterType::Bool),
        Expr::Number {
            raw,
            ty: NumericType::Int32,
        } => (
            Constant::I32(
                raw.replace('_', "")
                    .parse()
                    .map_err(|_| "invalid Int32 state initializer".to_owned())?,
            ),
            RegisterType::I32,
        ),
        Expr::Number {
            raw,
            ty: NumericType::Int64,
        } => (
            Constant::I64(
                raw.replace('_', "")
                    .parse()
                    .map_err(|_| "invalid Int64 state initializer".to_owned())?,
            ),
            RegisterType::I64,
        ),
        Expr::Number {
            raw,
            ty: NumericType::Float64,
        } => {
            let value: f64 = raw
                .replace('_', "")
                .parse()
                .map_err(|_| "invalid Float64 state initializer".to_owned())?;
            if !value.is_finite() {
                return Err("non-finite Float64 state initializer".to_owned());
            }
            (Constant::F64(value), RegisterType::F64)
        }
        Expr::Number { .. } => {
            return Err(
                "only Int32, Int64, and Float64 numeric initializers are supported".to_owned(),
            );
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

fn numeric_register_type(ty: NumericType) -> Option<RegisterType> {
    match ty {
        NumericType::Int32 => Some(RegisterType::I32),
        NumericType::Int64 => Some(RegisterType::I64),
        NumericType::Float64 => Some(RegisterType::F64),
        _ => None,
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
        Expr::Array(_) | Expr::Set(_) | Expr::Map(_) => "collection expression",
        Expr::Call { .. } => "function call",
        Expr::Arithmetic { .. } => "arithmetic expression",
        Expr::Conditional { .. } => "conditional expression",
        Expr::Binary { .. } => "binary expression",
        Expr::Concat(_, _) => "string concatenation",
        Expr::Await(_) | Expr::TryAwait(_) => "async expression",
        _ => "expression",
    }
}
