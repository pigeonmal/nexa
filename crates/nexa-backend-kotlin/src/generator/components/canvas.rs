use std::collections::{BTreeMap, BTreeSet};

use nexa_codegen::SourceWriter;
use nexa_ir::{
    BoolExpression, CanvasDraw, CanvasPathCommand, ColorExpression, NumberExpression, ViewStyle,
};

use crate::generator::components::layout;

pub(crate) fn render(
    style: &ViewStyle,
    coordinate_width: Option<&NumberExpression>,
    coordinate_height: Option<&NumberExpression>,
    draws: &[CanvasDraw],
    known_drawables: &BTreeSet<String>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let paths = draws
        .iter()
        .map(|draw| render_cached_path(draw, depth, out))
        .collect::<Vec<_>>();
    let id = out.next_id();
    let mut bitmaps = BTreeMap::new();
    preload_canvas_bitmaps(draws, known_drawables, &mut bitmaps, depth, out);
    let mut color_expressions = BTreeSet::new();
    collect_canvas_colors(draws, &[], &mut color_expressions);
    let mut colors = BTreeMap::new();
    for expression in color_expressions {
        let color_id = out.next_id();
        let name = format!("nexaCanvasColor{color_id}");
        out.line_at(depth, format_args!("val {name} = {expression}"));
        colors.insert(expression, name);
    }
    let fallback_color = format!("nexaCanvasFallbackColor{id}");
    out.line_at(
        depth,
        format_args!("val {fallback_color} = nexaColorFromHex(\"\")"),
    );
    let has_text = draws_contain_text(draws);
    let text_measurer = has_text.then(|| {
        let name = format!("nexaCanvasTextMeasurer{id}");
        out.line_at(depth, format_args!("val {name} = rememberTextMeasurer()"));
        name
    });
    let density = format!("nexaCanvasDensity{id}");
    out.line_at(
        depth,
        format_args!("val {density} = androidx.compose.ui.platform.LocalDensity.current.density"),
    );
    out.line_at(depth, format_args!("androidx.compose.foundation.Canvas("));
    out.push_str(&format!("{}modifier = Modifier", "    ".repeat(depth + 1)));
    layout::render_modifiers(style, depth + 2, out);
    out.push_str(",\n");
    out.line_at(depth, format_args!(") {{"));
    let total_scale_x = format!("nexaCanvasScaleX{id}");
    let total_scale_y = format!("nexaCanvasScaleY{id}");
    if let (Some(width), Some(height)) = (coordinate_width, coordinate_height) {
        out.line_at(
            depth + 1,
            format_args!(
                "val {total_scale_x} = size.width / (({}).toFloat()).coerceAtLeast(0.000001f)",
                number(width),
            ),
        );
        out.line_at(
            depth + 1,
            format_args!(
                "val {total_scale_y} = size.height / (({}).toFloat()).coerceAtLeast(0.000001f)",
                number(height),
            ),
        );
        out.line_at(depth + 1, format_args!("withTransform({{"));
        out.line_at(
            depth + 2,
            format_args!(
                "scale({total_scale_x}, {total_scale_y}, androidx.compose.ui.geometry.Offset.Zero)"
            ),
        );
    } else {
        if has_text {
            out.line_at(depth + 1, format_args!("val {total_scale_x} = {density}"));
            out.line_at(depth + 1, format_args!("val {total_scale_y} = {density}"));
        }
        out.line_at(depth + 1, format_args!("withTransform({{"));
        out.line_at(
            depth + 2,
            format_args!("scale({density}, {density}, androidx.compose.ui.geometry.Offset.Zero)"),
        );
    }
    out.line_at(depth + 1, format_args!("}}) {{"));
    let text_ctx = text_measurer
        .as_deref()
        .map(|measurer| (measurer, total_scale_x.as_str(), total_scale_y.as_str()));
    let draw_context = DrawContext {
        bitmaps: &bitmaps,
        colors: &colors,
        fallback_color: &fallback_color,
        text_ctx,
    };
    for (draw, path) in draws.iter().zip(paths) {
        render_draw(draw, path.as_deref(), draw_context, depth + 2, out);
    }
    out.line_at(depth + 1, format_args!("}}"));
    out.line_at(depth, format_args!("}}"));
}

fn collect_canvas_colors(
    draws: &[CanvasDraw],
    bound_names: &[String],
    colors: &mut BTreeSet<String>,
) {
    fn add(color: &ColorExpression, bound_names: &[String], colors: &mut BTreeSet<String>) {
        let expression = crate::generator::colors::expression_for_color(color);
        if !bound_names.iter().any(|name| expression.contains(name)) {
            colors.insert(expression);
        }
    }

    for draw in draws {
        match draw {
            CanvasDraw::Circle { fill, stroke, .. }
            | CanvasDraw::Rectangle { fill, stroke, .. }
            | CanvasDraw::Path { fill, stroke, .. } => {
                add(fill, bound_names, colors);
                if let Some(stroke) = stroke {
                    add(stroke, bound_names, colors);
                }
            }
            CanvasDraw::Line { color, .. } | CanvasDraw::Text { color, .. } => {
                add(color, bound_names, colors)
            }
            CanvasDraw::Conditional {
                then_draws,
                else_draws,
                ..
            } => {
                collect_canvas_colors(then_draws, bound_names, colors);
                collect_canvas_colors(else_draws, bound_names, colors);
            }
            CanvasDraw::ForEach {
                item, index, draws, ..
            } => {
                let mut nested_bound_names = bound_names.to_vec();
                nested_bound_names.push(nexa_codegen::names::state_name(item));
                nested_bound_names.push(nexa_codegen::names::state_name(index));
                collect_canvas_colors(draws, &nested_bound_names, colors);
            }
            CanvasDraw::Image { .. } => {}
        }
    }
}

fn canvas_color(
    color: &ColorExpression,
    colors: &BTreeMap<String, String>,
    fallback_color: &str,
) -> String {
    let expression = crate::generator::colors::expression_for_color(color);
    if let Some(name) = colors.get(&expression) {
        return name.clone();
    }
    if let Some(hex) = expression
        .strip_prefix("nexaColorFromHex(")
        .and_then(|value| value.strip_suffix(')'))
    {
        format!("nexaCanvasColorFromHex({hex}, {fallback_color})")
    } else {
        expression
    }
}

fn draws_contain_text(draws: &[CanvasDraw]) -> bool {
    draws.iter().any(|draw| match draw {
        CanvasDraw::Text { .. } => true,
        CanvasDraw::Conditional {
            then_draws,
            else_draws,
            ..
        } => draws_contain_text(then_draws) || draws_contain_text(else_draws),
        CanvasDraw::ForEach { draws, .. } => draws_contain_text(draws),
        _ => false,
    })
}

fn preload_canvas_bitmaps(
    draws: &[CanvasDraw],
    known_drawables: &BTreeSet<String>,
    bitmaps: &mut BTreeMap<String, String>,
    depth: usize,
    out: &mut SourceWriter,
) {
    for draw in draws {
        match draw {
            CanvasDraw::Image { asset, .. } => {
                if !bitmaps.contains_key(asset) {
                    let id = out.next_id();
                    let var_name = format!("nexaCanvasBitmap{id}");
                    let res_expr = super::assets::drawable_id(asset, known_drawables);
                    out.line_at(
                        depth,
                        format_args!("val {var_name} = nexaCanvasBitmap({res_expr})"),
                    );
                    bitmaps.insert(asset.clone(), var_name);
                }
            }
            CanvasDraw::Conditional {
                then_draws,
                else_draws,
                ..
            } => {
                preload_canvas_bitmaps(then_draws, known_drawables, bitmaps, depth, out);
                preload_canvas_bitmaps(else_draws, known_drawables, bitmaps, depth, out);
            }
            CanvasDraw::ForEach { draws, .. } => {
                preload_canvas_bitmaps(draws, known_drawables, bitmaps, depth, out);
            }
            _ => {}
        }
    }
}

fn render_cached_path(draw: &CanvasDraw, depth: usize, out: &mut SourceWriter) -> Option<String> {
    let CanvasDraw::Path { commands, .. } = draw else {
        return None;
    };
    let id = out.next_id();
    let name = format!("nexaCanvasPath{id}");
    let keys = path_numbers(commands)
        .into_iter()
        .map(number)
        .collect::<Vec<_>>();
    out.line_at(
        depth,
        format_args!(
            "val {name} = androidx.compose.runtime.remember({}) {{",
            keys.join(", ")
        ),
    );
    out.line_at(
        depth + 1,
        format_args!("androidx.compose.ui.graphics.Path().apply {{"),
    );
    for command in commands {
        render_path_command(command, depth + 2, out);
    }
    out.line_at(depth + 1, format_args!("}}"));
    out.line_at(depth, format_args!("}}"));
    Some(name)
}

fn path_numbers(commands: &[CanvasPathCommand]) -> Vec<&NumberExpression> {
    let mut values = Vec::new();
    for command in commands {
        match command {
            CanvasPathCommand::MoveTo { x, y } | CanvasPathCommand::LineTo { x, y } => {
                values.extend([x, y]);
            }
            CanvasPathCommand::QuadraticTo {
                control_x,
                control_y,
                x,
                y,
            } => values.extend([control_x, control_y, x, y]),
            CanvasPathCommand::CubicTo {
                control1_x,
                control1_y,
                control2_x,
                control2_y,
                x,
                y,
            } => values.extend([control1_x, control1_y, control2_x, control2_y, x, y]),
            CanvasPathCommand::Close => {}
        }
    }
    values
}

fn render_path_command(command: &CanvasPathCommand, depth: usize, out: &mut SourceWriter) {
    match command {
        CanvasPathCommand::MoveTo { x, y } => out.line_at(
            depth,
            format_args!("moveTo(x = ({}).toFloat(), y = ({}).toFloat())", number(x), number(y)),
        ),
        CanvasPathCommand::LineTo { x, y } => out.line_at(
            depth,
            format_args!("lineTo(x = ({}).toFloat(), y = ({}).toFloat())", number(x), number(y)),
        ),
        CanvasPathCommand::QuadraticTo {
            control_x,
            control_y,
            x,
            y,
        } => out.line_at(
            depth,
            format_args!(
                "quadraticTo(x1 = ({}).toFloat(), y1 = ({}).toFloat(), x2 = ({}).toFloat(), y2 = ({}).toFloat())",
                number(control_x), number(control_y), number(x), number(y),
            ),
        ),
        CanvasPathCommand::CubicTo {
            control1_x,
            control1_y,
            control2_x,
            control2_y,
            x,
            y,
        } => out.line_at(
            depth,
            format_args!(
                "cubicTo(x1 = ({}).toFloat(), y1 = ({}).toFloat(), x2 = ({}).toFloat(), y2 = ({}).toFloat(), x3 = ({}).toFloat(), y3 = ({}).toFloat())",
                number(control1_x), number(control1_y), number(control2_x), number(control2_y), number(x), number(y),
            ),
        ),
        CanvasPathCommand::Close => out.line_at(depth, format_args!("close()")),
    }
}

#[derive(Clone, Copy)]
struct DrawContext<'a> {
    bitmaps: &'a BTreeMap<String, String>,
    colors: &'a BTreeMap<String, String>,
    fallback_color: &'a str,
    text_ctx: Option<(&'a str, &'a str, &'a str)>,
}

fn render_draw(
    draw: &CanvasDraw,
    path: Option<&str>,
    context: DrawContext<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    match draw {
        CanvasDraw::Circle {
            center_x,
            center_y,
            radius,
            fill,
            stroke,
            stroke_width,
        } => {
            let center = format!(
                "androidx.compose.ui.geometry.Offset(({}).toFloat(), ({}).toFloat())",
                number(center_x),
                number(center_y),
            );
            let radius = nonnegative(radius);
            out.line_at(
                depth,
                format_args!(
                    "drawCircle(color = {}, radius = {radius}, center = {center})",
                    canvas_color(fill, context.colors, context.fallback_color),
                ),
            );
            if let Some(stroke) = stroke {
                let width = stroke_width.as_ref().map(nonnegative).unwrap_or_else(|| "1f".to_owned());
                out.line_at(
                    depth,
                    format_args!(
                        "drawCircle(color = {}, radius = {radius}, center = {center}, style = androidx.compose.ui.graphics.drawscope.Stroke(width = {width}))",
                        canvas_color(stroke, context.colors, context.fallback_color),
                    ),
                );
            }
        }
        CanvasDraw::Rectangle {
            x,
            y,
            width,
            height,
            corner_radius,
            fill,
            stroke,
            stroke_width,
        } => {
            let top_left = format!(
                "androidx.compose.ui.geometry.Offset(({}).toFloat(), ({}).toFloat())",
                number(x),
                number(y),
            );
            let size = format!(
                "androidx.compose.ui.geometry.Size({}, {})",
                nonnegative(width),
                nonnegative(height),
            );
            let radius = corner_radius.as_ref().map(nonnegative).unwrap_or_else(|| "0f".to_owned());
            out.line_at(
                depth,
                format_args!(
                    "drawRoundRect(color = {}, topLeft = {top_left}, size = {size}, cornerRadius = androidx.compose.ui.geometry.CornerRadius({radius}, {radius}))",
                    canvas_color(fill, context.colors, context.fallback_color),
                ),
            );
            if let Some(stroke) = stroke {
                let width = stroke_width.as_ref().map(nonnegative).unwrap_or_else(|| "1f".to_owned());
                out.line_at(
                    depth,
                    format_args!(
                        "drawRoundRect(color = {}, topLeft = {top_left}, size = {size}, cornerRadius = androidx.compose.ui.geometry.CornerRadius({radius}, {radius}), style = androidx.compose.ui.graphics.drawscope.Stroke(width = {width}))",
                        canvas_color(stroke, context.colors, context.fallback_color),
                    ),
                );
            }
        }
        CanvasDraw::Line {
            start_x,
            start_y,
            end_x,
            end_y,
            color,
            width,
        } => out.line_at(
            depth,
            format_args!(
                "drawLine(color = {}, start = androidx.compose.ui.geometry.Offset(({}).toFloat(), ({}).toFloat()), end = androidx.compose.ui.geometry.Offset(({}).toFloat(), ({}).toFloat()), strokeWidth = {})",
                canvas_color(color, context.colors, context.fallback_color),
                number(start_x), number(start_y), number(end_x), number(end_y), nonnegative(width),
            ),
        ),
        CanvasDraw::Path {
            commands,
            fill,
            stroke,
            stroke_width,
        } => {
            let owned_path = if path.is_none() {
                let id = out.next_id();
                let name = format!("nexaCanvasInlinePath{id}");
                out.line_at(
                    depth,
                    format_args!("val {name} = androidx.compose.ui.graphics.Path().apply {{"),
                );
                for command in commands {
                    render_path_command(command, depth + 1, out);
                }
                out.line_at(depth, format_args!("}}"));
                Some(name)
            } else {
                None
            };
            if let Some(path) = path.or(owned_path.as_deref()) {
                out.line_at(
                    depth,
                    format_args!(
                        "drawPath(path = {path}, color = {})",
                        canvas_color(fill, context.colors, context.fallback_color),
                    ),
                );
                if let Some(stroke) = stroke {
                    let width = stroke_width.as_ref().map(nonnegative).unwrap_or_else(|| "1f".to_owned());
                    out.line_at(
                        depth,
                        format_args!(
                            "drawPath(path = {path}, color = {}, style = androidx.compose.ui.graphics.drawscope.Stroke(width = {width}))",
                            canvas_color(stroke, context.colors, context.fallback_color),
                        ),
                    );
                }
            }
        }
        CanvasDraw::Image {
            asset,
            x,
            y,
            width,
            height,
            src_x,
            src_y,
            src_width,
            src_height,
            opacity,
        } => {
            if let Some(bmp_var) = context.bitmaps.get(asset) {
                let id = out.next_id();
                out.line_at(depth, format_args!("if ({bmp_var} != null) {{"));
                if let (Some(sx), Some(sy), Some(sw), Some(sh)) =
                    (src_x, src_y, src_width, src_height)
                {
                    out.line_at(
                        depth + 1,
                        format_args!(
                            "val nexaSrcX{id} = ({}).toInt().coerceIn(0, ({bmp_var}.width - 1).coerceAtLeast(0))",
                            number(sx),
                        ),
                    );
                    out.line_at(
                        depth + 1,
                        format_args!(
                            "val nexaSrcY{id} = ({}).toInt().coerceIn(0, ({bmp_var}.height - 1).coerceAtLeast(0))",
                            number(sy),
                        ),
                    );
                    out.line_at(
                        depth + 1,
                        format_args!(
                            "val nexaSrcW{id} = ({}).toInt().coerceIn(0, {bmp_var}.width - nexaSrcX{id})",
                            nonnegative(sw),
                        ),
                    );
                    out.line_at(
                        depth + 1,
                        format_args!(
                            "val nexaSrcH{id} = ({}).toInt().coerceIn(0, {bmp_var}.height - nexaSrcY{id})",
                            nonnegative(sh),
                        ),
                    );
                } else {
                    out.line_at(depth + 1, format_args!("val nexaSrcX{id} = 0"));
                    out.line_at(depth + 1, format_args!("val nexaSrcY{id} = 0"));
                    out.line_at(depth + 1, format_args!("val nexaSrcW{id} = {bmp_var}.width"));
                    out.line_at(depth + 1, format_args!("val nexaSrcH{id} = {bmp_var}.height"));
                }
                out.line_at(
                    depth + 1,
                    format_args!("val nexaDstW{id} = {}", nonnegative(width)),
                );
                out.line_at(
                    depth + 1,
                    format_args!("val nexaDstH{id} = {}", nonnegative(height)),
                );
                out.line_at(
                    depth + 1,
                    format_args!(
                        "if (nexaSrcW{id} > 0 && nexaSrcH{id} > 0 && nexaDstW{id} > 0f && nexaDstH{id} > 0f) {{"
                    ),
                );
                out.line_at(depth + 2, format_args!("withTransform({{"));
                out.line_at(
                    depth + 3,
                    format_args!(
                        "translate(left = ({}).toFloat(), top = ({}).toFloat())",
                        number(x),
                        number(y),
                    ),
                );
                out.line_at(
                    depth + 3,
                    format_args!(
                        "scale(scaleX = nexaDstW{id} / nexaSrcW{id}.toFloat(), scaleY = nexaDstH{id} / nexaSrcH{id}.toFloat(), pivot = androidx.compose.ui.geometry.Offset.Zero)"
                    ),
                );
                out.line_at(depth + 2, format_args!("}}) {{"));
                let alpha_expr = opacity
                    .as_ref()
                    .map(|value| format!("({}).toFloat().coerceIn(0f, 1f)", number(value)))
                    .unwrap_or_else(|| "1f".to_owned());
                out.line_at(
                    depth + 3,
                    format_args!(
                        "drawImage(image = {bmp_var}, srcOffset = IntOffset(nexaSrcX{id}, nexaSrcY{id}), srcSize = IntSize(nexaSrcW{id}, nexaSrcH{id}), dstOffset = IntOffset.Zero, dstSize = IntSize(nexaSrcW{id}, nexaSrcH{id}), alpha = {alpha_expr}, filterQuality = FilterQuality.High)"
                    ),
                );
                out.line_at(depth + 2, format_args!("}}"));
                out.line_at(depth + 1, format_args!("}}"));
                out.line_at(depth, format_args!("}}"));
            }
        }
        CanvasDraw::Text {
            text,
            x,
            y,
            color,
            font_size,
            bold,
            centered,
        } => {
            if let Some((measurer, scale_x, scale_y)) = context.text_ctx {
                let id = out.next_id();
                let font_size_expr = font_size
                    .as_ref()
                    .map(nonnegative)
                    .unwrap_or_else(|| "12f".to_owned());
                let weight_expr = match bold {
                    Some(flag) => format!(
                        "if ({}) androidx.compose.ui.text.font.FontWeight.Bold else androidx.compose.ui.text.font.FontWeight.Normal",
                        bool_expr(flag),
                    ),
                    None => "androidx.compose.ui.text.font.FontWeight.Normal".to_owned(),
                };
                out.line_at(
                    depth,
                    format_args!(
                        "val nexaTextLayout{id} = {measurer}.measure(text = androidx.compose.ui.text.AnnotatedString({}), style = androidx.compose.ui.text.TextStyle(color = {}, fontSize = ({font_size_expr}).sp, fontWeight = {weight_expr}))",
                        crate::generator::engine::expressions::expression(text),
                        canvas_color(color, context.colors, context.fallback_color),
                    ),
                );
                out.line_at(depth, format_args!("withTransform({{"));
                out.line_at(
                    depth + 1,
                    format_args!(
                        "translate(left = ({}).toFloat(), top = ({}).toFloat())",
                        number(x),
                        number(y),
                    ),
                );
                out.line_at(
                    depth + 1,
                    format_args!(
                        "scale(scaleX = 1f / ({scale_x}).coerceAtLeast(0.000001f), scaleY = 1f / ({scale_y}).coerceAtLeast(0.000001f), pivot = androidx.compose.ui.geometry.Offset.Zero)"
                    ),
                );
                out.line_at(depth, format_args!("}}) {{"));
                let centered_expr = centered
                    .as_ref()
                    .map(bool_expr)
                    .unwrap_or_else(|| "false".to_owned());
                out.line_at(
                    depth + 1,
                    format_args!(
                        "val nexaTextTopLeft{id} = if ({centered_expr}) androidx.compose.ui.geometry.Offset(-nexaTextLayout{id}.size.width / 2f, -nexaTextLayout{id}.size.height / 2f) else androidx.compose.ui.geometry.Offset.Zero"
                    ),
                );
                out.line_at(
                    depth + 1,
                    format_args!(
                        "drawText(textLayoutResult = nexaTextLayout{id}, topLeft = nexaTextTopLeft{id})"
                    ),
                );
                out.line_at(depth, format_args!("}}"));
            }
        }
        CanvasDraw::Conditional {
            condition,
            then_draws,
            else_draws,
        } => {
            out.line_at(depth, format_args!("if ({}) {{", bool_expr(condition)));
            for inner in then_draws {
                render_draw(inner, None, context, depth + 1, out);
            }
            if !else_draws.is_empty() {
                out.line_at(depth, format_args!("}} else {{"));
                for inner in else_draws {
                    render_draw(inner, None, context, depth + 1, out);
                }
            }
            out.line_at(depth, format_args!("}}"));
        }
        CanvasDraw::ForEach {
            collection,
            item,
            index,
            draws,
        } => {
            let id = out.next_id();
            let items_name = format!("nexaCanvasItems{id}");
            let item_name = nexa_codegen::names::state_name(item);
            let index_name = nexa_codegen::names::state_name(index);
            out.line_at(
                depth,
                format_args!(
                    "val {items_name} = {}",
                    crate::generator::engine::expressions::expression(collection),
                ),
            );
            out.line_at(depth, format_args!("for ({index_name} in {items_name}.indices) {{"));
            out.line_at(depth + 1, format_args!("val {item_name} = {items_name}[{index_name}]"));
            for inner in draws {
                render_draw(inner, None, context, depth + 1, out);
            }
            out.line_at(depth, format_args!("}}"));
        }
    }
}

fn number(value: &NumberExpression) -> String {
    match value {
        NumberExpression::Static(value) => crate::generator::engine::utils::number(*value),
        NumberExpression::Dynamic(expression) => {
            crate::generator::engine::expressions::expression(expression)
        }
    }
}

fn bool_expr(value: &BoolExpression) -> String {
    match value {
        BoolExpression::Static(value) => value.to_string(),
        BoolExpression::Dynamic(expression) => {
            crate::generator::engine::expressions::expression(expression)
        }
    }
}

fn nonnegative(value: &NumberExpression) -> String {
    format!("({}).toFloat().coerceAtLeast(0f)", number(value))
}
