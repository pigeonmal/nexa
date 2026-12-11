//! Serializable development representation layered over Nexa's typed IR.
//!
//! Release backends continue to consume `nexa_ir::Module` directly. Dev IR
//! adds stable, deterministic identities for state and tree elements so a
//! connected native development renderer can replace the complete module and
//! preserve compatible values across later revisions.

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use nexa_ir::walk::IrFolder;
use nexa_ir::{Action, Expr, Function, Module, Node, State, walk};
use serde::{Deserialize, Serialize};

pub const DEV_IR_FORMAT_VERSION: u16 = 97;

/// Template token for native DevRuntime schemas. Native hosts receive this
/// value from the same constant used to encode and validate Dev IR modules.
pub const DEV_IR_FORMAT_VERSION_TOKEN: &str = "__NEXA_DEV_IR_FORMAT_VERSION__";
pub const STABLE_IDENTITY_ID_TOKEN: &str = "__NEXA_STABLE_IDENTITY_ID__";
pub const STABLE_IDENTITY_KIND_TOKEN: &str = "__NEXA_STABLE_IDENTITY_KIND__";
pub const STABLE_IDENTITY_PATH_TOKEN: &str = "__NEXA_STABLE_IDENTITY_PATH__";
pub const STABLE_IDENTITY_ID_KEY: &str = "id";
pub const STABLE_IDENTITY_KIND_KEY: &str = "kind";
pub const STABLE_IDENTITY_PATH_KEY: &str = "path";

/// Injects the canonical Dev IR format version into a native runtime template.
pub fn render_dev_ir_format_version(source: &str) -> String {
    source.replace(
        DEV_IR_FORMAT_VERSION_TOKEN,
        &DEV_IR_FORMAT_VERSION.to_string(),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DevProgram {
    pub protocol_version: u16,
    pub revision: String,
    pub module: Module,
    pub identities: Arc<[StableIdentity]>,
    #[serde(skip)]
    identity_section_sizes: Vec<usize>,
    #[serde(default)]
    pub translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    /// Versioned icon fonts delivered to DevRuntime so SVG edits can refresh
    /// their native text faces without rebuilding the debug host.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub font_assets: BTreeMap<String, Vec<u8>>,
    /// Compiler proof used to avoid deep comparisons of unchanged entries.
    #[serde(skip)]
    pub change_hint: Option<DevModuleChangeHint>,
}

/// Compatibility name retained for existing CLI integrations.
pub type DevModule = DevProgram;

#[derive(Clone, Debug, Default)]
pub struct DevModuleChangeHint {
    pub unchanged_function_indices: Vec<usize>,
    pub unchanged_screen_indices: Vec<usize>,
}

/// A set of edits to individual values in a development program.
/// The native runtime applies these only when it already has `base_revision`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevDelta {
    pub protocol_version: u16,
    pub base_revision: String,
    pub revision: String,
    pub operations: Vec<DevDeltaOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identities: Option<Arc<[StableIdentity]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translations: Option<BTreeMap<String, BTreeMap<String, serde_json::Value>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_assets: Option<BTreeMap<String, Vec<u8>>>,
}

/// Compatibility name retained for existing server integrations.
pub type DevModulePatch = DevDelta;

/// One operation on the given sequence of fields or array indices.
/// Structural changes replace the containing array.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevDeltaOperationKind {
    Set,
    Remove,
}

/// Compatibility name retained for existing patch helpers.
pub type JsonPatchKind = DevDeltaOperationKind;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevDeltaOperation {
    pub op: DevDeltaOperationKind,
    pub path: Vec<String>,
    #[serde(
        default,
        deserialize_with = "present_patch_value",
        skip_serializing_if = "Option::is_none"
    )]
    pub value: Option<serde_json::Value>,
}

fn present_patch_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(deserializer).map(Some)
}

/// Compatibility name retained for existing patch helpers.
pub type JsonPatchOperation = DevDeltaOperation;

/// Compare typed values first and serialize only the changed declarations.
pub fn diff(previous: &DevProgram, next: &DevProgram) -> Option<DevDelta> {
    if previous.protocol_version != next.protocol_version
        || next.protocol_version != DEV_IR_FORMAT_VERSION
        || previous.revision == next.revision
    {
        return None;
    }

    let mut operations = Vec::new();
    macro_rules! diff_vec {
        ($field:ident) => {
            diff_slice(
                &previous.module.$field,
                &next.module.$field,
                stringify!($field),
                &mut operations,
            )?;
        };
    }
    macro_rules! diff_value {
        ($field:ident) => {
            diff_field(
                &previous.module.$field,
                &next.module.$field,
                stringify!($field),
                &mut operations,
            )?;
        };
    }

    diff_value!(app_name);
    diff_vec!(plugins);
    diff_vec!(plugin_assets);
    diff_vec!(enums);
    diff_vec!(structs);
    diff_vec!(functions);
    diff_vec!(background_tasks);
    diff_vec!(states);
    diff_vec!(globals);
    diff_vec!(screens);
    diff_vec!(widgets);
    diff_vec!(components);
    diff_vec!(body);
    diff_value!(status_bar);
    diff_value!(direction);
    diff_value!(on_appear);
    diff_value!(on_appear_async);
    diff_value!(on_disappear);
    diff_value!(on_active);
    diff_value!(on_inactive);
    diff_value!(on_background);

    let font_assets = (previous.font_assets != next.font_assets).then(|| next.font_assets.clone());

    Some(DevDelta {
        protocol_version: next.protocol_version,
        base_revision: previous.revision.clone(),
        revision: next.revision.clone(),
        operations,
        identities: (!Arc::ptr_eq(&previous.identities, &next.identities)
            && previous.identities != next.identities)
            .then(|| Arc::clone(&next.identities)),
        translations: (previous.translations != next.translations)
            .then(|| next.translations.clone()),
        font_assets,
    })
}

fn diff_field<T: PartialEq + Serialize>(
    previous: &T,
    next: &T,
    field: &str,
    operations: &mut Vec<DevDeltaOperation>,
) -> Option<()> {
    if previous != next {
        diff_values(previous, next, vec![field.to_owned()], operations)?;
    }
    Some(())
}

fn diff_slice<T: PartialEq + Serialize>(
    previous: &[T],
    next: &[T],
    field: &str,
    operations: &mut Vec<DevDeltaOperation>,
) -> Option<()> {
    if previous.len() != next.len() {
        return diff_values(&previous, &next, vec![field.to_owned()], operations);
    }
    for (index, (previous, next)) in previous.iter().zip(next).enumerate() {
        if previous != next {
            diff_values(
                previous,
                next,
                vec![field.to_owned(), index.to_string()],
                operations,
            )?;
        }
    }
    Some(())
}

fn diff_values<T: Serialize>(
    previous: &T,
    next: &T,
    mut path: Vec<String>,
    operations: &mut Vec<DevDeltaOperation>,
) -> Option<()> {
    let previous = serde_json::to_value(previous).ok()?;
    let next = serde_json::to_value(next).ok()?;
    diff_values_at_path(&previous, &next, &mut path, operations);
    Some(())
}

fn diff_values_at_path(
    previous: &serde_json::Value,
    next: &serde_json::Value,
    path: &mut Vec<String>,
    operations: &mut Vec<DevDeltaOperation>,
) {
    if previous == next {
        return;
    }
    match (previous, next) {
        (serde_json::Value::Object(previous), serde_json::Value::Object(next)) => {
            for name in previous.keys().filter(|name| !next.contains_key(*name)) {
                path.push(name.clone());
                operations.push(DevDeltaOperation {
                    op: DevDeltaOperationKind::Remove,
                    path: path.clone(),
                    value: None,
                });
                path.pop();
            }
            for (name, next_value) in next {
                path.push(name.clone());
                if let Some(previous_value) = previous.get(name) {
                    diff_values_at_path(previous_value, next_value, path, operations);
                } else {
                    operations.push(DevDeltaOperation {
                        op: DevDeltaOperationKind::Set,
                        path: path.clone(),
                        value: Some(next_value.clone()),
                    });
                }
                path.pop();
            }
        }
        (serde_json::Value::Array(previous), serde_json::Value::Array(next))
            if previous.len() == next.len() =>
        {
            for (index, (previous_value, next_value)) in previous.iter().zip(next).enumerate() {
                if previous_value != next_value {
                    path.push(index.to_string());
                    diff_values_at_path(previous_value, next_value, path, operations);
                    path.pop();
                }
            }
        }
        _ => operations.push(DevDeltaOperation {
            op: DevDeltaOperationKind::Set,
            path: path.clone(),
            value: Some(next.clone()),
        }),
    }
}

/// Applies a `DevDelta` to a JSON representation of its retained program.
pub fn apply_patch(target: &mut serde_json::Value, patch: &DevDelta) -> Result<(), String> {
    for op in &patch.operations {
        apply_operation(target, op)?;
    }
    Ok(())
}

/// Applies a single `DevDeltaOperation` to a target JSON value.
pub fn apply_operation(root: &mut serde_json::Value, op: &DevDeltaOperation) -> Result<(), String> {
    if op.path.is_empty() {
        if let (JsonPatchKind::Set, Some(val)) = (&op.op, &op.value) {
            *root = val.clone();
            return Ok(());
        }
        return Err("invalid root operation".to_string());
    }

    let (parent_tokens, last_token) = op.path.split_at(op.path.len() - 1);
    let mut current = root;
    for token in parent_tokens {
        match current {
            serde_json::Value::Object(map) => {
                current = map
                    .get_mut(token)
                    .ok_or_else(|| format!("path segment not found: {} in {:?}", token, op.path))?;
            }
            serde_json::Value::Array(arr) => {
                let idx: usize = token
                    .parse()
                    .map_err(|_| format!("invalid array index {} in {:?}", token, op.path))?;
                current = arr.get_mut(idx).ok_or_else(|| {
                    format!("array index out of bounds: {} in {:?}", idx, op.path)
                })?;
            }
            _ => {
                return Err(format!(
                    "cannot traverse through primitive at segment {}",
                    token
                ));
            }
        }
    }

    let target_key = &last_token[0];
    match op.op {
        JsonPatchKind::Set => {
            let val = op
                .value
                .clone()
                .ok_or_else(|| "missing value for set".to_string())?;
            match current {
                serde_json::Value::Object(map) => {
                    map.insert(target_key.clone(), val);
                }
                serde_json::Value::Array(arr) => {
                    if target_key == "-" {
                        arr.push(val);
                    } else {
                        let idx: usize = target_key.parse().map_err(|_| {
                            format!("invalid array index {} in {:?}", target_key, op.path)
                        })?;
                        if idx < arr.len() {
                            arr[idx] = val;
                        } else if idx == arr.len() {
                            arr.push(val);
                        } else {
                            return Err(format!(
                                "array index out of bounds for set: {} (len {})",
                                idx,
                                arr.len()
                            ));
                        }
                    }
                }
                _ => {
                    return Err(format!(
                        "cannot set property on non-container at {:?}",
                        op.path
                    ));
                }
            }
        }
        JsonPatchKind::Remove => match current {
            serde_json::Value::Object(map) => {
                map.remove(target_key);
            }
            serde_json::Value::Array(arr) => {
                let idx: usize = target_key
                    .parse()
                    .map_err(|_| format!("invalid array index {} in {:?}", target_key, op.path))?;
                if idx < arr.len() {
                    arr.remove(idx);
                } else {
                    return Err(format!(
                        "array index out of bounds for remove: {} (len {})",
                        idx,
                        arr.len()
                    ));
                }
            }
            _ => {
                return Err(format!(
                    "cannot remove property from non-container at {:?}",
                    op.path
                ));
            }
        },
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StableIdentity {
    pub id: String,
    pub kind: IdentityKind,
    /// JSON path to the serialized node object. State and declaration
    /// identities do not point into the module tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityKind {
    AppState,
    Screen,
    ScreenState,
    Component,
    ComponentState,
    Node,
}

/// Lower a typed module into a full-replacement dev payload with stable,
/// readable identities. Identity paths use declaration names and per-kind
/// sibling positions, never vector offsets for declarations such as screens.
pub fn lower(module: &Module, revision: impl Into<String>) -> DevProgram {
    lower_with_translations(module, revision, BTreeMap::new())
}

pub fn lower_with_translations(
    module: &Module,
    revision: impl Into<String>,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
) -> DevProgram {
    lower_owned_with_translations(module.clone(), revision, translations)
}

/// Lower an owned typed module into Dev IR, avoiding a deep clone when the
/// caller is done with the compiler IR after building the reload payload.
pub fn lower_owned_with_translations(
    module: Module,
    revision: impl Into<String>,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
) -> DevProgram {
    lower_owned_with_change_hint(module, revision, translations, None)
}

/// Lower an owned module and attach unchanged-entry hints from the incremental
/// compiler for the paired DevRuntime session.
pub fn lower_owned_with_change_hint(
    module: Module,
    revision: impl Into<String>,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    change_hint: Option<DevModuleChangeHint>,
) -> DevProgram {
    lower_incremental(module, revision, translations, change_hint, None)
}

/// Reuse identity records when changes leave node kinds and paths intact.
pub fn lower_incremental(
    mut module: Module,
    revision: impl Into<String>,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    change_hint: Option<DevModuleChangeHint>,
    previous: Option<&DevProgram>,
) -> DevProgram {
    let (identities, identity_section_sizes) = stable_identities(&module, previous);

    // Keep diagnostic line and column without populating the wire with byte offsets.
    strip_source_offsets(&mut module, change_hint.as_ref());

    DevProgram {
        protocol_version: DEV_IR_FORMAT_VERSION,
        revision: revision.into(),
        module,
        identities,
        identity_section_sizes,
        translations,
        font_assets: BTreeMap::new(),
        change_hint,
    }
}

struct IdentitySection<'a> {
    field: &'static str,
    index: usize,
    name: &'a str,
    owner_kind: Option<IdentityKind>,
    state_kind: IdentityKind,
    states: &'a [State],
    body: &'a [Node],
}

impl IdentitySection<'_> {
    fn has_same_inputs(&self, previous: &Self) -> bool {
        self.field == previous.field
            && self.index == previous.index
            && self.name == previous.name
            && self.body == previous.body
            && self
                .states
                .iter()
                .map(|state| &state.name)
                .eq(previous.states.iter().map(|state| &state.name))
    }

    fn collect(&self, identities: &mut Vec<StableIdentity>) {
        let root = match self.field {
            "body" => "app".to_owned(),
            "screens" => format!("screen/{}", escape_segment(self.name)),
            "widgets" => format!("widget/{}", escape_segment(self.name)),
            "components" => format!("component/{}", escape_segment(self.name)),
            _ => unreachable!("identity sections are defined by identity_sections"),
        };
        if let Some(kind) = self.owner_kind {
            identities.push(StableIdentity {
                id: root.clone(),
                kind,
                path: None,
            });
        }
        identities.extend(self.states.iter().map(|state| StableIdentity {
            id: format!("{root}/state/{}", escape_segment(&state.name)),
            kind: self.state_kind,
            path: None,
        }));
        let wire_parent = if self.field == "body" {
            vec!["body".to_owned()]
        } else {
            vec![
                self.field.to_owned(),
                self.index.to_string(),
                "body".to_owned(),
            ]
        };
        collect_nodes(
            identities,
            &format!("{root}/body"),
            self.body,
            &wire_parent,
            true,
        );
    }
}

fn identity_sections(module: &Module) -> impl Iterator<Item = IdentitySection<'_>> {
    std::iter::once(IdentitySection {
        field: "body",
        index: 0,
        name: "",
        owner_kind: None,
        state_kind: IdentityKind::AppState,
        states: &module.states,
        body: &module.body,
    })
    .chain(
        module
            .screens
            .iter()
            .enumerate()
            .map(|(index, screen)| IdentitySection {
                field: "screens",
                index,
                name: &screen.name,
                owner_kind: Some(IdentityKind::Screen),
                state_kind: IdentityKind::ScreenState,
                states: &screen.states,
                body: &screen.body,
            }),
    )
    .chain(
        module
            .widgets
            .iter()
            .enumerate()
            .map(|(index, widget)| IdentitySection {
                field: "widgets",
                index,
                name: &widget.name,
                owner_kind: None,
                state_kind: IdentityKind::AppState,
                states: &[],
                body: &widget.body,
            }),
    )
    .chain(
        module
            .components
            .iter()
            .enumerate()
            .map(|(index, component)| IdentitySection {
                field: "components",
                index,
                name: &component.name,
                owner_kind: Some(IdentityKind::Component),
                state_kind: IdentityKind::ComponentState,
                states: &component.states,
                body: &component.body,
            }),
    )
}

fn stable_identities(
    module: &Module,
    previous: Option<&DevProgram>,
) -> (Arc<[StableIdentity]>, Vec<usize>) {
    if let Some(previous) = previous
        && reuse_identity_sections(module, previous)
    {
        return (
            Arc::clone(&previous.identities),
            previous.identity_section_sizes.clone(),
        );
    }
    let mut identities = Vec::new();
    let mut sizes = Vec::new();
    for section in identity_sections(module) {
        let start = identities.len();
        section.collect(&mut identities);
        sizes.push(identities.len() - start);
    }
    (identities.into(), sizes)
}

fn reuse_identity_sections(module: &Module, previous: &DevProgram) -> bool {
    if module.screens.len() != previous.module.screens.len()
        || module.widgets.len() != previous.module.widgets.len()
        || module.components.len() != previous.module.components.len()
        || previous.identity_section_sizes.len()
            != 1 + module.screens.len() + module.widgets.len() + module.components.len()
    {
        return false;
    }
    let mut updated = Vec::new();
    let mut offset = 0;
    for ((next, old), size) in identity_sections(module)
        .zip(identity_sections(&previous.module))
        .zip(previous.identity_section_sizes.iter().copied())
    {
        if !next.has_same_inputs(&old) {
            updated.clear();
            next.collect(&mut updated);
            if previous.identities.get(offset..offset + size) != Some(updated.as_slice()) {
                return false;
            }
        }
        offset += size;
    }
    true
}

struct DevSourceOffsetStripper;

impl IrFolder for DevSourceOffsetStripper {
    fn fold_expr(&mut self, expression: Expr) -> Expr {
        match expression {
            Expr::Located {
                source_file,
                mut source_span,
                expression,
            } => {
                source_span.start = 0;
                source_span.end = 0;
                Expr::Located {
                    source_file,
                    source_span,
                    expression: Box::new(self.fold_expr(*expression)),
                }
            }
            other => walk::fold_expr_children(other, self),
        }
    }
}

fn strip_source_offsets(module: &mut Module, change_hint: Option<&DevModuleChangeHint>) {
    let mut folder = DevSourceOffsetStripper;

    let unchanged_funcs: Option<HashSet<usize>> =
        change_hint.map(|hint| hint.unchanged_function_indices.iter().copied().collect());
    let unchanged_screens: Option<HashSet<usize>> =
        change_hint.map(|hint| hint.unchanged_screen_indices.iter().copied().collect());

    for (index, function) in module.functions.iter_mut().enumerate() {
        if let Some(unchanged) = &unchanged_funcs
            && unchanged.contains(&index)
        {
            continue;
        }
        strip_function(function, &mut folder);
    }
    if change_hint.is_none() {
        for task in &mut module.background_tasks {
            task.actions = folder.fold_actions(std::mem::take(&mut task.actions));
        }
        strip_states(&mut module.states, &mut folder);
        strip_states(&mut module.globals, &mut folder);
    }
    for (index, screen) in module.screens.iter_mut().enumerate() {
        if let Some(unchanged) = &unchanged_screens
            && unchanged.contains(&index)
        {
            continue;
        }
        strip_states(&mut screen.states, &mut folder);
        screen.body = folder.fold_nodes(std::mem::take(&mut screen.body));
        strip_optional_actions(&mut screen.on_appear, &mut folder);
        strip_optional_actions(&mut screen.on_disappear, &mut folder);
        strip_optional_actions(&mut screen.on_focus, &mut folder);
        strip_optional_actions(&mut screen.on_blur, &mut folder);
        if let Some(nav_title) = screen.navigation_title.take()
            && let Some(Node::NavigationTitle(stripped)) =
                folder.fold_node(Node::NavigationTitle(Box::new(nav_title)))
        {
            screen.navigation_title = Some(*stripped);
        }
    }
    if change_hint.is_none() {
        for widget in &mut module.widgets {
            if let Some(configuration) = &mut widget.configuration {
                configuration.default = folder.fold_expr(std::mem::replace(
                    &mut configuration.default,
                    Expr::Bool(false),
                ));
            }
            widget.entry_provider = folder.fold_expr(std::mem::replace(
                &mut widget.entry_provider,
                Expr::Bool(false),
            ));
            if let Some(placeholder) = &mut widget.placeholder_provider {
                *placeholder = folder.fold_expr(std::mem::replace(placeholder, Expr::Bool(false)));
            }
            widget.body = folder.fold_nodes(std::mem::take(&mut widget.body));
        }
        for component in &mut module.components {
            strip_states(&mut component.states, &mut folder);
            component.body = folder.fold_nodes(std::mem::take(&mut component.body));
            for method in &mut component.ref_methods {
                strip_function(method, &mut folder);
            }
            strip_optional_actions(&mut component.on_appear, &mut folder);
            strip_optional_actions(&mut component.on_disappear, &mut folder);
        }
        module.body = folder.fold_nodes(std::mem::take(&mut module.body));
        strip_optional_actions(&mut module.on_appear, &mut folder);
        strip_optional_actions(&mut module.on_disappear, &mut folder);
        strip_optional_actions(&mut module.on_active, &mut folder);
        strip_optional_actions(&mut module.on_inactive, &mut folder);
        strip_optional_actions(&mut module.on_background, &mut folder);
    }
}

fn strip_function(function: &mut Function, folder: &mut DevSourceOffsetStripper) {
    for local in function
        .class_initializers
        .iter_mut()
        .chain(function.locals.iter_mut())
    {
        local.initial = folder.fold_expr(std::mem::replace(&mut local.initial, Expr::Bool(false)));
    }
    function.body = folder.fold_expr(std::mem::replace(&mut function.body, Expr::Bool(false)));
    if let Some(actions) = &mut function.body_actions {
        *actions = folder.fold_actions(std::mem::take(actions));
    }
}

fn strip_states(states: &mut [State], folder: &mut DevSourceOffsetStripper) {
    for state in states {
        state.initial = folder.fold_expr(std::mem::replace(&mut state.initial, Expr::Bool(false)));
    }
}

fn strip_optional_actions(actions: &mut Option<Vec<Action>>, folder: &mut DevSourceOffsetStripper) {
    if let Some(actions) = actions {
        *actions = folder.fold_actions(std::mem::take(actions));
    }
}

fn collect_nodes(
    identities: &mut Vec<StableIdentity>,
    parent: &str,
    nodes: &[Node],
    wire_parent: &[String],
    parent_is_array: bool,
) {
    let mut ordinals = Vec::<(&'static str, usize)>::new();
    for (index, node) in nodes.iter().enumerate() {
        // The projected-content marker is a unit variant on the wire. The
        // native identity indexes map JSON objects that own rendered state.
        if matches!(node, Node::Content) {
            continue;
        }
        let kind = node.identity_kind().wire_name();
        let ordinal = if let Some((_, count)) = ordinals.iter_mut().find(|(seen, _)| *seen == kind)
        {
            let ordinal = *count;
            *count += 1;
            ordinal
        } else {
            ordinals.push((kind, 1));
            0
        };
        let path = format!("{parent}/{kind}:{ordinal}");
        let mut wire_path = wire_parent.to_vec();
        if parent_is_array {
            wire_path.push(index.to_string());
        }
        identities.push(StableIdentity {
            id: path.clone(),
            kind: IdentityKind::Node,
            path: Some(wire_path.clone()),
        });
        node.visit_child_groups(|group, wire_fields, children, children_are_array| {
            let child_path = format!("{path}/{group}");
            let mut child_wire_path = wire_path.clone();
            child_wire_path.push(node.kind().wire_name().to_owned());
            child_wire_path.extend(wire_fields);
            collect_nodes(
                identities,
                &child_path,
                children,
                &child_wire_path,
                children_are_array,
            );
        });
    }
}

fn escape_segment(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace(':', "%3A")
}
