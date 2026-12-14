//! Shared typed contracts for AOT and DevRuntime component dispatch.

use super::{NodeKind, NodeRenderFamily, PropertyDefault, PropertyValueType};
use crate::{LayoutKind, ListAxis, ListPlan};

/// Version of the shared component contract layout. Version 2 adds explicit
/// FastList plan/axis dispatch strategies while preserving the original scalar
/// primitive fields for single-strategy consumers.
pub const COMPONENT_CONTRACT_VERSION: u16 = 2;

/// A typed native argument owned by a shared component contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeArgument {
    pub name: &'static str,
    pub value_type: PropertyValueType,
    pub default: PropertyDefault,
}

/// Effective value used by an adapter when an optional typed argument is
/// absent. This is separate from `PropertyDefault`, which describes the IR
/// field's required/null encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeEffectiveDefault {
    Boolean(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeEffectiveDefaultEntry {
    pub argument: &'static str,
    pub value: NativeEffectiveDefault,
}

/// Ordered modifier stages applied after the component's native primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeModifierStage {
    Layout,
    Background,
    Border,
    Shadow,
    Effects,
    Accessibility,
    Animation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentIdentity {
    Declaration,
    MountedNode,
    KeyedItem,
    NavigationRoute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentLayout {
    Leaf,
    Container,
    Overlay,
    Virtualized,
    NativeHost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentAccessibility {
    NativeDefault,
    ExplicitSemantics,
    Decorative,
    Container,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentLifecycle {
    Mounted,
    Visibility,
    EventScoped,
    NativeOwned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentAnimation {
    NativeTransaction,
    Transition,
    ContinuousNative,
    None,
}

/// Binding dependencies are instance-specific. This rule tells the compiler
/// whether to derive those edges from the component's typed arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeDependencyPolicy {
    None,
    TypedArguments,
}

/// One declared child slot. Repeated slots preserve source order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeChildSlot {
    pub name: &'static str,
    pub repeated: bool,
    pub optional: bool,
}

/// One native event binding emitted by a component contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeEventBinding {
    pub property: &'static str,
    pub parameters: &'static [&'static str],
}

/// Component semantics consumed by native backends and DevRuntime code
/// generation. A missing primitive name means the contract has no single named native
/// primitive for that route: structural nodes may be lowered by an enclosing
/// host, while generated code may emit a family-specific native view inline.
/// Multi-strategy components such as FastList list exact dispatch entries in
/// `strategies`; scalar primitive fields remain for compatibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentContract {
    pub kind: NodeKind,
    pub family: NodeRenderFamily,
    pub identity: ComponentIdentity,
    pub layout: ComponentLayout,
    pub accessibility: ComponentAccessibility,
    pub lifecycle: ComponentLifecycle,
    pub animation: ComponentAnimation,
    pub dependencies: NativeDependencyPolicy,
    pub swift_primitive: Option<&'static str>,
    pub kotlin_primitive: Option<&'static str>,
    /// Native implementation dispatch for components whose lowering selects
    /// among multiple strategies. Empty for single-strategy components.
    pub strategies: &'static [ComponentNativeStrategy],
    pub arguments: &'static [NativeArgument],
    pub effective_defaults: &'static [NativeEffectiveDefaultEntry],
    pub child_slots: &'static [NativeChildSlot],
    pub bindings: &'static [NativeEventBinding],
    pub modifier_order: &'static [NativeModifierStage],
}

impl ComponentContract {
    /// Effective value for an optional argument when the source omits it.
    /// Returns `None` when the contract declares no effective default, or the
    /// declared default is not boolean. AOT backends and DevRuntime tables
    /// must source absent-argument values from here, not handwritten literals.
    pub fn effective_bool_default(&self, argument: &str) -> Option<bool> {
        self.effective_defaults
            .iter()
            .find(|entry| entry.argument == argument)
            .and_then(|entry| match entry.value {
                NativeEffectiveDefault::Boolean(value) => Some(value),
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ComponentPlanKind {
    Count,
    Items,
    Sections,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ComponentAxisKind {
    Vertical,
    Horizontal,
    Grid,
    AutoGrid,
    Masonry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentAxisParameters {
    Linear,
    FixedColumns,
    MinimumCellWidth,
    FixedColumnsVariableHeight,
}

/// Exact public native entry points for a plan/axis combination. Kotlin page
/// snapping is a separate pager route; Swift keeps page snapping as an option
/// on its axis-selected primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentNativeStrategy {
    pub plan: ComponentPlanKind,
    pub axis: ComponentAxisKind,
    pub axis_parameters: ComponentAxisParameters,
    pub swift_aot: &'static str,
    pub ios_dev: &'static str,
    pub kotlin_aot: &'static str,
    pub android_dev: &'static str,
    pub kotlin_page_snap: Option<&'static str>,
    /// Optional per-row host used when the validated plan enables swipe or
    /// reorder behavior. This is a separate row modifier stage, not a second
    /// outer list strategy.
    pub swift_platform_row: &'static str,
    pub kotlin_platform_row: &'static str,
    /// Outer container selected when the validated vertical plan uses swipe
    /// actions or reorder. None means this route is rejected by semantics.
    pub swift_platform_list: Option<&'static str>,
    pub ios_dev_platform_list: Option<&'static str>,
    pub kotlin_platform_list: Option<&'static str>,
    pub android_dev_platform_list: Option<&'static str>,
}

const EMPTY_STRATEGIES: &[ComponentNativeStrategy] = &[];

macro_rules! fast_list_strategy {
    ($plan:ident, $axis:ident, $swift:literal, $ios:literal, $kotlin:literal, $android:literal, $pager:expr) => {
        ComponentNativeStrategy {
            plan: ComponentPlanKind::$plan,
            axis: ComponentAxisKind::$axis,
            axis_parameters: component_axis_parameters(ComponentAxisKind::$axis),
            swift_aot: $swift,
            ios_dev: $ios,
            kotlin_aot: $kotlin,
            android_dev: $android,
            kotlin_page_snap: $pager,
            swift_platform_row: "NexaNativeListRowPrimitive",
            kotlin_platform_row: "NexaNativeListRowPrimitive",
            swift_platform_list: component_platform_list(ComponentAxisKind::$axis, "List"),
            ios_dev_platform_list: component_platform_list(ComponentAxisKind::$axis, "List"),
            kotlin_platform_list: component_platform_list(ComponentAxisKind::$axis, "LazyColumn"),
            android_dev_platform_list: component_platform_list(
                ComponentAxisKind::$axis,
                "LazyColumn",
            ),
        }
    };
}

const FAST_LIST_STRATEGIES: &[ComponentNativeStrategy] = &[
    fast_list_strategy!(
        Count,
        Vertical,
        "NexaFastListPrimitive",
        "NexaFastListPrimitive",
        "LazyColumn",
        "LazyColumn",
        Some("VerticalPager")
    ),
    fast_list_strategy!(
        Count,
        Horizontal,
        "NexaFastHorizontalListPrimitive",
        "NexaFastHorizontalListPrimitive",
        "LazyRow",
        "LazyRow",
        None
    ),
    fast_list_strategy!(
        Count,
        Grid,
        "NexaFastGridListPrimitive",
        "NexaFastGridListPrimitive",
        "LazyVerticalGrid",
        "LazyVerticalGrid",
        None
    ),
    fast_list_strategy!(
        Count,
        AutoGrid,
        "NexaFastGridListPrimitive",
        "NexaFastGridListPrimitive",
        "LazyVerticalGrid",
        "LazyVerticalGrid",
        None
    ),
    fast_list_strategy!(
        Count,
        Masonry,
        "NexaFastGridListPrimitive",
        "NexaFastGridListPrimitive",
        "LazyVerticalStaggeredGrid",
        "LazyVerticalStaggeredGrid",
        None
    ),
    fast_list_strategy!(
        Items,
        Vertical,
        "NexaFastListPrimitive",
        "NexaFastListPrimitive",
        "LazyColumn",
        "LazyColumn",
        Some("VerticalPager")
    ),
    fast_list_strategy!(
        Items,
        Horizontal,
        "NexaFastHorizontalListPrimitive",
        "NexaFastHorizontalListPrimitive",
        "LazyRow",
        "LazyRow",
        None
    ),
    fast_list_strategy!(
        Items,
        Grid,
        "NexaFastGridListPrimitive",
        "NexaFastGridListPrimitive",
        "LazyVerticalGrid",
        "LazyVerticalGrid",
        None
    ),
    fast_list_strategy!(
        Items,
        AutoGrid,
        "NexaFastGridListPrimitive",
        "NexaFastGridListPrimitive",
        "LazyVerticalGrid",
        "LazyVerticalGrid",
        None
    ),
    fast_list_strategy!(
        Items,
        Masonry,
        "NexaFastGridListPrimitive",
        "NexaFastGridListPrimitive",
        "LazyVerticalStaggeredGrid",
        "LazyVerticalStaggeredGrid",
        None
    ),
    fast_list_strategy!(
        Sections,
        Vertical,
        "NexaFastSectionedListPrimitive",
        "NexaFastSectionedListPrimitive",
        "LazyColumn",
        "LazyColumn",
        None
    ),
];

const fn component_axis_parameters(axis: ComponentAxisKind) -> ComponentAxisParameters {
    match axis {
        ComponentAxisKind::Vertical | ComponentAxisKind::Horizontal => {
            ComponentAxisParameters::Linear
        }
        ComponentAxisKind::Grid => ComponentAxisParameters::FixedColumns,
        ComponentAxisKind::AutoGrid => ComponentAxisParameters::MinimumCellWidth,
        ComponentAxisKind::Masonry => ComponentAxisParameters::FixedColumnsVariableHeight,
    }
}

const fn component_platform_list(
    axis: ComponentAxisKind,
    primitive: &'static str,
) -> Option<&'static str> {
    match axis {
        ComponentAxisKind::Vertical => Some(primitive),
        ComponentAxisKind::Horizontal
        | ComponentAxisKind::Grid
        | ComponentAxisKind::AutoGrid
        | ComponentAxisKind::Masonry => None,
    }
}

/// Resolve the shared native strategy for a validated FastList plan. Sections
/// have a forced vertical axis in IR. `page_snap` selects a pager only on
/// Kotlin for flat vertical/horizontal plans, matching current generators.
pub fn fast_list_strategy(
    plan: &ListPlan,
    page_snap: bool,
) -> Option<&'static ComponentNativeStrategy> {
    let (plan_kind, axis) = match plan {
        ListPlan::Count { common, .. } => (ComponentPlanKind::Count, common.axis),
        ListPlan::Items { common, .. } => (ComponentPlanKind::Items, common.axis),
        ListPlan::Sections { .. } => (ComponentPlanKind::Sections, ListAxis::Vertical),
    };
    let axis_kind = match axis {
        ListAxis::Vertical => ComponentAxisKind::Vertical,
        ListAxis::Horizontal => ComponentAxisKind::Horizontal,
        ListAxis::Grid { .. } => ComponentAxisKind::Grid,
        ListAxis::AutoGrid { .. } => ComponentAxisKind::AutoGrid,
        ListAxis::Masonry { .. } => ComponentAxisKind::Masonry,
    };
    FAST_LIST_STRATEGIES.iter().find(|strategy| {
        strategy.plan == plan_kind
            && strategy.axis == axis_kind
            && (!page_snap || strategy.kotlin_page_snap.is_some())
    })
}

/// Axis-only strategy for the flat AOT renderer branches, whose Count and
/// Items plans intentionally share the same native entry point.
pub fn fast_list_axis_strategy(axis: ListAxis) -> Option<&'static ComponentNativeStrategy> {
    let axis_kind = match axis {
        ListAxis::Vertical => ComponentAxisKind::Vertical,
        ListAxis::Horizontal => ComponentAxisKind::Horizontal,
        ListAxis::Grid { .. } => ComponentAxisKind::Grid,
        ListAxis::AutoGrid { .. } => ComponentAxisKind::AutoGrid,
        ListAxis::Masonry { .. } => ComponentAxisKind::Masonry,
    };
    FAST_LIST_STRATEGIES
        .iter()
        .find(|strategy| strategy.plan == ComponentPlanKind::Count && strategy.axis == axis_kind)
}

/// How a public `.nx` built-in is represented in typed IR.
///
/// Some surface components lower to an ordinary node, while others are
/// variants or nested records owned by a different node. Keeping that mapping
/// explicit lets the catalog drift gate prove that every public built-in has
/// exactly one semantic owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinComponentLowering {
    IrNode,
    LayoutVariant(LayoutKind),
    FormSection,
    CanvasDraw,
    CanvasPathCommand,
    TextReveal,
    NumberFlow,
    KeyboardToolbarSlot,
    IconResolution,
}

/// Ownership metadata for one public component in `nexa-syntax`'s catalog.
///
/// `owners` lists the IR contracts which can own the lowered representation.
/// Multiple owners are reserved for source components whose typed input can
/// resolve to multiple native node variants, such as `Icon`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltinComponentOwnership {
    pub name: &'static str,
    pub owners: &'static [NodeKind],
    pub lowering: BuiltinComponentLowering,
}

macro_rules! builtin_component {
    ($name:literal => $kind:ident) => {
        BuiltinComponentOwnership {
            name: $name,
            owners: &[NodeKind::$kind],
            lowering: BuiltinComponentLowering::IrNode,
        }
    };
}

/// Exhaustive mapping from public built-in syntax names to their typed IR
/// contract owner(s). The focused `nexa-ir` ownership test compares this table
/// with `nexa_syntax::catalog::{COMPONENTS, COMPONENT_SCHEMAS}` so new catalog
/// entries cannot be shipped without an explicit lowering owner.
pub const BUILTIN_COMPONENT_OWNERSHIP: &[BuiltinComponentOwnership] = &[
    builtin_component!("Appearance" => Appearance),
    BuiltinComponentOwnership {
        name: "Column",
        owners: &[NodeKind::Layout],
        lowering: BuiltinComponentLowering::LayoutVariant(LayoutKind::Column),
    },
    builtin_component!("ScrollView" => ScrollView),
    BuiltinComponentOwnership {
        name: "Row",
        owners: &[NodeKind::Layout],
        lowering: BuiltinComponentLowering::LayoutVariant(LayoutKind::Row),
    },
    BuiltinComponentOwnership {
        name: "Stack",
        owners: &[NodeKind::Layout],
        lowering: BuiltinComponentLowering::LayoutVariant(LayoutKind::Stack),
    },
    builtin_component!("Form" => Form),
    BuiltinComponentOwnership {
        name: "Section",
        owners: &[NodeKind::FormSection],
        lowering: BuiltinComponentLowering::FormSection,
    },
    builtin_component!("Spacer" => Spacer),
    builtin_component!("Divider" => Divider),
    builtin_component!("Shape" => Shape),
    builtin_component!("Canvas" => Canvas),
    BuiltinComponentOwnership {
        name: "Circle",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasDraw,
    },
    BuiltinComponentOwnership {
        name: "Rectangle",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasDraw,
    },
    BuiltinComponentOwnership {
        name: "Line",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasDraw,
    },
    BuiltinComponentOwnership {
        name: "Path",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasDraw,
    },
    BuiltinComponentOwnership {
        name: "MoveTo",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasPathCommand,
    },
    BuiltinComponentOwnership {
        name: "LineTo",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasPathCommand,
    },
    BuiltinComponentOwnership {
        name: "QuadraticTo",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasPathCommand,
    },
    BuiltinComponentOwnership {
        name: "CubicTo",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasPathCommand,
    },
    BuiltinComponentOwnership {
        name: "ClosePath",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasPathCommand,
    },
    BuiltinComponentOwnership {
        name: "CanvasImage",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasDraw,
    },
    BuiltinComponentOwnership {
        name: "CanvasText",
        owners: &[NodeKind::Canvas],
        lowering: BuiltinComponentLowering::CanvasDraw,
    },
    builtin_component!("Text" => Text),
    BuiltinComponentOwnership {
        name: "TextReveal",
        owners: &[NodeKind::Text],
        lowering: BuiltinComponentLowering::TextReveal,
    },
    BuiltinComponentOwnership {
        name: "NumberFlow",
        owners: &[NodeKind::Text],
        lowering: BuiltinComponentLowering::NumberFlow,
    },
    builtin_component!("ContentUnavailable" => ContentUnavailable),
    builtin_component!("Button" => Button),
    builtin_component!("TextInput" => TextInput),
    builtin_component!("Switch" => Switch),
    builtin_component!("Slider" => Slider),
    builtin_component!("ProgressBar" => ProgressBar),
    builtin_component!("ProgressRing" => ProgressRing),
    builtin_component!("SegmentedControl" => SegmentedControl),
    builtin_component!("Picker" => Picker),
    builtin_component!("PickerDate" => PickerDate),
    builtin_component!("Image" => Image),
    BuiltinComponentOwnership {
        name: "Icon",
        owners: &[NodeKind::Icon, NodeKind::SystemIcon, NodeKind::FontIcon],
        lowering: BuiltinComponentLowering::IconResolution,
    },
    builtin_component!("LinearGradient" => LinearGradient),
    builtin_component!("Pressable" => Pressable),
    builtin_component!("NavigationStack" => NavigationStack),
    builtin_component!("NavigationSplitView" => NavigationSplitView),
    builtin_component!("NavigationLink" => NavigationLink),
    builtin_component!("Link" => Link),
    builtin_component!("KeyboardAware" => KeyboardAware),
    BuiltinComponentOwnership {
        name: "KeyboardToolbar",
        owners: &[NodeKind::KeyboardAware],
        lowering: BuiltinComponentLowering::KeyboardToolbarSlot,
    },
    builtin_component!("BottomSheet" => BottomSheet),
    builtin_component!("Dialog" => Dialog),
    builtin_component!("ConfirmationDialog" => ConfirmationDialog),
    builtin_component!("RefreshControl" => RefreshControl),
    builtin_component!("AppBottomBar" => AppBottomBar),
    builtin_component!("PagePager" => PagePager),
    builtin_component!("NavigationTitle" => NavigationTitle),
    builtin_component!("Toolbar" => Toolbar),
    builtin_component!("FastList" => FastList),
    builtin_component!("ForEach" => ForEach),
    builtin_component!("StatusBar" => StatusBar),
    builtin_component!("Direction" => Direction),
    builtin_component!("onAppear" => OnAppear),
    builtin_component!("onDisappear" => OnDisappear),
    builtin_component!("onFocus" => OnFocus),
    builtin_component!("onBlur" => OnBlur),
    builtin_component!("onActive" => OnActive),
    builtin_component!("onInactive" => OnInactive),
    builtin_component!("onBackground" => OnBackground),
    builtin_component!("Content" => Content),
];

const EMPTY_ARGUMENTS: &[NativeArgument] = &[];
const EMPTY_EFFECTIVE_DEFAULTS: &[NativeEffectiveDefaultEntry] = &[];
const EMPTY_CHILD_SLOTS: &[NativeChildSlot] = &[];
const EMPTY_BINDINGS: &[NativeEventBinding] = &[];
const EMPTY_MODIFIER_ORDER: &[NativeModifierStage] = &[];
const VIEW_MODIFIER_ORDER: &[NativeModifierStage] = &[
    NativeModifierStage::Layout,
    NativeModifierStage::Background,
    NativeModifierStage::Border,
    NativeModifierStage::Shadow,
    NativeModifierStage::Effects,
    NativeModifierStage::Accessibility,
    NativeModifierStage::Animation,
];

const fn required(name: &'static str, value_type: PropertyValueType) -> NativeArgument {
    NativeArgument {
        name,
        value_type,
        default: PropertyDefault::Required,
    }
}

const fn optional(name: &'static str, value_type: PropertyValueType) -> NativeArgument {
    NativeArgument {
        name,
        value_type,
        default: PropertyDefault::Null,
    }
}

const SPACER_ARGUMENTS: &[NativeArgument] = &[
    optional("width", PropertyValueType::OptionalDimensionExpression),
    optional("height", PropertyValueType::OptionalDimensionExpression),
];
const DIVIDER_ARGUMENTS: &[NativeArgument] = &[
    required("color", PropertyValueType::ColorExpression),
    required("thickness", PropertyValueType::NumberExpression),
];
const CANVAS_ARGUMENTS: &[NativeArgument] = &[
    required("style", PropertyValueType::ViewStyle),
    optional(
        "coordinate_width",
        PropertyValueType::OptionalNumberExpression,
    ),
    optional(
        "coordinate_height",
        PropertyValueType::OptionalNumberExpression,
    ),
    required("draws", PropertyValueType::CanvasDrawList),
];
const SYSTEM_ICON_ARGUMENTS: &[NativeArgument] = &[
    required("icon", PropertyValueType::SystemIcon),
    optional("description", PropertyValueType::OptionalString),
    optional("size", PropertyValueType::OptionalNumberExpression),
    optional("tint", PropertyValueType::OptionalColorExpression),
];
const FONT_ICON_ARGUMENTS: &[NativeArgument] = &[
    required("font_family", PropertyValueType::String),
    required("font_resource", PropertyValueType::String),
    required("glyph", PropertyValueType::Expression),
    required("layers", PropertyValueType::IconGlyphLayerList),
    optional("description", PropertyValueType::OptionalString),
    optional("size", PropertyValueType::OptionalNumberExpression),
    optional("tint", PropertyValueType::OptionalColorExpression),
    required("layer_colors", PropertyValueType::ColorExpressionList),
];
const ICON_ARGUMENTS: &[NativeArgument] = &[required("icon", PropertyValueType::Expression)];
const LINEAR_GRADIENT_ARGUMENTS: &[NativeArgument] = &[
    required("start_color", PropertyValueType::ColorExpression),
    required("end_color", PropertyValueType::ColorExpression),
    required("direction", PropertyValueType::GradientDirection),
    required("height", PropertyValueType::NumberExpression),
];
const SEGMENTED_CONTROL_ARGUMENTS: &[NativeArgument] = &[
    required("items", PropertyValueType::Expression),
    required("state", PropertyValueType::String),
    optional("animation", PropertyValueType::OptionalAnimationSpec),
    optional("tint", PropertyValueType::OptionalColorExpression),
    optional("background", PropertyValueType::OptionalColorExpression),
    optional("text_color", PropertyValueType::OptionalColorExpression),
    optional(
        "selected_text_color",
        PropertyValueType::OptionalColorExpression,
    ),
    optional("font_size", PropertyValueType::OptionalNumberExpression),
    optional("font_weight", PropertyValueType::OptionalEnumValue),
    optional("height", PropertyValueType::OptionalNumberExpression),
    optional("corner_radius", PropertyValueType::OptionalNumberExpression),
    optional("border_color", PropertyValueType::OptionalColorExpression),
    optional("border_width", PropertyValueType::OptionalNumberExpression),
];
const PICKER_ARGUMENTS: &[NativeArgument] = &[
    required("items", PropertyValueType::Expression),
    required("state", PropertyValueType::String),
    optional("icon", PropertyValueType::OptionalExpression),
    optional("item_icons", PropertyValueType::OptionalExpression),
    optional("label", PropertyValueType::OptionalExpression),
    optional("tint", PropertyValueType::OptionalColorExpression),
];
const PICKER_DATE_ARGUMENTS: &[NativeArgument] =
    &[required("props", PropertyValueType::PickerDateProps)];
const IMAGE_ARGUMENTS: &[NativeArgument] = &[
    required("source", PropertyValueType::ImageSource),
    required("description", PropertyValueType::String),
    required("fit", PropertyValueType::ImageScale),
    optional("placeholder", PropertyValueType::OptionalString),
    required("show_loading_indicator", PropertyValueType::Boolean),
    required("auto_replay", PropertyValueType::Boolean),
    required("style", PropertyValueType::ViewStyle),
    optional("shared_element", PropertyValueType::OptionalExpression),
];
const NAVIGATION_STACK_ARGUMENTS: &[NativeArgument] = &[
    required("root", PropertyValueType::ScreenId),
    required("arguments", PropertyValueType::ExpressionList),
    required("show_navigation_bar", PropertyValueType::Boolean),
    required("title_mode", PropertyValueType::NavigationTitleMode),
    required(
        "title_alignment",
        PropertyValueType::NavigationTitleAlignment,
    ),
    optional(
        "transition",
        PropertyValueType::OptionalNavigationTransitionPreset,
    ),
    optional("animation", PropertyValueType::OptionalAnimationSpec),
];
const NAVIGATION_LINK_ARGUMENTS: &[NativeArgument] = &[
    required("destination", PropertyValueType::ScreenId),
    required("arguments", PropertyValueType::ExpressionList),
    optional("guard", PropertyValueType::OptionalBoolExpression),
    required("presentation", PropertyValueType::NavigationPresentation),
    required("detents", PropertyValueType::Float32List),
    optional(
        "transition",
        PropertyValueType::OptionalNavigationTransitionPreset,
    ),
    optional("animation", PropertyValueType::OptionalAnimationSpec),
];
const LINK_ARGUMENTS: &[NativeArgument] = &[required("url", PropertyValueType::Expression)];
const ACCESSIBILITY_ARGUMENTS: &[NativeArgument] = &[
    required("label", PropertyValueType::Expression),
    optional("hint", PropertyValueType::OptionalExpression),
    optional("value", PropertyValueType::OptionalExpression),
    required("role", PropertyValueType::AccessibilityRole),
];
const KEYBOARD_AWARE_ARGUMENTS: &[NativeArgument] = &[
    required("dismiss", PropertyValueType::KeyboardDismissMode),
    required("behavior", PropertyValueType::KeyboardBehavior),
    required("hide_horizontal_scrollbar", PropertyValueType::Boolean),
    required("hide_vertical_scrollbar", PropertyValueType::Boolean),
    required("focused_input_offset", PropertyValueType::NumberExpression),
    optional("on_show", PropertyValueType::OptionalKeyboardEventHandler),
    optional("on_hide", PropertyValueType::OptionalKeyboardEventHandler),
];
const BOTTOM_SHEET_ARGUMENTS: &[NativeArgument] = &[
    optional("component_ref", PropertyValueType::OptionalExpression),
    optional("is_presented", PropertyValueType::OptionalString),
    required("content_sized", PropertyValueType::Boolean),
    required("content_padding", PropertyValueType::NumberExpression),
    optional("corner_radius", PropertyValueType::OptionalNumberExpression),
    required("detents", PropertyValueType::Float32List),
    optional("initial_detent", PropertyValueType::OptionalFloat32),
    required("show_drag_indicator", PropertyValueType::BoolExpression),
    required("allows_dismissal", PropertyValueType::BoolExpression),
    required(
        "allows_background_interaction",
        PropertyValueType::BoolExpression,
    ),
    required(
        "should_dismiss_on_back_press",
        PropertyValueType::BoolExpression,
    ),
    optional(
        "background_color",
        PropertyValueType::OptionalColorExpression,
    ),
    optional("scrim_color", PropertyValueType::OptionalColorExpression),
    required("on_dismiss", PropertyValueType::ActionList),
];
const DIALOG_ARGUMENTS: &[NativeArgument] = &[
    required("state", PropertyValueType::String),
    required("title", PropertyValueType::Expression),
    required("message", PropertyValueType::Expression),
];
const CONFIRMATION_DIALOG_ARGUMENTS: &[NativeArgument] = &[
    required("state", PropertyValueType::String),
    required("title", PropertyValueType::Expression),
];
const APP_BOTTOM_BAR_ARGUMENTS: &[NativeArgument] = &[
    required("state", PropertyValueType::String),
    optional("tint", PropertyValueType::OptionalColorExpression),
    required("hide_when_pushed", PropertyValueType::Boolean),
    required("reselect_to_root", PropertyValueType::Boolean),
    required("minimize_on_scroll", PropertyValueType::Boolean),
    required("tabs", PropertyValueType::BottomBarTabList),
];
const PAGE_PAGER_ARGUMENTS: &[NativeArgument] = &[
    required("state", PropertyValueType::String),
    optional("progress", PropertyValueType::OptionalString),
    required("show_indicator", PropertyValueType::Boolean),
];
const TOOLBAR_ARGUMENTS: &[NativeArgument] =
    &[required("placement", PropertyValueType::ToolbarPlacement)];
const IF_ARGUMENTS: &[NativeArgument] = &[
    required("condition", PropertyValueType::Expression),
    optional("transition", PropertyValueType::OptionalViewTransition),
    optional(
        "transition_animation",
        PropertyValueType::OptionalAnimationSpec,
    ),
];
const WHEN_ARGUMENTS: &[NativeArgument] = &[
    required("value", PropertyValueType::Expression),
    required("cases", PropertyValueType::WhenCaseList),
    optional("transition", PropertyValueType::OptionalViewTransition),
    optional(
        "transition_animation",
        PropertyValueType::OptionalAnimationSpec,
    ),
];
const SELECTION_SCOPE_ARGUMENTS: &[NativeArgument] = &[
    optional("binding", PropertyValueType::OptionalString),
    required("selector", PropertyValueType::Expression),
    required("value_type", PropertyValueType::Type),
];
const STATUS_BAR_ARGUMENTS: &[NativeArgument] =
    &[required("config", PropertyValueType::StatusBarConfig)];
const DIRECTION_ARGUMENTS: &[NativeArgument] =
    &[required("config", PropertyValueType::DirectionConfig)];
const ON_APPEAR_ARGUMENTS: &[NativeArgument] = &[
    required("actions", PropertyValueType::ActionList),
    required("asynchronous", PropertyValueType::Boolean),
];
const LIFECYCLE_ARGUMENTS: &[NativeArgument] =
    &[required("actions", PropertyValueType::ActionList)];
const NAVIGATION_TITLE_ARGUMENTS: &[NativeArgument] =
    &[required("config", PropertyValueType::NavigationTitleConfig)];
const SHARED_TRANSITION_ARGUMENTS: &[NativeArgument] = &[
    required("kind", PropertyValueType::SharedTransitionKind),
    required("id", PropertyValueType::Expression),
    required("source", PropertyValueType::Boolean),
];
const NAVIGATION_SPLIT_ARGUMENTS: &[NativeArgument] =
    &[required("detail_visible", PropertyValueType::String)];
const REFRESH_ARGUMENTS: &[NativeArgument] = &[
    required("state", PropertyValueType::String),
    required("actions", PropertyValueType::ActionList),
];
const PRESSABLE_ARGUMENTS: &[NativeArgument] = &[
    required("disabled", PropertyValueType::BoolExpression),
    optional("haptic", PropertyValueType::OptionalEnumValue),
    required("fill_max_size", PropertyValueType::Boolean),
    required("actions", PropertyValueType::ActionList),
    required("double_tap_actions", PropertyValueType::ActionList),
    required("long_press_duration_ms", PropertyValueType::IntExpression),
    required("long_press_actions", PropertyValueType::ActionList),
    required("drag_parameters", PropertyValueType::StringList),
    required("drag_actions", PropertyValueType::ActionList),
    optional("pinch_parameter", PropertyValueType::OptionalString),
    required("pinch_actions", PropertyValueType::ActionList),
    required("pointer_parameters", PropertyValueType::StringList),
    required("pointer_actions", PropertyValueType::ActionList),
];
const LAYOUT_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "kind",
        value_type: PropertyValueType::LayoutKind,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "gap",
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "style",
        value_type: PropertyValueType::ViewStyle,
        default: PropertyDefault::Required,
    },
];
const TEXT_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "value",
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "style",
        value_type: PropertyValueType::TextStyle,
        default: PropertyDefault::Required,
    },
];
const VIEW_INSETS_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "padding",
        value_type: PropertyValueType::OptionalEdgeInsets,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "margin",
        value_type: PropertyValueType::OptionalEdgeInsets,
        default: PropertyDefault::Null,
    },
];
const SAFE_AREA_INSET_ARGUMENTS: &[NativeArgument] = &[NativeArgument {
    name: "plan",
    value_type: PropertyValueType::SafeAreaInsetPlan,
    default: PropertyDefault::Required,
}];
const SCROLL_HEADER_ARGUMENTS: &[NativeArgument] = &[NativeArgument {
    name: "plan",
    value_type: PropertyValueType::ScrollHeaderPlan,
    default: PropertyDefault::Required,
}];
const APPEARANCE_ARGUMENTS: &[NativeArgument] = &[NativeArgument {
    name: "mode",
    value_type: PropertyValueType::Expression,
    default: PropertyDefault::Required,
}];
const SCROLL_VIEW_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "axis",
        value_type: PropertyValueType::EnumValue,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "hide_horizontal_scrollbar",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "hide_vertical_scrollbar",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "style",
        value_type: PropertyValueType::ViewStyle,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "component_ref",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
];
const TEXT_INPUT_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "state",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "placeholder",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "comment",
        value_type: PropertyValueType::OptionalString,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "keyboard",
        value_type: PropertyValueType::EnumValue,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "secure",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "multiline",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "autofill",
        value_type: PropertyValueType::OptionalEnumValue,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "return_key",
        value_type: PropertyValueType::OptionalEnumValue,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "autocorrect",
        value_type: PropertyValueType::OptionalBoolean,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "capitalization",
        value_type: PropertyValueType::OptionalEnumValue,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "focused",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "component_ref",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "max_length",
        value_type: PropertyValueType::OptionalIntExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "font",
        value_type: PropertyValueType::OptionalTextInputFont,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "font_size",
        value_type: PropertyValueType::OptionalNumberExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "font_family",
        value_type: PropertyValueType::OptionalString,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "text_color",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "placeholder_color",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "clearable",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "min_lines",
        value_type: PropertyValueType::OptionalInt32,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "max_lines",
        value_type: PropertyValueType::OptionalInt32,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "searchable",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "actions",
        value_type: PropertyValueType::ActionList,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "on_focus",
        value_type: PropertyValueType::OptionalActionList,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "on_change",
        value_type: PropertyValueType::OptionalTextInputChange,
        default: PropertyDefault::Null,
    },
];
const SWITCH_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "state",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "label",
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "on_change",
        value_type: PropertyValueType::OptionalSwitchChange,
        default: PropertyDefault::Null,
    },
];
const SLIDER_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "state",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "animated",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "min",
        value_type: PropertyValueType::Float64Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "max",
        value_type: PropertyValueType::Float64Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "step",
        value_type: PropertyValueType::Float64Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "show_step_indicators",
        value_type: PropertyValueType::BoolExpression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "tint",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "track_color",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "thumb_color",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "track_height",
        value_type: PropertyValueType::OptionalNumberExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "thumb_size",
        value_type: PropertyValueType::OptionalNumberExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "hit_slop",
        value_type: PropertyValueType::OptionalNumberExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "on_change",
        value_type: PropertyValueType::OptionalSliderChange,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "on_editing_changed",
        value_type: PropertyValueType::OptionalSliderEditingChanged,
        default: PropertyDefault::Null,
    },
];
const PROGRESS_BAR_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "progress",
        value_type: PropertyValueType::OptionalNumberExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "style",
        value_type: PropertyValueType::OptionalProgressBarStyle,
        default: PropertyDefault::Null,
    },
];
const PROGRESS_RING_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "progress",
        value_type: PropertyValueType::OptionalNumberExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "style",
        value_type: PropertyValueType::OptionalProgressRingStyle,
        default: PropertyDefault::Null,
    },
];
const FAST_LIST_ARGUMENTS: &[NativeArgument] = &[NativeArgument {
    name: "plan",
    value_type: PropertyValueType::ListPlan,
    default: PropertyDefault::Required,
}];
const FORM_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "show_dividers",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "hide_horizontal_scrollbar",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "hide_vertical_scrollbar",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "background",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
];
const FORM_SECTION_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "title",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "footer",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "show_dividers",
        value_type: PropertyValueType::OptionalBoolean,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "background",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
];
const CONTENT_UNAVAILABLE_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "title",
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "icon",
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "description",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "title_color",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "description_color",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "icon_tint",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "background",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
];
const BUTTON_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "label",
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "icon",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "loading",
        value_type: PropertyValueType::OptionalBoolExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "disabled",
        value_type: PropertyValueType::OptionalBoolExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "style",
        value_type: PropertyValueType::OptionalButtonStyle,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "size",
        value_type: PropertyValueType::OptionalButtonSize,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "shape",
        value_type: PropertyValueType::OptionalButtonShape,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "tint",
        value_type: PropertyValueType::OptionalColorExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "glass",
        value_type: PropertyValueType::Boolean,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "accessibility_label",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "actions",
        value_type: PropertyValueType::ActionList,
        default: PropertyDefault::Required,
    },
];
const BUTTON_EFFECTIVE_DEFAULTS: &[NativeEffectiveDefaultEntry] = &[
    NativeEffectiveDefaultEntry {
        argument: "loading",
        value: NativeEffectiveDefault::Boolean(false),
    },
    NativeEffectiveDefaultEntry {
        argument: "disabled",
        value: NativeEffectiveDefault::Boolean(false),
    },
];
const NAVIGATION_LINK_EFFECTIVE_DEFAULTS: &[NativeEffectiveDefaultEntry] =
    &[NativeEffectiveDefaultEntry {
        argument: "guard",
        value: NativeEffectiveDefault::Boolean(true),
    }];
const TEXT_INPUT_EFFECTIVE_DEFAULTS: &[NativeEffectiveDefaultEntry] =
    &[NativeEffectiveDefaultEntry {
        argument: "focused",
        value: NativeEffectiveDefault::Boolean(false),
    }];
const SHAPE_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "shape",
        value_type: PropertyValueType::ButtonShape,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "width",
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "height",
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "fill",
        value_type: PropertyValueType::ColorExpression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "offset_x",
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "offset_y",
        value_type: PropertyValueType::NumberExpression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "measurement",
        value_type: PropertyValueType::ShapeMeasurement,
        default: PropertyDefault::ShapeMeasurementNone,
    },
    NativeArgument {
        name: "animation",
        value_type: PropertyValueType::OptionalAnimationSpec,
        default: PropertyDefault::Null,
    },
];
const LAYOUT_CHILD_SLOTS: &[NativeChildSlot] = &[NativeChildSlot {
    name: "children",
    repeated: true,
    optional: false,
}];
const TEXT_CHILD_SLOTS: &[NativeChildSlot] = &[];
const SINGLE_CHILD_SLOT: &[NativeChildSlot] = &[NativeChildSlot {
    name: "child",
    repeated: false,
    optional: false,
}];
const SAFE_AREA_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "children",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "content",
        repeated: true,
        optional: false,
    },
];
const SCROLL_HEADER_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "children",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "header",
        repeated: true,
        optional: false,
    },
];
const SPLIT_VIEW_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "sidebar",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "detail",
        repeated: true,
        optional: false,
    },
];
const CONDITIONAL_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "then_body",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "else_body",
        repeated: true,
        optional: true,
    },
];
const WHEN_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "cases",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "else_body",
        repeated: true,
        optional: true,
    },
];
const KEYBOARD_AWARE_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "children",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "toolbar",
        repeated: true,
        optional: true,
    },
];
const PRESSABLE_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "children",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "context_menu",
        repeated: true,
        optional: true,
    },
];
const PAGE_PAGER_CHILD_SLOTS: &[NativeChildSlot] = &[NativeChildSlot {
    name: "pages",
    repeated: true,
    optional: false,
}];
const BOTTOM_BAR_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "tabs",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "custom_bar",
        repeated: true,
        optional: true,
    },
];
const NAVIGATION_TITLE_CHILD_SLOTS: &[NativeChildSlot] = &[
    NativeChildSlot {
        name: "custom_content",
        repeated: true,
        optional: false,
    },
    NativeChildSlot {
        name: "toolbars",
        repeated: true,
        optional: false,
    },
];
const FOREACH_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "collection",
        value_type: PropertyValueType::Expression,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "item",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "index",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
];
const BUTTON_BINDINGS: &[NativeEventBinding] = &[NativeEventBinding {
    property: "actions",
    parameters: &[],
}];
const TEXT_INPUT_BINDINGS: &[NativeEventBinding] = &[
    NativeEventBinding {
        property: "on_focus",
        parameters: &[],
    },
    NativeEventBinding {
        property: "on_change",
        parameters: &["parameter"],
    },
];
const SWITCH_BINDINGS: &[NativeEventBinding] = &[NativeEventBinding {
    property: "on_change",
    parameters: &["parameter"],
}];
const SLIDER_BINDINGS: &[NativeEventBinding] = &[
    NativeEventBinding {
        property: "on_change",
        parameters: &["parameter"],
    },
    NativeEventBinding {
        property: "on_editing_changed",
        parameters: &["parameter"],
    },
];
const KEYBOARD_BINDINGS: &[NativeEventBinding] = &[
    NativeEventBinding {
        property: "on_show",
        parameters: &["parameter"],
    },
    NativeEventBinding {
        property: "on_hide",
        parameters: &["parameter"],
    },
];
const BOTTOM_SHEET_BINDINGS: &[NativeEventBinding] = &[NativeEventBinding {
    property: "on_dismiss",
    parameters: &[],
}];
const PRESSABLE_BINDINGS: &[NativeEventBinding] = &[
    NativeEventBinding {
        property: "actions",
        parameters: &[],
    },
    NativeEventBinding {
        property: "double_tap_actions",
        parameters: &[],
    },
    NativeEventBinding {
        property: "long_press_actions",
        parameters: &[],
    },
    NativeEventBinding {
        property: "drag_actions",
        parameters: &["drag_parameters"],
    },
    NativeEventBinding {
        property: "pinch_actions",
        parameters: &["pinch_parameter"],
    },
    NativeEventBinding {
        property: "pointer_actions",
        parameters: &["pointer_parameters"],
    },
];
const COMPONENT_CALL_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "name",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "arguments",
        value_type: PropertyValueType::NamedExpressionArguments,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "component_ref",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
];
const NATIVE_COMPONENT_CALL_ARGUMENTS: &[NativeArgument] = &[
    NativeArgument {
        name: "namespace",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "name",
        value_type: PropertyValueType::String,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "arguments",
        value_type: PropertyValueType::NamedExpressionArguments,
        default: PropertyDefault::Required,
    },
    NativeArgument {
        name: "component_ref",
        value_type: PropertyValueType::OptionalExpression,
        default: PropertyDefault::Null,
    },
    NativeArgument {
        name: "event_handlers",
        value_type: PropertyValueType::NativeEventHandlerList,
        default: PropertyDefault::Required,
    },
];
const OPTIONAL_CHILD_SLOTS: &[NativeChildSlot] = &[NativeChildSlot {
    name: "children",
    repeated: true,
    optional: true,
}];
const PLUGIN_EVENT_BINDINGS: &[NativeEventBinding] = &[NativeEventBinding {
    property: "*",
    parameters: &[],
}];

/// Resolve the full cross-platform native contract for a typed IR node.
/// Every IR node kind must be assigned here, so adding a component cannot
/// silently skip either native renderer's semantic routing table.
pub const fn component_contract(kind: NodeKind) -> ComponentContract {
    let (
        family,
        swift_primitive,
        kotlin_primitive,
        arguments,
        child_slots,
        bindings,
        modifier_order,
    ) = match kind {
        NodeKind::Layout => (
            NodeRenderFamily::Layout,
            None,
            None,
            LAYOUT_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Column | NodeKind::Row | NodeKind::Stack => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            EMPTY_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            EMPTY_MODIFIER_ORDER,
        ),
        NodeKind::Text => (
            NodeRenderFamily::Text,
            Some("NexaTextPrimitive"),
            Some("NexaTextPrimitive"),
            TEXT_ARGUMENTS,
            TEXT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Button => (
            NodeRenderFamily::Control,
            Some("NexaButtonPrimitive"),
            Some("NexaButtonPrimitive"),
            BUTTON_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            BUTTON_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Shape => (
            NodeRenderFamily::Text,
            None,
            None,
            SHAPE_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ForEach => (
            NodeRenderFamily::Collection,
            None,
            None,
            FOREACH_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::FastList => (
            NodeRenderFamily::List,
            Some("NexaFastListPrimitive"),
            None,
            FAST_LIST_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ComponentCall => (
            NodeRenderFamily::Structural,
            None,
            None,
            COMPONENT_CALL_ARGUMENTS,
            OPTIONAL_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::NativeComponentCall => (
            NodeRenderFamily::Plugin,
            None,
            None,
            NATIVE_COMPONENT_CALL_ARGUMENTS,
            OPTIONAL_CHILD_SLOTS,
            PLUGIN_EVENT_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ViewInsets => (
            NodeRenderFamily::Structural,
            Some("NexaViewInsetsPrimitive"),
            Some("NexaViewInsetsPrimitive"),
            VIEW_INSETS_ARGUMENTS,
            SINGLE_CHILD_SLOT,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::SafeAreaInset => (
            NodeRenderFamily::Structural,
            Some("NexaSafeAreaInsetPrimitive"),
            Some("NexaSafeAreaInsetPrimitive"),
            SAFE_AREA_INSET_ARGUMENTS,
            SAFE_AREA_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ScrollHeader => (
            NodeRenderFamily::Structural,
            Some("NexaAdaptiveScrollHeaderPrimitive"),
            Some("NexaAdaptiveScrollHeaderPrimitive"),
            SCROLL_HEADER_ARGUMENTS,
            SCROLL_HEADER_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Appearance => (
            NodeRenderFamily::Structural,
            Some("NexaAppearancePrimitive"),
            Some("NexaAppearancePrimitive"),
            APPEARANCE_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Form => (
            NodeRenderFamily::Structural,
            Some("NexaFormPrimitive"),
            Some("NexaFormPrimitive"),
            FORM_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::FormSection => (
            NodeRenderFamily::Structural,
            Some("NexaFormSectionPrimitive"),
            Some("NexaFormSectionPrimitive"),
            FORM_SECTION_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::SharedTransition => (
            NodeRenderFamily::Structural,
            None,
            None,
            SHARED_TRANSITION_ARGUMENTS,
            SINGLE_CHILD_SLOT,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Content => (
            NodeRenderFamily::Structural,
            None,
            None,
            EMPTY_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::If => (
            NodeRenderFamily::Navigation,
            None,
            None,
            IF_ARGUMENTS,
            CONDITIONAL_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::When => (
            NodeRenderFamily::Navigation,
            None,
            None,
            WHEN_ARGUMENTS,
            WHEN_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::SelectionScope => (
            NodeRenderFamily::Navigation,
            None,
            None,
            SELECTION_SCOPE_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::KeyboardAware => (
            NodeRenderFamily::Navigation,
            None,
            None,
            KEYBOARD_AWARE_ARGUMENTS,
            KEYBOARD_AWARE_CHILD_SLOTS,
            KEYBOARD_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Pressable => (
            NodeRenderFamily::Control,
            None,
            None,
            PRESSABLE_ARGUMENTS,
            PRESSABLE_CHILD_SLOTS,
            PRESSABLE_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::BottomSheet => (
            NodeRenderFamily::Navigation,
            Some("NexaBottomSheetPrimitive"),
            Some("NexaBottomSheetPrimitive"),
            BOTTOM_SHEET_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            BOTTOM_SHEET_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::AppBottomBar => (
            NodeRenderFamily::Navigation,
            Some("NexaAppBottomBarPrimitive"),
            Some("NexaAppBottomBarPrimitive"),
            APP_BOTTOM_BAR_ARGUMENTS,
            BOTTOM_BAR_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::PagePager => (
            NodeRenderFamily::Navigation,
            Some("NexaPagePagerPrimitive"),
            Some("NexaPagePagerPrimitive"),
            PAGE_PAGER_ARGUMENTS,
            PAGE_PAGER_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::NavigationSplitView => (
            NodeRenderFamily::Navigation,
            Some("NexaNavigationSplitViewPrimitive"),
            Some("NexaNavigationSplitViewPrimitive"),
            NAVIGATION_SPLIT_ARGUMENTS,
            SPLIT_VIEW_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::NavigationLink => (
            NodeRenderFamily::Navigation,
            Some("NexaNavigationLinkPrimitive"),
            Some("NexaNavigationLinkPrimitive"),
            NAVIGATION_LINK_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Link => (
            NodeRenderFamily::Navigation,
            Some("NexaLinkPrimitive"),
            Some("NexaLinkPrimitive"),
            LINK_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Accessibility => (
            NodeRenderFamily::Navigation,
            Some("NexaAccessibilityPrimitive"),
            Some("NexaAccessibilityPrimitive"),
            ACCESSIBILITY_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Dialog => (
            NodeRenderFamily::Navigation,
            None,
            None,
            DIALOG_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ConfirmationDialog => (
            NodeRenderFamily::Navigation,
            None,
            None,
            CONFIRMATION_DIALOG_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Toolbar => (
            NodeRenderFamily::Navigation,
            None,
            None,
            TOOLBAR_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ScrollView => (
            NodeRenderFamily::Navigation,
            Some("NexaScrollViewPrimitive"),
            Some("NexaScrollViewPrimitive"),
            SCROLL_VIEW_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::NavigationStack => (
            NodeRenderFamily::Navigation,
            None,
            None,
            NAVIGATION_STACK_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::OnDisappear
        | NodeKind::OnFocus
        | NodeKind::OnBlur
        | NodeKind::OnActive
        | NodeKind::OnInactive
        | NodeKind::OnBackground => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            LIFECYCLE_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            EMPTY_MODIFIER_ORDER,
        ),
        NodeKind::OnAppear => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            ON_APPEAR_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            EMPTY_MODIFIER_ORDER,
        ),
        NodeKind::NavigationTitle => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            NAVIGATION_TITLE_ARGUMENTS,
            NAVIGATION_TITLE_CHILD_SLOTS,
            EMPTY_BINDINGS,
            EMPTY_MODIFIER_ORDER,
        ),
        NodeKind::StatusBar => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            STATUS_BAR_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            EMPTY_MODIFIER_ORDER,
        ),
        NodeKind::Direction => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            DIRECTION_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            EMPTY_MODIFIER_ORDER,
        ),
        NodeKind::Spacer => (
            NodeRenderFamily::Geometry,
            None,
            None,
            SPACER_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Divider => (
            NodeRenderFamily::Geometry,
            Some("NexaDividerPrimitive"),
            Some("NexaDividerPrimitive"),
            DIVIDER_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::SystemIcon => (
            NodeRenderFamily::Geometry,
            None,
            None,
            SYSTEM_ICON_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::FontIcon => (
            NodeRenderFamily::Geometry,
            Some("NexaFontIconPrimitive"),
            Some("NexaFontIconPrimitive"),
            FONT_ICON_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Icon => (
            NodeRenderFamily::Geometry,
            None,
            None,
            ICON_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::LinearGradient => (
            NodeRenderFamily::Text,
            Some("NexaLinearGradientPrimitive"),
            Some("NexaLinearGradientPrimitive"),
            LINEAR_GRADIENT_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Canvas => (
            NodeRenderFamily::Geometry,
            None,
            None,
            CANVAS_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ContentUnavailable => (
            NodeRenderFamily::Structural,
            Some("NexaContentUnavailablePrimitive"),
            Some("NexaContentUnavailablePrimitive"),
            CONTENT_UNAVAILABLE_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::TextInput => (
            NodeRenderFamily::Control,
            Some("NexaTextInputPrimitive"),
            Some("NexaTextInputPrimitive"),
            TEXT_INPUT_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            TEXT_INPUT_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Switch => (
            NodeRenderFamily::Control,
            Some("NexaSwitchPrimitive"),
            Some("NexaSwitchPrimitive"),
            SWITCH_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            SWITCH_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Slider => (
            NodeRenderFamily::Control,
            Some("NexaSliderPrimitive"),
            Some("NexaSliderPrimitive"),
            SLIDER_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            SLIDER_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ProgressBar => (
            NodeRenderFamily::Control,
            Some("NexaProgressBarPrimitive"),
            Some("NexaProgressBarPrimitive"),
            PROGRESS_BAR_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::ProgressRing => (
            NodeRenderFamily::Control,
            Some("NexaProgressRingPrimitive"),
            Some("NexaProgressRingPrimitive"),
            PROGRESS_RING_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::SegmentedControl => (
            NodeRenderFamily::Control,
            Some("NexaSegmentedControlPrimitive"),
            Some("NexaSegmentedControlPrimitive"),
            SEGMENTED_CONTROL_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Picker => (
            NodeRenderFamily::Control,
            Some("NexaPickerPrimitive"),
            Some("NexaPickerPrimitive"),
            PICKER_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::PickerDate => (
            NodeRenderFamily::Control,
            Some("NexaDatePickerPrimitive"),
            Some("NexaDatePickerPrimitive"),
            PICKER_DATE_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::Image => (
            NodeRenderFamily::List,
            None,
            None,
            IMAGE_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
        NodeKind::RefreshControl => (
            NodeRenderFamily::List,
            Some("NexaRefreshPrimitive"),
            Some("NexaRefreshControlPrimitive"),
            REFRESH_ARGUMENTS,
            LAYOUT_CHILD_SLOTS,
            BUTTON_BINDINGS,
            VIEW_MODIFIER_ORDER,
        ),
    };
    ComponentContract {
        kind,
        family,
        identity: component_identity(kind),
        layout: component_layout(kind, family),
        accessibility: component_accessibility(kind, family),
        lifecycle: component_lifecycle(kind, family),
        animation: component_animation(kind, family, modifier_order),
        dependencies: if arguments.is_empty() {
            NativeDependencyPolicy::None
        } else {
            NativeDependencyPolicy::TypedArguments
        },
        swift_primitive,
        kotlin_primitive,
        strategies: if matches!(kind, NodeKind::FastList) {
            FAST_LIST_STRATEGIES
        } else {
            EMPTY_STRATEGIES
        },
        arguments,
        effective_defaults: component_effective_defaults(kind),
        child_slots,
        bindings,
        modifier_order,
    }
}

const fn component_effective_defaults(kind: NodeKind) -> &'static [NativeEffectiveDefaultEntry] {
    match kind {
        NodeKind::Button => BUTTON_EFFECTIVE_DEFAULTS,
        NodeKind::NavigationLink => NAVIGATION_LINK_EFFECTIVE_DEFAULTS,
        NodeKind::TextInput => TEXT_INPUT_EFFECTIVE_DEFAULTS,
        _ => EMPTY_EFFECTIVE_DEFAULTS,
    }
}

const fn component_identity(kind: NodeKind) -> ComponentIdentity {
    match kind {
        NodeKind::ComponentCall => ComponentIdentity::Declaration,
        NodeKind::ForEach | NodeKind::FastList => ComponentIdentity::KeyedItem,
        NodeKind::NavigationStack | NodeKind::NavigationSplitView | NodeKind::NavigationLink => {
            ComponentIdentity::NavigationRoute
        }
        _ => ComponentIdentity::MountedNode,
    }
}

const fn component_layout(kind: NodeKind, family: NodeRenderFamily) -> ComponentLayout {
    match kind {
        NodeKind::FastList => ComponentLayout::Virtualized,
        NodeKind::BottomSheet | NodeKind::Dialog | NodeKind::ConfirmationDialog => {
            ComponentLayout::Overlay
        }
        NodeKind::NativeComponentCall => ComponentLayout::NativeHost,
        NodeKind::Layout
        | NodeKind::Column
        | NodeKind::Row
        | NodeKind::Stack
        | NodeKind::ScrollView
        | NodeKind::Form
        | NodeKind::FormSection
        | NodeKind::NavigationStack
        | NodeKind::NavigationSplitView
        | NodeKind::AppBottomBar
        | NodeKind::PagePager => ComponentLayout::Container,
        _ => match family {
            NodeRenderFamily::Layout | NodeRenderFamily::Collection => ComponentLayout::Container,
            NodeRenderFamily::Navigation => ComponentLayout::NativeHost,
            _ => ComponentLayout::Leaf,
        },
    }
}

const fn component_accessibility(
    kind: NodeKind,
    family: NodeRenderFamily,
) -> ComponentAccessibility {
    let layout = component_layout(kind, family);
    match kind {
        NodeKind::Accessibility => ComponentAccessibility::ExplicitSemantics,
        NodeKind::Spacer
        | NodeKind::Divider
        | NodeKind::Shape
        | NodeKind::LinearGradient
        | NodeKind::Canvas
        | NodeKind::SharedTransition => ComponentAccessibility::Decorative,
        _ if matches!(
            layout,
            ComponentLayout::Container | ComponentLayout::Virtualized
        ) =>
        {
            ComponentAccessibility::Container
        }
        _ => ComponentAccessibility::NativeDefault,
    }
}

const fn component_lifecycle(kind: NodeKind, family: NodeRenderFamily) -> ComponentLifecycle {
    match kind {
        NodeKind::OnAppear
        | NodeKind::OnDisappear
        | NodeKind::OnFocus
        | NodeKind::OnBlur
        | NodeKind::OnActive
        | NodeKind::OnInactive
        | NodeKind::OnBackground => ComponentLifecycle::EventScoped,
        NodeKind::NativeComponentCall => ComponentLifecycle::NativeOwned,
        NodeKind::If | NodeKind::When | NodeKind::NavigationLink => ComponentLifecycle::Visibility,
        _ if matches!(family, NodeRenderFamily::Lifecycle) => ComponentLifecycle::EventScoped,
        _ => ComponentLifecycle::Mounted,
    }
}

const fn component_animation(
    kind: NodeKind,
    family: NodeRenderFamily,
    modifier_order: &[NativeModifierStage],
) -> ComponentAnimation {
    match kind {
        NodeKind::If | NodeKind::When | NodeKind::SharedTransition | NodeKind::NavigationLink => {
            ComponentAnimation::Transition
        }
        NodeKind::Slider | NodeKind::ProgressBar | NodeKind::ProgressRing => {
            ComponentAnimation::ContinuousNative
        }
        _ if !modifier_order.is_empty() && matches!(family, NodeRenderFamily::Control) => {
            ComponentAnimation::NativeTransaction
        }
        _ => ComponentAnimation::None,
    }
}
