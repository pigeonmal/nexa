use nexa_codegen::SourceWriter;
use nexa_ir::{Node, NodeKind, adaptive_layout::ScrollHeaderBehavior};

use crate::generator::{
    components::render_children,
    engine::{expressions::property_number_expression, features::Features},
    utils::indent,
};

pub(crate) fn render_scroll_header(
    plan: nexa_ir::adaptive_layout::ScrollHeaderPlan,
    header: &[Node],
    children: &[Node],
    module: &nexa_ir::Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let behavior = match plan.behavior {
        ScrollHeaderBehavior::Pinned => "pinned",
        ScrollHeaderBehavior::Collapse => "collapse",
        ScrollHeaderBehavior::HideOnScroll => "hideOnScroll",
    };
    let collapsed_height = plan
        .collapsed_height
        .as_ref()
        .map_or_else(|| "56".to_owned(), property_number_expression);
    let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::ScrollHeader)
        .swift_primitive
        .expect("ScrollHeader primitive must come from its shared component contract");
    indent(out, depth);
    out.push_str(&format!(
        "{primitive}(behavior: .{behavior}, collapsedHeight: {collapsed_height}, header: {{\n",
    ));
    render_children(header, module, features, depth + 1, out);
    out.push('\n');
    indent(out, depth);
    out.push_str("}, content: {\n");
    render_children(children, module, features, depth + 1, out);
    out.push('\n');
    indent(out, depth);
    out.push_str("})");
}
