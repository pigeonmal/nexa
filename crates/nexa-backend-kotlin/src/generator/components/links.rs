use nexa_codegen::SourceWriter;
use nexa_ir::{Expr, Module, Node, NodeKind};

use crate::generator::{components::render_children, expressions::expression, features::Features};

use crate::generator::engine::imports::ImportSet;

pub(crate) fn imports(features: &Features, imports: &mut ImportSet) {
    imports.add(features.uses_navigation_uri, "android.net.Uri");
    imports.add(features.uses_link, "androidx.compose.foundation.clickable");
    imports.add(
        features.uses_link,
        "androidx.compose.ui.platform.LocalContext",
    );
}

pub(crate) fn render_link(
    url: &Expr,
    children: &[Node],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::Link)
        .kotlin_primitive
        .expect("Link primitive must come from its shared component contract");
    out.line_at(
        depth,
        format_args!(
            "{primitive}(onClick = {{ nexaLaunchLink(nexaLinkContext, android.net.Uri.parse({})) }}) {{",
            expression(url)
        ),
    );
    render_children(children, module, features, depth + 1, out);
    out.push('\n');
    out.line_at(depth, format_args!("}}"));
}
