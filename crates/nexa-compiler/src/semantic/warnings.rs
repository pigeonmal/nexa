use std::collections::HashSet;

use nexa_diagnostics::{CompileWarning, Span, WarningCode};
use nexa_syntax::ast;

use crate::Target;

struct ScopeDiagnostics<'a> {
    target: Target,
    file: Option<&'a str>,
    warnings: &'a mut Vec<CompileWarning>,
}

/// Collects source-level diagnostics that are useful even when the program is
/// valid. The analysis intentionally stays independent from native backends.
pub(super) fn analyze(app: &ast::App, target: Target) -> Vec<CompileWarning> {
    let mut warnings = Vec::new();
    let app_names = app
        .states
        .iter()
        .map(|declaration| declaration.name.clone())
        .collect::<HashSet<_>>();
    analyze_scope(
        &app.states,
        &[],
        &app_names,
        app.body.iter(),
        app.screens.iter().flat_map(|screen| screen.body.iter()),
        app.screens
            .iter()
            .flat_map(|screen| screen.states.iter().map(|state| &state.initial)),
        &mut ScopeDiagnostics {
            target,
            file: None,
            warnings: &mut warnings,
        },
    );
    for screen in &app.screens {
        let mut screen_names = app_names.clone();
        screen_names.extend(
            screen
                .states
                .iter()
                .map(|declaration| declaration.name.clone()),
        );
        analyze_scope(
            &screen.states,
            &[],
            &screen_names,
            screen.body.iter(),
            std::iter::empty(),
            std::iter::empty(),
            &mut ScopeDiagnostics {
                target,
                file: None,
                warnings: &mut warnings,
            },
        );
    }

    let mut function_by_name = app
        .functions
        .iter()
        .map(|function| (function.name.clone(), function))
        .collect::<std::collections::HashMap<_, _>>();
    for class in &app.classes {
        for function in &class.static_methods {
            function_by_name.insert(format!("{}.{}", class.name, function.name), function);
        }
    }
    let function_names = function_by_name.keys().cloned().collect::<HashSet<_>>();
    let mut used_functions = HashSet::new();
    let mut reachability_warnings = Vec::new();
    for state in &app.states {
        walk_expression(&state.initial, &function_names, &mut used_functions);
    }
    for test in &app.tests {
        let mut test_names = function_names.clone();
        test_names.extend(
            test.statements
                .iter()
                .filter_map(|statement| match statement {
                    ast::TestStatement::Let { name, .. } => Some(name.clone()),
                    ast::TestStatement::Assert { .. }
                    | ast::TestStatement::Tap { .. }
                    | ast::TestStatement::AssertText { .. }
                    | ast::TestStatement::TypeText { .. }
                    | ast::TestStatement::Toggle { .. }
                    | ast::TestStatement::Slide { .. }
                    | ast::TestStatement::Select { .. }
                    | ast::TestStatement::Submit { .. }
                    | ast::TestStatement::AssertComponent { .. }
                    | ast::TestStatement::Emit { .. } => None,
                }),
        );
        if let Some(component) = &test.component {
            walk_expression(component, &test_names, &mut used_functions);
        }
        for statement in &test.statements {
            match statement {
                ast::TestStatement::Let { initial, .. } => {
                    walk_expression(initial, &test_names, &mut used_functions);
                }
                ast::TestStatement::Assert {
                    condition, message, ..
                } => {
                    walk_expression(condition, &test_names, &mut used_functions);
                    if let Some(message) = message {
                        walk_expression(message, &test_names, &mut used_functions);
                    }
                }
                ast::TestStatement::Tap { label, .. }
                | ast::TestStatement::AssertText { value: label, .. } => {
                    walk_expression(label, &test_names, &mut used_functions);
                }
                ast::TestStatement::TypeText {
                    placeholder, value, ..
                } => {
                    walk_expression(placeholder, &test_names, &mut used_functions);
                    walk_expression(value, &test_names, &mut used_functions);
                }
                ast::TestStatement::Toggle { label, .. }
                | ast::TestStatement::Submit {
                    placeholder: label, ..
                }
                | ast::TestStatement::AssertComponent { name: label, .. } => {
                    walk_expression(label, &test_names, &mut used_functions);
                }
                ast::TestStatement::Slide { state, value, .. }
                | ast::TestStatement::Select { state, value, .. } => {
                    walk_expression(state, &test_names, &mut used_functions);
                    walk_expression(value, &test_names, &mut used_functions);
                }
                ast::TestStatement::Emit {
                    component, event, ..
                } => {
                    walk_expression(component, &test_names, &mut used_functions);
                    walk_expression(event, &test_names, &mut used_functions);
                }
            }
        }
    }
    for screen in &app.screens {
        for state in &screen.states {
            walk_expression(&state.initial, &function_names, &mut used_functions);
        }
    }
    for task in &app.background_tasks {
        walk_actions(
            &task.body,
            &function_names,
            &mut used_functions,
            target,
            None,
            &mut reachability_warnings,
        );
    }
    for node in app
        .body
        .iter()
        .chain(app.screens.iter().flat_map(|screen| screen.body.iter()))
        .chain(
            app.components
                .iter()
                .flat_map(|component| component.body.iter()),
        )
    {
        walk_node(
            node,
            &function_names,
            &mut used_functions,
            target,
            None,
            &mut reachability_warnings,
        );
    }
    let mut pending = used_functions.iter().cloned().collect::<Vec<_>>();
    let mut expanded_functions = HashSet::new();
    while let Some(name) = pending.pop() {
        if !expanded_functions.insert(name.clone()) {
            continue;
        }
        let Some(function) = function_by_name.get(name.as_str()) else {
            continue;
        };
        walk_actions(
            &function.body,
            &function_names,
            &mut used_functions,
            target,
            None,
            &mut reachability_warnings,
        );
        pending.extend(
            used_functions
                .iter()
                .filter(|name| !expanded_functions.contains(*name))
                .cloned(),
        );
    }
    for function in &app.functions {
        if !used_functions.contains(&function.name) {
            push_warning(
                &mut warnings,
                WarningCode::UNUSED_FUNCTION,
                function.span,
                format!(
                    "unused function `{}`{}; it will be removed from generated code",
                    function.name,
                    target_suffix(target)
                ),
                None,
            );
        }
    }

    for test in &app.tests {
        let local_names = test
            .statements
            .iter()
            .filter_map(|statement| match statement {
                ast::TestStatement::Let { name, .. } => Some(name.clone()),
                ast::TestStatement::Assert { .. }
                | ast::TestStatement::Tap { .. }
                | ast::TestStatement::AssertText { .. }
                | ast::TestStatement::TypeText { .. }
                | ast::TestStatement::Toggle { .. }
                | ast::TestStatement::Slide { .. }
                | ast::TestStatement::Select { .. }
                | ast::TestStatement::Submit { .. }
                | ast::TestStatement::AssertComponent { .. }
                | ast::TestStatement::Emit { .. } => None,
            })
            .collect::<HashSet<_>>();
        let names = function_names
            .iter()
            .chain(local_names.iter())
            .cloned()
            .collect::<HashSet<_>>();
        let mut used = HashSet::new();
        if let Some(component) = &test.component {
            walk_expression(component, &names, &mut used);
        }
        for statement in &test.statements {
            match statement {
                ast::TestStatement::Let { initial, .. } => {
                    walk_expression(initial, &names, &mut used);
                }
                ast::TestStatement::Assert {
                    condition, message, ..
                } => {
                    walk_expression(condition, &names, &mut used);
                    if let Some(message) = message {
                        walk_expression(message, &names, &mut used);
                    }
                }
                ast::TestStatement::Tap { label, .. }
                | ast::TestStatement::AssertText { value: label, .. } => {
                    walk_expression(label, &names, &mut used);
                }
                ast::TestStatement::TypeText {
                    placeholder, value, ..
                } => {
                    walk_expression(placeholder, &names, &mut used);
                    walk_expression(value, &names, &mut used);
                }
                ast::TestStatement::Toggle { label, .. }
                | ast::TestStatement::Submit {
                    placeholder: label, ..
                }
                | ast::TestStatement::AssertComponent { name: label, .. } => {
                    walk_expression(label, &names, &mut used);
                }
                ast::TestStatement::Slide { state, value, .. }
                | ast::TestStatement::Select { state, value, .. } => {
                    walk_expression(state, &names, &mut used);
                    walk_expression(value, &names, &mut used);
                }
                ast::TestStatement::Emit {
                    component, event, ..
                } => {
                    walk_expression(component, &names, &mut used);
                    walk_expression(event, &names, &mut used);
                }
            }
        }
        for statement in &test.statements {
            let ast::TestStatement::Let { name, span, .. } = statement else {
                continue;
            };
            if !used.contains(name) {
                push_warning(
                    &mut warnings,
                    WarningCode::UNUSED_TEST_LOCAL,
                    *span,
                    format!("unused test local `{name}`"),
                    test.source_file.as_deref(),
                );
            }
        }
    }

    for function in &app.functions {
        let mut names = function
            .parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect::<HashSet<_>>();
        names.extend(
            function
                .body
                .iter()
                .filter_map(|statement| match statement {
                    ast::Stmt::Let { name, .. } => Some(name.clone()),
                    _ => None,
                }),
        );
        let mut used = HashSet::new();
        walk_actions(
            &function.body,
            &names,
            &mut used,
            target,
            None,
            &mut warnings,
        );
        for statement in &function.body {
            let ast::Stmt::Let { name, span, .. } = statement else {
                continue;
            };
            if !used.contains(name) {
                push_warning(
                    &mut warnings,
                    WarningCode::UNUSED_LOCAL,
                    *span,
                    format!("unused local constant `{name}`{}", target_suffix(target)),
                    None,
                );
            }
        }
        for parameter in &function.parameters {
            if !used.contains(&parameter.name) {
                push_warning(
                    &mut warnings,
                    WarningCode::UNUSED_PARAMETER,
                    parameter.span,
                    format!(
                        "unused function parameter `{}`{}",
                        parameter.name,
                        target_suffix(target)
                    ),
                    None,
                );
            }
        }
    }

    for component in &app.components {
        let mut names = component
            .parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect::<HashSet<_>>();
        names.extend(
            component
                .states
                .iter()
                .map(|declaration| declaration.name.clone()),
        );
        analyze_scope(
            &component.states,
            &component.parameters,
            &names,
            component.body.iter(),
            std::iter::empty(),
            std::iter::empty(),
            &mut ScopeDiagnostics {
                target,
                file: component.source_file.as_deref(),
                warnings: &mut warnings,
            },
        );
    }

    warnings
}

fn analyze_scope<'a, I, J, K>(
    declarations: &[ast::StateDecl],
    parameters: &[ast::ComponentParameter],
    names: &HashSet<String>,
    body: I,
    screens: J,
    initializers: K,
    diagnostics: &mut ScopeDiagnostics<'_>,
) where
    I: IntoIterator<Item = &'a ast::Node>,
    J: IntoIterator<Item = &'a ast::Node>,
    K: IntoIterator<Item = &'a ast::Expr>,
{
    let target = diagnostics.target;
    let file = diagnostics.file;
    let warnings = &mut *diagnostics.warnings;
    let mut used = HashSet::new();
    for declaration in declarations {
        walk_expression(&declaration.initial, names, &mut used);
    }
    for initializer in initializers {
        walk_expression(initializer, names, &mut used);
    }
    for node in body.into_iter().chain(screens) {
        walk_node(node, names, &mut used, target, file, warnings);
    }

    for declaration in declarations {
        if !used.contains(&declaration.name) {
            let kind = if declaration.mutable {
                "state"
            } else {
                "constant"
            };
            push_warning(
                warnings,
                WarningCode::UNUSED_DECLARATION,
                declaration.span,
                format!(
                    "unused {kind} `{}`{}; it will be removed from generated code",
                    declaration.name,
                    target_suffix(target)
                ),
                file,
            );
        }
    }
    for parameter in parameters {
        if !used.contains(&parameter.name) {
            push_warning(
                warnings,
                WarningCode::UNUSED_COMPONENT_PARAMETER,
                parameter.span,
                format!(
                    "unused component parameter `{}`{}",
                    parameter.name,
                    target_suffix(target)
                ),
                file,
            );
        }
    }
}

/// Usage walk for one built-in invocation. Argument selectivity mirrors the
/// previous per-variant walker exactly: only expressions that can reference
/// state bindings are walked (layout spacing but not style maps, button
/// labels but not icons, image URLs but not asset names, and so on).
fn walk_invocation(
    inv: &ast::ComponentInvocation,
    names: &HashSet<String>,
    used: &mut HashSet<String>,
    target: Target,
    file: Option<&str>,
    warnings: &mut Vec<CompileWarning>,
) {
    fn walk_child_nodes(
        children: &[ast::Node],
        names: &HashSet<String>,
        used: &mut HashSet<String>,
        target: Target,
        file: Option<&str>,
        warnings: &mut Vec<CompileWarning>,
    ) {
        for child in children {
            walk_node(child, names, used, target, file, warnings);
        }
    }
    let modifier_actions = |name: &str| {
        inv.modifiers.iter().find_map(|modifier| {
            (modifier.name == name)
                .then_some(&modifier.body)
                .and_then(|body| match body {
                    ast::ModifierBody::Actions(actions) => Some(actions),
                    _ => None,
                })
        })
    };
    let modifier_nodes = |name: &str| {
        inv.modifiers.iter().find_map(|modifier| {
            (modifier.name == name)
                .then_some(&modifier.body)
                .and_then(|body| match body {
                    ast::ModifierBody::Nodes(nodes) => Some(nodes),
                    _ => None,
                })
        })
    };
    for option in nexa_syntax::catalog::ACCESSIBILITY_ARGUMENTS {
        if let Some(value) = inv.arguments.get(*option) {
            walk_expression(value, names, used);
        }
    }
    // Every component argument is a read of any declaration it references,
    // including stable-value properties whose accepted expression types have
    // recently widened (colors, text metrics, shadow dimensions, and similar
    // fields). Component-specific handling below remains responsible for
    // child scopes and actions; this pass keeps warning analysis in sync with
    // the complete typed UI surface.
    for value in inv.positional.iter().chain(inv.arguments.values()) {
        walk_expression(value, names, used);
    }
    for modifier in &inv.modifiers {
        for value in modifier.arguments.values() {
            walk_expression(value, names, used);
        }
    }
    match inv.name.as_str() {
        "Column" | "Row" | "Stack" => {
            for argument in ["margin", "scale"] {
                if let Some(value) = inv.arguments.get(argument) {
                    walk_expression(value, names, used);
                }
            }
            if let ast::ChildBody::Nodes(children) = &inv.children {
                walk_child_nodes(children, names, used, target, file, warnings);
            }
        }
        "Text" => {
            if let Some(value) = inv.positional.first() {
                walk_expression(value, names, used);
            }
            if let Some(scale) = inv.arguments.get("scale") {
                walk_expression(scale, names, used);
            }
        }
        "StatusBar" | "Direction" | "Content" => {}
        "OnAppear" | "OnDisappear" | "OnActive" | "OnInactive" | "OnBackground" => {
            if let ast::ChildBody::Actions(actions) = &inv.children {
                walk_actions(actions, names, used, target, file, warnings);
            }
        }
        "Button" => {
            if let Some(label) = inv.positional.first() {
                walk_expression(label, names, used);
            }
            if let Some(loading) = inv.arguments.get("loading") {
                walk_expression(loading, names, used);
            }
            if let Some(disabled) = inv.arguments.get("disabled") {
                walk_expression(disabled, names, used);
            }
            if let ast::ChildBody::Actions(actions) = &inv.children {
                walk_actions(actions, names, used, target, file, warnings);
            }
        }
        "TextInput" => {
            if let Some(value) = inv.arguments.get("value") {
                walk_expression(value, names, used);
            }
            if let Some(focused) = inv.arguments.get("focused") {
                walk_expression(focused, names, used);
            }
            if let ast::ChildBody::Actions(actions) = &inv.children {
                walk_actions(actions, names, used, target, file, warnings);
            }
        }
        "Switch" => {
            if let Some(value) = inv.arguments.get("value") {
                walk_expression(value, names, used);
            }
        }
        "Image" => {
            if let Some(url) = inv.arguments.get("url") {
                walk_expression(url, names, used);
            }
        }
        "Pressable" => {
            if let Some(disabled) = inv.arguments.get("disabled") {
                walk_expression(disabled, names, used);
            }
            if let ast::ChildBody::Nodes(children) = &inv.children {
                walk_child_nodes(children, names, used, target, file, warnings);
            }
            if let Some(actions) = modifier_actions("onTap") {
                walk_actions(actions, names, used, target, file, warnings);
            }
            if let Some(actions) = modifier_actions("onLongPress") {
                walk_actions(actions, names, used, target, file, warnings);
            }
            if let Some(actions) = modifier_actions("onDoubleTap") {
                walk_actions(actions, names, used, target, file, warnings);
            }
            if let Some((parameters, actions)) = inv.modifiers.iter().find_map(|modifier| {
                (modifier.name == "onDrag" || modifier.name == "onPinch")
                    .then_some(&modifier.body)
                    .and_then(|body| match body {
                        ast::ModifierBody::EventActions {
                            parameters,
                            actions,
                        } => Some((parameters, actions)),
                        _ => None,
                    })
            }) {
                let mut drag_names = names.clone();
                drag_names.extend(parameters.iter().cloned());
                walk_actions(actions, &drag_names, used, target, file, warnings);
            }
        }
        "NavigationStack" => {
            if let Some(root) = inv.arguments.get("root") {
                let (_, arguments) = ast::split_navigation_target(root.clone());
                for argument in &arguments {
                    walk_expression(argument, names, used);
                }
            }
        }
        "NavigationLink" => {
            if let Some(destination) = inv.arguments.get("destination") {
                let (_, arguments) = ast::split_navigation_target(destination.clone());
                for argument in &arguments {
                    walk_expression(argument, names, used);
                }
            }
            if let Some(guard) = inv.arguments.get("when") {
                walk_expression(guard, names, used);
            }
            if let ast::ChildBody::Nodes(children) = &inv.children {
                walk_child_nodes(children, names, used, target, file, warnings);
            }
        }
        "KeyboardAware" => {
            if let ast::ChildBody::Nodes(children) = &inv.children {
                walk_child_nodes(children, names, used, target, file, warnings);
            }
        }
        "Link" => {
            if let Some(url) = inv.arguments.get("url") {
                walk_expression(url, names, used);
            }
            if let ast::ChildBody::Nodes(children) = &inv.children {
                walk_child_nodes(children, names, used, target, file, warnings);
            }
        }
        "BottomSheet" => {
            if let Some(is_presented) = inv.arguments.get("isPresented") {
                walk_expression(is_presented, names, used);
            }
            if let Some(background_color) = inv.arguments.get("backgroundColor") {
                walk_expression(background_color, names, used);
            }
            if let Some(scrim_color) = inv.arguments.get("scrimColor") {
                walk_expression(scrim_color, names, used);
            }
            if let Some(actions) = modifier_actions("onDismiss") {
                walk_actions(actions, names, used, target, file, warnings);
            }
            if let ast::ChildBody::Nodes(children) = &inv.children {
                walk_child_nodes(children, names, used, target, file, warnings);
            }
        }
        "RefreshControl" => {
            if let Some(is_refreshing) = inv.arguments.get("isRefreshing") {
                walk_expression(is_refreshing, names, used);
            }
            if let ast::ChildBody::Nodes(children) = &inv.children {
                walk_child_nodes(children, names, used, target, file, warnings);
            }
            if let Some(actions) = modifier_actions("onRefresh") {
                walk_actions(actions, names, used, target, file, warnings);
            }
        }
        "AppBottomBar" | "PagePager" => {
            if let Some(selected) = inv.arguments.get("selected") {
                walk_expression(selected, names, used);
            }
            match &inv.children {
                ast::ChildBody::Tabs(tabs) => {
                    for tab in tabs {
                        walk_child_nodes(&tab.children, names, used, target, file, warnings);
                    }
                }
                ast::ChildBody::AppBottomBar { tabs, custom_bar } => {
                    for tab in tabs {
                        walk_child_nodes(&tab.children, names, used, target, file, warnings);
                    }
                    if let Some(custom_bar) = custom_bar {
                        walk_child_nodes(custom_bar, names, used, target, file, warnings);
                    }
                }
                _ => {}
            }
        }
        "FastList" => {
            let ast::ChildBody::Rows(rows) = &inv.children else {
                return;
            };
            match &rows.source {
                ast::ListSource::Count(count) | ast::ListSource::Items(count) => {
                    walk_expression(count, names, used)
                }
                ast::ListSource::Sections(sections) => walk_expression(sections, names, used),
            }
            if rows.key.is_none()
                && matches!(
                    &rows.source,
                    ast::ListSource::Items(_) | ast::ListSource::Sections(_)
                )
            {
                push_warning(
                    warnings,
                    WarningCode::FAST_LIST_MISSING_KEY,
                    inv.span,
                    "FastList collection rows use positional identity without `key`; add a stable `key: .id` or `key: .self` if rows can move, be inserted, or be removed".to_owned(),
                    file,
                );
            }
            if let Some(section) = rows.section.as_ref() {
                walk_expression(section, names, used);
            }
            if let Some(item_extent) = inv.arguments.get("rowHeight") {
                walk_expression(item_extent, names, used);
            }
            if let Some(scroll_position) = inv.arguments.get("scrollPosition") {
                walk_expression(scroll_position, names, used);
            }
            if let Some(actions) = modifier_actions("onEndReached") {
                walk_actions(actions, names, used, target, file, warnings);
            }
            if let Some(actions) = modifier_actions("onScroll") {
                walk_actions(actions, names, used, target, file, warnings);
            }
            if let Some(sticky_header) = modifier_nodes("stickyHeader") {
                for child in sticky_header {
                    walk_node(child, names, used, target, file, warnings);
                }
            }
            let mut row_names = names.clone();
            let is_sections = source_is_sections(&rows.source);
            let section_name = rows
                .section
                .as_ref()
                .and_then(|section| match section {
                    ast::Expr::Name(name, _) => Some(name.as_str()),
                    _ => None,
                })
                .unwrap_or("section");
            if is_sections && section_name != "_" {
                row_names.insert(section_name.to_owned());
            }
            let index_name = rows
                .index
                .as_ref()
                .and_then(|index| match index {
                    ast::Expr::Name(name, _) => Some(name.as_str()),
                    _ => None,
                })
                .unwrap_or("index");
            if index_name != "_" {
                row_names.insert(index_name.to_owned());
            }
            let item_name = rows.item.as_ref().and_then(|item| match item {
                ast::Expr::Name(name, _) => Some(name.as_str()),
                _ => None,
            });
            if let Some(item_name) = item_name.filter(|name| *name != "_") {
                row_names.insert(item_name.to_owned());
            }
            let swipe_action_references = |name: &str| {
                inv.modifiers
                    .iter()
                    .find_map(|modifier| {
                        (modifier.name == "swipeActions")
                            .then_some(&modifier.body)
                            .and_then(|body| match body {
                                ast::ModifierBody::BoundNodes { parameters, nodes }
                                    if parameters.iter().any(|parameter| parameter == name) =>
                                {
                                    Some(nodes)
                                }
                                _ => None,
                            })
                    })
                    .is_some_and(|nodes| nodes_reference_name(nodes, name, target))
            };
            if index_name != "_"
                && !nodes_reference_name(&rows.children, index_name, target)
                && !swipe_action_references(index_name)
            {
                push_warning(
                    warnings,
                    WarningCode::UNUSED_FAST_LIST_BINDING,
                    inv.span,
                    format!(
                        "unused FastList index binding `{index_name}`{}",
                        target_suffix(target)
                    ),
                    file,
                );
            }
            if let Some(item_name) = item_name
                && rows.key.is_none()
                && !nodes_reference_name(&rows.children, item_name, target)
                && !swipe_action_references(item_name)
            {
                push_warning(
                    warnings,
                    WarningCode::UNUSED_FAST_LIST_BINDING,
                    inv.span,
                    format!(
                        "unused FastList item binding `{item_name}`{}",
                        target_suffix(target)
                    ),
                    file,
                );
            }
            if section_name != "_"
                && is_sections
                && !nodes_reference_name(&rows.children, section_name, target)
                && !modifier_nodes("sectionHeader")
                    .is_some_and(|header| nodes_reference_name(header, section_name, target))
                && !swipe_action_references(section_name)
            {
                push_warning(
                    warnings,
                    WarningCode::UNUSED_FAST_LIST_BINDING,
                    inv.span,
                    format!(
                        "unused FastList section binding `{section_name}`{}",
                        target_suffix(target)
                    ),
                    file,
                );
            }
            if let Some(section_header) = modifier_nodes("sectionHeader") {
                for child in section_header {
                    walk_node(child, &row_names, used, target, file, warnings);
                }
            }
            for child in &rows.children {
                walk_node(child, &row_names, used, target, file, warnings);
            }
        }
        _ => {
            for value in inv.positional.iter().chain(inv.arguments.values()) {
                walk_expression(value, names, used);
            }
            match &inv.children {
                ast::ChildBody::Nodes(children) => {
                    walk_child_nodes(children, names, used, target, file, warnings)
                }
                ast::ChildBody::Actions(actions) => {
                    walk_actions(actions, names, used, target, file, warnings)
                }
                ast::ChildBody::Tabs(tabs) => {
                    for tab in tabs {
                        walk_child_nodes(&tab.children, names, used, target, file, warnings);
                    }
                }
                ast::ChildBody::AppBottomBar { tabs, custom_bar } => {
                    for tab in tabs {
                        walk_child_nodes(&tab.children, names, used, target, file, warnings);
                    }
                    if let Some(custom_bar) = custom_bar {
                        walk_child_nodes(custom_bar, names, used, target, file, warnings);
                    }
                }
                ast::ChildBody::Rows(rows) | ast::ChildBody::ForEachRows(rows) => {
                    walk_child_nodes(&rows.children, names, used, target, file, warnings)
                }
                ast::ChildBody::SplitPanes { sidebar, detail } => {
                    walk_child_nodes(sidebar, names, used, target, file, warnings);
                    walk_child_nodes(detail, names, used, target, file, warnings);
                }
                ast::ChildBody::None => {}
            }
            for modifier in &inv.modifiers {
                for value in modifier.arguments.values() {
                    walk_expression(value, names, used);
                }
                match &modifier.body {
                    ast::ModifierBody::None => {}
                    ast::ModifierBody::Actions(actions) => {
                        walk_actions(actions, names, used, target, file, warnings)
                    }
                    ast::ModifierBody::EventActions {
                        parameters,
                        actions,
                    } => {
                        let mut event_names = names.clone();
                        event_names.extend(parameters.iter().cloned());
                        walk_actions(actions, &event_names, used, target, file, warnings)
                    }
                    ast::ModifierBody::Nodes(nodes) => {
                        walk_child_nodes(nodes, names, used, target, file, warnings)
                    }
                    ast::ModifierBody::BoundNodes { parameters, nodes } => {
                        let mut scoped_names = names.clone();
                        scoped_names.extend(parameters.iter().cloned());
                        walk_child_nodes(nodes, &scoped_names, used, target, file, warnings)
                    }
                }
            }
        }
    }
}

fn walk_node(
    node: &ast::Node,
    names: &HashSet<String>,
    used: &mut HashSet<String>,
    target: Target,
    file: Option<&str>,
    warnings: &mut Vec<CompileWarning>,
) {
    match node {
        ast::Node::Platform {
            target: platform,
            children,
            ..
        } => {
            if target == Target::All || platform_matches(*platform, target) {
                for child in children {
                    walk_node(child, names, used, target, file, warnings);
                }
            }
        }
        ast::Node::ComponentInvocation(inv) => {
            walk_invocation(inv, names, used, target, file, warnings);
        }
        ast::Node::If {
            condition,
            then_body,
            else_body,
            span,
            ..
        } => {
            warn_constant_condition(condition, *span, file, warnings);
            walk_expression(condition, names, used);
            for child in then_body {
                walk_node(child, names, used, target, file, warnings);
            }
            if let Some(else_body) = else_body {
                for child in else_body {
                    walk_node(child, names, used, target, file, warnings);
                }
            }
        }
        ast::Node::When {
            value,
            cases,
            else_body,
            ..
        } => {
            walk_expression(value, names, used);
            for case in cases {
                walk_expression(&case.value, names, used);
                for child in &case.body {
                    walk_node(child, names, used, target, file, warnings);
                }
            }
            for child in else_body {
                walk_node(child, names, used, target, file, warnings);
            }
        }
        ast::Node::ComponentCall {
            arguments,
            children,
            ..
        } => {
            for value in arguments.values() {
                walk_expression(value, names, used);
            }
            if let Some(children) = children {
                for child in children {
                    walk_node(child, names, used, target, file, warnings);
                }
            }
        }
        ast::Node::NativeComponentCall {
            arguments,
            children,
            event_handlers,
            ..
        } => {
            for value in arguments.values() {
                walk_expression(value, names, used);
            }
            for handler in event_handlers {
                walk_actions(&handler.actions, names, used, target, file, warnings);
            }
            if let Some(children) = children {
                for child in children {
                    walk_node(child, names, used, target, file, warnings);
                }
            }
        }
    }
}

fn walk_actions(
    actions: &[ast::Stmt],
    names: &HashSet<String>,
    used: &mut HashSet<String>,
    target: Target,
    file: Option<&str>,
    warnings: &mut Vec<CompileWarning>,
) {
    for action in actions {
        match action {
            ast::Stmt::Expression { expression, .. } => walk_expression(expression, names, used),
            ast::Stmt::Let { initial, .. } => walk_expression(initial, names, used),
            ast::Stmt::Assign { name, value, .. } => {
                if names.contains(name) {
                    used.insert(name.clone());
                }
                walk_expression(value, names, used);
            }
            ast::Stmt::NativePropertyAssign {
                receiver, value, ..
            } => {
                walk_expression(receiver, names, used);
                walk_expression(value, names, used);
            }
            ast::Stmt::NativeEventSubscribe {
                receiver, actions, ..
            } => {
                walk_expression(receiver, names, used);
                walk_actions(actions, names, used, target, file, warnings);
            }
            ast::Stmt::CollectionMutation {
                name, arguments, ..
            } => {
                if names.contains(name) {
                    used.insert(name.clone());
                }
                for argument in arguments {
                    walk_expression(argument, names, used);
                }
            }
            ast::Stmt::TaskLaunch { handle, body, .. } => {
                if let Some(handle) = handle
                    && names.contains(handle)
                {
                    used.insert(handle.clone());
                }
                walk_actions(body, names, used, target, file, warnings);
            }
            ast::Stmt::TaskCancel { handle, .. } => {
                if names.contains(handle) {
                    used.insert(handle.clone());
                }
            }
            ast::Stmt::WithAnimation {
                animation, body, ..
            } => {
                walk_expression(animation, names, used);
                walk_actions(body, names, used, target, file, warnings);
            }
            ast::Stmt::If {
                condition,
                then_branch,
                else_branch,
                span,
            } => {
                warn_constant_condition(condition, *span, file, warnings);
                walk_expression(condition, names, used);
                walk_actions(then_branch, names, used, target, file, warnings);
                if let Some(else_branch) = else_branch {
                    walk_actions(else_branch, names, used, target, file, warnings);
                }
            }
            ast::Stmt::For {
                name,
                iterable,
                body,
                span,
            } => {
                walk_expression(iterable, names, used);
                warn_unused_loop_binding(name, body, *span, file, target, warnings);
                walk_actions(body, names, used, target, file, warnings);
            }
            ast::Stmt::ForMap {
                key_name,
                value_name,
                iterable,
                body,
                span,
            } => {
                walk_expression(iterable, names, used);
                warn_unused_loop_binding(key_name, body, *span, file, target, warnings);
                warn_unused_loop_binding(value_name, body, *span, file, target, warnings);
                walk_actions(body, names, used, target, file, warnings);
            }
            ast::Stmt::While {
                condition, body, ..
            } => {
                walk_expression(condition, names, used);
                walk_actions(body, names, used, target, file, warnings);
            }
            ast::Stmt::TryCatch {
                body,
                error_catches,
                catch_body,
                ..
            } => {
                walk_actions(body, names, used, target, file, warnings);
                for arm in error_catches {
                    walk_actions(&arm.body, names, used, target, file, warnings);
                }
                if let Some(catch_body) = catch_body {
                    walk_actions(catch_body, names, used, target, file, warnings);
                }
            }
            ast::Stmt::Break { .. } | ast::Stmt::Continue { .. } => {}
            ast::Stmt::Return { value, .. } => walk_expression(value, names, used),
        }
    }
}

fn nodes_reference_name(nodes: &[ast::Node], name: &str, target: Target) -> bool {
    let names = std::iter::once(name.to_owned()).collect::<HashSet<_>>();
    let mut used = HashSet::new();
    let mut ignored_warnings = Vec::new();
    for node in nodes {
        walk_node(node, &names, &mut used, target, None, &mut ignored_warnings);
    }
    used.contains(name)
}

fn warn_unused_loop_binding(
    name: &str,
    body: &[ast::Stmt],
    span: Span,
    file: Option<&str>,
    target: Target,
    warnings: &mut Vec<CompileWarning>,
) {
    if !actions_reference_name(body, name) {
        push_warning(
            warnings,
            WarningCode::UNUSED_LOOP_BINDING,
            span,
            format!("unused loop binding `{name}`{}", target_suffix(target)),
            file,
        );
    }
}

fn actions_reference_name(actions: &[ast::Stmt], name: &str) -> bool {
    actions.iter().any(|action| match action {
        ast::Stmt::Expression { expression, .. } => expression_references_name(expression, name),
        ast::Stmt::Let { initial, .. } | ast::Stmt::Return { value: initial, .. } => {
            expression_references_name(initial, name)
        }
        ast::Stmt::Assign { value, .. } => expression_references_name(value, name),
        ast::Stmt::NativePropertyAssign {
            receiver, value, ..
        } => expression_references_name(receiver, name) || expression_references_name(value, name),
        ast::Stmt::NativeEventSubscribe {
            receiver, actions, ..
        } => expression_references_name(receiver, name) || actions_reference_name(actions, name),
        ast::Stmt::CollectionMutation {
            name: binding,
            arguments,
            ..
        } => {
            binding == name
                || arguments
                    .iter()
                    .any(|argument| expression_references_name(argument, name))
        }
        ast::Stmt::TaskLaunch { handle, body, .. } => {
            handle.as_deref() == Some(name) || actions_reference_name(body, name)
        }
        ast::Stmt::TaskCancel { handle, .. } => handle == name,
        ast::Stmt::WithAnimation {
            animation, body, ..
        } => expression_references_name(animation, name) || actions_reference_name(body, name),
        ast::Stmt::If {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            expression_references_name(condition, name)
                || actions_reference_name(then_branch, name)
                || else_branch
                    .as_deref()
                    .is_some_and(|branch| actions_reference_name(branch, name))
        }
        ast::Stmt::For { iterable, body, .. } | ast::Stmt::ForMap { iterable, body, .. } => {
            expression_references_name(iterable, name) || actions_reference_name(body, name)
        }
        ast::Stmt::While {
            condition, body, ..
        } => expression_references_name(condition, name) || actions_reference_name(body, name),
        ast::Stmt::TryCatch {
            body,
            error_catches,
            catch_body,
            ..
        } => {
            actions_reference_name(body, name)
                || error_catches
                    .iter()
                    .any(|arm| actions_reference_name(&arm.body, name))
                || catch_body
                    .as_deref()
                    .is_some_and(|actions| actions_reference_name(actions, name))
        }
        ast::Stmt::Break { .. } | ast::Stmt::Continue { .. } => false,
    })
}

fn expression_references_name(expression: &ast::Expr, name: &str) -> bool {
    match expression {
        ast::Expr::Name(candidate, _) => candidate == name,
        ast::Expr::Add(left, right, _)
        | ast::Expr::Arithmetic(left, _, right, _)
        | ast::Expr::Binary(left, _, right, _)
        | ast::Expr::Pair(left, right, _) => {
            expression_references_name(left, name) || expression_references_name(right, name)
        }
        ast::Expr::Not(value, _)
        | ast::Expr::Negate(value, _)
        | ast::Expr::Await(value, _)
        | ast::Expr::Try { expr: value, .. } => expression_references_name(value, name),
        ast::Expr::Array(values, _) => values
            .iter()
            .any(|value| expression_references_name(value, name)),
        ast::Expr::Map(entries, _) => entries.iter().any(|(key, value)| {
            expression_references_name(key, name) || expression_references_name(value, name)
        }),
        ast::Expr::Triple(first, second, third, _) => {
            expression_references_name(first, name)
                || expression_references_name(second, name)
                || expression_references_name(third, name)
        }
        ast::Expr::Call(_, _, arguments, _) => arguments
            .iter()
            .any(|argument| expression_references_name(argument, name)),
        ast::Expr::CallNamed {
            positional,
            arguments,
            ..
        } => positional
            .iter()
            .chain(arguments.values())
            .any(|argument| expression_references_name(argument, name)),
        ast::Expr::MethodCall {
            base,
            arguments,
            named_arguments,
            ..
        } => {
            expression_references_name(base, name)
                || arguments
                    .iter()
                    .any(|argument| expression_references_name(argument, name))
                || named_arguments
                    .values()
                    .any(|argument| expression_references_name(argument, name))
        }
        ast::Expr::Closure { body, .. } => expression_references_name(body, name),
        ast::Expr::QualifiedCall {
            arguments,
            named_arguments,
            ..
        } => {
            arguments
                .iter()
                .any(|argument| expression_references_name(argument, name))
                || named_arguments
                    .values()
                    .any(|argument| expression_references_name(argument, name))
        }
        ast::Expr::Index {
            collection, index, ..
        } => {
            expression_references_name(collection, name) || expression_references_name(index, name)
        }
        ast::Expr::Member { base, .. } => expression_references_name(base, name),
        ast::Expr::Range {
            start, end, step, ..
        } => {
            expression_references_name(start, name)
                || expression_references_name(end, name)
                || step
                    .as_deref()
                    .is_some_and(|step| expression_references_name(step, name))
        }
        ast::Expr::Coalesce(left, right, _) => {
            expression_references_name(left, name) || expression_references_name(right, name)
        }
        ast::Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            expression_references_name(condition, name)
                || expression_references_name(then_value, name)
                || expression_references_name(else_value, name)
        }
        ast::Expr::Interpolation(parts, _) => parts.iter().any(|part| match part {
            ast::StringPart::Name(candidate) => candidate == name,
            ast::StringPart::Expression(expression) => expression_references_name(expression, name),
            ast::StringPart::Literal(_) => false,
        }),
        ast::Expr::String(_, _)
        | ast::Expr::Number(_, _)
        | ast::Expr::Bool(_, _)
        | ast::Expr::EnumCase { .. }
        | ast::Expr::Null(_)
        | ast::Expr::ThemeToken(_, _)
        | ast::Expr::IsRegularWidth(_)
        | ast::Expr::IsCompactWidth(_)
        | ast::Expr::IsRegularHeight(_)
        | ast::Expr::IsCompactHeight(_) => false,
    }
}

fn platform_matches(platform: ast::PlatformTarget, target: Target) -> bool {
    matches!(
        (platform, target),
        (ast::PlatformTarget::Ios, Target::Swift) | (ast::PlatformTarget::Android, Target::Kotlin)
    )
}

fn target_suffix(target: Target) -> &'static str {
    match target {
        Target::Swift => " for Swift",
        Target::Kotlin => " for Kotlin",
        Target::All => "",
    }
}

fn walk_expression(expr: &ast::Expr, names: &HashSet<String>, used: &mut HashSet<String>) {
    match expr {
        ast::Expr::Name(name, _) => {
            if names.contains(name) {
                used.insert(name.clone());
            }
        }
        ast::Expr::Add(left, right, _)
        | ast::Expr::Arithmetic(left, _, right, _)
        | ast::Expr::Binary(left, _, right, _)
        | ast::Expr::Pair(left, right, _) => {
            walk_expression(left, names, used);
            walk_expression(right, names, used);
        }
        ast::Expr::Not(value, _) | ast::Expr::Negate(value, _) => {
            walk_expression(value, names, used)
        }
        ast::Expr::Array(values, _) => {
            for value in values {
                walk_expression(value, names, used);
            }
        }
        ast::Expr::Map(entries, _) => {
            for (key, value) in entries {
                walk_expression(key, names, used);
                walk_expression(value, names, used);
            }
        }
        ast::Expr::Triple(first, second, third, _) => {
            walk_expression(first, names, used);
            walk_expression(second, names, used);
            walk_expression(third, names, used);
        }
        ast::Expr::Call(name, _, arguments, _) => {
            if names.contains(name) {
                used.insert(name.clone());
            }
            for argument in arguments {
                walk_expression(argument, names, used);
            }
        }
        ast::Expr::CallNamed {
            name,
            positional,
            arguments,
            ..
        } => {
            if names.contains(name) {
                used.insert(name.clone());
            }
            for argument in positional.iter().chain(arguments.values()) {
                walk_expression(argument, names, used);
            }
        }
        ast::Expr::MethodCall {
            base,
            arguments,
            named_arguments,
            ..
        } => {
            walk_expression(base, names, used);
            for argument in arguments {
                walk_expression(argument, names, used);
            }
            for argument in named_arguments.values() {
                walk_expression(argument, names, used);
            }
        }
        ast::Expr::Closure { body, .. } => walk_expression(body, names, used),
        ast::Expr::QualifiedCall {
            namespace,
            name,
            arguments,
            named_arguments,
            ..
        } => {
            let qualified_name = format!("{namespace}.{name}");
            if names.contains(&qualified_name) {
                used.insert(qualified_name);
            }
            for argument in arguments {
                walk_expression(argument, names, used);
            }
            for argument in named_arguments.values() {
                walk_expression(argument, names, used);
            }
        }
        ast::Expr::Index {
            collection, index, ..
        } => {
            walk_expression(collection, names, used);
            walk_expression(index, names, used);
        }
        ast::Expr::Range {
            start, end, step, ..
        } => {
            walk_expression(start, names, used);
            walk_expression(end, names, used);
            if let Some(step) = step {
                walk_expression(step, names, used);
            }
        }
        ast::Expr::Member { base, .. } => walk_expression(base, names, used),
        ast::Expr::Coalesce(left, right, _) => {
            walk_expression(left, names, used);
            walk_expression(right, names, used);
        }
        ast::Expr::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            walk_expression(condition, names, used);
            walk_expression(then_value, names, used);
            walk_expression(else_value, names, used);
        }
        ast::Expr::Await(value, _) | ast::Expr::Try { expr: value, .. } => {
            walk_expression(value, names, used);
        }
        ast::Expr::Interpolation(parts, _) => {
            for part in parts {
                match part {
                    ast::StringPart::Name(name) => {
                        if names.contains(name) {
                            used.insert(name.clone());
                        }
                    }
                    ast::StringPart::Expression(expression) => {
                        walk_expression(expression, names, used);
                    }
                    ast::StringPart::Literal(_) => {}
                }
            }
        }
        ast::Expr::String(_, _)
        | ast::Expr::Number(_, _)
        | ast::Expr::Bool(_, _)
        | ast::Expr::EnumCase { .. }
        | ast::Expr::Null(_)
        | ast::Expr::ThemeToken(_, _)
        | ast::Expr::IsRegularWidth(_)
        | ast::Expr::IsCompactWidth(_)
        | ast::Expr::IsRegularHeight(_)
        | ast::Expr::IsCompactHeight(_) => {}
    }
}

fn warn_constant_condition(
    expression: &ast::Expr,
    span: Span,
    file: Option<&str>,
    warnings: &mut Vec<CompileWarning>,
) {
    if let Some(value) = constant_bool(expression) {
        push_warning(
            warnings,
            WarningCode::CONSTANT_CONDITION,
            span,
            format!(
                "condition is always {}; the compiler will remove the unreachable branch",
                if value { "true" } else { "false" }
            ),
            file,
        );
    }
}

fn push_warning(
    warnings: &mut Vec<CompileWarning>,
    code: WarningCode,
    span: Span,
    message: String,
    file: Option<&str>,
) {
    let warning = CompileWarning::new(span, message).with_code(code);
    warnings.push(match file {
        Some(file) => warning.with_file(file),
        None => warning,
    });
}

fn source_is_sections(source: &ast::ListSource) -> bool {
    matches!(source, ast::ListSource::Sections(_))
}

#[derive(Clone, Copy)]
enum Constant<'a> {
    Bool(bool),
    String(&'a str),
    Number(f64),
}

fn constant_bool(expression: &ast::Expr) -> Option<bool> {
    match expression {
        ast::Expr::Bool(value, _) => Some(*value),
        ast::Expr::Not(value, _) => constant_bool(value).map(|value| !value),
        ast::Expr::Binary(left, operator, right, _) => match operator {
            ast::BinaryOp::And => match constant_bool(left) {
                Some(false) => Some(false),
                Some(true) => constant_bool(right),
                None => None,
            },
            ast::BinaryOp::Or => match constant_bool(left) {
                Some(true) => Some(true),
                Some(false) => constant_bool(right),
                None => None,
            },
            ast::BinaryOp::Equal
            | ast::BinaryOp::NotEqual
            | ast::BinaryOp::Less
            | ast::BinaryOp::LessEqual
            | ast::BinaryOp::Greater
            | ast::BinaryOp::GreaterEqual => {
                let left = constant_value(left)?;
                let right = constant_value(right)?;
                compare_constants(left, *operator, right)
            }
            ast::BinaryOp::Contains => None,
        },
        _ => None,
    }
}

fn constant_value(expression: &ast::Expr) -> Option<Constant<'_>> {
    match expression {
        ast::Expr::String(value, _) => Some(Constant::String(value)),
        ast::Expr::Number(value, _) => Some(Constant::Number(value.parse().ok()?)),
        ast::Expr::Bool(value, _) => Some(Constant::Bool(*value)),
        ast::Expr::Not(value, _) => Some(Constant::Bool(!constant_bool(value)?)),
        _ => None,
    }
}

fn compare_constants(
    left: Constant<'_>,
    operator: ast::BinaryOp,
    right: Constant<'_>,
) -> Option<bool> {
    let comparison = match (left, right) {
        (Constant::Bool(left), Constant::Bool(right)) => left.partial_cmp(&right),
        (Constant::String(left), Constant::String(right)) => left.partial_cmp(right),
        (Constant::Number(left), Constant::Number(right)) => left.partial_cmp(&right),
        _ => return None,
    }?;
    Some(match operator {
        ast::BinaryOp::Equal => comparison.is_eq(),
        ast::BinaryOp::NotEqual => !comparison.is_eq(),
        ast::BinaryOp::Less => comparison.is_lt(),
        ast::BinaryOp::LessEqual => comparison.is_le(),
        ast::BinaryOp::Greater => comparison.is_gt(),
        ast::BinaryOp::GreaterEqual => comparison.is_ge(),
        ast::BinaryOp::And | ast::BinaryOp::Or | ast::BinaryOp::Contains => return None,
    })
}
