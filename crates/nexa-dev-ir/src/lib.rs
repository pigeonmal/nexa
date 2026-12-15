//! Serializable development representation layered over Nexa's typed IR.
//!
//! Release backends continue to consume `nexa_ir::Module` directly. Dev IR
//! adds stable, deterministic identities for state and tree elements so a
//! connected native development renderer can replace the complete module and
//! preserve compatible values across later revisions.
//!
//! Dev IR is the explicit fallback for programs outside the portable
//! subset: generated dev hosts mount the portable root first, and only a
//! portable rejection (server not negotiating `program_delta_v1`, a
//! baseline rejection with nothing mounted, or a rebuild request) selects
//! this runtime, always with a visible reason. Because one blocked
//! construct routes the whole program to Dev IR, every legacy renderer /
//! evaluator branch stays reachable by mixed programs even for constructs
//! that lower portably on their own.
//!
//! Phase 8D Census v2 (verified against the current
//! `nexa-compiler/src/portable.rs` rejection sites and both native
//! portable decoders): portable lowering now additionally covers
//! sectioned FastList rendering (ABI 8 tag 13 in both decoders/renderers),
//! collection transforms `map`/`filter`/`flatMap`/`reduce` (inlined
//! closures), `keys()`/`values()` map forms, triples, and synchronous
//! throw/catch (ABI 9 opcodes 47–49) on top of the 8C coverage
//! (concat/interpolation, comparisons/arithmetic, custom components,
//! static and dynamic style fields, screen-local state/parameters,
//! lifecycle hooks incl. per-instance, count/collection FastList items,
//! `If`/`When` + scalar `SelectionScope`, Set/Map/range opcodes, async
//! non-Void helpers with `SpawnTask`/`CancelTask` handles, receiver-less
//! non-generic plugin `NativeCall` minting).
//!
//! None of that coverage retires a Dev IR renderer/evaluator branch: a
//! program containing any still-blocked construct routes whole-program
//! to Dev IR, so branches for covered constructs stay reachable through
//! mixed programs. What remains blocked portably (each keeps its Dev IR
//! piece alive): `sortedBy`/`groupedBy`; `first`/`last` and optional
//! indexing `?[i]` (no Optional VM value); standalone closure values;
//! async throwing functions, typed plugin-error catch arms, and throwing
//! plugin calls; screen return values and presentation config; class
//! construction (no heap object store); plugin manifest-ABI threading
//! (no ABI field in the manifest schema), generic plugin codecs, plugin
//! instance methods and `ComponentRef` handles; plugin adapter native
//! views (no host registry); FastList non-default options / swipe /
//! refresh, and row-action item/index host dispatch (native session
//! dispatch passes no arguments); non-literal dynamic style colors
//! beyond the StyleField-expr forms.
//! Removing any piece below is gated on the corresponding portable
//! rejection disappearing; `dev_ir_format_version` in the handshake is
//! additionally shared with portable clients and must stay.

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use nexa_ir::walk::IrFolder;
use nexa_ir::{
    Action, BackgroundTask, Component, DirectionConfig, EnumDecl, Expr, Function, Module, Node,
    Plugin, PluginAsset, Screen, State, StatusBarConfig, StructDecl, Widget, walk,
};
use serde::{Deserialize, Serialize};

pub const DEV_IR_FORMAT_VERSION: u16 = 99;

/// Template token for native DevRuntime schemas. Native hosts receive this
/// value from the same constant used to encode and validate Dev IR modules.
pub const DEV_IR_FORMAT_VERSION_TOKEN: &str = "__NEXA_DEV_IR_FORMAT_VERSION__";
pub const STABLE_IDENTITY_ID_TOKEN: &str = "__NEXA_STABLE_IDENTITY_ID__";
pub const STABLE_IDENTITY_KIND_TOKEN: &str = "__NEXA_STABLE_IDENTITY_KIND__";
pub const STABLE_IDENTITY_PATH_TOKEN: &str = "__NEXA_STABLE_IDENTITY_PATH__";
pub const STABLE_IDENTITY_ID_KEY: &str = "id";
pub const STABLE_IDENTITY_KIND_KEY: &str = "kind";
pub const STABLE_IDENTITY_PATH_KEY: &str = "path";
const FUNCTION_BODIES_TOKEN: &str = "__NEXA_FUNCTION_BODIES__";
const FUNCTION_BODIES_KEY: &str = "function_bodies";
const DECLARATION_SCHEMA_SWIFT_TOKEN: &str = "__NEXA_DEV_DECLARATION_SCHEMA_SWIFT__";
const DECLARATION_SCHEMA_KOTLIN_TOKEN: &str = "__NEXA_DEV_DECLARATION_SCHEMA_KOTLIN__";
const DECLARATION_VALUES_SWIFT_TOKEN: &str = "__NEXA_DEV_DECLARATION_VALUES_SWIFT__";
const DECLARATION_VALUES_KOTLIN_TOKEN: &str = "__NEXA_DEV_DECLARATION_VALUES_KOTLIN__";
const MODULE_UPDATE_SCHEMA_SWIFT_TOKEN: &str = "__NEXA_DEV_MODULE_UPDATE_SCHEMA_SWIFT__";
const MODULE_UPDATE_SCHEMA_KOTLIN_TOKEN: &str = "__NEXA_DEV_MODULE_UPDATE_SCHEMA_KOTLIN__";
const MODULE_UPDATE_VALUES_SWIFT_TOKEN: &str = "__NEXA_DEV_MODULE_UPDATE_VALUES_SWIFT__";
const MODULE_UPDATE_VALUES_KOTLIN_TOKEN: &str = "__NEXA_DEV_MODULE_UPDATE_VALUES_KOTLIN__";
const VALUE_SCHEMA_SWIFT_TOKEN: &str = "__NEXA_DEV_VALUE_SCHEMA_SWIFT__";
const VALUE_SCHEMA_KOTLIN_TOKEN: &str = "__NEXA_DEV_VALUE_SCHEMA_KOTLIN__";
const IDENTITY_SCHEMA_SWIFT_TOKEN: &str = "__NEXA_DEV_IDENTITY_SCHEMA_SWIFT__";
const IDENTITY_SCHEMA_KOTLIN_TOKEN: &str = "__NEXA_DEV_IDENTITY_SCHEMA_KOTLIN__";

/// Injects the canonical Dev IR format version into a native runtime template.
pub fn render_dev_ir_format_version(source: &str) -> String {
    source
        .replace(
            DEV_IR_FORMAT_VERSION_TOKEN,
            &DEV_IR_FORMAT_VERSION.to_string(),
        )
        .replace(FUNCTION_BODIES_TOKEN, FUNCTION_BODIES_KEY)
        .replace(
            DECLARATION_SCHEMA_SWIFT_TOKEN,
            &render_swift_declaration_schema(),
        )
        .replace(
            DECLARATION_SCHEMA_KOTLIN_TOKEN,
            &render_kotlin_declaration_schema(),
        )
        .replace(
            DECLARATION_VALUES_SWIFT_TOKEN,
            &render_swift_declaration_values(),
        )
        .replace(
            DECLARATION_VALUES_KOTLIN_TOKEN,
            &render_kotlin_declaration_values(),
        )
        .replace(
            MODULE_UPDATE_SCHEMA_SWIFT_TOKEN,
            &render_swift_module_update_schema(),
        )
        .replace(
            MODULE_UPDATE_SCHEMA_KOTLIN_TOKEN,
            &render_kotlin_module_update_schema(),
        )
        .replace(
            MODULE_UPDATE_VALUES_SWIFT_TOKEN,
            &render_swift_module_update_values(),
        )
        .replace(
            MODULE_UPDATE_VALUES_KOTLIN_TOKEN,
            &render_kotlin_module_update_values(),
        )
        .replace(VALUE_SCHEMA_SWIFT_TOKEN, &render_swift_value_schema())
        .replace(VALUE_SCHEMA_KOTLIN_TOKEN, &render_kotlin_value_schema())
        .replace(IDENTITY_SCHEMA_SWIFT_TOKEN, &render_swift_identity_schema())
        .replace(
            IDENTITY_SCHEMA_KOTLIN_TOKEN,
            &render_kotlin_identity_schema(),
        )
}

/// Native immutable representation of values decoded from Dev IR. Keep this
/// schema generated from Rust so declaration payloads and evaluator operands
/// use the same cross-platform value forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DevValueKind {
    Null,
    Boolean,
    Signed,
    Unsigned,
    Floating,
    String,
    Array,
    Object,
}

impl DevValueKind {
    const ALL: &'static [Self] = &[
        Self::Null,
        Self::Boolean,
        Self::Signed,
        Self::Unsigned,
        Self::Floating,
        Self::String,
        Self::Array,
        Self::Object,
    ];

    const fn swift_case(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Null => ("null", None),
            Self::Boolean => ("boolean", Some("Bool")),
            Self::Signed => ("signed", Some("Int64")),
            Self::Unsigned => ("unsigned", Some("UInt64")),
            Self::Floating => ("floating", Some("Double")),
            Self::String => ("string", Some("String")),
            Self::Array => ("array", Some("[NexaDevValue]")),
            Self::Object => ("object", Some("[String: NexaDevValue]")),
        }
    }

    const fn kotlin_case(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Null => ("Null", None),
            Self::Boolean => ("BooleanValue", Some("val value: Boolean")),
            Self::Signed => ("IntegerValue", Some("val value: Long")),
            Self::Unsigned => ("UnsignedValue", Some("val value: ULong")),
            Self::Floating => ("DecimalValue", Some("val value: Double")),
            Self::String => ("StringValue", Some("val value: String")),
            Self::Array => ("ArrayValue", Some("val values: List<NexaDevValue>")),
            Self::Object => ("ObjectValue", Some("val values: Map<String, NexaDevValue>")),
        }
    }
}

fn render_swift_value_schema() -> String {
    use std::fmt::Write as _;

    let mut output = String::from("indirect enum NexaDevValue: Sendable {\n");
    for kind in DevValueKind::ALL {
        let (name, payload) = kind.swift_case();
        match payload {
            Some(payload) => {
                let _ = writeln!(output, "    case {name}({payload})");
            }
            None => {
                let _ = writeln!(output, "    case {name}");
            }
        }
    }
    output.push_str("}\n");
    output
}

fn render_kotlin_value_schema() -> String {
    use std::fmt::Write as _;

    let mut output = String::from("internal sealed interface NexaDevValue {\n");
    for kind in DevValueKind::ALL {
        let (name, payload) = kind.kotlin_case();
        match payload {
            Some(payload) => {
                let _ = writeln!(output, "    data class {name}({payload}) : NexaDevValue");
            }
            None => {
                let _ = writeln!(output, "    data object {name} : NexaDevValue");
            }
        }
    }
    output.push_str("}\n");
    output
}

fn render_swift_identity_schema() -> String {
    let mut output = String::from("enum NexaDevIdentityKind: String {\n");
    for kind in IdentityKind::ALL {
        output.push_str(&format!(
            "    case {} = \"{}\"\n",
            kind.swift_name(),
            kind.wire_name(),
        ));
    }
    output.push_str(
        r#"}

struct NexaDevStableIdentity {
    let id: String
    let kind: NexaDevIdentityKind
    let path: [String]?

    var wireValue: NexaDevValue {
        var fields: [String: NexaDevValue] = ["id": .string(id), "kind": .string(kind.rawValue)]
        if let path { fields["path"] = .array(path.map(NexaDevValue.string)) }
        return .object(fields)
    }

    static func decode(_ value: NexaDevValue) -> Self? {
        guard let fields = value.objectValue,
              let id = fields["id"]?.stringValue, !id.isEmpty,
              let kind = fields["kind"]?.stringValue.flatMap(NexaDevIdentityKind.init(rawValue:))
        else { return nil }
        let path: [String]?
        if let rawPath = fields["path"] {
            guard let values = rawPath.arrayValue else { return nil }
            let strings = values.compactMap(\.stringValue)
            guard strings.count == values.count, strings.count >= 2 else { return nil }
            path = strings
        } else {
            path = nil
        }
        guard (kind == .node) == (path != nil) else { return nil }
        return Self(id: id, kind: kind, path: path)
    }
}
"#,
    );
    output
}

fn render_kotlin_identity_schema() -> String {
    use std::fmt::Write as _;

    let mut output =
        String::from("internal enum class NexaDevIdentityKind(val wireValue: String) {\n");
    for kind in IdentityKind::ALL {
        let _ = writeln!(
            output,
            "    {}(\"{}\"),",
            kind.kotlin_name(),
            kind.wire_name()
        );
    }
    output.push_str(
        r#"}

internal data class NexaDevStableIdentity(
    val id: String,
    val kind: NexaDevIdentityKind,
    val path: List<String>?,
) {
    val wireValue: NexaDevValue
        get() = NexaDevValue.ObjectValue(buildMap {
            put("id", NexaDevValue.StringValue(id))
            put("kind", NexaDevValue.StringValue(kind.wireValue))
            path?.let { values -> put("path", NexaDevValue.ArrayValue(values.map(NexaDevValue::StringValue))) }
        })

    companion object {
        fun decode(value: NexaDevValue): NexaDevStableIdentity? {
            val fields = value.objectValue ?: return null
            val id = fields["id"]?.stringValue?.takeIf(String::isNotEmpty) ?: return null
            val kindName = fields["kind"]?.stringValue ?: return null
            val kind = NexaDevIdentityKind.values().firstOrNull { it.wireValue == kindName } ?: return null
            val path = when (val rawPath = fields["path"]) {
                null -> null
                is NexaDevValue.ArrayValue -> rawPath.values.map { it.stringValue ?: return null }
                else -> return null
            }
            if ((kind == NexaDevIdentityKind.Node) != (path != null) || (path != null && path.size < 2)) return null
            return NexaDevStableIdentity(id, kind, path)
        }
    }
}
"#,
    );
    output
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

#[derive(Clone, Debug, Default)]
pub struct DevModuleChangeHint {
    pub unchanged_function_indices: Vec<usize>,
    pub unchanged_screen_indices: Vec<usize>,
}

/// A set of typed declaration, module, and resource updates to a development
/// program. The native runtime applies these only when it already has
/// `base_revision`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevDelta {
    pub protocol_version: u16,
    pub base_revision: String,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replacements: Vec<DevDeclarationReplacement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removals: Vec<DevDeclarationId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orderings: Vec<DevDeclarationOrdering>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module_updates: Vec<DevModuleUpdate>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub function_bodies: BTreeMap<String, DevFunctionBody>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resource_replacements: Vec<DevResourceReplacement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resource_removals: Vec<DevResourceId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identities: Option<Arc<[StableIdentity]>>,
}

/// Stable identity for one top-level declaration or the app's rendered body.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DevDeclarationId {
    pub kind: DevDeclarationKind,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevDeclarationKind {
    AppBody,
    Plugin,
    PluginAsset,
    Enum,
    Struct,
    Function,
    BackgroundTask,
    State,
    Global,
    Screen,
    Widget,
    Component,
}

impl DevDeclarationKind {
    pub const ALL: &'static [Self] = &[
        Self::AppBody,
        Self::Plugin,
        Self::PluginAsset,
        Self::Enum,
        Self::Struct,
        Self::Function,
        Self::BackgroundTask,
        Self::State,
        Self::Global,
        Self::Screen,
        Self::Widget,
        Self::Component,
    ];

    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::AppBody => "app_body",
            Self::Plugin => "plugin",
            Self::PluginAsset => "plugin_asset",
            Self::Enum => "enum",
            Self::Struct => "struct",
            Self::Function => "function",
            Self::BackgroundTask => "background_task",
            Self::State => "state",
            Self::Global => "global",
            Self::Screen => "screen",
            Self::Widget => "widget",
            Self::Component => "component",
        }
    }

    pub const fn swift_name(self) -> &'static str {
        match self {
            Self::AppBody => "appBody",
            Self::Plugin => "plugin",
            Self::PluginAsset => "pluginAsset",
            Self::Enum => "enumeration",
            Self::Struct => "structure",
            Self::Function => "function",
            Self::BackgroundTask => "backgroundTask",
            Self::State => "state",
            Self::Global => "global",
            Self::Screen => "screen",
            Self::Widget => "widget",
            Self::Component => "component",
        }
    }

    pub const fn kotlin_name(self) -> &'static str {
        match self {
            Self::AppBody => "AppBody",
            Self::Plugin => "Plugin",
            Self::PluginAsset => "PluginAsset",
            Self::Enum => "Enum",
            Self::Struct => "Struct",
            Self::Function => "Function",
            Self::BackgroundTask => "BackgroundTask",
            Self::State => "State",
            Self::Global => "Global",
            Self::Screen => "Screen",
            Self::Widget => "Widget",
            Self::Component => "Component",
        }
    }

    pub const fn collection_identity(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::AppBody => None,
            Self::Plugin => Some(("plugins", "namespace")),
            Self::PluginAsset => Some(("plugin_assets", "root")),
            Self::Enum => Some(("enums", "name")),
            Self::Struct => Some(("structs", "name")),
            Self::Function => Some(("functions", "name")),
            Self::BackgroundTask => Some(("background_tasks", "name")),
            Self::State => Some(("states", "name")),
            Self::Global => Some(("globals", "name")),
            Self::Screen => Some(("screens", "name")),
            Self::Widget => Some(("widgets", "name")),
            Self::Component => Some(("components", "name")),
        }
    }
}

/// Emit the native stable declaration identity enum from the Dev IR source of
/// truth. Collection names and identity fields stay synchronized with Rust
/// delta application.
fn render_swift_declaration_schema() -> String {
    use std::fmt::Write as _;

    let mut output =
        String::from("enum NexaDevDeclarationKind: String, Hashable, CaseIterable {\n");
    for kind in DevDeclarationKind::ALL {
        let _ = writeln!(
            output,
            "    case {} = \"{}\"",
            kind.swift_name(),
            kind.wire_name(),
        );
    }
    output.push_str(
        "\n    var collection: (key: String, identity: String)? {\n        switch self {\n",
    );
    for kind in DevDeclarationKind::ALL {
        let value = kind.collection_identity().map_or_else(
            || "nil".to_owned(),
            |(collection, identity)| format!("(\"{collection}\", \"{identity}\")"),
        );
        let _ = writeln!(
            output,
            "        case .{}: return {}",
            kind.swift_name(),
            value,
        );
    }
    output.push_str("        }\n    }\n}\n");
    output
}

/// Emit the native stable declaration identity enum from the Dev IR source of
/// truth. Collection names and identity fields stay synchronized with Rust
/// delta application.
fn render_kotlin_declaration_schema() -> String {
    use std::fmt::Write as _;

    let mut output = String::from(
        "internal enum class NexaDevDeclarationKind(val wireValue: String, val collection: String? = null, val identityField: String? = null) {\n",
    );
    for kind in DevDeclarationKind::ALL {
        let parameters = kind.collection_identity().map_or_else(
            || format!("\"{}\"", kind.wire_name()),
            |(collection, identity)| {
                format!("\"{}\", \"{collection}\", \"{identity}\"", kind.wire_name())
            },
        );
        let _ = writeln!(output, "    {}({parameters}),", kind.kotlin_name());
    }
    output.push_str("}\n");
    output
}

/// Emit native typed declaration records. App bodies decode into tagged node
/// records; other declarations retain immutable typed field values.
fn render_swift_declaration_values() -> String {
    use std::fmt::Write as _;

    let mut output = String::from("enum NexaDevDeclaration {\n");
    for kind in DevDeclarationKind::ALL {
        let payload = if *kind == DevDeclarationKind::AppBody {
            "[NexaDevNodeRecord]"
        } else {
            "[String: NexaDevValue]"
        };
        let _ = writeln!(output, "    case {}({payload})", kind.swift_name());
    }
    output.push_str("\n    var kind: NexaDevDeclarationKind {\n        switch self {\n");
    for kind in DevDeclarationKind::ALL {
        let _ = writeln!(
            output,
            "        case .{}: .{}",
            kind.swift_name(),
            kind.swift_name(),
        );
    }
    output
        .push_str("        }\n    }\n\n    var wireValue: NexaDevValue {\n        switch self {\n");
    for kind in DevDeclarationKind::ALL {
        let value = if *kind == DevDeclarationKind::AppBody {
            "NexaDevValue.array(value.map(\\.wireValue))"
        } else {
            "NexaDevValue.object(value)"
        };
        let _ = writeln!(
            output,
            "        case let .{}(value): {value}",
            kind.swift_name(),
        );
    }
    output.push_str(
        "        }\n    }\n\n    static func decode(kind: NexaDevDeclarationKind, value: NexaDevValue) -> Self? {\n        switch kind {\n",
    );
    for kind in DevDeclarationKind::ALL {
        if *kind == DevDeclarationKind::AppBody {
            output.push_str(
                "        case .appBody:\n            guard case let .array(values) = value else { return nil }\n            let nodes = values.compactMap(NexaDevNodeRecord.decode)\n            guard nodes.count == values.count else { return nil }\n            return .appBody(nodes)\n",
            );
            continue;
        }
        let (payload, pattern) = if *kind == DevDeclarationKind::AppBody {
            ("nodes", "array")
        } else {
            ("record", "object")
        };
        let _ = writeln!(
            output,
            "        case .{}:\n            guard case let .{pattern}({payload}) = value else {{ return nil }}\n            return .{}({payload})",
            kind.swift_name(),
            kind.swift_name(),
        );
    }
    output.push_str("        }\n    }\n}\n");
    output
}

/// Emit native typed declaration records. App bodies decode into tagged node
/// records; named declarations retain immutable typed field values.
fn render_kotlin_declaration_values() -> String {
    use std::fmt::Write as _;

    let mut output = String::from(
        "internal sealed interface NexaDevDeclaration {\n    val kind: NexaDevDeclarationKind\n    val wireValue: NexaDevValue\n\n",
    );
    for kind in DevDeclarationKind::ALL {
        let class_name = kind.kotlin_name();
        let (payload, type_name) = if *kind == DevDeclarationKind::AppBody {
            ("nodes", "List<NexaDevNodeRecord>")
        } else {
            ("record", "Map<String, NexaDevValue>")
        };
        let wire_value = if *kind == DevDeclarationKind::AppBody {
            format!("NexaDevValue.ArrayValue({payload}.map {{ it.wireValue }})")
        } else {
            format!("NexaDevValue.ObjectValue({payload})")
        };
        let _ = writeln!(
            output,
            "    data class {class_name}(val {payload}: {type_name}) : NexaDevDeclaration {{\n        override val kind = NexaDevDeclarationKind.{class_name}\n        override val wireValue: NexaDevValue get() = {wire_value}\n    }}"
        );
    }
    output.push_str("\n    companion object {\n        fun decode(kind: NexaDevDeclarationKind, value: NexaDevValue): NexaDevDeclaration = when (kind) {\n");
    for kind in DevDeclarationKind::ALL {
        let class_name = kind.kotlin_name();
        let (_payload, type_name) = if *kind == DevDeclarationKind::AppBody {
            ("nodes", "ArrayValue")
        } else {
            ("record", "ObjectValue")
        };
        if *kind == DevDeclarationKind::AppBody {
            let _ = writeln!(
                output,
                "            NexaDevDeclarationKind.{class_name} -> {{\n                val typed = value as? NexaDevValue.{type_name} ?: error(\"Invalid {} declaration\")\n                {class_name}(typed.values.map {{ NexaDevTaggedRecord.node(it) }})\n            }}",
                kind.wire_name(),
            );
        } else {
            let _ = writeln!(
                output,
                "            NexaDevDeclarationKind.{class_name} -> {{\n                val typed = value as? NexaDevValue.{type_name} ?: error(\"Invalid {} declaration\")\n                {class_name}(typed.values)\n            }}",
                kind.wire_name(),
            );
        }
    }
    output.push_str("        }\n    }\n}\n");
    output
}

fn render_swift_module_update_schema() -> String {
    use std::fmt::Write as _;

    let mut output = String::from("enum NexaDevModuleUpdateKind: String, Hashable {\n");
    for kind in DevModuleUpdateKind::ALL {
        let _ = writeln!(
            output,
            "    case {} = \"{}\"",
            kind.swift_name(),
            kind.wire_name(),
        );
    }
    output.push_str("}\n");
    output
}

fn render_kotlin_module_update_schema() -> String {
    use std::fmt::Write as _;

    let mut output =
        String::from("internal enum class NexaDevModuleUpdateKind(val wireValue: String) {\n");
    for kind in DevModuleUpdateKind::ALL {
        let _ = writeln!(
            output,
            "    {}(\"{}\"),",
            kind.kotlin_name(),
            kind.wire_name(),
        );
    }
    output.push_str("}\n");
    output
}

fn render_swift_module_update_values() -> String {
    use std::fmt::Write as _;

    let mut output = String::from("enum NexaDevModuleUpdate {\n");
    for kind in DevModuleUpdateKind::ALL {
        let value_type = match kind.value_kind() {
            "string" => "String",
            "bool" => "Bool",
            "record_or_null" | "actions_or_null" => "NexaDevValue?",
            _ => unreachable!("DevModuleUpdateKind must declare its native payload"),
        };
        let _ = writeln!(output, "    case {}({value_type})", kind.swift_name());
    }
    output.push_str("\n    var kind: NexaDevModuleUpdateKind {\n        switch self {\n");
    for kind in DevModuleUpdateKind::ALL {
        let _ = writeln!(
            output,
            "        case .{}: .{}",
            kind.swift_name(),
            kind.swift_name(),
        );
    }
    output
        .push_str("        }\n    }\n\n    var wireValue: NexaDevValue {\n        switch self {\n");
    for kind in DevModuleUpdateKind::ALL {
        let value = match kind.value_kind() {
            "string" => "NexaDevValue.string(value)".to_owned(),
            "bool" => "NexaDevValue.boolean(value)".to_owned(),
            "record_or_null" | "actions_or_null" => "value ?? .null".to_owned(),
            _ => unreachable!("DevModuleUpdateKind must declare its native payload"),
        };
        let _ = writeln!(
            output,
            "        case let .{}(value): {value}",
            kind.swift_name(),
        );
    }
    output.push_str("        }\n    }\n\n    static func decode(kind: NexaDevModuleUpdateKind, value: NexaDevValue) -> Self? {\n        switch kind {\n");
    for kind in DevModuleUpdateKind::ALL {
        let payload = match kind.value_kind() {
            "string" => format!(
                "guard case let .string(typed) = value else {{ return nil }}\n            return .{}(typed)",
                kind.swift_name()
            ),
            "bool" => format!(
                "guard case let .boolean(typed) = value else {{ return nil }}\n            return .{}(typed)",
                kind.swift_name()
            ),
            "record_or_null" => format!(
                "if case .null = value {{ return .{}(nil) }}\n            guard case .object = value else {{ return nil }}\n            return .{}(value)",
                kind.swift_name(),
                kind.swift_name()
            ),
            "actions_or_null" => format!(
                "if case .null = value {{ return .{}(nil) }}\n            guard case .array = value else {{ return nil }}\n            return .{}(value)",
                kind.swift_name(),
                kind.swift_name()
            ),
            _ => unreachable!("DevModuleUpdateKind must declare its native payload"),
        };
        let _ = writeln!(
            output,
            "        case .{}:\n            {payload}",
            kind.swift_name(),
        );
    }
    output.push_str("        }\n    }\n}\n");
    output
}

fn render_kotlin_module_update_values() -> String {
    use std::fmt::Write as _;

    let mut output = String::from(
        "internal sealed interface NexaDevModuleUpdate {\n    val kind: NexaDevModuleUpdateKind\n    val wireValue: NexaDevValue\n\n",
    );
    for kind in DevModuleUpdateKind::ALL {
        let (payload_name, value_type) = match kind.value_kind() {
            "string" => ("value", "String"),
            "bool" => ("value", "Boolean"),
            "record_or_null" | "actions_or_null" => ("value", "NexaDevValue?"),
            _ => unreachable!("DevModuleUpdateKind must declare its native payload"),
        };
        let wire_value = match kind.value_kind() {
            "string" => "NexaDevValue.StringValue(value)",
            "bool" => "NexaDevValue.BooleanValue(value)",
            "record_or_null" | "actions_or_null" => "value ?: NexaDevValue.Null",
            _ => unreachable!("DevModuleUpdateKind must declare its native payload"),
        };
        let class_name = kind.kotlin_name();
        let _ = writeln!(
            output,
            "    data class {class_name}(val {payload_name}: {value_type}) : NexaDevModuleUpdate {{\n        override val kind = NexaDevModuleUpdateKind.{class_name}\n        override val wireValue: NexaDevValue get() = {wire_value}\n    }}"
        );
    }
    output.push_str("\n    companion object {\n        fun decode(kind: NexaDevModuleUpdateKind, value: NexaDevValue): NexaDevModuleUpdate = when (kind) {\n");
    for kind in DevModuleUpdateKind::ALL {
        let class_name = kind.kotlin_name();
        let expression = match kind.value_kind() {
            "string" => format!(
                "(value as? NexaDevValue.StringValue)?.value ?: error(\"Invalid {} update\")",
                kind.wire_name()
            ),
            "bool" => format!(
                "(value as? NexaDevValue.BooleanValue)?.value ?: error(\"Invalid {} update\")",
                kind.wire_name()
            ),
            "record_or_null" => format!(
                "when (value) {{ NexaDevValue.Null -> null; is NexaDevValue.ObjectValue -> value; else -> error(\"Invalid {} update\") }}",
                kind.wire_name()
            ),
            "actions_or_null" => format!(
                "when (value) {{ NexaDevValue.Null -> null; is NexaDevValue.ArrayValue -> value; else -> error(\"Invalid {} update\") }}",
                kind.wire_name()
            ),
            _ => unreachable!("DevModuleUpdateKind must declare its native payload"),
        };
        let _ = writeln!(
            output,
            "            NexaDevModuleUpdateKind.{class_name} -> {class_name}({expression})"
        );
    }
    output.push_str("        }\n    }\n}\n");
    output
}

/// A typed replacement keyed by the declaration's stable identity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevDeclarationReplacement {
    pub id: DevDeclarationId,
    pub declaration: DevDeclaration,
}

// One instance per published declaration replacement (per source edit), not
// per frame, so inline payloads cost no hot-path working set; boxing every
// variant would add an allocation per declaration for no measured gain.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DevDeclaration {
    AppBody(Vec<Node>),
    Plugin(Plugin),
    PluginAsset(PluginAsset),
    Enum(EnumDecl),
    Struct(StructDecl),
    Function(Function),
    BackgroundTask(BackgroundTask),
    State(State),
    Global(State),
    Screen(Screen),
    Widget(Widget),
    Component(Component),
}

/// Reorders one declaration collection after replacements and removals.
/// Names are unique within each collection and are stable declaration IDs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevDeclarationOrdering {
    pub kind: DevDeclarationKind,
    pub names: Vec<String>,
}

/// Typed updates to module fields that are not declarations.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DevModuleUpdate {
    AppName(String),
    StatusBar(Option<StatusBarConfig>),
    Direction(Option<DirectionConfig>),
    OnAppear(Option<Vec<Action>>),
    OnAppearAsync(bool),
    OnDisappear(Option<Vec<Action>>),
    OnActive(Option<Vec<Action>>),
    OnInactive(Option<Vec<Action>>),
    OnBackground(Option<Vec<Action>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevModuleUpdateKind {
    AppName,
    StatusBar,
    Direction,
    OnAppear,
    OnAppearAsync,
    OnDisappear,
    OnActive,
    OnInactive,
    OnBackground,
}

impl DevModuleUpdateKind {
    pub const ALL: &'static [Self] = &[
        Self::AppName,
        Self::StatusBar,
        Self::Direction,
        Self::OnAppear,
        Self::OnAppearAsync,
        Self::OnDisappear,
        Self::OnActive,
        Self::OnInactive,
        Self::OnBackground,
    ];

    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::AppName => "app_name",
            Self::StatusBar => "status_bar",
            Self::Direction => "direction",
            Self::OnAppear => "on_appear",
            Self::OnAppearAsync => "on_appear_async",
            Self::OnDisappear => "on_disappear",
            Self::OnActive => "on_active",
            Self::OnInactive => "on_inactive",
            Self::OnBackground => "on_background",
        }
    }

    pub const fn swift_name(self) -> &'static str {
        match self {
            Self::AppName => "appName",
            Self::StatusBar => "statusBar",
            Self::Direction => "direction",
            Self::OnAppear => "onAppear",
            Self::OnAppearAsync => "onAppearAsync",
            Self::OnDisappear => "onDisappear",
            Self::OnActive => "onActive",
            Self::OnInactive => "onInactive",
            Self::OnBackground => "onBackground",
        }
    }

    pub const fn kotlin_name(self) -> &'static str {
        match self {
            Self::AppName => "AppName",
            Self::StatusBar => "StatusBar",
            Self::Direction => "Direction",
            Self::OnAppear => "OnAppear",
            Self::OnAppearAsync => "OnAppearAsync",
            Self::OnDisappear => "OnDisappear",
            Self::OnActive => "OnActive",
            Self::OnInactive => "OnInactive",
            Self::OnBackground => "OnBackground",
        }
    }

    const fn value_kind(self) -> &'static str {
        match self {
            Self::AppName => "string",
            Self::OnAppearAsync => "bool",
            Self::StatusBar | Self::Direction => "record_or_null",
            Self::OnAppear
            | Self::OnDisappear
            | Self::OnActive
            | Self::OnInactive
            | Self::OnBackground => "actions_or_null",
        }
    }
}

/// A replacement for the executable code of an unchanged function declaration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevFunctionBody {
    pub body: Expr,
    pub body_actions: Option<Vec<Action>>,
}

/// Resource identity shared by localization entries and native font assets.
/// Translation keys use `namespace` for the locale; font assets use an empty
/// namespace and store the stable family name in `name`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DevResourceId {
    pub kind: DevResourceKind,
    pub namespace: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevResourceKind {
    Translation,
    FontAsset,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevResourceReplacement {
    pub id: DevResourceId,
    pub value: DevResourceValue,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DevResourceValue {
    Translation(serde_json::Value),
    FontAsset(Vec<u8>),
}

/// Compare typed values first and serialize only the changed declarations.
pub fn diff(previous: &DevProgram, next: &DevProgram) -> Option<DevDelta> {
    if previous.protocol_version != next.protocol_version
        || next.protocol_version != DEV_IR_FORMAT_VERSION
        || previous.revision == next.revision
    {
        return None;
    }

    let mut replacements = Vec::new();
    let mut removals = Vec::new();
    let mut orderings = Vec::new();
    let mut module_updates = Vec::new();

    diff_named_declarations(
        &previous.module.plugins,
        &next.module.plugins,
        DevDeclarationKind::Plugin,
        |value| value.namespace.clone(),
        DevDeclaration::Plugin,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    diff_named_declarations(
        &previous.module.plugin_assets,
        &next.module.plugin_assets,
        DevDeclarationKind::PluginAsset,
        |value| value.root.clone(),
        DevDeclaration::PluginAsset,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    diff_named_declarations(
        &previous.module.enums,
        &next.module.enums,
        DevDeclarationKind::Enum,
        |value| value.name.clone(),
        DevDeclaration::Enum,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    diff_named_declarations(
        &previous.module.structs,
        &next.module.structs,
        DevDeclarationKind::Struct,
        |value| value.name.clone(),
        DevDeclaration::Struct,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    let unchanged_function_indices = next
        .change_hint
        .as_ref()
        .map_or(&[][..], |hint| hint.unchanged_function_indices.as_slice());
    let unchanged_screen_indices = next
        .change_hint
        .as_ref()
        .map_or(&[][..], |hint| hint.unchanged_screen_indices.as_slice());
    let function_bodies = match diff_function_bodies(
        &previous.module.functions,
        &next.module.functions,
        unchanged_function_indices,
    ) {
        Some(changes) => changes,
        None => {
            diff_named_declarations_with_hint(
                &previous.module.functions,
                &next.module.functions,
                DevDeclarationKind::Function,
                |value| value.name.clone(),
                DevDeclaration::Function,
                &mut replacements,
                &mut removals,
                &mut orderings,
                unchanged_function_indices,
            )?;
            BTreeMap::new()
        }
    };
    diff_named_declarations(
        &previous.module.background_tasks,
        &next.module.background_tasks,
        DevDeclarationKind::BackgroundTask,
        |value| value.name.clone(),
        DevDeclaration::BackgroundTask,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    diff_named_declarations(
        &previous.module.states,
        &next.module.states,
        DevDeclarationKind::State,
        |value| value.name.clone(),
        DevDeclaration::State,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    diff_named_declarations(
        &previous.module.globals,
        &next.module.globals,
        DevDeclarationKind::Global,
        |value| value.name.clone(),
        DevDeclaration::Global,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    diff_named_declarations_with_hint(
        &previous.module.screens,
        &next.module.screens,
        DevDeclarationKind::Screen,
        |value| value.name.clone(),
        DevDeclaration::Screen,
        &mut replacements,
        &mut removals,
        &mut orderings,
        unchanged_screen_indices,
    )?;
    diff_named_declarations(
        &previous.module.widgets,
        &next.module.widgets,
        DevDeclarationKind::Widget,
        |value| value.name.clone(),
        DevDeclaration::Widget,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    diff_named_declarations(
        &previous.module.components,
        &next.module.components,
        DevDeclarationKind::Component,
        |value| value.name.clone(),
        DevDeclaration::Component,
        &mut replacements,
        &mut removals,
        &mut orderings,
    )?;
    if previous.module.body != next.module.body {
        replacements.push(DevDeclarationReplacement {
            id: DevDeclarationId {
                kind: DevDeclarationKind::AppBody,
                name: "app".to_owned(),
            },
            declaration: DevDeclaration::AppBody(next.module.body.clone()),
        });
    }
    if previous.module.app_name != next.module.app_name {
        module_updates.push(DevModuleUpdate::AppName(next.module.app_name.clone()));
    }
    if previous.module.status_bar != next.module.status_bar {
        module_updates.push(DevModuleUpdate::StatusBar(next.module.status_bar));
    }
    if previous.module.direction != next.module.direction {
        module_updates.push(DevModuleUpdate::Direction(next.module.direction));
    }
    if previous.module.on_appear != next.module.on_appear {
        module_updates.push(DevModuleUpdate::OnAppear(next.module.on_appear.clone()));
    }
    if previous.module.on_appear_async != next.module.on_appear_async {
        module_updates.push(DevModuleUpdate::OnAppearAsync(next.module.on_appear_async));
    }
    if previous.module.on_disappear != next.module.on_disappear {
        module_updates.push(DevModuleUpdate::OnDisappear(
            next.module.on_disappear.clone(),
        ));
    }
    if previous.module.on_active != next.module.on_active {
        module_updates.push(DevModuleUpdate::OnActive(next.module.on_active.clone()));
    }
    if previous.module.on_inactive != next.module.on_inactive {
        module_updates.push(DevModuleUpdate::OnInactive(next.module.on_inactive.clone()));
    }
    if previous.module.on_background != next.module.on_background {
        module_updates.push(DevModuleUpdate::OnBackground(
            next.module.on_background.clone(),
        ));
    }

    let (resource_replacements, resource_removals) = diff_resources(previous, next);

    Some(DevDelta {
        protocol_version: next.protocol_version,
        base_revision: previous.revision.clone(),
        revision: next.revision.clone(),
        replacements,
        removals,
        orderings,
        module_updates,
        function_bodies,
        resource_replacements,
        resource_removals,
        identities: (!Arc::ptr_eq(&previous.identities, &next.identities)
            && previous.identities != next.identities)
            .then(|| Arc::clone(&next.identities)),
    })
}

fn diff_resources(
    previous: &DevProgram,
    next: &DevProgram,
) -> (Vec<DevResourceReplacement>, Vec<DevResourceId>) {
    // Compare in place and clone only changed values. Iterating the BTreeMaps
    // preserves the previous (kind, namespace, name) ordering of both lists:
    // translations by locale then key, then font assets by family.
    let mut replacements = Vec::new();
    for (locale, entries) in &next.translations {
        for (key, value) in entries {
            let unchanged = previous
                .translations
                .get(locale)
                .and_then(|previous_entries| previous_entries.get(key))
                == Some(value);
            if !unchanged {
                replacements.push(DevResourceReplacement {
                    id: DevResourceId {
                        kind: DevResourceKind::Translation,
                        namespace: locale.clone(),
                        name: key.clone(),
                    },
                    value: DevResourceValue::Translation(value.clone()),
                });
            }
        }
    }
    for (family, bytes) in &next.font_assets {
        if previous.font_assets.get(family) != Some(bytes) {
            replacements.push(DevResourceReplacement {
                id: DevResourceId {
                    kind: DevResourceKind::FontAsset,
                    namespace: String::new(),
                    name: family.clone(),
                },
                value: DevResourceValue::FontAsset(bytes.clone()),
            });
        }
    }

    let mut removals = Vec::new();
    for (locale, entries) in &previous.translations {
        for key in entries.keys() {
            let retained = next
                .translations
                .get(locale)
                .is_some_and(|next_entries| next_entries.contains_key(key));
            if !retained {
                removals.push(DevResourceId {
                    kind: DevResourceKind::Translation,
                    namespace: locale.clone(),
                    name: key.clone(),
                });
            }
        }
    }
    for family in previous.font_assets.keys() {
        if !next.font_assets.contains_key(family) {
            removals.push(DevResourceId {
                kind: DevResourceKind::FontAsset,
                namespace: String::new(),
                name: family.clone(),
            });
        }
    }
    (replacements, removals)
}

#[allow(clippy::too_many_arguments)]
fn diff_named_declarations<T, F, D>(
    previous: &[T],
    next: &[T],
    kind: DevDeclarationKind,
    identity: F,
    declaration: D,
    replacements: &mut Vec<DevDeclarationReplacement>,
    removals: &mut Vec<DevDeclarationId>,
    orderings: &mut Vec<DevDeclarationOrdering>,
) -> Option<()>
where
    T: Clone + PartialEq,
    F: Fn(&T) -> String,
    D: Fn(T) -> DevDeclaration,
{
    diff_named_declarations_with_hint(
        previous,
        next,
        kind,
        identity,
        declaration,
        replacements,
        removals,
        orderings,
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
fn diff_named_declarations_with_hint<T, F, D>(
    previous: &[T],
    next: &[T],
    kind: DevDeclarationKind,
    identity: F,
    declaration: D,
    replacements: &mut Vec<DevDeclarationReplacement>,
    removals: &mut Vec<DevDeclarationId>,
    orderings: &mut Vec<DevDeclarationOrdering>,
    unchanged_indices: &[usize],
) -> Option<()>
where
    T: Clone + PartialEq,
    F: Fn(&T) -> String,
    D: Fn(T) -> DevDeclaration,
{
    let mut previous_by_id = BTreeMap::new();
    let mut previous_names = Vec::with_capacity(previous.len());
    for value in previous {
        let name = identity(value);
        if name.is_empty() || previous_by_id.insert(name.clone(), value).is_some() {
            return None;
        }
        previous_names.push(name);
    }
    let mut next_names = Vec::with_capacity(next.len());
    let mut seen = HashSet::with_capacity(next.len());
    let unchanged_indices: HashSet<_> = unchanged_indices.iter().copied().collect();
    for (index, value) in next.iter().enumerate() {
        let name = identity(value);
        if name.is_empty() || !seen.insert(name.clone()) {
            return None;
        }
        next_names.push(name.clone());
        let unchanged_at_index = unchanged_indices.contains(&index)
            && previous.get(index).is_some_and(|old| identity(old) == name);
        if !unchanged_at_index && previous_by_id.get(&name).is_none_or(|old| *old != value) {
            replacements.push(DevDeclarationReplacement {
                id: DevDeclarationId { kind, name },
                declaration: declaration(value.clone()),
            });
        }
    }
    for name in previous_by_id.keys() {
        if !seen.contains(name) {
            removals.push(DevDeclarationId {
                kind,
                name: name.clone(),
            });
        }
    }
    if previous_names != next_names {
        orderings.push(DevDeclarationOrdering {
            kind,
            names: next_names,
        });
    }
    Some(())
}

fn diff_function_bodies(
    previous: &[Function],
    next: &[Function],
    unchanged_indices: &[usize],
) -> Option<BTreeMap<String, DevFunctionBody>> {
    if previous.len() != next.len() {
        return None;
    }

    let mut names = HashSet::with_capacity(next.len());
    let mut updates = BTreeMap::new();
    let unchanged_indices: HashSet<_> = unchanged_indices.iter().copied().collect();
    for (index, (before, after)) in previous.iter().zip(next).enumerate() {
        if !names.insert(after.name.as_str()) {
            return None;
        }
        if unchanged_indices.contains(&index) && before.name == after.name {
            continue;
        }
        if before == after {
            continue;
        }
        if function_declaration(before) != function_declaration(after) {
            return None;
        }
        updates.insert(
            after.name.clone(),
            DevFunctionBody {
                body: after.body.clone(),
                body_actions: after.body_actions.clone(),
            },
        );
    }
    Some(updates)
}

fn function_declaration(function: &Function) -> impl PartialEq + '_ {
    let Function {
        name,
        receiver,
        class_initializers,
        is_async,
        is_throwing,
        failure_type,
        parameters,
        locals,
        return_type,
        body: _,
        body_actions: _,
    } = function;
    (
        name,
        receiver,
        class_initializers,
        is_async,
        is_throwing,
        failure_type,
        parameters,
        locals,
        return_type,
    )
}

/// Applies a typed delta transactionally to the retained typed program.
/// This is also the compiler/protocol parity reference for native installers.
pub fn apply_delta(target: &mut DevProgram, delta: &DevDelta) -> Result<(), String> {
    validate_delta(delta)?;
    if delta.protocol_version != DEV_IR_FORMAT_VERSION
        || target.protocol_version != delta.protocol_version
        || target.revision != delta.base_revision
    {
        return Err("delta base revision or protocol version does not match".to_owned());
    }
    let mut candidate = target.clone();
    for id in &delta.removals {
        remove_declaration(&mut candidate.module, id)?;
    }
    for replacement in &delta.replacements {
        replace_declaration(&mut candidate.module, replacement)?;
    }
    for ordering in &delta.orderings {
        apply_ordering(&mut candidate.module, ordering)?;
    }
    for update in &delta.module_updates {
        apply_module_update(&mut candidate.module, update);
    }
    for (name, update) in &delta.function_bodies {
        let matches = candidate
            .module
            .functions
            .iter_mut()
            .filter(|function| function.name == *name)
            .collect::<Vec<_>>();
        if matches.len() != 1 {
            return Err(format!("expected one function declaration named {name}"));
        }
        let function = matches
            .into_iter()
            .next()
            .ok_or_else(|| format!("missing function declaration {name}"))?;
        function.body.clone_from(&update.body);
        function.body_actions.clone_from(&update.body_actions);
    }
    for id in &delta.resource_removals {
        remove_resource(&mut candidate, id);
    }
    for replacement in &delta.resource_replacements {
        install_resource(&mut candidate, replacement);
    }
    if let Some(identities) = &delta.identities {
        candidate.identities = Arc::clone(identities);
    }
    candidate.revision.clone_from(&delta.revision);
    *target = candidate;
    Ok(())
}

trait NamedDeclaration {
    fn declaration_name(&self) -> &str;
}

macro_rules! named_declaration {
    ($type:ty, $field:ident) => {
        impl NamedDeclaration for $type {
            fn declaration_name(&self) -> &str {
                &self.$field
            }
        }
    };
}

named_declaration!(Plugin, namespace);
named_declaration!(PluginAsset, root);
named_declaration!(EnumDecl, name);
named_declaration!(StructDecl, name);
named_declaration!(Function, name);
named_declaration!(BackgroundTask, name);
named_declaration!(State, name);
named_declaration!(Screen, name);
named_declaration!(Widget, name);
named_declaration!(Component, name);

fn remove_named<T: NamedDeclaration>(values: &mut Vec<T>, name: &str) -> Result<(), String> {
    let matches = values
        .iter()
        .enumerate()
        .filter_map(|(index, value)| (value.declaration_name() == name).then_some(index))
        .collect::<Vec<_>>();
    if matches.len() != 1 {
        return Err(format!("expected one declaration named {name}"));
    }
    values.remove(matches[0]);
    Ok(())
}

fn upsert_named<T: NamedDeclaration>(
    values: &mut Vec<T>,
    name: &str,
    value: T,
) -> Result<(), String> {
    if value.declaration_name() != name {
        return Err("declaration ID does not match replacement identity".to_owned());
    }
    let matches = values
        .iter()
        .enumerate()
        .filter_map(|(index, existing)| (existing.declaration_name() == name).then_some(index))
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [index] => values[*index] = value,
        [] => values.push(value),
        _ => return Err(format!("duplicate declaration named {name}")),
    }
    Ok(())
}

fn order_named<T: NamedDeclaration>(values: &mut Vec<T>, names: &[String]) -> Result<(), String> {
    let mut by_name = BTreeMap::new();
    for value in std::mem::take(values) {
        let name = value.declaration_name().to_owned();
        if by_name.insert(name.clone(), value).is_some() {
            return Err(format!("duplicate declaration named {name}"));
        }
    }
    let mut ordered = Vec::with_capacity(names.len());
    for name in names {
        ordered.push(
            by_name
                .remove(name)
                .ok_or_else(|| format!("missing declaration {name} in ordering"))?,
        );
    }
    if !by_name.is_empty() {
        return Err("declaration ordering does not include every declaration".to_owned());
    }
    *values = ordered;
    Ok(())
}

fn remove_declaration(module: &mut Module, id: &DevDeclarationId) -> Result<(), String> {
    match id.kind {
        DevDeclarationKind::Plugin => remove_named(&mut module.plugins, &id.name),
        DevDeclarationKind::PluginAsset => remove_named(&mut module.plugin_assets, &id.name),
        DevDeclarationKind::Enum => remove_named(&mut module.enums, &id.name),
        DevDeclarationKind::Struct => remove_named(&mut module.structs, &id.name),
        DevDeclarationKind::Function => remove_named(&mut module.functions, &id.name),
        DevDeclarationKind::BackgroundTask => remove_named(&mut module.background_tasks, &id.name),
        DevDeclarationKind::State => remove_named(&mut module.states, &id.name),
        DevDeclarationKind::Global => remove_named(&mut module.globals, &id.name),
        DevDeclarationKind::Screen => remove_named(&mut module.screens, &id.name),
        DevDeclarationKind::Widget => remove_named(&mut module.widgets, &id.name),
        DevDeclarationKind::Component => remove_named(&mut module.components, &id.name),
        DevDeclarationKind::AppBody => Err("the app body cannot be removed".to_owned()),
    }
}

fn replace_declaration(
    module: &mut Module,
    replacement: &DevDeclarationReplacement,
) -> Result<(), String> {
    let id = &replacement.id;
    match &replacement.declaration {
        DevDeclaration::AppBody(nodes)
            if id.kind == DevDeclarationKind::AppBody && id.name == "app" =>
        {
            module.body.clone_from(nodes);
            Ok(())
        }
        DevDeclaration::Plugin(value) if id.kind == DevDeclarationKind::Plugin => {
            upsert_named(&mut module.plugins, &id.name, value.clone())
        }
        DevDeclaration::PluginAsset(value) if id.kind == DevDeclarationKind::PluginAsset => {
            upsert_named(&mut module.plugin_assets, &id.name, value.clone())
        }
        DevDeclaration::Enum(value) if id.kind == DevDeclarationKind::Enum => {
            upsert_named(&mut module.enums, &id.name, value.clone())
        }
        DevDeclaration::Struct(value) if id.kind == DevDeclarationKind::Struct => {
            upsert_named(&mut module.structs, &id.name, value.clone())
        }
        DevDeclaration::Function(value) if id.kind == DevDeclarationKind::Function => {
            upsert_named(&mut module.functions, &id.name, value.clone())
        }
        DevDeclaration::BackgroundTask(value) if id.kind == DevDeclarationKind::BackgroundTask => {
            upsert_named(&mut module.background_tasks, &id.name, value.clone())
        }
        DevDeclaration::State(value) if id.kind == DevDeclarationKind::State => {
            upsert_named(&mut module.states, &id.name, value.clone())
        }
        DevDeclaration::Global(value) if id.kind == DevDeclarationKind::Global => {
            upsert_named(&mut module.globals, &id.name, value.clone())
        }
        DevDeclaration::Screen(value) if id.kind == DevDeclarationKind::Screen => {
            upsert_named(&mut module.screens, &id.name, value.clone())
        }
        DevDeclaration::Widget(value) if id.kind == DevDeclarationKind::Widget => {
            upsert_named(&mut module.widgets, &id.name, value.clone())
        }
        DevDeclaration::Component(value) if id.kind == DevDeclarationKind::Component => {
            upsert_named(&mut module.components, &id.name, value.clone())
        }
        _ => Err("declaration ID does not match replacement type or identity".to_owned()),
    }
}

fn apply_ordering(module: &mut Module, ordering: &DevDeclarationOrdering) -> Result<(), String> {
    match ordering.kind {
        DevDeclarationKind::Plugin => order_named(&mut module.plugins, &ordering.names),
        DevDeclarationKind::PluginAsset => order_named(&mut module.plugin_assets, &ordering.names),
        DevDeclarationKind::Enum => order_named(&mut module.enums, &ordering.names),
        DevDeclarationKind::Struct => order_named(&mut module.structs, &ordering.names),
        DevDeclarationKind::Function => order_named(&mut module.functions, &ordering.names),
        DevDeclarationKind::BackgroundTask => {
            order_named(&mut module.background_tasks, &ordering.names)
        }
        DevDeclarationKind::State => order_named(&mut module.states, &ordering.names),
        DevDeclarationKind::Global => order_named(&mut module.globals, &ordering.names),
        DevDeclarationKind::Screen => order_named(&mut module.screens, &ordering.names),
        DevDeclarationKind::Widget => order_named(&mut module.widgets, &ordering.names),
        DevDeclarationKind::Component => order_named(&mut module.components, &ordering.names),
        DevDeclarationKind::AppBody => {
            Err("the app body does not have declaration ordering".to_owned())
        }
    }
}

fn apply_module_update(module: &mut Module, update: &DevModuleUpdate) {
    match update {
        DevModuleUpdate::AppName(value) => module.app_name.clone_from(value),
        DevModuleUpdate::StatusBar(value) => module.status_bar.clone_from(value),
        DevModuleUpdate::Direction(value) => module.direction.clone_from(value),
        DevModuleUpdate::OnAppear(value) => module.on_appear.clone_from(value),
        DevModuleUpdate::OnAppearAsync(value) => module.on_appear_async = *value,
        DevModuleUpdate::OnDisappear(value) => module.on_disappear.clone_from(value),
        DevModuleUpdate::OnActive(value) => module.on_active.clone_from(value),
        DevModuleUpdate::OnInactive(value) => module.on_inactive.clone_from(value),
        DevModuleUpdate::OnBackground(value) => module.on_background.clone_from(value),
    }
}

fn remove_resource(program: &mut DevProgram, id: &DevResourceId) {
    match id.kind {
        DevResourceKind::Translation => {
            let remove_locale = if let Some(entries) = program.translations.get_mut(&id.namespace) {
                entries.remove(&id.name);
                entries.is_empty()
            } else {
                false
            };
            if remove_locale {
                program.translations.remove(&id.namespace);
            }
        }
        DevResourceKind::FontAsset => {
            program.font_assets.remove(&id.name);
        }
    }
}

fn install_resource(program: &mut DevProgram, replacement: &DevResourceReplacement) {
    match &replacement.value {
        DevResourceValue::Translation(value) => {
            program
                .translations
                .entry(replacement.id.namespace.clone())
                .or_default()
                .insert(replacement.id.name.clone(), value.clone());
        }
        DevResourceValue::FontAsset(bytes) => {
            program
                .font_assets
                .insert(replacement.id.name.clone(), bytes.clone());
        }
    }
}

fn validate_delta(delta: &DevDelta) -> Result<(), String> {
    let mut removals = HashSet::with_capacity(delta.removals.len());
    for id in &delta.removals {
        if id.name.is_empty() || !removals.insert(id.clone()) {
            return Err("delta contains an invalid or duplicate removal".to_owned());
        }
        if id.kind == DevDeclarationKind::Function && delta.function_bodies.contains_key(&id.name) {
            return Err("function removal and function body updates conflict".to_owned());
        }
    }
    let mut replacements = HashSet::with_capacity(delta.replacements.len());
    for replacement in &delta.replacements {
        if replacement.id.name.is_empty()
            || !replacements.insert(replacement.id.clone())
            || removals.contains(&replacement.id)
        {
            return Err(
                "delta contains an invalid, duplicate, or conflicting replacement".to_owned(),
            );
        }
        let expected_kind = match &replacement.declaration {
            DevDeclaration::AppBody(_) => DevDeclarationKind::AppBody,
            DevDeclaration::Plugin(_) => DevDeclarationKind::Plugin,
            DevDeclaration::PluginAsset(_) => DevDeclarationKind::PluginAsset,
            DevDeclaration::Enum(_) => DevDeclarationKind::Enum,
            DevDeclaration::Struct(_) => DevDeclarationKind::Struct,
            DevDeclaration::Function(_) => DevDeclarationKind::Function,
            DevDeclaration::BackgroundTask(_) => DevDeclarationKind::BackgroundTask,
            DevDeclaration::State(_) => DevDeclarationKind::State,
            DevDeclaration::Global(_) => DevDeclarationKind::Global,
            DevDeclaration::Screen(_) => DevDeclarationKind::Screen,
            DevDeclaration::Widget(_) => DevDeclarationKind::Widget,
            DevDeclaration::Component(_) => DevDeclarationKind::Component,
        };
        if replacement.id.kind != expected_kind {
            return Err("declaration ID does not match replacement type".to_owned());
        }
        if expected_kind == DevDeclarationKind::Function
            && delta.function_bodies.contains_key(&replacement.id.name)
        {
            return Err("function declaration and function body updates conflict".to_owned());
        }
    }
    if delta.function_bodies.keys().any(String::is_empty) {
        return Err("delta contains an empty function body identity".to_owned());
    }
    let mut orderings = HashSet::with_capacity(delta.orderings.len());
    if delta
        .orderings
        .iter()
        .any(|ordering| !orderings.insert(ordering.kind))
    {
        return Err("delta contains duplicate declaration orderings".to_owned());
    }
    let mut module_updates = HashSet::new();
    for update in &delta.module_updates {
        let kind = match update {
            DevModuleUpdate::AppName(_) => "app_name",
            DevModuleUpdate::StatusBar(_) => "status_bar",
            DevModuleUpdate::Direction(_) => "direction",
            DevModuleUpdate::OnAppear(_) => "on_appear",
            DevModuleUpdate::OnAppearAsync(_) => "on_appear_async",
            DevModuleUpdate::OnDisappear(_) => "on_disappear",
            DevModuleUpdate::OnActive(_) => "on_active",
            DevModuleUpdate::OnInactive(_) => "on_inactive",
            DevModuleUpdate::OnBackground(_) => "on_background",
        };
        if !module_updates.insert(kind) {
            return Err("delta contains duplicate module updates".to_owned());
        }
    }
    let mut resource_ids =
        HashSet::with_capacity(delta.resource_replacements.len() + delta.resource_removals.len());
    for id in &delta.resource_removals {
        if !valid_resource_id(id) || !resource_ids.insert(id.clone()) {
            return Err("delta contains an invalid or duplicate resource removal".to_owned());
        }
    }
    for replacement in &delta.resource_replacements {
        if !valid_resource_id(&replacement.id) || !resource_ids.insert(replacement.id.clone()) {
            return Err(
                "delta contains an invalid, duplicate, or conflicting resource replacement"
                    .to_owned(),
            );
        }
        let value_kind = match &replacement.value {
            DevResourceValue::Translation(_) => DevResourceKind::Translation,
            DevResourceValue::FontAsset(_) => DevResourceKind::FontAsset,
        };
        if replacement.id.kind != value_kind {
            return Err("resource ID does not match replacement type".to_owned());
        }
    }
    Ok(())
}

fn valid_resource_id(id: &DevResourceId) -> bool {
    !id.name.is_empty()
        && match id.kind {
            DevResourceKind::Translation => !id.namespace.is_empty(),
            DevResourceKind::FontAsset => id.namespace.is_empty(),
        }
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

impl IdentityKind {
    pub const ALL: &'static [Self] = &[
        Self::AppState,
        Self::Screen,
        Self::ScreenState,
        Self::Component,
        Self::ComponentState,
        Self::Node,
    ];

    const fn wire_name(self) -> &'static str {
        match self {
            Self::AppState => "app_state",
            Self::Screen => "screen",
            Self::ScreenState => "screen_state",
            Self::Component => "component",
            Self::ComponentState => "component_state",
            Self::Node => "node",
        }
    }

    const fn swift_name(self) -> &'static str {
        match self {
            Self::AppState => "appState",
            Self::Screen => "screen",
            Self::ScreenState => "screenState",
            Self::Component => "component",
            Self::ComponentState => "componentState",
            Self::Node => "node",
        }
    }

    const fn kotlin_name(self) -> &'static str {
        match self {
            Self::AppState => "AppState",
            Self::Screen => "Screen",
            Self::ScreenState => "ScreenState",
            Self::Component => "Component",
            Self::ComponentState => "ComponentState",
            Self::Node => "Node",
        }
    }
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
fn lower_owned_with_translations(
    module: Module,
    revision: impl Into<String>,
    translations: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
) -> DevProgram {
    lower_owned_with_change_hint(module, revision, translations, None)
}

/// Lower an owned module and attach unchanged-entry hints from the incremental
/// compiler for the paired DevRuntime session.
fn lower_owned_with_change_hint(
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
