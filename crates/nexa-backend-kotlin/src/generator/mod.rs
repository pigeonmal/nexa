use nexa_codegen::{GeneratedSources, SourceUnits, SourceWriter};
use nexa_ir::{LayoutKind, Module, ViewStyle};

mod api;
mod components;
mod engine;
mod widget;

use crate::generator::engine::types::kotlin_type;
pub(super) use api::{network, number, permissions};

// Re-exported through `generator` because `engine` is private and the crate
// root cannot name a path through it.
use components::node_renderer as component_renderer;
pub(super) use components::{
    accessibility, assets, bottom_bar, bottom_sheet, controls, custom_components, dialogs, images,
    input, keyboard, layout, links, lists, navigation, refresh, system_icons,
};
pub use engine::kotlin_scalar_types;
pub(super) use engine::{
    colors, expressions, features, functions, runtime, state, structs, utils, value,
};

const NEXA_DYNAMIC_COLOR_HELPER: &str = r##"@androidx.compose.runtime.Composable
internal fun nexaColorFromHex(hex: String): androidx.compose.ui.graphics.Color {
    val digits = hex.removePrefix("#")
    val hasAlpha = digits.length == 8
    val parsed = if (digits.length == 6 || hasAlpha) digits.toLongOrNull(16) else null
    if (parsed == null) {
        return if (androidx.compose.foundation.isSystemInDarkTheme()) {
            androidx.compose.ui.graphics.Color(__NEXA_DARK_ACCENT_ARGB__)
        } else {
            androidx.compose.ui.graphics.Color(__NEXA_DEFAULT_ACCENT_ARGB__)
        }
    }
    val color = parsed
    val red = if (hasAlpha) (color shr 24) and 0xFF else (color shr 16) and 0xFF
    val green = if (hasAlpha) (color shr 16) and 0xFF else (color shr 8) and 0xFF
    val blue = if (hasAlpha) (color shr 8) and 0xFF else color and 0xFF
    val alpha = if (hasAlpha) (color and 0xFF).toFloat() / 255f else 1f
    return androidx.compose.ui.graphics.Color(red.toFloat() / 255f, green.toFloat() / 255f, blue.toFloat() / 255f, alpha)
}

internal fun nexaCanvasColorFromHex(
    hex: String,
    fallback: androidx.compose.ui.graphics.Color,
): androidx.compose.ui.graphics.Color {
    val digits = hex.removePrefix("#")
    val hasAlpha = digits.length == 8
    val parsed = (if (digits.length == 6 || hasAlpha) digits.toLongOrNull(16) else null)
        ?: return fallback
    val red = if (hasAlpha) (parsed shr 24) and 0xFF else (parsed shr 16) and 0xFF
    val green = if (hasAlpha) (parsed shr 16) and 0xFF else (parsed shr 8) and 0xFF
    val blue = if (hasAlpha) (parsed shr 8) and 0xFF else parsed and 0xFF
    val alpha = if (hasAlpha) (parsed and 0xFF).toFloat() / 255f else 1f
    return androidx.compose.ui.graphics.Color(
        red.toFloat() / 255f,
        green.toFloat() / 255f,
        blue.toFloat() / 255f,
        alpha,
    )
}

"##;

fn dynamic_color_helper() -> String {
    NEXA_DYNAMIC_COLOR_HELPER
        .replace(
            "__NEXA_DEFAULT_ACCENT_ARGB__",
            &format!("0x{:08X}", nexa_codegen::design_system::DEFAULT_ACCENT_ARGB),
        )
        .replace(
            "__NEXA_DARK_ACCENT_ARGB__",
            &format!("0x{:08X}", nexa_codegen::design_system::DARK_ACCENT_ARGB),
        )
}

fn project_features_from_analysis(
    module: &Module,
    features: &features::Features,
) -> crate::KotlinProjectFeatures {
    crate::KotlinProjectFeatures {
        uses_network: features.uses_network_transport(),
        uses_network_api: features.uses_network_api,
        uses_network_connectivity: features.uses_network_connectivity,
        uses_remote_image: features.uses_remote_image,
        uses_gif_asset: features.facts.ui.image.gif_asset,
        uses_system_icons: !features.facts.ui.system_icons.is_empty()
            || features.uses_picker
            || features.uses_date_picker
            || features.uses_navigation_link,
        uses_coroutines: features.facts.ui.style.marquee
            || features.uses_network_transport()
            || features.uses_file_async
            || features.uses_permission_request
            || features.uses_tasks
            || features.facts.capabilities.uses_secure_storage_api
            || !module.widgets.is_empty()
            || !module.background_tasks.is_empty(),
        uses_permission_request: features.uses_permission_request,
        uses_navigation: !module.screens.is_empty(),
        uses_bottom_bar: features.uses_adaptive_tabs,
        uses_saveable_state: module
            .states
            .iter()
            .chain(
                module
                    .screens
                    .iter()
                    .flat_map(|screen| screen.states.iter()),
            )
            .any(state::uses_saveable_state),
        uses_expressive_menus: features.uses_picker || features.uses_context_menu,
        uses_expressive_motion: features.uses_segmented_control,
        uses_slider: features.uses_slider,
        uses_wavy_progress_bar: features.uses_wavy_progress_bar,
        uses_wavy_progress_ring: features.uses_wavy_progress_ring,
        uses_compose_animation: features.facts.ui.style.marquee
            || features.uses_conditional_transition
            || features.uses_shared_elements
            || features.uses_segmented_control
            || features.uses_animation
            || state::module_uses_scoped_animation(module),
        uses_compose_graphics: features.uses_color
            || features.uses_asset
            || features.uses_placeholder,
        uses_lifecycle_events: features.facts.ui.style.marquee
            || module.on_active.is_some()
            || module.on_inactive.is_some()
            || module.on_background.is_some()
            || !module.widgets.is_empty(),
        uses_background_tasks: !module.background_tasks.is_empty(),
        uses_keyboard_aware: features.uses_keyboard_aware,
    }
}

pub(super) fn analyze_project_features(module: &Module) -> crate::KotlinProjectFeatures {
    let features = features::Features::analyze(module);
    project_features_from_analysis(module, &features)
}

/// Generates the release source as one concatenated string.
pub(super) fn generate(module: &Module) -> String {
    let features = features::Features::analyze(module);
    join_units(generate_units(module, &features).into_files(&[], ""))
}

/// Generates the release source as separate compile units.
///
/// Returns the pieces rather than finished files so the caller can place the
/// `package` declaration and plugin imports ahead of the import block.
pub(super) fn generate_units(module: &Module, features: &features::Features) -> GeneratedSources {
    generate_with_analysis(module, features, false)
}

pub(super) fn generate_widget_units(
    module: &Module,
) -> Result<crate::WidgetGeneratedSources, crate::WidgetGenerationError> {
    widget::generate(module)
}

/// FNV-1a-64 truncated to `u32`, mirroring `stable_u32` in the portable
/// compiler so generated exporter identities match the portable schema.
pub(crate) fn aot_stable_u32(text: &str) -> u32 {
    let mut value = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.as_bytes() {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x100_0000_01b3);
    }
    value as u32
}

/// Portable section-2 descriptor ID for a scalar state type
/// (1 String, 2 Bool, 3 Int32, 4 Int64, 5 Float64); the portable type
/// fingerprint is `[type_id as u8; 32]`.
pub(crate) fn aot_export_type_id(ty: &nexa_ir::Type) -> Option<u32> {
    match ty {
        nexa_ir::Type::String => Some(1),
        nexa_ir::Type::Bool => Some(2),
        nexa_ir::Type::Numeric(nexa_ir::NumericType::Int32) => Some(3),
        nexa_ir::Type::Numeric(nexa_ir::NumericType::Int64) => Some(4),
        nexa_ir::Type::Numeric(nexa_ir::NumericType::Float64) => Some(5),
        _ => None,
    }
}

/// Whether a state slot can be exported into an NXAH entry with an exact
/// portable identity + fingerprint. Only mutable scalar slots qualify:
/// record/enum/list fingerprints depend on portable descriptor allocation
/// order during lowering, `Signal`/native/component-ref slots have no
/// portable value form, and derived slots are computed, not stored.
pub(crate) fn aot_exportable_state(state: &nexa_ir::State) -> bool {
    state.mutable
        && !state.derived
        && !state.is_native_class_constructor_binding()
        && !matches!(
            state.ty,
            nexa_ir::Type::Signal(_)
                | nexa_ir::Type::ComponentRef { .. }
                | nexa_ir::Type::ComponentRefError(_)
        )
        && aot_export_type_id(&state.ty).is_some()
}

/// Renders the OTA-only registration of one composable scope's live scalar
/// state into `NexaAotStateExportRegistry` (emitted in the types unit for
/// OTA generation). `SideEffect` re-registers after every successful
/// composition; the provider closure reads the current delegated state
/// values whenever the host asks (Live handoff), and `DisposableEffect`
/// unregisters when the scope leaves composition.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_aot_state_registration(
    out: &mut nexa_codegen::SourceWriter,
    indent: &str,
    key: &str,
    app_identity: &str,
    declaration_owner: u32,
    slots: &[(nexa_ir::State, u32)],
) {
    if slots.is_empty() {
        return;
    }
    out.push_str(&format!(
        "{indent}androidx.compose.runtime.SideEffect {{\n{indent}    NexaAotStateExportRegistry.register({key:?}) {{\n{indent}        listOf(\n"
    ));
    for (state, state_id) in slots {
        let name = nexa_codegen::names::state_name(&state.name);
        let type_id = aot_export_type_id(&state.ty).expect("eligible slot");
        let fingerprint = vec![type_id.to_string(); 32].join(", ");
        let value = match &state.ty {
            nexa_ir::Type::String => {
                format!("dev.nexa.runtime.portable.NexaAotStateValue.StringValue({name})")
            }
            nexa_ir::Type::Bool => {
                format!("dev.nexa.runtime.portable.NexaAotStateValue.Bool({name})")
            }
            nexa_ir::Type::Numeric(nexa_ir::NumericType::Int32) => {
                format!("dev.nexa.runtime.portable.NexaAotStateValue.I32({name})")
            }
            nexa_ir::Type::Numeric(nexa_ir::NumericType::Int64) => {
                format!("dev.nexa.runtime.portable.NexaAotStateValue.I64({name})")
            }
            _ => format!("dev.nexa.runtime.portable.NexaAotStateValue.F64({name})"),
        };
        out.push_str(&format!(
            "{indent}            dev.nexa.runtime.portable.NexaAotStateEntry(identity = dev.nexa.runtime.portable.NexaAotStateIdentity(appIdentity = {app_identity:?}, declarationOwner = {declaration_owner}u, mountedInstance = 0uL, collectionItemKey = null, stateDeclaration = {state_id}u), typeFingerprint = byteArrayOf({fingerprint}), value = {value}),\n"
        ));
    }
    out.push_str(&format!(
        "{indent}        )\n{indent}    }}\n{indent}}}\n{indent}androidx.compose.runtime.DisposableEffect(Unit) {{\n{indent}    onDispose {{ NexaAotStateExportRegistry.unregister({key:?}) }}\n{indent}}}\n"
    ));
}

/// Registry emitted (OTA generation only) beside the generated types.
/// Providers are registered by app/screen composables via `SideEffect`;
/// the OTA host aggregates `entries()` at Live-handoff time.
pub(crate) const NEXA_AOT_STATE_EXPORT_REGISTRY: &str = "internal object NexaAotStateExportRegistry {\n    private val providers = mutableMapOf<String, () -> List<dev.nexa.runtime.portable.NexaAotStateEntry>>()\n\n    fun register(key: String, provider: () -> List<dev.nexa.runtime.portable.NexaAotStateEntry>) {\n        synchronized(providers) { providers[key] = provider }\n    }\n\n    fun unregister(key: String) {\n        synchronized(providers) { providers.remove(key) }\n    }\n\n    fun entries(): List<dev.nexa.runtime.portable.NexaAotStateEntry> =\n        synchronized(providers) { providers.values.toList() }.flatMap { it() }\n}\n\n";

/// Generates OTA host units with NXAH AOT state exporters emitted.
pub(super) fn generate_ota_units_with_project_features(
    module: &Module,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    generate_ota_project_units(
        module,
        nexa_codegen::FontCatalog::default(),
        Default::default(),
        false,
    )
}

/// OTA project units: the full `generate_project_units` surface (font
/// catalog, known drawables, plugin networking) plus NXAH AOT state
/// exporters. Used by the CLI when staging an OTA host.
pub(super) fn generate_ota_project_units(
    module: &Module,
    font_catalog: nexa_codegen::FontCatalog,
    known_drawables: std::collections::BTreeSet<String>,
    plugin_requires_network: bool,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    let mut features = features::Features::analyze_with_font_catalog(module, font_catalog);
    features.for_ota = true;
    features.known_drawables = known_drawables;
    features.uses_network_api |= plugin_requires_network;
    features.uses_native_library |= plugin_requires_network;
    let project_features = project_features_from_analysis(module, &features);
    let generated = generate_units(module, &features);
    (generated, project_features)
}

pub(super) fn generate_units_with_project_features(
    module: &Module,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    generate_units_with_font_catalog_and_project_features(
        module,
        nexa_codegen::FontCatalog::default(),
    )
}

pub(super) fn generate_units_with_font_catalog_and_project_features(
    module: &Module,
    font_catalog: nexa_codegen::FontCatalog,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    generate_project_units(module, font_catalog, Default::default(), false)
}

pub(super) fn generate_units_with_network_and_project_features(
    module: &Module,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    generate_units_with_network_and_font_catalog_and_project_features(
        module,
        nexa_codegen::FontCatalog::default(),
    )
}

pub(super) fn generate_units_with_network_and_font_catalog_and_project_features(
    module: &Module,
    font_catalog: nexa_codegen::FontCatalog,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    generate_project_units(module, font_catalog, Default::default(), true)
}

pub(super) fn generate_project_units(
    module: &Module,
    font_catalog: nexa_codegen::FontCatalog,
    known_drawables: std::collections::BTreeSet<String>,
    plugin_requires_network: bool,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    let mut features = features::Features::analyze_with_font_catalog(module, font_catalog);
    features.known_drawables = known_drawables;
    features.uses_network_api |= plugin_requires_network;
    features.uses_native_library |= plugin_requires_network;
    let project_features = project_features_from_analysis(module, &features);
    let generated = generate_units(module, &features);
    (generated, project_features)
}

pub(super) fn generate_for_dev_units_with_project_features(
    module: &Module,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    generate_for_dev_units_with_font_catalog_and_project_features(
        module,
        nexa_codegen::FontCatalog::default(),
    )
}

pub(super) fn generate_for_dev_units_with_font_catalog_and_project_features(
    module: &Module,
    font_catalog: nexa_codegen::FontCatalog,
) -> (GeneratedSources, crate::KotlinProjectFeatures) {
    let mut features = features::Features::analyze_with_font_catalog(module, font_catalog);
    // DevRuntime accepts hot-reloaded trees with remote images even when the
    // initial source has none, so the development host always carries the same
    // Coil/Cronet support that release output uses for remote images.
    features.uses_remote_image = true;
    // Local image assets can also appear after the development host is built.
    features.uses_asset = true;
    features.uses_gif_asset = true;
    features.uses_placeholder = true;
    // Shared-transition APIs can be introduced by hot reload without
    // rebuilding the development host.
    features.uses_shared_elements = true;
    // The development host ships every shared component primitive so routes
    // added by hot reload do not need a host rebuild. Keep those primitives'
    // imports and Gradle feature requirements in sync with the emitted source.
    features.uses_keyboard_aware = true;
    features.uses_safe_area_inset = true;
    features.uses_safe_area_endpoint = true;
    features.uses_page_pager = true;
    features.uses_picker = true;
    features.uses_progress_bar = true;
    features.uses_navigation_link = true;
    // Appearance can be introduced by a hot reload without a native rebuild.
    features.facts.ui.appearance = true;
    // Tab bars can be added or replaced by a DevRuntime module after the host
    // is built, so include their Compose NavigationSuite primitive/dependency.
    features.uses_adaptive_tabs = true;
    // A virtualized list can be introduced by a hot reload after host build.
    features.uses_fast_list = true;
    features.facts.ui.lists.swipe_actions = true;
    // Async native calls can be added while a dev session is running, so keep
    // the same first-party Cronet adapter available even if the initial app
    // does not call Network yet.
    features.uses_network_api = true;
    // File and Path calls can be introduced by a hot reload after the first
    // native build, so keep the same first-party helpers available in dev.
    features.uses_path_api = true;
    features.uses_file_api = true;
    features.uses_file_async = true;
    features.facts.capabilities.uses_crypto_api = true;
    // JSON values are coded with type descriptors from every hot-reloaded
    // module. Do not emit static JSON helpers for a module that does not
    // declare NexaJsonError or concrete JSON value codecs yet.
    // SecureStorage calls can be added after the dev host is built, so the
    // Android Keystore adapter must already be part of every development host.
    features.facts.capabilities.uses_secure_storage_api = true;
    features.facts.capabilities.uses_storage_api = true;
    features.facts.capabilities.uses_regex_api = true;
    // Native AppIcon calls can appear after the dev host is built, so the
    // host runtime must keep the typed adapter ready for a hot-reloaded call.
    features.facts.capabilities.uses_app_icon_api = true;
    features.uses_permissions = true;
    features.uses_permission_request = true;
    features.dynamic_permission = true;
    features.used_permissions = [
        nexa_ir::Permission::Camera,
        nexa_ir::Permission::Microphone,
        nexa_ir::Permission::Photos,
        nexa_ir::Permission::Location,
        nexa_ir::Permission::Notifications,
        nexa_ir::Permission::Contacts,
        nexa_ir::Permission::Calendar,
        nexa_ir::Permission::Bluetooth,
        nexa_ir::Permission::Motion,
    ]
    .into_iter()
    .collect();
    features.expose_permissions_to_dev_runtime = true;
    features.uses_native_library = true;
    let project_features = project_features_from_analysis(module, &features);
    let generated = generate_with_analysis(&module.native_dev_host(), &features, true);
    (generated, project_features)
}

/// Concatenates units into a single source string.
fn join_units(units: Vec<nexa_codegen::SourceUnit>) -> String {
    let mut source = String::new();
    for unit in units {
        source.push_str(&unit.contents);
    }
    source
}

pub(super) fn render_opt_in_annotation(out: &mut SourceWriter, annotations: &[&str]) {
    if annotations.is_empty() {
        return;
    }

    out.push_str("@OptIn(");
    out.push_str(&annotations.join(", "));
    out.push_str(")\n");
}

/// Whether the app declares a collection state, which is what makes a whole
/// collection replaceable at runtime.
fn has_collection_state(module: &Module) -> bool {
    let is_collection = |ty: &nexa_ir::Type| {
        matches!(
            ty,
            nexa_ir::Type::Array(_) | nexa_ir::Type::Set(_) | nexa_ir::Type::Map(..)
        )
    };
    module
        .states
        .iter()
        .chain(
            module
                .screens
                .iter()
                .flat_map(|screen| screen.states.iter()),
        )
        .chain(
            module
                .components
                .iter()
                .flat_map(|component| component.states.iter()),
        )
        .any(|state| is_collection(&state.ty))
}

/// The overloads that replace a collection state's contents. One per
/// collection kind, so the call site resolves by static type and the generated
/// app carries no dynamic dispatch.
const COLLECTION_REPLACE_HELPERS: &str = r#"/** Replaces a list state with a new value. */
internal fun <T> nexaReplace(target: MutableList<T>, value: List<T>) {
    target.clear()
    target.addAll(value)
}

/** Replaces a set state with a new value. */
internal fun <T> nexaReplace(target: MutableSet<T>, value: Set<T>) {
    target.clear()
    target.addAll(value)
}

/** Replaces a map state with a new value. */
internal fun <K, V> nexaReplace(target: MutableMap<K, V>, value: Map<K, V>) {
    target.clear()
    target.putAll(value)
}

"#;

/// Compose's state collections expose their immutable backing collection in
/// O(1). Snapshot it once before a loop instead of reading snapshot state for
/// every element through the collection iterator. Ordinary Kotlin collections
/// pass through unchanged.
const COLLECTION_ITERATION_HELPERS: &str = r#"private fun <T> nexaSnapshotValues(values: Iterable<T>): Iterable<T> = values
private fun <T> nexaSnapshotValues(values: androidx.compose.runtime.snapshots.SnapshotStateList<T>): List<T> = values.toList()

private fun <K, V> nexaSnapshotEntries(values: Map<K, V>): Map<K, V> = values
private fun <K, V> nexaSnapshotEntries(values: androidx.compose.runtime.snapshots.SnapshotStateMap<K, V>): Map<K, V> = values.toMap()

"#;

/// Native component primitives used by generated applications and the
/// interpreted DevRuntime. Keep rendering defaults here so both render paths
/// use the same Compose components and layout behavior.
const NEXA_SHARED_COMPONENT_PRIMITIVES: &str = concat!(
    r#"// nexa-codegen: NexaSafeAreaEdge
internal enum class NexaSafeAreaEdge { Top, Bottom, Leading, Trailing }

// nexa-codegen: LocalNexaFastListSwipePagerLock
internal val LocalNexaFastListSwipePagerLock =
    androidx.compose.runtime.staticCompositionLocalOf<androidx.compose.runtime.MutableState<Boolean>?> { null }

// nexa-codegen: NexaSafeAreaInsets
internal data class NexaSafeAreaInsets(
    val top: androidx.compose.ui.unit.Dp = 0.dp,
    val bottom: androidx.compose.ui.unit.Dp = 0.dp,
    val start: androidx.compose.ui.unit.Dp = 0.dp,
    val end: androidx.compose.ui.unit.Dp = 0.dp,
) {
    fun get(edge: NexaSafeAreaEdge): androidx.compose.ui.unit.Dp = when (edge) {
        NexaSafeAreaEdge.Top -> top
        NexaSafeAreaEdge.Bottom -> bottom
        NexaSafeAreaEdge.Leading -> start
        NexaSafeAreaEdge.Trailing -> end
    }

    fun offset(
        edge: NexaSafeAreaEdge,
        amount: androidx.compose.ui.unit.Dp,
    ): NexaSafeAreaInsets = when (edge) {
        NexaSafeAreaEdge.Top -> copy(top = top + amount)
        NexaSafeAreaEdge.Bottom -> copy(bottom = bottom + amount)
        NexaSafeAreaEdge.Leading -> copy(start = start + amount)
        NexaSafeAreaEdge.Trailing -> copy(end = end + amount)
    }

    operator fun plus(other: NexaSafeAreaInsets) = NexaSafeAreaInsets(
        top = top + other.top,
        bottom = bottom + other.bottom,
        start = start + other.start,
        end = end + other.end,
    )

    fun subtractClamped(other: NexaSafeAreaInsets) = NexaSafeAreaInsets(
        top = (top - other.top).coerceAtLeast(0.dp),
        bottom = (bottom - other.bottom).coerceAtLeast(0.dp),
        start = (start - other.start).coerceAtLeast(0.dp),
        end = (end - other.end).coerceAtLeast(0.dp),
    )
}

// nexa-codegen: NexaSafeAreaContext
internal data class NexaSafeAreaContext(
    val consumed: NexaSafeAreaInsets = NexaSafeAreaInsets(),
    val occupied: NexaSafeAreaInsets = NexaSafeAreaInsets(),
    val endpoint: NexaSafeAreaInsets = NexaSafeAreaInsets(),
)

// nexa-codegen: LocalNexaSafeAreaContext
internal val LocalNexaSafeAreaContext =
    androidx.compose.runtime.staticCompositionLocalOf { NexaSafeAreaContext() }

// nexa-codegen: NexaVisualSafeAreaSnapshot
internal data class NexaVisualSafeAreaSnapshot(
    val top: androidx.compose.ui.unit.Dp = 0.dp,
    val bottom: androidx.compose.ui.unit.Dp = 0.dp,
    val left: androidx.compose.ui.unit.Dp = 0.dp,
    val right: androidx.compose.ui.unit.Dp = 0.dp,
)

// nexa-codegen: NexaWindowMetricsSnapshot
internal data class NexaWindowMetricsSnapshot(
    val viewportWidthDp: Float = 0f,
    val viewportHeightDp: Float = 0f,
    val safeInsets: NexaVisualSafeAreaSnapshot = NexaVisualSafeAreaSnapshot(),
    val keyboardTop: androidx.compose.ui.unit.Dp = 0.dp,
    val keyboardBottom: androidx.compose.ui.unit.Dp = 0.dp,
) {
    fun systemInset(
        edge: NexaSafeAreaEdge,
        direction: androidx.compose.ui.unit.LayoutDirection,
    ): androidx.compose.ui.unit.Dp = when (edge) {
        NexaSafeAreaEdge.Top -> safeInsets.top
        NexaSafeAreaEdge.Bottom -> safeInsets.bottom
        NexaSafeAreaEdge.Leading -> if (direction == androidx.compose.ui.unit.LayoutDirection.Ltr) safeInsets.left else safeInsets.right
        NexaSafeAreaEdge.Trailing -> if (direction == androidx.compose.ui.unit.LayoutDirection.Ltr) safeInsets.right else safeInsets.left
    }
}

// nexa-codegen: LocalNexaWindowMetrics
internal val LocalNexaWindowMetrics =
    androidx.compose.runtime.staticCompositionLocalOf { NexaWindowMetricsSnapshot() }

// nexa-codegen: NexaSafeAreaProvider
@androidx.compose.runtime.Composable
internal fun NexaSafeAreaProvider(
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    val density = androidx.compose.ui.platform.LocalDensity.current
    val systemBars = androidx.compose.foundation.layout.WindowInsets.systemBars
    val displayCutout = androidx.compose.foundation.layout.WindowInsets.displayCutout
    val waterfall = androidx.compose.foundation.layout.WindowInsets.waterfall
    val visualWindowInsets = androidx.compose.runtime.remember(systemBars, displayCutout, waterfall) {
        systemBars.union(displayCutout).union(waterfall)
    }
    val pixelsPerDp = density.density
    val viewportSize = androidx.compose.ui.platform.LocalWindowInfo.current.containerSize
    val viewportWidthDp = viewportSize.width.toFloat() / pixelsPerDp
    val viewportHeightDp = viewportSize.height.toFloat() / pixelsPerDp
    val topPixels = visualWindowInsets.getTop(density)
    val bottomPixels = visualWindowInsets.getBottom(density)
    val leftPixels = visualWindowInsets.getLeft(density, androidx.compose.ui.unit.LayoutDirection.Ltr)
    val rightPixels = visualWindowInsets.getRight(density, androidx.compose.ui.unit.LayoutDirection.Ltr)
    val snapshot = androidx.compose.runtime.remember(
        topPixels,
        bottomPixels,
        leftPixels,
        rightPixels,
        pixelsPerDp,
        viewportWidthDp,
        viewportHeightDp,
    ) {
        NexaWindowMetricsSnapshot(
            viewportWidthDp = viewportWidthDp,
            viewportHeightDp = viewportHeightDp,
            safeInsets = NexaVisualSafeAreaSnapshot(
                top = androidx.compose.ui.unit.Dp(topPixels / pixelsPerDp),
                bottom = androidx.compose.ui.unit.Dp(bottomPixels / pixelsPerDp),
                left = androidx.compose.ui.unit.Dp(leftPixels / pixelsPerDp),
                right = androidx.compose.ui.unit.Dp(rightPixels / pixelsPerDp),
            ),
        )
    }
    androidx.compose.runtime.CompositionLocalProvider(
        LocalNexaWindowMetrics provides snapshot,
        content = content,
    )
}

// nexa-codegen: nexaParentRelativeDimension
internal fun androidx.compose.ui.Modifier.nexaParentRelativeDimension(
    width: Float? = null,
    height: Float? = null,
    minWidth: Float? = null,
    maxWidth: Float? = null,
    minHeight: Float? = null,
    maxHeight: Float? = null,
): androidx.compose.ui.Modifier = this.layout { measurable, constraints ->
    val parentWidth = constraints.maxWidth.takeIf { constraints.hasBoundedWidth }
    val parentHeight = constraints.maxHeight.takeIf { constraints.hasBoundedHeight }
    val requestedWidth = width?.let { fraction -> parentWidth?.let { (it * fraction).toInt() } }
    val requestedHeight = height?.let { fraction -> parentHeight?.let { (it * fraction).toInt() } }
    val minimumWidth = minWidth?.let { fraction -> parentWidth?.let { (it * fraction).toInt() } }
    val maximumWidth = maxWidth?.let { fraction -> parentWidth?.let { (it * fraction).toInt() } }
    val minimumHeight = minHeight?.let { fraction -> parentHeight?.let { (it * fraction).toInt() } }
    val maximumHeight = maxHeight?.let { fraction -> parentHeight?.let { (it * fraction).toInt() } }
    val resolvedMinWidth = requestedWidth ?: maxOf(constraints.minWidth, minimumWidth ?: constraints.minWidth)
    val resolvedMaxWidth = requestedWidth ?: minOf(constraints.maxWidth, maximumWidth ?: constraints.maxWidth)
    val resolvedMinHeight = requestedHeight ?: maxOf(constraints.minHeight, minimumHeight ?: constraints.minHeight)
    val resolvedMaxHeight = requestedHeight ?: minOf(constraints.maxHeight, maximumHeight ?: constraints.maxHeight)
    val childConstraints = constraints.copy(
        minWidth = resolvedMinWidth.coerceAtMost(resolvedMaxWidth),
        maxWidth = resolvedMaxWidth.coerceAtLeast(resolvedMinWidth),
        minHeight = resolvedMinHeight.coerceAtMost(resolvedMaxHeight),
        maxHeight = resolvedMaxHeight.coerceAtLeast(resolvedMinHeight),
    )
    val placeable = measurable.measure(childConstraints)
    val measuredWidth = requestedWidth ?: placeable.width.coerceIn(childConstraints.minWidth, childConstraints.maxWidth)
    val measuredHeight = requestedHeight ?: placeable.height.coerceIn(childConstraints.minHeight, childConstraints.maxHeight)
    layout(measuredWidth, measuredHeight) { placeable.placeRelative(0, 0) }
}

// nexa-codegen: nexaSafeAreaDynamicInsets
@androidx.compose.runtime.Composable
internal fun nexaSafeAreaDynamicInsets(): NexaSafeAreaInsets {
    val consumed = LocalNexaSafeAreaContext.current.consumed
    val visual = LocalNexaWindowMetrics.current.safeInsets
    val direction = androidx.compose.ui.platform.LocalLayoutDirection.current
    val logical = NexaSafeAreaInsets(
        top = visual.top,
        bottom = visual.bottom,
        start = if (direction == androidx.compose.ui.unit.LayoutDirection.Ltr) visual.left else visual.right,
        end = if (direction == androidx.compose.ui.unit.LayoutDirection.Ltr) visual.right else visual.left,
    )
    return logical.subtractClamped(consumed)
}

// nexa-codegen: LocalNexaScrollContentPadding
internal val LocalNexaScrollContentPadding =
    androidx.compose.runtime.staticCompositionLocalOf<androidx.compose.foundation.layout.PaddingValues> {
        androidx.compose.foundation.layout.PaddingValues(androidx.compose.ui.unit.Dp(0f))
    }

// nexa-codegen: NexaScrollContentResetPrimitive
@androidx.compose.runtime.Composable
internal fun NexaScrollContentResetPrimitive(
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    androidx.compose.runtime.CompositionLocalProvider(
        LocalNexaScrollContentPadding provides androidx.compose.foundation.layout.PaddingValues(
            androidx.compose.ui.unit.Dp(0f),
        ),
        content = content,
    )
}

// nexa-codegen: NexaScrollContentPrimitive
@androidx.compose.runtime.Composable
internal fun NexaScrollContentPrimitive(
    contentPadding: androidx.compose.foundation.layout.PaddingValues =
        androidx.compose.foundation.layout.PaddingValues(androidx.compose.ui.unit.Dp(0f)),
    content: @androidx.compose.runtime.Composable (androidx.compose.foundation.layout.PaddingValues) -> Unit,
) {
    val inheritedPadding = LocalNexaScrollContentPadding.current
    val direction = androidx.compose.ui.platform.LocalLayoutDirection.current
    val effectivePadding = androidx.compose.foundation.layout.PaddingValues(
        start = inheritedPadding.calculateStartPadding(direction) + contentPadding.calculateStartPadding(direction),
        top = inheritedPadding.calculateTopPadding() + contentPadding.calculateTopPadding(),
        end = inheritedPadding.calculateEndPadding(direction) + contentPadding.calculateEndPadding(direction),
        bottom = inheritedPadding.calculateBottomPadding() + contentPadding.calculateBottomPadding(),
    )
    NexaScrollContentResetPrimitive {
        content(effectivePadding)
    }
}

// nexa-codegen: NexaViewInsetsPrimitive
@androidx.compose.runtime.Composable
internal fun NexaViewInsetsPrimitive(
    paddingTop: androidx.compose.ui.unit.Dp = 0.dp,
    paddingLeading: androidx.compose.ui.unit.Dp = 0.dp,
    paddingBottom: androidx.compose.ui.unit.Dp = 0.dp,
    paddingTrailing: androidx.compose.ui.unit.Dp = 0.dp,
    marginTop: androidx.compose.ui.unit.Dp = 0.dp,
    marginLeading: androidx.compose.ui.unit.Dp = 0.dp,
    marginBottom: androidx.compose.ui.unit.Dp = 0.dp,
    marginTrailing: androidx.compose.ui.unit.Dp = 0.dp,
    scrollContent: Boolean = false,
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    androidx.compose.foundation.layout.Box(
        modifier = androidx.compose.ui.Modifier.padding(
            start = marginLeading,
            top = marginTop,
            end = marginTrailing,
            bottom = marginBottom,
        ),
    ) {
        if (scrollContent) {
            androidx.compose.runtime.CompositionLocalProvider(
                LocalNexaScrollContentPadding provides androidx.compose.foundation.layout.PaddingValues(
                    start = paddingLeading,
                    top = paddingTop,
                    end = paddingTrailing,
                    bottom = paddingBottom,
                ),
                content = content,
            )
        } else {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier.padding(
                    start = paddingLeading,
                    top = paddingTop,
                    end = paddingTrailing,
                    bottom = paddingBottom,
                ),
            ) { content() }
        }
    }
}

// nexa-codegen: NexaSafeAreaInsetPrimitive
@androidx.compose.runtime.Composable
internal fun NexaSafeAreaInsetPrimitive(
    edge: NexaSafeAreaEdge,
    accommodatesEndpoint: Boolean,
    content: @androidx.compose.runtime.Composable () -> Unit,
    attachedContent: @androidx.compose.runtime.Composable () -> Unit,
) {
    val parent = LocalNexaSafeAreaContext.current
    val safeInsets = nexaSafeAreaDynamicInsets()
    val vertical = edge == NexaSafeAreaEdge.Top || edge == NexaSafeAreaEdge.Bottom
    val occupiedBeforeAttachment = parent.occupied.get(edge)
    val attachmentSlot = 0
    val contentSlot = 1

    androidx.compose.ui.layout.SubcomposeLayout(
        modifier = androidx.compose.ui.Modifier.fillMaxSize(),
    ) { constraints ->
        val safe = safeInsets.get(edge)
        val crossSafe = if (vertical) {
            NexaSafeAreaInsets(start = safeInsets.start, end = safeInsets.end)
        } else {
            NexaSafeAreaInsets(top = safeInsets.top, bottom = safeInsets.bottom)
        }
        val attachmentOffset = with(this) {
            (occupiedBeforeAttachment + safe).roundToPx()
        }
        val safeContextForAttachment = parent.copy(
            consumed = parent.consumed.offset(edge, safe) + crossSafe,
            endpoint = NexaSafeAreaInsets(),
        )
        val maxWidth = constraints.maxWidth
        val maxHeight = constraints.maxHeight
        val attachmentConstraints = androidx.compose.ui.unit.Constraints(
            maxWidth = (if (vertical) maxWidth else maxWidth - attachmentOffset).coerceAtLeast(0),
            maxHeight = (if (vertical) maxHeight - attachmentOffset else maxHeight).coerceAtLeast(0),
        )
        val attachment = subcompose(attachmentSlot) {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier.padding(
                    start = crossSafe.start,
                    top = crossSafe.top,
                    end = crossSafe.end,
                    bottom = crossSafe.bottom,
                ),
            ) {
                androidx.compose.runtime.CompositionLocalProvider(
                    LocalNexaSafeAreaContext provides safeContextForAttachment,
                    content = attachedContent,
                )
            }
        }.single().measure(attachmentConstraints)

        val attachmentSize = with(this) {
            (if (vertical) attachment.height else attachment.width).toDp()
        }
        val occupied = safe + attachmentSize
        val next = parent.copy(
            consumed = parent.consumed.offset(edge, safe),
            occupied = parent.occupied.offset(edge, occupied),
            endpoint = parent.endpoint.offset(
                edge,
                if (accommodatesEndpoint) occupied else 0.dp,
            ),
        )
        val width = if (constraints.hasBoundedWidth) maxWidth else maxOf(constraints.minWidth, attachment.width)
        val height = if (constraints.hasBoundedHeight) maxHeight else maxOf(constraints.minHeight, attachment.height)
        val body = subcompose(contentSlot) {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier
                    .fillMaxSize(),
            ) {
                androidx.compose.runtime.CompositionLocalProvider(
                    LocalNexaSafeAreaContext provides next,
                    content = content,
                )
            }
        }.single().measure(androidx.compose.ui.unit.Constraints.fixed(width, height))

        layout(width, height) {
            body.place(0, 0)
            val x = when (edge) {
                NexaSafeAreaEdge.Leading -> attachmentOffset
                NexaSafeAreaEdge.Trailing -> width - attachmentOffset - attachment.width
                else -> (width - attachment.width) / 2
            }
            val y = when (edge) {
                NexaSafeAreaEdge.Top -> attachmentOffset
                NexaSafeAreaEdge.Bottom -> height - attachmentOffset - attachment.height
                else -> (height - attachment.height) / 2
            }
            attachment.placeRelative(x, y)
        }
    }
}

// nexa-codegen: nexaSafeAreaScrollViewportModifier
@androidx.compose.runtime.Composable
internal fun nexaSafeAreaScrollViewportModifier(
    axis: String,
): androidx.compose.ui.Modifier {
    val endpoint = LocalNexaSafeAreaContext.current.endpoint
    val vertical = axis == "Vertical" || axis == "Both"
    val horizontal = axis == "Horizontal" || axis == "Both"
    return androidx.compose.ui.Modifier.padding(
        androidx.compose.foundation.layout.PaddingValues(
            start = if (horizontal) endpoint.start else 0.dp,
            top = if (vertical) endpoint.top else 0.dp,
            end = if (horizontal) endpoint.end else 0.dp,
            bottom = if (vertical) endpoint.bottom else 0.dp,
        ),
    )
}

// nexa-codegen: NexaAdaptiveScrollHeaderPrimitive
private class NexaAdaptiveScrollHeaderState {
    val collapseOffset = androidx.compose.runtime.mutableFloatStateOf(0f)
    val isHidden = androidx.compose.runtime.mutableStateOf(false)
    val expandedHeight = androidx.compose.runtime.mutableIntStateOf(0)
    val hasInteracted = androidx.compose.runtime.mutableStateOf(false)
    var accumulatedMovement = 0f

    fun onVerticalScroll(behavior: String, delta: Float) {
        when (behavior) {
            "Collapse" -> collapseOffset.floatValue =
                (collapseOffset.floatValue - delta).coerceAtLeast(0f)
            "HideOnScroll" -> {
                if (delta == 0f) return
                if (accumulatedMovement * delta < 0f) accumulatedMovement = delta
                else accumulatedMovement += delta
                if (kotlin.math.abs(accumulatedMovement) >= 8f) {
                    // A negative nested-scroll delta means the user is moving
                    // down the content, so the header hides.
                    hasInteracted.value = true
                    isHidden.value = accumulatedMovement < 0f
                    accumulatedMovement = 0f
                }
            }
        }
    }
}

@androidx.compose.runtime.Composable
private fun NexaAdaptiveScrollHeaderContent(
    behavior: String,
    collapsedHeight: androidx.compose.ui.unit.Dp,
    state: NexaAdaptiveScrollHeaderState,
    header: @androidx.compose.runtime.Composable () -> Unit,
) {
    val density = androidx.compose.ui.platform.LocalDensity.current
    val expandedHeight = with(density) { state.expandedHeight.intValue.toDp() }
    val collapseOffset = with(density) { state.collapseOffset.floatValue.toDp() }
    val collapsed = minOf(collapsedHeight, expandedHeight.takeIf { it > 0.dp } ?: collapsedHeight)
    val collapseProgress = (collapseOffset / 120.dp).coerceIn(0f, 1f)
    val collapseHeight = expandedHeight - (expandedHeight - collapsed) * collapseProgress
    val hiddenTarget = if (state.isHidden.value) 0.dp else expandedHeight
    val animatedHiddenHeight = androidx.compose.animation.core.animateDpAsState(
        targetValue = hiddenTarget,
        animationSpec = if (state.hasInteracted.value) {
            androidx.compose.animation.core.tween(durationMillis = 180)
        } else {
            androidx.compose.animation.core.snap()
        },
    ).value
    val desiredHeight = when (behavior) {
        "Collapse" -> collapseHeight
        "HideOnScroll" -> animatedHiddenHeight
        else -> expandedHeight
    }

    androidx.compose.ui.layout.Layout(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .clipToBounds()
            .then(
                if (behavior == "HideOnScroll" && state.isHidden.value) {
                    androidx.compose.ui.Modifier.clearAndSetSemantics { }
                } else {
                    androidx.compose.ui.Modifier
                },
            ),
        content = {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier.onSizeChanged { size ->
                    if (state.expandedHeight.intValue != size.height) {
                        state.expandedHeight.intValue = size.height
                    }
                },
            ) {
                header()
            }
        },
    ) { measurables, constraints ->
        val placeable = measurables.single().measure(constraints.copy(minHeight = 0))
        val desiredLayoutHeight = if (behavior == "Pinned") {
            placeable.height
        } else {
            with(density) { desiredHeight.roundToPx() }.coerceIn(0, constraints.maxHeight)
        }
        val height = desiredLayoutHeight.coerceIn(constraints.minHeight, constraints.maxHeight)
        layout(placeable.width, height) {
            placeable.placeRelative(0, 0)
        }
    }
}

@androidx.compose.runtime.Composable
internal fun NexaAdaptiveScrollHeaderPrimitive(
    behavior: String,
    collapsedHeight: androidx.compose.ui.unit.Dp,
    header: @androidx.compose.runtime.Composable () -> Unit,
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    val state = androidx.compose.runtime.remember { NexaAdaptiveScrollHeaderState() }
    val connection = androidx.compose.runtime.remember(state, behavior) {
        object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {
            override fun onPostScroll(
                consumed: androidx.compose.ui.geometry.Offset,
                available: androidx.compose.ui.geometry.Offset,
                source: androidx.compose.ui.input.nestedscroll.NestedScrollSource,
            ): androidx.compose.ui.geometry.Offset {
                state.onVerticalScroll(behavior, consumed.y)
                return androidx.compose.ui.geometry.Offset.Zero
            }
        }
    }
    val scrollModifier = if (behavior == "Pinned") {
        androidx.compose.ui.Modifier
    } else {
        androidx.compose.ui.Modifier.nestedScroll(connection)
    }
    androidx.compose.foundation.layout.Column(
        modifier = scrollModifier.fillMaxSize(),
    ) {
        NexaAdaptiveScrollHeaderContent(
            behavior = behavior,
            collapsedHeight = collapsedHeight,
            state = state,
            header = header,
        )
        androidx.compose.foundation.layout.Box(
            modifier = androidx.compose.ui.Modifier
                .weight(1f)
                .fillMaxWidth(),
        ) {
            content()
        }
    }
}

// nexa-codegen: NexaAppearancePrimitive
@androidx.compose.runtime.Composable
internal fun NexaAppearancePrimitive(
    mode: String,
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    val systemDark = androidx.compose.foundation.isSystemInDarkTheme()
    val view = androidx.compose.ui.platform.LocalView.current
    val useLightStatusBarIcons = when (mode) {
        "dark" -> false
        "light" -> true
        else -> !systemDark
    }
    val statusBarWindow = androidx.compose.runtime.remember(view) {
        var statusBarContext: android.content.Context = view.context
        while (statusBarContext is android.content.ContextWrapper && statusBarContext !is android.app.Activity) {
            statusBarContext = statusBarContext.baseContext
        }
        (statusBarContext as? android.app.Activity)?.window
    }
    androidx.compose.runtime.DisposableEffect(statusBarWindow, view) {
        val controller = statusBarWindow?.let { window ->
            androidx.core.view.WindowCompat.getInsetsController(window, view)
        }
        val initialLightStatusBar = controller?.isAppearanceLightStatusBars
        onDispose {
            if (controller != null && initialLightStatusBar != null) {
                controller.isAppearanceLightStatusBars = initialLightStatusBar
            }
        }
    }
    androidx.compose.runtime.SideEffect {
        statusBarWindow?.let { window ->
            androidx.core.view.WindowCompat.getInsetsController(window, view)
                .isAppearanceLightStatusBars = useLightStatusBarIcons
        }
    }
    val scheme = androidx.compose.runtime.remember(mode, systemDark) {
        when (mode) {
            "dark" -> __NEXA_DARK_COLOR_SCHEME__
            "light" -> __NEXA_LIGHT_COLOR_SCHEME__
            else -> if (systemDark) __NEXA_DARK_COLOR_SCHEME__ else __NEXA_LIGHT_COLOR_SCHEME__
        }
    }
    androidx.compose.material3.MaterialTheme(
        colorScheme = scheme,
        typography = androidx.compose.material3.MaterialTheme.typography,
        shapes = androidx.compose.material3.MaterialTheme.shapes,
    ) {
        androidx.compose.runtime.CompositionLocalProvider(
            androidx.compose.material3.LocalContentColor provides scheme.onBackground,
        ) {
            content()
        }
    }
}

// nexa-codegen: NexaFastListDividerPrimitive
@androidx.compose.runtime.Composable
internal fun NexaFastListDividerPrimitive() {
    NexaSystemDividerPrimitive()
}

// nexa-codegen: LocalNexaLayoutOverflowAlignment
// Fixed-size children retain their own shape when a parent crops overflow.
internal val LocalNexaLayoutOverflowAlignment = androidx.compose.runtime.staticCompositionLocalOf<androidx.compose.ui.Alignment.Vertical> { androidx.compose.ui.Alignment.Top }

// nexa-codegen: LocalNexaTextAlignment
internal val LocalNexaTextAlignment = androidx.compose.runtime.staticCompositionLocalOf<androidx.compose.ui.text.style.TextAlign?> { null }

// nexa-codegen: NexaGlyphShadow
internal data class NexaGlyphShadow(
    val color: androidx.compose.ui.graphics.Color,
    val radius: androidx.compose.ui.unit.Dp,
    val x: androidx.compose.ui.unit.Dp,
    val y: androidx.compose.ui.unit.Dp,
)

// nexa-codegen: NexaTextPrimitive
@androidx.compose.runtime.Composable
internal fun NexaTextPrimitive(
    text: String,
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    color: androidx.compose.ui.graphics.Color = androidx.compose.ui.graphics.Color.Unspecified,
    fontSize: androidx.compose.ui.unit.TextUnit = __NEXA_DEFAULT_BODY_FONT_SIZE__.sp,
    fontWeight: androidx.compose.ui.text.font.FontWeight? = androidx.compose.ui.text.font.FontWeight.Normal,
    fontFamily: androidx.compose.ui.text.font.FontFamily? = null,
    textAlign: androidx.compose.ui.text.style.TextAlign? = null,
    maxLines: Int = Int.MAX_VALUE,
    lineHeight: androidx.compose.ui.unit.TextUnit = fontSize * __NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__f,
    letterSpacing: androidx.compose.ui.unit.TextUnit = 0.sp,
    strikethrough: Boolean = false,
    italic: Boolean = false,
    underline: Boolean = false,
    softWrap: Boolean = true,
    selectable: Boolean = false,
    textShadow: NexaGlyphShadow? = null,
) {
    val resolvedTextShadow = textShadow?.let { shadow ->
        with(androidx.compose.ui.platform.LocalDensity.current) {
            androidx.compose.ui.graphics.Shadow(
                color = shadow.color,
                offset = androidx.compose.ui.geometry.Offset(shadow.x.toPx(), shadow.y.toPx()),
                blurRadius = shadow.radius.toPx(),
            )
        }
    }
    val content: @androidx.compose.runtime.Composable () -> Unit = {
        androidx.compose.material3.Text(
            text = text,
            modifier = modifier,
            color = color,
            fontSize = fontSize,
            fontWeight = fontWeight,
            fontFamily = fontFamily,
            textAlign = textAlign ?: LocalNexaTextAlignment.current,
            maxLines = maxLines,
            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
            lineHeight = lineHeight,
            letterSpacing = letterSpacing,
            fontStyle = if (italic) androidx.compose.ui.text.font.FontStyle.Italic else null,
            textDecoration = when {
                underline && strikethrough -> androidx.compose.ui.text.style.TextDecoration.Underline + androidx.compose.ui.text.style.TextDecoration.LineThrough
                underline -> androidx.compose.ui.text.style.TextDecoration.Underline
                strikethrough -> androidx.compose.ui.text.style.TextDecoration.LineThrough
                else -> null
            },
            style = androidx.compose.ui.text.TextStyle(shadow = resolvedTextShadow),
            softWrap = softWrap,
        )
    }
    if (selectable) androidx.compose.foundation.text.selection.SelectionContainer { content() } else content()
}

// nexa-codegen: NexaRefreshControlPrimitive
@androidx.compose.runtime.Composable
internal fun NexaRefreshControlPrimitive(
    isRefreshing: Boolean,
    scrollContent: Boolean,
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    onRefresh: () -> Unit,
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    androidx.compose.material3.pulltorefresh.PullToRefreshBox(
        isRefreshing = isRefreshing,
        onRefresh = onRefresh,
        modifier = modifier.fillMaxSize(),
    ) {
        if (scrollContent) {
            NexaScrollContentPrimitive { contentPadding ->
                androidx.compose.foundation.layout.Column(
                    androidx.compose.ui.Modifier.fillMaxSize().verticalScroll(
                        androidx.compose.foundation.rememberScrollState(),
                    ).padding(contentPadding),
                ) {
                    content()
                }
            }
        } else {
            content()
        }
    }
}

// nexa-codegen: NexaButtonPrimitive
internal val LocalNexaFastListSwipeClose =
    androidx.compose.runtime.staticCompositionLocalOf<(() -> Unit)?> { null }

@androidx.compose.runtime.Composable
internal fun NexaButtonPrimitive(
    label: String,
    icon: NexaIconSpec?,
    style: String?,
    size: String?,
    shape: androidx.compose.ui.graphics.Shape?,
    tint: androidx.compose.ui.graphics.Color?,
    loading: Boolean,
    disabled: Boolean,
    iconOnlyCircle: Boolean,
    fullWidth: Boolean,
    accessibilityLabel: String? = null,
    onClick: () -> Unit,
) {
    val inToolbar = LocalNexaInToolbar.current
    val useNativeActionStyle = style == null && LocalNexaDialogActionButtons.current
    val resolvedStyle = when {
        useNativeActionStyle -> "Plain"
        style != null -> style
        inToolbar -> "Borderless"
        else -> "BorderedProminent"
    }
    val toolbarTextAction = inToolbar && (resolvedStyle == "Plain" || resolvedStyle == "Borderless")
    val minHeight = when {
        size == "Large" -> androidx.compose.ui.unit.Dp(__NEXA_BUTTON_LARGE_MIN_HEIGHT__.toFloat())
        toolbarTextAction -> androidx.compose.ui.unit.Dp(40f)
        else -> androidx.compose.ui.unit.Dp(__NEXA_BUTTON_MIN_TAP_TARGET__.toFloat())
    }
    val modifier = when {
        fullWidth -> androidx.compose.ui.Modifier.fillMaxWidth().defaultMinSize(minWidth = androidx.compose.ui.unit.Dp(__NEXA_BUTTON_MIN_WIDTH__.toFloat()), minHeight = minHeight)
        iconOnlyCircle -> androidx.compose.ui.Modifier.size(minHeight)
        toolbarTextAction -> androidx.compose.ui.Modifier.defaultMinSize(minWidth = androidx.compose.ui.unit.Dp(32f), minHeight = minHeight)
        else -> androidx.compose.ui.Modifier.defaultMinSize(minWidth = androidx.compose.ui.unit.Dp(__NEXA_BUTTON_MIN_WIDTH__.toFloat()), minHeight = minHeight)
    }
    val resolvedShape = shape ?: androidx.compose.foundation.shape.RoundedCornerShape(percent = 50)
    val accessibleModifier = if (accessibilityLabel == null) modifier else modifier.semantics(mergeDescendants = true) {
        contentDescription = accessibilityLabel
    }
    val contentPadding = when {
        iconOnlyCircle -> androidx.compose.foundation.layout.PaddingValues(androidx.compose.ui.unit.Dp(0f))
        toolbarTextAction && label.isNotEmpty() -> androidx.compose.foundation.layout.PaddingValues(horizontal = androidx.compose.ui.unit.Dp(6f), vertical = androidx.compose.ui.unit.Dp(4f))
        toolbarTextAction -> androidx.compose.foundation.layout.PaddingValues(horizontal = androidx.compose.ui.unit.Dp(4f), vertical = androidx.compose.ui.unit.Dp(4f))
        resolvedStyle == "Plain" || resolvedStyle == "Borderless" -> androidx.compose.foundation.layout.PaddingValues(androidx.compose.ui.unit.Dp(0f))
        size == "Small" -> androidx.compose.foundation.layout.PaddingValues(horizontal = androidx.compose.ui.unit.Dp(__NEXA_BUTTON_SMALL_HORIZONTAL_PADDING__.toFloat()), vertical = androidx.compose.ui.unit.Dp(__NEXA_BUTTON_SMALL_VERTICAL_PADDING__.toFloat()))
        size == "Large" -> androidx.compose.foundation.layout.PaddingValues(horizontal = androidx.compose.ui.unit.Dp(__NEXA_BUTTON_LARGE_HORIZONTAL_PADDING__.toFloat()), vertical = androidx.compose.ui.unit.Dp(__NEXA_BUTTON_LARGE_VERTICAL_PADDING__.toFloat()))
        icon != null && label.isNotEmpty() -> androidx.compose.foundation.layout.PaddingValues(horizontal = __NEXA_BUTTON_LABELED_ICON_HORIZONTAL_PADDING__.dp, vertical = __NEXA_BUTTON_DEFAULT_VERTICAL_PADDING__.dp)
        else -> androidx.compose.foundation.layout.PaddingValues(horizontal = androidx.compose.ui.unit.Dp(__NEXA_BUTTON_DEFAULT_HORIZONTAL_PADDING__.toFloat()), vertical = androidx.compose.ui.unit.Dp(__NEXA_BUTTON_DEFAULT_VERTICAL_PADDING__.toFloat()))
    }
    val enabled = !loading && !disabled
    val closeSwipe = LocalNexaFastListSwipeClose.current
    val onClickAndCloseSwipe: () -> Unit = {
        closeSwipe?.invoke()
        onClick()
    }
    val plainButtonStyle = resolvedStyle == "Plain" || resolvedStyle == "Borderless"
    val defaultPlainContentColor = when {
        inToolbar -> androidx.compose.material3.LocalContentColor.current
        resolvedStyle == "Borderless" -> androidx.compose.material3.MaterialTheme.colorScheme.primary
        else -> androidx.compose.material3.MaterialTheme.colorScheme.onSurface
    }
    val plainContentColor = when {
        !plainButtonStyle -> androidx.compose.ui.graphics.Color.Unspecified
        enabled -> tint ?: defaultPlainContentColor
        else -> (tint ?: defaultPlainContentColor).copy(alpha = 0.38f)
    }
    val buttonContents: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {
        if (loading) {
            androidx.compose.material3.CircularProgressIndicator(
                modifier = androidx.compose.ui.Modifier.size(androidx.compose.ui.unit.Dp(__NEXA_BUTTON_LOADING_INDICATOR_SIZE__.toFloat())),
                color = if (plainButtonStyle) {
                    (tint ?: if (inToolbar) {
                        androidx.compose.material3.LocalContentColor.current
                    } else {
                        androidx.compose.material3.MaterialTheme.colorScheme.primary
                    }).copy(alpha = 0.38f)
                } else {
                    androidx.compose.material3.MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
                },
            )
        } else {
            if (icon != null) {
                NexaIconContent(icon = icon, description = "", size = __NEXA_DEFAULT_BODY_FONT_SIZE__.dp, fitSymbolToSlot = true)
            }
            if (icon != null && label.isNotEmpty()) {
                androidx.compose.foundation.layout.Spacer(androidx.compose.ui.Modifier.width(androidx.compose.ui.unit.Dp(__NEXA_ICON_LABEL_SPACING__.toFloat())))
            }
            NexaTextPrimitive(
                text = label,
                color = plainContentColor,
                fontSize = if (toolbarTextAction) 16.sp else __NEXA_DEFAULT_BODY_FONT_SIZE__.sp,
                fontWeight = if (toolbarTextAction) androidx.compose.ui.text.font.FontWeight.Medium else androidx.compose.ui.text.font.FontWeight.Normal,
                maxLines = 1,
                lineHeight = __NEXA_DEFAULT_BODY_FONT_SIZE__.sp * __NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__f,
                letterSpacing = 0.sp,
                softWrap = false,
            )
        }
    }
    when (resolvedStyle) {
        "Plain", "Borderless" -> androidx.compose.material3.TextButton(
            modifier = accessibleModifier,
            onClick = onClickAndCloseSwipe,
            enabled = enabled,
            shape = resolvedShape,
            colors = androidx.compose.material3.ButtonDefaults.textButtonColors(
                containerColor = androidx.compose.ui.graphics.Color.Transparent,
                contentColor = tint ?: if (inToolbar) {
                    androidx.compose.material3.LocalContentColor.current
                } else {
                    androidx.compose.ui.graphics.Color.Unspecified
                },
                disabledContainerColor = androidx.compose.ui.graphics.Color.Transparent,
            ),
            contentPadding = contentPadding,
            content = buttonContents,
        )
        "Bordered" -> {
            val defaultTint = if (androidx.compose.material3.MaterialTheme.colorScheme.background == androidx.compose.ui.graphics.Color.Black) {
                androidx.compose.ui.graphics.Color(__NEXA_DARK_ACCENT_ARGB__)
            } else {
                androidx.compose.ui.graphics.Color(__NEXA_DEFAULT_ACCENT_ARGB__)
            }
            val outlinedTint = tint ?: defaultTint
            androidx.compose.material3.FilledTonalButton(
                modifier = accessibleModifier,
                onClick = onClickAndCloseSwipe,
                enabled = enabled,
                shape = resolvedShape,
                colors = androidx.compose.material3.ButtonDefaults.outlinedButtonColors(contentColor = outlinedTint, disabledContentColor = outlinedTint.copy(alpha = 0.38f)),
                border = androidx.compose.foundation.BorderStroke(androidx.compose.ui.unit.Dp(1f), outlinedTint.copy(alpha = if (enabled) 1f else 0.12f)),
                contentPadding = contentPadding,
                content = buttonContents,
            )
        }
        else -> androidx.compose.material3.Button(
            modifier = accessibleModifier,
            onClick = onClickAndCloseSwipe,
            enabled = enabled,
            shape = resolvedShape,
            colors = androidx.compose.material3.ButtonDefaults.buttonColors(containerColor = tint ?: androidx.compose.ui.graphics.Color.Unspecified),
            contentPadding = contentPadding,
            content = buttonContents,
        )
    }
}

// nexa-codegen: NexaStatusBarBackgroundPrimitive
@androidx.compose.runtime.Composable
internal fun NexaStatusBarBackgroundPrimitive(
    statusBarBackground: androidx.compose.ui.graphics.Color?,
    navigationBarBackground: androidx.compose.ui.graphics.Color?,
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    androidx.compose.foundation.layout.Box(
        modifier = androidx.compose.ui.Modifier.fillMaxSize(),
    ) {
        content()
        statusBarBackground?.let { background ->
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier
                    .align(androidx.compose.ui.Alignment.TopCenter)
                    .fillMaxWidth()
                    .windowInsetsTopHeight(androidx.compose.foundation.layout.WindowInsets.statusBars)
                    .background(background),
            )
        }
        navigationBarBackground?.let { background ->
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier
                    .align(androidx.compose.ui.Alignment.BottomCenter)
                    .fillMaxWidth()
                    .windowInsetsBottomHeight(androidx.compose.foundation.layout.WindowInsets.navigationBars)
                    .background(background),
            )
        }
    }
}

@androidx.compose.runtime.Composable
private fun nexaBottomSheetBackgroundColor(
    backgroundColor: androidx.compose.ui.graphics.Color?,
): androidx.compose.ui.graphics.Color = backgroundColor
    ?: if (androidx.compose.foundation.isSystemInDarkTheme()) {
        androidx.compose.ui.graphics.Color(0xFF1C1C1E)
    } else {
        androidx.compose.ui.graphics.Color.White
    }

@androidx.compose.runtime.Composable
@OptIn(
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
)
private fun nexaBottomSheetShape(
    cornerRadius: androidx.compose.ui.unit.Dp?,
): androidx.compose.ui.graphics.Shape = cornerRadius?.let {
    androidx.compose.runtime.remember(it) {
        androidx.compose.foundation.shape.RoundedCornerShape(topStart = it, topEnd = it)
    }
} ?: androidx.compose.material3.BottomSheetDefaults.ExpandedShape

// nexa-codegen: NexaBottomSheetContentPrimitive
@androidx.compose.runtime.Composable
private fun NexaBottomSheetContentPrimitive(
    modifier: androidx.compose.ui.Modifier,
    contentPadding: androidx.compose.ui.unit.Dp,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    // Column's shared defaults center children horizontally and start them at
    // the top of the available sheet body, just like Nexa layout elsewhere.
    NexaColumnPrimitive(
        modifier = modifier.fillMaxWidth().padding(contentPadding),
        content = content,
    )
}

private fun androidx.compose.ui.Modifier.nexaBottomSheetDragHandleModifier(): androidx.compose.ui.Modifier =
    layout { measurable, constraints ->
        val placeable = measurable.measure(constraints)
        // Material 3's native DragHandle adds 22dp above and below its 4dp
        // pill. SwiftUI overlays its handle on the sheet content, so keeping
        // that Android spacer pushes the first child much farther down. Keep
        // the native pill and semantics. Its 4dp height is shorter than the
        // SwiftUI handle's visible 5pt height, so align the lower edge with
        // SwiftUI by placing the pill 5.5dp from the sheet top. Nexa's shared
        // contentPadding continues to define the content position.
        val materialTopInset = androidx.compose.ui.unit.Dp(22f).roundToPx()
        val indicatorTop = androidx.compose.ui.unit.Dp(5.5f).roundToPx()
        layout(placeable.width, 0) {
            placeable.placeRelative(0, indicatorTop - materialTopInset)
        }
    }

// nexa-codegen: NexaBottomSheetPrimitive
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
internal fun nexaNativeModalSheetDetentValues(
    detents: List<Float>,
): List<androidx.compose.material3.SheetValue> = detents.mapNotNull { detent ->
    when (detent) {
        0.5f -> androidx.compose.material3.SheetValue.PartiallyExpanded
        1f -> androidx.compose.material3.SheetValue.Expanded
        else -> null
    }
}

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
internal fun nexaNativeModalSheetEnabledValues(
    contentSized: Boolean,
    detents: List<Float>,
): Set<androidx.compose.material3.SheetValue> {
    val nativeValues = if (contentSized) {
        emptyList()
    } else {
        nexaNativeModalSheetDetentValues(detents)
    }
    // Material 3 requires Expanded in every SheetState, even when Nexa does
    // not expose a full-height detent. confirmValueChange below keeps it
    // unavailable to users unless that detent was declared.
    return setOf(
        androidx.compose.material3.SheetValue.Hidden,
        androidx.compose.material3.SheetValue.Expanded,
    ) + nativeValues
}

internal fun nexaNativeModalSheetAllowsExpansion(
    contentSized: Boolean,
    detents: List<Float>,
): Boolean = contentSized || 1f in detents

internal fun nexaNativeModalSheetGesturesEnabled(
    contentSized: Boolean,
    detents: List<Float>,
): Boolean = nexaNativeModalSheetAllowsExpansion(contentSized, detents)

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
internal fun nexaNativeModalSheetAllowsValueChange(
    value: androidx.compose.material3.SheetValue,
    allowsDismissal: Boolean,
    isPresented: Boolean,
    allowsExpansion: Boolean,
): Boolean = when (value) {
    androidx.compose.material3.SheetValue.Hidden -> allowsDismissal || !isPresented
    androidx.compose.material3.SheetValue.Expanded -> allowsExpansion
    else -> true
}

@androidx.compose.runtime.Composable
@OptIn(
    androidx.compose.foundation.ExperimentalFoundationApi::class,
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
    androidx.compose.foundation.layout.ExperimentalLayoutApi::class,
)
internal fun NexaBottomSheetPrimitive(
    componentRef: NexaBottomSheetRef? = null,
    externalPresented: Boolean? = null,
    onExternalPresentedChange: ((Boolean) -> Unit)? = null,
    contentSized: Boolean,
    contentPadding: androidx.compose.ui.unit.Dp,
    cornerRadius: androidx.compose.ui.unit.Dp?,
    detents: List<Float>,
    initialDetent: Float,
    showDragIndicator: Boolean,
    allowsDismissal: Boolean,
    allowsBackgroundInteraction: Boolean,
    shouldDismissOnBackPress: Boolean,
    backgroundColor: androidx.compose.ui.graphics.Color?,
    scrimColor: androidx.compose.ui.graphics.Color?,
    onDismiss: () -> Unit,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    val isPresented = androidx.compose.runtime.remember {
        androidx.compose.runtime.mutableStateOf(false)
    }
    val effectivePresented = externalPresented ?: isPresented.value
    val setPresented: (Boolean) -> Unit = { next ->
        if (onExternalPresentedChange != null) {
            onExternalPresentedChange(next)
        } else {
            isPresented.value = next
        }
    }
    val onDismissRequest = { setPresented(false) }
    androidx.compose.runtime.DisposableEffect(componentRef) {
        if (componentRef != null) {
            val generation = componentRef.attach(
                present = { setPresented(true) },
                dismiss = { setPresented(false) },
            )
            onDispose { componentRef.detach(generation) }
        } else {
            onDispose {}
        }
    }
    val wasPresented = androidx.compose.runtime.remember {
        androidx.compose.runtime.mutableStateOf(effectivePresented)
    }
    val retainedInComposition = androidx.compose.runtime.remember {
        androidx.compose.runtime.mutableStateOf(effectivePresented)
    }
    val currentOnDismiss by androidx.compose.runtime.rememberUpdatedState(onDismiss)
    val currentIsPresented by androidx.compose.runtime.rememberUpdatedState(effectivePresented)
    androidx.compose.runtime.LaunchedEffect(effectivePresented) {
        if (effectivePresented) {
            wasPresented.value = true
            retainedInComposition.value = true
        }
    }
    val onExitAnimationFinished = {
        if (!currentIsPresented && wasPresented.value) {
            wasPresented.value = false
            retainedInComposition.value = false
            currentOnDismiss()
        }
    }
    if (!retainedInComposition.value) return

    if (allowsBackgroundInteraction) {
        NexaNonModalBottomSheetPrimitive(
            isPresented = effectivePresented,
            contentSized = contentSized,
            contentPadding = contentPadding,
            cornerRadius = cornerRadius,
            detents = detents,
            initialDetent = initialDetent,
            showDragIndicator = showDragIndicator,
            allowsDismissal = allowsDismissal,
            shouldDismissOnBackPress = shouldDismissOnBackPress,
            backgroundColor = backgroundColor,
            onDismissRequest = onDismissRequest,
            onExitAnimationFinished = onExitAnimationFinished,
            content = content,
        )
        return
    }

    val nativeValues = nexaNativeModalSheetDetentValues(detents)
    if (contentSized || nativeValues.size == detents.size) {
        val enabledValues = nexaNativeModalSheetEnabledValues(contentSized, detents)
        val nativeInitialDetent = if (contentSized || initialDetent == 1f) {
            androidx.compose.material3.SheetValue.Expanded
        } else {
            androidx.compose.material3.SheetValue.PartiallyExpanded
        }
        val dismissalEnabled by androidx.compose.runtime.rememberUpdatedState(allowsDismissal)
        val presentationRequested by androidx.compose.runtime.rememberUpdatedState(effectivePresented)
        val sheetGesturesEnabled = nexaNativeModalSheetGesturesEnabled(contentSized, detents)
        val expansionEnabled by androidx.compose.runtime.rememberUpdatedState(
            sheetGesturesEnabled,
        )
        val sheetState = androidx.compose.material3.rememberBottomSheetState(
            initialValue = androidx.compose.material3.SheetValue.Hidden,
            enabledValues = enabledValues,
            confirmValueChange = { value ->
                nexaNativeModalSheetAllowsValueChange(
                    value = value,
                    allowsDismissal = dismissalEnabled,
                    isPresented = presentationRequested,
                    allowsExpansion = expansionEnabled,
                )
            },
        )
        androidx.compose.runtime.LaunchedEffect(effectivePresented, sheetState) {
            if (!effectivePresented) {
                sheetState.hide()
                if (!sheetState.isVisible) onExitAnimationFinished()
            }
        }
        androidx.compose.runtime.LaunchedEffect(sheetState, nativeInitialDetent, sheetState.currentValue) {
            if (
                nativeInitialDetent == androidx.compose.material3.SheetValue.Expanded &&
                androidx.compose.material3.SheetValue.PartiallyExpanded in enabledValues &&
                sheetState.currentValue != androidx.compose.material3.SheetValue.Hidden
            ) {
                sheetState.expand()
            }
        }
        val imeBottom = androidx.compose.foundation.layout.WindowInsets.ime
            .getBottom(androidx.compose.ui.platform.LocalDensity.current)
        val expanded = sheetState.currentValue == androidx.compose.material3.SheetValue.Expanded ||
            sheetState.targetValue == androidx.compose.material3.SheetValue.Expanded
        val keyboardOffset by androidx.compose.animation.core.animateIntAsState(
            targetValue = if (expanded) 0 else imeBottom,
            animationSpec = androidx.compose.animation.core.tween(
                durationMillis = 180,
                easing = androidx.compose.animation.core.FastOutSlowInEasing,
            ),
            label = "NexaBottomSheetKeyboardOffset",
        )
        androidx.compose.material3.ModalBottomSheet(
            modifier = androidx.compose.ui.Modifier.offset {
                androidx.compose.ui.unit.IntOffset(0, -keyboardOffset)
            },
            onDismissRequest = onDismissRequest,
            sheetState = sheetState,
            containerColor = nexaBottomSheetBackgroundColor(backgroundColor),
            shape = nexaBottomSheetShape(cornerRadius),
            scrimColor = scrimColor ?: androidx.compose.material3.BottomSheetDefaults.ScrimColor,
            dragHandle = if (showDragIndicator) {
                {
                    if (sheetGesturesEnabled) {
                        androidx.compose.material3.BottomSheetDefaults.DragHandle(
                            modifier = androidx.compose.ui.Modifier.nexaBottomSheetDragHandleModifier(),
                        )
                    }
                }
            } else {
                null
            },
            sheetGesturesEnabled = sheetGesturesEnabled,
            properties = androidx.compose.material3.ModalBottomSheetProperties(
                shouldDismissOnBackPress = allowsDismissal && shouldDismissOnBackPress,
                shouldDismissOnClickOutside = allowsDismissal,
            ),
        ) {
            androidx.compose.foundation.layout.Column(
                modifier = if (contentSized) {
                    androidx.compose.ui.Modifier.fillMaxWidth()
                } else {
                    androidx.compose.ui.Modifier.fillMaxWidth().fillMaxHeight()
                },
            ) {
                NexaBottomSheetContentPrimitive(
                    modifier = if (contentSized) {
                        androidx.compose.ui.Modifier.fillMaxWidth()
                    } else {
                        androidx.compose.ui.Modifier.fillMaxWidth().weight(1f)
                    },
                    contentPadding = contentPadding,
                    content = content,
                )
            }
        }
        return
    }

    NexaCustomBottomSheetPrimitive(
        isPresented = effectivePresented,
        cornerRadius = cornerRadius,
        contentPadding = contentPadding,
        detents = detents,
        initialDetent = initialDetent,
        showDragIndicator = showDragIndicator,
        allowsDismissal = allowsDismissal,
        shouldDismissOnBackPress = shouldDismissOnBackPress,
        backgroundColor = backgroundColor,
        scrimColor = scrimColor,
        onDismissRequest = onDismissRequest,
        onExitAnimationFinished = onExitAnimationFinished,
        content = content,
    )
}

@androidx.compose.runtime.Composable
@OptIn(
    androidx.compose.foundation.ExperimentalFoundationApi::class,
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
)
private fun NexaNonModalBottomSheetPrimitive(
    isPresented: Boolean,
    contentSized: Boolean,
    contentPadding: androidx.compose.ui.unit.Dp,
    cornerRadius: androidx.compose.ui.unit.Dp?,
    detents: List<Float>,
    initialDetent: Float,
    showDragIndicator: Boolean,
    allowsDismissal: Boolean,
    shouldDismissOnBackPress: Boolean,
    backgroundColor: androidx.compose.ui.graphics.Color?,
    onDismissRequest: () -> Unit,
    onExitAnimationFinished: () -> Unit,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    val resolvedBackgroundColor = nexaBottomSheetBackgroundColor(backgroundColor)
    val currentOnDismissRequest by androidx.compose.runtime.rememberUpdatedState(onDismissRequest)
    val sortedDetents = androidx.compose.runtime.remember(detents) {
        detents.distinct().sorted()
    }
    val measuredContentHeightPx = androidx.compose.runtime.remember {
        androidx.compose.runtime.mutableIntStateOf(0)
    }
    val configuration = androidx.compose.ui.platform.LocalConfiguration.current
    val density = androidx.compose.ui.platform.LocalDensity.current
    val availableHeight = configuration.screenHeightDp.dp
    val availableWidth = configuration.screenWidthDp.dp
    val availableHeightPx = with(density) { availableHeight.toPx() }.coerceAtLeast(1f)
    val contentDetent = if (contentSized) {
        (measuredContentHeightPx.intValue / availableHeightPx).coerceIn(0f, 1f)
    } else {
        0f
    }
    val effectiveDetents = if (contentSized) listOf(contentDetent) else sortedDetents
    val minDetent = effectiveDetents.firstOrNull() ?: 0.5f
    val maxDetent = effectiveDetents.lastOrNull() ?: 1f
    val dismissOnBack = allowsDismissal && shouldDismissOnBackPress
    val initialHeight = (if (contentSized) contentDetent else initialDetent).coerceIn(
        if (allowsDismissal) 0f else minDetent,
        maxDetent,
    )
    val sheetHeight = androidx.compose.runtime.remember(
        sortedDetents,
        initialDetent,
        allowsDismissal,
    ) {
        androidx.compose.animation.core.Animatable(0f)
    }
    val coroutineScope = androidx.compose.runtime.rememberCoroutineScope()
    val currentOnExitAnimationFinished by androidx.compose.runtime.rememberUpdatedState(
        onExitAnimationFinished,
    )
    androidx.compose.runtime.LaunchedEffect(isPresented, sheetHeight, contentDetent) {
        if (isPresented) {
            val target = initialHeight.coerceIn(
                if (allowsDismissal) 0f else minDetent,
                maxDetent,
            )
            sheetHeight.animateTo(
                target,
                androidx.compose.animation.core.spring(),
            )
        } else {
            sheetHeight.animateTo(0f, androidx.compose.animation.core.spring())
            currentOnExitAnimationFinished()
        }
    }

    // A non-focusable Popup owns only the sheet's visible bounds. The rest of
    // the activity window remains interactive and has no dim or click barrier.
    androidx.activity.compose.BackHandler(enabled = true) {
        if (dismissOnBack) currentOnDismissRequest()
    }
    androidx.compose.ui.window.Popup(
        popupPositionProvider = androidx.compose.runtime.remember {
            object : androidx.compose.ui.window.PopupPositionProvider {
                override fun calculatePosition(
                    anchorBounds: androidx.compose.ui.unit.IntRect,
                    windowSize: androidx.compose.ui.unit.IntSize,
                    layoutDirection: androidx.compose.ui.unit.LayoutDirection,
                    popupContentSize: androidx.compose.ui.unit.IntSize,
                ): androidx.compose.ui.unit.IntOffset = androidx.compose.ui.unit.IntOffset(
                    x = (windowSize.width - popupContentSize.width) / 2,
                    y = windowSize.height - popupContentSize.height,
                )
            }
        },
        onDismissRequest = {},
        properties = androidx.compose.ui.window.PopupProperties(
            focusable = false,
            dismissOnBackPress = false,
            dismissOnClickOutside = false,
            clippingEnabled = false,
        ),
    ) {
        androidx.compose.material3.Surface(
            modifier = androidx.compose.ui.Modifier
                .width(availableWidth)
                .then(
                    if (contentSized) {
                        androidx.compose.ui.Modifier.heightIn(max = availableHeight)
                    } else {
                        androidx.compose.ui.Modifier.height(availableHeight * sheetHeight.value)
                    },
                )
                .onSizeChanged { size ->
                    if (contentSized && measuredContentHeightPx.intValue != size.height) {
                        measuredContentHeightPx.intValue = size.height
                    }
                }
                .offset {
                    val presentationProgress = if (contentSized && maxDetent > 0f) {
                        sheetHeight.value / maxDetent
                    } else {
                        sheetHeight.value
                    }
                    androidx.compose.ui.unit.IntOffset(
                        0,
                        if (contentSized) {
                            (measuredContentHeightPx.intValue * (1f - presentationProgress)).toInt()
                        } else {
                            0
                        },
                    )
                }
                .pointerInput(sheetHeight, effectiveDetents, availableHeightPx, allowsDismissal) {
                    detectVerticalDragGestures(
                        onVerticalDrag = { _, dragAmount ->
                            coroutineScope.launch {
                                val floor = if (allowsDismissal) 0f else minDetent
                                sheetHeight.snapTo(
                                    (sheetHeight.value - dragAmount / availableHeightPx)
                                        .coerceIn(floor, maxDetent),
                                )
                            }
                        },
                        onDragEnd = {
                            coroutineScope.launch {
                                val anchors = if (allowsDismissal) {
                                    listOf(0f) + effectiveDetents
                                } else {
                                    effectiveDetents
                                }
                                val target = anchors.minByOrNull {
                                    kotlin.math.abs(it - sheetHeight.value)
                                } ?: minDetent
                                if (target == 0f) {
                                    currentOnDismissRequest()
                                } else {
                                    sheetHeight.animateTo(
                                        target,
                                        androidx.compose.animation.core.spring(),
                                    )
                                }
                            }
                        },
                        onDragCancel = {
                            coroutineScope.launch {
                                val target = effectiveDetents.minByOrNull {
                                    kotlin.math.abs(it - sheetHeight.value)
                                } ?: minDetent
                                sheetHeight.animateTo(
                                    target,
                                    androidx.compose.animation.core.spring(),
                                )
                            }
                        },
                    )
                },
            shape = nexaBottomSheetShape(cornerRadius),
            color = resolvedBackgroundColor,
            contentColor = androidx.compose.material3.contentColorFor(
                resolvedBackgroundColor,
            ),
            tonalElevation = 0.dp,
        ) {
            androidx.compose.foundation.layout.Column(
                modifier = if (contentSized) {
                    androidx.compose.ui.Modifier.fillMaxWidth()
                } else {
                    androidx.compose.ui.Modifier.fillMaxSize()
                },
            ) {
                if (showDragIndicator) {
                    androidx.compose.material3.BottomSheetDefaults.DragHandle(
                        modifier = androidx.compose.ui.Modifier
                            .align(androidx.compose.ui.Alignment.CenterHorizontally)
                            .nexaBottomSheetDragHandleModifier(),
                    )
                }
                NexaBottomSheetContentPrimitive(
                    modifier = if (contentSized) {
                        androidx.compose.ui.Modifier.fillMaxWidth()
                    } else {
                        androidx.compose.ui.Modifier.fillMaxWidth().weight(1f)
                    },
                    contentPadding = contentPadding,
                    content = content,
                )
            }
        }
    }
}

@androidx.compose.runtime.Composable
@OptIn(
    androidx.compose.foundation.ExperimentalFoundationApi::class,
    androidx.compose.material3.ExperimentalMaterial3Api::class,
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
)
private fun NexaCustomBottomSheetPrimitive(
    isPresented: Boolean,
    contentPadding: androidx.compose.ui.unit.Dp,
    cornerRadius: androidx.compose.ui.unit.Dp?,
    detents: List<Float>,
    initialDetent: Float,
    showDragIndicator: Boolean,
    allowsDismissal: Boolean,
    shouldDismissOnBackPress: Boolean,
    backgroundColor: androidx.compose.ui.graphics.Color?,
    scrimColor: androidx.compose.ui.graphics.Color?,
    onDismissRequest: () -> Unit,
    onExitAnimationFinished: () -> Unit,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    val resolvedBackgroundColor = nexaBottomSheetBackgroundColor(backgroundColor)
    val currentOnDismissRequest by androidx.compose.runtime.rememberUpdatedState(onDismissRequest)
    val maxDetent = detents.last()
    val sheetState = androidx.compose.runtime.remember(detents, initialDetent, allowsDismissal) {
        androidx.compose.foundation.gestures.AnchoredDraggableState(
            // Start at the hidden anchor. The presentation effect below animates
            // to the configured detent after the Dialog has measured its anchors.
            initialValue = 0f,
        )
    }
    val coroutineScope = androidx.compose.runtime.rememberCoroutineScope()
    val currentOnExitAnimationFinished by androidx.compose.runtime.rememberUpdatedState(
        onExitAnimationFinished,
    )
    androidx.compose.runtime.LaunchedEffect(isPresented, sheetState) {
        if (!isPresented) {
            sheetState.animateTo(0f)
            currentOnExitAnimationFinished()
        } else {
            sheetState.animateTo(initialDetent)
        }
    }
    val lastReportedSheetValue = androidx.compose.runtime.remember(sheetState) {
        androidx.compose.runtime.mutableFloatStateOf(sheetState.currentValue)
    }
    androidx.compose.runtime.LaunchedEffect(sheetState.currentValue) {
        val currentValue = sheetState.currentValue
        if (currentValue == lastReportedSheetValue.floatValue) return@LaunchedEffect
        lastReportedSheetValue.floatValue = currentValue
        if (currentValue == 0f) {
            currentOnDismissRequest()
        }
    }

    androidx.compose.ui.window.Dialog(
        onDismissRequest = {
            if (allowsDismissal) {
                coroutineScope.launch { sheetState.animateTo(0f) }
            }
        },
        properties = androidx.compose.ui.window.DialogProperties(
            dismissOnBackPress = allowsDismissal && shouldDismissOnBackPress,
            dismissOnClickOutside = false,
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
        ),
    ) {
        val dialogView = androidx.compose.ui.platform.LocalView.current
        androidx.compose.runtime.SideEffect {
            (dialogView.parent as? androidx.compose.ui.window.DialogWindowProvider)
                ?.window
                ?.setDimAmount(0f)
        }
        androidx.compose.foundation.layout.BoxWithConstraints(
            modifier = androidx.compose.ui.Modifier
                .fillMaxSize()
                .imePadding(),
        ) {
            val availableHeightPx = constraints.maxHeight.toFloat()
            val maxHeight = maxHeight * maxDetent
            val anchors = androidx.compose.foundation.gestures.DraggableAnchors<Float> {
                detents.forEach { point ->
                    point at (availableHeightPx * (maxDetent - point))
                }
                0f at (availableHeightPx * maxDetent)
            }
            androidx.compose.runtime.SideEffect {
                sheetState.updateAnchors(anchors)
            }
            val dismiss = {
                if (allowsDismissal) {
                    coroutineScope.launch { sheetState.animateTo(0f) }
                }
            }
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier
                    .fillMaxSize()
                .background(
                    scrimColor ?: androidx.compose.material3.BottomSheetDefaults.ScrimColor,
                )
                    .clickable(
                        enabled = allowsDismissal,
                        interactionSource = androidx.compose.runtime.remember {
                            androidx.compose.foundation.interaction.MutableInteractionSource()
                        },
                        indication = null,
                        onClick = dismiss,
                    ),
            )
            androidx.compose.material3.Surface(
                modifier = androidx.compose.ui.Modifier
                    .fillMaxWidth()
                    .height(maxHeight)
                    .align(androidx.compose.ui.Alignment.BottomCenter)
                    .offset {
                        androidx.compose.ui.unit.IntOffset(
                            x = 0,
                            y = if (sheetState.offset.isNaN()) {
                                (availableHeightPx * (maxDetent - sheetState.currentValue)).toInt()
                            } else {
                                sheetState.requireOffset().toInt()
                            },
                        )
                    }
                    .anchoredDraggable(
                        state = sheetState,
                        orientation = androidx.compose.foundation.gestures.Orientation.Vertical,
                        enabled = allowsDismissal,
                    ),
                shape = nexaBottomSheetShape(cornerRadius),
                color = resolvedBackgroundColor,
                contentColor = androidx.compose.material3.contentColorFor(
                    resolvedBackgroundColor,
                ),
                tonalElevation = 0.dp,
            ) {
                androidx.compose.foundation.layout.Column(
                    modifier = androidx.compose.ui.Modifier
                        .fillMaxWidth()
                        .fillMaxHeight(),
                ) {
                    if (showDragIndicator) {
                        androidx.compose.material3.BottomSheetDefaults.DragHandle(
                            modifier = androidx.compose.ui.Modifier
                                .align(androidx.compose.ui.Alignment.CenterHorizontally)
                                .nexaBottomSheetDragHandleModifier(),
                        )
                    }
                    NexaBottomSheetContentPrimitive(
                        modifier = androidx.compose.ui.Modifier
                            .fillMaxWidth()
                            .weight(1f),
                        contentPadding = contentPadding,
                        content = content,
                    )
                }
            }
        }
    }
}

// nexa-codegen: NexaAlertDialogPrimitive
@androidx.compose.runtime.Composable
internal fun NexaAlertDialogPrimitive(
    onDismissRequest: () -> Unit,
    title: @androidx.compose.runtime.Composable () -> Unit,
    text: @androidx.compose.runtime.Composable () -> Unit,
    dismissButton: @androidx.compose.runtime.Composable () -> Unit = {},
    confirmButton: @androidx.compose.runtime.Composable () -> Unit,
) {
    androidx.compose.material3.AlertDialog(
        onDismissRequest = onDismissRequest,
        title = title,
        text = text,
        dismissButton = {
            androidx.compose.runtime.CompositionLocalProvider(
                LocalNexaDialogActionButtons provides true,
                content = dismissButton,
            )
        },
        confirmButton = {
            androidx.compose.runtime.CompositionLocalProvider(
                LocalNexaDialogActionButtons provides true,
                content = confirmButton,
            )
        },
    )
}

// nexa-codegen: NexaConfirmationDialogPrimitive
@androidx.compose.runtime.Composable
internal fun NexaConfirmationDialogPrimitive(
    title: String,
    onDismissRequest: () -> Unit,
    actions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    androidx.compose.material3.AlertDialog(
        onDismissRequest = onDismissRequest,
        title = { androidx.compose.material3.Text(title) },
        text = {
            androidx.compose.foundation.layout.Column(
                modifier = androidx.compose.ui.Modifier.fillMaxWidth(),
                horizontalAlignment = androidx.compose.ui.Alignment.CenterHorizontally,
            ) {
                actions()
            }
        },
        confirmButton = {},
    )
}

// nexa-codegen: NexaNavigationSplitViewPrimitive
@androidx.compose.runtime.Composable
internal fun NexaNavigationSplitViewPrimitive(
    detailVisible: Boolean,
    onDetailVisibleChange: (Boolean) -> Unit,
    sidebar: @androidx.compose.runtime.Composable () -> Unit,
    detail: @androidx.compose.runtime.Composable () -> Unit,
) {
    androidx.compose.foundation.layout.BoxWithConstraints(
        androidx.compose.ui.Modifier.fillMaxSize(),
    ) {
        if (maxWidth >= androidx.compose.ui.unit.Dp(840.toFloat())) {
            androidx.compose.foundation.layout.Row(
                androidx.compose.ui.Modifier.fillMaxSize(),
            ) {
                androidx.compose.foundation.layout.Box(
                    androidx.compose.ui.Modifier
                        .widthIn(
                            min = androidx.compose.ui.unit.Dp(260.toFloat()),
                            max = androidx.compose.ui.unit.Dp(360.toFloat()),
                        )
                        .fillMaxHeight(),
                    contentAlignment = androidx.compose.ui.Alignment.TopCenter,
                ) {
                    sidebar()
                }
                androidx.compose.foundation.layout.Box(
                    androidx.compose.ui.Modifier
                        .weight(1f)
                        .fillMaxHeight(),
                    contentAlignment = androidx.compose.ui.Alignment.TopCenter,
                ) {
                    detail()
                }
            }
        } else {
            androidx.activity.compose.BackHandler(enabled = detailVisible) {
                onDetailVisibleChange(false)
            }
            androidx.compose.foundation.layout.Box(
                androidx.compose.ui.Modifier.fillMaxSize(),
                contentAlignment = androidx.compose.ui.Alignment.TopCenter,
            ) {
                if (detailVisible) detail() else sidebar()
            }
        }
    }
}

// nexa-codegen: NexaNavigationScreenPrimitive
@androidx.compose.runtime.Composable
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
internal fun NexaNavigationScreenPrimitive(
    title: String,
    inline: Boolean,
    leadingTitle: Boolean,
    showBackButton: Boolean = true,
    onBack: () -> Unit,
    backTitle: String? = null,
    subtitle: String? = null,
    barBackground: androidx.compose.ui.graphics.Color? = null,
    barTint: androidx.compose.ui.graphics.Color? = null,
    titleContent: (@androidx.compose.runtime.Composable () -> Unit)? = null,
    searchQuery: String? = null,
    onSearchQueryChange: ((String) -> Unit)? = null,
    searchPrompt: String = "Search",
    leadingActions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {},
    actions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {},
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    val colorScheme = androidx.compose.material3.MaterialTheme.colorScheme
    val navigationTitleSlot = androidx.compose.runtime.remember {
        NexaNavigationTitleSlot()
    }
    val hasTitleOverride = navigationTitleSlot.identity.value != null
    val slotRevision = navigationTitleSlot.slotRevision.intValue
    val displayTitle = if (hasTitleOverride) {
        navigationTitleSlot.title.value
    } else {
        title
    }
    val displayLargeTitle = if (hasTitleOverride) {
        navigationTitleSlot.largeTitle.value
    } else {
        !inline
    }
    val displayCenterTitle = if (hasTitleOverride) navigationTitleSlot.centerTitle.value else !leadingTitle
    val displayLeadingActions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {
        androidx.compose.runtime.key(slotRevision) {
            if (hasTitleOverride) {
                navigationTitleSlot.leadingContent(this)
            } else {
                leadingActions()
            }
        }
    }
    val displayActions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {
        androidx.compose.runtime.key(slotRevision) {
            if (hasTitleOverride) {
                navigationTitleSlot.trailingContent(this)
            } else {
                actions()
            }
        }
    }
    NexaNavigationScaffold(
        title = displayTitle,
        largeTitle = displayLargeTitle,
        centerTitle = displayCenterTitle,
        showBackButton = showBackButton,
        onBack = onBack,
        backTitle = backTitle,
        containerColor = colorScheme.background,
        modifier = androidx.compose.ui.Modifier.fillMaxSize(),
        subtitle = if (hasTitleOverride) null else subtitle,
        barBackground = barBackground,
        barTint = barTint,
        titleContent = if (hasTitleOverride) null else titleContent,
        searchQuery = searchQuery,
        onSearchQueryChange = onSearchQueryChange,
        searchPrompt = searchPrompt,
        leadingActions = displayLeadingActions,
        actions = displayActions,
    ) {
        androidx.compose.runtime.CompositionLocalProvider(
            LocalNexaNavigationTitleSlot provides navigationTitleSlot,
        ) {
            content()
        }
    }
}

// nexa-codegen: NexaNavigationScaffold
@androidx.compose.runtime.Composable
internal fun NexaToolbarRow(
    inLeadingSlot: Boolean,
    showBackButton: Boolean = false,
    onBack: () -> Unit = {},
    backTitle: String? = null,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
) {
    androidx.compose.runtime.CompositionLocalProvider(LocalNexaInToolbar provides true) {
        androidx.compose.foundation.layout.Row(
            verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
            horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(
                androidx.compose.ui.unit.Dp(if (inLeadingSlot) 2f else 4f),
            ),
        ) {
            if (inLeadingSlot && showBackButton) {
                val visibleBackTitle = backTitle?.takeIf(String::isNotEmpty)
                if (visibleBackTitle == null) {
                    androidx.compose.material3.IconButton(onClick = onBack) {
                        androidx.compose.material3.Icon(
                            Icons.AutoMirrored.Filled.ArrowBack,
                            contentDescription = "Back",
                        )
                    }
                } else {
                    androidx.compose.material3.TextButton(
                        onClick = onBack,
                        colors = androidx.compose.material3.ButtonDefaults.textButtonColors(
                            contentColor = androidx.compose.material3.LocalContentColor.current,
                        ),
                    ) {
                        androidx.compose.foundation.layout.Row(
                            verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                            horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(
                                androidx.compose.ui.unit.Dp(4f),
                            ),
                        ) {
                            androidx.compose.material3.Icon(
                                Icons.AutoMirrored.Filled.ArrowBack,
                                contentDescription = null,
                            )
                            androidx.compose.material3.Text(
                                visibleBackTitle,
                                maxLines = 1,
                                overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
            content()
        }
    }
}

@androidx.compose.runtime.Composable
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
internal fun NexaInlineTopBar(
    title: String,
    centerTitle: Boolean,
    showBackButton: Boolean,
    onBack: () -> Unit,
    backTitle: String? = null,
    containerColor: androidx.compose.ui.graphics.Color,
    leadingActions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
    actions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
    subtitle: String? = null,
    contentColor: androidx.compose.ui.graphics.Color = androidx.compose.material3.MaterialTheme.colorScheme.onSurface,
    titleContent: (@androidx.compose.runtime.Composable () -> Unit)? = null,
) {
    androidx.compose.material3.Surface(
        color = containerColor,
        contentColor = contentColor,
    ) {
        androidx.compose.ui.layout.Layout(
            modifier = androidx.compose.ui.Modifier
                .fillMaxWidth()
                .windowInsetsPadding(androidx.compose.material3.TopAppBarDefaults.windowInsets),
            content = {
                NexaToolbarRow(
                    inLeadingSlot = true,
                    showBackButton = showBackButton,
                    onBack = onBack,
                    backTitle = backTitle,
                    content = leadingActions,
                )
                NexaToolbarRow(
                    inLeadingSlot = false,
                    content = actions,
                )
                if (titleContent != null) {
                    titleContent()
                } else if (title.isNotEmpty() && subtitle != null) {
                    androidx.compose.foundation.layout.Column(
                        horizontalAlignment = if (centerTitle) {
                            androidx.compose.ui.Alignment.CenterHorizontally
                        } else {
                            androidx.compose.ui.Alignment.Start
                        },
                    ) {
                        androidx.compose.material3.Text(
                            text = title,
                            style = NexaNavigationChromeTextStyle(),
                            maxLines = 1,
                            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                        )
                        androidx.compose.material3.Text(
                            text = subtitle,
                            style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
                            color = contentColor.copy(alpha = 0.72f),
                            maxLines = 1,
                            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                        )
                    }
                } else if (title.isNotEmpty()) {
                    androidx.compose.material3.Text(
                        text = title,
                        style = NexaNavigationChromeTextStyle(),
                        maxLines = 1,
                        overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                    )
                }
            },
        ) { measurables, constraints ->
            val barHeight = androidx.compose.ui.unit.Dp(64f).roundToPx()
            val looseConstraints = constraints.copy(
                minWidth = 0,
                minHeight = 0,
                maxHeight = barHeight,
            )
            val leadingPlaceable = measurables[0].measure(looseConstraints)
            val leadingInset = when {
                showBackButton -> 0
                leadingPlaceable.width > 0 -> androidx.compose.ui.unit.Dp(6f).roundToPx()
                else -> 0
            }
            val trailingInset = androidx.compose.ui.unit.Dp(4f).roundToPx()
            val remainingForTrailing =
                (constraints.maxWidth - leadingInset - leadingPlaceable.width - trailingInset)
                    .coerceAtLeast(0)
            val trailingPlaceable = measurables[1].measure(
                looseConstraints.copy(maxWidth = remainingForTrailing),
            )
            val titleGap = androidx.compose.ui.unit.Dp(6f).roundToPx()
            val edgeTitlePadding = androidx.compose.ui.unit.Dp(16f).roundToPx()
            val minTitleX = if (leadingPlaceable.width > 0) {
                leadingInset + leadingPlaceable.width + titleGap
            } else {
                edgeTitlePadding
            }
            val trailingStart = constraints.maxWidth - trailingInset - trailingPlaceable.width
            val maxTitleEnd = if (trailingPlaceable.width > 0) {
                trailingStart - titleGap
            } else {
                constraints.maxWidth - edgeTitlePadding
            }
            val titleMaxWidth = (maxTitleEnd - minTitleX).coerceAtLeast(0)
            val titlePlaceable = measurables.getOrNull(2)?.measure(
                looseConstraints.copy(maxWidth = titleMaxWidth),
            )
            layout(constraints.maxWidth, barHeight) {
                if (leadingPlaceable.width > 0) {
                    leadingPlaceable.placeRelative(
                        x = leadingInset,
                        y = (barHeight - leadingPlaceable.height) / 2,
                    )
                }
                if (trailingPlaceable.width > 0) {
                    trailingPlaceable.placeRelative(
                        x = trailingStart,
                        y = (barHeight - trailingPlaceable.height) / 2,
                    )
                }
                titlePlaceable?.let { placedTitle ->
                    val titleX = if (centerTitle) {
                        val idealCenteredX = (constraints.maxWidth - placedTitle.width) / 2
                        val maxCenteredX = (maxTitleEnd - placedTitle.width).coerceAtLeast(minTitleX)
                        idealCenteredX.coerceIn(minTitleX, maxCenteredX)
                    } else {
                        minTitleX
                    }
                    placedTitle.placeRelative(
                        x = titleX,
                        y = (barHeight - placedTitle.height) / 2,
                    )
                }
            }
        }
    }
}

@androidx.compose.runtime.Composable
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)
internal fun NexaNavigationScaffold(
    title: String,
    largeTitle: Boolean,
    centerTitle: Boolean,
    showBackButton: Boolean,
    onBack: () -> Unit,
    backTitle: String? = null,
    containerColor: androidx.compose.ui.graphics.Color,
    modifier: androidx.compose.ui.Modifier,
    subtitle: String? = null,
    barBackground: androidx.compose.ui.graphics.Color? = null,
    barTint: androidx.compose.ui.graphics.Color? = null,
    titleContent: (@androidx.compose.runtime.Composable () -> Unit)? = null,
    searchQuery: String? = null,
    onSearchQueryChange: ((String) -> Unit)? = null,
    searchPrompt: String = "Search",
    leadingActions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {},
    actions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {},
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    val topBarColor = barBackground ?: containerColor
    val topBarContentColor = barTint ?: androidx.compose.material3.MaterialTheme.colorScheme.onSurface
    val scrollBehavior = if (largeTitle && title.isNotEmpty()) {
        androidx.compose.material3.TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    } else {
        null
    }
    val centerCollapsedTitle =
        centerTitle && (scrollBehavior?.state?.collapsedFraction ?: 0f) >= 0.99f
    val centerTitleAtCurrentSize = centerTitle && (!largeTitle || centerCollapsedTitle)
    val scaffoldModifier = if (scrollBehavior != null) {
        modifier.nestedScroll(scrollBehavior.nestedScrollConnection)
    } else {
        modifier
    }
    androidx.compose.material3.Scaffold(
        modifier = scaffoldModifier,
        contentWindowInsets = androidx.compose.foundation.layout.WindowInsets(0, 0, 0, 0),
        // Form and native list primitives own their grouped surface backgrounds. Keeping the
        // navigation scaffold on the app background prevents it tinting the title bar and the
        // content above an inset Form.
        containerColor = containerColor,
        contentColor = androidx.compose.material3.MaterialTheme.colorScheme.onSurface,
        topBar = {
            if (scrollBehavior != null) {
                val colors = androidx.compose.material3.TopAppBarDefaults.topAppBarColors(
                    containerColor = topBarColor,
                    scrolledContainerColor = topBarColor,
                    titleContentColor = topBarContentColor,
                    navigationIconContentColor = topBarContentColor,
                    actionIconContentColor = topBarContentColor,
                )
                androidx.compose.material3.LargeFlexibleTopAppBar(
                    title = {
                        if (titleContent != null) {
                            if (centerCollapsedTitle) {
                                androidx.compose.foundation.layout.Box(
                                    modifier = androidx.compose.ui.Modifier.fillMaxWidth(),
                                    contentAlignment = androidx.compose.ui.Alignment.Center,
                                ) {
                                    titleContent()
                                }
                            } else {
                                titleContent()
                            }
                        } else if (subtitle != null) {
                            androidx.compose.foundation.layout.Column(
                                modifier = if (centerCollapsedTitle) {
                                    androidx.compose.ui.Modifier.fillMaxWidth()
                                } else {
                                    androidx.compose.ui.Modifier
                                },
                                horizontalAlignment = if (centerCollapsedTitle) {
                                    androidx.compose.ui.Alignment.CenterHorizontally
                                } else {
                                    androidx.compose.ui.Alignment.Start
                                },
                            ) {
                                androidx.compose.material3.Text(
                                    title,
                                    modifier = if (centerCollapsedTitle) {
                                        androidx.compose.ui.Modifier.fillMaxWidth()
                                    } else {
                                        androidx.compose.ui.Modifier
                                    },
                                    textAlign = if (centerCollapsedTitle) {
                                        androidx.compose.ui.text.style.TextAlign.Center
                                    } else {
                                        androidx.compose.ui.text.style.TextAlign.Start
                                    },
                                    maxLines = 1,
                                    overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                                )
                                androidx.compose.material3.Text(
                                    subtitle,
                                    modifier = if (centerCollapsedTitle) {
                                        androidx.compose.ui.Modifier.fillMaxWidth()
                                    } else {
                                        androidx.compose.ui.Modifier
                                    },
                                    style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
                                    color = topBarContentColor.copy(alpha = 0.72f),
                                    textAlign = if (centerCollapsedTitle) {
                                        androidx.compose.ui.text.style.TextAlign.Center
                                    } else {
                                        androidx.compose.ui.text.style.TextAlign.Start
                                    },
                                    maxLines = 1,
                                    overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                                )
                            }
                        } else {
                            androidx.compose.material3.Text(
                                title,
                                modifier = if (centerCollapsedTitle) {
                                    androidx.compose.ui.Modifier.fillMaxWidth()
                                } else {
                                    androidx.compose.ui.Modifier
                                },
                                textAlign = if (centerCollapsedTitle) {
                                    androidx.compose.ui.text.style.TextAlign.Center
                                } else {
                                    androidx.compose.ui.text.style.TextAlign.Start
                                },
                                maxLines = 1,
                                overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                            )
                        }
                    },
                    titleHorizontalAlignment = if (centerTitleAtCurrentSize) {
                        androidx.compose.ui.Alignment.CenterHorizontally
                    } else {
                        androidx.compose.ui.Alignment.Start
                    },
                    navigationIcon = {
                        NexaToolbarRow(
                            inLeadingSlot = true,
                            showBackButton = showBackButton,
                            onBack = onBack,
                            backTitle = backTitle,
                            content = leadingActions,
                        )
                    },
                    actions = {
                        NexaToolbarRow(
                            inLeadingSlot = false,
                            content = actions,
                        )
                    },
                    scrollBehavior = scrollBehavior,
                    colors = colors,
                )
            } else {
                NexaInlineTopBar(
                    title = title,
                    centerTitle = centerTitle,
                    showBackButton = showBackButton,
                    onBack = onBack,
                    backTitle = backTitle,
                    containerColor = topBarColor,
                    leadingActions = leadingActions,
                    actions = actions,
                    subtitle = subtitle,
                    contentColor = topBarContentColor,
                    titleContent = titleContent,
                )
            }
        },
    ) { innerPadding ->
        androidx.compose.foundation.layout.Box(
            modifier = androidx.compose.ui.Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .background(containerColor),
        ) {
            androidx.compose.foundation.layout.Column(
                modifier = androidx.compose.ui.Modifier.fillMaxSize(),
            ) {
                if (onSearchQueryChange != null && searchQuery != null) {
                    androidx.compose.material3.OutlinedTextField(
                        value = searchQuery,
                        onValueChange = onSearchQueryChange,
                        singleLine = true,
                        placeholder = { androidx.compose.material3.Text(searchPrompt) },
                        modifier = androidx.compose.ui.Modifier
                            .fillMaxWidth()
                            .padding(
                                horizontal = androidx.compose.ui.unit.Dp(16f),
                                vertical = androidx.compose.ui.unit.Dp(8f),
                            ),
                    )
                }
                content()
            }
        }
    }
}

// nexa-codegen: NexaNavigationChromeTextStyle
@androidx.compose.runtime.Composable
internal fun NexaNavigationChromeTextStyle(): androidx.compose.ui.text.TextStyle =
    androidx.compose.material3.MaterialTheme.typography.titleMedium.copy(
        fontSize = __NEXA_TITLE_BAR_COLLAPSED_FONT_SIZE__.sp,
        fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
    )

// A tab title nested in a navigation destination replaces that destination's app-bar title.
// The destination still owns the native back button and app-bar layout.
internal class NexaNavigationTitleSlot {
    val identity = androidx.compose.runtime.mutableStateOf<String?>(null)
    val title = androidx.compose.runtime.mutableStateOf("")
    val largeTitle = androidx.compose.runtime.mutableStateOf(false)
    val centerTitle = androidx.compose.runtime.mutableStateOf(true)
    val slotRevision = androidx.compose.runtime.mutableIntStateOf(0)
    var leadingContent: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {}
    var trailingContent: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {}

    fun update(
        identity: String,
        title: String,
        largeTitle: Boolean,
        centerTitle: Boolean,
        leadingContent: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
        trailingContent: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
    ) {
        val changed = this.identity.value != identity ||
            this.title.value != title ||
            this.largeTitle.value != largeTitle ||
            this.centerTitle.value != centerTitle
        this.leadingContent = leadingContent
        this.trailingContent = trailingContent
        if (this.identity.value != identity) this.identity.value = identity
        if (this.title.value != title) this.title.value = title
        if (this.largeTitle.value != largeTitle) this.largeTitle.value = largeTitle
        if (this.centerTitle.value != centerTitle) this.centerTitle.value = centerTitle
        if (changed) this.slotRevision.intValue += 1
    }

    fun clear(identity: String) {
        if (this.identity.value == identity) {
            this.identity.value = null
            this.leadingContent = {}
            this.trailingContent = {}
            this.slotRevision.intValue += 1
        }
    }
}

internal val LocalNexaNavigationTitleSlot =
    androidx.compose.runtime.staticCompositionLocalOf<NexaNavigationTitleSlot?> { null }

// nexa-codegen: LocalNexaTabActive
internal val LocalNexaTabActive =
    androidx.compose.runtime.staticCompositionLocalOf<Boolean> { true }

// Tracks pushed destinations through nested NavigationStacks so bottom bars
// can respond without sharing a concrete NavController.
// nexa-codegen: LocalNexaNavigationStackDepth
internal val LocalNexaNavigationStackDepth =
    androidx.compose.runtime.staticCompositionLocalOf<Int> { 0 }

// nexa-codegen: LocalNexaModalRoute
internal data class NexaPresentedModalRoute(
    val route: String,
    val presentation: String,
    val detents: List<Float>,
)

internal val LocalNexaModalRoute =
    androidx.compose.runtime.staticCompositionLocalOf<androidx.compose.runtime.MutableState<NexaPresentedModalRoute?>?> { null }

internal val LocalNexaModalDismiss =
    androidx.compose.runtime.staticCompositionLocalOf<(() -> Unit)?> { null }

internal val LocalNexaTabResetRevision =
    androidx.compose.runtime.staticCompositionLocalOf<Int> { 0 }

internal val LocalNexaTabNavigationStackIdentity =
    androidx.compose.runtime.staticCompositionLocalOf<String?> { null }

internal object NexaNavigationResultRegistry {
    private val pending = java.util.concurrent.ConcurrentHashMap<String, kotlinx.coroutines.CompletableDeferred<Any?>>()

    fun register(id: String): kotlinx.coroutines.CompletableDeferred<Any?> {
        val deferred = kotlinx.coroutines.CompletableDeferred<Any?>()
        pending[id] = deferred
        return deferred
    }

    fun complete(id: String, value: Any?) {
        pending.remove(id)?.complete(value)
    }

    fun cancelIfPending(id: String) {
        pending.remove(id)?.complete(null)
    }
}

// nexa-codegen: LocalNexaNavigationFormRow
internal val LocalNexaNavigationFormRow = androidx.compose.runtime.staticCompositionLocalOf { false }

// nexa-codegen: NexaNavigationLinkPrimitive
@androidx.compose.runtime.Composable
internal fun NexaNavigationLinkPrimitive(
    enabled: Boolean,
    onClick: () -> Unit,
    isDisclosureLabel: Boolean,
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    androidx.compose.foundation.layout.Row(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, onClick = onClick),
        verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
    ) {
        androidx.compose.foundation.layout.Box(
            modifier = androidx.compose.ui.Modifier.weight(1f),
        ) {
            content()
        }
        if (isDisclosureLabel && LocalNexaNavigationFormRow.current) {
            androidx.compose.material3.Icon(
                imageVector = androidx.compose.material.icons.Icons.Filled.ChevronRight,
                contentDescription = null,
                modifier = androidx.compose.ui.Modifier.size(androidx.compose.ui.unit.Dp(22f)),
                tint = androidx.compose.material3.MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f),
            )
        }
    }
}

// nexa-codegen: NexaDialogActionDividerPrimitive
@androidx.compose.runtime.Composable
internal fun NexaDialogActionDividerPrimitive() {
    NexaSystemDividerPrimitive()
}

// nexa-codegen: NexaKeyboardEvent
data class NexaKeyboardEvent(
    val nexa_field_height: Double,
    val nexa_field_duration: Double,
)

// nexa-codegen: NexaKeyboardAwareTransitionObserver
@androidx.compose.runtime.Composable
private fun NexaKeyboardAwareTransitionObserver(
    onTransition: (Boolean, NexaKeyboardEvent) -> Unit,
) {
    val latestOnTransition = androidx.compose.runtime.rememberUpdatedState(onTransition)
    androidx.compose.ui.viewinterop.AndroidView(
        factory = { context ->
            val probe = android.view.View(context)
            var lastImeVisible: Boolean? = null
            androidx.core.view.ViewCompat.setWindowInsetsAnimationCallback(
                probe,
                object : androidx.core.view.WindowInsetsAnimationCompat.Callback(
                    androidx.core.view.WindowInsetsAnimationCompat.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE,
                ) {
                    override fun onStart(
                        animation: androidx.core.view.WindowInsetsAnimationCompat,
                        bounds: androidx.core.view.WindowInsetsAnimationCompat.BoundsCompat,
                    ): androidx.core.view.WindowInsetsAnimationCompat.BoundsCompat {
                        if (animation.typeMask and androidx.core.view.WindowInsetsCompat.Type.ime() != 0) {
                            val rootInsets = androidx.core.view.ViewCompat.getRootWindowInsets(probe)
                            val imeType = androidx.core.view.WindowInsetsCompat.Type.ime()
                            val visible = rootInsets?.isVisible(imeType) == true
                            if (lastImeVisible != visible) {
                                lastImeVisible = visible
                                val density = probe.resources.displayMetrics.density.toDouble()
                                val targetHeight = rootInsets?.getInsets(imeType)?.bottom
                                    ?: bounds.upperBound.bottom
                                val height = if (visible) targetHeight / density else 0.0
                                val duration = animation.durationMillis.coerceAtLeast(0L) / 1000.0
                                latestOnTransition.value(
                                    visible,
                                    NexaKeyboardEvent(height, duration),
                                )
                            }
                        }
                        return bounds
                    }

                    override fun onProgress(
                        insets: androidx.core.view.WindowInsetsCompat,
                        runningAnimations: MutableList<androidx.core.view.WindowInsetsAnimationCompat>,
                    ): androidx.core.view.WindowInsetsCompat = insets
                },
            )
            probe
        },
        // Keep the inset observer out of layout even when its parent
        // propagates tight minimum constraints to every child.
        modifier = androidx.compose.ui.Modifier.requiredSize(0.dp),
        update = {},
    )
}

// nexa-codegen: NexaKeyboardAwareColumnPrimitive
@androidx.compose.runtime.Composable
@kotlin.OptIn(
    androidx.compose.foundation.layout.ExperimentalLayoutApi::class,
    androidx.compose.foundation.ExperimentalFoundationApi::class,
)
internal fun NexaKeyboardAwareColumnPrimitive(
    interactiveDismiss: Boolean,
    avoidIme: Boolean,
    focusedInputOffset: Float,
    hasToolbar: Boolean,
    onShow: ((NexaKeyboardEvent) -> Unit)?,
    onHide: ((NexaKeyboardEvent) -> Unit)?,
    content: @androidx.compose.runtime.Composable () -> Unit,
    toolbar: @androidx.compose.runtime.Composable () -> Unit,
) {
    val imeVisible = androidx.compose.foundation.layout.WindowInsets.isImeVisible
    val contentBottomInset = if (imeVisible) focusedInputOffset.dp else 0.dp
    val scrollContent: @androidx.compose.runtime.Composable () -> Unit = {
        val scrollModifier = nexaSafeAreaScrollViewportModifier("Vertical")
            .verticalScroll(androidx.compose.foundation.rememberScrollState())
        NexaScrollContentPrimitive { contentPadding ->
            androidx.compose.foundation.layout.Column(
                modifier = scrollModifier.padding(contentPadding),
            ) { content() }
        }
    }
    if (avoidIme) {
        androidx.compose.foundation.layout.Column(
            modifier = nexaKeyboardAwareModifier(interactiveDismiss, avoidIme).fillMaxSize(),
        ) {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .padding(bottom = contentBottomInset),
            ) { scrollContent() }
            if (imeVisible && hasToolbar) {
                androidx.compose.foundation.layout.Box(
                    modifier = androidx.compose.ui.Modifier.fillMaxWidth(),
                ) { toolbar() }
            }
        }
    } else {
        androidx.compose.foundation.layout.Box(
            modifier = nexaKeyboardAwareModifier(interactiveDismiss, avoidIme).fillMaxSize(),
        ) {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier.fillMaxSize()
                    .padding(bottom = contentBottomInset),
            ) { scrollContent() }
            if (imeVisible && hasToolbar) {
                androidx.compose.foundation.layout.Box(
                    modifier = androidx.compose.ui.Modifier
                        .align(androidx.compose.ui.Alignment.BottomCenter)
                        .imePadding()
                        .fillMaxWidth(),
                ) { toolbar() }
            }
        }
    }
    if (onShow != null || onHide != null) {
        NexaKeyboardAwareTransitionObserver { showing, event ->
            if (showing) onShow?.invoke(event) else onHide?.invoke(event)
        }
    }
}

// nexa-codegen: NexaKeyboardAwareOwnerPrimitive
@androidx.compose.runtime.Composable
@kotlin.OptIn(
    androidx.compose.foundation.layout.ExperimentalLayoutApi::class,
    androidx.compose.foundation.ExperimentalFoundationApi::class,
)
internal fun NexaKeyboardAwareOwnerPrimitive(
    interactiveDismiss: Boolean,
    avoidIme: Boolean,
    focusedInputOffset: Float,
    hasToolbar: Boolean,
    onShow: ((NexaKeyboardEvent) -> Unit)?,
    onHide: ((NexaKeyboardEvent) -> Unit)?,
    content: @androidx.compose.runtime.Composable () -> Unit,
    toolbar: @androidx.compose.runtime.Composable () -> Unit,
) {
    val imeVisible = androidx.compose.foundation.layout.WindowInsets.isImeVisible
    val contentBottomInset = if (imeVisible) focusedInputOffset.dp else 0.dp
    if (avoidIme) {
        androidx.compose.foundation.layout.Column(
            modifier = nexaKeyboardAwareModifier(interactiveDismiss, avoidIme).fillMaxSize(),
        ) {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .padding(bottom = contentBottomInset),
            ) { content() }
            if (imeVisible && hasToolbar) {
                androidx.compose.foundation.layout.Box(
                    modifier = androidx.compose.ui.Modifier.fillMaxWidth(),
                ) { toolbar() }
            }
        }
    } else {
        androidx.compose.foundation.layout.Box(
            modifier = nexaKeyboardAwareModifier(interactiveDismiss, avoidIme).fillMaxSize(),
        ) {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier.fillMaxSize()
                    .padding(bottom = contentBottomInset),
            ) { content() }
            if (imeVisible && hasToolbar) {
                androidx.compose.foundation.layout.Box(
                    modifier = androidx.compose.ui.Modifier
                        .align(androidx.compose.ui.Alignment.BottomCenter)
                        .imePadding()
                        .fillMaxWidth(),
                ) { toolbar() }
            }
        }
    }
    if (onShow != null || onHide != null) {
        NexaKeyboardAwareTransitionObserver { showing, event ->
            if (showing) onShow?.invoke(event) else onHide?.invoke(event)
        }
    }
}

// nexa-codegen: nexaKeyboardAwareModifier
@androidx.compose.runtime.Composable
@kotlin.OptIn(
    androidx.compose.foundation.layout.ExperimentalLayoutApi::class,
    androidx.compose.foundation.ExperimentalFoundationApi::class,
)
private fun nexaKeyboardAwareModifier(
    interactiveDismiss: Boolean,
    avoidIme: Boolean,
): androidx.compose.ui.Modifier {
    val imeVisible = androidx.compose.foundation.layout.WindowInsets.isImeVisible
    var modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier
    if (avoidIme) modifier = modifier.imePadding()
    // Compose's nested-scroll integration owns interactive IME dismissal. A
    // parallel pointer recognizer can steal taps from text fields while the
    // keyboard animates and move focus to another field.
    if (interactiveDismiss && imeVisible) modifier = modifier.imeNestedScroll()
    return modifier
}

// nexa-codegen: NexaSwitchPrimitive
@androidx.compose.runtime.Composable
internal fun NexaSwitchPrimitive(
    label: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    fontSize: androidx.compose.ui.unit.TextUnit,
    lineHeight: androidx.compose.ui.unit.TextUnit,
    offTrackColor: androidx.compose.ui.graphics.Color,
) {
    androidx.compose.foundation.layout.Row(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .toggleable(
                value = checked,
                role = androidx.compose.ui.semantics.Role.Switch,
                onValueChange = onCheckedChange,
            ),
        verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
    ) {
        NexaTextPrimitive(
            text = label,
            modifier = androidx.compose.ui.Modifier.weight(1f),
            fontSize = fontSize,
            fontWeight = androidx.compose.ui.text.font.FontWeight.Normal,
            lineHeight = lineHeight,
            textAlign = androidx.compose.ui.text.style.TextAlign.Start,
        )
        androidx.compose.material3.Switch(
            checked = checked,
            onCheckedChange = null,
            modifier = androidx.compose.ui.Modifier.semantics { contentDescription = label },
            colors = androidx.compose.material3.SwitchDefaults.colors(
                checkedThumbColor = androidx.compose.ui.graphics.Color.White,
                checkedTrackColor = androidx.compose.material3.MaterialTheme.colorScheme.primary,
                checkedBorderColor = androidx.compose.material3.MaterialTheme.colorScheme.primary,
                uncheckedThumbColor = androidx.compose.ui.graphics.Color.White,
                uncheckedTrackColor = offTrackColor,
                uncheckedBorderColor = androidx.compose.ui.graphics.Color.Transparent,
            ),
        )
    }
}

// nexa-codegen: NexaSliderPrimitive
@androidx.compose.runtime.Composable
@Suppress("UNUSED_PARAMETER")
internal fun NexaSliderPrimitive(
    value: Float,
    onValueChange: (Float) -> Unit,
    minValue: Float,
    maxValue: Float,
    step: Float,
    showStepIndicators: Boolean = true,
    tint: androidx.compose.ui.graphics.Color? = null,
    trackColor: androidx.compose.ui.graphics.Color? = null,
    thumbColor: androidx.compose.ui.graphics.Color? = null,
    trackHeight: Float? = null,
    thumbSize: Float? = null,
    hitSlop: Float? = null,
    onEditingChanged: ((Boolean) -> Unit)? = null,
) {
    val rangeIsValid = minValue.isFinite() && maxValue.isFinite() && maxValue > minValue
    val lowerBound = if (minValue.isFinite()) minValue else 0f
    val upperBound = if (maxValue.isFinite() && maxValue > lowerBound) maxValue else lowerBound + 1f
    val interactionSource = androidx.compose.runtime.remember {
        androidx.compose.foundation.interaction.MutableInteractionSource()
    }
    val interactionEditing = if (onEditingChanged != null) {
        val editing = androidx.compose.runtime.remember {
            androidx.compose.runtime.mutableStateOf(false)
        }
        val editingCallback = androidx.compose.runtime.rememberUpdatedState(onEditingChanged)
        androidx.compose.runtime.LaunchedEffect(interactionSource) {
            interactionSource.interactions.collect { interaction ->
                if (interaction is androidx.compose.foundation.interaction.DragInteraction.Start) {
                    if (!editing.value) {
                        editing.value = true
                        editingCallback.value(true)
                    }
                } else if (
                    interaction is androidx.compose.foundation.interaction.DragInteraction.Stop ||
                    interaction is androidx.compose.foundation.interaction.DragInteraction.Cancel
                ) {
                    if (editing.value) {
                        editing.value = false
                        editingCallback.value(false)
                    }
                }
            }
        }
        editing
    } else null
    val intervals = if (step > 0f) ((upperBound - lowerBound) / step).let {
        kotlin.math.round(it).toInt().coerceAtLeast(1)
    } else 0
    val hasUniformSteps = step > 0f && intervals > 1 &&
        kotlin.math.abs(lowerBound + intervals * step - upperBound) <=
            kotlin.math.max(0.0001f, kotlin.math.abs(upperBound) * 0.00001f)
    val nativeSteps = if (hasUniformSteps) intervals - 1 else 0
    val safeValue = if (value.isFinite()) value.coerceIn(lowerBound, upperBound) else lowerBound
    val sliderState = androidx.compose.runtime.remember(lowerBound, upperBound, nativeSteps) {
        androidx.compose.material3.SliderState(
            value = safeValue,
            steps = nativeSteps,
            trackRange = lowerBound..upperBound,
        )
    }
    androidx.compose.runtime.LaunchedEffect(safeValue, sliderState) {
        sliderState.value = safeValue
    }
    val sliderColors = androidx.compose.material3.SliderDefaults.colors(
        activeTrackColor = tint ?: androidx.compose.material3.MaterialTheme.colorScheme.primary,
    )

    androidx.compose.material3.Slider(
        state = sliderState,
        onValueChange = { next ->
            val quantized = if (step > 0f) {
                lowerBound + kotlin.math.round((next - lowerBound) / step) * step
            } else next
            val boundedValue = quantized.coerceIn(lowerBound, upperBound)
            sliderState.value = boundedValue
            onValueChange(boundedValue)
        },
        modifier = androidx.compose.ui.Modifier.fillMaxWidth(),
        enabled = rangeIsValid,
        onValueChangeFinished = if (interactionEditing != null) {
            {
                if (interactionEditing.value) {
                    interactionEditing.value = false
                    onEditingChanged?.invoke(false)
                }
            }
        } else null,
        interactionSource = interactionSource,
        colors = sliderColors,
        track = { state ->
            if (showStepIndicators) {
                androidx.compose.material3.SliderDefaults.Track(
                    sliderState = state,
                    colors = sliderColors,
                    enabled = rangeIsValid,
                )
            } else {
                androidx.compose.material3.SliderDefaults.Track(
                    sliderState = state,
                    colors = sliderColors,
                    enabled = rangeIsValid,
                    drawTick = { _, _ -> },
                )
            }
        },
    )
}

// nexa-codegen: NexaProgressBarPrimitive
@androidx.compose.runtime.Composable
internal fun NexaProgressBarPrimitive(
    progress: Float?,
    tint: androidx.compose.ui.graphics.Color? = null,
    trackColor: androidx.compose.ui.graphics.Color? = null,
    thickness: Float? = null,
    cornerRadius: Float? = null,
    __NEXA_ANDROID_WAVE_PARAMETER__
) {
    val normalizedProgress = progress?.let {
        if (it.isFinite()) it.coerceIn(0f, 1f) else 0f
    }
    var modifier = androidx.compose.ui.Modifier
        .fillMaxWidth()
    thickness?.let { modifier = modifier.height(it.dp) }
    (cornerRadius ?: thickness?.div(2f))?.let {
        modifier = modifier.clip(RoundedCornerShape(it.dp))
    }
    modifier = if (normalizedProgress == null) {
        modifier.progressSemantics()
    } else {
        modifier.progressSemantics(normalizedProgress)
    }
    val indicatorColor = tint ?: androidx.compose.material3.MaterialTheme.colorScheme.primary
    val indicatorTrackColor = trackColor
        ?: androidx.compose.material3.MaterialTheme.colorScheme.onSurface.copy(alpha = 0.1f)
    if (normalizedProgress == null) {
        __NEXA_ANDROID_WAVE_INDETERMINATE_INDICATOR__
    } else if (__NEXA_ANDROID_SQUARE_PROGRESS_CANVAS_CONDITION__) {
        val animatedProgress = androidx.compose.animation.core.animateFloatAsState(
            targetValue = normalizedProgress,
            animationSpec = androidx.compose.animation.core.tween(
                durationMillis = 250,
                easing = androidx.compose.animation.core.LinearEasing,
            ),
            label = "progressBar",
        )
        androidx.compose.foundation.Canvas(modifier = modifier) {
            drawRect(color = indicatorTrackColor)
            val fillWidth = size.width * animatedProgress.value
            if (fillWidth > 0f) {
                drawRect(
                    color = indicatorColor,
                    size = androidx.compose.ui.geometry.Size(fillWidth, size.height),
                )
            }
        }
    } else {
        __NEXA_ANDROID_WAVE_DETERMINATE_INDICATOR__
    }
}

// nexa-codegen: NexaProgressRingPrimitive
__NEXA_ANDROID_WAVE_RING_OPT_IN__@androidx.compose.runtime.Composable
internal fun NexaProgressRingPrimitive(
    progress: Float?,
    tint: androidx.compose.ui.graphics.Color? = null,
    trackColor: androidx.compose.ui.graphics.Color? = null,
    size: Float? = null,
    thickness: Float? = null,
    __NEXA_ANDROID_WAVE_RING_PARAMETER__
) {
    val normalizedProgress = progress?.let { if (it.isFinite()) it.coerceIn(0f, 1f) else 0f }
    val indicatorColor = tint ?: androidx.compose.material3.MaterialTheme.colorScheme.primary
    val indicatorSize = (size ?: 40f).coerceAtLeast(0f)
    val indicatorThickness = (thickness ?: 4f).coerceIn(0f, indicatorSize)
    val modifier = androidx.compose.ui.Modifier.size(indicatorSize.dp)
    val indicatorTrackColor = trackColor ?: indicatorColor.copy(alpha = 0.16f)
    val semanticsModifier = if (normalizedProgress == null) {
        modifier.progressSemantics()
    } else {
        modifier.progressSemantics(normalizedProgress)
    }
    __NEXA_ANDROID_WAVE_RING_INDICATOR__
}

// nexa-codegen: NexaMeasuredShapePrimitive
internal fun interface NexaShapeDimension {
    fun points(): Float
}

@androidx.compose.runtime.Composable
internal fun NexaMeasuredShapePrimitive(
    fill: androidx.compose.ui.graphics.Color,
    shape: androidx.compose.ui.graphics.Shape,
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    width: androidx.compose.ui.unit.Dp = 0.dp,
    height: androidx.compose.ui.unit.Dp = 0.dp,
    widthReader: NexaShapeDimension? = null,
    heightReader: NexaShapeDimension? = null,
) {
    androidx.compose.ui.layout.Layout(content = {}, modifier = modifier.background(fill, shape)) { _, constraints ->
        val widthDp = if (widthReader == null) width else widthReader.points().dp
        val heightDp = if (heightReader == null) height else heightReader.points().dp
        val widthPx = nexaShapeDimensionPixels(widthDp, constraints.minWidth, constraints.maxWidth)
        val heightPx = nexaShapeDimensionPixels(heightDp, constraints.minHeight, constraints.maxHeight)
        layout(widthPx, heightPx) {}
    }
}

private fun androidx.compose.ui.unit.Density.nexaShapeDimensionPixels(
    size: androidx.compose.ui.unit.Dp,
    minimum: Int,
    maximum: Int,
): Int {
    if (size.value.isNaN()) return minimum
    val pixels = size.roundToPx()
    // A positive infinite Dp leaves the size modifier unbounded. The empty
    // shape still respects any minimum imposed by its parent.
    return if (pixels == Int.MAX_VALUE) minimum else pixels.coerceIn(minimum, maximum)
}

// nexa-codegen: NexaCenteredCircleShape
internal object NexaCenteredCircleShape : androidx.compose.ui.graphics.Shape {
    override fun createOutline(
        size: androidx.compose.ui.geometry.Size,
        layoutDirection: androidx.compose.ui.unit.LayoutDirection,
        density: androidx.compose.ui.unit.Density,
    ): androidx.compose.ui.graphics.Outline {
        val diameter = minOf(size.width, size.height)
        val left = (size.width - diameter) * 0.5f
        val top = (size.height - diameter) * 0.5f
        return androidx.compose.ui.graphics.Outline.Rounded(
            androidx.compose.ui.geometry.RoundRect(
                left = left,
                top = top,
                right = left + diameter,
                bottom = top + diameter,
                cornerRadius = androidx.compose.ui.geometry.CornerRadius(diameter * 0.5f),
            ),
        )
    }
}

// nexa-codegen: NexaDividerPrimitive
@androidx.compose.runtime.Composable
internal fun NexaDividerPrimitive(color: androidx.compose.ui.graphics.Color, thickness: androidx.compose.ui.unit.Dp) {
    androidx.compose.foundation.layout.Box(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .height(thickness)
            .background(color)
    )
}

// nexa-codegen: NexaSystemDividerPrimitive
@androidx.compose.runtime.Composable
internal fun NexaSystemDividerPrimitive(
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    startInset: androidx.compose.ui.unit.Dp = androidx.compose.ui.unit.Dp(0f),
    endInset: androidx.compose.ui.unit.Dp = androidx.compose.ui.unit.Dp(0f),
) {
    val isDark = androidx.compose.material3.MaterialTheme.colorScheme.background == androidx.compose.ui.graphics.Color.Black
    androidx.compose.material3.HorizontalDivider(
        modifier = modifier.fillMaxWidth().padding(start = startInset, end = endInset),
        thickness = androidx.compose.ui.unit.Dp.Hairline,
        color = if (isDark) androidx.compose.ui.graphics.Color(__NEXA_SYSTEM_SEPARATOR_DARK_ARGB__)
        else androidx.compose.ui.graphics.Color(__NEXA_SYSTEM_SEPARATOR_LIGHT_ARGB__),
    )
}

// nexa-codegen: NexaSegmentedControlPrimitive
@androidx.compose.runtime.Composable
internal fun NexaSegmentedControlPrimitive(
    items: List<String>,
    selected: String,
    animation: androidx.compose.animation.core.FiniteAnimationSpec<androidx.compose.ui.unit.Dp>? = null,
    tint: androidx.compose.ui.graphics.Color? = null,
    background: androidx.compose.ui.graphics.Color? = null,
    textColor: androidx.compose.ui.graphics.Color? = null,
    selectedTextColor: androidx.compose.ui.graphics.Color? = null,
    fontSize: androidx.compose.ui.unit.TextUnit? = null,
    fontWeight: androidx.compose.ui.text.font.FontWeight? = null,
    height: androidx.compose.ui.unit.Dp? = null,
    cornerRadius: androidx.compose.ui.unit.Dp? = null,
    borderColor: androidx.compose.ui.graphics.Color? = null,
    borderWidth: androidx.compose.ui.unit.Dp? = null,
    onSelected: (String) -> Unit,
) {
    if (items.isEmpty()) return

    val segmentTrackHeight = height ?: androidx.compose.ui.unit.Dp(32f)
    val trackBorderWidth = (borderWidth ?: if (borderColor != null) androidx.compose.ui.unit.Dp(1f) else androidx.compose.ui.unit.Dp(0f))
        .coerceAtLeast(androidx.compose.ui.unit.Dp(0f))
    val selectionIndicatorInset = androidx.compose.ui.unit.Dp(3f)
    val selectionIndicatorHeight = (segmentTrackHeight - androidx.compose.ui.unit.Dp(6f))
        .coerceAtLeast(androidx.compose.ui.unit.Dp(0f))
    val trackCornerRadius = cornerRadius ?: segmentTrackHeight / 2f
    val segmentInteractionShape = cornerRadius?.let {
        androidx.compose.foundation.shape.RoundedCornerShape(it)
    } ?: androidx.compose.foundation.shape.RoundedCornerShape(percent = 50)
    val segmentTrackShape = androidx.compose.foundation.shape.RoundedCornerShape(trackCornerRadius)
    val selectionIndicatorShape = androidx.compose.foundation.shape.RoundedCornerShape(
        minOf(
            trackCornerRadius,
            selectionIndicatorHeight / 2f,
        ),
    )
    val outerHeight = maxOf(androidx.compose.ui.unit.Dp(48f), segmentTrackHeight)
    androidx.compose.foundation.layout.BoxWithConstraints(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .height(outerHeight),
        contentAlignment = androidx.compose.ui.Alignment.Center,
    ) {
        val segmentWidth = maxWidth / items.size
        val selectedIndex = items.indexOf(selected)
        val expressiveSpatialMotion = androidx.compose.runtime.remember {
            androidx.compose.material3.MotionScheme.expressive()
                .defaultSpatialSpec<androidx.compose.ui.unit.Dp>()
        }
        val indicatorOffset = androidx.compose.animation.core.animateDpAsState(
            targetValue = segmentWidth * selectedIndex.coerceAtLeast(0),
            animationSpec = animation
                ?: expressiveSpatialMotion,
            label = "segmentedControlSelection",
        )
        androidx.compose.foundation.layout.Box(
            modifier = androidx.compose.ui.Modifier
                .fillMaxWidth()
                .height(segmentTrackHeight)
                .align(androidx.compose.ui.Alignment.Center)
                .clip(segmentTrackShape)
                .background(background ?: androidx.compose.material3.MaterialTheme.colorScheme.surfaceVariant)
                .border(
                    width = trackBorderWidth,
                    color = borderColor ?: androidx.compose.material3.MaterialTheme.colorScheme.outlineVariant,
                    shape = segmentTrackShape,
                ),
        ) {}
        if (selectedIndex >= 0) {
            androidx.compose.foundation.layout.Box(
                modifier = androidx.compose.ui.Modifier
                    .align(androidx.compose.ui.Alignment.CenterStart)
                    .offset {
                        androidx.compose.ui.unit.IntOffset(
                            x = indicatorOffset.value.roundToPx(),
                            y = 0,
                        )
                    }
                    .width(segmentWidth)
                    .height(selectionIndicatorHeight)
                    .padding(horizontal = selectionIndicatorInset)
                    .clip(selectionIndicatorShape)
                    .background(tint ?: androidx.compose.material3.MaterialTheme.colorScheme.surface),
            ) {}
        }
        androidx.compose.foundation.layout.Row(
            modifier = androidx.compose.ui.Modifier
                .fillMaxSize()
                .selectableGroup(),
        ) {
            items.forEach { item ->
                val interactionSource = androidx.compose.runtime.remember(item) {
                    androidx.compose.foundation.interaction.MutableInteractionSource()
                }
                androidx.compose.foundation.layout.Box(
                    modifier = androidx.compose.ui.Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .clip(segmentInteractionShape)
                        .selectable(
                            selected = selected == item,
                            role = androidx.compose.ui.semantics.Role.RadioButton,
                            interactionSource = interactionSource,
                            indication = null,
                            onClick = { onSelected(item) },
                        ),
                    contentAlignment = androidx.compose.ui.Alignment.Center,
                ) {
                    androidx.compose.foundation.layout.Box(
                        modifier = androidx.compose.ui.Modifier
                            .fillMaxWidth()
                            .padding(horizontal = selectionIndicatorInset)
                            .height(selectionIndicatorHeight)
                            .align(androidx.compose.ui.Alignment.Center)
                            .clip(selectionIndicatorShape)
                            .indication(interactionSource, androidx.compose.material3.ripple()),
                    ) {}
                    androidx.compose.material3.Text(
                        text = item,
                        style = androidx.compose.material3.MaterialTheme.typography.labelLarge.copy(
                            fontSize = fontSize ?: androidx.compose.material3.MaterialTheme.typography.labelLarge.fontSize,
                            fontWeight = fontWeight ?: androidx.compose.material3.MaterialTheme.typography.labelLarge.fontWeight,
                        ),
                        color = if (selected == item) {
                            selectedTextColor ?: androidx.compose.material3.MaterialTheme.colorScheme.onSurface
                        } else {
                            textColor ?: androidx.compose.material3.MaterialTheme.colorScheme.onSurface
                        },
                    )
                }
            }
        }
    }
}

// nexa-codegen: NexaSystemIconPrimitive
@androidx.compose.runtime.Composable
internal fun NexaSystemIconPrimitive(
    image: androidx.compose.ui.graphics.vector.ImageVector,
    description: String?,
    size: androidx.compose.ui.unit.Dp?,
    tint: androidx.compose.ui.graphics.Color,
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
) {
    androidx.compose.material3.Icon(
        imageVector = image,
        contentDescription = description?.takeIf(String::isNotEmpty),
        modifier = if (size == null) modifier else modifier.size(size),
        tint = tint,
    )
}

// nexa-codegen: NexaFontIconPrimitive
@androidx.compose.runtime.Composable
internal fun NexaFontIconPrimitive(
    glyph: Int,
    description: String?,
    size: androidx.compose.ui.unit.Dp?,
    tint: androidx.compose.ui.graphics.Color? = null,
    layers: List<NexaIconLayer> = emptyList(),
    layerColors: List<androidx.compose.ui.graphics.Color> = emptyList(),
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    fontResource: Int? = null,
    fontFamily: androidx.compose.ui.text.font.FontFamily? = null,
) {
    val resolvedFontFamily = fontFamily ?: androidx.compose.runtime.remember(fontResource) {
        fontResource?.let { resource ->
            androidx.compose.ui.text.font.FontFamily(
                androidx.compose.ui.text.font.Font(resource),
            )
        } ?: androidx.compose.ui.text.font.FontFamily.Default
    }
    val accessibilityModifier = when (description) {
        null -> androidx.compose.ui.Modifier
        "" -> androidx.compose.ui.Modifier.clearAndSetSemantics { }
        else -> androidx.compose.ui.Modifier.semantics { contentDescription = description }
    }
    val fontSize = size?.let { (it.value / androidx.compose.ui.platform.LocalDensity.current.fontScale).sp }
        ?: androidx.compose.ui.unit.TextUnit.Unspecified
    val iconModifier = if (size == null) {
        modifier
    } else {
        modifier.size(size)
    }
    if (layers.size <= 1) {
        val layer = layers.firstOrNull()
        val glyphText = layer?.text ?: androidx.compose.runtime.remember(glyph) {
            if (java.lang.Character.isValidCodePoint(glyph)) {
                String(java.lang.Character.toChars(glyph))
            } else {
                "\uFFFD"
            }
        }
        androidx.compose.material3.Text(
            text = glyphText,
            modifier = iconModifier.then(accessibilityModifier).wrapContentSize(),
            color = layerColors.firstOrNull()
                ?: tint
                ?: layer?.takeIf { !it.tintable }?.color
                ?: androidx.compose.material3.LocalContentColor.current,
            fontSize = fontSize,
            fontFamily = resolvedFontFamily,
            maxLines = 1,
            softWrap = false,
        )
    } else {
        val hasTintableLayers = layerColors.isEmpty() && layers.any { it.tintable }
        val fallbackContentColor = if (hasTintableLayers && tint == null) {
            androidx.compose.material3.LocalContentColor.current
        } else {
            androidx.compose.ui.graphics.Color.Unspecified
        }
        androidx.compose.foundation.layout.Box(
            modifier = iconModifier.then(accessibilityModifier),
            contentAlignment = androidx.compose.ui.Alignment.Center,
        ) {
            layers.forEachIndexed { index, layer ->
                val layerColor = when {
                    index < layerColors.size -> layerColors[index]
                    layerColors.isNotEmpty() -> layerColors.last()
                    layer.tintable -> tint ?: fallbackContentColor
                    hasTintableLayers -> layer.color
                    else -> tint ?: layer.color
                }
                androidx.compose.material3.Text(
                    text = layer.text,
                    color = layerColor,
                    fontSize = fontSize,
                    fontFamily = resolvedFontFamily,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}

// nexa-codegen: NexaIconLayer
@androidx.compose.runtime.Immutable
public data class NexaIconLayer(
    val glyph: Int,
    val color: androidx.compose.ui.graphics.Color,
    val tintable: Boolean = false,
) {
    val text: String = if (java.lang.Character.isValidCodePoint(glyph)) {
        String(java.lang.Character.toChars(glyph))
    } else {
        "\uFFFD"
    }
}

// nexa-codegen: NexaIconSpec
@androidx.compose.runtime.Immutable
public data class NexaIconSpec(
    val vector: androidx.compose.ui.graphics.vector.ImageVector? = null,
    val glyph: Int? = null,
    val fontResource: Int? = null,
    val fontFamily: androidx.compose.ui.text.font.FontFamily? = null,
    val description: String? = null,
    val size: androidx.compose.ui.unit.Dp? = null,
    val tint: androidx.compose.ui.graphics.Color? = null,
    val preservesColor: Boolean = false,
    val layers: List<NexaIconLayer> = emptyList(),
    val layerColors: List<androidx.compose.ui.graphics.Color> = emptyList(),
    val symbolScale: Float = __NEXA_MATERIAL_ICON_SIZE_SCALE__f,
)

// nexa-codegen: NexaIconContent
@androidx.compose.runtime.Composable
internal fun NexaIconContent(
    icon: NexaIconSpec,
    description: String?,
    size: androidx.compose.ui.unit.Dp?,
    tint: androidx.compose.ui.graphics.Color? = null,
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    fitSymbolToSlot: Boolean = false,
) {
    val resolvedDescription = icon.description ?: description
    val resolvedSize = icon.size ?: size
    val resolvedTint = icon.tint ?: if (icon.preservesColor) null else tint
    val glyph = icon.glyph
    val fontResource = icon.fontResource
    val fontFamily = icon.fontFamily
    if (glyph != null && (fontResource != null || fontFamily != null)) {
        NexaFontIconPrimitive(
            glyph = glyph,
            fontResource = fontResource,
            fontFamily = fontFamily,
            description = resolvedDescription,
            size = resolvedSize,
            tint = resolvedTint,
            layers = icon.layers,
            layerColors = icon.layerColors,
            modifier = modifier,
        )
    } else {
        icon.vector?.let { vector ->
            NexaSystemIconPrimitive(
                image = vector,
                description = resolvedDescription,
                size = if (fitSymbolToSlot) resolvedSize else icon.size?.times(icon.symbolScale) ?: size,
                tint = resolvedTint ?: androidx.compose.material3.LocalContentColor.current,
                modifier = if (fitSymbolToSlot) modifier.graphicsLayer(scaleX = icon.symbolScale, scaleY = icon.symbolScale) else modifier,
            )
        }
    }
}

// nexa-codegen: NexaLinearGradientPrimitive
@androidx.compose.runtime.Composable
internal fun NexaLinearGradientPrimitive(
    startColor: androidx.compose.ui.graphics.Color,
    endColor: androidx.compose.ui.graphics.Color,
    horizontal: Boolean,
    reversed: Boolean,
    height: androidx.compose.ui.unit.Dp,
) {
    val colors = if (reversed) listOf(endColor, startColor) else listOf(startColor, endColor)
    val brush = if (horizontal) {
        androidx.compose.ui.graphics.Brush.horizontalGradient(colors)
    } else {
        androidx.compose.ui.graphics.Brush.verticalGradient(colors)
    }
    androidx.compose.foundation.layout.Spacer(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .height(height)
            .background(brush),
    )
}

// nexa-codegen: NexaContentUnavailablePrimitive
@androidx.compose.runtime.Composable
internal fun NexaContentUnavailablePrimitive(
    title: String,
    description: String?,
    icon: NexaIconSpec,
    iconDescription: String,
    titleColor: androidx.compose.ui.graphics.Color? = null,
    descriptionColor: androidx.compose.ui.graphics.Color? = null,
    iconTint: androidx.compose.ui.graphics.Color? = null,
    background: androidx.compose.ui.graphics.Color? = null,
) {
    val colors = androidx.compose.material3.MaterialTheme.colorScheme
    val typography = androidx.compose.material3.MaterialTheme.typography
    val titleStyle = androidx.compose.runtime.remember(typography.titleLarge) {
        typography.titleLarge.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold)
    }
    androidx.compose.foundation.layout.Column(
        modifier = androidx.compose.ui.Modifier
            .fillMaxSize()
            .then(if (background != null) androidx.compose.ui.Modifier.background(background) else androidx.compose.ui.Modifier)
            .padding(horizontal = androidx.compose.ui.unit.Dp(16f), vertical = androidx.compose.ui.unit.Dp(32f)),
        verticalArrangement = androidx.compose.foundation.layout.Arrangement.Center,
        horizontalAlignment = androidx.compose.ui.Alignment.CenterHorizontally,
    ) {
        NexaIconContent(
            icon = icon,
            description = iconDescription,
            size = androidx.compose.ui.unit.Dp(58f),
            tint = iconTint ?: colors.onSurfaceVariant,
        )
        androidx.compose.foundation.layout.Spacer(modifier = androidx.compose.ui.Modifier.height(androidx.compose.ui.unit.Dp(16f)))
        androidx.compose.material3.Text(
            title,
            style = titleStyle,
            color = titleColor ?: colors.onSurface,
            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
        )
        if (!description.isNullOrEmpty()) {
            androidx.compose.foundation.layout.Spacer(modifier = androidx.compose.ui.Modifier.height(androidx.compose.ui.unit.Dp(8f)))
            androidx.compose.material3.Text(
                description,
                style = typography.bodyLarge,
                color = descriptionColor ?: colors.onSurfaceVariant,
                textAlign = androidx.compose.ui.text.style.TextAlign.Center,
            )
        }
    }
}

// nexa-codegen: NexaColumnPrimitive
@androidx.compose.runtime.Composable
internal fun NexaColumnPrimitive(
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    spacing: Float = 0f,
    horizontalAlignment: androidx.compose.ui.Alignment.Horizontal = androidx.compose.ui.Alignment.CenterHorizontally,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    val arrangement = if (spacing > 0f) {
        androidx.compose.foundation.layout.Arrangement.spacedBy(androidx.compose.ui.unit.Dp(spacing))
    } else androidx.compose.foundation.layout.Arrangement.Top
    val textAlignment = when (horizontalAlignment) {
        androidx.compose.ui.Alignment.Start -> androidx.compose.ui.text.style.TextAlign.Start
        androidx.compose.ui.Alignment.CenterHorizontally -> androidx.compose.ui.text.style.TextAlign.Center
        androidx.compose.ui.Alignment.End -> androidx.compose.ui.text.style.TextAlign.End
        else -> null
    }
    androidx.compose.runtime.CompositionLocalProvider(
        LocalNexaTextAlignment provides textAlignment,
        LocalNexaLayoutOverflowAlignment provides androidx.compose.ui.Alignment.Top,
    ) {
        androidx.compose.foundation.layout.Column(modifier, verticalArrangement = arrangement, horizontalAlignment = horizontalAlignment, content = content)
    }
}

// nexa-codegen: NexaRowPrimitive
@androidx.compose.runtime.Composable
internal fun NexaRowPrimitive(
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    spacing: Float = 0f,
    horizontalArrangement: androidx.compose.foundation.layout.Arrangement.Horizontal? = null,
    preserveChildWidths: Boolean = false,
    verticalAlignment: androidx.compose.ui.Alignment.Vertical = androidx.compose.ui.Alignment.CenterVertically,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
) {
    val spacingAlignment = when (horizontalArrangement) {
        androidx.compose.foundation.layout.Arrangement.Start -> androidx.compose.ui.Alignment.Start
        androidx.compose.foundation.layout.Arrangement.Center -> androidx.compose.ui.Alignment.CenterHorizontally
        androidx.compose.foundation.layout.Arrangement.End -> androidx.compose.ui.Alignment.End
        else -> androidx.compose.ui.Alignment.Start
    }
    val arrangement = when {
        horizontalArrangement != null && spacing > 0f ->
            androidx.compose.foundation.layout.Arrangement.spacedBy(
                androidx.compose.ui.unit.Dp(spacing),
                spacingAlignment,
            )
        horizontalArrangement != null -> horizontalArrangement
        spacing > 0f -> androidx.compose.foundation.layout.Arrangement.spacedBy(
            androidx.compose.ui.unit.Dp(spacing),
        )
        else -> androidx.compose.foundation.layout.Arrangement.Start
    }
    val rowModifier = when {
        horizontalArrangement != null -> modifier.fillMaxWidth()
        preserveChildWidths -> modifier.wrapContentWidth(Alignment.Start, unbounded = true)
        else -> modifier
    }
    androidx.compose.runtime.CompositionLocalProvider(
        LocalNexaTextAlignment provides null,
        LocalNexaLayoutOverflowAlignment provides verticalAlignment,
    ) {
        androidx.compose.foundation.layout.Row(rowModifier, horizontalArrangement = arrangement, verticalAlignment = verticalAlignment, content = content)
    }
}

// nexa-codegen: NexaStackPrimitive
@androidx.compose.runtime.Composable
internal fun NexaStackPrimitive(
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    contentAlignment: androidx.compose.ui.Alignment = androidx.compose.ui.Alignment.Center,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.BoxScope.() -> Unit,
) {
    val textAlignment = when (contentAlignment) {
        androidx.compose.ui.Alignment.TopStart -> androidx.compose.ui.text.style.TextAlign.Start
        androidx.compose.ui.Alignment.Center -> androidx.compose.ui.text.style.TextAlign.Center
        androidx.compose.ui.Alignment.BottomEnd -> androidx.compose.ui.text.style.TextAlign.End
        else -> null
    }
    val verticalOverflowAlignment = when (contentAlignment) {
        androidx.compose.ui.Alignment.TopStart,
        androidx.compose.ui.Alignment.TopCenter,
        androidx.compose.ui.Alignment.TopEnd -> androidx.compose.ui.Alignment.Top
        androidx.compose.ui.Alignment.BottomStart,
        androidx.compose.ui.Alignment.BottomCenter,
        androidx.compose.ui.Alignment.BottomEnd -> androidx.compose.ui.Alignment.Bottom
        else -> androidx.compose.ui.Alignment.CenterVertically
    }
    androidx.compose.runtime.CompositionLocalProvider(
        LocalNexaTextAlignment provides textAlignment,
        LocalNexaLayoutOverflowAlignment provides verticalOverflowAlignment,
    ) {
        androidx.compose.foundation.layout.Box(
            modifier = modifier,
            contentAlignment = contentAlignment,
            content = content,
        )
    }
}

// nexa-codegen: NexaFormRowPrimitive
@androidx.compose.runtime.Composable
internal fun NexaFormRowPrimitive(
    minHeight: Float,
    horizontalInset: Float,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.BoxScope.() -> Unit,
) {
    androidx.compose.runtime.CompositionLocalProvider(
        LocalNexaNavigationFormRow provides true,
        LocalNexaTextAlignment provides androidx.compose.ui.text.style.TextAlign.Start,
    ) {
        androidx.compose.foundation.layout.Box(
            modifier = androidx.compose.ui.Modifier
                .fillMaxWidth()
                .heightIn(min = androidx.compose.ui.unit.Dp(minHeight))
                .padding(horizontal = androidx.compose.ui.unit.Dp(horizontalInset)),
            contentAlignment = androidx.compose.ui.Alignment.CenterStart,
            content = content,
        )
    }
}

// nexa-codegen: NexaAccessibilityPrimitive
@androidx.compose.runtime.Composable
internal fun NexaAccessibilityPrimitive(
    label: String,
    hint: String?,
    value: String?,
    role: String?,
    isHeading: Boolean,
    omitLabel: Boolean,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.BoxScope.() -> Unit,
) {
    androidx.compose.foundation.layout.Box(
        modifier = androidx.compose.ui.Modifier.semantics(mergeDescendants = true) {
            val description = when {
                omitLabel && hint != null -> hint
                omitLabel -> null
                hint != null -> "$label, $hint"
                else -> label
            }
            if (description != null) contentDescription = description
            if (value != null) stateDescription = value
            if (isHeading) heading()
            else when (role) {
                "Button" -> this.role = androidx.compose.ui.semantics.Role.Button
                "Image" -> this.role = androidx.compose.ui.semantics.Role.Image
            }
        },
        content = content,
    )
}

// nexa-codegen: NexaLinkPrimitive
internal fun nexaLaunchLink(context: android.content.Context, uri: android.net.Uri) {
    try {
        val intent = android.content.Intent(android.content.Intent.ACTION_VIEW, uri)
        if (context !is android.app.Activity) {
            intent.addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(intent)
    } catch (_: android.content.ActivityNotFoundException) {
    }
}

@androidx.compose.runtime.Composable
internal fun NexaLinkPrimitive(
    onClick: () -> Unit,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.BoxScope.() -> Unit,
) {
    androidx.compose.foundation.layout.Box(
        modifier = androidx.compose.ui.Modifier.clickable(
            interactionSource = null,
            onClick = onClick,
        ),
        content = content,
    )
}

// nexa-codegen: NexaFormPrimitive
@androidx.compose.runtime.Composable
internal fun NexaFormPrimitive(
    background: androidx.compose.ui.graphics.Color? = null,
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    contentPadding: androidx.compose.foundation.layout.PaddingValues =
        androidx.compose.foundation.layout.PaddingValues(androidx.compose.ui.unit.Dp(0f)),
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    val scrollState = androidx.compose.foundation.rememberScrollState()
    NexaScrollContentPrimitive(contentPadding = contentPadding) { effectiveContentPadding ->
        androidx.compose.foundation.layout.Column(
            modifier = modifier
                .fillMaxSize()
                .background(background ?: androidx.compose.ui.graphics.Color.Transparent)
                .verticalScroll(scrollState, enabled = scrollState.maxValue > 0)
                .padding(effectiveContentPadding),
        ) {
            content()
        }
    }
}

// nexa-codegen: NexaFormSectionPrimitive
@androidx.compose.runtime.Composable
internal fun NexaFormSectionPrimitive(
    title: String?,
    footer: String?,
    background: androidx.compose.ui.graphics.Color? = null,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    androidx.compose.foundation.layout.Column(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .padding(
                start = androidx.compose.ui.unit.Dp(__NEXA_FORM_SECTION_HORIZONTAL_INSET__.toFloat()),
                end = androidx.compose.ui.unit.Dp(__NEXA_FORM_SECTION_HORIZONTAL_INSET__.toFloat()),
                bottom = androidx.compose.ui.unit.Dp(
                    if (footer == null) {
                        __NEXA_FORM_SECTION_BOTTOM_PADDING__.toFloat()
                    } else {
                        8.toFloat()
                    },
                ),
            ),
    ) {
        if (title != null) {
            androidx.compose.material3.Text(
                title,
                modifier = androidx.compose.ui.Modifier.padding(
                    start = androidx.compose.ui.unit.Dp(__NEXA_FORM_SECTION_HEADER_INSET__.toFloat()),
                    bottom = androidx.compose.ui.unit.Dp(8f),
                ),
                style = androidx.compose.material3.MaterialTheme.typography.titleSmall,
                color = androidx.compose.material3.MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        androidx.compose.material3.Surface(
            modifier = androidx.compose.ui.Modifier.fillMaxWidth(),
            shape = androidx.compose.foundation.shape.RoundedCornerShape(androidx.compose.ui.unit.Dp(24f)),
            color = background ?: androidx.compose.ui.graphics.Color.Transparent,
            contentColor = androidx.compose.material3.MaterialTheme.colorScheme.onSurface,
        ) {
            androidx.compose.foundation.layout.Column(content = content)
        }
        if (footer != null) {
            androidx.compose.material3.Text(
                footer,
                modifier = androidx.compose.ui.Modifier.padding(
                    start = androidx.compose.ui.unit.Dp(__NEXA_FORM_FOOTER_START_INSET__.toFloat()),
                    top = androidx.compose.ui.unit.Dp(8f),
                    bottom = androidx.compose.ui.unit.Dp(8f),
                ),
                fontSize = androidx.compose.ui.unit.TextUnit(__NEXA_FORM_FOOTER_FONT_SIZE__.toFloat(), androidx.compose.ui.unit.TextUnitType.Sp),
                lineHeight = androidx.compose.ui.unit.TextUnit(__NEXA_FORM_FOOTER_FONT_SIZE__.toFloat() * __NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__f, androidx.compose.ui.unit.TextUnitType.Sp),
                color = androidx.compose.material3.MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

// nexa-codegen: NexaFormDividerPrimitive
@androidx.compose.runtime.Composable
internal fun NexaFormDividerPrimitive() {
    NexaSystemDividerPrimitive(
        startInset = androidx.compose.ui.unit.Dp(__NEXA_FORM_DIVIDER_START_INSET__.toFloat()),
        endInset = androidx.compose.ui.unit.Dp(__NEXA_FORM_DIVIDER_END_INSET__.toFloat()),
    )
}

// nexa-codegen: LocalNexaPickerPressFeedback
internal val LocalNexaPickerPressFeedback = androidx.compose.runtime.compositionLocalOf { true }

// nexa-codegen: LocalNexaDialogActionButtons
internal val LocalNexaDialogActionButtons = androidx.compose.runtime.compositionLocalOf { false }

// nexa-codegen: LocalNexaInToolbar
internal val LocalNexaInToolbar = androidx.compose.runtime.compositionLocalOf { false }

// nexa-codegen: NexaPickerPrimitive
@androidx.compose.runtime.Composable
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)
internal fun NexaPickerPrimitive(
    items: List<String>,
    itemIcons: List<NexaIconSpec?>,
    selected: String,
    icon: NexaIconSpec?,
    label: String?,
    tint: androidx.compose.ui.graphics.Color?,
    identity: String? = null,
    fillMaxWidth: Boolean = true,
    onSelectionChanged: (String) -> Unit,
) {
    val expanded = androidx.compose.runtime.remember(identity) { androidx.compose.runtime.mutableStateOf(false) }
    val showPressFeedback = LocalNexaPickerPressFeedback.current
    val resolvedTint = tint ?: androidx.compose.material3.MaterialTheme.colorScheme.primary
    val iconOnly = icon != null && label == null
    val rowWidthModifier = if (fillMaxWidth && label != null) {
        androidx.compose.ui.Modifier.fillMaxWidth()
    } else {
        androidx.compose.ui.Modifier.wrapContentWidth(androidx.compose.ui.Alignment.CenterHorizontally)
    }
    val clickModifier = if (showPressFeedback) {
        androidx.compose.ui.Modifier.clickable { expanded.value = true }
    } else {
        androidx.compose.ui.Modifier.clickable(
            interactionSource = null,
            indication = null,
            onClick = { expanded.value = true },
        )
    }
    androidx.compose.foundation.layout.Row(
        modifier = rowWidthModifier.then(clickModifier),
        verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
    ) {
        if (label != null && icon != null) {
            NexaIconContent(
                icon = icon,
                description = "",
                size = __NEXA_PICKER_ICON_SIZE__.dp,
                tint = androidx.compose.material3.MaterialTheme.colorScheme.onSurface,
                fitSymbolToSlot = true,
            )
            androidx.compose.foundation.layout.Spacer(androidx.compose.ui.Modifier.width(androidx.compose.ui.unit.Dp(__NEXA_ICON_LABEL_SPACING__.toFloat())))
        }
        if (label != null) {
            NexaTextPrimitive(
                text = label,
                modifier = androidx.compose.ui.Modifier.weight(1f),
                color = androidx.compose.material3.MaterialTheme.colorScheme.onSurface,
                fontSize = __NEXA_DEFAULT_BODY_FONT_SIZE__.sp,
                fontWeight = androidx.compose.ui.text.font.FontWeight.Normal,
                lineHeight = __NEXA_DEFAULT_BODY_FONT_SIZE__.sp * __NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__f,
                letterSpacing = 0.sp,
                textAlign = androidx.compose.ui.text.style.TextAlign.Start,
            )
        }
        androidx.compose.foundation.layout.Box {
            androidx.compose.foundation.layout.Row(
                modifier = if (iconOnly) {
                    androidx.compose.ui.Modifier.defaultMinSize(minWidth = __NEXA_PICKER_ICON_TRIGGER_MIN_SIZE__.dp, minHeight = __NEXA_PICKER_ICON_TRIGGER_MIN_SIZE__.dp)
                } else {
                    androidx.compose.ui.Modifier.padding(vertical = 8.dp)
                },
                horizontalArrangement = androidx.compose.foundation.layout.Arrangement.Center,
                verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
            ) {
                if (icon != null && label == null) {
                    NexaIconContent(
                        icon = icon,
                        description = selected,
                        size = __NEXA_PICKER_ICON_SIZE__.dp,
                        tint = resolvedTint,
                        fitSymbolToSlot = true,
                    )
                } else {
                    NexaTextPrimitive(
                        text = selected,
                        color = resolvedTint,
                        fontSize = __NEXA_DEFAULT_BODY_FONT_SIZE__.sp,
                        fontWeight = androidx.compose.ui.text.font.FontWeight.Normal,
                        maxLines = 1,
                        lineHeight = __NEXA_DEFAULT_BODY_FONT_SIZE__.sp * __NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__f,
                        letterSpacing = 0.sp,
                        softWrap = false,
                    )
                    androidx.compose.foundation.layout.Spacer(androidx.compose.ui.Modifier.width(androidx.compose.ui.unit.Dp(4f)))
                    androidx.compose.foundation.layout.Spacer(
                        modifier = androidx.compose.ui.Modifier
                            .size(androidx.compose.ui.unit.Dp(16f))
                            .drawWithCache {
                                val path = androidx.compose.ui.graphics.Path().apply {
                                    moveTo(size.width * 0.28f, size.height * 0.39f)
                                    lineTo(size.width * 0.5f, size.height * 0.18f)
                                    lineTo(size.width * 0.72f, size.height * 0.39f)
                                    moveTo(size.width * 0.28f, size.height * 0.61f)
                                    lineTo(size.width * 0.5f, size.height * 0.82f)
                                    lineTo(size.width * 0.72f, size.height * 0.61f)
                                }
                                val stroke = androidx.compose.ui.graphics.drawscope.Stroke(
                                    width = size.minDimension * 0.1f,
                                    cap = androidx.compose.ui.graphics.StrokeCap.Round,
                                    join = androidx.compose.ui.graphics.StrokeJoin.Round,
                                )
                                onDrawBehind { drawPath(path, resolvedTint, style = stroke) }
                            },
                    )
                }
            }
            androidx.compose.material3.MaterialExpressiveTheme(
                colorScheme = androidx.compose.material3.MaterialTheme.colorScheme,
            ) {
                androidx.compose.material3.DropdownMenu(
                    expanded = expanded.value,
                    onDismissRequest = { expanded.value = false },
                    shape = androidx.compose.material3.MenuDefaults.standaloneGroupShape,
                    containerColor = androidx.compose.material3.MenuDefaults.groupStandardContainerColor,
                    tonalElevation = 0.dp,
                    shadowElevation = 8.dp,
                ) {
                    if (items.isNotEmpty()) {
                        items.forEachIndexed { index, item ->
                            androidx.compose.material3.DropdownMenuItem(
                                shape = androidx.compose.material3.MenuDefaults.itemShape(
                                    index = index,
                                    count = items.size,
                                ).shape,
                                leadingIcon = itemIcons.getOrNull(index)?.let { optionIcon ->
        {
                                        NexaIconContent(
                                            icon = optionIcon,
                                            description = "",
                                            size = __NEXA_PICKER_ICON_SIZE__.dp,
                                            tint = androidx.compose.material3.MaterialTheme.colorScheme.onSurfaceVariant,
                                            fitSymbolToSlot = true,
                                        )
                                    }
                                },
                                text = {
                                    NexaTextPrimitive(
                                        text = item,
                                        color = if (item == selected) tint ?: androidx.compose.material3.MaterialTheme.colorScheme.primary
                                            else androidx.compose.material3.MaterialTheme.colorScheme.onSurface,
                                        fontSize = __NEXA_DEFAULT_BODY_FONT_SIZE__.sp,
                                        fontWeight = androidx.compose.ui.text.font.FontWeight.Normal,
                                        maxLines = 1,
                                        lineHeight = __NEXA_DEFAULT_BODY_FONT_SIZE__.sp * __NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__f,
                                        letterSpacing = 0.sp,
                                        softWrap = false,
                                    )
                                },
                                onClick = {
                                    onSelectionChanged(item)
                                    expanded.value = false
                                },
                            )
                        }
                    }
                }
            }
        }
    }
}

"#,
    r#"// nexa-codegen: NexaPageIndicatorPrimitive
private data class NexaPageIndicatorDot(
    val pageIndex: Int,
    val diameterDp: Int,
    val isSelectable: Boolean = true,
)

private const val NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT = 8
private const val NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP = 10
private const val NEXA_PAGE_INDICATOR_MEDIUM_DOT_DIAMETER_DP = 7
private const val NEXA_PAGE_INDICATOR_SMALL_DOT_DIAMETER_DP = 4

private fun nexaPageIndicatorWindowDiameters(pageCount: Int, firstVisiblePage: Int): IntArray {
    val hasEarlierPages = firstVisiblePage > 0
    val hasLaterPages = firstVisiblePage + NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT < pageCount
    return IntArray(NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT) { position ->
        when {
            hasEarlierPages && position == 0 -> NEXA_PAGE_INDICATOR_SMALL_DOT_DIAMETER_DP
            hasEarlierPages && position == 1 -> NEXA_PAGE_INDICATOR_MEDIUM_DOT_DIAMETER_DP
            hasLaterPages && position == NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT - 2 ->
                NEXA_PAGE_INDICATOR_MEDIUM_DOT_DIAMETER_DP
            hasLaterPages && position == NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT - 1 ->
                NEXA_PAGE_INDICATOR_SMALL_DOT_DIAMETER_DP
            else -> NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP
        }
    }
}

private fun nexaPageIndicatorDots(pageCount: Int, currentPage: Int): List<NexaPageIndicatorDot> {
    val count = pageCount.coerceAtLeast(0)
    if (count <= NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT) {
        return (0 until count).map {
            NexaPageIndicatorDot(it, diameterDp = NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP)
        }
    }
    val current = currentPage.coerceIn(0, count - 1)
    val firstVisiblePage = (current - 5).coerceIn(0, count - NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT)
    val diameters = nexaPageIndicatorWindowDiameters(count, firstVisiblePage)
    return buildList {
        if (firstVisiblePage > 0) {
            add(
                NexaPageIndicatorDot(
                    firstVisiblePage - 1,
                    NEXA_PAGE_INDICATOR_SMALL_DOT_DIAMETER_DP,
                    isSelectable = false,
                ),
            )
        }
        repeat(NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT) { position ->
            add(NexaPageIndicatorDot(firstVisiblePage + position, diameters[position]))
        }
        val nextPage = firstVisiblePage + NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT
        if (nextPage < count) {
            add(
                NexaPageIndicatorDot(
                    nextPage,
                    NEXA_PAGE_INDICATOR_SMALL_DOT_DIAMETER_DP,
                    isSelectable = false,
                ),
            )
        }
    }
}

private data class NexaPageIndicatorGeometry(
    val dotCenters: IntArray,
)

private fun nexaPageIndicatorViewportWidth(
    pageCount: Int,
    centerSpacing: Int,
    density: Float,
): Int {
    val count = pageCount.coerceAtLeast(0)
    if (count == 0) return 0
    return if (count <= NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT) {
        (count - 1) * centerSpacing + kotlin.math.round(
            NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP * density,
        ).toInt()
    } else {
        (NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT - 1) * centerSpacing + kotlin.math.round(
            (NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP + NEXA_PAGE_INDICATOR_SMALL_DOT_DIAMETER_DP) * density / 2f,
        ).toInt()
    }
}

private fun nexaPageIndicatorGeometry(
    availableWidth: Int,
    pageCount: Int,
    progress: Float,
    dots: List<NexaPageIndicatorDot>,
    centerSpacing: Int,
    density: Float,
): NexaPageIndicatorGeometry {
    val count = pageCount.coerceAtLeast(0)
    if (count <= NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT) {
        val diameter = kotlin.math.round(NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP * density).toInt()
        val visualWidth = if (count == 0) 0 else (count - 1) * centerSpacing + diameter
        val firstCenter = (availableWidth - visualWidth) / 2 + kotlin.math.round(diameter / 2f).toInt()
        return NexaPageIndicatorGeometry(IntArray(dots.size) { index -> firstCenter + index * centerSpacing })
    }

    fun windowFirstCenter(firstVisiblePage: Int): Int {
        val diameters = nexaPageIndicatorWindowDiameters(count, firstVisiblePage)
        val firstDiameter = kotlin.math.round(diameters.first() * density).toInt()
        val lastDiameter = kotlin.math.round(diameters.last() * density).toInt()
        val width = (NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT - 1) * centerSpacing +
            kotlin.math.round((firstDiameter + lastDiameter) / 2f).toInt()
        return (availableWidth - width) / 2 + kotlin.math.round(firstDiameter / 2f).toInt()
    }

    val maxFirstVisiblePage = count - NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT
    val windowOffset = (progress.coerceIn(0f, (count - 1).toFloat()) - 5f)
        .coerceIn(0f, maxFirstVisiblePage.toFloat())
    val lowerFirstVisiblePage = kotlin.math.floor(windowOffset).toInt()
    val upperFirstVisiblePage = minOf(lowerFirstVisiblePage + 1, maxFirstVisiblePage)
    val fraction = windowOffset - lowerFirstVisiblePage
    val lowerFirstCenter = windowFirstCenter(lowerFirstVisiblePage)
    val upperFirstCenter = windowFirstCenter(upperFirstVisiblePage)
    val dotCenters = IntArray(dots.size) { index ->
        val page = dots[index].pageIndex
        val lowerCenter = lowerFirstCenter + (page - lowerFirstVisiblePage) * centerSpacing
        val upperCenter = upperFirstCenter + (page - upperFirstVisiblePage) * centerSpacing
        kotlin.math.round(lowerCenter + (upperCenter - lowerCenter) * fraction).toInt()
    }
    return NexaPageIndicatorGeometry(dotCenters)
}

@androidx.compose.runtime.Composable
internal fun NexaPageIndicatorPrimitive(
    index: Int,
    selected: Boolean,
    diameterDp: Int,
    isSelectable: Boolean,
    onSelect: () -> Unit,
) {
    val dark = androidx.compose.foundation.isSystemInDarkTheme()
    val targetColor = if (selected && dark) {
        androidx.compose.ui.graphics.Color.White
    } else if (selected) {
        androidx.compose.ui.graphics.Color(__NEXA_DEFAULT_ACCENT_ARGB__)
    } else if (dark) {
        androidx.compose.ui.graphics.Color.White.copy(alpha = __NEXA_PAGE_INDICATOR_INACTIVE_OPACITY__.toFloat())
    } else {
        androidx.compose.ui.graphics.Color(0xFFD1D1D6)
    }
    val color = androidx.compose.animation.animateColorAsState(
        targetValue = targetColor,
        animationSpec = androidx.compose.animation.core.tween(durationMillis = 180),
        label = "page-indicator-color",
    ).value
    val size = androidx.compose.animation.core.animateDpAsState(
        targetValue = androidx.compose.ui.unit.Dp(diameterDp.toFloat()),
        animationSpec = androidx.compose.animation.core.tween(durationMillis = 180),
        label = "page-indicator-size",
    ).value
    androidx.compose.foundation.layout.Box(
        modifier = androidx.compose.ui.Modifier
            .size(androidx.compose.ui.unit.Dp(48f))
            .then(
                if (isSelectable) {
                    androidx.compose.ui.Modifier.semantics {
                        role = androidx.compose.ui.semantics.Role.Button
                        contentDescription = "Page " + (index + 1)
                        onClick(label = "Page " + (index + 1)) {
                            onSelect()
                            true
                        }
                    }
                } else {
                    androidx.compose.ui.Modifier.clearAndSetSemantics {}
                }
            ),
        contentAlignment = androidx.compose.ui.Alignment.Center,
    ) {
        androidx.compose.foundation.layout.Box(
            modifier = androidx.compose.ui.Modifier
                .size(size)
                .background(color, shape = androidx.compose.foundation.shape.CircleShape),
        )
    }
}


// nexa-codegen: NexaNavigationChrome
@androidx.compose.runtime.Composable
internal fun NexaNavigationChrome(
    identity: String,
    title: String,
    largeTitle: Boolean,
    centerTitle: Boolean,
    containerColor: androidx.compose.ui.graphics.Color,
    modifier: androidx.compose.ui.Modifier,
    navigationIcon: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {},
    actions: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {},
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    androidx.compose.runtime.key(identity) {
        val navigationTitleSlot = LocalNexaNavigationTitleSlot.current
        if (navigationTitleSlot != null) {
            androidx.compose.runtime.SideEffect {
                navigationTitleSlot.update(
                    identity = identity,
                    title = title,
                    largeTitle = largeTitle,
                    centerTitle = centerTitle,
                    leadingContent = navigationIcon,
                    trailingContent = actions,
                )
            }
            androidx.compose.runtime.DisposableEffect(navigationTitleSlot, identity) {
                onDispose { navigationTitleSlot.clear(identity) }
            }
            androidx.compose.foundation.layout.Column(modifier) {
                content(this@Column)
            }
        } else {
            NexaNavigationScaffold(
                title = title,
                largeTitle = largeTitle,
                centerTitle = centerTitle,
                showBackButton = false,
                onBack = {},
                containerColor = containerColor,
                modifier = modifier,
                leadingActions = navigationIcon,
                actions = actions,
                content = content,
            )
        }
    }
}

// nexa-codegen: NexaPageIndicatorRow
@androidx.compose.runtime.Composable
internal fun NexaPageIndicatorRow(
    pageCount: Int,
    currentPage: Int,
    pageProgress: () -> Float,
    onSelect: (Int) -> Unit,
) {
    val selectedPage = androidx.compose.runtime.rememberUpdatedState(currentPage)
    val selectPage = androidx.compose.runtime.rememberUpdatedState(onSelect)
    val currentProgress = androidx.compose.runtime.rememberUpdatedState(pageProgress)
    val dots = nexaPageIndicatorDots(pageCount, currentPage)
    val density = androidx.compose.ui.platform.LocalDensity.current.density
    val centerSpacingDp = (NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP + __NEXA_PAGE_INDICATOR_SPACING__.toFloat())
    val centerSpacing = kotlin.math.round(centerSpacingDp * density).toInt()
    val viewportWidth = nexaPageIndicatorViewportWidth(pageCount, centerSpacing, density)
    val viewportWidthDp = viewportWidth / density
    val rowHeightDp = 26f

    androidx.compose.foundation.layout.Box(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .height(androidx.compose.ui.unit.Dp(rowHeightDp)),
        contentAlignment = androidx.compose.ui.Alignment.Center,
    ) {
        androidx.compose.ui.layout.Layout(
            content = {
                dots.forEach { dot ->
                    androidx.compose.runtime.key(dot.pageIndex) {
                        NexaPageIndicatorPrimitive(
                            index = dot.pageIndex,
                            selected = currentPage == dot.pageIndex,
                            diameterDp = dot.diameterDp,
                            isSelectable = dot.isSelectable,
                        ) {
                            onSelect(dot.pageIndex)
                        }
                    }
                }
            },
            modifier = androidx.compose.ui.Modifier
                .width(androidx.compose.ui.unit.Dp(viewportWidthDp))
                .height(androidx.compose.ui.unit.Dp(rowHeightDp))
                .clip(androidx.compose.ui.graphics.RectangleShape)
                // Page targets overlap; resolve coordinate taps by visible dot center.
                .pointerInput(pageCount) {
                    detectTapGestures { tap ->
                        if (pageCount > 0) {
                            val currentDots = nexaPageIndicatorDots(pageCount, selectedPage.value)
                            val geometry = nexaPageIndicatorGeometry(
                                size.width,
                                pageCount,
                                currentProgress.value(),
                                currentDots,
                                centerSpacing,
                                density,
                            )
                            var nearestDot = 0
                            var nearestDistance = Float.POSITIVE_INFINITY
                            geometry.dotCenters.forEachIndexed { index, center ->
                                if (currentDots[index].isSelectable) {
                                    val distance = kotlin.math.abs(tap.x - center)
                                    if (distance < nearestDistance) {
                                        nearestDot = index
                                        nearestDistance = distance
                                    }
                                }
                            }
                            if (nearestDistance <= androidx.compose.ui.unit.Dp(24f).toPx()) {
                                selectPage.value(currentDots[nearestDot].pageIndex)
                            }
                        }
                    }
                },
        ) { measurables, constraints ->
            val targetSize = androidx.compose.ui.unit.Dp(48f).roundToPx()
            val rowHeight = androidx.compose.ui.unit.Dp(rowHeightDp).roundToPx()
            val currentDots = dots
            val geometry = nexaPageIndicatorGeometry(
                constraints.maxWidth,
                pageCount,
                currentProgress.value(),
                currentDots,
                centerSpacing,
                density,
            )
            val placeables = measurables.map { measurable ->
                measurable.measure(androidx.compose.ui.unit.Constraints.fixed(targetSize, targetSize))
            }
            layout(constraints.maxWidth, rowHeight) {
                placeables.forEachIndexed { index, placeable ->
                    placeable.place(
                        x = geometry.dotCenters[index] - targetSize / 2,
                        y = rowHeight / 2 - targetSize / 2,
                    )
                }
            }
        }
    }
}

// nexa-codegen: NexaPagePagerPrimitive
@androidx.compose.runtime.Composable
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
internal fun NexaPagePagerPrimitive(
    pageCount: Int,
    selectedIndex: Int,
    showIndicator: Boolean,
    onSelect: (Int) -> Unit,
    onProgress: ((Float) -> Unit)? = null,
    modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier,
    page: @androidx.compose.runtime.Composable (Int) -> Unit,
) {
    val pagerState = androidx.compose.foundation.pager.rememberPagerState(
        initialPage = selectedIndex.coerceIn(0, (pageCount - 1).coerceAtLeast(0)),
        pageCount = { pageCount },
    )
    val selection = androidx.compose.runtime.rememberUpdatedState(onSelect)
    val progress = androidx.compose.runtime.rememberUpdatedState(onProgress)
    val pageStateHolder = androidx.compose.runtime.saveable.rememberSaveableStateHolder()
    val pagerScope = androidx.compose.runtime.rememberCoroutineScope()
    val swipeRowGestureActive = androidx.compose.runtime.remember {
        androidx.compose.runtime.mutableStateOf(false)
    }
    androidx.compose.runtime.LaunchedEffect(selectedIndex, pageCount) {
        if (selectedIndex in 0 until pageCount && pagerState.settledPage != selectedIndex) {
            pagerState.animateScrollToPage(selectedIndex)
        }
    }
    androidx.compose.runtime.LaunchedEffect(pagerState.settledPage) {
        selection.value(pagerState.settledPage)
    }
    androidx.compose.runtime.LaunchedEffect(pagerState, pageCount, onProgress != null) {
        if (onProgress != null) {
            androidx.compose.runtime.snapshotFlow {
                (pagerState.currentPage.toFloat() + pagerState.currentPageOffsetFraction)
                    .coerceIn(0f, (pageCount - 1).coerceAtLeast(0).toFloat())
            }.collect { progress.value?.invoke(it) }
        }
    }
    val containerModifier = if (modifier == androidx.compose.ui.Modifier) {
        androidx.compose.ui.Modifier.fillMaxSize()
    } else {
        modifier.fillMaxWidth()
    }
    androidx.compose.foundation.layout.Column(modifier = containerModifier) {
        androidx.compose.foundation.pager.HorizontalPager(
            state = pagerState,
            key = { it },
            modifier = androidx.compose.ui.Modifier.weight(1f),
            overscrollEffect = null,
            userScrollEnabled = !swipeRowGestureActive.value,
            pageNestedScrollConnection = object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {},
        ) { index ->
            pageStateHolder.SaveableStateProvider(key = index) {
                androidx.compose.runtime.CompositionLocalProvider(
                    LocalNexaFastListSwipePagerLock provides swipeRowGestureActive,
                ) {
                    androidx.compose.foundation.layout.Box(
                        modifier = androidx.compose.ui.Modifier.fillMaxSize(),
                        contentAlignment = androidx.compose.ui.Alignment.Center,
                        propagateMinConstraints = true,
                    ) {
                        page(index)
                    }
                }
            }
        }
        if (showIndicator && pageCount > 1) {
            NexaPageIndicatorRow(
                pageCount = pageCount,
                currentPage = pagerState.currentPage,
                pageProgress = {
                    (pagerState.currentPage.toFloat() + pagerState.currentPageOffsetFraction)
                        .coerceIn(0f, (pageCount - 1).coerceAtLeast(0).toFloat())
                },
                onSelect = { index ->
                    pagerScope.launch { pagerState.animateScrollToPage(index) }
                },
            )
        }
    }
}
"#
);

/// The adaptive tab shell used by both release output and DevRuntime. Keep
/// the NavigationSuite setup and tint semantics here so dynamic tabs do not
/// grow a second Compose implementation.
const NEXA_APP_BOTTOM_BAR_PRIMITIVE: &str = r#"@androidx.compose.runtime.Composable
internal fun NexaAppBottomBarPrimitive(
    tint: androidx.compose.ui.graphics.Color?,
    hideWhenPushed: Boolean = false,
    minimizeOnScroll: Boolean = false,
    showNavigationSuite: Boolean = true,
    navigationSuiteItems: androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScope.(androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteItemColors?) -> Unit,
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    val itemColors = if (tint == null) {
        null
    } else {
        androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteDefaults.itemColors(
            navigationBarItemColors = androidx.compose.material3.NavigationBarItemDefaults.colors(
                selectedIconColor = tint,
                selectedTextColor = tint,
                indicatorColor = tint.copy(alpha = 0.12f),
            ),
            navigationRailItemColors = androidx.compose.material3.NavigationRailItemDefaults.colors(
                selectedIconColor = tint,
                selectedTextColor = tint,
                indicatorColor = tint.copy(alpha = 0.12f),
            ),
            navigationDrawerItemColors = androidx.compose.material3.NavigationDrawerItemDefaults.colors(
                selectedIconColor = tint,
                selectedTextColor = tint,
                selectedContainerColor = tint.copy(alpha = 0.12f),
            ),
        )
    }
    if (showNavigationSuite) {
        val scaffoldState = androidx.compose.material3.adaptive.navigationsuite.rememberNavigationSuiteScaffoldState()
        val isHiddenByPush = hideWhenPushed && LocalNexaNavigationStackDepth.current > 0
        val wasHiddenByPush = androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
        androidx.compose.runtime.LaunchedEffect(isHiddenByPush) {
            if (wasHiddenByPush.value && !isHiddenByPush) scaffoldState.show()
            wasHiddenByPush.value = isHiddenByPush
        }
        val scrollDirection = androidx.compose.runtime.remember { androidx.compose.runtime.mutableIntStateOf(0) }
        val scrollConnection = androidx.compose.runtime.remember(minimizeOnScroll, scrollDirection) {
            object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {
                private var lastDirection = 0

                override fun onPostScroll(
                    consumed: androidx.compose.ui.geometry.Offset,
                    available: androidx.compose.ui.geometry.Offset,
                    source: androidx.compose.ui.input.nestedscroll.NestedScrollSource,
                ): androidx.compose.ui.geometry.Offset {
                    if (minimizeOnScroll && source == androidx.compose.ui.input.nestedscroll.NestedScrollSource.UserInput) {
                        val direction = when {
                            consumed.y < -1f -> -1
                            consumed.y > 1f -> 1
                            else -> 0
                        }
                        if (direction != 0 && direction != lastDirection) {
                            lastDirection = direction
                            scrollDirection.intValue = direction
                        }
                    }
                    return androidx.compose.ui.geometry.Offset.Zero
                }
            }
        }
        androidx.compose.runtime.LaunchedEffect(scrollDirection.intValue) {
            if (minimizeOnScroll) {
                if (scrollDirection.intValue < 0) scaffoldState.hide()
                else if (scrollDirection.intValue > 0) scaffoldState.show()
            }
        }
        val scaffoldModifier = if (minimizeOnScroll) {
            androidx.compose.ui.Modifier.nestedScroll(scrollConnection)
        } else {
            androidx.compose.ui.Modifier
        }
        androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold(
            navigationSuiteItems = { navigationSuiteItems(itemColors) },
            modifier = scaffoldModifier,
            layoutType = if (isHiddenByPush) {
                androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteType.None
            } else {
                androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldDefaults.calculateFromAdaptiveInfo(
                    androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2(),
                )
            },
            state = scaffoldState,
            content = content,
        )
    } else {
        // The custom bar owns the navigation-bar inset. Its route content is
        // laid out above that inset, so nested Nexa safe-area consumers must
        // not reserve the same bottom space a second time.
        val parentSafeArea = LocalNexaSafeAreaContext.current
        val remainingSafeBottom = nexaSafeAreaDynamicInsets().bottom
        val consumedNavigationBar = remainingSafeBottom
        androidx.compose.runtime.CompositionLocalProvider(
            LocalNexaSafeAreaContext provides parentSafeArea.copy(
                consumed = parentSafeArea.consumed.offset(
                    NexaSafeAreaEdge.Bottom,
                    consumedNavigationBar,
                ),
            ),
            content = content,
        )
    }
}

"#;

const NEXA_FAST_LIST_ROW_PRIMITIVE: &str = r#"@androidx.compose.runtime.Composable
internal fun NexaFastListRowPrimitive(
    modifier: androidx.compose.ui.Modifier,
    horizontalAlignment: androidx.compose.ui.Alignment.Horizontal,
    verticalArrangement: androidx.compose.foundation.layout.Arrangement.Vertical = androidx.compose.foundation.layout.Arrangement.Center,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    NexaScrollContentResetPrimitive {
        androidx.compose.foundation.layout.Column(
            modifier = modifier.defaultMinSize(
                minHeight = androidx.compose.ui.unit.Dp(__NEXA_FAST_LIST_ROW_MIN_HEIGHT__.toFloat()),
            ),
            horizontalAlignment = horizontalAlignment,
            verticalArrangement = verticalArrangement,
            content = content,
        )
    }
}

"#;

const NEXA_HORIZONTAL_LIST_NESTED_SCROLL_PRIMITIVE: &str = r#"private object NexaHorizontalListScrollBoundary : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {
    override fun onPostScroll(
        consumed: androidx.compose.ui.geometry.Offset,
        available: androidx.compose.ui.geometry.Offset,
        source: androidx.compose.ui.input.nestedscroll.NestedScrollSource,
    ): androidx.compose.ui.geometry.Offset =
        if (source == androidx.compose.ui.input.nestedscroll.NestedScrollSource.UserInput && available.x != 0f) {
            androidx.compose.ui.geometry.Offset(available.x, 0f)
        } else {
            androidx.compose.ui.geometry.Offset.Zero
        }

    override suspend fun onPostFling(
        consumed: androidx.compose.ui.unit.Velocity,
        available: androidx.compose.ui.unit.Velocity,
    ): androidx.compose.ui.unit.Velocity = androidx.compose.ui.unit.Velocity(available.x, 0f)
}

"#;

const NEXA_NATIVE_LIST_PRIMITIVES: &str = r#"@androidx.compose.runtime.Composable
private fun nexaNativeListGroupedBackground(): androidx.compose.ui.graphics.Color =
    if (androidx.compose.material3.MaterialTheme.colorScheme.background == androidx.compose.ui.graphics.Color.Black) {
        androidx.compose.ui.graphics.Color.Black
    } else {
        androidx.compose.material3.MaterialTheme.colorScheme.surfaceVariant
    }

@androidx.compose.runtime.Composable
internal fun NexaNativeListContainerModifier(): androidx.compose.ui.Modifier =
    androidx.compose.ui.Modifier
        .fillMaxSize()
        .background(nexaNativeListGroupedBackground())
        .padding(
            horizontal = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_CONTAINER_HORIZONTAL_INSET__.toFloat()),
            vertical = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_CONTENT_VERTICAL_INSET__.toFloat()),
        )

@androidx.compose.runtime.Composable
internal fun NexaNativeListSectionHeaderPrimitive(
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    androidx.compose.foundation.layout.Column(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .background(nexaNativeListGroupedBackground())
            .padding(
                horizontal = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_SECTION_HEADER_HORIZONTAL_INSET__.toFloat()),
                vertical = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_SECTION_HEADER_VERTICAL_INSET__.toFloat()),
            ),
        content = content,
    )
}

@androidx.compose.runtime.Composable
internal fun NexaNativeListSectionSpacingPrimitive() {
    androidx.compose.foundation.layout.Spacer(
        modifier = androidx.compose.ui.Modifier.height(
            androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_SECTION_SPACING__.toFloat()),
        ),
    )
}

@androidx.compose.runtime.Composable
internal fun NexaNativeListRowPrimitive(
    position: Int,
    count: Int,
    content: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit,
) {
    val corner = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_ROW_CORNER_RADIUS__.toFloat())
    val shape = when {
        count <= 1 -> androidx.compose.foundation.shape.RoundedCornerShape(corner)
        position == 0 -> androidx.compose.foundation.shape.RoundedCornerShape(topStart = corner, topEnd = corner)
        position == count - 1 -> androidx.compose.foundation.shape.RoundedCornerShape(bottomStart = corner, bottomEnd = corner)
        else -> androidx.compose.foundation.shape.RoundedCornerShape(androidx.compose.ui.unit.Dp(0f))
    }
    val isDark = androidx.compose.material3.MaterialTheme.colorScheme.background == androidx.compose.ui.graphics.Color.Black
    androidx.compose.foundation.layout.Column(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            // Match the measured 52pt minimum row in iOS inset-grouped List.
            .heightIn(min = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_ROW_MIN_HEIGHT__.toFloat()))
            .clip(shape)
            .background(
                if (isDark) androidx.compose.ui.graphics.Color(__NEXA_FORM_DARK_SECTION_ARGB__)
                else androidx.compose.ui.graphics.Color(__NEXA_FORM_LIGHT_SECTION_ARGB__),
            )
            .padding(
                horizontal = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_ROW_HORIZONTAL_INSET__.toFloat()),
                vertical = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_ROW_VERTICAL_INSET__.toFloat()),
            ),
        content = content,
    )
}

@androidx.compose.runtime.Composable
internal fun NexaNativeListDividerPrimitive() {
    NexaSystemDividerPrimitive(
        startInset = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_DIVIDER_START_INSET__.toFloat()),
        endInset = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_DIVIDER_END_INSET__.toFloat()),
    )
}

"#;

const NEXA_FAST_LIST_REORDER_PRIMITIVE_SOURCE: &str = r##"package __NEXA_PACKAGE__

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.staggeredgrid.LazyStaggeredGridItemInfo
import androidx.compose.foundation.lazy.staggeredgrid.LazyStaggeredGridState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.roundToInt

// nexa-codegen: NexaFastListReorderState
@Stable
internal class NexaFastListReorderState(private val scope: CoroutineScope) {
    val activeIndex = mutableIntStateOf(-1)
    private val sourceIndex = mutableIntStateOf(-1)
    val settlingIndex = mutableIntStateOf(-1)
    val dragOffsetX = mutableFloatStateOf(0f)
    val dragOffset = mutableFloatStateOf(0f)
    val dragPointerX = mutableFloatStateOf(0f)
    val dragPointerY = mutableFloatStateOf(0f)
    val dragTouchX = mutableFloatStateOf(0f)
    val dragTouchY = mutableFloatStateOf(0f)
    private val settlingOffset = Animatable(Offset.Zero, Offset.VectorConverter)
    private var settlingJob: Job? = null
    private var settlingGeneration = 0
    private var draggedKey: Any? = null

    fun launchTask(block: suspend CoroutineScope.() -> Unit): Job = scope.launch(block = block)

    fun start(index: Int, key: Any?) {
        settlingGeneration++
        settlingJob?.cancel()
        settlingIndex.intValue = -1
        draggedKey = key
        dragOffsetX.floatValue = 0f
        dragOffset.floatValue = 0f
        dragPointerX.floatValue = 0f
        dragPointerY.floatValue = 0f
        dragTouchX.floatValue = 0f
        dragTouchY.floatValue = 0f
        sourceIndex.intValue = index
        activeIndex.intValue = index
    }

    fun dataIndexForPosition(position: Int): Int {
        val from = sourceIndex.intValue
        val to = activeIndex.intValue
        if (from < 0 || to < 0 || from == to) return position
        return when {
            from < to && position in from until to -> position + 1
            to < from && position > to && position <= from -> position - 1
            position == to -> from
            else -> position
        }
    }

    fun finishDrag() {
        val index = activeIndex.intValue
        sourceIndex.intValue = -1
        if (index < 0) return

        val offset = Offset(dragOffsetX.floatValue, dragOffset.floatValue)
        val generation = ++settlingGeneration
        settlingJob?.cancel()
        settlingJob = scope.launch {
            settlingOffset.snapTo(offset)
            if (generation != settlingGeneration) return@launch
            settlingIndex.intValue = index
            activeIndex.intValue = -1
            draggedKey = null
            try {
                settlingOffset.animateTo(
                    Offset.Zero,
                    animationSpec = spring(
                        stiffness = Spring.StiffnessMediumLow,
                        visibilityThreshold = Offset.VisibilityThreshold,
                    ),
                )
            } finally {
                if (generation == settlingGeneration) {
                    settlingJob = null
                    settlingIndex.intValue = -1
                    dragOffsetX.floatValue = 0f
                    dragOffset.floatValue = 0f
                }
            }
        }
    }

    fun settlingOffsetFor(index: Int): Offset =
        if (settlingIndex.intValue == index) settlingOffset.value else Offset.Zero

    fun activeKey(): Any? = draggedKey

    fun reset() {
        settlingGeneration++
        settlingJob?.cancel()
        settlingJob = null
        settlingIndex.intValue = -1
        sourceIndex.intValue = -1
        draggedKey = null
        dragOffsetX.floatValue = 0f
        dragOffset.floatValue = 0f
        dragPointerX.floatValue = 0f
        dragPointerY.floatValue = 0f
        dragTouchX.floatValue = 0f
        dragTouchY.floatValue = 0f
        activeIndex.intValue = -1
    }
}

// nexa-codegen: NexaFastStaggeredGridReorderableItem
@Composable
internal fun NexaFastStaggeredGridReorderableItem(
    modifier: Modifier,
    index: Int,
    itemCount: Int,
    listState: LazyStaggeredGridState,
    reorderState: NexaFastListReorderState,
    enabled: Boolean,
    onMove: (Int, Int) -> Unit,
    content: @Composable () -> Unit,
) {
    val currentIndex = rememberUpdatedState(index)
    val currentItemCount = rememberUpdatedState(itemCount)
    val currentOnMove = rememberUpdatedState(onMove)
    val density = LocalDensity.current
    val autoScrollEdgePx = with(density) { 72.dp.toPx() }
    val maxAutoScrollSpeedPx = with(density) { 720.dp.toPx() }

    Box(
        modifier = modifier
            .fillMaxWidth()
            .pointerInput(reorderState, enabled, listState, autoScrollEdgePx, maxAutoScrollSpeedPx) {
                if (!enabled) return@pointerInput

                var source = -1
                var initialSource = -1
                var sourceKey: Any? = null
                var autoScrollJob: Job? = null
                var touchX = 0f
                var touchY = 0f
                var pointerX = 0f
                var pointerY = 0f

                fun targetUnderDraggedItem(
                    visible: List<LazyStaggeredGridItemInfo>,
                    dragged: LazyStaggeredGridItemInfo,
                ): Int {
                    val count = currentItemCount.value
                    if (dragged.index != source || dragged.index !in 0 until count) return -1

                    val left = pointerX - touchX
                    val top = pointerY - touchY
                    val right = left + dragged.size.width
                    val bottom = top + dragged.size.height
                    var target = -1
                    var nearestDistance = Float.MAX_VALUE

                    for (candidate in visible) {
                        if (candidate.key == sourceKey || candidate.index !in 0 until count) continue
                        val centerX = candidate.offset.x + candidate.size.width / 2f
                        val centerY = candidate.offset.y + candidate.size.height / 2f
                        if (centerX < left || centerX > right || centerY < top || centerY > bottom) continue

                        val dx = centerX - pointerX
                        val dy = centerY - pointerY
                        val distance = dx * dx + dy * dy
                        if (distance < nearestDistance) {
                            nearestDistance = distance
                            target = candidate.index
                        }
                    }
                    return target
                }

                fun updateDraggedItemPosition() {
                    if (source < 0) return
                    val visible = listState.layoutInfo.visibleItemsInfo
                    val dragged = visible.firstOrNull { it.key == sourceKey } ?: return
                    reorderState.dragOffsetX.floatValue = pointerX - dragged.offset.x - touchX
                    reorderState.dragOffset.floatValue = pointerY - dragged.offset.y - touchY

                    val target = targetUnderDraggedItem(visible, dragged)
                    if (target >= 0 && target != source) {
                        source = target
                        reorderState.activeIndex.intValue = target
                    }
                }

                fun stopAutoScroll() {
                    autoScrollJob?.cancel()
                    autoScrollJob = null
                }

                fun updateAutoScroll() {
                    if (source < 0) return
                    val layout = listState.layoutInfo
                    val viewportHeight = (layout.viewportEndOffset - layout.viewportStartOffset).toFloat()
                    val edgeSize = minOf(autoScrollEdgePx, viewportHeight / 3f)
                    if (edgeSize <= 0f) return
                    val nearEdge = pointerY < layout.viewportStartOffset + edgeSize ||
                        pointerY > layout.viewportEndOffset - edgeSize
                    if (!nearEdge) {
                        stopAutoScroll()
                        return
                    }
                    if (autoScrollJob?.isActive == true) return

                    autoScrollJob = reorderState.launchTask {
                        var previousFrame = androidx.compose.runtime.withFrameNanos { it }
                        while (source >= 0) {
                            val frameTime = androidx.compose.runtime.withFrameNanos { it }
                            val deltaSeconds =
                                ((frameTime - previousFrame) / 1_000_000_000f).coerceIn(0f, 0.05f)
                            previousFrame = frameTime

                            val currentLayout = listState.layoutInfo
                            val currentViewportHeight =
                                (currentLayout.viewportEndOffset - currentLayout.viewportStartOffset).toFloat()
                            val currentEdgeSize = minOf(autoScrollEdgePx, currentViewportHeight / 3f)
                            if (currentEdgeSize <= 0f) return@launchTask

                            val scrollFraction = when {
                                pointerY < currentLayout.viewportStartOffset + currentEdgeSize ->
                                    -((currentLayout.viewportStartOffset + currentEdgeSize - pointerY) /
                                        currentEdgeSize).coerceIn(0f, 1f)
                                pointerY > currentLayout.viewportEndOffset - currentEdgeSize ->
                                    ((pointerY - (currentLayout.viewportEndOffset - currentEdgeSize)) /
                                        currentEdgeSize).coerceIn(0f, 1f)
                                else -> return@launchTask
                            }
                            val scrollDelta = maxAutoScrollSpeedPx * scrollFraction * deltaSeconds
                            if (abs(scrollDelta) < 0.5f) continue
                            if (abs(listState.scrollBy(scrollDelta)) < 0.5f) return@launchTask

                            updateDraggedItemPosition()
                        }
                    }
                }

                try {
                    detectDragGesturesAfterLongPress(
                        onDragStart = { touch ->
                            val index = currentIndex.value
                            val item = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.index == index }
                            if (item != null && index in 0 until currentItemCount.value &&
                                reorderState.activeIndex.intValue < 0
                            ) {
                                source = index
                                initialSource = index
                                sourceKey = item.key
                                touchX = touch.x
                                touchY = touch.y
                                pointerX = item.offset.x + touchX
                                pointerY = item.offset.y + touchY
                                reorderState.start(source, sourceKey)
                                reorderState.dragTouchX.floatValue = touchX
                                reorderState.dragTouchY.floatValue = touchY
                                reorderState.dragPointerX.floatValue = pointerX
                                reorderState.dragPointerY.floatValue = pointerY
                                updateAutoScroll()
                            }
                        },
                        onDrag = { change, amount ->
                            if (source >= 0) {
                                change.consume()
                                pointerX += amount.x
                                pointerY += amount.y
                                reorderState.dragPointerX.floatValue = pointerX
                                reorderState.dragPointerY.floatValue = pointerY
                                updateDraggedItemPosition()
                                updateAutoScroll()
                            }
                        },
                        onDragEnd = {
                            if (source >= 0) {
                                stopAutoScroll()
                                listState.layoutInfo.visibleItemsInfo.firstOrNull {
                                    it.key == sourceKey && it.index == source
                                }?.let { dragged ->
                                    reorderState.dragOffsetX.floatValue = pointerX - dragged.offset.x - touchX
                                    reorderState.dragOffset.floatValue = pointerY - dragged.offset.y - touchY
                                }
                                if (initialSource >= 0 && source != initialSource) {
                                    currentOnMove.value(initialSource, source)
                                }
                                source = -1
                                initialSource = -1
                                sourceKey = null
                                reorderState.finishDrag()
                            }
                        },
                        onDragCancel = {
                            if (source >= 0) {
                                stopAutoScroll()
                                listState.layoutInfo.visibleItemsInfo.firstOrNull {
                                    it.key == sourceKey && it.index == source
                                }?.let { dragged ->
                                    reorderState.dragOffsetX.floatValue = pointerX - dragged.offset.x - touchX
                                    reorderState.dragOffset.floatValue = pointerY - dragged.offset.y - touchY
                                }
                                if (initialSource >= 0 && source != initialSource) {
                                    currentOnMove.value(initialSource, source)
                                }
                                source = -1
                                initialSource = -1
                                sourceKey = null
                                reorderState.finishDrag()
                            }
                        },
                    )
                } finally {
                    stopAutoScroll()
                    if (source >= 0) reorderState.reset()
                }
            }
            .graphicsLayer {
                val dragging = reorderState.activeIndex.intValue == index
                val settling = reorderState.settlingOffsetFor(index)
                val draggedItem = if (dragging) {
                    val key = reorderState.activeKey()
                    listState.layoutInfo.visibleItemsInfo.firstOrNull { it.key == key }
                } else {
                    null
                }
                translationX = if (draggedItem != null) {
                    reorderState.dragPointerX.floatValue - draggedItem.offset.x - reorderState.dragTouchX.floatValue
                } else if (dragging) {
                    reorderState.dragOffsetX.floatValue
                } else {
                    settling.x
                }
                translationY = if (draggedItem != null) {
                    reorderState.dragPointerY.floatValue - draggedItem.offset.y - reorderState.dragTouchY.floatValue
                } else if (dragging) {
                    reorderState.dragOffset.floatValue
                } else {
                    settling.y
                }
            }
            .zIndex(if (reorderState.activeIndex.intValue == index || reorderState.settlingIndex.intValue == index) 1f else 0f),
    ) {
        content()
    }
}

@Composable
internal fun rememberNexaFastListReorderState(): NexaFastListReorderState {
    val scope = rememberCoroutineScope()
    return remember(scope) { NexaFastListReorderState(scope) }
}

// nexa-codegen: NexaFastListReorderableItem
@Composable
internal fun NexaFastListReorderableItem(
    modifier: Modifier,
    index: Int,
    itemCount: Int,
    listState: LazyListState,
    reorderState: NexaFastListReorderState,
    enabled: Boolean,
    listIndexOffset: Int = 0,
    onMove: (Int, Int) -> Unit,
    content: @Composable () -> Unit,
) {
    val currentIndex = rememberUpdatedState(index)
    val currentItemCount = rememberUpdatedState(itemCount)
    val currentOnMove = rememberUpdatedState(onMove)

    Box(
        modifier = modifier
            .fillMaxWidth()
            .pointerInput(reorderState, enabled, listState, listIndexOffset) {
                if (!enabled) return@pointerInput

                detectDragGesturesAfterLongPress(
                    onDragStart = {
                        val startIndex = currentIndex.value
                        val item = listState.layoutInfo.visibleItemsInfo.firstOrNull {
                            it.index == startIndex + listIndexOffset
                        }
                        if (item != null && startIndex in 0 until currentItemCount.value) {
                            reorderState.start(startIndex, item.key)
                        }
                    },
                    onDrag = { change, dragAmount ->
                        val source = reorderState.activeIndex.intValue
                        if (source >= 0) {
                            change.consume()
                            reorderState.dragOffset.floatValue += dragAmount.y

                            val visibleItems = listState.layoutInfo.visibleItemsInfo
                            val key = reorderState.activeKey()
                            val draggedItem = visibleItems.firstOrNull {
                                it.key == key && it.index == source + listIndexOffset
                            }
                            if (draggedItem != null) {
                                val draggedCenter = draggedItem.offset + draggedItem.size / 2 +
                                    reorderState.dragOffset.floatValue.roundToInt()
                                var targetIndex = -1
                                var targetCenter = 0
                                var targetDistance = Int.MAX_VALUE

                                for (item in visibleItems) {
                                    val candidateIndex = item.index - listIndexOffset
                                    if (candidateIndex !in 0 until currentItemCount.value) continue

                                    val itemCenter = item.offset + item.size / 2
                                    val distance = abs(itemCenter - draggedCenter)
                                    if (distance < targetDistance) {
                                        targetDistance = distance
                                        targetCenter = itemCenter
                                        targetIndex = candidateIndex
                                    }
                                }

                                if (targetIndex >= 0 && targetIndex != source) {
                                    val sourceCenter = draggedItem.offset + draggedItem.size / 2
                                    reorderState.dragOffset.floatValue -= (targetCenter - sourceCenter)
                                    currentOnMove.value(source, targetIndex)
                                    reorderState.activeIndex.intValue = targetIndex
                                }
                            }
                        }
                    },
                    onDragEnd = {
                        reorderState.finishDrag()
                    },
                    onDragCancel = {
                        reorderState.finishDrag()
                    },
                )
            }
            .graphicsLayer {
                val dragging = reorderState.activeIndex.intValue == index
                val settling = reorderState.settlingOffsetFor(index)
                translationY = if (dragging) reorderState.dragOffset.floatValue else settling.y
            }
            .zIndex(if (reorderState.activeIndex.intValue == index || reorderState.settlingIndex.intValue == index) 1f else 0f),
    ) {
        content()
    }
}
"##;

fn fast_list_reorder_primitive_body() -> &'static str {
    NEXA_FAST_LIST_REORDER_PRIMITIVE_SOURCE
        .split_once("// nexa-codegen: NexaFastListReorderState\n")
        .map(|(_, body)| body)
        .unwrap_or_default()
}

const NEXA_FAST_LIST_SWIPE_PRIMITIVE_SOURCE: &str = r##"package __NEXA_PACKAGE__

import androidx.compose.foundation.gestures.anchoredDraggable
import androidx.compose.foundation.gestures.animateTo
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.snapTo
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.roundToInt

// nexa-codegen: NexaFastListSwipePrimitive
internal enum class NexaFastListSwipeEdge { Leading, Trailing }

private enum class NexaFastListSwipePosition { Closed, Open, FullSwipe }

private class NexaFastListOpenSwipe(private val scope: CoroutineScope) {
    private var opened: androidx.compose.foundation.gestures.AnchoredDraggableState<NexaFastListSwipePosition>? = null

    fun open(row: androidx.compose.foundation.gestures.AnchoredDraggableState<NexaFastListSwipePosition>) {
        closeOther(row)
        opened = row
    }

    fun closeOther(row: androidx.compose.foundation.gestures.AnchoredDraggableState<NexaFastListSwipePosition>) {
        val previous = opened ?: return
        if (previous === row) return
        opened = null
        scope.launch { previous.animateTo(NexaFastListSwipePosition.Closed) }
    }

    fun forget(row: androidx.compose.foundation.gestures.AnchoredDraggableState<NexaFastListSwipePosition>) {
        if (opened === row) opened = null
    }
}

private val LocalNexaFastListOpenSwipe =
    androidx.compose.runtime.staticCompositionLocalOf<NexaFastListOpenSwipe?> { null }

@androidx.compose.runtime.Composable
internal fun NexaFastListSwipeGroup(content: @androidx.compose.runtime.Composable () -> Unit) {
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val group = androidx.compose.runtime.remember(scope) { NexaFastListOpenSwipe(scope) }
    androidx.compose.runtime.CompositionLocalProvider(LocalNexaFastListOpenSwipe provides group, content = content)
}

@androidx.compose.runtime.Composable
internal fun NexaFastListSwipePrimitive(
    resetKey: Any?,
    edge: NexaFastListSwipeEdge,
    allowsFullSwipe: Boolean,
    onFullSwipe: (() -> Unit)? = null,
    backgroundContent: @androidx.compose.runtime.Composable androidx.compose.foundation.layout.RowScope.() -> Unit,
    content: @androidx.compose.runtime.Composable () -> Unit,
) {
    val state = androidx.compose.runtime.remember(resetKey, edge) {
        androidx.compose.foundation.gestures.AnchoredDraggableState(NexaFastListSwipePosition.Closed)
    }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val latestOnFullSwipe = androidx.compose.runtime.rememberUpdatedState(onFullSwipe)
    val direction = if (edge == NexaFastListSwipeEdge.Leading) 1 else -1
    val widths = androidx.compose.runtime.remember { IntArray(2) }
    fun updateAnchors() {
        val rowWidth = widths[0]
        val actionWidth = widths[1].coerceAtMost(rowWidth)
        state.updateAnchors(
            androidx.compose.foundation.gestures.DraggableAnchors {
                NexaFastListSwipePosition.Closed at 0f
                if (actionWidth > 0) {
                    NexaFastListSwipePosition.Open at (direction * actionWidth).toFloat()
                    if (allowsFullSwipe && rowWidth > actionWidth) {
                        NexaFastListSwipePosition.FullSwipe at (direction * rowWidth).toFloat()
                    }
                }
            },
        )
    }

    val closeSwipe: () -> Unit = androidx.compose.runtime.remember(state, scope) {
        {
            scope.launch { state.animateTo(NexaFastListSwipePosition.Closed) }
            Unit
        }
    }
    androidx.compose.runtime.LaunchedEffect(state, allowsFullSwipe) {
        updateAnchors()
        if (allowsFullSwipe) {
            androidx.compose.runtime.snapshotFlow { state.settledValue }.collect { position ->
                if (position == NexaFastListSwipePosition.FullSwipe) {
                    state.snapTo(NexaFastListSwipePosition.Closed)
                    latestOnFullSwipe.value?.invoke()
                }
            }
        }
    }

    val layoutDirection = androidx.compose.ui.platform.LocalLayoutDirection.current
    val physicalDirection = if (layoutDirection == androidx.compose.ui.unit.LayoutDirection.Ltr) direction else -direction
    val pagerLock = LocalNexaFastListSwipePagerLock.current
    val openSwipe = LocalNexaFastListOpenSwipe.current
    val swipeGesture = if (pagerLock == null && openSwipe == null) androidx.compose.ui.Modifier else {
        androidx.compose.ui.Modifier.pointerInput(pagerLock, openSwipe, state, physicalDirection) {
            awaitEachGesture {
                val down = awaitFirstDown(
                    requireUnconsumed = false,
                    pass = androidx.compose.ui.input.pointer.PointerEventPass.Initial,
                )
                openSwipe?.closeOther(state)
                if (pagerLock == null) return@awaitEachGesture
                var locked = false
                try {
                    while (true) {
                        val change = awaitPointerEvent(androidx.compose.ui.input.pointer.PointerEventPass.Initial)
                            .changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed) break
                        val movement = change.position - down.position
                        if (!locked && abs(movement.x) > viewConfiguration.touchSlop && abs(movement.x) > abs(movement.y)) {
                            val opening = movement.x * physicalDirection > 0
                            val open = state.settledValue != NexaFastListSwipePosition.Closed
                            if (opening || open) {
                                pagerLock.value = true
                                locked = true
                            }
                        }
                    }
                } finally {
                    if (locked) pagerLock.value = false
                }
            }
        }
    }

    val isOpen = state.settledValue == NexaFastListSwipePosition.Open
    if (isOpen && openSwipe != null) {
        androidx.compose.runtime.DisposableEffect(openSwipe, state) {
            openSwipe.open(state)
            onDispose { openSwipe.forget(state) }
        }
    }
    androidx.compose.foundation.layout.Box(
        modifier = androidx.compose.ui.Modifier
            .fillMaxWidth()
            .clipToBounds()
            .onSizeChanged { size ->
                widths[0] = size.width
                updateAnchors()
            }
            .then(swipeGesture)
            .anchoredDraggable(state, androidx.compose.foundation.gestures.Orientation.Horizontal)
            .semantics {
                val action = if (isOpen) {
                    androidx.compose.ui.semantics.CustomAccessibilityAction("Close row actions") {
                        closeSwipe()
                        true
                    }
                } else {
                    androidx.compose.ui.semantics.CustomAccessibilityAction("Show row actions") {
                        scope.launch { state.animateTo(NexaFastListSwipePosition.Open) }
                        true
                    }
                }
                customActions = listOf(action)
            },
    ) {
        androidx.compose.ui.layout.Layout(
            modifier = androidx.compose.ui.Modifier.matchParentSize().drawWithContent {
                val reveal = abs(state.offset.takeIf(Float::isFinite) ?: 0f)
                if (reveal > 0f) {
                    if (physicalDirection > 0) {
                        clipRect(right = reveal) { this@drawWithContent.drawContent() }
                    } else {
                        clipRect(left = size.width - reveal) { this@drawWithContent.drawContent() }
                    }
                }
            },
            content = {
                androidx.compose.runtime.CompositionLocalProvider(LocalNexaFastListSwipeClose provides closeSwipe) {
                    androidx.compose.foundation.layout.Row(
                        modifier = androidx.compose.ui.Modifier.onSizeChanged { size ->
                            widths[1] = size.width
                            updateAnchors()
                        }.then(
                            if (isOpen) androidx.compose.ui.Modifier else androidx.compose.ui.Modifier.clearAndSetSemantics { },
                        ),
                        verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                        content = backgroundContent,
                    )
                }
            },
        ) { measurables, constraints ->
            val actions = measurables.single().measure(constraints.copy(minWidth = 0, minHeight = 0))
            val x = if (edge == NexaFastListSwipeEdge.Leading) 0 else constraints.maxWidth - actions.width
            layout(constraints.maxWidth, constraints.maxHeight) {
                // Unplaced actions cannot receive touches through a closed row.
                if (state.offset.isFinite() && state.offset != 0f) {
                    actions.placeRelative(x, (constraints.maxHeight - actions.height) / 2)
                }
            }
        }
        androidx.compose.foundation.layout.Box(
            modifier = androidx.compose.ui.Modifier.fillMaxWidth().offset {
                val offset = state.offset.takeIf(Float::isFinite) ?: 0f
                androidx.compose.ui.unit.IntOffset(offset.roundToInt(), 0)
            },
        ) {
            content()
        }
    }
}
"##;

fn fast_list_swipe_primitive_body() -> &'static str {
    NEXA_FAST_LIST_SWIPE_PRIMITIVE_SOURCE
        .split_once("// nexa-codegen: NexaFastListSwipePrimitive\n")
        .map(|(_, body)| body)
        .unwrap_or_default()
}

#[cfg(test)]
fn shared_component_primitives() -> String {
    shared_component_primitives_with_wave(false, false)
}

fn shared_component_primitives_with_wave(
    uses_android_wave: bool,
    uses_android_wave_ring: bool,
) -> String {
    let qualified_scheme = |dark| {
        nexa_codegen::design_system::kotlin_color_scheme(dark)
            .replace(
                "darkColorScheme(",
                "androidx.compose.material3.darkColorScheme(",
            )
            .replace(
                "lightColorScheme(",
                "androidx.compose.material3.lightColorScheme(",
            )
            .replace("Color(", "androidx.compose.ui.graphics.Color(")
            .replace("Color.White", "androidx.compose.ui.graphics.Color.White")
    };
    let wave_parameter = if uses_android_wave {
        "androidWave: Boolean = false,"
    } else {
        ""
    };
    let square_progress_canvas_condition = if uses_android_wave {
        "cornerRadius == 0f && !androidWave"
    } else {
        "cornerRadius == 0f"
    };
    let wave_indeterminate_indicator = if uses_android_wave {
        r##"if (androidWave) {
        androidx.compose.material3.LinearWavyProgressIndicator(
            modifier = modifier,
            color = indicatorColor,
            trackColor = indicatorTrackColor,
        )
    } else {
        androidx.compose.material3.LinearProgressIndicator(
            modifier = modifier,
            color = indicatorColor,
            trackColor = indicatorTrackColor,
        )
    }"##
    } else {
        r##"androidx.compose.material3.LinearProgressIndicator(
        modifier = modifier,
        color = indicatorColor,
        trackColor = indicatorTrackColor,
    )"##
    };
    let wave_determinate_indicator = if uses_android_wave {
        r##"if (androidWave) {
        androidx.compose.material3.LinearWavyProgressIndicator(
            progress = { normalizedProgress },
            modifier = modifier,
            color = indicatorColor,
            trackColor = indicatorTrackColor,
        )
    } else {
        androidx.compose.material3.LinearProgressIndicator(
            progress = { normalizedProgress },
            modifier = modifier,
            color = indicatorColor,
            trackColor = indicatorTrackColor,
            drawStopIndicator = {},
        )
    }"##
    } else {
        r##"androidx.compose.material3.LinearProgressIndicator(
        progress = { normalizedProgress },
        modifier = modifier,
        color = indicatorColor,
        trackColor = indicatorTrackColor,
        drawStopIndicator = {},
    )"##
    };
    let wave_ring_parameter = if uses_android_wave_ring {
        "androidWave: Boolean = false,"
    } else {
        ""
    };
    let wave_ring_opt_in = if uses_android_wave_ring {
        "@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)\n"
    } else {
        ""
    };
    let wave_ring_indicator = if uses_android_wave_ring {
        r##"if (androidWave) {
        val density = androidx.compose.ui.platform.LocalDensity.current
        val stroke = androidx.compose.runtime.remember(indicatorThickness, density) {
            androidx.compose.ui.graphics.drawscope.Stroke(
                width = with(density) { indicatorThickness.dp.toPx() },
                cap = androidx.compose.ui.graphics.StrokeCap.Round,
            )
        }
        if (normalizedProgress == null) {
            androidx.compose.material3.CircularWavyProgressIndicator(
                modifier = semanticsModifier,
                color = indicatorColor,
                trackColor = indicatorTrackColor,
                stroke = stroke,
                trackStroke = stroke,
            )
        } else {
            androidx.compose.material3.CircularWavyProgressIndicator(
                progress = { normalizedProgress },
                modifier = semanticsModifier,
                color = indicatorColor,
                trackColor = indicatorTrackColor,
                stroke = stroke,
                trackStroke = stroke,
            )
        }
    } else if (normalizedProgress == null) {
        androidx.compose.material3.CircularProgressIndicator(
            modifier = semanticsModifier,
            color = indicatorColor,
            trackColor = indicatorTrackColor,
            strokeWidth = indicatorThickness.dp,
        )
    } else {
        androidx.compose.material3.CircularProgressIndicator(
            progress = { normalizedProgress },
            modifier = semanticsModifier,
            color = indicatorColor,
            trackColor = indicatorTrackColor,
            strokeWidth = indicatorThickness.dp,
        )
    }"##
    } else {
        r##"if (normalizedProgress == null) {
        androidx.compose.material3.CircularProgressIndicator(
            modifier = semanticsModifier,
            color = indicatorColor,
            trackColor = indicatorTrackColor,
            strokeWidth = indicatorThickness.dp,
        )
    } else {
        androidx.compose.material3.CircularProgressIndicator(
            progress = { normalizedProgress },
            modifier = semanticsModifier,
            color = indicatorColor,
            trackColor = indicatorTrackColor,
            strokeWidth = indicatorThickness.dp,
        )
    }"##
    };
    let source = NEXA_SHARED_COMPONENT_PRIMITIVES
        .replace("__NEXA_DARK_COLOR_SCHEME__", &qualified_scheme(true))
        .replace("__NEXA_LIGHT_COLOR_SCHEME__", &qualified_scheme(false))
        .replace("__NEXA_ANDROID_WAVE_PARAMETER__", wave_parameter)
        .replace(
            "__NEXA_ANDROID_WAVE_INDETERMINATE_INDICATOR__",
            wave_indeterminate_indicator,
        )
        .replace(
            "__NEXA_ANDROID_WAVE_DETERMINATE_INDICATOR__",
            wave_determinate_indicator,
        )
        .replace(
            "__NEXA_ANDROID_SQUARE_PROGRESS_CANVAS_CONDITION__",
            square_progress_canvas_condition,
        )
        .replace("__NEXA_ANDROID_WAVE_RING_PARAMETER__", wave_ring_parameter)
        .replace("__NEXA_ANDROID_WAVE_RING_INDICATOR__", wave_ring_indicator)
        .replace("__NEXA_ANDROID_WAVE_RING_OPT_IN__", wave_ring_opt_in);
    let tokens = [
        (
            "__NEXA_BUTTON_LOADING_INDICATOR_SIZE__",
            nexa_codegen::design_system::BUTTON_LOADING_INDICATOR_SIZE.to_string(),
        ),
        (
            "__NEXA_BUTTON_LARGE_MIN_HEIGHT__",
            nexa_codegen::design_system::BUTTON_LARGE_MIN_HEIGHT.to_string(),
        ),
        (
            "__NEXA_BUTTON_MIN_TAP_TARGET__",
            nexa_codegen::design_system::BUTTON_MIN_TAP_TARGET.to_string(),
        ),
        (
            "__NEXA_BUTTON_MIN_WIDTH__",
            nexa_codegen::design_system::BUTTON_MIN_WIDTH.to_string(),
        ),
        (
            "__NEXA_BUTTON_SMALL_HORIZONTAL_PADDING__",
            nexa_codegen::design_system::BUTTON_SMALL_HORIZONTAL_PADDING.to_string(),
        ),
        (
            "__NEXA_BUTTON_SMALL_VERTICAL_PADDING__",
            nexa_codegen::design_system::BUTTON_SMALL_VERTICAL_PADDING.to_string(),
        ),
        (
            "__NEXA_BUTTON_LARGE_HORIZONTAL_PADDING__",
            nexa_codegen::design_system::BUTTON_LARGE_HORIZONTAL_PADDING.to_string(),
        ),
        (
            "__NEXA_BUTTON_LARGE_VERTICAL_PADDING__",
            nexa_codegen::design_system::BUTTON_LARGE_VERTICAL_PADDING.to_string(),
        ),
        (
            "__NEXA_BUTTON_DEFAULT_HORIZONTAL_PADDING__",
            nexa_codegen::design_system::BUTTON_DEFAULT_HORIZONTAL_PADDING.to_string(),
        ),
        (
            "__NEXA_BUTTON_LABELED_ICON_HORIZONTAL_PADDING__",
            nexa_codegen::design_system::BUTTON_LABELED_ICON_HORIZONTAL_PADDING.to_string(),
        ),
        (
            "__NEXA_BUTTON_DEFAULT_VERTICAL_PADDING__",
            nexa_codegen::design_system::BUTTON_DEFAULT_VERTICAL_PADDING.to_string(),
        ),
        (
            "__NEXA_MATERIAL_ICON_SIZE_SCALE__",
            nexa_codegen::design_system::MATERIAL_ICON_SIZE_SCALE.to_string(),
        ),
        (
            "__NEXA_PICKER_ICON_SIZE__",
            nexa_codegen::design_system::PICKER_ICON_SIZE.to_string(),
        ),
        (
            "__NEXA_PICKER_ICON_TRIGGER_MIN_SIZE__",
            nexa_codegen::design_system::PICKER_ICON_TRIGGER_MIN_SIZE.to_string(),
        ),
        (
            "__NEXA_ICON_LABEL_SPACING__",
            nexa_codegen::design_system::ICON_LABEL_SPACING.to_string(),
        ),
        (
            "__NEXA_DEFAULT_BODY_FONT_SIZE__",
            nexa_codegen::design_system::DEFAULT_BODY_FONT_SIZE.to_string(),
        ),
        (
            "__NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__",
            nexa_codegen::design_system::DEFAULT_LINE_HEIGHT_MULTIPLIER.to_string(),
        ),
        (
            "__NEXA_FORM_SECTION_HORIZONTAL_INSET__",
            nexa_codegen::design_system::FORM_SECTION_HORIZONTAL_INSET.to_string(),
        ),
        (
            "__NEXA_FORM_SECTION_HEADER_INSET__",
            nexa_codegen::design_system::FORM_SECTION_HEADER_INSET.to_string(),
        ),
        (
            "__NEXA_FORM_SECTION_BOTTOM_PADDING__",
            nexa_codegen::design_system::FORM_SECTION_BOTTOM_PADDING.to_string(),
        ),
        (
            "__NEXA_FORM_DIVIDER_START_INSET__",
            nexa_codegen::design_system::FORM_DIVIDER_START_INSET.to_string(),
        ),
        (
            "__NEXA_FORM_DIVIDER_END_INSET__",
            nexa_codegen::design_system::FORM_DIVIDER_END_INSET.to_string(),
        ),
        (
            "__NEXA_FORM_FOOTER_START_INSET__",
            nexa_codegen::design_system::FORM_FOOTER_START_INSET.to_string(),
        ),
        (
            "__NEXA_FORM_FOOTER_FONT_SIZE__",
            nexa_codegen::design_system::FORM_FOOTER_FONT_SIZE.to_string(),
        ),
        (
            "__NEXA_FORM_DARK_SECTION_ARGB__",
            format!(
                "0x{:08X}",
                nexa_codegen::design_system::FORM_DARK_SECTION_ARGB
            ),
        ),
        (
            "__NEXA_FORM_LIGHT_SECTION_ARGB__",
            format!(
                "0x{:08X}",
                nexa_codegen::design_system::FORM_LIGHT_SECTION_ARGB
            ),
        ),
        (
            "__NEXA_SYSTEM_SEPARATOR_DARK_ARGB__",
            format!(
                "0x{:08X}",
                nexa_codegen::design_system::SYSTEM_SEPARATOR_DARK_ARGB
            ),
        ),
        (
            "__NEXA_SYSTEM_SEPARATOR_LIGHT_ARGB__",
            format!(
                "0x{:08X}",
                nexa_codegen::design_system::SYSTEM_SEPARATOR_LIGHT_ARGB
            ),
        ),
        (
            "__NEXA_PAGE_INDICATOR_SELECTED_SIZE__",
            nexa_codegen::design_system::PAGE_INDICATOR_SELECTED_SIZE.to_string(),
        ),
        (
            "__NEXA_PAGE_INDICATOR_UNSELECTED_SIZE__",
            nexa_codegen::design_system::PAGE_INDICATOR_UNSELECTED_SIZE.to_string(),
        ),
        (
            "__NEXA_PAGE_INDICATOR_SPACING__",
            nexa_codegen::design_system::PAGE_INDICATOR_SPACING.to_string(),
        ),
        (
            "__NEXA_PAGE_INDICATOR_BOTTOM_INSET__",
            nexa_codegen::design_system::PAGE_INDICATOR_BOTTOM_INSET.to_string(),
        ),
        (
            "__NEXA_MUTED_TEXT_ARGB__",
            format!("0x{:08X}", nexa_codegen::design_system::MUTED_TEXT_ARGB),
        ),
        (
            "__NEXA_PAGE_INDICATOR_INACTIVE_OPACITY__",
            nexa_codegen::design_system::PAGE_INDICATOR_INACTIVE_OPACITY.to_string(),
        ),
        (
            "__NEXA_TITLE_BAR_HEIGHT__",
            nexa_codegen::design_system::TITLE_BAR_METRICS
                .header_height
                .to_string(),
        ),
        (
            "__NEXA_TITLE_BAR_COLLAPSE_DISTANCE__",
            nexa_codegen::design_system::TITLE_BAR_METRICS
                .collapse_distance
                .to_string(),
        ),
        (
            "__NEXA_TITLE_BAR_COLLAPSED_FONT_SIZE__",
            nexa_codegen::design_system::TITLE_BAR_METRICS
                .collapsed_font_size
                .to_string(),
        ),
        (
            "__NEXA_NAVIGATION_TRAILING_ACTION_INSET__",
            nexa_codegen::design_system::NAVIGATION_TRAILING_ACTION_INSET.to_string(),
        ),
        (
            "__NEXA_TITLE_BAR_EXPANDED_FONT_SIZE__",
            nexa_codegen::design_system::TITLE_BAR_METRICS
                .expanded_font_size
                .to_string(),
        ),
        (
            "__NEXA_TITLE_BAR_HORIZONTAL_INSET__",
            nexa_codegen::design_system::TITLE_BAR_METRICS
                .horizontal_inset
                .to_string(),
        ),
        (
            "__NEXA_DARK_ACCENT_ARGB__",
            format!("0x{:08X}", nexa_codegen::design_system::DARK_ACCENT_ARGB),
        ),
        (
            "__NEXA_DEFAULT_ACCENT_ARGB__",
            format!("0x{:08X}", nexa_codegen::design_system::DEFAULT_ACCENT_ARGB),
        ),
    ];
    let mut source = tokens.iter().fold(source, |source, (token, value)| {
        source.replace(token, value)
    });
    source.push_str(include_str!("components/date_picker.kt"));
    source.push_str(assets::DRAWABLE_PRIMITIVES);
    source.push_str(include_str!("components/text_input.kt"));
    source.push_str(include_str!("components/text_input_edit.kt"));
    source.push_str(include_str!("components/scroll_view.kt"));
    source.push_str(include_str!("components/list_observation.kt"));
    source.push_str(include_str!("components/list_ref.kt"));
    source.push_str(include_str!("components/marquee.kt"));
    let text_reveal = include_str!("components/text_reveal.kt")
        .replace(
            "__NEXA_DEFAULT_BODY_FONT_SIZE__",
            &nexa_codegen::design_system::DEFAULT_BODY_FONT_SIZE.to_string(),
        )
        .replace(
            "__NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__",
            &nexa_codegen::design_system::DEFAULT_LINE_HEIGHT_MULTIPLIER.to_string(),
        );
    source.push_str(&text_reveal);
    let number_flow = include_str!("components/number_flow.kt")
        .replace(
            "__NEXA_DEFAULT_BODY_FONT_SIZE__",
            &nexa_codegen::design_system::DEFAULT_BODY_FONT_SIZE.to_string(),
        )
        .replace(
            "__NEXA_DEFAULT_LINE_HEIGHT_MULTIPLIER__",
            &nexa_codegen::design_system::DEFAULT_LINE_HEIGHT_MULTIPLIER.to_string(),
        );
    source.push_str(&number_flow);
    source
}

const NEXA_REGEX_HELPERS: &str = r#"internal data class NexaRegexMatch(
    val value: String,
    val range: NexaRegexRange,
    val groups: List<String?>,
)

internal data class NexaRegexRange(
    val lowerBound: Long,
    val upperBound: Long,
)

internal class NexaRegex(pattern: String) {
    private val expression: Regex? = runCatching { Regex(pattern) }.getOrNull()

    fun matches(text: String): Boolean = expression?.matches(text) == true

    fun find(text: String): NexaRegexMatch? = expression?.find(text)?.let(::toNexaRegexMatch)

    fun findAll(text: String): List<NexaRegexMatch> =
        expression?.findAll(text)?.map(::toNexaRegexMatch)?.toList().orEmpty()

    fun replace(text: String, with: String): String = expression?.replace(text, with) ?: text

    private fun toNexaRegexMatch(match: MatchResult): NexaRegexMatch {
        val groups = (1 until match.groups.size).map { index -> match.groups[index]?.value }
        return NexaRegexMatch(
            value = match.value,
            range = NexaRegexRange(match.range.first.toLong(), (match.range.last + 1).toLong()),
            groups = groups,
        )
    }
}

"#;

fn generate_with_analysis(
    module: &Module,
    features: &features::Features,
    include_all_shared_primitives: bool,
) -> GeneratedSources {
    components::controls::register_known_screens(&module.screens);
    let imports = engine::imports::render(engine::imports::ImportContext {
        features,
        include_all_shared_primitives,
        uses_plugins: !module.plugins.is_empty(),
        has_navigation: !module.screens.is_empty(),
        has_direction: module.direction.is_some()
            || features.facts.capabilities.uses_locale_api
            || features.facts.capabilities.uses_localized_strings,
        has_on_appear: module.on_appear.is_some()
            || module
                .screens
                .iter()
                .any(|screen| screen.on_appear.is_some())
            || module
                .components
                .iter()
                .any(|component| component.on_appear.is_some()),
        has_on_disappear: module.on_disappear.is_some()
            || module
                .screens
                .iter()
                .any(|screen| screen.on_disappear.is_some())
            || module
                .components
                .iter()
                .any(|component| component.on_disappear.is_some()),
        has_lifecycle_events: module.on_active.is_some()
            || module.on_inactive.is_some()
            || module.on_background.is_some()
            || module
                .screens
                .iter()
                .any(|screen| screen.on_focus.is_some() || screen.on_blur.is_some())
            || !module.widgets.is_empty(),
        has_widgets: !module.widgets.is_empty(),
        has_immutable_structs: structs::has_immutable_structs(module),
    });
    let value_codecs = nexa_codegen::value::collect(module);
    let json_types = nexa_codegen::value::collect_json_types(module);
    let mut units = SourceUnits::new("kt");
    units.set_imports(&imports);
    units.write("types", |out| {
        out.push_str(
            r#"public typealias NexaResult<T, E> = dev.nexa.core.NexaResult<T, E>
public typealias NexaComponentRefError<Failure> = dev.nexa.core.NexaComponentRefError<Failure>

public class NexaFastListRef {
    private var generation = 0L
    private var indexAction: ((Int, Boolean, Double) -> Unit)? = null
    private var topAction: ((Boolean) -> Unit)? = null
    private var endAction: ((Boolean) -> Unit)? = null
    private var offsetAction: ((Double, Boolean) -> Unit)? = null

    public fun attach(
        scrollToIndex: (Int, Boolean, Double) -> Unit,
        scrollToTop: (Boolean) -> Unit,
        scrollToEnd: (Boolean) -> Unit,
        scrollToOffset: (Double, Boolean) -> Unit
    ): Long {
        generation += 1
        indexAction = scrollToIndex
        topAction = scrollToTop
        endAction = scrollToEnd
        offsetAction = scrollToOffset
        return generation
    }

    public fun detach(expectedGeneration: Long) {
        if (generation != expectedGeneration) return
        indexAction = null
        topAction = null
        endAction = null
        offsetAction = null
    }

    public fun scrollToIndex(
        index: Int,
        animated: Boolean = true,
        viewPosition: Double = 0.0,
    ): NexaResult<Unit, NexaComponentRefError<Unit>> =
        indexAction?.let {
            val normalizedPosition = if (viewPosition.isFinite()) viewPosition.coerceIn(0.0, 1.0) else 0.0
            it(index, animated, normalizedPosition)
            dev.nexa.core.NexaResult.Success(Unit)
        }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)

    public fun scrollToTop(animated: Boolean = true): NexaResult<Unit, NexaComponentRefError<Unit>> =
        topAction?.let { it(animated); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)

    public fun scrollToEnd(animated: Boolean = true): NexaResult<Unit, NexaComponentRefError<Unit>> =
        endAction?.let { it(animated); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)

    public fun scrollToOffset(
        offset: Double,
        animated: Boolean = true,
    ): NexaResult<Unit, NexaComponentRefError<Unit>> =
        offsetAction?.takeIf { offset.isFinite() }?.let { it(offset.coerceAtLeast(0.0), animated); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)
}

public class NexaScrollViewRef {
    private var generation = 0L
    private var topAction: ((Boolean) -> Unit)? = null
    private var endAction: ((Boolean) -> Unit)? = null
    private var offsetAction: ((Double, Boolean) -> Unit)? = null

    public fun attach(
        scrollToTop: (Boolean) -> Unit,
        scrollToEnd: (Boolean) -> Unit,
        scrollToOffset: (Double, Boolean) -> Unit,
    ): Long {
        generation += 1
        topAction = scrollToTop
        endAction = scrollToEnd
        offsetAction = scrollToOffset
        return generation
    }

    public fun detach(expectedGeneration: Long) {
        if (generation != expectedGeneration) return
        topAction = null
        endAction = null
        offsetAction = null
    }

    public fun scrollToTop(animated: Boolean = true): NexaResult<Unit, NexaComponentRefError<Unit>> =
        topAction?.let { it(animated); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)

    public fun scrollToEnd(animated: Boolean = true): NexaResult<Unit, NexaComponentRefError<Unit>> =
        endAction?.let { it(animated); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)

    public fun scrollToOffset(
        offset: Double,
        animated: Boolean = true,
    ): NexaResult<Unit, NexaComponentRefError<Unit>> =
        offsetAction?.let {
            val logicalOffset = if (offset.isFinite()) offset.coerceAtLeast(0.0) else 0.0
            it(logicalOffset, animated)
            dev.nexa.core.NexaResult.Success(Unit)
        }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)
}

public class NexaTextInputRef {
    private var generation = 0L
    private var focusAction: (() -> Unit)? = null
    private var blurAction: (() -> Unit)? = null

    public fun attach(focus: () -> Unit, blur: () -> Unit): Long {
        generation += 1
        focusAction = focus
        blurAction = blur
        return generation
    }

    public fun detach(expectedGeneration: Long) {
        if (generation != expectedGeneration) return
        focusAction = null
        blurAction = null
    }

    public fun focus(): NexaResult<Unit, NexaComponentRefError<Unit>> =
        focusAction?.let { it(); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)

    public fun blur(): NexaResult<Unit, NexaComponentRefError<Unit>> =
        blurAction?.let { it(); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)
}

public class NexaBottomSheetRef {
    private var generation = 0L
    private var presentAction: (() -> Unit)? = null
    private var dismissAction: (() -> Unit)? = null

    public fun attach(present: () -> Unit, dismiss: () -> Unit): Long {
        generation += 1
        presentAction = present
        dismissAction = dismiss
        return generation
    }

    public fun detach(expectedGeneration: Long) {
        if (generation != expectedGeneration) return
        presentAction = null
        dismissAction = null
    }

    public fun present(): NexaResult<Unit, NexaComponentRefError<Unit>> =
        presentAction?.let { it(); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)

    public fun dismiss(): NexaResult<Unit, NexaComponentRefError<Unit>> =
        dismissAction?.let { it(); dev.nexa.core.NexaResult.Success(Unit) }
            ?: dev.nexa.core.NexaResult.Failure(dev.nexa.core.NexaComponentRefError.NotAttached)
}

"#,
        );
        if features.uses_fast_list {
            out.push_str(
                &NEXA_FAST_LIST_ROW_PRIMITIVE.replace(
                    "__NEXA_FAST_LIST_ROW_MIN_HEIGHT__",
                    &nexa_codegen::design_system::FAST_LIST_ROW_MIN_HEIGHT.to_string(),
                ),
            );
            let native_list_primitives = NEXA_NATIVE_LIST_PRIMITIVES
                .replace(
                    "__NEXA_FORM_DARK_SECTION_ARGB__",
                    &format!(
                        "0x{:08X}",
                        nexa_codegen::design_system::FORM_DARK_SECTION_ARGB
                    ),
                )
                .replace(
                    "__NEXA_FORM_LIGHT_SECTION_ARGB__",
                    &format!(
                        "0x{:08X}",
                        nexa_codegen::design_system::FORM_LIGHT_SECTION_ARGB
                    ),
                )
                .replace(
                    "__NEXA_SYSTEM_SEPARATOR_DARK_ARGB__",
                    &format!(
                        "0x{:08X}",
                        nexa_codegen::design_system::SYSTEM_SEPARATOR_DARK_ARGB
                    ),
                )
                .replace(
                    "__NEXA_SYSTEM_SEPARATOR_LIGHT_ARGB__",
                    &format!(
                        "0x{:08X}",
                        nexa_codegen::design_system::SYSTEM_SEPARATOR_LIGHT_ARGB
                    ),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_ROW_VERTICAL_INSET__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_ROW_VERTICAL_INSET
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_ROW_HORIZONTAL_INSET__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_ROW_HORIZONTAL_INSET
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_ROW_MIN_HEIGHT__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_ROW_MIN_HEIGHT
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_ROW_CORNER_RADIUS__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_ROW_CORNER_RADIUS
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_DIVIDER_START_INSET__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_DIVIDER_START_INSET
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_DIVIDER_END_INSET__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_DIVIDER_END_INSET
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_CONTAINER_HORIZONTAL_INSET__",
                    &nexa_codegen::design_system::NATIVE_LIST_CONTAINER_HORIZONTAL_INSET
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_CONTENT_VERTICAL_INSET__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_CONTENT_VERTICAL_INSET
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_SECTION_HEADER_HORIZONTAL_INSET__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_SECTION_HEADER_HORIZONTAL_INSET
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_SECTION_HEADER_VERTICAL_INSET__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_SECTION_HEADER_VERTICAL_INSET
                        .to_string(),
                )
                .replace(
                    "__NEXA_NATIVE_LIST_SECTION_SPACING__",
                    &nexa_codegen::design_system::ANDROID_NATIVE_LIST_SECTION_SPACING.to_string(),
                );
            out.push_str(&native_list_primitives);
            // The dev host stages this source separately, even for an app
            // that adds its first reorderable list after startup.
            if features.facts.ui.lists.reorderable && !include_all_shared_primitives {
                out.push_str(fast_list_reorder_primitive_body());
            }
        }
        if features.uses_horizontal_list {
            out.push_str(NEXA_HORIZONTAL_LIST_NESTED_SCROLL_PRIMITIVE);
        }
        if features.facts.ui.lists.swipe_actions && !include_all_shared_primitives {
            out.push_str(fast_list_swipe_primitive_body());
        }
        if features.uses_adaptive_tabs {
            out.push_str(NEXA_APP_BOTTOM_BAR_PRIMITIVE);
        }
        if features.facts.ui.style.dynamic_color {
            out.push_str(&dynamic_color_helper());
        }
        for declaration in &module.enums {
            out.push_str(&format!(
                "enum class {} {{ {} }}\n\n",
                nexa_codegen::names::enum_name(&declaration.name),
                declaration.cases.join(", ")
            ));
        }
        structs::render(module, out);
        if features.facts.capabilities.uses_regex_api {
            out.push_str(NEXA_REGEX_HELPERS);
        }
        // Value codecs live in the types file: app structs and enums are
        // file-private, and a codec for one has to construct and read it.
        value::render(&value_codecs, out);
        if features.for_ota {
            out.push_str(NEXA_AOT_STATE_EXPORT_REGISTRY);
        }
        if has_collection_state(module) {
            // A collection state is a snapshot-state collection, so assigning a
            // new value replaces the contents. One overload per collection kind
            // lets the call site pick by static type.
            out.push_str(COLLECTION_REPLACE_HELPERS);
        }
    });
    if features.uses_asset || features.uses_placeholder || features.uses_remote_image {
        units.write("image-primitives", |out| {
            components::images::render_primitives(
                features.uses_asset,
                features.uses_gif_asset,
                features.uses_remote_image,
                out,
            );
        });
    }

    if features.facts.capabilities.uses_json_api {
        units.write("json", |out| {
            api::json::render(&json_types, &module.enums, out);
        });
    }

    units.write("app", |out| {
            let app_root_status_bar = if module
                .screens
                .iter()
                .any(|screen| screen.status_bar.is_some())
            {
                None
            } else {
                module.status_bar
            };
            let mut opt_in_annotations = Vec::with_capacity(4);
            opt_in_annotations.push("androidx.compose.material3.ExperimentalMaterial3Api::class");
            if features.uses_context_menu {
                opt_in_annotations
                    .push("androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class");
            }
            if features.app_uses_keyboard_interactive {
                opt_in_annotations.push("androidx.compose.foundation.layout.ExperimentalLayoutApi::class");
            }
            if features.uses_sticky_header
                || features.uses_long_press
                || features.uses_double_tap
                || features.uses_page_snap
            {
                opt_in_annotations.push("androidx.compose.foundation.ExperimentalFoundationApi::class");
            }
            render_opt_in_annotation(out, &opt_in_annotations);
            out.push_str(&format!(
                "@Composable\nfun {}() {{\n",
                nexa_codegen::names::screen_name(&module.app_name)
            ));
            if features.app_uses_task_scope() {
                out.push_str("    val nexaTaskScope = rememberCoroutineScope()\n");
            }
            if features.uses_adaptive_color {
                out.push_str("    val nexaIsDarkTheme = isSystemInDarkTheme()\n");
            }
            components::status_bar::render(
                app_root_status_bar,
                features.uses_status_bar,
                1,
                out,
            );
            if features.app_uses_link {
                out.push_str("    val nexaLinkContext = LocalContext.current\n");
            }
            if features.uses_permission_request {
                out.push_str(
                    "    val nexaPermissionLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result ->\n        NexaRuntime.dispatchPermissionResult(result)\n    }\n    NexaRuntime.bindPermissionLauncher(nexaPermissionLauncher)\n",
                );
            }
            if features.uses_network_api
                || features.uses_network_connectivity
                || features.uses_path_api
                || features.uses_permissions
                || features.facts.capabilities.uses_keyboard_api
                || features.facts.capabilities.uses_clipboard_api
                || features.facts.capabilities.uses_haptics_api
                || features.facts.capabilities.uses_secure_storage_api
                || features.facts.capabilities.uses_screen_orientation_api
                || features.facts.capabilities.uses_storage_api
                || features.facts.capabilities.uses_locale_api
                || features.facts.capabilities.uses_localized_strings
                || !module.plugins.is_empty()
                || !module.background_tasks.is_empty()
                || !module.widgets.is_empty()
            {
                out.push_str("    NexaRuntime.bind(LocalContext.current)\n");
            }
            if features.app_uses_haptic {
                out.push_str("    val nexaHapticView = LocalView.current\n");
            }
            for state in &module.states {
                let name = nexa_codegen::names::state_name(&state.name);
                if state.derived {
                    out.push_str(&format!(
                        "    val {name} by androidx.compose.runtime.remember {{ androidx.compose.runtime.derivedStateOf {{ {} }} }}\n",
                        crate::generator::expressions::expression(&state.initial)
                    ));
                } else if state.mutable {
                    if state::is_mutable_collection(state) {
                        out.push_str(&format!(
                            "    val {name} = remember {{ {} }}\n",
                            state::kotlin_state_initializer(state)
                        ));
                    } else {
                        let remember = if state::uses_saveable_state(state) {
                            "rememberSaveable"
                        } else {
                            "remember"
                        };
                        out.push_str(&format!(
                            "    var {name} by {remember} {{ {} }}\n",
                            state::kotlin_state_initializer(state)
                        ));
                    }
                } else if state.is_native_class_instance_binding()
                    || matches!(state.ty, nexa_ir::Type::Signal(_))
                    || matches!(state.ty, nexa_ir::Type::ComponentRef { .. })
                {
                    out.push_str(&format!(
                        "    val {name}: {} = remember {{ {} }}\n",
                        kotlin_type(&state.ty),
                        expressions::expression(&state.initial)
                    ));
                } else {
                    out.push_str(&format!(
                        "    val {name}: {} = {}\n",
                        kotlin_type(&state.ty),
                        expressions::expression(&state.initial)
                    ));
                }
            }
            if features.for_ota {
                let app_export_slots: Vec<(nexa_ir::State, u32)> = module
                    .states
                    .iter()
                    .filter(|state| aot_exportable_state(state))
                    .map(|state| {
                        (
                            state.clone(),
                            aot_stable_u32(&format!(
                                "{}::state::{}",
                                module.app_name, state.name
                            )),
                        )
                    })
                    .collect();
                render_aot_state_registration(
                    out,
                    "    ",
                    "app",
                    &module.app_name,
                    aot_stable_u32(&format!("{}::owner::app", module.app_name)),
                    &app_export_slots,
                );
            }
            let animated_targets = state::app_animated_state_targets(module);
            state::render_animated_state_aliases(
                &module.states,
                &animated_targets,
                1,
                out,
            );
            if !module.states.is_empty() {
                out.push('\n');
            }
            if !module.screens.is_empty() {
                components::navigation::render_screen_functions(module, features, 1, out);
                out.push('\n');
            }
            let observes_window = features.expose_permissions_to_dev_runtime
                || features.facts.ui.observes_window_metrics();
            let mut body_base_depth = 1;
            if observes_window {
                out.push_str("    NexaSafeAreaProvider {\n");
                body_base_depth += 1;
            }
            if features.uses_shared_elements {
                out.indent(body_base_depth);
                out.push_str("NexaSharedTransitionContent {\n");
                body_base_depth += 1;
            }
            let follows_locale = features.facts.capabilities.uses_locale_api
                || features.facts.capabilities.uses_localized_strings;
            if follows_locale {
                out.indent(body_base_depth);
                out.push_str("NexaLocale.provide {\n");
                body_base_depth += 1;
            }
            let wrap_app_status_bar_background = components::status_bar::render_background_start(
                app_root_status_bar,
                body_base_depth,
                out,
            );
            let body_depth =
                components::direction::start(module.direction, follows_locale, body_base_depth, out);
            components::lifecycle::render_on_appear(module.on_appear.as_deref(), body_depth, out);
            components::lifecycle::render_on_disappear(
                module.on_disappear.as_deref(),
                body_depth,
                out,
            );
            components::lifecycle::render_task_cancellation_on_dispose(
                &module.states,
                body_depth,
                out,
            );
            components::lifecycle::render_app(module, body_depth, out);
            if module.body.len() == 1 {
                component_renderer::render_node(&module.body[0], module, features, body_depth, out);
            } else {
                layout::render_layout(
                    LayoutKind::Column,
                    0.0,
                    &ViewStyle::default(),
                    &module.body,
                    &components::RenderScope { module, features },
                    body_depth,
                    out,
                );
            }
            components::direction::end(module.direction, follows_locale, body_base_depth, out);
            if wrap_app_status_bar_background {
                components::status_bar::render_background_end(body_base_depth, out);
            }
            if follows_locale {
                out.push('\n');
                out.indent(body_base_depth - 1);
                out.push('}');
            }
            if features.uses_shared_elements {
                body_base_depth -= usize::from(follows_locale);
                out.push('\n');
                out.indent(body_base_depth - 1);
                out.push('}');
            }
            if observes_window {
                out.push_str("\n    }");
            }
            out.push_str("\n}\n");
    });

    if features.uses_shared_elements {
        units.write("shared-elements", components::shared_elements::render);
    }

    units.write("components", |out| {
        custom_components::render(module, features, out);
        out.push_str(COLLECTION_ITERATION_HELPERS);
        if !module.screens.is_empty() {
            components::navigation_motion::render_support(out);
        }
        if features.uses_task_launch {
            out.push_str(
                "\ninternal val nexaTaskExceptionHandler = CoroutineExceptionHandler { _, error ->\n    android.util.Log.e(\"Nexa\", \"Unhandled task failure\", error)\n}\n",
            );
        }
    });
    // Route tokens and tab listeners use NexaRuntime even when an app
    // has no platform API calls, plugins or background tasks.
    if module
        .screens
        .iter()
        .any(components::navigation::screen_has_non_scalar_route_params)
        || features.uses_adaptive_tabs
        || features.uses_network_api
        || features.uses_network_connectivity
        || features.uses_path_api
        || features.uses_permissions
        || features.facts.capabilities.uses_keyboard_api
        || features.facts.capabilities.uses_haptics_api
        || features.facts.capabilities.uses_secure_storage_api
        || features.facts.capabilities.uses_storage_api
        || features.facts.capabilities.uses_locale_api
        || features.facts.capabilities.uses_localized_strings
        || features.facts.capabilities.uses_clipboard_api
        || features.facts.capabilities.uses_screen_orientation_api
        || features.facts.capabilities.uses_app_icon_api
        || !module.plugins.is_empty()
        || !module.background_tasks.is_empty()
    {
        units.write("runtime", |out| {
            runtime::render(
                out,
                features.uses_permission_request,
                features.facts.capabilities.uses_app_icon_api,
                features.facts.capabilities.uses_locale_api
                    || features.facts.capabilities.uses_localized_strings,
            );
        });
    }
    if features.uses_native_library {
        units.write("native-library", |out| {
            network::render(
                out,
                features.uses_network_api,
                features.uses_remote_image,
                features.uses_gif_asset,
                features.uses_path_api,
                features.uses_file_api,
                features.uses_file_async,
                features.uses_network_connectivity,
            );
        });
    }
    if features.facts.capabilities.uses_secure_storage_api {
        units.write("secure-storage", |out| {
            api::secure_storage::render(out);
        });
    }
    if features.facts.capabilities.uses_storage_api {
        units.write("storage", api::storage::render);
    }
    if features.facts.capabilities.uses_clipboard_api {
        units.write("clipboard", api::clipboard::render);
    }
    if features.uses_permissions {
        units.write("permissions", |out| {
            permissions::render(
                out,
                features.uses_permission_request,
                &features.used_permissions,
                features.dynamic_permission,
                features.expose_permissions_to_dev_runtime,
            );
        });
    }
    if features.facts.capabilities.uses_time {
        units.write("time", |out| {
            api::time::render(out);
        });
    }
    if features.facts.capabilities.uses_number_formatting {
        units.write("number", |out| {
            number::render(out);
        });
    }
    if features.facts.capabilities.uses_crypto_api {
        units.write("crypto", |out| {
            api::crypto::render(out);
        });
    }
    units.write("functions", |out| {
        functions::render(module, out);
    });
    let mut generated = units.finish();
    let references = generated
        .units
        .iter()
        .map(|unit| unit.contents.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let primitives = if include_all_shared_primitives {
        nexa_codegen::source_sections::all(&shared_component_primitives_with_wave(true, true))
    } else {
        nexa_codegen::source_sections::reachable(
            &shared_component_primitives_with_wave(
                features.uses_wavy_progress_bar,
                features.uses_wavy_progress_ring,
            ),
            &references,
        )
    };
    generated.prepend_to_unit("NexaGenerated_types.kt", &primitives);
    generated
}

#[cfg(test)]
mod tests {
    use super::{
        NEXA_APP_BOTTOM_BAR_PRIMITIVE, NEXA_NATIVE_LIST_PRIMITIVES,
        NEXA_SHARED_COMPONENT_PRIMITIVES, aot_stable_u32, fast_list_reorder_primitive_body,
        generate, generate_ota_units_with_project_features,
        generate_units_with_network_and_project_features, generate_units_with_project_features,
        join_units, shared_component_primitives, shared_component_primitives_with_wave,
    };
    use nexa_ir::{
        Action, AnimationSpec, CollectionTransform, Component, Expr, Function, IconSpec,
        ImageScale, ImageSource, LayoutKind, ListAxis, ListCommon, ListPlan, Module, Node,
        NumericType, Screen, ScreenId, SectionedListCommon, State, SystemIcon, TaskExecutor,
        TextStyle, Type, ViewStyle, ViewTransition, WhenCase,
    };

    #[test]
    fn dynamic_color_fallback_matches_shared_light_and_dark_accents() {
        let helper = super::dynamic_color_helper();

        assert!(helper.contains("@androidx.compose.runtime.Composable"));
        assert!(helper.contains("androidx.compose.foundation.isSystemInDarkTheme()"));
        assert!(helper.contains("androidx.compose.ui.graphics.Color(0xFF007AFF)"));
        assert!(helper.contains("androidx.compose.ui.graphics.Color(0xFF0A84FF)"));
        assert!(!helper.contains("__NEXA_"));
        assert!(!helper.contains("0xD63031"));
    }

    #[test]
    fn fast_list_reorder_primitive_uses_compose_long_press_drag_and_typed_state() {
        let helper = fast_list_reorder_primitive_body();

        assert!(helper.contains("internal class NexaFastListReorderState"));
        assert!(helper.contains("mutableIntStateOf(-1)"));
        assert!(helper.contains("fun dataIndexForPosition(position: Int): Int"));
        assert!(helper.contains("mutableFloatStateOf(0f)"));
        assert!(helper.contains("detectDragGesturesAfterLongPress("));
        assert!(helper.contains("listState.layoutInfo.visibleItemsInfo"));
        assert!(helper.contains("targetUnderDraggedItem(visible, dragged)"));
        assert!(helper.contains("dragged.index != source"));
        assert!(helper.contains("it.key == sourceKey && it.index == source"));
        assert!(helper.contains("val key = reorderState.activeKey()"));
        assert!(helper.contains("currentOnMove.value(source, targetIndex)"));
        assert!(helper.contains("onDragCancel = {"));
        assert!(helper.contains("settlingOffset.animateTo("));
        assert!(!helper.contains("shadowElevation"));
        assert!(!helper.contains("masonryPreview"));
        assert!(!helper.contains("awaitEachGesture"));
        assert!(!helper.contains("awaitFirstDown"));

        let masonry = helper
            .split_once("// nexa-codegen: NexaFastStaggeredGridReorderableItem\n")
            .map(|(_, source)| source)
            .expect("masonry reorder helper marker exists");
        assert!(!masonry.contains("currentOnMove.value(from, target)"));
        assert!(masonry.contains("currentOnMove.value(initialSource, source)"));
        assert!(masonry.contains("layout.viewportStartOffset"));
        assert!(masonry.contains("layout.viewportEndOffset"));
        assert!(masonry.contains("listState.scrollBy(scrollDelta)"));
        assert!(masonry.contains("autoScrollJob?.cancel()"));
    }

    fn braced_block(source: &str, start: usize) -> &str {
        let open = source[start..]
            .find('{')
            .map(|offset| start + offset)
            .expect("generated block has an opening brace");
        let mut depth = 0usize;
        for (offset, character) in source[open..].char_indices() {
            match character {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &source[start..open + offset + character.len_utf8()];
                    }
                }
                _ => {}
            }
        }
        panic!("generated block is closed");
    }

    #[test]
    fn native_plugin_network_requirement_emits_shared_cronet_runtime() {
        let module = Module {
            app_name: "PluginNetworkApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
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
        };

        let (sources, features) = generate_units_with_network_and_project_features(&module);
        let network = sources
            .units
            .iter()
            .find(|unit| unit.name.contains("native_library"))
            .expect("plugin host requirement should emit the network runtime");
        assert!(features.uses_network);
        assert!(features.uses_coroutines);
        assert!(network.contents.contains("object NexaCronetRuntime"));
        assert!(network.contents.contains("object NexaNetwork"));
    }

    #[test]
    fn screen_tasks_use_navigation_entry_lifecycle_scope() {
        let module = Module {
            app_name: "NavigationTaskScope".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            states: Vec::new(),
            globals: Vec::new(),
            screens: vec![
                Screen {
                    id: ScreenId(0),
                    name: "Home".to_owned(),
                    parameters: Vec::new(),
                    return_type: None,
                    states: Vec::new(),
                    body: vec![Node::Text {
                        value: Expr::String("Home".to_owned()),
                        style: TextStyle::default(),
                    }],
                    status_bar: None,
                    on_appear: Some(vec![Action::TaskLaunch {
                        handle: None,
                        executor: TaskExecutor::Main,
                        actions: Vec::new(),
                    }]),
                    on_appear_async: false,
                    on_disappear: None,
                    on_focus: None,
                    on_blur: None,
                    navigation_title: None,
                },
                Screen {
                    id: ScreenId(1),
                    name: "Picker".to_owned(),
                    parameters: Vec::new(),
                    return_type: Some(Type::String),
                    states: Vec::new(),
                    body: vec![Node::Text {
                        value: Expr::String("Picker".to_owned()),
                        style: TextStyle::default(),
                    }],
                    status_bar: None,
                    on_appear: Some(vec![Action::NavigationBack]),
                    on_appear_async: false,
                    on_disappear: None,
                    on_focus: None,
                    on_blur: None,
                    navigation_title: None,
                },
            ],
            widgets: Vec::new(),
            components: Vec::new(),
            body: vec![Node::NavigationStack {
                root: ScreenId(0),
                arguments: Vec::new(),
                show_navigation_bar: true,
                title_mode: nexa_ir::NavigationTitleMode::Inline,
                title_alignment: nexa_ir::NavigationTitleAlignment::Automatic,
                transition: None,
                animation: None,
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);

        assert!(kotlin.contains("import androidx.lifecycle.lifecycleScope"));
        assert!(kotlin.contains("val nexaTaskScope = nexaBackStackEntry.lifecycleScope"));
        assert!(!kotlin.contains("val nexaTaskScope = rememberCoroutineScope()"));
        assert!(kotlin.contains("Lifecycle.Event.ON_DESTROY"));
        assert!(kotlin.contains("BackHandler(enabled = nexaResultId != null)"));
        assert!(
            kotlin
                .contains("nexaResultId?.let { NexaNavigationResultRegistry.cancelIfPending(it) }")
        );
        assert!(kotlin.contains("currentBackStackEntry?.arguments?.getString(\"__nexaResultId\")?.let { NexaNavigationResultRegistry.cancelIfPending(it) }"));
    }

    #[test]
    fn app_bottom_bar_tint_is_scoped_to_navigation_items() {
        assert!(NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("selectedIconColor = tint"));
        assert!(NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("selectedTextColor = tint"));
        assert!(
            NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("indicatorColor = tint.copy(alpha = 0.12f)")
        );
        assert!(!NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("copy(primary = tint)"));
        assert!(!NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("MaterialTheme("));
        assert!(
            NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("LocalNexaNavigationStackDepth.current > 0")
        );
        assert!(NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("NavigationSuiteType.None"));
        assert!(NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("scaffoldState.hide()"));
        assert!(NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("scaffoldState.show()"));
        assert!(NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("NestedScrollConnection"));
    }

    #[test]
    fn custom_app_bottom_bar_consumes_reserved_navigation_inset_for_tab_content() {
        assert!(!NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("WindowInsets.navigationBars"));
        assert!(NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("nexaSafeAreaDynamicInsets().bottom"));
        assert!(
            NEXA_APP_BOTTOM_BAR_PRIMITIVE
                .contains("val consumedNavigationBar = remainingSafeBottom")
        );
        assert!(
            NEXA_APP_BOTTOM_BAR_PRIMITIVE
                .contains("LocalNexaSafeAreaContext provides parentSafeArea.copy(")
        );
        assert!(NEXA_APP_BOTTOM_BAR_PRIMITIVE.contains("content = content"));
    }

    #[test]
    fn keyboard_aware_uses_nested_scroll_without_intercepting_text_field_taps() {
        let primitives = shared_component_primitives();
        assert!(primitives.contains("internal fun NexaKeyboardAwareColumnPrimitive("));
        assert!(primitives.contains("internal fun NexaKeyboardAwareOwnerPrimitive("));
        assert!(primitives.contains("androidx.compose.ui.Modifier.requiredSize(0.dp)"));
        assert_eq!(
            primitives
                .matches("if (onShow != null || onHide != null)")
                .count(),
            2,
            "keyboard transition observers should only be attached when a handler is used"
        );
        let keyboard_toolbar_layouts = primitives
            .split("// nexa-codegen: NexaKeyboardAwareColumnPrimitive")
            .nth(1)
            .expect("keyboard-aware layouts are emitted")
            .split("// nexa-codegen: nexaKeyboardAwareModifier")
            .next()
            .expect("keyboard-aware layouts end before their modifier helper");
        assert!(
            !keyboard_toolbar_layouts.contains(".background("),
            "unspecified Android toolbar backgrounds should stay transparent"
        );
        let keyboard_aware = primitives
            .split("private fun nexaKeyboardAwareModifier(")
            .nth(1)
            .expect("shared keyboard-aware modifier is emitted")
            .split("// nexa-codegen:")
            .next()
            .expect("keyboard-aware modifier ends at the next native primitive");
        assert!(keyboard_aware.contains(
            "val imeVisible = androidx.compose.foundation.layout.WindowInsets.isImeVisible"
        ));
        assert!(!keyboard_aware.contains("awaitEachGesture"));
        assert!(!keyboard_aware.contains("awaitFirstDown"));
        assert!(!keyboard_aware.contains("pointerInput"));
        assert!(!keyboard_aware.contains("focusManager.clearFocus"));
        assert!(keyboard_aware.contains(
            "if (interactiveDismiss && imeVisible) modifier = modifier.imeNestedScroll()"
        ));
        assert!(keyboard_aware.contains("if (avoidIme) modifier = modifier.imePadding()"));
    }

    #[test]
    fn refresh_control_scroll_area_fills_the_available_viewport() {
        let refresh = NEXA_SHARED_COMPONENT_PRIMITIVES
            .split("internal fun NexaRefreshControlPrimitive")
            .nth(1)
            .expect("refresh control primitive is generated");
        assert!(refresh.contains("modifier = modifier.fillMaxSize()"));
        assert!(refresh.contains("Modifier.fillMaxSize().verticalScroll("));
    }

    #[test]
    fn horizontal_fast_list_disables_gestures_when_content_fits() {
        let module = Module {
            app_name: "HorizontalListScroll".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            states: Vec::new(),
            globals: Vec::new(),
            screens: Vec::new(),
            widgets: Vec::new(),
            components: Vec::new(),
            body: vec![Node::FastList {
                plan: Box::new(ListPlan::Count {
                    count: Expr::Number {
                        raw: "2".to_owned(),
                        ty: NumericType::Int32,
                    },
                    common: ListCommon {
                        axis: ListAxis::Horizontal,
                        show_dividers: true,
                        hide_horizontal_scrollbar: false,
                        hide_vertical_scrollbar: false,
                        reverse_layout: false,
                        page_snap: false,
                        item_extent: Some(80.0),
                        index: "index".to_owned(),
                        key: None,
                        scroll_position: None,
                        component_ref: None,
                        children: vec![Node::Text {
                            value: Expr::String("Card".to_owned()),
                            style: TextStyle::default(),
                        }],
                        on_end_reached: None,
                        on_scroll: None,
                        on_scroll_begin_drag: None,
                        on_move: None,
                        swipe_actions: None,
                        sticky_header: None,
                        refresh: None,
                        gap: 0.0.into(),
                        scroll_enabled: None,
                    },
                }),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        assert!(
            crate::generator::engine::features::Features::analyze(&module).uses_horizontal_list
        );
        let kotlin = generate(&module);
        assert!(kotlin.contains("val nexaListState0 = rememberLazyListState()"));
        assert!(kotlin.contains(
            "LazyRow(modifier = nexaSafeAreaScrollViewportModifier(\"Horizontal\").then(Modifier.fillMaxWidth().nestedScroll(NexaHorizontalListScrollBoundary)), contentPadding = LocalNexaScrollContentPadding.current, state = nexaListState0, userScrollEnabled = (nexaListState0.canScrollForward || nexaListState0.canScrollBackward))"
        ));
        assert!(!kotlin.contains("NexaSafeAreaProvider {"));
        assert!(kotlin.contains("object NexaHorizontalListScrollBoundary"));
        assert!(
            kotlin.contains("androidx.compose.ui.input.nestedscroll.NestedScrollSource.UserInput")
        );
        assert!(kotlin.contains("import androidx.compose.ui.input.nestedscroll.nestedScroll"));
        assert!(
            !kotlin.contains("CompositionLocalProvider(LocalRippleConfiguration provides null) {")
        );

        let mut disabled_module = module.clone();
        let Node::FastList { plan } = &mut disabled_module.body[0] else {
            panic!("expected the count-backed FastList plan");
        };
        let ListPlan::Count { common, .. } = plan.as_mut() else {
            panic!("expected the count-backed FastList plan");
        };
        common.scroll_enabled = Some(nexa_ir::BoolExpression::Static(false));
        let disabled_kotlin = generate(&disabled_module);
        assert!(disabled_kotlin.contains(
            "userScrollEnabled = (nexaListState0.canScrollForward || nexaListState0.canScrollBackward) && false"
        ));

        let mut referenced_module = module.clone();
        let Node::FastList { plan } = &mut referenced_module.body[0] else {
            panic!("expected the count-backed FastList plan");
        };
        let ListPlan::Count { common, .. } = plan.as_mut() else {
            panic!("expected the count-backed FastList plan");
        };
        common.component_ref = Some(Expr::ComponentRefCreate {
            namespace: "Nexa".to_owned(),
            name: "FastList".to_owned(),
            identity: "test-fast-list-ref".to_owned(),
        });
        let referenced_kotlin = generate(&referenced_module);
        assert!(!kotlin.contains("internal fun NexaBindFastListRef("));
        assert!(referenced_kotlin.contains("NexaBindFastListRef("));
        assert!(referenced_kotlin.contains("scrollToEnd = { animated -> if ("));
        assert!(referenced_kotlin.contains("DisposableEffect(reference)"));
        assert!(referenced_kotlin.contains("onDispose { reference.detach(generation) }"));

        let mut computed_items_module = module;
        let Node::FastList { plan } = &mut computed_items_module.body[0] else {
            panic!("expected the count-backed FastList plan");
        };
        let ListPlan::Count { common, .. } = plan.as_ref() else {
            panic!("expected the count-backed FastList plan");
        };
        let mut common = common.clone();
        common.key = Some(Expr::State("item".to_owned(), Type::String));
        **plan = ListPlan::Items {
            collection: Expr::CollectionTransform {
                operation: CollectionTransform::Filter,
                collection: Box::new(Expr::State(
                    "items".to_owned(),
                    Type::Array(Box::new(Type::String)),
                )),
                initial: None,
                closure: Box::new(Expr::Closure {
                    parameters: vec!["item".to_owned()],
                    body: Box::new(Expr::Bool(true)),
                }),
            },
            element_type: Type::String,
            item: "item".to_owned(),
            common,
        };
        let computed_items_kotlin = generate(&computed_items_module);
        assert_eq!(
            computed_items_kotlin
                .matches(".filter { item -> true }")
                .count(),
            1
        );
        assert!(
            computed_items_kotlin
                .contains("val nexaListValues0 = nexa_items.filter { item -> true }"),
            "{computed_items_kotlin}"
        );
        assert!(computed_items_kotlin.contains("count = nexaListValues0.size"));
        assert!(computed_items_kotlin.contains("nexaListValues0[itemPosition]"));

        let mut computed_sections_module = referenced_module;
        let Node::FastList { plan } = &mut computed_sections_module.body[0] else {
            panic!("expected the count-backed FastList plan");
        };
        let ListPlan::Count { common, .. } = plan.as_ref() else {
            panic!("expected the count-backed FastList plan");
        };
        let common = SectionedListCommon {
            show_dividers: true,
            hide_horizontal_scrollbar: false,
            hide_vertical_scrollbar: false,
            item_extent: None,
            gap: 0.0.into(),
            scroll_enabled: None,
            index: "index".to_owned(),
            component_ref: common.component_ref.clone(),
            key: None,
            children: common.children.clone(),
            section_header: None,
            swipe_actions: None,
            refresh: None,
        };
        **plan = ListPlan::Sections {
            collection: Expr::CollectionTransform {
                operation: CollectionTransform::Filter,
                collection: Box::new(Expr::State(
                    "sections".to_owned(),
                    Type::Array(Box::new(Type::Array(Box::new(Type::String)))),
                )),
                initial: None,
                closure: Box::new(Expr::Closure {
                    parameters: vec!["section".to_owned()],
                    body: Box::new(Expr::Bool(true)),
                }),
            },
            element_type: Type::Array(Box::new(Type::String)),
            section: "section".to_owned(),
            item: "item".to_owned(),
            common,
        };
        let computed_sections_kotlin = generate(&computed_sections_module);
        assert_eq!(
            computed_sections_kotlin
                .matches(".filter { section -> true }")
                .count(),
            1
        );
        assert!(computed_sections_kotlin.contains("val nexaListSections"));
        assert!(computed_sections_kotlin.contains(".sumOf { it.size }"));
        assert!(
            computed_sections_kotlin.contains(".forEachIndexed { sectionPosition, sectionItems ->")
        );
    }

    #[test]
    fn reverse_fast_list_scroll_position_tracks_the_visual_leading_item() {
        let module = Module {
            app_name: "ReverseListPosition".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            states: vec![State {
                name: "listPosition".to_owned(),
                ty: Type::Numeric(NumericType::Int32),
                initial: Expr::Number {
                    raw: "0".to_owned(),
                    ty: NumericType::Int32,
                },
                mutable: true,
                derived: false,
            }],
            globals: Vec::new(),
            screens: Vec::new(),
            widgets: Vec::new(),
            components: Vec::new(),
            body: vec![Node::FastList {
                plan: Box::new(ListPlan::Count {
                    count: Expr::Number {
                        raw: "24".to_owned(),
                        ty: NumericType::Int32,
                    },
                    common: ListCommon {
                        axis: ListAxis::Vertical,
                        show_dividers: true,
                        hide_horizontal_scrollbar: false,
                        hide_vertical_scrollbar: false,
                        reverse_layout: true,
                        page_snap: false,
                        item_extent: Some(48.0),
                        index: "index".to_owned(),
                        key: None,
                        scroll_position: Some("listPosition".to_owned()),
                        component_ref: None,
                        children: vec![Node::Text {
                            value: Expr::String("Reverse row".to_owned()),
                            style: TextStyle::default(),
                        }],
                        on_end_reached: None,
                        on_scroll: None,
                        on_scroll_begin_drag: None,
                        on_move: None,
                        swipe_actions: None,
                        sticky_header: None,
                        refresh: None,
                        gap: 4.0.into(),
                        scroll_enabled: None,
                    },
                }),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("reverseLayout = true"));
        assert!(kotlin.contains("key = { itemPosition -> itemPosition }"));
        assert!(kotlin.contains("val nexa_index: Int = itemPosition"));
        assert!(!kotlin.contains("nexaListCount0 - 1 - itemPosition"));
        assert!(kotlin.contains(
            "fun leadingVisibleDataItemIndex(): Int = nexaListState0.firstVisibleItemIndex"
        ));
        assert!(kotlin.contains("snapshotFlow { leadingVisibleDataItemIndex() }.collect"));
        assert!(kotlin.contains(
            "val target = nexa_listPosition.coerceIn(0, (nexaListCount0 - 1).coerceAtLeast(0))"
        ));
        assert!(kotlin.contains("target != (nexaListState0.firstVisibleItemIndex)"));

        let mut observed_module = module.clone();
        let Node::FastList { plan } = &mut observed_module.body[0] else {
            panic!("expected the count-backed FastList plan");
        };
        let ListPlan::Count { common, .. } = plan.as_mut() else {
            panic!("expected the count-backed FastList plan");
        };
        common.sticky_header = Some(vec![Node::Text {
            value: Expr::String("Pinned header".to_owned()),
            style: TextStyle::default(),
        }]);
        common.on_scroll = Some(Vec::new());
        common.on_end_reached = Some(Vec::new());
        let observed_kotlin = generate(&observed_module);
        assert!(observed_kotlin.contains("var lastVisiblePosition = -1"));
        assert!(observed_kotlin.contains("if (lastVisiblePosition >= 0) nexaScrollAction"));
        assert!(observed_kotlin.contains("nexaListEndIsVisible("));
        assert!(
            observed_kotlin.contains("layoutInfo.visibleItemsInfo, nexaListCount0 + 1 - 1, true,")
        );
        let target = "nexa_listPosition.coerceIn(0, (nexaListCount0 - 1).coerceAtLeast(0))";
        assert!(observed_kotlin.contains(&format!(
            "initialFirstVisibleItemIndex = if ({target} == 0) 0 else ({target} + 1)"
        )));
        assert!(observed_kotlin.contains(&format!(
            "val target = if ({target} == 0) 0 else ({target} + 1)"
        )));
    }

    #[test]
    fn divider_primitive_paints_the_authored_height_on_compose() {
        let primitives = shared_component_primitives();

        assert!(primitives.contains("internal fun NexaDividerPrimitive("));
        assert!(primitives.contains(".height(thickness)\n            .background(color)"));
        assert!(!primitives.contains("HorizontalDivider(color = color, thickness = thickness)"));
    }

    #[test]
    fn native_list_rows_keep_the_shared_minimum_height() {
        let minimum_height = nexa_codegen::design_system::ANDROID_NATIVE_LIST_ROW_MIN_HEIGHT;

        assert_eq!(minimum_height, 52);
        assert_eq!(
            nexa_codegen::design_system::NATIVE_LIST_CONTAINER_HORIZONTAL_INSET,
            0
        );
        assert_eq!(
            nexa_codegen::design_system::ANDROID_NATIVE_LIST_ROW_HORIZONTAL_INSET,
            16
        );
        assert_eq!(
            nexa_codegen::design_system::ANDROID_NATIVE_LIST_ROW_CORNER_RADIUS,
            0
        );
        assert_eq!(
            nexa_codegen::design_system::ANDROID_NATIVE_LIST_CONTENT_VERTICAL_INSET,
            16
        );
        assert_eq!(
            nexa_codegen::design_system::ANDROID_NATIVE_LIST_DIVIDER_START_INSET,
            0
        );
        assert_eq!(
            nexa_codegen::design_system::ANDROID_NATIVE_LIST_DIVIDER_END_INSET,
            0
        );
        assert!(NEXA_NATIVE_LIST_PRIMITIVES.contains(
            ".heightIn(min = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_ROW_MIN_HEIGHT__.toFloat()))"
        ));
        assert!(NEXA_NATIVE_LIST_PRIMITIVES.contains(
            "val corner = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_ROW_CORNER_RADIUS__.toFloat())"
        ));
        assert!(NEXA_NATIVE_LIST_PRIMITIVES.contains(
            "horizontal = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_ROW_HORIZONTAL_INSET__.toFloat())"
        ));
        assert!(NEXA_NATIVE_LIST_PRIMITIVES.contains(
            "horizontal = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_CONTAINER_HORIZONTAL_INSET__.toFloat())"
        ));
        assert!(NEXA_NATIVE_LIST_PRIMITIVES.contains(
            "endInset = androidx.compose.ui.unit.Dp(__NEXA_NATIVE_LIST_DIVIDER_END_INSET__.toFloat())"
        ));
    }

    #[test]
    fn segmented_control_fills_its_container_and_equalizes_each_choice() {
        let primitives = shared_component_primitives();
        assert!(primitives.contains("val selectedIndex = items.indexOf(selected)"));
        assert!(primitives.contains("if (selectedIndex >= 0)"));

        assert!(primitives.contains(
            "val outerHeight = maxOf(androidx.compose.ui.unit.Dp(48f), segmentTrackHeight)"
        ));
        assert!(
            primitives
                .contains("val segmentTrackHeight = height ?: androidx.compose.ui.unit.Dp(32f)")
        );
        assert!(
            primitives.contains("val trackBorderWidth = (borderWidth ?: if (borderColor != null)")
        );
        assert!(
            primitives.contains("val selectionIndicatorInset = androidx.compose.ui.unit.Dp(3f)")
        );
        assert!(primitives.contains(
            "val selectionIndicatorHeight = (segmentTrackHeight - androidx.compose.ui.unit.Dp(6f))\n        .coerceAtLeast(androidx.compose.ui.unit.Dp(0f))"
        ));
        assert!(
            primitives.contains("val trackCornerRadius = cornerRadius ?: segmentTrackHeight / 2f")
        );
        assert!(primitives.contains("RoundedCornerShape(trackCornerRadius)"));
        assert!(primitives.contains("minOf(\n            trackCornerRadius,"));
        assert!(primitives.contains(
            ".height(selectionIndicatorHeight)\n                    .padding(horizontal = selectionIndicatorInset)"
        ));
        assert!(primitives.contains(".fillMaxSize()\n                .selectableGroup()"));
        assert!(
            primitives
                .contains(".selectable(\n                            selected = selected == item,")
        );
        assert!(primitives.contains("interactionSource = interactionSource,"));
        assert!(primitives.contains("indication = null,"));
        assert!(
            primitives
                .contains(".indication(interactionSource, androidx.compose.material3.ripple())")
        );
        assert!(primitives.contains(
            ".fillMaxHeight()\n                        .clip(segmentInteractionShape)\n                        .selectable("
        ));
        assert!(primitives.contains("role = androidx.compose.ui.semantics.Role.RadioButton"));
        assert!(primitives.contains(
            ".background(background ?: androidx.compose.material3.MaterialTheme.colorScheme.surfaceVariant)"
        ));
        assert!(primitives.contains(
            ".background(tint ?: androidx.compose.material3.MaterialTheme.colorScheme.surface)"
        ));
        assert!(primitives.contains(
            "style = androidx.compose.material3.MaterialTheme.typography.labelLarge.copy("
        ));
        assert!(primitives.contains("androidx.compose.animation.core.animateDpAsState("));
        assert!(primitives.contains(
            "val expressiveSpatialMotion = androidx.compose.runtime.remember {\n            androidx.compose.material3.MotionScheme.expressive()\n                .defaultSpatialSpec<androidx.compose.ui.unit.Dp>()\n        }"
        ));
        assert!(primitives.contains("animation\n                ?: expressiveSpatialMotion"));
        assert!(primitives.contains("label = \"segmentedControlSelection\""));
        assert!(primitives.contains(".offset {"));
    }

    #[test]
    fn split_view_uses_shared_layout_without_route_specific_icon_dependencies() {
        let module = Module {
            app_name: "SplitViewApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            states: Vec::new(),
            globals: Vec::new(),
            screens: Vec::new(),
            widgets: Vec::new(),
            components: Vec::new(),
            body: vec![Node::NavigationSplitView {
                detail_visible: "showDetail".to_owned(),
                sidebar: Vec::new(),
                detail: Vec::new(),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };
        let (sources, project_features) = generate_units_with_project_features(&module);
        let generated = sources
            .into_files(&[], "")
            .into_iter()
            .map(|file| file.contents)
            .collect::<String>();

        assert!(generated.contains("NexaNavigationSplitViewPrimitive("));
        assert!(generated.contains("internal fun NexaNavigationSplitViewPrimitive("));
        assert!(!generated.contains("import androidx.navigation.NavHostController"));
        assert!(!generated.contains("import androidx.compose.material.icons.filled.ChevronRight"));
        assert!(!project_features.uses_navigation);
        assert!(!project_features.uses_system_icons);
    }

    #[test]
    fn font_icon_primitive_uses_component_tint_and_requested_icon_bounds() {
        let primitives = shared_component_primitives();
        let font_icon = primitives
            .split("// nexa-codegen: NexaFontIconPrimitive")
            .nth(1)
            .unwrap_or_default()
            .split("internal data class NexaIconLayer")
            .next()
            .unwrap_or_default();

        assert!(font_icon.contains("modifier.size(size)"));
        assert!(font_icon.contains("layerColors.firstOrNull()"));
        assert!(font_icon.contains("androidx.compose.material3.LocalContentColor.current"));
        assert!(font_icon.contains("if (layers.size <= 1)"));
    }

    #[test]
    fn split_view_centers_intrinsic_content_horizontally_at_the_top() {
        let primitives = shared_component_primitives();
        let split_view = primitives
            .split("// nexa-codegen: NexaNavigationSplitViewPrimitive")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaNavigationScreenPrimitive")
            .next()
            .unwrap_or_default();

        assert_eq!(
            split_view
                .matches("contentAlignment = androidx.compose.ui.Alignment.TopCenter")
                .count(),
            3,
            "sidebar, detail, and compact split-view content should be horizontally centered and top-aligned"
        );
    }

    #[test]
    fn shared_button_primitive_owns_platform_defaults_for_aot_and_dev_runtime() {
        let primitives = shared_component_primitives();

        assert!(primitives.contains("internal fun NexaButtonPrimitive("));
        assert!(primitives.contains("maxLines = 1,"));
        assert!(primitives.contains("softWrap = false,"));
        assert!(primitives.contains("accessibilityLabel: String? = null"));
        assert!(primitives.contains("modifier.semantics(mergeDescendants = true)"));
        assert!(primitives.contains("contentDescription = accessibilityLabel"));
        assert!(primitives.contains("MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)"));
        assert!(primitives.contains("color = if (plainButtonStyle) {"));
        assert!(primitives.contains("Modifier.size(androidx.compose.ui.unit.Dp(20.toFloat()))"));
        assert!(primitives.contains("val plainContentColor = when {"));
        assert!(
            primitives
                .contains("inToolbar -> androidx.compose.material3.LocalContentColor.current")
        );
        assert!(primitives.contains(
            "resolvedStyle == \"Borderless\" -> androidx.compose.material3.MaterialTheme.colorScheme.primary"
        ));
        assert!(
            primitives.contains("else -> (tint ?: defaultPlainContentColor).copy(alpha = 0.38f)")
        );
        assert!(primitives.contains(
            "PaddingValues(horizontal = androidx.compose.ui.unit.Dp(0.toFloat()), vertical = androidx.compose.ui.unit.Dp(0.toFloat()))"
        ));
        assert!(primitives.contains("textAlign = textAlign ?: LocalNexaTextAlignment.current"));
        assert!(!primitives.contains("LocalNexaTextFillWidth"));
        assert!(primitives.contains(
            "containerColor = androidx.compose.ui.graphics.Color.Transparent,\n                contentColor = tint ?: if (inToolbar) {\n                    androidx.compose.material3.LocalContentColor.current\n                } else {\n                    androidx.compose.ui.graphics.Color.Unspecified\n                },\n                disabledContainerColor = androidx.compose.ui.graphics.Color.Transparent,"
        ));
        assert!(primitives.contains("internal fun NexaFormPrimitive("));
        assert!(primitives.contains("internal fun NexaFormSectionPrimitive("));
        assert!(primitives.contains("internal fun NexaFormDividerPrimitive()"));
        assert!(primitives.contains("Dp(64.toFloat())"));
        assert!(primitives.contains("startInset = androidx.compose.ui.unit.Dp(16.toFloat())"));
        assert!(primitives.contains("Dp(50.toFloat())"));
        assert!(primitives.contains("size = 17.dp, fitSymbolToSlot = true"));
        assert!(primitives.contains(
            "LocalNexaTextAlignment provides androidx.compose.ui.text.style.TextAlign.Start"
        ));
        assert!(primitives.contains(
            "bottom = androidx.compose.ui.unit.Dp(\n                    if (footer == null) {\n                        12.toFloat()\n                    } else {\n                        8.toFloat()\n                    },\n                ),"
        ));
        assert!(
            primitives.contains("contentAlignment = androidx.compose.ui.Alignment.CenterStart")
        );
        assert!(
            primitives.contains(
                "PaddingValues(horizontal = androidx.compose.ui.unit.Dp(12.toFloat()), vertical = androidx.compose.ui.unit.Dp(4.toFloat()))"
            )
        );
        assert!(
            primitives.contains(
                "PaddingValues(horizontal = androidx.compose.ui.unit.Dp(20.toFloat()), vertical = androidx.compose.ui.unit.Dp(12.toFloat()))"
            )
        );
        assert!(
            !primitives.contains("__NEXA_"),
            "unresolved design token in helper source"
        );
    }

    #[test]
    fn shared_link_primitive_keeps_material_default_press_feedback() {
        let primitives = shared_component_primitives();
        let link = primitives
            .split("internal fun NexaLinkPrimitive(")
            .nth(1)
            .expect("link primitive is generated")
            .split("// nexa-codegen: NexaFormPrimitive")
            .next()
            .expect("link primitive ends before the form primitive");

        assert!(link.contains("Modifier.clickable("));
        assert!(!link.contains("indication = null"));
    }

    #[test]
    fn external_link_launch_does_not_depend_on_package_visibility_queries() {
        let module = Module {
            app_name: "ExternalLink".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            states: Vec::new(),
            globals: Vec::new(),
            screens: Vec::new(),
            widgets: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Link {
                url: Expr::String("https://example.com".to_owned()),
                children: vec![Node::Text {
                    value: Expr::String("Open website".to_owned()),
                    style: TextStyle::default(),
                }],
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains(
            "nexaLaunchLink(nexaLinkContext, android.net.Uri.parse(\"https://example.com\"))"
        ));
        assert!(kotlin.contains(
            "val intent = android.content.Intent(android.content.Intent.ACTION_VIEW, uri)"
        ));
        assert!(kotlin.contains("Intent.FLAG_ACTIVITY_NEW_TASK"));
        assert!(kotlin.contains("context.startActivity(intent)"));
        assert!(kotlin.contains("catch (_: android.content.ActivityNotFoundException)"));
        assert!(!kotlin.contains("resolveActivity(nexaLinkContext.packageManager)"));
    }

    #[test]
    fn shared_progress_indicators_use_full_width_and_determinate_material_ring() {
        let primitives = shared_component_primitives();
        let progress_bar = primitives
            .split("internal fun NexaProgressBarPrimitive")
            .nth(1)
            .unwrap_or_default();
        let progress_ring = primitives
            .split("internal fun NexaProgressRingPrimitive")
            .nth(1)
            .unwrap_or_default();

        assert!(progress_bar.contains("Modifier.fillMaxWidth()"));
        assert!(progress_bar.contains("val normalizedProgress = progress?.let"));
        assert!(progress_bar.contains("if (it.isFinite()) it.coerceIn(0f, 1f) else 0f"));
        assert!(progress_bar.contains("modifier.progressSemantics()"));
        assert!(progress_bar.contains("modifier.progressSemantics(normalizedProgress)"));
        assert!(progress_bar.contains("progress = { normalizedProgress }"));
        assert!(progress_bar.contains("cornerRadius == 0f"));
        assert!(progress_bar.contains("durationMillis = 250"));
        assert!(progress_bar.contains("easing = androidx.compose.animation.core.LinearEasing"));
        assert!(progress_bar.contains("androidx.compose.foundation.Canvas(modifier = modifier)"));
        assert!(progress_bar.contains(
            "val indicatorColor = tint ?: androidx.compose.material3.MaterialTheme.colorScheme.primary"
        ));
        assert!(!progress_bar.contains("LinearWavyProgressIndicator"));
        assert!(progress_bar.contains("modifier = modifier"));
        assert!(progress_bar.contains(
            "val indicatorTrackColor = trackColor\n        ?: androidx.compose.material3.MaterialTheme.colorScheme.onSurface.copy(alpha = 0.1f)"
        ));
        assert!(progress_bar.contains("trackColor = indicatorTrackColor"));
        assert!(progress_bar.contains(
            "if (normalizedProgress == null) {\n        androidx.compose.material3.LinearProgressIndicator(\n        modifier = modifier"
        ));
        assert!(progress_bar.contains("drawStopIndicator = {},"));
        assert!(progress_ring.contains("val normalizedProgress = progress?.let"));
        assert!(progress_ring.contains("progress: Float?"));
        assert!(progress_ring.contains("if (normalizedProgress == null)"));
        assert!(!progress_ring.contains("CircularWavyProgressIndicator"));
        assert!(progress_ring.contains("val indicatorSize = (size ?: 40f).coerceAtLeast(0f)"));
        assert!(progress_ring.contains(".Modifier.size(indicatorSize.dp)"));
        assert!(
            progress_ring
                .contains("val indicatorThickness = (thickness ?: 4f).coerceIn(0f, indicatorSize)")
        );
        assert!(progress_ring.contains("strokeWidth = indicatorThickness.dp"));
        assert!(progress_ring.contains("modifier.progressSemantics(normalizedProgress)"));
        assert!(
            progress_ring
                .contains("val indicatorColor = tint ?: androidx.compose.material3.MaterialTheme.colorScheme.primary")
        );
        assert!(progress_ring.contains(
            "val indicatorTrackColor = trackColor ?: indicatorColor.copy(alpha = 0.16f)"
        ));
    }

    #[test]
    fn wavy_progress_api_is_emitted_only_for_apps_that_request_it() {
        let regular = shared_component_primitives_with_wave(false, false);
        let wavy = shared_component_primitives_with_wave(true, true);

        assert!(!regular.contains("LinearWavyProgressIndicator"));
        assert!(!regular.contains("androidWave: Boolean"));
        assert!(regular.contains("else if (cornerRadius == 0f)"));
        assert!(wavy.contains("androidWave: Boolean = false"));
        assert!(wavy.contains("else if (cornerRadius == 0f && !androidWave)"));
        assert!(!wavy.contains("__NEXA_ANDROID_SQUARE_PROGRESS_CANVAS_CONDITION__"));
        assert!(wavy.contains("if (androidWave) {"));
        assert!(wavy.contains("androidx.compose.material3.LinearWavyProgressIndicator("));
        assert!(wavy.contains("androidx.compose.material3.CircularWavyProgressIndicator("));
        assert!(wavy.contains(
            "if (normalizedProgress == null) {\n        if (androidWave) {\n        androidx.compose.material3.LinearWavyProgressIndicator(\n            modifier = modifier"
        ));
    }

    #[test]
    fn form_section_heading_uses_the_shared_muted_text_role() {
        let primitives = shared_component_primitives();

        assert!(primitives.contains(
            "style = androidx.compose.material3.MaterialTheme.typography.titleSmall,\n                color = androidx.compose.material3.MaterialTheme.colorScheme.onSurfaceVariant,"
        ));
        let form_section = primitives
            .split("internal fun NexaFormSectionPrimitive(")
            .nth(1)
            .and_then(|source| source.split("// nexa-codegen:").next())
            .unwrap_or_default();
        let section_container = form_section
            .split("if (title != null)")
            .next()
            .unwrap_or_default();
        let section_heading = form_section
            .split("if (title != null)")
            .nth(1)
            .and_then(|source| source.split("androidx.compose.material3.Surface").next())
            .unwrap_or_default();
        assert!(section_container.contains("start = androidx.compose.ui.unit.Dp(0.toFloat()),"));
        assert!(section_container.contains("end = androidx.compose.ui.unit.Dp(0.toFloat()),"));
        assert!(section_heading.contains("start = androidx.compose.ui.unit.Dp(16.toFloat()),"));
        assert!(!section_container.contains("top = androidx.compose.ui.unit.Dp"));
        assert!(!section_heading.contains("top = androidx.compose.ui.unit.Dp"));
        assert!(!form_section.contains("firstSection"));
        let form = primitives
            .split("internal fun NexaFormPrimitive(")
            .nth(1)
            .and_then(|source| source.split("// nexa-codegen:").next())
            .unwrap_or_default();
        assert!(!form.contains("nexaSafeAreaContentPadding"));
        assert!(!form.contains("LocalNexaFormContentTopInset"));
        assert!(!form.contains("50.toFloat()"));
        assert!(!form.contains("34.toFloat()"));
        let vertical_scroll = form
            .find(".verticalScroll(scrollState, enabled = scrollState.maxValue > 0)")
            .expect("Form owns scrolling before applying content padding");
        let content_padding = form
            .find(".padding(effectiveContentPadding)")
            .expect("Form padding is scrollable content padding");
        assert!(vertical_scroll < content_padding);
        assert!(
            form.contains("modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier")
        );
        assert!(!form.contains("nexaSafeAreaScrollViewportModifier"));
        assert!(primitives.contains("endInset = androidx.compose.ui.unit.Dp(20.toFloat())"));
        assert!(primitives.contains("0xFF404042"));
    }
    #[test]
    fn safe_area_snapshot_is_centralized_and_consumed_consistently() {
        let primitives = shared_component_primitives();
        let provider = primitives
            .split("internal fun NexaSafeAreaProvider(")
            .nth(1)
            .and_then(|source| source.split("// nexa-codegen:").next())
            .unwrap_or_default();
        let remaining = primitives
            .split("internal fun nexaSafeAreaDynamicInsets(): NexaSafeAreaInsets {")
            .nth(1)
            .and_then(|source| source.split("// nexa-codegen:").next())
            .unwrap_or_default();
        let inset = primitives
            .split("internal fun NexaSafeAreaInsetPrimitive(")
            .nth(1)
            .and_then(|source| source.split("// nexa-codegen:").next())
            .unwrap_or_default();

        assert!(provider.contains("systemBars.union(displayCutout).union(waterfall)"));
        assert!(provider.contains("remember(systemBars, displayCutout, waterfall)"));
        assert!(provider.contains("remember(\n        topPixels,"));
        assert!(provider.contains("/ pixelsPerDp"));
        assert!(provider.contains("LocalNexaWindowMetrics provides snapshot"));
        assert!(remaining.contains("visual.left else visual.right"));
        assert!(remaining.contains("visual.right else visual.left"));
        assert!(remaining.contains("logical.subtractClamped(consumed)"));
        assert!(!primitives.contains("NexaVisualSafeAreaEdges"));
        assert!(!primitives.contains("val crossEdges = if (vertical)"));
        assert!(primitives.contains("(top - other.top).coerceAtLeast(0.dp)"));
        assert!(primitives.contains("(bottom - other.bottom).coerceAtLeast(0.dp)"));
        assert!(primitives.contains("(start - other.start).coerceAtLeast(0.dp)"));
        assert!(primitives.contains("(end - other.end).coerceAtLeast(0.dp)"));
        assert!(provider.contains("top = androidx.compose.ui.unit.Dp(topPixels / pixelsPerDp)"));
        assert!(!remaining.contains("WindowInsets."));
        let view_insets = primitives
            .split("internal fun NexaViewInsetsPrimitive(")
            .nth(1)
            .and_then(|source| source.split("// nexa-codegen:").next())
            .unwrap_or_default();
        assert!(!view_insets.contains("WindowInsets."));
        assert!(!view_insets.contains("windowInsetsPadding"));
        assert!(view_insets.contains("paddingTop"));
        assert!(!primitives.contains("nexaSafeAreaContentPadding"));
        assert!(inset.contains("occupiedBeforeAttachment + safe"));
        assert!(inset.contains("consumed = parent.consumed.offset(edge, safe) + crossSafe"));
        assert!(inset.contains("val occupied = safe + attachmentSize"));
        assert!(!inset.contains("spacing"));
        assert!(inset.contains("if (accommodatesEndpoint) occupied else 0.dp"));
    }

    #[test]
    fn shared_picker_primitive_owns_its_menu_layout_and_text_metrics() {
        let primitives = shared_component_primitives();
        assert!(primitives.contains("internal fun NexaPickerPrimitive("));
        assert!(primitives.contains("DropdownMenuItem("));
        assert!(primitives.contains("itemIcons: List<NexaIconSpec?>"));
        assert!(primitives.contains("leadingIcon = itemIcons.getOrNull(index)?.let"));
        assert!(primitives.contains("icon = optionIcon"));
        assert!(primitives.contains("MaterialExpressiveTheme("));
        assert!(primitives.contains(
            "shape = androidx.compose.material3.MenuDefaults.standaloneGroupShape,\n                    containerColor = androidx.compose.material3.MenuDefaults.groupStandardContainerColor,\n                    tonalElevation = 0.dp,\n                    shadowElevation = 8.dp,"
        ));
        assert!(primitives.contains("shadowElevation = 8.dp,"));
        assert!(primitives.contains("MenuDefaults.itemShape("));
        assert!(primitives.contains("androidx.compose.foundation.Canvas("));
        assert!(primitives.contains("androidx.compose.ui.graphics.Path().apply"));
        assert!(!primitives.contains("Icons.Filled.UnfoldMore"));
        assert!(primitives.contains(
            "val resolvedTint = tint ?: androidx.compose.material3.MaterialTheme.colorScheme.primary"
        ));
        assert!(primitives.contains(
            "val rowWidthModifier = if (fillMaxWidth && label != null) {\n        androidx.compose.ui.Modifier.fillMaxWidth()\n    } else {\n        androidx.compose.ui.Modifier.wrapContentWidth(androidx.compose.ui.Alignment.CenterHorizontally)\n    }"
        ));
        assert!(primitives.contains(
            "text = label,\n                modifier = androidx.compose.ui.Modifier.weight(1f),\n                color = androidx.compose.material3.MaterialTheme.colorScheme.onSurface,"
        ));
        assert!(primitives.contains(".clickable { expanded.value = true }"));
        assert!(
            primitives
                .contains("indication = null,\n            onClick = { expanded.value = true },")
        );
        assert!(primitives.contains("fontSize = 17.sp"));
        assert!(primitives.contains("textAlign = androidx.compose.ui.text.style.TextAlign.Start,"));
    }

    #[test]
    fn shared_text_primitive_owns_default_font_metrics() {
        let primitives = shared_component_primitives();
        assert!(primitives.contains("fontSize: androidx.compose.ui.unit.TextUnit = 17.sp"));
        assert!(
            primitives.contains("lineHeight: androidx.compose.ui.unit.TextUnit = fontSize * 1.2f")
        );
        assert!(primitives.contains("letterSpacing: androidx.compose.ui.unit.TextUnit = 0.sp"));
        assert!(
            primitives.contains("overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis")
        );
    }

    #[test]
    fn shared_text_input_clear_control_reuses_the_focused_field() {
        let primitives = shared_component_primitives();
        let input = primitives
            .split("// nexa-codegen: NexaTextInputPrimitive")
            .nth(1)
            .and_then(|source| source.split("// nexa-codegen: NexaSwitchPrimitive").next())
            .unwrap_or_default();

        assert!(input.contains("clearable: Boolean = false"));
        assert!(input.contains("NexaTextInputClearButtonSlot(visible = value.isNotEmpty())"));
        assert!(input.contains("acceptEdit(\"\")"));
        assert!(input.contains("Canvas("));
        assert!(input.contains("contentDescription = \"Clear text\""));
        assert!(!input.contains("Icons.Filled.Cancel"));
        assert!(input.contains("modifier = inputFocusModifier.fillMaxWidth()"));
        assert!(input.contains(
            "modifier = androidx.compose.ui.Modifier.weight(1f).then(inputFocusModifier)"
        ));
    }

    #[test]
    fn text_input_reuses_styles_and_secure_keyboard_options_between_edits() {
        let input = include_str!("components/text_input.kt");

        assert!(input.contains("remember(secure, keyboardOptions) {"));
        assert!(
            input.contains("remember(textStyle, effectiveTextColor) {\n        textStyle.copy(")
        );
        assert!(input.contains(
            "remember(stableInputStyle, effectivePlaceholderColor) {\n        stableInputStyle.copy(color = effectivePlaceholderColor)"
        ));
        assert!(input.contains("remember(primaryColor) {"));
        assert!(input.contains("remember(secure) {"));
        assert!(!input.contains("val inputStyle = textStyle.copy("));
    }

    #[test]
    fn layout_context_locals_are_reachable_without_the_text_primitive() {
        let primitives = shared_component_primitives();
        let column = nexa_codegen::source_sections::reachable(&primitives, "NexaColumnPrimitive()");

        assert!(column.contains("internal val LocalNexaTextAlignment ="));
        assert!(column.contains("internal val LocalNexaLayoutOverflowAlignment ="));
        assert!(!column.contains("internal fun NexaTextPrimitive("));
    }

    #[test]
    fn text_reveal_records_one_paragraph_and_replays_it_under_independent_line_clips() {
        let source = include_str!("components/text_reveal.kt");
        let recording = source
            .find("revealPicture.beginRecording(")
            .expect("TextReveal should cache its paragraph drawing");
        let lines = source
            .find("while (lineIndexInTimings < lineTimings.size)")
            .expect("TextReveal should visit cached line timings without iterator allocations");
        let loop_end = source[lines..]
            .find("lineIndexInTimings += 1")
            .map(|offset| lines + offset)
            .expect("line timing loop should advance its index");
        let loop_body = &source[lines..loop_end];

        assert!(source.contains("Modifier.drawWithCache"));
        assert!(
            recording < lines,
            "recording belongs outside the animated line loop"
        );
        assert!(loop_body.contains("clipRect("));
        assert!(loop_body.contains("drawPicture(revealPicture)"));
        assert!(
            !source.contains("revealPath") && !source.contains("clipPath("),
            "independent line clips preserve the reference renderer's compositing"
        );
        assert!(!loop_body.contains("drawText("));
        assert_eq!(
            source.matches("drawPicture(revealPicture)").count(),
            2,
            "one fallback draw and one cached replay in the per-line clip loop are expected"
        );
    }

    #[test]
    fn text_reveal_drawing_imports_are_emitted_only_when_reveal_is_used() {
        let mut plain_text = super::engine::features::Features::default();
        plain_text.uses_text_node = true;
        let mut imports = super::engine::imports::ImportSet::default();
        super::components::text::imports(&plain_text, false, &mut imports);
        let plain_imports = imports.render();
        assert!(!plain_imports.contains("androidx.compose.ui.text.drawText"));
        assert!(!plain_imports.contains("androidx.compose.ui.draw.drawWithCache"));

        let mut text_reveal = super::engine::features::Features::default();
        text_reveal.uses_text_node = true;
        text_reveal.uses_text_reveal = true;
        let mut imports = super::engine::imports::ImportSet::default();
        super::components::text::imports(&text_reveal, false, &mut imports);
        let reveal_imports = imports.render();
        assert!(reveal_imports.contains("androidx.compose.ui.text.drawText"));
        assert!(reveal_imports.contains("androidx.compose.ui.draw.drawWithCache"));

        let mut imports = super::engine::imports::ImportSet::default();
        super::components::text::imports(&plain_text, true, &mut imports);
        let dev_runtime_imports = imports.render();
        assert!(dev_runtime_imports.contains("androidx.compose.ui.text.drawText"));
        assert!(dev_runtime_imports.contains("androidx.compose.ui.draw.drawWithCache"));
        assert!(dev_runtime_imports.contains("androidx.compose.material3.Text"));
    }

    #[test]
    fn shared_search_input_uses_a_plain_icon_and_field_row() {
        let primitives = shared_component_primitives();
        assert!(primitives.contains("internal fun NexaTextInputPrimitive("));
        assert!(primitives.contains("androidx.compose.foundation.text.BasicTextField("));
        assert!(primitives.contains(
            "androidx.compose.foundation.layout.Arrangement.spacedBy(androidx.compose.ui.unit.Dp(8f))"
        ));
        assert!(
            primitives
                .contains("androidx.compose.ui.Modifier.size(androidx.compose.ui.unit.Dp(20f))")
        );
        assert!(primitives.contains("if (value.isEmpty() && placeholder.isNotEmpty())"));
        assert!(!primitives.contains("leadingIcon = if (searchable"));
        assert!(primitives.contains(
            "textColor ?: androidx.compose.material3.MaterialTheme.colorScheme.onSurface"
        ));
        assert!(
            primitives
                .contains("placeholderColor ?: androidx.compose.ui.graphics.Color(0xFF8E8E93)")
        );
    }

    #[test]
    fn shared_switch_primitive_makes_the_entire_row_toggleable() {
        let primitives = shared_component_primitives();
        assert!(primitives.contains("value = checked,"));
        assert!(primitives.contains("role = androidx.compose.ui.semantics.Role.Switch,"));
        assert!(primitives.contains("onValueChange = onCheckedChange,"));
        assert!(primitives.contains("onCheckedChange = null,"));
        assert!(primitives.contains("textAlign = androidx.compose.ui.text.style.TextAlign.Start,"));
    }

    #[test]
    fn date_picker_and_page_pager_are_reachable_independently() {
        let primitives = shared_component_primitives();
        let pager = nexa_codegen::source_sections::reachable(&primitives, "NexaPageIndicatorRow()");
        let date =
            nexa_codegen::source_sections::reachable(&primitives, "NexaDatePickerPrimitive()");

        assert!(pager.contains("internal fun NexaPageIndicatorRow("));
        assert!(!pager.contains("internal fun NexaDatePickerPrimitive("));
        assert!(date.contains("internal fun NexaDatePickerPrimitive("));
        assert!(!date.contains("internal fun NexaPageIndicatorRow("));
    }

    #[test]
    fn shared_page_indicator_matches_ios_page_control_appearance() {
        let primitives = shared_component_primitives();
        assert!(primitives.contains("internal fun NexaPageIndicatorPrimitive("));
        assert!(primitives.contains("NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT = 8"));
        assert!(primitives.contains("NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP = 10"));
        assert!(primitives.contains("NEXA_PAGE_INDICATOR_MEDIUM_DOT_DIAMETER_DP = 7"));
        assert!(primitives.contains("NEXA_PAGE_INDICATOR_SMALL_DOT_DIAMETER_DP = 4"));
        assert!(primitives.contains("firstVisiblePage = (current - 5).coerceIn(0, count - NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT)"));
        assert!(primitives.contains("Color.White"));
        assert!(primitives.contains("Color.White.copy(alpha = 0.45.toFloat())"));
        assert!(primitives.contains("Color(0xFFD1D1D6)"));
        assert!(primitives.contains("animateColorAsState("));
        assert!(primitives.contains("animateDpAsState("));
        assert!(primitives.contains("Dp(diameterDp.toFloat())"));
        assert!(primitives.contains("contentDescription = \"Page \" + (index + 1)"));
        assert!(primitives.contains("onClick(label = \"Page \" + (index + 1))"));
        assert!(primitives.contains(".size(androidx.compose.ui.unit.Dp(48f))"));
        assert!(primitives.contains("detectTapGestures { tap ->"));
        assert!(primitives.contains("nearestDistance <= androidx.compose.ui.unit.Dp(24f).toPx()"));
        assert!(primitives.contains("androidx.compose.ui.layout.Layout("));
        assert!(primitives.contains("internal fun NexaPageIndicatorRow("));
        assert!(primitives.contains("private fun nexaPageIndicatorGeometry("));
        assert!(primitives.contains("val geometry = nexaPageIndicatorGeometry("));
        assert!(primitives.contains("pageProgress: () -> Float"));
        assert!(
            primitives
                .contains("val windowOffset = (progress.coerceIn(0f, (count - 1).toFloat()) - 5f)")
        );
        assert!(primitives.contains("lowerCenter + (upperCenter - lowerCenter) * fraction"));
        assert!(primitives.contains("if (firstVisiblePage > 0)"));
        assert!(
            primitives.contains(
                "val nextPage = firstVisiblePage + NEXA_PAGE_INDICATOR_VISIBLE_DOT_COUNT"
            )
        );
        assert!(primitives.contains("NEXA_PAGE_INDICATOR_FULL_DOT_DIAMETER_DP + 8.toFloat()"));
        assert!(primitives.contains(".clip(androidx.compose.ui.graphics.RectangleShape)"));
        assert!(primitives.contains("androidx.compose.runtime.rememberUpdatedState(pageProgress)"));
        assert!(primitives.contains("height(androidx.compose.ui.unit.Dp(rowHeightDp))"));
        assert!(
            primitives
                .contains("val rowHeight = androidx.compose.ui.unit.Dp(rowHeightDp).roundToPx()")
        );
        let page_indicator = primitives
            .split("// nexa-codegen: NexaPageIndicatorPrimitive")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaNavigationChrome")
            .next()
            .unwrap_or_default();
        assert!(!page_indicator.contains(".clickable("));
        assert!(!page_indicator.contains("onClickLabel = \"Page ${index + 1}\""));
    }

    #[test]
    fn shared_navigation_title_uses_native_material_app_bars() {
        let primitives = shared_component_primitives();
        assert!(primitives.contains("internal fun NexaNavigationChrome("));
        assert!(primitives.contains("internal fun NexaNavigationScaffold("));
        assert!(primitives.contains("internal fun NexaInlineTopBar("));
        assert!(primitives.contains("internal fun NexaToolbarRow("));
        assert!(primitives.contains("LocalNexaInToolbar provides true"));
        assert!(
            primitives
                .contains("inToolbar -> androidx.compose.material3.LocalContentColor.current")
        );
        assert!(
            primitives
                .contains("contentColor = androidx.compose.material3.LocalContentColor.current")
        );
        assert!(!primitives.contains("internal fun NexaTitleBar("));
        assert!(primitives.contains("key(identity)"));
        assert!(primitives.contains("androidx.compose.material3.Scaffold("));
        assert!(primitives.contains(
            "contentColor = androidx.compose.material3.MaterialTheme.colorScheme.onSurface,"
        ));
        let navigation = primitives
            .split("// nexa-codegen: NexaNavigationScreenPrimitive")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaNavigationChromeTextStyle")
            .next()
            .unwrap_or_default();
        assert!(navigation.contains("containerColor = containerColor,"));
        assert!(navigation.contains(
            "contentWindowInsets = androidx.compose.foundation.layout.WindowInsets(0, 0, 0, 0)"
        ));
        assert!(!navigation.contains(
            "windowInsets = androidx.compose.foundation.layout.WindowInsets(0, 0, 0, 0)"
        ));
        assert!(!navigation.contains("groupedSurface"));
        assert!(primitives.contains("TopAppBarDefaults.exitUntilCollapsedScrollBehavior()"));
        assert!(primitives.contains("val centerCollapsedTitle ="));
        assert!(primitives.contains("scrollBehavior?.state?.collapsedFraction ?: 0f) >= 0.99f"));
        assert!(primitives.contains(
            "val centerTitleAtCurrentSize = centerTitle && (!largeTitle || centerCollapsedTitle)"
        ));
        assert!(primitives.contains("TextAlign.Center"));
        assert!(primitives.contains("LargeFlexibleTopAppBar("));
        assert!(primitives.contains(
            "titleHorizontalAlignment = if (centerTitleAtCurrentSize) {\n                        androidx.compose.ui.Alignment.CenterHorizontally"
        ));
        assert!(primitives.contains("androidx.compose.ui.layout.Layout("));
        assert!(primitives.contains(
            ".windowInsetsPadding(androidx.compose.material3.TopAppBarDefaults.windowInsets)"
        ));
        assert!(
            primitives.contains("modifier.nestedScroll(scrollBehavior.nestedScrollConnection)")
        );
        assert!(primitives.contains("scrolledContainerColor = topBarColor"));
        assert!(primitives.contains("androidx.compose.material3.Text("));
        assert!(primitives.contains("leadingActions = leadingActions,"));
        assert!(primitives.contains("actions = actions,"));
        assert!(!primitives.contains("LocalNexaNavigationContent"));
        assert!(!primitives.contains("LocalNexaFormContentTopInset"));
        assert!(primitives.contains("LocalNexaNavigationTitleSlot provides navigationTitleSlot"));
        assert!(primitives.contains("class NexaNavigationTitleSlot"));
        assert!(primitives.contains("navigationTitleSlot.update("));
        assert!(primitives.contains("navigationTitleSlot.clear(identity)"));
        assert!(primitives.contains("content(this@Column)"));
        assert!(!primitives.contains("private class NexaNavigationChromeState("));
        assert!(!primitives.contains("val headerHeight ="));
        assert!(!primitives.contains("NexaTitleHeaderPrimitive"));
    }

    #[test]
    fn fixed_width_row_primitive_keeps_intrinsic_children_leading_aligned() {
        let primitives = shared_component_primitives();

        assert!(primitives.contains("preserveChildWidths: Boolean = false"));
        assert!(
            primitives.contains("modifier.wrapContentWidth(Alignment.Start, unbounded = true)")
        );
    }

    #[test]
    fn shared_presentation_primitives_use_one_fractional_sheet_path() {
        let primitives = shared_component_primitives();
        let bottom_sheet = primitives
            .split("// nexa-codegen: NexaBottomSheetPrimitive")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaAlertDialogPrimitive")
            .next()
            .unwrap_or_default();

        assert!(bottom_sheet.contains("internal fun NexaBottomSheetPrimitive("));
        assert!(bottom_sheet.contains("shape = nexaBottomSheetShape(cornerRadius)"));
        assert!(primitives.contains("private fun nexaBottomSheetBackgroundColor("));
        assert!(primitives.contains("): androidx.compose.ui.graphics.Color = backgroundColor"));
        assert!(primitives.contains("androidx.compose.foundation.isSystemInDarkTheme()"));
        assert!(primitives.contains("androidx.compose.ui.graphics.Color.White"));
        assert!(primitives.contains("androidx.compose.ui.graphics.Color(0xFF1C1C1E)"));
        assert!(bottom_sheet.contains("color = resolvedBackgroundColor"));
        assert!(!bottom_sheet.contains("BottomSheetDefaults.ContainerColor"));
        assert!(primitives.contains("private fun NexaBottomSheetContentPrimitive("));
        assert_eq!(
            bottom_sheet
                .matches("NexaBottomSheetContentPrimitive(")
                .count(),
            3,
            "native modal, custom modal, and non-modal hosts share the same content layout"
        );
        let sheet_content = primitives
            .split("// nexa-codegen: NexaBottomSheetContentPrimitive")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaBottomSheetPrimitive")
            .next()
            .unwrap_or_default();
        assert!(sheet_content.contains(".padding(contentPadding)"));
        assert!(sheet_content.contains("NexaColumnPrimitive("));
        assert!(
            sheet_content.contains("modifier = modifier.fillMaxWidth().padding(contentPadding)")
        );
        assert!(!sheet_content.contains("horizontalAlignment ="));
        assert!(!sheet_content.contains("contentAlignment ="));
        assert!(primitives.contains("content = content,"));
        let slider = primitives
            .split("// nexa-codegen: NexaSliderPrimitive")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaProgressBarPrimitive")
            .next()
            .unwrap_or_default();
        assert!(slider.contains("androidx.compose.material3.Slider("));
        assert!(slider.contains("trackRange = lowerBound..upperBound,"));
        assert!(slider.contains("val interactionEditing = if (onEditingChanged != null)"));
        assert!(slider.contains("rememberUpdatedState(onEditingChanged)"));
        assert!(slider.contains("onValueChangeFinished = if (interactionEditing != null)"));
        assert!(!slider.contains("awaitEachGesture"));
        assert!(!slider.contains("drawCircle("));
        assert!(bottom_sheet.contains("NexaCustomBottomSheetPrimitive("));
        assert!(bottom_sheet.contains("ModalBottomSheet("));
        assert!(bottom_sheet.contains("nativeValues.size == detents.size"));
        assert!(bottom_sheet.contains("nexaNativeModalSheetEnabledValues(contentSized, detents)"));
        assert!(
            bottom_sheet.contains("nexaNativeModalSheetAllowsExpansion(contentSized, detents)")
        );
        assert!(
            bottom_sheet.contains("nexaNativeModalSheetGesturesEnabled(contentSized, detents)")
        );
        assert!(bottom_sheet.contains("sheetGesturesEnabled = sheetGesturesEnabled"));
        assert!(
            bottom_sheet
                .contains("androidx.compose.material3.SheetValue.Expanded -> allowsExpansion")
        );
        assert!(
            bottom_sheet
                .contains("androidx.compose.material3.SheetValue.Expanded,\n    ) + nativeValues")
        );
        assert!(
            bottom_sheet.contains("initialValue = androidx.compose.material3.SheetValue.Hidden")
        );
        assert!(bottom_sheet.contains("WindowInsets.ime"));
        assert!(bottom_sheet.contains("animateIntAsState("));
        assert!(bottom_sheet.contains("targetValue = if (expanded) 0 else imeBottom"));
        assert!(
            bottom_sheet.contains(
                "scrimColor ?: androidx.compose.material3.BottomSheetDefaults.ScrimColor"
            )
        );
        assert!(bottom_sheet.contains("AnchoredDraggableState("));
        assert!(bottom_sheet.contains("initialValue = 0f,"));
        assert!(bottom_sheet.contains("sheetState.animateTo(initialDetent)"));
        assert!(bottom_sheet.contains("lastReportedSheetValue.floatValue"));
        assert!(bottom_sheet.contains("maxDetent - sheetState.currentValue"));
        assert!(bottom_sheet.contains("DraggableAnchors<Float>"));
        assert!(bottom_sheet.contains(".anchoredDraggable("));
        assert!(bottom_sheet.contains("sheetState.updateAnchors(anchors)"));
        assert!(bottom_sheet.contains("onDismiss: () -> Unit"));
        assert!(bottom_sheet.contains("currentOnDismiss()"));
        assert!(bottom_sheet.contains("retainedInComposition.value = false"));
        assert!(bottom_sheet.contains("LaunchedEffect(isPresented, sheetState)"));
        assert!(bottom_sheet.contains("sheetHeight.animateTo(0f"));
        assert!(bottom_sheet.contains("sheetState.animateTo(0f)"));
        assert!(bottom_sheet.contains("enabled = allowsDismissal,"));
        let non_modal_sheet = bottom_sheet
            .split("private fun NexaNonModalBottomSheetPrimitive(")
            .nth(1)
            .unwrap_or_default()
            .split("private fun NexaCustomBottomSheetPrimitive(")
            .next()
            .unwrap_or_default();
        assert!(non_modal_sheet.contains("androidx.compose.animation.core.Animatable(0f)"));
        assert!(non_modal_sheet.contains("if (isPresented)"));
        assert!(non_modal_sheet.contains("val target = initialHeight.coerceIn("));
        assert!(non_modal_sheet.contains("sheetHeight.value / maxDetent"));
        assert!(non_modal_sheet.contains("sheetHeight.animateTo("));
        for (animation, completion) in [
            (
                "sheetHeight.animateTo(0f",
                "currentOnExitAnimationFinished()",
            ),
            (
                "sheetState.animateTo(0f)",
                "currentOnExitAnimationFinished()",
            ),
        ] {
            let animation_start = bottom_sheet
                .find(animation)
                .expect("sheet close animation should be generated");
            let completion_start = bottom_sheet[animation_start..]
                .find(completion)
                .map(|offset| animation_start + offset)
                .expect("dismiss completion callback should follow the animation");
            assert!(animation_start < completion_start);
        }
        assert!(bottom_sheet.contains("DialogWindowProvider"));
        assert!(primitives.contains("Modifier.nexaBottomSheetDragHandleModifier()"));
        assert!(
            primitives
                .contains("val materialTopInset = androidx.compose.ui.unit.Dp(22f).roundToPx()")
        );
        assert!(
            primitives.contains("val indicatorTop = androidx.compose.ui.unit.Dp(5.5f).roundToPx()")
        );
        assert!(primitives.contains("layout(placeable.width, 0)"));
        assert!(primitives.contains("placeable.placeRelative(0, indicatorTop - materialTopInset)"));
        assert_eq!(
            bottom_sheet
                .matches("nexaBottomSheetDragHandleModifier()")
                .count(),
            3,
            "native, custom, and non-modal sheets use the compact native handle slot"
        );
        assert!(!bottom_sheet.contains("imeVisible"));
        assert!(bottom_sheet.contains("if (allowsBackgroundInteraction)"));
        assert!(bottom_sheet.contains("NexaNonModalBottomSheetPrimitive("));
        assert!(bottom_sheet.contains("androidx.activity.compose.BackHandler(enabled = true)"));
        assert!(bottom_sheet.contains("focusable = false"));
        assert!(bottom_sheet.contains("dismissOnBackPress = false"));
        assert!(bottom_sheet.contains("dismissOnClickOutside = false"));
        assert!(bottom_sheet.contains("shouldDismissOnClickOutside = allowsDismissal"));
        assert!(
            bottom_sheet
                .contains("dismissOnBackPress = allowsDismissal && shouldDismissOnBackPress")
        );
        assert!(bottom_sheet.contains(".fillMaxHeight()"));
        assert!(!bottom_sheet.contains("partialBodyHeight"));
        assert!(!bottom_sheet.contains("LocalNexaBottomSheetToolbarButtons"));

        let alert_dialog = primitives
            .split("internal fun NexaAlertDialogPrimitive(")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaConfirmationDialogPrimitive")
            .next()
            .unwrap_or_default();
        assert!(
            alert_dialog.contains("dismissButton: @androidx.compose.runtime.Composable () -> Unit")
        );
        assert!(alert_dialog.contains("content = dismissButton"));
    }

    #[test]
    fn wrapped_text_inherits_column_and_stack_cross_axis_alignment() {
        let primitives = shared_component_primitives();

        assert!(primitives.contains("internal val LocalNexaTextAlignment ="));
        assert!(primitives.contains("textAlign = textAlign ?: LocalNexaTextAlignment.current"));
        assert!(primitives.contains(
            "androidx.compose.ui.Alignment.CenterHorizontally -> androidx.compose.ui.text.style.TextAlign.Center"
        ));
        assert!(primitives.contains(
            "androidx.compose.ui.Alignment.TopStart -> androidx.compose.ui.text.style.TextAlign.Start"
        ));
        assert!(primitives.contains(
            "androidx.compose.ui.Alignment.BottomEnd -> androidx.compose.ui.text.style.TextAlign.End"
        ));
        let form_row = primitives
            .split("internal fun NexaFormRowPrimitive(")
            .nth(1)
            .and_then(|source| source.split("// nexa-codegen:").next())
            .unwrap_or_default();
        assert!(form_row.contains(
            "LocalNexaTextAlignment provides androidx.compose.ui.text.style.TextAlign.Start"
        ));
        assert!(primitives.contains("LocalNexaTextAlignment provides null"));
        assert!(primitives.contains("LocalNexaLayoutOverflowAlignment provides verticalAlignment"));
        assert!(primitives.contains(
            "LocalNexaLayoutOverflowAlignment provides androidx.compose.ui.Alignment.Top"
        ));
    }

    #[test]
    fn stack_resolves_fixed_child_overflow_from_its_own_alignment() {
        let primitives = shared_component_primitives();
        let stack = primitives
            .split("// nexa-codegen: NexaStackPrimitive")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaFormRowPrimitive")
            .next()
            .unwrap_or_default();

        assert!(stack.contains("androidx.compose.foundation.layout.Box("));
        assert!(stack.contains("contentAlignment = contentAlignment"));
        assert!(stack.contains("content = content"));
        assert!(
            stack.contains("LocalNexaLayoutOverflowAlignment provides verticalOverflowAlignment")
        );
        assert!(stack.contains("androidx.compose.ui.Alignment.TopCenter"));
        assert!(stack.contains("androidx.compose.ui.Alignment.CenterVertically"));
        assert!(stack.contains("androidx.compose.ui.Alignment.BottomCenter"));
        assert!(!stack.contains("androidx.compose.ui.layout.Layout("));
    }

    #[test]
    fn pressable_context_menu_emits_material_dropdown_actions() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "ContextMenuApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Pressable {
                disabled: nexa_ir::BoolExpression::Static(false),
                haptic: None,
                fill_max_size: false,
                children: vec![Node::Text {
                    value: Expr::String("Row".to_owned()),
                    style: TextStyle::default(),
                }],
                actions: Vec::new(),
                double_tap_actions: Vec::new(),
                long_press_duration_ms: nexa_ir::IntExpression::Static(500),
                long_press_actions: Vec::new(),
                context_menu: vec![Node::Button {
                    label: Expr::String("Edit".to_owned()),
                    icon: Some(Expr::Icon(Box::new(IconSpec::system(SystemIcon::Shared(
                        "edit".to_owned(),
                    ))))),
                    loading: None,
                    disabled: None,
                    style: None,
                    size: None,
                    shape: None,
                    tint: None,
                    glass: false,
                    accessibility_label: None,
                    actions: Vec::new(),
                }],
                drag_parameters: Vec::new(),
                drag_actions: Vec::new(),
                pinch_parameter: None,
                pinch_actions: Vec::new(),
                pointer_parameters: Vec::new(),
                pointer_actions: Vec::new(),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("import androidx.compose.material3.DropdownMenu"));
        assert!(kotlin.contains("import androidx.compose.material3.MenuDefaults"));
        assert!(kotlin.contains("nexaContextMenuExpanded.value = true"));
        assert!(kotlin.contains("DropdownMenuItem("));
        assert!(kotlin.contains("shape = MenuDefaults.standaloneGroupShape,"));
        assert!(kotlin.contains("containerColor = MenuDefaults.groupStandardContainerColor,"));
        assert!(kotlin.contains("tonalElevation = 0.dp,"));
        assert!(kotlin.contains("shadowElevation = 8.dp,"));
        let menu_popup = kotlin
            .find("expanded = nexaContextMenuExpanded.value,")
            .expect("context menu popup is generated");
        let expressive_theme = kotlin[..menu_popup]
            .rfind("MaterialExpressiveTheme(")
            .expect("expressive theme wraps the context-menu popup");
        assert!(expressive_theme < menu_popup);
        assert!(kotlin.contains("shape = MenuDefaults.itemShape(index = 0, count = 1).shape"));
        assert!(kotlin.contains("MaterialExpressiveTheme(colorScheme = androidx.compose.material3.MaterialTheme.colorScheme)"));
        assert!(kotlin.contains("Icons.Filled.Edit"));
    }

    #[test]
    fn appearance_wraps_content_in_native_material_color_scheme() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "AppearanceApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Appearance {
                mode: Expr::String("dark".to_owned()),
                children: vec![Node::Text {
                    value: Expr::String("Hello".to_owned()),
                    style: TextStyle::default(),
                }],
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };
        let kotlin = generate(&module);
        assert!(kotlin.contains("import androidx.compose.material3.darkColorScheme"));
        assert!(kotlin.contains("import androidx.compose.runtime.SideEffect"));
        assert!(kotlin.contains("import androidx.compose.ui.platform.LocalView"));
        assert!(kotlin.contains("import androidx.core.view.WindowCompat"));
        assert!(kotlin.contains("NexaAppearancePrimitive(mode = \"dark\") {"));
        assert!(kotlin.contains("internal fun NexaAppearancePrimitive("));
        assert!(kotlin.contains("androidx.compose.material3.MaterialTheme("));
        let shared_primitives = shared_component_primitives();
        let appearance_primitive = shared_primitives
            .split("internal fun NexaAppearancePrimitive(")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaFastListDividerPrimitive")
            .next()
            .unwrap_or_default();
        assert!(!appearance_primitive.contains("fillMaxSize()"));
        assert!(appearance_primitive.contains("SideEffect"));
        assert!(
            appearance_primitive.contains("isAppearanceLightStatusBars = useLightStatusBarIcons")
        );
        assert!(appearance_primitive.contains("\"dark\" -> false"));
        assert!(appearance_primitive.contains("\"light\" -> true"));
        assert!(appearance_primitive.contains("else -> !systemDark"));
        assert!(appearance_primitive.contains("WindowCompat.getInsetsController(window, view)"));
        assert!(appearance_primitive.contains("DisposableEffect(statusBarWindow, view)"));
        assert!(appearance_primitive.contains("initialLightStatusBar"));
        assert!(appearance_primitive.contains("onDispose"));
        assert!(!appearance_primitive.contains("window.decorView"));
        assert!(appearance_primitive.contains("LocalContentColor provides scheme.onBackground"));
        assert!(!appearance_primitive.contains("Surface("));
        assert!(kotlin.contains("NexaTextPrimitive(text = \"Hello\")"));
        assert!(!kotlin.contains("nexaColorFromHex("));
    }

    #[test]
    fn content_unavailable_emits_compose_material_empty_state() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "EmptyStateApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![
                Node::Layout {
                    kind: nexa_ir::LayoutKind::Column,
                    gap: nexa_ir::NumberExpression::Static(12.0),
                    style: ViewStyle::default(),
                    children: vec![
                        Node::ContentUnavailable {
                            title: Expr::String("Inbox is empty".to_owned()),
                            icon: Expr::Icon(Box::new(IconSpec::system(
                                SystemIcon::shared("inbox").expect("shared inbox icon"),
                            ))),
                            description: Some(Expr::String(
                                "Tasks you add will appear here.".to_owned(),
                            )),
                            title_color: None,
                            description_color: None,
                            icon_tint: None,
                            background: None,
                        },
                        Node::ContentUnavailable {
                            title: Expr::String("No search results".to_owned()),
                            icon: Expr::Icon(Box::new(IconSpec::system(
                                SystemIcon::shared("search").expect("shared search icon"),
                            ))),
                            description: Some(Expr::String("Try a different keyword.".to_owned())),
                            title_color: None,
                            description_color: None,
                            icon_tint: None,
                            background: None,
                        },
                        Node::ContentUnavailable {
                            title: Expr::String("No reminders".to_owned()),
                            icon: Expr::Icon(Box::new(IconSpec::font_glyph(
                                "Mazicon", "Mazicon", 61696,
                            ))),
                            description: None,
                            title_color: None,
                            description_color: None,
                            icon_tint: None,
                            background: None,
                        },
                    ],
                },
                Node::ProgressBar {
                    progress: Some(0.45.into()),
                    style: None,
                },
            ],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("internal fun NexaContentUnavailablePrimitive("));
        assert!(kotlin.contains("NexaContentUnavailablePrimitive(title = \"Inbox is empty\""));
        assert!(kotlin.contains("description = \"Tasks you add will appear here.\""));
        assert!(kotlin.contains("description = null"));
        assert!(kotlin.contains("description: String?"));
        assert!(kotlin.contains("iconDescription = \"Inbox\""));
        assert!(kotlin.contains("iconDescription = \"Search\""));
        assert!(kotlin.contains("internal fun NexaIconContent("));
        assert!(kotlin.contains("layer?.text ?: androidx.compose.runtime.remember(glyph)"));
        assert!(kotlin.contains("LocalDensity.current.fontScale).sp"));
        assert!(kotlin.contains("contentDescription = description?.takeIf(String::isNotEmpty)"));
        let empty_state_primitive = kotlin
            .split("internal fun NexaContentUnavailablePrimitive(")
            .nth(1)
            .unwrap_or_default()
            .split("// nexa-codegen: NexaColumnPrimitive")
            .next()
            .unwrap_or_default();
        assert!(empty_state_primitive.contains("if (!description.isNullOrEmpty())"));
        assert!(empty_state_primitive.contains("remember(typography.titleLarge)"));
        assert!(empty_state_primitive.contains("style = titleStyle,"));
        assert_eq!(
            kotlin
                .matches("Box(modifier = Modifier.weight(1f).fillMaxWidth())")
                .count(),
            3,
            "each ContentUnavailable child should receive a share of its parent Column"
        );
        assert!(kotlin.contains("size = androidx.compose.ui.unit.Dp(58f)"));
        assert!(
            kotlin.contains("NexaIconSpec(vector = Icons.Filled.Inbox, preservesColor = false)")
        );
        assert!(kotlin.contains(
            "NexaIconSpec(glyph = 61696, fontResource = R.font.mazicon, preservesColor = true)"
        ));
        assert!(kotlin.contains(
            "NexaProgressBarPrimitive(progress = 0.45f, tint = null, trackColor = null, thickness = null, cornerRadius = null)"
        ));
        assert!(kotlin.contains("modifier.progressSemantics(normalizedProgress)"));
    }

    #[test]
    fn page_snap_and_bottom_sheet_share_compose_opt_in_annotation() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "PageSnap".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: vec![
                State {
                    name: "currentPage".to_owned(),
                    ty: Type::Numeric(NumericType::Int32),
                    initial: Expr::Number {
                        raw: "0".to_owned(),
                        ty: NumericType::Int32,
                    },
                    mutable: true,
                    derived: false,
                },
                State {
                    name: "commentsPresented".to_owned(),
                    ty: Type::Bool,
                    initial: Expr::Bool(false),
                    mutable: true,
                    derived: false,
                },
            ],
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![
                Node::FastList {
                    plan: Box::new(ListPlan::Count {
                        count: Expr::Number {
                            raw: "3".to_owned(),
                            ty: NumericType::Int32,
                        },
                        common: ListCommon {
                            axis: ListAxis::Vertical,
                            show_dividers: true,
                            hide_horizontal_scrollbar: false,
                            hide_vertical_scrollbar: false,
                            reverse_layout: false,
                            page_snap: true,
                            item_extent: None,
                            index: "index".to_owned(),
                            key: None,
                            scroll_position: Some("currentPage".to_owned()),
                            component_ref: None,
                            children: vec![Node::Text {
                                value: Expr::String("Feed page".to_owned()),
                                style: TextStyle::default(),
                            }],
                            on_end_reached: None,
                            on_scroll: None,
                            on_scroll_begin_drag: None,
                            on_move: None,
                            swipe_actions: None,
                            sticky_header: None,
                            refresh: None,
                            gap: 0.0.into(),
                            scroll_enabled: None,
                        },
                    }),
                },
                Node::BottomSheet {
                    component_ref: Some(Expr::ComponentRefCreate {
                        namespace: "Nexa".to_owned(),
                        name: "BottomSheet".to_owned(),
                        identity: "comments-sheet".to_owned(),
                    }),
                    is_presented: None,
                    content_sized: false,
                    content_padding: 0.0.into(),
                    corner_radius: None,
                    detents: vec![0.5, 1.0],
                    initial_detent: None,
                    show_drag_indicator: true.into(),
                    allows_dismissal: true.into(),
                    allows_background_interaction: false.into(),
                    should_dismiss_on_back_press: true.into(),
                    background_color: None,
                    scrim_color: None,
                    on_dismiss: Vec::new(),
                    children: vec![Node::Text {
                        value: Expr::String("Comments".to_owned()),
                        style: TextStyle::default(),
                    }],
                },
            ],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("VerticalPager("));
        assert!(kotlin.contains(
            "PagerDefaults.flingBehavior(state = nexaListState0, pagerSnapDistance = PagerSnapDistance.atMost(1))"
        ));
        assert!(kotlin.contains("Modifier.fillMaxSize()"));
        assert!(kotlin.contains("verticalArrangement = Arrangement.Top"));
        assert!(
            kotlin.contains(
                "if (nexaListState0.isScrollInProgress) -1 else nexaListState0.settledPage"
            )
        );
        assert!(kotlin.contains(
            "if (firstVisiblePosition >= 0 && firstVisiblePosition != lastVisiblePosition)"
        ));
        assert_eq!(kotlin.matches("@OptIn(").count(), 7);
        assert!(kotlin.contains("internal fun NexaTextPrimitive("));
        assert!(kotlin.contains("textShadow: NexaGlyphShadow? = null"));
        assert!(kotlin.contains("TextStyle(shadow = resolvedTextShadow)"));
        let primitives = shared_component_primitives();
        assert!(primitives.contains(
            "@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class)\ninternal fun NexaPickerPrimitive("
        ));
        assert!(kotlin.contains(
            "@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.foundation.ExperimentalFoundationApi::class)"
        ));
    }

    #[test]
    fn shared_image_elements_use_compose_scopes_across_navigation_screens() {
        let image = Node::Image {
            source: ImageSource::Asset("hero.png".to_owned()),
            description: "Hero".to_owned(),
            fit: ImageScale::Fit,
            placeholder: None,
            show_loading_indicator: false,
            auto_replay: true,
            style: ViewStyle::default(),
            shared_element: Some(Expr::String("hero-image".to_owned())),
        };
        let module = Module {
            widgets: Vec::new(),
            app_name: "SharedHero".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: vec![Screen {
                id: ScreenId(0),
                name: "Home".to_owned(),
                parameters: Vec::new(),
                return_type: None,
                states: Vec::new(),
                body: vec![image],
                status_bar: None,
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
                on_focus: None,
                on_blur: None,
                navigation_title: None,
            }],
            components: Vec::new(),
            body: vec![Node::NavigationStack {
                root: ScreenId(0),
                arguments: Vec::new(),
                show_navigation_bar: true,
                title_mode: nexa_ir::NavigationTitleMode::Inline,
                title_alignment: nexa_ir::NavigationTitleAlignment::Leading,
                transition: None,
                animation: None,
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("NexaSharedTransitionContent {"));
        assert!(kotlin.contains("SharedTransitionLayout"));
        assert!(kotlin.contains("nexaSharedElementModifier(\"hero-image\")"));
        assert!(
            kotlin
                .contains("LocalNexaAnimatedVisibilityScope provides nexaAnimatedVisibilityScope")
        );
    }

    #[test]
    fn navigation_destinations_get_a_title_and_in_app_back_action() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "NavigationParity".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: vec![State {
                name: "appearanceMode".to_owned(),
                ty: Type::String,
                initial: Expr::String("system".to_owned()),
                mutable: true,
                derived: false,
            }],
            screens: vec![
                Screen {
                    id: ScreenId(0),
                    name: "Home".to_owned(),
                    parameters: Vec::new(),
                    return_type: None,
                    states: Vec::new(),
                    body: vec![Node::Appearance {
                        mode: Expr::State("appearanceMode".to_owned(), Type::String),
                        children: vec![Node::Text {
                            value: Expr::String("Home".to_owned()),
                            style: TextStyle::default(),
                        }],
                    }],
                    status_bar: None,
                    on_appear: None,
                    on_appear_async: false,
                    on_disappear: None,
                    on_focus: None,
                    on_blur: None,
                    navigation_title: None,
                },
                Screen {
                    id: ScreenId(1),
                    name: "Task Details".to_owned(),
                    parameters: Vec::new(),
                    return_type: None,
                    states: vec![
                        State {
                            name: "searchQuery".to_owned(),
                            ty: Type::String,
                            initial: Expr::String(String::new()),
                            mutable: true,
                            derived: false,
                        },
                        State {
                            name: "searchSuggestions".to_owned(),
                            ty: Type::Array(Box::new(Type::String)),
                            initial: Expr::Array(Vec::new()),
                            mutable: true,
                            derived: false,
                        },
                    ],
                    body: vec![
                        Node::Layout {
                            kind: LayoutKind::Column,
                            gap: nexa_ir::NumberExpression::Static(0.0),
                            style: Default::default(),
                            children: vec![Node::Text {
                                value: Expr::String("Details".to_owned()),
                                style: TextStyle::default(),
                            }],
                        },
                        Node::Form {
                            show_dividers: true,
                            hide_horizontal_scrollbar: false,
                            hide_vertical_scrollbar: false,
                            background: None,
                            children: vec![Node::FormSection {
                                title: Some(Expr::String("Settings".to_owned())),
                                footer: None,
                                show_dividers: None,
                                background: None,
                                children: vec![Node::Text {
                                    value: Expr::String("Form content".to_owned()),
                                    style: TextStyle::default(),
                                }],
                            }],
                        },
                    ],
                    status_bar: None,
                    on_appear: None,
                    on_appear_async: false,
                    on_disappear: None,
                    on_focus: None,
                    on_blur: None,
                    navigation_title: Some(nexa_ir::NavigationTitleConfig {
                        title: Some(Expr::String("Task Details".to_owned())),
                        subtitle: Some(Expr::String("Native header".to_owned())),
                        mode: None,
                        alignment: None,
                        searchable: None,
                        search_prompt: None,
                        hide_back_button: false.into(),
                        back_title: None,
                        background: Some(nexa_ir::ColorExpression::Dynamic(Box::new(
                            Expr::String("#FFFFFF".to_owned()),
                        ))),
                        tint: Some(nexa_ir::ColorExpression::Dynamic(Box::new(Expr::String(
                            "#111111".to_owned(),
                        )))),
                        toolbars: vec![Node::Toolbar {
                            placement: nexa_ir::ToolbarPlacement::Trailing,
                            children: vec![Node::Button {
                                label: Expr::String("Save".to_owned()),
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
                            }],
                        }],
                        custom_content: Vec::new(),
                    }),
                },
            ],
            components: Vec::new(),
            body: vec![Node::NavigationStack {
                root: ScreenId(0),
                arguments: Vec::new(),
                show_navigation_bar: true,
                title_mode: nexa_ir::NavigationTitleMode::Inline,
                title_alignment: nexa_ir::NavigationTitleAlignment::Automatic,
                transition: None,
                animation: None,
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        let navigation_host = kotlin
            .split_once("NavHost(")
            .expect("navigation host exists")
            .1
            .split_once("\n        ) {")
            .expect("navigation host arguments end before destinations")
            .0;
        assert!(navigation_host.contains("navController = navController,"));
        assert!(navigation_host.contains("startDestination = \"nexa_screen_0\","));
        assert!(!navigation_host.contains("enterTransition = {"));
        assert!(!navigation_host.contains("slideIntoContainer("));
        assert!(!navigation_host.contains("popEnterTransition = {"));
        assert!(!kotlin.contains("BackHandler(enabled = currentBackStackEntry"));
        assert!(!kotlin.contains("import androidx.activity.compose.BackHandler"));
        let root = kotlin
            .split("composable(route = \"nexa_screen_0\")")
            .nth(1)
            .expect("root destination exists")
            .split("composable(route = \"nexa_screen_1\")")
            .next()
            .expect("root destination ends before the pushed destination");
        let destination = kotlin
            .split("fun nexaScreen1(")
            .nth(1)
            .expect("pushed destination composable exists");

        assert!(!root.contains("Scaffold("));
        assert!(destination.contains("NexaNavigationScreenPrimitive("));
        assert!(destination.contains("title = \"Task Details\""));
        assert!(destination.contains("subtitle = \"Native header\""));
        assert!(destination.contains("barBackground ="));
        assert!(destination.contains("barTint ="));
        assert!(destination.contains("inline = true"));
        assert!(destination.contains("leadingTitle = false"));
        assert!(!destination.contains("hasTrailingActions ="));
        assert!(!destination.contains("firstSection ="));
        assert!(destination.contains(
            "onBack = { navController.currentBackStackEntry?.arguments?.getString(\"__nexaResultId\")?.let { NexaNavigationResultRegistry.cancelIfPending(it) }; if (navController.previousBackStackEntry != null) navController.popBackStack() else nexaModalDismiss?.invoke() }"
        ));
        assert!(kotlin.contains("class NexaRouteState1("));
        assert!(kotlin.contains("nexaBackStackEntry.viewModelStore.get(\"nexa-route-state-1\")"));
        assert!(kotlin.contains("var nexa_searchQuery by nexaRouteState1.nexa_searchQuery"));
        assert!(
            kotlin.contains("val nexa_searchSuggestions = nexaRouteState1.nexa_searchSuggestions")
        );
        assert!(kotlin.contains(
            "mutableStateListOf<String>().also { it.addAll(nexaInitialnexa_searchSuggestions) }"
        ));
        assert!(destination.contains("actions = {"));
        assert!(destination.contains("Button("));
        assert!(kotlin.contains("NexaAppearancePrimitive(mode = nexa_appearanceMode) {"));
        assert!(kotlin.contains("internal fun NexaNavigationScreenPrimitive("));
        assert!(kotlin.contains("internal fun NexaNavigationScaffold("));
        assert!(kotlin.contains("internal fun NexaInlineTopBar("));
        assert!(kotlin.contains("internal fun NexaToolbarRow("));
        assert!(kotlin.contains("LargeFlexibleTopAppBar("));
        assert!(kotlin.contains("androidx.compose.ui.layout.Layout("));
        assert!(!kotlin.contains("LocalNexaFormContentTopInset"));
        assert!(kotlin.contains("exitUntilCollapsedScrollBehavior()"));
        assert!(kotlin.contains(".nestedScroll(scrollBehavior.nestedScrollConnection)"));
        assert!(kotlin.contains("contentDescription = \"Back\""));
        assert!(!destination.contains("NexaNavigationChrome("));
        assert!(!kotlin.contains(".padding(bottom = navigationBarInset)"));
        assert!(!kotlin.contains("import androidx.compose.material3.TopAppBar\n"));

        let mut custom_title_module = module.clone();
        let custom_title = custom_title_module.screens[1]
            .navigation_title
            .as_mut()
            .expect("destination title exists");
        custom_title.title = None;
        custom_title.alignment = Some(nexa_ir::NavigationTitleAlignment::Center);
        custom_title.custom_content.push(Node::Text {
            value: Expr::String("Centered custom title".to_owned()),
            style: TextStyle::default(),
        });
        let custom_title_kotlin = generate(&custom_title_module);
        let custom_title_screen = custom_title_kotlin
            .split("fun nexaScreen1(")
            .nth(1)
            .expect("custom-title screen composable exists");
        assert!(
            custom_title_screen.contains("Box(contentAlignment = Alignment.Center)"),
            "custom-title screen must center its natural-width content"
        );
        assert!(!custom_title_screen.contains(
            "Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center)"
        ));
        assert!(!custom_title_screen.contains(
            "Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center, propagateMinConstraints = true)"
        ));

        let mut large_module = module.clone();
        let Node::NavigationStack { title_mode, .. } = &mut large_module.body[0] else {
            panic!("test module should have a navigation stack");
        };
        *title_mode = nexa_ir::NavigationTitleMode::Large;
        let large_kotlin = generate(&large_module);
        let large_destination = large_kotlin
            .split("composable(route = \"nexa_screen_1\")")
            .nth(1)
            .expect("large-title destination exists");
        assert!(large_destination.contains("nexaTitleInline = false"));

        let mut centered_module = module.clone();
        let Node::NavigationStack {
            title_alignment, ..
        } = &mut centered_module.body[0]
        else {
            panic!("test module should have a navigation stack");
        };
        *title_alignment = nexa_ir::NavigationTitleAlignment::Center;
        let centered_kotlin = generate(&centered_module);
        let centered_destination = centered_kotlin
            .split("composable(route = \"nexa_screen_1\")")
            .nth(1)
            .expect("centered-title destination exists");
        assert!(centered_destination.contains("nexaLeadingTitle = false"));

        let mut leading_module = module.clone();
        let Node::NavigationStack {
            title_alignment, ..
        } = &mut leading_module.body[0]
        else {
            panic!("test module should have a navigation stack");
        };
        *title_alignment = nexa_ir::NavigationTitleAlignment::Leading;
        assert!(generate(&leading_module).contains("nexaLeadingTitle = true"));

        let mut no_trailing_actions_module = module.clone();
        let Node::Layout { children, .. } = &mut no_trailing_actions_module.screens[1].body[0]
        else {
            panic!("destination body should start with a layout");
        };
        children.retain(|node| {
            !matches!(
                node,
                Node::Toolbar {
                    placement: nexa_ir::ToolbarPlacement::Trailing,
                    ..
                }
            )
        });
        let no_toolbar_kotlin = generate(&no_trailing_actions_module);
        let no_toolbar_destination = no_toolbar_kotlin
            .split("composable(route = \"nexa_screen_1\")")
            .nth(1)
            .expect("pushed destination exists");
        assert!(no_toolbar_destination.contains("nexaLeadingTitle = false"));
        assert!(!no_toolbar_kotlin.contains("hasTrailingActions"));
    }

    #[test]
    fn root_navigation_toolbar_uses_inset_aware_chrome_without_back_button() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "RootToolbar".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: vec![Screen {
                id: ScreenId(0),
                name: "Home".to_owned(),
                parameters: Vec::new(),
                return_type: None,
                states: Vec::new(),
                body: vec![Node::Layout {
                    kind: LayoutKind::Column,
                    gap: nexa_ir::NumberExpression::Static(0.0),
                    style: Default::default(),
                    children: vec![Node::Text {
                        value: Expr::String("Home content".to_owned()),
                        style: TextStyle::default(),
                    }],
                }],
                status_bar: None,
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
                on_focus: None,
                on_blur: None,
                navigation_title: Some(nexa_ir::NavigationTitleConfig {
                    title: Some(Expr::String("Home".to_owned())),
                    subtitle: None,
                    mode: None,
                    alignment: None,
                    searchable: None,
                    search_prompt: None,
                    hide_back_button: false.into(),
                    back_title: None,
                    background: None,
                    tint: None,
                    toolbars: vec![Node::Toolbar {
                        placement: nexa_ir::ToolbarPlacement::Trailing,
                        children: vec![Node::Button {
                            label: Expr::String("Save".to_owned()),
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
                        }],
                    }],
                    custom_content: Vec::new(),
                }),
            }],
            components: Vec::new(),
            body: vec![Node::NavigationStack {
                root: ScreenId(0),
                arguments: Vec::new(),
                show_navigation_bar: true,
                title_mode: nexa_ir::NavigationTitleMode::Inline,
                title_alignment: nexa_ir::NavigationTitleAlignment::Automatic,
                transition: None,
                animation: None,
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        let root = kotlin
            .split("fun nexaScreen0(")
            .nth(1)
            .expect("root screen composable exists")
            .split("fun NexaNavigationScreenPrimitive(")
            .next()
            .expect("root screen body exists");

        assert!(root.contains("if (!nexaShowNavigationBar) {"), "{root}");
        assert!(root.contains("NexaNavigationScreenPrimitive("));
        assert!(root.contains("showBackButton = !nexaIsRoot && !false,"));
        assert!(root.contains("actions = {"));
        assert!(root.contains("nexaScreenContent()"));
        assert!(!root.contains(
            "Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End"
        ));
    }

    #[test]
    fn nested_navigation_stacks_reuse_finite_screen_composables() {
        let stack = || Node::NavigationStack {
            root: ScreenId(0),
            arguments: Vec::new(),
            show_navigation_bar: true,
            title_mode: nexa_ir::NavigationTitleMode::Inline,
            title_alignment: nexa_ir::NavigationTitleAlignment::Automatic,
            transition: None,
            animation: None,
        };
        let module = Module {
            widgets: Vec::new(),
            app_name: "NestedNavigation".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: vec![Screen {
                id: ScreenId(0),
                name: "Home".to_owned(),
                parameters: Vec::new(),
                return_type: None,
                states: Vec::new(),
                body: vec![stack()],
                status_bar: None,
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
                on_focus: None,
                on_blur: None,
                navigation_title: None,
            }],
            components: Vec::new(),
            body: vec![stack()],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert_eq!(kotlin.matches("fun nexaScreen0(").count(), 1);
        assert_eq!(
            kotlin
                .matches("composable(route = \"nexa_screen_0\")")
                .count(),
            2
        );
        assert_eq!(kotlin.matches("nexaScreen0(").count(), 3);
    }

    #[test]
    fn configured_spring_maps_response_and_damping_to_compose_physics() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "SpringAnimation".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Layout {
                kind: LayoutKind::Column,
                gap: nexa_ir::NumberExpression::Static(0.0),
                style: ViewStyle {
                    animation: Some(AnimationSpec::Spring {
                        response: 0.35,
                        damping: 0.8,
                    }),
                    ..ViewStyle::default()
                },
                children: vec![Node::Text {
                    value: Expr::String("Animated".to_owned()),
                    style: TextStyle::default(),
                }],
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("spring(dampingRatio = 0.8f, stiffness = 816.32654f)"));
    }

    #[test]
    fn currency_formatting_emits_only_the_reachable_native_helper() {
        let call = Expr::NativeCall {
            receiver: None,
            namespace: "Number".to_owned(),
            name: "formatCurrency".to_owned(),
            arguments: vec![
                (
                    "amount".to_owned(),
                    Expr::Number {
                        raw: "1234.5".to_owned(),
                        ty: NumericType::Float64,
                    },
                ),
                ("currencyCode".to_owned(), Expr::String("EUR".to_owned())),
            ],
            codecs: Vec::new(),
            return_type: Type::String,
            source_span: None,
            is_async: false,
            is_throwing: false,
        };
        let module = Module {
            widgets: Vec::new(),
            app_name: "CurrencyFormatting".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: vec![State {
                name: "price".to_owned(),
                ty: Type::String,
                initial: call,
                mutable: true,
                derived: false,
            }],
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Text {
                value: Expr::State("price".to_owned(), Type::String),
                style: TextStyle::default(),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("nexaFormatCurrency(1234.5, \"EUR\")"));
        assert!(kotlin.contains("internal fun nexaFormatCurrency"));
        assert!(kotlin.contains("java.text.NumberFormat.getCurrencyInstance(locale)"));
    }

    #[test]
    fn conditional_view_transitions_use_native_compose_animated_content() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "ConditionalTransitions".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![
                Node::If {
                    condition: Expr::State("visible".to_owned(), Type::Bool),
                    then_body: vec![Node::Text {
                        value: Expr::String("shown".to_owned()),
                        style: TextStyle::default(),
                    }],
                    else_body: None,
                    transition: Some(ViewTransition::Fade),
                    transition_animation: Some(nexa_ir::AnimationSpec::Tween {
                        duration: 0.24,
                        delay: 0.04,
                        easing: nexa_ir::AnimationEasing::EaseOut,
                    }),
                },
                Node::When {
                    value: Expr::State("visible".to_owned(), Type::Bool),
                    cases: vec![WhenCase {
                        value: Expr::Bool(true),
                        body: vec![Node::Text {
                            value: Expr::String("yes".to_owned()),
                            style: TextStyle::default(),
                        }],
                    }],
                    else_body: Some(vec![Node::Text {
                        value: Expr::String("no".to_owned()),
                        style: TextStyle::default(),
                    }]),
                    transition: Some(ViewTransition::SlideFromBottom),
                    transition_animation: Some(nexa_ir::AnimationSpec::Spring {
                        response: 0.35,
                        damping: 0.8,
                    }),
                },
                Node::When {
                    value: Expr::State("visible".to_owned(), Type::Bool),
                    cases: vec![
                        WhenCase {
                            value: Expr::Bool(true),
                            body: vec![Node::Text {
                                value: Expr::String("exhaustive true".to_owned()),
                                style: TextStyle::default(),
                            }],
                        },
                        WhenCase {
                            value: Expr::Bool(false),
                            body: vec![Node::Text {
                                value: Expr::String("exhaustive false".to_owned()),
                                style: TextStyle::default(),
                            }],
                        },
                    ],
                    else_body: None,
                    transition: None,
                    transition_animation: None,
                },
            ],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("import androidx.compose.animation.AnimatedContent"));
        assert!(kotlin.contains("AnimatedContent(targetState = "));
        assert!(kotlin.contains("fadeIn(animationSpec = androidx.compose.animation.core.tween(durationMillis = 240, delayMillis = 40, easing = androidx.compose.animation.core.LinearOutSlowInEasing)) togetherWith fadeOut(animationSpec = androidx.compose.animation.core.tween(durationMillis = 240, delayMillis = 40, easing = androidx.compose.animation.core.LinearOutSlowInEasing))"));
        assert!(kotlin.contains("slideInVertically(animationSpec = androidx.compose.animation.core.spring(dampingRatio = 0.8f, stiffness = 816.32654f)) { height -> height } togetherWith slideOutVertically(animationSpec = androidx.compose.animation.core.spring(dampingRatio = 0.8f, stiffness = 816.32654f)) { height -> height }"));
        let false_case = kotlin
            .rfind("false -> {")
            .expect("the exhaustive boolean when emits its false case");
        let exhaustive_start = kotlin[..false_case]
            .rfind("when (")
            .expect("the exhaustive boolean when is emitted as a Kotlin when");
        let exhaustive_when = braced_block(&kotlin, exhaustive_start);
        assert!(!exhaustive_when.contains("else ->"));
    }

    #[test]
    fn double_tap_pressable_emits_handler_and_compose_opt_in() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "DoubleTapApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Pressable {
                disabled: nexa_ir::BoolExpression::Static(false),
                haptic: None,
                fill_max_size: true,
                children: vec![Node::Text {
                    value: Expr::String("Tap twice".to_owned()),
                    style: TextStyle::default(),
                }],
                actions: Vec::new(),
                double_tap_actions: vec![Action::Assign {
                    name: "taps".to_owned(),
                    value: Expr::Number {
                        raw: "2".to_owned(),
                        ty: NumericType::Int32,
                    },
                }],
                long_press_duration_ms: nexa_ir::IntExpression::Static(500),
                long_press_actions: Vec::new(),
                context_menu: Vec::new(),
                drag_parameters: Vec::new(),
                drag_actions: Vec::new(),
                pinch_parameter: None,
                pinch_actions: Vec::new(),
                pointer_parameters: Vec::new(),
                pointer_actions: Vec::new(),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);

        assert!(kotlin.contains("import androidx.compose.foundation.combinedClickable"));
        assert!(kotlin.contains("androidx.compose.foundation.ExperimentalFoundationApi::class"));
        assert!(kotlin.contains("combinedClickable("));
        let target_modifiers = kotlin
            .split_once("modifier = Modifier.fillMaxSize()")
            .expect("explicit full-size pressable fills its own layout bounds")
            .1
            .split_once(".combinedClickable(")
            .expect("click handling belongs to the sized target")
            .0;
        assert!(target_modifiers.contains(".defaultMinSize(minHeight = 48.dp)"));
        assert!(target_modifiers.contains(".alpha("));
        assert!(kotlin.contains("contentAlignment = Alignment.Center,"));
        let pressable_arguments = kotlin
            .split(".combinedClickable(")
            .nth(1)
            .expect("pressable combined clickable is generated")
            .split("onClick = {")
            .next()
            .expect("pressable click handler follows its arguments");
        assert!(pressable_arguments.contains("interactionSource = null,"));
        assert!(pressable_arguments.contains("role = Role.Button,"));
        assert!(!pressable_arguments.contains("indication = null"));
        assert!(kotlin.contains("onDoubleClick = {"));
        assert!(!kotlin.contains("onLongClick = {"));
        assert!(!kotlin.contains("import androidx.compose.ui.input.pointer"));
    }

    #[test]
    fn drag_pressable_emits_pointer_input_and_typed_callback() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "DragApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: vec![State {
                name: "distance".to_owned(),
                ty: Type::Numeric(NumericType::Float64),
                initial: Expr::Number {
                    raw: "0.0".to_owned(),
                    ty: NumericType::Float64,
                },
                mutable: true,
                derived: false,
            }],
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Pressable {
                disabled: nexa_ir::BoolExpression::Static(false),
                haptic: None,
                fill_max_size: false,
                children: vec![Node::Text {
                    value: Expr::String("Drag me".to_owned()),
                    style: TextStyle::default(),
                }],
                actions: Vec::new(),
                double_tap_actions: Vec::new(),
                long_press_duration_ms: nexa_ir::IntExpression::Static(500),
                long_press_actions: vec![Action::Assign {
                    name: "distance".to_owned(),
                    value: Expr::Number {
                        raw: "0.0".to_owned(),
                        ty: NumericType::Float64,
                    },
                }],
                context_menu: Vec::new(),
                drag_parameters: vec![
                    "translationX".to_owned(),
                    "translationY".to_owned(),
                    "velocityX".to_owned(),
                    "velocityY".to_owned(),
                ],
                drag_actions: vec![Action::Assign {
                    name: "distance".to_owned(),
                    value: Expr::State("velocityX".to_owned(), Type::Numeric(NumericType::Float64)),
                }],
                pinch_parameter: None,
                pinch_actions: Vec::new(),
                pointer_parameters: Vec::new(),
                pointer_actions: Vec::new(),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);

        assert!(kotlin.contains("import androidx.compose.foundation.gestures.detectDragGestures"));
        assert!(kotlin.contains("import androidx.compose.ui.input.pointer.pointerInput"));
        assert!(kotlin.contains("import androidx.compose.ui.input.pointer.util.VelocityTracker"));
        assert!(kotlin.contains(".pointerInput(nexaDragDensity, !(false))"));
        assert!(kotlin.contains("nexaPressableGestureConsumed"));
        assert!(kotlin.contains(".value = true"));
        assert!(kotlin.contains("if (nexaPressableGestureConsumed"));
        assert!(kotlin.contains("nexaVelocityTracker.calculateVelocity()"));
        assert!(kotlin.contains("val nexaBaseViewConfiguration"));
        assert!(kotlin.contains("remember(nexaBaseViewConfiguration"));
        assert!(kotlin.contains("ViewConfiguration by nexaBaseViewConfiguration"));
        assert!(!kotlin.contains("ViewConfiguration by LocalViewConfiguration.current"));
        assert!(
            kotlin.contains(
                "val nexa_translationX = (nexaTranslationX / nexaDragDensity).toDouble()"
            )
        );
        assert!(kotlin.contains("nexa_distance = nexa_velocityX"));

        let mut translation_only_module = module;
        let Node::Pressable { drag_actions, .. } = &mut translation_only_module.body[0] else {
            panic!("expected Pressable");
        };
        drag_actions[0] = Action::Assign {
            name: "distance".to_owned(),
            value: Expr::State(
                "translationX".to_owned(),
                Type::Numeric(NumericType::Float64),
            ),
        };
        let kotlin = generate(&translation_only_module);
        assert!(!kotlin.contains("import androidx.compose.ui.input.pointer.util.VelocityTracker"));
        assert!(!kotlin.contains("calculateVelocity()"));
    }

    #[test]
    fn pinch_pressable_emits_scale_delta_and_shares_transform_input_with_drag() {
        let state = |name: &str| State {
            name: name.to_owned(),
            ty: Type::Numeric(NumericType::Float64),
            initial: Expr::Number {
                raw: "1.0".to_owned(),
                ty: NumericType::Float64,
            },
            mutable: true,
            derived: false,
        };
        let mut module = Module {
            widgets: Vec::new(),
            app_name: "PinchApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: vec![state("zoom"), state("distance")],
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Pressable {
                disabled: nexa_ir::BoolExpression::Static(false),
                haptic: None,
                fill_max_size: false,
                children: vec![Node::Text {
                    value: Expr::String("Pinch to zoom".to_owned()),
                    style: TextStyle::default(),
                }],
                actions: Vec::new(),
                double_tap_actions: Vec::new(),
                long_press_duration_ms: nexa_ir::IntExpression::Static(500),
                long_press_actions: Vec::new(),
                context_menu: Vec::new(),
                drag_parameters: Vec::new(),
                drag_actions: Vec::new(),
                pinch_parameter: Some("scaleFactor".to_owned()),
                pinch_actions: vec![Action::Assign {
                    name: "zoom".to_owned(),
                    value: Expr::State(
                        "scaleFactor".to_owned(),
                        Type::Numeric(NumericType::Float64),
                    ),
                }],
                pointer_parameters: Vec::new(),
                pointer_actions: Vec::new(),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);

        assert!(
            kotlin.contains("import androidx.compose.foundation.gestures.detectTransformGestures")
        );
        assert!(kotlin.contains("import androidx.compose.ui.input.pointer.pointerInput"));
        assert!(!kotlin.contains("detectDragGestures"));
        // Shared large-title primitives are preloaded into every app, so their
        // imports are present even when this particular module has no title.
        assert!(kotlin.contains("if (nexaZoomChange != 1f)"));
        assert!(kotlin.contains("val nexa_scaleFactor = nexaZoomChange.toDouble()"));
        assert!(kotlin.contains("nexa_zoom = nexa_scaleFactor"));

        let Node::Pressable {
            drag_parameters,
            drag_actions,
            ..
        } = &mut module.body[0]
        else {
            panic!("expected Pressable");
        };
        *drag_parameters = vec![
            "translationX".to_owned(),
            "translationY".to_owned(),
            "velocityX".to_owned(),
            "velocityY".to_owned(),
        ];
        *drag_actions = vec![Action::Assign {
            name: "distance".to_owned(),
            value: Expr::State("velocityX".to_owned(), Type::Numeric(NumericType::Float64)),
        }];
        let kotlin = generate(&module);
        assert!(kotlin.contains("detectTransformGestures { _, nexaPan, nexaZoomChange, _ ->"));
        assert!(!kotlin.contains("detectDragGestures"));
        assert!(kotlin.contains("import android.os.SystemClock"));
        assert!(kotlin.contains("nexa_distance = nexa_velocityX"));
        assert!(kotlin.contains("nexa_zoom = nexa_scaleFactor"));

        let mut standalone_drag = module.body[0].clone();
        let Node::Pressable {
            pinch_parameter,
            pinch_actions,
            ..
        } = &mut standalone_drag
        else {
            panic!("expected Pressable");
        };
        *pinch_parameter = None;
        pinch_actions.clear();
        module.body.push(standalone_drag);

        let kotlin = generate(&module);
        assert!(kotlin.contains("import androidx.compose.foundation.gestures.detectDragGestures"));
        assert!(
            kotlin.contains("import androidx.compose.foundation.gestures.detectTransformGestures")
        );
        assert!(kotlin.contains("import androidx.compose.ui.input.pointer.util.VelocityTracker"));
        assert!(kotlin.contains("import android.os.SystemClock"));
    }

    #[test]
    fn screen_native_class_instances_are_remembered_across_recomposition() {
        let player_type = Type::Plugin {
            namespace: "Video".to_owned(),
            name: "VideoPlayer".to_owned(),
        };
        let native_instance_state = |name: &str| State {
            name: name.to_owned(),
            ty: player_type.clone(),
            initial: Expr::Call {
                name: "Video.VideoPlayer".to_owned(),
                arguments: Vec::new(),
                return_type: player_type.clone(),
                is_async: false,
                is_throwing: false,
                is_constructor: true,
            },
            mutable: false,
            derived: false,
        };
        let module = Module {
            widgets: Vec::new(),
            app_name: "PlayerApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: vec![
                native_instance_state("appPlayer"),
                State {
                    name: "sharedCount".to_owned(),
                    ty: Type::Numeric(NumericType::Int32),
                    initial: Expr::Number {
                        raw: "7".to_owned(),
                        ty: NumericType::Int32,
                    },
                    mutable: true,
                    derived: false,
                },
            ],
            screens: vec![
                Screen {
                    id: ScreenId(0),
                    name: "PlayerScreen".to_owned(),
                    parameters: Vec::new(),
                    return_type: None,
                    states: vec![
                        native_instance_state("player"),
                        State {
                            name: "screenCount".to_owned(),
                            ty: Type::Numeric(NumericType::Int32),
                            initial: Expr::Number {
                                raw: "1".to_owned(),
                                ty: NumericType::Int32,
                            },
                            mutable: true,
                            derived: false,
                        },
                    ],
                    body: vec![Node::NavigationLink {
                        destination: ScreenId(1),
                        arguments: Vec::new(),
                        guard: None,
                        presentation: nexa_ir::NavigationPresentation::Card,
                        detents: Vec::new(),
                        transition: None,
                        animation: None,
                        children: vec![Node::Text {
                            value: Expr::String("Push another instance".to_owned()),
                            style: TextStyle::default(),
                        }],
                    }],
                    status_bar: None,
                    on_appear: None,
                    on_appear_async: false,
                    on_disappear: None,
                    on_focus: None,
                    on_blur: None,
                    navigation_title: None,
                },
                Screen {
                    id: ScreenId(1),
                    name: "Details".to_owned(),
                    parameters: Vec::new(),
                    return_type: None,
                    states: Vec::new(),
                    body: vec![Node::Button {
                        label: Expr::String("Play shared player".to_owned()),
                        icon: None,
                        loading: None,
                        disabled: None,
                        style: None,
                        size: None,
                        shape: None,
                        tint: None,
                        glass: false,
                        accessibility_label: None,
                        actions: vec![Action::Expression(Expr::NativeCall {
                            receiver: Some(Box::new(Expr::State(
                                "appPlayer".to_owned(),
                                player_type.clone(),
                            ))),
                            namespace: "Video".to_owned(),
                            name: "play".to_owned(),
                            arguments: Vec::new(),
                            codecs: Vec::new(),
                            return_type: Type::Void,
                            source_span: None,
                            is_async: false,
                            is_throwing: false,
                        })],
                    }],
                    status_bar: None,
                    on_appear: None,
                    on_appear_async: false,
                    on_disappear: None,
                    on_focus: None,
                    on_blur: None,
                    navigation_title: None,
                },
            ],
            components: Vec::new(),
            body: vec![Node::NavigationStack {
                root: ScreenId(0),
                arguments: Vec::new(),
                show_navigation_bar: true,
                title_mode: nexa_ir::NavigationTitleMode::Inline,
                title_alignment: nexa_ir::NavigationTitleAlignment::Leading,
                transition: None,
                animation: None,
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        let (_, project_features) = generate_units_with_project_features(&module);
        assert!(project_features.uses_saveable_state);
        let state_name = nexa_codegen::names::state_name("player");
        let app_state_name = nexa_codegen::names::state_name("appPlayer");
        let screen_function = kotlin
            .find("fun nexaScreen0(")
            .expect("screen body must be emitted in a reusable composable");
        let screen_player = kotlin
            .find(&format!(
                "val {state_name}: VideoPlayer = nexaRouteState0.{state_name}"
            ))
            .expect("screen native object must be held by its navigation entry");
        let screen_count = kotlin
            .find("var nexa_screenCount by rememberSaveable { mutableIntStateOf(1) }")
            .or_else(|| kotlin.find("var nexa_screenCount by nexaRouteState0.nexa_screenCount"))
            .expect("screen-local scalar state must survive route changes");
        let app_state = kotlin
            .find("var nexa_sharedCount by rememberSaveable { mutableIntStateOf(7) }")
            .expect("app scalar state must survive activity recreation above navigation");
        let nav_host = kotlin.find("NavHost(").expect("navigation host exists");
        assert!(screen_function < screen_player && screen_player < screen_count);
        assert!(screen_count < nav_host);
        assert!(app_state < nav_host);
        assert!(kotlin.contains("class NexaRouteState0("));
        assert!(kotlin.contains("nexaBackStackEntry.viewModelStore.get(\"nexa-route-state-0\")"));
        assert!(kotlin.contains(&format!(
            "val {app_state_name}: VideoPlayer = remember {{ VideoPlayer() }}"
        )));
        assert!(kotlin.contains("import androidx.compose.runtime.saveable.rememberSaveable"));
        assert!(kotlin.contains("composable(route = \"nexa_screen_1\")"));
        assert!(kotlin.contains("nexa_appPlayer.play()"));
        assert!(kotlin.contains("NexaNavigationLinkPrimitive("));
        assert!(kotlin.contains("onClick = { navController.navigate(\"nexa_screen_1\") }"));
        assert!(kotlin.contains("isDisclosureLabel = true"));
        assert!(kotlin.contains("isDisclosureLabel && LocalNexaNavigationFormRow.current"));
        assert!(kotlin.contains("Icons.Filled.ChevronRight"));
        assert!(kotlin.contains("Modifier.size(androidx.compose.ui.unit.Dp(22f))"));
        assert!(kotlin.contains("onSurfaceVariant.copy(alpha = 0.5f)"));
    }

    #[test]
    fn component_native_class_instances_are_remembered_across_recomposition() {
        let player_type = Type::Plugin {
            namespace: "Video".to_owned(),
            name: "VideoPlayer".to_owned(),
        };
        let module = Module {
            widgets: Vec::new(),
            app_name: "PlayerApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: vec![Component {
                name: "PlayerPanel".to_owned(),
                source_file: None,
                parameters: Vec::new(),
                states: vec![State {
                    name: "player".to_owned(),
                    ty: player_type.clone(),
                    initial: Expr::Call {
                        name: "Video.VideoPlayer".to_owned(),
                        arguments: Vec::new(),
                        return_type: player_type,
                        is_async: false,
                        is_throwing: false,
                        is_constructor: true,
                    },
                    mutable: false,
                    derived: false,
                }],
                body: Vec::new(),
                ref_methods: Vec::new(),
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
            }],
            body: vec![Node::ComponentCall {
                name: "PlayerPanel".to_owned(),
                arguments: Vec::new(),
                component_ref: None,
                children: None,
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        let state_name = nexa_codegen::names::state_name("player");
        assert!(kotlin.contains(&format!(
            "val {state_name}: VideoPlayer = remember {{ VideoPlayer() }}"
        )));
    }

    #[test]
    fn coroutine_scopes_are_emitted_only_for_ui_scopes_that_launch_tasks() {
        fn task_launch() -> Action {
            Action::TaskLaunch {
                handle: None,
                executor: TaskExecutor::Main,
                actions: Vec::new(),
            }
        }

        fn pressable_with_task() -> Node {
            Node::Pressable {
                disabled: nexa_ir::BoolExpression::Static(false),
                haptic: None,
                fill_max_size: false,
                children: Vec::new(),
                actions: vec![task_launch()],
                double_tap_actions: Vec::new(),
                long_press_duration_ms: nexa_ir::IntExpression::Static(500),
                long_press_actions: Vec::new(),
                context_menu: Vec::new(),
                drag_parameters: Vec::new(),
                drag_actions: Vec::new(),
                pinch_parameter: None,
                pinch_actions: Vec::new(),
                pointer_parameters: Vec::new(),
                pointer_actions: Vec::new(),
            }
        }

        let module = Module {
            widgets: Vec::new(),
            app_name: "TaskScopeProbe".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: vec![Screen {
                id: ScreenId(0),
                name: "BusyScreen".to_owned(),
                parameters: Vec::new(),
                return_type: None,
                states: Vec::new(),
                body: vec![pressable_with_task()],
                status_bar: None,
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
                on_focus: None,
                on_blur: None,
                navigation_title: None,
            }],
            components: vec![
                Component {
                    name: "IdlePanel".to_owned(),
                    source_file: None,
                    parameters: Vec::new(),
                    states: Vec::new(),
                    body: Vec::new(),
                    ref_methods: Vec::new(),
                    on_appear: None,
                    on_appear_async: false,
                    on_disappear: None,
                },
                Component {
                    name: "BusyPanel".to_owned(),
                    source_file: None,
                    parameters: Vec::new(),
                    states: Vec::new(),
                    body: vec![pressable_with_task()],
                    ref_methods: Vec::new(),
                    on_appear: None,
                    on_appear_async: false,
                    on_disappear: None,
                },
            ],
            body: vec![Node::NavigationStack {
                root: ScreenId(0),
                arguments: Vec::new(),
                show_navigation_bar: true,
                title_mode: nexa_ir::NavigationTitleMode::Inline,
                title_alignment: nexa_ir::NavigationTitleAlignment::Leading,
                transition: None,
                animation: None,
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        let scope_declaration = "val nexaTaskScope = rememberCoroutineScope()";
        assert_eq!(
            kotlin.matches(scope_declaration).count(),
            1,
            "unexpected Compose scope placements:\n{kotlin}"
        );
        let screen_function = kotlin
            .find("fun nexaScreen0(")
            .expect("busy screen composable was generated");
        let screen_scope = kotlin
            .find("val nexaTaskScope = nexaBackStackEntry.lifecycleScope")
            .expect("screen task scope follows the navigation entry lifecycle");
        let nav_host = kotlin.find("NavHost(").expect("navigation host exists");
        assert!(
            screen_function < screen_scope && screen_scope < nav_host,
            "screen task scope must be declared in its reusable composable"
        );
        let busy_panel = kotlin
            .split_once("NexaBusyPanelComponent() {")
            .expect("busy component was generated")
            .1
            .split_once("\n}")
            .expect("busy component body closes")
            .0;
        assert!(busy_panel.contains(scope_declaration));
        let idle_panel = kotlin
            .split_once("NexaIdlePanelComponent() {")
            .expect("idle component was generated")
            .1
            .split_once("\n}")
            .expect("idle component body closes")
            .0;
        assert!(!idle_panel.contains(scope_declaration));
    }

    #[test]
    fn semantic_text_font_roles_emit_shared_native_metrics() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "SemanticTextStyle".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Text {
                value: Expr::String("Task description".to_owned()),
                style: TextStyle {
                    font_style: Some(nexa_ir::TextFontStyle::Subheadline),
                    ..TextStyle::default()
                },
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let generated = generate(&module);
        assert!(generated.contains("fontSize = 15.sp"));
        assert!(!generated.contains("fontWeight = FontWeight.Normal"));
    }

    #[test]
    fn ota_generation_emits_aot_state_exporter_aot_does_not() {
        let module = Module {
            widgets: Vec::new(),
            app_name: "ExportApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            background_tasks: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            globals: Vec::new(),
            states: vec![
                nexa_ir::State {
                    name: "counter".to_owned(),
                    ty: Type::Numeric(NumericType::Int32),
                    initial: Expr::Number {
                        raw: "0".to_owned(),
                        ty: NumericType::Int32,
                    },
                    mutable: true,
                    derived: false,
                },
                nexa_ir::State {
                    name: "items".to_owned(),
                    ty: Type::Array(Box::new(Type::String)),
                    initial: Expr::Array(vec![]),
                    mutable: true,
                    derived: false,
                },
            ],
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Text {
                value: Expr::String("Ready".to_owned()),
                style: TextStyle::default(),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };
        let (aot_units, _) = generate_units_with_project_features(&module);
        let aot = join_units(aot_units.into_files(&[], ""));
        assert!(
            !aot.contains("NexaAotStateExportRegistry") && !aot.contains("NexaAotStateEntry"),
            "pure AOT generation must stay free of portable-runtime references"
        );
        let (ota_units, _) = generate_ota_units_with_project_features(&module);
        let ota = join_units(ota_units.into_files(&[], ""));
        let owner = aot_stable_u32("ExportApp::owner::app");
        let counter_id = aot_stable_u32("ExportApp::state::counter");
        assert!(
            ota.contains("internal object NexaAotStateExportRegistry"),
            "OTA generation must emit the export registry"
        );
        assert!(
            ota.contains(&format!(
                "declarationOwner = {owner}u, mountedInstance = 0uL, collectionItemKey = null, stateDeclaration = {counter_id}u"
            )),
            "counter identity must follow the portable scheme: {ota}"
        );
        assert!(
            ota.contains(&format!(
                "typeFingerprint = byteArrayOf({}), value = dev.nexa.runtime.portable.NexaAotStateValue.I32(nexa_counter)",
                vec!["3"; 32].join(", ")
            )),
            "Int32 slot must export with fingerprint [3; 32]"
        );
        assert!(
            !ota.contains("I32(nexa_items)"),
            "list slots are not exportable (allocation-order fingerprint)"
        );
    }

    #[test]
    fn generates_result_and_try_in_kotlin() {
        let err_type = Type::Enum("AppError".to_owned());
        let module = Module {
            widgets: Vec::new(),
            app_name: "ResultApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            background_tasks: Vec::new(),
            enums: vec![nexa_ir::EnumDecl {
                name: "AppError".to_owned(),
                cases: vec!["NotFound".to_owned(), "Unauthorized".to_owned()],
                case_payloads: Vec::new(),
            }],
            structs: Vec::new(),
            functions: vec![
                Function {
                    name: "fetchCode".to_owned(),
                    receiver: None,
                    class_initializers: Vec::new(),
                    is_async: false,
                    is_throwing: false,
                    failure_type: None,
                    parameters: Vec::new(),
                    locals: Vec::new(),
                    body_actions: None,
                    return_type: Type::Result(
                        Box::new(Type::Numeric(NumericType::Int32)),
                        Box::new(err_type.clone()),
                    ),
                    body: Expr::ResultOk {
                        value: Box::new(Expr::Number {
                            raw: "42".to_owned(),
                            ty: NumericType::Int32,
                        }),
                        value_type: Type::Numeric(NumericType::Int32),
                        error_type: err_type.clone(),
                    },
                },
                Function {
                    name: "compute".to_owned(),
                    receiver: None,
                    class_initializers: Vec::new(),
                    is_async: false,
                    is_throwing: false,
                    failure_type: None,
                    parameters: Vec::new(),
                    locals: Vec::new(),
                    body_actions: None,
                    return_type: Type::Result(
                        Box::new(Type::Numeric(NumericType::Int32)),
                        Box::new(err_type.clone()),
                    ),
                    body: Expr::Try {
                        expr: Box::new(Expr::Call {
                            name: "fetchCode".to_owned(),
                            arguments: Vec::new(),
                            return_type: Type::Result(
                                Box::new(Type::Numeric(NumericType::Int32)),
                                Box::new(err_type.clone()),
                            ),
                            is_async: false,
                            is_throwing: false,
                            is_constructor: false,
                        }),
                        value_type: Type::Numeric(NumericType::Int32),
                        error_type: err_type.clone(),
                    },
                },
            ],
            globals: Vec::new(),
            states: Vec::new(),
            screens: Vec::new(),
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
        };

        let kotlin = generate(&module);
        assert!(
            kotlin.contains("public typealias NexaResult<T, E> = dev.nexa.core.NexaResult<T, E>")
        );
        assert!(kotlin.contains("NexaResult<Int, NexaAppError>"));
        assert!(kotlin.contains("dev.nexa.core.NexaResult.Success(42)"));
        assert!(kotlin.contains("nexa_fn_fetchCode().getOrThrow()"));
    }

    #[test]
    fn screen_result_state_emits_shared_result_definition() {
        // A screen-local `Result` state renders `NexaResult<…>` in the screen
        // composable, so the generated alias to the shared runtime class must be emitted even though
        // no function, app state, struct, or component mentions `Result`.
        let err_type = Type::Enum("AppError".to_owned());
        let result_ty = Type::Result(
            Box::new(Type::Numeric(NumericType::Int32)),
            Box::new(err_type.clone()),
        );
        let module = Module {
            widgets: Vec::new(),
            app_name: "ScreenResultApp".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: vec![nexa_ir::EnumDecl {
                name: "AppError".to_owned(),
                cases: vec!["NotFound".to_owned()],
                case_payloads: Vec::new(),
            }],
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: Vec::new(),
            screens: vec![Screen {
                id: ScreenId(0),
                name: "Main".to_owned(),
                parameters: Vec::new(),
                return_type: None,
                states: vec![State {
                    name: "loadResult".to_owned(),
                    ty: result_ty,
                    initial: Expr::ResultOk {
                        value: Box::new(Expr::Number {
                            raw: "0".to_owned(),
                            ty: NumericType::Int32,
                        }),
                        value_type: Type::Numeric(NumericType::Int32),
                        error_type: err_type,
                    },
                    mutable: false,
                    derived: false,
                }],
                body: vec![Node::Text {
                    value: Expr::String("Hello".to_owned()),
                    style: TextStyle::default(),
                }],
                status_bar: None,
                on_appear: None,
                on_appear_async: false,
                on_disappear: None,
                on_focus: None,
                on_blur: None,
                navigation_title: None,
            }],
            components: Vec::new(),
            body: vec![Node::NavigationStack {
                root: ScreenId(0),
                arguments: Vec::new(),
                show_navigation_bar: true,
                title_mode: nexa_ir::NavigationTitleMode::Inline,
                title_alignment: nexa_ir::NavigationTitleAlignment::Leading,
                transition: None,
                animation: None,
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        let state_name = nexa_codegen::names::state_name("loadResult");
        assert!(
            kotlin.contains("public typealias NexaResult<T, E> = dev.nexa.core.NexaResult<T, E>"),
            "screen-local Result state must pull in the shared runtime alias"
        );
        assert!(kotlin.contains(&format!(
            "val {state_name}: NexaResult<Int, NexaAppError> = dev.nexa.core.NexaResult.Success(0)"
        )));
    }

    #[test]
    fn app_user_class_instances_use_remember_binding() {
        let class_type = Type::Class {
            name: "NoteStore".to_owned(),
            fields: vec![(
                "notes".to_owned(),
                Type::Signal(Box::new(Type::Array(Box::new(Type::String)))),
            )],
            constructor_parameter_count: 0,
        };
        let module = Module {
            widgets: Vec::new(),
            app_name: "Demo".to_owned(),
            plugins: Vec::new(),
            plugin_assets: Vec::new(),
            enums: Vec::new(),
            structs: Vec::new(),
            functions: Vec::new(),
            background_tasks: Vec::new(),
            globals: Vec::new(),
            states: vec![
                State {
                    name: "store".to_owned(),
                    ty: class_type.clone(),
                    initial: Expr::Call {
                        name: "NoteStore".to_owned(),
                        arguments: Vec::new(),
                        return_type: class_type.clone(),
                        is_async: false,
                        is_throwing: false,
                        is_constructor: true,
                    },
                    mutable: false,
                    derived: false,
                },
                State {
                    name: "notes".to_owned(),
                    ty: Type::Signal(Box::new(Type::Array(Box::new(Type::String)))),
                    initial: Expr::Member {
                        base: Box::new(Expr::State("store".to_owned(), class_type)),
                        name: "notes".to_owned(),
                        optional: false,
                        base_type: Type::Class {
                            name: "NoteStore".to_owned(),
                            fields: Vec::new(),
                            constructor_parameter_count: 0,
                        },
                        field_type: Type::Signal(Box::new(Type::Array(Box::new(Type::String)))),
                        kind: nexa_ir::MemberKind::ClassField("notes".to_owned()),
                    },
                    mutable: false,
                    derived: false,
                },
            ],
            screens: Vec::new(),
            components: Vec::new(),
            body: vec![Node::Text {
                value: Expr::String("Hello".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };

        let kotlin = generate(&module);
        assert!(kotlin.contains("val nexa_store: NexaNoteStore = remember { NexaNoteStore() }"));
    }
}
