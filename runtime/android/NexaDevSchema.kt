package __NEXA_PACKAGE__

/**
 * Canonical schema definitions, protocol version constants, and decoder keys
 * shared between Nexa development servers and Android dev runtimes.
 */
internal object NexaDevSchema {
    const val PROTOCOL_VERSION: Int = __NEXA_PROTOCOL_VERSION__
    const val DEV_IR_FORMAT_VERSION: Int = __NEXA_DEV_IR_FORMAT_VERSION__
    const val TARGET_PLATFORM: String = "android"
}

/**
 * Wire keys for Dev IR typed declaration deltas and control messages.
 */
internal object NexaDevKeys {
    // Protocol envelope keys
    const val TYPE = "type"
    const val PAYLOAD = "payload"
    const val PROTOCOL_VERSION = "protocol_version"
    const val DEV_IR_FORMAT_VERSION = "dev_ir_format_version"
    const val SESSION_TOKEN = "session_token"
    const val TARGET = "target"
    const val REVISION = "revision"
    const val BASE_REVISION = "base_revision"
    const val MODULE = "module"
    const val REPLACEMENTS = "replacements"
    const val REMOVALS = "removals"
    const val ORDERINGS = "orderings"
    const val MODULE_UPDATES = "module_updates"
    const val RESOURCE_REPLACEMENTS = "resource_replacements"
    const val RESOURCE_REMOVALS = "resource_removals"
    const val FUNCTION_BODIES = "__NEXA_FUNCTION_BODIES__"
    const val IDENTITIES = "identities"
    const val DIAGNOSTICS = "diagnostics"
    const val ENABLED = "enabled"
    const val REASON = "reason"
    const val FRAME_ID = "frame_id"

    // Client message types
    const val MSG_HELLO = "hello"
    const val MSG_ACKNOWLEDGE = "acknowledge"
    const val MSG_REQUEST_FULL_MODULE = "request_full_module"
    const val MSG_DISCONNECT = "disconnect"
    const val MSG_OPEN_IN_EDITOR = "open_in_editor"
    const val MSG_FRAME_PRESENTED = "frame_presented"

    // Server message types
    const val MSG_WELCOME = "welcome"
    const val MSG_FULL_MODULE = "full_module"
    const val MSG_DELTA = "delta"
    const val MSG_DIAGNOSTICS = "diagnostics"
    const val MSG_RELOAD = "reload"
    const val MSG_RESTART = "restart"
    const val MSG_REBUILD_REQUIRED = "rebuild_required"
    const val MSG_PERFORMANCE_OVERLAY = "performance_overlay"
    const val MSG_RUNTIME_TRACE = "runtime_trace"
    const val MSG_FRAME_FENCE = "frame_fence"

    // Identity fields
    const val ID = "__NEXA_STABLE_IDENTITY_ID__"
    const val KIND = "__NEXA_STABLE_IDENTITY_KIND__"
    const val PATH = "__NEXA_STABLE_IDENTITY_PATH__"

    // Module fields
    const val APP_NAME = "app_name"
    const val BODY = "body"
    const val SCREENS = "screens"
    const val STATES = "states"
    const val FUNCTIONS = "functions"
    const val STRUCTS = "structs"
    const val COMPONENTS = "components"
    const val RECEIVER = "receiver"
    const val LOCALS = "locals"
    const val RETURN_TYPE = "return_type"
    const val BODY_ACTIONS = "body_actions"
    const val FAILURE_TYPE = "failure_type"
    const val DIRECTION = "direction"
    const val STATUS_BAR = "status_bar"
    const val ON_APPEAR = "on_appear"
    const val ON_APPEAR_ASYNC = "on_appear_async"
    const val ON_DISAPPEAR = "on_disappear"
    const val ON_ACTIVE = "on_active"
    const val ON_INACTIVE = "on_inactive"
    const val ON_BACKGROUND = "on_background"
    const val TRANSITION = "transition"
    const val FONT_ASSETS = "font_assets"
    const val SOURCE_FILE = "source_file"
    const val REF_METHODS = "ref_methods"
    const val COMPONENT_REF = "component_ref"
    const val ARGUMENTS = "arguments"
    const val CHILDREN = "children"
    const val PLAN = "plan"
    const val CONTENT = "content"
    const val AXIS = "axis"
    const val STYLE = "style"
    // Pressable fields
    const val DRAG_PARAMETERS = "drag_parameters"
    const val DRAG_ACTIONS = "drag_actions"
    const val PINCH_PARAMETER = "pinch_parameter"
    const val PINCH_ACTIONS = "pinch_actions"
    const val LONG_PRESS_DURATION_MS = "long_press_duration_ms"

    // Screen fields
    const val NAME = "name"
    const val PARAMETERS = "parameters"

    // State declaration fields
    const val TY = "ty"
    const val INITIAL = "initial"

    // Typed properties and factored when scopes
    const val PROPERTY_STATIC = "Static"
    const val PROPERTY_DYNAMIC = "Dynamic"
    const val SELECTION_BINDING = "binding"
    const val SELECTION_SELECTOR = "selector"
    const val SELECTION_VALUE_TYPE = "value_type"

    // FastList fields
    const val REVERSE_LAYOUT = "reverse_layout"
    const val PAGE_SNAP = "page_snap"
    const val HIDE_HORIZONTAL_SCROLLBAR = "hide_horizontal_scrollbar"
    const val HIDE_VERTICAL_SCROLLBAR = "hide_vertical_scrollbar"
    const val FOCUSED_INPUT_OFFSET = "focused_input_offset"
    const val KEYBOARD_TOOLBAR = "toolbar"
    const val KEYBOARD_ON_SHOW = "on_show"
    const val KEYBOARD_ON_HIDE = "on_hide"
    const val KEYBOARD_EVENT_PARAMETER = "parameter"
    const val KEYBOARD_EVENT_ACTIONS = "actions"

    // Diagnostic fields
    const val FILE = "file"
    const val LINE = "line"
    const val COLUMN = "column"
    const val MESSAGE = "message"
    const val SEVERITY = "severity"

    // Native API namespaces
    const val NS_NETWORK = "Network"
    const val NS_FILE = "File"
    const val NS_PATH = "Path"
    const val NS_PERMISSIONS = "Permissions"
}

__NEXA_UI_SEMANTICS_KOTLIN__
