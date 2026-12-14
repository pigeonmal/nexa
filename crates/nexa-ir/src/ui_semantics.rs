//! Canonical wire and identity names for typed UI semantics.
//!
//! The IR remains the source of truth for property types and values. These
//! catalogs centralize the names and tree slots shared by DevRuntime and the
//! native backends.

mod component_contract;
pub use component_contract::{
    BUILTIN_COMPONENT_OWNERSHIP, BuiltinComponentLowering, BuiltinComponentOwnership,
    COMPONENT_CONTRACT_VERSION, ComponentAccessibility, ComponentAnimation, ComponentAxisKind,
    ComponentAxisParameters, ComponentContract, ComponentIdentity, ComponentLayout,
    ComponentLifecycle, ComponentNativeStrategy, ComponentPlanKind, NativeArgument,
    NativeChildSlot, NativeDependencyPolicy, NativeEffectiveDefault, NativeEffectiveDefaultEntry,
    NativeEventBinding, NativeModifierStage, component_contract, fast_list_axis_strategy,
    fast_list_strategy,
};

macro_rules! define_kind_catalog {
    ($name:ident { $($variant:ident => ($wire:literal, $swift:literal, $kotlin:literal)),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn wire_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }

            pub const fn swift_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $swift),+
                }
            }

            pub const fn kotlin_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $kotlin),+
                }
            }
        }
    };
}

define_kind_catalog! {
    NodeKind {
        Layout => ("Layout", "layout", "LAYOUT"),
        Column => ("Column", "column", "COLUMN"),
        Row => ("Row", "row", "ROW"),
        Stack => ("Stack", "stack", "STACK"),
        ViewInsets => ("ViewInsets", "viewInsets", "VIEW_INSETS"),
        SafeAreaInset => ("SafeAreaInset", "safeAreaInset", "SAFE_AREA_INSET"),
        ScrollHeader => ("ScrollHeader", "scrollHeader", "SCROLL_HEADER"),
        StatusBar => ("StatusBar", "statusBar", "STATUS_BAR"),
        Direction => ("Direction", "direction", "DIRECTION"),
        Appearance => ("Appearance", "appearance", "APPEARANCE"),
        OnAppear => ("OnAppear", "onAppear", "ON_APPEAR"),
        OnDisappear => ("OnDisappear", "onDisappear", "ON_DISAPPEAR"),
        OnFocus => ("OnFocus", "onFocus", "ON_FOCUS"),
        OnBlur => ("OnBlur", "onBlur", "ON_BLUR"),
        OnActive => ("OnActive", "onActive", "ON_ACTIVE"),
        OnInactive => ("OnInactive", "onInactive", "ON_INACTIVE"),
        OnBackground => ("OnBackground", "onBackground", "ON_BACKGROUND"),
        NavigationTitle => ("NavigationTitle", "navigationTitle", "NAVIGATION_TITLE"),
        SharedTransition => ("SharedTransition", "sharedTransition", "SHARED_TRANSITION"),
        ScrollView => ("ScrollView", "scrollView", "SCROLL_VIEW"),
        Form => ("Form", "form", "FORM"),
        FormSection => ("FormSection", "formSection", "FORM_SECTION"),
        Toolbar => ("Toolbar", "toolbar", "TOOLBAR"),
        Text => ("Text", "text", "TEXT"),
        ContentUnavailable => ("ContentUnavailable", "contentUnavailable", "CONTENT_UNAVAILABLE"),
        Button => ("Button", "button", "BUTTON"),
        TextInput => ("TextInput", "textInput", "TEXT_INPUT"),
        Switch => ("Switch", "switchNode", "SWITCH"),
        Slider => ("Slider", "slider", "SLIDER"),
        ProgressBar => ("ProgressBar", "progressBar", "PROGRESS_BAR"),
        ProgressRing => ("ProgressRing", "progressRing", "PROGRESS_RING"),
        SegmentedControl => ("SegmentedControl", "segmentedControl", "SEGMENTED_CONTROL"),
        Picker => ("Picker", "picker", "PICKER"),
        PickerDate => ("PickerDate", "pickerDate", "PICKER_DATE"),
        Image => ("Image", "image", "IMAGE"),
        SystemIcon => ("SystemIcon", "systemIcon", "SYSTEM_ICON"),
        FontIcon => ("FontIcon", "fontIcon", "FONT_ICON"),
        Icon => ("Icon", "icon", "ICON"),
        LinearGradient => ("LinearGradient", "linearGradient", "LINEAR_GRADIENT"),
        Pressable => ("Pressable", "pressable", "PRESSABLE"),
        NavigationStack => ("NavigationStack", "navigationStack", "NAVIGATION_STACK"),
        NavigationSplitView => ("NavigationSplitView", "navigationSplitView", "NAVIGATION_SPLIT_VIEW"),
        NavigationLink => ("NavigationLink", "navigationLink", "NAVIGATION_LINK"),
        Link => ("Link", "link", "LINK"),
        Accessibility => ("Accessibility", "accessibility", "ACCESSIBILITY"),
        KeyboardAware => ("KeyboardAware", "keyboardAware", "KEYBOARD_AWARE"),
        BottomSheet => ("BottomSheet", "bottomSheet", "BOTTOM_SHEET"),
        Dialog => ("Dialog", "dialog", "DIALOG"),
        ConfirmationDialog => ("ConfirmationDialog", "confirmationDialog", "CONFIRMATION_DIALOG"),
        RefreshControl => ("RefreshControl", "refreshControl", "REFRESH_CONTROL"),
        AppBottomBar => ("AppBottomBar", "appBottomBar", "APP_BOTTOM_BAR"),
        PagePager => ("PagePager", "pagePager", "PAGE_PAGER"),
        ForEach => ("ForEach", "forEach", "FOR_EACH"),
        FastList => ("FastList", "fastList", "FAST_LIST"),
        If => ("If", "ifNode", "IF"),
        When => ("When", "whenNode", "WHEN"),
        SelectionScope => ("SelectionScope", "selectionScope", "SELECTION_SCOPE"),
        Content => ("Content", "content", "CONTENT"),
        Spacer => ("Spacer", "spacer", "SPACER"),
        Divider => ("Divider", "divider", "DIVIDER"),
        Shape => ("Shape", "shape", "SHAPE"),
        Canvas => ("Canvas", "canvas", "CANVAS"),
        ComponentCall => ("ComponentCall", "componentCall", "COMPONENT_CALL"),
        NativeComponentCall => ("NativeComponentCall", "nativeComponentCall", "NATIVE_COMPONENT_CALL")
    }
}

// Native rendering family shared by the generated backends and DevRuntime.
// The family is a routing hint only: each backend still emits or calls its
// concrete native primitive, while the exhaustive mapping keeps both paths
// aligned as node kinds are added.
define_kind_catalog! {
    NodeRenderFamily {
        Structural => ("Structural", "structural", "STRUCTURAL"),
        Layout => ("Layout", "layout", "LAYOUT"),
        Text => ("Text", "text", "TEXT"),
        Geometry => ("Geometry", "geometry", "GEOMETRY"),
        Control => ("Control", "control", "CONTROL"),
        List => ("List", "list", "LIST"),
        Collection => ("Collection", "collection", "COLLECTION"),
        Navigation => ("Navigation", "navigation", "NAVIGATION"),
        Plugin => ("Plugin", "plugin", "PLUGIN"),
        Lifecycle => ("Lifecycle", "lifecycle", "LIFECYCLE")
    }
}

// Stable structural child slots shared by development identity paths and
// native runtime schemas. Indexed variants use these names as prefixes.
define_kind_catalog! {
    ChildGroupKind {
        Body => ("body", "body", "BODY"),
        SafeAreaContent => ("safeAreaContent", "safeAreaContent", "SAFE_AREA_CONTENT"),
        Header => ("header", "header", "HEADER"),
        Sidebar => ("sidebar", "sidebar", "SIDEBAR"),
        Detail => ("detail", "detail", "DETAIL"),
        NavigationTitleContent => ("navigationTitleContent", "navigationTitleContent", "NAVIGATION_TITLE_CONTENT"),
        NavigationTitleToolbar => ("navigationTitleToolbar", "navigationTitleToolbar", "NAVIGATION_TITLE_TOOLBAR"),
        Toolbar => ("toolbar", "toolbar", "TOOLBAR"),
        ContextMenu => ("contextMenu", "contextMenu", "CONTEXT_MENU"),
        StickyHeader => ("stickyHeader", "stickyHeader", "STICKY_HEADER"),
        SectionHeader => ("sectionHeader", "sectionHeader", "SECTION_HEADER"),
        SwipeActions => ("swipeActions", "swipeActions", "SWIPE_ACTIONS"),
        Then => ("then", "then", "THEN"),
        Else => ("else", "elseBranch", "ELSE"),
        Case => ("case", "caseGroup", "CASE"),
        Tab => ("tab", "tab", "TAB"),
        CustomBar => ("custom_bar", "customBar", "CUSTOM_BAR"),
        Page => ("page", "page", "PAGE"),
        Content => ("content", "content", "CONTENT")
    }
}

// Layout strategies are serialized inside `Node::Layout`, so they are distinct
// from the outer node identity catalog.
define_kind_catalog! {
    LayoutKind {
        Column => ("Column", "column", "COLUMN"),
        Row => ("Row", "row", "ROW"),
        Stack => ("Stack", "stack", "STACK")
    }
}

// Wire keys belonging to a native shape node. Keep these beside the typed
// property schema so both debug hosts decode the same property contract.
define_kind_catalog! {
    ShapeProperty {
        Shape => ("shape", "shape", "SHAPE"),
        Width => ("width", "width", "WIDTH"),
        Height => ("height", "height", "HEIGHT"),
        Fill => ("fill", "fill", "FILL"),
        OffsetX => ("offset_x", "offsetX", "OFFSET_X"),
        OffsetY => ("offset_y", "offsetY", "OFFSET_Y"),
        Measurement => ("measurement", "measurement", "MEASUREMENT"),
        Animation => ("animation", "animation", "ANIMATION")
    }
}

define_kind_catalog! {
    ForEachProperty {
        Collection => ("collection", "collection", "COLLECTION"),
        Item => ("item", "item", "ITEM"),
        Index => ("index", "index", "INDEX"),
        Children => ("children", "children", "CHILDREN")
    }
}

define_kind_catalog! {
    LayoutProperty {
        Kind => ("kind", "kind", "KIND"),
        Gap => ("gap", "gap", "GAP"),
        Style => ("style", "style", "STYLE"),
        Children => ("children", "children", "CHILDREN")
    }
}

define_kind_catalog! {
    TextProperty {
        Value => ("value", "value", "VALUE"),
        Style => ("style", "style", "STYLE")
    }
}

define_kind_catalog! {
    ButtonProperty {
        Label => ("label", "label", "LABEL"),
        Icon => ("icon", "icon", "ICON"),
        Loading => ("loading", "loading", "LOADING"),
        Disabled => ("disabled", "disabled", "DISABLED"),
        Style => ("style", "style", "STYLE"),
        Size => ("size", "size", "SIZE"),
        Shape => ("shape", "shape", "SHAPE"),
        Tint => ("tint", "tint", "TINT"),
        Glass => ("glass", "glass", "GLASS"),
        AccessibilityLabel => ("accessibility_label", "accessibilityLabel", "ACCESSIBILITY_LABEL"),
        Actions => ("actions", "actions", "ACTIONS")
    }
}

/// Typed wire-level property metadata for a built-in node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyValueType {
    Expression,
    String,
    OptionalString,
    OptionalStringExpression,
    NodeList,
    OptionalNodeList,
    NamedExpressionArguments,
    NativeEventHandlerList,
    StringList,
    ExpressionList,
    Float32List,
    ColorExpressionList,
    IconGlyphLayerList,
    CanvasDrawList,
    BottomBarTabList,
    PickerDateProps,
    WhenCaseList,
    BoolExpression,
    Float64Expression,
    IntExpression,
    OptionalIntExpression,
    OptionalInt32,
    Int64Expression,
    OptionalInt64Expression,
    ScreenId,
    OptionalFloat32,
    OptionalNumberExpression,
    OptionalActionList,
    OptionalEnumValue,
    OptionalTextInputFont,
    OptionalTextInputChange,
    OptionalSwitchChange,
    OptionalSliderChange,
    OptionalSliderEditingChanged,
    OptionalProgressBarStyle,
    OptionalProgressRingStyle,
    ListPlan,
    LayoutKind,
    ViewStyle,
    TextStyle,
    ButtonStyle,
    ButtonSize,
    ButtonShape,
    Float32,
    NumberExpression,
    EdgeInsets,
    OptionalEdgeInsets,
    OptionalDimensionExpression,
    ImageSource,
    ImageScale,
    SystemIcon,
    GradientDirection,
    StatusBarConfig,
    DirectionConfig,
    NavigationTitleConfig,
    NavigationTitleMode,
    NavigationTitleAlignment,
    NavigationTransitionPreset,
    OptionalNavigationTransitionPreset,
    ViewTransition,
    OptionalViewTransition,
    KeyboardDismissMode,
    KeyboardBehavior,
    OptionalKeyboardEventHandler,
    AccessibilityRole,
    SharedTransitionKind,
    NavigationPresentation,
    ToolbarPlacement,
    Type,
    SafeAreaInsetPlan,
    ScrollHeaderPlan,
    EnumValue,
    OptionalBoolean,
    Boolean,
    ColorValue,
    ColorExpression,
    OptionalExpression,
    OptionalBoolExpression,
    OptionalButtonStyle,
    OptionalButtonSize,
    OptionalButtonShape,
    OptionalColorExpression,
    ActionList,
    ShapeMeasurement,
    OptionalAnimationSpec,
}

impl PropertyValueType {
    pub const ALL: &'static [Self] = &[
        Self::Expression,
        Self::String,
        Self::OptionalString,
        Self::OptionalStringExpression,
        Self::NodeList,
        Self::OptionalNodeList,
        Self::NamedExpressionArguments,
        Self::NativeEventHandlerList,
        Self::StringList,
        Self::ExpressionList,
        Self::Float32List,
        Self::ColorExpressionList,
        Self::IconGlyphLayerList,
        Self::CanvasDrawList,
        Self::BottomBarTabList,
        Self::PickerDateProps,
        Self::WhenCaseList,
        Self::BoolExpression,
        Self::Float64Expression,
        Self::IntExpression,
        Self::OptionalIntExpression,
        Self::OptionalInt32,
        Self::Int64Expression,
        Self::OptionalInt64Expression,
        Self::ScreenId,
        Self::OptionalFloat32,
        Self::OptionalNumberExpression,
        Self::OptionalActionList,
        Self::OptionalEnumValue,
        Self::OptionalTextInputFont,
        Self::OptionalTextInputChange,
        Self::OptionalSwitchChange,
        Self::OptionalSliderChange,
        Self::OptionalSliderEditingChanged,
        Self::OptionalProgressBarStyle,
        Self::OptionalProgressRingStyle,
        Self::ListPlan,
        Self::LayoutKind,
        Self::ViewStyle,
        Self::TextStyle,
        Self::ButtonStyle,
        Self::ButtonSize,
        Self::ButtonShape,
        Self::Float32,
        Self::NumberExpression,
        Self::EdgeInsets,
        Self::OptionalEdgeInsets,
        Self::OptionalDimensionExpression,
        Self::ImageSource,
        Self::ImageScale,
        Self::SystemIcon,
        Self::GradientDirection,
        Self::StatusBarConfig,
        Self::DirectionConfig,
        Self::NavigationTitleConfig,
        Self::NavigationTitleMode,
        Self::NavigationTitleAlignment,
        Self::NavigationTransitionPreset,
        Self::OptionalNavigationTransitionPreset,
        Self::ViewTransition,
        Self::OptionalViewTransition,
        Self::KeyboardDismissMode,
        Self::KeyboardBehavior,
        Self::OptionalKeyboardEventHandler,
        Self::AccessibilityRole,
        Self::SharedTransitionKind,
        Self::NavigationPresentation,
        Self::ToolbarPlacement,
        Self::Type,
        Self::SafeAreaInsetPlan,
        Self::ScrollHeaderPlan,
        Self::EnumValue,
        Self::OptionalBoolean,
        Self::Boolean,
        Self::ColorValue,
        Self::ColorExpression,
        Self::OptionalExpression,
        Self::OptionalBoolExpression,
        Self::OptionalButtonStyle,
        Self::OptionalButtonSize,
        Self::OptionalButtonShape,
        Self::OptionalColorExpression,
        Self::ActionList,
        Self::ShapeMeasurement,
        Self::OptionalAnimationSpec,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Expression => "Expr",
            Self::String => "String",
            Self::OptionalString => "Option<String>",
            Self::OptionalStringExpression => "Option<StringExpression>",
            Self::NodeList => "Array<Node>",
            Self::OptionalNodeList => "Option<Array<Node>>",
            Self::NamedExpressionArguments => "Array<(String, Expr)>",
            Self::NativeEventHandlerList => "Array<NativeComponentEventHandler>",
            Self::StringList => "Array<String>",
            Self::ExpressionList => "Array<Expr>",
            Self::Float32List => "Array<Float32>",
            Self::ColorExpressionList => "Array<ColorExpression>",
            Self::IconGlyphLayerList => "Array<IconGlyphLayer>",
            Self::CanvasDrawList => "Array<CanvasDraw>",
            Self::BottomBarTabList => "Array<BottomBarTab>",
            Self::PickerDateProps => "PickerDateProps",
            Self::WhenCaseList => "Array<WhenCase>",
            Self::BoolExpression => "BoolExpression",
            Self::Float64Expression => "Float64Expression",
            Self::IntExpression => "IntExpression",
            Self::OptionalIntExpression => "Option<IntExpression>",
            Self::OptionalInt32 => "Option<i32>",
            Self::Int64Expression => "Int64Expression",
            Self::OptionalInt64Expression => "Option<Int64Expression>",
            Self::ScreenId => "ScreenId",
            Self::OptionalFloat32 => "Option<Float32>",
            Self::OptionalNumberExpression => "Option<NumberExpression>",
            Self::OptionalActionList => "Option<Array<Action>>",
            Self::OptionalEnumValue => "Option<EnumValue>",
            Self::OptionalTextInputFont => "Option<TextInputFont>",
            Self::OptionalTextInputChange => "Option<TextInputChange>",
            Self::OptionalSwitchChange => "Option<SwitchChange>",
            Self::OptionalSliderChange => "Option<SliderChange>",
            Self::OptionalSliderEditingChanged => "Option<SliderEditingChanged>",
            Self::OptionalProgressBarStyle => "Option<ProgressBarStyle>",
            Self::OptionalProgressRingStyle => "Option<ProgressRingStyle>",
            Self::ListPlan => "ListPlan",
            Self::LayoutKind => "LayoutKind",
            Self::ViewStyle => "ViewStyle",
            Self::TextStyle => "TextStyle",
            Self::ButtonStyle => "ButtonStyle",
            Self::ButtonSize => "ButtonSize",
            Self::ButtonShape => "ButtonShape",
            Self::Float32 => "Float32",
            Self::NumberExpression => "NumberExpression",
            Self::EdgeInsets => "EdgeInsets",
            Self::OptionalEdgeInsets => "Option<EdgeInsets>",
            Self::OptionalDimensionExpression => "Option<DimensionExpression>",
            Self::ImageSource => "ImageSource",
            Self::ImageScale => "ImageScale",
            Self::SystemIcon => "SystemIcon",
            Self::GradientDirection => "GradientDirection",
            Self::StatusBarConfig => "StatusBarConfig",
            Self::DirectionConfig => "DirectionConfig",
            Self::NavigationTitleConfig => "NavigationTitleConfig",
            Self::NavigationTitleMode => "NavigationTitleMode",
            Self::NavigationTitleAlignment => "NavigationTitleAlignment",
            Self::NavigationTransitionPreset => "NavigationTransitionPreset",
            Self::OptionalNavigationTransitionPreset => "Option<NavigationTransitionPreset>",
            Self::ViewTransition => "ViewTransition",
            Self::OptionalViewTransition => "Option<ViewTransition>",
            Self::KeyboardDismissMode => "KeyboardDismissMode",
            Self::KeyboardBehavior => "KeyboardBehavior",
            Self::OptionalKeyboardEventHandler => "Option<KeyboardEventHandler>",
            Self::AccessibilityRole => "AccessibilityRole",
            Self::SharedTransitionKind => "SharedTransitionKind",
            Self::NavigationPresentation => "NavigationPresentation",
            Self::ToolbarPlacement => "ToolbarPlacement",
            Self::Type => "Type",
            Self::SafeAreaInsetPlan => "SafeAreaInsetPlan",
            Self::ScrollHeaderPlan => "ScrollHeaderPlan",
            Self::EnumValue => "EnumValue",
            Self::OptionalBoolean => "Option<Bool>",
            Self::Boolean => "Bool",
            Self::ColorValue => "ColorValue",
            Self::ColorExpression => "ColorExpression",
            Self::OptionalExpression => "Option<Expr>",
            Self::OptionalBoolExpression => "Option<BoolExpression>",
            Self::OptionalButtonStyle => "Option<ButtonStyle>",
            Self::OptionalButtonSize => "Option<ButtonSize>",
            Self::OptionalButtonShape => "Option<ButtonShape>",
            Self::OptionalColorExpression => "Option<ColorExpression>",
            Self::ActionList => "Array<Action>",
            Self::ShapeMeasurement => "ShapeMeasurement",
            Self::OptionalAnimationSpec => "Option<AnimationSpec>",
        }
    }
}

/// How a typed IR property is represented when its source value is omitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyDefault {
    Required,
    Null,
    ShapeMeasurementNone,
}

/// Whether a built-in component property may vary while retaining the same
/// native node, changes the native node's structure, or is fixed by the
/// compile/build contract.
///
/// Keep this policy separate from backend support: it describes the semantic
/// boundary shared by SwiftUI, Compose, and DevRuntime. A property classified
/// as `StableValue` should use a typed IR value that can be static or dynamic;
/// literal values are still folded before native code generation.
/// Exhaustive stability classification for every built-in component property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropertyStability {
    /// Static literal or pure dynamic expression whose node keeps its identity in place.
    StableValue,
    /// Two-way mutable state binding (`state` variable passed into a control/container).
    MutableBinding,
    /// One-way output binding written by a native component, never read as input.
    OutputBinding,
    /// Selects a native widget configuration, enum variant, or tree shape.
    Structural,
    /// Build-time resource/asset, translator comment, ref handle, or compile-time tuning constant.
    CompileTime,
}

/// Semantic value type expected when lowering a built-in property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContractValueType {
    Float32,
    Float64,
    Number,
    Integer,
    Int32,
    Int64,
    Bool,
    String,
    OptionalString,
    DisplayValue,
    Color,
    Dimension,
    EdgeInsets,
    Shadow,
    Glass,
    Animation,
    EnumOption,
    Collection,
    Icon,
    ImageSource,
    Ref,
    Destination,
    Detents,
    Action,
    TextStyle,
    LocaleOrTimeZone,
    Timestamp,
}

/// Platform and runtime support matrix for a built-in component property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BackendSupport {
    pub swift_aot: bool,
    pub kotlin_aot: bool,
    pub ios_dev: bool,
    pub android_dev: bool,
}

impl BackendSupport {
    pub const ALL: Self = Self {
        swift_aot: true,
        kotlin_aot: true,
        ios_dev: true,
        android_dev: true,
    };

    pub const ANDROID: Self = Self {
        swift_aot: false,
        kotlin_aot: true,
        ios_dev: false,
        android_dev: true,
    };

    pub const fn all_supported(self) -> bool {
        self.swift_aot && self.kotlin_aot && self.ios_dev && self.android_dev
    }
}

/// Exhaustive contract entry for one `(component, name)` built-in property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltinPropertyContract {
    pub component: &'static str,
    pub name: &'static str,
    pub expected_type: ContractValueType,
    pub stability: PropertyStability,
    pub support: BackendSupport,
}

const fn contract(
    component: &'static str,
    name: &'static str,
    expected_type: ContractValueType,
    stability: PropertyStability,
    support: BackendSupport,
) -> BuiltinPropertyContract {
    BuiltinPropertyContract {
        component,
        name,
        expected_type,
        stability,
        support,
    }
}

macro_rules! contract_table {
    (
        @shared_view [$($view_comp:literal),* $(,)?];
        @shared_text [$($text_comp:literal),* $(,)?];
        $($comp:literal . $prop:literal => ($ty:ident, $stab:ident, $sup:ident)),* $(,)?
    ) => {
        &[
            $(
                contract($view_comp, "margin", ContractValueType::EdgeInsets, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "padding", ContractValueType::EdgeInsets, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "width", ContractValueType::Dimension, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "height", ContractValueType::Dimension, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "minWidth", ContractValueType::Dimension, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "maxWidth", ContractValueType::Dimension, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "minHeight", ContractValueType::Dimension, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "maxHeight", ContractValueType::Dimension, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "background", ContractValueType::Color, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "cornerRadius", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "cornerRadiusBottom", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "borderColor", ContractValueType::Color, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "borderWidth", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "opacity", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "scale", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "scaleY", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "rotation", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "offsetY", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "shadow", ContractValueType::Shadow, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "blur", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "clip", ContractValueType::Float64, PropertyStability::Structural, BackendSupport::ALL),
                contract($view_comp, "zIndex", ContractValueType::Int32, PropertyStability::StableValue, BackendSupport::ALL),
                contract($view_comp, "glass", ContractValueType::Glass, PropertyStability::Structural, BackendSupport::ALL),
                contract($view_comp, "animation", ContractValueType::Animation, PropertyStability::CompileTime, BackendSupport::ALL),
            )*
            $(
                contract($text_comp, "comment", ContractValueType::String, PropertyStability::CompileTime, BackendSupport::ALL),
                contract($text_comp, "color", ContractValueType::Color, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "alignment", ContractValueType::EnumOption, PropertyStability::Structural, BackendSupport::ALL),
                contract($text_comp, "fontSize", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "fontStyle", ContractValueType::EnumOption, PropertyStability::Structural, BackendSupport::ALL),
                contract($text_comp, "fontDesign", ContractValueType::EnumOption, PropertyStability::Structural, BackendSupport::ALL),
                contract($text_comp, "fontFamily", ContractValueType::String, PropertyStability::CompileTime, BackendSupport::ALL),
                contract($text_comp, "fontWeight", ContractValueType::EnumOption, PropertyStability::Structural, BackendSupport::ALL),
                contract($text_comp, "padding", ContractValueType::EdgeInsets, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "opacity", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "scale", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "scaleY", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "rotation", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "shadow", ContractValueType::Shadow, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "blur", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "clip", ContractValueType::Float64, PropertyStability::Structural, BackendSupport::ALL),
                contract($text_comp, "zIndex", ContractValueType::Int32, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "lineLimit", ContractValueType::Int32, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "lineHeight", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "letterSpacing", ContractValueType::Float64, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "strikethrough", ContractValueType::Bool, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "italic", ContractValueType::Bool, PropertyStability::StableValue, BackendSupport::ALL),
                contract($text_comp, "underline", ContractValueType::Bool, PropertyStability::StableValue, BackendSupport::ALL),
            )*
            $(
                contract(
                    $comp,
                    $prop,
                    ContractValueType::$ty,
                    PropertyStability::$stab,
                    BackendSupport::$sup,
                ),
            )*
        ]
    };
}

/// Exhaustive contract for every public property across all built-in components and shared view modifiers.
pub const BUILTIN_PROPERTY_CONTRACTS: &[BuiltinPropertyContract] = contract_table! {
    @shared_view ["Column", "Row", "Stack", "ScrollView", "Image"];
    @shared_text ["Text", "TextReveal", "NumberFlow"];

    // Layout containers
    "Column"."id" => (String, CompileTime, ALL),
    "Column"."gap" => (Float64, StableValue, ALL),
    "Column"."alignment" => (EnumOption, Structural, ALL),

    "Row"."id" => (String, CompileTime, ALL),
    "Row"."gap" => (Float64, StableValue, ALL),
    "Row"."alignment" => (EnumOption, Structural, ALL),
    "Row"."horizontalArrangement" => (EnumOption, Structural, ALL),

    "Stack"."id" => (String, CompileTime, ALL),
    "Stack"."alignment" => (EnumOption, Structural, ALL),

    "ScrollView"."axis" => (EnumOption, Structural, ALL),
    "ScrollView"."ref" => (Ref, CompileTime, ALL),
    "ScrollView"."hideHorizontalScrollbar" => (Bool, Structural, ALL),
    "ScrollView"."hideVerticalScrollbar" => (Bool, Structural, ALL),

    // Forms & Sections
    "Form"."showDividers" => (Bool, Structural, ALL),
    "Form"."background" => (Color, StableValue, ALL),
    "Form"."hideHorizontalScrollbar" => (Bool, Structural, ALL),
    "Form"."hideVerticalScrollbar" => (Bool, Structural, ALL),

    "Section"."title" => (String, StableValue, ALL),
    "Section"."footer" => (String, StableValue, ALL),
    "Section"."comment" => (String, CompileTime, ALL),
    "Section"."showDividers" => (Bool, Structural, ALL),
    "Section"."background" => (Color, StableValue, ALL),

    // Geometry, Spacers, Dividers, Gradients, Icons
    "Spacer"."width" => (Dimension, StableValue, ALL),
    "Spacer"."height" => (Dimension, StableValue, ALL),

    "Divider"."color" => (Color, StableValue, ALL),
    "Divider"."thickness" => (Float64, StableValue, ALL),

    "Shape"."shape" => (EnumOption, Structural, ALL),
    "Shape"."width" => (Float64, StableValue, ALL),
    "Shape"."height" => (Float64, StableValue, ALL),
    "Shape"."fill" => (Color, StableValue, ALL),
    "Shape"."offsetX" => (Float64, StableValue, ALL),
    "Shape"."offsetY" => (Float64, StableValue, ALL),
    "Shape"."animation" => (Animation, CompileTime, ALL),
    "Shape"."id" => (String, CompileTime, ALL),

    // Native immediate-mode drawing surface and its typed path commands.
    "Canvas"."width" => (Dimension, StableValue, ALL),
    "Canvas"."height" => (Dimension, StableValue, ALL),
    "Canvas"."coordinateWidth" => (Float64, StableValue, ALL),
    "Canvas"."coordinateHeight" => (Float64, StableValue, ALL),
    "Canvas"."background" => (Color, StableValue, ALL),
    "Circle"."centerX" => (Float64, StableValue, ALL),
    "Circle"."centerY" => (Float64, StableValue, ALL),
    "Circle"."radius" => (Float64, StableValue, ALL),
    "Circle"."fill" => (Color, StableValue, ALL),
    "Circle"."stroke" => (Color, StableValue, ALL),
    "Circle"."strokeWidth" => (Float64, StableValue, ALL),
    "Rectangle"."x" => (Float64, StableValue, ALL),
    "Rectangle"."y" => (Float64, StableValue, ALL),
    "Rectangle"."width" => (Float64, StableValue, ALL),
    "Rectangle"."height" => (Float64, StableValue, ALL),
    "Rectangle"."cornerRadius" => (Float64, StableValue, ALL),
    "Rectangle"."fill" => (Color, StableValue, ALL),
    "Rectangle"."stroke" => (Color, StableValue, ALL),
    "Rectangle"."strokeWidth" => (Float64, StableValue, ALL),
    "Line"."startX" => (Float64, StableValue, ALL),
    "Line"."startY" => (Float64, StableValue, ALL),
    "Line"."endX" => (Float64, StableValue, ALL),
    "Line"."endY" => (Float64, StableValue, ALL),
    "Line"."color" => (Color, StableValue, ALL),
    "Line"."width" => (Float64, StableValue, ALL),
    "Path"."fill" => (Color, StableValue, ALL),
    "Path"."stroke" => (Color, StableValue, ALL),
    "Path"."strokeWidth" => (Float64, StableValue, ALL),
    "MoveTo"."x" => (Float64, StableValue, ALL),
    "MoveTo"."y" => (Float64, StableValue, ALL),
    "LineTo"."x" => (Float64, StableValue, ALL),
    "LineTo"."y" => (Float64, StableValue, ALL),
    "QuadraticTo"."controlX" => (Float64, StableValue, ALL),
    "QuadraticTo"."controlY" => (Float64, StableValue, ALL),
    "QuadraticTo"."x" => (Float64, StableValue, ALL),
    "QuadraticTo"."y" => (Float64, StableValue, ALL),
    "CubicTo"."control1X" => (Float64, StableValue, ALL),
    "CubicTo"."control1Y" => (Float64, StableValue, ALL),
    "CubicTo"."control2X" => (Float64, StableValue, ALL),
    "CubicTo"."control2Y" => (Float64, StableValue, ALL),
    "CubicTo"."x" => (Float64, StableValue, ALL),
    "CubicTo"."y" => (Float64, StableValue, ALL),
    "CanvasImage"."asset" => (ImageSource, CompileTime, ALL),
    "CanvasImage"."x" => (Float64, StableValue, ALL),
    "CanvasImage"."y" => (Float64, StableValue, ALL),
    "CanvasImage"."width" => (Float64, StableValue, ALL),
    "CanvasImage"."height" => (Float64, StableValue, ALL),
    "CanvasImage"."srcX" => (Float64, StableValue, ALL),
    "CanvasImage"."srcY" => (Float64, StableValue, ALL),
    "CanvasImage"."srcWidth" => (Float64, StableValue, ALL),
    "CanvasImage"."srcHeight" => (Float64, StableValue, ALL),
    "CanvasImage"."opacity" => (Float64, StableValue, ALL),
    "CanvasText"."text" => (String, StableValue, ALL),
    "CanvasText"."x" => (Float64, StableValue, ALL),
    "CanvasText"."y" => (Float64, StableValue, ALL),
    "CanvasText"."color" => (Color, StableValue, ALL),
    "CanvasText"."fontSize" => (Float64, StableValue, ALL),
    "CanvasText"."bold" => (Bool, StableValue, ALL),
    "CanvasText"."centered" => (Bool, StableValue, ALL),

    "LinearGradient"."startColor" => (Color, StableValue, ALL),
    "LinearGradient"."endColor" => (Color, StableValue, ALL),
    "LinearGradient"."direction" => (EnumOption, Structural, ALL),
    "LinearGradient"."height" => (Float64, StableValue, ALL),

    "Image"."asset" => (ImageSource, Structural, ALL),
    "Image"."url" => (ImageSource, Structural, ALL),
    "Image"."file" => (ImageSource, Structural, ALL),
    "Image"."description" => (String, CompileTime, ALL),
    "Image"."fit" => (EnumOption, Structural, ALL),
    "Image"."placeholder" => (String, CompileTime, ALL),
    "Image"."showLoadingIndicator" => (Bool, Structural, ALL),
    "Image"."autoReplay" => (Bool, Structural, ALL),
    "Image"."id" => (String, CompileTime, ALL),

    "Icon"."description" => (String, CompileTime, ALL),
    "Icon"."size" => (Float64, StableValue, ALL),
    "Icon"."color" => (Color, StableValue, ALL),
    "Icon"."id" => (String, CompileTime, ALL),

    // Text variants & empty state
    "Text"."selectable" => (Bool, Structural, ALL),
    "Text"."id" => (String, CompileTime, ALL),

    "TextReveal"."segments" => (Collection, Structural, ALL),
    "TextReveal"."position" => (Float64, StableValue, ALL),
    "TextReveal"."isActive" => (Bool, StableValue, ALL),
    "TextReveal"."isPlaying" => (Bool, StableValue, ALL),
    "TextReveal"."revealEnabled" => (Bool, StableValue, ALL),
    "TextReveal"."seekRevision" => (Integer, StableValue, ALL),
    "TextReveal"."revealOpacity" => (Float64, CompileTime, ALL),
    "TextReveal"."leadTime" => (Float64, CompileTime, ALL),
    "TextReveal"."targetOffset" => (Float64, CompileTime, ALL),
    "TextReveal"."smoothingDuration" => (Float64, CompileTime, ALL),

    "NumberFlow"."value" => (Number, StableValue, ALL),
    "NumberFlow"."format" => (EnumOption, Structural, ALL),
    "NumberFlow"."currencyCode" => (String, CompileTime, ALL),
    "NumberFlow"."minimumFractionDigits" => (Int32, CompileTime, ALL),
    "NumberFlow"."maximumFractionDigits" => (Int32, CompileTime, ALL),
    "NumberFlow"."animation" => (Animation, CompileTime, ALL),
    "NumberFlow"."selectable" => (Bool, Structural, ALL),

    "ContentUnavailable"."title" => (String, StableValue, ALL),
    "ContentUnavailable"."icon" => (Icon, Structural, ALL),
    "ContentUnavailable"."description" => (String, StableValue, ALL),
    "ContentUnavailable"."titleColor" => (Color, StableValue, ALL),
    "ContentUnavailable"."descriptionColor" => (Color, StableValue, ALL),
    "ContentUnavailable"."iconTint" => (Color, StableValue, ALL),
    "ContentUnavailable"."background" => (Color, StableValue, ALL),
    "ContentUnavailable"."comment" => (String, CompileTime, ALL),

    // Controls & Inputs
    "Button"."comment" => (String, CompileTime, ALL),
    "Button"."icon" => (Icon, Structural, ALL),
    "Button"."loading" => (Bool, StableValue, ALL),
    "Button"."disabled" => (Bool, StableValue, ALL),
    "Button"."style" => (EnumOption, Structural, ALL),
    "Button"."size" => (EnumOption, Structural, ALL),
    "Button"."shape" => (EnumOption, Structural, ALL),
    "Button"."tint" => (Color, StableValue, ALL),
    "Button"."glass" => (Bool, Structural, ALL),

    "TextInput"."value" => (String, MutableBinding, ALL),
    "TextInput"."placeholder" => (String, CompileTime, ALL),
    "TextInput"."comment" => (String, CompileTime, ALL),
    "TextInput"."keyboardType" => (EnumOption, Structural, ALL),
    "TextInput"."isSecure" => (Bool, Structural, ALL),
    "TextInput"."autofill" => (EnumOption, Structural, ALL),
    "TextInput"."returnKeyType" => (EnumOption, Structural, ALL),
    "TextInput"."multiline" => (Bool, Structural, ALL),
    "TextInput"."autocorrect" => (Bool, Structural, ALL),
    "TextInput"."capitalization" => (EnumOption, Structural, ALL),
    "TextInput"."focused" => (Bool, CompileTime, ALL),
    "TextInput"."ref" => (Ref, CompileTime, ALL),
    "TextInput"."maxLength" => (Int32, StableValue, ALL),
    "TextInput"."font" => (EnumOption, Structural, ALL),
    "TextInput"."fontSize" => (Float64, StableValue, ALL),
    "TextInput"."fontFamily" => (String, CompileTime, ALL),
    "TextInput"."textColor" => (Color, StableValue, ALL),
    "TextInput"."placeholderColor" => (Color, StableValue, ALL),
    "TextInput"."clearable" => (Bool, Structural, ALL),
    "TextInput"."minLines" => (Int32, Structural, ALL),
    "TextInput"."maxLines" => (Int32, Structural, ALL),
    "TextInput"."searchable" => (Bool, Structural, ALL),

    "Switch"."value" => (Bool, MutableBinding, ALL),
    "Switch"."label" => (String, StableValue, ALL),
    "Switch"."comment" => (String, CompileTime, ALL),

    "Slider"."value" => (Float64, MutableBinding, ALL),
    "Slider"."min" => (Float64, StableValue, ALL),
    "Slider"."max" => (Float64, StableValue, ALL),
    "Slider"."step" => (Float64, StableValue, ALL),
    "Slider"."showStepIndicators" => (Bool, StableValue, ALL),
    "Slider"."tint" => (Color, StableValue, ALL),
    "Slider"."trackColor" => (Color, StableValue, ALL),
    "Slider"."thumbColor" => (Color, StableValue, ALL),
    "Slider"."trackHeight" => (Float64, StableValue, ALL),
    "Slider"."thumbSize" => (Float64, StableValue, ALL),
    "Slider"."hitSlop" => (Float64, StableValue, ALL),

    "ProgressBar"."progress" => (Float64, StableValue, ALL),
    "ProgressBar"."tint" => (Color, StableValue, ALL),
    "ProgressBar"."trackColor" => (Color, StableValue, ALL),
    "ProgressBar"."thickness" => (Float64, StableValue, ALL),
    "ProgressBar"."cornerRadius" => (Float64, StableValue, ALL),
    "ProgressBar"."androidWave" => (Bool, StableValue, ANDROID),

    "ProgressRing"."progress" => (Float64, StableValue, ALL),
    "ProgressRing"."tint" => (Color, StableValue, ALL),
    "ProgressRing"."trackColor" => (Color, StableValue, ALL),
    "ProgressRing"."size" => (Float64, StableValue, ALL),
    "ProgressRing"."thickness" => (Float64, StableValue, ALL),
    "ProgressRing"."androidWave" => (Bool, StableValue, ANDROID),

    "SegmentedControl"."items" => (Collection, Structural, ALL),
    "SegmentedControl"."selected" => (String, MutableBinding, ALL),
    "SegmentedControl"."animation" => (Animation, CompileTime, ALL),
    "SegmentedControl"."comment" => (String, CompileTime, ALL),
    "SegmentedControl"."tint" => (Color, StableValue, ALL),
    "SegmentedControl"."background" => (Color, StableValue, ALL),
    "SegmentedControl"."selectedTextColor" => (Color, StableValue, ALL),
    "SegmentedControl"."textColor" => (Color, StableValue, ALL),
    "SegmentedControl"."fontSize" => (Float64, StableValue, ALL),
    "SegmentedControl"."fontWeight" => (EnumOption, Structural, ALL),
    "SegmentedControl"."height" => (Float64, StableValue, ALL),
    "SegmentedControl"."cornerRadius" => (Float64, StableValue, ALL),
    "SegmentedControl"."borderColor" => (Color, StableValue, ALL),
    "SegmentedControl"."borderWidth" => (Float64, StableValue, ALL),

    "Picker"."items" => (Collection, Structural, ALL),
    "Picker"."selected" => (String, MutableBinding, ALL),
    "Picker"."itemIcons" => (Collection, Structural, ALL),
    "Picker"."icon" => (Icon, Structural, ALL),
    "Picker"."label" => (String, StableValue, ALL),
    "Picker"."tint" => (Color, StableValue, ALL),
    "Picker"."comment" => (String, CompileTime, ALL),

    "PickerDate"."type" => (EnumOption, Structural, ALL),
    "PickerDate"."style" => (EnumOption, Structural, ALL),
    "PickerDate"."selection" => (EnumOption, Structural, ALL),
    "PickerDate"."timestamp" => (Int64, MutableBinding, ALL),
    "PickerDate"."startTimestamp" => (Int64, MutableBinding, ALL),
    "PickerDate"."endTimestamp" => (Int64, MutableBinding, ALL),
    "PickerDate"."minimum" => (Timestamp, StableValue, ALL),
    "PickerDate"."maximum" => (Timestamp, StableValue, ALL),
    "PickerDate"."tint" => (Color, StableValue, ALL),
    "PickerDate"."textColor" => (Color, StableValue, ALL),
    "PickerDate"."backgroundColor" => (Color, StableValue, ALL),
    "PickerDate"."pickerBackgroundColor" => (Color, StableValue, ALL),
    "PickerDate"."borderColor" => (Color, StableValue, ALL),
    "PickerDate"."borderWidth" => (Float64, StableValue, ALL),
    "PickerDate"."cornerRadius" => (Float64, StableValue, ALL),
    "PickerDate"."locale" => (LocaleOrTimeZone, StableValue, ALL),
    "PickerDate"."timeZone" => (LocaleOrTimeZone, StableValue, ALL),
    "PickerDate"."is24Hour" => (Bool, StableValue, ALL),
    "PickerDate"."enabled" => (Bool, StableValue, ALL),
    "PickerDate"."accessibilityLabel" => (String, StableValue, ALL),

    // Gestures & Lists
    "FastList"."count" => (Int32, Structural, ALL),
    "FastList"."sections" => (Collection, Structural, ALL),
    "FastList"."key" => (EnumOption, Structural, ALL),
    "Pressable"."disabled" => (Bool, StableValue, ALL),
    "Pressable"."haptic" => (EnumOption, Structural, ALL),
    "Pressable"."fillMaxSize" => (Bool, Structural, ALL),
    "Pressable"."durationMs" => (Int32, StableValue, ALL),

    "FastList"."axis" => (EnumOption, Structural, ALL),
    "FastList"."rowHeight" => (Float64, Structural, ALL),
    "FastList"."gap" => (Float64, StableValue, ALL),
    "FastList"."scrollPosition" => (Int32, MutableBinding, ALL),
    "FastList"."scrollEnabled" => (Bool, StableValue, ALL),
    "FastList"."reverseLayout" => (Bool, Structural, ALL),
    "FastList"."pageSnap" => (Bool, Structural, ALL),
    "FastList"."showDividers" => (Bool, Structural, ALL),
    "FastList"."hideHorizontalScrollbar" => (Bool, Structural, ALL),
    "FastList"."hideVerticalScrollbar" => (Bool, Structural, ALL),
    "FastList"."ref" => (Ref, CompileTime, ALL),
    "FastList"."enabled" => (Bool, StableValue, ALL),
    "FastList"."edge" => (EnumOption, Structural, ALL),
    "FastList"."allowsFullSwipe" => (Bool, Structural, ALL),

    // Navigation, Overlays, Bars & System Chrome
    "NavigationStack"."root" => (Destination, Structural, ALL),
    "NavigationStack"."showNavigationBar" => (Bool, Structural, ALL),
    "NavigationStack"."titleMode" => (EnumOption, Structural, ALL),
    "NavigationStack"."titleAlignment" => (EnumOption, Structural, ALL),
    "NavigationStack"."transition" => (EnumOption, Structural, ALL),
    "NavigationStack"."animation" => (Animation, CompileTime, ALL),

    "NavigationSplitView"."detailVisible" => (Bool, MutableBinding, ALL),

    "NavigationLink"."destination" => (Destination, Structural, ALL),
    "NavigationLink"."when" => (Bool, StableValue, ALL),
    "NavigationLink"."presentation" => (EnumOption, Structural, ALL),
    "NavigationLink"."detents" => (Detents, Structural, ALL),
    "NavigationLink"."transition" => (EnumOption, Structural, ALL),
    "NavigationLink"."animation" => (Animation, CompileTime, ALL),

    "Link"."url" => (String, StableValue, ALL),

    "KeyboardAware"."dismiss" => (EnumOption, Structural, ALL),
    "KeyboardAware"."behavior" => (EnumOption, Structural, ALL),
    "KeyboardAware"."hideHorizontalScrollbar" => (Bool, Structural, ALL),
    "KeyboardAware"."hideVerticalScrollbar" => (Bool, Structural, ALL),
    "KeyboardAware"."focusedInputOffset" => (Float64, StableValue, ALL),

    "BottomSheet"."ref" => (Ref, CompileTime, ALL),
    "BottomSheet"."isPresented" => (Bool, MutableBinding, ALL),
    "BottomSheet"."contentSized" => (Bool, Structural, ALL),
    "BottomSheet"."contentPadding" => (Float64, StableValue, ALL),
    "BottomSheet"."cornerRadius" => (Float64, StableValue, ALL),
    "BottomSheet"."detents" => (Detents, Structural, ALL),
    "BottomSheet"."initialDetent" => (Float64, CompileTime, ALL),
    "BottomSheet"."showDragIndicator" => (Bool, StableValue, ALL),
    "BottomSheet"."allowsDismissal" => (Bool, StableValue, ALL),
    "BottomSheet"."allowsBackgroundInteraction" => (Bool, StableValue, ALL),
    "BottomSheet"."shouldDismissOnBackPress" => (Bool, StableValue, ALL),
    "BottomSheet"."backgroundColor" => (Color, StableValue, ALL),
    "BottomSheet"."scrimColor" => (Color, StableValue, ALL),

    "Dialog"."isPresented" => (Bool, MutableBinding, ALL),
    "Dialog"."title" => (String, StableValue, ALL),
    "Dialog"."message" => (String, StableValue, ALL),
    "Dialog"."comment" => (String, CompileTime, ALL),

    "ConfirmationDialog"."isPresented" => (Bool, MutableBinding, ALL),
    "ConfirmationDialog"."title" => (String, StableValue, ALL),
    "ConfirmationDialog"."comment" => (String, CompileTime, ALL),

    "RefreshControl"."isRefreshing" => (Bool, MutableBinding, ALL),

    "AppBottomBar"."selected" => (Int32, MutableBinding, ALL),
    "AppBottomBar"."tint" => (Color, StableValue, ALL),
    "AppBottomBar"."hideWhenPushed" => (Bool, Structural, ALL),
    "AppBottomBar"."reselectToRoot" => (Bool, Structural, ALL),
    "AppBottomBar"."minimizeOnScroll" => (Bool, Structural, ALL),

    "Tab"."index" => (Int32, CompileTime, ALL),
    "Tab"."label" => (String, StableValue, ALL),
    "Tab"."comment" => (String, CompileTime, ALL),
    "Tab"."icon" => (Icon, Structural, ALL),
    "Tab"."badge" => (OptionalString, StableValue, ALL),
    "Tab"."role" => (String, Structural, ALL),

    "PagePager"."selected" => (Int32, MutableBinding, ALL),
    "PagePager"."progress" => (Float32, OutputBinding, ALL),
    "PagePager"."showIndicator" => (Bool, CompileTime, ALL),

    "NavigationTitle"."comment" => (String, CompileTime, ALL),
    "NavigationTitle"."subtitle" => (String, StableValue, ALL),
    "NavigationTitle"."mode" => (EnumOption, Structural, ALL),
    "NavigationTitle"."alignment" => (EnumOption, Structural, ALL),
    "NavigationTitle"."searchable" => (String, MutableBinding, ALL),
    "NavigationTitle"."searchPrompt" => (String, StableValue, ALL),
    "NavigationTitle"."hideBackButton" => (Bool, StableValue, ALL),
    "NavigationTitle"."backTitle" => (String, StableValue, ALL),
    "NavigationTitle"."background" => (Color, StableValue, ALL),
    "NavigationTitle"."tint" => (Color, StableValue, ALL),

    "Toolbar"."placement" => (EnumOption, Structural, ALL),

    "Appearance"."mode" => (EnumOption, Structural, ALL),

    "StatusBar"."style" => (EnumOption, Structural, ALL),
    "StatusBar"."hidden" => (Bool, Structural, ALL),
    "StatusBar"."background" => (Color, CompileTime, ALL),
    "StatusBar"."navigationBarBackground" => (Color, CompileTime, ANDROID),

    "Direction"."value" => (EnumOption, Structural, ALL),

    // Accessibility options shared by visual components.
    "shared accessibility"."accessibilityLabel" => (String, StableValue, ALL),
    "shared accessibility"."accessibilityHint" => (String, StableValue, ALL),
    "shared accessibility"."accessibilityValue" => (String, StableValue, ALL),
    "shared accessibility"."accessibilityRole" => (EnumOption, Structural, ALL),

    // Shared View Modifiers
    "shared view modifier"."edge" => (EnumOption, Structural, ALL),
    "shared view modifier"."behavior" => (EnumOption, Structural, ALL),
    "shared view modifier"."collapsedHeight" => (Float64, StableValue, ALL),
};

/// Contracts for leading arguments, named here by their semantic role.
pub const BUILTIN_POSITIONAL_PROPERTY_CONTRACTS: &[BuiltinPropertyContract] = &[
    contract(
        "Text",
        "value",
        ContractValueType::DisplayValue,
        PropertyStability::StableValue,
        BackendSupport::ALL,
    ),
    contract(
        "TextReveal",
        "value",
        ContractValueType::DisplayValue,
        PropertyStability::StableValue,
        BackendSupport::ALL,
    ),
    contract(
        "Button",
        "label",
        ContractValueType::String,
        PropertyStability::StableValue,
        BackendSupport::ALL,
    ),
    contract(
        "Icon",
        "source",
        ContractValueType::Icon,
        PropertyStability::Structural,
        BackendSupport::ALL,
    ),
    contract(
        "NavigationTitle",
        "title",
        ContractValueType::String,
        PropertyStability::StableValue,
        BackendSupport::ALL,
    ),
    contract(
        "ForEach",
        "collection",
        ContractValueType::Collection,
        PropertyStability::Structural,
        BackendSupport::ALL,
    ),
    contract(
        "FastList",
        "collection",
        ContractValueType::Collection,
        PropertyStability::Structural,
        BackendSupport::ALL,
    ),
];

/// Resolve the exhaustive contract for one built-in component property.
pub fn builtin_property_contract(
    component: &str,
    name: &str,
) -> Option<&'static BuiltinPropertyContract> {
    BUILTIN_PROPERTY_CONTRACTS
        .iter()
        .chain(BUILTIN_POSITIONAL_PROPERTY_CONTRACTS)
        .find(|entry| entry.component == component && entry.name == name)
}

/// Resolve one built-in property's stability class. `None` means the property
/// has not been audited and causes the catalog coverage gate to fail.
pub fn builtin_property_stability(component: &str, name: &str) -> Option<PropertyStability> {
    builtin_property_contract(component, name).map(|entry| entry.stability)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropertyDescriptor<P> {
    pub property: P,
    pub value_type: PropertyValueType,
    pub default: PropertyDefault,
}

/// Initial property catalog for the high-volume `Shape` node. It mirrors the
/// typed `Node::Shape` fields and is checked against their serialized shape.
pub const SHAPE_PROPERTIES: &[PropertyDescriptor<ShapeProperty>] = &[
    PropertyDescriptor {
        property: ShapeProperty::Shape,
        value_type: PropertyValueType::ButtonShape,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ShapeProperty::Width,
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ShapeProperty::Height,
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ShapeProperty::Fill,
        value_type: PropertyValueType::ColorExpression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ShapeProperty::OffsetX,
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ShapeProperty::OffsetY,
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ShapeProperty::Measurement,
        value_type: PropertyValueType::ShapeMeasurement,
        default: PropertyDefault::ShapeMeasurementNone,
    },
    PropertyDescriptor {
        property: ShapeProperty::Animation,
        value_type: PropertyValueType::OptionalAnimationSpec,
        default: PropertyDefault::Null,
    },
];

/// Property contract for the repeated native row node used by high-volume
/// lists. The fields remain typed in `Node::ForEach`; this table supplies the
/// canonical wire keys shared by both DevRuntime decoders.
pub const FOREACH_PROPERTIES: &[PropertyDescriptor<ForEachProperty>] = &[
    PropertyDescriptor {
        property: ForEachProperty::Collection,
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ForEachProperty::Item,
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ForEachProperty::Index,
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ForEachProperty::Children,
        value_type: PropertyValueType::NodeList,
        default: PropertyDefault::Required,
    },
];

pub const LAYOUT_PROPERTIES: &[PropertyDescriptor<LayoutProperty>] = &[
    PropertyDescriptor {
        property: LayoutProperty::Kind,
        value_type: PropertyValueType::LayoutKind,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: LayoutProperty::Gap,
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: LayoutProperty::Style,
        value_type: PropertyValueType::ViewStyle,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: LayoutProperty::Children,
        value_type: PropertyValueType::NodeList,
        default: PropertyDefault::Required,
    },
];

pub const TEXT_PROPERTIES: &[PropertyDescriptor<TextProperty>] = &[
    PropertyDescriptor {
        property: TextProperty::Value,
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: TextProperty::Style,
        value_type: PropertyValueType::TextStyle,
        default: PropertyDefault::Required,
    },
];

pub const BUTTON_PROPERTIES: &[PropertyDescriptor<ButtonProperty>] = &[
    PropertyDescriptor {
        property: ButtonProperty::Label,
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ButtonProperty::Icon,
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    PropertyDescriptor {
        property: ButtonProperty::Loading,
        value_type: PropertyValueType::OptionalBoolExpression,
        default: PropertyDefault::Null,
    },
    PropertyDescriptor {
        property: ButtonProperty::Disabled,
        value_type: PropertyValueType::OptionalBoolExpression,
        default: PropertyDefault::Null,
    },
    PropertyDescriptor {
        property: ButtonProperty::Style,
        value_type: PropertyValueType::OptionalButtonStyle,
        default: PropertyDefault::Null,
    },
    PropertyDescriptor {
        property: ButtonProperty::Size,
        value_type: PropertyValueType::OptionalButtonSize,
        default: PropertyDefault::Null,
    },
    PropertyDescriptor {
        property: ButtonProperty::Shape,
        value_type: PropertyValueType::OptionalButtonShape,
        default: PropertyDefault::Null,
    },
    PropertyDescriptor {
        property: ButtonProperty::Tint,
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    PropertyDescriptor {
        property: ButtonProperty::Glass,
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    PropertyDescriptor {
        property: ButtonProperty::AccessibilityLabel,
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    PropertyDescriptor {
        property: ButtonProperty::Actions,
        value_type: PropertyValueType::ActionList,
        default: PropertyDefault::Required,
    },
];

fn render_swift_property_catalog<T: KindDescriptor>(
    name: &str,
    descriptors: &[PropertyDescriptor<T>],
) -> String {
    let mut output = format!("public enum {name} {{\n");
    for descriptor in descriptors {
        output.push_str(&format!(
            "    public static let {} = \"{}\"\n",
            descriptor.property.swift_name(),
            descriptor.property.wire_name()
        ));
    }
    output.push_str("}\n");
    output
}

fn render_kotlin_property_catalog<T: KindDescriptor>(
    name: &str,
    descriptors: &[PropertyDescriptor<T>],
) -> String {
    let mut output = format!("internal object {name} {{\n");
    for descriptor in descriptors {
        output.push_str(&format!(
            "    const val {} = \"{}\"\n",
            descriptor.property.kotlin_name(),
            descriptor.property.wire_name()
        ));
    }
    output.push_str("}\n");
    output
}

fn render_swift_kind_catalog<T: KindDescriptor>(name: &str, kinds: &[T]) -> String {
    let mut output = format!("public enum {name} {{\n");
    for kind in kinds {
        output.push_str(&format!(
            "    public static let {} = \"{}\"\n",
            kind.swift_name(),
            kind.wire_name()
        ));
    }
    output.push_str("}\n");
    output
}

fn render_swift_dispatch_kind<T: KindDescriptor>(name: &str, kinds: &[T]) -> String {
    let mut output = format!("enum {name}: String {{\n");
    for kind in kinds {
        output.push_str(&format!(
            "    case {} = \"{}\"\n",
            kind.swift_name(),
            kind.wire_name(),
        ));
    }
    output.push_str("}\n\n");
    output.push_str(&format!("extension {name} {{\n    static func decode(_ wireName: String) -> Self? {{\n        switch wireName {{\n"));
    for kind in kinds {
        output.push_str(&format!(
            "        case \"{}\": return .{}\n",
            kind.wire_name(),
            kind.swift_name(),
        ));
    }
    output.push_str("        default: return nil\n        }\n    }\n}\n\n");
    output
}

fn render_swift_node_tags() -> String {
    use std::fmt::Write as _;

    let mut output = String::from("enum NexaDevNodeTag: String {\n");
    for kind in NodeKind::ALL {
        let _ = writeln!(
            output,
            "    case {} = \"{}\"",
            kind.swift_name(),
            kind.wire_name(),
        );
    }
    output.push_str("}\n\n");
    output.push_str("extension NexaDevNodeTag {\n    static func decode(_ wireName: String) -> Self? {\n        switch wireName {\n");
    for kind in NodeKind::ALL {
        let _ = writeln!(
            output,
            "        case \"{}\": return .{}",
            kind.wire_name(),
            kind.swift_name(),
        );
    }
    output.push_str("        default: return nil\n        }\n    }\n}\n\n");
    output.push_str("enum NexaDevRenderFamily: String {\n");
    for family in NodeRenderFamily::ALL {
        let _ = writeln!(
            output,
            "    case {} = \"{}\"",
            family.swift_name(),
            family.wire_name()
        );
    }
    output.push_str("}\n\n");
    output.push_str("extension NexaDevNodeTag {\n    var renderFamily: NexaDevRenderFamily {\n        switch self {\n");
    for kind in NodeKind::ALL {
        let contract = component_contract(*kind);
        let _ = writeln!(
            output,
            "        case .{}: return .{}",
            kind.swift_name(),
            contract.family.swift_name(),
        );
    }
    output.push_str("        }\n    }\n}\n");
    output
}

fn render_kotlin_node_tags() -> String {
    use std::fmt::Write as _;

    let mut output = String::from(
        "internal enum class NexaDevNodeTag(val wireName: String, val renderFamily: NexaDevRenderFamily) {\n",
    );
    for kind in NodeKind::ALL {
        let contract = component_contract(*kind);
        let _ = writeln!(
            output,
            "    {}(NexaDevNodeKind.{}, NexaDevRenderFamily.{}),",
            kind.kotlin_name(),
            kind.kotlin_name(),
            contract.family.kotlin_name(),
        );
    }
    output.push_str("    ;\n\n    companion object {\n        fun decode(wireName: String): NexaDevNodeTag? = when (wireName) {\n");
    for kind in NodeKind::ALL {
        let _ = writeln!(
            output,
            "            \"{}\" -> {}",
            kind.wire_name(),
            kind.kotlin_name(),
        );
    }
    output.push_str("            else -> null\n        }\n    }\n}\n");
    output.push_str("\nenum class NexaDevRenderFamily {\n");
    for family in NodeRenderFamily::ALL {
        let _ = writeln!(output, "    {},", family.kotlin_name());
    }
    output.push_str("}\n");
    output
}

fn native_value_type_case(value_type: PropertyValueType) -> (&'static str, &'static str) {
    match value_type {
        PropertyValueType::Expression => ("expression", "EXPRESSION"),
        PropertyValueType::String => ("string", "STRING"),
        PropertyValueType::OptionalString => ("optionalString", "OPTIONAL_STRING"),
        PropertyValueType::OptionalStringExpression => {
            ("optionalStringExpression", "OPTIONAL_STRING_EXPRESSION")
        }
        PropertyValueType::NodeList => ("nodeList", "NODE_LIST"),
        PropertyValueType::OptionalNodeList => ("optionalNodeList", "OPTIONAL_NODE_LIST"),
        PropertyValueType::NamedExpressionArguments => {
            ("namedExpressionArguments", "NAMED_EXPRESSION_ARGUMENTS")
        }
        PropertyValueType::NativeEventHandlerList => {
            ("nativeEventHandlerList", "NATIVE_EVENT_HANDLER_LIST")
        }
        PropertyValueType::StringList => ("stringList", "STRING_LIST"),
        PropertyValueType::ExpressionList => ("expressionList", "EXPRESSION_LIST"),
        PropertyValueType::Float32List => ("float32List", "FLOAT32_LIST"),
        PropertyValueType::ColorExpressionList => ("colorExpressionList", "COLOR_EXPRESSION_LIST"),
        PropertyValueType::IconGlyphLayerList => ("iconGlyphLayerList", "ICON_GLYPH_LAYER_LIST"),
        PropertyValueType::CanvasDrawList => ("canvasDrawList", "CANVAS_DRAW_LIST"),
        PropertyValueType::BottomBarTabList => ("bottomBarTabList", "BOTTOM_BAR_TAB_LIST"),
        PropertyValueType::PickerDateProps => ("pickerDateProps", "PICKER_DATE_PROPS"),
        PropertyValueType::WhenCaseList => ("whenCaseList", "WHEN_CASE_LIST"),
        PropertyValueType::BoolExpression => ("boolExpression", "BOOL_EXPRESSION"),
        PropertyValueType::Float64Expression => ("float64Expression", "FLOAT64_EXPRESSION"),
        PropertyValueType::IntExpression => ("intExpression", "INT_EXPRESSION"),
        PropertyValueType::OptionalIntExpression => {
            ("optionalIntExpression", "OPTIONAL_INT_EXPRESSION")
        }
        PropertyValueType::OptionalInt32 => ("optionalInt32", "OPTIONAL_INT32"),
        PropertyValueType::Int64Expression => ("int64Expression", "INT64_EXPRESSION"),
        PropertyValueType::OptionalInt64Expression => {
            ("optionalInt64Expression", "OPTIONAL_INT64_EXPRESSION")
        }
        PropertyValueType::ScreenId => ("screenId", "SCREEN_ID"),
        PropertyValueType::OptionalFloat32 => ("optionalFloat32", "OPTIONAL_FLOAT32"),
        PropertyValueType::OptionalNumberExpression => {
            ("optionalNumberExpression", "OPTIONAL_NUMBER_EXPRESSION")
        }
        PropertyValueType::OptionalActionList => ("optionalActionList", "OPTIONAL_ACTION_LIST"),
        PropertyValueType::OptionalEnumValue => ("optionalEnumValue", "OPTIONAL_ENUM_VALUE"),
        PropertyValueType::OptionalTextInputFont => {
            ("optionalTextInputFont", "OPTIONAL_TEXT_INPUT_FONT")
        }
        PropertyValueType::OptionalTextInputChange => {
            ("optionalTextInputChange", "OPTIONAL_TEXT_INPUT_CHANGE")
        }
        PropertyValueType::OptionalSwitchChange => {
            ("optionalSwitchChange", "OPTIONAL_SWITCH_CHANGE")
        }
        PropertyValueType::OptionalSliderChange => {
            ("optionalSliderChange", "OPTIONAL_SLIDER_CHANGE")
        }
        PropertyValueType::OptionalSliderEditingChanged => (
            "optionalSliderEditingChanged",
            "OPTIONAL_SLIDER_EDITING_CHANGED",
        ),
        PropertyValueType::OptionalProgressBarStyle => {
            ("optionalProgressBarStyle", "OPTIONAL_PROGRESS_BAR_STYLE")
        }
        PropertyValueType::OptionalProgressRingStyle => {
            ("optionalProgressRingStyle", "OPTIONAL_PROGRESS_RING_STYLE")
        }
        PropertyValueType::ListPlan => ("listPlan", "LIST_PLAN"),
        PropertyValueType::LayoutKind => ("layoutKind", "LAYOUT_KIND"),
        PropertyValueType::ViewStyle => ("viewStyle", "VIEW_STYLE"),
        PropertyValueType::TextStyle => ("textStyle", "TEXT_STYLE"),
        PropertyValueType::ButtonStyle => ("buttonStyle", "BUTTON_STYLE"),
        PropertyValueType::ButtonSize => ("buttonSize", "BUTTON_SIZE"),
        PropertyValueType::ButtonShape => ("buttonShape", "BUTTON_SHAPE"),
        PropertyValueType::Float32 => ("float32", "FLOAT32"),
        PropertyValueType::NumberExpression => ("numberExpression", "NUMBER_EXPRESSION"),
        PropertyValueType::EdgeInsets => ("edgeInsets", "EDGE_INSETS"),
        PropertyValueType::OptionalEdgeInsets => ("optionalEdgeInsets", "OPTIONAL_EDGE_INSETS"),
        PropertyValueType::OptionalDimensionExpression => (
            "optionalDimensionExpression",
            "OPTIONAL_DIMENSION_EXPRESSION",
        ),
        PropertyValueType::ImageSource => ("imageSource", "IMAGE_SOURCE"),
        PropertyValueType::ImageScale => ("imageScale", "IMAGE_SCALE"),
        PropertyValueType::SystemIcon => ("systemIcon", "SYSTEM_ICON"),
        PropertyValueType::GradientDirection => ("gradientDirection", "GRADIENT_DIRECTION"),
        PropertyValueType::StatusBarConfig => ("statusBarConfig", "STATUS_BAR_CONFIG"),
        PropertyValueType::DirectionConfig => ("directionConfig", "DIRECTION_CONFIG"),
        PropertyValueType::NavigationTitleConfig => {
            ("navigationTitleConfig", "NAVIGATION_TITLE_CONFIG")
        }
        PropertyValueType::NavigationTitleMode => ("navigationTitleMode", "NAVIGATION_TITLE_MODE"),
        PropertyValueType::NavigationTitleAlignment => {
            ("navigationTitleAlignment", "NAVIGATION_TITLE_ALIGNMENT")
        }
        PropertyValueType::NavigationTransitionPreset => {
            ("navigationTransitionPreset", "NAVIGATION_TRANSITION_PRESET")
        }
        PropertyValueType::OptionalNavigationTransitionPreset => (
            "optionalNavigationTransitionPreset",
            "OPTIONAL_NAVIGATION_TRANSITION_PRESET",
        ),
        PropertyValueType::ViewTransition => ("viewTransition", "VIEW_TRANSITION"),
        PropertyValueType::OptionalViewTransition => {
            ("optionalViewTransition", "OPTIONAL_VIEW_TRANSITION")
        }
        PropertyValueType::KeyboardDismissMode => ("keyboardDismissMode", "KEYBOARD_DISMISS_MODE"),
        PropertyValueType::KeyboardBehavior => ("keyboardBehavior", "KEYBOARD_BEHAVIOR"),
        PropertyValueType::OptionalKeyboardEventHandler => (
            "optionalKeyboardEventHandler",
            "OPTIONAL_KEYBOARD_EVENT_HANDLER",
        ),
        PropertyValueType::AccessibilityRole => ("accessibilityRole", "ACCESSIBILITY_ROLE"),
        PropertyValueType::SharedTransitionKind => {
            ("sharedTransitionKind", "SHARED_TRANSITION_KIND")
        }
        PropertyValueType::NavigationPresentation => {
            ("navigationPresentation", "NAVIGATION_PRESENTATION")
        }
        PropertyValueType::ToolbarPlacement => ("toolbarPlacement", "TOOLBAR_PLACEMENT"),
        PropertyValueType::Type => ("type", "TYPE"),
        PropertyValueType::SafeAreaInsetPlan => ("safeAreaInsetPlan", "SAFE_AREA_INSET_PLAN"),
        PropertyValueType::ScrollHeaderPlan => ("scrollHeaderPlan", "SCROLL_HEADER_PLAN"),
        PropertyValueType::EnumValue => ("enumValue", "ENUM_VALUE"),
        PropertyValueType::OptionalBoolean => ("optionalBoolean", "OPTIONAL_BOOLEAN"),
        PropertyValueType::Boolean => ("boolean", "BOOLEAN"),
        PropertyValueType::ColorValue => ("colorValue", "COLOR_VALUE"),
        PropertyValueType::ColorExpression => ("colorExpression", "COLOR_EXPRESSION"),
        PropertyValueType::OptionalExpression => ("optionalExpression", "OPTIONAL_EXPRESSION"),
        PropertyValueType::OptionalBoolExpression => {
            ("optionalBoolExpression", "OPTIONAL_BOOL_EXPRESSION")
        }
        PropertyValueType::OptionalButtonStyle => ("optionalButtonStyle", "OPTIONAL_BUTTON_STYLE"),
        PropertyValueType::OptionalButtonSize => ("optionalButtonSize", "OPTIONAL_BUTTON_SIZE"),
        PropertyValueType::OptionalButtonShape => ("optionalButtonShape", "OPTIONAL_BUTTON_SHAPE"),
        PropertyValueType::OptionalColorExpression => {
            ("optionalColorExpression", "OPTIONAL_COLOR_EXPRESSION")
        }
        PropertyValueType::ActionList => ("actionList", "ACTION_LIST"),
        PropertyValueType::ShapeMeasurement => ("shapeMeasurement", "SHAPE_MEASUREMENT"),
        PropertyValueType::OptionalAnimationSpec => {
            ("optionalAnimationSpec", "OPTIONAL_ANIMATION_SPEC")
        }
    }
}

fn property_default_name(default: PropertyDefault) -> &'static str {
    match default {
        PropertyDefault::Required => "required",
        PropertyDefault::Null => "null",
        PropertyDefault::ShapeMeasurementNone => "shapeMeasurementNone",
    }
}

fn modifier_stage_name(stage: NativeModifierStage) -> &'static str {
    match stage {
        NativeModifierStage::Layout => "layout",
        NativeModifierStage::Background => "background",
        NativeModifierStage::Border => "border",
        NativeModifierStage::Shadow => "shadow",
        NativeModifierStage::Effects => "effects",
        NativeModifierStage::Accessibility => "accessibility",
        NativeModifierStage::Animation => "animation",
    }
}

fn property_default_kotlin_name(default: PropertyDefault) -> &'static str {
    match default {
        PropertyDefault::Required => "REQUIRED",
        PropertyDefault::Null => "NULL",
        PropertyDefault::ShapeMeasurementNone => "SHAPE_MEASUREMENT_NONE",
    }
}

fn modifier_stage_kotlin_name(stage: NativeModifierStage) -> &'static str {
    match stage {
        NativeModifierStage::Layout => "LAYOUT",
        NativeModifierStage::Background => "BACKGROUND",
        NativeModifierStage::Border => "BORDER",
        NativeModifierStage::Shadow => "SHADOW",
        NativeModifierStage::Effects => "EFFECTS",
        NativeModifierStage::Accessibility => "ACCESSIBILITY",
        NativeModifierStage::Animation => "ANIMATION",
    }
}

fn component_identity_swift(identity: ComponentIdentity) -> &'static str {
    match identity {
        ComponentIdentity::Declaration => "declaration",
        ComponentIdentity::MountedNode => "mountedNode",
        ComponentIdentity::KeyedItem => "keyedItem",
        ComponentIdentity::NavigationRoute => "navigationRoute",
    }
}

fn component_identity_kotlin(identity: ComponentIdentity) -> &'static str {
    match identity {
        ComponentIdentity::Declaration => "DECLARATION",
        ComponentIdentity::MountedNode => "MOUNTED_NODE",
        ComponentIdentity::KeyedItem => "KEYED_ITEM",
        ComponentIdentity::NavigationRoute => "NAVIGATION_ROUTE",
    }
}

fn component_layout_swift(layout: ComponentLayout) -> &'static str {
    match layout {
        ComponentLayout::Leaf => "leaf",
        ComponentLayout::Container => "container",
        ComponentLayout::Overlay => "overlay",
        ComponentLayout::Virtualized => "virtualized",
        ComponentLayout::NativeHost => "nativeHost",
    }
}

fn component_layout_kotlin(layout: ComponentLayout) -> &'static str {
    match layout {
        ComponentLayout::Leaf => "LEAF",
        ComponentLayout::Container => "CONTAINER",
        ComponentLayout::Overlay => "OVERLAY",
        ComponentLayout::Virtualized => "VIRTUALIZED",
        ComponentLayout::NativeHost => "NATIVE_HOST",
    }
}

fn component_accessibility_swift(accessibility: ComponentAccessibility) -> &'static str {
    match accessibility {
        ComponentAccessibility::NativeDefault => "nativeDefault",
        ComponentAccessibility::ExplicitSemantics => "explicitSemantics",
        ComponentAccessibility::Decorative => "decorative",
        ComponentAccessibility::Container => "container",
    }
}

fn component_accessibility_kotlin(accessibility: ComponentAccessibility) -> &'static str {
    match accessibility {
        ComponentAccessibility::NativeDefault => "NATIVE_DEFAULT",
        ComponentAccessibility::ExplicitSemantics => "EXPLICIT_SEMANTICS",
        ComponentAccessibility::Decorative => "DECORATIVE",
        ComponentAccessibility::Container => "CONTAINER",
    }
}

fn component_lifecycle_swift(lifecycle: ComponentLifecycle) -> &'static str {
    match lifecycle {
        ComponentLifecycle::Mounted => "mounted",
        ComponentLifecycle::Visibility => "visibility",
        ComponentLifecycle::EventScoped => "eventScoped",
        ComponentLifecycle::NativeOwned => "nativeOwned",
    }
}

fn component_lifecycle_kotlin(lifecycle: ComponentLifecycle) -> &'static str {
    match lifecycle {
        ComponentLifecycle::Mounted => "MOUNTED",
        ComponentLifecycle::Visibility => "VISIBILITY",
        ComponentLifecycle::EventScoped => "EVENT_SCOPED",
        ComponentLifecycle::NativeOwned => "NATIVE_OWNED",
    }
}

fn component_animation_swift(animation: ComponentAnimation) -> &'static str {
    match animation {
        ComponentAnimation::NativeTransaction => "nativeTransaction",
        ComponentAnimation::Transition => "transition",
        ComponentAnimation::ContinuousNative => "continuousNative",
        ComponentAnimation::None => "none",
    }
}

fn component_animation_kotlin(animation: ComponentAnimation) -> &'static str {
    match animation {
        ComponentAnimation::NativeTransaction => "NATIVE_TRANSACTION",
        ComponentAnimation::Transition => "TRANSITION",
        ComponentAnimation::ContinuousNative => "CONTINUOUS_NATIVE",
        ComponentAnimation::None => "NONE",
    }
}

fn dependency_policy_swift(policy: NativeDependencyPolicy) -> &'static str {
    match policy {
        NativeDependencyPolicy::None => "none",
        NativeDependencyPolicy::TypedArguments => "typedArguments",
    }
}

fn dependency_policy_kotlin(policy: NativeDependencyPolicy) -> &'static str {
    match policy {
        NativeDependencyPolicy::None => "NONE",
        NativeDependencyPolicy::TypedArguments => "TYPED_ARGUMENTS",
    }
}

fn render_swift_component_contracts() -> String {
    use std::fmt::Write as _;

    let mut output = String::from("enum NexaDevNativeValueType: String {\n");
    for value_type in PropertyValueType::ALL {
        let (swift, _) = native_value_type_case(*value_type);
        let _ = writeln!(output, "    case {swift} = \"{}\"", value_type.name());
    }
    output
        .push_str("}\n\nenum NexaDevNativeDefault { case required, null, shapeMeasurementNone }\n");
    output.push_str("enum NexaDevModifierStage { case layout, background, border, shadow, effects, accessibility, animation }\n");
    output.push_str("enum NexaDevIdentityPolicy { case declaration, mountedNode, keyedItem, navigationRoute }\n");
    output.push_str(
        "enum NexaDevLayoutPolicy { case leaf, container, overlay, virtualized, nativeHost }\n",
    );
    output.push_str("enum NexaDevAccessibilityPolicy { case nativeDefault, explicitSemantics, decorative, container }\n");
    output.push_str(
        "enum NexaDevLifecyclePolicy { case mounted, visibility, eventScoped, nativeOwned }\n",
    );
    output.push_str("enum NexaDevAnimationPolicy { case nativeTransaction, transition, continuousNative, none }\n");
    output.push_str("enum NexaDevDependencyPolicy { case none, typedArguments }\n");
    output.push_str("struct NexaDevNativeArgument { let name: String; let type: NexaDevNativeValueType; let defaultValue: NexaDevNativeDefault }\n");
    output.push_str("enum NexaDevEffectiveDefaultValue { case boolean(Bool) }\n");
    output.push_str("struct NexaDevEffectiveDefault { let argument: String; let value: NexaDevEffectiveDefaultValue }\n");
    output.push_str(
        "struct NexaDevChildSlot { let name: String; let repeated: Bool; let optional: Bool }\n",
    );
    output.push_str(
        "struct NexaDevEventBinding { let property: String; let parameters: [String] }\n",
    );
    output.push_str("struct NexaDevComponentStrategy { let plan: String; let axis: String; let axisParameters: String; let swiftAot: String; let iosDev: String; let kotlinAot: String; let androidDev: String; let kotlinPageSnap: String?; let swiftPlatformRow: String; let kotlinPlatformRow: String; let swiftPlatformList: String?; let iosDevPlatformList: String?; let kotlinPlatformList: String?; let androidDevPlatformList: String? }\n");
    output.push_str("struct NexaDevComponentContract { let family: NexaDevRenderFamily; let identity: NexaDevIdentityPolicy; let layout: NexaDevLayoutPolicy; let accessibility: NexaDevAccessibilityPolicy; let lifecycle: NexaDevLifecyclePolicy; let animation: NexaDevAnimationPolicy; let dependencies: NexaDevDependencyPolicy; let swiftPrimitive: String?; let kotlinPrimitive: String?; let arguments: [NexaDevNativeArgument]; let effectiveDefaults: [NexaDevEffectiveDefault]; let childSlots: [NexaDevChildSlot]; let bindings: [NexaDevEventBinding]; let modifierOrder: [NexaDevModifierStage]; let strategies: [NexaDevComponentStrategy] }\n\n");
    output.push_str(
        "let nexaDevComponentContracts: [NexaDevNodeTag: NexaDevComponentContract] = [\n",
    );
    for kind in NodeKind::ALL {
        let contract = component_contract(*kind);
        let _ = writeln!(
            output,
            "    .{}: NexaDevComponentContract(family: .{}, identity: .{}, layout: .{}, accessibility: .{}, lifecycle: .{}, animation: .{}, dependencies: .{}, swiftPrimitive: {}, kotlinPrimitive: {}, arguments: [",
            kind.swift_name(),
            contract.family.swift_name(),
            component_identity_swift(contract.identity),
            component_layout_swift(contract.layout),
            component_accessibility_swift(contract.accessibility),
            component_lifecycle_swift(contract.lifecycle),
            component_animation_swift(contract.animation),
            dependency_policy_swift(contract.dependencies),
            swift_optional_literal(contract.swift_primitive),
            swift_optional_literal(contract.kotlin_primitive)
        );
        for argument in contract.arguments {
            let (value_type, _) = native_value_type_case(argument.value_type);
            let _ = writeln!(
                output,
                "        NexaDevNativeArgument(name: \"{}\", type: .{}, defaultValue: .{}),",
                argument.name,
                value_type,
                property_default_name(argument.default)
            );
        }
        output.push_str("    ], effectiveDefaults: [");
        for entry in contract.effective_defaults {
            let value = match entry.value {
                NativeEffectiveDefault::Boolean(value) => format!(".boolean({value})"),
            };
            let _ = writeln!(
                output,
                "        NexaDevEffectiveDefault(argument: \"{}\", value: {}),",
                entry.argument, value
            );
        }
        output.push_str("    ], childSlots: [");
        for slot in contract.child_slots {
            let _ = write!(
                output,
                "NexaDevChildSlot(name: \"{}\", repeated: {}, optional: {}), ",
                slot.name, slot.repeated, slot.optional
            );
        }
        output.push_str("], bindings: [");
        for binding in contract.bindings {
            let parameters = binding
                .parameters
                .iter()
                .map(|value| format!("\"{value}\""))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(
                output,
                "NexaDevEventBinding(property: \"{}\", parameters: [{}]), ",
                binding.property, parameters
            );
        }
        output.push_str("], modifierOrder: [");
        for modifier in contract.modifier_order {
            let _ = write!(output, ".{}, ", modifier_stage_name(*modifier));
        }
        output.push_str(" ], strategies: [");
        for strategy in contract.strategies {
            let page_snap = strategy
                .kotlin_page_snap
                .map_or_else(|| "nil".to_owned(), |value| format!("\"{value}\""));
            let swift_platform_list = strategy
                .swift_platform_list
                .map_or_else(|| "nil".to_owned(), |value| format!("\"{value}\""));
            let ios_dev_platform_list = strategy
                .ios_dev_platform_list
                .map_or_else(|| "nil".to_owned(), |value| format!("\"{value}\""));
            let kotlin_platform_list = strategy
                .kotlin_platform_list
                .map_or_else(|| "nil".to_owned(), |value| format!("\"{value}\""));
            let android_dev_platform_list = strategy
                .android_dev_platform_list
                .map_or_else(|| "nil".to_owned(), |value| format!("\"{value}\""));
            let _ = write!(
                output,
                "NexaDevComponentStrategy(plan: \"{:?}\", axis: \"{:?}\", axisParameters: \"{:?}\", swiftAot: \"{}\", iosDev: \"{}\", kotlinAot: \"{}\", androidDev: \"{}\", kotlinPageSnap: {}, swiftPlatformRow: \"{}\", kotlinPlatformRow: \"{}\", swiftPlatformList: {}, iosDevPlatformList: {}, kotlinPlatformList: {}, androidDevPlatformList: {}), ",
                strategy.plan,
                strategy.axis,
                strategy.axis_parameters,
                strategy.swift_aot,
                strategy.ios_dev,
                strategy.kotlin_aot,
                strategy.android_dev,
                page_snap,
                strategy.swift_platform_row,
                strategy.kotlin_platform_row,
                swift_platform_list,
                ios_dev_platform_list,
                kotlin_platform_list,
                android_dev_platform_list
            );
        }
        output.push_str(" ]),\n");
    }
    output.push_str("]\nfunc nexaDevComponentContract(for tag: NexaDevNodeTag) -> NexaDevComponentContract {\n    switch tag {\n");
    for kind in NodeKind::ALL {
        let _ = writeln!(
            output,
            "    case .{}: return nexaDevComponentContracts[.{}]!",
            kind.swift_name(),
            kind.swift_name(),
        );
    }
    output.push_str("    }\n}\n");
    output
}

fn swift_optional_literal(value: Option<&str>) -> String {
    value.map_or_else(|| "nil".to_owned(), |value| format!("\"{value}\""))
}

fn render_kotlin_component_contracts() -> String {
    use std::fmt::Write as _;

    let mut output =
        String::from("internal enum class NexaDevNativeValueType(val wireName: String) {\n");
    for value_type in PropertyValueType::ALL {
        let (_, kotlin) = native_value_type_case(*value_type);
        let _ = writeln!(output, "    {kotlin}(\"{}\"),", value_type.name());
    }
    output.push_str(
        "}\nenum class NexaDevNativeDefault { REQUIRED, NULL, SHAPE_MEASUREMENT_NONE }\n",
    );
    output.push_str("enum class NexaDevModifierStage { LAYOUT, BACKGROUND, BORDER, SHADOW, EFFECTS, ACCESSIBILITY, ANIMATION }\n");
    output.push_str("enum class NexaDevIdentityPolicy { DECLARATION, MOUNTED_NODE, KEYED_ITEM, NAVIGATION_ROUTE }\n");
    output.push_str(
        "enum class NexaDevLayoutPolicy { LEAF, CONTAINER, OVERLAY, VIRTUALIZED, NATIVE_HOST }\n",
    );
    output.push_str("enum class NexaDevAccessibilityPolicy { NATIVE_DEFAULT, EXPLICIT_SEMANTICS, DECORATIVE, CONTAINER }\n");
    output.push_str(
        "enum class NexaDevLifecyclePolicy { MOUNTED, VISIBILITY, EVENT_SCOPED, NATIVE_OWNED }\n",
    );
    output.push_str("enum class NexaDevAnimationPolicy { NATIVE_TRANSACTION, TRANSITION, CONTINUOUS_NATIVE, NONE }\n");
    output.push_str("enum class NexaDevDependencyPolicy { NONE, TYPED_ARGUMENTS }\n");
    output.push_str("internal data class NexaDevNativeArgument(val name: String, val type: NexaDevNativeValueType, val defaultValue: NexaDevNativeDefault)\n");
    output.push_str("internal sealed interface NexaDevEffectiveDefaultValue { data class Boolean(val value: kotlin.Boolean) : NexaDevEffectiveDefaultValue }\n");
    output.push_str("internal data class NexaDevEffectiveDefault(val argument: String, val value: NexaDevEffectiveDefaultValue)\n");
    output.push_str("internal data class NexaDevChildSlot(val name: String, val repeated: Boolean, val optional: Boolean)\n");
    output.push_str("internal data class NexaDevEventBinding(val property: String, val parameters: List<String>)\n");
    output.push_str("internal data class NexaDevComponentStrategy(val plan: String, val axis: String, val axisParameters: String, val swiftAot: String, val iosDev: String, val kotlinAot: String, val androidDev: String, val kotlinPageSnap: String?, val swiftPlatformRow: String, val kotlinPlatformRow: String, val swiftPlatformList: String?, val iosDevPlatformList: String?, val kotlinPlatformList: String?, val androidDevPlatformList: String?)\n");
    output.push_str("internal data class NexaDevComponentContract(val family: NexaDevRenderFamily, val identity: NexaDevIdentityPolicy, val layout: NexaDevLayoutPolicy, val accessibility: NexaDevAccessibilityPolicy, val lifecycle: NexaDevLifecyclePolicy, val animation: NexaDevAnimationPolicy, val dependencies: NexaDevDependencyPolicy, val swiftPrimitive: String?, val kotlinPrimitive: String?, val arguments: List<NexaDevNativeArgument>, val effectiveDefaults: List<NexaDevEffectiveDefault>, val childSlots: List<NexaDevChildSlot>, val bindings: List<NexaDevEventBinding>, val modifierOrder: List<NexaDevModifierStage>, val strategies: List<NexaDevComponentStrategy>)\n");
    output.push_str("internal object NexaDevComponentContracts {\n    val all: Map<NexaDevNodeTag, NexaDevComponentContract> = mapOf(\n");
    for kind in NodeKind::ALL {
        let contract = component_contract(*kind);
        let swift_primitive = contract
            .swift_primitive
            .map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""));
        let kotlin_primitive = contract
            .kotlin_primitive
            .map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""));
        let _ = writeln!(
            output,
            "        NexaDevNodeTag.{} to NexaDevComponentContract(NexaDevRenderFamily.{}, NexaDevIdentityPolicy.{}, NexaDevLayoutPolicy.{}, NexaDevAccessibilityPolicy.{}, NexaDevLifecyclePolicy.{}, NexaDevAnimationPolicy.{}, NexaDevDependencyPolicy.{}, {}, {}, listOf(",
            kind.kotlin_name(),
            contract.family.kotlin_name(),
            component_identity_kotlin(contract.identity),
            component_layout_kotlin(contract.layout),
            component_accessibility_kotlin(contract.accessibility),
            component_lifecycle_kotlin(contract.lifecycle),
            component_animation_kotlin(contract.animation),
            dependency_policy_kotlin(contract.dependencies),
            swift_primitive,
            kotlin_primitive
        );
        for argument in contract.arguments {
            let (_, value_type) = native_value_type_case(argument.value_type);
            let _ = writeln!(
                output,
                "            NexaDevNativeArgument(\"{}\", NexaDevNativeValueType.{}, NexaDevNativeDefault.{}),",
                argument.name,
                value_type,
                property_default_kotlin_name(argument.default)
            );
        }
        output.push_str("        ), listOf(");
        for entry in contract.effective_defaults {
            let value = match entry.value {
                NativeEffectiveDefault::Boolean(value) => {
                    format!("NexaDevEffectiveDefaultValue.Boolean({value})")
                }
            };
            let _ = write!(
                output,
                "NexaDevEffectiveDefault(\"{}\", {}), ",
                entry.argument, value
            );
        }
        output.push_str("), listOf(");
        for slot in contract.child_slots {
            let _ = write!(
                output,
                "NexaDevChildSlot(\"{}\", {}, {}), ",
                slot.name, slot.repeated, slot.optional
            );
        }
        output.push_str("), listOf(");
        for binding in contract.bindings {
            let parameters = binding
                .parameters
                .iter()
                .map(|value| format!("\"{value}\""))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(
                output,
                "NexaDevEventBinding(\"{}\", listOf({})), ",
                binding.property, parameters
            );
        }
        output.push_str("), listOf(");
        for modifier in contract.modifier_order {
            let _ = write!(
                output,
                "NexaDevModifierStage.{}, ",
                modifier_stage_kotlin_name(*modifier)
            );
        }
        output.push_str("), listOf(");
        for strategy in contract.strategies {
            let page_snap = strategy
                .kotlin_page_snap
                .map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""));
            let kotlin_platform_list = strategy
                .kotlin_platform_list
                .map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""));
            let android_dev_platform_list = strategy
                .android_dev_platform_list
                .map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""));
            let swift_platform_list = strategy
                .swift_platform_list
                .map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""));
            let ios_dev_platform_list = strategy
                .ios_dev_platform_list
                .map_or_else(|| "null".to_owned(), |value| format!("\"{value}\""));
            let _ = write!(
                output,
                "NexaDevComponentStrategy(\"{:?}\", \"{:?}\", \"{:?}\", \"{}\", \"{}\", \"{}\", \"{}\", {}, \"{}\", \"{}\", {}, {}, {}, {}), ",
                strategy.plan,
                strategy.axis,
                strategy.axis_parameters,
                strategy.swift_aot,
                strategy.ios_dev,
                strategy.kotlin_aot,
                strategy.android_dev,
                page_snap,
                strategy.swift_platform_row,
                strategy.kotlin_platform_row,
                swift_platform_list,
                ios_dev_platform_list,
                kotlin_platform_list,
                android_dev_platform_list
            );
        }
        output.push_str(")),\n");
    }
    output.push_str("    )\n\n    fun forKind(kind: NexaDevNodeTag): NexaDevComponentContract = when (kind) {\n");
    for kind in NodeKind::ALL {
        let _ = writeln!(
            output,
            "        NexaDevNodeTag.{} -> all.getValue(NexaDevNodeTag.{})",
            kind.kotlin_name(),
            kind.kotlin_name(),
        );
    }
    output.push_str("    }\n}\n");
    output
}

fn render_kotlin_kind_catalog<T: KindDescriptor>(name: &str, kinds: &[T]) -> String {
    let mut output = format!("internal object {name} {{\n");
    for kind in kinds {
        output.push_str(&format!(
            "    const val {} = \"{}\"\n",
            kind.kotlin_name(),
            kind.wire_name()
        ));
    }
    output.push_str("}\n");
    output
}

fn render_kotlin_dispatch_kind<T: KindDescriptor>(name: &str, kinds: &[T]) -> String {
    let mut output = format!("internal enum class {name}(val wireName: String) {{\n");
    for kind in kinds {
        output.push_str(&format!(
            "    {}(\"{}\"),\n",
            kind.kotlin_name(),
            kind.wire_name(),
        ));
    }
    output.push_str("    ;\n\n    companion object {\n        fun decode(wireName: String): ");
    output.push_str(name);
    output.push_str("? = when (wireName) {\n");
    for kind in kinds {
        output.push_str(&format!(
            "            \"{}\" -> {}\n",
            kind.wire_name(),
            kind.kotlin_name(),
        ));
    }
    output.push_str("            else -> null\n        }\n    }\n}\n\n");
    output
}

trait KindDescriptor {
    fn wire_name(&self) -> &'static str;
    fn swift_name(&self) -> &'static str;
    fn kotlin_name(&self) -> &'static str;
}

macro_rules! impl_kind_descriptor {
    ($($kind:ty),+ $(,)?) => {$ (
        impl KindDescriptor for $kind {
            fn wire_name(&self) -> &'static str { (*self).wire_name() }
            fn swift_name(&self) -> &'static str { (*self).swift_name() }
            fn kotlin_name(&self) -> &'static str { (*self).kotlin_name() }
        }
    )+ };
}

impl_kind_descriptor!(
    NodeKind,
    ChildGroupKind,
    LayoutKind,
    ShapeProperty,
    ForEachProperty,
    LayoutProperty,
    TextProperty,
    ButtonProperty,
    ActionKind,
    ExprKind,
    CollectionMutationKind
);

define_kind_catalog! {
    CollectionTransformKind {
        Map => ("Map", "map", "MAP"),
        FlatMap => ("FlatMap", "flatMap", "FLAT_MAP"),
        Filter => ("Filter", "filter", "FILTER"),
        Reduce => ("Reduce", "reduce", "REDUCE"),
        SortedBy => ("SortedBy", "sortedBy", "SORTED_BY"),
        GroupedBy => ("GroupedBy", "groupedBy", "GROUPED_BY")
    }
}

define_kind_catalog! {
    ArithmeticOperationKind {
        Subtract => ("Subtract", "subtract", "SUBTRACT"),
        Multiply => ("Multiply", "multiply", "MULTIPLY"),
        Divide => ("Divide", "divide", "DIVIDE"),
        Remainder => ("Remainder", "remainder", "REMAINDER")
    }
}

define_kind_catalog! {
    BinaryOperationKind {
        And => ("And", "and", "AND"),
        Or => ("Or", "or", "OR"),
        Contains => ("Contains", "contains", "CONTAINS"),
        Equal => ("Equal", "equal", "EQUAL"),
        NotEqual => ("NotEqual", "notEqual", "NOT_EQUAL"),
        Less => ("Less", "less", "LESS"),
        LessEqual => ("LessEqual", "lessEqual", "LESS_EQUAL"),
        Greater => ("Greater", "greater", "GREATER"),
        GreaterEqual => ("GreaterEqual", "greaterEqual", "GREATER_EQUAL")
    }
}

impl_kind_descriptor!(
    CollectionTransformKind,
    ArithmeticOperationKind,
    BinaryOperationKind
);

/// Generates the static Swift kind tables consumed by the iOS DevRuntime.
pub fn render_swift_kind_catalogs() -> String {
    let mut output = String::new();
    output.push_str(&render_swift_property_catalog(
        "NexaDevShapeProperty",
        SHAPE_PROPERTIES,
    ));
    output.push_str(&render_swift_property_catalog(
        "NexaDevForEachProperty",
        FOREACH_PROPERTIES,
    ));
    output.push_str(&render_swift_property_catalog(
        "NexaDevLayoutProperty",
        LAYOUT_PROPERTIES,
    ));
    output.push_str(&render_swift_property_catalog(
        "NexaDevTextProperty",
        TEXT_PROPERTIES,
    ));
    output.push_str(&render_swift_property_catalog(
        "NexaDevButtonProperty",
        BUTTON_PROPERTIES,
    ));
    output.push_str(&render_swift_kind_catalog("NexaDevNodeKind", NodeKind::ALL));
    output.push_str(&render_swift_node_tags());
    output.push_str(&render_swift_component_contracts());
    output.push_str(&render_swift_kind_catalog(
        "NexaDevLayoutKind",
        LayoutKind::ALL,
    ));
    output.push_str(&render_swift_kind_catalog(
        "NexaDevChildGroupKind",
        ChildGroupKind::ALL,
    ));
    output.push_str(&render_swift_kind_catalog(
        "NexaDevActionKind",
        ActionKind::ALL,
    ));
    output.push_str(&render_swift_dispatch_kind(
        "NexaDevActionDispatchKind",
        ActionKind::ALL,
    ));
    output.push_str(&render_swift_kind_catalog(
        "NexaDevCollectionMutationKind",
        CollectionMutationKind::ALL,
    ));
    output.push_str(&render_swift_dispatch_kind(
        "NexaDevCollectionMutationDispatchKind",
        CollectionMutationKind::ALL,
    ));
    output.push_str(&render_swift_kind_catalog("NexaDevExprKind", ExprKind::ALL));
    output.push_str(&render_swift_dispatch_kind(
        "NexaDevExprDispatchKind",
        ExprKind::ALL,
    ));
    output.push_str(&render_swift_kind_catalog(
        "NexaDevCollectionTransformKind",
        CollectionTransformKind::ALL,
    ));
    output.push_str(&render_swift_kind_catalog(
        "NexaDevArithmeticOperationKind",
        ArithmeticOperationKind::ALL,
    ));
    output.push_str(&render_swift_kind_catalog(
        "NexaDevBinaryOperationKind",
        BinaryOperationKind::ALL,
    ));
    output
}

/// Generates the static Kotlin kind tables consumed by the Android DevRuntime.
pub fn render_kotlin_kind_catalogs() -> String {
    let mut output = String::new();
    output.push_str(&render_kotlin_property_catalog(
        "NexaDevShapeProperty",
        SHAPE_PROPERTIES,
    ));
    output.push_str(&render_kotlin_property_catalog(
        "NexaDevForEachProperty",
        FOREACH_PROPERTIES,
    ));
    output.push_str(&render_kotlin_property_catalog(
        "NexaDevLayoutProperty",
        LAYOUT_PROPERTIES,
    ));
    output.push_str(&render_kotlin_property_catalog(
        "NexaDevTextProperty",
        TEXT_PROPERTIES,
    ));
    output.push_str(&render_kotlin_property_catalog(
        "NexaDevButtonProperty",
        BUTTON_PROPERTIES,
    ));
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevNodeKind",
        NodeKind::ALL,
    ));
    output.push_str(&render_kotlin_node_tags());
    output.push_str(&render_kotlin_component_contracts());
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevLayoutKind",
        LayoutKind::ALL,
    ));
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevChildGroupKind",
        ChildGroupKind::ALL,
    ));
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevActionKind",
        ActionKind::ALL,
    ));
    output.push_str(&render_kotlin_dispatch_kind(
        "NexaDevActionDispatchKind",
        ActionKind::ALL,
    ));
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevCollectionMutationKind",
        CollectionMutationKind::ALL,
    ));
    output.push_str(&render_kotlin_dispatch_kind(
        "NexaDevCollectionMutationDispatchKind",
        CollectionMutationKind::ALL,
    ));
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevExprKind",
        ExprKind::ALL,
    ));
    output.push_str(&render_kotlin_dispatch_kind(
        "NexaDevExprDispatchKind",
        ExprKind::ALL,
    ));
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevCollectionTransformKind",
        CollectionTransformKind::ALL,
    ));
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevArithmeticOperationKind",
        ArithmeticOperationKind::ALL,
    ));
    output.push_str(&render_kotlin_kind_catalog(
        "NexaDevBinaryOperationKind",
        BinaryOperationKind::ALL,
    ));
    output
}

define_kind_catalog! {
    ActionKind {
        Expression => ("Expression", "expression", "EXPRESSION"),
        NavigationPush => ("NavigationPush", "navigationPush", "NAVIGATION_PUSH"),
        NavigationBack => ("NavigationBack", "navigationBack", "NAVIGATION_BACK"),
        NavigationBackWithResult => ("NavigationBackWithResult", "navigationBackWithResult", "NAVIGATION_BACK_WITH_RESULT"),
        NavigationCommand => ("NavigationCommand", "navigationCommand", "NAVIGATION_COMMAND"),
        Let => ("Let", "letBinding", "LET"),
        Return => ("Return", "returnAction", "RETURN"),
        Assign => ("Assign", "assign", "ASSIGN"),
        NativePropertyAssign => ("NativePropertyAssign", "nativePropertyAssign", "NATIVE_PROPERTY_ASSIGN"),
        NativeEventSubscribe => ("NativeEventSubscribe", "nativeEventSubscribe", "NATIVE_EVENT_SUBSCRIBE"),
        NetworkStatusSubscribe => ("NetworkStatusSubscribe", "networkStatusSubscribe", "NETWORK_STATUS_SUBSCRIBE"),
        CollectionMutation => ("CollectionMutation", "collectionMutation", "COLLECTION_MUTATION"),
        TaskLaunch => ("TaskLaunch", "taskLaunch", "TASK_LAUNCH"),
        TaskCancel => ("TaskCancel", "taskCancel", "TASK_CANCEL"),
        WithAnimation => ("WithAnimation", "withAnimation", "WITH_ANIMATION"),
        If => ("If", "ifAction", "IF"),
        For => ("For", "forLoop", "FOR"),
        ForMap => ("ForMap", "forMap", "FOR_MAP"),
        While => ("While", "whileLoop", "WHILE"),
        TryCatch => ("TryCatch", "tryCatch", "TRY_CATCH"),
        Break => ("Break", "breakAction", "BREAK"),
        Continue => ("Continue", "continueAction", "CONTINUE")
    }
}

define_kind_catalog! {
    ExprKind {
        This => ("This", "thisValue", "THIS"),
        String => ("String", "literalString", "STRING"),
        AdaptiveColor => ("AdaptiveColor", "adaptiveColor", "ADAPTIVE_COLOR"),
        LocalizedText => ("LocalizedText", "localizedText", "LOCALIZED_TEXT"),
        Located => ("Located", "located", "LOCATED"),
        Interpolation => ("Interpolation", "interpolation", "INTERPOLATION"),
        Bool => ("Bool", "literalBool", "BOOL"),
        Number => ("Number", "literalNumber", "NUMBER"),
        State => ("State", "state", "STATE"),
        Local => ("Local", "local", "LOCAL"),
        AnimatedState => ("AnimatedState", "animatedState", "ANIMATED_STATE"),
        EnumValue => ("EnumValue", "enumValue", "ENUM_VALUE"),
        PluginEnumValue => ("PluginEnumValue", "pluginEnumValue", "PLUGIN_ENUM_VALUE"),
        PluginEnumConstructor => ("PluginEnumConstructor", "pluginEnumConstructor", "PLUGIN_ENUM_CONSTRUCTOR"),
        PluginEnumOptionalConstructor => ("PluginEnumOptionalConstructor", "pluginEnumOptionalConstructor", "PLUGIN_ENUM_OPTIONAL_CONSTRUCTOR"),
        ComponentRefCreate => ("ComponentRefCreate", "componentRefCreate", "COMPONENT_REF_CREATE"),
        Add => ("Add", "add", "ADD"),
        Concat => ("Concat", "concat", "CONCAT"),
        Arithmetic => ("Arithmetic", "arithmetic", "ARITHMETIC"),
        Negate => ("Negate", "negate", "NEGATE"),
        Not => ("Not", "not", "NOT"),
        Binary => ("Binary", "binary", "BINARY"),
        Contains => ("Contains", "contains", "CONTAINS"),
        Array => ("Array", "array", "ARRAY"),
        Set => ("Set", "set", "SET"),
        Map => ("Map", "map", "MAP"),
        Pair => ("Pair", "pair", "PAIR"),
        Triple => ("Triple", "triple", "TRIPLE"),
        Call => ("Call", "call", "CALL"),
        CollectionTransform => ("CollectionTransform", "collectionTransform", "COLLECTION_TRANSFORM"),
        CollectionUtility => ("CollectionUtility", "collectionUtility", "COLLECTION_UTILITY"),
        Conditional => ("Conditional", "conditional", "CONDITIONAL"),
        Selection => ("Selection", "selection", "SELECTION"),
        Closure => ("Closure", "closure", "CLOSURE"),
        NativeCall => ("NativeCall", "nativeCall", "NATIVE_CALL"),
        NetworkFetch => ("NetworkFetch", "networkFetch", "NETWORK_FETCH"),
        NetworkDownload => ("NetworkDownload", "networkDownload", "NETWORK_DOWNLOAD"),
        PathJoin => ("PathJoin", "pathJoin", "PATH_JOIN"),
        FileExists => ("FileExists", "fileExists", "FILE_EXISTS"),
        FileReadText => ("FileReadText", "fileReadText", "FILE_READ_TEXT"),
        FileReadBytes => ("FileReadBytes", "fileReadBytes", "FILE_READ_BYTES"),
        FileWriteText => ("FileWriteText", "fileWriteText", "FILE_WRITE_TEXT"),
        FileWriteBytes => ("FileWriteBytes", "fileWriteBytes", "FILE_WRITE_BYTES"),
        FileDelete => ("FileDelete", "fileDelete", "FILE_DELETE"),
        BytesFromText => ("BytesFromText", "bytesFromText", "BYTES_FROM_TEXT"),
        BytesFromArray => ("BytesFromArray", "bytesFromArray", "BYTES_FROM_ARRAY"),
        BytesCount => ("BytesCount", "bytesCount", "BYTES_COUNT"),
        TimeCall => ("TimeCall", "timeCall", "TIME_CALL"),
        LogCall => ("LogCall", "logCall", "LOG_CALL"),
        PermissionOp => ("PermissionOp", "permissionOp", "PERMISSION_OP"),
        Index => ("Index", "index", "INDEX"),
        Member => ("Member", "member", "MEMBER"),
        Range => ("Range", "range", "RANGE"),
        Null => ("Null", "nullValue", "NULL"),
        Coalesce => ("Coalesce", "coalesce", "COALESCE"),
        Await => ("Await", "awaitExpr", "AWAIT"),
        TryAwait => ("TryAwait", "tryAwait", "TRY_AWAIT"),
        Icon => ("Icon", "icon", "ICON"),
        IconWith => ("IconWith", "iconWith", "ICON_WITH"),
        ResultOk => ("ResultOk", "resultOk", "RESULT_OK"),
        ResultErr => ("ResultErr", "resultErr", "RESULT_ERR"),
        Try => ("Try", "tryExpr", "TRY"),
        IsRegularWidth => ("IsRegularWidth", "isRegularWidth", "IS_REGULAR_WIDTH"),
        IsCompactWidth => ("IsCompactWidth", "isCompactWidth", "IS_COMPACT_WIDTH"),
        IsRegularHeight => ("IsRegularHeight", "isRegularHeight", "IS_REGULAR_HEIGHT"),
        IsCompactHeight => ("IsCompactHeight", "isCompactHeight", "IS_COMPACT_HEIGHT"),
        ScreenWidth => ("ScreenWidth", "screenWidth", "SCREEN_WIDTH"),
        ScreenHeight => ("ScreenHeight", "screenHeight", "SCREEN_HEIGHT"),
        SystemInset => ("SystemInset", "systemInset", "SYSTEM_INSET"),
        NavigationCanGoBack => ("NavigationCanGoBack", "navigationCanGoBack", "NAVIGATION_CAN_GO_BACK"),
        NavigationPushForResult => ("NavigationPushForResult", "navigationPushForResult", "NAVIGATION_PUSH_FOR_RESULT")
    }
}

define_kind_catalog! {
    CollectionMutationKind {
        ArrayAppend => ("ArrayAppend", "arrayAppend", "ARRAY_APPEND"),
        ArrayRemoveAt => ("ArrayRemoveAt", "arrayRemoveAt", "ARRAY_REMOVE_AT"),
        ArrayMove => ("ArrayMove", "arrayMove", "ARRAY_MOVE"),
        ArrayMoveSubset => ("ArrayMoveSubset", "arrayMoveSubset", "ARRAY_MOVE_SUBSET"),
        SetInsert => ("SetInsert", "setInsert", "SET_INSERT"),
        SetRemove => ("SetRemove", "setRemove", "SET_REMOVE"),
        MapSet => ("MapSet", "mapSet", "MAP_SET"),
        MapRemove => ("MapRemove", "mapRemove", "MAP_REMOVE"),
        MapClear => ("MapClear", "mapClear", "MAP_CLEAR"),
        Replace => ("Replace", "replace", "REPLACE")
    }
}

impl crate::Node {
    /// Returns the visual identity kind used to preserve existing stable node IDs.
    pub const fn identity_kind(&self) -> NodeKind {
        match self {
            Self::Layout { kind, .. } => match kind {
                crate::LayoutKind::Column => NodeKind::Column,
                crate::LayoutKind::Row => NodeKind::Row,
                crate::LayoutKind::Stack => NodeKind::Stack,
            },
            _ => self.kind(),
        }
    }

    /// Visits stable child slots with their serialized paths in one catalog.
    ///
    /// The path is relative to the value stored under the node's serialized
    /// tag. Native DevRuntimes use it to index the original JSON node objects
    /// without reimplementing the IR tree shape on each platform.
    pub fn visit_child_groups(&self, mut visit: impl FnMut(&str, Vec<String>, &[Self], bool)) {
        let field = |name: &str| vec![name.to_owned()];
        use crate::Node;
        match self {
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
            | Node::RefreshControl { children, .. } => {
                visit(
                    ChildGroupKind::Body.wire_name(),
                    field("children"),
                    children,
                    true,
                );
            }
            Node::KeyboardAware {
                children, toolbar, ..
            } => {
                visit(
                    ChildGroupKind::Body.wire_name(),
                    field("children"),
                    children,
                    true,
                );
                if let Some(toolbar) = toolbar {
                    visit(
                        ChildGroupKind::Toolbar.wire_name(),
                        field("toolbar"),
                        toolbar,
                        true,
                    );
                }
            }
            Node::NavigationTitle(config) => {
                if !config.custom_content.is_empty() {
                    visit(
                        ChildGroupKind::NavigationTitleContent.wire_name(),
                        field("custom_content"),
                        &config.custom_content,
                        true,
                    );
                }
                if !config.toolbars.is_empty() {
                    visit(
                        ChildGroupKind::NavigationTitleToolbar.wire_name(),
                        field("toolbars"),
                        &config.toolbars,
                        true,
                    );
                }
            }
            Node::ViewInsets { child, .. } => {
                visit(
                    ChildGroupKind::Body.wire_name(),
                    field("child"),
                    std::slice::from_ref(child.as_ref()),
                    false,
                );
            }
            Node::SafeAreaInset {
                content, children, ..
            } => {
                visit(
                    ChildGroupKind::SafeAreaContent.wire_name(),
                    field("content"),
                    content,
                    true,
                );
                visit(
                    ChildGroupKind::Body.wire_name(),
                    field("children"),
                    children,
                    true,
                );
            }
            Node::ScrollHeader {
                header, children, ..
            } => {
                visit(
                    ChildGroupKind::Header.wire_name(),
                    field("header"),
                    header,
                    true,
                );
                visit(
                    ChildGroupKind::Body.wire_name(),
                    field("children"),
                    children,
                    true,
                );
            }
            Node::NavigationSplitView {
                sidebar, detail, ..
            } => {
                visit(
                    ChildGroupKind::Sidebar.wire_name(),
                    field("sidebar"),
                    sidebar,
                    true,
                );
                visit(
                    ChildGroupKind::Detail.wire_name(),
                    field("detail"),
                    detail,
                    true,
                );
            }
            Node::Pressable {
                children,
                context_menu,
                ..
            } => {
                visit(
                    ChildGroupKind::Body.wire_name(),
                    field("children"),
                    children,
                    true,
                );
                if !context_menu.is_empty() {
                    visit(
                        ChildGroupKind::ContextMenu.wire_name(),
                        field("context_menu"),
                        context_menu,
                        true,
                    );
                }
            }
            Node::FastList { plan } => {
                use crate::ListPlan;
                match plan.as_ref() {
                    ListPlan::Count { common, .. } => {
                        visit(
                            ChildGroupKind::Body.wire_name(),
                            vec![
                                "plan".into(),
                                "Count".into(),
                                "common".into(),
                                "children".into(),
                            ],
                            &common.children,
                            true,
                        );
                        if let Some(nodes) = common.sticky_header.as_deref() {
                            visit(
                                ChildGroupKind::StickyHeader.wire_name(),
                                vec![
                                    "plan".into(),
                                    "Count".into(),
                                    "common".into(),
                                    "sticky_header".into(),
                                ],
                                nodes,
                                true,
                            );
                        }
                        if let Some(swipe) = &common.swipe_actions {
                            visit(
                                ChildGroupKind::SwipeActions.wire_name(),
                                vec![
                                    "plan".into(),
                                    "Count".into(),
                                    "common".into(),
                                    "swipe_actions".into(),
                                    "children".into(),
                                ],
                                &swipe.children,
                                true,
                            );
                        }
                    }
                    ListPlan::Items { common, .. } => {
                        visit(
                            ChildGroupKind::Body.wire_name(),
                            vec![
                                "plan".into(),
                                "Items".into(),
                                "common".into(),
                                "children".into(),
                            ],
                            &common.children,
                            true,
                        );
                        if let Some(nodes) = common.sticky_header.as_deref() {
                            visit(
                                ChildGroupKind::StickyHeader.wire_name(),
                                vec![
                                    "plan".into(),
                                    "Items".into(),
                                    "common".into(),
                                    "sticky_header".into(),
                                ],
                                nodes,
                                true,
                            );
                        }
                        if let Some(swipe) = &common.swipe_actions {
                            visit(
                                ChildGroupKind::SwipeActions.wire_name(),
                                vec![
                                    "plan".into(),
                                    "Items".into(),
                                    "common".into(),
                                    "swipe_actions".into(),
                                    "children".into(),
                                ],
                                &swipe.children,
                                true,
                            );
                        }
                    }
                    ListPlan::Sections { common, .. } => {
                        visit(
                            ChildGroupKind::Body.wire_name(),
                            vec![
                                "plan".into(),
                                "Sections".into(),
                                "common".into(),
                                "children".into(),
                            ],
                            &common.children,
                            true,
                        );
                        if let Some(nodes) = common.section_header.as_deref() {
                            visit(
                                ChildGroupKind::SectionHeader.wire_name(),
                                vec![
                                    "plan".into(),
                                    "Sections".into(),
                                    "common".into(),
                                    "section_header".into(),
                                ],
                                nodes,
                                true,
                            );
                        }
                        if let Some(swipe) = &common.swipe_actions {
                            visit(
                                ChildGroupKind::SwipeActions.wire_name(),
                                vec![
                                    "plan".into(),
                                    "Sections".into(),
                                    "common".into(),
                                    "swipe_actions".into(),
                                    "children".into(),
                                ],
                                &swipe.children,
                                true,
                            );
                        }
                    }
                }
            }
            Node::ForEach { children, .. } => visit(
                ChildGroupKind::Body.wire_name(),
                field("children"),
                children,
                true,
            ),
            Node::If {
                then_body,
                else_body,
                ..
            } => {
                visit(
                    ChildGroupKind::Then.wire_name(),
                    field("then_body"),
                    then_body,
                    true,
                );
                if let Some(nodes) = else_body {
                    visit(
                        ChildGroupKind::Else.wire_name(),
                        field("else_body"),
                        nodes,
                        true,
                    );
                }
            }
            Node::When {
                cases, else_body, ..
            } => {
                for (index, case) in cases.iter().enumerate() {
                    let group = format!("{}:{index}", ChildGroupKind::Case.wire_name());
                    visit(
                        &group,
                        vec!["cases".into(), index.to_string(), "body".into()],
                        &case.body,
                        true,
                    );
                }
                if let Some(else_body) = else_body {
                    visit(
                        ChildGroupKind::Else.wire_name(),
                        field("else_body"),
                        else_body,
                        true,
                    );
                }
            }
            Node::SelectionScope { children, .. } => {
                visit(
                    ChildGroupKind::Body.wire_name(),
                    field("children"),
                    children,
                    true,
                );
            }
            Node::AppBottomBar {
                tabs, custom_bar, ..
            } => {
                for (index, tab) in tabs.iter().enumerate() {
                    let group = format!("{}:{}", ChildGroupKind::Tab.wire_name(), tab.index);
                    visit(
                        &group,
                        vec!["tabs".into(), index.to_string(), "children".into()],
                        &tab.children,
                        true,
                    );
                }
                if let Some(custom_bar) = custom_bar {
                    visit(
                        ChildGroupKind::CustomBar.wire_name(),
                        field("custom_bar"),
                        custom_bar,
                        true,
                    );
                }
            }
            Node::PagePager { pages, .. } => {
                for (index, page) in pages.iter().enumerate() {
                    let group = format!("{}:{index}", ChildGroupKind::Page.wire_name());
                    visit(&group, vec!["pages".into(), index.to_string()], page, true);
                }
            }
            Node::ComponentCall {
                children: Some(children),
                ..
            }
            | Node::NativeComponentCall {
                children: Some(children),
                ..
            } => {
                visit(
                    ChildGroupKind::Content.wire_name(),
                    field("children"),
                    children,
                    true,
                );
            }
            _ => {}
        }
    }
}

impl crate::Expr {
    pub const fn kind(&self) -> ExprKind {
        use crate::Expr;
        match self {
            Expr::This(_) => ExprKind::This,
            Expr::String(_) => ExprKind::String,
            Expr::AdaptiveColor { .. } => ExprKind::AdaptiveColor,
            Expr::LocalizedText { .. } => ExprKind::LocalizedText,
            Expr::Located { .. } => ExprKind::Located,
            Expr::Interpolation(_) => ExprKind::Interpolation,
            Expr::Bool(_) => ExprKind::Bool,
            Expr::Number { .. } => ExprKind::Number,
            Expr::State(..) => ExprKind::State,
            Expr::Local(..) => ExprKind::Local,
            Expr::AnimatedState(..) => ExprKind::AnimatedState,
            Expr::EnumValue { .. } | Expr::EnumPayloadValue { .. } => ExprKind::EnumValue,
            Expr::PluginEnumValue { .. } => ExprKind::PluginEnumValue,
            Expr::PluginEnumConstructor { .. } => ExprKind::PluginEnumConstructor,
            Expr::PluginEnumOptionalConstructor { .. } => ExprKind::PluginEnumOptionalConstructor,
            Expr::ComponentRefCreate { .. } => ExprKind::ComponentRefCreate,
            Expr::Add(..) => ExprKind::Add,
            Expr::Concat(..) => ExprKind::Concat,
            Expr::Arithmetic { .. } => ExprKind::Arithmetic,
            Expr::Negate { .. } => ExprKind::Negate,
            Expr::Not(_) => ExprKind::Not,
            Expr::Binary { .. } => ExprKind::Binary,
            Expr::Contains { .. } => ExprKind::Contains,
            Expr::Array(_) => ExprKind::Array,
            Expr::Set(_) => ExprKind::Set,
            Expr::Map(_) => ExprKind::Map,
            Expr::Pair(..) => ExprKind::Pair,
            Expr::Triple(..) => ExprKind::Triple,
            Expr::Call { .. } => ExprKind::Call,
            Expr::CollectionTransform { .. } => ExprKind::CollectionTransform,
            Expr::CollectionUtility { .. } => ExprKind::CollectionUtility,
            Expr::Conditional { .. } => ExprKind::Conditional,
            Expr::Selection { .. } => ExprKind::Selection,
            Expr::Closure { .. } => ExprKind::Closure,
            Expr::NativeCall { .. } => ExprKind::NativeCall,
            Expr::NetworkFetch(..) => ExprKind::NetworkFetch,
            Expr::NetworkDownload { .. } => ExprKind::NetworkDownload,
            Expr::PathJoin { .. } => ExprKind::PathJoin,
            Expr::FileExists { .. } => ExprKind::FileExists,
            Expr::FileReadText { .. } => ExprKind::FileReadText,
            Expr::FileReadBytes { .. } => ExprKind::FileReadBytes,
            Expr::FileWriteText { .. } => ExprKind::FileWriteText,
            Expr::FileWriteBytes { .. } => ExprKind::FileWriteBytes,
            Expr::FileDelete { .. } => ExprKind::FileDelete,
            Expr::BytesFromText { .. } => ExprKind::BytesFromText,
            Expr::BytesFromArray { .. } => ExprKind::BytesFromArray,
            Expr::BytesCount { .. } => ExprKind::BytesCount,
            Expr::TimeCall { .. } => ExprKind::TimeCall,
            Expr::LogCall { .. } => ExprKind::LogCall,
            Expr::PermissionOp { .. } => ExprKind::PermissionOp,
            Expr::Index { .. } => ExprKind::Index,
            Expr::Member { .. } => ExprKind::Member,
            Expr::Range { .. } => ExprKind::Range,
            Expr::Null(_) => ExprKind::Null,
            Expr::Coalesce(..) => ExprKind::Coalesce,
            Expr::Await(_) => ExprKind::Await,
            Expr::TryAwait(_) => ExprKind::TryAwait,
            Expr::Icon(_) => ExprKind::Icon,
            Expr::IconWith { .. } => ExprKind::IconWith,
            Expr::ResultOk { .. } => ExprKind::ResultOk,
            Expr::ResultErr { .. } => ExprKind::ResultErr,
            Expr::Try { .. } => ExprKind::Try,
            Expr::IsRegularWidth => ExprKind::IsRegularWidth,
            Expr::IsCompactWidth => ExprKind::IsCompactWidth,
            Expr::IsRegularHeight => ExprKind::IsRegularHeight,
            Expr::IsCompactHeight => ExprKind::IsCompactHeight,
            Expr::ScreenWidth => ExprKind::ScreenWidth,
            Expr::ScreenHeight => ExprKind::ScreenHeight,
            Expr::SystemInset(_) => ExprKind::SystemInset,
            Expr::NavigationCanGoBack => ExprKind::NavigationCanGoBack,
            Expr::NavigationPushForResult { .. } => ExprKind::NavigationPushForResult,
        }
    }
}

impl crate::Action {
    pub const fn kind(&self) -> ActionKind {
        use crate::Action;
        match self {
            Action::Expression(_) => ActionKind::Expression,
            Action::NavigationPush { .. } => ActionKind::NavigationPush,
            Action::NavigationBack => ActionKind::NavigationBack,
            Action::NavigationBackWithResult { .. } => ActionKind::NavigationBackWithResult,
            Action::NavigationCommand(_) => ActionKind::NavigationCommand,
            Action::Let { .. } => ActionKind::Let,
            Action::Return { .. } => ActionKind::Return,
            Action::Assign { .. } => ActionKind::Assign,
            Action::NativePropertyAssign { .. } => ActionKind::NativePropertyAssign,
            Action::NativeEventSubscribe { .. } => ActionKind::NativeEventSubscribe,
            Action::NetworkStatusSubscribe { .. } => ActionKind::NetworkStatusSubscribe,
            Action::CollectionMutation { .. } => ActionKind::CollectionMutation,
            Action::TaskLaunch { .. } => ActionKind::TaskLaunch,
            Action::TaskCancel { .. } => ActionKind::TaskCancel,
            Action::WithAnimation { .. } => ActionKind::WithAnimation,
            Action::If { .. } => ActionKind::If,
            Action::For { .. } => ActionKind::For,
            Action::ForMap { .. } => ActionKind::ForMap,
            Action::While { .. } => ActionKind::While,
            Action::TryCatch { .. } => ActionKind::TryCatch,
            Action::Break => ActionKind::Break,
            Action::Continue => ActionKind::Continue,
        }
    }
}

impl crate::CollectionMutation {
    pub const fn kind(self) -> CollectionMutationKind {
        match self {
            Self::ArrayAppend => CollectionMutationKind::ArrayAppend,
            Self::ArrayRemoveAt => CollectionMutationKind::ArrayRemoveAt,
            Self::ArrayMove => CollectionMutationKind::ArrayMove,
            Self::ArrayMoveSubset => CollectionMutationKind::ArrayMoveSubset,
            Self::SetInsert => CollectionMutationKind::SetInsert,
            Self::SetRemove => CollectionMutationKind::SetRemove,
            Self::MapSet => CollectionMutationKind::MapSet,
            Self::MapRemove => CollectionMutationKind::MapRemove,
            Self::MapClear => CollectionMutationKind::MapClear,
            Self::Replace => CollectionMutationKind::Replace,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActionKind, ArithmeticOperationKind, BUTTON_PROPERTIES, BinaryOperationKind,
        ButtonProperty, ChildGroupKind, CollectionMutationKind, CollectionTransformKind, ExprKind,
        FOREACH_PROPERTIES, ForEachProperty, KindDescriptor, LAYOUT_PROPERTIES, LayoutKind,
        LayoutProperty, NativeEffectiveDefault, NodeKind, NodeRenderFamily, PropertyDefault,
        PropertyDescriptor, PropertyValueType, SHAPE_PROPERTIES, ShapeProperty, TEXT_PROPERTIES,
        TextProperty, component_contract, render_kotlin_component_contracts,
        render_kotlin_kind_catalogs, render_kotlin_node_tags, render_swift_component_contracts,
        render_swift_kind_catalogs, render_swift_node_tags,
    };
    use std::collections::HashSet;

    fn assert_catalog_is_unique_and_generated<T: KindDescriptor>(
        kinds: &[T],
        swift: &str,
        kotlin: &str,
    ) {
        let mut wire_names = HashSet::with_capacity(kinds.len());
        let mut swift_names = HashSet::with_capacity(kinds.len());
        let mut kotlin_names = HashSet::with_capacity(kinds.len());
        for kind in kinds {
            assert!(wire_names.insert(kind.wire_name()), "duplicate wire tag");
            assert!(
                swift_names.insert(kind.swift_name()),
                "duplicate Swift name"
            );
            assert!(
                kotlin_names.insert(kind.kotlin_name()),
                "duplicate Kotlin name"
            );
            assert!(
                swift.contains(&format!(
                    "public static let {} = \"{}\"",
                    kind.swift_name(),
                    kind.wire_name()
                )),
                "Swift schema omitted {}",
                kind.wire_name()
            );
            assert!(
                kotlin.contains(&format!(
                    "const val {} = \"{}\"",
                    kind.kotlin_name(),
                    kind.wire_name()
                )),
                "Kotlin schema omitted {}",
                kind.wire_name()
            );
        }
    }

    fn assert_dispatch_catalog_is_generated<T: KindDescriptor>(
        name: &str,
        kinds: &[T],
        swift: &str,
        kotlin: &str,
    ) {
        assert!(swift.contains(&format!("enum {name}: String {{")));
        assert!(kotlin.contains(&format!("enum class {name}(val wireName: String) {{")));
        for kind in kinds {
            assert!(
                swift.contains(&format!(
                    "case {} = \"{}\"",
                    kind.swift_name(),
                    kind.wire_name()
                )),
                "Swift {name} dispatch omitted {}",
                kind.wire_name()
            );
            assert!(
                kotlin.contains(&format!("{}(\"{}\")", kind.kotlin_name(), kind.wire_name())),
                "Kotlin {name} dispatch omitted {}",
                kind.wire_name()
            );
            assert!(swift.contains(&format!(
                "case \"{}\": return .{}",
                kind.wire_name(),
                kind.swift_name()
            )));
            assert!(kotlin.contains(&format!(
                "\"{}\" -> {}",
                kind.wire_name(),
                kind.kotlin_name()
            )));
        }
    }

    fn assert_node_fields_match_catalog<P: KindDescriptor>(
        node: crate::Node,
        variant: &str,
        descriptors: &[PropertyDescriptor<P>],
    ) {
        let encoded = serde_json::to_value(node).expect("serialize typed node");
        let fields = encoded
            .get(variant)
            .and_then(serde_json::Value::as_object)
            .expect("node uses its externally tagged IR variant");
        let serialized = fields.keys().map(String::as_str).collect::<HashSet<_>>();
        let catalogued = descriptors
            .iter()
            .map(|descriptor| descriptor.property.wire_name())
            .collect::<HashSet<_>>();
        assert_eq!(serialized, catalogued, "{variant} properties drifted");
    }

    #[test]
    fn shared_kind_catalogs_generate_unique_tags_for_both_dev_runtimes() {
        let swift = render_swift_kind_catalogs();
        let kotlin = render_kotlin_kind_catalogs();
        assert_catalog_is_unique_and_generated(NodeKind::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(LayoutKind::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(ChildGroupKind::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(ShapeProperty::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(ForEachProperty::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(LayoutProperty::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(TextProperty::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(ButtonProperty::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(ActionKind::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(ExprKind::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(CollectionMutationKind::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(CollectionTransformKind::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(ArithmeticOperationKind::ALL, &swift, &kotlin);
        assert_catalog_is_unique_and_generated(BinaryOperationKind::ALL, &swift, &kotlin);
        assert_dispatch_catalog_is_generated(
            "NexaDevActionDispatchKind",
            ActionKind::ALL,
            &swift,
            &kotlin,
        );
        assert_dispatch_catalog_is_generated(
            "NexaDevExprDispatchKind",
            ExprKind::ALL,
            &swift,
            &kotlin,
        );
        assert_dispatch_catalog_is_generated(
            "NexaDevCollectionMutationDispatchKind",
            CollectionMutationKind::ALL,
            &swift,
            &kotlin,
        );
    }

    #[test]
    fn component_contracts_generate_exhaustive_native_dispatch_metadata() {
        let swift_tags = render_swift_node_tags();
        let kotlin_tags = render_kotlin_node_tags();
        let swift_contracts = render_swift_component_contracts();
        let kotlin_contracts = render_kotlin_component_contracts();
        assert!(swift_contracts.contains("let strategies: [NexaDevComponentStrategy]"));
        assert!(kotlin_contracts.contains("val strategies: List<NexaDevComponentStrategy>"));

        for strategy in component_contract(NodeKind::FastList).strategies {
            for generated in [&swift_contracts, &kotlin_contracts] {
                assert!(generated.contains(&format!("{:?}", strategy.plan)));
                assert!(generated.contains(&format!("{:?}", strategy.axis)));
                assert!(generated.contains(strategy.swift_aot));
                assert!(generated.contains(strategy.ios_dev));
                assert!(generated.contains(strategy.kotlin_aot));
                assert!(generated.contains(strategy.android_dev));
                if let Some(pager) = strategy.kotlin_page_snap {
                    assert!(generated.contains(pager));
                }
            }
        }

        for kind in NodeKind::ALL {
            let contract = component_contract(*kind);
            assert_eq!(contract.kind, *kind);
            assert!(NodeRenderFamily::ALL.contains(&contract.family));
            assert!(swift_contracts.contains(&format!(
                "identity: .{}, layout: .{}, accessibility: .{}, lifecycle: .{}, animation: .{}, dependencies: .{}",
                super::component_identity_swift(contract.identity),
                super::component_layout_swift(contract.layout),
                super::component_accessibility_swift(contract.accessibility),
                super::component_lifecycle_swift(contract.lifecycle),
                super::component_animation_swift(contract.animation),
                super::dependency_policy_swift(contract.dependencies),
            )));
            assert!(kotlin_contracts.contains(&format!(
                "NexaDevIdentityPolicy.{}, NexaDevLayoutPolicy.{}, NexaDevAccessibilityPolicy.{}, NexaDevLifecyclePolicy.{}, NexaDevAnimationPolicy.{}, NexaDevDependencyPolicy.{},",
                super::component_identity_kotlin(contract.identity),
                super::component_layout_kotlin(contract.layout),
                super::component_accessibility_kotlin(contract.accessibility),
                super::component_lifecycle_kotlin(contract.lifecycle),
                super::component_animation_kotlin(contract.animation),
                super::dependency_policy_kotlin(contract.dependencies),
            )));
            assert!(swift_tags.contains(&format!("case {} =", kind.swift_name())));
            assert!(swift_tags.contains(&format!(
                "case \"{}\": return .{}",
                kind.wire_name(),
                kind.swift_name()
            )));
            assert!(kotlin_tags.contains(&format!(
                "\"{}\" -> {}",
                kind.wire_name(),
                kind.kotlin_name()
            )));
            assert!(swift_tags.contains(&format!(
                "case .{}: return .{}",
                kind.swift_name(),
                contract.family.swift_name()
            )));
            assert!(kotlin_tags.contains(&format!(
                "{}(NexaDevNodeKind.{}, NexaDevRenderFamily.{}),",
                kind.kotlin_name(),
                kind.kotlin_name(),
                contract.family.kotlin_name()
            )));
            assert!(
                swift_contracts
                    .contains(&format!(".{}: NexaDevComponentContract", kind.swift_name()))
            );
            assert!(swift_contracts.contains(&format!(
                "case .{}: return nexaDevComponentContracts[.{}]!",
                kind.swift_name(),
                kind.swift_name()
            )));
            assert!(kotlin_contracts.contains(&format!(
                "NexaDevNodeTag.{} to NexaDevComponentContract",
                kind.kotlin_name()
            )));
            assert!(kotlin_contracts.contains(&format!(
                "NexaDevNodeTag.{} -> all.getValue(NexaDevNodeTag.{})",
                kind.kotlin_name(),
                kind.kotlin_name()
            )));

            let argument_names = contract
                .arguments
                .iter()
                .map(|argument| argument.name)
                .collect::<HashSet<_>>();
            assert_eq!(
                argument_names.len(),
                contract.arguments.len(),
                "duplicate argument in {}",
                kind.wire_name()
            );
            let child_names = contract
                .child_slots
                .iter()
                .map(|slot| slot.name)
                .collect::<HashSet<_>>();
            assert_eq!(
                child_names.len(),
                contract.child_slots.len(),
                "duplicate child slot in {}",
                kind.wire_name()
            );
            let binding_names = contract
                .bindings
                .iter()
                .map(|binding| binding.property)
                .collect::<HashSet<_>>();
            assert_eq!(
                binding_names.len(),
                contract.bindings.len(),
                "duplicate event binding in {}",
                kind.wire_name()
            );

            if let Some(primitive) = contract.swift_primitive {
                assert!(
                    swift_contracts.contains(primitive),
                    "Swift primitive missing for {}",
                    kind.wire_name()
                );
            }
            if let Some(primitive) = contract.kotlin_primitive {
                assert!(
                    kotlin_contracts.contains(primitive),
                    "Kotlin primitive missing for {}",
                    kind.wire_name()
                );
            }

            // Every declared effective default must name an optional
            // contract argument and appear in both generated Dev tables, so
            // absent-argument values cannot drift into handwritten literals.
            let mut effective_names = HashSet::with_capacity(contract.effective_defaults.len());
            for entry in contract.effective_defaults {
                assert!(
                    effective_names.insert(entry.argument),
                    "duplicate effective default in {}",
                    kind.wire_name()
                );
                let argument = contract
                    .arguments
                    .iter()
                    .find(|argument| argument.name == entry.argument)
                    .unwrap_or_else(|| {
                        panic!(
                            "effective default {} is not a contract argument of {}",
                            entry.argument,
                            kind.wire_name()
                        )
                    });
                assert_eq!(
                    argument.default,
                    PropertyDefault::Null,
                    "effective default {} of {} must target an optional argument",
                    entry.argument,
                    kind.wire_name()
                );
                let value = match entry.value {
                    NativeEffectiveDefault::Boolean(value) => value.to_string(),
                };
                assert!(
                    swift_contracts.contains(&format!(
                        "NexaDevEffectiveDefault(argument: \"{}\", value: .boolean({value}))",
                        entry.argument
                    )),
                    "Swift effective default missing for {}.{}",
                    kind.wire_name(),
                    entry.argument
                );
                assert!(
                    kotlin_contracts.contains(&format!(
                        "NexaDevEffectiveDefault(\"{}\", NexaDevEffectiveDefaultValue.Boolean({value}))",
                        entry.argument
                    )),
                    "Kotlin effective default missing for {}.{}",
                    kind.wire_name(),
                    entry.argument
                );
            }
        }
    }

    #[test]
    fn effective_boolean_defaults_match_the_audited_inventory() {
        let mut inventory = Vec::new();
        for kind in NodeKind::ALL {
            for entry in component_contract(*kind).effective_defaults {
                let value = match entry.value {
                    NativeEffectiveDefault::Boolean(value) => value,
                };
                inventory.push((kind.wire_name(), entry.argument, value));
            }
        }
        inventory.sort_unstable();
        assert_eq!(
            inventory,
            vec![
                ("Button", "disabled", false),
                ("Button", "loading", false),
                ("NavigationLink", "guard", true),
                ("TextInput", "focused", false),
            ],
            "effective defaults changed; update deliberate additions with backend consumption"
        );
    }

    #[test]
    fn foreach_property_catalog_matches_typed_ir_and_declares_types() {
        let for_each = crate::Node::ForEach {
            collection: crate::Expr::Array(Vec::new()),
            item: "item".to_owned(),
            index: "index".to_owned(),
            children: Vec::new(),
        };
        let encoded = serde_json::to_value(for_each).expect("serialize ForEach IR");
        let fields = encoded
            .get("ForEach")
            .and_then(serde_json::Value::as_object)
            .expect("ForEach is externally tagged");
        let serialized = fields.keys().map(String::as_str).collect::<HashSet<_>>();
        let catalogued = FOREACH_PROPERTIES
            .iter()
            .map(|descriptor| descriptor.property.wire_name())
            .collect::<HashSet<_>>();
        assert_eq!(serialized, catalogued);

        for descriptor in FOREACH_PROPERTIES {
            assert_eq!(descriptor.default, PropertyDefault::Required);
            let expected = match descriptor.property {
                ForEachProperty::Collection => PropertyValueType::Expression,
                ForEachProperty::Item | ForEachProperty::Index => PropertyValueType::String,
                ForEachProperty::Children => PropertyValueType::NodeList,
            };
            assert_eq!(descriptor.value_type, expected);
        }
    }

    #[test]
    fn common_node_property_catalogs_match_typed_ir_and_defaults() {
        assert_node_fields_match_catalog(
            crate::Node::Layout {
                kind: crate::LayoutKind::Column,
                gap: crate::NumberExpression::Static(12.0),
                style: crate::ViewStyle::default(),
                children: Vec::new(),
            },
            "Layout",
            LAYOUT_PROPERTIES,
        );
        assert_node_fields_match_catalog(
            crate::Node::Text {
                value: crate::Expr::Bool(true),
                style: crate::TextStyle::default(),
            },
            "Text",
            TEXT_PROPERTIES,
        );
        assert_node_fields_match_catalog(
            crate::Node::Button {
                label: crate::Expr::Bool(true),
                icon: None,
                loading: None,
                disabled: None,
                style: None,
                size: None,
                shape: None,
                tint: None,
                glass: false,
                accessibility_label: None,
                actions: Vec::new(),
            },
            "Button",
            BUTTON_PROPERTIES,
        );

        for descriptor in LAYOUT_PROPERTIES {
            assert_eq!(descriptor.default, PropertyDefault::Required);
            assert_eq!(
                descriptor.value_type,
                match descriptor.property {
                    LayoutProperty::Kind => PropertyValueType::LayoutKind,
                    LayoutProperty::Gap => PropertyValueType::NumberExpression,
                    LayoutProperty::Style => PropertyValueType::ViewStyle,
                    LayoutProperty::Children => PropertyValueType::NodeList,
                }
            );
        }
        for descriptor in TEXT_PROPERTIES {
            assert_eq!(descriptor.default, PropertyDefault::Required);
            assert_eq!(
                descriptor.value_type,
                match descriptor.property {
                    TextProperty::Value => PropertyValueType::Expression,
                    TextProperty::Style => PropertyValueType::TextStyle,
                }
            );
        }
        for descriptor in BUTTON_PROPERTIES {
            let (value_type, default) = match descriptor.property {
                ButtonProperty::Label => (PropertyValueType::Expression, PropertyDefault::Required),
                ButtonProperty::Icon => {
                    (PropertyValueType::OptionalExpression, PropertyDefault::Null)
                }
                ButtonProperty::Loading | ButtonProperty::Disabled => (
                    PropertyValueType::OptionalBoolExpression,
                    PropertyDefault::Null,
                ),
                ButtonProperty::Style => (
                    PropertyValueType::OptionalButtonStyle,
                    PropertyDefault::Null,
                ),
                ButtonProperty::Size => {
                    (PropertyValueType::OptionalButtonSize, PropertyDefault::Null)
                }
                ButtonProperty::Shape => (
                    PropertyValueType::OptionalButtonShape,
                    PropertyDefault::Null,
                ),
                ButtonProperty::Tint => (
                    PropertyValueType::OptionalColorExpression,
                    PropertyDefault::Null,
                ),
                ButtonProperty::Glass => (PropertyValueType::Boolean, PropertyDefault::Required),
                ButtonProperty::AccessibilityLabel => {
                    (PropertyValueType::OptionalExpression, PropertyDefault::Null)
                }
                ButtonProperty::Actions => {
                    (PropertyValueType::ActionList, PropertyDefault::Required)
                }
            };
            assert_eq!(descriptor.value_type, value_type);
            assert_eq!(descriptor.default, default);
        }
    }

    #[test]
    fn shape_property_catalog_matches_typed_ir_and_declares_defaults() {
        let shape = crate::Node::Shape {
            shape: crate::ButtonShape::Circle,
            width: crate::NumberExpression::Static(25.0),
            height: crate::NumberExpression::Static(25.0),
            fill: crate::ColorExpression::Static(crate::ColorValue::Static(crate::Color {
                red: 230,
                green: 75,
                blue: 115,
                alpha: 255,
            })),
            offset_x: crate::NumberExpression::Static(0.0),
            offset_y: crate::NumberExpression::Static(0.0),
            measurement: crate::ShapeMeasurement::Both,
            animation: Some(crate::AnimationSpec::Linear),
        };
        let encoded = serde_json::to_value(shape).expect("serialize Shape IR");
        let fields = encoded
            .get("Shape")
            .and_then(serde_json::Value::as_object)
            .expect("Shape is externally tagged");
        let serialized = fields.keys().map(String::as_str).collect::<HashSet<_>>();
        let catalogued = SHAPE_PROPERTIES
            .iter()
            .map(|descriptor| descriptor.property.wire_name())
            .collect::<HashSet<_>>();
        assert_eq!(serialized, catalogued);

        for descriptor in SHAPE_PROPERTIES {
            match descriptor.property {
                ShapeProperty::Shape => {
                    assert_eq!(descriptor.value_type, PropertyValueType::ButtonShape);
                    assert_eq!(descriptor.default, PropertyDefault::Required);
                }
                ShapeProperty::Width
                | ShapeProperty::Height
                | ShapeProperty::OffsetX
                | ShapeProperty::OffsetY => {
                    assert_eq!(descriptor.value_type, PropertyValueType::NumberExpression);
                    assert_eq!(descriptor.default, PropertyDefault::Required);
                }
                ShapeProperty::Fill => {
                    assert_eq!(descriptor.value_type, PropertyValueType::ColorExpression);
                    assert_eq!(descriptor.default, PropertyDefault::Required);
                }
                ShapeProperty::Measurement => {
                    assert_eq!(descriptor.value_type, PropertyValueType::ShapeMeasurement);
                    assert_eq!(descriptor.default, PropertyDefault::ShapeMeasurementNone);
                }
                ShapeProperty::Animation => {
                    assert_eq!(
                        descriptor.value_type,
                        PropertyValueType::OptionalAnimationSpec
                    );
                    assert_eq!(descriptor.default, PropertyDefault::Null);
                }
            }
        }
    }
}
