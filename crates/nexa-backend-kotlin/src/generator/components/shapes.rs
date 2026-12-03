use nexa_codegen::SourceWriter;
use nexa_ir::{
    AnimationSpec, ButtonShape, ColorExpression, NumberExpression, ShapeMeasurement,
};

use crate::generator::{colors, engine::expressions::expression, utils::number};

pub(super) struct ShapeDimensions<'a> {
    pub(super) width: &'a NumberExpression,
    pub(super) height: &'a NumberExpression,
    pub(super) offset_x: &'a NumberExpression,
    pub(super) offset_y: &'a NumberExpression,
    pub(super) measurement: ShapeMeasurement,
}

pub(super) fn render(
    shape: ButtonShape,
    fill: &ColorExpression,
    dimensions: ShapeDimensions<'_>,
    animation: Option<AnimationSpec>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let shape = match shape {
        ButtonShape::Capsule => "androidx.compose.foundation.shape.CircleShape".to_owned(),
        ButtonShape::Circle => "NexaCenteredCircleShape".to_owned(),
        ButtonShape::Rounded(radius) => format!(
            "androidx.compose.foundation.shape.RoundedCornerShape({}.dp)",
            number(radius)
        ),
    };
    let fill = colors::expression_for_color(fill);
    let has_animation =
        animation.is_some() && (dimensions.width.is_dynamic() || dimensions.height.is_dynamic());
    let use_measurement = has_animation || !dimensions.measurement.is_none();
    let mut dimension = |axis: &str, expr: &NumberExpression, measure: bool| {
        let NumberExpression::Dynamic(dynamic) = expr else {
            return format!("{axis} = {}.dp", number(*expr.as_static().unwrap_or(&0.0)));
        };
        let value = format!("({}).toFloat().dp.coerceAtLeast(0.dp)", expression(dynamic));
        if let Some(animation) = animation {
            let state = format!("nexaShapeSize{}", out.next_id());
            let spec = super::controls::kotlin_animation(animation);
            out.line_at(depth, format_args!(
                "val {state} = androidx.compose.animation.core.animateDpAsState(targetValue = {value}, animationSpec = {spec}, label = \"Nexa shape {axis}\")"
            ));
            format!("{axis}Reader = {{ {state}.value.value }}")
        } else if measure {
            format!("{axis}Reader = {{ {value}.value }}")
        } else {
            format!("{axis} = {value}")
        }
    };
    let width = dimension(
        "width",
        dimensions.width,
        matches!(
            dimensions.measurement,
            ShapeMeasurement::Width | ShapeMeasurement::Both
        ),
    );
    let height = dimension(
        "height",
        dimensions.height,
        matches!(
            dimensions.measurement,
            ShapeMeasurement::Height | ShapeMeasurement::Both
        ),
    );
    let has_offset = dimensions.offset_x.is_dynamic()
        || dimensions.offset_y.is_dynamic()
        || !matches!(dimensions.offset_x, NumberExpression::Static(v) if *v == 0.0)
        || !matches!(dimensions.offset_y, NumberExpression::Static(v) if *v == 0.0);
    let offset = if has_offset {
        let offset_value = |value: &NumberExpression| match value {
            NumberExpression::Static(v) => number(*v),
            NumberExpression::Dynamic(expr) => format!("({}).toFloat()", expression(expr)),
        };
        format!(
            ".absoluteOffset(x = {}.dp, y = {}.dp)",
            offset_value(dimensions.offset_x),
            offset_value(dimensions.offset_y),
        )
    } else {
        String::new()
    };
    if use_measurement {
        out.line_at(
            depth,
            format_args!(
                "NexaMeasuredShapePrimitive(fill = {fill}, shape = {shape}, modifier = Modifier{offset}, {width}, {height})"
            ),
        );
    } else {
        out.line_at(depth, format_args!(
            "Spacer(modifier = Modifier{offset}.size({width}, {height}).background({fill}, shape = {shape}))"
        ));
    }
}
