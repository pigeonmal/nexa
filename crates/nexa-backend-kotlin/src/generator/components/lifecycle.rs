use nexa_codegen::SourceWriter;
use nexa_ir::{Action, Module};

use crate::generator::{
    controls,
    engine::imports::{ImportContext, ImportSet},
    utils,
};

pub(crate) fn imports(context: &ImportContext<'_>, imports: &mut ImportSet) {
    imports.add(
        context.features.uses_task_launch,
        "androidx.compose.runtime.rememberCoroutineScope",
    );
    imports.add(
        context.features.uses_task_launch,
        "kotlinx.coroutines.CoroutineExceptionHandler",
    );
    imports.add(
        context.features.uses_task_launch,
        "kotlinx.coroutines.CoroutineStart",
    );
    imports.add(
        context.features.uses_task_launch,
        "kotlinx.coroutines.Dispatchers",
    );
    imports.add(context.features.uses_tasks, "kotlinx.coroutines.Job");
    imports.add(
        context.features.uses_task_launch,
        "kotlinx.coroutines.launch",
    );
    imports.add(
        context.has_on_appear,
        "androidx.compose.runtime.LaunchedEffect",
    );
    imports.add(
        context.has_on_disappear || context.has_lifecycle_events || context.features.uses_tasks,
        "androidx.compose.runtime.DisposableEffect",
    );
    imports.add(
        context.has_lifecycle_events,
        "androidx.lifecycle.compose.LocalLifecycleOwner",
    );
    imports.add(context.has_lifecycle_events, "androidx.lifecycle.Lifecycle");
    imports.add(
        context.has_lifecycle_events,
        "androidx.lifecycle.LifecycleEventObserver",
    );
}

pub(crate) fn render_task_cancellation_on_dispose(
    states: &[nexa_ir::State],
    depth: usize,
    out: &mut SourceWriter,
) {
    let handles = states
        .iter()
        .filter(|state| {
            state.mutable
                && matches!(&state.ty, nexa_ir::Type::Optional(inner) if matches!(inner.as_ref(), nexa_ir::Type::TaskHandle))
        })
        .map(|state| nexa_codegen::names::state_name(&state.name))
        .collect::<Vec<_>>();
    if handles.is_empty() {
        return;
    }
    utils::indent(out, depth);
    out.push_str("DisposableEffect(Unit) {\n");
    utils::indent(out, depth + 1);
    out.push_str("onDispose {\n");
    for handle in handles {
        out.line_at(depth + 2, format_args!("{handle}?.cancel()"));
    }
    utils::indent(out, depth + 1);
    out.push_str("}\n");
    utils::indent(out, depth);
    out.push_str("}\n");
}

pub(crate) fn render_on_appear(actions: Option<&[Action]>, depth: usize, out: &mut SourceWriter) {
    let Some(actions) = actions else {
        return;
    };
    utils::indent(out, depth);
    out.push_str("LaunchedEffect(Unit) {");
    if actions.is_empty() {
        out.push_str("}\n");
        return;
    }
    out.push('\n');
    controls::render_actions(actions, depth + 1, out);
    utils::indent(out, depth);
    out.push_str("}\n");
}

pub(crate) fn render_on_disappear(
    actions: Option<&[Action]>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let Some(actions) = actions else {
        return;
    };
    utils::indent(out, depth);
    out.push_str("DisposableEffect(Unit) {");
    if actions.is_empty() {
        out.push('\n');
        utils::indent(out, depth + 1);
        out.push_str("onDispose {}\n");
        utils::indent(out, depth);
        out.push_str("}\n");
        return;
    }
    out.push('\n');
    utils::indent(out, depth + 1);
    out.push_str("onDispose {\n");
    controls::render_actions(actions, depth + 2, out);
    utils::indent(out, depth + 1);
    out.push_str("}\n");
    utils::indent(out, depth);
    out.push_str("}\n");
}

pub(crate) fn render_app(module: &Module, depth: usize, out: &mut SourceWriter) {
    if module.on_active.is_none()
        && module.on_inactive.is_none()
        && module.on_background.is_none()
        && module.widgets.is_empty()
    {
        return;
    }
    let indent = "    ".repeat(depth);
    let nested = "    ".repeat(depth + 1);
    let deep = "    ".repeat(depth + 2);
    if !module.widgets.is_empty() {
        out.push_str(&format!(
            "{indent}val nexaWidgetContext = LocalContext.current.applicationContext\n"
        ));
    }
    out.push_str(&format!(
        "{indent}val nexaLifecycleOwner = LocalLifecycleOwner.current\n"
    ));
    out.push_str(&format!(
        "{indent}DisposableEffect(nexaLifecycleOwner) {{\n"
    ));
    out.push_str(&format!(
        "{nested}val nexaLifecycleObserver = LifecycleEventObserver {{ _, event ->\n"
    ));
    out.push_str(&format!("{deep}when (event) {{\n"));
    render_lifecycle_case(
        "ON_RESUME",
        module.on_active.as_deref(),
        &[],
        depth + 3,
        out,
    );
    render_lifecycle_case(
        "ON_PAUSE",
        module.on_inactive.as_deref(),
        &[],
        depth + 3,
        out,
    );
    render_lifecycle_case(
        "ON_STOP",
        module.on_background.as_deref(),
        &module.widgets,
        depth + 3,
        out,
    );
    out.push_str(&format!("{}else -> Unit\n", "    ".repeat(depth + 3)));
    out.push_str(&format!("{deep}}}\n"));
    out.push_str(&format!("{nested}}}\n"));
    out.push_str(&format!(
        "{nested}nexaLifecycleOwner.lifecycle.addObserver(nexaLifecycleObserver)\n"
    ));
    out.push_str(&format!(
        "{nested}onDispose {{ nexaLifecycleOwner.lifecycle.removeObserver(nexaLifecycleObserver) }}\n"
    ));
    out.push_str(&format!("{indent}}}\n"));
}

pub(crate) fn render_screen_focus_lifecycle(
    on_focus: Option<&[Action]>,
    on_blur: Option<&[Action]>,
    depth: usize,
    out: &mut SourceWriter,
) {
    if on_focus.is_none() && on_blur.is_none() {
        return;
    }
    let indent = "    ".repeat(depth);
    let nested = "    ".repeat(depth + 1);
    let deep = "    ".repeat(depth + 2);
    out.push_str(&format!(
        "{indent}val nexaScreenFocusState = androidx.compose.runtime.remember(nexaBackStackEntry) {{ androidx.compose.runtime.mutableStateOf(false) }}\n"
    ));
    out.push_str(&format!(
        "{indent}val nexaScreenIsActive = LocalNexaTabActive.current && nexaModalRoute?.value == null && navController.currentBackStackEntryAsState().value?.id == nexaBackStackEntry.id\n"
    ));
    out.push_str(&format!("{indent}androidx.compose.runtime.SideEffect {{\n"));
    out.push_str(&format!(
        "{nested}if (nexaScreenFocusState.value != nexaScreenIsActive) {{\n"
    ));
    out.push_str(&format!(
        "{deep}nexaScreenFocusState.value = nexaScreenIsActive\n"
    ));
    out.push_str(&format!("{deep}if (nexaScreenIsActive) {{\n"));
    if let Some(actions) = on_focus {
        controls::render_actions(actions, depth + 4, out);
    }
    out.push_str(&format!("{deep}}} else {{\n"));
    if let Some(actions) = on_blur {
        controls::render_actions(actions, depth + 4, out);
    }
    out.push_str(&format!("{deep}}}\n"));
    out.push_str(&format!("{nested}}}\n"));
    out.push_str(&format!("{indent}}}\n"));
}

fn render_lifecycle_case(
    event: &str,
    actions: Option<&[Action]>,
    widgets: &[nexa_ir::Widget],
    depth: usize,
    out: &mut SourceWriter,
) {
    let indent = "    ".repeat(depth);
    out.push_str(&format!("{indent}Lifecycle.Event.{event} -> {{\n"));
    if let Some(actions) = actions {
        if actions.is_empty() {
            out.push_str(&format!("{}Unit\n", "    ".repeat(depth + 1)));
        } else {
            controls::render_actions(actions, depth + 1, out);
        }
    } else if widgets.is_empty() {
        out.push_str(&format!("{}Unit\n", "    ".repeat(depth + 1)));
    }
    for widget in widgets {
        let widget_type = nexa_codegen::names::widget_name(&widget.name);
        out.push_str(&format!(
            "{}CoroutineScope(Dispatchers.IO).launch {{ {widget_type}().updateAll(nexaWidgetContext) }}\n",
            "    ".repeat(depth + 1)
        ));
    }
    out.push_str(&format!("{indent}}}\n"));
}

#[cfg(test)]
mod tests {
    use nexa_codegen::SourceWriter;
    use nexa_ir::{Expr, State, Type};

    use super::{render_screen_focus_lifecycle, render_task_cancellation_on_dispose};

    #[test]
    fn task_jobs_cancel_when_their_composition_scope_is_disposed() {
        let states = [State {
            name: "refreshTask".to_owned(),
            ty: Type::Optional(Box::new(Type::TaskHandle)),
            initial: Expr::Null(Type::Optional(Box::new(Type::TaskHandle))),
            mutable: true,
            derived: false,
        }];
        let mut output = SourceWriter::new();

        render_task_cancellation_on_dispose(&states, 1, &mut output);

        assert!(output.contains(
            "DisposableEffect(Unit) {\n        onDispose {\n            nexa_refreshTask?.cancel()"
        ));
        assert!(output.ends_with("    }\n"));
    }

    #[test]
    fn screen_focus_hooks_follow_the_active_navigation_entry() {
        let focus = [nexa_ir::Action::Expression(Expr::String(
            "focused".to_owned(),
        ))];
        let blur = [nexa_ir::Action::Expression(Expr::String(
            "blurred".to_owned(),
        ))];
        let mut output = SourceWriter::new();

        render_screen_focus_lifecycle(Some(&focus), Some(&blur), 1, &mut output);

        assert!(
            output.contains("currentBackStackEntryAsState().value?.id == nexaBackStackEntry.id")
        );
        assert!(output.contains("LocalNexaTabActive.current"));
        assert!(output.contains("if (nexaScreenIsActive) {"));
        assert!(output.contains("} else {"));
        assert!(!output.contains("Lifecycle.Event.ON_RESUME"));
        assert!(!output.contains("Lifecycle.Event.ON_PAUSE"));
    }
}
