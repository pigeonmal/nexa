//! Serializable development representation layered over Nexa's typed IR.
//!
//! Release backends continue to consume `nexa_ir::Module` directly. Dev IR
//! adds stable, deterministic identities for state and tree elements so a
//! connected native development renderer can replace the complete module and
//! preserve compatible values across later revisions.

use std::collections::{BTreeMap, HashSet};

use nexa_ir::walk::IrFolder;
use nexa_ir::{Action, Expr, Function, Module, Node, State, walk};
use serde::{Deserialize, Serialize};

pub const DEV_IR_FORMAT_VERSION: u16 = 87;

/// Template token for native DevRuntime schemas. Native hosts receive this
/// value from the same constant used to encode and validate Dev IR modules.
pub const DEV_IR_FORMAT_VERSION_TOKEN: &str = "__NEXA_DEV_IR_FORMAT_VERSION__";

/// Injects the canonical Dev IR format version into a native runtime template.
pub fn render_dev_ir_format_version(source: &str) -> String {
    source.replace(
        DEV_IR_FORMAT_VERSION_TOKEN,
        &DEV_IR_FORMAT_VERSION.to_string(),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DevModule {
    pub protocol_version: u16,
    pub revision: String,
    pub module: Module,
    pub identities: Vec<StableIdentity>,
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

#[derive(Clone, Debug, Default)]
pub struct DevModuleChangeHint {
    pub unchanged_function_indices: Vec<usize>,
    pub unchanged_screen_indices: Vec<usize>,
}

/// A set of path-level edits to a DevModule's typed `Module` JSON.
/// The native runtime applies these only when it already has `base_revision`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevModulePatch {
    pub protocol_version: u16,
    pub base_revision: String,
    pub revision: String,
    pub operations: Vec<JsonPatchOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identities: Option<Vec<StableIdentity>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translations: Option<BTreeMap<String, BTreeMap<String, serde_json::Value>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_assets: Option<BTreeMap<String, Vec<u8>>>,
}

/// One operation in the JSON-pointer subset used for development module
/// patches. Array entries are updated by index only when their array shape is
/// unchanged; structural changes replace the containing array.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JsonPatchKind {
    Set,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JsonPatchOperation {
    pub op: JsonPatchKind,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
}

/// Build a deterministic patch between compatible Dev IR protocol versions.
/// Object values and same-length arrays are diffed recursively. An array whose
/// length changes is replaced as one unit to avoid shifting positional paths.
pub fn diff(previous: &DevModule, next: &DevModule) -> Option<DevModulePatch> {
    if previous.protocol_version != next.protocol_version
        || next.protocol_version != DEV_IR_FORMAT_VERSION
        || previous.revision == next.revision
    {
        return None;
    }
    let previous_fields = serde_json::to_value(&previous.module).ok()?;
    let next_fields = serde_json::to_value(&next.module).ok()?;
    diff_with_module_values(previous, &previous_fields, next, &next_fields)
}

/// Build a deterministic patch from cached JSON representations of two Dev IR
/// modules. DevServer uses this to reuse the previous serialized shape instead
/// of serializing the last-good module on every hot reload.
pub fn diff_with_module_values(
    previous: &DevModule,
    previous_fields: &serde_json::Value,
    next: &DevModule,
    next_fields: &serde_json::Value,
) -> Option<DevModulePatch> {
    if previous.protocol_version != next.protocol_version
        || next.protocol_version != DEV_IR_FORMAT_VERSION
        || previous.revision == next.revision
        || !previous_fields.is_object()
        || !next_fields.is_object()
    {
        return None;
    }
    let mut operations = Vec::new();
    diff_json(previous_fields, next_fields, "", &mut operations);
    Some(DevModulePatch {
        protocol_version: next.protocol_version,
        base_revision: previous.revision.clone(),
        revision: next.revision.clone(),
        operations,
        identities: (previous.identities != next.identities).then(|| next.identities.clone()),
        translations: (previous.translations != next.translations)
            .then(|| next.translations.clone()),
        font_assets: (previous.font_assets != next.font_assets).then(|| next.font_assets.clone()),
    })
}

/// Diff a new typed module against a cached JSON view of the previous module.
/// The typed equality checks avoid serializing unchanged module sections; only
/// changed declaration entries are converted to JSON for patch generation.
pub fn diff_module_with_values(
    previous: &DevModule,
    previous_fields: &serde_json::Value,
    next: &DevModule,
) -> Option<DevModulePatch> {
    if previous.protocol_version != next.protocol_version
        || next.protocol_version != DEV_IR_FORMAT_VERSION
        || previous.revision == next.revision
        || !previous_fields.is_object()
    {
        return None;
    }

    let mut operations = Vec::new();
    macro_rules! diff_vec {
        ($field:ident) => {
            diff_slice(
                &previous.module.$field,
                &next.module.$field,
                previous_fields.get(stringify!($field))?,
                stringify!($field),
                None,
                &mut operations,
            )?;
        };
    }
    macro_rules! diff_hint_vec {
        ($field:ident, $hint:ident) => {
            diff_slice(
                &previous.module.$field,
                &next.module.$field,
                previous_fields.get(stringify!($field))?,
                stringify!($field),
                next.change_hint.as_ref().map(|hint| hint.$hint.as_slice()),
                &mut operations,
            )?;
        };
    }
    macro_rules! diff_value {
        ($field:ident) => {
            diff_field(
                &previous.module.$field,
                &next.module.$field,
                previous_fields.get(stringify!($field))?,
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
    diff_hint_vec!(functions, unchanged_function_indices);
    diff_vec!(background_tasks);
    diff_vec!(states);
    diff_vec!(globals);
    diff_hint_vec!(screens, unchanged_screen_indices);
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

    Some(DevModulePatch {
        protocol_version: next.protocol_version,
        base_revision: previous.revision.clone(),
        revision: next.revision.clone(),
        operations,
        identities: (previous.identities != next.identities).then(|| next.identities.clone()),
        translations: (previous.translations != next.translations)
            .then(|| next.translations.clone()),
        font_assets,
    })
}

fn diff_field<T: PartialEq + Serialize>(
    previous: &T,
    next: &T,
    previous_json: &serde_json::Value,
    field: &str,
    operations: &mut Vec<JsonPatchOperation>,
) -> Option<()> {
    if previous == next {
        return Some(());
    }
    let next_json = serde_json::to_value(next).ok()?;
    diff_json(previous_json, &next_json, &format!("/{field}"), operations);
    Some(())
}

fn diff_slice<T: PartialEq + Serialize>(
    previous: &[T],
    next: &[T],
    previous_json: &serde_json::Value,
    field: &str,
    known_unchanged_indices: Option<&[usize]>,
    operations: &mut Vec<JsonPatchOperation>,
) -> Option<()> {
    if known_unchanged_indices.is_none() && previous == next {
        return Some(());
    }
    let previous_array = previous_json.as_array()?;
    let path = format!("/{field}");
    if previous.len() != next.len() || previous_array.len() != previous.len() {
        let next_json = serde_json::to_value(next).ok()?;
        diff_json(previous_json, &next_json, &path, operations);
        return Some(());
    }
    if known_unchanged_indices.is_some_and(|indices| {
        indices.len() == previous.len()
            && indices
                .iter()
                .copied()
                .enumerate()
                .all(|(expected, actual)| expected == actual)
    }) {
        return Some(());
    }
    for (index, (previous_item, next_item)) in previous.iter().zip(next).enumerate() {
        if known_unchanged_indices.is_some_and(|indices| indices.binary_search(&index).is_ok()) {
            continue;
        }
        if previous_item == next_item {
            continue;
        }
        let previous_item_json = previous_array.get(index)?;
        let next_item_json = serde_json::to_value(next_item).ok()?;
        diff_json(
            previous_item_json,
            &next_item_json,
            &format!("{path}/{index}"),
            operations,
        );
    }
    Some(())
}

fn diff_json(
    previous: &serde_json::Value,
    next: &serde_json::Value,
    path: &str,
    operations: &mut Vec<JsonPatchOperation>,
) {
    if previous == next {
        return;
    }
    match (previous, next) {
        (serde_json::Value::Object(previous), serde_json::Value::Object(next)) => {
            for name in previous.keys().filter(|name| !next.contains_key(*name)) {
                operations.push(JsonPatchOperation {
                    op: JsonPatchKind::Remove,
                    path: format!("{path}/{}", escape_pointer_segment(name)),
                    value: None,
                });
            }
            for (name, next_value) in next {
                let next_path = format!("{path}/{}", escape_pointer_segment(name));
                if let Some(previous_value) = previous.get(name) {
                    diff_json(previous_value, next_value, &next_path, operations);
                } else {
                    operations.push(JsonPatchOperation {
                        op: JsonPatchKind::Set,
                        path: next_path,
                        value: Some(next_value.clone()),
                    });
                }
            }
        }
        (serde_json::Value::Array(previous), serde_json::Value::Array(next))
            if previous.len() == next.len() =>
        {
            for (index, (previous_value, next_value)) in previous.iter().zip(next).enumerate() {
                diff_json(
                    previous_value,
                    next_value,
                    &format!("{path}/{index}"),
                    operations,
                );
            }
        }
        _ => operations.push(JsonPatchOperation {
            op: JsonPatchKind::Set,
            path: path.to_owned(),
            value: Some(next.clone()),
        }),
    }
}

fn escape_pointer_segment(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

pub fn unescape_pointer_segment(segment: &str) -> String {
    segment.replace("~1", "/").replace("~0", "~")
}

/// Applies a `DevModulePatch` to a JSON representation of a module in-place.
pub fn apply_patch(target: &mut serde_json::Value, patch: &DevModulePatch) -> Result<(), String> {
    for op in &patch.operations {
        apply_operation(target, op)?;
    }
    Ok(())
}

/// Applies a single `JsonPatchOperation` to a target JSON value.
pub fn apply_operation(
    root: &mut serde_json::Value,
    op: &JsonPatchOperation,
) -> Result<(), String> {
    if op.path.is_empty() {
        if let (JsonPatchKind::Set, Some(val)) = (&op.op, &op.value) {
            *root = val.clone();
            return Ok(());
        }
        return Err("invalid root operation".to_string());
    }

    if !op.path.starts_with('/') {
        return Err(format!("JSON pointer must start with '/': {}", op.path));
    }

    let tokens: Vec<String> = op.path[1..]
        .split('/')
        .map(unescape_pointer_segment)
        .collect();

    if tokens.is_empty() {
        return Err("empty tokens in pointer".to_string());
    }

    let (parent_tokens, last_token) = tokens.split_at(tokens.len() - 1);
    let mut current = root;
    for token in parent_tokens {
        match current {
            serde_json::Value::Object(map) => {
                current = map
                    .get_mut(token)
                    .ok_or_else(|| format!("path segment not found: {} in {}", token, op.path))?;
            }
            serde_json::Value::Array(arr) => {
                let idx: usize = token
                    .parse()
                    .map_err(|_| format!("invalid array index {} in {}", token, op.path))?;
                current = arr
                    .get_mut(idx)
                    .ok_or_else(|| format!("array index out of bounds: {} in {}", idx, op.path))?;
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
                            format!("invalid array index {} in {}", target_key, op.path)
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
                        "cannot set property on non-container at {}",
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
                    .map_err(|_| format!("invalid array index {} in {}", target_key, op.path))?;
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
                    "cannot remove property from non-container at {}",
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
pub fn lower(module: &Module, revision: impl Into<String>) -> DevModule {
    lower_with_translations(module, revision, BTreeMap::new())
}

pub fn lower_with_translations(
    module: &Module,
    revision: impl Into<String>,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
) -> DevModule {
    lower_owned_with_translations(module.clone(), revision, translations)
}

/// Lower an owned typed module into Dev IR, avoiding a deep clone when the
/// caller is done with the compiler IR after building the reload payload.
pub fn lower_owned_with_translations(
    module: Module,
    revision: impl Into<String>,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
) -> DevModule {
    lower_owned_with_change_hint(module, revision, translations, None)
}

/// Lower an owned module and attach unchanged-entry hints from the incremental
/// compiler for the paired DevRuntime session.
pub fn lower_owned_with_change_hint(
    mut module: Module,
    revision: impl Into<String>,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
    change_hint: Option<DevModuleChangeHint>,
) -> DevModule {
    let mut identities = Vec::new();
    for state in &module.states {
        identities.push(StableIdentity {
            id: format!("app/state/{}", escape_segment(&state.name)),
            kind: IdentityKind::AppState,
        });
    }
    collect_nodes(&mut identities, "app/body", &module.body);

    for screen in &module.screens {
        let screen_path = format!("screen/{}", escape_segment(&screen.name));
        identities.push(StableIdentity {
            id: screen_path.clone(),
            kind: IdentityKind::Screen,
        });
        for state in &screen.states {
            identities.push(StableIdentity {
                id: format!("{screen_path}/state/{}", escape_segment(&state.name)),
                kind: IdentityKind::ScreenState,
            });
        }
        collect_nodes(
            &mut identities,
            &format!("{screen_path}/body"),
            &screen.body,
        );
    }

    for component in &module.components {
        let component_path = format!("component/{}", escape_segment(&component.name));
        identities.push(StableIdentity {
            id: component_path.clone(),
            kind: IdentityKind::Component,
        });
        for state in &component.states {
            identities.push(StableIdentity {
                id: format!("{component_path}/state/{}", escape_segment(&state.name)),
                kind: IdentityKind::ComponentState,
            });
        }
        collect_nodes(
            &mut identities,
            &format!("{component_path}/body"),
            &component.body,
        );
    }

    // Runtime diagnostics consume only line and column. Absolute byte offsets
    // make a one-character edit near the top of a file rewrite every later
    // expression in the Dev IR patch, turning a tiny edit into thousands of
    // JSON operations. Keep stable source coordinates while removing offsets
    // that are meaningful only inside the compiler process.
    strip_source_offsets(&mut module, change_hint.as_ref());

    DevModule {
        protocol_version: DEV_IR_FORMAT_VERSION,
        revision: revision.into(),
        module,
        identities,
        translations,
        font_assets: BTreeMap::new(),
        change_hint,
    }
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

fn collect_nodes(identities: &mut Vec<StableIdentity>, parent: &str, nodes: &[Node]) {
    let mut ordinals = Vec::<(&'static str, usize)>::new();
    for node in nodes {
        let kind = node_kind(node);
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
        identities.push(StableIdentity {
            id: path.clone(),
            kind: IdentityKind::Node,
        });
        for (group, children) in node_child_groups(node) {
            collect_nodes(identities, &format!("{path}/{group}"), children);
        }
    }
}

fn node_kind(node: &Node) -> &'static str {
    match node {
        Node::ViewInsets { .. } => "ViewInsets",
        Node::SafeAreaInset { .. } => "SafeAreaInset",
        Node::ScrollHeader { .. } => "ScrollHeader",
        Node::StatusBar { .. } => "StatusBar",
        Node::Direction { .. } => "Direction",
        Node::Appearance { .. } => "Appearance",
        Node::OnAppear { .. } => "OnAppear",
        Node::OnDisappear { .. } => "OnDisappear",
        Node::OnFocus { .. } => "OnFocus",
        Node::OnBlur { .. } => "OnBlur",
        Node::OnActive { .. } => "OnActive",
        Node::OnInactive { .. } => "OnInactive",
        Node::OnBackground { .. } => "OnBackground",
        Node::NavigationTitle(_) => "NavigationTitle",
        Node::Layout { kind, .. } => match kind {
            nexa_ir::LayoutKind::Column => "Column",
            nexa_ir::LayoutKind::Row => "Row",
            nexa_ir::LayoutKind::Stack => "Stack",
        },
        Node::ScrollView { .. } => "ScrollView",
        Node::Form { .. } => "Form",
        Node::FormSection { .. } => "FormSection",
        Node::Toolbar { .. } => "Toolbar",
        Node::Text { .. } => "Text",
        Node::ContentUnavailable { .. } => "ContentUnavailable",
        Node::Button { .. } => "Button",
        Node::TextInput { .. } => "TextInput",
        Node::Switch { .. } => "Switch",
        Node::Slider { .. } => "Slider",
        Node::ProgressBar { .. } => "ProgressBar",
        Node::ProgressRing { .. } => "ProgressRing",
        Node::SegmentedControl { .. } => "SegmentedControl",
        Node::Picker { .. } => "Picker",
        Node::PickerDate { .. } => "PickerDate",
        Node::Image { .. } => "Image",
        Node::SystemIcon { .. } => "SystemIcon",
        Node::FontIcon { .. } => "FontIcon",
        Node::Icon { .. } => "Icon",
        Node::LinearGradient { .. } => "LinearGradient",
        Node::Pressable { .. } => "Pressable",
        Node::NavigationStack { .. } => "NavigationStack",
        Node::NavigationSplitView { .. } => "NavigationSplitView",
        Node::NavigationLink { .. } => "NavigationLink",
        Node::Link { .. } => "Link",
        Node::Accessibility { .. } => "Accessibility",
        Node::KeyboardAware { .. } => "KeyboardAware",
        Node::BottomSheet { .. } => "BottomSheet",
        Node::Dialog { .. } => "Dialog",
        Node::ConfirmationDialog { .. } => "ConfirmationDialog",
        Node::RefreshControl { .. } => "RefreshControl",
        Node::AppBottomBar { .. } => "AppBottomBar",
        Node::PagePager { .. } => "PagePager",
        Node::ForEach { .. } => "ForEach",
        Node::FastList { .. } => "FastList",
        Node::If { .. } => "If",
        Node::When { .. } => "When",
        Node::Content => "Content",
        Node::Spacer { .. } => "Spacer",
        Node::Divider { .. } => "Divider",
        Node::Shape { .. } => "Shape",
        Node::ComponentCall { .. } => "ComponentCall",
        Node::NativeComponentCall { .. } => "NativeComponentCall",
    }
}

fn node_child_groups(node: &Node) -> Vec<(String, &[Node])> {
    match node {
        Node::Appearance { children, .. }
        | Node::Layout { children, .. }
        | Node::ScrollView { children, .. }
        | Node::Form { children, .. }
        | Node::FormSection { children, .. }
        | Node::Toolbar { children, .. }
        | Node::NavigationLink { children, .. }
        | Node::Link { children, .. }
        | Node::Accessibility { children, .. }
        | Node::BottomSheet { children, .. }
        | Node::Dialog { children, .. }
        | Node::ConfirmationDialog { children, .. }
        | Node::RefreshControl { children, .. } => vec![("body".to_owned(), children)],
        Node::KeyboardAware {
            children, toolbar, ..
        } => {
            let mut groups = vec![("body".to_owned(), children.as_slice())];
            if let Some(toolbar) = toolbar {
                groups.push(("toolbar".to_owned(), toolbar.as_slice()));
            }
            groups
        }
        Node::ViewInsets { child, .. } => {
            vec![("body".to_owned(), std::slice::from_ref(child.as_ref()))]
        }
        Node::SafeAreaInset {
            content, children, ..
        } => vec![
            ("safeAreaContent".to_owned(), content),
            ("body".to_owned(), children),
        ],
        Node::ScrollHeader {
            header, children, ..
        } => vec![("header".to_owned(), header), ("body".to_owned(), children)],
        Node::NavigationSplitView {
            sidebar, detail, ..
        } => vec![
            ("sidebar".to_owned(), sidebar),
            ("detail".to_owned(), detail),
        ],
        Node::Pressable {
            children,
            context_menu,
            ..
        } => {
            let mut groups: Vec<(String, &[Node])> = vec![("body".to_owned(), children.as_slice())];
            if !context_menu.is_empty() {
                groups.push(("contextMenu".to_owned(), context_menu.as_slice()));
            }
            groups
        }
        Node::FastList { plan } => {
            let mut groups = vec![("body".to_owned(), plan.children())];
            if let Some(nodes) = plan.sticky_header() {
                groups.push(("stickyHeader".to_owned(), nodes));
            }
            if let Some(nodes) = plan.section_header() {
                groups.push(("sectionHeader".to_owned(), nodes));
            }
            if let Some(nodes) = plan.swipe_actions() {
                groups.push(("swipeActions".to_owned(), nodes));
            }
            groups
        }
        Node::ForEach { children, .. } => vec![("body".to_owned(), children)],
        Node::If {
            then_body,
            else_body,
            ..
        } => {
            let mut groups = vec![("then".to_owned(), then_body.as_slice())];
            if let Some(nodes) = else_body {
                groups.push(("else".to_owned(), nodes.as_slice()));
            }
            groups
        }
        Node::When {
            cases, else_body, ..
        } => {
            let mut groups = cases
                .iter()
                .enumerate()
                .map(|(index, case)| (format!("case:{index}"), case.body.as_slice()))
                .collect::<Vec<_>>();
            if let Some(else_body) = else_body {
                groups.push(("else".to_owned(), else_body.as_slice()));
            }
            groups
        }
        Node::AppBottomBar {
            tabs, custom_bar, ..
        } => {
            let mut groups = tabs
                .iter()
                .map(|tab| (format!("tab:{}", tab.index), tab.children.as_slice()))
                .collect::<Vec<_>>();
            if let Some(custom_bar) = custom_bar {
                groups.push(("custom_bar".to_owned(), custom_bar.as_slice()));
            }
            groups
        }
        Node::PagePager { pages, .. } => pages
            .iter()
            .enumerate()
            .map(|(index, page)| (format!("page:{index}"), page.as_slice()))
            .collect(),
        Node::ComponentCall {
            children: Some(children),
            ..
        }
        | Node::NativeComponentCall {
            children: Some(children),
            ..
        } => vec![("content".to_owned(), children.as_slice())],
        _ => Vec::new(),
    }
}

fn escape_segment(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('/', "%2F")
        .replace(':', "%3A")
}
