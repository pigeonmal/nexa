use nexa_codegen::SourceWriter;
use nexa_codegen::names::{navigation_route_name, state_name};
use nexa_ir::{Expr, Module, Node, ScreenId, State, Type};

use crate::generator::{
    components::{appearance, bottom_bar, render_children},
    engine::types::kotlin_type,
    features::Features,
    utils::{indent, kotlin_string},
};

use crate::generator::engine::imports::{ImportContext, ImportSet};

use super::RenderScope;

pub(crate) fn imports(context: &ImportContext<'_>, imports: &mut ImportSet) {
    let features = context.features;
    imports.add(
        !features.facts.task_launch_scopes.screens.is_empty(),
        "androidx.lifecycle.lifecycleScope",
    );
    imports.add(context.has_navigation, "android.app.Activity");
    imports.add(context.has_navigation, "android.content.Context");
    imports.add(context.has_navigation, "android.content.ContextWrapper");
    imports.add(context.has_navigation, "android.net.Uri");
    imports.add(
        context.has_navigation,
        "androidx.compose.runtime.LaunchedEffect",
    );
    imports.add(context.has_navigation, "androidx.compose.runtime.getValue");
    imports.add(
        context.has_navigation,
        "androidx.compose.foundation.layout.Box",
    );
    imports.add(
        context.has_navigation,
        "androidx.compose.foundation.background",
    );
    imports.add(
        context.has_navigation,
        "androidx.compose.foundation.layout.fillMaxSize",
    );
    imports.add(
        context.has_navigation,
        "androidx.compose.foundation.layout.padding",
    );
    imports.add(
        context.has_navigation,
        "androidx.compose.material3.IconButton",
    );
    imports.add(context.has_navigation, "androidx.compose.material3.Text");
    imports.add(context.has_navigation, "androidx.compose.material3.Icon");
    imports.add(
        context.has_navigation,
        "androidx.compose.material.icons.Icons",
    );
    imports.add(
        context.has_navigation,
        "androidx.compose.material.icons.automirrored.filled.ArrowBack",
    );
    imports.add(
        context.has_navigation,
        "androidx.compose.ui.input.nestedscroll.nestedScroll",
    );
    imports.add(context.has_navigation, "androidx.compose.ui.Modifier");
    imports.add(
        context.has_navigation,
        "androidx.compose.ui.platform.LocalContext",
    );
    imports.add(
        features.uses_navigation_back,
        "androidx.compose.material3.TextButton",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.foundation.clickable",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.foundation.layout.Row",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.ui.Alignment",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.material3.Icon",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.material3.MaterialTheme",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.material.icons.Icons",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.material.icons.filled.ChevronRight",
    );
    imports.add(
        features.uses_navigation_link,
        "androidx.compose.foundation.layout.size",
    );
    imports.add(features.uses_navigation_link, "androidx.compose.ui.unit.dp");
    imports.add(
        features.uses_navigation_back,
        "androidx.compose.material3.Text",
    );
    imports.add(
        context.has_navigation,
        "androidx.navigation.NavHostController",
    );
    imports.add(
        context.has_navigation,
        "androidx.navigation.compose.NavHost",
    );
    imports.add(
        context.has_navigation,
        "androidx.navigation.compose.composable",
    );
    imports.add(
        context.has_navigation,
        "androidx.navigation.compose.rememberNavController",
    );
    imports.add(
        context.has_navigation,
        "androidx.navigation.compose.currentBackStackEntryAsState",
    );
}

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
    let route = route_value(scope.module, destination, arguments);
    let guard_default =
        nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::NavigationLink)
            .effective_bool_default("guard")
            .expect("NavigationLink contract must declare a boolean effective default for guard");
    let enabled = guard.map_or_else(
        || guard_default.to_string(),
        crate::generator::engine::expressions::property_bool_expression,
    );
    let on_click = match presentation {
        nexa_ir::NavigationPresentation::Card => {
            let navigate = format!(
                "navController.navigate({route}); nexaNavigationMotionRegistry?.recordTop(navController)"
            );
            if let Some(motion) = super::navigation_motion::motion_expression(transition, animation)
            {
                format!("run {{ nexaNavigationMotionRegistry?.pending = {motion}; {navigate} }}")
            } else {
                format!("navController.navigate({route})")
            }
        }
        nexa_ir::NavigationPresentation::Sheet => {
            let detents_lit = detents
                .iter()
                .map(|d| format!("{d}f"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "nexaModalRoute?.value = NexaPresentedModalRoute(route = {route}, presentation = \"Sheet\", detents = listOf({detents_lit}))"
            )
        }
        nexa_ir::NavigationPresentation::FullScreen => {
            format!(
                "nexaModalRoute?.value = NexaPresentedModalRoute(route = {route}, presentation = \"FullScreen\", detents = emptyList())"
            )
        }
    };
    let primitive = nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::NavigationLink)
        .kotlin_primitive
        .expect("NavigationLink primitive must come from its shared component contract");
    out.line_at(depth, format_args!("{primitive}("));
    out.line_at(depth + 1, format_args!("enabled = {enabled},"));
    out.line_at(depth + 1, format_args!("onClick = {{ {on_click} }},"));
    let is_disclosure_label = presentation == nexa_ir::NavigationPresentation::Card
        && matches!(children, [Node::Text { .. }]);
    out.line_at(
        depth + 1,
        format_args!("isDisclosureLabel = {is_disclosure_label},"),
    );
    out.line_at(depth, format_args!(") {{"));
    render_children(children, scope.module, scope.features, depth + 1, out);
    out.push('\n');
    out.line_at(depth, format_args!("}}"));
}

pub(crate) fn render_toolbar_link(
    destination: ScreenId,
    arguments: &[Expr],
    guard: Option<&nexa_ir::BoolExpression>,
    children: &[Node],
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    if matches!(guard, Some(nexa_ir::BoolExpression::Static(false))) {
        render_children(children, scope.module, scope.features, depth, out);
        return;
    }
    let route = route_value(scope.module, destination, arguments);
    let guard_default =
        nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::NavigationLink)
            .effective_bool_default("guard")
            .expect("NavigationLink contract must declare a boolean effective default for guard");
    let enabled = guard.map_or_else(
        || guard_default.to_string(),
        crate::generator::engine::expressions::property_bool_expression,
    );
    out.line_at(
        depth,
        format_args!(
            "IconButton(onClick = {{ navController.navigate({route}) }}, enabled = {enabled}) {{"
        ),
    );
    render_children(children, scope.module, scope.features, depth + 1, out);
    out.push('\n');
    crate::generator::utils::indent(out, depth);
    out.push('}');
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
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let NavigationTitleOptions {
        mode,
        alignment,
        show_native_bar,
        transition,
        animation,
    } = title;
    let app_appearance_mode = appearance::module_mode(module, root);
    indent(out, depth);
    out.push_str("val navController = rememberNavController()\n");
    indent(out, depth);
    out.push_str("val nexaTabActive = LocalNexaTabActive.current\n");
    indent(out, depth);
    out.push_str("val nexaTabResetRevision = LocalNexaTabResetRevision.current\n");
    indent(out, depth);
    out.push_str("val nexaModalRoute = androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<NexaPresentedModalRoute?>(null) }\n");
    out.line_at(depth, format_args!("val nexaNavigationMotionRegistry = androidx.compose.runtime.remember {{ NexaNavigationMotionRegistry() }}"));
    indent(out, depth);
    out.push_str("LaunchedEffect(nexaTabActive, navController) { navController.enableOnBackPressed(nexaTabActive) }\n");
    indent(out, depth);
    out.push_str("LaunchedEffect(nexaTabResetRevision) { if (nexaTabResetRevision > 0) navController.popBackStack(navController.graph.startDestinationId, inclusive = false) }\n");
    indent(out, depth);
    out.push_str("val nexaCurrentBackStackEntry by navController.currentBackStackEntryAsState()\n");
    indent(out, depth);
    out.push_str("val nexaNavigationStackDepth = LocalNexaNavigationStackDepth.current + if (nexaCurrentBackStackEntry != null && navController.previousBackStackEntry != null) 1 else 0\n");
    indent(out, depth);
    out.push_str("CompositionLocalProvider(\n");
    out.line_at(
        depth + 1,
        format_args!("LocalNexaModalRoute provides nexaModalRoute,"),
    );
    out.line_at(
        depth + 1,
        format_args!("LocalNexaNavigationStackDepth provides nexaNavigationStackDepth,"),
    );
    out.line_at(
        depth + 1,
        format_args!("LocalNexaNavigationMotionRegistry provides nexaNavigationMotionRegistry,"),
    );
    if features.uses_shared_elements {
        out.line_at(
            depth + 1,
            format_args!(
                "LocalNexaSharedTransitionStackKey provides navController.hashCode().toString(),"
            ),
        );
    }
    out.line_at(depth, format_args!(") {{"));
    indent(out, depth);
    out.push_str("NavHost(\n");
    indent(out, depth + 1);
    out.push_str("navController = navController,\n");
    out.line_at(
        depth + 1,
        format_args!(
            "startDestination = {},",
            route_value(module, root, arguments)
        ),
    );
    super::navigation_motion::render_host_arguments(module, transition, animation, depth + 1, out);
    indent(out, depth);
    out.push_str(") {\n");
    for screen in &module.screens {
        indent(out, depth + 1);
        let route = route_pattern(screen);
        out.push_str(&format!(
            "composable(route = {}) {{ backStackEntry ->\n",
            kotlin_string(&route)
        ));
        out.line_at(
            depth + 2,
            format_args!("androidx.compose.runtime.DisposableEffect(backStackEntry.id) {{ onDispose {{ nexaNavigationMotionRegistry.forget(backStackEntry.id) }} }}"),
        );
        let theme_depth = depth + 2;
        let themed_content_depth = if app_appearance_mode.is_some() {
            theme_depth + 2
        } else {
            theme_depth
        };
        if let Some(mode) = &app_appearance_mode {
            appearance::render_theme_start(mode, theme_depth, out);
        }
        let status_bar_config = screen.status_bar.or(module.status_bar);
        let wrap_status_bar_background =
            crate::generator::components::status_bar::render_background_start(
                status_bar_config,
                themed_content_depth,
                out,
            );
        let parameter_arguments =
            resolve_composable_route_arguments(screen, themed_content_depth, out);
        render_screen_call(
            screen,
            &parameter_arguments,
            ScreenCallContext {
                is_root: screen.id == root,
                title_mode: mode,
                title_alignment: alignment,
                show_navigation_bar: show_native_bar,
            },
            features,
            themed_content_depth,
            out,
        );
        if wrap_status_bar_background {
            crate::generator::components::status_bar::render_background_end(
                themed_content_depth,
                out,
            );
        }
        if app_appearance_mode.is_some() {
            appearance::render_theme_end(theme_depth, out);
        }
        indent(out, depth + 1);
        out.push_str("}\n");
    }
    indent(out, depth);
    out.push('}');
    out.push('\n');
    render_deep_link_dispatch(module, depth, out);
    let has_modal_routes = features.uses_modal_navigation;
    if has_modal_routes {
        indent(out, depth);
        out.push_str("nexaModalRoute.value?.let { modal ->\n");
        indent(out, depth + 1);
        out.push_str("val modalNavController = rememberNavController()\n");
        indent(out, depth + 1);
        out.push_str("val modalContent: @Composable () -> Unit = {\n");
        indent(out, depth + 2);
        out.push_str("val modalHostRoute = androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<NexaPresentedModalRoute?>(null) }\n");
        indent(out, depth + 2);
        out.push_str("CompositionLocalProvider(\n");
        out.line_at(
            depth + 3,
            format_args!("LocalNexaModalRoute provides modalHostRoute,"),
        );
        out.line_at(
            depth + 3,
            format_args!("LocalNexaModalDismiss provides {{ nexaModalRoute.value = null }},"),
        );
        out.line_at(
            depth + 3,
            format_args!(
                "LocalNexaNavigationMotionRegistry provides nexaNavigationMotionRegistry,"
            ),
        );
        if features.uses_shared_elements {
            out.line_at(
                depth + 3,
                format_args!("LocalNexaSharedTransitionStackKey provides modalNavController.hashCode().toString(),"),
            );
        }
        out.line_at(depth + 2, format_args!(") {{"));
        indent(out, depth + 3);
        out.push_str("NavHost(\n");
        out.line_at(
            depth + 4,
            format_args!("navController = modalNavController,"),
        );
        out.line_at(depth + 4, format_args!("startDestination = modal.route,"));
        super::navigation_motion::render_host_arguments(
            module,
            transition,
            animation,
            depth + 4,
            out,
        );
        indent(out, depth + 3);
        out.push_str(") {\n");
        for screen in &module.screens {
            indent(out, depth + 4);
            let route = route_pattern(screen);
            out.push_str(&format!(
                "composable(route = {}) {{ backStackEntry ->\n",
                kotlin_string(&route)
            ));
            let parameter_arguments = resolve_composable_route_arguments(screen, depth + 5, out);
            indent(out, depth + 5);
            out.push_str(&format!("{}(\n", screen_composable_name(screen.id)));
            out.line_at(
                depth + 6,
                format_args!("navController = modalNavController,"),
            );
            out.line_at(
                depth + 6,
                format_args!("nexaBackStackEntry = backStackEntry,"),
            );
            for (parameter, value) in screen.parameters.iter().zip(&parameter_arguments) {
                out.line_at(
                    depth + 6,
                    format_args!("{} = {},", state_name(&parameter.name), value),
                );
            }
            out.line_at(depth + 6, format_args!("nexaIsRoot = true,"));
            out.line_at(depth + 6, format_args!("nexaShowNavigationBar = true,"));
            out.line_at(depth + 6, format_args!("nexaTitleInline = true,"));
            out.line_at(depth + 6, format_args!("nexaLeadingTitle = false,"));
            if features.uses_shared_elements {
                out.line_at(
                    depth + 6,
                    format_args!("nexaAnimatedVisibilityScope = this,"),
                );
            }
            out.line_at(depth + 5, format_args!(")"));
            indent(out, depth + 4);
            out.push_str("}\n");
        }
        indent(out, depth + 3);
        out.push_str("}\n");
        indent(out, depth + 2);
        out.push_str("}\n");
        indent(out, depth + 1);
        out.push_str("}\n");
        indent(out, depth + 1);
        out.push_str("if (modal.presentation == \"Sheet\") {\n");
        indent(out, depth + 2);
        out.push_str("val detents = modal.detents.ifEmpty { listOf(1f) }\n");
        out.line_at(depth + 2, format_args!("NexaBottomSheetPrimitive("));
        out.line_at(depth + 3, format_args!("externalPresented = true,"));
        out.line_at(
            depth + 3,
            format_args!("onExternalPresentedChange = {{ if (!it) nexaModalRoute.value = null }},"),
        );
        out.line_at(
            depth + 3,
            format_args!("contentSized = false, contentPadding = 0.dp, cornerRadius = null,"),
        );
        out.line_at(
            depth + 3,
            format_args!("detents = detents, initialDetent = detents.first(),"),
        );
        out.line_at(
            depth + 3,
            format_args!("showDragIndicator = true, allowsDismissal = true,"),
        );
        out.line_at(
            depth + 3,
            format_args!("allowsBackgroundInteraction = false, shouldDismissOnBackPress = true,"),
        );
        out.line_at(
            depth + 3,
            format_args!("backgroundColor = null, scrimColor = null, onDismiss = {{}},"),
        );
        out.line_at(depth + 2, format_args!(") {{"));
        indent(out, depth + 3);
        out.push_str("modalContent()\n");
        indent(out, depth + 2);
        out.push_str("}\n");
        indent(out, depth + 1);
        out.push_str("} else {\n");
        indent(out, depth + 2);
        out.push_str("androidx.compose.ui.window.Dialog(\n");
        indent(out, depth + 3);
        out.push_str("onDismissRequest = { nexaModalRoute.value = null },\n");
        indent(out, depth + 3);
        out.push_str("properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),\n");
        indent(out, depth + 2);
        out.push_str(") { modalContent() }\n");
        indent(out, depth + 1);
        out.push_str("}\n");
        indent(out, depth);
        out.push_str("}\n");
    }
    indent(out, depth);
    out.push_str("}");
}

fn resolve_composable_route_arguments(
    screen: &nexa_ir::Screen,
    depth: usize,
    out: &mut SourceWriter,
) -> Vec<String> {
    if !screen_has_non_scalar_route_params(screen) {
        return screen
            .parameters
            .iter()
            .map(route_parameter_expression)
            .collect();
    }
    out.line_at(
        depth,
        format_args!("val nexaArgToken = backStackEntry.arguments?.getString(\"__nexaArgToken\")"),
    );
    out.line_at(
        depth,
        format_args!(
            "val nexaArgs = NexaRuntime.getRouteArg<NexaRouteArgs{}>(nexaArgToken)",
            screen.id.0
        ),
    );
    out.line_at(
        depth,
        format_args!(
            "androidx.compose.runtime.DisposableEffect(backStackEntry) {{ onDispose {{ if (backStackEntry.lifecycle.currentState == androidx.lifecycle.Lifecycle.State.DESTROYED) NexaRuntime.removeRouteArg(nexaArgToken) }} }}"
        ),
    );
    screen
        .parameters
        .iter()
        .map(|parameter| format!("nexaArgs.{}", state_name(&parameter.name)))
        .collect()
}

pub(crate) fn module_uses_modal_presentation(module: &Module) -> bool {
    use nexa_ir::walk::IrVisitor;
    struct ModalActionVisitor(bool);
    impl IrVisitor for ModalActionVisitor {
        fn visit_node(&mut self, node: &Node) {
            if let Node::NavigationLink { presentation, .. } = node {
                self.0 |= *presentation != nexa_ir::NavigationPresentation::Card;
            }
            nexa_ir::walk::walk_node_children(node, self);
        }
        fn visit_action(&mut self, action: &nexa_ir::Action) {
            match action {
                nexa_ir::Action::NavigationPush { presentation, .. } => {
                    self.0 |= *presentation != nexa_ir::NavigationPresentation::Card;
                }
                nexa_ir::Action::NavigationCommand(cmd) => {
                    if let nexa_ir::NavigationCommand::Push { presentation, .. } = cmd.as_ref() {
                        self.0 |= *presentation != nexa_ir::NavigationPresentation::Card;
                    }
                }
                _ => {}
            }
            nexa_ir::walk::walk_action_children(action, self);
        }
    }
    let mut visitor = ModalActionVisitor(false);
    visitor.visit_nodes(&module.body);
    for actions in [
        module.on_appear.as_deref(),
        module.on_disappear.as_deref(),
        module.on_active.as_deref(),
        module.on_inactive.as_deref(),
        module.on_background.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        visitor.visit_actions(actions);
    }
    for function in &module.functions {
        if let Some(actions) = &function.body_actions {
            visitor.visit_actions(actions);
        }
    }
    for screen in &module.screens {
        visitor.visit_nodes(&screen.body);
        if let Some(title) = &screen.navigation_title {
            visitor.visit_nodes(&title.custom_content);
            visitor.visit_nodes(&title.toolbars);
        }
        for actions in [
            screen.on_appear.as_deref(),
            screen.on_disappear.as_deref(),
            screen.on_focus.as_deref(),
            screen.on_blur.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            visitor.visit_actions(actions);
        }
    }
    for component in &module.components {
        visitor.visit_nodes(&component.body);
        for actions in [
            component.on_appear.as_deref(),
            component.on_disappear.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            visitor.visit_actions(actions);
        }
        for method in &component.ref_methods {
            if let Some(actions) = &method.body_actions {
                visitor.visit_actions(actions);
            }
        }
    }
    visitor.0
}

/// Emit each screen body once as a local composable in the app function.
/// Navigation hosts call these functions instead of inlining every route body
/// into every host. This keeps nested per-tab NavigationStacks finite while
/// retaining access to app state through Kotlin's lexical scope.
pub(crate) fn render_screen_functions(
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let opt_in_annotations = [
        "androidx.compose.material3.ExperimentalMaterial3Api::class",
        "androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class",
        "androidx.compose.foundation.layout.ExperimentalLayoutApi::class",
        "androidx.compose.foundation.ExperimentalFoundationApi::class",
    ];
    let mut screens = module.screens.iter().collect::<Vec<_>>();
    // A screen that contains its own NavigationStack calls the other screen
    // composables from inside that host. Emit those owners after their route
    // targets so Kotlin's local declarations are in scope at each call site.
    screens.sort_by_key(|screen| screen_contains_navigation_stack(screen));
    for screen in &screens {
        if screen_has_non_scalar_route_params(screen) {
            render_route_args_type(screen, depth, out);
            out.push('\n');
        }
        if screen.states.iter().any(|state| !state.derived) {
            render_route_state_type(screen, depth, out);
            out.push('\n');
        }
    }
    for screen in screens {
        out.push('\n');
        indent(out, depth);
        out.push_str(&format!("@OptIn({})\n", opt_in_annotations.join(", ")));
        out.line_at(depth, format_args!("@Composable"));
        indent(out, depth);
        out.push_str(&format!("fun {}(\n", screen_composable_name(screen.id)));
        out.line_at(depth + 1, format_args!("navController: NavHostController,"));
        out.line_at(
            depth + 1,
            format_args!("nexaBackStackEntry: androidx.navigation.NavBackStackEntry,"),
        );
        for parameter in &screen.parameters {
            out.line_at(
                depth + 1,
                format_args!(
                    "{}: {},",
                    state_name(&parameter.name),
                    kotlin_type(&parameter.ty)
                ),
            );
        }
        out.line_at(depth + 1, format_args!("nexaIsRoot: Boolean,"));
        out.line_at(depth + 1, format_args!("nexaShowNavigationBar: Boolean,"));
        out.line_at(depth + 1, format_args!("nexaTitleInline: Boolean,"));
        out.line_at(depth + 1, format_args!("nexaLeadingTitle: Boolean,"));
        if features.uses_shared_elements {
            out.line_at(
                depth + 1,
                format_args!("nexaAnimatedVisibilityScope: AnimatedVisibilityScope,"),
            );
        }
        out.line_at(depth, format_args!(") {{"));
        out.line_at(
            depth + 1,
            format_args!("val nexaModalRoute = LocalNexaModalRoute.current"),
        );
        out.line_at(
            depth + 1,
            format_args!("val nexaModalDismiss = LocalNexaModalDismiss.current"),
        );
        out.line_at(
            depth + 1,
            format_args!(
                "val nexaNavigationMotionRegistry = LocalNexaNavigationMotionRegistry.current"
            ),
        );
        if screen.return_type.is_some() {
            out.line_at(
                depth + 1,
                format_args!(
                    "val nexaResultId = nexaBackStackEntry.arguments?.getString(\"__nexaResultId\")"
                ),
            );
            out.line_at(
                depth + 1,
                format_args!("androidx.activity.compose.BackHandler(enabled = nexaResultId != null) {{ nexaResultId?.let {{ NexaNavigationResultRegistry.cancelIfPending(it) }}; if (navController.previousBackStackEntry != null) navController.popBackStack() else nexaModalDismiss?.invoke() }}"),
            );
            out.line_at(
                depth + 1,
                format_args!(
                    "androidx.compose.runtime.DisposableEffect(nexaBackStackEntry) {{ val nexaResultCancellationObserver = androidx.lifecycle.LifecycleEventObserver {{ _, event -> if (event == androidx.lifecycle.Lifecycle.Event.ON_DESTROY) nexaResultId?.let {{ NexaNavigationResultRegistry.cancelIfPending(it) }} }}; nexaBackStackEntry.lifecycle.addObserver(nexaResultCancellationObserver); onDispose {{ nexaBackStackEntry.lifecycle.removeObserver(nexaResultCancellationObserver) }} }}"
                ),
            );
        }

        if features.screen_uses_task_scope(&screen.name) {
            out.line_at(
                depth + 1,
                // A pushed result screen temporarily covers this destination. The
                // route's lifecycle survives that composition change, so awaited
                // navigation results can resume the originating task.
                format_args!("val nexaTaskScope = nexaBackStackEntry.lifecycleScope"),
            );
        }
        let route_state = route_state_variable_name(screen.id);
        if screen.states.iter().any(|state| !state.derived) {
            render_route_state_access(screen, &route_state_name(screen.id), depth + 1, out);
        }
        for state in &screen.states {
            render_screen_state(state, &route_state, depth + 1, out);
        }
        if features.for_ota {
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
            crate::generator::render_aot_state_registration(
                out,
                &"    ".repeat(depth + 1),
                &format!("screen:{}", screen.name),
                &module.app_name,
                crate::generator::aot_stable_u32(&format!(
                    "{}::owner::screen::{}",
                    module.app_name, screen.name
                )),
                &screen_export_slots,
            );
        }
        let mut animated_targets = crate::generator::state::animated_state_targets(&screen.body);
        for actions in [
            screen.on_appear.as_deref(),
            screen.on_disappear.as_deref(),
            screen.on_focus.as_deref(),
            screen.on_blur.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            crate::generator::state::add_animated_state_targets(actions, &mut animated_targets);
        }
        crate::generator::state::render_animated_state_aliases(
            &screen.states,
            &animated_targets,
            depth + 1,
            out,
        );
        render_screen_content_function(
            "nexaScreenContent",
            &screen.body,
            module,
            features,
            depth + 1,
            out,
        );
        if let Some(nav_title) = &screen.navigation_title {
            let navigation_toolbars = bottom_bar::tab_toolbars(&nav_title.toolbars);
            out.line_at(depth + 1, format_args!("if (!nexaShowNavigationBar) {{"));
            out.line_at(depth + 2, format_args!("nexaScreenContent()"));
            out.line_at(depth + 1, format_args!("}} else {{"));
            render_navigation_screen_chrome(
                screen,
                nav_title,
                &navigation_toolbars,
                module,
                features,
                depth + 2,
                out,
            );
            out.line_at(depth + 2, format_args!(") {{ nexaScreenContent() }}"));
            out.line_at(depth + 1, format_args!("}}"));
        } else {
            out.line_at(depth + 1, format_args!("nexaScreenContent()"));
        }
        crate::generator::components::lifecycle::render_on_appear(
            screen.on_appear.as_deref(),
            depth + 1,
            out,
        );
        crate::generator::components::lifecycle::render_screen_focus_lifecycle(
            screen.on_focus.as_deref(),
            screen.on_blur.as_deref(),
            depth + 1,
            out,
        );
        crate::generator::components::lifecycle::render_on_disappear(
            screen.on_disappear.as_deref(),
            depth + 1,
            out,
        );
        crate::generator::components::lifecycle::render_task_cancellation_on_dispose(
            &screen.states,
            depth + 1,
            out,
        );
        crate::generator::components::status_bar::render(
            screen.status_bar.or(module.status_bar),
            features.uses_status_bar,
            depth + 1,
            out,
        );
        out.line_at(depth, format_args!("}}"));
    }
}

fn render_screen_content_function(
    name: &str,
    body: &[Node],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    out.line_at(depth, format_args!("@Composable"));
    out.line_at(depth, format_args!("fun {name}() {{"));
    if features.uses_shared_elements {
        out.line_at(
            depth + 1,
            format_args!("CompositionLocalProvider(LocalNexaAnimatedVisibilityScope provides nexaAnimatedVisibilityScope) {{"),
        );
        render_screen_body(body, module, features, depth + 2, out);
        out.line_at(depth + 1, format_args!("}}"));
    } else {
        render_screen_body(body, module, features, depth + 1, out);
    }
    out.line_at(depth, format_args!("}}"));
}

fn render_navigation_screen_chrome(
    _screen: &nexa_ir::Screen,
    nav_title: &nexa_ir::NavigationTitleConfig,
    toolbars: &[(nexa_ir::ToolbarPlacement, &[Node])],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let title_expr = nav_title
        .title
        .as_ref()
        .map(crate::generator::expressions::expression)
        .unwrap_or_else(|| "\"\"".to_owned());
    let is_inline = !matches!(nav_title.mode, Some(nexa_ir::NavigationTitleMode::Large));
    let is_leading = matches!(
        nav_title.alignment,
        Some(nexa_ir::NavigationTitleAlignment::Leading)
    );
    out.line_at(depth, format_args!("NexaNavigationScreenPrimitive("));
    out.line_at(depth + 1, format_args!("title = {title_expr},"));
    out.line_at(depth + 1, format_args!("inline = {is_inline},"));
    out.line_at(depth + 1, format_args!("leadingTitle = {is_leading},"));
    let hide_back_button = match &nav_title.hide_back_button {
        nexa_ir::BoolExpression::Static(value) => value.to_string(),
        nexa_ir::BoolExpression::Dynamic(expr) => {
            format!("({})", crate::generator::expressions::expression(expr))
        }
    };
    out.line_at(
        depth + 1,
        format_args!("showBackButton = !nexaIsRoot && !{hide_back_button},"),
    );
    if let Some(back_title) = &nav_title.back_title {
        out.line_at(
            depth + 1,
            format_args!(
                "backTitle = {},",
                crate::generator::expressions::expression(back_title)
            ),
        );
    }
    out.line_at(
        depth + 1,
        format_args!("onBack = {{ navController.currentBackStackEntry?.arguments?.getString(\"__nexaResultId\")?.let {{ NexaNavigationResultRegistry.cancelIfPending(it) }}; if (navController.previousBackStackEntry != null) navController.popBackStack() else nexaModalDismiss?.invoke() }},"),
    );
    if let Some(subtitle) = &nav_title.subtitle {
        out.line_at(
            depth + 1,
            format_args!(
                "subtitle = {},",
                crate::generator::expressions::expression(subtitle)
            ),
        );
    }
    if let Some(bg) = &nav_title.background {
        out.line_at(
            depth + 1,
            format_args!(
                "barBackground = {},",
                crate::generator::engine::colors::expression_for_color(bg)
            ),
        );
    }
    if let Some(tint) = &nav_title.tint {
        out.line_at(
            depth + 1,
            format_args!(
                "barTint = {},",
                crate::generator::engine::colors::expression_for_color(tint)
            ),
        );
    }
    if !nav_title.custom_content.is_empty() {
        out.line_at(depth + 1, format_args!("titleContent = {{"));
        render_navigation_title_content(
            &nav_title.custom_content,
            module,
            features,
            if is_leading {
                "Alignment.CenterStart"
            } else {
                "Alignment.Center"
            },
            depth + 2,
            out,
        );
        out.line_at(depth + 1, format_args!("}},"));
    }
    if let Some(binding_name) = &nav_title.searchable {
        let var_name = state_name(binding_name);
        out.line_at(depth + 1, format_args!("searchQuery = {var_name},"));
        out.line_at(
            depth + 1,
            format_args!("onSearchQueryChange = {{ {var_name} = it }},"),
        );
        if let Some(prompt) = &nav_title.search_prompt {
            out.line_at(
                depth + 1,
                format_args!(
                    "searchPrompt = {},",
                    crate::generator::expressions::expression(prompt)
                ),
            );
        }
    }
    for (parameter, placement) in [
        ("leadingActions", nexa_ir::ToolbarPlacement::Leading),
        ("actions", nexa_ir::ToolbarPlacement::Trailing),
    ] {
        if toolbars
            .iter()
            .any(|(toolbar_placement, _)| *toolbar_placement == placement)
        {
            out.line_at(depth + 1, format_args!("{parameter} = {{"));
            bottom_bar::render_tab_toolbar_items(
                toolbars,
                placement,
                module,
                features,
                depth + 2,
                out,
            );
            out.line_at(depth + 1, format_args!("}},"));
        }
    }
}

struct ScreenCallContext {
    is_root: bool,
    show_navigation_bar: bool,
    title_mode: nexa_ir::NavigationTitleMode,
    title_alignment: nexa_ir::NavigationTitleAlignment,
}

fn render_screen_call(
    screen: &nexa_ir::Screen,
    arguments: &[String],
    context: ScreenCallContext,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    indent(out, depth);
    out.push_str(&format!("{}(\n", screen_composable_name(screen.id)));
    out.line_at(depth + 1, format_args!("navController = navController,"));
    out.line_at(
        depth + 1,
        format_args!("nexaBackStackEntry = backStackEntry,"),
    );
    for (parameter, value) in screen.parameters.iter().zip(arguments) {
        out.line_at(
            depth + 1,
            format_args!("{} = {},", state_name(&parameter.name), value),
        );
    }
    out.line_at(depth + 1, format_args!("nexaIsRoot = {},", context.is_root));
    out.line_at(
        depth + 1,
        format_args!("nexaShowNavigationBar = {},", context.show_navigation_bar),
    );
    out.line_at(
        depth + 1,
        format_args!(
            "nexaTitleInline = {},",
            matches!(context.title_mode, nexa_ir::NavigationTitleMode::Inline)
        ),
    );
    let leading_title = match context.title_alignment {
        nexa_ir::NavigationTitleAlignment::Automatic
        | nexa_ir::NavigationTitleAlignment::Center => false,
        nexa_ir::NavigationTitleAlignment::Leading => true,
    };
    out.line_at(
        depth + 1,
        format_args!("nexaLeadingTitle = {leading_title},"),
    );
    if features.uses_shared_elements {
        out.line_at(
            depth + 1,
            format_args!("nexaAnimatedVisibilityScope = this,"),
        );
    }
    out.line_at(depth, format_args!(")"));
}

fn screen_composable_name(screen: ScreenId) -> String {
    format!("nexaScreen{}", screen.0)
}

fn screen_contains_navigation_stack(screen: &nexa_ir::Screen) -> bool {
    let mut contains_navigation_stack = false;
    nexa_ir::walk::walk_ir(
        &screen.body,
        &mut |node| {
            contains_navigation_stack |= matches!(node, Node::NavigationStack { .. });
        },
        &mut |_| {},
    );
    contains_navigation_stack
}

fn render_screen_body(
    content: &[Node],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    // Match SwiftUI's screen-level `.frame(maxWidth: .infinity, maxHeight: .infinity)`.
    // Propagating the minimum constraints ensures a root Column/Stack can lay out
    // weighted spacers and backgrounds against the actual screen viewport.
    out.line_at(
        depth,
        format_args!("Box(modifier = Modifier.fillMaxSize(), propagateMinConstraints = true) {{"),
    );
    if features.uses_shared_elements {
        out.line_at(
            depth + 1,
            format_args!(
                "CompositionLocalProvider(LocalNexaAnimatedVisibilityScope provides nexaAnimatedVisibilityScope) {{"
            ),
        );
        render_children(content, module, features, depth + 2, out);
        out.push('\n');
        indent(out, depth + 1);
        out.push('}');
    } else {
        render_children(content, module, features, depth + 1, out);
    }
    out.push('\n');
    indent(out, depth);
    out.push('}');
}

fn render_navigation_title_content(
    content: &[Node],
    module: &Module,
    features: &Features,
    content_alignment: &str,
    depth: usize,
    out: &mut SourceWriter,
) {
    out.line_at(
        depth,
        format_args!("Box(contentAlignment = {content_alignment}) {{"),
    );
    if features.uses_shared_elements {
        out.line_at(
            depth + 1,
            format_args!(
                "CompositionLocalProvider(LocalNexaAnimatedVisibilityScope provides nexaAnimatedVisibilityScope) {{"
            ),
        );
        render_children(content, module, features, depth + 2, out);
        out.push('\n');
        indent(out, depth + 1);
        out.push('}');
    } else {
        render_children(content, module, features, depth + 1, out);
    }
    out.push('\n');
    indent(out, depth);
    out.push('}');
}

fn render_deep_link_dispatch(module: &Module, depth: usize, out: &mut SourceWriter) {
    indent(out, depth);
    out.push_str("var nexaContext: Context = LocalContext.current\n");
    indent(out, depth);
    out.push_str("while (nexaContext is ContextWrapper && nexaContext !is Activity) nexaContext = nexaContext.baseContext\n");
    indent(out, depth);
    out.push_str("val nexaDeepLink = (nexaContext as? Activity)?.intent?.data\n");
    indent(out, depth);
    out.push_str("LaunchedEffect(nexaDeepLink) {\n");
    indent(out, depth + 1);
    out.push_str("val uri = nexaDeepLink ?: return@LaunchedEffect\n");
    indent(out, depth + 1);
    out.push_str("val segments = buildList {\n");
    indent(out, depth + 2);
    out.push_str("if (uri.scheme !in listOf(\"http\", \"https\")) uri.host?.let(::add)\n");
    indent(out, depth + 2);
    out.push_str("addAll(uri.pathSegments)\n");
    indent(out, depth + 1);
    out.push_str("}\n");
    indent(out, depth + 1);
    out.push_str("when {\n");
    for screen in &module.screens {
        if screen_has_non_scalar_route_params(screen) {
            continue;
        }
        out.line_at(
            depth + 2,
            format_args!(
                "segments.isNotEmpty() && segments.size <= {} && segments[0].equals({}, ignoreCase = true) -> {{",
                screen.parameters.len() + 1,
                kotlin_string(&route_slug(&screen.name))
            ),
        );
        let mut arguments = Vec::new();
        for (index, parameter) in screen.parameters.iter().enumerate() {
            let name = format!("nexaArgument{index}");
            let raw = format!("nexaRouteArgument{index}");
            out.line_at(
                depth + 3,
                format_args!(
                    "val {raw} = segments.getOrNull({}) ?: uri.getQueryParameter({}) ?: return@LaunchedEffect",
                    index + 1,
                    kotlin_string(&parameter.name)
                ),
            );
            let parser = match &parameter.ty {
                Type::String => {
                    out.line_at(
                        depth + 3,
                        format_args!("val {name} = {raw}.ifEmpty {{ return@LaunchedEffect }}"),
                    );
                    arguments.push(name);
                    continue;
                }
                Type::Bool => "toBooleanStrictOrNull",
                Type::Numeric(numeric) => match numeric {
                    nexa_ir::NumericType::Int8 => "toByteOrNull",
                    nexa_ir::NumericType::Int16 => "toShortOrNull",
                    nexa_ir::NumericType::Int32 => "toIntOrNull",
                    nexa_ir::NumericType::Int64 => "toLongOrNull",
                    nexa_ir::NumericType::UInt8 => "toUByteOrNull",
                    nexa_ir::NumericType::UInt16 => "toUShortOrNull",
                    nexa_ir::NumericType::UInt32 => "toUIntOrNull",
                    nexa_ir::NumericType::UInt64 => "toULongOrNull",
                    nexa_ir::NumericType::Float32 => "toFloatOrNull",
                    nexa_ir::NumericType::Float64 => "toDoubleOrNull",
                },
                _ => unreachable!("screen route arguments are restricted to scalar types"),
            };
            out.line_at(
                depth + 3,
                format_args!("val {name} = {raw}.{parser}() ?: return@LaunchedEffect"),
            );
            arguments.push(name);
        }
        let mut route = kotlin_string(&navigation_route_name(screen.id));
        for argument in arguments {
            route.push_str(&format!(" + \"/\" + Uri.encode({argument}.toString())"));
        }
        out.line_at(depth + 3, format_args!("navController.navigate({route})"));
        indent(out, depth + 2);
        out.push_str("}\n");
    }
    indent(out, depth + 1);
    out.push_str("}\n");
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

fn route_state_name(screen: ScreenId) -> String {
    format!("NexaRouteState{}", screen.0)
}

fn route_state_variable_name(screen: ScreenId) -> String {
    format!("nexaRouteState{}", screen.0)
}

fn route_state_field_name(state: &State) -> String {
    state_name(&state.name)
}

fn route_state_initial_name(state: &State) -> String {
    format!("nexaInitial{}", state_name(&state.name))
}

fn render_route_state_type(screen: &nexa_ir::Screen, depth: usize, out: &mut SourceWriter) {
    let class_name = route_state_name(screen.id);
    indent(out, depth);
    out.push_str(&format!("class {class_name}(\n"));
    for state in screen.states.iter().filter(|state| !state.derived) {
        out.line_at(
            depth + 1,
            format_args!(
                "{}: {},",
                route_state_initial_name(state),
                kotlin_type(&state.ty)
            ),
        );
    }
    indent(out, depth);
    out.push_str(") : androidx.lifecycle.ViewModel() {\n");
    for state in screen.states.iter().filter(|state| !state.derived) {
        let field = route_state_field_name(state);
        let initial = route_state_initial_name(state);
        indent(out, depth + 1);
        if crate::generator::state::is_mutable_collection(state) {
            let initializer = match &state.ty {
                Type::Array(element) => format!(
                    "mutableStateListOf<{}>().also {{ it.addAll({initial}) }}",
                    kotlin_type(element)
                ),
                Type::Set(element) => format!(
                    "mutableStateSetOf<{}>().also {{ it.addAll({initial}) }}",
                    kotlin_type(element)
                ),
                Type::Map(key, value) => format!(
                    "mutableStateMapOf<{}, {}>().also {{ it.putAll({initial}) }}",
                    kotlin_type(key),
                    kotlin_type(value)
                ),
                _ => format!("mutableStateOf<{}>({initial})", kotlin_type(&state.ty)),
            };
            out.push_str(&format!("val {field} = {initializer}\n"));
        } else if state.mutable {
            let initializer = match state.ty {
                Type::Numeric(nexa_ir::NumericType::Int32) => {
                    format!("mutableIntStateOf({initial})")
                }
                Type::Numeric(nexa_ir::NumericType::Int64) => {
                    format!("mutableLongStateOf({initial})")
                }
                Type::Numeric(nexa_ir::NumericType::Float32) => {
                    format!("mutableFloatStateOf({initial})")
                }
                Type::Numeric(nexa_ir::NumericType::Float64) => {
                    format!("mutableDoubleStateOf({initial})")
                }
                _ => format!("mutableStateOf<{}>({initial})", kotlin_type(&state.ty)),
            };
            out.push_str(&format!("val {field} = {initializer}\n"));
        } else {
            out.push_str(&format!(
                "val {field}: {} = {initial}\n",
                kotlin_type(&state.ty)
            ));
        }
    }
    indent(out, depth);
    out.push_str("}\n");
}

fn render_route_state_access(
    screen: &nexa_ir::Screen,
    class_name: &str,
    depth: usize,
    out: &mut SourceWriter,
) {
    let store_key = kotlin_string(&format!("nexa-route-state-{}", screen.id.0));
    let state_variable = route_state_variable_name(screen.id);
    indent(out, depth);
    out.push_str(&format!(
        "val {state_variable} = nexaBackStackEntry.viewModelStore.get({store_key}) as? {class_name} ?: run {{\n"
    ));
    for state in screen.states.iter().filter(|state| !state.derived) {
        out.line_at(
            depth + 1,
            format_args!(
                "val {}: {} = {}",
                route_state_field_name(state),
                kotlin_type(&state.ty),
                crate::generator::expressions::expression(&state.initial)
            ),
        );
    }
    let constructor_arguments = screen
        .states
        .iter()
        .filter(|state| !state.derived)
        .map(|state| {
            format!(
                "{} = {}",
                route_state_initial_name(state),
                route_state_field_name(state)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    out.line_at(
        depth + 1,
        format_args!(
            "{class_name}({constructor_arguments}).also {{ nexaBackStackEntry.viewModelStore.put({store_key}, it) }}"
        ),
    );
    indent(out, depth);
    out.push_str("}\n");
}

fn render_screen_state(state: &State, route_state: &str, depth: usize, out: &mut SourceWriter) {
    let name = state_name(&state.name);
    indent(out, depth);
    if state.derived {
        out.push_str(&format!(
            "val {name} by androidx.compose.runtime.remember {{ androidx.compose.runtime.derivedStateOf {{ {} }} }}\n",
            crate::generator::expressions::expression(&state.initial)
        ));
    } else if state.mutable && !crate::generator::state::is_mutable_collection(state) {
        out.push_str(&format!("var {name} by {route_state}.{name}\n"));
    } else if crate::generator::state::is_mutable_collection(state) {
        out.push_str(&format!("val {name} = {route_state}.{name}\n"));
    } else {
        out.push_str(&format!(
            "val {name}: {} = {route_state}.{name}\n",
            kotlin_type(&state.ty)
        ));
    }
}

pub(crate) fn screen_has_non_scalar_route_params(screen: &nexa_ir::Screen) -> bool {
    screen
        .parameters
        .iter()
        .any(|p| !matches!(p.ty, Type::String | Type::Bool | Type::Numeric(_)))
}

fn render_route_args_type(screen: &nexa_ir::Screen, depth: usize, out: &mut SourceWriter) {
    indent(out, depth);
    out.push_str(&format!("class NexaRouteArgs{}(\n", screen.id.0));
    for parameter in &screen.parameters {
        out.line_at(
            depth + 1,
            format_args!(
                "val {}: {},",
                state_name(&parameter.name),
                kotlin_type(&parameter.ty)
            ),
        );
    }
    indent(out, depth);
    out.push_str(")\n");
}

fn route_pattern(screen: &nexa_ir::Screen) -> String {
    let mut route = navigation_route_name(screen.id);
    if screen_has_non_scalar_route_params(screen) {
        route.push_str("/{__nexaArgToken}");
    } else {
        for parameter in &screen.parameters {
            route.push('/');
            route.push('{');
            route.push_str(&state_name(&parameter.name));
            route.push('}');
        }
    }
    if screen.return_type.is_some() {
        route.push_str("?__nexaResultId={__nexaResultId}");
    }
    route
}

fn route_value(module: &Module, destination: ScreenId, arguments: &[Expr]) -> String {
    let screen = &module.screens[destination.0];
    if arguments.is_empty() {
        return kotlin_string(&navigation_route_name(destination));
    }
    if screen_has_non_scalar_route_params(screen) {
        let rendered_args = arguments
            .iter()
            .map(crate::generator::engine::expressions::expression)
            .collect::<Vec<_>>()
            .join(", ");
        return format!(
            "{} + \"/\" + NexaRuntime.putRouteArg(NexaRouteArgs{}({rendered_args}))",
            kotlin_string(&navigation_route_name(destination)),
            destination.0
        );
    }
    let mut value = kotlin_string(&navigation_route_name(destination));
    for (argument, parameter) in arguments.iter().zip(&screen.parameters) {
        value.push_str(" + \"/\" + ");
        let rendered = crate::generator::engine::expressions::expression(argument);
        if matches!(parameter.ty, Type::String) {
            value.push_str(&format!("Uri.encode({rendered})"));
        } else {
            value.push_str(&rendered);
        }
    }
    value
}

pub(crate) fn structured_action_route_value(
    destination: ScreenId,
    arguments: &[Expr],
    render: impl Fn(&Expr) -> String,
) -> Option<String> {
    if arguments.is_empty() || !super::controls::is_non_scalar_route_screen(destination) {
        return None;
    }
    let rendered_args = arguments.iter().map(render).collect::<Vec<_>>().join(", ");
    Some(format!(
        "{} + \"/\" + NexaRuntime.putRouteArg(NexaRouteArgs{}({rendered_args}))",
        kotlin_string(&navigation_route_name(destination)),
        destination.0
    ))
}

pub(crate) fn action_route_value(destination: ScreenId, arguments: &[Expr]) -> String {
    if let Some(value) = structured_action_route_value(
        destination,
        arguments,
        crate::generator::engine::expressions::expression,
    ) {
        return value;
    }
    let mut value = kotlin_string(&navigation_route_name(destination));
    for argument in arguments {
        value.push_str(" + \"/\" + Uri.encode(");
        value.push_str(&crate::generator::engine::expressions::expression(argument));
        value.push_str(".toString())");
    }
    value
}

fn route_parameter_expression(parameter: &nexa_ir::FunctionParameter) -> String {
    let key = state_name(&parameter.name);
    let value = format!("requireNotNull(backStackEntry.arguments?.getString(\"{key}\"))");
    match parameter.ty {
        Type::String => value,
        Type::Bool => format!("{value}.toBoolean()"),
        Type::Numeric(numeric) => match numeric {
            nexa_ir::NumericType::Int8 => format!("{value}.toByte()"),
            nexa_ir::NumericType::Int16 => format!("{value}.toShort()"),
            nexa_ir::NumericType::Int32 => format!("{value}.toInt()"),
            nexa_ir::NumericType::Int64 => format!("{value}.toLong()"),
            nexa_ir::NumericType::UInt8 => format!("{value}.toUByte()"),
            nexa_ir::NumericType::UInt16 => format!("{value}.toUShort()"),
            nexa_ir::NumericType::UInt32 => format!("{value}.toUInt()"),
            nexa_ir::NumericType::UInt64 => format!("{value}.toULong()"),
            nexa_ir::NumericType::Float32 => format!("{value}.toFloat()"),
            nexa_ir::NumericType::Float64 => format!("{value}.toDouble()"),
        },
        _ => unreachable!("semantic lowering restricts route parameters to scalar types"),
    }
}
