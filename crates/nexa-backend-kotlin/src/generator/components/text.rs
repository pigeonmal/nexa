use nexa_codegen::SourceWriter;
use nexa_ir::{Expr, NodeKind, NumberExpression, TextStyle};

use crate::generator::{
    colors,
    engine::{features::Features, imports::ImportSet},
    expressions::text_expression,
    utils::number,
};

pub(crate) fn imports(
    features: &Features,
    include_all_shared_primitives: bool,
    imports: &mut ImportSet,
) {
    let uses_text_node = features.uses_text_node || include_all_shared_primitives;
    let uses_text_reveal = features.uses_text_reveal || include_all_shared_primitives;
    imports.add(
        uses_text_node,
        "androidx.compose.animation.animateContentSize",
    );
    imports.add(uses_text_node, "androidx.compose.animation.togetherWith");
    imports.add(uses_text_node, "androidx.compose.foundation.layout.height");
    imports.add(uses_text_node, "androidx.compose.ui.unit.sp");
    imports.add(uses_text_node, "androidx.compose.ui.semantics.semantics");
    imports.add(
        uses_text_node,
        "androidx.compose.ui.semantics.clearAndSetSemantics",
    );
    imports.add(uses_text_node, "androidx.compose.material3.Text");
    imports.add(uses_text_node, "androidx.compose.ui.text.style.TextAlign");
    imports.add(uses_text_reveal, "androidx.compose.ui.text.drawText");
    imports.add(uses_text_reveal, "androidx.compose.ui.draw.drawWithCache");
    imports.add(
        uses_text_reveal,
        "androidx.compose.ui.graphics.drawscope.clipRect",
    );
    imports.add(
        uses_text_reveal,
        "androidx.compose.ui.graphics.drawscope.drawIntoCanvas",
    );
    imports.add(
        uses_text_reveal,
        "androidx.compose.ui.graphics.nativeCanvas",
    );
    imports.add(
        features.uses_font_weight || uses_text_node,
        "androidx.compose.ui.text.font.FontWeight",
    );
}

#[cfg(test)]
pub(crate) fn render(value: &Expr, style: &TextStyle, depth: usize, out: &mut SourceWriter) {
    render_with_catalog(
        value,
        style,
        &nexa_codegen::FontCatalog::default(),
        depth,
        out,
    );
}

pub(crate) fn render_with_catalog(
    value: &Expr,
    style: &TextStyle,
    font_catalog: &nexa_codegen::FontCatalog,
    depth: usize,
    out: &mut SourceWriter,
) {
    if let Some(number_flow) = &style.number_flow {
        let format = match number_flow.format {
            nexa_ir::NumberFlowFormat::Number => "Number",
            nexa_ir::NumberFlowFormat::Currency => "Currency",
            nexa_ir::NumberFlowFormat::Percent => "Percent",
            nexa_ir::NumberFlowFormat::Compact => "Compact",
        };
        let currency = number_flow
            .currency_code
            .as_deref()
            .map_or("null".to_owned(), |code| {
                format!("\"{}\"", code.replace('\\', "\\\\").replace('"', "\\\""))
            });
        let expression = crate::generator::engine::expressions::expression(value);
        let animation =
            crate::generator::components::controls::kotlin_animation(number_flow.animation);
        out.text_at(depth, format_args!("NexaNumberFlowPrimitive(value = ({expression}).toDouble(), format = \"{format}\", currencyCode = {currency}, minimumFractionDigits = {}, maximumFractionDigits = {}, animationSpec = {animation}",
            number_flow.minimum_fraction_digits.map_or("null".to_owned(), |value| value.to_string()),
            number_flow.maximum_fraction_digits.map_or("null".to_owned(), |value| value.to_string()),
        ));
    } else if style.reveal.is_some() {
        out.text_at(
            depth,
            format_args!("NexaTextRevealPrimitive(text = {}", text_expression(value)),
        );
    } else {
        let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::Text)
            .kotlin_primitive
            .expect("Text primitive must come from its shared component contract");
        out.text_at(
            depth,
            format_args!("{primitive}(text = {}", text_expression(value)),
        );
    }
    if let Some(color) = style.color.as_ref() {
        out.push_str(&format!(
            ", color = {}",
            colors::expression_for_color(color)
        ));
    }
    let semantic_metrics = style
        .font_style
        .map(nexa_codegen::design_system::text_metrics);
    let font_size = style
        .font_size
        .as_ref()
        .map(kotlin_number_expression)
        .or_else(|| semantic_metrics.map(|metrics| metrics.size.to_string()))
        .unwrap_or_else(|| nexa_codegen::design_system::DEFAULT_BODY_FONT_SIZE.to_string());
    if style.font_size.is_some() || style.font_style.is_some() {
        out.push_str(&format!(", fontSize = {font_size}.sp"));
    }
    let font_weight = style
        .font_weight
        .or_else(|| semantic_metrics.map(|metrics| metrics.weight))
        .unwrap_or(nexa_ir::FontWeight::Normal);
    if font_weight != nexa_ir::FontWeight::Normal {
        out.push_str(&format!(
            ", fontWeight = {}",
            kotlin_font_weight(font_weight)
        ));
    }
    if let Some(family) = style.font_family.as_deref() {
        let selected = font_catalog.resolve(family, font_weight);
        let resource_name = selected
            .map(|face| face.android_resource_name.clone())
            .unwrap_or_else(|| {
                let face = nexa_codegen::names::font_face_name(family, font_weight);
                nexa_codegen::names::font_resource_name(&face)
            });
        out.push_str(&format!(
            ", fontFamily = androidx.compose.ui.text.font.FontFamily(androidx.compose.ui.text.font.Font(R.font.{resource_name}, weight = {}))",
            kotlin_font_weight(font_weight)
        ));
    } else if let Some(font_design) = style
        .font_design
        .filter(|design| *design != nexa_ir::TextFontDesign::Default)
    {
        let family = match font_design {
            nexa_ir::TextFontDesign::Default => "FontFamily.Default",
            nexa_ir::TextFontDesign::Serif => "FontFamily.Serif",
            nexa_ir::TextFontDesign::Rounded => {
                "FontFamily(android.graphics.Typeface.create(\"sans-serif-rounded\", android.graphics.Typeface.NORMAL))"
            }
            nexa_ir::TextFontDesign::Monospaced => "FontFamily.Monospace",
        };
        out.push_str(&format!(
            ", fontFamily = androidx.compose.ui.text.font.{family}"
        ));
    }
    if let Some(alignment) = style.alignment {
        let alignment = match alignment {
            nexa_ir::TextAlignment::Leading => "Start",
            nexa_ir::TextAlignment::Center => "Center",
            nexa_ir::TextAlignment::Trailing => "End",
        };
        out.push_str(&format!(", textAlign = TextAlign.{alignment}"));
    }
    if let Some(line_limit) = style.line_limit.as_ref() {
        out.push_str(&format!(
            ", maxLines = {}",
            crate::generator::engine::expressions::property_int_expression(line_limit)
        ));
    }
    if let Some(line_height) = style.line_height.as_ref() {
        out.push_str(&format!(
            ", lineHeight = {}.sp",
            kotlin_number_expression(line_height)
        ));
    }
    if let Some(letter_spacing) = style
        .letter_spacing
        .as_ref()
        .filter(|spacing| !matches!(spacing, NumberExpression::Static(value) if *value == 0.0))
    {
        out.push_str(&format!(
            ", letterSpacing = {}.sp",
            kotlin_number_expression(letter_spacing)
        ));
    }
    append_bool_text_parameter(out, &style.strikethrough, "strikethrough");
    append_bool_text_parameter(out, &style.italic, "italic");
    append_bool_text_parameter(out, &style.underline, "underline");
    if style.selectable {
        out.push_str(", selectable = true");
    }
    if let Some(shadow) = style.effects.shadow.as_ref() {
        out.push_str(&format!(
            ", textShadow = NexaGlyphShadow(color = {}, radius = {}.dp, x = {}.dp, y = {}.dp)",
            colors::expression_for_color(&shadow.color),
            kotlin_number_expression(&shadow.radius),
            kotlin_number_expression(&shadow.x),
            kotlin_number_expression(&shadow.y)
        ));
    }
    if let Some(reveal) = &style.reveal {
        let expression = crate::generator::engine::expressions::expression;
        out.push_str(&format!(
            ", segments = {}, textOf = {{ segment -> segment.{} }}, startTimeOf = {{ segment -> segment.{}.toDouble() }}, endTimeOf = {{ segment -> segment.{}.toDouble() }}",
            expression(&reveal.segments),
            nexa_codegen::names::struct_field_name("text"),
            nexa_codegen::names::struct_field_name("startTimeSeconds"),
            nexa_codegen::names::struct_field_name("endTimeSeconds"),
        ));
        let has_trailing_space = match &reveal.segment_type {
            nexa_ir::Type::Struct { fields, .. } => fields
                .iter()
                .find(|(name, _)| name == "hasTrailingSpace")
                .map(|(_, ty)| {
                    (
                        nexa_codegen::names::struct_field_name("hasTrailingSpace"),
                        ty,
                    )
                }),
            _ => None,
        };
        if let Some((field, nexa_ir::Type::Optional(_))) = has_trailing_space {
            out.push_str(&format!(
                ", hasTrailingSpaceOf = {{ segment -> segment.{field} ?: true }}"
            ));
        } else if let Some((field, _)) = has_trailing_space {
            out.push_str(&format!(
                ", hasTrailingSpaceOf = {{ segment -> segment.{field} }}"
            ));
        } else {
            out.push_str(", hasTrailingSpaceOf = { _ -> true }");
        }
        out.push_str(&format!(
            ", position = ({}).toDouble(), isActive = {}, isPlaying = {}, revealEnabled = {}, seekRevision = ({}).toLong(), dimOpacity = {}f, leadTime = {}f, targetOffset = {}f, smoothingDurationMs = {}",
            expression(&reveal.position),
            expression(&reveal.is_active),
            expression(&reveal.is_playing),
            expression(&reveal.reveal_enabled),
            expression(&reveal.seek_revision),
            number(reveal.dim_opacity),
            number(reveal.lead_time),
            number(reveal.target_offset),
            (reveal.smoothing_duration * 1000.0).round() as u32,
        ));
    }
    append_visual_modifier(style, out);
    out.push(')');
}

fn kotlin_number_expression(value: &NumberExpression) -> String {
    crate::generator::engine::expressions::property_number_expression(value)
}

fn append_bool_text_parameter(out: &mut SourceWriter, value: &nexa_ir::BoolExpression, name: &str) {
    match value {
        nexa_ir::BoolExpression::Static(true) => out.push_str(&format!(", {name} = true")),
        nexa_ir::BoolExpression::Static(false) => {}
        nexa_ir::BoolExpression::Dynamic(expression) => out.push_str(&format!(
            ", {name} = {}",
            crate::generator::engine::expressions::expression(expression)
        )),
    }
}

fn append_visual_modifier(style: &TextStyle, out: &mut SourceWriter) {
    let effects = &style.effects;
    let has_modifier = style.opacity.is_some()
        || effects.scale.is_some()
        || effects.scale_y.is_some()
        || effects.offset_y.is_some()
        || effects.rotation.is_some()
        || effects.blur.is_some()
        || effects.clip_rounded.is_some()
        || effects.z_index.is_some();
    if !has_modifier {
        return;
    }
    out.push_str(", modifier = Modifier");
    if let Some(opacity) = &style.opacity {
        match opacity {
            NumberExpression::Static(v) if *v < 1.0 => {
                out.push_str(&format!(".alpha({}f)", number(*v)));
            }
            NumberExpression::Static(_) => {}
            NumberExpression::Dynamic(expr) => {
                out.push_str(&format!(
                    ".alpha(({}).toFloat().coerceIn(0f, 1f))",
                    crate::generator::engine::expressions::expression(expr)
                ));
            }
        }
    }
    if super::graphics_layer::has_active_transform(effects) {
        super::graphics_layer::append_inline(effects, out);
    }
    if let Some(blur) = &effects.blur {
        match blur {
            NumberExpression::Static(v) if *v > 0.0 => {
                out.push_str(&format!(
                    ".blur({}.dp, edgeTreatment = androidx.compose.ui.draw.BlurredEdgeTreatment.Unbounded)",
                    number(*v)
                ));
            }
            NumberExpression::Static(_) => {}
            NumberExpression::Dynamic(expr) => {
                out.push_str(&format!(
                    ".blur(({}).toFloat().coerceAtLeast(0f).dp, edgeTreatment = androidx.compose.ui.draw.BlurredEdgeTreatment.Unbounded)",
                    crate::generator::engine::expressions::expression(expr)
                ));
            }
        }
    }
    if let Some(radius) = effects.clip_rounded {
        out.push_str(&format!(".clip(RoundedCornerShape({}.dp))", number(radius)));
    }
    if let Some(z_index) = &effects.z_index {
        let z_str = match z_index {
            nexa_ir::IntExpression::Static(v) => format!("{v}f"),
            nexa_ir::IntExpression::Dynamic(expr) => format!(
                "({}).toFloat()",
                crate::generator::engine::expressions::expression(expr)
            ),
        };
        out.push_str(&format!(".zIndex({z_str})"));
    }
}

fn kotlin_font_weight(weight: nexa_ir::FontWeight) -> &'static str {
    match weight {
        nexa_ir::FontWeight::Normal => "FontWeight.Normal",
        nexa_ir::FontWeight::Medium => "FontWeight.Medium",
        nexa_ir::FontWeight::Semibold => "FontWeight.SemiBold",
        nexa_ir::FontWeight::Bold => "FontWeight.Bold",
    }
}

#[cfg(test)]
mod tests {
    use super::{render, render_with_catalog};
    use nexa_codegen::SourceWriter;
    use nexa_ir::{Color, ColorValue, Expr, TextStyle, ViewEffects, ViewShadow};

    #[test]
    fn text_emphasis_is_passed_to_the_shared_native_primitive() {
        let mut output = SourceWriter::new();
        render(
            &Expr::String("Emphasis".to_owned()),
            &TextStyle {
                strikethrough: nexa_ir::BoolExpression::Static(true),
                italic: nexa_ir::BoolExpression::Static(true),
                underline: nexa_ir::BoolExpression::Static(true),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains("strikethrough = true, italic = true, underline = true"));
    }

    #[test]
    fn default_text_style_uses_shared_primitive_defaults() {
        let mut output = SourceWriter::new();
        render(
            &Expr::String("Default".to_owned()),
            &TextStyle::default(),
            0,
            &mut output,
        );

        assert_eq!(output.finish(), "NexaTextPrimitive(text = \"Default\")");
    }

    #[test]
    fn explicitly_requested_text_styles_override_shared_defaults() {
        let mut output = SourceWriter::new();
        render(
            &Expr::String("Title".to_owned()),
            &TextStyle {
                font_size: Some(nexa_ir::NumberExpression::Static(23.0)),
                font_weight: Some(nexa_ir::FontWeight::Bold),
                line_height: Some(nexa_ir::NumberExpression::Static(30.0)),
                letter_spacing: Some(nexa_ir::NumberExpression::Static(0.5)),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains("fontSize = 23.sp"));
        assert!(generated.contains("fontWeight = FontWeight.Bold"));
        assert!(generated.contains("lineHeight = 30.sp"));
        assert!(generated.contains("letterSpacing = 0.5.sp"));
        assert!(!generated.contains("selectable = false"));
    }

    #[test]
    fn text_line_limit_is_forwarded_to_the_shared_primitive() {
        let mut output = SourceWriter::new();
        render(
            &Expr::String("This text should truncate at one line".to_owned()),
            &TextStyle {
                line_limit: Some(1.into()),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        assert!(output.finish().contains("maxLines = 1"));
    }

    #[test]
    fn text_shadow_is_applied_to_glyphs_not_a_rounded_rectangle() {
        let mut output = SourceWriter::new();
        render(
            &Expr::String("Shadow".to_owned()),
            &TextStyle {
                effects: ViewEffects {
                    shadow: Some(ViewShadow {
                        radius: nexa_ir::NumberExpression::Static(2.0),
                        x: nexa_ir::NumberExpression::Static(4.0),
                        y: nexa_ir::NumberExpression::Static(2.0),
                        color: nexa_ir::ColorExpression::Static(ColorValue::Static(Color {
                            red: 0,
                            green: 0,
                            blue: 0,
                            alpha: 102,
                        })),
                    }),
                    ..ViewEffects::default()
                },
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains(
            "textShadow = NexaGlyphShadow(color = Color(0x66000000), radius = 2.dp, x = 4.dp, y = 2.dp)"
        ));
        assert!(!generated.contains("dropShadow"));
    }

    #[test]
    fn text_font_design_is_passed_to_the_shared_native_primitive() {
        let mut output = SourceWriter::new();
        render(
            &Expr::String("Serif".to_owned()),
            &TextStyle {
                font_design: Some(nexa_ir::TextFontDesign::Serif),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        assert!(
            output
                .finish()
                .contains("fontFamily = androidx.compose.ui.text.font.FontFamily.Serif")
        );
    }

    #[test]
    fn custom_text_family_resolves_its_static_font_resource_from_the_catalog() {
        let mut catalog = nexa_codegen::FontCatalog::default();
        catalog.insert(nexa_codegen::FontFace {
            family: "Inter".to_owned(),
            weight: nexa_ir::FontWeight::Semibold,
            postscript_name: "Inter-SemiBold".to_owned(),
            android_resource_name: "inter_semibold".to_owned(),
        });
        let mut output = SourceWriter::new();

        render_with_catalog(
            &Expr::String("Assigned tasks".to_owned()),
            &TextStyle {
                font_family: Some("Inter".to_owned()),
                font_weight: Some(nexa_ir::FontWeight::Semibold),
                ..TextStyle::default()
            },
            &catalog,
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains("R.font.inter_semibold"));
        assert!(generated.contains("weight = FontWeight.SemiBold"));
    }

    #[test]
    fn fallback_font_is_registered_at_requested_weight_to_prevent_synthesis() {
        let mut catalog = nexa_codegen::FontCatalog::default();
        catalog.insert(nexa_codegen::FontFace {
            family: "Inter".to_owned(),
            weight: nexa_ir::FontWeight::Normal,
            postscript_name: "Inter-Regular".to_owned(),
            android_resource_name: "inter_regular".to_owned(),
        });
        let mut output = SourceWriter::new();
        render_with_catalog(
            &Expr::String("Tasks".to_owned()),
            &TextStyle {
                font_family: Some("Inter".to_owned()),
                font_weight: Some(nexa_ir::FontWeight::Medium),
                ..TextStyle::default()
            },
            &catalog,
            0,
            &mut output,
        );
        assert!(
            output
                .finish()
                .contains("R.font.inter_regular, weight = FontWeight.Medium")
        );
    }

    #[test]
    fn custom_text_font_family_uses_a_static_android_font_resource() {
        let mut output = SourceWriter::new();
        render(
            &Expr::String("Mazica".to_owned()),
            &TextStyle {
                font_family: Some("Gilroy-Regular".to_owned()),
                font_weight: Some(nexa_ir::FontWeight::Semibold),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains("R.font.gilroy_semibold"));
        assert!(generated.contains("fontWeight = FontWeight.SemiBold"));
        assert!(generated.contains("R.font.gilroy_semibold, weight = FontWeight.SemiBold"));
    }

    #[test]
    fn rounded_text_design_uses_androids_public_typeface_bridge() {
        let mut output = SourceWriter::new();
        render(
            &Expr::String("Rounded".to_owned()),
            &TextStyle {
                font_design: Some(nexa_ir::TextFontDesign::Rounded),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        assert!(output.finish().contains(
            "FontFamily(android.graphics.Typeface.create(\"sans-serif-rounded\", android.graphics.Typeface.NORMAL))"
        ));
    }
}
