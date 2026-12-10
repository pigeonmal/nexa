use nexa_codegen::SourceWriter;
use nexa_ir::{CanvasDraw, CanvasPathCommand, ColorExpression, NumberExpression, ViewStyle};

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
    out.line_at(depth, format_args!("Canvas {{ context, size in"));
    if let (Some(width), Some(height)) = (coordinate_width, coordinate_height) {
        out.line_at(
            depth + 1,
            format_args!(
                "context.scaleBy(x: size.width / max({}, 0.000001), y: size.height / max({}, 0.000001))",
                number(width),
                number(height),
            ),
        );
    }
    for (draw, path) in draws.iter().zip(paths) {
        render_draw(draw, path.as_deref(), depth + 1, out);
    }
    out.line_at(depth, format_args!("}}"));
    layout::append_style(out, depth, style, ".center");
}

fn render_cached_path(draw: &CanvasDraw, depth: usize, out: &mut SourceWriter) -> Option<String> {
    let id = out.next_id();
    let name = format!("nexaCanvasPath{id}");
    match draw {
        CanvasDraw::Circle {
            center_x,
            center_y,
            radius,
            ..
        } => {
            let radius = nonnegative(radius);
            out.line_at(
                depth,
                format_args!(
                    "let {name} = Path(ellipseIn: CGRect(x: {} - {}, y: {} - {}, width: {} * 2, height: {} * 2))",
                    number(center_x), radius, number(center_y), radius, radius, radius,
                ),
            );
        }
        CanvasDraw::Rectangle {
            x,
            y,
            width,
            height,
            corner_radius,
            ..
        } => {
            let rect = format!(
                "CGRect(x: {}, y: {}, width: {}, height: {})",
                number(x),
                nonnegative(width),
                number(y),
                nonnegative(height),
            );
            if let Some(radius) = corner_radius {
                out.line_at(
                    depth,
                    format_args!(
                        "let {name} = Path(roundedRect: {rect}, cornerRadius: {})",
                        nonnegative(radius),
                    ),
                );
            } else {
                out.line_at(depth, format_args!("let {name} = Path({rect})"));
            }
        }
        CanvasDraw::Line {
            start_x,
            start_y,
            end_x,
            end_y,
            ..
        } => {
            out.line_at(depth, format_args!("let {name} = Path {{ path in"));
            out.line_at(
                depth + 1,
                format_args!(
                    "path.move(to: CGPoint(x: {}, y: {}))",
                    number(start_x),
                    number(start_y),
                ),
            );
            out.line_at(
                depth + 1,
                format_args!(
                    "path.addLine(to: CGPoint(x: {}, y: {}))",
                    number(end_x),
                    number(end_y),
                ),
            );
            out.line_at(depth, format_args!("}}"));
        }
        CanvasDraw::Path { commands, .. } => {
            out.line_at(depth, format_args!("let {name} = Path {{ path in"));
            for command in commands {
                render_path_command(command, depth + 1, out);
            }
            out.line_at(depth, format_args!("}}"));
        }
    }
    Some(name)
}

fn render_path_command(command: &CanvasPathCommand, depth: usize, out: &mut SourceWriter) {
    match command {
        CanvasPathCommand::MoveTo { x, y } => out.line_at(
            depth,
            format_args!("path.move(to: CGPoint(x: {}, y: {}))", number(x), number(y)),
        ),
        CanvasPathCommand::LineTo { x, y } => out.line_at(
            depth,
            format_args!("path.addLine(to: CGPoint(x: {}, y: {}))", number(x), number(y)),
        ),
        CanvasPathCommand::QuadraticTo {
            control_x,
            control_y,
            x,
            y,
        } => out.line_at(
            depth,
            format_args!(
                "path.addQuadCurve(to: CGPoint(x: {}, y: {}), control: CGPoint(x: {}, y: {}))",
                number(x), number(y), number(control_x), number(control_y),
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
                "path.addCurve(to: CGPoint(x: {}, y: {}), control1: CGPoint(x: {}, y: {}), control2: CGPoint(x: {}, y: {}))",
                number(x), number(y), number(control1_x), number(control1_y), number(control2_x), number(control2_y),
            ),
        ),
        CanvasPathCommand::Close => out.line_at(depth, format_args!("path.closeSubpath()")),
    }
}

fn render_draw(draw: &CanvasDraw, path: Option<&str>, depth: usize, out: &mut SourceWriter) {
    match draw {
        CanvasDraw::Circle {
            fill,
            stroke,
            stroke_width,
            ..
        }
        | CanvasDraw::Rectangle {
            fill,
            stroke,
            stroke_width,
            ..
        }
        | CanvasDraw::Path {
            fill,
            stroke,
            stroke_width,
            ..
        } => {
            if let Some(path) = path {
                out.line_at(
                    depth,
                    format_args!("context.fill({path}, with: .color({}))", color(fill),),
                );
                if let Some(stroke) = stroke {
                    let width = stroke_width
                        .as_ref()
                        .map(nonnegative)
                        .unwrap_or_else(|| "1".to_owned());
                    out.line_at(
                        depth,
                        format_args!(
                            "context.stroke({path}, with: .color({}), lineWidth: {})",
                            color(stroke),
                            width,
                        ),
                    );
                }
            }
        }
        CanvasDraw::Line {
            color: line_color,
            width,
            ..
        } => {
            if let Some(path) = path {
                out.line_at(
                    depth,
                    format_args!(
                        "context.stroke({path}, with: .color({}), lineWidth: {})",
                        color(line_color),
                        nonnegative(width),
                    ),
                );
            }
        }
    }
}

fn number(value: &NumberExpression) -> String {
    match value {
        NumberExpression::Static(value) => crate::generator::engine::utils::number(*value),
        NumberExpression::Dynamic(expression) => format!(
            "CGFloat({})",
            crate::generator::engine::expressions::expression(expression)
        ),
    }
}

fn nonnegative(value: &NumberExpression) -> String {
    format!("max(0, {})", number(value))
}

fn color(value: &ColorExpression) -> String {
    crate::generator::colors::expression_for_color(value)
}
