use nexa_codegen::SourceWriter;
use nexa_ir::{Action, Module, State, Type};

use crate::generator::{controls, utils};

/// Renders the `.onAppear` / `.task` modifier.
///
/// An `onAppear` declared `async` cannot run synchronously inside SwiftUI's
/// appearance callback, so it becomes a `.task` instead -- SwiftUI cancels it
/// if the view disappears mid-flight.
pub(crate) fn render_on_appear(
    actions: Option<&[Action]>,
    asynchronous: bool,
    depth: usize,
    out: &mut SourceWriter,
) {
    let Some(actions) = actions else {
        return;
    };
    out.push('\n');
    utils::indent(out, depth + 1);
    out.push_str(if asynchronous {
        ".task {"
    } else {
        ".onAppear {"
    });
    if actions.is_empty() {
        out.push('}');
        return;
    }
    out.push('\n');
    if asynchronous {
        // SwiftUI cancels the outer .task, not explicit unstructured children.
        controls::render_task_body(
            actions,
            depth + 2,
            out,
            controls::TaskScopeMode::HandlelessOnly,
        );
    } else {
        controls::render_actions(actions, depth + 2, out);
    }
    utils::indent(out, depth + 1);
    out.push('}');
}

pub(crate) fn render_on_disappear(
    actions: Option<&[Action]>,
    task_handles: &[String],
    cancel_task_scope: bool,
    depth: usize,
    out: &mut SourceWriter,
) {
    if actions.is_none() && task_handles.is_empty() && !cancel_task_scope {
        return;
    }
    out.push('\n');
    utils::indent(out, depth + 1);
    out.push_str(".onDisappear {");
    if actions.is_none_or(|actions| actions.is_empty())
        && task_handles.is_empty()
        && !cancel_task_scope
    {
        out.push('}');
        return;
    }
    out.push('\n');
    if let Some(actions) = actions {
        controls::render_actions(actions, depth + 2, out);
    }
    for handle in task_handles {
        out.line_at(depth + 2, format_args!("{handle}?.cancel()"));
    }
    if cancel_task_scope {
        out.line_at(depth + 2, format_args!("nexaTaskScope.cancelAll()"));
    }
    utils::indent(out, depth + 1);
    out.push('}');
}

pub(crate) fn render_screen_focus_state(
    on_focus: Option<&[Action]>,
    on_blur: Option<&[Action]>,
    depth: usize,
    out: &mut SourceWriter,
) {
    if on_focus.is_none() && on_blur.is_none() {
        return;
    }
    out.line_at(
        depth,
        format_args!("private func nexaUpdateScreenFocus() {{"),
    );
    out.line_at(
        depth + 1,
        format_args!(
            "let nexaShouldFocus = nexaNavigationActivity.activeRouteIdentity == nexaRouteIdentity"
        ),
    );
    out.line_at(
        depth + 1,
        format_args!("guard nexaShouldFocus != nexaIsScreenFocused else {{ return }}"),
    );
    out.line_at(
        depth + 1,
        format_args!("nexaIsScreenFocused = nexaShouldFocus"),
    );
    out.line_at(depth + 1, format_args!("if nexaShouldFocus {{"));
    if let Some(actions) = on_focus
        && !actions.is_empty()
    {
        controls::render_actions(actions, depth + 2, out);
    }
    out.line_at(depth + 1, format_args!("}} else {{"));
    if let Some(actions) = on_blur
        && !actions.is_empty()
    {
        controls::render_actions(actions, depth + 2, out);
    }
    out.line_at(depth + 1, format_args!("}}"));
    out.line_at(depth, format_args!("}}"));
}

pub(crate) fn render_screen_focus_modifiers(
    on_focus: Option<&[Action]>,
    on_blur: Option<&[Action]>,
    depth: usize,
    out: &mut SourceWriter,
) {
    if on_focus.is_none() && on_blur.is_none() {
        return;
    }
    out.push('\n');
    utils::indent(out, depth + 1);
    out.push_str(".onAppear { nexaUpdateScreenFocus() }");
    out.push('\n');
    utils::indent(out, depth + 1);
    out.push_str(".onChange(of: nexaNavigationActivity.activeRouteIdentity) { _ in nexaUpdateScreenFocus() }");
}

pub(crate) fn task_handles(states: &[State]) -> Vec<String> {
    states
        .iter()
        .filter(|state| {
            state.mutable
                && matches!(&state.ty, Type::Optional(inner) if matches!(inner.as_ref(), Type::TaskHandle))
        })
        .map(|state| nexa_codegen::names::state_name(&state.name))
        .collect()
}

/// Renders the `onChange(of: scenePhase)` modifier that dispatches the app's
/// active / inactive / background hooks to a single SwiftUI observation point.
pub(crate) fn render_scene_phase(module: &Module, depth: usize, out: &mut SourceWriter) {
    if module.on_active.is_none()
        && module.on_inactive.is_none()
        && module.on_background.is_none()
        && module.widgets.is_empty()
    {
        return;
    }
    out.push('\n');
    utils::indent(out, depth + 1);
    out.push_str(".onChange(of: nexaScenePhase) { phase in\n");
    utils::indent(out, depth + 2);
    out.push_str("switch phase {\n");
    for (phase, actions) in [
        ("active", module.on_active.as_deref()),
        ("inactive", module.on_inactive.as_deref()),
        ("background", module.on_background.as_deref()),
    ] {
        out.line_at(depth + 3, format_args!("case .{phase}:"));
        // An undeclared phase breaks so the switch stays exhaustive, and an
        // empty hook list is a no-op rather than an empty block.
        match actions {
            Some(actions) if !actions.is_empty() => {
                controls::render_actions(actions, depth + 4, out);
            }
            _ if phase == "background" && !module.widgets.is_empty() => {}
            _ => {
                utils::indent(out, depth + 4);
                out.push_str("break\n");
            }
        }
        if phase == "background" && !module.widgets.is_empty() {
            out.line_at(depth + 4, format_args!("if #available(iOS 14.0, *) {{"));
            out.line_at(
                depth + 5,
                format_args!("WidgetCenter.shared.reloadAllTimelines()"),
            );
            out.line_at(depth + 4, format_args!("}}"));
        }
    }
    utils::indent(out, depth + 3);
    out.push_str("@unknown default:\n");
    utils::indent(out, depth + 4);
    out.push_str("break\n");
    utils::indent(out, depth + 2);
    out.push_str("}\n");
    utils::indent(out, depth + 1);
    out.push('}');
}

#[cfg(test)]
mod tests {
    use nexa_codegen::SourceWriter;
    use nexa_ir::{Expr, State, TaskExecutor, Type};

    use super::{render_on_appear, render_on_disappear, render_screen_focus_state, task_handles};

    #[test]
    fn async_appearance_tracks_explicit_unnamed_children_but_not_named_handles() {
        let actions = [
            nexa_ir::Action::TaskLaunch {
                handle: None,
                executor: TaskExecutor::Main,
                actions: vec![nexa_ir::Action::Expression(Expr::Bool(true))],
            },
            nexa_ir::Action::TaskLaunch {
                handle: None,
                executor: TaskExecutor::Background,
                actions: vec![nexa_ir::Action::Expression(Expr::Bool(false))],
            },
            nexa_ir::Action::TaskLaunch {
                handle: Some("refreshTask".to_owned()),
                executor: TaskExecutor::Main,
                actions: vec![],
            },
        ];
        let mut output = SourceWriter::new();
        render_on_appear(Some(&actions), true, 1, &mut output);
        assert!(output.contains(".task {"));
        assert!(output.contains("nexaTaskScope.track(Task { @MainActor in"));
        assert!(output.contains("nexaTaskScope.track(Task.detached {"));
        assert!(output.contains("nexa_refreshTask = Task { @MainActor in"));
        assert_eq!(output.as_str().matches("nexaTaskScope.track(").count(), 2);
    }

    #[test]
    fn task_handles_cancel_when_their_view_scope_disappears() {
        let states = [State {
            name: "refreshTask".to_owned(),
            ty: Type::Optional(Box::new(Type::TaskHandle)),
            initial: Expr::Null(Type::Optional(Box::new(Type::TaskHandle))),
            mutable: true,
            derived: false,
        }];
        let handles = task_handles(&states);
        let mut output = SourceWriter::new();

        render_on_disappear(None, &handles, false, 1, &mut output);

        assert_eq!(handles, ["nexa_refreshTask"]);
        assert!(output.contains(".onDisappear {\n            nexa_refreshTask?.cancel()"));
    }

    #[test]
    fn task_scope_is_cancelled_when_its_view_disappears() {
        let mut output = SourceWriter::new();

        render_on_disappear(None, &[], true, 1, &mut output);

        assert_eq!(
            output.as_str(),
            "\n        .onDisappear {\n            nexaTaskScope.cancelAll()\n        }"
        );
    }

    #[test]
    fn screen_focus_hooks_are_driven_by_route_identity_transitions() {
        let focus = [nexa_ir::Action::Expression(nexa_ir::Expr::String(
            "focused".to_owned(),
        ))];
        let blur = [nexa_ir::Action::Expression(nexa_ir::Expr::String(
            "blurred".to_owned(),
        ))];
        let mut output = SourceWriter::new();

        render_screen_focus_state(Some(&focus), Some(&blur), 1, &mut output);

        assert!(output.contains("nexaNavigationActivity.activeRouteIdentity == nexaRouteIdentity"));
        assert!(output.contains("guard nexaShouldFocus != nexaIsScreenFocused else { return }"));
        assert!(output.contains("if nexaShouldFocus {"));
        assert!(output.contains("} else {"));
        assert!(!output.contains(".onAppear"));
        assert!(!output.contains(".onDisappear"));
    }
}
