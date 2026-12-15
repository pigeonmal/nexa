use nexa_diagnostics::Span;
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

pub mod adaptive_layout;
pub mod capabilities;
pub mod facts;
pub mod icon;
pub mod localization;
pub mod navigation;
pub mod system_icons;
pub mod ui_semantics;
pub mod walk;

pub use icon::{IconGlyphLayer, IconSource, IconSpec};
pub use navigation::{
    EntryId, NavigationChromePolicy, NavigationCommand, NavigationEntryState, NavigationError,
    NavigationGraph, NavigationSnapshot, NavigationTransition, NavigationTransitionPolicy,
    NavigatorDecl, NavigatorId, NavigatorPresentation, NavigatorStackState, RouteDecl, RouteKey,
    reduce_navigation_command,
};
pub use system_icons::SystemIcon;
pub use ui_semantics::{ActionKind, ChildGroupKind, ExprKind, NodeKind};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Module {
    pub app_name: String,
    pub plugins: Vec<Plugin>,
    pub plugin_assets: Vec<PluginAsset>,
    pub enums: Vec<EnumDecl>,
    pub structs: Vec<StructDecl>,
    pub functions: Vec<Function>,
    #[serde(default)]
    pub background_tasks: Vec<BackgroundTask>,
    pub states: Vec<State>,
    /// Immutable process-lifetime module bindings, emitted outside UI trees.
    pub globals: Vec<State>,
    pub screens: Vec<Screen>,
    /// Cross-platform widget declarations compiled from `.nx` source.
    #[serde(default)]
    pub widgets: Vec<Widget>,
    pub components: Vec<Component>,
    pub body: Vec<Node>,
    pub status_bar: Option<StatusBarConfig>,
    pub direction: Option<DirectionConfig>,
    pub on_appear: Option<Vec<Action>>,
    pub on_appear_async: bool,
    pub on_disappear: Option<Vec<Action>>,
    pub on_active: Option<Vec<Action>>,
    pub on_inactive: Option<Vec<Action>>,
    pub on_background: Option<Vec<Action>>,
}

impl Module {
    /// The debug host mounts the interpreted UI. Native extensions still
    /// execute generated declarations and may reference the app's types,
    /// functions, components, and state.
    pub fn native_dev_host(&self) -> std::borrow::Cow<'_, Self> {
        if !self.background_tasks.is_empty() || !self.widgets.is_empty() {
            return std::borrow::Cow::Borrowed(self);
        }
        std::borrow::Cow::Owned(Self {
            app_name: self.app_name.clone(),
            plugins: self.plugins.clone(),
            plugin_assets: self.plugin_assets.clone(),
            enums: self.enums.clone(),
            structs: self.structs.clone(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            states: Vec::new(),
            globals: Vec::new(),
            screens: Vec::new(),
            widgets: Vec::new(),
            components: Vec::new(),
            body: Vec::new(),
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        })
    }
}

/// A native plugin referenced by the module: identity plus a pointer to its
/// IDL contract. Packaging and project facts (sources, frameworks, resources,
/// permissions, manifests) live in the CLI's `PluginPackage` model, not in
/// semantic IR: lowering only needs to know *which* plugins exist, while
/// scaffolding decides *what* to copy, link, and declare from their manifests.
fn default_plugin_abi() -> u16 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    pub namespace: String,
    pub idl_path: String,
    /// Capability ABI version declared by the plugin manifest (`abi:`);
    /// 1 when absent. Portable capability minting uses this instead of a
    /// pinned constant.
    #[serde(default = "default_plugin_abi")]
    pub abi: u16,
}

impl Plugin {
    pub fn new(namespace: String, idl_path: String) -> Self {
        Self {
            namespace,
            idl_path,
            abi: default_plugin_abi(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginAsset {
    pub root: String,
    pub package_root: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeComponentEventHandler {
    pub property: String,
    pub parameters: Vec<String>,
    pub actions: Vec<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Permission {
    Camera,
    Microphone,
    Photos,
    Location,
    Notifications,
    Contacts,
    Calendar,
    Bluetooth,
    Motion,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnumDecl {
    pub name: String,
    pub cases: Vec<String>,
    /// Optional typed payload per case, parallel to `cases`. An empty vec
    /// (the serde default for payload-less declarations) means every case
    /// is payload-less. A single payload value per case is the only shape
    /// modeled; multi-value payloads can be encoded as a record payload.
    #[serde(default)]
    pub case_payloads: Vec<Option<Type>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructDecl {
    pub name: String,
    pub fields: Vec<StructField>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructField {
    pub name: String,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    /// Present for an instance user-defined class method. The receiver type
    /// carries the class's immutable constructor properties.
    pub receiver: Option<Type>,
    /// Immutable extra stored-property initializers for a class method's owner.
    /// Constructor parameters are stored in the receiver type itself.
    pub class_initializers: Vec<FunctionLocal>,
    pub is_async: bool,
    /// Whether this function propagates a native error (`throws` on Swift;
    /// Kotlin exceptions propagate without a declaration).
    #[serde(default)]
    pub is_throwing: bool,
    /// Concrete plugin error carried by a reusable component ref method.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_type: Option<Type>,
    pub parameters: Vec<FunctionParameter>,
    pub locals: Vec<FunctionLocal>,
    pub return_type: Type,
    pub body: Expr,
    /// Statement body for functions that require control flow, expression
    /// statements, or multiple returns. Simple functions retain the compact
    /// locals + expression representation above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_actions: Option<Vec<Action>>,
}

/// A periodic app task emitted as a native background worker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackgroundTask {
    pub name: String,
    pub identifier: String,
    pub interval_minutes: u32,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FunctionParameter {
    pub name: String,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FunctionLocal {
    pub name: String,
    pub ty: Type,
    pub initial: Expr,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub name: String,
    pub source_file: Option<String>,
    pub parameters: Vec<ComponentParameter>,
    pub states: Vec<State>,
    pub body: Vec<Node>,
    /// Typed methods exposed through `ComponentRef<Component>`.
    #[serde(default)]
    pub ref_methods: Vec<Function>,
    #[serde(default)]
    pub on_appear: Option<Vec<Action>>,
    #[serde(default)]
    pub on_appear_async: bool,
    #[serde(default)]
    pub on_disappear: Option<Vec<Action>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentParameter {
    pub name: String,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavigationTitleConfig {
    #[serde(default)]
    pub title: Option<Expr>,
    #[serde(default)]
    pub subtitle: Option<Expr>,
    #[serde(default)]
    pub mode: Option<NavigationTitleMode>,
    #[serde(default)]
    pub alignment: Option<NavigationTitleAlignment>,
    #[serde(default)]
    pub searchable: Option<String>,
    #[serde(default)]
    pub search_prompt: Option<Expr>,
    #[serde(default)]
    pub hide_back_button: BoolExpression,
    #[serde(default)]
    pub back_title: Option<Expr>,
    #[serde(default)]
    pub background: Option<ColorExpression>,
    #[serde(default)]
    pub tint: Option<ColorExpression>,
    #[serde(default)]
    pub custom_content: Vec<Node>,
    #[serde(default)]
    pub toolbars: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub id: ScreenId,
    pub name: String,
    pub parameters: Vec<FunctionParameter>,
    #[serde(default)]
    pub return_type: Option<Type>,
    pub states: Vec<State>,
    pub body: Vec<Node>,
    pub status_bar: Option<StatusBarConfig>,
    pub on_appear: Option<Vec<Action>>,
    pub on_appear_async: bool,
    pub on_disappear: Option<Vec<Action>>,
    #[serde(default)]
    pub on_focus: Option<Vec<Action>>,
    #[serde(default)]
    pub on_blur: Option<Vec<Action>>,
    #[serde(default)]
    pub navigation_title: Option<NavigationTitleConfig>,
}

/// Typed, platform-neutral widget UI and immutable timeline entry shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub name: String,
    /// Optional source text for native widget gallery metadata.
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Optional source text for the configuration UI.
    #[serde(default)]
    pub configuration_title: Option<String>,
    #[serde(default)]
    pub configuration_description: Option<String>,
    /// Optional user-configurable value and its statically resolved struct type.
    /// The default expression remains typed IR so each platform can generate
    /// its native widget-configuration mechanism without runtime reflection.
    #[serde(default)]
    pub configuration: Option<WidgetConfiguration>,
    /// Statically resolved provider used to produce timeline entries.
    pub entry_provider: Expr,
    /// Synchronous provider used for native placeholders and provider errors.
    #[serde(default)]
    pub placeholder_provider: Option<Expr>,
    /// Whether the entry provider contains an awaited operation.
    #[serde(default)]
    pub entry_provider_async: bool,
    /// Whether the entry provider contains a throwing awaited operation.
    #[serde(default)]
    pub entry_provider_throws: bool,
    pub entry_type: Type,
    pub families: Vec<WidgetFamily>,
    /// Minimum requested refresh delay. Native schedulers may defer the update.
    pub refresh_seconds: u32,
    pub body: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WidgetConfiguration {
    pub ty: Type,
    pub default: Expr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetFamily {
    Small,
    Medium,
    Large,
    ExtraLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ScreenId(pub usize);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub name: String,
    pub ty: Type,
    pub initial: Expr,
    pub mutable: bool,
    #[serde(default)]
    pub derived: bool,
}

impl State {
    /// Whether this binding initializes a native class object.
    pub fn is_native_class_constructor_binding(&self) -> bool {
        match (&self.ty, &self.initial) {
            (
                Type::Plugin { .. },
                Expr::Call {
                    is_constructor: true,
                    return_type,
                    ..
                },
            ) => return_type == &self.ty,
            (
                Type::Class { name: c1, .. },
                Expr::Call {
                    is_constructor: true,
                    return_type: Type::Class { name: c2, .. },
                    ..
                },
            ) => c1 == c2,
            _ => false,
        }
    }

    /// Whether this immutable app binding constructs one native class object.
    /// Such objects need view-identity storage so recomposition does not
    /// silently replace the native instance.
    pub fn is_native_class_instance_binding(&self) -> bool {
        !self.mutable && self.is_native_class_constructor_binding()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumericType {
    Int8,
    Int16,
    Int32,
    Int64,
    UInt8,
    UInt16,
    UInt32,
    UInt64,
    Float32,
    Float64,
}

impl NumericType {
    /// Every numeric type, in declaration order.
    ///
    /// Published in the language reference, which needs the full set rather than
    /// whichever types a given lowering happens to touch.
    pub const ALL: &'static [NumericType] = &[
        NumericType::Int8,
        NumericType::Int16,
        NumericType::Int32,
        NumericType::Int64,
        NumericType::UInt8,
        NumericType::UInt16,
        NumericType::UInt32,
        NumericType::UInt64,
        NumericType::Float32,
        NumericType::Float64,
    ];

    /// The name `.nx` source writes for this type.
    pub fn nexa_name(self) -> &'static str {
        match self {
            NumericType::Int8 => "Int8",
            NumericType::Int16 => "Int16",
            NumericType::Int32 => "Int32",
            NumericType::Int64 => "Int64",
            NumericType::UInt8 => "UInt8",
            NumericType::UInt16 => "UInt16",
            NumericType::UInt32 => "UInt32",
            NumericType::UInt64 => "UInt64",
            NumericType::Float32 => "Float32",
            NumericType::Float64 => "Float64",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArithmeticOp {
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusBarConfig {
    pub style: StatusBarStyle,
    pub hidden: bool,
    pub background: Option<ColorValue>,
    /// Optional Android navigation-bar surface color; ignored by iOS.
    #[serde(default)]
    pub navigation_bar_background: Option<ColorValue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HapticStyle {
    Light,
    Medium,
    Heavy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyboardDismissMode {
    Interactive,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectionConfig {
    pub style: DirectionStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectionStyle {
    Ltr,
    Rtl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusBarStyle {
    Default,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Type {
    Void,
    String,
    /// A raw byte buffer, spelled `Data` on Swift and `ByteArray` on Kotlin.
    ///
    /// `Bytes` is deliberately distinct from `Array<UInt8>`: the platform
    /// byte containers are the only zero-conversion spellings of binary data
    /// across a plugin boundary, and `Array<UInt8>` lowers to a boxed
    /// element list on Kotlin. Keeping them separate means a contract, the
    /// generated native code, and `.nx` code all agree on one spelling.
    Bytes,
    Bool,
    Numeric(NumericType),
    Optional(Box<Type>),
    Result(Box<Type>, Box<Type>),
    Array(Box<Type>),
    Set(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Pair(Box<Type>, Box<Type>),
    Triple(Box<Type>, Box<Type>, Box<Type>),
    Signal(Box<Type>),
    /// A statically typed handle to one built-in or native plugin component.
    ComponentRef {
        namespace: String,
        name: String,
    },
    /// An unattached component handle or a preserved plugin failure.
    ComponentRefError(Box<Type>),
    Enum(String),
    /// A plugin method type parameter, present only in signatures. Every call
    /// site resolves it to a concrete value type before the IR is built, so
    /// code generation never sees this variant.
    TypeParam(String),
    Plugin {
        namespace: String,
        name: String,
    },
    /// A native cancellation handle: Swift `Task<Void, Never>` / Kotlin `Job`.
    /// It is intentionally not a plugin codec or serializable app value.
    TaskHandle,
    NetworkResponse,
    /// A first-class typed icon value (`Icons.system.*`, `Icons.<Set>.*`, or `Icon(...)`).
    Icon,
    Struct {
        name: String,
        fields: Vec<(String, Type)>,
    },
    /// User-defined reference identity. Unlike `Struct`, class equality is
    /// identity-based and instances may retain native plugin objects.
    Class {
        name: String,
        fields: Vec<(String, Type)>,
        constructor_parameter_count: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Expr {
    /// The implicit instance receiver inside a user class method.
    This(Type),
    String(String),
    /// A theme-aware color leaf lowered inside a dynamic color expression.
    AdaptiveColor {
        light: Color,
        dark: Color,
    },
    /// A static UI text value that uses its source template as its localization
    /// key. Dynamic interpolation arguments remain typed child expressions.
    LocalizedText {
        key: String,
        value: Box<Expr>,
        comment: Option<String>,
    },
    /// Source information retained for DevRuntime error reporting. Native
    /// backends erase this wrapper and render the inner expression directly.
    Located {
        source_file: String,
        source_span: Span,
        expression: Box<Expr>,
    },
    Interpolation(Vec<InterpolatedPart>),
    Bool(bool),
    Number {
        raw: String,
        ty: NumericType,
    },
    State(String, Type),
    /// A locally bound read-once selector or scoped pure temporary value inside a view node.
    Local(String, Type),
    /// A floating-point state read used for presentation in Compose. The
    /// logical state remains the source of truth and action expressions keep
    /// using `State` directly.
    AnimatedState(String, Type),
    EnumValue {
        enum_name: String,
        case_name: String,
    },
    /// A payload-bearing user enum case: a single typed payload value.
    /// The case's `EnumDecl.case_payloads` entry declares the payload type.
    EnumPayloadValue {
        enum_name: String,
        case_name: String,
        payload: Box<Expr>,
    },
    /// A case declared by a native plugin enum contract.
    PluginEnumValue {
        namespace: String,
        enum_name: String,
        case_name: String,
    },
    /// A typed payload-bearing enum case declared by a native plugin.
    PluginEnumConstructor {
        namespace: String,
        enum_name: String,
        case_name: String,
        payload_names: Vec<String>,
        arguments: Vec<Expr>,
        return_type: Type,
    },
    /// Maps a nullable scalar to a payload-bearing plugin enum case without
    /// evaluating the nullable expression more than once.
    PluginEnumOptionalConstructor {
        namespace: String,
        enum_name: String,
        case_name: String,
        null_case_name: String,
        payload_name: String,
        value: Box<Expr>,
        return_type: Type,
    },
    /// Creates a typed native component handle. Generated code specializes
    /// this to a concrete platform class; no string dispatch is involved.
    ComponentRefCreate {
        namespace: String,
        name: String,
        /// Stable source identity used by DevRuntime to retain this handle
        /// across ordinary module replacement.
        #[serde(default)]
        identity: String,
    },
    Add(Box<Expr>, Box<Expr>, NumericType),
    Concat(Box<Expr>, Box<Expr>),
    Arithmetic {
        op: ArithmeticOp,
        left: Box<Expr>,
        right: Box<Expr>,
        ty: NumericType,
    },
    Negate {
        value: Box<Expr>,
        ty: NumericType,
    },
    Not(Box<Expr>),
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Contains {
        value: Box<Expr>,
        collection: Box<Expr>,
        collection_type: Type,
    },
    Array(Vec<Expr>),
    Set(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Pair(Box<Expr>, Box<Expr>),
    Triple(Box<Expr>, Box<Expr>, Box<Expr>),
    Call {
        name: String,
        arguments: Vec<Expr>,
        return_type: Type,
        is_async: bool,
        #[serde(default)]
        is_throwing: bool,
        is_constructor: bool,
    },
    CollectionTransform {
        operation: CollectionTransform,
        collection: Box<Expr>,
        initial: Option<Box<Expr>>,
        closure: Box<Expr>,
    },
    CollectionUtility {
        operation: CollectionUtilityKind,
        collection: Box<Expr>,
        start: Option<Box<Expr>>,
        end: Option<Box<Expr>>,
        inclusive: bool,
        element_type: Type,
    },
    Conditional {
        condition: Box<Expr>,
        then_value: Box<Expr>,
        else_value: Box<Expr>,
        value_type: Type,
    },
    /// Ordered value selection used when a native view is shared across
    /// branches. The selector is evaluated once before any case is chosen.
    Selection {
        value: Box<Expr>,
        cases: Vec<SelectionCase>,
        else_value: Option<Box<Expr>>,
        value_type: Type,
    },
    Closure {
        parameters: Vec<String>,
        body: Box<Expr>,
    },
    NativeCall {
        /// Original source range for diagnostics produced by compiler extensions.
        #[serde(default)]
        source_span: Option<Span>,
        receiver: Option<Box<Expr>>,
        namespace: String,
        name: String,
        arguments: Vec<(String, Expr)>,
        /// Value codecs for a generic plugin call, in the order the generated
        /// contract declares its codec parameters. Empty for every call whose
        /// signature has no type parameters.
        codecs: Vec<PluginCodec>,
        return_type: Type,
        is_async: bool,
        is_throwing: bool,
    },
    /// Validated `Network.fetch` call. Semantic lowering guarantees every
    /// field, so renderers never look arguments up by name.
    NetworkFetch(Box<NetworkRequest>),
    /// Validated `Network.download` call.
    NetworkDownload {
        destination: Box<Expr>,
        request: Box<NetworkRequest>,
        append_on_206: Box<Expr>,
    },
    /// Validated `Path.join` call.
    PathJoin {
        path: Box<Expr>,
        component: Box<Expr>,
    },
    /// Validated `File.exists` call.
    FileExists {
        path: Box<Expr>,
    },
    /// Validated `File.readText` call.
    FileReadText {
        path: Box<Expr>,
    },
    /// Validated `File.readBytes` call.
    FileReadBytes {
        path: Box<Expr>,
    },
    /// Validated `File.writeText` call.
    FileWriteText {
        path: Box<Expr>,
        contents: Box<Expr>,
    },
    /// Validated `File.writeBytes` call.
    FileWriteBytes {
        path: Box<Expr>,
        contents: Box<Expr>,
    },
    /// Validated `File.delete` call.
    FileDelete {
        path: Box<Expr>,
    },
    /// Validated `Bytes.fromText` call: a `String` rendered directly as the
    /// platform byte container, so no intermediate array is allocated.
    BytesFromText {
        text: Box<Expr>,
    },
    /// Validated `Bytes.fromArray` call.
    BytesFromArray {
        values: Box<Expr>,
    },
    /// Validated `Bytes.count` call.
    BytesCount {
        bytes: Box<Expr>,
    },
    /// Validated `Time.*` call.
    ///
    /// The clock is a core API, not a plugin, so it has its own variant rather
    /// than borrowing the plugin call shape: both backends render a direct
    /// platform call, and the hot-reload interpreter can evaluate it.
    TimeCall {
        method: TimeMethod,
        arguments: Vec<Expr>,
        return_type: Type,
        is_async: bool,
    },
    /// A typed write to the platform log.
    LogCall {
        method: LogMethod,
        message: Box<Expr>,
    },
    /// Validated permission query: `Status` renders `status`, `Request`
    /// renders `request`.
    PermissionOp {
        op: PermissionOpKind,
        permission: Box<Expr>,
    },
    Index {
        collection: Box<Expr>,
        index: Box<Expr>,
        optional: bool,
        collection_type: Type,
        element_type: Type,
    },
    Member {
        base: Box<Expr>,
        name: String,
        optional: bool,
        base_type: Type,
        field_type: Type,
        kind: MemberKind,
    },
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
        step: Option<Box<Expr>>,
    },
    Null(Type),
    Coalesce(Box<Expr>, Box<Expr>),
    Await(Box<Expr>),
    /// An async throwing call inside an explicit Nexa try/catch action.
    TryAwait(Box<Expr>),
    /// A compile-time resolved icon literal or configured icon value.
    Icon(Box<IconSpec>),
    /// A dynamic `Icon` expression with local overrides (`Icon(expr, size: ..., color: ..., colors: ..., description: ...)`).
    IconWith {
        base: Box<Expr>,
        description: Option<String>,
        size: Option<NumberExpression>,
        color: Option<ColorExpression>,
        #[serde(default)]
        layer_colors: Vec<ColorExpression>,
    },
    ResultOk {
        value: Box<Expr>,
        value_type: Type,
        error_type: Type,
    },
    ResultErr {
        error: Box<Expr>,
        value_type: Type,
        error_type: Type,
    },
    Try {
        expr: Box<Expr>,
        value_type: Type,
        error_type: Type,
    },
    IsRegularWidth,
    IsCompactWidth,
    IsRegularHeight,
    IsCompactHeight,
    ScreenWidth,
    ScreenHeight,
    SystemInset(adaptive_layout::LayoutEdge),
    NavigationCanGoBack,
    NavigationPushForResult {
        destination: ScreenId,
        arguments: Vec<Expr>,
        result_type: Type,
    },
}

/// A typed width or height relative to the nearest parent or app window.
/// Parent-relative values are resolved by the native parent measurement pass.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Dimension {
    Fixed(f32),
    ParentFraction(f32),
    Fill,
    ScreenWidthFraction(f32),
    ScreenHeightFraction(f32),
}

/// Optional logical edge values used by component padding and spacing.
/// Expressions allow raw window insets to update layout without app state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgeInsets {
    pub top: Option<NumberExpression>,
    pub bottom: Option<NumberExpression>,
    pub leading: Option<NumberExpression>,
    pub trailing: Option<NumberExpression>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavigationPresentation {
    #[default]
    Card,
    Sheet,
    FullScreen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectionTransform {
    Map,
    FlatMap,
    Filter,
    Reduce,
    SortedBy,
    GroupedBy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectionUtilityKind {
    Random,
    First,
    Last,
    Shuffled,
    Reverse,
    Slice,
    Take,
    Appending,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum InterpolatedPart {
    Literal(String),
    Value(Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinaryOp {
    And,
    Or,
    Contains,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgressBarStyle {
    #[serde(default)]
    pub tint: Option<ColorExpression>,
    #[serde(default)]
    pub track_color: Option<ColorExpression>,
    #[serde(default)]
    pub thickness: Option<NumberExpression>,
    #[serde(default)]
    pub corner_radius: Option<NumberExpression>,
    #[serde(default)]
    pub android_wave: Option<BoolExpression>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgressRingStyle {
    #[serde(default)]
    pub tint: Option<ColorExpression>,
    #[serde(default)]
    pub track_color: Option<ColorExpression>,
    #[serde(default)]
    pub size: Option<NumberExpression>,
    #[serde(default)]
    pub thickness: Option<NumberExpression>,
    #[serde(default)]
    pub android_wave: Option<BoolExpression>,
}

/// A typed drawing command inside a native canvas. Coordinates and widths use
/// logical points/dp so the same source has matching geometry on both targets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CanvasDraw {
    Circle {
        center_x: NumberExpression,
        center_y: NumberExpression,
        radius: NumberExpression,
        fill: ColorExpression,
        #[serde(default)]
        stroke: Option<ColorExpression>,
        #[serde(default)]
        stroke_width: Option<NumberExpression>,
    },
    Rectangle {
        x: NumberExpression,
        y: NumberExpression,
        width: NumberExpression,
        height: NumberExpression,
        #[serde(default)]
        corner_radius: Option<NumberExpression>,
        fill: ColorExpression,
        #[serde(default)]
        stroke: Option<ColorExpression>,
        #[serde(default)]
        stroke_width: Option<NumberExpression>,
    },
    Line {
        start_x: NumberExpression,
        start_y: NumberExpression,
        end_x: NumberExpression,
        end_y: NumberExpression,
        color: ColorExpression,
        width: NumberExpression,
    },
    Path {
        commands: Vec<CanvasPathCommand>,
        fill: ColorExpression,
        #[serde(default)]
        stroke: Option<ColorExpression>,
        #[serde(default)]
        stroke_width: Option<NumberExpression>,
    },
    Image {
        asset: String,
        x: NumberExpression,
        y: NumberExpression,
        width: NumberExpression,
        height: NumberExpression,
        #[serde(default)]
        src_x: Option<NumberExpression>,
        #[serde(default)]
        src_y: Option<NumberExpression>,
        #[serde(default)]
        src_width: Option<NumberExpression>,
        #[serde(default)]
        src_height: Option<NumberExpression>,
        #[serde(default)]
        opacity: Option<NumberExpression>,
    },
    Text {
        text: Expr,
        x: NumberExpression,
        y: NumberExpression,
        color: ColorExpression,
        #[serde(default)]
        font_size: Option<NumberExpression>,
        #[serde(default)]
        bold: Option<BoolExpression>,
        #[serde(default)]
        centered: Option<BoolExpression>,
    },
    Conditional {
        condition: BoolExpression,
        then_draws: Vec<CanvasDraw>,
        #[serde(default)]
        else_draws: Vec<CanvasDraw>,
    },
    ForEach {
        collection: Expr,
        item: String,
        index: String,
        draws: Vec<CanvasDraw>,
    },
}

/// A path segment. Keeping commands typed avoids runtime string parsing and
/// lets both code generators emit native path construction directly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CanvasPathCommand {
    MoveTo {
        x: NumberExpression,
        y: NumberExpression,
    },
    LineTo {
        x: NumberExpression,
        y: NumberExpression,
    },
    QuadraticTo {
        control_x: NumberExpression,
        control_y: NumberExpression,
        x: NumberExpression,
        y: NumberExpression,
    },
    CubicTo {
        control1_x: NumberExpression,
        control1_y: NumberExpression,
        control2_x: NumberExpression,
        control2_y: NumberExpression,
        x: NumberExpression,
        y: NumberExpression,
    },
    Close,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    /// Adds explicit per-edge padding inside and margin outside a view.
    ViewInsets {
        padding: Option<EdgeInsets>,
        margin: Option<EdgeInsets>,
        child: Box<Node>,
    },
    /// Places composed content at one safe edge and optionally coordinates the
    /// endpoint of one unambiguously inferred native scroll owner.
    SafeAreaInset {
        plan: adaptive_layout::SafeAreaInsetPlan,
        content: Vec<Node>,
        children: Vec<Node>,
    },
    /// Attaches a reusable scroll-linked header to one inferred vertical
    /// native scroll owner without changing the owner's identity or physics.
    ScrollHeader {
        plan: adaptive_layout::ScrollHeaderPlan,
        header: Vec<Node>,
        children: Vec<Node>,
    },
    Appearance {
        mode: Expr,
        children: Vec<Node>,
    },
    StatusBar {
        config: StatusBarConfig,
    },
    Direction {
        config: DirectionConfig,
    },
    OnAppear {
        actions: Vec<Action>,
        asynchronous: bool,
    },
    OnDisappear {
        actions: Vec<Action>,
    },
    OnFocus {
        actions: Vec<Action>,
    },
    OnBlur {
        actions: Vec<Action>,
    },
    NavigationTitle(Box<NavigationTitleConfig>),
    /// Marks a visual element or a container for native cross-route matching.
    /// The wrapper retains the child's structural identity and contributes no
    /// layout node on either platform.
    SharedTransition {
        kind: SharedTransitionKind,
        id: Expr,
        #[serde(default)]
        source: bool,
        child: Box<Node>,
    },
    OnActive {
        actions: Vec<Action>,
    },
    OnInactive {
        actions: Vec<Action>,
    },
    OnBackground {
        actions: Vec<Action>,
    },
    Layout {
        kind: LayoutKind,
        /// Gap between adjacent children. Semantic lowering uses zero when omitted.
        gap: NumberExpression,
        style: ViewStyle,
        children: Vec<Node>,
    },
    /// Explicit non-virtualized scroll container. Its axis and ref stay typed
    /// through serialization and both native backends.
    ScrollView {
        #[serde(default)]
        axis: adaptive_layout::ScrollAxis,
        /// Hides the horizontal native scroll indicator when one is rendered.
        #[serde(default = "default_true")]
        hide_horizontal_scrollbar: bool,
        /// Hides the vertical native scroll indicator when one is rendered.
        #[serde(default = "default_true")]
        hide_vertical_scrollbar: bool,
        style: ViewStyle,
        #[serde(default)]
        component_ref: Option<Expr>,
        children: Vec<Node>,
    },
    /// Native settings-style container. Child sections map to SwiftUI Form
    /// sections and to Material settings groups on Android.
    Form {
        #[serde(default = "default_true")]
        show_dividers: bool,
        #[serde(default)]
        hide_horizontal_scrollbar: bool,
        #[serde(default)]
        hide_vertical_scrollbar: bool,
        #[serde(default)]
        background: Option<ColorExpression>,
        children: Vec<Node>,
    },
    FormSection {
        title: Option<Expr>,
        footer: Option<Expr>,
        #[serde(default)]
        show_dividers: Option<bool>,
        #[serde(default)]
        background: Option<ColorExpression>,
        children: Vec<Node>,
    },
    Text {
        value: Expr,
        style: TextStyle,
    },
    /// Empty-state content rendered with native platform presentation.
    ContentUnavailable {
        title: Expr,
        icon: Expr,
        description: Option<Expr>,
        #[serde(default)]
        title_color: Option<ColorExpression>,
        #[serde(default)]
        description_color: Option<ColorExpression>,
        #[serde(default)]
        icon_tint: Option<ColorExpression>,
        #[serde(default)]
        background: Option<ColorExpression>,
    },
    Spacer {
        #[serde(default)]
        width: Option<DimensionExpression>,
        #[serde(default)]
        height: Option<DimensionExpression>,
    },
    Divider {
        color: ColorExpression,
        thickness: NumberExpression,
    },
    /// A filled native shape with an explicit logical size.
    Shape {
        shape: ButtonShape,
        width: NumberExpression,
        height: NumberExpression,
        fill: ColorExpression,
        #[serde(default)]
        offset_x: NumberExpression,
        #[serde(default)]
        offset_y: NumberExpression,
        #[serde(default, skip_serializing_if = "ShapeMeasurement::is_none")]
        measurement: ShapeMeasurement,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        animation: Option<AnimationSpec>,
    },
    /// Immediate-mode native drawing surface with typed, ordered commands.
    Canvas {
        style: ViewStyle,
        #[serde(default)]
        coordinate_width: Option<NumberExpression>,
        #[serde(default)]
        coordinate_height: Option<NumberExpression>,
        draws: Vec<CanvasDraw>,
    },
    Button {
        label: Expr,
        icon: Option<Expr>,
        loading: Option<BoolExpression>,
        disabled: Option<BoolExpression>,
        style: Option<ButtonStyle>,
        size: Option<ButtonSize>,
        shape: Option<ButtonShape>,
        tint: Option<ColorExpression>,
        glass: bool,
        #[serde(default)]
        accessibility_label: Option<Box<Expr>>,
        actions: Vec<Action>,
    },
    TextInput {
        state: String,
        placeholder: String,
        /// Optional translator context for the placeholder.
        #[serde(default)]
        comment: Option<String>,
        keyboard: KeyboardType,
        secure: bool,
        multiline: bool,
        autofill: Option<AutofillType>,
        return_key: Option<ReturnKeyType>,
        autocorrect: Option<bool>,
        capitalization: Option<Capitalization>,
        /// Requests keyboard focus once when the native input is first mounted.
        #[serde(default)]
        focused: Option<Expr>,
        /// Imperative focus and blur handle for this mounted input.
        #[serde(default)]
        component_ref: Option<Expr>,
        max_length: Option<IntExpression>,
        font: Option<TextInputFont>,
        /// Optional explicit point/sp size for the entered text and placeholder.
        #[serde(default)]
        font_size: Option<NumberExpression>,
        /// Optional registered font family shared by native targets.
        #[serde(default)]
        font_family: Option<String>,
        /// Optional entered-text color. Omitted values preserve native defaults.
        #[serde(default)]
        text_color: Option<ColorExpression>,
        /// Optional placeholder color. Omitted values preserve native defaults.
        #[serde(default)]
        placeholder_color: Option<ColorExpression>,
        /// Shows an inline clear control on platforms that provide this behavior.
        #[serde(default)]
        clearable: bool,
        min_lines: Option<i32>,
        max_lines: Option<i32>,
        #[serde(default)]
        searchable: bool,
        actions: Vec<Action>,
        /// Runs when the bound native field transitions into focus.
        #[serde(default)]
        on_focus: Option<Vec<Action>>,
        #[serde(default)]
        on_change: Option<TextInputChange>,
    },
    Switch {
        state: String,
        label: Expr,
        #[serde(default)]
        on_change: Option<SwitchChange>,
    },
    Slider {
        state: String,
        /// Read the presentation value through Compose's native animator.
        animated: bool,
        min: Float64Expression,
        max: Float64Expression,
        step: Float64Expression,
        #[serde(default = "default_true_bool_expr")]
        show_step_indicators: BoolExpression,
        #[serde(default)]
        tint: Option<ColorExpression>,
        #[serde(default)]
        track_color: Option<ColorExpression>,
        #[serde(default)]
        thumb_color: Option<ColorExpression>,
        #[serde(default)]
        track_height: Option<NumberExpression>,
        #[serde(default)]
        thumb_size: Option<NumberExpression>,
        #[serde(default)]
        hit_slop: Option<NumberExpression>,
        #[serde(default)]
        on_change: Option<SliderChange>,
        #[serde(default)]
        on_editing_changed: Option<SliderEditingChanged>,
    },
    ProgressBar {
        #[serde(default)]
        progress: Option<NumberExpression>,
        #[serde(default)]
        style: Option<Box<ProgressBarStyle>>,
    },
    ProgressRing {
        #[serde(default)]
        progress: Option<NumberExpression>,
        #[serde(default)]
        style: Option<Box<ProgressRingStyle>>,
    },
    SegmentedControl {
        items: Expr,
        state: String,
        animation: Option<AnimationSpec>,
        #[serde(default)]
        tint: Option<ColorExpression>,
        #[serde(default)]
        background: Option<ColorExpression>,
        #[serde(default)]
        text_color: Option<ColorExpression>,
        #[serde(default)]
        selected_text_color: Option<ColorExpression>,
        #[serde(default)]
        font_size: Option<NumberExpression>,
        #[serde(default)]
        font_weight: Option<FontWeight>,
        #[serde(default)]
        height: Option<NumberExpression>,
        #[serde(default)]
        corner_radius: Option<NumberExpression>,
        #[serde(default)]
        border_color: Option<ColorExpression>,
        #[serde(default)]
        border_width: Option<NumberExpression>,
    },
    Picker {
        items: Expr,
        state: String,
        icon: Option<Expr>,
        /// Typed `Array<Icon>` expression displayed beside the matching menu options.
        #[serde(default)]
        item_icons: Option<Expr>,
        label: Option<Expr>,
        #[serde(default)]
        tint: Option<ColorExpression>,
    },
    PickerDate {
        props: Box<PickerDateProps>,
    },
    Image {
        source: ImageSource,
        #[serde(default)]
        description: String,
        fit: ImageScale,
        placeholder: Option<String>,
        #[serde(default)]
        show_loading_indicator: bool,
        #[serde(default = "default_true")]
        auto_replay: bool,
        #[serde(default)]
        style: ViewStyle,
        shared_element: Option<Expr>,
    },
    SystemIcon {
        icon: SystemIcon,
        description: Option<String>,
        #[serde(default)]
        size: Option<NumberExpression>,
        #[serde(default)]
        tint: Option<ColorExpression>,
    },
    FontIcon {
        font_family: String,
        #[serde(default)]
        font_resource: String,
        glyph: Expr,
        #[serde(default)]
        layers: Vec<IconGlyphLayer>,
        description: Option<String>,
        #[serde(default)]
        size: Option<NumberExpression>,
        #[serde(default)]
        tint: Option<ColorExpression>,
        #[serde(default)]
        layer_colors: Vec<ColorExpression>,
    },
    /// A dynamically evaluated `Icon(...)` node in a layout body.
    Icon {
        icon: Expr,
    },
    LinearGradient {
        start_color: ColorExpression,
        end_color: ColorExpression,
        direction: GradientDirection,
        height: NumberExpression,
    },
    Pressable {
        disabled: BoolExpression,
        haptic: Option<HapticStyle>,
        fill_max_size: bool,
        children: Vec<Node>,
        actions: Vec<Action>,
        double_tap_actions: Vec<Action>,
        long_press_duration_ms: IntExpression,
        long_press_actions: Vec<Action>,
        #[serde(default)]
        context_menu: Vec<Node>,
        drag_parameters: Vec<String>,
        drag_actions: Vec<Action>,
        pinch_parameter: Option<String>,
        pinch_actions: Vec<Action>,
        #[serde(default)]
        pointer_parameters: Vec<String>,
        #[serde(default)]
        pointer_actions: Vec<Action>,
    },
    NavigationStack {
        root: ScreenId,
        arguments: Vec<Expr>,
        /// Whether destinations use the platform navigation bar. Custom-header apps can disable
        /// the native bar and own the complete screen chrome in the `.nx` view tree.
        #[serde(default = "default_true")]
        show_navigation_bar: bool,
        /// Compact single-row title by default; `Large` opts into the native
        /// expanding title presentation on both platforms.
        #[serde(default)]
        title_mode: NavigationTitleMode,
        /// Leading puts an inline title beside the back arrow; Center keeps
        /// the platform's centered inline title treatment.
        #[serde(default)]
        title_alignment: NavigationTitleAlignment,
        /// Route animation preset inherited by destinations unless overridden.
        #[serde(default)]
        transition: Option<NavigationTransitionPreset>,
        /// Native timing shared by pushes and their reversed pops.
        #[serde(default)]
        animation: Option<AnimationSpec>,
    },
    NavigationSplitView {
        detail_visible: String,
        sidebar: Vec<Node>,
        detail: Vec<Node>,
    },
    NavigationLink {
        destination: ScreenId,
        arguments: Vec<Expr>,
        guard: Option<BoolExpression>,
        #[serde(default)]
        presentation: NavigationPresentation,
        #[serde(default)]
        detents: Vec<f32>,
        /// Destination-local route transition, overriding the stack default.
        #[serde(default)]
        transition: Option<NavigationTransitionPreset>,
        /// Optional destination-local timing specification.
        #[serde(default)]
        animation: Option<AnimationSpec>,
        children: Vec<Node>,
    },
    Link {
        url: Expr,
        children: Vec<Node>,
    },
    Accessibility {
        label: Expr,
        hint: Option<Expr>,
        /// Optional current value announced separately from the label where
        /// the native accessibility system supports that distinction.
        #[serde(default)]
        value: Option<Expr>,
        role: AccessibilityRole,
        children: Vec<Node>,
    },
    KeyboardAware {
        dismiss: KeyboardDismissMode,
        #[serde(default)]
        behavior: adaptive_layout::KeyboardBehavior,
        #[serde(default)]
        hide_horizontal_scrollbar: bool,
        #[serde(default)]
        hide_vertical_scrollbar: bool,
        /// Extra clearance from the focused input to the keyboard or accessory, in logical units.
        #[serde(default)]
        focused_input_offset: NumberExpression,
        /// Optional custom accessory rendered above the software keyboard.
        #[serde(default)]
        toolbar: Option<Vec<Node>>,
        /// Runs once when the software keyboard begins appearing.
        #[serde(default)]
        on_show: Option<KeyboardEventHandler>,
        /// Runs once when the software keyboard begins disappearing.
        #[serde(default)]
        on_hide: Option<KeyboardEventHandler>,
        children: Vec<Node>,
    },
    BottomSheet {
        #[serde(default)]
        component_ref: Option<Expr>,
        #[serde(default)]
        is_presented: Option<String>,
        /// Sizes the sheet to its laid-out content instead of using fractional detents.
        #[serde(default)]
        content_sized: bool,
        /// Uniform inner inset around sheet content; zero when omitted.
        #[serde(default)]
        content_padding: NumberExpression,
        /// Optional top-corner radius for the sheet surface in points/dp.
        #[serde(default)]
        corner_radius: Option<NumberExpression>,
        /// Available resting heights as fractions of available screen height.
        #[serde(default)]
        detents: Vec<f32>,
        /// Starting height as a fraction of available screen height.
        #[serde(default)]
        initial_detent: Option<f32>,
        /// Whether the native drag indicator is visible. Defaults to true.
        #[serde(default = "default_true_bool_expr", alias = "show_drag_handle")]
        show_drag_indicator: BoolExpression,
        /// Whether drag, Back, and outside taps may dismiss the sheet.
        #[serde(default = "default_true_bool_expr")]
        allows_dismissal: BoolExpression,
        /// Whether taps can reach the screen behind the sheet.
        #[serde(default)]
        allows_background_interaction: BoolExpression,
        /// Whether Android Back dismisses the sheet; dismissal must also be allowed.
        #[serde(default = "default_true_bool_expr")]
        should_dismiss_on_back_press: BoolExpression,
        /// Optional sheet surface color; omission keeps the platform surface.
        #[serde(default)]
        background_color: Option<ColorExpression>,
        /// Optional backdrop color; omission keeps the platform modal scrim.
        #[serde(default)]
        scrim_color: Option<ColorExpression>,
        /// Actions run after the sheet has been dismissed.
        #[serde(default)]
        on_dismiss: Vec<Action>,
        children: Vec<Node>,
    },
    Dialog {
        state: String,
        title: Expr,
        message: Expr,
        children: Vec<Node>,
    },
    ConfirmationDialog {
        state: String,
        title: Expr,
        children: Vec<Node>,
    },
    RefreshControl {
        state: String,
        children: Vec<Node>,
        actions: Vec<Action>,
    },
    AppBottomBar {
        state: String,
        tint: Option<ColorExpression>,
        #[serde(default)]
        hide_when_pushed: bool,
        #[serde(default = "default_true")]
        reselect_to_root: bool,
        #[serde(default)]
        minimize_on_scroll: bool,
        tabs: Vec<BottomBarTab>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_bar: Option<Vec<Node>>,
    },
    PagePager {
        state: String,
        /// Optional write-only binding receiving the continuous page position.
        /// Values are fractional while scrolling and integral after settling.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress: Option<String>,
        #[serde(default = "default_true", skip_serializing_if = "is_true")]
        show_indicator: bool,
        pages: Vec<Vec<Node>>,
    },
    Toolbar {
        placement: ToolbarPlacement,
        children: Vec<Node>,
    },
    /// Repeats statically typed native child views over a dynamic array.
    ForEach {
        collection: Expr,
        item: String,
        index: String,
        children: Vec<Node>,
    },
    FastList {
        plan: Box<ListPlan>,
    },
    If {
        condition: Expr,
        then_body: Vec<Node>,
        else_body: Option<Vec<Node>>,
        transition: Option<ViewTransition>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transition_animation: Option<AnimationSpec>,
    },
    When {
        value: Expr,
        cases: Vec<WhenCase>,
        /// Optional fallback. `None` means the compiler proved all values are
        /// covered, allowing native exhaustive `switch` / `when` output.
        else_body: Option<Vec<Node>>,
        transition: Option<ViewTransition>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transition_animation: Option<AnimationSpec>,
    },
    /// Evaluates a selector expression once into a local immutable binding across
    /// one or more factored UI children whose branches shared structure.
    SelectionScope {
        binding: Option<String>,
        selector: Expr,
        value_type: Type,
        children: Vec<Node>,
    },
    Content,
    ComponentCall {
        name: String,
        arguments: Vec<(String, Expr)>,
        /// Optional typed handle for invoking this component's declared methods.
        #[serde(default)]
        component_ref: Option<Expr>,
        children: Option<Vec<Node>>,
    },
    NativeComponentCall {
        namespace: String,
        name: String,
        arguments: Vec<(String, Expr)>,
        /// Optional typed handle used to call the instance's declared methods.
        #[serde(default)]
        component_ref: Option<Expr>,
        children: Option<Vec<Node>>,
        event_handlers: Vec<NativeComponentEventHandler>,
    },
}

impl Node {
    /// Return the canonical shared UI semantics kind for this IR node.
    /// Keeping this mapping exhaustive makes every new node participate in
    /// component contract generation for both AOT backends and DevRuntime.
    pub const fn kind(&self) -> NodeKind {
        match self {
            Self::ViewInsets { .. } => NodeKind::ViewInsets,
            Self::SafeAreaInset { .. } => NodeKind::SafeAreaInset,
            Self::ScrollHeader { .. } => NodeKind::ScrollHeader,
            Self::Appearance { .. } => NodeKind::Appearance,
            Self::StatusBar { .. } => NodeKind::StatusBar,
            Self::Direction { .. } => NodeKind::Direction,
            Self::OnAppear { .. } => NodeKind::OnAppear,
            Self::OnDisappear { .. } => NodeKind::OnDisappear,
            Self::OnFocus { .. } => NodeKind::OnFocus,
            Self::OnBlur { .. } => NodeKind::OnBlur,
            Self::NavigationTitle(_) => NodeKind::NavigationTitle,
            Self::SharedTransition { .. } => NodeKind::SharedTransition,
            Self::OnActive { .. } => NodeKind::OnActive,
            Self::OnInactive { .. } => NodeKind::OnInactive,
            Self::OnBackground { .. } => NodeKind::OnBackground,
            Self::Layout { .. } => NodeKind::Layout,
            Self::ScrollView { .. } => NodeKind::ScrollView,
            Self::Form { .. } => NodeKind::Form,
            Self::FormSection { .. } => NodeKind::FormSection,
            Self::Text { .. } => NodeKind::Text,
            Self::ContentUnavailable { .. } => NodeKind::ContentUnavailable,
            Self::Spacer { .. } => NodeKind::Spacer,
            Self::Divider { .. } => NodeKind::Divider,
            Self::Shape { .. } => NodeKind::Shape,
            Self::Canvas { .. } => NodeKind::Canvas,
            Self::Button { .. } => NodeKind::Button,
            Self::TextInput { .. } => NodeKind::TextInput,
            Self::Switch { .. } => NodeKind::Switch,
            Self::Slider { .. } => NodeKind::Slider,
            Self::ProgressBar { .. } => NodeKind::ProgressBar,
            Self::ProgressRing { .. } => NodeKind::ProgressRing,
            Self::SegmentedControl { .. } => NodeKind::SegmentedControl,
            Self::Picker { .. } => NodeKind::Picker,
            Self::PickerDate { .. } => NodeKind::PickerDate,
            Self::Image { .. } => NodeKind::Image,
            Self::SystemIcon { .. } => NodeKind::SystemIcon,
            Self::FontIcon { .. } => NodeKind::FontIcon,
            Self::Icon { .. } => NodeKind::Icon,
            Self::LinearGradient { .. } => NodeKind::LinearGradient,
            Self::Pressable { .. } => NodeKind::Pressable,
            Self::NavigationStack { .. } => NodeKind::NavigationStack,
            Self::NavigationSplitView { .. } => NodeKind::NavigationSplitView,
            Self::NavigationLink { .. } => NodeKind::NavigationLink,
            Self::Link { .. } => NodeKind::Link,
            Self::Accessibility { .. } => NodeKind::Accessibility,
            Self::KeyboardAware { .. } => NodeKind::KeyboardAware,
            Self::BottomSheet { .. } => NodeKind::BottomSheet,
            Self::Dialog { .. } => NodeKind::Dialog,
            Self::ConfirmationDialog { .. } => NodeKind::ConfirmationDialog,
            Self::RefreshControl { .. } => NodeKind::RefreshControl,
            Self::AppBottomBar { .. } => NodeKind::AppBottomBar,
            Self::PagePager { .. } => NodeKind::PagePager,
            Self::Toolbar { .. } => NodeKind::Toolbar,
            Self::ForEach { .. } => NodeKind::ForEach,
            Self::FastList { .. } => NodeKind::FastList,
            Self::If { .. } => NodeKind::If,
            Self::When { .. } => NodeKind::When,
            Self::SelectionScope { .. } => NodeKind::SelectionScope,
            Self::Content => NodeKind::Content,
            Self::ComponentCall { .. } => NodeKind::ComponentCall,
            Self::NativeComponentCall { .. } => NodeKind::NativeComponentCall,
        }
    }
}

/// Dimensions whose typed expressions can be read in native measurement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeMeasurement {
    #[default]
    None,
    Width,
    Height,
    Both,
}

impl ShapeMeasurement {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextInputChange {
    pub parameter: String,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwitchChange {
    pub parameter: String,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SliderChange {
    pub parameter: String,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SliderEditingChanged {
    pub parameter: String,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyboardEventHandler {
    pub parameter: String,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FastListRefresh {
    pub state: String,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BottomBarTab {
    pub index: i32,
    pub label: StringExpression,
    #[serde(default)]
    pub comment: Option<String>,
    pub icon: Option<Expr>,
    pub badge: Option<StringExpression>,
    pub role: Option<String>,
    /// Optional `NavigationTitle` configuration declared inside this tab.
    #[serde(default)]
    pub navigation_title: Option<NavigationTitleConfig>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WhenCase {
    pub value: Expr,
    pub body: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SelectionCase {
    pub value: Expr,
    pub result: Expr,
    /// Optional pattern-variable name bound to the matched enum variant's
    /// payload inside `result` (payload-bearing enum dispatch).
    #[serde(default)]
    pub binding: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccessibilityRole {
    None,
    Button,
    Link,
    Header,
    Image,
}

/// Options shared by the flat (count- and collection-backed) list plans.
/// Every field is independently optional; only the plan variant decides
/// which bindings exist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ListCommon {
    pub axis: ListAxis,
    /// Whether rows are separated visually. Defaults to true for existing IR.
    #[serde(default = "default_true")]
    pub show_dividers: bool,
    /// Hide the horizontal native scroll indicator when present.
    #[serde(default)]
    pub hide_horizontal_scrollbar: bool,
    /// Hide the vertical native scroll indicator when present.
    #[serde(default)]
    pub hide_vertical_scrollbar: bool,
    /// Invert a flat vertical list so logical rows appear bottom-to-top.
    #[serde(default)]
    pub reverse_layout: bool,
    /// Snap flat vertical rows to exactly one viewport per page.
    #[serde(default)]
    pub page_snap: bool,
    pub item_extent: Option<f32>,
    /// Distance between adjacent items, in logical points/dp; defaults to zero.
    /// Grid axes apply the same gap horizontally and vertically.
    #[serde(default)]
    pub gap: NumberExpression,
    /// Whether the user can scroll this list. `None` preserves the default
    /// platform behavior; a present expression can react to application state.
    #[serde(default)]
    pub scroll_enabled: Option<BoolExpression>,
    /// Row index binding name (always `Int32`).
    pub index: String,
    pub key: Option<Expr>,
    /// Two-way binding for the leading visible data row.
    pub scroll_position: Option<String>,
    /// Optional typed imperative handle attached to this list instance.
    #[serde(default)]
    pub component_ref: Option<Expr>,
    pub children: Vec<Node>,
    pub on_end_reached: Option<Vec<Action>>,
    pub on_scroll: Option<Vec<Action>>,
    /// Fires when a user begins dragging a flat list; programmatic scrolls do not fire it.
    #[serde(default)]
    pub on_scroll_begin_drag: Option<Vec<Action>>,
    /// Drag-reorder callback for native flat collection lists.
    #[serde(default)]
    pub on_move: Option<FastListMove>,
    #[serde(default)]
    pub swipe_actions: Option<FastListSwipeActions>,
    pub sticky_header: Option<Vec<Node>>,
    pub refresh: Option<FastListRefresh>,
}

/// Callback payload for a flat-list row move. Indexes use zero-based logical
/// positions in the displayed rows, independent of reverse visual layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FastListMove {
    pub from: String,
    pub to: String,
    /// Whether native move affordances are enabled for the current list state.
    pub enabled: BoolExpression,
    pub actions: Vec<Action>,
}

/// Logical edge used by a FastList row's native swipe action tray.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FastListSwipeEdge {
    Leading,
    #[default]
    Trailing,
}

/// Native action tray configuration shared by SwiftUI and Compose.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FastListSwipeActions {
    #[serde(default)]
    pub edge: FastListSwipeEdge,
    #[serde(default)]
    pub allows_full_swipe: bool,
    pub children: Vec<Node>,
}

/// Options for the sectioned list plan. Sectioned lists always render
/// vertically and use `section_header` instead of `sticky_header`; they
/// support neither scroll observers nor a scroll position, so those fields
/// cannot be represented here at all.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectionedListCommon {
    /// Whether rows are separated visually. Defaults to true for existing IR.
    #[serde(default = "default_true")]
    pub show_dividers: bool,
    /// Hide the horizontal native scroll indicator when present.
    #[serde(default)]
    pub hide_horizontal_scrollbar: bool,
    /// Hide the vertical native scroll indicator when present.
    #[serde(default)]
    pub hide_vertical_scrollbar: bool,
    pub item_extent: Option<f32>,
    /// Vertical distance between adjacent rows, in logical points/dp; defaults to zero.
    #[serde(default)]
    pub gap: NumberExpression,
    /// Whether the user can scroll this list. `None` preserves the default
    /// platform behavior; a present expression can react to application state.
    #[serde(default)]
    pub scroll_enabled: Option<BoolExpression>,
    /// Row index binding name (always `Int32`).
    pub index: String,
    /// Optional typed imperative handle attached to this list instance.
    #[serde(default)]
    pub component_ref: Option<Expr>,
    pub key: Option<Expr>,
    pub children: Vec<Node>,
    pub section_header: Option<Vec<Node>>,
    #[serde(default)]
    pub swipe_actions: Option<FastListSwipeActions>,
    pub refresh: Option<FastListRefresh>,
}

/// A validated virtualized-list plan. Semantic lowering is the only
/// constructor: each variant carries exactly the bindings its source
/// provides, so renderers never unwrap optional bindings or re-dispatch on
/// the source shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ListPlan {
    Count {
        count: Expr,
        common: ListCommon,
    },
    Items {
        collection: Expr,
        element_type: Type,
        /// Row item binding name.
        item: String,
        common: ListCommon,
    },
    Sections {
        collection: Expr,
        element_type: Type,
        /// Section index binding name (always `Int32`).
        section: String,
        /// Row item binding name.
        item: String,
        common: SectionedListCommon,
    },
}

impl ListPlan {
    /// Whether row actions require the platform list surface and its gestures.
    /// Semantic lowering derives this from modifiers, not a user flag.
    pub fn uses_platform_list(&self) -> bool {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                (common.on_move.is_some() && common.axis == ListAxis::Vertical)
                    || common.swipe_actions.is_some()
            }
            ListPlan::Sections { common, .. } => common.swipe_actions.is_some(),
        }
    }

    /// Whether a flat list is laid out from its logical end toward its start.
    pub fn reverse_layout(&self) -> bool {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.reverse_layout
            }
            ListPlan::Sections { .. } => false,
        }
    }

    /// Whether flat vertical rows occupy and snap to the full viewport.
    pub fn page_snap(&self) -> bool {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => common.page_snap,
            ListPlan::Sections { .. } => false,
        }
    }

    /// Two-way binding for the leading visible row on a flat list.
    pub fn scroll_position(&self) -> Option<&str> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.scroll_position.as_deref()
            }
            ListPlan::Sections { .. } => None,
        }
    }

    /// Row children for analysis passes.
    pub fn children(&self) -> &[Node] {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => &common.children,
            ListPlan::Sections { common, .. } => &common.children,
        }
    }

    /// Row key expression, if any.
    pub fn key(&self) -> Option<&Expr> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => common.key.as_ref(),
            ListPlan::Sections { common, .. } => common.key.as_ref(),
        }
    }

    /// User-controlled scroll enablement expression, if explicitly provided.
    pub fn scroll_enabled(&self) -> Option<&BoolExpression> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.scroll_enabled.as_ref()
            }
            ListPlan::Sections { common, .. } => common.scroll_enabled.as_ref(),
        }
    }

    /// End-reached actions, if any. Sectioned lists cannot have them.
    pub fn on_end_reached(&self) -> Option<&[Action]> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.on_end_reached.as_deref()
            }
            ListPlan::Sections { .. } => None,
        }
    }

    /// Scroll actions, if any. Sectioned lists cannot have them.
    pub fn on_scroll(&self) -> Option<&[Action]> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.on_scroll.as_deref()
            }
            ListPlan::Sections { .. } => None,
        }
    }

    /// User drag-start actions, if any. Sectioned lists cannot have them.
    pub fn on_scroll_begin_drag(&self) -> Option<&[Action]> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.on_scroll_begin_drag.as_deref()
            }
            ListPlan::Sections { .. } => None,
        }
    }

    /// Native reorder callback for flat lists.
    pub fn on_move(&self) -> Option<&FastListMove> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.on_move.as_ref()
            }
            ListPlan::Sections { .. } => None,
        }
    }

    /// Sticky header content, if any. Sectioned lists use `section_header`.
    pub fn sticky_header(&self) -> Option<&[Node]> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.sticky_header.as_deref()
            }
            ListPlan::Sections { .. } => None,
        }
    }

    /// Section header content, if any. Only sectioned lists can have one.
    pub fn section_header(&self) -> Option<&[Node]> {
        match self {
            ListPlan::Count { .. } | ListPlan::Items { .. } => None,
            ListPlan::Sections { common, .. } => common.section_header.as_deref(),
        }
    }

    /// Native row swipe actions, if any.
    pub fn swipe_actions(&self) -> Option<&[Node]> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => common
                .swipe_actions
                .as_ref()
                .map(|swipe| swipe.children.as_slice()),
            ListPlan::Sections { common, .. } => common
                .swipe_actions
                .as_ref()
                .map(|swipe| swipe.children.as_slice()),
        }
    }

    /// Configuration for a native row swipe action tray, if present.
    pub fn swipe_action_configuration(&self) -> Option<&FastListSwipeActions> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.swipe_actions.as_ref()
            }
            ListPlan::Sections { common, .. } => common.swipe_actions.as_ref(),
        }
    }

    /// Pull-to-refresh state, if any.
    pub fn refresh(&self) -> Option<&FastListRefresh> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                common.refresh.as_ref()
            }
            ListPlan::Sections { common, .. } => common.refresh.as_ref(),
        }
    }

    /// Mutable slot for the pull-to-refresh state attached by refresh
    /// lowering after the plan is built.
    pub fn refresh_slot(&mut self) -> &mut Option<FastListRefresh> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => &mut common.refresh,
            ListPlan::Sections { common, .. } => &mut common.refresh,
        }
    }

    /// Row height override, if any.
    pub fn item_extent(&self) -> Option<f32> {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => common.item_extent,
            ListPlan::Sections { common, .. } => common.item_extent,
        }
    }

    /// Layout axis. Sectioned lists always lay out vertically.
    pub fn axis(&self) -> ListAxis {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => common.axis,
            ListPlan::Sections { .. } => ListAxis::Vertical,
        }
    }

    /// Row index binding name.
    pub fn index(&self) -> &str {
        match self {
            ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => &common.index,
            ListPlan::Sections { common, .. } => &common.index,
        }
    }
}

/// Validated member-access kind, computed once by semantic lowering from the
/// base type and member name. Renderers match on this instead of
/// re-deriving legality from `(base_type, name)` pairs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TuplePosition {
    First,
    Second,
    Third,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemberKind {
    /// `Pair.first`/`second`, `Triple.first`/`second`/`third`.
    TupleIndex(TuplePosition),
    /// Struct field access; carries the source field name.
    StructField(String),
    /// User-defined class property access; carries the source property name.
    ClassField(String),
    /// User-defined class-level immutable property access; carries the source property name.
    ClassStaticField(String),
    /// Native class property access; carries the source property name.
    PluginField(String),
    /// `NetworkResponse.statusCode`.
    NetworkStatusCode,
    /// `NetworkResponse.body`.
    NetworkBody,
    /// `Array<T>`, `Set<T>`, or `Map<K, V>.count`.
    CollectionCount,
    /// `Array<T>`, `Set<T>`, or `Map<K, V>.isEmpty`.
    CollectionIsEmpty,
    /// `String.trimmed` whitespace trimming property.
    StringTrimmed,
    /// `Signal<T>.value` reactive value property.
    SignalValue,
    /// `Result<T, E>.isSuccess` outcome check.
    ResultIsSuccess,
    /// `Result<T, E>.value` optional success value.
    ResultValue,
    /// `Result<T, E>.error` optional failure value.
    ResultError,
}

/// Validated `Network.fetch` / `Network.download` arguments. Every field is
/// required (defaults are applied by semantic lowering); `body` is `None`
/// when the argument was absent or the `Null` literal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetworkRequest {
    pub url: Box<Expr>,
    pub method: Box<Expr>,
    pub headers: Box<Expr>,
    pub timeout: Box<Expr>,
    pub cache_policy: Box<Expr>,
    pub follow_redirects: Box<Expr>,
    pub max_response_bytes: Box<Expr>,
    pub certificate_pins: Box<Expr>,
    pub body: Option<Box<Expr>>,
}

/// One value codec a generic plugin call must supply.
///
/// `ty` is the concrete type the call site bound; the backends name its
/// generated writer or reader from it. `decodes` distinguishes a read codec
/// from a write codec, matching the order of the codec parameters the
/// generated contract declares.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCodec {
    pub ty: Type,
    pub decodes: bool,
    /// This call binds named row metadata to one generated struct constructor.
    /// It uses a row-mapper factory, not the binary value codec.
    #[serde(default)]
    pub row_mapper: bool,
}

/// A core clock operation.
///
/// The two clocks are deliberately separate: `Now` is a wall clock that can
/// jump, so it is for *when* something happened, and `Monotonic` never moves
/// backwards, so it is for *how long* something took.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeMethod {
    /// `Time.now()`: milliseconds since the Unix epoch, UTC.
    Now,
    /// `Time.monotonic()`: nanoseconds from an arbitrary fixed origin. Only
    /// differences between two readings mean anything.
    Monotonic,
    /// `Time.elapsed(since:)`: nanoseconds elapsed since a monotonic reading.
    Elapsed,
    /// `Time.elapsedSeconds(since:)`: seconds elapsed since a monotonic reading.
    ElapsedSeconds,
    /// `Time.sleep(milliseconds:)`: suspends the caller.
    Sleep,
    /// `Time.iso8601(timestamp:)`: the UTC instant as an ISO 8601 string.
    Iso8601,
    /// `Time.iso8601ToMillis(text:)`: the inverse, or null when malformed.
    Iso8601ToMillis,
    /// `Time.startOfDay(timestamp:)`: local calendar start of the timestamp's day.
    StartOfDay,
    /// `Time.addCalendarDays(timestamp:days:)`: advances by local calendar days,
    /// preserving the wall-clock time across daylight-saving transitions.
    AddCalendarDays,
    /// `Time.localizedDate(timestamp:)`: local date formatted using native locale conventions.
    LocalizedDate,
    /// `Time.localizedLongDate(timestamp:, locale:)`: long local date using the app locale and native calendar/time zone.
    LocalizedLongDate,
    /// `Time.localizedTime(timestamp:)`: local time formatted using native locale conventions.
    LocalizedTime,
    /// `Time.localizedDateTime(timestamp:)`: local date and time formatted using native locale conventions.
    LocalizedDateTime,
    /// `Time.format(timestamp, pattern)`: formats a local timestamp with a shared Foundation/Java date pattern.
    Format,
    /// `Time.formatDuration(seconds)`: formats a non-negative duration as `mm:ss`.
    FormatDuration,
}

/// A core logging operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogMethod {
    Info,
    Warning,
    Error,
}

impl TimeMethod {
    /// The IDL-level name of the method, as `.nx` spells it.
    pub fn idl_name(self) -> &'static str {
        match self {
            TimeMethod::Now => "now",
            TimeMethod::Monotonic => "monotonic",
            TimeMethod::Elapsed => "elapsed",
            TimeMethod::ElapsedSeconds => "elapsedSeconds",
            TimeMethod::Sleep => "sleep",
            TimeMethod::Iso8601 => "iso8601",
            TimeMethod::Iso8601ToMillis => "iso8601ToMillis",
            TimeMethod::StartOfDay => "startOfDay",
            TimeMethod::AddCalendarDays => "addCalendarDays",
            TimeMethod::LocalizedDate => "localizedDate",
            TimeMethod::LocalizedLongDate => "localizedLongDate",
            TimeMethod::LocalizedTime => "localizedTime",
            TimeMethod::LocalizedDateTime => "localizedDateTime",
            TimeMethod::Format => "format",
            TimeMethod::FormatDuration => "formatDuration",
        }
    }
}

/// Validated permission query kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionOpKind {
    Status,
    Request,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ListAxis {
    Vertical,
    Horizontal,
    Grid { columns: u32 },
    AutoGrid { min_cell_width: u32 },
    Masonry { columns: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutKind {
    Column,
    Row,
    Stack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyboardType {
    Text,
    Number,
    Email,
    Phone,
    Url,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum AutofillType {
    Username,
    Password,
    OneTimeCode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ReturnKeyType {
    Done,
    Search,
    Send,
    Next,
}

/// Native, dynamic-type typography presets available to editable text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextInputFont {
    Body,
    Title3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Capitalization {
    None,
    Sentences,
    Words,
    Characters,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageScale {
    Fit,
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientDirection {
    TopToBottom,
    BottomToTop,
    LeadingToTrailing,
    TrailingToLeading,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ImageSource {
    Asset(String),
    RemoteUrl(Expr),
    LocalFile(Expr),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewStyle {
    pub alignment: Option<Alignment>,
    pub horizontal_arrangement: Option<HorizontalArrangement>,
    pub width: Option<DimensionExpression>,
    pub height: Option<DimensionExpression>,
    pub min_width: Option<DimensionExpression>,
    pub max_width: Option<DimensionExpression>,
    pub min_height: Option<DimensionExpression>,
    pub max_height: Option<DimensionExpression>,
    pub background: Option<ColorExpression>,
    pub corner_radius: Option<NumberExpression>,
    /// Optional radius applied to both bottom corners, overriding `corner_radius` there.
    #[serde(default)]
    pub corner_radius_bottom: Option<NumberExpression>,
    pub border_color: Option<ColorExpression>,
    pub border_width: Option<NumberExpression>,
    pub opacity: Option<NumberExpression>,
    pub effects: ViewEffects,
    pub animation: Option<AnimationSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marquee: Option<Box<MarqueeSpec>>,
}

impl ViewStyle {
    /// Whether the style has visual properties emitted through a native modifier.
    pub fn has_modifiers(&self) -> bool {
        self.width.is_some()
            || self.height.is_some()
            || self.min_width.is_some()
            || self.max_width.is_some()
            || self.min_height.is_some()
            || self.max_height.is_some()
            || self.background.is_some()
            || self.corner_radius.is_some()
            || self.corner_radius_bottom.is_some()
            || self.border_color.is_some()
            || self.border_width.is_some()
            || self.opacity.is_some()
            || self.effects.has_modifiers()
            || self.animation.is_some()
    }
}

/// Visual effects applied to one native view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewEffects {
    pub scale: Option<NumberExpression>,
    /// Vertical transform scale, independent from the uniform scale.
    #[serde(default)]
    pub scale_y: Option<NumberExpression>,
    /// Vertical offset in logical points/dp.
    #[serde(default)]
    pub offset_y: Option<NumberExpression>,
    pub rotation: Option<NumberExpression>,
    pub shadow: Option<ViewShadow>,
    pub blur: Option<NumberExpression>,
    pub clip_rounded: Option<f32>,
    pub z_index: Option<IntExpression>,
    pub glass: Option<ViewGlass>,
}

impl ViewEffects {
    pub fn has_modifiers(&self) -> bool {
        self.scale.is_some()
            || self.scale_y.is_some()
            || self.offset_y.is_some()
            || self.rotation.is_some()
            || self.shadow.is_some()
            || self.blur.is_some()
            || self.clip_rounded.is_some()
            || self.z_index.is_some()
            || self.glass.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewGlass {
    pub tint: Option<ColorExpression>,
    pub shape: GlassShape,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum GlassShape {
    Circle,
    Capsule,
    Rounded(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ButtonStyle {
    BorderedProminent,
    Bordered,
    Borderless,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ButtonSize {
    Small,
    Regular,
    Large,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ButtonShape {
    Capsule,
    Circle,
    Rounded(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PickerDateType {
    Date,
    Time,
    DateTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PickerDateStyle {
    Automatic,
    Graphical,
    Compact,
    Input,
    Wheel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PickerDateSelection {
    Single,
    Range,
}

/// Typed date/time picker options, kept behind one pointer in the node enum to
/// avoid inflating every IR node with picker-specific state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PickerDateProps {
    pub picker_type: PickerDateType,
    pub style: PickerDateStyle,
    pub selection: PickerDateSelection,
    pub timestamp_state: Option<String>,
    pub start_timestamp_state: Option<String>,
    pub end_timestamp_state: Option<String>,
    pub minimum: Option<Int64Expression>,
    pub maximum: Option<Int64Expression>,
    pub tint: Option<ColorExpression>,
    pub text_color: Option<ColorExpression>,
    pub background_color: Option<ColorExpression>,
    pub picker_background_color: Option<ColorExpression>,
    pub border_color: Option<ColorExpression>,
    pub border_width: Option<NumberExpression>,
    pub corner_radius: Option<NumberExpression>,
    pub locale: Option<StringExpression>,
    pub time_zone: Option<StringExpression>,
    pub is_24_hour: Option<BoolExpression>,
    pub enabled: Option<BoolExpression>,
    pub accessibility_label: Option<StringExpression>,
}

/// Static rounded-rectangle shadow parameters shared by SwiftUI and Compose.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewShadow {
    pub radius: NumberExpression,
    pub x: NumberExpression,
    pub y: NumberExpression,
    pub color: ColorExpression,
}

/// Container-owned motion. Direction is inferred from Row/Column, not authored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarqueeSpec {
    pub speed: f64,
    pub gap: f64,
    pub delay: f64,
    /// Symmetric viewport alpha-mask length in logical units; zero disables it.
    pub edge_fade: f64,
    pub playing: Box<Expr>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum AnimationSpec {
    Spring {
        response: f32,
        damping: f32,
    },
    Tween {
        duration: f64,
        delay: f64,
        easing: AnimationEasing,
    },
    EaseIn,
    EaseOut,
    EaseInOut,
    Linear,
}

/// Route-level motion preset. `Native` explicitly restores platform behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavigationTransitionPreset {
    Native,
    Fade,
    Slide,
    Zoom,
}

/// Matching semantics for a native shared transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SharedTransitionKind {
    /// The same visual element moves between destinations.
    Element,
    /// Different content morphs within matching bounds.
    Container,
}

/// Timing curve used by a fixed-duration native tween.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum AnimationEasing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    CubicBezier { x1: f32, y1: f32, x2: f32, y2: f32 },
}

/// Native appearance/removal effect for a conditional view block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewTransition {
    Fade,
    FadeSlideFromTop,
    SlideFromBottom,
    SlideFromLeft,
    SlideFromRight,
    Scale,
}

/// Cross-axis alignment for a native row or column layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Alignment {
    Start,
    Center,
    End,
}

/// Main-axis placement for children in a horizontal `Row`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HorizontalArrangement {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolbarPlacement {
    Leading,
    Trailing,
}

/// Native navigation title presentation shared by SwiftUI and Material 3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavigationTitleMode {
    /// Keep the title on the same row as the back control.
    #[default]
    Inline,
    /// Use a large title that collapses as the screen scrolls.
    Large,
}

/// Horizontal placement for an inline navigation title.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavigationTitleAlignment {
    /// Use the platform's native inline title placement.
    #[default]
    Automatic,
    /// Start the title immediately after the native back control.
    Leading,
    /// Use the platform's centered inline-title layout.
    Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorValue {
    Static(Color),
    Adaptive { light: Color, dark: Color },
}

/// A property value that is either emitted as a compile-time native value or
/// evaluated from a typed Nexa expression while the same node is mounted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PropertyValue<T> {
    Static(T),
    /// Heap-backed so optional dynamic values do not inflate every IR `Node`.
    Dynamic(Box<Expr>),
}

impl<T> PropertyValue<T> {
    pub fn as_static(&self) -> Option<&T> {
        match self {
            Self::Static(value) => Some(value),
            Self::Dynamic(_) => None,
        }
    }

    pub fn dynamic_expr(&self) -> Option<&Expr> {
        match self {
            Self::Static(_) => None,
            Self::Dynamic(expr) => Some(expr),
        }
    }

    pub fn is_dynamic(&self) -> bool {
        matches!(self, Self::Dynamic(_))
    }

    pub fn map_static<U>(self, f: impl FnOnce(T) -> U) -> PropertyValue<U> {
        match self {
            Self::Static(value) => PropertyValue::Static(f(value)),
            Self::Dynamic(expr) => PropertyValue::Dynamic(expr),
        }
    }
}

impl<T: Default> Default for PropertyValue<T> {
    fn default() -> Self {
        Self::Static(T::default())
    }
}

fn default_true_bool_expr() -> BoolExpression {
    BoolExpression::Static(true)
}

/// Native color supplied as a constant or a runtime hexadecimal expression.
pub type ColorExpression = PropertyValue<ColorValue>;

/// Numeric UI value supplied as a constant (`f32`) or a runtime numeric expression.
pub type NumberExpression = PropertyValue<f32>;

/// Double-precision floating UI value supplied as a constant (`f64`) or a runtime expression.
pub type Float64Expression = PropertyValue<f64>;

/// Signed 32-bit integer UI value supplied as a constant or a runtime expression.
pub type IntExpression = PropertyValue<i32>;

/// Signed 64-bit integer UI value supplied as a constant or a runtime expression.
pub type Int64Expression = PropertyValue<i64>;

/// String UI value supplied as a constant or a runtime expression.
pub type StringExpression = PropertyValue<String>;

/// Layout dimension UI value supplied as a static `Dimension` or a runtime numeric expression.
pub type DimensionExpression = PropertyValue<Dimension>;

impl From<f32> for PropertyValue<f32> {
    fn from(value: f32) -> Self {
        Self::Static(value)
    }
}

impl From<f64> for PropertyValue<f64> {
    fn from(value: f64) -> Self {
        Self::Static(value)
    }
}

impl From<i32> for PropertyValue<i32> {
    fn from(value: i32) -> Self {
        Self::Static(value)
    }
}

impl From<i64> for PropertyValue<i64> {
    fn from(value: i64) -> Self {
        Self::Static(value)
    }
}

impl From<bool> for PropertyValue<bool> {
    fn from(value: bool) -> Self {
        Self::Static(value)
    }
}

impl From<String> for PropertyValue<String> {
    fn from(value: String) -> Self {
        Self::Static(value)
    }
}

impl From<&str> for PropertyValue<String> {
    fn from(value: &str) -> Self {
        Self::Static(value.to_owned())
    }
}

impl From<Dimension> for PropertyValue<Dimension> {
    fn from(value: Dimension) -> Self {
        Self::Static(value)
    }
}

impl<T: Clone> From<&PropertyValue<T>> for PropertyValue<T> {
    fn from(value: &PropertyValue<T>) -> Self {
        value.clone()
    }
}

/// Boolean UI value supplied as a constant or a runtime boolean expression.
pub type BoolExpression = PropertyValue<bool>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub alignment: Option<TextAlignment>,
    pub color: Option<ColorExpression>,
    pub font_size: Option<NumberExpression>,
    #[serde(default)]
    pub font_style: Option<TextFontStyle>,
    #[serde(default)]
    pub font_design: Option<TextFontDesign>,
    /// Optional registered native font family shared by generated iOS and Android targets.
    #[serde(default)]
    pub font_family: Option<String>,
    pub font_weight: Option<FontWeight>,
    pub opacity: Option<NumberExpression>,
    pub effects: ViewEffects,
    pub line_limit: Option<IntExpression>,
    pub line_height: Option<NumberExpression>,
    pub letter_spacing: Option<NumberExpression>,
    #[serde(default)]
    pub strikethrough: BoolExpression,
    #[serde(default)]
    pub italic: BoolExpression,
    #[serde(default)]
    pub underline: BoolExpression,
    pub selectable: bool,
    /// Generic timed word reveal rendered by the platform text primitive.
    ///
    /// The segment element stays a declared app struct in AOT output. Both
    /// native backends read its fields through statically generated accessors;
    /// DevRuntime serializes the same expressions with the Text node.
    #[serde(default)]
    pub reveal: Option<Box<TextReveal>>,
    /// Digit-by-digit rolling number presentation, when this Text node was
    /// lowered from the NumberFlow component.
    #[serde(default)]
    pub number_flow: Option<Box<NumberFlow>>,
}

/// Localized formatting and native digit-roll behavior for NumberFlow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NumberFlow {
    pub format: NumberFlowFormat,
    pub currency_code: Option<String>,
    pub minimum_fraction_digits: Option<u8>,
    pub maximum_fraction_digits: Option<u8>,
    pub animation: AnimationSpec,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberFlowFormat {
    #[default]
    Number,
    Currency,
    Percent,
    Compact,
}

/// Shared timing inputs for reusable text reveal effects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextReveal {
    pub segments: Expr,
    pub segment_type: Type,
    pub position: Expr,
    pub is_active: Expr,
    pub is_playing: Expr,
    pub reveal_enabled: Expr,
    pub seek_revision: Expr,
    pub dim_opacity: f32,
    pub lead_time: f32,
    pub target_offset: f32,
    pub smoothing_duration: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FontWeight {
    Normal,
    Medium,
    Semibold,
    Bold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextFontStyle {
    LargeTitle,
    Title,
    Title2,
    Title3,
    Headline,
    Subheadline,
    Body,
    Callout,
    Footnote,
    Caption,
    Caption2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextFontDesign {
    Default,
    Serif,
    Rounded,
    Monospaced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlignment {
    Leading,
    Center,
    Trailing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    Expression(Expr),
    /// Pushes a statically resolved screen route from any foreground action.
    NavigationPush {
        destination: ScreenId,
        arguments: Vec<Expr>,
        #[serde(default)]
        presentation: NavigationPresentation,
        #[serde(default)]
        detents: Vec<f32>,
        #[serde(default)]
        transition: Option<NavigationTransitionPreset>,
        #[serde(default)]
        animation: Option<AnimationSpec>,
    },
    /// Returns to the previous route when the current screen has one.
    NavigationBack,
    /// Returns a typed result from a screen to the awaiting caller and pops/dismisses.
    NavigationBackWithResult {
        value: Expr,
    },
    /// Canonical Navigation v2 command.
    NavigationCommand(Box<NavigationCommand>),
    /// Immutable binding scoped to the current action block.
    Let {
        name: String,
        ty: Type,
        value: Expr,
    },
    /// Function return, including returns nested in control-flow actions.
    Return {
        value: Expr,
    },
    Assign {
        name: String,
        value: Expr,
    },
    NativePropertyAssign {
        receiver: Expr,
        property: String,
        value: Expr,
    },
    NativeEventSubscribe {
        receiver: Expr,
        property: String,
        parameters: Vec<String>,
        actions: Vec<Action>,
    },
    NetworkStatusSubscribe {
        parameter: String,
        actions: Vec<Action>,
    },
    CollectionMutation {
        name: String,
        operation: CollectionMutation,
        arguments: Vec<Expr>,
    },
    TaskLaunch {
        handle: Option<String>,
        executor: TaskExecutor,
        actions: Vec<Action>,
    },
    TaskCancel {
        handle: String,
    },
    /// Runs state updates in one native animation transaction.
    WithAnimation {
        animation: AnimationSpec,
        animated_states: Vec<String>,
        actions: Vec<Action>,
    },
    If {
        condition: Expr,
        then_branch: Vec<Action>,
        else_branch: Option<Vec<Action>>,
    },
    For {
        name: String,
        iterable: Expr,
        body: Vec<Action>,
    },
    ForMap {
        key_name: String,
        value_name: String,
        iterable: Expr,
        body: Vec<Action>,
    },
    While {
        condition: Expr,
        body: Vec<Action>,
    },
    TryCatch {
        body: Vec<Action>,
        error_catches: Vec<ErrorCatchArm>,
        catch_body: Option<Vec<Action>>,
    },
    Break,
    Continue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskExecutor {
    Main,
    Background,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ErrorCatchArm {
    pub namespace: String,
    pub error_type: String,
    pub variant: String,
    /// Each payload binding stores its local name, IDL property name, and type.
    pub parameters: Vec<(String, String, Type)>,
    pub body: Vec<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectionMutation {
    ArrayAppend,
    ArrayRemoveAt,
    ArrayMove,
    /// Moves an item in an order-preserving visible subset while keeping
    /// items outside that subset in their existing backing-array slots.
    ArrayMoveSubset,
    SetInsert,
    SetRemove,
    MapSet,
    MapRemove,
    MapClear,
    /// Replaces a whole collection state with a new value.
    ///
    /// A collection state is a snapshot-state collection on Kotlin, so the
    /// value cannot simply be reassigned: the contents are replaced instead.
    /// The distinction lives in the IR so each backend spells it the way its
    /// platform requires, and so the hot-reload interpreter applies the same
    /// semantics as generated code.
    Replace,
}

impl Expr {
    /// Whether this expression is a call that can throw at runtime and must
    /// be awaited with error propagation (`try await` in Swift). This is the
    /// single source of truth shared by `await` rendering and throwing-call
    /// analysis; the call shapes themselves carry no flags to misread.
    pub fn is_throwing_call(&self) -> bool {
        matches!(
            self,
            Expr::Located { expression, .. } if expression.is_throwing_call()
        ) || matches!(
            self,
            Expr::NativeCall {
                is_throwing: true,
                ..
            } | Expr::Call {
                is_throwing: true,
                ..
            } | Expr::NetworkFetch(_)
                | Expr::NetworkDownload { .. }
                | Expr::FileReadText { .. }
                | Expr::FileReadBytes { .. }
                | Expr::FileWriteText { .. }
                | Expr::FileWriteBytes { .. }
                | Expr::FileDelete { .. }
                | Expr::TimeCall {
                    method: TimeMethod::Sleep,
                    ..
                }
                | Expr::TryAwait(_)
        )
    }
}

#[cfg(test)]
mod state_tests {
    use super::{Expr, Plugin, State, Type};

    #[test]
    fn plugin_abi_defaults_to_one_without_the_field() {
        let legacy: Plugin = serde_json::from_value(
            serde_json::json!({"namespace": "Video", "idl_path": "video.nxid"}),
        )
        .expect("legacy plugin JSON without abi deserializes");
        assert_eq!(legacy.abi, 1);
        let declared: Plugin = serde_json::from_value(
            serde_json::json!({"namespace": "Video", "idl_path": "video.nxid", "abi": 3}),
        )
        .expect("plugin JSON with abi deserializes");
        assert_eq!(declared.abi, 3);
        assert_eq!(
            Plugin::new("Video".to_owned(), "video.nxid".to_owned()).abi,
            1
        );
    }

    #[test]
    fn recognizes_immutable_native_class_instances_for_view_storage() {
        let class = Type::Plugin {
            namespace: "Video".to_owned(),
            name: "VideoPlayer".to_owned(),
        };
        let binding = State {
            name: "player".to_owned(),
            ty: class.clone(),
            initial: Expr::Call {
                name: "VideoPlayer".to_owned(),
                arguments: Vec::new(),
                return_type: class,
                is_async: false,
                is_throwing: false,
                is_constructor: true,
            },
            mutable: false,
            derived: false,
        };

        assert!(binding.is_native_class_instance_binding());
    }

    #[test]
    fn recognizes_mutable_native_class_constructors_without_marking_them_immutable() {
        let class = Type::Plugin {
            namespace: "Video".to_owned(),
            name: "VideoPlayer".to_owned(),
        };
        let binding = State {
            name: "player".to_owned(),
            ty: class.clone(),
            initial: Expr::Call {
                name: "VideoPlayer".to_owned(),
                arguments: Vec::new(),
                return_type: class,
                is_async: false,
                is_throwing: false,
                is_constructor: true,
            },
            mutable: true,
            derived: false,
        };

        assert!(binding.is_native_class_constructor_binding());
        assert!(!binding.is_native_class_instance_binding());
    }

    #[test]
    fn does_not_treat_enum_values_as_native_class_instances() {
        let binding = State {
            name: "state".to_owned(),
            ty: Type::Plugin {
                namespace: "Video".to_owned(),
                name: "PlayerState".to_owned(),
            },
            initial: Expr::EnumValue {
                enum_name: "PlayerState".to_owned(),
                case_name: "idle".to_owned(),
            },
            mutable: false,
            derived: false,
        };

        assert!(!binding.is_native_class_instance_binding());
    }

    #[test]
    fn recognizes_user_class_constructors_as_native_class_instance_bindings() {
        let class = Type::Class {
            name: "NoteStore".to_owned(),
            fields: Vec::new(),
            constructor_parameter_count: 0,
        };
        let binding = State {
            name: "store".to_owned(),
            ty: class.clone(),
            initial: Expr::Call {
                name: "NoteStore".to_owned(),
                arguments: Vec::new(),
                return_type: class,
                is_async: false,
                is_throwing: false,
                is_constructor: true,
            },
            mutable: false,
            derived: false,
        };

        assert!(binding.is_native_class_instance_binding());
    }
}
