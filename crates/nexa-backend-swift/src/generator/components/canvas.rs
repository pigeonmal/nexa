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
            Some(name)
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
                number(y),
                nonnegative(width),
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
            Some(name)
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
            Some(name)
        }
        CanvasDraw::Path { commands, .. } => {
            out.line_at(depth, format_args!("let {name} = Path {{ path in"));
            for command in commands {
                render_path_command(command, depth + 1, out);
            }
            out.line_at(depth, format_args!("}}"));
            Some(name)
        }
        CanvasDraw::Image { .. }
        | CanvasDraw::Text { .. }
        | CanvasDraw::Conditional { .. }
        | CanvasDraw::ForEach { .. } => None,
    }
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

fn render_draw(
    draw: &CanvasDraw,
    prebuilt_path: Option<&str>,
    depth: usize,
    out: &mut SourceWriter,
) {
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
            let owned_path = if prebuilt_path.is_none() {
                render_cached_path(draw, depth, out)
            } else {
                None
            };
            if let Some(path) = prebuilt_path.or(owned_path.as_deref()) {
                out.line_at(
                    depth,
                    format_args!("context.fill({path}, with: .color({}))", color(fill)),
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
            let owned_path = if prebuilt_path.is_none() {
                render_cached_path(draw, depth, out)
            } else {
                None
            };
            if let Some(path) = prebuilt_path.or(owned_path.as_deref()) {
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
            let id = out.next_id();
            let base_var = format!("nexaBaseCgImage{id}");
            let draw_var = format!("nexaCgImage{id}");
            let asset_literal = crate::generator::utils::swift_string(asset);
            out.line_at(
                depth,
                format_args!(
                    "if let {base_var} = NexaCanvasImageCache.cgImage(named: {asset_literal}) {{"
                ),
            );
            if let (Some(sx), Some(sy), Some(sw), Some(sh)) = (src_x, src_y, src_width, src_height)
            {
                out.line_at(
                    depth + 1,
                    format_args!(
                        "let {draw_var} = {base_var}.cropping(to: CGRect(x: {}, y: {}, width: {}, height: {}))",
                        number(sx),
                        number(sy),
                        nonnegative(sw),
                        nonnegative(sh),
                    ),
                );
            } else {
                out.line_at(
                    depth + 1,
                    format_args!("let {draw_var}: CGImage? = {base_var}"),
                );
            }
            out.line_at(depth + 1, format_args!("if let {draw_var} {{"));
            let draw_rect = format!(
                "CGRect(x: {}, y: {}, width: {}, height: {})",
                number(x),
                number(y),
                nonnegative(width),
                nonnegative(height),
            );
            if let Some(opacity) = opacity {
                let prev_opacity = format!("nexaPrevOpacity{id}");
                out.line_at(
                    depth + 2,
                    format_args!("let {prev_opacity} = context.opacity"),
                );
                out.line_at(
                    depth + 2,
                    format_args!(
                        "context.opacity = {prev_opacity} * max(0, min(1, {}))",
                        number(opacity),
                    ),
                );
                out.line_at(
                    depth + 2,
                    format_args!(
                        "context.draw(Image(decorative: {draw_var}, scale: 1.0), in: {draw_rect})"
                    ),
                );
                out.line_at(depth + 2, format_args!("context.opacity = {prev_opacity}"));
            } else {
                out.line_at(
                    depth + 2,
                    format_args!(
                        "context.draw(Image(decorative: {draw_var}, scale: 1.0), in: {draw_rect})"
                    ),
                );
            }
            out.line_at(depth + 1, format_args!("}}"));
            out.line_at(depth, format_args!("}}"));
        }
        CanvasDraw::Text {
            text,
            x,
            y,
            color: text_color,
            font_size,
            bold,
            centered,
        } => {
            let id = out.next_id();
            let resolved_var = format!("nexaCanvasText{id}");
            let font_size_expr = font_size
                .as_ref()
                .map(nonnegative)
                .unwrap_or_else(|| "12".to_owned());
            let weight_expr = match bold {
                Some(flag) => format!(
                    "({}) ? Font.Weight.bold : Font.Weight.regular",
                    bool_expr(flag)
                ),
                None => "Font.Weight.regular".to_owned(),
            };
            let anchor_expr = match centered {
                Some(flag) => format!(
                    "({}) ? UnitPoint.center : UnitPoint.topLeading",
                    bool_expr(flag)
                ),
                None => "UnitPoint.topLeading".to_owned(),
            };
            out.line_at(
                depth,
                format_args!(
                    "let {resolved_var} = context.resolve(Text({}).font(.system(size: {font_size_expr}, weight: {weight_expr})).foregroundColor({}))",
                    crate::generator::engine::expressions::expression(text),
                    color(text_color),
                ),
            );
            out.line_at(
                depth,
                format_args!(
                    "context.draw({resolved_var}, at: CGPoint(x: {}, y: {}), anchor: {anchor_expr})",
                    number(x),
                    number(y),
                ),
            );
        }
        CanvasDraw::Conditional {
            condition,
            then_draws,
            else_draws,
        } => {
            out.line_at(depth, format_args!("if {} {{", bool_expr(condition)));
            for inner in then_draws {
                render_draw(inner, None, depth + 1, out);
            }
            if !else_draws.is_empty() {
                out.line_at(depth, format_args!("}} else {{"));
                for inner in else_draws {
                    render_draw(inner, None, depth + 1, out);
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
            let pos_name = format!("nexaCanvasPos{id}");
            let item_name = nexa_codegen::names::state_name(item);
            let index_name = nexa_codegen::names::state_name(index);
            out.line_at(
                depth,
                format_args!(
                    "let {items_name} = {}",
                    crate::generator::engine::expressions::expression(collection),
                ),
            );
            out.line_at(
                depth,
                format_args!("for {pos_name} in {items_name}.indices {{"),
            );
            out.line_at(
                depth + 1,
                format_args!("let {item_name} = {items_name}[{pos_name}]"),
            );
            out.line_at(
                depth + 1,
                format_args!("let {index_name}: Int32 = Int32(clamping: {pos_name})"),
            );
            for inner in draws {
                render_draw(inner, None, depth + 1, out);
            }
            out.line_at(depth, format_args!("}}"));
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

fn bool_expr(value: &BoolExpression) -> String {
    match value {
        BoolExpression::Static(value) => value.to_string(),
        BoolExpression::Dynamic(expression) => {
            crate::generator::engine::expressions::expression(expression)
        }
    }
}

fn nonnegative(value: &NumberExpression) -> String {
    format!("max(0, {})", number(value))
}

fn color(value: &ColorExpression) -> String {
    crate::generator::colors::expression_for_color(value)
}
