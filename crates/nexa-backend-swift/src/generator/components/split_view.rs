use nexa_codegen::SourceWriter;
use nexa_ir::Node;

use crate::generator::components::{RenderScope, render_children};

pub(crate) fn render(
    detail_visible: &str,
    sidebar: &[Node],
    detail: &[Node],
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let state = nexa_codegen::names::state_name(detail_visible);
    let primitive =
        nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::NavigationSplitView)
            .swift_primitive
            .expect("NavigationSplitView primitive must come from its shared component contract");
    out.line_at(depth, format_args!("{primitive}("));
    out.line_at(depth + 1, format_args!("detailVisible: ${state},"));
    out.line_at(depth + 1, format_args!("sidebar: {{"));
    render_children(sidebar, scope.module, scope.features, depth + 2, out);
    out.push('\n');
    out.line_at(depth + 1, format_args!("}},"));
    out.line_at(depth + 1, format_args!("detail: {{"));
    render_children(detail, scope.module, scope.features, depth + 2, out);
    out.push('\n');
    out.line_at(depth + 1, format_args!("}},"));
    out.line_at(depth, format_args!(")"));
}
