use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

use nexa_backend_kotlin::KotlinBackend;
use nexa_backend_swift::SwiftBackend;
use nexa_codegen::Backend;
use nexa_ir::{
    AccessibilityRole, Alignment, Dimension, Expr, LayoutKind, ListAxis, ListCommon, ListPlan,
    Module, Node, NumericType, PropertyValue, Screen, ScreenId, ViewStyle,
};
use nexa_syntax::catalog;
use serde_json::Value;

fn variants(source: &str, enum_name: &str) -> BTreeSet<String> {
    let marker = format!("pub enum {enum_name} {{");
    let body = source
        .split_once(&marker)
        .unwrap_or_else(|| panic!("IR enum {enum_name} was not found"))
        .1
        .split_once("\n}")
        .unwrap_or_else(|| panic!("IR enum {enum_name} has no closing brace"))
        .0;
    body.lines()
        .filter_map(|line| {
            let line = line.strip_prefix("    ")?;
            if line.starts_with(' ') {
                return None;
            }
            let name = line
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect::<String>();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

fn public_enums(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .filter_map(|line| line.strip_prefix("pub enum "))
        .filter_map(|declaration| declaration.split_once(' ').map(|(name, _)| name))
        .map(str::to_owned)
        .collect()
}

/// Returns documented cases that remain outside DevRuntime's compiled host.
fn dev_boundary(enum_name: &str, variant_name: &str) -> Option<&'static str> {
    match (enum_name, variant_name) {
        // Plugin class values can refer only to native types compiled into
        // the host; hot reload cannot load a new native plugin implementation.
        ("Type", "Plugin") => Some("partial"),
        // Interpreted user classes support constructors, methods and fields,
        // but IR does not yet carry stored-property initializers for classes
        // with no instance methods.
        ("Type", "Class") | ("MemberKind", "ClassField") => Some("partial"),
        _ => None,
    }
}

#[test]
fn sync_and_async_dev_calls_share_native_builtin_dispatch() {
    let swift = include_str!("../../../runtime/ios/NexaDevNativeApis.swift");
    let kotlin = include_str!("../../../runtime/android/NexaDevNativeApis.kt");

    let swift_shared = swift
        .split_once("private func invokeSharedNative(")
        .expect("iOS shared native dispatcher")
        .1
        .split_once("func invokeNativeAsync(")
        .expect("iOS async dispatcher")
        .0;
    let kotlin_shared = kotlin
        .split_once("private fun NexaDevStateStore.invokeSharedNative(")
        .expect("Android shared native dispatcher")
        .1
        .split_once("internal suspend fun NexaDevStateStore.invokeNativeAsync(")
        .expect("Android async dispatcher")
        .0;

    for namespace in ["Clipboard", "Storage", "Locale", "Crypto", "Path", "File"] {
        assert!(
            swift_shared.contains(&format!("case \"{namespace}\""))
                || swift_shared.contains(&format!("case \"{namespace}\" where")),
            "iOS shared dispatcher is missing {namespace}"
        );
        assert!(
            kotlin_shared.contains(&format!("\"{namespace}\" ->")),
            "Android shared dispatcher is missing {namespace}"
        );
    }
    assert_eq!(
        swift
            .matches("invokeSharedNative(\n            namespace: namespace")
            .count(),
        2,
        "iOS sync and async calls must use the shared dispatcher"
    );
    assert_eq!(
        kotlin
            .matches("invokeSharedNative(namespace, name, options, codecs)")
            .count(),
        2,
        "Android sync and async calls must use the shared dispatcher"
    );
}

#[test]
fn android_dev_network_headers_are_checked_before_string_map_use() {
    let kotlin = include_str!("../../../runtime/android/NexaDevNativeApis.kt");

    assert!(kotlin.contains("private fun nexaDevStringMap(value: Any?): Map<String, String>"));
    assert!(kotlin.contains("val headers = nexaDevStringMap(options[\"headers\"])"));
    assert!(
        !kotlin.contains("as? Map<String, String>"),
        "runtime header decoding must avoid Kotlin's unchecked generic map cast"
    );
}

#[test]
fn user_classes_are_interpreted_by_both_dev_runtimes() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state evaluator");
    let swift_classes = fs::read_to_string(root.join("../../runtime/ios/NexaDevClasses.swift"))
        .expect("read iOS class evaluator");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state evaluator");
    for marker in [
        "is_constructor",
        "__NexaUserClass:",
        "ClassStaticField",
        "moduleValues",
    ] {
        assert!(
            swift.contains(marker) || swift_classes.contains(marker),
            "iOS class runtime missing {marker}"
        );
        assert!(
            kotlin.contains(marker),
            "Android class runtime missing {marker}"
        );
    }
    assert!(swift_classes.contains("functionScope.merge(instance.fields)"));
    assert!(kotlin.contains("callLocals = instance.fields.toMutableMap()"));
}

#[test]
fn ios_screen_scoped_hot_reload_renders_the_latest_screen_body() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let state = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS DevRuntime state store");
    let program_frame =
        fs::read_to_string(root.join("../../runtime/ios/NexaDevProgramFrame.swift"))
            .expect("read iOS DevRuntime program frame compiler");

    let node_list = swift
        .split_once("struct NexaDevNodeList: View {")
        .expect("find iOS DevRuntime node list")
        .1;
    assert!(node_list.contains("var screenName: String?"));
    assert!(node_list.contains("store.screen(named: screenName)"));
    assert!(node_list.contains("screen[\"body\"] as? [Any]"));
    assert!(node_list.contains("let activeNodes = resolvedNodes"));
    assert!(node_list.contains("store.revisionObserver(for: stateScope)"));

    let screen_renderer = swift
        .split_once("private struct NexaDevScreenContentView: View {")
        .expect("find iOS screen renderer")
        .1
        .split_once("private struct NexaDevScreenEdgeStepModifier")
        .expect("find the end of the iOS screen renderer")
        .0;
    assert!(screen_renderer.contains("screenName: name"));
    assert!(state.contains("invalidateScreenScopes(named: name)"));
    assert!(state.contains("screenDeclarationsByName[name]"));
    assert!(!state.contains("screens.first(where: { $0[\"name\"] as? String == name })"));
    assert!(
        program_frame.contains("compileSourceLocatedExpressions(Array(screenDeclarations.values))")
    );
}

#[test]
fn component_declaration_lookup_is_indexed_in_both_dev_runtimes() {
    let (root, _) = fixture();
    let swift_state = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS DevRuntime state store");
    let swift_renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin_state = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android DevRuntime state store");
    let kotlin_renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(swift_state.contains("componentDeclaration(named name: String)"));
    assert!(swift_renderer.contains("store.componentDeclaration(named: name)"));
    assert!(kotlin_state.contains("fun componentDeclaration(name: String): JSONObject?"));
    assert!(kotlin_renderer.contains("store.componentDeclaration(name)"));
}

#[test]
fn android_disabled_pressable_fades_content_in_aot_and_devruntime() {
    let (root, _) = fixture();
    let kotlin_codegen = fs::read_to_string(
        root.join("../../crates/nexa-backend-kotlin/src/generator/components/controls.rs"),
    )
    .expect("read Android AOT control generator");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(kotlin_codegen.contains(".alpha(if ({enabled}) 1f else 0.5f)"));
    assert!(kotlin_runtime.contains(".alpha(if (disabled) 0.5f else 1f)"));
}

#[test]
fn pressable_reserves_a_cross_platform_minimum_hit_target_in_both_runtimes() {
    let (root, _) = fixture();
    let swift_codegen = fs::read_to_string(
        root.join("../../crates/nexa-backend-swift/src/generator/components/controls.rs"),
    )
    .expect("read iOS AOT control generator");
    let swift_runtime = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin_codegen = fs::read_to_string(
        root.join("../../crates/nexa-backend-kotlin/src/generator/components/controls.rs"),
    )
    .expect("read Android AOT control generator");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(swift_codegen.contains("SpatialTapGesture(coordinateSpace: .local)"));
    assert!(swift_codegen.contains("out.push_str(\".accessibilityAddTraits(.isButton)\")"));
    assert!(swift_codegen.contains("out.push_str(\".contentShape(.interaction, Rectangle())\")"));
    assert!(swift_codegen.contains("out.push_str(\".opacity((\")"));
    assert!(swift_runtime.contains("SpatialTapGesture(coordinateSpace: .local)"));
    assert!(swift_runtime.contains("geometry.size).contains(value.location)"));
    assert!(swift_runtime.contains(".opacity(disabled ? 0.5 : 1.0)"));
    assert!(swift_runtime.contains(".contentShape(.interaction, Rectangle())"));
    assert!(!swift_runtime.contains("let button = Button {"));
    assert!(kotlin_codegen.contains(".defaultMinSize(minHeight = 48.dp)"));
    assert!(kotlin_codegen.contains(".alpha(if ({enabled}) 1f else 0.5f)"));
    assert!(kotlin_runtime.contains(".defaultMinSize(minHeight = 48.dp)"));
    assert!(kotlin_runtime.contains(".alpha(if (disabled) 0.5f else 1f)"));
}

#[test]
fn reusable_component_refs_capture_typed_methods_in_both_dev_runtimes() {
    let (root, _) = fixture();
    let swift_state = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS DevRuntime state store");
    let swift_renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let swift_native = fs::read_to_string(root.join("../../runtime/ios/NexaDevNativeApis.swift"))
        .expect("read iOS DevRuntime native calls");
    let kotlin_state = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android DevRuntime state store");
    let kotlin_renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let kotlin_native = fs::read_to_string(root.join("../../runtime/android/NexaDevNativeApis.kt"))
        .expect("read Android DevRuntime native calls");

    for (runtime, source, markers) in [
        (
            "iOS",
            swift_state.as_str(),
            vec![
                "NexaDevKeys.refMethods",
                "functions = installedFunctions",
                "attachedParameters",
            ],
        ),
        (
            "Android",
            kotlin_state.as_str(),
            vec![
                "NexaDevKeys.REF_METHODS",
                "functions = installedFunctions",
                "attachedParameters",
            ],
        ),
    ] {
        for marker in markers {
            assert!(
                source.contains(marker),
                "{runtime} DevRuntime is missing {marker}"
            );
        }
    }

    for (runtime, source, markers) in [
        (
            "iOS",
            swift_renderer.as_str(),
            vec![
                "componentRef?.attach(scope: componentScope, parameters: componentParameters)",
                "component/\\(name)/\\(componentIdentity)",
                "componentRef.map { \"ref/\\($0.identity)\" } ?? identity",
                "store.clearNativeTasks(scope: componentScope)",
            ],
        ),
        (
            "Android",
            kotlin_renderer.as_str(),
            vec![
                "componentRef?.attach(componentScope, parameters)",
                "component/$name/ref/${it.identity}",
                "val componentInstanceId = store.stableNodeIdentity(node)",
                "?: remember(name) { java.util.UUID.randomUUID().toString() }",
                "store.clearNativeTasks(componentScope)",
            ],
        ),
    ] {
        for marker in markers {
            assert!(
                source.contains(marker),
                "{runtime} DevRuntime is missing {marker}"
            );
        }
    }

    assert!(kotlin_state.contains("attachedParameters = parameters"));
    assert!(
        !kotlin_state.contains("attachedParameters = parameters.toMap()"),
        "component ref attachment should reuse the renderer-owned argument map"
    );
    assert!(swift_native.contains("locals: reference.attachedParameters"));
    assert!(swift_native.contains("[\"Err\": [\"NotAttached\": NSNull()]]"));
    assert!(swift_native.contains("if declaration[\"is_async\"] as? Bool == true"));
    assert!(swift_native.contains("nexaDevComponentRefFailure(failure)"));
    assert!(
        swift_native.contains("nexaDevComponentRefResult(result, returnsResult: returnsResult)")
    );
    assert!(swift_native.contains("[\"Err\": [\"Failure\": failure]]"));
    assert!(kotlin_native.contains("reference.attachedParameters"));
    assert!(kotlin_native.contains("mapOf(\"Err\" to mapOf(\"NotAttached\" to JSONObject.NULL))"));
    assert!(kotlin_native.contains("declaration.optBoolean(\"is_async\")"));
    assert!(kotlin_native.contains("componentRefFailure(failure)"));
    assert!(kotlin_native.contains("componentRefResult("));
    assert!(kotlin_native.contains("\"Failure\" to (outcome[\"Err\"]"));
}

#[test]
fn scroll_view_dev_runtime_preserves_viewport_dimensions_and_typed_controls() {
    let (root, _) = fixture();
    let swift_renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let swift_native = fs::read_to_string(root.join("../../runtime/ios/NexaDevNativeApis.swift"))
        .expect("read iOS DevRuntime native calls");
    let swift_scroll_helper = fs::read_to_string(
        root.join("../../crates/nexa-backend-swift/src/generator/components/scroll_view.swift"),
    )
    .expect("read iOS AOT scroll ref helper");
    let kotlin_renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let kotlin_native = fs::read_to_string(root.join("../../runtime/android/NexaDevNativeApis.kt"))
        .expect("read Android DevRuntime native calls");

    let swift_scroll = section(&swift_renderer, "case \"ScrollView\":", "case \"Layout\":");
    let kotlin_scroll = section(&kotlin_renderer, "\"ScrollView\" -> {", "\"Layout\" -> {");

    for marker in [
        "NexaScrollViewPrimitive(",
        "hideHorizontalScrollbar: fields[NexaDevKeys.hideHorizontalScrollbar] as? Bool ?? true",
        "hideVerticalScrollbar: fields[NexaDevKeys.hideVerticalScrollbar] as? Bool ?? true",
        "NexaDevSizeModifier(style: style, store: store, locals: locals, scope: scope, frameAlignment: .topLeading)",
        "NexaScrollContent",
        "NexaDevSurfaceModifier(style: style, store: store, locals: locals, scope: scope)",
    ] {
        assert!(
            swift_scroll.contains(marker),
            "iOS ScrollView is missing {marker}"
        );
    }
    // The size modifier keeps parent-relative dimensions for ScrollView styles.
    let swift_size = section(
        &swift_renderer,
        "private struct NexaDevSizeModifier: ViewModifier {",
        "private struct NexaDevOpacityStepModifier",
    );
    assert!(
        swift_size.contains(
            "nexaDevDimension(style[\"width\"], store: store, locals: locals, scope: scope)"
        ),
        "iOS size modifier must resolve fixed and parent-relative width dimensions"
    );
    assert!(
        swift_size.contains("NexaDevParentRelativeStepModifier("),
        "iOS size modifier must apply parent-relative dimensions"
    );
    let swift_surface = section(
        &swift_renderer,
        "private struct NexaDevSurfaceModifier: ViewModifier {",
        "private struct NexaDevGeneralStyleModifier",
    );
    for marker in [
        "NexaDevCornerClipStepModifier(",
        "NexaDevBorderOverlayStepModifier(",
        "NexaDevEffectsModifier(style: style, store: store, locals: locals, scope: scope)",
    ] {
        assert!(
            swift_surface.contains(marker),
            "iOS surface styling is missing {marker}"
        );
    }
    let swift_border = section(
        &swift_renderer,
        "private struct NexaDevBorderOverlayStepModifier: ViewModifier {",
        "private struct NexaDevImageFillStepModifier",
    );
    assert!(swift_border.contains("UnevenRoundedRectangle(cornerRadii: RectangleCornerRadii("));
    assert!(swift_border.contains("content.overlay(shape.stroke(border, lineWidth: borderWidth))"));
    let swift_effects = section(
        &swift_renderer,
        "private struct NexaDevEffectsModifier: ViewModifier {",
        "private struct NexaDevSurfaceModifier",
    );
    assert!(swift_effects.contains("NexaDevScaleStepModifier(scaleX: scaleX, scaleY: scaleY)"));
    assert!(swift_effects.contains("NexaDevGlassStepModifier(tint: glassTint, shape: glassShape)"));
    assert!(swift_renderer.contains("content.scaleEffect(x: scaleX ?? 1, y: scaleY)"));
    assert!(swift_renderer.contains("content.nexaDevGlass(tint: tint, shape: shape)"));
    assert!(swift_scroll_helper.contains("attachedAxis != axis"));
    assert!(swift_scroll_helper.contains("attachedReference !== reference"));
    for marker in [
        "NexaScrollViewPrimitive(",
        "nexaSafeAreaScrollViewportModifier(axis)",
        "requiredWidth(it)",
        "requiredHeight(it)",
        "nexaParentRelativeDimension(",
        "scrollModifier.border(",
        "scrollModifier.dropShadow(",
        "rotationZ = rotation",
        "scrollModifier.animateContentSize(",
        ".fillMaxSize()",
    ] {
        assert!(
            kotlin_scroll.contains(marker),
            "Android ScrollView is missing {marker}"
        );
    }
    for method in ["scrollToTop", "scrollToEnd", "scrollToOffset"] {
        assert!(swift_native.contains(&format!("case \"{method}\"")));
        assert!(kotlin_native.contains(&format!("\"{method}\" ->")));
    }
}

#[test]
fn android_dev_text_keeps_parent_margin_inside_scroll_content() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let text = renderer
        .split_once("private fun NexaDevRenderTextNode(")
        .expect("find Android DevRuntime text renderer")
        .1
        .split_once("private fun NexaDevRenderControlNode(")
        .expect("find end of Android DevRuntime text renderer")
        .0;

    assert!(
        text.contains("var textModifier: Modifier = modifier"),
        "Text must retain margins and sizing modifiers passed by its parent"
    );
    assert!(
        !text.contains("var modifier: Modifier = Modifier"),
        "Text must not discard parent modifiers before Compose measures it"
    );
}

#[test]
fn number_flow_is_dispatched_by_both_dev_renderers() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    for (renderer, markers) in [
        (
            swift.as_str(),
            [
                "let numberFlow = style[\"number_flow\"] as? [String: Any]",
                "NexaNumberFlowPrimitive(",
                "let value = store.number(store.evaluate(fields[\"value\"] ?? 0",
                "format: numberFlow[\"format\"] as? String ?? \"Number\"",
            ],
        ),
        (
            kotlin.as_str(),
            [
                "val numberFlow = style.optJSONObject(\"number_flow\")",
                "NexaNumberFlowPrimitive(",
                "val numericValue = (store.evaluatePresented(fields.opt(\"value\")",
                "format = numberFlow.optString(\"format\", \"Number\")",
            ],
        ),
    ] {
        for marker in markers {
            assert!(
                renderer.contains(marker),
                "DevRuntime renderer is missing {marker}"
            );
        }
    }
}

#[test]
fn text_reveal_state_parameters_are_read_by_both_dev_renderers() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    for marker in ["is_active", "is_playing", "reveal_enabled"] {
        assert!(
            swift.contains(&format!("reveal[\"{marker}\"]")),
            "iOS DevRuntime must read serialized TextReveal field {marker}"
        );
        assert!(
            kotlin.contains(&format!("reveal.opt(\"{marker}\")")),
            "Android DevRuntime must read serialized TextReveal field {marker}"
        );
    }
}

#[test]
fn dev_runtime_installs_declarations_without_temporary_pair_collections() {
    let (root, _) = fixture();
    let swift_state = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS DevRuntime state store");
    let kotlin_state = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android DevRuntime state store");

    let swift_full_install = swift_state
        .split_once("func install(")
        .expect("find iOS module installation")
        .1
        .split_once("func pushNavigation(")
        .expect("find end of iOS module installation")
        .0;
    assert!(
        swift_full_install.contains("func installState(_ state: [String: Any], scope: String)")
    );
    assert!(swift_full_install.contains("for state in appStates"));
    assert!(swift_full_install.contains("for state in screen[\"states\"]"));
    assert!(swift_full_install.contains("currentScreens.insert(name)"));
    assert!(
        !swift_full_install.contains("appStates.map")
            && !swift_full_install.contains("screens.flatMap")
            && !swift_full_install.contains("compactMap"),
        "iOS module install should avoid temporary declaration and screen arrays"
    );

    let kotlin_full_install = kotlin_state
        .split_once("fun install(")
        .expect("find Android module installation")
        .1
        .split_once("fun hotRestart() {")
        .expect("find end of Android module installation")
        .0;
    assert!(
        kotlin_full_install.contains("fun installState(scope: String, declaration: JSONObject)")
    );
    assert!(kotlin_full_install.contains("installState(\"app\", it)"));
    assert!(kotlin_full_install.contains("installState(\"screen/$screenName\", it)"));
    assert!(kotlin_full_install.contains("currentScreens += screen.optString(\"name\")"));
    assert!(
        !kotlin_full_install.contains("mutableListOf<Pair<String, JSONObject>>")
            && !kotlin_full_install.contains("declarations +=")
            && !kotlin_full_install.contains(".mapNotNull("),
        "Android module install should avoid temporary declaration and screen collections"
    );

    let swift_install = swift_state
        .split_once("let functionDeclarations = module[\"functions\"]")
        .expect("find iOS declaration installation")
        .1
        .split_once("var nextValues: [String: Any] = [:]")
        .expect("find end of iOS declaration installation")
        .0;
    for marker in [
        "for function in functionDeclarations",
        "installedFunctions[name] = function",
        "for declaration in structDeclarations",
        "installedStructs[name] = declaration[\"fields\"]",
        "for declaration in enumDeclarations",
        "installedEnumCases[name] = declaration[\"cases\"]",
    ] {
        assert!(
            swift_install.contains(marker),
            "iOS install is missing {marker}"
        );
    }
    assert!(
        !swift_install.contains("compactMap"),
        "iOS declaration install should build its maps in one pass"
    );

    let kotlin_install = kotlin_state
        .split_once("val nextFunctions = next.optJSONArray(\"functions\")")
        .expect("find Android declaration installation")
        .1
        .split_once("val nextValues = mutableMapOf<String, Any>()")
        .expect("find end of Android declaration installation")
        .0;
    for marker in [
        "for (index in 0 until nextFunctions.length())",
        "installedFunctions[name] = function",
        "installedClassTypes[classType.optString(\"name\")] = classType",
        "for (index in 0 until nextStructs.length())",
        "installedStructs[name] = declaration.optJSONArray(\"fields\")",
        "for (index in 0 until nextEnums.length())",
        "installedEnumCases[name] = (0 until cases.length()).map",
    ] {
        assert!(
            kotlin_install.contains(marker),
            "Android install is missing {marker}"
        );
    }
    assert!(
        !kotlin_install.contains("mapNotNull")
            && !kotlin_install.contains("toMap().toMutableMap()"),
        "Android declaration install should avoid temporary pair collections and copied maps"
    );
}

#[test]
fn android_dev_runtime_unboxes_primitive_state_and_closes_its_event_scope() {
    let (root, _) = fixture();
    let kotlin_state = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state store");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRuntime.kt"))
        .expect("read Android dev runtime");

    for declaration in [
        "appLifecycleEpoch by mutableIntStateOf(0)",
        "navigationEpoch by mutableIntStateOf(0)",
        "moduleRevision by mutableIntStateOf(0)",
    ] {
        assert!(
            kotlin_state.contains(declaration),
            "missing unboxed state: {declaration}"
        );
    }
    assert!(kotlin_runtime.contains("frameTimeMs by remember { mutableDoubleStateOf(0.0) }"));
    for metric in [
        "frameP50Ms by remember { mutableDoubleStateOf(0.0) }",
        "frameP95Ms by remember { mutableDoubleStateOf(0.0) }",
        "Process.getElapsedCpuTime()",
        "Debug.getPss()",
        "Debug.getThreadAllocSize()",
        "Debug.startAllocCounting()",
    ] {
        assert!(
            kotlin_runtime.contains(metric),
            "Android DevRuntime performance HUD is missing {metric}"
        );
    }
    let swift_overlay = fs::read_to_string(root.join("../../runtime/ios/NexaDevOverlay.swift"))
        .expect("read iOS performance overlay");
    for metric in [
        "frameP50Ms",
        "frameP95Ms",
        "getrusage(RUSAGE_SELF",
        "MACH_TASK_BASIC_INFO",
        "malloc_zone_statistics(nil",
        "RSS %.0f MB",
    ] {
        assert!(
            swift_overlay.contains(metric),
            "iOS DevRuntime performance HUD is missing {metric}"
        );
    }
    assert!(kotlin_state.contains("fun dispose()"));
    assert!(kotlin_state.contains("eventScope.cancel()"));
    assert!(kotlin_runtime.contains("store.dispose()"));
}

#[test]
fn android_dev_socket_is_closed_when_its_compose_lifetime_ends() {
    let (root, _) = fixture();
    let kotlin_protocol = fs::read_to_string(root.join("../../runtime/android/NexaDevProtocol.kt"))
        .expect("read Android dev socket client");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRuntime.kt"))
        .expect("read Android dev runtime");

    assert!(kotlin_runtime.contains("DisposableEffect(serverURL, sessionToken, store)"));
    assert!(kotlin_runtime.contains("socketClient.connect()"));
    assert!(kotlin_runtime.contains("onDispose { socketClient.disconnect() }"));
    assert!(kotlin_protocol.contains("fun disconnect()"));
    assert!(kotlin_protocol.contains("socket?.close()"));
    assert!(kotlin_protocol.contains("worker?.interrupt()"));
    assert!(
        kotlin_protocol
            .contains("socket.connect(InetSocketAddress(host, port), CONNECT_TIMEOUT_MS)")
    );
}

#[test]
fn android_dev_node_dispatch_is_split_into_art_jittable_composable_families() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let dispatch = renderer
        .split_once("internal fun NexaDevNode(")
        .expect("find Android DevRuntime node dispatcher")
        .1
        .split_once("internal data class NexaDevToolbarLayout(")
        .expect("find Android DevRuntime node dispatcher end")
        .0;

    for family in [
        "NexaDevRenderTextNode",
        "NexaDevRenderControlNode",
        "NexaDevRenderListNode",
        "NexaDevRenderNavigationNode",
    ] {
        assert!(renderer.contains(&format!("private fun {family}(")));
        assert!(dispatch.contains(family), "dispatcher omitted {family}");
    }
    for extracted in [
        "NexaDevRenderPressableNode(fields, module, store, locals, scope, modifier)",
        "NexaDevRenderTextInputNode(\n            fields,",
        "NexaDevRenderFastListNode(fields, module, store, locals, scope, modifier)",
        "NexaDevRenderAppBottomBarNode(fields, module, store, locals, scope, modifier)",
    ] {
        let function_name = extracted
            .split_once('(')
            .expect("function call has an argument list")
            .0;
        assert!(renderer.contains(&format!("private fun {function_name}(")));
        assert!(
            renderer.contains(extracted),
            "missing call to {function_name}"
        );
    }
}

fn fixture() -> (PathBuf, Value) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fixture_path = root.join("tests/fixtures/hot_reload_coverage.json");
    let fixture: Value = serde_json::from_str(
        &fs::read_to_string(&fixture_path).expect("read hot-reload coverage inventory"),
    )
    .expect("parse hot-reload coverage inventory");
    (root, fixture)
}

#[test]
fn omitted_progress_survives_dev_ir_and_uses_native_indeterminate_primitives() {
    let module = empty_module(vec![Node::ProgressBar {
        progress: None,
        style: None,
    }]);
    let dev_module = nexa_dev_ir::lower(&module, "indeterminate-progress");
    let payload = serde_json::to_value(&dev_module.module).expect("Dev IR serializes");
    assert_eq!(
        payload["body"][0]["ProgressBar"]["progress"],
        Value::Null,
        "omitted progress must remain absent instead of becoming zero"
    );

    let swift_dev = SwiftBackend.generate_for_dev(&module);
    let (kotlin_dev, _) = KotlinBackend.generate_for_dev_with_project_features(&module);
    assert!(
        swift_dev.contains("IndeterminateTrack(\n                tint: tint ?? Color.accentColor,")
    );
    assert!(swift_dev.contains(".accessibilityRepresentation { ProgressView() }"));
    assert!(kotlin_dev.contains("if (normalizedProgress == null)"));
    assert!(kotlin_dev.contains("androidx.compose.material3.LinearProgressIndicator("));

    let (root, _) = fixture();
    let swift_runtime = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let swift_progress = section(
        &swift_runtime,
        "private func renderProgressBar(",
        "private func renderProgressRing(",
    );
    let kotlin_progress = section(
        &kotlin_runtime,
        "\"ProgressBar\" -> {",
        "\"ProgressRing\" -> {",
    );

    assert!(swift_progress.contains(
        "nexaDevDoubleProperty(fields[\"progress\"], store: store, locals: locals, scope: scope)"
    ));
    assert!(!swift_progress.contains("scope: scope) ?? 0"));
    assert!(
        kotlin_progress
            .contains("nexaDevNumberExpression(fields.opt(\"progress\"), store, locals, scope)")
    );
    assert!(!kotlin_progress.contains("store, locals, scope) ?: 0f"));
}

fn collect_parity_components(
    nodes: &[nexa_syntax::ast::Node],
    found: &mut BTreeSet<String>,
    arguments: &mut BTreeMap<String, BTreeSet<String>>,
    enum_arguments: &mut BTreeMap<String, BTreeSet<String>>,
) {
    use nexa_syntax::ast::{ChildBody, Expr, ModifierBody, Node};

    for node in nodes {
        match node {
            Node::Platform { children, .. } => {
                collect_parity_components(children, found, arguments, enum_arguments)
            }
            Node::ComponentInvocation(invocation) => {
                found.insert(invocation.name.clone());
                arguments
                    .entry(invocation.name.clone())
                    .or_default()
                    .extend(invocation.arguments.keys().cloned());
                for (name, value) in &invocation.arguments {
                    if invocation.name == "Text"
                        || (invocation.name == "PickerDate"
                            && ["type", "style", "selection"].contains(&name.as_str()))
                        || (invocation.name == "TextInput"
                            && [
                                "keyboardType",
                                "autofill",
                                "returnKeyType",
                                "capitalization",
                                "font",
                            ]
                            .contains(&name.as_str()))
                        || (invocation.name == "Button"
                            && ["style", "size", "shape"].contains(&name.as_str()))
                        || (invocation.name == "Toolbar" && name == "placement")
                        || (invocation.name == "LinearGradient" && name == "direction")
                        || (invocation.name == "Image" && name == "fit")
                        || (invocation.name == "StatusBar" && name == "style")
                        || (invocation.name == "KeyboardAware"
                            && ["dismiss", "behavior"].contains(&name.as_str()))
                    {
                        let literal_name = match value {
                            Expr::EnumCase { case_name, .. } => Some(case_name.as_str()),
                            // Bare enum constants remain syntactic names until
                            // semantic lowering resolves them using the argument schema.
                            Expr::Name(name, _) => Some(name.as_str()),
                            _ => None,
                        };
                        if let Some(literal_name) = literal_name {
                            enum_arguments
                                .entry(name.clone())
                                .or_default()
                                .insert(literal_name.to_owned());
                        }
                    }
                }
                match &invocation.children {
                    ChildBody::Nodes(children) => {
                        collect_parity_components(children, found, arguments, enum_arguments)
                    }
                    ChildBody::Tabs(tabs) => {
                        found.insert("Tab".to_owned());
                        for tab in tabs {
                            collect_parity_components(
                                &tab.children,
                                found,
                                arguments,
                                enum_arguments,
                            );
                        }
                    }
                    ChildBody::AppBottomBar { tabs, custom_bar } => {
                        found.insert("Tab".to_owned());
                        for tab in tabs {
                            collect_parity_components(
                                &tab.children,
                                found,
                                arguments,
                                enum_arguments,
                            );
                        }
                        if let Some(custom_bar) = custom_bar {
                            found.insert("TabBar".to_owned());
                            collect_parity_components(custom_bar, found, arguments, enum_arguments);
                        }
                    }
                    ChildBody::SplitPanes { sidebar, detail } => {
                        collect_parity_components(sidebar, found, arguments, enum_arguments);
                        collect_parity_components(detail, found, arguments, enum_arguments);
                    }
                    ChildBody::Rows(rows) | ChildBody::ForEachRows(rows) => {
                        collect_parity_components(&rows.children, found, arguments, enum_arguments)
                    }
                    ChildBody::None | ChildBody::Actions(_) => {}
                }
                for modifier in &invocation.modifiers {
                    match &modifier.body {
                        ModifierBody::Nodes(children)
                        | ModifierBody::BoundNodes {
                            nodes: children, ..
                        } => {
                            collect_parity_components(children, found, arguments, enum_arguments);
                        }
                        _ => {}
                    }
                }
            }
            Node::If {
                then_body,
                else_body,
                ..
            } => {
                collect_parity_components(then_body, found, arguments, enum_arguments);
                if let Some(else_body) = else_body {
                    collect_parity_components(else_body, found, arguments, enum_arguments);
                }
            }
            Node::When {
                cases, else_body, ..
            } => {
                for case in cases {
                    collect_parity_components(&case.body, found, arguments, enum_arguments);
                }
                collect_parity_components(else_body, found, arguments, enum_arguments);
            }
            Node::ComponentCall { children, .. } | Node::NativeComponentCall { children, .. } => {
                if let Some(children) = children {
                    collect_parity_components(children, found, arguments, enum_arguments);
                }
            }
        }
    }
}

#[test]
fn render_parity_fixture_exercises_every_catalog_component_and_modifier() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../tests/fixtures/render_parity.nx"))
        .expect("read render parity fixture");
    let app = nexa_syntax::parse(&source).expect("parse render parity fixture");
    let mut found = BTreeSet::new();
    let mut arguments = BTreeMap::new();
    let mut enum_arguments = BTreeMap::new();
    collect_parity_components(&app.body, &mut found, &mut arguments, &mut enum_arguments);
    for screen in &app.screens {
        collect_parity_components(
            &screen.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for component in &app.components {
        collect_parity_components(
            &component.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for widget in &app.widgets {
        collect_parity_components(
            &widget.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for component in catalog::COMPONENTS {
        assert!(
            found.contains(component.name),
            "render parity fixture is missing catalog component {}",
            component.name
        );
    }
    let mut missing_arguments = Vec::new();
    for schema in catalog::COMPONENT_SCHEMAS {
        let covered = arguments.get(schema.name);
        for argument in schema.arguments {
            if !covered.is_some_and(|covered| covered.contains(argument.name)) {
                missing_arguments.push(format!("{}({})", schema.name, argument.name));
            }
        }
    }
    assert!(
        missing_arguments.is_empty(),
        "render parity fixture is missing component parameters: {}",
        missing_arguments.join(", ")
    );
    let accessibility_arguments = catalog::ACCESSIBILITY_ARGUMENTS
        .iter()
        .filter(|argument| {
            !arguments
                .values()
                .any(|covered| covered.contains(**argument))
        })
        .copied()
        .collect::<Vec<_>>();
    assert!(
        accessibility_arguments.is_empty(),
        "render parity fixture is missing shared accessibility parameters: {}",
        accessibility_arguments.join(", ")
    );
    for modifier in catalog::DOT_MODIFIERS {
        assert!(
            source.contains(&format!(".{}(", modifier.name))
                || source.contains(&format!(".{} {{", modifier.name)),
            "render parity fixture is missing catalog behavior modifier .{}",
            modifier.name
        );
    }
}

#[test]
fn component_parity_app_exercises_every_catalog_component() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../examples/component-parity/App.nx"))
        .expect("read component parity app");
    let app = nexa_syntax::parse(&source).expect("parse component parity app");
    let text_route = source
        .split_once("screen TextCases {")
        .and_then(|(_, route)| {
            route
                .split_once("\n    screen TextInputCases {")
                .map(|(route, _)| route)
        })
        .expect("find the TextCases route source");
    assert!(text_route.contains("Gilroy Regular · Normal"));
    assert!(text_route.contains("Gilroy Medium request · Regular fallback"));
    assert!(text_route.contains("Gilroy Semibold · exact face"));
    assert!(text_route.contains("Gilroy Bold request · Semibold fallback"));
    for weight in ["Normal", "Medium", "Semibold", "Bold"] {
        assert!(
            text_route.contains(&format!("fontFamily: \"Gilroy\", fontWeight: {weight}")),
            "TextCases must show the discovered Gilroy face decision for {weight}"
        );
    }

    let icon_route = source
        .split_once("screen IconCases {")
        .and_then(|(_, route)| {
            route
                .split_once("\n    screen ImageCases {")
                .map(|(route, _)| route)
        })
        .expect("find the IconCases route source");
    assert!(icon_route.contains("Icon(Icons.system.search"));
    assert!(icon_route.contains("Icon(Icons.mazicon.play"));
    assert!(icon_route.contains("Icon(Icons.Brand.heart"));
    assert!(icon_route.contains("Button(\"Search\", icon: Icons.system.search)"));
    assert!(icon_route.contains("Button(\"Play audio\", icon: Icons.mazicon.play)"));
    assert!(icon_route.contains("Button(\"Save favorite\", icon: Icon(Icons.Brand.heart"));
    assert!(
        icon_route
            .contains("itemIcons: [Icons.system.search, Icons.mazicon.play, Icons.Brand.heart]")
    );
    assert!(icon_route.contains("ContentUnavailable("));
    assert!(icon_route.contains("title: \"No saved favorites\""));
    assert!(
        root.join("../../examples/component-parity/assets/icons/Brand/heart.svg")
            .is_file()
    );
    assert!(
        root.join("../../examples/component-parity/assets/fonts/mazicon.icons.json")
            .is_file()
    );
    let mut found = BTreeSet::new();
    let mut arguments = BTreeMap::new();
    let mut enum_arguments = BTreeMap::new();
    collect_parity_components(&app.body, &mut found, &mut arguments, &mut enum_arguments);
    for screen in &app.screens {
        collect_parity_components(
            &screen.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for component in &app.components {
        collect_parity_components(
            &component.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }
    for widget in &app.widgets {
        collect_parity_components(
            &widget.body,
            &mut found,
            &mut arguments,
            &mut enum_arguments,
        );
    }

    for (argument, expected) in [
        ("alignment", ["Leading", "Center", "Trailing"].as_slice()),
        (
            "fontDesign",
            ["Default", "Serif", "Rounded", "Monospaced"].as_slice(),
        ),
        (
            "fontWeight",
            ["Normal", "Medium", "Semibold", "Bold"].as_slice(),
        ),
        (
            "fontStyle",
            [
                "LargeTitle",
                "Title",
                "Title2",
                "Title3",
                "Headline",
                "Subheadline",
                "Body",
                "Callout",
                "Footnote",
                "Caption",
                "Caption2",
            ]
            .as_slice(),
        ),
    ] {
        for value in expected {
            assert!(
                enum_arguments
                    .get(argument)
                    .is_some_and(|values| values.contains(*value)),
                "TextCases is missing Text {argument} enum value {value}"
            );
        }
    }

    for (argument, expected) in [
        ("type", ["Date", "Time", "DateTime"].as_slice()),
        (
            "style",
            ["Automatic", "Graphical", "Compact", "Input", "Wheel"].as_slice(),
        ),
        ("selection", ["Single", "Range"].as_slice()),
    ] {
        for value in expected {
            assert!(
                enum_arguments
                    .get(argument)
                    .is_some_and(|values| values.contains(*value)),
                "PickerDateCases is missing PickerDate {argument} enum value {value}"
            );
        }
    }

    for (argument, expected) in [
        (
            "style",
            ["BorderedProminent", "Bordered", "Borderless", "Plain"].as_slice(),
        ),
        ("size", ["Small", "Regular", "Large"].as_slice()),
        ("shape", ["Circle", "Capsule"].as_slice()),
        ("placement", ["Leading", "Trailing"].as_slice()),
        (
            "direction",
            [
                "LeadingToTrailing",
                "TrailingToLeading",
                "TopToBottom",
                "BottomToTop",
            ]
            .as_slice(),
        ),
        ("fit", ["Fit", "Fill"].as_slice()),
        ("dismiss", ["Interactive", "Never"].as_slice()),
        ("behavior", ["Stay", "Avoid"].as_slice()),
    ] {
        for value in expected {
            assert!(
                enum_arguments
                    .get(argument)
                    .is_some_and(|values| values.contains(*value)),
                "component parity app is missing {argument} enum value {value}"
            );
        }
    }

    for component in catalog::COMPONENTS {
        assert!(
            found.contains(component.name),
            "component parity app is missing catalog component {}",
            component.name
        );
    }

    let mut missing_arguments = Vec::new();
    for schema in catalog::COMPONENT_SCHEMAS {
        let covered = arguments.get(schema.name);
        for argument in schema.arguments {
            if !covered.is_some_and(|covered| covered.contains(argument.name)) {
                missing_arguments.push(format!("{}({})", schema.name, argument.name));
            }
        }
    }
    assert!(
        missing_arguments.is_empty(),
        "component parity app is missing catalog parameters: {}",
        missing_arguments.join(", ")
    );

    let missing_accessibility = catalog::ACCESSIBILITY_ARGUMENTS
        .iter()
        .filter(|argument| {
            !arguments
                .values()
                .any(|covered| covered.contains(**argument))
        })
        .copied()
        .collect::<Vec<_>>();
    assert!(
        missing_accessibility.is_empty(),
        "component parity app is missing shared accessibility parameters: {}",
        missing_accessibility.join(", ")
    );
    assert!(
        source.contains("axis: Grid(2)"),
        "FastList parity route must retain a fixed-grid case"
    );
    assert!(
        source.contains("axis: AutoGrid(160)"),
        "FastList parity route must retain an adaptive-grid case"
    );
    assert!(
        source.contains("scrollEnabled: allowGridScroll"),
        "FastList parity route must exercise reactive scroll enablement"
    );
    assert!(
        source.contains("shape: Rounded(12)"),
        "ButtonCases must cover a parameterized rounded shape"
    );
    assert!(
        source.contains("Appearance(mode: \"system\")")
            && source.contains("Appearance(mode: \"light\")")
            && source.contains("Appearance(mode: \"dark\")"),
        "AppearanceCases must cover system, light, and dark modes"
    );
    assert!(
        source.contains("StatusBar(style: Default, hidden: false"),
        "StatusBarCases must exercise the visible default configuration"
    );
}

#[test]
fn status_bar_static_style_and_visibility_options_compile_for_all_runtimes() {
    let source = r##"
app StatusBarOptionCoverage {
    screen DefaultVisible {
        StatusBar(style: Default, hidden: false, background: "#047df6")
        Column { Text("Default visible") }
    }
    screen LightVisible {
        StatusBar(style: Light, hidden: false)
        Column { Text("Light visible") }
    }
    screen DarkVisible {
        StatusBar(style: Dark, hidden: false)
        Column { Text("Dark visible") }
    }
    screen DefaultHidden {
        StatusBar(style: Default, hidden: true)
        Column { Text("Default hidden") }
    }
    screen LightHidden {
        StatusBar(style: Light, hidden: true)
        Column { Text("Light hidden") }
    }
    screen DarkHidden {
        StatusBar(style: Dark, hidden: true)
        Column { Text("Dark hidden") }
    }
     NavigationStack(root: DefaultVisible)
}
"##;

    let swift =
        nexa_compiler::compile_with_warnings_for_target(source, nexa_compiler::Target::Swift)
            .expect("compile all static status-bar options for Swift")
            .module;
    let kotlin =
        nexa_compiler::compile_with_warnings_for_target(source, nexa_compiler::Target::Kotlin)
            .expect("compile all static status-bar options for Kotlin")
            .module;
    let swift_aot = SwiftBackend.generate(&swift);
    let kotlin_aot = KotlinBackend.generate(&kotlin);
    let swift_dev = SwiftBackend.generate_for_dev(&swift);
    let (kotlin_dev, _) = KotlinBackend.generate_for_dev_with_project_features(&kotlin);

    assert_eq!(swift_aot.matches(".statusBarHidden(true)").count(), 3);
    assert!(swift_aot.contains(".modifier(NexaStatusBarStylePrimitive(colorScheme: .dark))"));
    assert!(swift_aot.contains(".modifier(NexaStatusBarStylePrimitive(colorScheme: .light))"));
    assert!(!swift_aot.contains(".preferredColorScheme(.dark)"));
    assert!(!swift_aot.contains(".preferredColorScheme(.light)"));
    assert!(kotlin_aot.contains("nexaStatusBarContext is android.content.ContextWrapper"));
    assert_eq!(
        kotlin_aot
            .matches("nexaController.hide(WindowInsetsCompat.Type.statusBars())")
            .count(),
        3
    );
    assert!(kotlin_aot.contains("nexaController.isAppearanceLightStatusBars = false"));
    assert!(kotlin_aot.contains("nexaController.isAppearanceLightStatusBars = true"));

    for module in [&swift, &kotlin] {
        let dev = nexa_dev_ir::lower(module, "status-bar-coverage");
        assert_eq!(dev.module.screens.len(), 6);
        assert!(
            dev.module
                .screens
                .iter()
                .all(|screen| screen.status_bar.is_some())
        );
    }
    assert!(!swift_dev.contains(".statusBarHidden(true)"));
    assert!(!kotlin_dev.contains("nexaController.hide(WindowInsetsCompat.Type.statusBars())"));

    assert_eq!(
        swift_aot
            .matches("NexaStatusBarBackgroundPrimitive(color:")
            .count(),
        1
    );
    assert_eq!(
        kotlin_aot
            .matches("NexaStatusBarBackgroundPrimitive(statusBarBackground =")
            .count(),
        1
    );

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ios_dev_renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    assert!(ios_dev_renderer.contains("currentScreen[\"status_bar\"]"));
    assert!(ios_dev_renderer.contains("NexaDevStatusBarConfigurationModifier("));

    let android_dev_navigation =
        fs::read_to_string(root.join("../../runtime/android/NexaDevNavigation.kt"))
            .expect("read Android DevRuntime navigation renderer");
    assert!(android_dev_navigation.contains("activeScreen.optJSONObject(\"status_bar\")"));
    assert!(android_dev_navigation.contains("NexaDevStatusBarContent("));
    let android_dev_overlay =
        fs::read_to_string(root.join("../../runtime/android/NexaDevOverlay.kt"))
            .expect("read Android DevRuntime overlay");
    assert!(
        android_dev_overlay.contains("while (context is ContextWrapper && context !is Activity)")
    );
}

#[test]
fn text_input_parity_route_covers_every_parameter_and_enum_case() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../examples/component-parity/App.nx"))
        .expect("read component parity app");
    let app = nexa_syntax::parse(&source).expect("parse component parity app");
    let screen = app
        .screens
        .iter()
        .find(|screen| screen.name == "TextInputCases")
        .expect("find TextInputCases");
    let mut found = BTreeSet::new();
    let mut arguments = BTreeMap::new();
    let mut enum_arguments = BTreeMap::new();
    collect_parity_components(
        &screen.body,
        &mut found,
        &mut arguments,
        &mut enum_arguments,
    );

    let input_schema = catalog::COMPONENT_SCHEMAS
        .iter()
        .find(|schema| schema.name == "TextInput")
        .expect("find TextInput catalog schema");
    let covered_arguments = arguments
        .get("TextInput")
        .expect("TextInputCases must contain TextInput");
    for argument in input_schema.arguments {
        assert!(
            covered_arguments.contains(argument.name),
            "TextInputCases is missing TextInput parameter {}",
            argument.name
        );
    }

    for (argument, expected) in [
        (
            "keyboardType",
            ["Text", "Number", "Email", "Phone", "Url"].as_slice(),
        ),
        (
            "autofill",
            ["Username", "Password", "OneTimeCode"].as_slice(),
        ),
        (
            "returnKeyType",
            ["Done", "Search", "Send", "Next"].as_slice(),
        ),
        (
            "capitalization",
            ["None", "Sentences", "Words", "Characters"].as_slice(),
        ),
        ("font", ["Body", "Title3"].as_slice()),
    ] {
        for value in expected {
            assert!(
                enum_arguments
                    .get(argument)
                    .is_some_and(|values| values.contains(*value)),
                "TextInputCases is missing TextInput {argument} enum value {value}"
            );
        }
    }

    let source_start = source
        .find("screen TextInputCases {")
        .expect("locate TextInputCases source span");
    let source_end = source[source_start..]
        .find("screen SwitchCases {")
        .map(|offset| source_start + offset)
        .expect("locate the end of TextInputCases");
    let screen_source = &source[source_start..source_end];
    assert!(
        screen_source.contains(".onChange {") && screen_source.contains("changed ->"),
        "TextInputCases must exercise the onChange modifier"
    );
    assert!(
        screen_source.contains("lastSubmitted = \"Text · Done\""),
        "TextInputCases must exercise the submit action block"
    );
    assert!(
        screen_source.contains("ref: emailInputRef")
            && screen_source.contains("emailInputRef.focus()")
            && screen_source.contains("emailInputRef.blur()"),
        "TextInputCases must cover imperative focus and blur through a typed ref"
    );
    assert!(
        screen_source.contains(".onFocus {"),
        "TextInputCases must exercise a focus action"
    );

    let ios_runtime = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let android_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    assert!(ios_runtime.contains("let onFocus = fields[\"on_focus\"] as? [Any]"));
    assert!(ios_runtime.contains("store.perform(onFocus, scope: scope, locals: locals)"));
    assert!(android_runtime.contains("fields.optJSONArray(\"on_focus\")"));
    assert!(android_runtime.contains("store.perform(onFocus, scope, locals)"));
}

#[test]
fn ios_dev_runtime_runs_uncontrolled_next_actions_inside_the_focus_retaining_input() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let text_input = section(&renderer, "case \"TextInput\":", "case \"FastList\":");

    assert!(text_input.contains("let returnKey: UIReturnKeyType"));
    assert!(text_input.contains("onSubmitAction: submitActions.isEmpty ? nil"));
    assert!(!text_input.contains("input.onSubmit"));
}

#[test]
fn picker_date_range_parity_sample_allows_adjacent_month_navigation() {
    use nexa_syntax::ast::Expr;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../examples/component-parity/App.nx"))
        .expect("read component parity app");
    let app = nexa_syntax::parse(&source).expect("parse component parity app");
    let screen = app
        .screens
        .iter()
        .find(|screen| screen.name == "PickerDateCases")
        .expect("find PickerDateCases screen");
    let timestamp = |name: &str| {
        screen
            .states
            .iter()
            .find(|state| state.name == name)
            .and_then(|state| match &state.initial {
                Expr::Number(value, _) => value.parse::<i64>().ok(),
                _ => None,
            })
            .unwrap_or_else(|| panic!("PickerDateCases state {name} must be an integer timestamp"))
    };
    let selected_start = timestamp("rangeStart");
    let selected_end = timestamp("rangeEnd");
    let earliest = timestamp("rangeEarliestDate");
    let latest = timestamp("rangeLatestDate");
    let thirty_days_millis = 30 * 24 * 60 * 60 * 1_000;

    assert!(
        selected_start - earliest >= thirty_days_millis,
        "range sample must leave at least one selectable month before its initial month"
    );
    assert!(
        latest - selected_end >= thirty_days_millis,
        "range sample must leave at least one selectable month after its initial month"
    );
    assert_eq!(
        source
            .matches("minimum: rangeEarliestDate, maximum: rangeLatestDate")
            .count(),
        2,
        "compact and inline range examples must use the multi-month date bounds"
    );
}

#[test]
fn picker_date_dev_runtimes_read_typed_props_from_the_ir_node() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let android = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let ios = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin_date_picker = fs::read_to_string(
        root.join("../../crates/nexa-backend-kotlin/src/generator/components/date_picker.kt"),
    )
    .expect("read shared Kotlin date picker primitive");

    assert!(android.contains("val pickerFields = fields.optJSONObject(\"props\") ?: fields"));
    assert!(android.contains("NexaDatePickerPrimitive("));
    assert!(kotlin_date_picker.contains(
        "val inlineCalendarMinimumWidth = if (!isCompact && pickerType != \"Time\") 304.dp else 0.dp"
    ));
    assert!(kotlin_date_picker.contains(".padding(horizontal = 8.dp)"));
    assert!(kotlin_date_picker.contains("R.string.m3c_time_picker_hour)"));
    assert!(!kotlin_date_picker.contains("m3c_time_picker_hour_24h_suffix"));
    assert!(!kotlin_date_picker.contains("%1$d hours"));
    assert!(kotlin_date_picker.contains("NexaDatePickerSingleMonthRangeCalendar("));
    assert!(!kotlin_date_picker.contains("androidx.compose.material3.DateRangePicker("));
    assert!(
        kotlin_date_picker
            .contains("val effectiveIs24Hour = is24Hour ?: nexaPickerUses24HourClock(")
    );
    assert!(kotlin_date_picker.contains("DateFormat.is24HourFormat(context)"));
    assert!(kotlin_date_picker.contains("getBestDateTimePattern(locale, \"j\")"));
    assert!(ios.contains("let pickerFields = fields[\"props\"] as? [String: Any] ?? fields"));
    let android_picker = android
        .split_once(&shared_semantic_marker(&android, "\"PickerDate\" -> {"))
        .expect("find Android PickerDate renderer")
        .1;
    let ios_picker = ios
        .split_once(&shared_semantic_marker(&ios, "case \"PickerDate\":"))
        .expect("find iOS PickerDate renderer")
        .1;
    for field in [
        "picker_type",
        "style",
        "selection",
        "timestamp_state",
        "start_timestamp_state",
        "end_timestamp_state",
        "minimum",
        "maximum",
        "tint",
        "text_color",
        "background_color",
        "picker_background_color",
        "border_color",
        "border_width",
        "corner_radius",
        "locale",
        "time_zone",
        "is_24_hour",
        "enabled",
        "accessibility_label",
    ] {
        assert!(
            android_picker.contains(&format!("\"{field}\"")),
            "Android DevRuntime must read PickerDate {field} from its typed props"
        );
        assert!(
            ios_picker.contains(&format!("\"{field}\"")),
            "iOS DevRuntime must read PickerDate {field} from its typed props"
        );
    }
    let android_form_section = android
        .split_once(&shared_semantic_marker(&android, "\"FormSection\" -> {"))
        .map(|(_, section)| section)
        .and_then(|section| section.split("\n        NexaDevNodeKind.").next())
        .expect("find Android DevRuntime FormSection renderer");
    assert!(
        android_form_section.contains("horizontalInset = nexaDevFormRowHorizontalInset.toFloat()")
    );
}

#[test]
fn component_parity_report_is_current() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let script = root.join("../../tests/render_component_parity_report.py");
    let status = std::process::Command::new("python3")
        .arg(script)
        .arg("--check")
        .status()
        .expect("run the PARITY.md consistency check");
    assert!(
        status.success(),
        "PARITY.md is stale; regenerate it from the status fixture"
    );
}

#[test]
fn component_parity_app_generates_release_code_for_both_targets() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = root.join("../../examples/component-parity/App.nx");
    // This integration fixture compiles the entire component catalog. Give its
    // recursive parser / IR walk enough stack independently of the test runner's
    // small default test-thread stack.
    let (swift, kotlin) = std::thread::Builder::new()
        .name("component-parity-codegen".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let compilations = nexa_compiler::compile_file_with_warnings_for_targets(
                &entry,
                &[nexa_compiler::Target::Swift, nexa_compiler::Target::Kotlin],
            )
            .expect("compile the component parity app for both AOT targets");
            assert_eq!(compilations.len(), 2);

            (
                SwiftBackend.generate(&compilations[0].module),
                KotlinBackend.generate(&compilations[1].module),
            )
        })
        .expect("spawn the parity codegen thread")
        .join()
        .expect("compile the component parity app without overflowing the test runner stack");
    assert!(
        kotlin.contains("decorFitsSystemWindows = false"),
        "Android AOT date picker must use edge-to-edge dialog insets"
    );
    assert!(kotlin.contains("fun NexaDatePickerCompactTrigger("));
    assert!(kotlin.contains("Color(0xFF767680).copy(alpha = 0.12f).compositeOver(surface)"));
    assert!(kotlin.contains(".height(34.dp)"));
    assert!(kotlin.contains("MaterialTheme.typography.bodyLarge"));
    assert!(kotlin.contains("PaddingValues(horizontal = 16.dp, vertical = 6.dp)"));
    assert!(kotlin.contains("m3c_time_picker_hour)"));
    assert!(kotlin.contains("NexaDatePickerSingleMonthRangeCalendar("));
    assert!(!kotlin.contains("androidx.compose.material3.DateRangePicker("));
    assert!(kotlin.contains("dateStyle = java.text.DateFormat.SHORT"));
    assert!(swift.contains(".datePickerStyle(.automatic)"));
    assert!(swift.contains(".datePickerStyle(.compact)"));
    assert!(swift.contains(".frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)"));
    assert!(swift.contains("fontFamily: \"Mazicon\""));
    assert!(swift.contains("fontFamily: \"Brand_"));
    assert!(kotlin.contains("R.font.mazicon"));
    assert!(kotlin.contains("R.font.brand_"));
    let bounds = swift
        .find(".frame(minWidth: 220, maxWidth: 260, minHeight: 64, maxHeight: 80, alignment: .top)")
        .expect("ColumnCases should exercise bounded dimensions");
    let fixed = swift
        .find(".frame(width: 240, height: 72, alignment: .top)")
        .expect("ColumnCases should exercise fixed dimensions");
    assert!(bounds < fixed, "SwiftUI fixed dimensions must wrap bounds");
    assert!(swift.contains(".frame(width: 280, alignment: .topLeading)"));
    assert!(swift.contains(".frame(width: 280, alignment: .top)"));
    assert!(swift.contains(".frame(width: 280, alignment: .topTrailing)"));
    for arrangement in [".start", ".center", ".end"] {
        assert!(
            swift.contains(&format!("horizontalArrangement: {arrangement}")),
            "RowCases should exercise SwiftUI horizontal arrangement {arrangement}"
        );
    }
    for arrangement in ["Start", "Center", "End"] {
        assert!(
            kotlin.contains(&format!(
                "horizontalArrangement = androidx.compose.foundation.layout.Arrangement.{arrangement}"
            )),
            "RowCases should exercise Compose horizontal arrangement {arrangement}"
        );
    }
    assert!(
        swift.contains(".clipped()"),
        "bounded Column children must remain in their height"
    );
    assert!(swift.contains("EaseInOut content"));
    assert!(!swift.contains("Collapsed · EaseInOut"));
    assert!(kotlin.contains("nexa_easeinout_content"));
    assert!(!kotlin.contains("nexa_collapsed_easeinout"));

    for (parameter, swift_fragment, kotlin_fragment) in [
        (
            "spacing",
            "NexaColumnPrimitive(alignment: .leading, textAlignment: .leading, spacing: 0)",
            "spacing = 0f",
        ),
        (
            "alignment Start",
            "NexaColumnPrimitive(alignment: .leading, textAlignment: .leading, spacing: 0)",
            "horizontalAlignment = Alignment.Start",
        ),
        (
            "alignment Center",
            "NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 8)",
            "horizontalAlignment = Alignment.CenterHorizontally",
        ),
        (
            "alignment End",
            "NexaColumnPrimitive(alignment: .trailing, textAlignment: .trailing, spacing: 20)",
            "horizontalAlignment = Alignment.End",
        ),
        (
            "padding",
            "NexaViewInsetsPrimitive(padding: EdgeInsets(top: 12, leading: 12, bottom: 12, trailing: 12)",
            "NexaViewInsetsPrimitive(paddingTop = ",
        ),
        (
            "width",
            ".frame(width: 220, alignment: .top)",
            ".width(220.dp)",
        ),
        (
            "height",
            ".frame(height: 56, alignment: .top)",
            ".height(56.dp)",
        ),
        (
            "min/max width",
            ".frame(minWidth: 210, maxWidth: 260",
            ".widthIn(min = 210.dp, max = 260.dp)",
        ),
        (
            "min/max height",
            ".frame(minWidth: 210, maxWidth: 260, minHeight: 64, maxHeight: 84, alignment: .top)",
            ".heightIn(min = 64.dp, max = 84.dp)",
        ),
        ("background", ".background(", ".background("),
        (
            "corner radius",
            ".clipShape(RoundedRectangle(cornerRadius: 14))",
            ".clip(RoundedCornerShape(14.dp))",
        ),
        ("border", ".stroke(", ".border(width = 2.dp,"),
        (
            "opacity",
            ".compositingGroup().opacity(0.45)",
            ".graphicsLayer(alpha = 0.45f, compositingStrategy = CompositingStrategy.Offscreen)",
        ),
        ("scale", ".scaleEffect(1.2)", "scaleX = 1.2f"),
        (
            "rotation",
            ".rotationEffect(.degrees(12))",
            "rotationZ = 12f",
        ),
        ("shadow", "radius: 8, x: 4, y: 6)", "Shadow(radius = 8.dp"),
        (
            "blur",
            ".blur(radius: 2)",
            ".blur(2.dp, edgeTreatment = androidx.compose.ui.draw.BlurredEdgeTreatment.Unbounded)",
        ),
        (
            "clip",
            ".clipShape(RoundedRectangle(cornerRadius: 14))",
            ".clip(RoundedCornerShape(14.dp))",
        ),
        ("zIndex", ".zIndex(2)", ".zIndex(2f)"),
        (
            "glass circle",
            ".nexaGlass(shape: .circle)",
            "val surfaceShape: Shape = CircleShape",
        ),
        (
            "glass capsule",
            ".nexaGlass(shape: .capsule)",
            "val surfaceShape: Shape = RoundedCornerShape(percent = 50)",
        ),
        (
            "glass rounded",
            ".nexaGlass(shape: .rounded(12))",
            "val surfaceShape: Shape = RoundedCornerShape(12.dp)",
        ),
        (
            "EaseIn",
            ".modifier(NexaAnimateContentSizeModifier(animation: .timingCurve(0.4, 0.0, 1.0, 1.0, duration: 0.3)))",
            "animateContentSize(animationSpec = tween(durationMillis = 300, easing = FastOutLinearInEasing))",
        ),
        (
            "EaseOut",
            ".modifier(NexaAnimateContentSizeModifier(animation: .timingCurve(0.0, 0.0, 0.2, 1.0, duration: 0.3)))",
            "animateContentSize(animationSpec = tween(durationMillis = 300, easing = LinearOutSlowInEasing))",
        ),
        (
            "EaseInOut",
            ".modifier(NexaAnimateContentSizeModifier(animation: .timingCurve(0.4, 0.0, 0.2, 1.0, duration: 0.3)))",
            "animateContentSize(animationSpec = tween(durationMillis = 300, easing = FastOutSlowInEasing))",
        ),
        (
            "Linear",
            ".modifier(NexaAnimateContentSizeModifier(animation: .linear(duration: 0.3)))",
            "animateContentSize(animationSpec = tween(durationMillis = 300, easing = LinearEasing))",
        ),
        (
            "Spring",
            ".interpolatingSpring(mass: 1, stiffness: 816.32654, damping: 45.714287, initialVelocity: 0)",
            "animateContentSize(animationSpec = spring(dampingRatio = 0.8f, stiffness = ",
        ),
        (
            "accessibility label, hint, value, and heading role",
            "label: Text(\"Column accessibility sample\")",
            "NexaAccessibilityPrimitive(",
        ),
    ] {
        assert!(
            swift.contains(swift_fragment),
            "iOS AOT omitted Column {parameter} mapping: {swift_fragment}"
        );
        assert!(
            kotlin.contains(kotlin_fragment),
            "Android AOT omitted Column {parameter} mapping: {kotlin_fragment}"
        );
    }
    assert!(swift.contains("hint: Text(\"Demonstrates Column semantics\")"));
    assert!(swift.contains("value: Text(\"Ready\")"));
    assert!(swift.contains("role: \"Header\""));
    assert!(kotlin.contains("label = NexaLocale.string(R.string."));
    assert!(kotlin.contains("hint = NexaLocale.string(R.string."));
    assert!(kotlin.contains("value = NexaLocale.string(R.string."));
    assert!(kotlin.contains("role = null,"));
    assert!(kotlin.contains("isHeading = true,"));
    assert!(swift.contains("role: \"Button\""));
    assert!(swift.contains("role: \"Link\""));
    assert!(swift.contains("role: \"Image\""));
    assert!(swift.contains("role: \"None\""));
    for label in [
        "Button role sample",
        "Link role sample",
        "Image role sample",
        "None role sample",
    ] {
        let resource = nexa_codegen::names::localization_resource_name(label);
        assert!(kotlin.contains(&format!("R.string.{resource}")));
    }
    assert!(kotlin.contains("role = \"Button\","));
    assert!(kotlin.contains("role = \"Image\","));
    assert!(swift.contains(
        ".nexaGlass(tint: Color(red: 0.882353, green: 0.113725, blue: 0.282353, opacity: 1.000000), shape: .capsule)"
    ));
    assert!(kotlin.contains("Color(0xFFE11D48).copy(alpha = 1f)"));
    assert!(kotlin.contains("val surfaceColor = MaterialTheme.colorScheme.surface"));
    assert!(kotlin.contains("it.clip(surfaceShape).background(surfaceColor, surfaceShape)"));
    assert!(kotlin.contains(".background(surfaceColor, surfaceShape)"));
    assert!(
        !kotlin.contains(".border(1.dp, MaterialTheme.colorScheme.outlineVariant, surfaceShape)")
    );
    assert!(!kotlin.contains("glassTintAlpha"));
    assert!(!kotlin.contains("Color.White.copy(alpha = 0.16f)"));

    assert!(swift.contains("minCellWidth: 160"));
    assert!(kotlin.contains("GridCells.Adaptive(minSize = 160.dp)"));
    assert!(swift.contains("NexaFastGridListPrimitive(rowCount:"));
    assert!(swift.contains("group.interItemSpacing = .fixed(spacing)"));
    assert!(swift.contains("environment.container.effectiveContentSize.width"));
    assert!(swift.contains("spacing * CGFloat(columnCount - 1)"));
    assert!(swift.contains("widthDimension: .absolute(cellWidth)"));
    assert!(swift.contains("collectionView.setCollectionViewLayout("));
    assert!(kotlin.contains("GridCells.Adaptive(minSize = 160.dp)"));
    assert!(kotlin.contains("horizontalArrangement = Arrangement.spacedBy(4.dp)"));
    assert!(kotlin.contains("verticalArrangement = Arrangement.spacedBy(4.dp)"));
    for primitive in [
        "NexaBottomSheetPrimitive(",
        "NexaContentUnavailablePrimitive(",
        "NexaNavigationSplitViewPrimitive(",
    ] {
        assert!(swift.contains(primitive), "iOS AOT omitted {primitive}");
        assert!(
            kotlin.contains(primitive),
            "Android AOT omitted {primitive}"
        );
    }
}

#[test]
fn ios_dev_runtime_keeps_fixed_dimensions_outside_flexible_bounds() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let size_styles = renderer
        .split_once("private struct NexaDevSizeModifier: ViewModifier {")
        .expect("find iOS style helper")
        .1
        .split_once("private struct NexaDevOpacityStepModifier")
        .expect("find end of iOS style sizing")
        .0;
    let bounds = size_styles
        .find("NexaDevMinMaxFrameStepModifier(")
        .expect("apply flexible bounds");
    let fixed = size_styles
        .find("NexaDevFixedFrameStepModifier(")
        .expect("apply explicit dimensions");
    assert!(bounds < fixed, "SwiftUI fixed dimensions must wrap bounds");
    assert!(size_styles.contains("alignment: frameAlignment"));
    assert!(size_styles.contains("NexaDevClippedStepModifier(enabled: maxHeight != nil)"));
    let flexible_bounds = renderer
        .split_once("private struct NexaDevMinMaxFrameStepModifier: ViewModifier {")
        .expect("find flexible bounds helper")
        .1
        .split_once("private struct NexaDevFixedFrameStepModifier")
        .expect("find end of flexible bounds helper")
        .0;
    assert!(
        flexible_bounds.contains(
            "if minWidth != nil || maxWidth != nil || minHeight != nil || maxHeight != nil"
        )
    );
    assert!(flexible_bounds.contains("alignment: alignment"));
    let clipped = renderer
        .split_once("private struct NexaDevClippedStepModifier: ViewModifier {")
        .expect("find clipped helper")
        .1
        .split_once("private struct NexaDevParentRelativeStepModifier")
        .expect("find end of clipped helper")
        .0;
    assert!(clipped.contains("if enabled { content.clipped() } else { content }"));
}

#[test]
fn ios_dev_runtime_keeps_bottom_sheets_out_of_layout_spacing() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let layout = section(
        &renderer,
        "let toolbarNodes = children.compactMap",
        "case .contentUnavailable:",
    );

    assert!(layout.contains("let bottomSheetNodes = children.filter"));
    assert!(layout.contains(
        "node.keys.first != NexaDevNodeKind.toolbar && node.keys.first != NexaDevNodeKind.bottomSheet"
    ));
    let background = layout
        .find(".background {")
        .expect("attach sheet presenters outside spaced content");
    let sheet_background = layout
        .find("if !bottomSheetNodes.isEmpty")
        .expect("render bottom sheets from the background attachment");
    let toolbar = layout
        .find("if !toolbarNodes.isEmpty")
        .expect("preserve toolbar attachment");
    assert!(background < sheet_background);
    assert!(sheet_background < toolbar);
    assert!(layout[sheet_background..toolbar].contains("renderChild(bottomSheetNodes[index]"));
}

#[test]
fn row_horizontal_arrangement_is_present_in_aot_and_both_dev_runtimes() {
    let module = empty_module(vec![Node::Layout {
        kind: LayoutKind::Row,
        gap: nexa_ir::NumberExpression::Static(8.0),
        style: ViewStyle {
            horizontal_arrangement: Some(nexa_ir::HorizontalArrangement::Center),
            ..ViewStyle::default()
        },
        children: vec![Node::Text {
            value: Expr::String("Centered row content".to_owned()),
            style: nexa_ir::TextStyle::default(),
        }],
    }]);
    let swift_aot = SwiftBackend.generate(&module);
    let swift_dev = SwiftBackend.generate_for_dev(&module);
    let (kotlin_aot, _) = KotlinBackend.generate_with_project_features(&module);
    let (kotlin_dev, _) = KotlinBackend.generate_for_dev_with_project_features(&module);
    let (root, _) = fixture();
    let swift_runtime = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(swift_aot.contains("horizontalArrangement: .center"));
    for source in [&swift_aot, &swift_dev] {
        assert!(source.contains("horizontalArrangement?.frameAlignment"));
        assert!(source.contains(".frame(maxWidth: .infinity, alignment: frameAlignment)"));
    }
    assert!(swift_dev.contains("enum NexaRowArrangement"));
    assert!(swift_runtime.contains("horizontalArrangement: horizontalArrangement"));
    assert!(swift_runtime.contains("style[\"horizontal_arrangement\"]"));

    assert!(
        kotlin_aot.contains(
            "horizontalArrangement = androidx.compose.foundation.layout.Arrangement.Center"
        )
    );
    assert!(kotlin_aot.contains("horizontalArrangement != null -> modifier.fillMaxWidth()"));
    assert!(kotlin_dev.contains(
        "horizontalArrangement: androidx.compose.foundation.layout.Arrangement.Horizontal? = null"
    ));
    assert!(kotlin_runtime.contains("style.optString(\"horizontal_arrangement\")"));
    assert!(kotlin_runtime.contains("androidx.compose.foundation.layout.Arrangement.Center"));
}

#[test]
fn dynamic_layout_gap_is_evaluated_by_both_dev_runtimes() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");

    assert!(swift.contains(
        "nexaDevNumberExpression(\n                fields[NexaDevLayoutProperty.gap],\n                store: store,\n                locals: locals,\n                scope: scope"
    ));
    assert!(kotlin.contains(
        "nexaDevNumberExpression(\n                fields.opt(NexaDevLayoutProperty.GAP), store, locals, scope"
    ));
}

#[test]
fn fixed_width_rows_preserve_intrinsic_widths_in_aot_and_devruntime() {
    let module = empty_module(
        [Alignment::Start, Alignment::Center, Alignment::End]
            .into_iter()
            .map(|alignment| Node::Layout {
                kind: LayoutKind::Row,
                gap: nexa_ir::NumberExpression::Static(8.0),
                style: ViewStyle {
                    width: Some(PropertyValue::Static(Dimension::Fixed(320.0))),
                    height: Some(PropertyValue::Static(Dimension::Fixed(60.0))),
                    alignment: Some(alignment),
                    ..ViewStyle::default()
                },
                children: (0..3)
                    .map(|_| Node::Layout {
                        kind: LayoutKind::Column,
                        gap: nexa_ir::NumberExpression::Static(0.0),
                        style: ViewStyle {
                            width: Some(PropertyValue::Static(Dimension::Fixed(96.0))),
                            ..ViewStyle::default()
                        },
                        children: Vec::new(),
                    })
                    .collect(),
            })
            .collect(),
    );
    let (kotlin_aot, _) = KotlinBackend.generate_with_project_features(&module);
    let (kotlin_dev, _) = KotlinBackend.generate_for_dev_with_project_features(&module);
    let (root, _) = fixture();
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(kotlin_aot.contains("preserveChildWidths = true"));
    for expected in ["Top", "CenterVertically", "Bottom"] {
        assert!(kotlin_aot.contains(&format!("verticalAlignment = Alignment.{expected}")));
    }
    assert!(kotlin_aot.contains("modifier.wrapContentWidth(Alignment.Start, unbounded = true)"));
    assert!(kotlin_dev.contains("preserveChildWidths: Boolean = false"));
    assert!(kotlin_dev.contains("modifier.wrapContentWidth(Alignment.Start, unbounded = true)"));
    assert!(kotlin_runtime.contains("nexaDevHasOnlyFixedWidthLayoutChildren(children)"));
    assert!(kotlin_runtime.contains("private fun nexaDevHasOnlyFixedWidthLayoutChildren("));
    assert!(kotlin_runtime.contains("\"Start\" -> Alignment.Top"));
    assert!(kotlin_runtime.contains("\"End\" -> Alignment.Bottom"));
    assert!(kotlin_runtime.contains("else -> Alignment.CenterVertically"));
}

#[test]
fn explicit_width_and_insets_compile_in_aot_and_devruntime() {
    let module = empty_module(vec![Node::Layout {
        kind: LayoutKind::Column,
        gap: nexa_ir::NumberExpression::Static(0.0),
        style: ViewStyle {
            width: Some(PropertyValue::Static(Dimension::Fixed(320.0))),
            ..ViewStyle::default()
        },
        children: Vec::new(),
    }]);
    let (kotlin_aot, _) = KotlinBackend.generate_with_project_features(&module);
    let (root, _) = fixture();
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(kotlin_aot.contains(".width(320.dp)"));
    assert!(kotlin_runtime.contains(&shared_semantic_marker(
        &kotlin_runtime,
        "\"ViewInsets\" -> {"
    )));
    assert!(!kotlin_runtime.contains("outerWidth"));
}

#[test]
fn android_dev_runtime_animates_content_before_size_modifiers() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let layout = renderer
        .split_once("private fun nexaDevApplyViewStyleModifier(")
        .expect("find Android DevRuntime view style modifier")
        .1
        .split_once("@Composable\n")
        .expect("find end of Android DevRuntime view style modifier")
        .0;
    let animation = layout
        .find("if (!style.isNull(\"animation\"))")
        .expect("apply layout content-size animation");
    for sizing_modifier in [
        "modifier = modifier.width(it)",
        "modifier = modifier.height(it)",
        "width?.kind == \"fill\"",
        "height?.kind == \"fill\"",
        "modifier.widthIn(min = widthMinimum, max = widthMaximum)",
        "modifier.heightIn(min = heightMinimum, max = heightMaximum)",
    ] {
        let sizing = layout
            .find(sizing_modifier)
            .unwrap_or_else(|| panic!("apply {sizing_modifier}"));
        assert!(
            animation < sizing,
            "content-size animation must precede {sizing_modifier}"
        );
    }
    let insets = section(
        &renderer,
        "NexaDevNodeTag.VIEW_INSETS -> {",
        "NexaDevNodeTag.SAFE_AREA_INSET -> {",
    );
    assert!(insets.contains("fields.optJSONObject(\"padding\")"));
    assert!(insets.contains("fields.optJSONObject(\"margin\")"));
}

#[test]
fn dev_runtime_insets_clamp_negative_values_on_both_platforms() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(swift.contains("max(0, nexaDevNumberExpression(values[edge], store: store, locals: locals, scope: scope) ?? 0)"));
    assert!(kotlin.contains(
        "(nexaDevNumberExpression(raw, store, locals, scope) ?: 0f).coerceAtLeast(0f).dp"
    ));
}

#[test]
fn android_dev_runtime_inherits_parent_alignment_when_text_alignment_is_unset() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let text = renderer
        .split_once("private fun NexaDevRenderTextNode(")
        .expect("find Android DevRuntime text rendering")
        .1
        .split_once("private fun NexaDevRenderControlNode(")
        .expect("find end of Android DevRuntime text rendering")
        .0;

    assert!(text.contains("\"Leading\" -> TextAlign.Start"));
    assert!(text.contains("\"Center\" -> TextAlign.Center"));
    assert!(text.contains("\"Trailing\" -> TextAlign.End"));
    assert!(text.contains("else -> null"));
    assert!(text.contains("textAlign = textAlign,"));
    assert!(!text.contains("else -> TextAlign.Unspecified"));
}

#[test]
fn ios_dev_runtime_inherits_column_text_alignment_when_unset() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let node_renderer = renderer
        .find("private func renderNode(")
        .expect("find iOS DevRuntime node renderer");
    let text = section(&renderer[node_renderer..], "case .text:", "case .spacer:");

    assert!(renderer.contains("let columnTextAlignment: TextAlignment"));
    assert!(renderer.contains("textAlignment: columnTextAlignment"));
    assert!(renderer.contains(
        "NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 0) {\n                ForEach(activeNodes.indices"
    ));
    assert!(renderer.contains("private struct NexaDevScreenContentView: View {"));
    let screen_renderer = renderer
        .split_once("private struct NexaDevScreenContentView: View {")
        .expect("find per-screen renderer")
        .1
        .split_once("private struct NexaDevScreenEdgeStepModifier")
        .expect("find the end of the per-screen renderer")
        .0;
    assert!(screen_renderer.contains("let screenContent = NexaDevNodeList("));
    assert!(!screen_renderer.contains("nexaDevScreenNeedsIntrinsicHeight"));
    assert!(
        screen_renderer
            .contains(".frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)")
    );
    assert!(text.contains("if let alignment {"));
    assert!(!text.contains("withAlignment(inheritedTextAlignment)"));
}

#[test]
fn android_dev_runtime_maps_glass_effect_to_material_surface() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let layout = renderer
        .split_once("private fun nexaDevApplyViewStyleModifier(")
        .expect("find Android DevRuntime view style modifier")
        .1
        .split_once("@Composable\n")
        .expect("find end of Android DevRuntime view style modifier")
        .0;

    assert!(layout.contains("effects.optJSONObject(\"glass\")"));
    assert!(layout.contains("shapeFields.has(\"Circle\") -> CircleShape"));
    assert!(layout.contains("shapeFields.has(\"Rounded\") -> RoundedCornerShape"));
    assert!(layout.contains("RoundedCornerShape(percent = 50)"));
    assert!(layout.contains("glass.opt(\"tint\")"));
    assert!(layout.contains("?.copy(alpha = 1f)"));
    assert!(
        layout.contains(
            "?: nexaDevColorExpression(style.opt(\"background\"), isSystemInDarkTheme(), store, locals, scope)"
        )
    );
    assert!(layout.contains("?: MaterialTheme.colorScheme.surface"));
    assert!(layout.contains(".clip(glassShape)"));
    assert!(layout.contains(".background(surfaceColor, glassShape)"));
    assert!(layout.contains("effects.optJSONObject(\"glass\")"));
    assert!(!layout.contains("style.optDouble(\"padding\")"));
    let insets = section(
        &renderer,
        "NexaDevNodeTag.VIEW_INSETS -> {",
        "NexaDevNodeTag.SAFE_AREA_INSET -> {",
    );
    assert!(insets.contains("inset(padding, \"top\")"));
    assert!(
        !layout.contains(".border(1.dp, MaterialTheme.colorScheme.outlineVariant, glassShape)")
    );
    assert!(!layout.contains("0.05f"));
    assert!(!layout.contains("Color.White.copy(alpha = 0.16f)"));
}

#[test]
fn content_unavailable_custom_colors_reach_both_dev_runtimes() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    for field in [
        "title_color",
        "description_color",
        "icon_tint",
        "background",
    ] {
        assert!(
            swift.contains(&format!("color(\"{field}\")")),
            "iOS DevRuntime should resolve {field}"
        );
        assert!(
            kotlin.contains(&format!("color(\"{field}\")")),
            "Android DevRuntime should resolve {field}"
        );
    }
    assert!(swift.contains("devColor(value, isDark: colorScheme == .dark)"));
    assert!(swift.contains("devHexColor(store.stringify(store.evaluate(dynamic"));
    assert!(kotlin.contains("nexaDevColor(value, dark)"));
    assert!(kotlin.contains("nexaDevHexColor(store.stringify(store.evaluatePresented(dynamic"));
}

#[test]
fn android_dev_text_inputs_fill_width_like_aot_by_default() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let controls = renderer
        .split_once("private fun NexaDevRenderControlNode(")
        .expect("find Android DevRuntime control renderer")
        .1
        .split_once("private fun NexaDevRenderPressableNode(")
        .expect("find end of Android DevRuntime control renderer")
        .0;

    assert!(
        controls.contains(
            "if (fields.optBoolean(\"searchable\")) modifier else modifier.fillMaxWidth()"
        )
    );
}

#[test]
fn ios_dev_app_bottom_bar_pages_match_aot_top_leading_alignment() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let tabs = section(&renderer, "case \"AppBottomBar\":", "case \"PagePager\":");
    assert!(
        tabs.contains("NexaDevTabPageView("),
        "DevRuntime tabs must render through the shared tab page view"
    );
    assert!(
        tabs.contains("tabPage(index)"),
        "DevRuntime tabs must use the shared tab page builder"
    );
    let tab_page = section(
        &renderer,
        "private struct NexaDevTabPageView: View {",
        "private struct NexaDevPressableContextMenuStepModifier",
    );
    assert!(
        tab_page.contains(".frame(\n                maxWidth: .infinity,\n                maxHeight: .infinity,\n                alignment: .topLeading\n            )"),
        "DevRuntime tab content must fill and align top-leading like AOT tab helpers"
    );
}

#[test]
fn android_dev_buttons_treat_json_null_style_as_unspecified() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-kotlin/src/generator/mod.rs"))
            .expect("read shared Kotlin button and dialog primitives");
    let controls = renderer
        .split_once("private fun NexaDevRenderControlNode(")
        .expect("find Android DevRuntime control renderer")
        .1
        .split_once("private fun NexaDevRenderPressableNode(")
        .expect("find end of Android DevRuntime control renderer")
        .0;

    assert!(controls.contains("?.takeIf { it.isNotBlank() && it != \"null\" }"));
    let bottom_sheet = primitives
        .split("// nexa-codegen: NexaBottomSheetPrimitive")
        .nth(1)
        .expect("find shared Kotlin bottom-sheet primitive")
        .split("// nexa-codegen: NexaAlertDialogPrimitive")
        .next()
        .expect("find end of shared Kotlin bottom-sheet primitive");
    assert!(
        primitives.contains("LocalNexaDialogActionButtons provides true")
            && primitives.contains("style == null && LocalNexaDialogActionButtons.current")
            && !bottom_sheet.contains("LocalNexaBottomSheetToolbarButtons"),
        "dialog actions retain their style without a sheet-specific button mode"
    );
}

#[test]
fn android_dev_dialog_splits_two_actions_into_dismiss_and_confirm_slots() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let fixture_source = fs::read_to_string(root.join("../../tests/fixtures/render_parity.nx"))
        .expect("read the native dialog parity fixture");
    let dialog = section(&renderer, "\"Dialog\" -> {", "\"ConfirmationDialog\" -> {");

    assert!(fixture_source.contains("Button(\"Dismiss dialog\")"));
    assert!(fixture_source.contains("Button(\"Confirm dialog\")"));
    assert!(dialog.contains("if (actions.length() == 2)"));
    assert!(dialog.contains("dismissActions.put(actions.getJSONObject(0))"));
    assert!(dialog.contains("confirmActions.put(actions.getJSONObject(1))"));
    assert!(
        dialog.contains("dismissButton = {\n                        RenderChildren(dismissActions")
    );
    assert!(
        dialog.contains("confirmButton = {\n                        RenderChildren(confirmActions")
    );
}

#[test]
fn android_aot_and_dev_runtime_share_refresh_control_layout() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let refresh_generator = fs::read_to_string(
        root.join("../../crates/nexa-backend-kotlin/src/generator/components/refresh.rs"),
    )
    .expect("read Android refresh-control generator");
    let primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-kotlin/src/generator/mod.rs"))
            .expect("read Android shared component primitives");
    let dev_renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(refresh_generator.contains("component_contract(NodeKind::RefreshControl)"));
    assert!(refresh_generator.contains("format!(\"{primitive}(\\n\")"));
    assert!(primitives.contains("internal fun NexaRefreshControlPrimitive("));
    assert!(dev_renderer.contains("NexaRefreshControlPrimitive("));
    assert!(dev_renderer.contains("scrollContent = !nexaDevContainsScrollable(children)"));

    let column_children = dev_renderer
        .split_once("internal fun ColumnScope.RenderColumnChildren(")
        .expect("find Android DevRuntime column child renderer")
        .1
        .split_once("@Composable\n@OptIn")
        .expect("find end of Android DevRuntime column child renderer")
        .0;
    assert!(column_children.contains("nexaDevAcceptsSpacerWeight(child) -> Modifier.weight(1f)"));
    assert!(
        column_children
            .contains("child.has(NexaDevNodeKind.NAVIGATION_STACK) -> Modifier.fillMaxSize()")
    );
    assert!(!column_children.contains("child.has(\"RefreshControl\")"));
    assert!(!column_children.contains("child.has(\"FastList\")"));
}

fn empty_module(body: Vec<Node>) -> Module {
    Module {
        app_name: "RenderParity".to_owned(),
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
        body,
        status_bar: None,
        direction: None,
        on_appear: None,
        on_appear_async: false,
        on_disappear: None,
        on_active: None,
        on_inactive: None,
        on_background: None,
    }
}

fn keyed_fast_list_module(with_reordering: bool) -> Module {
    let item_type = nexa_ir::Type::String;
    empty_module(vec![Node::FastList {
        plan: Box::new(ListPlan::Items {
            collection: Expr::Array(vec![Expr::String("task-a".to_owned())]),
            element_type: item_type.clone(),
            item: "task".to_owned(),
            common: ListCommon {
                axis: ListAxis::Vertical,
                show_dividers: true,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                reverse_layout: false,
                page_snap: false,
                item_extent: None,
                index: "index".to_owned(),
                key: Some(Expr::State("task".to_owned(), item_type.clone())),
                scroll_enabled: None,
                children: vec![Node::Text {
                    value: Expr::State("task".to_owned(), item_type),
                    style: nexa_ir::TextStyle::default(),
                }],
                on_end_reached: None,
                on_scroll: None,
                on_scroll_begin_drag: None,
                on_move: with_reordering.then(|| nexa_ir::FastListMove {
                    from: "from".to_owned(),
                    to: "to".to_owned(),
                    enabled: PropertyValue::Static(true),
                    actions: Vec::new(),
                }),
                swipe_actions: None,
                sticky_header: None,
                refresh: None,
                scroll_position: None,
                component_ref: None,
                gap: PropertyValue::Static(0.0),
            },
        }),
    }])
}

#[test]
fn shared_node_dispatch_catalog_covers_every_ir_node() {
    let (root, _) = fixture();
    let ir_source =
        fs::read_to_string(root.join("../nexa-ir/src/lib.rs")).expect("read IR declarations");
    let expected = variants(&ir_source, "Node");
    // Identity paths distinguish layout axes. The native dispatchers receive
    // the Layout variant and read its axis from the payload.
    let actual = nexa_ir::ui_semantics::NodeKind::ALL
        .iter()
        .filter(|kind| {
            !matches!(
                kind,
                nexa_ir::NodeKind::Column | nexa_ir::NodeKind::Row | nexa_ir::NodeKind::Stack
            )
        })
        .map(|kind| kind.wire_name().to_owned())
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected);
}

#[test]
fn android_dev_runtime_treats_a_null_transition_as_no_animation() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(renderer.contains("private fun JSONObject.nexaDevTransition(): String"));
    assert!(renderer.contains(
        "opt(\"transition\")?.takeUnless { it === JSONObject.NULL }?.toString().orEmpty()"
    ));
    assert!(renderer.contains("conditional.nexaDevTransition().isEmpty()"));
    assert!(renderer.contains("val transition = fields.nexaDevTransition()"));
}

#[test]
fn android_dev_runtime_treats_null_optional_strings_as_absent() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(
        renderer.contains("internal fun JSONObject.nexaDevOptionalString(name: String): String?")
    );
    assert!(renderer.contains("opt(name)?.takeUnless { it === JSONObject.NULL }?.toString()"));
    for field in ["NexaDevKeys.PINCH_PARAMETER", "\"scroll_position\""] {
        assert!(
            renderer.contains(&format!("nexaDevOptionalString({field})")),
            "nullable field {field} must use the null-safe string reader"
        );
    }
    assert!(
        !renderer.contains("optString(NexaDevKeys.PINCH_PARAMETER)"),
        "JSON null must not enable pinch handling as the literal parameter name \"null\""
    );
}

#[test]
fn aot_and_dev_renderers_call_the_same_native_component_primitives() {
    let module = empty_module(vec![
        Node::Image {
            source: nexa_ir::ImageSource::Asset("task_avatar.png".to_owned()),
            description: "Task owner".to_owned(),
            fit: nexa_ir::ImageScale::Fit,
            placeholder: None,
            show_loading_indicator: false,
            auto_replay: true,
            style: nexa_ir::ViewStyle {
                max_height: Some(PropertyValue::Static(nexa_ir::Dimension::Fixed(96.0))),
                ..nexa_ir::ViewStyle::default()
            },
            shared_element: None,
        },
        Node::Image {
            source: nexa_ir::ImageSource::RemoteUrl(Expr::String(
                "https://example.test/task.png".to_owned(),
            )),
            description: "Task attachment".to_owned(),
            fit: nexa_ir::ImageScale::Fill,
            placeholder: Some("task_placeholder.png".to_owned()),
            show_loading_indicator: false,
            auto_replay: true,
            style: nexa_ir::ViewStyle {
                max_height: Some(PropertyValue::Static(nexa_ir::Dimension::Fixed(144.0))),
                ..nexa_ir::ViewStyle::default()
            },
            shared_element: None,
        },
        Node::Image {
            source: nexa_ir::ImageSource::LocalFile(Expr::String(
                "file:///tmp/task.png".to_owned(),
            )),
            description: "Local task photo".to_owned(),
            fit: nexa_ir::ImageScale::Fit,
            placeholder: None,
            show_loading_indicator: false,
            auto_replay: true,
            style: nexa_ir::ViewStyle::default(),
            shared_element: None,
        },
        Node::PagePager {
            state: "page".to_owned(),
            progress: None,
            show_indicator: true,
            pages: vec![
                vec![Node::Text {
                    value: Expr::String("First page".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                }],
                vec![Node::Text {
                    value: Expr::String("Second page".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                }],
            ],
        },
        Node::NavigationSplitView {
            detail_visible: "detailVisible".to_owned(),
            sidebar: vec![Node::Text {
                value: Expr::String("Task categories".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
            detail: vec![Node::Text {
                value: Expr::String("Selected task".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
        },
        Node::AppBottomBar {
            state: "selectedTab".to_owned(),
            tint: None,
            hide_when_pushed: false,
            reselect_to_root: true,
            minimize_on_scroll: false,
            custom_bar: None,
            tabs: vec![nexa_ir::BottomBarTab {
                index: 0,
                label: PropertyValue::Static("Today".to_owned()),
                comment: None,
                icon: None,
                badge: None,
                role: None,
                navigation_title: Some(nexa_ir::NavigationTitleConfig {
                    title: Some(Expr::String("Settings".to_owned())),
                    subtitle: None,
                    mode: Some(nexa_ir::NavigationTitleMode::Large),
                    alignment: None,
                    searchable: None,
                    search_prompt: None,
                    hide_back_button: PropertyValue::Static(false),
                    back_title: None,
                    background: None,
                    tint: None,
                    custom_content: Vec::new(),
                    toolbars: Vec::new(),
                }),
                children: Vec::new(),
            }],
        },
        Node::Layout {
            kind: LayoutKind::Column,
            gap: nexa_ir::NumberExpression::Static(8.0),
            style: ViewStyle::default(),
            children: vec![Node::Text {
                value: Expr::String("Shared layout".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
        },
        Node::Button {
            label: Expr::String(String::new()),
            icon: Some(nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec::system(
                nexa_ir::SystemIcon::Shared("add".to_owned()),
            )))),
            loading: None,
            disabled: None,
            style: Some(nexa_ir::ButtonStyle::BorderedProminent),
            size: None,
            shape: Some(nexa_ir::ButtonShape::Circle),
            tint: None,
            glass: true,
            accessibility_label: None,
            actions: Vec::new(),
        },
        Node::Form {
            show_dividers: false,
            hide_horizontal_scrollbar: false,
            hide_vertical_scrollbar: false,
            background: None,
            children: vec![
                Node::FormSection {
                    title: Some(Expr::String("General".to_owned())),
                    footer: Some(Expr::String("Task preferences".to_owned())),
                    show_dividers: Some(true),
                    background: None,
                    children: vec![
                        Node::Text {
                            value: Expr::String("Shared form row".to_owned()),
                            style: nexa_ir::TextStyle::default(),
                        },
                        Node::Text {
                            value: Expr::String("Second shared form row".to_owned()),
                            style: nexa_ir::TextStyle::default(),
                        },
                    ],
                },
                Node::Text {
                    value: Expr::String("Unsectioned shared form row".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                },
            ],
        },
        Node::BottomSheet {
            component_ref: Some(Expr::ComponentRefCreate {
                namespace: "Nexa".to_owned(),
                name: "BottomSheet".to_owned(),
                identity: "show-editor-sheet".to_owned(),
            }),
            is_presented: None,
            content_sized: false,
            content_padding: PropertyValue::Static(0.0),
            corner_radius: None,
            detents: vec![0.5, 1.0],
            initial_detent: None,
            show_drag_indicator: PropertyValue::Static(true),
            allows_dismissal: PropertyValue::Static(true),
            allows_background_interaction: PropertyValue::Static(false),
            should_dismiss_on_back_press: PropertyValue::Static(true),
            background_color: None,
            scrim_color: None,
            on_dismiss: Vec::new(),
            children: vec![Node::Text {
                value: Expr::String("Task details".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
        },
        Node::Dialog {
            state: "showAlert".to_owned(),
            title: Expr::String("Saved".to_owned()),
            message: Expr::String("Task updated".to_owned()),
            children: vec![Node::Button {
                label: Expr::String("OK".to_owned()),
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
        },
        Node::ConfirmationDialog {
            state: "showPriority".to_owned(),
            title: Expr::String("Choose priority".to_owned()),
            children: Vec::new(),
        },
        Node::Switch {
            state: "enabled".to_owned(),
            label: Expr::String("Shared switch".to_owned()),
            on_change: None,
        },
        Node::TextInput {
            state: "query".to_owned(),
            placeholder: "Search tasks".to_owned(),
            comment: None,
            keyboard: nexa_ir::KeyboardType::Text,
            secure: false,
            multiline: false,
            autofill: None,
            return_key: None,
            autocorrect: None,
            capitalization: None,
            focused: None,
            component_ref: None,
            max_length: None,
            font: None,
            font_size: None,
            font_family: None,
            text_color: None,
            placeholder_color: None,
            clearable: false,
            min_lines: None,
            max_lines: None,
            searchable: true,
            actions: Vec::new(),
            on_focus: None,
            on_change: None,
        },
        Node::Slider {
            state: "amount".to_owned(),
            animated: false,
            show_step_indicators: PropertyValue::Static(true),

            min: PropertyValue::Static(0.0),
            max: PropertyValue::Static(1.0),
            step: PropertyValue::Static(0.1),
            tint: None,
            track_color: None,
            thumb_color: None,
            track_height: None,
            thumb_size: None,
            hit_slop: None,
            on_change: None,
            on_editing_changed: None,
        },
        Node::ProgressBar {
            progress: Some(PropertyValue::Static(0.5)),
            style: Some(Box::new(nexa_ir::ProgressBarStyle {
                tint: None,
                track_color: None,
                thickness: None,
                corner_radius: None,
                android_wave: Some(PropertyValue::Static(true)),
            })),
        },
        Node::ProgressRing {
            progress: Some(PropertyValue::Static(0.5)),
            style: Some(Box::new(nexa_ir::ProgressRingStyle {
                tint: Some(nexa_ir::ColorExpression::Static(
                    nexa_ir::ColorValue::Static(nexa_ir::Color {
                        red: 37,
                        green: 99,
                        blue: 235,
                        alpha: 255,
                    }),
                )),
                track_color: Some(nexa_ir::ColorExpression::Static(
                    nexa_ir::ColorValue::Static(nexa_ir::Color {
                        red: 219,
                        green: 234,
                        blue: 254,
                        alpha: 255,
                    }),
                )),
                size: Some(nexa_ir::NumberExpression::Static(48.0)),
                thickness: Some(nexa_ir::NumberExpression::Static(5.0)),
                android_wave: Some(PropertyValue::Static(true)),
            })),
        },
        Node::ProgressRing {
            progress: None,
            style: None,
        },
        Node::Divider {
            color: nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Static(nexa_ir::Color {
                red: 128,
                green: 128,
                blue: 128,
                alpha: 255,
            })),
            thickness: nexa_ir::NumberExpression::Static(1.0),
        },
        Node::SegmentedControl {
            items: Expr::Array(vec![
                Expr::String("Today".to_owned()),
                Expr::String("Upcoming".to_owned()),
            ]),
            state: "selectedTab".to_owned(),
            animation: None,
            tint: None,
            background: None,
            text_color: None,
            selected_text_color: None,
            font_size: None,
            font_weight: None,
            height: None,
            corner_radius: None,
            border_color: None,
            border_width: None,
        },
        Node::Picker {
            items: Expr::Array(vec![
                Expr::String("Due date".to_owned()),
                Expr::String("Priority".to_owned()),
                Expr::String("Title".to_owned()),
            ]),
            state: "priority".to_owned(),
            icon: Some(nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec::system(
                nexa_ir::SystemIcon::shared("flag").expect("catalog icon"),
            )))),
            item_icons: Some(nexa_ir::Expr::Array(vec![
                nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec::system(
                    nexa_ir::SystemIcon::shared("calendar").expect("catalog icon"),
                ))),
                nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec::system(
                    nexa_ir::SystemIcon::shared("flag_filled").expect("catalog icon"),
                ))),
                nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec::system(
                    nexa_ir::SystemIcon::shared("edit").expect("catalog icon"),
                ))),
            ])),
            label: Some(Expr::String("Priority".to_owned())),
            tint: None,
        },
        Node::ContentUnavailable {
            title: Expr::String("No tasks".to_owned()),
            icon: nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec::system(
                nexa_ir::SystemIcon::shared("inbox").expect("catalog icon"),
            ))),
            description: Some(Expr::String("Add a task to get started.".to_owned())),
            title_color: None,
            description_color: None,
            icon_tint: None,
            background: None,
        },
        Node::SystemIcon {
            icon: nexa_ir::SystemIcon::shared("star").expect("catalog icon"),
            description: Some("Priority".to_owned()),
            size: Some(PropertyValue::Static(20.0)),
            tint: Some(nexa_ir::ColorExpression::Static(
                nexa_ir::ColorValue::Static(nexa_ir::Color {
                    red: 255,
                    green: 0,
                    blue: 0,
                    alpha: 255,
                }),
            )),
        },
        Node::LinearGradient {
            start_color: nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Static(
                nexa_ir::Color {
                    red: 0,
                    green: 0,
                    blue: 0,
                    alpha: 255,
                },
            )),
            end_color: nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Static(
                nexa_ir::Color {
                    red: 255,
                    green: 255,
                    blue: 255,
                    alpha: 255,
                },
            )),
            direction: nexa_ir::GradientDirection::LeadingToTrailing,
            height: PropertyValue::Static(100.0),
        },
        Node::Accessibility {
            label: Expr::String("Task priority".to_owned()),
            hint: Some(Expr::String("Double tap to change".to_owned())),
            value: Some(Expr::String("High".to_owned())),
            role: AccessibilityRole::Button,
            children: vec![Node::Text {
                value: Expr::String("High priority".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
        },
        Node::Link {
            url: Expr::String("https://example.test/task".to_owned()),
            children: vec![Node::Text {
                value: Expr::String("Open task details".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
        },
    ]);
    let dev_module = nexa_dev_ir::lower(&module, "progress-ring-style");
    let payload = serde_json::to_value(&dev_module.module).expect("Dev IR serializes");
    let progress_ring = payload["body"]
        .as_array()
        .expect("Dev IR body")
        .iter()
        .find_map(|node| node.get("ProgressRing"))
        .expect("ProgressRing node in Dev IR");
    assert_eq!(
        progress_ring["style"]["size"],
        serde_json::json!({ "Static": 48.0 })
    );
    assert_eq!(
        progress_ring["style"]["thickness"],
        serde_json::json!({ "Static": 5.0 })
    );
    assert_eq!(
        progress_ring["style"]["android_wave"],
        serde_json::json!({ "Static": true })
    );
    let indeterminate_ring = payload["body"]
        .as_array()
        .expect("Dev IR body")
        .iter()
        .filter_map(|node| node.get("ProgressRing"))
        .nth(1)
        .expect("indeterminate ProgressRing node in Dev IR");
    assert!(indeterminate_ring["progress"].is_null());
    let swift = nexa_backend_swift::SwiftBackend.generate(&module);
    let kotlin = nexa_backend_kotlin::KotlinBackend.generate(&module);
    let (kotlin_dev, _) =
        nexa_backend_kotlin::KotlinBackend.generate_for_dev_with_project_features(&module);
    let (root, _) = fixture();
    let swift_runtime = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(
        !swift.contains("AnyView"),
        "iOS AOT output for stateful controls and shared components must preserve concrete view types"
    );
    assert!(
        swift_runtime.contains(
            "if let expression = fields[NexaDevButtonProperty.accessibilityLabel], !(expression is NSNull)"
        )
    );
    assert!(swift_runtime.contains("accessibilityLabel = label"));
    assert!(kotlin_runtime.contains("?: label"));

    assert!(swift.contains("struct NexaColumnPrimitive<Content: View>"));
    assert!(
        swift.contains(
            "NexaColumnPrimitive(alignment: .center, textAlignment: .center, spacing: 8)"
        )
    );
    assert!(swift.contains("struct NexaTextPrimitive: View"));
    assert!(swift.contains("struct NexaButtonPrimitive<Label: View>"));
    assert!(swift.contains("NexaTextPrimitive("));
    assert!(swift.contains("Image(systemName: \"plus\").font(.system(size: 17))"));
    assert!(swift.contains("NexaFormPrimitive(background:"));
    assert!(swift_runtime.contains("NexaFormPrimitive("));
    assert!(swift_runtime.contains("contentPadding: formContentPadding"));
    assert!(swift_runtime.contains("margin: formMargin"));
    assert!(swift.contains("NexaAppBottomBarPrimitive("));
    assert!(swift_runtime.contains("NexaAppBottomBarPrimitive("));
    assert!(swift_runtime.contains("nexaDevUsesIconOnlyButtonLabel"));
    assert!(swift_runtime.contains("NexaIconView(icon: icon, description:"));
    assert!(swift.contains("itemIcons: [NexaIconSpec(symbol: \"calendar\", preservesColor: false), NexaIconSpec(symbol: \"flag.fill\", preservesColor: false), NexaIconSpec(symbol: \"pencil\", preservesColor: false)]"));
    assert!(swift.contains("optionIcon(itemIcons[index])"));
    assert!(swift.contains("Image(uiImage: image).renderingMode(.original)"));
    assert!(swift_runtime.contains("compactMap { nexaDevIconSpec("));
    for primitive in ["NexaAssetImagePrimitive(", "NexaRemoteImagePrimitive("] {
        assert!(swift.contains(primitive), "iOS AOT omitted {primitive}");
        assert!(
            swift_runtime.contains(primitive),
            "iOS DevRuntime omitted {primitive}"
        );
    }
    assert!(swift.contains("showIndicator: true"));
    assert!(swift_runtime.contains("showIndicator: showIndicator"));
    let swift_ring_call = swift
        .lines()
        .find(|line| line.contains("NexaProgressRingPrimitive(progress:"))
        .expect("iOS AOT emits the ProgressRing call");
    assert!(
        swift_ring_call.contains("tint: Color(red:"),
        "{swift_ring_call}"
    );
    assert!(
        swift_ring_call.contains("trackColor: Color(red:"),
        "{swift_ring_call}"
    );
    assert!(
        swift_ring_call.contains("size: 48, thickness: 5)"),
        "{swift_ring_call}"
    );
    let kotlin_ring_call = kotlin
        .lines()
        .find(|line| line.contains("NexaProgressRingPrimitive(progress ="))
        .expect("Android AOT emits the ProgressRing call");
    assert!(
        kotlin_ring_call.contains("tint = Color(0xFF2563EB)"),
        "{kotlin_ring_call}"
    );
    assert!(
        kotlin_ring_call.contains("trackColor = Color(0xFFDBEAFE)"),
        "{kotlin_ring_call}"
    );
    assert!(
        kotlin_ring_call.contains("size = 48f, thickness = 5f, androidWave = true)"),
        "{kotlin_ring_call}"
    );
    for output in [&swift, &swift_runtime] {
        assert!(
            output.contains("NexaNavigationSplitViewPrimitive("),
            "iOS AOT and DevRuntime must share the split-view primitive"
        );
    }
    for primitive in [
        "NexaButtonPrimitive(",
        "NexaFormSectionPrimitive(",
        "NexaFormRowPrimitive(",
        "NexaSwitchPrimitive(label:",
        "NexaTextInputPrimitive(",
        "NexaSliderPrimitive(",
        "NexaProgressBarPrimitive(",
        "NexaProgressRingPrimitive(",
        "NexaDividerPrimitive(color:",
        "NexaSegmentedControlPrimitive(items:",
        "NexaPickerPrimitive(selection:",
        "NexaContentUnavailablePrimitive(",
        "NexaIconView(icon:",
        "NexaLinearGradientPrimitive(colors:",
        "NexaAccessibilityPrimitive(",
        "NexaLinkPrimitive(destination:",
    ] {
        assert!(swift.contains(primitive), "iOS AOT omitted {primitive}");
        assert!(
            swift_runtime.contains(primitive),
            "iOS DevRuntime omitted {primitive}"
        );
    }
    assert!(
        kotlin.contains("}) {"),
        "Android AOT link action must close before the trailing content lambda"
    );
    assert!(swift_runtime.contains("NexaColumnPrimitive(alignment: columnAlignment"));
    assert!(swift_runtime.contains("NexaTextPrimitive("));
    assert!(swift_runtime.contains("NexaTextInputPrimitive("));
    for primitive in [
        "NexaBottomSheetPrimitive(",
        "NexaAlertDialogPrimitive(isPresented: $nexa_showAlert, title: Text(\"Saved\"), message: Text(\"Task updated\"))",
        "NexaConfirmationDialogPrimitive(isPresented: $nexa_showPriority, title: Text(\"Choose priority\"))",
    ] {
        assert!(swift.contains(primitive), "iOS AOT omitted {primitive}");
        let primitive_name = primitive.split('(').next().expect("primitive name");
        assert!(
            swift_runtime.contains(primitive_name),
            "iOS DevRuntime omitted {primitive}"
        );
        assert!(
            kotlin.contains(primitive_name),
            "Android AOT omitted {primitive}"
        );
        assert!(
            kotlin_runtime.contains(primitive_name),
            "Android DevRuntime omitted {primitive}"
        );
    }
    for expected in [
        "detents: [.fraction(0.5), .fraction(1)]",
        "initialDetent: .fraction(0.5)",
        "showDragIndicator: true",
        "allowsDismissal: true",
        "backgroundColor: nil",
        "scrimColor: nil",
    ] {
        assert!(
            swift.contains(expected),
            "iOS AOT bottom sheet omitted {expected}"
        );
    }
    assert!(kotlin.contains("internal fun NexaColumnPrimitive("));
    assert!(kotlin.contains("NexaColumnPrimitive("));
    assert!(kotlin.contains("internal fun NexaTextPrimitive("));
    assert!(kotlin.contains("internal fun NexaButtonPrimitive("));
    assert!(kotlin.contains("NexaAppBottomBarPrimitive("));
    assert!(kotlin.contains("internal fun NexaAppBottomBarPrimitive("));
    assert!(kotlin_runtime.contains("NexaAppBottomBarPrimitive("));
    assert!(kotlin.contains(
        "itemIcons = listOf(NexaIconSpec(vector = Icons.Outlined.CalendarMonth, preservesColor = false), NexaIconSpec(vector = Icons.Filled.Flag, preservesColor = false), NexaIconSpec(vector = Icons.Filled.Edit, preservesColor = false))"
    ));
    assert!(kotlin.contains("itemIcons.getOrNull(index)?.let"));
    assert!(kotlin_runtime.contains("fields.opt(\"item_icons\")"));
    assert!(kotlin.contains("NexaTextPrimitive(text ="));
    for primitive in ["NexaAssetImagePrimitive(", "NexaRemoteImagePrimitive("] {
        assert!(
            kotlin.contains(primitive),
            "Android AOT omitted {primitive}"
        );
        assert!(
            kotlin_runtime.contains(primitive),
            "Android DevRuntime omitted {primitive}"
        );
    }
    assert!(kotlin.contains("NexaPagePagerPrimitive("));
    assert!(kotlin_runtime.contains("NexaPagePagerPrimitive("));
    let kotlin_primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-kotlin/src/generator/mod.rs"))
            .expect("read Android shared pager primitive");
    let pager_primitive = section(
        &kotlin_primitives,
        "// nexa-codegen: NexaPagePagerPrimitive",
        "const NEXA_APP_BOTTOM_BAR_PRIMITIVE",
    );
    assert!(pager_primitive.contains("NexaPageIndicatorRow("));
    assert!(pager_primitive.contains("pageProgress = {"));
    assert!(pager_primitive.contains("currentPageOffsetFraction"));
    for output in [&kotlin, &kotlin_runtime] {
        assert!(
            output.contains("NexaNavigationSplitViewPrimitive("),
            "Android AOT and DevRuntime must share the split-view primitive"
        );
    }
    for primitive in [
        "NexaFormPrimitive",
        "NexaFormSectionPrimitive(",
        "NexaButtonPrimitive(",
        "NexaFormRowPrimitive(",
        "NexaSwitchPrimitive(",
        "NexaTextInputPrimitive(",
        "NexaSliderPrimitive(",
        "NexaProgressBarPrimitive(progress =",
        "NexaProgressRingPrimitive(",
        "NexaDividerPrimitive(color =",
        "NexaSegmentedControlPrimitive(items =",
        "NexaPickerPrimitive(items =",
        "NexaContentUnavailablePrimitive(title =",
        "NexaIconContent(icon =",
        "NexaLinearGradientPrimitive(startColor =",
        "NexaAccessibilityPrimitive(",
        "NexaLinkPrimitive(onClick =",
    ] {
        assert!(
            kotlin.contains(primitive),
            "Android AOT omitted {primitive}"
        );
    }
    for primitive in [
        "NexaFormPrimitive",
        "NexaFormSectionPrimitive(",
        "NexaFormRowPrimitive(",
        "NexaSwitchPrimitive(",
        "NexaSliderPrimitive(",
        "NexaProgressBarPrimitive(",
        "NexaProgressRingPrimitive(",
        "NexaDividerPrimitive(",
        "NexaSegmentedControlPrimitive(",
        "NexaPickerPrimitive(",
        "NexaContentUnavailablePrimitive(",
        "NexaIconContent(",
        "NexaLinearGradientPrimitive(",
    ] {
        assert!(
            kotlin_runtime.contains(primitive),
            "Android DevRuntime omitted {primitive}"
        );
    }
    assert!(kotlin_runtime.contains("NexaColumnPrimitive("));
    assert!(kotlin_runtime.contains("NexaTextPrimitive("));
    assert!(kotlin_runtime.contains("NexaTextInputPrimitive("));
    assert!(kotlin.contains("NexaFormDividerPrimitive()"));
    assert!(kotlin_runtime.contains("NexaFormDividerPrimitive()"));
    for expression in [
        "let style = fields[NexaDevKeys.style] as? [String: Any] ?? [:]",
        "tint: color(\"tint\")",
        "trackColor: color(\"track_color\")",
        "thickness: nexaDevNumberExpression(style[\"thickness\"], store: store, locals: locals, scope: scope)",
        "cornerRadius: nexaDevNumberExpression(style[\"corner_radius\"], store: store, locals: locals, scope: scope)",
    ] {
        assert!(
            swift_runtime.contains(expression),
            "iOS DevRuntime omitted ProgressBar style mapping {expression}"
        );
    }
    for expression in [
        "tint: color(\"tint\")",
        "trackColor: color(\"track_color\")",
        "size: nexaDevNumberExpression(style[\"size\"], store: store, locals: locals, scope: scope)",
        "thickness: nexaDevNumberExpression(style[\"thickness\"], store: store, locals: locals, scope: scope)",
    ] {
        assert!(
            swift_runtime.contains(expression),
            "iOS DevRuntime omitted ProgressRing style mapping {expression}"
        );
    }
    assert!(swift_runtime.contains(
        "nexaDevDoubleProperty(fields[\"progress\"], store: store, locals: locals, scope: scope)"
    ));
    for expression in [
        "val style = fields.optJSONObject(NexaDevKeys.STYLE)",
        "tint = color(\"tint\")",
        "trackColor = color(\"track_color\")",
        "thickness = dimension(\"thickness\")",
        "cornerRadius = dimension(\"corner_radius\")",
        "nexaDevBoolProperty(style?.opt(\"android_wave\"), store, locals, scope)",
        "androidWave = androidWave",
    ] {
        assert!(
            kotlin_runtime.contains(expression),
            "Android DevRuntime omitted ProgressBar style mapping {expression}"
        );
    }
    for expression in [
        "tint = color(\"tint\")",
        "trackColor = color(\"track_color\")",
        "size = dimension(\"size\")",
        "thickness = dimension(\"thickness\")",
        "androidWave = androidWave",
    ] {
        assert!(
            kotlin_runtime.contains(expression),
            "Android DevRuntime omitted ProgressRing style mapping {expression}"
        );
    }
    assert!(kotlin_runtime.contains("progress = progress,"));
    assert!(kotlin_runtime.contains(
        "nexaDevNumberExpression(fields.opt(\"progress\"), store, locals, scope)\n            val style = fields.optJSONObject(NexaDevKeys.STYLE)"
    ));
    assert!(kotlin.contains("androidWave = true"));
    assert!(kotlin.contains("androidx.compose.material3.LinearWavyProgressIndicator("));
    assert!(kotlin.contains("androidx.compose.material3.CircularWavyProgressIndicator("));
    assert!(kotlin_dev.contains("androidx.compose.material3.LinearWavyProgressIndicator("));
    assert!(kotlin_dev.contains("androidx.compose.material3.CircularWavyProgressIndicator("));
    assert!(kotlin_dev.contains("if (androidWave) {"));
    assert!(!swift_runtime.contains("androidWave"));
}

#[test]
fn aot_prunes_unreachable_shared_components_while_dev_hosts_preload_them() {
    let module = empty_module(Vec::new());
    let swift_release = SwiftBackend.generate(&module);
    let swift_dev = SwiftBackend.generate_for_dev(&module);
    let (kotlin_release, _) = KotlinBackend.generate_with_project_features(&module);
    let (kotlin_dev, _) = KotlinBackend.generate_for_dev_with_project_features(&module);
    let (root, _) = fixture();
    let swift_runtime = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    // DevRuntime preloads the full primitive catalog for hot-reloaded modules.
    // AOT release output emits only helpers reachable from the app's callsites.
    let swift_pruned_bytes = swift_dev.len().saturating_sub(swift_release.len());
    let kotlin_pruned_bytes = kotlin_dev.len().saturating_sub(kotlin_release.len());
    assert!(
        swift_pruned_bytes >= 10_000,
        "iOS AOT should omit unused primitive source (saved {swift_pruned_bytes} bytes)"
    );
    assert!(
        kotlin_pruned_bytes >= 10_000,
        "Android AOT should omit unused primitive source (saved {kotlin_pruned_bytes} bytes)"
    );
    assert!(
        kotlin_dev.contains("decorFitsSystemWindows = false"),
        "Android DevRuntime date picker must use edge-to-edge dialog insets"
    );
    assert!(kotlin_dev.contains("fun NexaDatePickerCompactTrigger("));
    assert!(kotlin_dev.contains("Color(0xFF767680).copy(alpha = 0.12f).compositeOver(surface)"));
    assert!(kotlin_dev.contains(".height(34.dp)"));
    assert!(kotlin_dev.contains("MaterialTheme.typography.bodyLarge"));
    assert!(kotlin_dev.contains("m3c_time_picker_hour)"));
    assert!(kotlin_dev.contains("heightIn(max = 440.dp)"));
    assert!(kotlin_dev.contains("dateStyle = java.text.DateFormat.SHORT"));
    assert!(swift_dev.contains(".datePickerStyle(.automatic)"));
    assert!(swift_dev.contains(".datePickerStyle(.compact)"));
    assert!(swift_dev.contains("alignment: .leading"));
    let catalog = [
        (
            "struct NexaColumnPrimitive<Content: View>",
            "internal fun NexaColumnPrimitive(",
            "NexaColumnPrimitive(",
        ),
        (
            "struct NexaRowPrimitive<Content: View>",
            "internal fun NexaRowPrimitive(",
            "NexaRowPrimitive(",
        ),
        (
            "struct NexaStackPrimitive<Content: View>",
            "internal fun NexaStackPrimitive(",
            "NexaStackPrimitive(",
        ),
        (
            "struct NexaFormPrimitive<Content: View>",
            "internal fun NexaFormPrimitive(",
            "NexaFormPrimitive",
        ),
        (
            "struct NexaFormSectionPrimitive<Content: View, Header: View, Footer: View>",
            "internal fun NexaFormSectionPrimitive(",
            "NexaFormSectionPrimitive(",
        ),
        (
            "struct NexaFormRowPrimitive<Content: View>",
            "internal fun NexaFormRowPrimitive(",
            "NexaFormRowPrimitive(",
        ),
        (
            "struct NexaAccessibilityPrimitive<Content: View>",
            "internal fun NexaAccessibilityPrimitive(",
            "NexaAccessibilityPrimitive(",
        ),
        (
            "struct NexaLinkPrimitive<Content: View>",
            "internal fun NexaLinkPrimitive(",
            "NexaLinkPrimitive(",
        ),
        (
            "struct NexaTextPrimitive: View",
            "internal fun NexaTextPrimitive(",
            "NexaTextPrimitive(",
        ),
        (
            "struct NexaButtonPrimitive<Label: View>",
            "internal fun NexaButtonPrimitive(",
            "NexaButtonPrimitive(",
        ),
        (
            "struct NexaTextInputPrimitive: View",
            "internal fun NexaTextInputPrimitive(",
            "NexaTextInputPrimitive(",
        ),
        (
            "struct NexaSwitchPrimitive: View",
            "internal fun NexaSwitchPrimitive(",
            "NexaSwitchPrimitive(",
        ),
        (
            "struct NexaSliderPrimitive: View",
            "internal fun NexaSliderPrimitive(",
            "NexaSliderPrimitive(",
        ),
        (
            "struct NexaProgressBarPrimitive: View",
            "internal fun NexaProgressBarPrimitive(",
            "NexaProgressBarPrimitive(",
        ),
        (
            "struct NexaProgressRingPrimitive: View",
            "internal fun NexaProgressRingPrimitive(",
            "NexaProgressRingPrimitive(",
        ),
        (
            "struct NexaDividerPrimitive: View",
            "internal fun NexaDividerPrimitive(",
            "NexaDividerPrimitive(",
        ),
        (
            "struct NexaSegmentedControlPrimitive: View",
            "internal fun NexaSegmentedControlPrimitive(",
            "NexaSegmentedControlPrimitive(",
        ),
        (
            "struct NexaContentUnavailablePrimitive: View",
            "internal fun NexaContentUnavailablePrimitive(",
            "NexaContentUnavailablePrimitive(",
        ),
        (
            "struct NexaLinearGradientPrimitive: View",
            "internal fun NexaLinearGradientPrimitive(",
            "NexaLinearGradientPrimitive(",
        ),
        (
            "struct NexaPickerPrimitive<LabelContent: View>",
            "internal fun NexaPickerPrimitive(",
            "NexaPickerPrimitive(",
        ),
        (
            "struct NexaDatePickerPrimitive: View",
            "internal fun NexaDatePickerPrimitive(",
            "NexaDatePickerPrimitive(",
        ),
        (
            "struct NexaBottomSheetPrimitive<Content: View>",
            "internal fun NexaBottomSheetPrimitive(",
            "NexaBottomSheetPrimitive(",
        ),
        (
            "struct NexaAlertDialogPrimitive<Actions: View>",
            "internal fun NexaAlertDialogPrimitive(",
            "NexaAlertDialogPrimitive(",
        ),
        (
            "struct NexaConfirmationDialogPrimitive<Actions: View>",
            "internal fun NexaConfirmationDialogPrimitive(",
            "NexaConfirmationDialogPrimitive(",
        ),
        (
            "struct NexaNavigationSplitViewPrimitive<Sidebar: View, Detail: View>",
            "internal fun NexaNavigationSplitViewPrimitive(",
            "NexaNavigationSplitViewPrimitive(",
        ),
    ];
    assert!(swift_dev.contains("struct NexaAssetImagePrimitive"));
    assert!(swift_dev.contains("struct NexaRemoteImagePrimitive"));
    assert!(kotlin_dev.contains("internal fun NexaAssetImagePrimitive("));
    assert!(kotlin_dev.contains("internal fun NexaRemoteImagePrimitive("));
    assert!(swift_runtime.contains("NexaAssetImagePrimitive("));
    assert!(swift_runtime.contains("NexaRemoteImagePrimitive("));
    assert!(kotlin_runtime.contains("NexaAssetImagePrimitive("));
    assert!(kotlin_runtime.contains("NexaRemoteImagePrimitive("));

    for (swift_declaration, kotlin_declaration, call) in catalog {
        assert!(
            swift_dev.contains(swift_declaration),
            "iOS DevRuntime host omitted {swift_declaration}"
        );
        assert!(
            kotlin_dev.contains(kotlin_declaration),
            "Android DevRuntime host omitted {kotlin_declaration}"
        );
        assert!(
            swift_runtime.contains(call),
            "iOS DevRuntime does not dispatch through {call}"
        );
        assert!(
            kotlin_runtime.contains(call),
            "Android DevRuntime does not dispatch through {call}"
        );
    }
    assert!(swift_dev.contains("struct NexaIconView: View"));
    assert!(kotlin_dev.contains("internal fun NexaIconContent("));
    assert!(swift_runtime.contains("NexaIconView(icon:"));
    assert!(kotlin_runtime.contains("NexaIconContent("));

    assert!(swift_release.contains("struct NexaColumnPrimitive<Content: View>"));
    assert!(kotlin_release.contains("internal fun NexaColumnPrimitive("));
    assert!(!kotlin_release.contains("internal fun NexaFormDividerPrimitive()"));
    assert!(kotlin_dev.contains("internal fun NexaFormDividerPrimitive()"));
    assert!(kotlin_runtime.contains("NexaFormDividerPrimitive()"));
    assert!(!swift_release.contains("struct NexaAppBottomBarPrimitive: ViewModifier"));
    assert!(swift_dev.contains("struct NexaAppBottomBarPrimitive: ViewModifier"));
    assert!(swift_runtime.contains("NexaAppBottomBarPrimitive("));

    // Dev hosts may add a tab bar in a hot-reloaded module even when the
    // starting app is empty. Release apps include this primitive only when
    // their optimized IR actually uses AppBottomBar.
    assert!(!kotlin_release.contains("internal fun NexaAppBottomBarPrimitive("));
    assert!(kotlin_dev.contains("internal fun NexaAppBottomBarPrimitive("));
    assert!(kotlin_runtime.contains("NexaAppBottomBarPrimitive("));

    for (declaration, call) in [
        (
            "internal fun NexaBottomSheetPrimitive(",
            "NexaBottomSheetPrimitive(",
        ),
        (
            "internal fun NexaAlertDialogPrimitive(",
            "NexaAlertDialogPrimitive(",
        ),
        (
            "internal fun NexaConfirmationDialogPrimitive(",
            "NexaConfirmationDialogPrimitive(",
        ),
        (
            "internal fun NexaDialogActionDividerPrimitive()",
            "NexaDialogActionDividerPrimitive()",
        ),
    ] {
        assert!(
            !kotlin_release.contains(declaration),
            "Android AOT host emitted unreachable {declaration}"
        );
        assert!(
            kotlin_dev.contains(declaration),
            "Android DevRuntime host omitted {declaration}"
        );
        assert!(
            kotlin_runtime.contains(call),
            "Android DevRuntime does not dispatch through {call}"
        );
    }
}

fn section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let start = shared_semantic_marker(source, start);
    let end = shared_semantic_marker(source, end);
    source
        .split_once(&start)
        .unwrap_or_else(|| panic!("runtime section `{start}` was not found"))
        .1
        .split_once(&end)
        .unwrap_or_else(|| panic!("runtime section `{end}` was not found"))
        .0
}

fn shared_semantic_marker(source: &str, marker: &str) -> String {
    type KindNames = (&'static str, &'static str, &'static str);

    if source.contains(marker) {
        return marker.to_owned();
    }
    let swift = source.contains("import SwiftUI")
        || source.contains("import Foundation")
        || source.contains("NexaDevNodeKind.layout")
        || source.contains("NexaDevExprKind.member")
        || source.contains("NexaDevActionKind.let");
    let node_renderer =
        source.contains("private func renderNode(") || source.contains("internal fun NexaDevNode(");
    let layouts = nexa_ir::ui_semantics::LayoutKind::ALL
        .iter()
        .map(|kind| (kind.wire_name(), kind.swift_name(), kind.kotlin_name()))
        .collect::<Vec<_>>();
    let nodes = nexa_ir::ui_semantics::NodeKind::ALL
        .iter()
        .map(|kind| (kind.wire_name(), kind.swift_name(), kind.kotlin_name()))
        .collect::<Vec<_>>();
    let expressions = nexa_ir::ui_semantics::ExprKind::ALL
        .iter()
        .map(|kind| (kind.wire_name(), kind.swift_name(), kind.kotlin_name()))
        .collect::<Vec<_>>();
    let actions = nexa_ir::ui_semantics::ActionKind::ALL
        .iter()
        .map(|kind| (kind.wire_name(), kind.swift_name(), kind.kotlin_name()))
        .collect::<Vec<_>>();
    let mutations = nexa_ir::ui_semantics::CollectionMutationKind::ALL
        .iter()
        .map(|kind| (kind.wire_name(), kind.swift_name(), kind.kotlin_name()))
        .collect::<Vec<_>>();
    let groups: Vec<(&str, Vec<KindNames>)> = if node_renderer {
        vec![
            ("NexaDevLayoutKind", layouts),
            ("NexaDevNodeKind", nodes),
            ("NexaDevExprKind", expressions),
            ("NexaDevActionKind", actions),
            ("NexaDevCollectionMutationKind", mutations),
        ]
    } else if source.contains("NexaDevActionKind") {
        vec![
            ("NexaDevActionKind", actions),
            ("NexaDevExprKind", expressions),
            ("NexaDevCollectionMutationKind", mutations),
            ("NexaDevLayoutKind", layouts),
            ("NexaDevNodeKind", nodes),
        ]
    } else {
        vec![
            ("NexaDevExprKind", expressions),
            ("NexaDevCollectionMutationKind", mutations),
            ("NexaDevActionKind", actions),
            ("NexaDevLayoutKind", layouts),
            ("NexaDevNodeKind", nodes),
        ]
    };
    let mut resolved = marker.to_owned();
    for (prefix, group) in &groups {
        for (wire, swift_name, kotlin_name) in group {
            let quoted = format!("\"{wire}\"");
            if resolved.contains(&quoted) {
                let name = if swift { swift_name } else { kotlin_name };
                let constant = format!("{prefix}.{name}");
                resolved = resolved.replace(&quoted, &constant);
            }
        }
    }
    if node_renderer && !source.contains(&resolved) {
        let typed = if swift {
            resolved.replace("case NexaDevNodeKind.", "case .")
        } else {
            resolved.replace("NexaDevNodeKind.", "NexaDevNodeTag.")
        };
        if source.contains(&typed) {
            return typed;
        }
    }
    resolved
}

#[test]
fn inventory_tracks_every_public_ir_node_and_interpreter_variant() {
    let (root, fixture) = fixture();
    let source_path = root.join(fixture["source"].as_str().expect("source path"));
    let source = fs::read_to_string(source_path).expect("read typed IR declarations");
    let inventory = fixture["ir_variants"]
        .as_object()
        .expect("IR inventory object");
    let require_coverage = std::env::var_os("NEXA_REQUIRE_HOT_RELOAD_COVERAGE").is_some();

    let inventoried_enums = inventory.keys().cloned().collect::<BTreeSet<_>>();
    assert_eq!(inventoried_enums, public_enums(&source));

    for (enum_name, entries) in inventory {
        let expected = variants(&source, enum_name);
        let entries = entries
            .as_array()
            .unwrap_or_else(|| panic!("invalid {enum_name} coverage entries"));
        let actual = entries
            .iter()
            .map(|entry| {
                for platform in ["ios", "android"] {
                    let status = entry[platform].as_str();
                    assert!(
                        matches!(
                            status,
                            Some("pending" | "covered" | "partial" | "native_rebuild" | "aot_only")
                        ),
                        "{enum_name}::{} needs an explicit {platform} coverage status",
                        entry["name"]
                    );
                    let name = entry["name"].as_str().expect("variant name");
                    if let Some(boundary) = dev_boundary(enum_name, name) {
                        assert_eq!(
                            status,
                            Some(boundary),
                            "{enum_name}::{name} has the wrong Dev boundary for {platform}"
                        );
                    } else if status == Some("native_rebuild") || status == Some("aot_only") {
                        panic!(
                            "{enum_name}::{name} has an undocumented Dev boundary for {platform}"
                        );
                    }
                    if require_coverage {
                        assert_ne!(
                            status,
                            Some("pending"),
                            "{enum_name}::{} has no {platform} coverage evidence",
                            entry["name"]
                        );
                    }
                }
                entry["name"].as_str().expect("variant name").to_owned()
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected, "{enum_name} coverage inventory is stale");
    }
}

#[test]
fn shared_element_image_fields_have_dev_renderers_on_both_platforms() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS dev renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android dev renderer");
    let kotlin_root = fs::read_to_string(root.join("../../runtime/android/NexaDevRuntime.kt"))
        .expect("read Android dev root");

    assert!(swift.contains("rendered.nexaSharedZoomAnchor(key: key)"));
    assert!(!swift.contains("matchedGeometryEffect"));
    assert!(kotlin.contains("fields.opt(\"shared_element\")"));
    assert!(kotlin.contains("nexaSharedElementModifier("));
    assert!(kotlin_root.contains("NexaSharedTransitionContent {"));
}

#[test]
fn ios_dev_shared_zoom_prefers_the_unique_container_source() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevNavigation.swift"))
        .expect("read iOS dev navigation runtime");
    assert!(swift.contains("expression[NexaDevExprKind.literalString]"));
    assert!(swift.contains("if multipleContainers { return nil }"));
    assert!(swift.contains("if let container { return container }"));
    assert!(swift.contains("return multipleElements ? nil : element"));
}

#[test]
fn dev_runtime_roots_preserve_aot_layout_background_and_binding_updates() {
    let (root, _) = fixture();
    let swift_root = fs::read_to_string(root.join("../../runtime/ios/NexaDevRuntime.swift"))
        .expect("read iOS dev root");
    let swift_renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS dev renderer");
    let swift_state = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state store");
    let kotlin_root = fs::read_to_string(root.join("../../runtime/android/NexaDevRuntime.kt"))
        .expect("read Android dev root");

    assert!(swift_root.contains("if let module = runtime.module {"));
    assert!(swift_root.contains(".overlay(alignment: .topTrailing)"));
    assert!(swift_root.contains("NexaEdgeToEdgeRoot(edgeToEdge: !rootOwnsNavigationSafeArea)"));
    assert!(
        swift_root.contains(".background(Color(uiColor: .systemBackground).ignoresSafeArea())")
    );
    assert!(swift_renderer.contains("NexaSafeAreaInsetPrimitive("));
    assert!(swift_state.contains("func setValue(_ name: String, value: Any, scope: String)"));
    assert!(swift_state.contains("current.isEqual(next)"));
    assert!(swift_state.contains("invalidateReaders(of: storageKey, sourceScope: scope)"));
    assert!(kotlin_root.contains("Surface(Modifier.fillMaxSize().drawWithContent {"));
    assert!(kotlin_root.contains("modifier = Modifier.fillMaxSize(),"));
    assert!(
        !kotlin_root
            .contains("windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top))")
    );
}

#[test]
fn hot_reload_dispatch_types_are_generated_for_both_native_hosts() {
    let swift = nexa_dev_protocol::render_runtime_schema(include_str!(
        "../../../runtime/ios/NexaDevSchema.swift"
    ));
    let kotlin = nexa_dev_protocol::render_runtime_schema(include_str!(
        "../../../runtime/android/NexaDevSchema.kt"
    ));
    let assert_catalog = |swift_enum: &str, kotlin_enum: &str, kinds: Vec<(&str, &str, &str)>| {
        assert!(swift.contains(&format!("enum {swift_enum}: String {{")));
        assert!(kotlin.contains(&format!(
            "enum class {kotlin_enum}(val wireName: String) {{"
        )));
        for (wire, swift_name, kotlin_name) in kinds {
            assert!(swift.contains(&format!("case {swift_name} = \"{wire}\"")));
            assert!(kotlin.contains(&format!("{kotlin_name}(\"{wire}\")")));
        }
    };
    assert_catalog(
        "NexaDevExprDispatchKind",
        "NexaDevExprDispatchKind",
        nexa_ir::ui_semantics::ExprKind::ALL
            .iter()
            .map(|kind| (kind.wire_name(), kind.swift_name(), kind.kotlin_name()))
            .collect(),
    );
    assert_catalog(
        "NexaDevActionDispatchKind",
        "NexaDevActionDispatchKind",
        nexa_ir::ui_semantics::ActionKind::ALL
            .iter()
            .map(|kind| (kind.wire_name(), kind.swift_name(), kind.kotlin_name()))
            .collect(),
    );
    assert_catalog(
        "NexaDevCollectionMutationDispatchKind",
        "NexaDevCollectionMutationDispatchKind",
        nexa_ir::ui_semantics::CollectionMutationKind::ALL
            .iter()
            .map(|kind| (kind.wire_name(), kind.swift_name(), kind.kotlin_name()))
            .collect(),
    );
}

#[test]
fn system_icons_and_gradient_directions_have_both_native_renderers() {
    let (root, fixture) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS dev renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android dev renderer");
    let swift_icons = section(
        &swift,
        "private func nexaDevIconSpec(",
        "private func nexaDevIconLayers(",
    );
    let kotlin_icons = section(
        &kotlin,
        "private fun nexaDevIconSpec(",
        "internal data class NexaDevContentSlot",
    );
    let swift_font_icons = section(
        &swift,
        "private func renderFontIcon(",
        "private func renderLinearGradient(",
    );
    let kotlin_font_icons = section(&kotlin, "\"FontIcon\" -> {", "\"LinearGradient\" -> {");
    assert!(
        swift_icons.contains("system[\"shared\"]"),
        "iOS dev renderer has no shared system icon mapping"
    );
    assert!(
        kotlin_icons.contains("system.has(\"shared\")"),
        "Android dev renderer has no shared system icon mapping"
    );
    assert!(swift_font_icons.contains(
        "nexaDevDoubleProperty(fields[\"size\"], store: store, locals: locals, scope: scope)"
    ));
    assert!(swift_font_icons.contains("NexaFontIconPrimitive("));
    assert!(
        kotlin_font_icons
            .contains("nexaDevDoubleProperty(fields.opt(\"size\"), store, locals, scope)")
    );
    assert!(kotlin_font_icons.contains("NexaFontIconPrimitive("));

    let swift_gradients = section(
        &swift,
        "private func renderLinearGradient(_ fields: [String: Any]) -> some View {",
        "private func renderSwitch(_ fields: [String: Any]) -> some View {",
    );
    let kotlin_gradients = section(&kotlin, "\"LinearGradient\" -> {", "\"Button\" ->");
    for entry in fixture["ir_variants"]["GradientDirection"]
        .as_array()
        .expect("GradientDirection inventory")
    {
        let name = entry["name"].as_str().expect("gradient direction variant");
        assert!(
            swift_gradients.contains(&format!("\"{name}\"")),
            "iOS dev renderer has no GradientDirection::{name} handling"
        );
        assert!(
            kotlin_gradients.contains(&format!("\"{name}\"")),
            "Android dev renderer has no GradientDirection::{name} handling"
        );
    }
}

#[test]
fn semantic_text_font_roles_match_native_metrics_in_both_dev_runtimes() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS dev renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android dev renderer");
    let swift_text = section(
        &swift,
        "private static func nexaDevFastListTypedTextStyle(",
        "/// Concrete FastList row boundary",
    );
    let swift_fastlist_text = section(
        &swift,
        "private func renderText(",
        "private func renderButton(",
    );
    let kotlin_text = section(&kotlin, "\"Text\" -> {", "\"Spacer\" ->");

    for (role, swift_style, kotlin_size, kotlin_weight) in [
        ("LargeTitle", ".largeTitle", 34, "Normal"),
        ("Title", ".title", 28, "Normal"),
        ("Title2", ".title2", 22, "Normal"),
        ("Title3", ".title3", 20, "Normal"),
        ("Headline", ".headline", 17, "SemiBold"),
        ("Subheadline", ".subheadline", 15, "Normal"),
        ("Body", ".body", 17, "Normal"),
        ("Callout", ".callout", 16, "Normal"),
        ("Footnote", ".footnote", 13, "Normal"),
        ("Caption", ".caption", 12, "Normal"),
        ("Caption2", ".caption2", 11, "Normal"),
    ] {
        assert!(
            swift_text.contains(&format!("case \"{role}\": {swift_style}")),
            "iOS DevRuntime has no {role} text style mapping"
        );
        assert!(
            kotlin_text.contains(&format!(
                "\"{role}\" -> {kotlin_size}.sp to FontWeight.{kotlin_weight}"
            )),
            "Android DevRuntime has no matching {role} font metrics"
        );
    }
    assert!(swift_text.contains("style[\"font_size\"]"));
    assert!(swift_fastlist_text.contains("NexaTextPrimitive("));
    assert!(kotlin_text.contains("NexaTextPrimitive("));
    assert!(kotlin_text.contains("fontSize * nexaDevDefaultLineHeightMultiplier"));
}

#[test]
fn ios_dev_scaled_text_preserves_intrinsic_width_before_transform() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let node_renderer = swift
        .find("private func renderNode(")
        .expect("find iOS DevRuntime node renderer");
    let text = section(&swift[node_renderer..], "case .text:", "case .spacer:");
    let intrinsic_width = text
        .find("NexaDevTextFixedSizeStepModifier(enabled: scaleXValue != nil)")
        .expect("scaled iOS DevRuntime Text keeps its ideal width");
    let scale = text
        .find("NexaDevEffectsModifier(style: style, store: store, locals: locals, scope: scope)")
        .expect("iOS DevRuntime applies the visual scale");

    assert!(intrinsic_width < scale, "{text}");
    assert!(swift.contains(
        "if enabled { content.fixedSize(horizontal: true, vertical: false) } else { content }"
    ));
    assert!(swift.contains("NexaDevScaleStepModifier(scaleX: scaleX, scaleY: scaleY)"));
    assert!(swift.contains("content.scaleEffect(x: scaleX ?? 1, y: scaleY)"));
}

#[test]
fn ios_dev_spacer_has_no_implicit_minimum_gap() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS dev renderer");
    let spacer = section(
        &swift,
        "let widthDimension = nexaDevDimension(fields[\"width\"], store: store, locals: locals, scope: scope)",
        "case .divider:",
    );
    assert!(spacer.contains("Spacer(minLength: 0).layoutPriority(-1)"));
    assert!(spacer.contains("Color.clear.frame(width: width, height: height)"));
    assert!(!spacer.contains("AnyView"));
}

#[test]
fn calendar_day_arithmetic_has_native_and_dev_runtime_mappings() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state evaluator");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state evaluator");
    assert!(swift.contains("case \"AddCalendarDays\":"));
    assert!(swift.contains("nexaDevAddCalendarDays(timestamp.int64Value, days.int32Value)"));
    assert!(kotlin.contains("\"AddCalendarDays\" ->"));
    assert!(kotlin.contains("nexaDevAddCalendarDays(timestamp, days)"));
}

#[test]
fn localized_date_time_formatting_has_both_dev_runtime_mappings() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state evaluator");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state evaluator");

    for method in [
        "LocalizedDate",
        "LocalizedLongDate",
        "LocalizedTime",
        "LocalizedDateTime",
    ] {
        assert!(
            swift.contains(&format!("case \"{method}\":")),
            "iOS DevRuntime has no {method} dispatch"
        );
        assert!(
            kotlin.contains(&format!("\"{method}\" ->")),
            "Android DevRuntime has no {method} dispatch"
        );
    }
    assert!(swift.contains("DateFormatter.localizedString(from: date"));
    assert!(swift.contains("private func nexaDevLocalizedLongDate("));
    assert!(kotlin.contains("private fun nexaDevLocalizedLongDate("));
    assert!(kotlin.contains("java.text.DateFormat.getDateTimeInstance("));
}

#[test]
fn localized_float_interpolation_matches_native_precision_and_locale_in_dev_runtimes() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state evaluator");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state evaluator");

    assert!(
        swift.contains("String(format: \"%f\", locale: Locale.current, arguments: [formatted])")
    );
    assert!(
        swift
            .contains("return typeName == \"Float32\" || typeName == \"Float64\" ? typeName : nil")
    );
    assert!(swift.contains("localizedInterpolationText($0, locals: locals, scope: scope)"));
    assert!(kotlin.contains(
        "String.format(Locale.getDefault(), \"%f\", (value as? Number)?.toFloat() ?: 0f)"
    ));
    assert!(kotlin.contains(
        "String.format(Locale.getDefault(), \"%f\", (value as? Number)?.toDouble() ?: 0.0)"
    ));
    assert!(kotlin.contains("?.takeIf { it == \"Float32\" || it == \"Float64\" }"));
    assert!(kotlin.contains("localizedInterpolationText(source, locals, scope)"));
}

#[test]
fn module_initializers_resolve_prior_values_during_install_and_hot_restart() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state evaluator");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state evaluator");

    assert!(swift.contains("evaluate(initial, locals: initialLocals, scope: scope)"));
    assert!(swift.contains("evaluate(initial, locals: initialLocals, scope: \"app\")"));
    assert!(kotlin.contains("evaluate(declaration.get(\"initial\"), initialLocals, scope)"));
    assert!(kotlin.contains("evaluate(state.get(\"initial\"), initialLocals, \"app\")"));
}

#[test]
fn dev_runtime_state_migration_tracks_nested_enum_and_component_shapes() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state");

    for (runtime, source, markers) in [
        (
            "iOS",
            swift.as_str(),
            vec![
                "stateShapeSignature(_ type: Any?, enumCases: [String: [String]])",
                "for child in object.values { collectEnumTypes(in: child) }",
                "typeSignatures[identity] == signature",
                "values where identity.hasPrefix(\"component/\")",
                "nextTypes[identity] = signature",
            ],
        ),
        (
            "Android",
            kotlin.as_str(),
            vec![
                "private fun stateShapeSignature(type: Any?, enumCases: Map<String, List<String>>): String",
                "collectEnumTypes(value.opt(keys.next()))",
                "previousType == typeSignature",
                "identity.startsWith(\"component/\")",
                "nextTypes[identity] = signature",
            ],
        ),
    ] {
        for marker in markers {
            assert!(
                source.contains(marker),
                "{runtime} state migration missing {marker}"
            );
        }
    }
}

#[test]
fn async_member_access_handles_tuple_positions_and_collection_size() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS state evaluator");
    let swift_async = swift
        .split_once("func evaluateAsync(")
        .expect("iOS async evaluator")
        .1;
    let swift_member = section(swift_async, "case \"Member\":", "case \"Array\", \"Set\":");
    for marker in [
        "case \"first\": 0",
        "case \"second\": 1",
        "case \"third\": 2",
        "name == \"trimmed\"",
        "name == \"count\"",
        "name == \"isEmpty\"",
    ] {
        assert!(
            swift_member.contains(marker),
            "iOS async Member evaluator is missing {marker}"
        );
    }

    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android state evaluator");
    let kotlin_async = kotlin
        .split_once("suspend fun evaluateAsync(")
        .expect("Android async evaluator")
        .1;
    let kotlin_member = section(kotlin_async, "\"Member\" -> {", "\"Array\", \"Set\" -> {");
    for marker in [
        "\"first\" -> base.getOrNull(0)",
        "\"second\" -> base.getOrNull(1)",
        "\"third\" -> base.getOrNull(2)",
        "\"trimmed\" -> (base as? String)?.trim()",
        "\"count\" ->",
        "\"isEmpty\" ->",
    ] {
        assert!(
            kotlin_member.contains(marker),
            "Android async Member evaluator is missing {marker}"
        );
    }
}

#[test]
fn typed_plugin_failures_reach_sync_and_async_catch_arms() {
    let (root, _) = fixture();
    let swift_actions = fs::read_to_string(root.join("../../runtime/ios/NexaDevActions.swift"))
        .expect("read iOS action evaluator");
    let kotlin_actions = fs::read_to_string(root.join("../../runtime/android/NexaDevActions.kt"))
        .expect("read Android action evaluator");
    let swift_native = fs::read_to_string(root.join("../../runtime/ios/NexaDevNativeApis.swift"))
        .expect("read iOS native adapters");
    let kotlin_native = fs::read_to_string(root.join("../../runtime/android/NexaDevNativeApis.kt"))
        .expect("read Android native adapters");

    for (platform, source) in [
        ("iOS", swift_actions.as_str()),
        ("Android", kotlin_actions.as_str()),
    ] {
        for marker in [
            "performPluginFailureCatch(",
            "performPluginFailureCatchAsync(",
            "failure.namespace",
            "failure.errorType",
            "failure.variant",
            "failure.payload[property]",
        ] {
            assert!(
                source.contains(marker),
                "{platform} DevRuntime typed error routing is missing {marker}"
            );
        }
    }
    assert!(swift_native.contains("pendingPluginFailure = failure"));
    assert!(kotlin_native.contains("pendingPluginFailure = failure"));
}

#[test]
fn generic_plugin_result_values_have_both_runtime_codecs() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevValueCodec.swift"))
        .expect("read iOS generic value codec");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevValueCodec.kt"))
        .expect("read Android generic value codec");

    assert!(swift.contains("case \"Result\":"));
    assert!(swift.contains("writer.writeBool(true)"));
    assert!(swift.contains("return [\"Ok\": success]"));
    assert!(swift.contains("return [\"Err\": failure]"));
    assert!(kotlin.contains("\"Result\" -> {"));
    assert!(kotlin.contains("writer.writeBool(true)"));
    assert!(kotlin.contains("mapOf(\"Ok\" to success)"));
    assert!(kotlin.contains("mapOf(\"Err\" to failure)"));
}

#[test]
fn optional_generic_plugin_arguments_have_both_runtime_writers() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevValueCodec.swift"))
        .expect("read iOS generic value codec");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevValueCodec.kt"))
        .expect("read Android generic value codec");

    assert!(swift.contains("if kind == \"Optional\""));
    assert!(swift.contains("writer.writeBool(false)"));
    assert!(swift.contains("static func box(_ raw: Any?) -> NexaDevHashableValue?"));
    assert!(kotlin.contains("if (kind == \"Optional\")"));
    assert!(kotlin.contains("writer.writeBool(present)"));
    assert!(kotlin.contains("raw != JSONObject.NULL"));
}

#[test]
fn async_expression_evaluator_recurses_through_nested_values() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS state evaluator");
    let swift_async = swift
        .split_once("func evaluateAsync(")
        .expect("iOS async evaluator")
        .1;
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android state evaluator");
    let kotlin_async = kotlin
        .split_once("suspend fun evaluateAsync(")
        .expect("Android async evaluator")
        .1;

    for (platform, source, markers) in [
        (
            "iOS",
            swift_async,
            [
                "case \"ResultOk\", \"ResultErr\":",
                "try await evaluateAsync(fields[key]",
                "case \"Array\", \"Set\":",
                "case \"Map\":",
                "case \"Conditional\":",
                "if op == \"And\"",
            ],
        ),
        (
            "Android",
            kotlin_async,
            [
                "\"ResultOk\", \"ResultErr\" ->",
                "evaluateAsync(fields.opt(key)",
                "\"Array\", \"Set\" ->",
                "\"Map\" ->",
                "\"Conditional\" ->",
                "if (op == \"And\"",
            ],
        ),
    ] {
        for marker in markers {
            let marker = shared_semantic_marker(source, marker);
            assert!(
                source.contains(&marker),
                "{platform} async expression evaluator is missing {marker}"
            );
        }
    }
}

#[test]
fn async_expression_coverage_requires_log_only_semantic_device_evidence() {
    let (root, fixture) = fixture();
    let feature = &fixture["runtime_features"]["async_expression_evaluation"];
    let script =
        fs::read_to_string(root.join("../../scripts/test-dev-runtime-plugin-hot-reload.sh"))
            .expect("read log-only DevRuntime probe");
    let app = fs::read_to_string(root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.nx"))
        .expect("read initial probe app");
    let template = fs::read_to_string(
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.after.template"),
    )
    .expect("read hot-reload probe app");

    for platform in ["ios", "android"] {
        assert_eq!(
            feature[platform].as_str(),
            Some("covered"),
            "async expression evaluation lacks {platform} device evidence"
        );
    }
    for marker in feature["semantic_probe_markers"]
        .as_array()
        .expect("async expression semantic markers")
    {
        let marker = marker.as_str().expect("string semantic marker");
        assert!(
            script.contains(marker),
            "device probe does not wait for {marker}"
        );
        assert!(app.contains(marker), "initial app does not emit {marker}");
        assert!(
            template.contains(marker),
            "hot-reload app does not emit {marker}"
        );
    }
    assert!(script.contains("DEVRT_ASYNC_NESTED_EXPRESSION_FAIL"));
    assert!(app.contains("DEVRT_ASYNC_NESTED_EXPRESSION_FAIL"));
    assert!(template.contains("DEVRT_ASYNC_NESTED_EXPRESSION_FAIL"));
}

#[test]
fn foreground_task_hot_reload_has_log_only_semantic_device_evidence() {
    let (root, fixture) = fixture();
    let feature = &fixture["runtime_features"]["foreground_tasks"];
    let script =
        fs::read_to_string(root.join("../../scripts/test-dev-runtime-plugin-hot-reload.sh"))
            .expect("read log-only DevRuntime probe");
    let app = fs::read_to_string(root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.nx"))
        .expect("read foreground task probe app");
    let template = fs::read_to_string(
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.after.template"),
    )
    .expect("read foreground task hot-reload app");
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevActions.swift"))
        .expect("read iOS action evaluator");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevActions.kt"))
        .expect("read Android action evaluator");

    for platform in ["ios", "android"] {
        assert_eq!(
            feature[platform].as_str(),
            Some("covered"),
            "foreground tasks lack {platform} device-log evidence"
        );
    }
    for marker in feature["semantic_probe_markers"]
        .as_array()
        .expect("foreground task semantic markers")
    {
        let marker = marker.as_str().expect("string semantic marker");
        assert!(
            script.contains(marker),
            "device probe does not wait for {marker}"
        );
        assert!(app.contains(marker), "initial app does not emit {marker}");
        assert!(
            template.contains(marker),
            "hot-reload app does not emit {marker}"
        );
    }
    for (platform, source) in [("iOS", swift.as_str()), ("Android", kotlin.as_str())] {
        let task_tags = if platform == "iOS" {
            [
                "NexaDevActionKind.taskLaunch",
                "NexaDevActionKind.taskCancel",
            ]
        } else {
            [
                "NexaDevActionKind.TASK_LAUNCH",
                "NexaDevActionKind.TASK_CANCEL",
            ]
        };
        for marker in task_tags
            .into_iter()
            .chain(["launchNativeTask", "clearNativeTasks"])
        {
            assert!(
                source.contains(marker),
                "{platform} task runtime is missing {marker}"
            );
        }
    }
}

#[test]
fn scoped_imperative_animation_has_log_only_device_evidence() {
    let (root, fixture) = fixture();
    let feature = &fixture["runtime_features"]["scoped_imperative_animation"];
    let script =
        fs::read_to_string(root.join("../../scripts/test-dev-runtime-plugin-hot-reload.sh"))
            .expect("read log-only DevRuntime probe");
    let app = fs::read_to_string(root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.nx"))
        .expect("read initial animation probe app");
    let template = fs::read_to_string(
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.after.template"),
    )
    .expect("read hot-reload animation probe app");

    for platform in ["ios", "android"] {
        assert_eq!(
            feature[platform].as_str(),
            Some("covered"),
            "scoped imperative animation lacks {platform} device-log evidence"
        );
    }
    for marker in feature["semantic_probe_markers"]
        .as_array()
        .expect("animation semantic markers")
    {
        let marker = marker.as_str().expect("string semantic marker");
        assert!(
            script.contains(marker),
            "device probe does not wait for {marker}"
        );
        assert!(app.contains(marker), "initial app does not emit {marker}");
        assert!(
            template.contains(marker),
            "hot-reload app does not emit {marker}"
        );
    }
}

#[test]
fn pressable_double_tap_actions_are_consumed_by_both_dev_renderers() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");

    assert!(swift.contains("fields[\"double_tap_actions\"]"));
    assert!(swift.contains("TapGesture(count: 2)"));
    assert!(swift.contains("store.perform(doubleTapActions"));
    assert!(kotlin.contains("fields.optJSONArray(\"double_tap_actions\")"));
    assert!(kotlin.contains("onDoubleClick = if (hasDoubleTap) {"));
    assert!(kotlin.contains("store.perform(doubleTapActions"));
}

#[test]
fn android_dev_runtime_centers_fill_max_size_pressable_content_like_swiftui() {
    let (root, _) = fixture();
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");

    assert!(
        kotlin.contains(
            "contentAlignment = if (fillMaxSize || LocalNexaInToolbar.current) Alignment.Center else Alignment.TopStart"
        )
    );
}

#[test]
fn pressable_long_press_duration_is_consumed_by_both_dev_renderers() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");

    assert!(swift.contains("let longPressMinimumDuration: Double = hasLongPress\n                ? Double(max(1, nexaDevIntProperty(fields[NexaDevKeys.longPressDurationMs], store: store, locals: locals, scope: scope) ?? 500)) / 1000.0"));
    assert!(swift.contains("LongPressGesture(minimumDuration: longPressMinimumDuration)"));
    assert!(kotlin.contains("NexaDevKeys.LONG_PRESS_DURATION_MS"));
    assert!(kotlin.contains("override val longPressTimeoutMillis: Long = longPressDurationMs"));
}

#[test]
fn android_dev_pressable_avoids_unused_interaction_sources_and_empty_action_dispatch() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");
    let pressable = renderer
        .split_once("private fun NexaDevRenderPressableNode(")
        .expect("find Pressable renderer")
        .1
        .split_once("private fun NexaDevRenderTextInputNode(")
        .expect("find end of Pressable renderer")
        .0;

    assert!(!pressable.contains("MutableInteractionSource()"));
    assert!(
        pressable.contains("interactionSource = null,\n                    indication = null,")
    );
    assert!(pressable.contains(r#"fields.optJSONArray("actions")?.takeIf { it.length() > 0 }"#));
    assert!(pressable.contains("if (tapActions != null) store.perform(tapActions, scope, locals)"));
}

#[test]
fn pressable_pinch_actions_are_consumed_by_both_dev_renderers() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");

    assert!(swift.contains("fields[NexaDevKeys.pinchParameter]"));
    assert!(swift.contains("MagnificationGesture()"));
    assert!(swift.contains("store.perform(pinchActions"));
    assert!(kotlin.contains("fields.nexaDevOptionalString(NexaDevKeys.PINCH_PARAMETER)"));
    assert!(
        !kotlin.contains("fields.optString(NexaDevKeys.PINCH_PARAMETER)"),
        "JSON null must not make a non-pinch Pressable install a transform gesture"
    );
    assert!(kotlin.contains("detectTransformGestures"));
    assert!(kotlin.contains("store.perform(pinchActions"));
}

#[test]
fn ios_dev_runtime_animates_measured_layout_size_without_fading_children() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let swift_actions = fs::read_to_string(root.join("../../runtime/ios/NexaDevActions.swift"))
        .expect("read iOS actions");

    let modifier_start = swift
        .find("private struct NexaDevAnimateContentSizeModifier")
        .expect("iOS DevRuntime should define a measured content-size animation");
    let modifier_end = swift[modifier_start..]
        .find("private final class NexaDevDragVelocityTracker")
        .map(|offset| modifier_start + offset)
        .expect("iOS DevRuntime content-size modifier should end before gesture helpers");
    let modifier = &swift[modifier_start..modifier_end];

    assert!(modifier.contains(".fixedSize(horizontal: false, vertical: true)"));
    assert!(modifier.contains("transaction.animation = nil"));
    assert!(modifier.contains("withAnimation(animation)"));
    assert!(modifier.contains("if reduceMotion {"));
    assert!(modifier.contains("NexaDevAnimateContentSizeLayout(animatedSize: contentSize)"));
    assert!(!modifier.contains(".frame(width: contentSize?.width"));
    assert!(!modifier.contains(".animation("));
    assert!(modifier.contains("onPreferenceChange(NexaDevContentSizePreferenceKey.self)"));
    assert!(modifier.contains(".clipped()"));
    let animated_layout = swift
        .split("private struct NexaDevAnimateContentSizeLayout: Layout {")
        .nth(1)
        .expect("iOS DevRuntime should preserve the parent proposal during size animation");
    assert!(animated_layout.contains("var animatableData: AnimatablePair<CGFloat, CGFloat>"));
    assert!(
        animated_layout
            .contains("subview.place(at: bounds.origin, anchor: .topLeading, proposal: proposal)")
    );
    assert!(
        swift.contains(
            "renderContent(condition, locals)\n                        .transition(.identity)"
        ),
        "conditional children without a transition must not fade"
    );
    assert!(
        swift.contains(
            "renderContent(value, locals)\n                        .transition(.identity)"
        ),
        "when branches without a transition must not fade"
    );
    assert!(
        !modifier.contains(".transition("),
        "measured size animation must not apply a view transition that fades children"
    );
    assert!(swift.contains("NexaDevAnimateContentSizeModifier(animation: animation)"));
    assert!(swift.contains("NexaDevAnimateContentSizeStepModifier(animation: animationValue)"));
    let node_list_start = swift
        .find("struct NexaDevNodeList: View")
        .expect("iOS DevRuntime should define the shared node list renderer");
    let node_list = &swift[node_list_start..];
    assert!(
        node_list.contains("@Environment(\\.accessibilityReduceMotion) private var reduceMotion")
    );
    assert!(node_list.contains(".transaction { transaction in\n            if reduceMotion {\n                transaction.disablesAnimations = true"));
    for animation in [
        "case \"EaseIn\": return nexaDevTween(0.3, \"EaseIn\")",
        "case \"EaseOut\": return nexaDevTween(0.3, \"EaseOut\")",
        "case \"EaseInOut\": return nexaDevTween(0.3, \"EaseInOut\")",
        "case \"Linear\": return nexaDevTween(0.3, \"Linear\")",
        "return nexaDevTween(duration, fields[\"easing\"] as? String ?? \"EaseInOut\")",
        "private func nexaDevTween(_ duration: Double, _ easing: String) -> Animation",
    ] {
        assert!(
            swift_actions.contains(animation),
            "iOS DevRuntime should match Compose's 300 ms tween: {animation}"
        );
    }
    assert!(
        !swift.contains(
            "styled.animation(value, value: store.revisionObserver(for: scope).revision)"
        ),
        "iOS DevRuntime must animate layout changes, not cross-fade the module revision"
    );
}

#[test]
fn tween_specs_reach_both_dev_runtimes_with_duration_and_easing() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevActions.swift"))
        .expect("read iOS DevRuntime animation actions");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android DevRuntime animation state");
    let kotlin_renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    for curve in [
        "case \"Linear\": return .linear(duration: duration)",
        "case \"EaseIn\": return .timingCurve(0.4, 0.0, 1.0, 1.0, duration: duration)",
        "case \"EaseOut\": return .timingCurve(0.0, 0.0, 0.2, 1.0, duration: duration)",
        "default: return .timingCurve(0.4, 0.0, 0.2, 1.0, duration: duration)",
        "let delay = min(max(fields[\"delay\"] as? Double ?? 0.0, 0.0), 60.0)",
        "return Animation.timingCurve(x1, y1, x2, y2, duration: duration).delay(delay)",
        "return nexaDevTween(duration, fields[\"easing\"] as? String ?? \"EaseInOut\").delay(delay)",
    ] {
        assert!(
            swift.contains(curve),
            "iOS DevRuntime omitted curve: {curve}"
        );
    }
    for curve in [
        "val durationMillis = (fields.optDouble(\"duration\", 0.3) * 1000.0)",
        "val delayMillis = (fields.optDouble(\"delay\", 0.0) * 1000.0)",
        "androidx.compose.animation.core.CubicBezierEasing(",
        "\"Linear\" -> androidx.compose.animation.core.LinearEasing",
        "\"EaseIn\" -> androidx.compose.animation.core.FastOutLinearInEasing",
        "\"EaseOut\" -> androidx.compose.animation.core.LinearOutSlowInEasing",
        "else -> androidx.compose.animation.core.FastOutSlowInEasing",
        "androidx.compose.animation.core.tween(durationMillis = durationMillis, delayMillis = delayMillis, easing = easing)",
    ] {
        assert!(
            kotlin.contains(curve),
            "Android DevRuntime omitted curve: {curve}"
        );
    }
    assert!(kotlin.contains(
        "internal fun <T> devAnimationSpec(raw: Any?): androidx.compose.animation.core.FiniteAnimationSpec<T>"
    ));
    assert!(
        kotlin_renderer
            .contains("animationSpec = store.devAnimationSpec(style.opt(\"animation\"))")
    );
}

#[test]
/// Checks the DevRuntime conditional rendering paths and their transition table.
/// Device animation timing still requires a native runtime test.
fn conditional_view_transitions_are_consumed_by_both_dev_renderers() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");

    assert!(swift.contains("private func nexaDevTransition(_ raw: Any?) -> AnyTransition?"));
    assert!(swift.contains("nexaDevAnimation(fields[\"transition_animation\"]) ?? .default"));
    assert!(swift.contains(
        "renderContent(condition, locals)\n                            .transition(transition)\n                            .animation(animation, value: condition)"
    ));
    assert!(swift.contains(
        "renderContent(value, locals)\n                            .transition(transition)\n                            .animation(animation, value: value)"
    ));
    for transition in [
        "Fade",
        "SlideFromBottom",
        "SlideFromLeft",
        "SlideFromRight",
        "Scale",
    ] {
        assert!(kotlin.contains(&format!("\"{transition}\" ->")));
    }
    assert!(kotlin.contains("AnimatedContent(\n                    targetState = condition"));
    assert!(kotlin.contains("AnimatedContent(\n                    targetState = value"));
    assert!(
        kotlin.contains("nexaDevContentTransform(transition, floatAnimation, offsetAnimation)")
    );
    assert!(kotlin.contains("slideInVertically(animationSpec = spec)"));
}

#[test]
/// Multi-node conditional bodies must use the same zero-spacing Column wrapper
/// as AOT `render_children`, while single-node branches stay unwrapped.
fn android_dev_conditional_bodies_match_aot_child_grouping() {
    let (root, _) = fixture();
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");
    let backend = fs::read_to_string(
        root.join("../../crates/nexa-backend-kotlin/src/generator/components/components.rs"),
    )
    .expect("read Kotlin backend child renderer");

    assert!(backend.contains(
        "[node] => render_node_with_linear_parent(node, module, features, depth, out, linear_parent)"
    ));
    assert!(backend.contains("LayoutKind::Column,\n            0.0,"));

    let helper = kotlin
        .split("private fun RenderConditionalChildren(")
        .nth(1)
        .expect("Android conditional child grouping helper");
    assert!(helper.contains("0 -> Unit"));
    assert!(helper.contains("1 -> androidx.compose.runtime.key(0)"));
    assert!(helper.contains("spacerWeight !== Modifier && nexaDevAcceptsSpacerWeight(child)"));
    assert!(helper.contains("NexaDevNode(child, module, store, locals, scope, modifier)"));
    assert!(helper.contains("else -> NexaColumnPrimitive("));
    assert!(helper.contains("spacing = 0f"));
    assert!(helper.contains("horizontalAlignment = Alignment.CenterHorizontally"));
    assert!(helper.contains("RenderColumnChildren(nodes, module, store, locals, scope)"));
    assert!(kotlin.contains("key(condition) {\n                    RenderConditionalChildren("));
    assert!(kotlin.contains("key(matchingIndex) {\n        RenderConditionalChildren("));

    assert_eq!(
        kotlin.matches("RenderConditionalChildren(").count(),
        5,
        "the declaration, both If branches, When branch, and SelectionScope must use the helper"
    );
}

#[test]
fn accessibility_values_reach_native_semantics_in_aot_and_dev_runtimes() {
    let (root, _) = fixture();
    let swift_backend =
        fs::read_to_string(root.join("../../crates/nexa-backend-swift/src/generator/mod.rs"))
            .expect("read Swift accessibility primitive");
    let kotlin_backend =
        fs::read_to_string(root.join("../../crates/nexa-backend-kotlin/src/generator/mod.rs"))
            .expect("read Kotlin accessibility primitive");
    let swift_runtime = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(swift_backend.contains("view.accessibilityValue(value)"));
    assert!(kotlin_backend.contains("if (value != null) stateDescription = value"));
    assert!(swift_runtime.contains("value: value.map { Text($0) }"));
    assert!(kotlin_runtime.contains("val accessibilityValue = fields.opt(\"value\")"));
    assert!(kotlin_runtime.contains("value = value,"));
}

#[test]
/// Scenario labels are maintainer inventory metadata; this test does not run
/// each listed scenario on a simulator or emulator.
fn runtime_acceptance_scenarios_have_explicit_dual_platform_status() {
    let (_, fixture) = fixture();
    let scenarios = fixture["runtime_scenarios"]
        .as_object()
        .expect("runtime scenario inventory");
    let require_coverage = std::env::var_os("NEXA_REQUIRE_HOT_RELOAD_COVERAGE").is_some();
    for (name, status) in scenarios {
        for platform in ["ios", "android"] {
            let value = status[platform].as_str();
            assert!(
                matches!(value, Some("pending" | "covered")),
                "scenario {name} needs an explicit {platform} test status"
            );
            if require_coverage {
                assert_eq!(
                    value,
                    Some("covered"),
                    "scenario {name} is not covered on {platform}"
                );
            }
        }
    }
}

#[test]
/// Feature labels describe current boundaries and are not runtime test results.
fn runtime_feature_gaps_have_explicit_dual_platform_status() {
    let (_, fixture) = fixture();
    let features = fixture["runtime_features"]
        .as_object()
        .expect("runtime feature inventory");
    let require_coverage = std::env::var_os("NEXA_REQUIRE_HOT_RELOAD_COVERAGE").is_some();
    for (name, status) in features {
        for platform in ["ios", "android"] {
            let value = status[platform].as_str();
            assert!(
                matches!(
                    value,
                    Some("pending" | "covered" | "partial" | "native_rebuild" | "aot_only")
                ),
                "runtime feature {name} needs an explicit {platform} test status"
            );
            if require_coverage {
                assert_ne!(
                    value,
                    Some("pending"),
                    "runtime feature {name} has no audited boundary for {platform}"
                );
            }
        }
    }
}

#[test]
fn interactive_diagnostics_route_source_locations_from_both_dev_runtimes() {
    let (root, _) = fixture();
    let ios_protocol = fs::read_to_string(root.join("../../runtime/ios/NexaDevProtocol.swift"))
        .expect("read iOS dev protocol");
    let ios_overlay = fs::read_to_string(root.join("../../runtime/ios/NexaDevOverlay.swift"))
        .expect("read iOS dev overlay");
    let ios_state = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state");
    let ios_actions = fs::read_to_string(root.join("../../runtime/ios/NexaDevActions.swift"))
        .expect("read iOS dev actions");
    let android_protocol =
        fs::read_to_string(root.join("../../runtime/android/NexaDevProtocol.kt"))
            .expect("read Android dev protocol");
    let android_overlay = fs::read_to_string(root.join("../../runtime/android/NexaDevOverlay.kt"))
        .expect("read Android dev overlay");
    let android_runtime = fs::read_to_string(root.join("../../runtime/android/NexaDevRuntime.kt"))
        .expect("read Android dev runtime");
    let android_state = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state");
    let android_actions = fs::read_to_string(root.join("../../runtime/android/NexaDevActions.kt"))
        .expect("read Android dev actions");
    let server = fs::read_to_string(root.join("../../crates/nexa-dev-server/src/lib.rs"))
        .expect("read dev server");
    let cli = fs::read_to_string(root.join("../../crates/nexa-cli/src/commands.rs"))
        .expect("read CLI commands");

    assert!(ios_protocol.contains("NexaDevKeys.msgOpenInEditor"));
    assert!(ios_protocol.contains("NexaDevDiagnostic(file: file, line: line, column: column"));
    assert!(ios_protocol.contains("pluginFailure?.sourceFile"));
    assert!(ios_protocol.contains("pluginFailure?.sourceLine"));
    assert!(ios_protocol.contains("pluginFailure?.sourceColumn"));
    assert!(ios_state.contains("catch var failure as NexaDevPluginFailure"));
    assert!(ios_state.contains("throw failure"));
    assert!(ios_state.contains("catch let cancellation as CancellationError"));
    assert!(ios_state.contains("attachSourceLocation(file: sourceFile"));
    assert!(ios_overlay.contains("Development diagnostics"));
    assert!(ios_overlay.contains("diagnostic.compactSourceLocation"));
    assert!(ios_overlay.contains(".background(Color(uiColor: .systemBackground)"));
    assert!(ios_overlay.contains(".font(.system(size: 15, weight: .semibold))"));
    assert!(ios_overlay.contains(".font(.system(size: 15))"));
    assert!(ios_overlay.contains(".font(.system(size: 12))"));
    assert!(ios_overlay.contains(".padding(14)"));
    assert!(ios_protocol.contains("var compactSourceLocation: String"));
    assert!(ios_overlay.contains("onOpenInEditor(item)"));
    assert!(ios_overlay.contains("item.stackTrace"));
    assert!(ios_overlay.contains("source mapping unavailable"));
    assert!(ios_state.contains("onRuntimeFailure?(error, capturedStack)"));
    assert!(ios_state.contains("NexaDevLocatedRuntimeError"));
    assert!(ios_state.contains("fields[\"source_file\"]"));
    assert!(ios_protocol.contains("located?.sourceFile"));
    assert!(ios_state.contains("fields[\"source_span\"]"));
    assert!(ios_actions.contains("self.reportRuntimeFailure(error)"));
    assert!(android_protocol.contains("NexaDevKeys.MSG_OPEN_IN_EDITOR"));
    assert!(android_protocol.contains("NexaDevDiagnostic("));
    assert!(android_overlay.contains("Development diagnostics"));
    assert!(android_overlay.contains("MaterialTheme.colorScheme.surface"));
    assert!(android_overlay.contains("MaterialTheme.colorScheme.onSurfaceVariant"));
    assert!(android_overlay.contains("MaterialTheme.colorScheme.error"));
    assert!(android_overlay.contains("fontSize = 15.sp"));
    assert!(android_overlay.contains("fontSize = 12.sp"));
    assert!(android_overlay.contains("Arrangement.spacedBy(5.dp)"));
    assert!(android_overlay.contains("Modifier.fillMaxWidth().padding(14.dp)"));
    assert!(android_runtime.contains(".statusBarsPadding()"));
    assert!(android_overlay.contains("onOpenInEditor(diagnostic)"));
    assert!(android_overlay.contains("diagnostic.stackTrace"));
    assert!(android_overlay.contains("source mapping unavailable"));
    assert!(android_state.contains("error.stackTraceToString()"));
    assert!(android_state.contains("locateExpressionFailure"));
    assert!(android_state.contains("fields.optString(\"source_file\")"));
    assert!(android_state.contains("if (error is NexaDevPluginFailure)"));
    assert!(android_state.contains("error is CancellationException"));
    assert!(android_state.contains("return error"));
    assert!(
        android_state.contains("attachPendingPluginFailureLocation(fields, pendingPluginFailure)")
    );
    assert!(android_state.contains("pluginFailure?.sourceFile"));
    assert!(android_actions.contains("store.reportRuntimeFailure(error)"));
    assert!(server.contains("ClientMessage::OpenInEditor { file, line, column }"));
    assert!(cli.contains("vscode://file/"));
}

#[test]
fn nested_plugin_failures_keep_the_innermost_source_location() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS dev state");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state");

    assert!(
        swift.contains("guard failure.sourceFile == nil else { return }"),
        "iOS must not replace the innermost plugin failure location"
    );
    assert!(
        kotlin.contains("if (sourceFile != null) return"),
        "Android must not replace the innermost plugin failure location"
    );
}

#[test]
fn appearance_wrapper_is_rendered_by_both_dev_runtimes() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");
    let kotlin_navigation =
        fs::read_to_string(root.join("../../runtime/android/NexaDevNavigation.kt"))
            .expect("read Android navigation renderer");
    let swift_primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-swift/src/generator/mod.rs"))
            .expect("read Swift shared appearance primitive");
    let (kotlin_dev_host, _) =
        KotlinBackend.generate_for_dev_with_project_features(&empty_module(Vec::new()));
    assert!(swift.contains("case .appearance:"));
    assert!(swift.contains("NexaAppearancePrimitive(mode: mode)"));
    assert!(swift_primitives.contains("private var resolvedColorScheme: ColorScheme"));
    assert!(swift_primitives.contains(".environment(\\.colorScheme, resolvedColorScheme)"));
    assert!(kotlin.contains("NexaDevNodeTag.APPEARANCE -> {"));
    assert!(kotlin.contains("NexaAppearancePrimitive(mode = mode)"));
    assert!(kotlin_navigation.contains("NexaAppearancePrimitive(mode = appearanceMode)"));
    assert!(kotlin_dev_host.contains("internal fun NexaAppearancePrimitive("));
}

#[test]
fn android_dev_navigation_leaves_grouped_surfaces_with_their_components() {
    let (root, _) = fixture();
    let navigation = fs::read_to_string(root.join("../../runtime/android/NexaDevNavigation.kt"))
        .expect("read Android DevRuntime navigation");
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(navigation.contains("NexaNavigationScreenPrimitive("));
    assert!(!navigation.contains("BackHandler("));
    assert!(!navigation.contains("slideIntoContainer("));
    assert!(!navigation.contains("slideOutOfContainer("));
    assert!(!navigation.contains("groupedSurface ="));
    assert!(!renderer.contains("hasGroupedSurface"));
    assert!(!renderer.contains("nexaDevContainsForm("));
    assert!(!renderer.contains("nexaDevContainsNativeList("));
}

#[test]
fn ios_dev_page_pager_fills_the_page_root_without_implicit_insets() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let dispatch = section(&swift, "case .pagePager:", "case .toolbar:");
    let pager = section(
        &swift,
        "private struct NexaDevPagePagerView: View {",
        "private func nexaDevNodeContainsFastList(",
    );

    assert!(
        dispatch.contains("NexaDevPagePagerView("),
        "DevRuntime PagePager dispatch must delegate to NexaDevPagePagerView"
    );
    assert!(
        pager.contains(".environment(\\.nexaSafeAreaRootFillsWidth, true)"),
        "DevRuntime page root must fill the available width like Android"
    );
    assert!(
        pager.contains("alignment: .topLeading)"),
        "DevRuntime page content must align to the leading edge like Android"
    );
    assert!(pager.contains("progressState: String?"));
    assert!(pager.contains("store.setOutputValue(name, value: value, scope: scope)"));
    assert!(pager.contains("showIndicator: showIndicator"));
    assert!(!pager.contains("NexaPageIndicatorRow"));
    let swift_primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-swift/src/generator/mod.rs"))
            .expect("read Swift generated primitives");
    let page_pager = section(
        &swift_primitives,
        "// nexa-codegen: NexaPagePagerPrimitive",
        "// nexa-codegen: NexaNavigationSplitViewPrimitive",
    );
    assert!(page_pager.contains("private let pageControl = UIPageControl()"));
    assert!(page_pager.contains("func scrollViewDidScroll(_ scrollView: UIScrollView)"));
    assert!(page_pager.contains("updatePageControl()"));
}

#[test]
fn android_dev_page_pager_commits_only_settled_swipe_pages() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let pager = section(
        &renderer,
        "NexaDevNodeKind.PAGE_PAGER -> {",
        "NexaDevNodeKind.TOOLBAR -> {",
    );
    let primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-kotlin/src/generator/mod.rs"))
            .expect("read shared Android pager primitive");
    let pager_primitive = section(
        &primitives,
        "// nexa-codegen: NexaPagePagerPrimitive",
        "const NEXA_APP_BOTTOM_BAR_PRIMITIVE",
    );

    assert!(pager.contains("NexaPagePagerPrimitive("));
    assert!(pager.contains("showIndicator = showIndicator"));
    assert!(pager.contains("onSelect = { page -> store.setState(state, page, scope) }"));
    assert!(!pager.contains("currentPageOffsetFraction"));
    assert!(pager_primitive.contains("LaunchedEffect(pagerState.settledPage)"));
    assert!(pager_primitive.contains("selection.value(pagerState.settledPage)"));
    assert!(pager_primitive.contains("pageNestedScrollConnection = object :"));
    assert!(pager_primitive.contains("overscrollEffect = null"));
    assert!(pager_primitive.contains("currentPageOffsetFraction"));
}

#[test]
fn android_dev_page_components_keep_state_when_the_pager_recomposes_them() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    let component = section(
        &renderer,
        "NexaDevNodeTag.COMPONENT_CALL -> {",
        "NexaDevNodeTag.SCROLL_VIEW -> {",
    );

    assert!(component.contains("store.stableNodeIdentity(node)"));
    assert!(component.contains("?: remember(name) { java.util.UUID.randomUUID().toString() }"));
    assert!(component.contains("component/$name/$componentInstanceId"));
}

#[test]
fn plugin_hot_reload_coverage_uses_log_only_semantic_device_evidence() {
    let (root, fixture) = fixture();
    let script =
        fs::read_to_string(root.join("../../scripts/test-dev-runtime-plugin-hot-reload.sh"))
            .expect("read log-only plugin hot-reload probe");
    let probe_sources = [
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/App.nx"),
        root.join("tests/fixtures/dev_runtime_plugin_probe_app/ProbePanel.nx"),
    ]
    .map(|path| fs::read_to_string(path).expect("read plugin probe source"))
    .join("\n");
    let features = fixture["runtime_features"]
        .as_object()
        .expect("runtime feature inventory");
    let expected = [
        "plugin_service_call_shapes",
        "typed_plugin_error_catches",
        "plugin_native_class_scalar_constructors_and_methods",
        "native_plugin_properties_events_and_components",
    ];

    assert!(script.contains("logcat"));
    assert!(script.contains("log stream"));
    assert!(script.contains("cp \"$app_fixture/ProbePanel.nx\" \"$tmp_root/ProbePanel.nx\""));
    assert!(script.contains("wait_for_marker \"$native_log\" DEVRT_IMPORTED_COMPONENT_PASS"));
    assert!(script.contains("Rebuilding native app"));

    for feature_name in expected {
        let feature = &features[feature_name];
        for platform in ["ios", "android"] {
            assert_eq!(
                feature[platform].as_str(),
                Some("covered"),
                "{feature_name} requires successful semantic device evidence on {platform}"
            );
        }
        let markers = feature["semantic_probe_markers"]
            .as_array()
            .unwrap_or_else(|| panic!("{feature_name} has no semantic probe markers"));
        assert!(
            !markers.is_empty(),
            "{feature_name} has no probe assertions"
        );
        for marker in markers {
            let marker = marker.as_str().expect("probe marker string");
            assert!(script.contains(marker), "probe does not wait for {marker}");
            assert!(
                probe_sources.contains(marker),
                "plugin probe source does not assert {marker}"
            );
        }
    }
}

#[test]
fn hot_reload_latency_gate_checks_end_to_end_apply_on_both_platforms() {
    let (root, _) = fixture();
    let script = fs::read_to_string(root.join("../../tests/hot-reload-latency.sh"))
        .expect("read end-to-end hot-reload latency gate");

    for marker in [
        "time.monotonic_ns()",
        "os.replace(temporary, path)",
        "hr_get_patch_count",
        "Nexa %s hot reload %s applied in %s ms (budget: 1000 ms)",
        "hr_wait_for_visible_text \"Reload 3\"",
    ] {
        assert!(script.contains(marker), "latency gate omitted {marker}");
    }
    assert!(
        script.contains("for revision in 1 2 3"),
        "latency gate must sample 3 edits"
    );
}

#[test]
fn local_hot_reload_scripts_cover_components_and_fast_list() {
    let (root, _) = fixture();
    let components = fs::read_to_string(root.join("../../tests/hot-reload-components.sh"))
        .expect("read cross-platform component smoke gate");

    let fast_list = fs::read_to_string(root.join("../../tests/hot-reload-fast-list.sh"))
        .expect("read cross-platform FastList smoke gate");
    assert!(fast_list.contains("xcodebuild test"));
    assert!(fast_list.contains("wait_for_visible_text \"Reloaded 15\""));
    assert!(components.contains("Nexa app state restarted in the running app."));
    assert!(components.contains("Android Button action did not update state"));
    assert!(components.contains("Android If branch did not update after Button interaction"));
    assert!(components.contains("text=\"Size classes: "));
    assert!(
        !components.contains("input swipe 360"),
        "Android smoke interactions must use device-derived coordinates"
    );
}

#[test]
fn aot_and_devruntime_accessibility_and_screenshot_parity_runs_on_both_platforms() {
    let (root, _) = fixture();
    let script = fs::read_to_string(root.join("../../tests/hot-reload-aot-parity.sh"))
        .expect("read paired AOT and DevRuntime gate");
    let comparator = fs::read_to_string(root.join("../../tests/compare-render-parity.py"))
        .expect("read rendering parity comparator");
    let ios_ui_test = fs::read_to_string(root.join("../../tests/ios-render-parity-ui.swift"))
        .expect("read iOS rendering parity UI test");
    let ios_dev_renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let fixture = fs::read_to_string(root.join("../../tests/fixtures/render_parity.nx"))
        .expect("read rendering parity fixture");

    for marker in [
        "Nexa iOS dev runtime applied module",
        "Nexa Android dev runtime applied module",
        "nexa-render-parity-$phase.png",
        "compare-render-parity.py",
        "uiautomator dump",
        "xcodebuild test",
        "adb shell pm clear \"$app_id\" >/dev/null",
    ] {
        assert!(script.contains(marker), "paired gate omitted {marker}");
    }
    for marker in [
        "initial",
        "toolbar",
        "button",
        "switch",
        "pressable-long",
        "text-entry",
        "controls-scroll-3",
        "controls-scroll-5",
        "navigation",
        "lists",
        "lists-refresh",
        "lists-scroll-1",
        "lists-scroll-3",
        "list-parameters",
        "list-parameters-next",
        "workspace",
        "pages",
        "pages-next",
        "style-layout",
        "style-typography",
        "style-button",
        "style-button-interaction",
        "style-input",
        "style-images",
        "style-pressable",
        "large-sheet",
        "bottom-sheet",
        "dialog",
        "confirmation",
    ] {
        assert!(
            script.contains(marker),
            "paired gate omitted {marker} phase"
        );
        assert!(
            ios_ui_test.contains(marker),
            "iOS interaction test omitted {marker} phase"
        );
    }
    assert!(script.contains("android_long_press_label \"Long press parity target\""));
    assert!(ios_ui_test.contains("pressable.press(forDuration: 0.8)"));
    assert!(ios_dev_renderer.contains("hitTarget.highPriorityGesture(gesture)"));
    assert!(ios_dev_renderer.contains(".exclusively(before:"));
    assert!(!ios_dev_renderer.contains("simultaneousGesture(LongPressGesture("));
    assert!(
        fixture.contains("Pressable result: tap=$pressableTapCount, long=$pressableLongPressCount")
    );
    assert!(fixture.contains("pressableLongPressCount = pressableLongPressCount + 1"));
    for marker in [
        "roles, labels, actions, and frames",
        "screenshot matches",
        "status and navigation",
    ] {
        assert!(comparator.contains(marker), "comparator omitted {marker}");
    }
    for marker in [
        "Button(\"Increment:",
        "Button(\"Toolbar action\"",
        "Switch(value:",
        "TextInput(value:",
        "ParityCard(",
        "\"Style parameter coverage\",",
        "fontSize: 14,",
        "screen StyleParameters {",
        "Typography style parameters",
        "alignment: Center,",
        "fontStyle: Subheadline,",
        "fontDesign: Serif,",
        "lineHeight: 20,",
        "Button(\n                \"Configured button\"",
        "searchable: true",
        "Icon(Icons.system.star",
        "reverseLayout: true",
        "pageSnap: true",
        "screen ListParameters {",
    ] {
        assert!(fixture.contains(marker), "parity fixture omitted {marker}");
    }
    let main_and_detail = fixture.split("screen TextEntry").next().unwrap_or_default();
    assert!(
        !main_and_detail.contains("KeyboardAware"),
        "KeyboardAware must not be nested in the vertically scrolling Form"
    );
    assert!(
        fixture
            .contains("screen TextEntry {\n        let titleInputRef = ComponentRef<TextInput>()\n        NavigationTitle(\"Text entry\")\n        KeyboardAware(dismiss: Never, behavior: Stay, hideHorizontalScrollbar: false, hideVerticalScrollbar: false, focusedInputOffset: 4)")
    );
    assert!(fixture.contains(
        "            KeyboardToolbar {\n                Button(\"Dismiss keyboard\") {\n                    titleInputRef.blur()\n                }\n            }"
    ));
    assert!(fixture.contains("        }.onShow {\n            event ->"));
    assert!(fixture.contains("        }.onHide {\n            event ->"));
    for style_modifier in [
        ".fontSize(",
        ".bold()",
        ".padding(",
        ".opacity(",
        ".scale(",
        ".rotation(",
        ".shadow(",
        ".blur(",
        ".clip(",
        ".zIndex(",
    ] {
        assert!(
            !fixture
                .replace("emailInputRef.blur()", "")
                .replace("titleInputRef.blur()", "")
                .contains(style_modifier),
            "style coverage must pass styling as parameters, not dot modifiers: {style_modifier}"
        );
    }
    assert!(ios_ui_test.contains("enabled.value as? String, \"1\""));
    assert!(ios_ui_test.contains("app.screenshot()"));
}

#[test]
fn keyboard_ergonomics_are_consumed_by_dev_runtime() {
    let (root, _) = fixture();
    let swift_renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin_renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");
    let swift_native = fs::read_to_string(root.join("../../runtime/ios/NexaDevNativeApis.swift"))
        .expect("read iOS native API adapter");
    let kotlin_native = fs::read_to_string(root.join("../../runtime/android/NexaDevNativeApis.kt"))
        .expect("read Android native API adapter");
    let kotlin_core = nexa_codegen::value::kotlin_core_runtime_source();

    for (platform, source, markers) in [
        (
            "iOS",
            swift_renderer.as_str(),
            [
                "case \"Username\": .username",
                "case \"Password\": .password",
                "case \"OneTimeCode\": .oneTimeCode",
                "case \"Search\": .search",
                "case \"Send\": .send",
                "case \"Next\": .next",
                "store.perform(submitActions, scope: scope, locals: locals)",
            ],
        ),
        (
            "Android",
            kotlin_renderer.as_str(),
            [
                "ContentType.Username",
                "ContentType.Password",
                "ContentType.SmsOtpCode",
                "ImeAction.Search",
                "ImeAction.Send",
                "ImeAction.Next",
                "store.perform(submitActions, scope, locals)",
            ],
        ),
    ] {
        for marker in markers {
            assert!(
                source.contains(marker),
                "{platform} DevRuntime keyboard handling is missing {marker}"
            );
        }
    }
    assert!(swift_native.contains("case \"Keyboard\" where name == \"dismiss\":"));
    assert!(kotlin_native.contains("\"Keyboard\" -> if (name == \"dismiss\")"));
    assert!(kotlin_renderer.contains("NexaKeyboardAwareColumnPrimitive("));
    assert!(swift_renderer.contains("fields[\"behavior\"] as? String == \"Avoid\""));
    assert!(swift_renderer.contains("nexaDevContainsNativeScrollOwner(children)"));
    assert!(swift_renderer.contains("fields[NexaDevKeys.focusedInputOffset]"));
    assert!(swift_renderer.contains("fields[NexaDevKeys.keyboardToolbar]"));
    assert!(swift_renderer.contains("fields[NexaDevKeys.keyboardOnShow]"));
    assert!(swift_renderer.contains("fields[NexaDevKeys.keyboardOnHide]"));
    assert!(swift_renderer.contains("event.nexa_field_height"));
    assert!(swift_renderer.contains("event.nexa_field_duration"));
    assert!(swift_renderer.contains("toolbar.map"));
    assert!(kotlin_renderer.contains("avoidIme = fields.optString(\"behavior\") == \"Avoid\""));
    assert!(kotlin_renderer.contains("NexaKeyboardAwareOwnerPrimitive("));
    assert!(kotlin_renderer.contains("NexaDevKeys.FOCUSED_INPUT_OFFSET"));
    assert!(kotlin_renderer.contains("NexaDevKeys.KEYBOARD_TOOLBAR"));
    assert!(kotlin_renderer.contains("NexaDevKeys.KEYBOARD_ON_SHOW"));
    assert!(kotlin_renderer.contains("NexaDevKeys.KEYBOARD_ON_HIDE"));
    assert!(kotlin_renderer.contains("event.nexa_field_height"));
    assert!(kotlin_renderer.contains("event.nexa_field_duration"));
    assert!(kotlin_renderer.contains("if (toolbar != null) RenderChildren(toolbar"));
    assert!(kotlin_core.contains("foregroundActivity"));
    assert!(kotlin_core.contains("hideSoftInputFromWindow"));
}

#[test]
fn searchable_tabs_paint_the_background_behind_keyboard_insets_in_dev_runtime() {
    let (root, _) = fixture();
    let kotlin_renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");
    let content_modifier = kotlin_renderer
        .split("val contentModifier = when {")
        .nth(1)
        .expect("find Android tab content modifier")
        .split("if (title != null || toolbarItems.isNotEmpty())")
        .next()
        .expect("find the end of the Android tab content modifier");
    let search_inset_branch = content_modifier
        .split("hasKeyboardInset -> Modifier")
        .nth(1)
        .expect("find the searchable tab keyboard-inset branch")
        .split("else -> Modifier.fillMaxSize()")
        .next()
        .expect("find the end of the searchable tab keyboard-inset branch");
    let background = search_inset_branch
        .find(".background(contentBackground)")
        .expect("paint the search screen background");
    let keyboard_inset = search_inset_branch
        .find(".imePadding()")
        .expect("keep the search screen keyboard-aware");

    assert!(
        background < keyboard_inset,
        "the search screen background must include the keyboard inset area"
    );
}

#[test]
fn dev_renderers_keep_release_native_structure_for_common_controls() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");
    let swift_primitives =
        fs::read_to_string(root.join("../nexa-backend-swift/src/generator/mod.rs"))
            .expect("read shared Swift component primitives");

    for marker in [
        "else if activeNodes.count == 1",
        "let activeNodes = resolvedNodes",
        "spacing: nativeSpacing",
        "nexaDevGlass(tint:",
        "NexaNavigationScreenPrimitive(",
        "NexaTabLabelPrimitive(title: Text(title), icon: icon)",
        "if let active = nexaDevBoolProperty(style[\"italic\"]",
        "if let active = nexaDevBoolProperty(style[\"underline\"]",
        "Font.system(textStyle, design: fontDesign)",
    ] {
        assert!(swift.contains(marker), "iOS DevRuntime is missing {marker}");
    }
    assert!(swift_primitives.contains(".toolbarTitleDisplayMode(inline ? .inline : .large)"));
    assert!(swift_primitives.contains(".navigationBarTitleDisplayMode(inline ? .inline : .large)"));
    assert!(swift_primitives.contains(".tabViewStyle(.sidebarAdaptable)"));
    assert!(swift_primitives.contains(".tabViewSearchActivation(.searchTabSelection)"));
    assert!(swift_primitives.contains("struct NexaTabLabelPrimitive: View"));
    assert!(swift_primitives.contains("Image(systemName: symbol).accessibilityHidden(true)"));
    assert!(swift_primitives.contains(".accessibilityIdentifier(\"\")"));
    assert!(swift.contains("NexaRemoteImagePrimitive("));
    for marker in [
        "1 -> NexaDevNode(nexaDevNodeObject(nodes.opt(0))",
        "NexaTextInputPrimitive(",
        "strikethrough = nexaDevBoolProperty(style.opt(\"strikethrough\")",
        "italic = nexaDevBoolProperty(style.opt(\"italic\")",
        "underline = nexaDevBoolProperty(style.opt(\"underline\")",
        "fontFamily = fontFamily",
        "nexaDevSharedMaterialIcon",
    ] {
        assert!(
            kotlin.contains(marker),
            "Android DevRuntime is missing {marker}"
        );
    }
    let kotlin_primitives =
        fs::read_to_string(root.join("../nexa-backend-kotlin/src/generator/mod.rs"))
            .expect("read shared Kotlin component primitives");
    assert!(kotlin_primitives.contains("val enabled = !loading && !disabled"));
    assert!(kotlin_primitives.contains("androidx.compose.material3.AlertDialog("));
}

#[test]
fn hot_reload_typed_delta_application_is_transactional_and_scope_aware() {
    let (root, _) = fixture();
    let android_state = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android dev state store");
    let android_patch = fs::read_to_string(root.join("../../runtime/android/NexaDevPatch.kt"))
        .expect("read Android dev patch engine");
    let android_protocol =
        fs::read_to_string(root.join("../../runtime/android/NexaDevProtocol.kt"))
            .expect("read Android dev protocol");
    let ios_protocol = fs::read_to_string(root.join("../../runtime/ios/NexaDevProtocol.swift"))
        .expect("read iOS dev protocol");

    // Android delta preparation is side-effect free and copy-on-write. Its
    // records are keyed by declaration identity rather than field paths.
    assert!(android_patch.contains("internal object NexaDevProgramPatch"));
    assert!(android_patch.contains("val baseModule: JSONObject,"));
    assert!(android_patch.contains("val candidate: JSONObject,"));
    assert!(android_patch.contains("private fun mutateDeclaration("));
    assert!(android_patch.contains("private fun applyOrdering("));
    assert!(android_patch.contains("private fun applyFunctionBodies("));
    assert!(android_patch.contains("private fun applyNativeDelta("));
    assert!(!android_patch.contains("\"path\""));
    assert!(
        !android_patch.contains("base.put(") && !android_patch.contains("base.remove("),
        "delta preparation must never mutate the frozen base module"
    );

    // Commit happens on the main thread and verifies the identity of the base
    // module so a racing full install rejects the stale candidate.
    let commit = android_state
        .split_once("fun commitPreparedPatch(")
        .expect("find Android patch commit")
        .1
        .split_once("fun publishDiagnostics(")
        .expect("find end of Android patch commit")
        .0;
    assert!(commit.contains("Looper.myLooper() == Looper.getMainLooper()"));
    assert!(commit.contains("if (installed !== prepared.baseModule) return false"));
    assert!(commit.contains("prepared.functionBodiesOnly -> installPatchedFunctions(prepared)"));
    assert!(commit.contains("screenPublication = installPatchedScreens(prepared)"));
    assert!(commit.contains("prepared.changeCount == 0 -> true"));
    assert!(commit.contains("currentModule = candidate"));
    assert!(commit.contains("moduleRevision += 1"));
    assert!(
        !android_state.contains("fun applyPatch(patch: JSONObject): Boolean"),
        "the mutating patch entry point must be deleted, not kept as legacy code"
    );

    let patch_handler = android_protocol
        .split_once("is NexaDevProgramFrame.Delta -> {")
        .expect("find Android typed delta handler")
        .1;
    let prepared = patch_handler
        .find("val prepared = NexaDevProgramPatch.prepare(")
        .expect("prepare the delta on the worker thread");
    let committed = patch_handler
        .find("store.commitPreparedPatch(")
        .expect("commit the prepared patch on the main thread");
    let rejected_patch = patch_handler
        .find("if (!committed.get())")
        .expect("request a snapshot when Android rejects a delta");
    let advanced_revision = patch_handler
        .find("currentRevision = revision")
        .expect("advance revision after successful patch application");
    assert!(
        prepared < committed && committed < rejected_patch && rejected_patch < advanced_revision,
        "Android must prepare, commit, and only then acknowledge a delta"
    );
    assert!(patch_handler.contains("onMainAndWait {"));
    assert!(patch_handler[rejected_patch..advanced_revision].contains("requestSnapshot(output)"));

    let ios_patch_handler = ios_protocol
        .split_once("case let .delta(update):")
        .expect("find iOS typed delta handler")
        .1;
    let ios_install = ios_patch_handler
        .find("store.installPatchedModule(")
        .expect("install the prepared iOS module");
    let ios_revision = ios_patch_handler
        .find("currentRevision = revision")
        .expect("advance iOS revision after installing the delta");
    assert!(
        ios_install < ios_revision,
        "iOS must validate and install a delta before advancing its revision"
    );
    assert!(ios_patch_handler.contains("requestFullModule()"));

    assert!(!android_patch.contains("operation.optJSONArray(\"path\")"));
    assert!(!android_patch.contains("path.opt(segmentIndex) as? String"));
    assert!(
        !android_state.contains("JSONObject(root.toString())")
            && !android_patch.contains("JSONObject(base.toString())"),
        "an ordinary Android patch must not serialize and reparse the full Dev IR module"
    );
    assert!(android_protocol.contains("var retryDelayMs = 50L"));
    assert!(android_protocol.contains("Thread.sleep(retryDelayMs)"));
    assert!(!android_protocol.contains("Thread.sleep(1_000)"));
    assert!(ios_protocol.contains("var retryDelayNanoseconds: UInt64 = 50_000_000"));
    assert!(ios_protocol.contains("Task.sleep(nanoseconds: retryDelayNanoseconds)"));
    assert!(!ios_protocol.contains("Task.sleep(for: .seconds(1))"));
}

#[test]
fn android_fast_list_rows_use_one_native_primitive_in_aot_and_devruntime() {
    let count = Expr::Number {
        raw: "2".to_owned(),
        ty: NumericType::Int32,
    };
    let row = |value: &str| Node::Text {
        value: Expr::String(value.to_owned()),
        style: nexa_ir::TextStyle::default(),
    };
    let module = empty_module(vec![Node::FastList {
        plan: Box::new(ListPlan::Count {
            count,
            common: ListCommon {
                axis: ListAxis::Vertical,
                show_dividers: true,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                reverse_layout: false,
                page_snap: false,
                item_extent: Some(72.0),
                index: "index".to_owned(),
                key: None,
                scroll_enabled: None,
                children: vec![row("Task title"), row("Task details")],
                on_end_reached: None,
                on_scroll: None,
                on_scroll_begin_drag: None,
                on_move: None,
                swipe_actions: Some(nexa_ir::FastListSwipeActions {
                    edge: nexa_ir::FastListSwipeEdge::Leading,
                    allows_full_swipe: true,
                    children: vec![Node::Button {
                        label: Expr::String("Delete".to_owned()),
                        icon: Some(nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec::system(
                            nexa_ir::SystemIcon::Shared("delete".to_owned()),
                        )))),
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
                }),
                sticky_header: None,
                refresh: None,
                scroll_position: None,
                component_ref: None,
                gap: PropertyValue::Static(4.0),
            },
        }),
    }]);
    let aot = KotlinBackend.generate(&module);
    let keyed_aot = KotlinBackend.generate(&keyed_fast_list_module(false));
    let (dev_host, _) =
        KotlinBackend.generate_for_dev_with_project_features(&empty_module(Vec::new()));
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime list renderer");
    let reorder_helper =
        fs::read_to_string(root.join("../../runtime/android/NexaFastListReorder.kt"))
            .expect("read shared Compose reorder helper");
    let swipe_helper = fs::read_to_string(root.join("../../runtime/android/NexaFastListSwipe.kt"))
        .expect("read shared Compose swipe helper");
    let kotlin_primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-kotlin/src/generator/mod.rs"))
            .expect("read shared Android pager primitive");
    let page_pager_primitive = section(
        &kotlin_primitives,
        "// nexa-codegen: NexaPagePagerPrimitive",
        "const NEXA_APP_BOTTOM_BAR_PRIMITIVE",
    );

    assert!(aot.contains("NexaFastListRowPrimitive("));
    assert!(aot.contains("minHeight = androidx.compose.ui.unit.Dp(52.toFloat())"));
    assert!(aot.contains("verticalArrangement: androidx.compose.foundation.layout.Arrangement.Vertical = androidx.compose.foundation.layout.Arrangement.Center"));
    assert!(aot.contains("NexaNativeListDividerPrimitive()"));
    assert!(aot.contains("Modifier.fillMaxWidth().height(72.dp)"));
    assert!(aot.contains("verticalArrangement = Arrangement.spacedBy(4.dp)"));
    assert!(
        aot.lines()
            .any(|line| line.contains("NexaFastListRowPrimitive(")
                && line.contains("Modifier.fillMaxWidth().height(72.dp)")),
        "fixed vertical rows must retain their extent on the shared native primitive"
    );
    assert!(aot.contains("NexaFastListSwipePrimitive("));
    assert!(aot.contains("resetKey = (2).coerceAtLeast(0)"));
    assert!(!aot.contains("onEndToStart = {"));
    assert!(aot.contains("val corner = androidx.compose.ui.unit.Dp(0.toFloat())"));
    assert!(aot.contains("vertical = androidx.compose.ui.unit.Dp(16.toFloat())"));
    assert!(keyed_aot.contains("key = { itemPosition ->"));
    assert!(dev_host.contains("internal fun NexaFastListRowPrimitive("));
    assert!(dev_host.contains("minHeight = androidx.compose.ui.unit.Dp(52.toFloat())"));
    assert!(dev_host.contains("verticalArrangement: androidx.compose.foundation.layout.Arrangement.Vertical = androidx.compose.foundation.layout.Arrangement.Center"));
    assert!(
        dev_host.contains(
            "verticalArrangement = androidx.compose.foundation.layout.Arrangement.Center"
        )
    );
    assert!(dev_host.contains("internal fun NexaFastListDividerPrimitive()"));
    assert!(swipe_helper.contains("internal fun NexaFastListSwipePrimitive("));
    assert!(swipe_helper.contains("androidx.compose.runtime.remember(resetKey, edge)"));
    assert!(
        swipe_helper.contains("androidx.compose.runtime.LaunchedEffect(state, allowsFullSwipe)")
    );
    assert!(swipe_helper.contains("rememberUpdatedState(onFullSwipe)"));
    assert!(swipe_helper.contains("state.animateTo(NexaFastListSwipePosition.Closed)"));
    assert!(renderer.contains("resetKey = count"));
    assert!(swipe_helper.contains("LocalNexaFastListSwipePagerLock"));
    assert!(swipe_helper.contains("pagerLock.value = true"));
    assert!(swipe_helper.contains("pagerLock.value = false"));
    assert!(renderer.contains("NexaFastListSwipeGroup(content = listContent)"));
    assert!(aot.contains("NexaFastListSwipeGroup {"));
    assert!(!swipe_helper.contains("onEndToStart: () -> Unit"));
    assert!(dev_host.contains("val corner = androidx.compose.ui.unit.Dp(0.toFloat())"));
    assert!(dev_host.contains("vertical = androidx.compose.ui.unit.Dp(16.toFloat())"));
    assert!(renderer.contains("NexaFastListRowPrimitive("));
    assert!(renderer.contains("verticalArrangement = if (pageSnap && axis == \"Vertical\")"));
    assert!(renderer.contains("NexaFastListDividerPrimitive()"));
    assert!(renderer.contains("rowNodes.length() > 1 ||"));
    for axis in ["Grid", "AdaptiveGrid", "Masonry"] {
        assert!(renderer.contains(&format!(r#"axis == "{axis}""#)));
    }
    assert!(renderer.contains("NexaFastListSwipePrimitive("));
    assert!(renderer.contains("if (swipeActions != null)"));
    assert!(renderer.contains("edge = swipeEdge"));
    assert!(renderer.contains("allowsFullSwipe = swipeAllowsFullSwipe"));
    assert!(page_pager_primitive.contains("userScrollEnabled = !swipeRowGestureActive.value"));
    assert!(
        page_pager_primitive
            .contains("LocalNexaFastListSwipePagerLock provides swipeRowGestureActive")
    );
    assert!(
        renderer
            .contains("val rowModifier = (if (reorderableItem) Modifier else itemParentModifier)")
    );
    assert!(renderer.contains("NexaFastListReorderableItem("));
    assert!(renderer.contains("val reorderState = if (onMove != null)"));
    assert!(renderer.contains("reorderState = reorderState,"));
    assert!(!renderer.contains("awaitFirstDown("));
    assert!(!renderer.contains("withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis)"));
    assert!(reorder_helper.contains("detectDragGesturesAfterLongPress("));
    assert!(reorder_helper.contains("val activeIndex = mutableIntStateOf(-1)"));
    assert!(reorder_helper.contains("val dragOffset = mutableFloatStateOf(0f)"));
    assert!(reorder_helper.contains("change.consume()"));
    assert!(reorder_helper.contains("listState.layoutInfo.visibleItemsInfo"));
    assert!(!reorder_helper.contains("awaitEachGesture"));
    assert!(!reorder_helper.contains("awaitFirstDown"));
    assert!(!renderer.contains("rowExtentPx"));
    assert!(renderer.contains("(nexaDevNumberExpression(options.opt(\"gap\"), store, locals, scope) ?: 0f).coerceAtLeast(0f).dp"));
    assert!(renderer.contains("options?.opt(\"scroll_enabled\")"));
    assert!(renderer.contains("userScrollEnabled = scrollEnabled &&"));
    assert!(renderer.contains("verticalArrangement = Arrangement.spacedBy(gap)"));
    assert!(renderer.contains("val keyExpression = options?.opt(\"key\")"));
    assert!(renderer.contains("VerticalPager("));
    assert!(renderer.contains("if (animateStableRows)"));
    assert!(
        renderer.contains("placementSpec = if ((reorderState?.activeIndex?.intValue ?: -1) < 0)")
    );
    assert!(
        renderer.contains(
            "androidx.compose.animation.core.spring<androidx.compose.ui.unit.IntOffset>()"
        )
    );
    assert!(
        renderer
            .contains("store.evaluate(expression, listRowLocals(itemIndex, sectionIndex), scope)")
    );
    assert!(renderer.contains("stableRowKey(itemIndex)"));
    assert!(renderer.contains("RenderChildren(swipeActions, module, store, rowLocals, scope)"));

    let empty_release = KotlinBackend.generate(&empty_module(Vec::new()));
    assert!(!empty_release.contains("internal fun NexaFastListRowPrimitive("));
}

#[test]
fn android_adaptive_grid_centers_single_child_rows_in_aot_and_devruntime() {
    let module = empty_module(vec![Node::FastList {
        plan: Box::new(ListPlan::Count {
            count: Expr::Number {
                raw: "14".to_owned(),
                ty: NumericType::Int32,
            },
            common: ListCommon {
                axis: ListAxis::AutoGrid {
                    min_cell_width: 160,
                },
                show_dividers: true,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                reverse_layout: false,
                page_snap: false,
                item_extent: Some(92.0),
                index: "index".to_owned(),
                key: None,
                scroll_enabled: None,
                children: vec![Node::Text {
                    value: Expr::String("Adaptive grid item".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                }],
                on_end_reached: None,
                on_scroll: None,
                on_scroll_begin_drag: None,
                on_move: None,
                swipe_actions: None,
                sticky_header: None,
                refresh: None,
                scroll_position: None,
                component_ref: None,
                gap: PropertyValue::Static(4.0),
            },
        }),
    }]);
    let aot = KotlinBackend.generate(&module);
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime list renderer");

    assert!(aot.contains("GridCells.Adaptive(minSize = 160.dp)"));
    assert!(aot.contains("horizontalAlignment = Alignment.CenterHorizontally"));
    assert!(renderer.contains(r#"axis == "AdaptiveGrid""#));
}

#[test]
fn android_devruntime_reverse_list_does_not_reverse_row_data_twice() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime list renderer");

    assert!(renderer.contains("reverseLayout = reverseLayout"));
    assert!(renderer.contains("stableRowKey(itemPosition)"));
    assert!(renderer.contains(
        "renderItem(itemPosition, axis, rowParentModifier, listState, null, itemPosition)"
    ));
    assert!(renderer.contains("if (stickyHeaderOffset == 0) {\n                                listState.firstVisibleItemIndex"));
    assert!(renderer.contains("nexaScrollReversedListFromTop(listState, count, offset, animated)"));
    assert!(
        !renderer.contains(
            "val itemIndex = if (reverseLayout) count - 1 - itemPosition else itemPosition"
        )
    );
}

#[test]
fn divider_preferences_reach_dev_ir_and_both_runtime_renderers() {
    let text = |value: &str| Node::Text {
        value: Expr::String(value.to_owned()),
        style: nexa_ir::TextStyle::default(),
    };
    let module = empty_module(vec![
        Node::Form {
            show_dividers: false,
            hide_horizontal_scrollbar: false,
            hide_vertical_scrollbar: false,
            background: Some(nexa_ir::ColorExpression::Static(
                nexa_ir::ColorValue::Static(nexa_ir::Color {
                    red: 250,
                    green: 250,
                    blue: 250,
                    alpha: 255,
                }),
            )),
            children: vec![Node::FormSection {
                title: Some(Expr::String("Quiet settings".to_owned())),
                footer: None,
                show_dividers: None,
                background: Some(nexa_ir::ColorExpression::Static(
                    nexa_ir::ColorValue::Static(nexa_ir::Color {
                        red: 255,
                        green: 255,
                        blue: 255,
                        alpha: 255,
                    }),
                )),
                children: vec![text("First row"), text("Second row")],
            }],
        },
        Node::FastList {
            plan: Box::new(ListPlan::Count {
                count: Expr::Number {
                    raw: "2".to_owned(),
                    ty: NumericType::Int32,
                },
                common: ListCommon {
                    axis: ListAxis::Vertical,
                    show_dividers: false,
                    hide_horizontal_scrollbar: false,
                    hide_vertical_scrollbar: false,
                    reverse_layout: false,
                    page_snap: false,
                    item_extent: None,
                    gap: PropertyValue::Static(0.0),
                    scroll_enabled: None,
                    index: "index".to_owned(),
                    key: None,
                    children: vec![text("First task"), text("Second task")],
                    on_end_reached: None,
                    on_scroll: None,
                    on_scroll_begin_drag: None,
                    on_move: None,
                    swipe_actions: None,
                    sticky_header: None,
                    refresh: None,
                    scroll_position: None,
                    component_ref: None,
                },
            }),
        },
    ]);
    let dev_module = nexa_dev_ir::lower(&module, "divider-options");
    let payload = serde_json::to_value(&dev_module.module).expect("Dev IR serializes");
    assert_eq!(payload["body"][0]["Form"]["show_dividers"], false);
    assert_eq!(
        payload["body"][0]["Form"]["background"]["Static"]["Static"]["red"],
        250
    );
    assert_eq!(
        payload["body"][0]["Form"]["children"][0]["FormSection"]["show_dividers"],
        serde_json::Value::Null,
    );
    assert_eq!(
        payload["body"][0]["Form"]["children"][0]["FormSection"]["background"]["Static"]["Static"]
            ["red"],
        255,
    );
    assert_eq!(
        payload["body"][1]["FastList"]["plan"]["Count"]["common"]["show_dividers"],
        false,
    );

    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");
    for marker in [
        "fields[\"show_dividers\"] as? Bool ?? true",
        "fields[\"show_dividers\"] as? Bool ?? formShowDividers",
        "nexaDevColorExpression(fields[\"background\"], isDark: colorScheme == .dark, store: store, locals: locals, scope: scope)",
        "showDividers: showDividers",
        "options[\"show_dividers\"] as? Bool ?? true",
    ] {
        assert!(swift.contains(marker), "iOS DevRuntime is missing {marker}");
    }
    for marker in [
        "fields.optBoolean(\"show_dividers\", true)",
        "rawShowDividers == null || rawShowDividers == JSONObject.NULL",
        "nexaDevColorExpression(fields.opt(\"background\"), isSystemInDarkTheme(), store, locals, scope)",
        "if (showDividers && index + 1 < children.length())",
        "options?.optBoolean(\"show_dividers\", true) ?: true",
        "if (showDividers && itemPosition + 1 < count)",
    ] {
        assert!(
            kotlin.contains(marker),
            "Android DevRuntime is missing {marker}"
        );
    }
}

#[test]
fn ios_fast_list_uses_the_same_uikit_primitive_in_aot_and_devruntime() {
    let module = empty_module(vec![Node::FastList {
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
                page_snap: false,
                item_extent: Some(64.0),
                index: "index".to_owned(),
                key: None,
                scroll_enabled: None,
                children: vec![Node::Text {
                    value: Expr::String("AOT and DevRuntime row".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                }],
                on_end_reached: None,
                on_scroll: None,
                on_scroll_begin_drag: None,
                on_move: None,
                swipe_actions: None,
                sticky_header: None,
                refresh: None,
                scroll_position: None,
                component_ref: None,
                gap: PropertyValue::Static(4.0),
            },
        }),
    }]);
    let aot = SwiftBackend.generate(&module);
    let keyed_action_aot = SwiftBackend.generate(&keyed_fast_list_module(true));
    let dev_host = SwiftBackend.generate_for_dev(&empty_module(Vec::new()));
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime list renderer");

    assert!(aot.contains("NexaFastListPrimitive(rowCount:"));
    assert!(
        aot.contains("func NexaFastListPrimitive<RowContent: View"),
        "iOS AOT FastList must keep its row content statically typed"
    );
    assert!(
        !aot.contains("AnyView"),
        "iOS AOT FastList output must not erase the row view type"
    );
    assert!(
        !keyed_action_aot.contains("AnyView"),
        "iOS AOT keyed FastList rows must not erase the row view type"
    );
    assert!(aot.contains(
        ".frame(\n                    minHeight: pageSnap ? nil : (rowHeight ?? CGFloat(52)),"
    ));
    assert!(aot.contains("spacing: 4"));
    assert!(keyed_action_aot.contains("NexaIdentifiedListRows(count:"));
    assert!(!keyed_action_aot.contains("NexaIdentifiedListRow(id: AnyHashable("));
    assert!(
        dev_host.contains("func NexaFastListPrimitive<RowContent: View, HeaderContent: View>(")
    );
    assert!(dev_host.contains(
        ".frame(\n                    minHeight: pageSnap ? nil : (rowHeight ?? CGFloat(52)),"
    ));
    assert!(dev_host.contains("layout.estimatedItemSize = nexaFastHorizontalEstimatedItemSize("));
    assert!(dev_host.contains("maxHeight: itemExtent"));
    assert!(dev_host.contains(".fixedSize(horizontal: true, vertical: false)"));
    assert!(renderer.contains("NexaFastListPrimitive("));
    assert!(renderer.contains(
        "nexaDevDoubleProperty(options[\"gap\"], store: store, locals: locals, scope: scope) ?? 0"
    ));
    assert!(renderer.contains("options[\"scroll_enabled\"]"));
    assert!(renderer.contains("scrollEnabled: scrollEnabled"));
    assert!(renderer.contains("spacing: CGFloat(spacing)"));
    assert!(renderer.contains("} else if case .vertical = axis, sectionCounts == nil {"));
    assert!(renderer.contains("let rowKey: ((Int, Int, Int) -> AnyHashable)?"));
    assert!(renderer.contains("ForEach(identifiedRows(count: count))"));
    assert!(renderer.contains("rowKey: rowKey.map"));
    assert!(renderer.contains("private func nativeRow(_ item: NexaDevFastListRow)"));
    assert!(renderer.contains("prioritizeSwipeActions: swipeActions != nil"));
    assert!(renderer.contains(".onMove(perform: onMove)"));
    assert!(renderer.contains(".moveDisabled(!moveEnabled)"));
    assert!(!renderer.contains("reorderIndex:"));
    assert!(!renderer.contains("onReorder:"));
    assert_eq!(
        renderer.matches("nativeRow(item)").count(),
        4,
        "all native-list branches must share the row wrapper"
    );
    for declaration in [
        "func NexaFastHorizontalListPrimitive<RowContent: View>(",
        "func NexaFastGridListPrimitive<RowContent: View>(",
        "func NexaFastSectionedListPrimitive<RowContent: View, HeaderContent: View>(",
        "struct NexaNativeListPrimitive<Content: View>",
    ] {
        assert!(
            dev_host.contains(declaration),
            "Dev host omitted {declaration}"
        );
    }
    for call in [
        "NexaFastHorizontalListPrimitive(",
        "NexaFastGridListPrimitive(",
        "NexaFastSectionedListPrimitive(",
        "NexaNativeListPrimitive(",
    ] {
        assert!(renderer.contains(call), "DevRuntime omitted {call}");
    }
    let masonry_branch = renderer
        .split_once("} else if case let .masonry(columns) = axis, sectionCounts == nil {")
        .expect("find iOS DevRuntime masonry FastList branch")
        .1
        .split_once("} else if case .vertical = axis, let sectionCounts, let sectionOffsets {")
        .expect("find end of iOS DevRuntime masonry FastList branch")
        .0;
    let masonry_argument = masonry_branch
        .find("masonry: true,")
        .expect("masonry branch must pass the masonry argument");
    let scroll_position_argument = masonry_branch
        .find("scrollPosition: scrollPosition.map(Int32.init),")
        .expect("masonry branch must pass the controlled scroll position");
    assert!(
        masonry_argument < scroll_position_argument,
        "DevRuntime argument order must match NexaFastGridListPrimitive's Swift declaration"
    );
    assert!(dev_host.contains("NexaFastListSwipePagerGestureBridge"));
    assert!(dev_host.contains("override func layoutSubviews()"));
    assert!(dev_host.contains("rowSwipeRecognizer = UIPanGestureRecognizer()"));
    assert!(dev_host.contains("return abs(translation.x) > abs(translation.y)"));
    assert!(dev_host.contains("scrollView.isPagingEnabled"));
    assert!(dev_host.contains("scrollView.contentSize.width > scrollView.bounds.width + 1"));
    assert!(dev_host.contains("scrollView.contentSize.height <= scrollView.bounds.height + 1"));
    assert!(dev_host.contains("shouldRecognizeSimultaneouslyWith otherGestureRecognizer"));
    assert!(!dev_host.contains("localizedCaseInsensitiveContains(\"SwipeAction\")"));
    assert!(
        dev_host
            .contains("pagerScrollView.panGestureRecognizer.require(toFail: rowSwipeRecognizer)")
    );
    assert!(!dev_host.contains("swipeIntentRecognizer"));
    assert!(renderer.contains("options[\"swipe_actions\"]"));
    assert!(renderer.contains("swipeActions: swipeActionNodes.map"));
    assert!(renderer.contains("NexaDevFastListSwipeActionContent("));
    assert!(
        !renderer.contains("case \"Borderless\": baseButton.buttonStyle(.borderless)"),
        "DevRuntime must leave swipe-action ButtonStyle to SwiftUI so native swipe gestures remain active"
    );
    assert!(renderer.contains("private func nativeRow(_ item: NexaDevFastListRow)"));
    assert!(
        renderer.contains(
            "content.swipeActions(edge: swipeEdge, allowsFullSwipe: swipeAllowsFullSwipe)"
        )
    );
    assert!(
        !renderer.contains("row.swipeActions(edge: .trailing)"),
        "iOS DevRuntime must attach swipe actions to the native List row, as AOT does"
    );

    let empty_release = SwiftBackend.generate(&empty_module(Vec::new()));
    assert!(!empty_release.contains("func NexaFastListPrimitive<"));

    let swipe_actions_aot = SwiftBackend.generate(&empty_module(vec![Node::FastList {
        plan: Box::new(ListPlan::Count {
            count: Expr::Number {
                raw: "1".to_owned(),
                ty: NumericType::Int32,
            },
            common: ListCommon {
                axis: ListAxis::Vertical,
                show_dividers: true,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                reverse_layout: false,
                page_snap: false,
                item_extent: None,
                index: "index".to_owned(),
                key: None,
                scroll_enabled: None,
                children: vec![Node::Text {
                    value: Expr::String("Task".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                }],
                on_end_reached: None,
                on_scroll: None,
                on_scroll_begin_drag: None,
                on_move: None,
                swipe_actions: Some(nexa_ir::FastListSwipeActions {
                    edge: nexa_ir::FastListSwipeEdge::Leading,
                    allows_full_swipe: true,
                    children: vec![Node::Button {
                        label: Expr::String("Delete".to_owned()),
                        icon: Some(nexa_ir::Expr::Icon(Box::new(nexa_ir::IconSpec::system(
                            nexa_ir::SystemIcon::Shared("delete".to_owned()),
                        )))),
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
                }),
                sticky_header: None,
                refresh: None,
                scroll_position: None,
                component_ref: None,
                gap: PropertyValue::Static(0.0),
            },
        }),
    }]));
    assert!(swipe_actions_aot.contains(
        "NexaNativeListPrimitive(scrollEnabled: true, hideHorizontalScrollbar: false, hideVerticalScrollbar: false,"
    ));
    assert!(swipe_actions_aot.contains(
        "NexaNativeListRowPrimitive(position: listPosition, showDividers: true, prioritizeSwipeActions: true) {"
    ));
    assert!(swipe_actions_aot.contains("rowSwipeRecognizer = UIPanGestureRecognizer()"));
    assert!(swipe_actions_aot.contains("return abs(translation.x) > abs(translation.y)"));
    assert!(swipe_actions_aot.contains("override func layoutSubviews()"));
    assert!(swipe_actions_aot.contains("shouldRecognizeSimultaneouslyWith otherGestureRecognizer"));
    assert!(
        swipe_actions_aot
            .contains("pagerScrollView.panGestureRecognizer.require(toFail: rowSwipeRecognizer)")
    );
    assert!(swipe_actions_aot.contains(".swipeActions(edge: .leading, allowsFullSwipe: true)"));
    let swipe_actions = swipe_actions_aot
        .split(".swipeActions(edge: .leading, allowsFullSwipe: true) {")
        .nth(1)
        .expect("AOT row emits native swipe action content");
    assert!(swipe_actions.contains("Button(action: {"));
    assert!(
        !swipe_actions.contains(".buttonStyle("),
        "SwiftUI owns the system swipe-action button style"
    );
    assert!(!swipe_actions.contains("NexaButtonPrimitive("));
}

#[test]
fn action_enabled_fast_list_container_keeps_full_width_and_row_insets() {
    let action_list = keyed_fast_list_module(true);
    let android_aot = KotlinBackend.generate(&action_list);
    let android_dev = KotlinBackend
        .generate_for_dev_with_project_features(&empty_module(Vec::new()))
        .0;
    let ios_aot = SwiftBackend.generate(&action_list);
    let ios_dev = SwiftBackend.generate_for_dev(&empty_module(Vec::new()));

    for (label, source) in [
        ("Android AOT", android_aot.as_str()),
        ("Android DevRuntime", android_dev.as_str()),
    ] {
        assert!(
            source.contains("horizontal = androidx.compose.ui.unit.Dp(0.toFloat())"),
            "{label} must keep the native list container horizontally edge-to-edge"
        );
        assert!(
            source.contains("horizontal = androidx.compose.ui.unit.Dp(16.toFloat())"),
            "{label} must retain the native row's content inset"
        );
    }

    for (label, source) in [
        ("iOS AOT", ios_aot.as_str()),
        ("iOS DevRuntime", ios_dev.as_str()),
    ] {
        assert!(
            source.contains("CGFloat(0),\n                for: .scrollContent"),
            "{label} must remove horizontal inset from the native list container"
        );
        assert!(
            source.contains("leading: CGFloat(16)") && source.contains("trailing: CGFloat(16)"),
            "{label} must retain the native row's content inset"
        );
    }
}

#[test]
fn horizontal_fast_list_row_height_does_not_constrain_width_in_android() {
    let module = empty_module(vec![Node::FastList {
        plan: Box::new(ListPlan::Count {
            count: Expr::Number {
                raw: "4".to_owned(),
                ty: NumericType::Int32,
            },
            common: ListCommon {
                axis: ListAxis::Horizontal,
                show_dividers: true,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                reverse_layout: false,
                page_snap: false,
                item_extent: Some(96.0),
                index: "index".to_owned(),
                key: None,
                scroll_enabled: None,
                children: vec![Node::Text {
                    value: Expr::String("Horizontal row".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                }],
                on_end_reached: None,
                on_scroll: None,
                on_scroll_begin_drag: None,
                on_move: None,
                swipe_actions: None,
                sticky_header: None,
                refresh: None,
                scroll_position: None,
                component_ref: None,
                gap: PropertyValue::Static(12.0),
            },
        }),
    }]);
    let android_aot = KotlinBackend.generate(&module);
    assert!(android_aot.contains("NexaFastListRowPrimitive(modifier = Modifier.height(96.dp)"));
    assert!(!android_aot.contains("Modifier.width(96.dp).height(96.dp)"));

    let (root, _) = fixture();
    let android_dev_runtime =
        fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
            .expect("read Android DevRuntime list renderer");
    assert!(
        android_dev_runtime
            .contains("\"Horizontal\" -> extent?.let { Modifier.height(it) } ?: Modifier")
    );
    assert!(
        !android_dev_runtime.contains(
            "\"Horizontal\" -> extent?.let { Modifier.width(it).height(it) } ?: Modifier"
        )
    );
}

#[test]
fn fast_list_dev_scroll_callbacks_defer_updates_and_fire_only_at_the_final_row() {
    let (root, _) = fixture();
    let android = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime list renderer");
    let android_state = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android DevRuntime state store");
    let ios = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime list renderer");
    let ios_state = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS DevRuntime state store");

    assert!(
        android.contains("var lastReportedScrollPosition by remember { mutableIntStateOf(-1) }")
    );
    assert!(android.contains("import androidx.compose.runtime.saveable.rememberSaveable\n"));
    assert!(android.contains("rememberSaveable(count) { mutableStateOf(false) }"));
    assert!(android.contains("val tabStateHolder = rememberSaveableStateHolder()"));
    assert!(
        android.contains("tabStateHolder.SaveableStateProvider(key = \"nexa-tab-$activeIndex\")")
    );
    assert!(android.contains("if (!isInitialPosition && onScroll != null"));
    let end_only_observer = android
        .split_once("if (onEndReached != null && count > 0) {")
        .expect("find the end-only observer")
        .1
        .split_once("private fun nexaDevLeadingVisibleDataItemIndex")
        .expect("find the geometry helper after the observer")
        .0;
    assert!(end_only_observer.contains("currentEndReached.value()"));
    assert!(!end_only_observer.contains("currentReadLeading"));
    assert!(end_only_observer.contains("if (!wasAtEnd) currentEndReached.value()"));
    assert!(end_only_observer.contains("wasAtEnd = true"));
    assert!(end_only_observer.contains("wasAtEnd = false"));
    assert!(android.contains("private fun nexaDevLeadingVisibleDataItemIndex("));
    assert!(android.contains("nexaDevLeadingVisibleDataItemIndex("));
    assert!(android.contains("return nexaLeadingVisibleDataItemIndex("));
    let scroll_observation =
        include_str!("../../nexa-backend-kotlin/src/generator/components/list_observation.kt");
    assert!(
        scroll_observation.contains("internal inline fun <Item> nexaLeadingVisibleDataItemIndex(")
    );
    assert!(scroll_observation.contains("while (position < visibleItems.size)"));
    assert!(
        scroll_observation.contains("end <= viewportStartOffset || offset >= viewportEndOffset")
    );
    assert!(
        android
            .contains("stickyHeaderOffset, layout.viewportStartOffset, layout.viewportEndOffset,")
    );
    assert!(android.contains("viewportStartOffset: Int,\n    viewportEndOffset: Int,"));
    assert!(
        scroll_observation
            .contains("if (end <= viewportStartOffset || start >= viewportEndOffset) continue")
    );
    assert!(android.contains(
        "val requestedLayoutPosition = if (stickyHeaderOffset > 0 && requestedIndex == 0) {"
    ));
    assert!(
        scroll_observation.contains("hasStickyHeader && offset < stickyEnd && end > stickyStart")
    );
    assert!(android.contains("nexaListEndIsVisible("));
    assert!(android.contains("store.setScrollPositionFromNative("));
    assert!(android.contains("expectedCommandRevision = scrollPositionCommandRevision,"));
    assert!(android.contains(
        "store.stateCommandRevision(scrollPositionName, scope) == scrollPositionCommandRevision"
    ));
    assert!(android.contains("LaunchedEffect(listState, scrollPositionCommandRevision, count)"));
    assert!(android_state.contains(
        "if (!declaration.optBoolean(\"mutable\")) {\n                    resolved[name] = values[identity] ?: JSONObject.NULL"
    ));

    let ios_fast_list = ios
        .split_once("struct NexaDevFastList<")
        .expect("find the iOS DevRuntime FastList")
        .1
        .split_once("private struct NexaDevScopedRevisionView")
        .expect("find the end of the iOS DevRuntime FastList")
        .0;
    assert!(!ios_fast_list.contains("GeometryReader"));
    assert!(!ios_fast_list.contains("ScrollViewReader"));
    assert!(ios_fast_list.contains("onEndReached: onEndReached"));
    assert!(ios_fast_list.contains("onScrollBeginDrag: onScrollBeginDrag"));
    assert!(!ios.contains("store.claimFastListEndReached("));
    assert!(ios.contains("store.pagePagerRestoreRevision(forState: state, scope: scope)"));
    assert!(ios.contains(".environment(\\.nexaDevPageRestoreRevision, restoreRevision)"));
    assert!(ios_state.contains("stateCommandRevisions[storageKey, default: 0] += 1"));
    assert!(ios_state.contains("func setScrollPositionFromNative("));
    assert!(ios_state.contains("== expectedCommandRevision else { return }"));
    assert!(ios.contains("let scrollPositionCommandRevision = scrollPositionName.map {"));
    assert!(ios.contains("store.setScrollPositionFromNative("));
}

#[test]
fn fast_list_refs_are_the_only_scroll_command_path_in_both_devruntimes() {
    let (root, _) = fixture();
    let android = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android FastList renderer");
    let ios = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS FastList renderer");
    let android_native =
        fs::read_to_string(root.join("../../runtime/android/NexaDevNativeApis.kt"))
            .expect("read Android DevRuntime native calls");
    let ios_native = fs::read_to_string(root.join("../../runtime/ios/NexaDevNativeApis.swift"))
        .expect("read iOS DevRuntime native calls");

    assert!(android.contains("private fun NexaDevBindFastListRef("));
    assert!(android.contains("    NexaBindFastListRef("));
    assert!(android.contains("scrollToIndex: suspend (Int, Boolean, Double) -> Unit"));
    assert!(android.contains("animateScrollBy(delta)"));
    assert!(android_native.contains("options[\"viewPosition\"]"));
    assert!(android_native.contains("options[\"animated\"]"));
    assert_eq!(
        android_native
            .matches("private fun nexaDevInvokeFastListRef(")
            .count(),
        1,
        "sync and async dispatch should share one typed FastList ref implementation"
    );
    assert_eq!(
        android_native.matches("reference.scrollToIndex(").count(),
        1,
        "FastList ref scroll operations should not be duplicated between dispatch paths"
    );
    assert_eq!(
        android_native
            .matches("return nexaDevInvokeFastListRef(reference, name, options)")
            .count(),
        2,
        "both sync and async dispatch should call the shared FastList ref implementation"
    );
    assert!(ios.contains("componentRef: componentRef"));
    assert!(
        ios_native
            .contains("viewPosition: (options[\"viewPosition\"] as? NSNumber)?.doubleValue ?? 0")
    );
    assert!(ios_native.contains("animated: (options[\"animated\"] as? Bool) ?? true"));
    for legacy in ["scroll_to_top", "scroll_to_end", "scroll_to_offset"] {
        assert!(!android.contains(legacy), "Android retained {legacy}");
        assert!(!ios.contains(legacy), "iOS retained {legacy}");
    }
    assert!(!android.contains("NexaDevApplyFastListScrollCommands("));
    assert!(!ios.contains("NexaFastListCommands"));
}

#[test]
fn network_upload_passes_the_shared_request_options_in_both_devruntimes() {
    let (root, _) = fixture();
    let android = fs::read_to_string(root.join("../../runtime/android/NexaDevNativeApis.kt"))
        .expect("read Android DevRuntime network adapter");
    let ios = fs::read_to_string(root.join("../../runtime/ios/NexaDevNativeApis.swift"))
        .expect("read iOS DevRuntime network adapter");

    for (platform, source, markers) in [
        (
            "iOS",
            ios.as_str(),
            [
                "fields: rawFields,\n                headers: headers",
                "timeout: timeout",
                "followRedirects: followRedirects",
                "maxResponseBytes: maxResponseBytes",
                "certificatePins: pins",
            ],
        ),
        (
            "Android",
            android.as_str(),
            [
                "fields = fields,\n            headers = headers",
                "timeout = timeout",
                "followRedirects = followRedirects",
                "maxResponseBytes = maxResponseBytes",
                "certificatePins = pins",
            ],
        ),
    ] {
        for marker in markers {
            assert!(
                source.contains(marker),
                "{platform} DevRuntime upload adapter is missing {marker}"
            );
        }
    }
}

#[test]
fn fast_list_parity_sample_keeps_reverse_and_callback_positions_independent() {
    use nexa_syntax::ast::{ChildBody, Expr, Node};

    fn find_fast_list(nodes: &[Node]) -> Option<&nexa_syntax::ast::ComponentInvocation> {
        for node in nodes {
            let Node::ComponentInvocation(invocation) = node else {
                continue;
            };
            if invocation.name == "FastList" {
                return Some(invocation);
            }
            if let ChildBody::Nodes(children) = &invocation.children
                && let Some(list) = find_fast_list(children)
            {
                return Some(list);
            }
        }
        None
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("../../examples/component-parity/App.nx"))
        .expect("read component parity app");
    let app = nexa_syntax::parse(&source).expect("parse component parity app");
    let screen = app
        .screens
        .iter()
        .find(|screen| screen.name == "FastListCases")
        .expect("find FastListCases screen");
    let pager = screen
        .body
        .iter()
        .find_map(|node| match node {
            Node::ComponentInvocation(invocation) if invocation.name == "PagePager" => {
                Some(invocation)
            }
            _ => None,
        })
        .expect("find FastList cases pager");
    let tabs = match &pager.children {
        ChildBody::Tabs(tabs) => tabs,
        _ => panic!("FastList cases pager must contain tabs"),
    };
    let scroll_position_for_tab = |tab_index: i32| {
        let tab = tabs
            .iter()
            .find(|tab| matches!(&tab.index, Expr::Number(value, _) if value == &tab_index.to_string()))
            .unwrap_or_else(|| panic!("find FastList parity tab {tab_index}"));
        let list = find_fast_list(&tab.children)
            .unwrap_or_else(|| panic!("tab {tab_index} must contain a FastList"));
        let position = list.arguments.get("scrollPosition");
        match position {
            Some(Expr::Name(state, _)) => state.as_str(),
            _ => panic!("tab {tab_index} FastList must use a named scroll-position state"),
        }
    };

    assert_eq!(scroll_position_for_tab(1), "reverseListPosition");
    assert_eq!(scroll_position_for_tab(7), "listPosition");
}

#[test]
fn development_button_defaults_match_on_both_platforms() {
    let (root, _) = fixture();
    let swift = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS renderer");
    let kotlin = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android renderer");

    assert!(swift.contains("NexaButtonPrimitive("));
    assert!(!swift.contains("AnyView"));
    assert!(!swift.contains("fullWidthButton"));
    assert!(!swift.contains("fullWidth:"));
    assert!(swift.contains("shape: shape,"));
    assert!(swift.contains("else { shape = .capsule }"));
    assert!(!kotlin.contains("NexaDevButtonPresentation.FormRow"));
    assert!(!kotlin.contains("leadingContent ="));
    assert!(kotlin.contains("shape = buttonShape,"));
    assert!(kotlin.contains(
        "fields.opt(NexaDevButtonProperty.STYLE)?.toString()?.takeIf { it.isNotBlank() && it != \"null\" }"
    ));
    assert!(kotlin.contains(
        "buttonPresentation == NexaDevButtonPresentation.ConfirmationAction && fields.isNull(NexaDevButtonProperty.STYLE)"
    ));
    let kotlin_primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-kotlin/src/generator/mod.rs"))
            .expect("read shared Kotlin button primitive");
    assert!(kotlin_primitives.contains(
        "val resolvedShape = shape ?: androidx.compose.foundation.shape.RoundedCornerShape(percent = 50)"
    ));
    assert!(kotlin_primitives.contains("style: String?,"));
    assert!(kotlin_primitives.contains(
        "val useNativeActionStyle = style == null && LocalNexaDialogActionButtons.current"
    ));
    assert!(kotlin_primitives.contains("LocalNexaInToolbar.current"));
    assert!(kotlin_primitives.contains("inToolbar -> \"Borderless\""));
    let swift_primitives =
        fs::read_to_string(root.join("../../crates/nexa-backend-swift/src/generator/mod.rs"))
            .expect("read shared Swift button primitive");
    assert!(swift_primitives.contains("@Environment(\\.nexaInToolbar) private var inToolbar"));
    assert!(swift_primitives.contains("style ?? (inToolbar ? .borderless : .borderedProminent)"));
}

#[test]
fn navigation_result_waiters_are_bound_to_the_popped_entry() {
    let swift_actions = include_str!("../../../runtime/ios/NexaDevActions.swift");
    let swift_state = include_str!("../../../runtime/ios/NexaDevState.swift");
    let async_actions = swift_actions
        .split_once("func performAsync(")
        .expect("find the iOS async action interpreter")
        .1
        .split_once("func performFunctionActions(")
        .expect("find the end of the iOS async action interpreter")
        .0;
    assert!(async_actions.contains(&shared_semantic_marker(async_actions, "tagged[\"Let\"]")));
    assert!(async_actions.contains(
        "actionLocals[name] = try await evaluateAsync(expression, locals: actionLocals, scope: scope)"
    ));
    assert!(swift_state.contains("pendingNavigationResults[route.entryId]"));
    assert!(
        swift_state.contains("completeNavigationResult(for: oldRoute.entryId, value: NSNull())")
    );

    let kotlin_state = include_str!("../../../runtime/android/NexaDevState.kt");
    let kotlin_navigation = include_str!("../../../runtime/android/NexaDevNavigation.kt");
    assert!(kotlin_state.contains("pendingNavigationResults[entry.id]"));
    assert!(
        kotlin_state.contains("Lifecycle.Event.ON_DESTROY) deferred.complete(JSONObject.NULL)")
    );
    assert!(
        kotlin_navigation
            .contains("store.clearNativeTasks(scope, preserveNavigationResultWaiters = true)")
    );
}

#[test]
fn ios_dev_toolbar_items_observe_their_screen_state_scope() {
    let renderer = include_str!("../../../runtime/ios/NexaDevRenderer.swift");
    let toolbar_item = renderer
        .split_once("private func toolbarItem(")
        .expect("find the scoped toolbar renderer")
        .1
        .split_once("private func applyViewSize<")
        .expect("find the end of the scoped toolbar renderer")
        .0;

    let dynamic_node = renderer
        .split_once("private struct NexaDevDynamicNode: View {")
        .expect("find the dynamic node renderer")
        .1
        .split_once("private func nodeContent(")
        .expect("find the end of the dynamic node renderer")
        .0;

    let toolbar_revision = renderer
        .split_once("private struct NexaDevToolbarRevisionView<Content: View>")
        .expect("find the toolbar-specific revision boundary")
        .1
        .split_once("private func nexaDevNodeContainsFastList(")
        .expect("find the end of the toolbar-specific revision boundary")
        .0;

    assert!(
        dynamic_node
            .contains("NexaDevToolbarRevisionView(revision: store.revisionObserver(for: scope))")
    );
    assert!(toolbar_item.contains("NexaDevDynamicNode("));
    assert!(toolbar_item.contains("isToolbarItem: true"));
    assert!(toolbar_item.contains("scope: scope"));
    assert!(toolbar_revision.contains("content().id(revision.revision)"));
    assert!(
        renderer.contains("toolbarItem(children[index], locals: locals, scope: scope, identity:")
    );
}

#[test]
fn ios_dev_navigation_title_tint_reaches_title_and_subtitle() {
    let renderer = include_str!("../../../runtime/ios/NexaDevRenderer.swift");
    let screen_renderer = renderer
        .split_once("private func titledContent<ScreenContent: View>(")
        .expect("find the iOS DevRuntime screen title renderer")
        .1
        .split_once("private func performRouteLifecycle(")
        .expect("find the end of the screen title renderer")
        .0;

    assert!(screen_renderer.contains("let titleTint = color(\"tint\")"));
    assert!(screen_renderer.contains("tint: titleTint"));

    let principal = renderer
        .split_once("private struct NexaDevScreenPrincipalStepModifier: ViewModifier {")
        .expect("find the principal title modifier")
        .1
        .split_once("private struct NexaDevScreenSearchTintStepModifier")
        .expect("find the end of the principal title modifier")
        .0;
    assert!(principal.contains(".foregroundStyle(tint ?? Color.primary)"));
    assert!(principal.contains(".foregroundStyle(tint?.opacity(0.72) ?? Color.secondary)"));

    let tint = renderer
        .split_once("private struct NexaDevScreenTintStepModifier: ViewModifier {")
        .expect("find the navigation tint modifier")
        .1
        .split_once("private struct NexaDevScreenToolbarsStepModifier")
        .expect("find the end of the navigation tint modifier")
        .0;
    assert!(tint.contains("content.tint(tint)"));
}

#[test]
fn android_dev_bottom_sheet_uses_shared_native_configuration_and_inline_content() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(renderer.contains("fields.optJSONArray(\"detents\")"));
    assert!(renderer.contains(
        "nexaDevNumberExpression(fields.opt(\"corner_radius\"), store, locals, scope)?.dp"
    ));
    assert!(renderer.contains("fields.optDouble(\"initial_detent\", defaultDetent.toDouble())"));
    assert!(renderer.contains(
        "nexaDevBoolProperty(fields.opt(\"allows_dismissal\"), store, locals, scope) ?: true"
    ));
    assert!(renderer.contains("fields.optJSONObject(\"background_color\")"));
    assert!(renderer.contains("NexaBottomSheetPrimitive("));
    assert!(renderer.contains("RenderChildren(children, module, store, locals, scope)"));
    assert!(!renderer.contains("nexaDevActiveSheetToolbarNodes"));
    assert!(!renderer.contains("nexaDevWithoutSheetToolbars"));
}

#[test]
fn ios_dev_layout_uses_uniform_shapes_for_uniform_corner_radii() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime renderer");

    assert!(renderer.contains(
        "} else if hasCornerRadius {\n            content.clipShape(RoundedRectangle(cornerRadius: cornerRadius))"
    ));
    assert!(
        renderer.contains("let shape = UnevenRoundedRectangle(cornerRadii: RectangleCornerRadii(")
    );
    assert!(
        renderer.contains(
            "let cornerRadiusValue = nexaDevNumberExpression(style[\"corner_radius\"], store: store, locals: locals, scope: scope)"
        )
    );
    assert!(renderer.contains(
        "let bottomCornerRadius = nexaDevNumberExpression(style[\"corner_radius_bottom\"], store: store, locals: locals, scope: scope)"
    ));
}

#[test]
fn android_dev_layout_preserves_fixed_child_corners_before_parent_cropping() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    let corner_clip = renderer
        .find("if (hasCornerRadius) modifier = modifier.clip(cornerShape)")
        .expect("rounded clip retains the fixed child bounds");
    let width = renderer
        .find("resolve(width)?.let { modifier = modifier.requiredWidth(it) }")
        .expect("layout width precedes corner styling");
    assert!(width < corner_clip);
    assert!(
        renderer.contains(
            "wrapContentHeight(LocalNexaLayoutOverflowAlignment.current, unbounded = true)"
        )
    );
}

#[test]
fn navigation_destinations_use_the_same_native_screen_shell_in_aot_and_devruntime() {
    let mut module = empty_module(vec![Node::NavigationStack {
        root: ScreenId(0),
        arguments: Vec::new(),
        show_navigation_bar: true,
        title_mode: nexa_ir::NavigationTitleMode::Inline,
        title_alignment: nexa_ir::NavigationTitleAlignment::Leading,
        transition: None,
        animation: None,
    }]);
    module.screens = vec![
        Screen {
            id: ScreenId(0),
            name: "Home".to_owned(),
            parameters: Vec::new(),
            return_type: None,
            states: Vec::new(),
            body: vec![Node::Text {
                value: Expr::String("Home screen".to_owned()),
                style: nexa_ir::TextStyle::default(),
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
            states: Vec::new(),
            body: vec![Node::Text {
                value: Expr::String("Task details".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
            status_bar: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_focus: None,
            on_blur: None,
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(Expr::String("Task Details".to_owned())),
                subtitle: None,
                mode: None,
                alignment: Some(nexa_ir::NavigationTitleAlignment::Leading),
                searchable: None,
                search_prompt: None,
                hide_back_button: PropertyValue::Static(false),
                back_title: None,
                background: None,
                tint: None,
                toolbars: Vec::new(),
                custom_content: Vec::new(),
            }),
        },
    ];
    module.states.push(nexa_ir::State {
        name: "canOpenDetails".to_owned(),
        ty: nexa_ir::Type::Bool,
        initial: Expr::Bool(true),
        mutable: true,
        derived: false,
    });
    module.screens[0].body.push(Node::NavigationLink {
        destination: ScreenId(1),
        arguments: Vec::new(),
        guard: Some(PropertyValue::Dynamic(Box::new(Expr::State(
            "canOpenDetails".to_owned(),
            nexa_ir::Type::Bool,
        )))),
        presentation: nexa_ir::NavigationPresentation::Card,
        detents: Vec::new(),
        transition: None,
        animation: None,
        children: vec![Node::Text {
            value: Expr::String("Open details".to_owned()),
            style: nexa_ir::TextStyle::default(),
        }],
    });

    let swift = SwiftBackend.generate(&module);
    let kotlin = KotlinBackend.generate(&module);
    let (root, _) = fixture();
    let swift_runtime = fs::read_to_string(root.join("../../runtime/ios/NexaDevRenderer.swift"))
        .expect("read iOS DevRuntime navigation renderer");
    let swift_state = fs::read_to_string(root.join("../../runtime/ios/NexaDevState.swift"))
        .expect("read iOS DevRuntime navigation state");
    let kotlin_runtime =
        fs::read_to_string(root.join("../../runtime/android/NexaDevNavigation.kt"))
            .expect("read Android DevRuntime navigation renderer");
    let kotlin_state = fs::read_to_string(root.join("../../runtime/android/NexaDevState.kt"))
        .expect("read Android DevRuntime state");
    let kotlin_renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime node renderer");

    assert!(swift.contains("struct NexaNavigationScreenPrimitive<Content: View>"));
    assert!(swift.contains(
        "NexaNavigationScreenPrimitive(title: \"Task Details\", inline: true, leadingTitle: true, hideBackButton: false, backTitle: nil)"
    ));
    assert!(swift.contains(".navigationTitle(title)"));
    assert!(swift.contains("ToolbarItem(placement: .principal)"));
    assert!(!swift.contains(".offset(x: -13)"));
    assert!(swift.contains(".navigationBarTitleDisplayMode(inline ? .inline : .large)"));
    assert!(swift.contains("struct NexaNavigationLinkPrimitive<Label: View>"));
    assert!(swift.contains("NexaNavigationLinkPrimitive(enabled:"));
    assert!(swift_runtime.contains("inline: inline"));
    assert!(
        swift_runtime.contains("let leading = (navTitle[\"alignment\"] as? String) == \"Leading\"")
    );
    assert!(
        swift_runtime.contains("let titleMode = fields[\"title_mode\"] as? String ?? \"Inline\"")
    );
    assert!(
        swift_runtime.contains(
            "let titleAlignment = fields[\"title_alignment\"] as? String ?? \"Automatic\""
        )
    );
    assert!(!swift_runtime.contains("NexaNavigationTitlePrimitive("));
    assert!(swift_runtime.contains("NexaNavigationLinkPrimitive("));
    assert!(swift_runtime.contains("destination: screenIndex,"));
    assert!(swift.contains(".accessibilityAddTraits(.isLink)"));
    assert!(swift_runtime.contains("staticallyDisabled"));
    let swift_install = swift_state
        .split_once("func install(")
        .expect("find iOS DevRuntime module installation")
        .1
        .split_once("func hotRestart(module: [String: Any]) {")
        .expect("find end of iOS DevRuntime module installation")
        .0;
    assert!(swift_state.contains("private var navigationScreensSignature: String?"));
    assert!(swift_install.contains(
        "if navigationRoot != rootScreen || navigationScreensSignature != screensSignature {"
    ));
    assert!(swift_install.contains("navigationScreensSignature = screensSignature"));
    assert!(
        !swift_install.contains("typeSignatures[\"__screens__\"]"),
        "module install replaces type signatures, so navigation structure needs its own retained signature"
    );
    assert!(kotlin_state.contains("private var navigationScreensSignature: String? = null"));
    assert!(kotlin_state.contains("if (navigationRoot != currentRoot)"));
    assert!(kotlin_state.contains("navigationScreensSignature = currentScreensSignature"));

    assert!(kotlin.contains("internal fun NexaNavigationScreenPrimitive("));
    assert!(kotlin.contains("LargeFlexibleTopAppBar("));
    assert!(kotlin.contains(
        "@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)\ninternal fun NexaNavigationScreenPrimitive("
    ));
    assert!(kotlin.contains("contentDescription = \"Back\""));
    assert!(kotlin.contains("NexaNavigationScreenPrimitive("));
    assert!(kotlin.contains("title = \"Task Details\""));
    assert!(kotlin.contains("nexaTitleInline = true"));
    assert!(kotlin.contains("inline = true"));
    assert!(kotlin.contains("nexaLeadingTitle = true"));
    assert!(kotlin.contains("leadingTitle = true"));
    assert!(kotlin.contains("internal fun NexaNavigationLinkPrimitive("));
    assert!(kotlin.contains("NexaNavigationLinkPrimitive("));
    assert!(kotlin_runtime.contains("NexaNavigationScreenPrimitive("));
    assert!(kotlin_runtime.contains("val navTitle = screen.optJSONObject(\"navigation_title\")"));
    assert!(kotlin_runtime.contains("navTitle.optString(\"mode\", \"Inline\") != \"Large\""));
    assert!(
        kotlin_runtime.contains("navTitle.optString(\"alignment\", \"Automatic\") == \"Leading\"")
    );
    assert!(kotlin_runtime.contains("nexaDevToolbarLayout(screenNodes)"));
    assert!(kotlin_runtime.contains("remember(module, screenNodes)"));
    assert!(kotlin_renderer.contains("return filtered ?: source"));
    for kind in ["COLUMN", "ROW", "STACK", "LAYOUT"] {
        assert!(kotlin_renderer.contains(&format!("NexaDevNodeKind.{kind}")));
    }
    assert!(kotlin_renderer.contains("NexaNavigationLinkPrimitive("));
    assert!(kotlin_renderer.contains("staticallyDisabled"));
}

#[test]
fn android_dev_root_columns_share_aot_text_alignment_propagation() {
    let (root, _) = fixture();
    let renderer = fs::read_to_string(root.join("../../runtime/android/NexaDevRenderer.kt"))
        .expect("read Android DevRuntime renderer");

    assert!(renderer.contains("else -> NexaColumnPrimitive("));
    assert!(renderer.contains("horizontalAlignment = Alignment.CenterHorizontally,"));
    assert!(renderer.contains("RenderColumnChildren(nodes, module, store, locals, scope)"));
}

#[test]
fn android_dev_content_size_animation_wraps_content_but_not_surface_styling() {
    let renderer = include_str!("../../../runtime/android/NexaDevRenderer.kt");
    let layout = renderer
        .split_once(&shared_semantic_marker(renderer, "\"Layout\" -> {"))
        .expect("layout renderer")
        .1;
    let animation = layout
        .find("modifier = modifier.animateContentSize(")
        .expect("size animation");
    let background = layout
        .find("modifier = modifier.background(it)")
        .expect("surface background");
    let border = layout
        .find("modifier = modifier.border(")
        .expect("surface border");
    let width = layout
        .find("modifier = modifier.width(it)")
        .expect("content constraints");
    assert!(background < animation && border < animation && animation < width);
}

#[test]
fn ios_hot_module_replacement_preserves_tasks_and_hot_restart_remounts() {
    let state = include_str!("../../../runtime/ios/NexaDevState.swift");
    let runtime = include_str!("../../../runtime/ios/NexaDevRuntime.swift");
    let install = state
        .split_once("func install(")
        .expect("module install")
        .1
        .split_once("func navigationPath(for stackIdentity: String)")
        .expect("end of module install")
        .0;
    let hot_restart = state
        .split_once("func hotRestart(module: [String: Any]) {")
        .expect("hot restart")
        .1
        .split_once("func value(_ name: String, scope: String = \"app\")")
        .expect("end of hot restart")
        .0;

    assert!(
        !install.contains("clearNativeTasks"),
        "ordinary module replacement must keep mounted animation tasks alive"
    );
    assert!(hot_restart.contains("clearNativeTasks()"));
    assert!(hot_restart.contains("appLifecycleEpoch += 1"));
    assert!(runtime.contains("appBody.id(runtime.store.appLifecycleEpoch)"));
}

#[test]
fn mounted_component_task_lifecycles_restart_after_module_updates() {
    let ios_renderer = include_str!("../../../runtime/ios/NexaDevRenderer.swift");
    let android_renderer = include_str!("../../../runtime/android/NexaDevRenderer.kt");
    let android_state = include_str!("../../../runtime/android/NexaDevState.kt");

    assert!(
        ios_renderer.contains("private func nexaDevContainsTaskLaunch(_ actions: [Any]) -> Bool")
    );
    assert!(ios_renderer.contains(".task(id: onAppearLifecycleRevision)"));
    assert!(ios_renderer.contains(".onChange(of: store.moduleGeneration) { _ in"));
    assert!(ios_renderer.contains("relaunchesTasksOnModuleUpdate else { return }"));

    assert!(
        android_renderer.contains("private fun nexaDevContainsTaskLaunch(value: Any?): Boolean")
    );
    assert!(android_renderer.contains("remember(componentScope, store.moduleGeneration)"));
    assert!(
        android_renderer.contains("LaunchedEffect(componentScope, onAppearLifecycleGeneration)")
    );
    assert!(android_state.contains("var moduleGeneration by mutableIntStateOf(0)"));
    assert!(android_state.contains("moduleGeneration++"));
    assert!(android_state.contains("moduleGeneration += 1"));
}

#[test]
fn dev_async_while_loops_continue_and_cooperatively_yield() {
    let ios_actions = include_str!("../../../runtime/ios/NexaDevActions.swift");
    let android_actions = include_str!("../../../runtime/android/NexaDevActions.kt");

    let ios_action_interpreter = ios_actions
        .split_once("func performAsync(")
        .expect("iOS async action interpreter")
        .1
        .split_once("func performFunctionActions(")
        .expect("end of iOS async action interpreter")
        .0;
    let ios_function_interpreter = ios_actions
        .split_once("func performFunctionAsync(")
        .expect("iOS async function interpreter")
        .1;
    for interpreter in [ios_action_interpreter, ios_function_interpreter] {
        assert!(interpreter.contains("while true"));
        assert!(interpreter.contains("await Task.yield()"));
        assert!(
            !interpreter.contains("0..<10_000"),
            "an async loop must not stop after a fixed iteration count"
        );
    }

    let android_action_interpreter = android_actions
        .split_once("internal suspend fun NexaDevStateStore.performAsync(")
        .expect("Android async action interpreter")
        .1
        .split_once("private fun NexaDevStateStore.performWithAnimation(")
        .expect("end of Android async action interpreter")
        .0;
    let android_function_interpreter = android_actions
        .split_once("internal suspend fun NexaDevStateStore.performFunctionAsync(")
        .expect("Android async function interpreter")
        .1
        .split_once("private suspend fun NexaDevStateStore.performFunctionPluginFailureCatchAsync(")
        .expect("end of Android async function interpreter")
        .0;
    for interpreter in [android_action_interpreter, android_function_interpreter] {
        assert!(interpreter.contains("while (true)"));
        assert!(interpreter.contains("yield()"));
        assert!(
            !interpreter.contains("iterations++ < 10_000"),
            "an async loop must not stop after a fixed iteration count"
        );
    }
}

#[test]
fn ios_async_interpreter_runs_pure_expressions_through_compiled_programs() {
    let state = include_str!("../../../runtime/ios/NexaDevState.swift");
    let program = include_str!("../../../runtime/ios/NexaDevProgram.swift");
    let evaluator = state
        .split_once("func evaluateAsync(")
        .expect("iOS async expression evaluator")
        .1
        .split_once("private func sourceExpressionProgramKey(")
        .expect("end of iOS async expression evaluator")
        .0;

    assert!(evaluator.contains("NexaDevExpressionProgram.compile(expression)"));
    assert!(evaluator.contains("program.canEvaluateSynchronously(store: self"));
    assert!(evaluator.contains("program.evaluateSynchronously("));
    assert!(state.contains("__nexa_source_expr:\\(sourceFile):\\(start):\\(end)"));
    let function_dispatch = state
        .split_once("func invokeFunctionAsync(")
        .expect("iOS async function dispatcher")
        .1;
    assert!(function_dispatch.contains("program.canInvokeSynchronously("));
    assert!(function_dispatch.contains("invokeProgramFunctionSynchronously("));
    assert!(program.contains("invokeProgramFunctionSynchronously("));
    let synchronous_call = program
        .split_once("case .call(let name, let fields, let arguments, _, let layout, let buffer):")
        .expect("compiled expression call evaluator")
        .1
        .split_once("case .map(")
        .expect("end of compiled expression call evaluator")
        .0;
    assert!(
        synchronous_call.find("if !fields.isEmpty").unwrap()
            < synchronous_call
                .find("invokeProgramFunctionSynchronously(")
                .unwrap()
    );
}

#[test]
fn ios_sync_function_statements_compile_to_fixed_slot_instructions() {
    let program = include_str!("../../../runtime/ios/NexaDevProgram.swift");
    let functions = program
        .split_once("struct NexaDevFunctionProgram: Sendable {")
        .expect("compiled iOS function program")
        .1
        .split_once("private indirect enum NexaDevFunctionInstruction")
        .expect("end of compiled iOS function program")
        .0;
    let instructions = program
        .split_once("private indirect enum NexaDevFunctionInstruction")
        .expect("compiled iOS function instructions")
        .1
        .split_once("private func collectFunctionActionSlots")
        .expect("end of compiled iOS function instructions")
        .0;

    assert!(functions.contains("let actionBody: NexaDevFunctionActionBody?"));
    assert!(functions.contains("actionBody?.canEvaluateSynchronously("));
    assert!(functions.contains("actionBody.executeSynchronously("));
    assert!(functions.contains("NexaDevFunctionActionBody.compile($0, slots: slots)"));
    assert!(functions.contains("if bodyActions == nil && typedActions == nil {"));
    for instruction in [
        "case bind(",
        "case returned(",
        "case assign(",
        "case expression(",
        "case branch(",
    ] {
        assert!(
            instructions.contains(instruction),
            "missing compiled instruction {instruction}"
        );
    }
    assert!(instructions.contains("locals.bind(slot, value)"));
    assert!(instructions.contains("store.setValue(name, value: value, scope: scope)"));
    assert!(instructions.contains("expression.canEvaluateSynchronously("));
}

#[test]
fn android_hot_function_calls_reuse_buffers_and_inline_small_structs() {
    let program = include_str!("../../../runtime/android/NexaDevProgram.kt");
    let call = program
        .split_once("private class NexaDevCallExpression(")
        .expect("compiled Android function call")
        .1
        .split_once("private data class NexaDevMapExpression(")
        .expect("end of compiled Android function call")
        .0;
    let structs = program
        .split_once("private class NexaDevStructExpression(")
        .expect("compiled Android struct constructor")
        .1
        .split_once("private class NexaDevCallExpression(")
        .expect("end of compiled Android struct constructor")
        .0;
    let struct_value = program
        .split_once("private class NexaDevStructValue(")
        .expect("indexed Android struct value")
        .1
        .split_once("/** Compiles the stable subset")
        .expect("end of indexed Android struct value")
        .0;

    assert!(call.contains("private val argumentBuffer = Array(arguments.size)"));
    assert!(
        call.contains("store.invokeProgramFunction(name, argumentBuffer, rawCall, locals, scope)")
    );
    assert!(structs.contains("return NexaDevStructValue(shape, argumentBuffer)"));
    for field in ["first", "second", "third", "fourth", "fifth", "sixth"] {
        assert!(
            struct_value.contains(&format!("private val {field} = fieldValues.getOrNull(")),
            "missing inline struct field {field}"
        );
    }
    assert!(struct_value.contains("fieldValues.copyOf()"));
}

#[test]
fn android_compiled_expression_scratch_is_confined_to_the_ui_thread() {
    let state = include_str!("../../../runtime/android/NexaDevState.kt");
    let evaluator = state
        .split_once(
            "fun evaluate(raw: Any?, locals: Map<String, Any>, scope: String = \"app\"): Any {",
        )
        .expect("Android expression evaluator")
        .1
        .split_once("internal fun expressionProgram(")
        .expect("end of Android expression evaluator")
        .0;

    assert!(evaluator.contains("Looper.myLooper() != Looper.getMainLooper()"));
    assert!(evaluator.contains("return evaluateLegacy(raw, locals, scope)"));
    assert!(
        evaluator.find("Looper.myLooper() != Looper.getMainLooper()")
            < evaluator.find("expressionProgram(expression)")
    );
}

#[test]
fn ios_synchronous_function_frames_are_reused_and_invalidated_on_reload() {
    let state = include_str!("../../../runtime/ios/NexaDevState.swift");
    let locals = include_str!("../../../runtime/ios/NexaDevProgram.swift");
    let dispatcher = state
        .split_once("func invokeProgramFunctionSynchronously(")
        .expect("synchronous function dispatcher")
        .1
        .split_once("func screen(named name: String)")
        .expect("end of synchronous function dispatcher")
        .0;
    let registry_install = state
        .split_once("private func installFunctionRegistry(")
        .expect("function registry installation")
        .1
        .split_once("private func clearExpressionPrograms(")
        .expect("end of function registry installation")
        .0;

    assert!(
        state.contains("private var synchronousFunctionFrames: [String: NexaDevProgramLocals]")
    );
    assert!(dispatcher.contains("if let cached = synchronousFunctionFrames[name]"));
    assert!(dispatcher.contains("frame: frame"));
    assert!(registry_install.contains("synchronousFunctionFrames.removeAll("));
    assert!(state.contains("synchronousFunctionFrames.removeValue(forKey: name)"));
    assert!(locals.contains("func rebind(parent: NexaDevProgramLocals)"));
}

#[test]
fn ios_state_updates_skip_deep_collection_equality() {
    let state = include_str!("../../../runtime/ios/NexaDevState.swift");
    let set_value = state
        .split_once("func setValue(_ name: String, value: Any, scope: String)")
        .expect("state setter")
        .1
        .split_once("func runtimeTrace(_ event: String)")
        .expect("end of state setter")
        .0;

    assert!(set_value.contains("valuesAreEqualWithoutTraversingCollections(current, value)"));
    assert!(set_value.contains("!(current is NSArray)"));
    assert!(set_value.contains("!(current is NSDictionary)"));
    assert!(set_value.contains("current.isEqual(next)"));
}

#[test]
fn ios_dev_struct_values_use_indexed_layouts_and_keep_dictionary_bridges() {
    let program = include_str!("../../../runtime/ios/NexaDevProgram.swift");
    let state = include_str!("../../../runtime/ios/NexaDevState.swift");
    let codec = include_str!("../../../runtime/ios/NexaDevValueCodec.swift");

    assert!(program.contains("final class NexaDevStructLayout"));
    assert!(program.contains("struct NexaDevStructRecord: CustomStringConvertible"));
    assert!(program.contains("return NexaDevStructRecord(layout: layout, values: values)"));
    assert!(program.contains("record.value(at: cachedIndex)"));
    assert!(program.contains("cachedLayout === record.layout"));
    assert!(program.contains("if let slot = slots[name] { return .local(slot) }"));
    assert!(program.contains("NexaDevProgramArgumentBuffer(capacity: arguments.count)"));
    assert!(state.contains("if let record = base as? NexaDevStructRecord"));
    assert!(codec.contains("static func structField(_ name: String, in value: Any)"));
    assert!(codec.contains("structField(name, in: value)"));
    assert!(codec.contains("structField(name, in: raw)"));
}

#[test]
fn ios_collection_transforms_do_not_hash_arrays_as_sets() {
    let state = include_str!("../../../runtime/ios/NexaDevState.swift");
    let marker = shared_semantic_marker(state, "case \"CollectionTransform\":");
    let transforms = state
        .match_indices(&marker)
        .map(|(index, _)| &state[index..])
        .collect::<Vec<_>>();
    assert_eq!(transforms.len(), 2, "sync and async collection evaluators");

    for transform in transforms {
        let array_check = transform
            .find("if let arrayItems = collectionValue as? [Any]")
            .expect("take the native array path first");
        let set_conversion = transform
            .find("NexaDevValueCodec.asSet(collectionValue)")
            .expect("retain set support as a fallback");
        assert!(
            array_check < set_conversion,
            "arrays must bypass set hashing"
        );
    }
}

#[test]
fn ios_collection_transform_compiles_closure_once_before_iteration() {
    let state = include_str!("../../../runtime/ios/NexaDevState.swift");
    let transform = state
        .rsplit_once(&shared_semantic_marker(
            state,
            "case \"CollectionTransform\":",
        ))
        .expect("async collection transform evaluator")
        .1;

    let compile = transform
        .find("NexaDevExpressionProgram.compile(body, slots: closureSlots)")
        .expect("compile the closure once per collection update");
    let apply = transform
        .find("func apply(")
        .expect("closure application loop");
    let evaluate = transform
        .find("bodyProgram.evaluateSynchronously(")
        .expect("execute supported closures synchronously");
    assert!(
        compile < apply,
        "closure compilation must be outside item iteration"
    );
    assert!(
        apply < evaluate,
        "compiled program must be reused by item application"
    );
    assert!(transform.contains("bodyProgram?.canEvaluateSynchronously("));
}
