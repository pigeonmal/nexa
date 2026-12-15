use nexa_codegen::SourceWriter;
use nexa_codegen::names::navigation_case_name;
use nexa_ir::{
    Expr, Module, Node, ScreenId, Type,
    walk::{IrVisitor, walk_ir},
};

use crate::generator::engine::expressions::expression;
use crate::generator::engine::types::swift_type;
use crate::generator::{
    components::render_children,
    utils::{indent, swift_string},
};
use crate::generator::{
    features::Features, render_component_ref_state, render_immutable_state,
    render_native_object_state, render_native_object_state_uninitialized,
    render_state_initializers_in_init, status_bar,
};

use super::lifecycle;
use nexa_ir::State;

use super::RenderScope;

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_link(
    destination: ScreenId,
    arguments: &[Expr],
    guard: Option<&nexa_ir::BoolExpression>,
    presentation: nexa_ir::NavigationPresentation,
    detents: &[f32],
    transition: Option<nexa_ir::NavigationTransitionPreset>,
    animation: Option<nexa_ir::AnimationSpec>,
    children: &[Node],
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    if matches!(guard, Some(nexa_ir::BoolExpression::Static(false))) {
        render_children(children, scope.module, scope.features, depth, out);
        return;
    }
    let guard_default =
        nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::NavigationLink)
            .effective_bool_default("guard")
            .expect("NavigationLink contract must declare a boolean effective default for guard");
    let enabled = guard.map_or_else(
        || guard_default.to_string(),
        crate::generator::engine::expressions::property_bool_expression,
    );
    let source_key = (presentation == nexa_ir::NavigationPresentation::Card
        && matches!(
            transition,
            None | Some(nexa_ir::NavigationTransitionPreset::Zoom)
        ))
    .then(|| navigation_shared_source_id(children))
    .flatten();
    let route = route_value(
        destination,
        arguments,
        transition,
        source_key.as_ref().map(|_| "nexaZoomSource"),
        animation,
    );
    match presentation {
        nexa_ir::NavigationPresentation::Card => {
            let primitive =
                nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::NavigationLink)
                    .swift_primitive
                    .expect(
                        "NavigationLink primitive must come from its shared component contract",
                    );
            let link_depth = if let Some(key) = source_key {
                out.line_at(
                    depth,
                    format_args!(
                        "NexaSharedZoomLink(key: {}) {{ nexaZoomSource in",
                        swift_string(&key)
                    ),
                );
                depth + 1
            } else {
                depth
            };
            let is_disclosure_label = matches!(children, [Node::Text { .. }]);
            out.line_at(
                link_depth,
                format_args!("{primitive}(enabled: {enabled}, isDisclosureLabel: {is_disclosure_label}, onClick: {{ nexaNavigationPath.wrappedValue.append({route}) }}) {{"),
            );
            render_children(children, scope.module, scope.features, link_depth + 1, out);
            out.push('\n');
            indent(out, link_depth);
            out.push('}');
            if let Some(animation) = animation {
                out.push_str(&format!(
                    ".modifier(NexaRouteAnimationModifier(routeAnimation: {}, stackAnimation: nil))",
                    swift_navigation_animation(Some(animation))
                ));
            }
            if link_depth != depth {
                out.push('\n');
                out.line_at(depth, format_args!("}}"));
            }
        }
        nexa_ir::NavigationPresentation::Sheet | nexa_ir::NavigationPresentation::FullScreen => {
            let (binding, detents_lit) = match presentation {
                nexa_ir::NavigationPresentation::Sheet => (
                    "nexaPresentSheet",
                    detents
                        .iter()
                        .map(|d| format!("{d}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                nexa_ir::NavigationPresentation::FullScreen => {
                    ("nexaPresentFullScreen", String::new())
                }
                nexa_ir::NavigationPresentation::Card => unreachable!(),
            };
            out.line_at(
                depth,
                format_args!(
                    "Button {{ {binding}.wrappedValue = NexaPresentedRoute(route: {route}, detents: [{detents_lit}]) }} label: {{"
                ),
            );
            render_children(children, scope.module, scope.features, depth + 1, out);
            out.push('\n');
            indent(out, depth);
            out.push_str(&format!("}}.buttonStyle(.plain).disabled(!({enabled}))"));
        }
    }
}

pub(crate) fn action_route_value(destination: ScreenId, arguments: &[Expr]) -> String {
    route_value(destination, arguments, None, None, None)
}

pub(crate) fn action_route_value_with_transition(
    destination: ScreenId,
    arguments: &[Expr],
    transition: Option<nexa_ir::NavigationTransitionPreset>,
    animation: Option<nexa_ir::AnimationSpec>,
) -> String {
    route_value(destination, arguments, transition, None, animation)
}

pub(crate) struct NavigationTitleOptions {
    pub(crate) mode: nexa_ir::NavigationTitleMode,
    pub(crate) alignment: nexa_ir::NavigationTitleAlignment,
    pub(crate) show_native_bar: bool,
    pub(crate) transition: Option<nexa_ir::NavigationTransitionPreset>,
    pub(crate) animation: Option<nexa_ir::AnimationSpec>,
}

pub(crate) fn render_navigation_stack(
    module: &Module,
    root: ScreenId,
    arguments: &[Expr],
    title: NavigationTitleOptions,
    _features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let features = _features;
    let NavigationTitleOptions {
        mode: _default_mode,
        alignment: _default_alignment,
        show_native_bar,
        transition,
        animation,
    } = title;
    let app_appearance_mode = super::appearance::module_mode(module, root);
    if let Some(appearance_mode) = &app_appearance_mode {
        let primitive = nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::Appearance)
            .swift_primitive
            .expect("Appearance primitive must come from its shared component contract");
        out.line_at(
            depth,
            format_args!("{primitive}(mode: {}) {{", expression(appearance_mode)),
        );
    }
    let depth = depth + usize::from(app_appearance_mode.is_some());
    let root_has_nav_title = screen_has_navigation_title(module, root);
    let has_hidden_nav_bar_screen = !show_native_bar
        || module
            .screens
            .iter()
            .any(|screen| screen.navigation_title.is_none());
    let host_depth = depth;
    out.line_at(
        host_depth,
        format_args!("NexaNavigationPathHost {{ __nexaNavigationPath, __nexaRootScreenIdentity in"),
    );
    let depth = host_depth + 1;
    indent(out, depth);
    out.push_str("NavigationStack(path: __nexaNavigationPath) {\n");
    indent(out, depth + 1);
    out.push_str(&screen_call(
        module,
        root,
        arguments,
        "__nexaRootScreenIdentity",
        features,
    ));
    if !show_native_bar {
        out.push('\n');
        indent(out, depth + 2);
        out.push_str(".environment(\\.nexaEdgeToEdgeRoot, true)");
        out.push('\n');
        indent(out, depth + 2);
        out.push_str(".ignoresSafeArea(.container, edges: .all)");
    } else if !root_has_nav_title {
        // Keep edge-to-edge behavior local to the root screen. Applying this
        // to NavigationStack also affects pushed destinations, allowing their
        // content to render beneath the status and navigation bars.
        out.push('\n');
        indent(out, depth + 2);
        out.push_str(".environment(\\.nexaEdgeToEdgeRoot, true)");
        out.push('\n');
        indent(out, depth + 2);
        out.push_str(".toolbar(.hidden, for: .navigationBar)");
        out.push('\n');
        indent(out, depth + 2);
        out.push_str(".ignoresSafeArea(.container, edges: .top)");
    }
    out.push('\n');
    indent(out, depth + 2);
    out.push_str(".navigationDestination(for: NexaNavigationRoute.self) { route in\n");
    render_navigation_route_switch(
        module,
        features,
        RouteSwitchOptions {
            show_native_bar,
            hide_tab_bar_when_hidden: true,
            transition,
            animation,
        },
        depth + 3,
        out,
    );
    indent(out, depth + 2);
    out.push_str("}\n");
    indent(out, depth + 1);
    out.push_str(".onOpenURL { url in\n");
    render_deep_link_dispatch(module, depth + 2, out);
    indent(out, depth + 1);
    out.push_str("}\n");
    if !module.screens.is_empty() {
        indent(out, depth + 1);
        out.push_str(".modifier(NexaModalPresentationModifier { route in\n");
        render_navigation_route_switch(
            module,
            features,
            RouteSwitchOptions {
                show_native_bar: true,
                hide_tab_bar_when_hidden: false,
                transition: None,
                animation: None,
            },
            depth + 2,
            out,
        );
        indent(out, depth + 1);
        out.push_str("})\n");
    }
    indent(out, depth);
    out.push_str("}.environment(\\.nexaNavigationPath, __nexaNavigationPath)");
    if has_hidden_nav_bar_screen {
        out.push_str(".modifier(NexaNavigationBackSwipeModifier(path: __nexaNavigationPath))");
    }
    if !show_native_bar {
        out.push_str(
            ".toolbar(.hidden, for: .navigationBar).modifier(NexaHideTabBarModifier()).ignoresSafeArea(.container, edges: .all)",
        );
    }
    if let Some(animation) = animation {
        let animation = swift_navigation_animation(Some(animation));
        out.push_str(&format!(
            ".modifier(NexaRouteAnimationModifier(routeAnimation: nil, stackAnimation: {animation}))"
        ));
    }
    out.push('\n');
    indent(out, depth - 1);
    out.push('}');
    if app_appearance_mode.is_some() {
        out.push('\n');
        indent(out, depth - 2);
        out.push('}');
    }
}

struct RouteSwitchOptions {
    show_native_bar: bool,
    hide_tab_bar_when_hidden: bool,
    transition: Option<nexa_ir::NavigationTransitionPreset>,
    animation: Option<nexa_ir::AnimationSpec>,
}

fn render_navigation_route_switch(
    module: &Module,
    features: &Features,
    options: RouteSwitchOptions,
    depth: usize,
    out: &mut SourceWriter,
) {
    let RouteSwitchOptions {
        show_native_bar,
        hide_tab_bar_when_hidden,
        transition,
        animation,
    } = options;
    indent(out, depth);
    out.push_str("switch route {\n");
    for screen in &module.screens {
        indent(out, depth);
        if screen.parameters.is_empty() {
            out.push_str(&format!(
                "case let .{}(routeIdentity, nexaRouteTransition, nexaRouteSourceID, nexaRouteAnimation):\n",
                navigation_case_name(screen.id)
            ));
        } else {
            out.push_str(&format!(
                "case let .{}(routeIdentity, {}, nexaRouteTransition, nexaRouteSourceID, nexaRouteAnimation):\n",
                navigation_case_name(screen.id),
                screen
                    .parameters
                    .iter()
                    .map(|parameter| nexa_codegen::names::state_name(&parameter.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        indent(out, depth + 1);
        let destination = screen_call(
            module,
            screen.id,
            &screen
                .parameters
                .iter()
                .map(|parameter| Expr::State(parameter.name.clone(), parameter.ty.clone()))
                .collect::<Vec<_>>(),
            "routeIdentity",
            features,
        );
        out.push_str(&destination);
        out.push_str(&format!(
            ".modifier(NexaRouteTransitionModifier(routeTransition: nexaRouteTransition, stackTransition: {}, sourceID: nexaRouteSourceID))",
            swift_transition_preset(transition)
        ));
        out.push_str(&format!(
            ".modifier(NexaRouteAnimationModifier(routeAnimation: nexaRouteAnimation, stackAnimation: {}))",
            swift_navigation_animation(animation)
        ));
        let hides_native_bar = !(show_native_bar && screen_has_navigation_title(module, screen.id));
        if hides_native_bar {
            out.push('\n');
            indent(out, depth + 2);
            out.push_str(".toolbar(.hidden, for: .navigationBar)");
        }
        if hide_tab_bar_when_hidden {
            out.push('\n');
            indent(out, depth + 2);
            out.push_str(".modifier(NexaHideTabBarModifier())");
        }
        if hides_native_bar && hide_tab_bar_when_hidden {
            out.push('\n');
            indent(out, depth + 2);
            out.push_str(".ignoresSafeArea(.container, edges: .all)");
        }
        out.push('\n');
    }
    indent(out, depth);
    out.push_str("}\n");
}

fn screen_has_navigation_title(module: &Module, screen_id: ScreenId) -> bool {
    let Some(screen) = module.screens.iter().find(|screen| screen.id == screen_id) else {
        return false;
    };
    if screen.navigation_title.is_some() {
        return true;
    }

    let mut tab_has_navigation_title = false;
    walk_ir(
        &screen.body,
        &mut |node| {
            if let Node::AppBottomBar { tabs, .. } = node {
                tab_has_navigation_title |= tabs.iter().any(|tab| tab.navigation_title.is_some());
            }
        },
        &mut |_| {},
    );
    tab_has_navigation_title
}

fn render_deep_link_dispatch(module: &Module, depth: usize, out: &mut SourceWriter) {
    indent(out, depth);
    out.push_str("let scheme = url.scheme?.lowercased() ?? \"\"\n");
    if module
        .screens
        .iter()
        .any(|screen| !screen.parameters.is_empty())
    {
        indent(out, depth);
        out.push_str("let queryItems = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []\n");
    }
    indent(out, depth);
    out.push_str(
        "var segments = url.pathComponents.dropFirst().map { $0.removingPercentEncoding ?? $0 }\n",
    );
    indent(out, depth);
    out.push_str("if scheme != \"http\", scheme != \"https\", let host = url.host { segments.insert(host, at: 0) }\n");
    indent(out, depth);
    out.push_str("guard let route = segments.first?.lowercased() else { return }\n");
    indent(out, depth);
    out.push_str("switch route {\n");
    for screen in &module.screens {
        if screen
            .parameters
            .iter()
            .any(|p| !matches!(p.ty, Type::String | Type::Bool | Type::Numeric(_)))
        {
            continue;
        }
        out.line_at(
            depth + 1,
            format_args!("case \"{}\":", route_slug(&screen.name)),
        );
        out.line_at(
            depth + 2,
            format_args!(
                "guard segments.count <= {} else {{ return }}",
                screen.parameters.len() + 1
            ),
        );
        let mut arguments = vec!["UUID()".to_owned()];
        for (index, parameter) in screen.parameters.iter().enumerate() {
            let raw = format!("nexaRouteArgument{index}");
            out.line_at(
                depth + 2,
                format_args!(
                    "var {raw} = queryItems.first(where: {{ $0.name == {} }})?.value",
                    swift_string(&parameter.name)
                ),
            );
            out.line_at(
                depth + 2,
                format_args!(
                    "if segments.count > {} {{ {raw} = segments[{}] }}",
                    index + 1,
                    index + 1
                ),
            );
            out.line_at(depth + 2, format_args!("guard let {raw} else {{ return }}"));
            let name = format!("nexaArgument{index}");
            match &parameter.ty {
                Type::String => {
                    out.line_at(
                        depth + 2,
                        format_args!("guard !{raw}.isEmpty else {{ return }}"),
                    );
                    arguments.push(raw);
                }
                Type::Bool => {
                    out.line_at(
                        depth + 2,
                        format_args!("guard let {name} = Bool({raw}) else {{ return }}"),
                    );
                    arguments.push(name);
                }
                Type::Numeric(_) => {
                    out.line_at(
                        depth + 2,
                        format_args!(
                            "guard let {name} = {}({raw}) else {{ return }}",
                            swift_type(&parameter.ty)
                        ),
                    );
                    arguments.push(name);
                }
                _ => unreachable!("screen route arguments are restricted to scalar types"),
            }
        }
        indent(out, depth + 2);
        out.push_str("__nexaNavigationPath.wrappedValue = []\n");
        let mut route_arguments = arguments;
        route_arguments.push("nil".to_owned());
        route_arguments.push("nil".to_owned());
        route_arguments.push("nil".to_owned());
        out.line_at(
            depth + 2,
            format_args!(
                "__nexaNavigationPath.wrappedValue.append(NexaNavigationRoute.{}({}))",
                navigation_case_name(screen.id),
                route_arguments.join(", ")
            ),
        );
    }
    indent(out, depth + 1);
    out.push_str("default: break\n");
    indent(out, depth);
    out.push_str("}\n");
}

fn route_slug(name: &str) -> String {
    let mut slug = String::new();
    for (index, character) in name.chars().enumerate() {
        if character.is_ascii_uppercase() && index > 0 {
            slug.push('-');
        }
        slug.extend(character.to_lowercase());
    }
    slug
}

pub(crate) fn render_screen_view(
    screen: &nexa_ir::Screen,
    module: &Module,
    features: &Features,
    out: &mut SourceWriter,
) {
    out.push('\n');
    out.push_str(&format!(
        "private struct {}: View {{\n",
        screen_view_name(screen.id)
    ));
    out.push_str("    @Environment(\\.nexaNavigationPath) private var nexaNavigationPath\n");
    out.push_str("    @Environment(\\.nexaRouteIdentity) private var nexaRouteIdentity\n");
    let has_focus_hooks = screen.on_focus.is_some() || screen.on_blur.is_some();
    if has_focus_hooks {
        out.push_str(
            "    @EnvironmentObject private var nexaNavigationActivity: NexaNavigationActivity\n",
        );
        out.push_str("    @State private var nexaIsScreenFocused = false\n");
    }
    out.push_str("    @Environment(\\.nexaPresentSheet) private var nexaPresentSheet\n");
    out.push_str("    @Environment(\\.nexaPresentFullScreen) private var nexaPresentFullScreen\n");
    out.push_str("    @Environment(\\.nexaModalDismiss) private var nexaModalDismiss\n");
    let screen_ui = features.facts.ui.screens.get(&screen.name);
    if screen_ui.is_some_and(|scope| scope.window_metrics) {
        out.push_str("    @Environment(\\.nexaWindowMetrics) private var nexaWindowMetrics\n");
        out.push_str("    @Environment(\\.layoutDirection) private var layoutDirection\n");
    }
    let cancel_task_scope = features
        .facts
        .untracked_task_launch_scopes
        .screens
        .contains(&screen.name);
    if cancel_task_scope {
        out.push_str("    @State private var nexaTaskScope = NexaTaskScope()\n");
    }
    for state in &module.states {
        if !screen_state_is_passed_as_binding(state)
            || !screen_needs_app_state(screen, state, features)
        {
            continue;
        }
        out.line_at(
            1,
            format_args!(
                "{} private var {}: {}",
                "@Binding",
                nexa_codegen::names::state_name(&state.name),
                swift_type(&state.ty)
            ),
        );
    }
    for state in &module.states {
        if state.is_native_class_constructor_binding()
            && !state.mutable
            && screen_needs_app_state(screen, state, features)
        {
            out.line_at(
                1,
                format_args!(
                    "private let {}: {}",
                    nexa_codegen::names::state_name(&state.name),
                    swift_type(&state.ty)
                ),
            );
        }
    }
    for parameter in &screen.parameters {
        out.line_at(
            1,
            format_args!(
                "private let {}: {}",
                nexa_codegen::names::state_name(&parameter.name),
                swift_type(&parameter.ty)
            ),
        );
    }
    let has_signals = screen
        .states
        .iter()
        .any(|state| matches!(state.ty, nexa_ir::Type::Signal(_)));
    for state in &screen.states {
        if render_component_ref_state(state, 1, out) {
            continue;
        } else if state.is_native_class_constructor_binding() {
            if has_signals {
                render_native_object_state_uninitialized(state, 1, out);
            } else {
                render_native_object_state(state, 1, out);
            }
        } else if matches!(state.ty, nexa_ir::Type::Signal(_)) {
            out.line_at(
                1,
                format_args!(
                    "@StateObject private var {}: {}",
                    nexa_codegen::names::state_name(&state.name),
                    swift_type(&state.ty)
                ),
            );
        } else if state.mutable {
            out.line_at(
                1,
                format_args!(
                    "@State private var {}: {} = {}",
                    nexa_codegen::names::state_name(&state.name),
                    swift_type(&state.ty),
                    expression(&state.initial)
                ),
            );
        }
    }
    render_immutable_state(&module.states, 1, out);
    render_immutable_state(&screen.states, 1, out);
    if features.app_uses_adaptive_color {
        indent(out, 1);
        out.push_str("@Environment(\\.colorScheme) private var nexaColorScheme\n");
    }
    if features.app_uses_size_class {
        indent(out, 1);
        out.push_str("@Environment(\\.horizontalSizeClass) private var nexaHorizontalSizeClass\n");
        indent(out, 1);
        out.push_str("@Environment(\\.verticalSizeClass) private var nexaVerticalSizeClass\n");
    }
    if features.uses_navigation_back {
        indent(out, 1);
        out.push_str("@Environment(\\.dismiss) private var nexaDismiss\n");
    }
    out.push_str("\n    init(");
    let mut init_parameters = Vec::new();
    init_parameters.extend(screen.parameters.iter().map(|parameter| {
        format!(
            "_ {}: {}",
            nexa_codegen::names::state_name(&parameter.name),
            swift_type(&parameter.ty)
        )
    }));
    init_parameters.extend(module.states.iter().filter_map(|state| {
        if !screen_needs_app_state(screen, state, features) {
            return None;
        }
        if screen_state_is_passed_as_binding(state) {
            Some(format!(
                "{}: Binding<{}>",
                nexa_codegen::names::state_name(&state.name),
                swift_type(&state.ty)
            ))
        } else if state.is_native_class_constructor_binding() && !state.mutable {
            Some(format!(
                "{}: {}",
                nexa_codegen::names::state_name(&state.name),
                swift_type(&state.ty)
            ))
        } else {
            None
        }
    }));
    out.push_str(&init_parameters.join(", "));
    if init_parameters.is_empty() && !has_signals {
        out.push_str(") {}\n\n");
    } else {
        out.push_str(") {\n");
        for parameter in &screen.parameters {
            let name = nexa_codegen::names::state_name(&parameter.name);
            out.push_str(&format!("        self.{name} = {name}\n"));
        }
        for state in &module.states {
            if !screen_needs_app_state(screen, state, features) {
                continue;
            }
            if screen_state_is_passed_as_binding(state) {
                let name = nexa_codegen::names::state_name(&state.name);
                out.push_str(&format!("        self._{name} = {name}\n"));
            } else if state.is_native_class_constructor_binding() && !state.mutable {
                let name = nexa_codegen::names::state_name(&state.name);
                out.push_str(&format!("        self.{name} = {name}\n"));
            }
        }
        if has_signals {
            let mut writer = nexa_codegen::SourceWriter::new();
            render_state_initializers_in_init(&screen.states, 2, &mut writer);
            out.push_str(&writer.finish());
        }
        out.push_str("    }\n\n");
    }
    lifecycle::render_screen_focus_state(
        screen.on_focus.as_deref(),
        screen.on_blur.as_deref(),
        1,
        out,
    );
    if has_focus_hooks {
        out.push('\n');
    }
    out.push_str("    var body: some View {\n");
    if let Some(nav_title) = &screen.navigation_title {
        let title_expr = nav_title
            .title
            .as_ref()
            .map(expression)
            .unwrap_or_else(|| "\"\"".to_owned());
        let is_inline = !matches!(nav_title.mode, Some(nexa_ir::NavigationTitleMode::Large));
        let is_leading = matches!(
            nav_title.alignment,
            Some(nexa_ir::NavigationTitleAlignment::Leading)
        );
        let back_title = nav_title
            .back_title
            .as_ref()
            .map(expression)
            .unwrap_or_else(|| "nil".to_owned());
        out.line_at(
            2,
            format_args!(
                "NexaNavigationScreenPrimitive(title: {title_expr}, inline: {is_inline}, leadingTitle: {is_leading}, hideBackButton: {}, backTitle: {back_title}) {{",
                crate::generator::engine::expressions::property_bool_expression(
                    &nav_title.hide_back_button
                ),
            ),
        );
        out.push_str("            Group {\n");
        render_children(&screen.body, module, features, 4, out);
        out.push_str(
            "\n            }\n                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)\n",
        );
        out.push_str("        }\n");
        for toolbar in &nav_title.toolbars {
            super::bottom_bar::render_navigation_toolbar(toolbar, module, features, 2, out);
            out.push('\n');
        }
        if !nav_title.custom_content.is_empty() {
            out.line_at(2, format_args!(".toolbar {{"));
            out.line_at(3, format_args!("ToolbarItem(placement: .principal) {{"));
            render_children(&nav_title.custom_content, module, features, 4, out);
            out.push('\n');
            out.line_at(3, format_args!("}}"));
            out.line_at(2, format_args!("}}"));
        } else if let (Some(title), Some(subtitle)) = (&nav_title.title, &nav_title.subtitle) {
            let align = if is_leading { ".leading" } else { ".center" };
            let frame_align = if is_leading {
                ".frame(maxWidth: .infinity, alignment: .leading)"
            } else {
                ""
            };
            let title_style = nav_title.tint.as_ref().map_or_else(String::new, |tint| {
                format!(
                    ".foregroundStyle({})",
                    crate::generator::engine::colors::expression_for_color(tint)
                )
            });
            let subtitle_style = nav_title.tint.as_ref().map_or_else(
                || ".foregroundStyle(.secondary)".to_owned(),
                |tint| {
                    format!(
                        ".foregroundStyle({}.opacity(0.72))",
                        crate::generator::engine::colors::expression_for_color(tint)
                    )
                },
            );
            out.line_at(2, format_args!(".toolbar {{"));
            out.line_at(3, format_args!("ToolbarItem(placement: .principal) {{"));
            out.line_at(4, format_args!("VStack(alignment: {align}, spacing: 0) {{"));
            out.line_at(
                5,
                format_args!(
                    "Text({}).font(.headline).lineLimit(1){title_style}",
                    expression(title)
                ),
            );
            out.line_at(
                5,
                format_args!(
                    "Text({}).font(.caption){subtitle_style}.lineLimit(1)",
                    expression(subtitle)
                ),
            );
            out.line_at(4, format_args!("}}{frame_align}"));
            out.line_at(3, format_args!("}}"));
            out.line_at(2, format_args!("}}"));
        }
        if let Some(binding_name) = &nav_title.searchable {
            let prompt_arg = nav_title
                .search_prompt
                .as_ref()
                .map(|expr| format!(", prompt: Text({})", expression(expr)))
                .unwrap_or_default();
            out.line_at(
                2,
                format_args!(
                    ".searchable(text: ${}{prompt_arg})",
                    nexa_codegen::names::state_name(binding_name)
                ),
            );
        }
        if let Some(bg) = &nav_title.background {
            out.line_at(
                2,
                format_args!(
                    ".toolbarBackground({}, for: .navigationBar)",
                    crate::generator::engine::colors::expression_for_color(bg)
                ),
            );
            out.line_at(
                2,
                format_args!(".toolbarBackground(.visible, for: .navigationBar)"),
            );
        }
        if let Some(tint) = &nav_title.tint {
            out.line_at(
                2,
                format_args!(
                    ".tint({})",
                    crate::generator::engine::colors::expression_for_color(tint)
                ),
            );
        }
    } else {
        out.push_str("        Group {\n");
        render_children(&screen.body, module, features, 3, out);
        out.push_str(
            "\n        }\n            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)\n",
        );
        out.push_str("            .environment(\\.nexaEdgeToEdgeRoot, true)\n");
    }
    lifecycle::render_on_appear(screen.on_appear.as_deref(), screen.on_appear_async, 2, out);
    lifecycle::render_screen_focus_modifiers(
        screen.on_focus.as_deref(),
        screen.on_blur.as_deref(),
        2,
        out,
    );
    lifecycle::render_on_disappear(
        screen.on_disappear.as_deref(),
        &lifecycle::task_handles(&screen.states),
        cancel_task_scope,
        2,
        out,
    );
    if screen.return_type.is_some() {
        out.push_str("\n            .onDisappear { NexaNavigationResultRegistry.shared.cancelIfPending(id: nexaRouteIdentity) }");
    }
    status_bar::render(screen.status_bar.or(module.status_bar), 2, out);
    out.push_str("\n    }\n");
    let mut helper_nodes = screen.body.clone();
    if let Some(nav_title) = &screen.navigation_title {
        helper_nodes.extend(nav_title.toolbars.iter().cloned());
        helper_nodes.extend(nav_title.custom_content.iter().cloned());
    }
    super::bottom_bar::render_bottom_bar_helpers(&helper_nodes, module, features, out);
    let screen_export_slots: Vec<(nexa_ir::State, u32)> = screen
        .states
        .iter()
        .filter(|state| crate::generator::aot_exportable_state(state))
        .map(|state| {
            (
                state.clone(),
                crate::generator::aot_stable_u32(&format!(
                    "{}::screen-state::{}::{}",
                    module.app_name, screen.name, state.name
                )),
            )
        })
        .collect();
    crate::generator::render_aot_state_exporter(
        out,
        &module.app_name,
        crate::generator::aot_stable_u32(&format!(
            "{}::owner::screen::{}",
            module.app_name, screen.name
        )),
        &screen_export_slots,
    );
    out.push_str("}\n");
}

fn screen_view_name(screen: ScreenId) -> String {
    format!("NexaScreen{}", screen.0)
}

fn route_value(
    destination: ScreenId,
    arguments: &[Expr],
    transition: Option<nexa_ir::NavigationTransitionPreset>,
    source_id: Option<&str>,
    animation: Option<nexa_ir::AnimationSpec>,
) -> String {
    let route = navigation_case_name(destination);
    let mut values = vec!["UUID()".to_owned()];
    values.extend(arguments.iter().map(expression));
    values.push(match transition {
        Some(nexa_ir::NavigationTransitionPreset::Native) => ".native".to_owned(),
        Some(nexa_ir::NavigationTransitionPreset::Fade) => ".fade".to_owned(),
        Some(nexa_ir::NavigationTransitionPreset::Slide) => ".slide".to_owned(),
        Some(nexa_ir::NavigationTransitionPreset::Zoom) => ".zoom".to_owned(),
        None => "nil".to_owned(),
    });
    values.push(
        source_id
            .map(str::to_owned)
            .unwrap_or_else(|| "nil".to_owned()),
    );
    values.push(swift_navigation_animation(animation));
    format!("NexaNavigationRoute.{route}({})", values.join(", "))
}

fn swift_navigation_animation(animation: Option<nexa_ir::AnimationSpec>) -> String {
    use nexa_ir::{AnimationEasing, AnimationSpec};

    let Some(animation) = animation else {
        return "nil".to_owned();
    };
    match animation {
        AnimationSpec::Spring { response, damping } => {
            let physics = nexa_codegen::animation::spring_physics(response, damping);
            format!(
                ".spring(stiffness: {}, damping: {})",
                physics.stiffness, physics.damping_coefficient
            )
        }
        AnimationSpec::Tween {
            duration,
            delay,
            easing,
        } => {
            let (x1, y1, x2, y2) = match easing {
                AnimationEasing::Linear => (0.0, 0.0, 1.0, 1.0),
                AnimationEasing::EaseIn => (0.4, 0.0, 1.0, 1.0),
                AnimationEasing::EaseOut => (0.0, 0.0, 0.2, 1.0),
                AnimationEasing::EaseInOut => (0.4, 0.0, 0.2, 1.0),
                AnimationEasing::CubicBezier { x1, y1, x2, y2 } => {
                    (x1 as f64, y1 as f64, x2 as f64, y2 as f64)
                }
            };
            format!(
                ".tween(duration: {duration}, delay: {delay}, x1: {x1}, y1: {y1}, x2: {x2}, y2: {y2})"
            )
        }
        AnimationSpec::EaseIn => {
            ".tween(duration: 0.3, delay: 0.0, x1: 0.4, y1: 0.0, x2: 1.0, y2: 1.0)".to_owned()
        }
        AnimationSpec::EaseOut => {
            ".tween(duration: 0.3, delay: 0.0, x1: 0.0, y1: 0.0, x2: 0.2, y2: 1.0)".to_owned()
        }
        AnimationSpec::EaseInOut => {
            ".tween(duration: 0.3, delay: 0.0, x1: 0.4, y1: 0.0, x2: 0.2, y2: 1.0)".to_owned()
        }
        AnimationSpec::Linear => {
            ".tween(duration: 0.3, delay: 0.0, x1: 0.0, y1: 0.0, x2: 1.0, y2: 1.0)".to_owned()
        }
    }
}

fn navigation_shared_source_id(children: &[Node]) -> Option<String> {
    struct Sources(Vec<(nexa_ir::SharedTransitionKind, String)>);
    impl nexa_ir::walk::IrVisitor for Sources {
        fn visit_node(&mut self, node: &Node) {
            if matches!(node, Node::NavigationLink { .. }) {
                return;
            }
            if let Node::SharedTransition {
                kind,
                source: true,
                id: Expr::String(id),
                ..
            } = node
            {
                self.0.push((*kind, id.clone()));
            }
            nexa_ir::walk::walk_node_children(node, self);
        }
    }
    let mut sources = Sources(Vec::new());
    sources.visit_nodes(children);
    let containers = sources
        .0
        .iter()
        .filter(|(kind, _)| *kind == nexa_ir::SharedTransitionKind::Container)
        .collect::<Vec<_>>();
    if containers.len() == 1 {
        return Some(format!("Container:{}", containers[0].1));
    }
    if containers.is_empty() {
        let elements = sources
            .0
            .iter()
            .filter(|(kind, _)| *kind == nexa_ir::SharedTransitionKind::Element)
            .collect::<Vec<_>>();
        if elements.len() == 1 {
            return Some(format!("Element:{}", elements[0].1));
        }
    }
    None
}

fn swift_transition_preset(
    transition: Option<nexa_ir::NavigationTransitionPreset>,
) -> &'static str {
    match transition {
        Some(nexa_ir::NavigationTransitionPreset::Native) | None => "nil",
        Some(nexa_ir::NavigationTransitionPreset::Fade) => ".fade",
        Some(nexa_ir::NavigationTransitionPreset::Slide) => ".slide",
        Some(nexa_ir::NavigationTransitionPreset::Zoom) => ".zoom",
    }
}

fn screen_call(
    module: &Module,
    screen: ScreenId,
    arguments: &[Expr],
    route_identity: &str,
    features: &Features,
) -> String {
    let target_screen = module.screens.iter().find(|item| item.id == screen);
    let mut values = Vec::new();
    values.extend(arguments.iter().map(expression));
    for state in &module.states {
        if target_screen.is_some_and(|item| !screen_needs_app_state(item, state, features)) {
            continue;
        }
        let name = nexa_codegen::names::state_name(&state.name);
        if screen_state_is_passed_as_binding(state) {
            let binding = if state.is_native_class_constructor_binding() {
                format!("Binding(get: {{ {name} }}, set: {{ {name} = $0 }})")
            } else {
                format!("${name}")
            };
            values.push(format!("{name}: {binding}"));
        } else if state.is_native_class_constructor_binding() && !state.mutable {
            values.push(format!("{name}: {name}"));
        }
    }
    format!(
        "{}({}).id({route_identity}).environment(\\.nexaRouteIdentity, {route_identity})",
        screen_view_name(screen),
        values.join(", ")
    )
}

fn screen_needs_app_state(screen: &nexa_ir::Screen, state: &State, features: &Features) -> bool {
    if screen_contains_navigation_stack(screen) {
        return true;
    }
    features
        .facts
        .ui
        .screens
        .get(&screen.name)
        .is_none_or(|scope| scope.referenced_states.contains(&state.name))
}

fn screen_contains_navigation_stack(screen: &nexa_ir::Screen) -> bool {
    let mut found = false;
    walk_ir(
        &screen.body,
        &mut |node| {
            found |= matches!(node, Node::NavigationStack { .. });
        },
        &mut |_| {},
    );
    found
}

fn screen_state_is_passed_as_binding(state: &State) -> bool {
    state.mutable
        || (state.is_native_class_instance_binding()
            && !state.is_native_class_constructor_binding())
}
