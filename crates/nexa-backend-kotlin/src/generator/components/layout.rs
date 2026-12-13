use nexa_codegen::SourceWriter;
use nexa_ir::{
    Alignment, AnimationEasing, AnimationSpec, Dimension, Expr, LayoutKind, Node, NumberExpression,
    ToolbarPlacement, ViewStyle,
};

use crate::generator::{
    colors,
    components::{render_node, render_node_in_form_row},
    features::Features,
    utils::{indent, number, spaces},
};

use crate::generator::engine::imports::ImportSet;

use super::RenderScope;

fn kotlin_spacing(value: &NumberExpression) -> String {
    match value {
        NumberExpression::Static(value) => format!("{}f", number(*value)),
        NumberExpression::Dynamic(expression) => format!(
            "({}).toFloat().coerceAtLeast(0f)",
            crate::generator::engine::expressions::expression(expression)
        ),
    }
}

pub(crate) fn imports(features: &Features, imports: &mut ImportSet) {
    imports.add(true, "androidx.compose.ui.layout.layout");
    let uses_linear_gradient = features.facts.ui.linear_gradient;
    let uses_canvas = features.facts.ui.canvas;
    imports.add(
        uses_canvas,
        "androidx.compose.ui.graphics.drawscope.withTransform",
    );
    imports.add(
        features.facts.ui.canvas_text,
        "androidx.compose.ui.text.drawText",
    );
    imports.add(
        features.facts.ui.canvas_text,
        "androidx.compose.ui.text.rememberTextMeasurer",
    );
    imports.add(features.facts.ui.canvas_text, "androidx.compose.ui.unit.sp");
    imports.add(
        features.facts.ui.canvas_image,
        "androidx.compose.ui.graphics.FilterQuality",
    );
    imports.add(
        features.facts.ui.canvas_image,
        "androidx.compose.ui.unit.IntOffset",
    );
    imports.add(
        features.facts.ui.canvas_image,
        "androidx.compose.ui.unit.IntSize",
    );
    let uses_safe_area = features.uses_safe_area_inset || features.uses_safe_area_endpoint;
    imports.add(
        uses_safe_area || features.uses_keyboard_aware || features.uses_form,
        "androidx.compose.foundation.layout.padding",
    );
    imports.add(uses_safe_area, "androidx.compose.ui.unit.dp");
    imports.add(
        features.uses_safe_area_inset,
        "androidx.compose.foundation.layout.fillMaxSize",
    );
    imports.add(
        uses_linear_gradient,
        "androidx.compose.foundation.layout.Box",
    );
    imports.add(
        uses_linear_gradient,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        uses_linear_gradient,
        "androidx.compose.foundation.layout.height",
    );
    imports.add(
        uses_linear_gradient,
        "androidx.compose.foundation.background",
    );
    imports.add(uses_linear_gradient, "androidx.compose.ui.Modifier");
    imports.add(uses_linear_gradient, "androidx.compose.ui.graphics.Brush");
    imports.add(uses_linear_gradient, "androidx.compose.ui.graphics.Color");
    imports.add(uses_linear_gradient, "androidx.compose.ui.unit.dp");
    imports.add(
        features.uses_background,
        "androidx.compose.foundation.background",
    );
    imports.add(features.uses_border, "androidx.compose.foundation.border");
    imports.add(
        features.uses_animation,
        "androidx.compose.animation.animateContentSize",
    );
    imports.add(
        features.uses_animation_ease_in,
        "androidx.compose.animation.core.FastOutLinearInEasing",
    );
    imports.add(
        features.uses_animation_ease_in_out,
        "androidx.compose.animation.core.FastOutSlowInEasing",
    );
    imports.add(
        features.uses_animation_linear,
        "androidx.compose.animation.core.LinearEasing",
    );
    imports.add(
        features.uses_animation_ease_out,
        "androidx.compose.animation.core.LinearOutSlowInEasing",
    );
    imports.add(
        features.uses_animation_spring,
        "androidx.compose.animation.core.spring",
    );
    imports.add(
        features.uses_animation_ease_in
            || features.uses_animation_ease_out
            || features.uses_animation_ease_in_out
            || features.uses_animation_linear,
        "androidx.compose.animation.core.tween",
    );
    imports.add(features.uses_box, "androidx.compose.foundation.layout.Box");
    imports.add(
        features.uses_alignment || features.uses_column || features.uses_box || features.uses_form,
        "androidx.compose.ui.Alignment",
    );
    imports.add(
        features.uses_column,
        "androidx.compose.foundation.layout.Column",
    );
    imports.add(
        features.uses_form,
        "androidx.compose.foundation.layout.fillMaxSize",
    );
    imports.add(features.uses_form, "androidx.compose.foundation.layout.Box");
    imports.add(
        features.uses_form,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.uses_form,
        "androidx.compose.foundation.rememberScrollState",
    );
    imports.add(
        features.uses_form,
        "androidx.compose.foundation.verticalScroll",
    );
    imports.add(features.uses_row, "androidx.compose.foundation.layout.Row");
    imports.add(
        features.uses_row,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(features.uses_row, "androidx.compose.ui.Modifier");
    imports.add(
        features.uses_arrangement,
        "androidx.compose.foundation.layout.Arrangement",
    );
    imports.add(
        features.uses_spacer,
        "androidx.compose.foundation.layout.Spacer",
    );
    imports.add(
        features.uses_spacer,
        "androidx.compose.foundation.layout.width",
    );
    imports.add(
        features.uses_spacer,
        "androidx.compose.foundation.layout.height",
    );
    imports.add(features.uses_spacer, "androidx.compose.ui.Modifier");
    imports.add(features.uses_spacer, "androidx.compose.ui.unit.dp");
    imports.add(
        features.uses_spacer,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.uses_spacer,
        "androidx.compose.foundation.layout.fillMaxHeight",
    );
    imports.add(
        features.uses_divider,
        "androidx.compose.material3.HorizontalDivider",
    );
    imports.add(
        features.uses_form,
        "androidx.compose.material3.HorizontalDivider",
    );
    imports.add(
        features.uses_form,
        "androidx.compose.material3.MaterialTheme",
    );
    imports.add(features.uses_form, "androidx.compose.material3.Surface");
    imports.add(features.uses_form, "androidx.compose.foundation.background");
    imports.add(
        features.uses_form,
        "androidx.compose.foundation.layout.Column",
    );
    imports.add(
        features.uses_form,
        "androidx.compose.foundation.shape.RoundedCornerShape",
    );
    imports.add(features.uses_form, "androidx.compose.ui.graphics.Color");
    imports.add(
        features.uses_padding,
        "androidx.compose.foundation.layout.padding",
    );
    imports.add(features.uses_form, "androidx.compose.ui.Modifier");
    imports.add(features.uses_form, "androidx.compose.ui.unit.dp");
    imports.add(
        features.uses_width,
        "androidx.compose.foundation.layout.width",
    );
    imports.add(
        features.uses_fill_max_width,
        "androidx.compose.foundation.layout.fillMaxWidth",
    );
    imports.add(
        features.uses_height,
        "androidx.compose.foundation.layout.height",
    );
    imports.add(
        features.uses_fill_max_height,
        "androidx.compose.foundation.layout.fillMaxHeight",
    );
    imports.add(
        features.uses_width_in,
        "androidx.compose.foundation.layout.widthIn",
    );
    imports.add(
        features.uses_height_in || features.uses_form,
        "androidx.compose.foundation.layout.heightIn",
    );
    imports.add(features.uses_modifier, "androidx.compose.ui.Modifier");
    imports.add(
        features.uses_opacity,
        "androidx.compose.ui.graphics.CompositingStrategy",
    );
    imports.add(features.uses_opacity, "androidx.compose.ui.draw.alpha");
    imports.add(
        features.uses_opacity || features.uses_graphics_layer,
        "androidx.compose.ui.graphics.graphicsLayer",
    );
    imports.add(
        features.uses_corner_radius || features.uses_glass,
        "androidx.compose.ui.draw.clip",
    );
    imports.add(
        features.uses_corner_radius || features.uses_drop_shadow || features.uses_glass,
        "androidx.compose.foundation.shape.RoundedCornerShape",
    );
    imports.add(
        features.uses_glass,
        "androidx.compose.foundation.shape.CircleShape",
    );
    imports.add(features.uses_glass, "androidx.compose.ui.graphics.Shape");
    imports.add(
        features.uses_glass,
        "androidx.compose.material3.MaterialTheme",
    );
    imports.add(
        features.uses_graphics_layer,
        "androidx.compose.ui.graphics.graphicsLayer",
    );
    imports.add(features.uses_graphics_layer, "androidx.compose.ui.composed");
    imports.add(
        features.uses_translation,
        "androidx.compose.ui.platform.LocalDensity",
    );
    imports.add(
        features.uses_drop_shadow,
        "androidx.compose.ui.draw.dropShadow",
    );
    imports.add(
        features.uses_drop_shadow,
        "androidx.compose.ui.graphics.shadow.Shadow",
    );
    imports.add(
        features.uses_drop_shadow,
        "androidx.compose.ui.unit.DpOffset",
    );
    imports.add(features.uses_blur, "androidx.compose.ui.draw.blur");
    imports.add(features.uses_z_index, "androidx.compose.ui.zIndex");
    imports.add(features.uses_color, "androidx.compose.ui.graphics.Color");
    imports.add(features.uses_dp, "androidx.compose.ui.unit.dp");
    imports.add(
        features.uses_text_sp || features.uses_text_node,
        "androidx.compose.ui.unit.sp",
    );
    imports.add(
        features.uses_adaptive_color,
        "androidx.compose.foundation.isSystemInDarkTheme",
    );
}

pub(crate) fn render_layout(
    kind: LayoutKind,
    spacing: impl Into<NumberExpression>,
    style: &ViewStyle,
    children: &[Node],
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let spacing = spacing.into();
    render_layout_inner(
        kind,
        &spacing,
        style,
        children,
        LayoutRenderContext { scope, depth, out },
        false,
    );
}

pub(crate) fn render_row_child_layout(
    kind: LayoutKind,
    spacing: impl Into<NumberExpression>,
    style: &ViewStyle,
    children: &[Node],
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let spacing = spacing.into();
    render_layout_inner(
        kind,
        &spacing,
        style,
        children,
        LayoutRenderContext { scope, depth, out },
        matches!(
            style
                .width
                .as_ref()
                .and_then(nexa_ir::DimensionExpression::as_static),
            Some(Dimension::Fill)
        ),
    );
}

struct LayoutRenderContext<'scope, 'source, 'out> {
    scope: &'scope RenderScope<'source>,
    depth: usize,
    out: &'out mut SourceWriter,
}

fn render_layout_inner(
    kind: LayoutKind,
    spacing: &NumberExpression,
    style: &ViewStyle,
    children: &[Node],
    context: LayoutRenderContext<'_, '_, '_>,
    row_width_weight: bool,
) {
    let LayoutRenderContext { scope, depth, out } = context;
    if let Some(marquee) = &style.marquee {
        let horizontal = matches!(kind, LayoutKind::Row);
        let playing = crate::generator::engine::expressions::expression(&marquee.playing);
        let mut values = Vec::new();
        nexa_ir::walk::walk_ir(children, &mut |_| {}, &mut |expr| {
            if matches!(
                expr,
                Expr::State(
                    _,
                    nexa_ir::Type::String | nexa_ir::Type::Bool | nexa_ir::Type::Numeric(_)
                )
            ) {
                let value = format!(
                    "({}).toString()",
                    crate::generator::engine::expressions::expression(expr)
                );
                if !values.contains(&value) {
                    values.push(value);
                }
            }
        });
        out.line_at(depth, format_args!("NexaMarqueePrimitive(horizontal = {horizontal}, speed = {:?}, gap = {:?}, delaySeconds = {:?}, edgeFade = {:?}, playing = {playing}, revision = listOf({}), modifier = Modifier", marquee.speed, marquee.gap, marquee.delay, marquee.edge_fade, values.join(", ")));
        if row_width_weight {
            out.push_str(".weight(1f)");
        }
        render_modifiers(style, depth + 1, out);
        out.push_str(") {\n");
        let inner = ViewStyle {
            alignment: style.alignment,
            horizontal_arrangement: style.horizontal_arrangement,
            ..ViewStyle::default()
        };
        render_layout_inner(
            kind,
            spacing,
            &inner,
            children,
            LayoutRenderContext {
                scope,
                depth: depth + 1,
                out,
            },
            false,
        );
        out.line_at(depth, format_args!("}}"));
        return;
    }
    let preserve_row_child_widths = row_has_only_fixed_width_layout_children(kind, children);
    let layout = match kind {
        LayoutKind::Column => "NexaColumnPrimitive",
        LayoutKind::Row => "NexaRowPrimitive",
        LayoutKind::Stack => "NexaStackPrimitive",
    };
    indent(out, depth);
    out.push_str(&format!("{layout}(\n"));
    if style.has_modifiers() || row_width_weight {
        indent(out, depth + 1);
        out.push_str("modifier = Modifier");
        if row_width_weight {
            out.push_str(".weight(1f)");
        }
        render_modifiers(style, depth + 2, out);
        out.push_str(",\n");
    }
    if !matches!(kind, LayoutKind::Stack) {
        indent(out, depth + 1);
        out.push_str(&format!("spacing = {},\n", kotlin_spacing(spacing)));
    }
    if matches!(kind, LayoutKind::Row)
        && let Some(arrangement) = style.horizontal_arrangement
    {
        let arrangement = match arrangement {
            nexa_ir::HorizontalArrangement::Start => "Start",
            nexa_ir::HorizontalArrangement::Center => "Center",
            nexa_ir::HorizontalArrangement::End => "End",
        };
        indent(out, depth + 1);
        out.push_str(&format!(
            "horizontalArrangement = androidx.compose.foundation.layout.Arrangement.{arrangement},\n"
        ));
    }
    if preserve_row_child_widths {
        indent(out, depth + 1);
        out.push_str("preserveChildWidths = true,\n");
    }
    let alignment = match (kind, style.alignment.unwrap_or(Alignment::Center)) {
        (LayoutKind::Row, Alignment::Start) => ("verticalAlignment", "Top"),
        (LayoutKind::Row, Alignment::Center) => ("verticalAlignment", "CenterVertically"),
        (LayoutKind::Row, Alignment::End) => ("verticalAlignment", "Bottom"),
        (LayoutKind::Stack, Alignment::Start) => ("contentAlignment", "TopStart"),
        (LayoutKind::Stack, Alignment::Center) => ("contentAlignment", "Center"),
        (LayoutKind::Stack, Alignment::End) => ("contentAlignment", "BottomEnd"),
        (LayoutKind::Column, Alignment::Start) => ("horizontalAlignment", "Start"),
        (LayoutKind::Column, Alignment::Center) => ("horizontalAlignment", "CenterHorizontally"),
        (LayoutKind::Column, Alignment::End) => ("horizontalAlignment", "End"),
    };
    indent(out, depth + 1);
    out.push_str(&format!("{} = Alignment.{},\n", alignment.0, alignment.1));
    indent(out, depth);
    out.push_str(") {\n");
    let has_toolbars = children
        .iter()
        .any(|child| matches!(child, Node::Toolbar { .. }));
    if has_toolbars {
        render_toolbar_row(children, scope, depth + 1, out);
    }
    let mut rendered_content = 0;
    for child in children
        .iter()
        .filter(|child| !matches!(child, Node::Toolbar { .. }))
    {
        if matches!(kind, LayoutKind::Row) {
            super::node_renderer::render_node_in_row(
                child,
                scope.module,
                scope.features,
                depth + 1,
                out,
            );
        } else if matches!(kind, LayoutKind::Column)
            && matches!(child, Node::ContentUnavailable { .. })
        {
            out.line_at(
                depth + 1,
                format_args!("Box(modifier = Modifier.weight(1f).fillMaxWidth()) {{"),
            );
            render_node(child, scope.module, scope.features, depth + 2, out);
            out.line_at(depth + 1, format_args!("}}"));
        } else {
            super::node_renderer::render_node_with_linear_parent(
                child,
                scope.module,
                scope.features,
                depth + 1,
                out,
                matches!(kind, LayoutKind::Column),
            );
        }
        rendered_content += 1;
        if rendered_content < children.len() - usize::from(has_toolbars) {
            out.push('\n');
        }
    }
    out.push('\n');
    indent(out, depth);
    out.push('}');
}

fn row_has_only_fixed_width_layout_children(kind: LayoutKind, children: &[Node]) -> bool {
    matches!(kind, LayoutKind::Row)
        && !children.is_empty()
        && children.iter().all(|child| {
            matches!(
                child,
                Node::Layout {
                    style: ViewStyle {
                        width: Some(nexa_ir::DimensionExpression::Static(
                            Dimension::Fixed(_) | Dimension::ScreenWidthFraction(_)
                        )),
                        ..
                    },
                    ..
                }
            )
        })
}

fn render_toolbar_row(
    children: &[Node],
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let toolbars = children.iter().filter_map(|node| match node {
        Node::Toolbar {
            placement,
            children,
        } => Some((*placement, children.as_slice())),
        _ => None,
    });
    let toolbars = toolbars.collect::<Vec<_>>();
    let has_leading = toolbars
        .iter()
        .any(|(placement, _)| *placement == ToolbarPlacement::Leading);
    let has_trailing = toolbars
        .iter()
        .any(|(placement, _)| *placement == ToolbarPlacement::Trailing);
    let arrangement = match (has_leading, has_trailing) {
        (true, true) => "SpaceBetween",
        (false, true) => "End",
        _ => "Start",
    };

    out.line_at(
        depth,
        format_args!("CompositionLocalProvider(LocalNexaInToolbar provides true) {{"),
    );
    out.line_at(
        depth + 1,
        format_args!("Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.{arrangement}, verticalAlignment = Alignment.CenterVertically) {{"),
    );
    for placement in [ToolbarPlacement::Leading, ToolbarPlacement::Trailing] {
        if !toolbars
            .iter()
            .any(|(toolbar_placement, _)| *toolbar_placement == placement)
        {
            continue;
        }
        let group_arrangement = "Arrangement.spacedBy(8.dp)";
        out.line_at(
            depth + 2,
            format_args!("Row(horizontalArrangement = {group_arrangement}, verticalAlignment = Alignment.CenterVertically) {{"),
        );
        let mut rendered_items = 0;
        for (_, toolbar_children) in toolbars
            .iter()
            .filter(|(toolbar_placement, _)| *toolbar_placement == placement)
        {
            for child in *toolbar_children {
                if rendered_items > 0 {
                    out.push('\n');
                }
                super::node_renderer::render_node_with_linear_parent(
                    child,
                    scope.module,
                    scope.features,
                    depth + 3,
                    out,
                    true,
                );
                rendered_items += 1;
            }
        }
        out.push('\n');
        indent(out, depth + 2);
        out.push_str("}\n");
    }
    out.line_at(depth + 1, format_args!("}}"));
    out.line_at(depth, format_args!("}}"));
}

pub(crate) struct FormSectionRenderOptions<'a> {
    pub(crate) title: Option<&'a Expr>,
    pub(crate) footer: Option<&'a Expr>,
    pub(crate) show_dividers: bool,
    pub(crate) background: Option<nexa_ir::ColorExpression>,
}

pub(crate) fn render_form_section(
    options: FormSectionRenderOptions<'_>,
    children: &[Node],
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let primitive = nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::FormSection)
        .kotlin_primitive
        .expect("FormSection primitive must come from its shared component contract");
    let title = options
        .title
        .map(crate::generator::engine::expressions::text_expression)
        .unwrap_or_else(|| "null".to_owned());
    let footer = options
        .footer
        .map(crate::generator::engine::expressions::text_expression)
        .unwrap_or_else(|| "null".to_owned());
    out.line_at(depth, format_args!("{primitive}("));
    out.line_at(depth + 1, format_args!("title = {title},"));
    out.line_at(depth + 1, format_args!("footer = {footer},"));
    out.line_at(
        depth + 1,
        format_args!(
            "background = {},",
            options
                .background
                .as_ref()
                .map(crate::generator::engine::colors::expression_for_color)
                .unwrap_or_else(|| "null".to_owned())
        ),
    );
    out.line_at(depth, format_args!(") {{"));
    for (index, child) in children.iter().enumerate() {
        render_form_row(
            child,
            nexa_codegen::design_system::FORM_ROW_HORIZONTAL_INSET,
            scope,
            depth + 1,
            out,
        );
        if options.show_dividers && index + 1 < children.len() {
            out.line_at(depth + 1, format_args!("NexaFormDividerPrimitive()"));
        }
    }
    out.line_at(depth, format_args!("}}"));
}

fn render_form_row(
    node: &Node,
    horizontal_inset: u8,
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    out.line_at(
        depth,
        format_args!(
            "NexaFormRowPrimitive(minHeight = {}f, horizontalInset = {}f) {{",
            nexa_codegen::design_system::ANDROID_FORM_ROW_MIN_HEIGHT,
            horizontal_inset,
        ),
    );
    render_node_in_form_row(node, scope.module, scope.features, depth + 1, out);
    out.line_at(depth, format_args!("}}"));
}

pub(crate) struct FormInsets {
    pub(crate) content_padding: Option<String>,
    pub(crate) margin: Option<String>,
}

pub(crate) fn render_form(
    show_dividers: bool,
    background: Option<nexa_ir::ColorExpression>,
    children: &[Node],
    insets: Option<FormInsets>,
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let primitive = nexa_ir::ui_semantics::component_contract(nexa_ir::NodeKind::Form)
        .kotlin_primitive
        .expect("Form primitive must come from its shared component contract");
    let background = background
        .as_ref()
        .map(crate::generator::engine::colors::expression_for_color)
        .unwrap_or_else(|| "null".to_owned());
    let mut form_arguments = format!("background = {background}");
    if let Some(insets) = insets {
        if let Some(content_padding) = insets.content_padding {
            form_arguments.push_str(&format!(", contentPadding = {content_padding}"));
        }
        if let Some(margin) = insets.margin {
            form_arguments.push_str(&format!(", modifier = {margin}"));
        }
    }
    out.line_at(
        depth,
        format_args!("{primitive}({form_arguments}) {{"),
    );
    for (index, child) in children.iter().enumerate() {
        if let Node::FormSection {
            title,
            footer,
            show_dividers: section_show_dividers,
            background: section_background,
            children,
        } = child
        {
            render_form_section(
                FormSectionRenderOptions {
                    title: title.as_ref(),
                    footer: footer.as_ref(),
                    show_dividers: section_show_dividers.unwrap_or(show_dividers),
                    background: section_background.clone(),
                },
                children,
                scope,
                depth + 1,
                out,
            );
        } else {
            render_form_row(
                child,
                nexa_codegen::design_system::FORM_ROW_HORIZONTAL_INSET,
                scope,
                depth + 1,
                out,
            );
            let next_is_section = children
                .get(index + 1)
                .is_some_and(|next| matches!(next, Node::FormSection { .. }));
            if show_dividers && index + 1 < children.len() && !next_is_section {
                out.line_at(depth + 1, format_args!("NexaFormDividerPrimitive()"));
            }
        }
        if index + 1 < children.len() {
            out.push('\n');
        }
    }
    out.line_at(depth, format_args!("}}"));
}

fn render_required_outer_width(style: &ViewStyle, depth: usize, out: &mut SourceWriter) {
    match style.width.as_ref() {
        Some(nexa_ir::DimensionExpression::Static(Dimension::Fixed(width))) => {
            // Keep an explicit child width from being squeezed in a row.
            out.push_str(&format!(
                "\n{}.requiredWidth({}.dp)",
                spaces(depth),
                number(*width)
            ));
        }
        Some(nexa_ir::DimensionExpression::Static(Dimension::ScreenWidthFraction(fraction))) => {
            out.push_str(&format!(
                "\n{}.requiredWidth((LocalNexaWindowMetrics.current.viewportWidthDp * {}f).dp)",
                spaces(depth),
                number(*fraction),
            ));
        }
        Some(nexa_ir::DimensionExpression::Dynamic(expr)) => {
            out.push_str(&format!(
                "\n{}.requiredWidth(({}).toFloat().dp)",
                spaces(depth),
                crate::generator::engine::expressions::expression(expr),
            ));
        }
        _ => {}
    }
}

fn render_required_outer_height(style: &ViewStyle, depth: usize, out: &mut SourceWriter) {
    match style.height.as_ref() {
        Some(nexa_ir::DimensionExpression::Static(Dimension::Fixed(height))) => {
            // Match SwiftUI's fixed frame when a parent offers less height: keep
            // the child's requested size and use its parent's overflow alignment.
            out.push_str(&format!(
                "\n{}.wrapContentHeight(LocalNexaLayoutOverflowAlignment.current, unbounded = true).requiredHeight({}.dp)",
                spaces(depth),
                number(*height)
            ));
        }
        Some(nexa_ir::DimensionExpression::Static(Dimension::ScreenHeightFraction(fraction))) => {
            out.push_str(&format!(
                "\n{}.wrapContentHeight(LocalNexaLayoutOverflowAlignment.current, unbounded = true).requiredHeight((LocalNexaWindowMetrics.current.viewportHeightDp * {}f).dp)",
                spaces(depth),
                number(*fraction),
            ));
        }
        Some(nexa_ir::DimensionExpression::Dynamic(expr)) => {
            out.push_str(&format!(
                "\n{}.wrapContentHeight(LocalNexaLayoutOverflowAlignment.current, unbounded = true).requiredHeight(({}).toFloat().dp)",
                spaces(depth),
                crate::generator::engine::expressions::expression(expr),
            ));
        }
        _ => {}
    }
}

fn kotlin_dimension_value(
    dimension: &nexa_ir::DimensionExpression,
    width_axis: bool,
    minimum: bool,
) -> Option<String> {
    match dimension {
        nexa_ir::DimensionExpression::Static(Dimension::Fixed(value)) => {
            Some(format!("{}.dp", number(*value)))
        }
        nexa_ir::DimensionExpression::Static(Dimension::Fill) => Some(if minimum {
            "0.dp".to_owned()
        } else {
            "androidx.compose.ui.unit.Dp.Infinity".to_owned()
        }),
        nexa_ir::DimensionExpression::Static(Dimension::ScreenWidthFraction(fraction))
            if width_axis =>
        {
            Some(format!(
                "(LocalNexaWindowMetrics.current.viewportWidthDp * {}f).dp",
                number(*fraction)
            ))
        }
        nexa_ir::DimensionExpression::Static(Dimension::ScreenHeightFraction(fraction))
            if !width_axis =>
        {
            Some(format!(
                "(LocalNexaWindowMetrics.current.viewportHeightDp * {}f).dp",
                number(*fraction)
            ))
        }
        nexa_ir::DimensionExpression::Static(
            Dimension::ParentFraction(_)
            | Dimension::ScreenWidthFraction(_)
            | Dimension::ScreenHeightFraction(_),
        ) => None,
        nexa_ir::DimensionExpression::Dynamic(expr) => Some(format!(
            "({}).toFloat().dp",
            crate::generator::engine::expressions::expression(expr)
        )),
    }
}

pub(crate) fn render_modifiers(style: &ViewStyle, depth: usize, out: &mut SourceWriter) {
    // The explicit clip effect masks final bounds. Corner styling below masks
    // the component's own fixed size before its parent crops overflow.
    if let Some(radius) = style.effects.clip_rounded {
        out.push_str(&format!(
            "\n{}.clip(RoundedCornerShape({}.dp))",
            spaces(depth),
            number(radius)
        ));
    }
    render_required_outer_width(style, depth, out);
    render_required_outer_height(style, depth, out);
    let effects = &style.effects;
    if let Some(opacity) = &style.opacity {
        match opacity {
            NumberExpression::Static(v) if *v < 1.0 => {
                out.push_str(&format!(
                    "\n{}.graphicsLayer(alpha = {}f, compositingStrategy = CompositingStrategy.Offscreen)",
                    spaces(depth),
                    number(*v)
                ));
            }
            NumberExpression::Static(_) => {}
            NumberExpression::Dynamic(expr) => {
                out.push_str(&format!(
                    "\n{}.graphicsLayer(alpha = ({}).toFloat().coerceIn(0f, 1f), compositingStrategy = CompositingStrategy.Offscreen)",
                    spaces(depth),
                    crate::generator::engine::expressions::expression(expr)
                ));
            }
        }
    }
    if super::graphics_layer::has_active_transform(effects) {
        super::graphics_layer::append_multiline(effects, depth, out);
    }
    if let Some(blur) = &effects.blur {
        match blur {
            NumberExpression::Static(v) if *v > 0.0 => {
                out.push_str(&format!(
                    "\n{}.blur({}.dp, edgeTreatment = androidx.compose.ui.draw.BlurredEdgeTreatment.Unbounded)",
                    spaces(depth),
                    number(*v)
                ));
            }
            NumberExpression::Static(_) => {}
            NumberExpression::Dynamic(expr) => {
                out.push_str(&format!(
                    "\n{}.blur(({}).toFloat().coerceAtLeast(0f).dp, edgeTreatment = androidx.compose.ui.draw.BlurredEdgeTreatment.Unbounded)",
                    spaces(depth),
                    crate::generator::engine::expressions::expression(expr)
                ));
            }
        }
    }
    if let Some(shadow) = &effects.shadow {
        let shape = if let Some(radius) = effects.clip_rounded {
            format!("RoundedCornerShape({}.dp)", number(radius))
        } else {
            kotlin_corner_shape(style)
        };
        out.push_str(&format!(
            "\n{}.dropShadow(shape = {}, shadow = Shadow(radius = {}.dp, color = {}, offset = DpOffset({}.dp, {}.dp)))",
            spaces(depth),
            shape,
            crate::generator::engine::expressions::property_number_expression(&shadow.radius),
            colors::expression_for_color(&shadow.color),
            crate::generator::engine::expressions::property_number_expression(&shadow.x),
            crate::generator::engine::expressions::property_number_expression(&shadow.y)
        ));
    }
    if style.corner_radius.is_some() || style.corner_radius_bottom.is_some() {
        out.push_str(&format!(
            "\n{}.clip({})",
            spaces(depth),
            kotlin_corner_shape(style)
        ));
    }
    if let Some(color) = style.background.as_ref() {
        out.push_str(&format!(
            "\n{}.background({})",
            spaces(depth),
            colors::expression_for_color(color)
        ));
    }
    if let (Some(color), Some(width)) = (style.border_color.as_ref(), style.border_width.as_ref()) {
        let shape = kotlin_corner_shape(style);
        let width_dp = match width {
            NumberExpression::Static(v) => format!("{}.dp", number(*v)),
            NumberExpression::Dynamic(_) => format!(
                "{}.dp",
                crate::generator::engine::expressions::property_number_expression(width)
            ),
        };
        out.push_str(&format!(
            "\n{}.border(width = {}, color = {}, shape = {})",
            spaces(depth),
            width_dp,
            colors::expression_for_color(color),
            shape
        ));
    }
    if let Some(glass) = &effects.glass {
        // Android represents glass with a solid Material 3 surface. Place it
        // outside padding and sizing so it covers the full layout, like SwiftUI.
        let shape = match glass.shape {
            nexa_ir::GlassShape::Circle => "CircleShape".to_owned(),
            nexa_ir::GlassShape::Capsule => "RoundedCornerShape(percent = 50)".to_owned(),
            nexa_ir::GlassShape::Rounded(radius) => {
                format!("RoundedCornerShape({}.dp)", number(radius))
            }
        };
        let tint = glass
            .tint
            .as_ref()
            .map(colors::expression_for_color)
            .map(|tint| format!("{tint}.copy(alpha = 1f)"))
            .or_else(|| style.background.as_ref().map(colors::expression_for_color))
            .unwrap_or_else(|| "MaterialTheme.colorScheme.surface".to_owned());
        out.push_str(&format!(
            "\n{}.let {{ val surfaceShape: Shape = {shape}; val surfaceColor = {tint}; it.clip(surfaceShape).background(surfaceColor, surfaceShape) }}",
            spaces(depth),
        ));
    }
    // Surface styling wraps the interpolated bounds in both directions.
    // Placing it inside animateContentSize makes collapse appear instantaneous.
    if let Some(animation) = style.animation {
        let spec = match animation {
            AnimationSpec::Spring { response, damping } => {
                let physics = nexa_codegen::animation::spring_physics(response, damping);
                format!(
                    "spring(dampingRatio = {damping}f, stiffness = {}f)",
                    physics.stiffness
                )
            }
            AnimationSpec::Tween {
                duration,
                delay,
                easing,
            } => {
                let duration_millis = (duration * 1000.0).round() as u32;
                let delay_millis = (delay * 1000.0).round() as u32;
                let delay_parameter = if delay_millis > 0 {
                    format!(", delayMillis = {delay_millis}")
                } else {
                    String::new()
                };
                format!(
                    "tween(durationMillis = {duration_millis}{delay_parameter}, easing = {})",
                    easing_name(easing)
                )
            }
            AnimationSpec::EaseIn => {
                "tween(durationMillis = 300, easing = FastOutLinearInEasing)".to_owned()
            }
            AnimationSpec::EaseOut => {
                "tween(durationMillis = 300, easing = LinearOutSlowInEasing)".to_owned()
            }
            AnimationSpec::EaseInOut => {
                "tween(durationMillis = 300, easing = FastOutSlowInEasing)".to_owned()
            }
            AnimationSpec::Linear => {
                "tween(durationMillis = 300, easing = LinearEasing)".to_owned()
            }
        };
        out.push_str(&format!(
            "\n{}.animateContentSize(animationSpec = {spec})",
            spaces(depth)
        ));
    }
    if let Some(width) = &style.width {
        match width {
            nexa_ir::DimensionExpression::Static(Dimension::Fixed(width)) => {
                out.push_str(&format!("\n{}.width({}.dp)", spaces(depth), number(*width)))
            }
            nexa_ir::DimensionExpression::Static(Dimension::ScreenWidthFraction(fraction)) => out
                .push_str(&format!(
                    "\n{}.width((LocalNexaWindowMetrics.current.viewportWidthDp * {}f).dp)",
                    spaces(depth),
                    number(*fraction)
                )),
            nexa_ir::DimensionExpression::Static(Dimension::Fill) => {
                out.push_str(&format!("\n{}.fillMaxWidth()", spaces(depth)))
            }
            nexa_ir::DimensionExpression::Static(
                Dimension::ParentFraction(_) | Dimension::ScreenHeightFraction(_),
            ) => {}
            nexa_ir::DimensionExpression::Dynamic(expr) => out.push_str(&format!(
                "\n{}.width(({}).toFloat().dp)",
                spaces(depth),
                crate::generator::engine::expressions::expression(expr)
            )),
        }
    }
    if let Some(height) = &style.height {
        match height {
            nexa_ir::DimensionExpression::Static(Dimension::Fixed(height)) => out.push_str(
                &format!("\n{}.height({}.dp)", spaces(depth), number(*height)),
            ),
            nexa_ir::DimensionExpression::Static(Dimension::ScreenHeightFraction(fraction)) => out
                .push_str(&format!(
                    "\n{}.height((LocalNexaWindowMetrics.current.viewportHeightDp * {}f).dp)",
                    spaces(depth),
                    number(*fraction)
                )),
            nexa_ir::DimensionExpression::Static(Dimension::Fill) => {
                out.push_str(&format!("\n{}.fillMaxHeight()", spaces(depth)))
            }
            nexa_ir::DimensionExpression::Static(
                Dimension::ParentFraction(_) | Dimension::ScreenWidthFraction(_),
            ) => {}
            nexa_ir::DimensionExpression::Dynamic(expr) => out.push_str(&format!(
                "\n{}.height(({}).toFloat().dp)",
                spaces(depth),
                crate::generator::engine::expressions::expression(expr)
            )),
        }
    }
    let mut width_bounds = Vec::with_capacity(2);
    if let Some(min_width) = &style.min_width
        && let Some(value) = kotlin_dimension_value(min_width, true, true)
    {
        width_bounds.push(format!("min = {value}"));
    }
    if let Some(max_width) = &style.max_width
        && let Some(value) = kotlin_dimension_value(max_width, true, false)
    {
        width_bounds.push(format!("max = {value}"));
    }
    if !width_bounds.is_empty() {
        out.push_str(&format!(
            "\n{}.widthIn({})",
            spaces(depth),
            width_bounds.join(", ")
        ));
    }
    let mut height_bounds = Vec::with_capacity(2);
    if let Some(min_height) = &style.min_height
        && let Some(value) = kotlin_dimension_value(min_height, false, true)
    {
        height_bounds.push(format!("min = {value}"));
    }
    if let Some(max_height) = &style.max_height
        && let Some(value) = kotlin_dimension_value(max_height, false, false)
    {
        height_bounds.push(format!("max = {value}"));
    }
    if !height_bounds.is_empty() {
        out.push_str(&format!(
            "\n{}.heightIn({})",
            spaces(depth),
            height_bounds.join(", ")
        ));
    }
    let parent_relative = [
        ("width", style.width.as_ref()),
        ("height", style.height.as_ref()),
        ("minWidth", style.min_width.as_ref()),
        ("maxWidth", style.max_width.as_ref()),
        ("minHeight", style.min_height.as_ref()),
        ("maxHeight", style.max_height.as_ref()),
    ];
    if parent_relative.iter().any(|(_, value)| {
        matches!(
            value.and_then(nexa_ir::DimensionExpression::as_static),
            Some(Dimension::ParentFraction(_))
        )
    }) {
        let expression = parent_relative
            .iter()
            .filter_map(|(name, value)| {
                match value.and_then(nexa_ir::DimensionExpression::as_static) {
                    Some(Dimension::ParentFraction(fraction)) => {
                        Some(format!("{} = {}f", name, number(*fraction)))
                    }
                    _ => None,
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "\n{}.nexaParentRelativeDimension({expression})",
            spaces(depth)
        ));
    }
    if let Some(z_index) = &effects.z_index {
        let z_str = match z_index {
            nexa_ir::IntExpression::Static(v) => format!("{v}f"),
            nexa_ir::IntExpression::Dynamic(expr) => format!(
                "({}).toFloat()",
                crate::generator::engine::expressions::expression(expr)
            ),
        };
        out.push_str(&format!("\n{}.zIndex({z_str})", spaces(depth)));
    }
}

fn kotlin_corner_shape(style: &ViewStyle) -> String {
    let corner_dp = |value: &NumberExpression| match value {
        NumberExpression::Static(v) => format!("{}.dp", number(*v)),
        NumberExpression::Dynamic(_) => format!(
            "{}.dp",
            crate::generator::engine::expressions::property_number_expression(value)
        ),
    };
    let top = style
        .corner_radius
        .as_ref()
        .map(corner_dp)
        .unwrap_or_else(|| "0.dp".to_owned());
    if let Some(bottom) = &style.corner_radius_bottom {
        let bottom = corner_dp(bottom);
        return format!(
            "RoundedCornerShape(topStart = {top}, topEnd = {top}, bottomEnd = {bottom}, bottomStart = {bottom})",
        );
    }
    format!("RoundedCornerShape({top})")
}

fn easing_name(easing: AnimationEasing) -> String {
    match easing {
        AnimationEasing::Linear => "LinearEasing".to_owned(),
        AnimationEasing::EaseIn => "FastOutLinearInEasing".to_owned(),
        AnimationEasing::EaseOut => "LinearOutSlowInEasing".to_owned(),
        AnimationEasing::EaseInOut => "FastOutSlowInEasing".to_owned(),
        AnimationEasing::CubicBezier { x1, y1, x2, y2 } => {
            format!("androidx.compose.animation.core.CubicBezierEasing({x1}f, {y1}f, {x2}f, {y2}f)")
        }
    }
}

#[cfg(test)]
mod tests {
    use nexa_codegen::SourceWriter;
    use nexa_ir::{
        Alignment, Color, ColorExpression, ColorValue, Dimension, Expr, GlassShape, IconSpec,
        KeyboardType, LayoutKind, Module, Node, SystemIcon, TextStyle, ToolbarPlacement, ViewGlass,
        ViewStyle,
    };

    use crate::generator::features::Features;

    use super::{
        FormSectionRenderOptions, RenderScope, render_form_section, render_layout, render_modifiers,
    };

    #[test]
    fn blur_wraps_rounded_background_without_clamping_its_edges() {
        let style = ViewStyle {
            background: Some(ColorExpression::Static(ColorValue::Static(Color {
                red: 232,
                green: 240,
                blue: 255,
                alpha: 255,
            }))),
            corner_radius: Some(8.0.into()),
            effects: nexa_ir::ViewEffects {
                blur: Some(2.0.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut output = SourceWriter::new();
        render_modifiers(&style, 0, &mut output);
        let generated = output.finish();
        let blur = generated.find(".blur(2.dp, edgeTreatment = androidx.compose.ui.draw.BlurredEdgeTreatment.Unbounded)").expect("soften edges beyond the surface");
        let clip = generated
            .find(".clip(RoundedCornerShape(8.dp))")
            .expect("rounded surface");
        let background = generated.find(".background(").expect("surface fill");
        assert!(blur < clip && clip < background);
    }

    #[test]
    fn screen_fraction_dimensions_use_the_window_viewport() {
        let style = ViewStyle {
            width: Some(Dimension::ScreenWidthFraction(0.9).into()),
            height: Some(Dimension::ScreenHeightFraction(0.12).into()),
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        assert!(
            generated.contains("LocalNexaWindowMetrics.current.viewportWidthDp"),
            "{generated}"
        );
        assert!(
            generated.contains("LocalNexaWindowMetrics.current.viewportHeightDp"),
            "{generated}"
        );
        assert!(generated.contains("* 0.9f"), "{generated}");
        assert!(
            !generated.contains("LocalConfiguration.current.screen"),
            "{generated}"
        );
    }

    #[test]
    fn marquee_frame_drawing_does_not_publish_animation_restarts() {
        let source = include_str!("marquee.kt");
        let source_modifier = source
            .split_once("val sourceModifier =")
            .expect("find the single cached marquee source layer")
            .1
            .split_once("val rtl =")
            .expect("find the end of the source modifier")
            .0;

        assert!(source_modifier.contains("Modifier.graphicsLayer()"));
        assert!(!source_modifier.contains("drawWithContent"));
        assert!(!source_modifier.contains("updates.value"));
        assert!(!source.contains("contentInvalidated"));
        assert!(!source.contains("contentRevision"));
        assert!(source.contains("revision: List<String>"));
    }

    #[test]
    fn content_size_animation_keeps_surface_outside_and_constraints_inside() {
        let style = ViewStyle {
            animation: Some(nexa_ir::AnimationSpec::EaseInOut),
            width: Some(Dimension::Fixed(200.0).into()),
            min_height: Some(Dimension::Fixed(48.0).into()),
            background: Some(ColorExpression::Static(ColorValue::Static(Color {
                red: 232,
                green: 240,
                blue: 255,
                alpha: 255,
            }))),
            corner_radius: Some(8.0.into()),
            border_color: Some(ColorExpression::Static(ColorValue::Static(Color {
                red: 0,
                green: 0,
                blue: 0,
                alpha: 255,
            }))),
            border_width: Some(1.0.into()),
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        let animation = generated
            .find(".animateContentSize(")
            .expect("emit the content-size animation");
        for surface in [
            ".background(",
            ".clip(RoundedCornerShape(8.dp))",
            ".border(",
        ] {
            let surface = generated.find(surface).expect("emit the animated surface");
            assert!(
                surface < animation,
                "surface must follow the interpolated bounds on collapse"
            );
        }
        for sizing_modifier in [".width(200.dp)", ".heightIn(min = 48.dp)"] {
            let sizing = generated
                .find(sizing_modifier)
                .unwrap_or_else(|| panic!("emit {sizing_modifier}"));
            assert!(animation < sizing, "animation must wrap {sizing_modifier}");
        }
    }

    #[test]
    fn explicit_width_keeps_fixed_outer_bounds() {
        let style = ViewStyle {
            width: Some(Dimension::Fixed(320.0).into()),
            background: Some(ColorExpression::Static(ColorValue::Static(Color {
                red: 242,
                green: 242,
                blue: 247,
                alpha: 255,
            }))),
            corner_radius: Some(12.0.into()),
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        let required_width = generated
            .find(".requiredWidth(320.dp)")
            .expect("preserve fixed width");
        let clip = generated
            .find(".clip(RoundedCornerShape(12.dp))")
            .expect("retain rounded clipping");
        let background = generated
            .find(".background(Color(0xFFF2F2F7))")
            .expect("retain the rounded panel background");
        let width = generated
            .find(".width(320.dp)")
            .expect("retain the requested inner frame width");
        assert!(required_width < clip && clip < background && background < width);
    }

    #[test]
    fn explicit_height_preserves_top_aligned_overflow_before_parent_clipping() {
        let style = ViewStyle {
            height: Some(Dimension::Fixed(84.0).into()),
            background: Some(ColorExpression::Static(ColorValue::Static(Color {
                red: 225,
                green: 29,
                blue: 72,
                alpha: 255,
            }))),
            corner_radius: Some(4.0.into()),
            effects: nexa_ir::ViewEffects {
                rotation: Some(28.0.into()),
                ..nexa_ir::ViewEffects::default()
            },
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        let required_height = generated
            .find(".wrapContentHeight(LocalNexaLayoutOverflowAlignment.current, unbounded = true).requiredHeight(84.dp)")
            .expect("preserve the fixed child height with the parent overflow alignment");
        let rotation = generated
            .find("rotationZ = 28")
            .expect("keep child transforms");
        let clip = generated
            .find(".clip(RoundedCornerShape(4.dp))")
            .expect("keep child clipping");
        let height = generated
            .find(".height(84.dp)")
            .expect("retain the requested inner frame height");
        assert!(required_height < rotation && rotation < clip && clip < height);
    }

    #[test]
    fn rounded_clip_effect_wraps_fixed_size_and_transformed_content() {
        let style = ViewStyle {
            width: Some(Dimension::Fixed(180.0).into()),
            height: Some(Dimension::Fixed(64.0).into()),
            effects: nexa_ir::ViewEffects {
                clip_rounded: Some(14.0),
                rotation: Some(28.0.into()),
                ..nexa_ir::ViewEffects::default()
            },
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        let clip = generated
            .find(".clip(RoundedCornerShape(14.dp))")
            .expect("emit the effect clip");
        let required_width = generated
            .find(".requiredWidth(180.dp)")
            .expect("preserve the fixed width");
        let rotation = generated
            .find("rotationZ = 28f")
            .expect("preserve the child transform");
        let width = generated
            .find(".width(180.dp)")
            .expect("retain the fixed width modifier");
        assert!(clip < required_width && clip < rotation && clip < width);
    }

    #[test]
    fn screen_height_fraction_preserves_fixed_height_under_parent_constraints() {
        let style = ViewStyle {
            height: Some(Dimension::ScreenHeightFraction(0.5).into()),
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        assert!(generated.contains(
            ".wrapContentHeight(LocalNexaLayoutOverflowAlignment.current, unbounded = true).requiredHeight((LocalNexaWindowMetrics.current.viewportHeightDp * 0.5f).dp)"
        ));
        assert!(
            generated
                .contains(".height((LocalNexaWindowMetrics.current.viewportHeightDp * 0.5f).dp)")
        );
    }

    #[test]
    fn dev_runtime_preserves_fixed_height_with_the_same_top_alignment() {
        let renderer = include_str!("../../../../../runtime/android/NexaDevRenderer.kt");
        let layout = renderer
            .split("private fun nexaDevApplyViewStyleModifier(")
            .nth(1)
            .and_then(|source| source.split("\n@Composable\n").next())
            .expect("find DevRuntime view style modifier helper");
        assert!(
            renderer
                .contains("nexaDevApplyViewStyleModifier(modifier, style, store, locals, scope)")
        );

        assert!(layout.contains(
            ".wrapContentHeight(LocalNexaLayoutOverflowAlignment.current, unbounded = true)"
        ));
        assert!(layout.contains(".requiredHeight(it)"));
        assert!(layout.contains("modifier = modifier.height(it)"));

        let clip = layout
            .find("if (!effects.isNull(\"clip_rounded\")) {")
            .expect("apply rounded effect clipping in the layout path");
        let animation = layout
            .find("if (!style.isNull(\"animation\"))")
            .expect("find layout animation application");
        let transform = layout
            .find("modifier = modifier.graphicsLayer(")
            .expect("find layout transform application");
        assert!(clip < animation && clip < transform);
    }

    #[test]
    fn spring_content_animation_uses_shared_physics() {
        let style = ViewStyle {
            animation: Some(nexa_ir::AnimationSpec::Spring {
                response: 0.35,
                damping: 0.8,
            }),
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        assert!(output
            .finish()
            .contains(".animateContentSize(animationSpec = spring(dampingRatio = 0.8f, stiffness = 816.32654f))"));
    }

    #[test]
    fn vertical_scale_overrides_only_the_vertical_graphics_layer_axis() {
        let style = ViewStyle {
            effects: nexa_ir::ViewEffects {
                scale: Some(0.8.into()),
                scale_y: Some(0.4.into()),
                ..nexa_ir::ViewEffects::default()
            },
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        assert!(output.finish().contains(
            ".graphicsLayer {\n    scaleX = 0.8f\n    scaleY = 0.4f\n    alpha = 1f\n    translationY = 0f\n    rotationZ = 0.0f\n}"
        ));
    }

    #[test]
    fn animated_vertical_scale_reads_float_state_in_the_graphics_layer() {
        let style = ViewStyle {
            effects: nexa_ir::ViewEffects {
                scale_y: Some(nexa_ir::NumberExpression::Dynamic(Box::new(
                    nexa_ir::Expr::AnimatedState(
                        "squash".to_owned(),
                        nexa_ir::Type::Numeric(nexa_ir::NumericType::Float64),
                    ),
                ))),
                ..nexa_ir::ViewEffects::default()
            },
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        assert!(generated.contains(
            ".graphicsLayer {\n    scaleX = 1.0f\n    scaleY = (nexa_squashAnimated.value.toDouble()).toFloat()\n    alpha = 1f\n    translationY = 0f\n    rotationZ = 0.0f\n}"
        ), "{generated}");
    }

    #[test]
    fn glass_maps_to_a_borderless_material_surface_on_android() {
        let style = ViewStyle {
            width: Some(Dimension::Fixed(220.0).into()),
            height: Some(Dimension::Fixed(48.0).into()),
            effects: nexa_ir::ViewEffects {
                glass: Some(ViewGlass {
                    tint: Some(ColorExpression::Static(ColorValue::Static(Color {
                        red: 221,
                        green: 235,
                        blue: 255,
                        alpha: 255,
                    }))),
                    shape: GlassShape::Capsule,
                }),
                ..nexa_ir::ViewEffects::default()
            },
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        assert!(generated.contains("val surfaceShape: Shape = RoundedCornerShape(percent = 50)"));
        assert!(generated.contains("Color(0xFFDDEBFF).copy(alpha = 1f)"));
        assert!(generated.contains("it.clip(surfaceShape).background(surfaceColor, surfaceShape)"));
        let glass = generated
            .find("val surfaceShape")
            .expect("emit glass surface");
        let width = generated.find(".width(220.dp)").expect("emit row width");
        let height = generated.find(".height(48.dp)").expect("emit row height");
        assert!(glass < width && width < height);
        assert!(!generated.contains(".shadow("));
        assert!(!generated.contains(".border("));
        assert!(!generated.contains("copy(alpha = 0.05f)"));
        assert!(!generated.contains("Color.White.copy"));
    }

    #[test]
    fn untinted_glass_preserves_an_explicit_android_background() {
        let style = ViewStyle {
            background: Some(ColorExpression::Static(ColorValue::Static(Color {
                red: 242,
                green: 242,
                blue: 247,
                alpha: 255,
            }))),
            effects: nexa_ir::ViewEffects {
                glass: Some(ViewGlass {
                    tint: None,
                    shape: GlassShape::Rounded(8.0),
                }),
                ..nexa_ir::ViewEffects::default()
            },
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        let generated = output.finish();
        assert!(generated.contains("val surfaceColor = Color(0xFFF2F2F7)"));
        assert!(generated.contains("it.clip(surfaceShape).background(surfaceColor, surfaceShape)"));
    }

    #[test]
    fn width_bounded_columns_preserve_intrinsic_child_width() {
        let module = Module {
            app_name: "ColumnTextBounds".to_owned(),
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
        };
        let features = Features::default();
        let scope = RenderScope {
            module: &module,
            features: &features,
        };
        let children = [Node::Text {
            value: Expr::String("Wrapped text stays centered".to_owned()),
            style: TextStyle::default(),
        }];
        let style = ViewStyle {
            min_width: Some(Dimension::Fixed(210.0).into()),
            max_width: Some(Dimension::Fixed(260.0).into()),
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_layout(
            LayoutKind::Column,
            0.0,
            &style,
            &children,
            &scope,
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains("horizontalAlignment = Alignment.CenterHorizontally"));
        assert!(!generated.contains("fillTextWidth"));
    }

    #[test]
    fn opacity_uses_an_offscreen_group_for_consistent_compositing() {
        let style = ViewStyle {
            opacity: Some(0.45.into()),
            ..ViewStyle::default()
        };
        let mut output = SourceWriter::new();

        render_modifiers(&style, 0, &mut output);

        assert!(output.finish().contains(
            ".graphicsLayer(alpha = 0.45f, compositingStrategy = CompositingStrategy.Offscreen)"
        ));
    }

    #[test]
    fn row_text_input_takes_remaining_width_instead_of_clipping_trailing_controls() {
        let module = Module {
            app_name: "RowInputParity".to_owned(),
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
        };
        let features = Features::default();
        let scope = RenderScope {
            module: &module,
            features: &features,
        };
        let input = Node::TextInput {
            state: "newComment".to_owned(),
            placeholder: "Add comment...".to_owned(),
            comment: None,
            keyboard: KeyboardType::Text,
            secure: false,
            multiline: false,
            autofill: None,
            return_key: None,
            autocorrect: None,
            capitalization: None,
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
            max_lines: None,
            searchable: false,
            actions: Vec::new(),
            on_focus: None,
            on_change: None,
        };
        let children = [
            input,
            Node::Text {
                value: Expr::String("Trailing action".to_owned()),
                style: TextStyle::default(),
            },
        ];
        let mut output = SourceWriter::new();

        render_layout(
            LayoutKind::Row,
            0.0,
            &ViewStyle::default(),
            &children,
            &scope,
            0,
            &mut output,
        );

        assert!(output.contains("NexaTextInputPrimitive("));
        assert!(output.contains("searchable = false"));
        assert!(output.contains("modifier = Modifier.weight(1f)"));
        assert!(output.contains("NexaTextPrimitive(text = \"Trailing action\""));
    }

    #[test]
    fn rows_preserve_fixed_children_and_weight_fill_width_children() {
        let module = Module {
            app_name: "RowFixedChildren".to_owned(),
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
        };
        let features = Features::default();
        let scope = RenderScope {
            module: &module,
            features: &features,
        };
        let children = (0..3)
            .map(|_| Node::Layout {
                kind: LayoutKind::Column,
                gap: nexa_ir::NumberExpression::Static(0.0),
                style: ViewStyle {
                    width: Some(Dimension::Fixed(96.0).into()),
                    ..ViewStyle::default()
                },
                children: Vec::new(),
            })
            .collect::<Vec<_>>();
        let mut output = SourceWriter::new();

        render_layout(
            LayoutKind::Row,
            8.0,
            &ViewStyle {
                width: Some(Dimension::Fixed(320.0).into()),
                height: Some(Dimension::Fixed(60.0).into()),
                alignment: Some(Alignment::Start),
                ..ViewStyle::default()
            },
            &children,
            &scope,
            0,
            &mut output,
        );

        assert!(output.contains("preserveChildWidths = true"));
        assert!(output.contains("verticalAlignment = Alignment.Top"));

        let flexible_children = [
            Node::Layout {
                kind: LayoutKind::Column,
                gap: nexa_ir::NumberExpression::Static(0.0),
                style: ViewStyle {
                    height: Some(Dimension::Fixed(117.0).into()),
                    width: Some(Dimension::Fill.into()),
                    ..ViewStyle::default()
                },
                children: Vec::new(),
            },
            Node::Layout {
                kind: LayoutKind::Stack,
                gap: nexa_ir::NumberExpression::Static(0.0),
                style: ViewStyle {
                    width: Some(Dimension::Fixed(117.0).into()),
                    height: Some(Dimension::Fixed(117.0).into()),
                    ..ViewStyle::default()
                },
                children: Vec::new(),
            },
        ];
        let mut flexible_output = SourceWriter::new();

        render_layout(
            LayoutKind::Row,
            5.85,
            &ViewStyle {
                width: Some(Dimension::Fill.into()),
                ..ViewStyle::default()
            },
            &flexible_children,
            &scope,
            0,
            &mut flexible_output,
        );

        let flexible_source = flexible_output.finish();
        assert!(flexible_source.contains("modifier = Modifier.weight(1f)"));
        assert!(flexible_source.contains(".fillMaxWidth()"));
        assert!(!flexible_source.contains("preserveChildWidths = true"));
    }

    #[test]
    fn column_toolbars_share_a_leading_and_trailing_action_row() {
        let module = Module {
            app_name: "ToolbarParity".to_owned(),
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
        };
        let features = Features::default();
        let scope = RenderScope {
            module: &module,
            features: &features,
        };
        let children = vec![
            Node::Toolbar {
                placement: ToolbarPlacement::Leading,
                children: vec![Node::Text {
                    value: Expr::String("Priority".to_owned()),
                    style: TextStyle::default(),
                }],
            },
            Node::Toolbar {
                placement: ToolbarPlacement::Trailing,
                children: vec![Node::Text {
                    value: Expr::String("Save".to_owned()),
                    style: TextStyle::default(),
                }],
            },
            Node::Text {
                value: Expr::String("Task name".to_owned()),
                style: TextStyle::default(),
            },
        ];
        let mut output = SourceWriter::new();

        render_layout(
            LayoutKind::Column,
            0.0,
            &ViewStyle::default(),
            &children,
            &scope,
            0,
            &mut output,
        );

        assert!(output.contains("NexaColumnPrimitive("));
        assert!(output.contains(
            "Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {"
        ));
        assert!(output.contains("Row(horizontalArrangement = Arrangement.spacedBy(8.dp)"));
        assert!(
            output.contains("NexaTextPrimitive(text = \"Priority\"")
                && output.contains("NexaTextPrimitive(text = \"Save\"")
        );
        assert!(output.contains("NexaTextPrimitive(text = \"Task name\""));
        assert_eq!(
            output
                .as_str()
                .matches("Row(modifier = Modifier.fillMaxWidth()")
                .count(),
            1
        );
    }

    #[test]
    fn form_section_insets_rows_and_divides_adjacent_controls() {
        let module = Module {
            app_name: "FormParity".to_owned(),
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
        };
        let features = Features::default();
        let scope = RenderScope {
            module: &module,
            features: &features,
        };
        let children = [
            Node::Button {
                label: Expr::String("Send Feedback".to_owned()),
                icon: None,
                loading: None,
                disabled: None,
                style: Some(nexa_ir::ButtonStyle::Plain),
                size: None,
                shape: None,
                tint: None,
                glass: false,
                accessibility_label: None,
                actions: Vec::new(),
            },
            Node::Text {
                value: Expr::String("First setting".to_owned()),
                style: TextStyle::default(),
            },
            Node::Text {
                value: Expr::String("Second setting".to_owned()),
                style: TextStyle::default(),
            },
            Node::Picker {
                items: Expr::Array(vec![Expr::String("10 minutes before".to_owned())]),
                state: "reminderChoice".to_owned(),
                icon: Some(Expr::Icon(Box::new(IconSpec::system(SystemIcon::Shared(
                    "notifications".to_owned(),
                ))))),
                item_icons: None,
                label: Some(Expr::String("Automatic\nReminders".to_owned())),
                tint: None,
            },
        ];
        let mut output = SourceWriter::new();
        let footer = Expr::String("ToDoList v1.0.0 (1)".to_owned());

        render_form_section(
            FormSectionRenderOptions {
                title: None,
                footer: Some(&footer),
                show_dividers: true,
                background: None,
            },
            &children,
            &scope,
            0,
            &mut output,
        );

        assert!(output.contains("NexaFormSectionPrimitive("));
        assert!(output.contains("title = null,"));
        assert!(output.contains("footer = \"ToDoList v1.0.0 (1)\","));
        assert!(output.contains("NexaFormRowPrimitive(minHeight = 50f, horizontalInset = 16f) {"));
        assert!(output.contains("fullWidth = false,"));
        assert!(!output.contains("leadingContent ="));
        assert_eq!(
            output
                .as_str()
                .matches("NexaFormDividerPrimitive()")
                .count(),
            children.len() - 1
        );
        assert_eq!(
            output
                .as_str()
                .matches("NexaFormRowPrimitive(minHeight = 50f")
                .count(),
            children.len()
        );
        assert!(!output.contains("heightIn(min = 44.dp)"));
        assert!(!output.contains("heightIn(min = 58.dp)"));
    }
}
