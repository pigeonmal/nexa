import Foundation

/// Canonical schema definitions, protocol version constants, and decoder keys
/// shared between Nexa development servers and native dev runtimes.
public enum NexaDevSchema {
    /// Dev protocol version exchanged during WebSocket handshake.
    public static let protocolVersion: Int = __NEXA_PROTOCOL_VERSION__

    /// Format version of the Dev IR payload.
    public static let devIRFormatVersion: Int = __NEXA_DEV_IR_FORMAT_VERSION__

    /// Platform identifier for iOS dev runtimes.
    public static let targetPlatform = "ios"
}

/// Wire keys for Dev IR typed declaration deltas and control messages.
public enum NexaDevKeys {
    // Protocol envelope keys
    public static let type = "type"
    public static let payload = "payload"
    public static let protocolVersion = "protocol_version"
    public static let devIRFormatVersion = "dev_ir_format_version"
    public static let sessionToken = "session_token"
    public static let target = "target"
    public static let revision = "revision"
    public static let baseRevision = "base_revision"
    public static let module = "module"
    public static let replacements = "replacements"
    public static let removals = "removals"
    public static let orderings = "orderings"
    public static let moduleUpdates = "module_updates"
    public static let resourceReplacements = "resource_replacements"
    public static let resourceRemovals = "resource_removals"
    public static let functionBodies = "__NEXA_FUNCTION_BODIES__"
    public static let identities = "identities"
    public static let diagnostics = "diagnostics"
    public static let enabled = "enabled"
    public static let reason = "reason"
    public static let frameId = "frame_id"

    // Client message types
    public static let msgHello = "hello"
    public static let msgAcknowledge = "acknowledge"
    public static let msgRequestFullModule = "request_full_module"
    public static let msgDisconnect = "disconnect"
    public static let msgOpenInEditor = "open_in_editor"
    public static let msgFramePresented = "frame_presented"

    // Server message types
    public static let msgWelcome = "welcome"
    public static let msgFullModule = "full_module"
    public static let msgDelta = "delta"
    public static let msgDiagnostics = "diagnostics"
    public static let msgReload = "reload"
    public static let msgRestart = "restart"
    public static let msgRebuildRequired = "rebuild_required"
    public static let msgPerformanceOverlay = "performance_overlay"
    public static let msgRuntimeTrace = "runtime_trace"
    public static let msgFrameFence = "frame_fence"

    // Identity fields
    public static let id = "__NEXA_STABLE_IDENTITY_ID__"
    public static let kind = "__NEXA_STABLE_IDENTITY_KIND__"
    public static let path = "__NEXA_STABLE_IDENTITY_PATH__"

    // Module fields
    public static let appName = "app_name"
    public static let body = "body"
    public static let screens = "screens"
    public static let states = "states"
    public static let functions = "functions"
    public static let structs = "structs"
    public static let components = "components"
    public static let receiver = "receiver"
    public static let locals = "locals"
    public static let returnType = "return_type"
    public static let bodyActions = "body_actions"
    public static let failureType = "failure_type"
    public static let direction = "direction"
    public static let statusBar = "status_bar"
    public static let onAppear = "on_appear"
    public static let onAppearAsync = "on_appear_async"
    public static let onDisappear = "on_disappear"
    public static let onActive = "on_active"
    public static let onInactive = "on_inactive"
    public static let onBackground = "on_background"
    public static let transition = "transition"
    public static let fontAssets = "font_assets"
    public static let sourceFile = "source_file"
    public static let refMethods = "ref_methods"
    public static let componentRef = "component_ref"
    public static let arguments = "arguments"
    public static let children = "children"
    public static let plan = "plan"
    public static let content = "content"
    public static let axis = "axis"
    public static let style = "style"

    // Pressable fields
    public static let dragParameters = "drag_parameters"
    public static let dragActions = "drag_actions"
    public static let pinchParameter = "pinch_parameter"
    public static let pinchActions = "pinch_actions"
    public static let longPressDurationMs = "long_press_duration_ms"

    // Screen fields
    public static let name = "name"
    public static let parameters = "parameters"

    // State declaration fields
    public static let ty = "ty"
    public static let initial = "initial"

    // Typed properties and factored when scopes
    static let propertyStatic = "Static"
    static let propertyDynamic = "Dynamic"
    static let selectionBinding = "binding"
    static let selectionSelector = "selector"
    static let selectionValueType = "value_type"

    // FastList fields
    public static let reverseLayout = "reverse_layout"
    public static let pageSnap = "page_snap"
    public static let hideHorizontalScrollbar = "hide_horizontal_scrollbar"
    public static let hideVerticalScrollbar = "hide_vertical_scrollbar"
    public static let focusedInputOffset = "focused_input_offset"
    public static let keyboardToolbar = "toolbar"
    public static let keyboardOnShow = "on_show"
    public static let keyboardOnHide = "on_hide"
    public static let keyboardEventParameter = "parameter"
    public static let keyboardEventActions = "actions"

    // Diagnostic fields
    public static let file = "file"
    public static let line = "line"
    public static let column = "column"
    public static let message = "message"
    public static let severity = "severity"

    // Native API namespaces
    public static let nsNetwork = "Network"
    public static let nsFile = "File"
    public static let nsPath = "Path"
    public static let nsPermissions = "Permissions"
}

__NEXA_UI_SEMANTICS_SWIFT__
