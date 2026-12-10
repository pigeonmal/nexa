use nexa_codegen::SourceWriter;
use nexa_ir::{CanvasDraw, CanvasPathCommand, NumberExpression, ViewStyle};

use crate::generator::components::layout;

pub(crate) fn render(
    style: &ViewStyle,
    coordinate_width: Option<&NumberExpression>,
    coordinate_height: Option<&NumberExpression>,
    draws: &[CanvasDraw],
    depth: usize,
    out: &mut SourceWriter,
) {
    let paths = draws
        .iter()
        .map(|draw| render_cached_path(draw, depth, out))
        .collect::<Vec<_>>();
    let id = out.next_id();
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
    out.line_at(depth + 1, format_args!("withTransform({{"));
    out.line_at(
        depth + 2,
        format_args!("scale({density}, {density}, androidx.compose.ui.geometry.Offset.Zero)"),
    );
    if let (Some(width), Some(height)) = (coordinate_width, coordinate_height) {
        out.line_at(
            depth + 2,
            format_args!(
                "scale(size.width / (({}).toFloat() * {density}).coerceAtLeast(0.000001f), size.height / (({}).toFloat() * {density}).coerceAtLeast(0.000001f), androidx.compose.ui.geometry.Offset.Zero)",
                number(width),
                number(height),
            ),
        );
    }
    out.line_at(depth + 1, format_args!("}}) {{"));
    for (draw, path) in draws.iter().zip(paths) {
        render_draw(draw, path.as_deref(), depth + 2, out);
    }
    out.line_at(depth + 1, format_args!("}}"));
    out.line_at(depth, format_args!("}}"));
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

fn render_draw(draw: &CanvasDraw, path: Option<&str>, depth: usize, out: &mut SourceWriter) {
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
                    crate::generator::colors::expression_for_color(fill),
                ),
            );
            if let Some(stroke) = stroke {
                let width = stroke_width.as_ref().map(nonnegative).unwrap_or_else(|| "1f".to_owned());
                out.line_at(
                    depth,
                    format_args!(
                        "drawCircle(color = {}, radius = {radius}, center = {center}, style = androidx.compose.ui.graphics.drawscope.Stroke(width = {width}))",
                        crate::generator::colors::expression_for_color(stroke),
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
                    crate::generator::colors::expression_for_color(fill),
                ),
            );
            if let Some(stroke) = stroke {
                let width = stroke_width.as_ref().map(nonnegative).unwrap_or_else(|| "1f".to_owned());
                out.line_at(
                    depth,
                    format_args!(
                        "drawRoundRect(color = {}, topLeft = {top_left}, size = {size}, cornerRadius = androidx.compose.ui.geometry.CornerRadius({radius}, {radius}), style = androidx.compose.ui.graphics.drawscope.Stroke(width = {width}))",
                        crate::generator::colors::expression_for_color(stroke),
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
                crate::generator::colors::expression_for_color(color),
                number(start_x), number(start_y), number(end_x), number(end_y), nonnegative(width),
            ),
        ),
        CanvasDraw::Path {
            fill,
            stroke,
            stroke_width,
            ..
        } => {
            if let Some(path) = path {
                out.line_at(
                    depth,
                    format_args!(
                        "drawPath(path = {path}, color = {})",
                        crate::generator::colors::expression_for_color(fill),
                    ),
                );
                if let Some(stroke) = stroke {
                    let width = stroke_width.as_ref().map(nonnegative).unwrap_or_else(|| "1f".to_owned());
                    out.line_at(
                        depth,
                        format_args!(
                            "drawPath(path = {path}, color = {}, style = androidx.compose.ui.graphics.drawscope.Stroke(width = {width}))",
                            crate::generator::colors::expression_for_color(stroke),
                        ),
                    );
                }
            }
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

fn nonnegative(value: &NumberExpression) -> String {
    format!("({}).toFloat().coerceAtLeast(0f)", number(value))
}
