use nexa_codegen::SourceWriter;
use nexa_codegen::names::state_name;
use nexa_ir::{BottomBarTab, Module, Node, NodeKind, ToolbarPlacement, walk::walk_ir};
use std::collections::HashSet;

use crate::generator::{
    components::{
        input::{self, TextInputProps},
        render_children,
    },
    features::Features,
    utils::{indent, swift_string},
};

pub(crate) fn render_bottom_bar_helpers(
    nodes: &[Node],
    module: &Module,
    features: &Features,
    out: &mut SourceWriter,
) {
    walk_ir(
        nodes,
        &mut |node| {
            if let Node::AppBottomBar { state, tabs, .. } = node {
                let prefix = if state.is_empty() {
                    "nexa_auto_tab".to_owned()
                } else {
                    format!("nexa_{}_tab", state_name(state))
                };
                for (i, tab) in tabs.iter().enumerate() {
                    out.push_str(&format!(
                        "\n    @ViewBuilder\n    private func {prefix}_{i}() -> some View {{\n"
                    ));
                    if let Some(search_state) = tab
                        .navigation_title
                        .as_ref()
                        .and_then(|nav| nav.searchable.as_deref())
                    {
                        let search_prompt = tab
                            .navigation_title
                            .as_ref()
                            .and_then(|nav| nav.search_prompt.as_ref())
                            .and_then(|expr| match expr {
                                nexa_ir::Expr::String(value) => Some(value.as_str()),
                                _ => None,
                            })
                            .unwrap_or("Search");
                        out.push_str("        VStack(spacing: 0) {\n");
                        input::render_text_input(
                            TextInputProps {
                                state: search_state,
                                placeholder: search_prompt,
                                comment: None,
                                keyboard: nexa_ir::KeyboardType::Text,
                                secure: false,
                                multiline: false,
                                autofill: None,
                                return_key: Some(nexa_ir::ReturnKeyType::Search),
                                autocorrect: Some(false),
                                capitalization: Some(nexa_ir::Capitalization::None),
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
                                max_lines: Some(1),
                                searchable: true,
                                horizontal_padding: Some(16),
                                actions: &[],
                                on_focus: None,
                                on_change: None,
                            },
                            3,
                            out,
                        );
                        out.push('\n');
                    } else {
                        out.push_str("        Group {\n");
                    }
                    render_children(&tab.children, module, features, 3, out);
                    out.push_str(
                        "\n        }.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)",
                    );
                    if tab.navigation_title.is_some() {
                        out.push_str("\n            .environment(\\.nexaEdgeToEdgeRoot, false)");
                    }
                    if tab_contains_grouped_surface(&tab.children) {
                        out.push_str(
                            "\n            .background(Color(uiColor: .systemGroupedBackground).ignoresSafeArea())",
                        );
                    }
                    out.push_str("\n    }\n");
                }
            } else if let Node::PagePager { state, pages, .. } = node {
                let prefix = format!("{}_page", state_name(state));
                for (index, page) in pages.iter().enumerate() {
                    out.push_str(&format!(
                        "\n    @ViewBuilder\n    private func {prefix}_{index}() -> some View {{\n"
                    ));
                    render_children(page, module, features, 2, out);
                    out.push('\n');
                    out.push_str("    }\n");
                }
            }
        },
        &mut |_| {},
    );
}

fn tab_contains_grouped_surface(children: &[Node]) -> bool {
    let mut found = false;
    walk_ir(
        children,
        &mut |node| {
            found |= matches!(node, Node::Form { .. })
                || matches!(node, Node::FastList { plan } if plan.uses_platform_list());
        },
        &mut |_| {},
    );
    found
}

pub(crate) fn render_navigation_toolbar(
    node: &Node,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let Node::Toolbar {
        placement,
        children,
    } = node
    else {
        return;
    };
    out.line_at(depth, format_args!(".toolbar {{"));
    render_navigation_toolbar_items(
        &Node::Toolbar {
            placement: *placement,
            children: children.clone(),
        },
        module,
        features,
        depth + 1,
        out,
    );
    out.line_at(depth, format_args!("}}"));
}

pub(crate) fn render_page_pager(
    state: &str,
    progress: Option<&str>,
    show_indicator: bool,
    pages: &[Vec<Node>],
    depth: usize,
    out: &mut SourceWriter,
) {
    let selected = state_name(state);
    let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::PagePager)
        .swift_primitive
        .expect("PagePager primitive must come from its shared component contract");
    let progress_callback = progress
        .map(|state| {
            let state = state_name(state);
            format!("{{ nexaProgress in {state} = nexaProgress }}")
        })
        .unwrap_or_else(|| "nil".to_owned());
    let prefix = format!("{selected}_page");
    out.line_at(
        depth,
        format_args!(
            "{primitive}(pageCount: {}, selectedIndex: Int({selected}), showIndicator: {show_indicator}, onSelect: {{ nexaPageIndex in {selected} = Int32(nexaPageIndex) }}, onProgress: {progress_callback}) {{ nexaPageIndex in",
            pages.len()
        ),
    );
    out.line_at(depth + 1, format_args!("switch nexaPageIndex {{"));
    for index in 0..pages.len() {
        out.line_at(
            depth + 1,
            format_args!(
                "case {index}: {prefix}_{index}().environment(\\.nexaSafeAreaRootFillsWidth, true).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)"
            ),
        );
    }
    out.line_at(
        depth + 1,
        format_args!(
            "default: EmptyView().environment(\\.nexaSafeAreaRootFillsWidth, true).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)"
        ),
    );
    out.line_at(depth + 1, format_args!("}}"));
    out.line_at(depth, format_args!("}}"));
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
        .swift_primitive
        .expect("AppBottomBar primitive must come from its shared component contract");
    let is_auto = state.is_empty();
    let prefix = if is_auto {
        "nexa_auto_tab".to_owned()
    } else {
        format!("nexa_{}_tab", state_name(state))
    };
    let mut selected_binding = if is_auto {
        "__nexaAutoTabSelection".to_owned()
    } else {
        format!("${}", state_name(state))
    };
    let selected_value = if is_auto {
        "__nexaAutoTabSelection.wrappedValue".to_owned()
    } else {
        state_name(state)
    };
    let tint = tint
        .map(crate::generator::colors::expression_for_color)
        .unwrap_or_else(|| "nil".to_owned());
    let activates_search = tabs.iter().any(|tab| tab.role.as_deref() == Some("search"));

    if is_auto {
        let first_index = tabs.first().map_or(0, |tab| tab.index);
        out.line_at(
            depth,
            format_args!(
                "NexaAutoTabHost(initialSelection: {first_index}) {{ __nexaAutoTabSelection in"
            ),
        );
    }
    let inner_depth = depth + usize::from(is_auto);
    if reselect_to_root {
        out.line_at(
            inner_depth,
            format_args!(
                "let nexaTabSelection = Binding<Int32>(get: {{ {selected_value} }}, set: {{ newValue in if {selected_value} == newValue {{ NotificationCenter.default.post(name: NSNotification.Name(\"NexaTabReselect\"), object: newValue) }}; {selected_value} = newValue }})"
            ),
        );
        selected_binding = "nexaTabSelection".to_owned();
    }
    out.line_at(inner_depth, format_args!("if #available(iOS 18.0, *) {{"));
    out.line_at(
        inner_depth + 1,
        format_args!("TabView(selection: {selected_binding}) {{"),
    );
    for (i, tab) in tabs.iter().enumerate() {
        render_modern_tab_ref(tab, &prefix, i, inner_depth + 2, custom_bar.is_some(), out);
    }
    indent(out, inner_depth + 1);
    let minimize_arg = if minimize_on_scroll {
        ", minimizeOnScroll: true"
    } else {
        ""
    };
    out.push_str(&format!(
        "}}.modifier({primitive}(tint: {tint}, adaptiveStyle: {}, activatesSearchTab: {activates_search}{minimize_arg}))",
        custom_bar.is_none()
    ));
    out.push_str(&format!(
        ".environment(\\.nexaHideTabBarWhenPushed, {hide_when_pushed})"
    ));
    if custom_bar.is_some() {
        out.push_str(".environment(\\.nexaCustomTabBarPresent, true)");
    }
    out.push_str(&format!(
        ".environment(\\.nexaTabReselectToRoot, {reselect_to_root})"
    ));
    out.push_str(&format!(
        ".environment(\\.nexaSelectedTabIndex, {selected_value})"
    ));
    if let Some(custom_bar) = custom_bar {
        out.push_str(".modifier(NexaAppBottomBarSafeAreaPrimitive())");
        out.push_str(
            ".modifier(NexaCustomTabBarVisibilityPrimitive()).safeAreaInset(edge: .bottom, spacing: 0) {",
        );
        out.push_str("\nGroup {\n");
        for child in custom_bar {
            crate::generator::components::render_node(
                child,
                module,
                features,
                inner_depth + 2,
                out,
            );
            out.push('\n');
        }
        out.push_str(
            "}.frame(maxWidth: .infinity).ignoresSafeArea(.container, edges: .horizontal)\n",
        );
        out.line_at(
            inner_depth + 1,
            format_args!("}}.ignoresSafeArea(.container, edges: .bottom)"),
        );
    }
    render_app_tab_navigation_modifiers(
        &selected_value,
        tabs,
        module,
        features,
        inner_depth + 1,
        out,
    );
    out.push('\n');
    out.line_at(inner_depth, format_args!("}} else {{"));
    out.line_at(
        inner_depth + 1,
        format_args!("TabView(selection: {selected_binding}) {{"),
    );
    for (i, tab) in tabs.iter().enumerate() {
        render_legacy_tab_ref(tab, &prefix, i, inner_depth + 2, custom_bar.is_some(), out);
    }
    indent(out, inner_depth + 1);
    out.push('}');
    out.push_str(&format!(
        ".modifier({primitive}(tint: {tint}, adaptiveStyle: false, activatesSearchTab: false))"
    ));
    out.push_str(&format!(
        ".environment(\\.nexaHideTabBarWhenPushed, {hide_when_pushed}).environment(\\.nexaTabReselectToRoot, {reselect_to_root}).environment(\\.nexaSelectedTabIndex, {selected_value})"
    ));
    if custom_bar.is_some() {
        out.push_str(".environment(\\.nexaCustomTabBarPresent, true)");
    }
    if let Some(custom_bar) = custom_bar {
        out.push_str(".modifier(NexaAppBottomBarSafeAreaPrimitive())");
        out.push_str(
            ".modifier(NexaCustomTabBarVisibilityPrimitive()).safeAreaInset(edge: .bottom, spacing: 0) {",
        );
        out.push_str("\nGroup {\n");
        for child in custom_bar {
            crate::generator::components::render_node(
                child,
                module,
                features,
                inner_depth + 2,
                out,
            );
            out.push('\n');
        }
        out.push_str(
            "}.frame(maxWidth: .infinity).ignoresSafeArea(.container, edges: .horizontal)\n",
        );
        out.line_at(
            inner_depth + 1,
            format_args!("}}.ignoresSafeArea(.container, edges: .bottom)"),
        );
    }
    render_app_tab_navigation_modifiers(
        &selected_value,
        tabs,
        module,
        features,
        inner_depth + 1,
        out,
    );
    out.push('\n');
    out.line_at(inner_depth, format_args!("}}"));
    if is_auto {
        out.push('\n');
        out.line_at(depth, format_args!("}}"));
    }
}

fn render_app_tab_navigation_modifiers(
    selected: &str,
    tabs: &[BottomBarTab],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let titled_tabs = tabs
        .iter()
        .filter(|tab| tab.navigation_title.is_some())
        .collect::<Vec<_>>();
    if !titled_tabs.is_empty() {
        let title = titled_tabs
            .iter()
            .rev()
            .fold("\"\"".to_owned(), |fallback, tab| {
                let title_code = tab
                    .navigation_title
                    .as_ref()
                    .and_then(|nav| nav.title.as_ref())
                    .map(crate::generator::engine::expressions::expression)
                    .unwrap_or_else(|| "\"\"".to_owned());
                format!(
                    "({selected} == Int32({} ) ? {title_code} : {fallback})",
                    tab.index
                )
            });
        let large = titled_tabs
            .iter()
            .rev()
            .fold("false".to_owned(), |fallback, tab| {
                let is_large = tab.navigation_title.as_ref().is_some_and(|nav| {
                    matches!(nav.mode, Some(nexa_ir::NavigationTitleMode::Large))
                });
                format!(
                    "({selected} == Int32({} ) ? {is_large} : {fallback})",
                    tab.index
                )
            });
        out.push_str(&format!(
            "\n.navigationTitle({title})\n.modifier(NexaNavigationTitleDisplayModeModifier(inline: !{large}))\n.toolbar {{\n"
        ));
        for tab in tabs {
            let Some(nav_title) = &tab.navigation_title else {
                continue;
            };
            let toolbars = collect_navigation_toolbars(&nav_title.toolbars);
            if toolbars.is_empty() {
                continue;
            }
            out.line_at(
                depth + 1,
                format_args!("if {selected} == Int32({}) {{", tab.index),
            );
            for (placement, swift_placement) in [
                (ToolbarPlacement::Leading, ".topBarLeading"),
                (ToolbarPlacement::Trailing, ".topBarTrailing"),
            ] {
                let children = toolbars
                    .iter()
                    .filter_map(|toolbar| match toolbar {
                        Node::Toolbar {
                            placement: actual,
                            children,
                        } if *actual == placement => Some(children),
                        _ => None,
                    })
                    .flatten()
                    .collect::<Vec<_>>();
                if children.is_empty() {
                    continue;
                }
                out.line_at(
                    depth + 2,
                    format_args!("ToolbarItemGroup(placement: {swift_placement}) {{"),
                );
                out.line_at(depth + 3, format_args!("Group {{"));
                for child in children {
                    crate::generator::components::render_node(
                        child,
                        module,
                        features,
                        depth + 4,
                        out,
                    );
                    out.push('\n');
                }
                out.line_at(
                    depth + 3,
                    format_args!("}}.environment(\\.nexaInToolbar, true)"),
                );
                out.line_at(depth + 2, format_args!("}}"));
            }
            out.line_at(depth + 1, format_args!("}}"));
        }
        out.line_at(depth, format_args!("}}"));
    }
    out.push_str(
        "\n.onReceive(NotificationCenter.default.publisher(for: NSNotification.Name(\"NexaSelectTab\"))) { note in\n    guard let target = (note.object as? String)?.lowercased() else { return }\n    switch target {\n"
    );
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
        let mut seen = HashSet::with_capacity(patterns.len());
        patterns.retain(|pattern| seen.insert(pattern.clone()));
        out.push_str(&format!(
            "    case {}:\n        {selected} = Int32({})\n",
            patterns.join(", "),
            tab.index
        ));
    }
    out.push_str("    default:\n        break\n    }\n}\n");
}

fn collect_navigation_toolbars(nodes: &[Node]) -> Vec<Node> {
    let mut toolbars = Vec::new();
    walk_ir(
        nodes,
        &mut |node| {
            if matches!(node, Node::Toolbar { .. }) {
                toolbars.push(node.clone());
            }
        },
        &mut |_| {},
    );
    toolbars
}

pub(crate) fn render_navigation_toolbar_items(
    node: &Node,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let Node::Toolbar {
        placement,
        children,
    } = node
    else {
        return;
    };
    let placement = match placement {
        ToolbarPlacement::Leading => ".topBarLeading",
        ToolbarPlacement::Trailing => ".topBarTrailing",
    };
    for child in children {
        out.line_at(
            depth,
            format_args!("ToolbarItem(placement: {placement}) {{"),
        );
        out.line_at(depth + 1, format_args!("Group {{"));
        crate::generator::components::render_node(child, module, features, depth + 2, out);
        out.push('\n');
        out.line_at(
            depth + 1,
            format_args!("}}.environment(\\.nexaInToolbar, true)"),
        );
        out.line_at(depth, format_args!("}}"));
    }
}

fn render_modern_tab_ref(
    tab: &BottomBarTab,
    prefix: &str,
    index: usize,
    depth: usize,
    has_custom_bar: bool,
    out: &mut SourceWriter,
) {
    indent(out, depth);
    let role_part = if tab.role.as_deref() == Some("search") {
        ", role: .search"
    } else {
        ""
    };
    let content = format!("{prefix}_{index}()");
    let content = format!(
        "{content}.environment(\\.nexaTabIndex, Int32({}))",
        tab.index
    );
    if has_custom_bar {
        out.push_str(&format!(
            "{content}.background(NexaCustomTabBarAttachmentPrimitive().frame(width: 0, height: 0)).modifier(NexaCustomTabBarVisibilityPrimitive()).tag(Int32({}))\n",
            tab.index
        ));
        return;
    }
    out.push_str(&format!(
        "Tab(value: Int32({}){}) {{\n{}{content}\n{}}} label: {{\n{}{}\n{}}}",
        tab.index,
        role_part,
        "    ".repeat(depth + 1),
        "    ".repeat(depth),
        "    ".repeat(depth + 1),
        swift_tab_label(tab),
        "    ".repeat(depth)
    ));
    match &tab.badge {
        Some(nexa_ir::StringExpression::Static(badge)) => {
            out.push_str(&format!(".badge({})", swift_string(badge)));
        }
        Some(nexa_ir::StringExpression::Dynamic(badge_expr)) => {
            let expr_str = crate::generator::engine::expressions::expression(badge_expr);
            out.push_str(&format!(
                ".badge(({expr_str}).flatMap {{ $0.isEmpty ? nil : Text($0) }})"
            ));
        }
        None => {}
    }
    out.push('\n');
}

fn render_legacy_tab_ref(
    tab: &BottomBarTab,
    prefix: &str,
    index: usize,
    depth: usize,
    has_custom_bar: bool,
    out: &mut SourceWriter,
) {
    indent(out, depth);
    let content = format!("{prefix}_{index}()");
    out.push_str(&format!(
        "{content}.environment(\\.nexaTabIndex, Int32({}))\n",
        tab.index
    ));
    if has_custom_bar {
        indent(out, depth);
        out.push_str(&format!(
            ".background(NexaCustomTabBarAttachmentPrimitive().frame(width: 0, height: 0)).modifier(NexaCustomTabBarVisibilityPrimitive()).tag(Int32({}))\n",
            tab.index
        ));
        return;
    }
    indent(out, depth + 1);
    out.push_str(".tabItem {\n");
    indent(out, depth + 2);
    out.push_str(&format!("{}\n", swift_tab_label(tab)));
    indent(out, depth + 1);
    out.push('}');
    out.push_str(&format!(
        "\n{}.tag(Int32({}))",
        "    ".repeat(depth),
        tab.index
    ));
    match &tab.badge {
        Some(nexa_ir::StringExpression::Static(badge)) => {
            out.push_str(&format!(
                "\n{}.badge({})",
                "    ".repeat(depth),
                swift_string(badge)
            ));
        }
        Some(nexa_ir::StringExpression::Dynamic(badge_expr)) => {
            let expr_str = crate::generator::engine::expressions::expression(badge_expr);
            out.push_str(&format!(
                "\n{}.badge(({expr_str}).flatMap {{ $0.isEmpty ? nil : $0 }})",
                "    ".repeat(depth)
            ));
        }
        None => {}
    }
    out.push('\n');
}

fn swift_tab_label(tab: &BottomBarTab) -> String {
    let text = match &tab.label {
        nexa_ir::StringExpression::Static(label) => {
            let source = nexa_ir::Expr::String(label.clone());
            match tab.comment.as_deref() {
                Some(comment) => {
                    crate::generator::expressions::localized_text_view(&source, Some(comment))
                }
                None => crate::generator::expressions::localized_text_view(&source, None),
            }
        }
        nexa_ir::StringExpression::Dynamic(label_expr) => format!(
            "Text({})",
            crate::generator::engine::expressions::expression(label_expr)
        ),
    };
    tab.icon.as_ref().map_or(text.clone(), |icon| {
        format!(
            "NexaTabLabelPrimitive(title: {text}, icon: {})",
            crate::generator::engine::expressions::expression(icon)
        )
    })
}

#[cfg(test)]
mod tests {
    use nexa_codegen::SourceWriter;
    use nexa_ir::{BottomBarTab, Module, Node, ToolbarPlacement};

    use crate::generator::engine::features::Features;

    use super::{render_app_bottom_bar, render_bottom_bar_helpers, render_page_pager};

    fn empty_module_with_search_tab() -> Module {
        let tab = BottomBarTab {
            index: 4,
            label: "Search".to_owned().into(),
            comment: None,
            icon: None,
            badge: None,
            role: Some("search".to_owned()),
            navigation_title: Some(nexa_ir::NavigationTitleConfig {
                title: Some(nexa_ir::Expr::String("Search".to_owned())),
                subtitle: None,
                mode: Some(nexa_ir::NavigationTitleMode::Large),
                alignment: None,
                searchable: Some("query".to_owned()),
                search_prompt: Some(nexa_ir::Expr::String("Search tasks...".to_owned())),
                hide_back_button: false.into(),
                back_title: None,
                background: None,
                tint: None,
                custom_content: Vec::new(),
                toolbars: Vec::new(),
            }),
            children: Vec::new(),
        };
        Module {
            app_name: "SearchParity".to_owned(),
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
            body: vec![Node::AppBottomBar {
                state: "selectedTab".to_owned(),
                tint: None,
                hide_when_pushed: false,
                reselect_to_root: true,
                minimize_on_scroll: false,
                tabs: vec![tab],
                custom_bar: None,
            }],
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
    fn page_indicator_visibility_is_passed_to_the_native_pager() {
        let mut output = SourceWriter::new();
        render_page_pager(
            "currentPage",
            None,
            true,
            &[Vec::new(), Vec::new()],
            0,
            &mut output,
        );

        assert!(output.contains("showIndicator: true"));
    }

    #[test]
    fn page_pager_writes_progress_through_an_optional_output_callback() {
        let mut output = SourceWriter::new();
        render_page_pager(
            "currentPage",
            Some("pageProgress"),
            false,
            &[Vec::new(), Vec::new()],
            0,
            &mut output,
        );

        assert!(
            output.contains("onProgress: { nexaProgress in nexa_pageProgress = nexaProgress })")
        );
        assert!(!output.contains("NexaPageIndicatorRow"));
    }

    #[test]
    fn page_pager_pages_fill_the_viewport_without_implicit_horizontal_insets() {
        let mut output = SourceWriter::new();
        render_page_pager(
            "currentPage",
            None,
            true,
            &[Vec::new(), Vec::new()],
            0,
            &mut output,
        );

        assert!(output.contains(
            "NexaPagePagerPrimitive(pageCount: 2, selectedIndex: Int(nexa_currentPage), showIndicator: true, onSelect:"
        ));
        assert!(output.contains(
            "case 0: nexa_currentPage_page_0().environment(\\.nexaSafeAreaRootFillsWidth, true).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)"
        ));
        assert!(output.contains(
            "case 1: nexa_currentPage_page_1().environment(\\.nexaSafeAreaRootFillsWidth, true).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)"
        ));
    }

    #[test]
    fn searchable_tab_renders_a_visible_native_text_input() {
        let module = empty_module_with_search_tab();
        let mut output = SourceWriter::new();
        render_bottom_bar_helpers(&module.body, &module, &Features::default(), &mut output);

        assert!(output.contains("VStack(spacing: 0) {"));
        assert!(output.contains("NexaTextInputPrimitive(text: $nexa_query"));
        assert!(
            output.contains("placeholder: NexaLocale.localizedString(key: \"Search tasks...\"")
        );
        assert!(output.contains("searchable: true"));
        assert!(output.contains(".padding(.horizontal, 16)"));
        assert!(
            output.contains(
                ".frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)"
            )
        );
        assert!(!output.contains(".searchable(text:"));
    }

    #[test]
    fn app_tab_content_aligns_to_top_leading_like_android() {
        let mut module = empty_module_with_search_tab();
        let Node::AppBottomBar { tabs, .. } = &mut module.body[0] else {
            unreachable!("test module contains an app bottom bar")
        };
        tabs[0].children.push(Node::Text {
            value: nexa_ir::Expr::String("Inbox tab content".to_owned()),
            style: nexa_ir::TextStyle::default(),
        });

        let mut output = SourceWriter::new();
        render_bottom_bar_helpers(&module.body, &module, &Features::default(), &mut output);

        assert!(output.contains(
            "}.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)"
        ));
    }

    #[test]
    fn app_bottom_bar_calls_the_shared_native_tab_shell() {
        let module = empty_module_with_search_tab();
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            match &module.body[0] {
                Node::AppBottomBar { tabs, .. } => tabs,
                _ => unreachable!(),
            },
            None,
            &module,
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains("NexaAppBottomBarPrimitive("));
        assert!(output.contains(
            ".modifier(NexaAppBottomBarPrimitive(tint: nil, adaptiveStyle: true, activatesSearchTab: true))"
        ));
        assert!(output.contains(
            ".modifier(NexaAppBottomBarPrimitive(tint: nil, adaptiveStyle: false, activatesSearchTab: false))"
        ));
        assert!(output.contains("if #available(iOS 18.0"));
    }

    #[test]
    fn titled_tabs_use_the_shared_navigation_title_primitive() {
        let mut module = empty_module_with_search_tab();
        let Node::AppBottomBar { tabs, .. } = &mut module.body[0] else {
            unreachable!("test module contains an app bottom bar")
        };
        tabs[0]
            .navigation_title
            .as_mut()
            .expect("tab has navigation_title")
            .toolbars
            .push(Node::Toolbar {
                placement: ToolbarPlacement::Trailing,
                children: vec![Node::Text {
                    value: nexa_ir::Expr::String("Done".to_owned()),
                    style: nexa_ir::TextStyle::default(),
                }],
            });
        let Node::AppBottomBar {
            state,
            tint,
            hide_when_pushed,
            reselect_to_root,
            minimize_on_scroll,
            tabs,
            custom_bar,
        } = &module.body[0]
        else {
            unreachable!("test module contains an app bottom bar")
        };
        let mut output = SourceWriter::new();
        render_app_bottom_bar(
            state,
            tint.as_ref(),
            *hide_when_pushed,
            *reselect_to_root,
            *minimize_on_scroll,
            tabs,
            custom_bar.as_deref(),
            &module,
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains(".navigationTitle("));
        assert!(output.contains("NexaNavigationTitleDisplayModeModifier(inline: !"));
        assert!(output.contains(".toolbar {"));
        assert!(output.contains("ToolbarItemGroup(placement: .topBarTrailing)"));
        assert!(output.contains(".environment(\\.nexaInToolbar, true)"));
        assert!(!output.contains("ToolbarItemGroup(placement: .navigationBarTrailing)"));
        assert!(!output.contains("NexaNavigationChromeModifier"));
    }

    #[test]
    fn dynamic_tab_badges_emit_text_for_modern_tabs_and_strings_for_legacy_tabs() {
        let mut module = empty_module_with_search_tab();
        let Node::AppBottomBar { tabs, .. } = &mut module.body[0] else {
            unreachable!("test module contains an app bottom bar")
        };
        tabs[0].badge = Some(nexa_ir::StringExpression::Dynamic(Box::new(
            nexa_ir::Expr::State(
                "badge".to_owned(),
                nexa_ir::Type::Optional(Box::new(nexa_ir::Type::String)),
            ),
        )));

        let Node::AppBottomBar {
            state,
            tint,
            hide_when_pushed,
            reselect_to_root,
            minimize_on_scroll,
            tabs,
            custom_bar,
        } = &module.body[0]
        else {
            unreachable!("test module contains an app bottom bar")
        };
        let mut output = SourceWriter::new();
        render_app_bottom_bar(
            state,
            tint.as_ref(),
            *hide_when_pushed,
            *reselect_to_root,
            *minimize_on_scroll,
            tabs,
            custom_bar.as_deref(),
            &module,
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains(".badge((nexa_badge).flatMap { $0.isEmpty ? nil : Text($0) })"));
        assert!(output.contains(".badge((nexa_badge).flatMap { $0.isEmpty ? nil : $0 })"));
    }

    #[test]
    fn tab_notification_aliases_are_unique_when_index_matches_position() {
        let mut module = empty_module_with_search_tab();
        let Node::AppBottomBar { tabs, .. } = &mut module.body[0] else {
            unreachable!("test module contains an app bottom bar")
        };
        tabs[0].index = 0;
        tabs[0].label = "Inbox".to_owned().into();
        tabs[0].role = Some("inbox".to_owned());

        let Node::AppBottomBar {
            state,
            tint,
            hide_when_pushed,
            reselect_to_root,
            minimize_on_scroll,
            tabs,
            custom_bar,
        } = &module.body[0]
        else {
            unreachable!()
        };
        let mut output = SourceWriter::new();
        render_app_bottom_bar(
            state,
            tint.as_ref(),
            *hide_when_pushed,
            *reselect_to_root,
            *minimize_on_scroll,
            tabs,
            custom_bar.as_deref(),
            &module,
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains("case \"0\", \"tab_0\", \"tab0\", \"inbox\", \"tab_inbox\":"));
        assert!(!output.contains("case \"0\", \"tab_0\", \"tab0\", \"0\", \"tab_0\", \"tab0\""));
    }

    #[test]
    fn custom_tab_bar_hides_native_chrome_but_keeps_the_tab_view() {
        let module = empty_module_with_search_tab();
        let tab = match &module.body[0] {
            Node::AppBottomBar { tabs, .. } => tabs,
            _ => unreachable!(),
        };
        let custom_bar = vec![Node::Text {
            value: nexa_ir::Expr::String("Custom bar".to_owned()),
            style: nexa_ir::TextStyle::default(),
        }];
        let mut output = SourceWriter::new();

        render_app_bottom_bar(
            "selectedTab",
            None,
            false,
            true,
            false,
            tab,
            Some(&custom_bar),
            &module,
            &Features::default(),
            0,
            &mut output,
        );

        assert!(output.contains("TabView(selection: nexaTabSelection)"));
        assert!(output.contains("NexaTabReselect"));
        assert!(output.contains(".environment(\\.nexaTabIndex, Int32(4))"));
        assert_eq!(
            output
                .as_str()
                .matches(".environment(\\.nexaCustomTabBarPresent, true)")
                .count(),
            2,
        );
        assert_eq!(
            output
                .as_str()
                .matches(".modifier(NexaAppBottomBarSafeAreaPrimitive())")
                .count(),
            2,
        );
        assert!(output.contains(
            ".modifier(NexaCustomTabBarVisibilityPrimitive()).safeAreaInset(edge: .bottom"
        ));
        assert!(output.contains(".modifier(NexaCustomTabBarVisibilityPrimitive()).tag(Int32(4))"));
        assert!(output.contains("}.ignoresSafeArea(.container, edges: .bottom)"));
        assert!(output.contains("Text(\"Custom bar\")"));
        assert!(output.contains("adaptiveStyle: false"));
    }
}
