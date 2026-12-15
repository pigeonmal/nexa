use nexa_codegen::SourceWriter;
use nexa_codegen::names::state_name;
use nexa_ir::{
    BottomBarTab, Capitalization, KeyboardType, Module, Node, NodeKind, ReturnKeyType,
    ToolbarPlacement,
};

use crate::generator::{
    components::{
        RenderScope, accessibility, controls,
        input::{self, TextInputProps},
        navigation, render_children, render_node,
    },
    features::Features,
    utils::{indent, kotlin_string},
};

use crate::generator::engine::imports::ImportSet;

pub(crate) fn imports(
    features: &Features,
    include_all_shared_primitives: bool,
    imports: &mut ImportSet,
) {
    let uses_page_pager = include_all_shared_primitives || features.uses_page_pager;
    // The DevRuntime host keeps this shared primitive ready for hot reload,
    // so its imports must not depend on the initial module using a large title.
    for value in [
        "androidx.compose.foundation.layout.Box",
        "androidx.compose.foundation.layout.BoxWithConstraints",
        "androidx.compose.foundation.layout.Column",
        "androidx.compose.foundation.layout.height",
        "androidx.compose.foundation.layout.width",
        "androidx.compose.foundation.layout.fillMaxSize",
        "androidx.compose.foundation.layout.fillMaxWidth",
        "androidx.compose.ui.input.nestedscroll.nestedScroll",
        "androidx.compose.material3.LargeTopAppBar",
        "androidx.compose.material3.TopAppBarDefaults",
        "androidx.compose.material3.rememberTopAppBarState",
        "androidx.compose.ui.graphics.TransformOrigin",
        "androidx.compose.ui.graphics.graphicsLayer",
        "androidx.compose.ui.layout.onSizeChanged",
        "androidx.compose.ui.platform.LocalDensity",
        "androidx.compose.runtime.mutableIntStateOf",
        "androidx.compose.runtime.remember",
        "androidx.compose.ui.text.style.TextOverflow",
        "androidx.compose.ui.text.font.FontWeight",
    ] {
        imports.add(uses_page_pager, value);
    }
    // The full DevRuntime primitive set is emitted even when the initial app
    // has no pager, so its dependencies must be available for a later reload
    // that introduces one. ImportSet de-duplicates overlap with app-specific
    // imports below.
    for value in [
        "androidx.compose.foundation.gestures.detectTapGestures",
        "androidx.compose.ui.input.pointer.pointerInput",
        "androidx.compose.ui.semantics.onClick",
        "androidx.compose.ui.semantics.clearAndSetSemantics",
        "androidx.compose.ui.semantics.semantics",
        "androidx.compose.foundation.pager.HorizontalPager",
        "androidx.compose.foundation.pager.rememberPagerState",
        "androidx.compose.runtime.saveable.rememberSaveableStateHolder",
        "androidx.compose.runtime.snapshotFlow",
        "kotlinx.coroutines.flow.collect",
        "androidx.compose.runtime.LaunchedEffect",
        "androidx.compose.runtime.rememberCoroutineScope",
        "androidx.compose.runtime.rememberUpdatedState",
        "kotlinx.coroutines.launch",
        "androidx.compose.foundation.shape.CircleShape",
        "androidx.compose.ui.Alignment",
        "androidx.compose.ui.graphics.Color",
        "androidx.compose.ui.draw.clip",
        "androidx.compose.ui.Modifier",
        "androidx.compose.foundation.background",
        "androidx.compose.foundation.layout.Arrangement",
        "androidx.compose.foundation.layout.Row",
        "androidx.compose.foundation.layout.padding",
        "androidx.compose.foundation.layout.size",
        "androidx.compose.ui.unit.dp",
        "androidx.compose.material3.MaterialTheme",
    ] {
        imports.add(uses_page_pager, value);
    }
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.gestures.detectTapGestures",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.ui.input.pointer.pointerInput",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.ui.semantics.onClick",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.ui.semantics.clearAndSetSemantics",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.pager.HorizontalPager",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.pager.rememberPagerState",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.runtime.saveable.rememberSaveableStateHolder",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.runtime.snapshotFlow",
    );
    imports.add(features.uses_page_pager, "kotlinx.coroutines.flow.collect");
    imports.add(
        features.uses_page_pager,
        "androidx.compose.runtime.LaunchedEffect",
    );
    // render_app_bottom_bar emits LaunchedEffect/DisposableEffect
    // unconditionally (visited-tabs tracking + tab-listener registration),
    // independently of whether a page pager is present.
    imports.add(
        features.uses_adaptive_tabs || uses_page_pager,
        "androidx.compose.runtime.LaunchedEffect",
    );
    imports.add(
        features.uses_adaptive_tabs || uses_page_pager,
        "androidx.compose.runtime.DisposableEffect",
    );
    imports.add(
        features.uses_page_pager && features.facts.ui.lists.swipe_actions,
        "androidx.compose.runtime.mutableStateOf",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.runtime.rememberCoroutineScope",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.runtime.rememberUpdatedState",
    );
    imports.add(features.uses_page_pager, "kotlinx.coroutines.launch");
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.shape.CircleShape",
    );
    imports.add(features.uses_page_pager, "androidx.compose.ui.Alignment");
    imports.add(
        features.uses_page_pager,
        "androidx.compose.ui.graphics.Color",
    );
    imports.add(features.uses_page_pager, "androidx.compose.ui.draw.clip");
    imports.add(features.uses_page_pager, "androidx.compose.ui.Modifier");
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.ui.semantics.clearAndSetSemantics",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.background",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.layout.Arrangement",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.layout.Box",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.layout.Column",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.layout.Row",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.layout.fillMaxSize",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.layout.padding",
    );
    imports.add(
        features.uses_page_pager,
        "androidx.compose.foundation.layout.size",
    );
    imports.add(features.uses_page_pager, "androidx.compose.ui.unit.dp");
    imports.add(
        features.uses_page_pager,
        "androidx.compose.material3.MaterialTheme",
    );
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.runtime.saveable.rememberSaveableStateHolder",
    );
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.foundation.layout.Spacer",
    );
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.foundation.layout.Arrangement",
    );
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.foundation.layout.Row",
    );
    imports.add(features.uses_adaptive_tabs, "androidx.compose.ui.Alignment");
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.foundation.layout.fillMaxSize",
    );
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.foundation.layout.padding",
    );
    imports.add(
        features.uses_adaptive_tabs
            && (features.uses_form || features.facts.ui.bottom_bar.searchable),
        "androidx.compose.foundation.background",
    );
    imports.add(
        features.uses_adaptive_tabs && features.uses_form,
        "androidx.compose.runtime.SideEffect",
    );
    imports.add(
        features.uses_adaptive_tabs && features.uses_form,
        "androidx.compose.ui.platform.LocalView",
    );
    imports.add(
        features.uses_adaptive_tabs && features.uses_form,
        "androidx.compose.ui.graphics.toArgb",
    );
    imports.add(features.uses_adaptive_tabs, "androidx.compose.ui.Modifier");
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.foundation.layout.size",
    );
    imports.add(features.uses_adaptive_tabs, "androidx.compose.ui.unit.dp");
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.ui.res.stringResource",
    );
    imports.add(
        features.uses_adaptive_tabs,
        "androidx.compose.material3.Text",
    );
    imports.add(
        features.facts.ui.bottom_bar.searchable,
        "androidx.compose.material3.TextField",
    );
    imports.add(
        features.facts.ui.bottom_bar.searchable,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.facts.ui.bottom_bar.searchable,
        "androidx.compose.foundation.layout.padding",
    );
    imports.add(
        features.facts.ui.bottom_bar.searchable,
        "androidx.compose.foundation.layout.imePadding",
    );
    imports.add(
        features.facts.ui.bottom_bar.searchable,
        "androidx.compose.material3.MaterialTheme",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.foundation.layout.padding",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.material3.MaterialTheme",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.ui.text.font.FontWeight",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.ui.unit.dp",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.foundation.layout.BoxWithConstraints",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.foundation.layout.Column",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.foundation.layout.fillMaxSize",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.ui.input.nestedscroll.nestedScroll",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.material3.LargeTopAppBar",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.material3.TopAppBarDefaults",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.material3.rememberTopAppBarState",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.ui.graphics.TransformOrigin",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.ui.graphics.Color",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.ui.graphics.graphicsLayer",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.ui.platform.LocalDensity",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.runtime.mutableIntStateOf",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.runtime.remember",
    );
    imports.add(
        features.facts.ui.bottom_bar.navigation_title,
        "androidx.compose.ui.text.style.TextOverflow",
    );
    imports.add(features.uses_tab_badge, "androidx.compose.material3.Badge");
    imports.add(
        features.facts.ui.bottom_bar.present,
        "androidx.compose.ui.layout.layout",
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_app_bottom_bar(
    state: &str,
    tint: Option<&nexa_ir::ColorExpression>,
    hide_when_pushed: bool,
    reselect_to_root: bool,
    minimize_on_scroll: bool,
    tabs: &[BottomBarTab],
    custom_bar: Option<&[Node]>,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::AppBottomBar)
        .kotlin_primitive
        .expect("AppBottomBar primitive must come from its shared component contract");
    let is_auto = state.is_empty();
    let selected = if is_auto {
        "nexaAutoTab".to_owned()
    } else {
        state_name(state)
    };
    let state_holder = format!("{selected}StateHolder");
    let item_colors = format!("{selected}BottomBarItemColors");
    let visited_tabs = format!("{selected}VisitedTabs");
    let tab_reset_revisions = format!("{selected}ResetRevisions");
    if is_auto {
        let first_index = tabs.first().map_or(0, |tab| tab.index);
        out.line_at(
            depth,
            format_args!(
                "var {selected} by androidx.compose.runtime.saveable.rememberSaveable {{ androidx.compose.runtime.mutableIntStateOf({first_index}) }}"
            ),
        );
    }
    if reselect_to_root {
        out.line_at(
            depth,
            format_args!(
                "val {tab_reset_revisions} = androidx.compose.runtime.remember {{ androidx.compose.runtime.mutableStateMapOf<Int, Int>() }}"
            ),
        );
    }
    out.line_at(
        depth,
        format_args!("val {state_holder} = rememberSaveableStateHolder()"),
    );
    out.line_at(
        depth,
        format_args!("val {visited_tabs} = androidx.compose.runtime.remember {{ androidx.compose.runtime.mutableStateMapOf<Int, Boolean>() }}"),
    );
    out.line_at(
        depth,
        format_args!("LaunchedEffect({selected}) {{ {visited_tabs}[{selected}] = true }}"),
    );
    out.line_at(depth, format_args!("DisposableEffect(Unit) {{"));
    out.line_at(
        depth + 1,
        format_args!("val unregisterTabListener = NexaRuntime.registerTabListener {{ target ->"),
    );
    out.line_at(depth + 2, format_args!("when (target.lowercase()) {{"));
    for (i, tab) in tabs.iter().enumerate() {
        let mut patterns = vec![
            format!("\"{}\"", tab.index),
            format!("\"tab_{}\"", tab.index),
            format!("\"tab{}\"", tab.index),
            format!("\"{i}\""),
            format!("\"tab_{i}\""),
            format!("\"tab{i}\""),
        ];
        if let Some(static_label) = tab.label.as_static()
            && !static_label.is_empty()
        {
            let clean_label = static_label.to_lowercase().replace(' ', "_");
            patterns.push(format!("\"{clean_label}\""));
            patterns.push(format!("\"tab_{clean_label}\""));
        }
        if let Some(role) = &tab.role
            && !role.is_empty()
        {
            patterns.push(format!("\"{}\"", role.to_lowercase()));
        }
        out.line_at(
            depth + 3,
            format_args!("{} -> {selected} = {}", patterns.join(", "), tab.index),
        );
    }
    out.line_at(depth + 2, format_args!("}}"));
    out.line_at(depth + 1, format_args!("}}"));
    out.line_at(
        depth + 1,
        format_args!("onDispose {{ unregisterTabListener() }}"),
    );
    out.line_at(depth, format_args!("}}"));
    let tint = tint
        .map(crate::generator::colors::expression_for_color)
        .unwrap_or_else(|| "null".to_owned());
    let content_depth = depth + if custom_bar.is_some() { 2 } else { 0 };
    let has_grouped_surface_tab = tabs
        .iter()
        .any(|tab| tab_contains_form(&tab.children) || tab_contains_native_list(&tab.children));
    out.line_at(depth, format_args!("{primitive}("));
    out.line_at(depth + 1, format_args!("tint = {tint},"));
    out.line_at(
        depth + 1,
        format_args!("hideWhenPushed = {hide_when_pushed},"),
    );
    out.line_at(
        depth + 1,
        format_args!("minimizeOnScroll = {minimize_on_scroll},"),
    );
    if custom_bar.is_some() {
        out.line_at(depth + 1, format_args!("showNavigationSuite = false,"));
    }
    out.line_at(
        depth + 1,
        format_args!("navigationSuiteItems = {{ {item_colors} ->"),
    );
    if custom_bar.is_none() {
        for tab in tabs {
            let on_tab_click = if reselect_to_root {
                format!(
                    "if ({selected} == {}) {{ {tab_reset_revisions}[{}] = ({tab_reset_revisions}[{}] ?: 0) + 1 }} else {{ {selected} = {} }}",
                    tab.index, tab.index, tab.index, tab.index
                )
            } else {
                format!("{selected} = {}", tab.index)
            };
            let badge_name = format!("nexaTabBadge{}", tab.index);
            if let Some(badge_expr) = tab
                .badge
                .as_ref()
                .and_then(nexa_ir::StringExpression::dynamic_expr)
            {
                let expr_str = crate::generator::expressions::expression(badge_expr);
                out.line_at(
                    content_depth + 2,
                    format_args!("val {badge_name} = {expr_str}"),
                );
            }
            out.line_at(
                content_depth + 2,
                format_args!(
                    "item(selected = {selected} == {}, onClick = {{ {on_tab_click} }}, icon = {{",
                    tab.index
                ),
            );
            if let Some(icon) = &tab.icon {
                out.line_at(
                    content_depth + 3,
                    format_args!(
                        "NexaIconContent(icon = {}, description = \"\", size = 24.dp)",
                        crate::generator::expressions::expression(icon)
                    ),
                );
            } else {
                out.line_at(depth + 3, format_args!("Spacer(Modifier.size(24.dp))"));
            }
            let label_expr_code = match &tab.label {
                nexa_ir::StringExpression::Static(label) => format!(
                    "stringResource(R.string.{})",
                    nexa_codegen::names::localization_resource_name(label)
                ),
                nexa_ir::StringExpression::Dynamic(expr) => {
                    crate::generator::expressions::expression(expr)
                }
            };
            out.line_at(
                content_depth + 2,
                format_args!("}}, label = {{ Text({label_expr_code}) }},"),
            );
            match &tab.badge {
                Some(nexa_ir::StringExpression::Dynamic(_)) => {
                    out.line_at(
                        content_depth + 2,
                        format_args!(
                            "badge = if ({badge_name}.isNullOrEmpty()) null else ({{ androidx.compose.material3.Badge {{ Text({badge_name}) }} }}),"
                        ),
                    );
                }
                Some(nexa_ir::StringExpression::Static(badge)) => {
                    out.line_at(
                        content_depth + 2,
                        format_args!("badge = {{ Badge {{ Text({}) }} }},", kotlin_string(badge)),
                    );
                }
                None => {}
            }
            out.line_at(content_depth + 2, format_args!("alwaysShowLabel = true,"));
            out.line_at(content_depth + 2, format_args!("colors = {item_colors},"));
            out.line_at(content_depth + 2, format_args!(")"));
        }
    }
    out.line_at(depth + 1, format_args!("}},"));
    out.line_at(depth, format_args!(") {{"));
    if custom_bar.is_some() {
        out.line_at(depth + 1, format_args!("Column(Modifier.fillMaxSize()) {{"));
        out.line_at(
            depth + 2,
            format_args!("Box(Modifier.weight(1f).fillMaxWidth()) {{"),
        );
    }
    for tab in tabs {
        let is_active = format!("({selected} == {})", tab.index);
        let reset_revision = if reselect_to_root {
            format!("({tab_reset_revisions}[{}] ?: 0)", tab.index)
        } else {
            "0".to_owned()
        };
        out.line_at(
            content_depth + 1,
            format_args!(
                "if ({visited_tabs}[{}] == true || {is_active}) {{",
                tab.index
            ),
        );
        out.line_at(
            content_depth + 2,
            format_args!(
                "androidx.compose.foundation.layout.Box(modifier = if ({is_active}) Modifier.fillMaxSize() else Modifier.clearAndSetSemantics {{ }}.layout {{ _, _ -> layout(0, 0) {{}} }}) {{"
            ),
        );
        out.line_at(
            content_depth + 3,
            format_args!("androidx.compose.runtime.CompositionLocalProvider(LocalNexaTabActive provides {is_active}, LocalNexaTabResetRevision provides {reset_revision}) {{"),
        );
        out.line_at(
            content_depth + 4,
            format_args!(
                "{state_holder}.SaveableStateProvider(key = {}) {{",
                kotlin_string(&format!("nexa-tab-{}", tab.index))
            ),
        );
        if has_grouped_surface_tab {
            let has_grouped_surface =
                tab_contains_form(&tab.children) || tab_contains_native_list(&tab.children);
            let tab_status_color = if has_grouped_surface {
                "(if (MaterialTheme.colorScheme.background == Color.Black) MaterialTheme.colorScheme.background else MaterialTheme.colorScheme.surfaceVariant)"
            } else {
                "MaterialTheme.colorScheme.background"
            };
            out.line_at(
                content_depth + 3,
                format_args!("val nexaTabBackdropView{} = LocalView.current", tab.index),
            );
            out.line_at(
                content_depth + 3,
                format_args!(
                    "val nexaTabBackdropColor{} = {tab_status_color}.toArgb()",
                    tab.index
                ),
            );
            out.line_at(content_depth + 3, format_args!("SideEffect {{"));
            out.line_at(
                content_depth + 4,
                format_args!(
                    "var nexaTabBackdropContext{}: android.content.Context = nexaTabBackdropView{}.context",
                    tab.index, tab.index
                ),
            );
            out.line_at(
                content_depth + 4,
                format_args!(
                    "while (nexaTabBackdropContext{} is android.content.ContextWrapper && nexaTabBackdropContext{} !is android.app.Activity) nexaTabBackdropContext{} = nexaTabBackdropContext{}.baseContext",
                    tab.index, tab.index, tab.index, tab.index
                ),
            );
            out.line_at(
                content_depth + 4,
                format_args!(
                    "(nexaTabBackdropContext{} as? android.app.Activity)?.window?.decorView?.setBackgroundColor(nexaTabBackdropColor{})",
                    tab.index, tab.index
                ),
            );
            out.line_at(content_depth + 3, format_args!("}}"));
        }
        let nav_title = tab.navigation_title.as_ref();
        let toolbars = nav_title
            .map(|nav| tab_toolbars(&nav.toolbars))
            .unwrap_or_default();
        let has_title_bar = nav_title.is_some();
        let search_state = nav_title.and_then(|nav| nav.searchable.as_deref());
        let search_prompt = nav_title
            .and_then(|nav| nav.search_prompt.as_ref())
            .and_then(|expr| match expr {
                nexa_ir::Expr::String(value) => Some(value.as_str()),
                _ => None,
            })
            .unwrap_or("Search");
        let has_search = search_state.is_some();
        if has_title_bar {
            let has_grouped_surface =
                tab_contains_form(&tab.children) || tab_contains_native_list(&tab.children);
            let has_keyboard_inset = has_search;
            let content_background = if has_grouped_surface {
                "if (MaterialTheme.colorScheme.background == Color.Black) MaterialTheme.colorScheme.background else MaterialTheme.colorScheme.surfaceVariant"
            } else {
                "MaterialTheme.colorScheme.background"
            };
            let content_modifier = if has_keyboard_inset {
                format!("Modifier.fillMaxSize().background({content_background}).imePadding()")
            } else if has_grouped_surface {
                format!("Modifier.fillMaxSize().background({content_background})")
            } else {
                "Modifier.fillMaxSize()".to_owned()
            };
            let title = nav_title
                .and_then(|nav| nav.title.as_ref())
                .map(crate::generator::expressions::expression)
                .unwrap_or_else(|| "\"\"".to_owned());
            let large_title = nav_title
                .is_some_and(|nav| matches!(nav.mode, Some(nexa_ir::NavigationTitleMode::Large)));
            out.line_at(content_depth + 3, format_args!("NexaNavigationChrome("));
            out.line_at(
                content_depth + 4,
                format_args!("identity = \"nexa-tab-title-{}\",", tab.index),
            );
            out.line_at(content_depth + 4, format_args!("title = {title},"));
            out.line_at(
                content_depth + 4,
                format_args!("largeTitle = {large_title},"),
            );
            out.line_at(content_depth + 4, format_args!("centerTitle = true,"));
            out.line_at(
                content_depth + 4,
                format_args!("containerColor = {content_background},"),
            );
            out.line_at(
                content_depth + 4,
                format_args!("modifier = {content_modifier},"),
            );
            if toolbars
                .iter()
                .any(|(placement, _)| *placement == ToolbarPlacement::Leading)
            {
                out.line_at(content_depth + 4, format_args!("navigationIcon = {{"));
                render_tab_toolbar_items(
                    &toolbars,
                    ToolbarPlacement::Leading,
                    module,
                    features,
                    content_depth + 5,
                    out,
                );
                out.line_at(content_depth + 4, format_args!("}},"));
            }
            if toolbars
                .iter()
                .any(|(placement, _)| *placement == ToolbarPlacement::Trailing)
            {
                out.line_at(content_depth + 4, format_args!("actions = {{"));
                render_tab_toolbar_items(
                    &toolbars,
                    ToolbarPlacement::Trailing,
                    module,
                    features,
                    content_depth + 5,
                    out,
                );
                out.line_at(content_depth + 4, format_args!("}},"));
            }
            out.line_at(content_depth + 3, format_args!(") {{"));
            if let Some(search_state) = search_state {
                input::render_text_input(
                    TextInputProps {
                        state: search_state,
                        placeholder: search_prompt,
                        keyboard: KeyboardType::Text,
                        secure: false,
                        clearable: false,
                        multiline: false,
                        autofill: None,
                        return_key: Some(ReturnKeyType::Search),
                        autocorrect: Some(false),
                        capitalization: Some(Capitalization::None),
                        focused: None,
                        component_ref: None,
                        max_length: None,
                        font: None,
                        font_size: None,
                        font_family: None,
                        text_color: None,
                        placeholder_color: None,
                        min_lines: None,
                        max_lines: Some(1),
                        searchable: true,
                        horizontal_padding: Some(16),
                        weight_in_row: false,
                        actions: &[],
                        on_focus: None,
                        on_change: None,
                    },
                    content_depth + 4,
                    out,
                );
                out.push('\n');
            }
            render_children(&tab.children, module, features, content_depth + 4, out);
            out.push('\n');
            indent(out, content_depth + 3);
            out.push_str("}\n");
        } else if has_search {
            let grouped_surface =
                tab_contains_form(&tab.children) || tab_contains_native_list(&tab.children);
            let keyboard_inset = ".imePadding()";
            let background = if grouped_surface {
                ".background(if (MaterialTheme.colorScheme.background == Color.Black) MaterialTheme.colorScheme.background else MaterialTheme.colorScheme.surfaceVariant)"
            } else {
                ""
            };
            out.line_at(
                content_depth + 3,
                format_args!(
                    "Column(modifier = Modifier.fillMaxSize(){keyboard_inset}{background}) {{"
                ),
            );
            input::render_text_input(
                TextInputProps {
                    state: search_state.unwrap_or_default(),
                    placeholder: search_prompt,
                    keyboard: KeyboardType::Text,
                    secure: false,
                    clearable: false,
                    multiline: false,
                    autofill: None,
                    return_key: Some(ReturnKeyType::Search),
                    autocorrect: Some(false),
                    capitalization: Some(Capitalization::None),
                    focused: None,
                    component_ref: None,
                    max_length: None,
                    font: None,
                    font_size: None,
                    font_family: None,
                    text_color: None,
                    placeholder_color: None,
                    min_lines: None,
                    max_lines: Some(1),
                    searchable: true,
                    horizontal_padding: Some(16),
                    weight_in_row: false,
                    actions: &[],
                    on_focus: None,
                    on_change: None,
                },
                content_depth + 4,
                out,
            );
            out.push('\n');
            render_children(&tab.children, module, features, content_depth + 4, out);
            out.push('\n');
            indent(out, content_depth + 3);
            out.push_str("}\n");
        } else {
            render_children(&tab.children, module, features, content_depth + 3, out);
            out.push('\n');
        }
        indent(out, content_depth + 4);
        out.push_str("}\n");
        out.line_at(content_depth + 3, format_args!("}}"));
        out.line_at(content_depth + 2, format_args!("}}"));
        out.line_at(content_depth + 1, format_args!("}}"));
    }
    if let Some(custom_bar) = custom_bar {
        out.line_at(depth + 1, format_args!("}}"));
        out.line_at(
            depth + 1,
            format_args!("Column(Modifier.fillMaxWidth()) {{"),
        );
        if hide_when_pushed {
            out.line_at(
                depth + 2,
                format_args!("if (LocalNexaNavigationStackDepth.current == 0) {{"),
            );
        }
        for child in custom_bar {
            render_node(
                child,
                module,
                features,
                depth + 2 + usize::from(hide_when_pushed),
                out,
            );
            out.push('\n');
        }
        if hide_when_pushed {
            out.line_at(depth + 2, format_args!("}}"));
        }
        out.line_at(depth + 1, format_args!("}}"));
        out.line_at(depth, format_args!("}}"));
    }
    out.line_at(depth, format_args!("}}"));
}

fn tab_contains_form(children: &[Node]) -> bool {
    children.iter().any(|child| match child {
        Node::Form { .. } => true,
        Node::Appearance { children, .. }
        | Node::Layout { children, .. }
        | Node::Toolbar { children, .. } => tab_contains_form(children),
        _ => false,
    })
}

fn tab_contains_native_list(children: &[Node]) -> bool {
    let mut found = false;
    nexa_ir::walk::walk_ir(
        children,
        &mut |node| {
            if let Node::FastList { plan } = node {
                found |= plan.uses_platform_list();
            }
        },
        &mut |_| {},
    );
    found
}

pub(crate) fn tab_toolbars(children: &[Node]) -> Vec<(ToolbarPlacement, &[Node])> {
    let mut toolbars = Vec::new();
    for child in children {
        match child {
            Node::Toolbar {
                placement,
                children,
            } => toolbars.push((*placement, children.as_slice())),
            Node::Layout { children, .. }
            | Node::Appearance { children, .. }
            | Node::ScrollView { children, .. }
            | Node::Form { children, .. }
            | Node::KeyboardAware { children, .. }
            | Node::Accessibility { children, .. } => toolbars.extend(tab_toolbars(children)),
            Node::ViewInsets { child, .. } => {
                toolbars.extend(tab_toolbars(std::slice::from_ref(child.as_ref())));
            }
            _ => {}
        }
    }
    toolbars
}

pub(crate) fn render_tab_toolbar_items(
    toolbars: &[(ToolbarPlacement, &[Node])],
    placement: ToolbarPlacement,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    for (_, children) in toolbars
        .iter()
        .filter(|(toolbar_placement, _)| *toolbar_placement == placement)
    {
        for child in *children {
            render_tab_toolbar_item(child, module, features, depth, out);
            out.push('\n');
        }
    }
}

fn render_tab_toolbar_item(
    node: &Node,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    match node {
        Node::NavigationLink {
            destination,
            arguments,
            guard,
            children,
            ..
        } => navigation::render_toolbar_link(
            *destination,
            arguments,
            guard.as_ref(),
            children,
            &RenderScope { module, features },
            depth,
            out,
        ),
        Node::Picker {
            items,
            state,
            icon,
            item_icons,
            label,
            tint,
        } => controls::render_picker_node(
            items,
            item_icons.as_ref(),
            state,
            icon.as_ref(),
            label.as_ref(),
            tint.as_ref(),
            false,
            depth,
            out,
        ),
        Node::Accessibility {
            label,
            hint,
            value,
            role,
            children,
        } => accessibility::render_accessibility_with_children(
            label,
            hint.as_ref(),
            value.as_ref(),
            *role,
            children,
            depth,
            out,
            |children, child_depth, out| {
                for child in children {
                    render_tab_toolbar_item(child, module, features, child_depth, out);
                    out.push('\n');
                }
            },
        ),
        _ => render_node(node, module, features, depth, out),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_page_pager(
    state: &str,
    progress: Option<&str>,
    show_indicator: bool,
    pages: &[Vec<nexa_ir::Node>],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let selected = state_name(state);
    let primitive = nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::PagePager)
        .kotlin_primitive
        .expect("PagePager primitive must come from its shared component contract");
    out.line_at(depth, format_args!("{primitive}("));
    out.line_at(depth + 1, format_args!("pageCount = {},", pages.len()));
    out.line_at(depth + 1, format_args!("selectedIndex = {selected},"));
    out.line_at(depth + 1, format_args!("showIndicator = {show_indicator},"));
    out.line_at(depth + 1, format_args!("onSelect = {{ {selected} = it }},"));
    if let Some(progress) = progress {
        let progress = state_name(progress);
        out.line_at(
            depth + 1,
            format_args!("onProgress = {{ {progress} = it }},"),
        );
    }
    out.line_at(depth + 1, format_args!("page = {{ page ->"));
    out.line_at(depth + 2, format_args!("when (page) {{"));
    for (index, page) in pages.iter().enumerate() {
        out.line_at(depth + 3, format_args!("{index} -> {{"));
        render_children(page, module, features, depth + 4, out);
        out.push('\n');
        indent(out, depth + 3);
        out.push_str("}\n");
    }
    out.line_at(depth + 3, format_args!("else -> Unit"));
    out.line_at(depth + 2, format_args!("}}"));
    out.line_at(depth + 1, format_args!("}}"));
    out.line_at(depth, format_args!(")"));
}

#[cfg(test)]
mod tests {
    use nexa_codegen::SourceWriter;
    use nexa_ir::{
        AccessibilityRole, BottomBarTab, Expr, IconSpec, Module, Node, Screen, ScreenId,
        SystemIcon, ToolbarPlacement, Type,
    };

    use crate::generator::features::Features;

    use super::{imports, render_app_bottom_bar, render_page_pager};

    fn empty_module() -> Module {
        Module {
            app_name: "PagerParity".to_owned(),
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
        }
    }

    #[test]
    fn large_navigation_title_collapses_and_centers_as_content_scrolls() {
        let tab = BottomBarTab {
            index: 0,
            label: "Today".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: None,
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(nexa_ir::Expr::LocalizedText {
                    key: "Today".to_owned(),
                    value: Box::new(nexa_ir::Expr::String("Today".to_owned())),
                    comment: None,
                }),
                subtitle: None,
                mode: Some(nexa_ir::NavigationTitleMode::Large),
                alignment: None,
                searchable: None,
                search_prompt: None,
                hide_back_button: false.into(),
                back_title: None,
                background: None,
                tint: None,
                custom_content: Vec::new(),
                toolbars: Vec::new(),
            }),
            children: Vec::new(),
        };
        let mut output = SourceWriter::new();

        let mut features = Features::default();
        features.uses_adaptive_tabs = true;

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            &[tab],
            None,
            &empty_module(),
            &features,
            0,
            &mut output,
        );

        assert!(output.contains("NexaNavigationChrome("));
        assert!(output.contains("largeTitle = true,"));
        assert!(output.contains("identity = \"nexa-tab-title-0\""));
        let title_resource = nexa_codegen::names::localization_resource_name("Today");
        assert!(output.contains(&format!(
            "title = NexaLocale.string(R.string.{title_resource})"
        )));
        assert!(output.contains("containerColor = MaterialTheme.colorScheme.background"));
        assert!(output.contains("modifier = Modifier.fillMaxSize()"));
        assert!(
            output.contains("Modifier.clearAndSetSemantics { }.layout { _, _ -> layout(0, 0) {} }")
        );

        let mut generated_imports = crate::generator::engine::imports::ImportSet::default();
        imports(&features, false, &mut generated_imports);
        assert!(
            generated_imports
                .render()
                .contains("import androidx.compose.ui.semantics.clearAndSetSemantics")
        );
    }

    #[test]
    fn inline_navigation_title_uses_the_shared_material_title_system() {
        let tab = BottomBarTab {
            index: 2,
            label: "Inbox".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: None,
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(nexa_ir::Expr::LocalizedText {
                    key: "Inbox".to_owned(),
                    value: Box::new(nexa_ir::Expr::String("Inbox".to_owned())),
                    comment: None,
                }),
                subtitle: None,
                mode: None,
                alignment: None,
                searchable: None,
                search_prompt: None,
                hide_back_button: false.into(),
                back_title: None,
                background: None,
                tint: None,
                custom_content: Vec::new(),
                toolbars: Vec::new(),
            }),
            children: Vec::new(),
        };
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            &[tab],
            None,
            &empty_module(),
            &Features::default(),
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains("NexaNavigationChrome("));
        assert!(generated.contains("largeTitle = false,"));
        assert!(generated.contains("centerTitle = true,"));
        assert!(!generated.contains("title_top_padding"));
    }

    #[test]
    fn trailing_tab_actions_keep_the_native_centered_title_alignment() {
        let tab = BottomBarTab {
            index: 0,
            label: "Inbox".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: None,
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(nexa_ir::Expr::LocalizedText {
                    key: "Inbox".to_owned(),
                    value: Box::new(nexa_ir::Expr::String("Inbox".to_owned())),
                    comment: None,
                }),
                subtitle: None,
                mode: None,
                alignment: None,
                searchable: None,
                search_prompt: None,
                hide_back_button: false.into(),
                back_title: None,
                background: None,
                tint: None,
                custom_content: Vec::new(),
                toolbars: Vec::new(),
            }),
            children: vec![Node::Toolbar {
                placement: ToolbarPlacement::Trailing,
                children: vec![Node::Text {
                    value: Expr::String("Sort".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                }],
            }],
        };
        let mut output = SourceWriter::new();
        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            &[tab],
            None,
            &empty_module(),
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains("centerTitle = true,"));
    }

    #[test]
    fn navigation_links_in_large_title_toolbars_use_compact_icon_buttons() {
        let mut module = empty_module();
        module.screens.push(Screen {
            id: ScreenId(0),
            name: "Completed".to_owned(),
            parameters: Vec::new(),
            return_type: None,
            states: Vec::new(),
            body: Vec::new(),
            status_bar: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_focus: None,
            on_blur: None,
            navigation_title: None,
        });
        let tab = BottomBarTab {
            index: 0,
            label: "Inbox".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: None,
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(nexa_ir::Expr::LocalizedText {
                    key: "Inbox".to_owned(),
                    value: Box::new(nexa_ir::Expr::String("Inbox".to_owned())),
                    comment: None,
                }),
                subtitle: None,
                mode: Some(nexa_ir::NavigationTitleMode::Large),
                alignment: None,
                searchable: None,
                search_prompt: None,
                hide_back_button: false.into(),
                back_title: None,
                background: None,
                tint: None,
                custom_content: Vec::new(),
                toolbars: vec![Node::Toolbar {
                    placement: ToolbarPlacement::Trailing,
                    children: vec![Node::NavigationLink {
                        destination: ScreenId(0),
                        arguments: Vec::new(),
                        guard: None,
                        presentation: nexa_ir::NavigationPresentation::Card,
                        detents: Vec::new(),
                        transition: None,
                        animation: None,
                        children: Vec::new(),
                    }],
                }],
            }),
            children: Vec::new(),
        };
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            &[tab],
            None,
            &module,
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains(
            "IconButton(onClick = { navController.navigate(\"nexa_screen_0\") }, enabled = true) {"
        ));
        assert!(!output.contains("ChevronRight"));
        assert!(!output.contains("Modifier.fillMaxWidth().clickable { navController.navigate"));
    }

    #[test]
    fn toolbar_picker_wraps_content_instead_of_consuming_the_actions_slot() {
        let tab = BottomBarTab {
            index: 0,
            label: "Today".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: None,
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(nexa_ir::Expr::LocalizedText {
                    key: "Today".to_owned(),
                    value: Box::new(nexa_ir::Expr::String("Today".to_owned())),
                    comment: None,
                }),
                subtitle: None,
                mode: Some(nexa_ir::NavigationTitleMode::Large),
                alignment: None,
                searchable: None,
                search_prompt: None,
                hide_back_button: false.into(),
                back_title: None,
                background: None,
                tint: None,
                custom_content: Vec::new(),
                toolbars: vec![Node::Toolbar {
                    placement: ToolbarPlacement::Trailing,
                    children: vec![Node::Accessibility {
                        label: Expr::String("Sort".to_owned()),
                        hint: None,
                        value: Some(Expr::State("sortSelection".to_owned(), Type::String)),
                        role: AccessibilityRole::None,
                        children: vec![Node::Picker {
                            items: Expr::State(
                                "sortOptions".to_owned(),
                                Type::Array(Box::new(Type::String)),
                            ),
                            state: "sortSelection".to_owned(),
                            icon: Some(Expr::Icon(Box::new(IconSpec::system(SystemIcon::Shared(
                                "sort".to_owned(),
                            ))))),
                            item_icons: None,
                            label: None,
                            tint: None,
                        }],
                    }],
                }],
            }),
            children: Vec::new(),
        };
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            &[tab],
            None,
            &empty_module(),
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains(
            "NexaPickerPrimitive(items = nexa_sortOptions, itemIcons = emptyList(), selected = nexa_sortSelection, icon = NexaIconSpec(vector = Icons.AutoMirrored.Filled.Sort, preservesColor = false), label = null, tint = null, fillMaxWidth = false)"
        ));
    }

    #[test]
    fn form_tab_extends_grouped_surface_behind_navigation_title() {
        let tab = BottomBarTab {
            index: 3,
            label: "Settings".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: None,
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(nexa_ir::Expr::String("Settings".to_owned().to_owned())),
                subtitle: None,
                mode: Some(nexa_ir::NavigationTitleMode::Large),
                alignment: None,
                searchable: None,
                search_prompt: None,
                hide_back_button: false.into(),
                back_title: None,
                background: None,
                tint: None,
                custom_content: Vec::new(),
                toolbars: Vec::new(),
            }),
            children: vec![Node::Form {
                show_dividers: true,
                hide_horizontal_scrollbar: false,
                hide_vertical_scrollbar: false,
                background: None,
                children: Vec::new(),
            }],
        };
        let mut features = Features::default();
        features.uses_form = true;
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            &[tab],
            None,
            &empty_module(),
            &features,
            0,
            &mut output,
        );

        assert!(output.contains("NexaNavigationChrome("));
        assert!(output.contains(
            "containerColor = if (MaterialTheme.colorScheme.background == Color.Black) MaterialTheme.colorScheme.background else MaterialTheme.colorScheme.surfaceVariant,"
        ));
        assert!(output.contains(
            "modifier = Modifier.fillMaxSize().background(if (MaterialTheme.colorScheme.background == Color.Black) MaterialTheme.colorScheme.background else MaterialTheme.colorScheme.surfaceVariant),"
        ));
        assert!(output.contains(
            "val nexaTabBackdropColor3 = (if (MaterialTheme.colorScheme.background == Color.Black) MaterialTheme.colorScheme.background else MaterialTheme.colorScheme.surfaceVariant).toArgb()"
        ));
    }

    #[test]
    fn searchable_tab_uses_the_shared_text_input_renderer() {
        let tab = BottomBarTab {
            index: 4,
            label: "Search".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: Some("search".to_owned()),
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(nexa_ir::Expr::String("Search".to_owned().to_owned())),
                subtitle: None,
                mode: Some(nexa_ir::NavigationTitleMode::Large),
                alignment: None,
                searchable: Some("query".to_owned()),
                search_prompt: Some(nexa_ir::Expr::String(
                    "Search tasks...".to_owned().to_owned(),
                )),
                hide_back_button: false.into(),
                back_title: None,
                background: None,
                tint: None,
                custom_content: Vec::new(),
                toolbars: Vec::new(),
            }),
            children: Vec::new(),
        };
        let mut module = empty_module();
        module.body = vec![Node::AppBottomBar {
            state: "selectedTab".to_owned(),
            tint: None,
            hide_when_pushed: false,
            reselect_to_root: true,
            minimize_on_scroll: false,
            tabs: vec![tab.clone()],
            custom_bar: None,
        }];
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            &[tab],
            None,
            &module,
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains("NexaTextInputPrimitive("));
        assert!(output.contains("searchIcon = Icons.Filled.Search"));
        assert!(output.contains("modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp)"));
        assert!(output.contains(
            "modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).imePadding(),"
        ));
        assert!(output.contains("imeAction = ImeAction.Search"));
        assert!(output.contains(
            "LocalNexaTabResetRevision provides (nexa_selectedTabResetRevisions[4] ?: 0)"
        ));

        let features = Features::analyze(&module);
        let mut generated_imports = crate::generator::engine::imports::ImportSet::default();
        imports(&features, false, &mut generated_imports);
        let rendered_imports = generated_imports.render();
        assert!(rendered_imports.contains("import androidx.compose.foundation.layout.imePadding"));
        assert!(rendered_imports.contains("import androidx.compose.foundation.background"));
    }

    #[test]
    fn page_pager_gives_each_page_a_full_size_centered_native_canvas() {
        let module = empty_module();
        let mut features = Features::default();
        features.uses_page_pager = true;
        let mut output = SourceWriter::new();

        render_page_pager(
            "currentPage",
            None,
            true,
            &[Vec::new()],
            &module,
            &features,
            0,
            &mut output,
        );

        assert!(output.contains("NexaPagePagerPrimitive("));
        assert!(output.contains("pageCount = 1,"));
        assert!(output.contains("selectedIndex = nexa_currentPage,"));
        assert!(output.contains("page = { page ->"));
        assert!(!output.contains("));"));
        assert!(!output.contains("HorizontalPager("));
        let primitives = crate::generator::shared_component_primitives();
        let pager =
            nexa_codegen::source_sections::reachable(&primitives, "NexaPagePagerPrimitive(");
        assert!(pager.contains("contentAlignment = androidx.compose.ui.Alignment.Center"));
        assert!(pager.contains("propagateMinConstraints = true"));
        assert!(pager.contains("pageStateHolder.SaveableStateProvider(key = index)"));
        assert!(pager.contains("rememberPagerState("));
        assert!(pager.contains("HorizontalPager("));
        assert!(pager.contains("pageNestedScrollConnection = object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {}"));
        assert!(pager.contains("overscrollEffect = null"));
        assert!(!output.contains("NexaPageIndicatorRow("));
        assert!(pager.contains("LaunchedEffect(pagerState.settledPage)"));
        assert!(pager.contains("LaunchedEffect(selectedIndex, pageCount)"));
        assert!(pager.contains("SaveableStateProvider(key = index)"));
    }

    #[test]
    fn page_pager_progress_tracks_fractional_motion_without_changing_settled_selection() {
        let module = empty_module();
        let mut features = Features::default();
        features.uses_page_pager = true;
        let mut output = SourceWriter::new();

        render_page_pager(
            "currentPage",
            Some("pageProgress"),
            true,
            &[Vec::new(), Vec::new(), Vec::new()],
            &module,
            &features,
            0,
            &mut output,
        );

        assert!(output.contains("NexaPagePagerPrimitive("));
        assert!(output.contains("pageCount = 3,"));
        assert!(output.contains("showIndicator = true,"));
        assert!(output.contains("onProgress = { nexa_pageProgress = it },"));
        assert!(output.contains("page = { page ->"));
        assert!(!output.contains("snapshotFlow"));
        let primitives = crate::generator::shared_component_primitives();
        let pager =
            nexa_codegen::source_sections::reachable(&primitives, "NexaPagePagerPrimitive(");
        assert!(pager.contains("pagerState.currentPageOffsetFraction"));
        assert!(pager.contains("onProgress != null"));
        assert!(pager.contains("androidx.compose.runtime.snapshotFlow"));
        assert!(!pager.contains("kotlinx.coroutines.flow.snapshotFlow"));
        let mut generated_imports = crate::generator::engine::imports::ImportSet::default();
        imports(&features, false, &mut generated_imports);
        assert!(
            generated_imports
                .render()
                .contains("import androidx.compose.runtime.saveable.rememberSaveableStateHolder")
        );
    }

    #[test]
    fn custom_tab_bar_keeps_real_destinations_and_omits_adaptive_chrome() {
        let tab = BottomBarTab {
            index: 0,
            label: "Home".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: None,
            navigation_title: None,
            children: vec![Node::Text {
                value: nexa_ir::Expr::String("Destination".to_owned()),
                style: nexa_ir::TextStyle::default(),
            }],
        };
        let custom_bar = vec![Node::Text {
            value: nexa_ir::Expr::String("Custom bar".to_owned()),
            style: nexa_ir::TextStyle::default(),
        }];
        let mut module = empty_module();
        module.body = vec![Node::AppBottomBar {
            state: "selectedTab".to_owned(),
            tint: None,
            hide_when_pushed: true,
            reselect_to_root: true,
            minimize_on_scroll: false,
            tabs: vec![tab.clone()],
            custom_bar: Some(custom_bar.clone()),
        }];
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            true,
            true,
            false,
            &[tab],
            Some(&custom_bar),
            &module,
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains("showNavigationSuite = false"));
        assert!(output.contains("hideWhenPushed = true"));
        assert!(output.contains("LocalNexaNavigationStackDepth.current == 0"));
        assert!(output.contains("Box(Modifier.weight(1f).fillMaxWidth())"));
        assert!(output.contains("Column(Modifier.fillMaxWidth()) {"));
        assert!(output.contains("NexaTextPrimitive(text = \"Destination\")"));
        assert!(output.contains("NexaTextPrimitive(text = \"Custom bar\")"));

        assert!(!output.contains("windowInsetsPadding"));
    }

    #[test]
    fn dynamic_tab_badges_emit_a_composable_badge_slot() {
        let tab = BottomBarTab {
            index: 2,
            label: "Inbox".to_owned().into(),
            comment: None,
            icon: None,
            badge: Some(nexa_ir::StringExpression::Dynamic(Box::new(Expr::State(
                "inboxBadge".to_owned(),
                Type::Optional(Box::new(Type::String)),
            )))),
            role: None,
            navigation_title: None,
            children: Vec::new(),
        };
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            false,
            false,
            &[tab],
            None,
            &empty_module(),
            &Features::default(),
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains("val nexaTabBadge2 = nexa_inboxBadge"));
        assert!(generated.contains(
            "badge = if (nexaTabBadge2.isNullOrEmpty()) null else ({ androidx.compose.material3.Badge { Text(nexaTabBadge2) } }),"
        ));
        assert!(!generated.contains("nexaTabBadge = nexa_inboxBadge; if"));
    }
}
