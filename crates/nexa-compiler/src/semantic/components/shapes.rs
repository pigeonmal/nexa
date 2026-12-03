//! Typed shapes component lowering. Keep recursive nodes in separate stack frames.
use super::*;

#[inline(never)]
pub(super) fn lower_spacer_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let mut args = inv.arguments;
    let width = args
        .remove("width")
        .map(|expr| {
            super::super::properties::lower_dimension_property(
                expr,
                "Spacer width",
                super::super::styles::DimensionAxis::Width,
                &cx.exprs(false),
            )
        })
        .transpose()?;
    let height = args
        .remove("height")
        .map(|expr| {
            super::super::properties::lower_dimension_property(
                expr,
                "Spacer height",
                super::super::styles::DimensionAxis::Height,
                &cx.exprs(false),
            )
        })
        .transpose()?;
    Ok(Node::Spacer { width, height })
}

#[inline(never)]
pub(super) fn lower_divider_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let span = inv.span;
    let mut args = inv.arguments;
    let color = args
        .remove("color")
        .map(|value| super::lower_color_expression(value, "divider color", cx))
        .transpose()?
        .ok_or_else(|| CompileError::new(span, "Divider requires a `color` value"))?;
    let thickness_expr = args
        .remove("thickness")
        .ok_or_else(|| CompileError::new(span, "Divider requires a `thickness` value"))?;
    let thickness = if matches!(thickness_expr, ast::Expr::ThemeToken(_, _)) {
        super::super::styles::optional_dimension(
            Some(thickness_expr),
            "divider thickness",
            Some(ast::ThemeTokenKind::Spacing),
            cx.themes,
        )?
        .map(nexa_ir::NumberExpression::Static)
    } else {
        Some(super::super::styles::lower_number_expression(
            thickness_expr,
            "divider thickness",
            &cx.exprs(false),
        )?)
    }
    .ok_or_else(|| CompileError::new(span, "Divider requires a `thickness` value"))?;
    Ok(Node::Divider { color, thickness })
}

#[inline(never)]
pub(super) fn lower_shape_component(
    inv: ast::ComponentInvocation,
    cx: &SemanticContext<'_>,
) -> Result<Node, CompileError> {
    let span = inv.span;
    let mut args = inv.arguments;
    let shape = parse_shape(
        take_required_arg(&mut args, "Shape", "shape", span)?,
        "shape",
    )?;
    let mut lower_size = |name: &str| -> Result<NumberExpression, CompileError> {
        let expression = take_required_arg(&mut args, "Shape", name, span)?;
        if let ast::Expr::ThemeToken(_, token_span) = &expression {
            return Err(CompileError::new(
                *token_span,
                format!("Shape {name} does not accept a theme token"),
            ));
        }
        super::super::properties::lower_number_property(
            expression,
            name,
            false,
            None,
            &cx.exprs(false),
        )
    };
    let width = lower_size("width")?;
    let height = lower_size("height")?;
    let fill = args
        .remove("fill")
        .map(|value| super::lower_color_expression(value, "Shape fill", cx))
        .transpose()?
        .ok_or_else(|| CompileError::new(span, "Shape requires a `fill` value"))?;
    let offset_x = args
        .remove("offsetX")
        .map(|expression| {
            super::super::properties::lower_number_property(
                expression,
                "offsetX",
                true,
                None,
                &cx.exprs(false),
            )
        })
        .transpose()?
        .unwrap_or(NumberExpression::Static(0.0));
    let offset_y = args
        .remove("offsetY")
        .map(|expression| {
            super::super::properties::lower_number_property(
                expression,
                "offsetY",
                true,
                None,
                &cx.exprs(false),
            )
        })
        .transpose()?
        .unwrap_or(NumberExpression::Static(0.0));
    let animation = args.remove("animation").map(parse_animation).transpose()?;
    let measurement = if animation.is_none() {
        let reads_state = |value: &NumberExpression| match value {
            NumberExpression::Dynamic(expression) => reads_numeric_state(expression),
            NumberExpression::Static(_) => Some(false),
        };
        match (reads_state(&width), reads_state(&height)) {
            (Some(true), Some(true)) => nexa_ir::ShapeMeasurement::Both,
            (Some(true), Some(false)) => nexa_ir::ShapeMeasurement::Width,
            (Some(false), Some(true)) => nexa_ir::ShapeMeasurement::Height,
            // Preserve the authored order when either dimension evaluates a call.
            _ => nexa_ir::ShapeMeasurement::None,
        }
    } else {
        nexa_ir::ShapeMeasurement::None
    };
    Ok(Node::Shape {
        shape,
        width,
        height,
        fill,
        offset_x,
        offset_y,
        measurement,
        animation,
    })
}

/// Classify scalar arithmetic that measurement can reevaluate without running
/// app functions, plugin calls, or operations that can throw.
fn reads_numeric_state(expression: &Expr) -> Option<bool> {
    match expression {
        Expr::State(_, Type::Numeric(_)) | Expr::AnimatedState(_, Type::Numeric(_)) => Some(true),
        Expr::Number { .. } => Some(false),
        Expr::Located { expression, .. } => reads_numeric_state(expression),
        Expr::Add(left, right, NumericType::Float32 | NumericType::Float64)
        | Expr::Arithmetic {
            left,
            right,
            ty: NumericType::Float32 | NumericType::Float64,
            ..
        } => {
            let left_reads = reads_numeric_state(left)?;
            let right_reads = reads_numeric_state(right)?;
            Some(left_reads || right_reads)
        }
        Expr::Negate { value, .. } => reads_numeric_state(value),
        _ => None,
    }
}
