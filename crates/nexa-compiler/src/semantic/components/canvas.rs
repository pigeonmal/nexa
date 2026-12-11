//! Typed lowering for the immediate-mode Canvas component.
use super::*;

pub(super) fn lower_canvas_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let span = inv.span;
    let mut args = inv.arguments;
    let coordinate_width = args
        .remove("coordinateWidth")
        .map(|value| lower_canvas_number(value, "Canvas coordinateWidth", false, cx))
        .transpose()?;
    let coordinate_height = args
        .remove("coordinateHeight")
        .map(|value| lower_canvas_number(value, "Canvas coordinateHeight", false, cx))
        .transpose()?;
    if coordinate_width.is_some() != coordinate_height.is_some() {
        return Err(CompileError::new(
            span,
            "Canvas requires both `coordinateWidth` and `coordinateHeight` when either is set",
        ));
    }

    let style = super::layout::take_view_style_args(&mut args);
    let style = super::super::styles::lower_style(style, cx.target, cx.themes, &cx.exprs(false))?;
    if style.width.is_none() || style.height.is_none() {
        return Err(CompileError::new(
            span,
            "Canvas requires both `width` and `height`",
        ));
    }

    let children = match inv.children {
        ast::ChildBody::Nodes(children) => children,
        _ => return Err(child_mismatch(span)),
    };
    let draws = lower_canvas_draws(children, span, cx)?;
    Ok(Node::Canvas {
        style,
        coordinate_width,
        coordinate_height,
        draws,
    })
}

fn lower_canvas_draws(
    nodes: Vec<ast::Node>,
    span: nexa_diagnostics::Span,
    cx: &SemanticContext<'_>,
) -> Result<Vec<CanvasDraw>, CompileError> {
    let mut draws = Vec::with_capacity(nodes.len());
    for child in nodes {
        match child {
            ast::Node::ComponentInvocation(inv) if inv.name == "ForEach" => {
                draws.push(lower_canvas_for_each(inv, cx)?);
            }
            ast::Node::ComponentInvocation(draw) => {
                draws.push(lower_draw_command(draw, cx)?);
            }
            ast::Node::If {
                condition,
                then_body,
                else_body,
                span: if_span,
                ..
            } => {
                let condition = super::super::properties::lower_bool_property(
                    condition,
                    "if condition",
                    &cx.exprs(false),
                )?;
                let then_draws = lower_canvas_draws(then_body, if_span, cx)?;
                let else_draws = else_body
                    .map(|body| lower_canvas_draws(body, if_span, cx))
                    .transpose()?
                    .unwrap_or_default();
                draws.push(CanvasDraw::Conditional {
                    condition,
                    then_draws,
                    else_draws,
                });
            }
            _ => {
                return Err(CompileError::new(
                    span,
                    "Canvas accepts drawing commands, `if`, and `ForEach` only",
                ));
            }
        }
    }
    Ok(draws)
}

fn lower_canvas_for_each(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<CanvasDraw, CompileError> {
    let span = inv.span;
    let collection = inv
        .positional
        .into_iter()
        .next()
        .ok_or_else(|| CompileError::new(span, "ForEach requires an array collection"))?;
    let rows = match inv.children {
        ast::ChildBody::ForEachRows(rows) => rows,
        _ => return Err(child_mismatch(span)),
    };
    let ast::ListSource::Items(source) = rows.source else {
        return Err(CompileError::new(
            span,
            "ForEach requires an array collection",
        ));
    };
    if source.span() != collection.span() {
        return Err(CompileError::new(
            span,
            "ForEach collection binding is invalid",
        ));
    }
    let collection_type = infer_expr_type(&collection, cx.symbols, cx.functions)
        .ok_or_else(|| CompileError::new(collection.span(), "ForEach requires a typed Array<T>"))?;
    let Type::Array(element_type) = &collection_type else {
        return Err(CompileError::new(
            collection.span(),
            "ForEach collection must have type Array<T>",
        ));
    };
    let binding_name = |binding: Option<ast::Expr>, fallback: &str| match binding {
        Some(ast::Expr::Name(name, _)) => Ok(name),
        Some(expr) => Err(CompileError::new(
            expr.span(),
            format!("ForEach {fallback} binding must be a name"),
        )),
        None => Err(CompileError::new(
            span,
            format!("ForEach requires an {fallback} binding"),
        )),
    };
    let item = binding_name(rows.item, "item")?;
    let index = binding_name(rows.index, "index")?;
    if item == index {
        return Err(CompileError::new(
            span,
            "ForEach item and index bindings must have different names",
        ));
    }
    let mut row_symbols = cx.symbols.clone();
    row_symbols.insert(item.clone(), ((**element_type).clone(), false));
    row_symbols.insert(index.clone(), (Type::Numeric(NumericType::Int32), false));
    let draws = lower_canvas_draws(rows.children, span, &cx.with_symbols(&row_symbols))?;
    let collection = lower_expr(&collection, Some(&collection_type), &cx.exprs(false))?;
    Ok(CanvasDraw::ForEach {
        collection,
        item,
        index,
        draws,
    })
}

fn lower_draw_command(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<CanvasDraw, CompileError> {
    if inv.name == "Path" {
        return lower_canvas_path(inv, cx);
    }
    let span = inv.span;
    let component = inv.name.clone();
    let no_children = matches!(inv.children, ast::ChildBody::None);
    let mut args = inv.arguments;
    match component.as_str() {
        "Circle" => {
            require_no_children(no_children, &component, span)?;
            let center_x = take_number(&mut args, "Circle", "centerX", span, true, cx)?;
            let center_y = take_number(&mut args, "Circle", "centerY", span, true, cx)?;
            let radius = take_number(&mut args, "Circle", "radius", span, false, cx)?;
            let fill = take_color(&mut args, "Circle", "fill", span, cx)?;
            let stroke = take_optional_color(&mut args, "stroke", "Circle stroke", cx)?;
            let stroke_width =
                take_optional_number(&mut args, "strokeWidth", "Circle strokeWidth", cx)?;
            Ok(CanvasDraw::Circle {
                center_x,
                center_y,
                radius,
                fill,
                stroke,
                stroke_width,
            })
        }
        "Rectangle" => {
            require_no_children(no_children, &component, span)?;
            let x = take_number(&mut args, "Rectangle", "x", span, true, cx)?;
            let y = take_number(&mut args, "Rectangle", "y", span, true, cx)?;
            let width = take_number(&mut args, "Rectangle", "width", span, false, cx)?;
            let height = take_number(&mut args, "Rectangle", "height", span, false, cx)?;
            let corner_radius =
                take_optional_number(&mut args, "cornerRadius", "Rectangle cornerRadius", cx)?;
            let fill = take_color(&mut args, "Rectangle", "fill", span, cx)?;
            let stroke = take_optional_color(&mut args, "stroke", "Rectangle stroke", cx)?;
            let stroke_width =
                take_optional_number(&mut args, "strokeWidth", "Rectangle strokeWidth", cx)?;
            Ok(CanvasDraw::Rectangle {
                x,
                y,
                width,
                height,
                corner_radius,
                fill,
                stroke,
                stroke_width,
            })
        }
        "Line" => {
            require_no_children(no_children, &component, span)?;
            let start_x = take_number(&mut args, "Line", "startX", span, true, cx)?;
            let start_y = take_number(&mut args, "Line", "startY", span, true, cx)?;
            let end_x = take_number(&mut args, "Line", "endX", span, true, cx)?;
            let end_y = take_number(&mut args, "Line", "endY", span, true, cx)?;
            let color = take_color(&mut args, "Line", "color", span, cx)?;
            let width = args
                .remove("width")
                .map(|value| lower_canvas_number(value, "Line width", false, cx))
                .transpose()?
                .unwrap_or(NumberExpression::Static(1.0));
            Ok(CanvasDraw::Line {
                start_x,
                start_y,
                end_x,
                end_y,
                color,
                width,
            })
        }
        "CanvasImage" => {
            require_no_children(no_children, &component, span)?;
            let asset_expr = take_required_arg(&mut args, "CanvasImage", "asset", span)?;
            let asset_span = asset_expr.span();
            let asset_literal = require_string_literal(&asset_expr, "CanvasImage asset")?;
            let asset = super::images::validate_image_asset_filename(
                &asset_literal,
                asset_span,
                "CanvasImage asset",
            )?;
            let x = take_number(&mut args, "CanvasImage", "x", span, true, cx)?;
            let y = take_number(&mut args, "CanvasImage", "y", span, true, cx)?;
            let width = take_number(&mut args, "CanvasImage", "width", span, false, cx)?;
            let height = take_number(&mut args, "CanvasImage", "height", span, false, cx)?;
            let src_x = take_optional_number(&mut args, "srcX", "CanvasImage srcX", cx)?;
            let src_y = take_optional_number(&mut args, "srcY", "CanvasImage srcY", cx)?;
            let src_width =
                take_optional_number(&mut args, "srcWidth", "CanvasImage srcWidth", cx)?;
            let src_height =
                take_optional_number(&mut args, "srcHeight", "CanvasImage srcHeight", cx)?;
            let has_any_src =
                src_x.is_some() || src_y.is_some() || src_width.is_some() || src_height.is_some();
            if has_any_src
                && (src_x.is_none()
                    || src_y.is_none()
                    || src_width.is_none()
                    || src_height.is_none())
            {
                return Err(CompileError::new(
                    span,
                    "CanvasImage requires `srcX`, `srcY`, `srcWidth`, and `srcHeight` together when cropping a sprite",
                ));
            }
            let opacity = take_optional_number(&mut args, "opacity", "CanvasImage opacity", cx)?;
            Ok(CanvasDraw::Image {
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
            })
        }
        "CanvasText" => {
            require_no_children(no_children, &component, span)?;
            let text_expr = take_required_arg(&mut args, "CanvasText", "text", span)?;
            let text = lower_expr(&text_expr, Some(&Type::String), &cx.exprs(false))?;
            let x = take_number(&mut args, "CanvasText", "x", span, true, cx)?;
            let y = take_number(&mut args, "CanvasText", "y", span, true, cx)?;
            let color = take_color(&mut args, "CanvasText", "color", span, cx)?;
            let font_size = take_optional_number(&mut args, "fontSize", "CanvasText fontSize", cx)?;
            let bold = args
                .remove("bold")
                .map(|value| {
                    super::super::properties::lower_bool_property(
                        value,
                        "CanvasText bold",
                        &cx.exprs(false),
                    )
                })
                .transpose()?;
            let centered = args
                .remove("centered")
                .map(|value| {
                    super::super::properties::lower_bool_property(
                        value,
                        "CanvasText centered",
                        &cx.exprs(false),
                    )
                })
                .transpose()?;
            Ok(CanvasDraw::Text {
                text,
                x,
                y,
                color,
                font_size,
                bold,
                centered,
            })
        }
        other => Err(CompileError::new(
            span,
            format!("`{other}` is not a drawing command supported by Canvas"),
        )),
    }
}

fn lower_canvas_path(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<CanvasDraw, CompileError> {
    let span = inv.span;
    let mut args = inv.arguments;
    let fill = take_color(&mut args, "Path", "fill", span, cx)?;
    let stroke = take_optional_color(&mut args, "stroke", "Path stroke", cx)?;
    let stroke_width = take_optional_number(&mut args, "strokeWidth", "Path strokeWidth", cx)?;
    let children = match inv.children {
        ast::ChildBody::Nodes(children) => children,
        _ => return Err(child_mismatch(span)),
    };
    if children.is_empty() {
        return Err(CompileError::new(
            span,
            "Path requires at least one path command",
        ));
    }
    let mut commands = Vec::with_capacity(children.len());
    let mut contour_open = false;
    for child in children {
        let ast::Node::ComponentInvocation(command) = child else {
            return Err(CompileError::new(
                span,
                "Path accepts MoveTo, LineTo, QuadraticTo, CubicTo, and ClosePath commands",
            ));
        };
        let command_span = command.span;
        let command_name = command.name.clone();
        let no_children = matches!(command.children, ast::ChildBody::None);
        let mut args = command.arguments;
        let lowered = match command_name.as_str() {
            "MoveTo" => {
                require_no_children(no_children, &command_name, command_span)?;
                contour_open = true;
                CanvasPathCommand::MoveTo {
                    x: take_number(&mut args, "MoveTo", "x", command_span, true, cx)?,
                    y: take_number(&mut args, "MoveTo", "y", command_span, true, cx)?,
                }
            }
            "LineTo" => {
                require_open_contour(contour_open, command_span, "LineTo")?;
                require_no_children(no_children, &command_name, command_span)?;
                CanvasPathCommand::LineTo {
                    x: take_number(&mut args, "LineTo", "x", command_span, true, cx)?,
                    y: take_number(&mut args, "LineTo", "y", command_span, true, cx)?,
                }
            }
            "QuadraticTo" => {
                require_open_contour(contour_open, command_span, "QuadraticTo")?;
                require_no_children(no_children, &command_name, command_span)?;
                CanvasPathCommand::QuadraticTo {
                    control_x: take_number(
                        &mut args,
                        "QuadraticTo",
                        "controlX",
                        command_span,
                        true,
                        cx,
                    )?,
                    control_y: take_number(
                        &mut args,
                        "QuadraticTo",
                        "controlY",
                        command_span,
                        true,
                        cx,
                    )?,
                    x: take_number(&mut args, "QuadraticTo", "x", command_span, true, cx)?,
                    y: take_number(&mut args, "QuadraticTo", "y", command_span, true, cx)?,
                }
            }
            "CubicTo" => {
                require_open_contour(contour_open, command_span, "CubicTo")?;
                require_no_children(no_children, &command_name, command_span)?;
                CanvasPathCommand::CubicTo {
                    control1_x: take_number(
                        &mut args,
                        "CubicTo",
                        "control1X",
                        command_span,
                        true,
                        cx,
                    )?,
                    control1_y: take_number(
                        &mut args,
                        "CubicTo",
                        "control1Y",
                        command_span,
                        true,
                        cx,
                    )?,
                    control2_x: take_number(
                        &mut args,
                        "CubicTo",
                        "control2X",
                        command_span,
                        true,
                        cx,
                    )?,
                    control2_y: take_number(
                        &mut args,
                        "CubicTo",
                        "control2Y",
                        command_span,
                        true,
                        cx,
                    )?,
                    x: take_number(&mut args, "CubicTo", "x", command_span, true, cx)?,
                    y: take_number(&mut args, "CubicTo", "y", command_span, true, cx)?,
                }
            }
            "ClosePath" => {
                require_no_children(no_children, &command_name, command_span)?;
                require_open_contour(contour_open, command_span, "ClosePath")?;
                contour_open = false;
                CanvasPathCommand::Close
            }
            other => {
                return Err(CompileError::new(
                    command_span,
                    format!("`{other}` is not a supported Path command"),
                ));
            }
        };
        commands.push(lowered);
    }
    if !commands
        .iter()
        .any(|command| matches!(command, CanvasPathCommand::MoveTo { .. }))
    {
        return Err(CompileError::new(span, "Path must begin with MoveTo"));
    }
    Ok(CanvasDraw::Path {
        commands,
        fill,
        stroke,
        stroke_width,
    })
}

fn take_number(
    args: &mut std::collections::BTreeMap<String, ast::Expr>,
    component: &str,
    name: &str,
    span: nexa_diagnostics::Span,
    allow_negative: bool,
    cx: &SemanticContext<'_>,
) -> Result<NumberExpression, CompileError> {
    let value = take_required_arg(args, component, name, span)?;
    lower_canvas_number(value, &format!("{component} {name}"), allow_negative, cx)
}

fn lower_canvas_number(
    value: ast::Expr,
    field: &str,
    allow_negative: bool,
    cx: &SemanticContext<'_>,
) -> Result<NumberExpression, CompileError> {
    super::super::properties::lower_number_property(
        value,
        field,
        allow_negative,
        None,
        &cx.exprs(false),
    )
}

fn take_color(
    args: &mut std::collections::BTreeMap<String, ast::Expr>,
    component: &str,
    name: &str,
    span: nexa_diagnostics::Span,
    cx: &SemanticContext<'_>,
) -> Result<ColorExpression, CompileError> {
    let value = take_required_arg(args, component, name, span)?;
    super::lower_color_expression(value, &format!("{component} {name}"), cx)
}

fn take_optional_number(
    args: &mut std::collections::BTreeMap<String, ast::Expr>,
    name: &str,
    field: &str,
    cx: &SemanticContext<'_>,
) -> Result<Option<NumberExpression>, CompileError> {
    args.remove(name)
        .map(|value| lower_canvas_number(value, field, false, cx))
        .transpose()
}

fn take_optional_color(
    args: &mut std::collections::BTreeMap<String, ast::Expr>,
    name: &str,
    field: &str,
    cx: &SemanticContext<'_>,
) -> Result<Option<ColorExpression>, CompileError> {
    args.remove(name)
        .map(|value| super::lower_color_expression(value, field, cx))
        .transpose()
}

fn require_no_children(
    no_children: bool,
    component: &str,
    span: nexa_diagnostics::Span,
) -> Result<(), CompileError> {
    if no_children {
        Ok(())
    } else {
        Err(CompileError::new(
            span,
            format!("`{component}` does not accept a child block"),
        ))
    }
}

fn require_open_contour(
    open: bool,
    span: nexa_diagnostics::Span,
    command: &str,
) -> Result<(), CompileError> {
    if open {
        Ok(())
    } else {
        Err(CompileError::new(
            span,
            format!("Path {command} requires a preceding MoveTo"),
        ))
    }
}
