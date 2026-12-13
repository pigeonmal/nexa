//! Shared typed contracts for AOT and DevRuntime component dispatch.

use super::{NodeKind, NodeRenderFamily, PropertyDefault, PropertyValueType};

/// A typed native argument owned by a shared component contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeArgument {
    pub name: &'static str,
    pub value_type: PropertyValueType,
    pub default: PropertyDefault,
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

/// Component semantics consumed by both native backends and DevRuntime code
/// generation. `None` primitive names designate structural/declaration
/// nodes that are lowered by their enclosing native host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentContract {
    pub kind: NodeKind,
    pub family: NodeRenderFamily,
    pub swift_primitive: Option<&'static str>,
    pub kotlin_primitive: Option<&'static str>,
    pub arguments: &'static [NativeArgument],
    pub child_slots: &'static [NativeChildSlot],
    pub bindings: &'static [NativeEventBinding],
    pub modifier_order: &'static [NativeModifierStage],
}

const EMPTY_ARGUMENTS: &[NativeArgument] = &[];
const EMPTY_CHILD_SLOTS: &[NativeChildSlot] = &[];
const EMPTY_BINDINGS: &[NativeEventBinding] = &[];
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
            &[],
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
            &[],
        ),
        NodeKind::OnAppear => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            ON_APPEAR_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            &[],
        ),
        NodeKind::NavigationTitle => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            NAVIGATION_TITLE_ARGUMENTS,
            NAVIGATION_TITLE_CHILD_SLOTS,
            EMPTY_BINDINGS,
            &[],
        ),
        NodeKind::StatusBar => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            STATUS_BAR_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            &[],
        ),
        NodeKind::Direction => (
            NodeRenderFamily::Lifecycle,
            None,
            None,
            DIRECTION_ARGUMENTS,
            EMPTY_CHILD_SLOTS,
            EMPTY_BINDINGS,
            &[],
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
        swift_primitive,
        kotlin_primitive,
        arguments,
        child_slots,
        bindings,
        modifier_order,
    }
}
