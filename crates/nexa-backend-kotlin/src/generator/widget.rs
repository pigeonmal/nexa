//! Target-owned Android Glance widget generation.
//!
//! Glance uses its own composables and cannot host ordinary Compose UI nodes;
//! this renderer deliberately supports only the widget-safe IR subset.

use nexa_codegen::{GeneratedSources, SourceUnit, SourceWriter};
use nexa_ir::{
    Dimension, DimensionExpression, Expr, LayoutKind, ListPlan, Module, Node, NumberExpression,
    Widget, WidgetFamily,
};

use super::engine::{expressions, features::Features};
use crate::generator::utils::number;

type WidgetConfigurationParts<'a> = (&'a str, &'a [(String, nexa_ir::Type)], Vec<&'a str>);

pub(super) fn generate(
    module: &Module,
) -> Result<crate::WidgetGeneratedSources, crate::WidgetGenerationError> {
    for widget in &module.widgets {
        validate_widget(widget)?;
    }
    if module.widgets.is_empty() {
        return Ok(crate::WidgetGeneratedSources {
            sources: nexa_codegen::SourceUnits::new("kt").finish(),
            resources: vec![],
        });
    }
    let widget_modules = module
        .widgets
        .iter()
        .map(|widget| reachable_widget_module(module, widget))
        .collect::<Vec<_>>();
    let mut support_module = widget_modules[0].clone();
    for additional in widget_modules.iter().skip(1) {
        support_module.body.extend(additional.body.clone());
        for function in &additional.functions {
            if !support_module
                .functions
                .iter()
                .any(|current| current.name == function.name)
            {
                support_module.functions.push(function.clone());
            }
        }
        for global in &additional.globals {
            if !support_module
                .globals
                .iter()
                .any(|current| current.name == global.name)
            {
                support_module.globals.push(global.clone());
            }
        }
        support_module.states.extend(additional.states.clone());
    }
    let mut features = Features::analyze(&support_module);
    // Widgets can be started by the launcher before MainActivity. Force the
    // small runtime context holder into the target support units so provider
    // and configuration code can bind their own process context.
    features.facts.capabilities.uses_storage_api = true;
    support_module.states.clear();
    let support = super::generate_units(&support_module, &features);
    let mut imports = support
        .imports
        .lines()
        .filter(|line| line.starts_with("import "))
        .map(str::to_owned)
        .collect::<std::collections::BTreeSet<_>>();
    imports.extend([
        "import androidx.compose.runtime.Composable".to_owned(),
        "import androidx.compose.ui.unit.DpSize".to_owned(),
        "import androidx.compose.ui.unit.dp".to_owned(),
        "import androidx.glance.GlanceModifier".to_owned(),
        "import androidx.glance.LocalSize".to_owned(),
        "import androidx.glance.Image as GlanceImage".to_owned(),
        "import androidx.glance.ImageProvider".to_owned(),
        "import androidx.glance.ColorFilter".to_owned(),
        "import androidx.glance.appwidget.GlanceAppWidget".to_owned(),
        "import androidx.glance.appwidget.GlanceAppWidgetReceiver".to_owned(),
        "import androidx.glance.appwidget.SizeMode".to_owned(),
        "import androidx.glance.appwidget.provideContent".to_owned(),
        "import androidx.glance.layout.Box as GlanceBox".to_owned(),
        "import androidx.glance.layout.Column as GlanceColumn".to_owned(),
        "import androidx.glance.layout.Row as GlanceRow".to_owned(),
        "import androidx.glance.layout.Spacer as GlanceSpacer".to_owned(),
        "import androidx.glance.layout.fillMaxSize".to_owned(),
        "import androidx.glance.layout.height".to_owned(),
        "import androidx.glance.layout.width".to_owned(),
        "import androidx.glance.layout.fillMaxWidth".to_owned(),
        "import androidx.glance.layout.fillMaxHeight".to_owned(),
        "import androidx.glance.layout.padding".to_owned(),
        "import androidx.glance.background".to_owned(),
        "import androidx.glance.appwidget.cornerRadius".to_owned(),
        "import androidx.glance.appwidget.state.updateAppWidgetState".to_owned(),
        "import androidx.glance.appwidget.state.getAppWidgetState".to_owned(),
        "import androidx.datastore.preferences.core.Preferences".to_owned(),
        "import androidx.datastore.preferences.core.stringPreferencesKey".to_owned(),
        "import androidx.activity.ComponentActivity".to_owned(),
        "import androidx.activity.compose.setContent".to_owned(),
        "import androidx.lifecycle.lifecycleScope".to_owned(),
        "import androidx.compose.runtime.*".to_owned(),
        "import androidx.compose.material3.Button".to_owned(),
        "import androidx.compose.material3.Text".to_owned(),
        "import androidx.compose.foundation.layout.*".to_owned(),
        "import androidx.glance.appwidget.GlanceAppWidgetManager".to_owned(),
        "import android.appwidget.AppWidgetManager".to_owned(),
        "import android.os.Bundle".to_owned(),
        "import kotlinx.coroutines.launch".to_owned(),
        "import androidx.glance.action.clickable".to_owned(),
        "import androidx.glance.appwidget.action.actionStartActivity".to_owned(),
        "import androidx.glance.semantics.semantics".to_owned(),
        "import androidx.glance.semantics.contentDescription".to_owned(),
        "import android.content.Intent".to_owned(),
        "import android.net.Uri".to_owned(),
    ]);
    if module
        .widgets
        .iter()
        .any(|widget| widget.configuration.is_some())
    {
        imports.insert("import androidx.compose.ui.res.stringResource".to_owned());
    }
    let mut output_units = support
        .units
        .into_iter()
        .filter(|unit| unit.name != "NexaGenerated.kt")
        .collect::<Vec<_>>();
    output_units.push(SourceUnit {
        name: "NexaWidgetFamily.kt".to_owned(),
        contents: "enum class NexaWidgetFamily { Small, Medium, Large, ExtraLarge }\ntypealias WidgetFamily = NexaWidgetFamily\n\ninternal fun nexaWidgetFamily(size: DpSize): NexaWidgetFamily = when {\n    size.width <= 130.dp && size.height <= 130.dp -> NexaWidgetFamily.Small\n    size.height <= 130.dp -> NexaWidgetFamily.Medium\n    size.width <= 300.dp -> NexaWidgetFamily.Large\n    else -> NexaWidgetFamily.ExtraLarge\n}\n\ninternal fun nexaWidgetColorFromHex(hex: String): androidx.compose.ui.graphics.Color {\n    val digits = hex.removePrefix(\"#\")\n    val hasAlpha = digits.length == 8\n    val parsed = if (digits.length == 6 || hasAlpha) digits.toLongOrNull(16) else null\n    val color = parsed ?: 0xD63031L\n    val red = if (hasAlpha && parsed != null) (color shr 24) and 0xFF else (color shr 16) and 0xFF\n    val green = if (hasAlpha && parsed != null) (color shr 16) and 0xFF else (color shr 8) and 0xFF\n    val blue = if (hasAlpha && parsed != null) (color shr 8) and 0xFF else color and 0xFF\n    val alpha = if (hasAlpha && parsed != null) (color and 0xFF).toFloat() / 255f else 1f\n    return androidx.compose.ui.graphics.Color(red.toFloat() / 255f, green.toFloat() / 255f, blue.toFloat() / 255f, alpha)\n}\n".to_owned(),
    });
    let mut resource_units = Vec::<SourceUnit>::new();
    for widget in &module.widgets {
        let mut out = SourceWriter::new();
        render_widget(widget, module, &mut out)?;
        output_units.push(SourceUnit {
            name: format!("widget-{}.kt", widget.name),
            contents: out.finish(),
        });
        collect_drawables(widget, &widget.body, &mut resource_units)?;
    }
    Ok(crate::WidgetGeneratedSources {
        sources: GeneratedSources {
            imports: format!("{}\n\n", imports.into_iter().collect::<Vec<_>>().join("\n")),
            preamble: support.preamble,
            units: output_units,
        },
        resources: resource_units,
    })
}

fn collect_drawables(
    widget: &Widget,
    nodes: &[Node],
    output: &mut Vec<SourceUnit>,
) -> Result<(), crate::WidgetGenerationError> {
    for node in nodes {
        match node {
            Node::SystemIcon { icon, tint, .. } => {
                let drawable = icon.android_widget_drawable().ok_or_else(|| {
                    crate::WidgetGenerationError {
                        widget: widget.name.clone(),
                        message: format!(
                            "Android Glance has no vector drawable mapping for system icon {icon:?}"
                        ),
                    }
                })?;
                if let Some(tint) = tint {
                    widget_icon_color(tint);
                }
                let resource_name = drawable.resource_name;
                let unit_name = format!("drawable/{resource_name}.xml");
                if !output.iter().any(|unit| unit.name == unit_name) {
                    output.push(SourceUnit {
                        name: unit_name,
                        contents: format!("<vector xmlns:android=\"http://schemas.android.com/apk/res/android\" android:width=\"24dp\" android:height=\"24dp\" android:viewportWidth=\"24\" android:viewportHeight=\"24\"><path android:fillColor=\"#FFFFFFFF\" android:pathData=\"{}\"/></vector>\n", drawable.path_data),
                    });
                }
            }
            Node::Layout { children, .. }
            | Node::Link { children, .. }
            | Node::Accessibility { children, .. } => collect_drawables(widget, children, output)?,
            Node::ViewInsets { child, .. } => {
                collect_drawables(widget, std::slice::from_ref(child.as_ref()), output)?
            }
            Node::If {
                then_body,
                else_body,
                ..
            } => {
                collect_drawables(widget, then_body, output)?;
                if let Some(children) = else_body {
                    collect_drawables(widget, children, output)?;
                }
            }
            Node::FastList { plan } => match plan.as_ref() {
                ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => {
                    collect_drawables(widget, &common.children, output)?
                }
                ListPlan::Sections { .. } => {
                    return Err(crate::WidgetGenerationError {
                        widget: widget.name.clone(),
                        message: "sectioned FastList".to_owned(),
                    });
                }
            },
            _ => {}
        }
    }
    Ok(())
}

fn widget_icon_color(tint: &nexa_ir::ColorExpression) -> String {
    match tint {
        nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Static(color)) => format!(
            "androidx.glance.color.ColorProvider(day = {}, night = {})",
            glance_rgb(*color),
            glance_rgb(*color),
        ),
        nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Adaptive { light, dark }) => {
            format!(
                "androidx.glance.color.ColorProvider(day = {}, night = {})",
                glance_rgb(*light),
                glance_rgb(*dark),
            )
        }
        nexa_ir::ColorExpression::Dynamic(expression) => format!(
            "androidx.glance.unit.ColorProvider(nexaWidgetColorFromHex({}))",
            expressions::expression(expression)
        ),
    }
}

fn glance_rgb(color: nexa_ir::Color) -> String {
    format!(
        "androidx.compose.ui.graphics.Color(0x{:02X}{:02X}{:02X}{:02X}L)",
        color.alpha, color.red, color.green, color.blue
    )
}

fn validate_widget(widget: &Widget) -> Result<(), crate::WidgetGenerationError> {
    fn fail(widget: &Widget, feature: &str) -> crate::WidgetGenerationError {
        crate::WidgetGenerationError {
            widget: widget.name.clone(),
            message: format!("unsupported widget IR: {feature}"),
        }
    }
    fn validate_nodes(widget: &Widget, nodes: &[Node]) -> Result<(), crate::WidgetGenerationError> {
        for node in nodes {
            match node {
                Node::Text { style, .. } => {
                    if style.opacity.is_some()
                        || style.effects.has_modifiers()
                        || style.line_height.is_some()
                        || style.letter_spacing.is_some()
                        || style.selectable
                    {
                        return Err(fail(
                            widget,
                            "Text style property is not supported by Glance",
                        ));
                    }
                }
                Node::Spacer { width, height } => {
                    if matches!(
                        width.as_ref().and_then(DimensionExpression::as_static),
                        Some(Dimension::ParentFraction(_))
                    ) || matches!(
                        height.as_ref().and_then(DimensionExpression::as_static),
                        Some(Dimension::ParentFraction(_))
                    ) {
                        return Err(fail(widget, "parent-relative percentage Spacer dimensions"));
                    }
                }
                Node::Divider { .. } | Node::Shape { .. } => {}
                Node::SystemIcon { icon, .. } => {
                    if icon.android_widget_drawable().is_none() {
                        return Err(fail(
                            widget,
                            &format!("no Android Glance drawable mapping for system icon {icon:?}"),
                        ));
                    }
                }
                Node::Layout {
                    style, children, ..
                } => {
                    if style.min_width.is_some()
                        || style.max_width.is_some()
                        || style.min_height.is_some()
                        || style.max_height.is_some()
                        || style.border_color.is_some()
                        || style.border_width.is_some()
                        || style.opacity.is_some()
                        || style.effects.has_modifiers()
                        || style.animation.is_some()
                    {
                        return Err(fail(
                            widget,
                            "layout style property is not supported by Glance",
                        ));
                    }
                    validate_nodes(widget, children)?;
                }
                Node::ViewInsets {
                    padding,
                    margin,
                    child,
                } => {
                    let has_system_inset = [padding.as_ref(), margin.as_ref()]
                        .into_iter()
                        .flatten()
                        .flat_map(|insets| {
                            [
                                &insets.top,
                                &insets.bottom,
                                &insets.leading,
                                &insets.trailing,
                            ]
                        })
                        .flatten()
                        .filter_map(NumberExpression::dynamic_expr)
                        .any(|expression| {
                            let mut found = false;
                            nexa_ir::walk::walk_expression(expression, &mut |value| {
                                found |= matches!(value, Expr::SystemInset(_));
                            });
                            found
                        });
                    if has_system_inset {
                        return Err(fail(widget, "SystemInsets in a Glance widget"));
                    }
                    validate_nodes(widget, std::slice::from_ref(child.as_ref()))?;
                }
                Node::Accessibility {
                    hint,
                    role,
                    children,
                    ..
                } => {
                    if hint.is_some() || !matches!(role, nexa_ir::AccessibilityRole::None) {
                        return Err(fail(
                            widget,
                            "Glance accessibility currently supports a label without a hint or role",
                        ));
                    }
                    validate_nodes(widget, children)?;
                }
                Node::SelectionScope { children, .. } => validate_nodes(widget, children)?,
                Node::Link { url, children } => {
                    if !matches!(url, Expr::String(_)) {
                        return Err(fail(widget, "Link URL must be a static string"));
                    }
                    validate_nodes(widget, children)?;
                }
                Node::If {
                    then_body,
                    else_body,
                    transition,
                    ..
                } => {
                    if transition.is_some() {
                        return Err(fail(widget, "If transition"));
                    }
                    validate_nodes(widget, then_body)?;
                    if let Some(body) = else_body {
                        validate_nodes(widget, body)?;
                    }
                }
                Node::FastList { plan } => {
                    let common = match plan.as_ref() {
                        ListPlan::Count { common, .. } | ListPlan::Items { common, .. } => common,
                        ListPlan::Sections { .. } => {
                            return Err(fail(widget, "sectioned FastList"));
                        }
                    };
                    if common.axis != nexa_ir::ListAxis::Vertical
                        || common.reverse_layout
                        || common.page_snap
                        || common.item_extent.is_some()
                        || common.key.is_some()
                        || common.scroll_position.is_some()
                        || common.on_end_reached.is_some()
                        || common.on_scroll.is_some()
                        || common.on_move.is_some()
                        || common.swipe_actions.is_some()
                        || common.sticky_header.is_some()
                        || common.refresh.is_some()
                    {
                        return Err(fail(
                            widget,
                            "FastList options outside bounded vertical rows",
                        ));
                    }
                    validate_nodes(widget, &common.children)?;
                }
                _ => return Err(fail(widget, "node outside the widget-safe subset")),
            }
        }
        Ok(())
    }
    if let Some(configuration) = &widget.configuration {
        let nexa_ir::Type::Struct { fields, .. } = &configuration.ty else {
            return Err(fail(widget, "configuration must be a struct"));
        };
        let Expr::Call { arguments, .. } = &configuration.default else {
            return Err(fail(
                widget,
                "configuration default must be a struct constructor",
            ));
        };
        if fields.len() != arguments.len() {
            return Err(fail(
                widget,
                "configuration default field count does not match its struct",
            ));
        }
        for ((_, ty), default) in fields.iter().zip(arguments) {
            let nexa_ir::Type::Enum(enum_name) = ty else {
                return Err(fail(widget, "configuration fields must be enum values"));
            };
            let Expr::EnumValue {
                enum_name: actual_enum,
                case_name,
            } = default
            else {
                return Err(fail(widget, "configuration defaults must be enum cases"));
            };
            if actual_enum != enum_name || case_name.is_empty() {
                return Err(fail(
                    widget,
                    "configuration default enum type does not match its field",
                ));
            }
        }
    }
    validate_nodes(widget, &widget.body)
}

fn kotlin_string(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

fn reachable_widget_module(module: &Module, widget: &Widget) -> Module {
    let mut scoped = module.clone();
    scoped.app_name = format!("{}WidgetContent", widget.name);
    scoped.body = widget.body.clone();
    scoped.widgets.clear();
    scoped.states = vec![nexa_ir::State {
        name: "__nexaWidgetEntryProvider".to_owned(),
        ty: widget.entry_type.clone(),
        initial: widget.entry_provider.clone(),
        mutable: false,
        derived: false,
    }];
    if let Some(placeholder) = &widget.placeholder_provider {
        scoped.states.push(nexa_ir::State {
            name: "__nexaWidgetPlaceholderProvider".to_owned(),
            ty: widget.entry_type.clone(),
            initial: placeholder.clone(),
            mutable: false,
            derived: false,
        });
    }
    scoped.screens.clear();
    scoped.background_tasks.clear();
    scoped.components.clear();
    scoped.on_appear = None;
    scoped.on_appear_async = false;
    scoped.on_disappear = None;
    scoped.on_active = None;
    scoped.on_inactive = None;
    scoped.on_background = None;
    let (functions, globals) = reachable_functions(module, widget);
    scoped.functions = functions;
    scoped.globals = globals;
    scoped
}

fn reachable_functions(
    module: &Module,
    widget: &Widget,
) -> (Vec<nexa_ir::Function>, Vec<nexa_ir::State>) {
    use nexa_ir::walk::{walk_expression, walk_ir};
    use std::collections::{HashSet, VecDeque};
    let declared = module
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect::<HashSet<_>>();
    let mut used = HashSet::<String>::new();
    let mut globals = HashSet::<String>::new();
    {
        let mut visit = |expr: &Expr| {
            walk_expression(expr, &mut |nested| {
                collect_references(nested, &declared, &mut used, &mut globals)
            })
        };
        visit(&widget.entry_provider);
        if let Some(placeholder) = &widget.placeholder_provider {
            visit(placeholder);
        }
        walk_ir(&widget.body, &mut |_| {}, &mut visit);
    }
    let mut pending = used.iter().cloned().collect::<VecDeque<_>>();
    while let Some(name) = pending.pop_front() {
        let Some(function) = module
            .functions
            .iter()
            .find(|function| function.name == name)
        else {
            continue;
        };
        let before = used.clone();
        for local in &function.locals {
            nexa_ir::walk::walk_expression(&local.initial, &mut |expr| {
                collect_references(expr, &declared, &mut used, &mut globals)
            });
        }
        for local in &function.class_initializers {
            nexa_ir::walk::walk_expression(&local.initial, &mut |expr| {
                collect_references(expr, &declared, &mut used, &mut globals)
            });
        }
        nexa_ir::walk::walk_expression(&function.body, &mut |expr| {
            collect_references(expr, &declared, &mut used, &mut globals)
        });
        pending.extend(used.difference(&before).cloned());
    }
    let functions = module
        .functions
        .iter()
        .filter(|function| used.contains(&function.name))
        .cloned()
        .collect::<Vec<_>>();
    let classes = functions
        .iter()
        .filter_map(|function| function.receiver.as_ref())
        .filter_map(|ty| match ty {
            nexa_ir::Type::Class { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let globals = module
        .globals
        .iter()
        .filter(|global| {
            globals.contains(&global.name)
                || global
                    .name
                    .split_once("::")
                    .is_some_and(|(class, _)| classes.contains(class))
        })
        .cloned()
        .collect();
    (functions, globals)
}

fn collect_references(
    expr: &Expr,
    declared: &std::collections::HashSet<&str>,
    used: &mut std::collections::HashSet<String>,
    globals: &mut std::collections::HashSet<String>,
) {
    match expr {
        Expr::Call { name, .. } if declared.contains(name.as_str()) => {
            used.insert(name.clone());
        }
        Expr::State(name, _) | Expr::AnimatedState(name, _) => {
            globals.insert(name.clone());
        }
        _ => {}
    }
}

fn configuration_parts<'a>(
    widget: &'a Widget,
    module: &'a Module,
) -> Result<WidgetConfigurationParts<'a>, crate::WidgetGenerationError> {
    let configuration =
        widget
            .configuration
            .as_ref()
            .ok_or_else(|| crate::WidgetGenerationError {
                widget: widget.name.clone(),
                message: "configuration metadata missing".to_owned(),
            })?;
    let (name, fields) = match &configuration.ty {
        nexa_ir::Type::Struct { name, fields } => (name.as_str(), fields.as_slice()),
        _ => {
            return Err(crate::WidgetGenerationError {
                widget: widget.name.clone(),
                message: "configuration must be a struct".to_owned(),
            });
        }
    };
    let args =
        match &configuration.default {
            Expr::Call {
                name: call_name,
                arguments,
                ..
            } if call_name == name && arguments.len() == fields.len() => arguments,
            _ => return Err(crate::WidgetGenerationError {
                widget: widget.name.clone(),
                message:
                    "configuration default must be a struct constructor with enum case arguments"
                        .to_owned(),
            }),
        };
    let mut cases = Vec::with_capacity(fields.len());
    for ((field, ty), default) in fields.iter().zip(args) {
        let nexa_ir::Type::Enum(enum_name) = ty else {
            return Err(crate::WidgetGenerationError {
                widget: widget.name.clone(),
                message: format!("configuration field `{field}` must use an enum"),
            });
        };
        let decl = module
            .enums
            .iter()
            .find(|declaration| declaration.name == *enum_name)
            .ok_or_else(|| crate::WidgetGenerationError {
                widget: widget.name.clone(),
                message: format!("configuration enum `{enum_name}` is missing"),
            })?;
        let Expr::EnumValue {
            enum_name: default_type,
            case_name,
        } = default
        else {
            return Err(crate::WidgetGenerationError {
                widget: widget.name.clone(),
                message: format!("configuration default for `{field}` must be an enum case"),
            });
        };
        if default_type != enum_name || !decl.cases.iter().any(|case| case == case_name) {
            return Err(crate::WidgetGenerationError {
                widget: widget.name.clone(),
                message: format!("invalid default enum case `{case_name}` for `{field}`"),
            });
        }
        cases.push(case_name.as_str());
    }
    Ok((name, fields, cases))
}

fn config_key(widget: &Widget, field: &str) -> String {
    format!(
        "nexa_widget_{}_{}",
        widget.name.to_lowercase(),
        field.to_lowercase()
    )
}

fn render_preference_configuration(
    widget: &Widget,
    module: &Module,
    configuration: &nexa_ir::WidgetConfiguration,
) -> Result<String, crate::WidgetGenerationError> {
    let (_, fields, defaults) = configuration_parts(widget, module)?;
    let config_type = super::engine::types::kotlin_type(&configuration.ty);
    let args = fields.iter().zip(defaults).map(|((field, ty), default)| {
        let enum_type = super::engine::types::kotlin_type(ty);
        format!("{} = {enum_type}.valueOf(preferences[stringPreferencesKey(\"{}\")] ?: \"{default}\")", nexa_codegen::names::struct_field_name(field), config_key(widget, field))
    }).collect::<Vec<_>>().join(", ");
    Ok(format!("{config_type}({args})"))
}

fn render_configuration_activity(
    widget: &Widget,
    module: &Module,
    out: &mut SourceWriter,
) -> Result<(), crate::WidgetGenerationError> {
    let (_, fields, defaults) = configuration_parts(widget, module)?;
    let widget_type = nexa_codegen::names::widget_name(&widget.name);
    let activity = format!("{widget_type}ConfigurationActivity");
    out.line(format_args!("class {activity} : ComponentActivity() {{"));
    out.line(format_args!(
        "{}",
        "    override fun onCreate(savedInstanceState: Bundle?) {"
    ));
    out.line(format_args!(
        "{}",
        "        super.onCreate(savedInstanceState)"
    ));
    out.line(format_args!("{}", "        NexaRuntime.bind(this)"));
    out.line(format_args!("{}", "        val appWidgetId = intent?.extras?.getInt(AppWidgetManager.EXTRA_APPWIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID) ?: AppWidgetManager.INVALID_APPWIDGET_ID"));
    out.line(format_args!("{}", "        setResult(RESULT_CANCELED, android.content.Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, appWidgetId))"));
    out.line(format_args!(
        "{}",
        "        if (appWidgetId == AppWidgetManager.INVALID_APPWIDGET_ID) { finish(); return }"
    ));
    out.line(format_args!("{}", "        lifecycleScope.launch {"));
    out.line(format_args!("            val glanceId = GlanceAppWidgetManager(this@{activity}).getGlanceIdBy(appWidgetId)"));
    out.line(format_args!(
                "            val existing = {widget_type}().getAppWidgetState<Preferences>(this@{activity}, glanceId)"
    ));
    out.line(format_args!("{}", "            setContent {"));
    out.line(format_args!(
        "{}",
        "                androidx.compose.foundation.layout.Column {"
    ));
    let title = widget
        .configuration_title
        .as_deref()
        .map(str::to_owned)
        .unwrap_or_else(|| nexa_ir::localization::widget_display_name(widget));
    out.line(format_args!(
        "                    Text({})",
        widget_text_resource(&title)
    ));
    if let Some(key) = &widget.configuration_description {
        out.line(format_args!(
            "                    Text({})",
            widget_text_resource(key)
        ));
    }
    for (index, ((field, ty), default)) in fields.iter().zip(defaults).enumerate() {
        let enum_type = super::engine::types::kotlin_type(ty);
        out.line(format_args!("                var selected{index} by remember {{ mutableStateOf({enum_type}.valueOf(existing[stringPreferencesKey({})] ?: \"{default}\")) }}", kotlin_string(&config_key(widget, field))));
        let field_label = nexa_ir::localization::humanize_identifier(field);
        out.line(format_args!(
            "                Text({})",
            widget_text_resource(&field_label)
        ));
        out.line(format_args!(
            "{}",
            "                    androidx.compose.foundation.layout.Row {"
        ));
        if let nexa_ir::Type::Enum(name) = ty {
            let declaration = module
                .enums
                .iter()
                .find(|item| item.name == *name)
                .ok_or_else(|| crate::WidgetGenerationError {
                    widget: widget.name.clone(),
                    message: format!("configuration enum `{name}` is missing"),
                })?;
            for case in &declaration.cases {
                let case_label = nexa_ir::localization::humanize_identifier(case);
                out.line(format_args!("                        Button(onClick = {{ selected{index} = {enum_type}.{case} }}) {{ Text({}) }}", widget_text_resource(&case_label)));
            }
        }
        out.line(format_args!("{}", "                    }"));
        let _ = field;
    }
    out.line(format_args!(
        "                    Button(onClick = {{ lifecycleScope.launch {{"
    ));
    out.line(format_args!(
        "                        updateAppWidgetState(this@{activity}, glanceId) {{ preferences ->"
    ));
    for (index, (field, _)) in fields.iter().enumerate() {
        out.line(format_args!(
            "                            preferences[stringPreferencesKey({})] = selected{index}.name",
            kotlin_string(&config_key(widget, field))
        ));
    }
    out.line(format_args!("{}", "                        }"));
    out.line(format_args!(
        "                        {widget_type}().update(this@{activity}, glanceId)"
    ));
    out.line(format_args!("{}", "                        setResult(RESULT_OK, android.content.Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, appWidgetId))"));
    out.line(format_args!("{}", "                        finish()"));
    out.line(format_args!("{}", "                    }"));
    out.line(format_args!(
        "                    }}) {{ Text({}) }}",
        widget_text_resource("Save")
    ));
    out.line(format_args!("{}", "                }"));
    out.line(format_args!("{}", "            }"));
    out.line(format_args!("{}", "        }"));
    out.line(format_args!("{}", "    }"));
    out.line(format_args!("{}", "}"));
    Ok(())
}

fn render_widget(
    widget: &Widget,
    module: &Module,
    out: &mut SourceWriter,
) -> Result<(), crate::WidgetGenerationError> {
    let widget_type = nexa_codegen::names::widget_name(&widget.name);
    let provider = expressions::expression(&widget.entry_provider);
    let placeholder = expressions::expression(
        widget
            .placeholder_provider
            .as_ref()
            .unwrap_or(&widget.entry_provider),
    );
    let entry_type = super::engine::types::kotlin_type(&widget.entry_type);
    out.line(format_args!("class {widget_type} : GlanceAppWidget() {{"));
    out.line(format_args!(
        "    override val sizeMode: SizeMode = SizeMode.Responsive({})",
        glance_sizes(&widget.families)
    ));
    out.line(format_args!("    override suspend fun provideGlance(context: android.content.Context, id: androidx.glance.GlanceId) {{"));
    out.line(format_args!("{}", "        NexaRuntime.bind(context)"));
    out.line(format_args!(
        "        val nexa_screen_height_dp = context.resources.configuration.screenHeightDp"
    ));
    out.line(format_args!(
        "        val nexa_screen_width_dp = context.resources.configuration.screenWidthDp"
    ));
    if let Some(configuration) = &widget.configuration {
        let preferences = render_preference_configuration(widget, module, configuration)?;
        out.line(format_args!(
            "        val preferences = getAppWidgetState<Preferences>(context, id)"
        ));
        out.line(format_args!(
            "        val nexa_configuration: {} = {preferences}",
            super::engine::types::kotlin_type(&configuration.ty)
        ));
    }
    if widget.entry_provider_throws {
        out.line(format_args!(
            "        val nexa_entry: {entry_type} = try {{"
        ));
        out.line(format_args!("            {provider}"));
        out.line(format_args!(
            "        }} catch (cancelled: kotlinx.coroutines.CancellationException) {{"
        ));
        out.line(format_args!("            throw cancelled"));
        out.line(format_args!("        }} catch (_: Exception) {{"));
        out.line(format_args!("            {placeholder}"));
        out.line(format_args!("        }}"));
    } else {
        out.line(format_args!(
            "        val nexa_entry: {entry_type} = {provider}"
        ));
    }
    out.line(format_args!("{}", "        provideContent {"));
    out.line(format_args!(
        "            val nexa_family = nexaWidgetFamily(LocalSize.current)"
    ));
    if widget.configuration.is_some() {
        out.line(format_args!(
            "            {widget_type}Content(nexa_entry, nexa_configuration, nexa_screen_height_dp, nexa_screen_width_dp, nexa_family)"
        ));
    } else {
        out.line(format_args!(
            "            {widget_type}Content(nexa_entry, nexa_screen_height_dp, nexa_screen_width_dp, nexa_family)"
        ));
    }
    out.line(format_args!("{}", "        }"));
    out.line(format_args!("{}", "    }"));
    out.line(format_args!("{}", "}"));
    out.line(format_args!("{}", ""));
    out.line(format_args!(
        "class {widget_type}Receiver : GlanceAppWidgetReceiver() {{"
    ));
    out.line(format_args!(
        "    override val glanceAppWidget: GlanceAppWidget = {widget_type}()"
    ));
    out.line(format_args!("{}", "}"));
    out.line(format_args!("{}", ""));
    let configuration_parameter = widget
        .configuration
        .as_ref()
        .map(|configuration| {
            format!(
                ", nexa_configuration: {}",
                super::engine::types::kotlin_type(&configuration.ty)
            )
        })
        .unwrap_or_default();
    out.line(format_args!("@Composable\nprivate fun {widget_type}Content(nexa_entry: {entry_type}{configuration_parameter}, nexa_screen_height_dp: Int, nexa_screen_width_dp: Int, nexa_family: NexaWidgetFamily) {{"));
    out.line(format_args!("{}", "    GlanceBox(modifier = GlanceModifier.fillMaxSize().clickable(actionStartActivity(Intent(NexaRuntime.context(), MainActivity::class.java)))) {"));
    render_nodes(&widget.body, 2, out, widget)?;
    out.line(format_args!("{}", "    }"));
    out.line(format_args!("{}", "}"));
    if widget.configuration.is_some() {
        render_configuration_activity(widget, module, out)?;
    }
    Ok(())
}

fn render_nodes(
    nodes: &[Node],
    depth: usize,
    out: &mut SourceWriter,
    widget: &Widget,
) -> Result<(), crate::WidgetGenerationError> {
    if nodes.len() == 1 {
        render_node(&nodes[0], depth, out, widget)?;
    } else {
        render_layout(
            LayoutKind::Column,
            nodes,
            0.0,
            &nexa_ir::ViewStyle::default(),
            depth,
            out,
            widget,
        )?;
    }
    Ok(())
}

fn render_node(
    node: &Node,
    depth: usize,
    out: &mut SourceWriter,
    widget: &Widget,
) -> Result<(), crate::WidgetGenerationError> {
    match node {
        Node::Text { value, style, .. } => {
            let mut parameters = Vec::new();
            if let Some(size) = style.font_size.as_ref() {
                let size = match size {
                    nexa_ir::NumberExpression::Static(size) => {
                        crate::generator::utils::number(*size)
                    }
                    nexa_ir::NumberExpression::Dynamic(expression) => format!(
                        "({}).toFloat()",
                        crate::generator::expressions::expression(expression)
                    ),
                };
                parameters.push(format!("fontSize = {size}.sp"));
            } else if let Some(font_style) = style.font_style {
                parameters.push(format!(
                    "fontSize = {}.sp",
                    glance_text_font_size(font_style)
                ));
            }
            if let Some(weight) = style.font_weight {
                let value = match weight {
                    nexa_ir::FontWeight::Normal => "Normal",
                    nexa_ir::FontWeight::Medium => "Medium",
                    nexa_ir::FontWeight::Semibold => "SemiBold",
                    nexa_ir::FontWeight::Bold => "Bold",
                };
                parameters.push(format!(
                    "fontWeight = androidx.glance.text.FontWeight.{value}"
                ));
            }
            if let Some(font_design) = style.font_design {
                let family = match font_design {
                    nexa_ir::TextFontDesign::Default => None,
                    nexa_ir::TextFontDesign::Serif => Some("androidx.glance.text.FontFamily.Serif"),
                    nexa_ir::TextFontDesign::Rounded => {
                        Some("androidx.glance.text.FontFamily(\"sans-serif-rounded\")")
                    }
                    nexa_ir::TextFontDesign::Monospaced => {
                        Some("androidx.glance.text.FontFamily.Monospace")
                    }
                };
                if let Some(family) = family {
                    parameters.push(format!("fontFamily = {family}"));
                }
            }
            let italic = widget_bool_expression(&style.italic);
            match italic.as_str() {
                "true" => parameters.push("fontStyle = androidx.glance.text.FontStyle.Italic".to_owned()),
                "false" => {}
                _ => parameters.push(format!(
                    "fontStyle = if ({italic}) androidx.glance.text.FontStyle.Italic else androidx.glance.text.FontStyle.Normal"
                )),
            }
            let underline = widget_bool_expression(&style.underline);
            let strikethrough = widget_bool_expression(&style.strikethrough);
            let decoration = match (&style.underline, &style.strikethrough) {
                (nexa_ir::BoolExpression::Static(true), nexa_ir::BoolExpression::Static(true)) => Some(
                    "androidx.glance.text.TextDecoration.Underline + androidx.glance.text.TextDecoration.LineThrough".to_owned(),
                ),
                (nexa_ir::BoolExpression::Static(true), nexa_ir::BoolExpression::Static(false)) => Some("androidx.glance.text.TextDecoration.Underline".to_owned()),
                (nexa_ir::BoolExpression::Static(false), nexa_ir::BoolExpression::Static(true)) => Some("androidx.glance.text.TextDecoration.LineThrough".to_owned()),
                (nexa_ir::BoolExpression::Static(false), nexa_ir::BoolExpression::Static(false)) => None,
                _ => Some(format!(
                    "if ({underline} && {strikethrough}) androidx.glance.text.TextDecoration.Underline + androidx.glance.text.TextDecoration.LineThrough else if ({underline}) androidx.glance.text.TextDecoration.Underline else if ({strikethrough}) androidx.glance.text.TextDecoration.LineThrough else null"
                )),
            };
            if let Some(decoration) = decoration {
                parameters.push(format!("textDecoration = {decoration}"));
            }
            if let Some(color) = style.color.as_ref() {
                parameters.push(format!("color = {}", glance_color(color)));
            }
            if let Some(alignment) = style.alignment {
                let value = match alignment {
                    nexa_ir::TextAlignment::Leading => "Start",
                    nexa_ir::TextAlignment::Center => "Center",
                    nexa_ir::TextAlignment::Trailing => "End",
                };
                parameters.push(format!(
                    "textAlign = androidx.glance.text.TextAlign.{value}"
                ));
            }
            let suffix = if parameters.is_empty() {
                String::new()
            } else {
                format!(
                    ", style = androidx.glance.text.TextStyle({})",
                    parameters.join(", ")
                )
            };
            let max_lines = style
                .line_limit
                .as_ref()
                .map(|limit| {
                    format!(
                        ", maxLines = {}",
                        expressions::property_int_expression(limit)
                    )
                })
                .unwrap_or_default();
            out.line_at(
                depth,
                format_args!(
                    "androidx.glance.text.Text(text = {}{}{})",
                    expressions::expression(value),
                    suffix,
                    max_lines
                ),
            );
        }
        Node::Spacer { width, height } => {
            let modifier = match (width, height) {
                (Some(width), Some(height)) => format!(
                    "GlanceModifier{}{}",
                    glance_spacer_dimension(width, true),
                    glance_spacer_dimension(height, false)
                ),
                (Some(width), None) => {
                    format!("GlanceModifier{}", glance_spacer_dimension(width, true))
                }
                (None, Some(height)) => {
                    format!("GlanceModifier{}", glance_spacer_dimension(height, false))
                }
                (None, None) => "GlanceModifier.defaultWeight()".to_owned(),
            };
            out.line_at(depth, format_args!("GlanceSpacer(modifier = {modifier})"));
        }
        Node::Divider { thickness, color } => {
            let thickness = match thickness {
                nexa_ir::NumberExpression::Static(value) => format!("{value}.dp"),
                nexa_ir::NumberExpression::Dynamic(expression) => format!(
                    "({}).toFloat().coerceAtLeast(0f).dp",
                    expressions::expression(expression)
                ),
            };
            out.line_at(depth, format_args!("GlanceBox(modifier = GlanceModifier.fillMaxWidth().height({thickness}).background({})) {{}}", glance_color(color)))
        }
        Node::Shape {
            shape,
            width,
            height,
            fill,
            ..
        } => {
            let width_dp = match width {
                NumberExpression::Static(v) => number(*v),
                NumberExpression::Dynamic(_) => expressions::property_number_expression(width),
            };
            let height_dp = match height {
                NumberExpression::Static(v) => number(*v),
                NumberExpression::Dynamic(_) => expressions::property_number_expression(height),
            };
            let radius = match shape {
                nexa_ir::ButtonShape::Capsule => match height {
                    NumberExpression::Static(h) => number(*h / 2.0),
                    NumberExpression::Dynamic(_) => format!("({height_dp} / 2f)"),
                },
                nexa_ir::ButtonShape::Circle => match (width, height) {
                    (NumberExpression::Static(w), NumberExpression::Static(h)) => {
                        number(w.min(*h) / 2.0)
                    }
                    _ => format!("(kotlin.math.min({width_dp}, {height_dp}) / 2f)"),
                },
                nexa_ir::ButtonShape::Rounded(radius) => number(*radius),
            };
            let fill = match fill {
                nexa_ir::ColorExpression::Static(_) => glance_color(fill),
                nexa_ir::ColorExpression::Dynamic(expression) => format!(
                    "nexaWidgetColorFromHex({})",
                    crate::generator::engine::expressions::expression(expression),
                ),
            };
            out.line_at(
                depth,
                format_args!(
                    "GlanceBox(modifier = GlanceModifier.width({width_dp}.dp).height({height_dp}.dp).background({fill}).cornerRadius({radius}.dp)) {{}}",
                ),
            );
        }
        Node::Layout {
            kind,
            children,
            gap,
            style,
        } => render_layout(*kind, children, gap, style, depth, out, widget)?,
        Node::ViewInsets {
            padding,
            margin,
            child,
        } => {
            let values = [padding.as_ref(), margin.as_ref()]
                .into_iter()
                .flatten()
                .fold(
                    [
                        String::from("0f"),
                        String::from("0f"),
                        String::from("0f"),
                        String::from("0f"),
                    ],
                    |mut total, insets| {
                        for (index, edge) in [
                            &insets.top,
                            &insets.leading,
                            &insets.bottom,
                            &insets.trailing,
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            match edge {
                                Some(NumberExpression::Static(v)) => {
                                    total[index] = format!("({} + {v}f)", total[index]);
                                }
                                Some(NumberExpression::Dynamic(expression)) => {
                                    total[index] = format!(
                                        "({} + ({}).toFloat())",
                                        total[index],
                                        expressions::expression(expression)
                                    );
                                }
                                None => {}
                            }
                        }
                        total
                    },
                );
            out.line_at(depth, format_args!("GlanceBox(modifier = GlanceModifier.padding(top = {}.dp, start = {}.dp, bottom = {}.dp, end = {}.dp)) {{", values[0], values[1], values[2], values[3]));
            render_node(child, depth + 1, out, widget)?;
            out.line_at(depth, format_args!("}}"));
        }
        Node::If {
            condition,
            then_body,
            else_body,
            ..
        } => {
            out.line_at(
                depth,
                format_args!("if ({}) {{", expressions::expression(condition)),
            );
            render_nodes(then_body, depth + 1, out, widget)?;
            if let Some(children) = else_body {
                out.line_at(depth, format_args!("}} else {{"));
                render_nodes(children, depth + 1, out, widget)?;
            }
            out.line_at(depth, format_args!("}}"));
        }
        Node::Link { url, children } => {
            out.line_at(depth, format_args!("GlanceBox(modifier = GlanceModifier.clickable(actionStartActivity(Intent(Intent.ACTION_VIEW, Uri.parse({}))))) {{", expressions::expression(url)));
            render_nodes(children, depth + 1, out, widget)?;
            out.line_at(depth, format_args!("}}"));
        }
        Node::SelectionScope {
            binding,
            selector,
            children,
            ..
        } => {
            out.line_at(depth, format_args!("run {{"));
            let selector = expressions::expression(selector);
            if let Some(binding) = binding {
                out.line_at(depth + 1, format_args!("val {binding} = {selector}"));
            } else {
                out.line_at(depth + 1, format_args!("{selector}"));
            }
            render_nodes(children, depth + 1, out, widget)?;
            out.line_at(depth, format_args!("}}"));
        }
        Node::Accessibility {
            label,
            value,
            children,
            ..
        } => {
            let description = value.as_ref().map_or_else(
                || expressions::expression(label),
                |value| {
                    format!(
                        "run {{ val label = {}; val value = {}; if (value.isEmpty()) label else \"$label, $value\" }}",
                        expressions::expression(label),
                        expressions::expression(value)
                    )
                },
            );
            out.line_at(
                depth,
                format_args!(
                    "GlanceBox(modifier = GlanceModifier.semantics {{ contentDescription = {} }}) {{",
                    description
                ),
            );
            render_nodes(children, depth + 1, out, widget)?;
            out.line_at(depth, format_args!("}}"));
        }
        Node::FastList { plan } => match plan.as_ref() {
            ListPlan::Count { count, common } => {
                let index = nexa_codegen::names::state_name(&common.index);
                out.line_at(depth, format_args!("GlanceColumn {{"));
                out.line_at(
                    depth + 1,
                    format_args!(
                        "for ({index} in 0 until maxOf({}, 0)) {{",
                        expressions::expression(count)
                    ),
                );
                render_nodes(&common.children, depth + 2, out, widget)?;
                out.line_at(depth + 1, format_args!("}}"));
                out.line_at(depth, format_args!("}}"));
            }
            ListPlan::Items {
                collection,
                item,
                common,
                ..
            } => {
                let values = format!("__nexaWidgetItems{}", common.index);
                let index = nexa_codegen::names::state_name(&common.index);
                let item = nexa_codegen::names::state_name(item);
                out.line_at(depth, format_args!("GlanceColumn {{"));
                out.line_at(
                    depth + 1,
                    format_args!("val {values} = {}", expressions::expression(collection)),
                );
                out.line_at(
                    depth + 1,
                    format_args!("for ({index} in 0 until {values}.size) {{"),
                );
                out.line_at(depth + 2, format_args!("val {item} = {values}[{index}]"));
                render_nodes(&common.children, depth + 2, out, widget)?;
                out.line_at(depth + 1, format_args!("}}"));
                out.line_at(depth, format_args!("}}"));
            }
            ListPlan::Sections { .. } => {
                return Err(crate::WidgetGenerationError {
                    widget: widget.name.clone(),
                    message: "sectioned FastList".to_owned(),
                });
            }
        },
        Node::SystemIcon {
            icon,
            description,
            size,
            tint,
        } => {
            let drawable =
                icon.android_widget_drawable()
                    .ok_or_else(|| crate::WidgetGenerationError {
                        widget: widget.name.clone(),
                        message: format!(
                            "no Android Glance drawable mapping for system icon {icon:?}"
                        ),
                    })?;
            let color_filter = tint
                .as_ref()
                .map(|tint| format!("ColorFilter.tint({})", widget_icon_color(tint)))
                .unwrap_or_else(|| "null".to_owned());
            let resource_name = drawable.resource_name;
            let content_description = description
                .as_deref()
                .filter(|description| !description.is_empty())
                .map(kotlin_string)
                .unwrap_or_else(|| "null".to_owned());
            let size_arg = match size {
                Some(NumberExpression::Static(v)) => format!("{v}.dp"),
                Some(NumberExpression::Dynamic(_)) => {
                    format!(
                        "{}.dp",
                        expressions::property_number_expression(size.as_ref().expect("dynamic"))
                    )
                }
                None => "24.dp".to_owned(),
            };
            out.line_at(depth, format_args!("GlanceImage(provider = ImageProvider(R.drawable.{resource_name}), contentDescription = {content_description}, alpha = 1f, colorFilter = {color_filter}, modifier = GlanceModifier.width({size_arg}).height({size_arg}))"));
        }
        _ => {
            return Err(crate::WidgetGenerationError {
                widget: widget.name.clone(),
                message: "unsupported widget node reached backend renderer".to_owned(),
            });
        }
    }
    Ok(())
}

fn widget_bool_expression(value: &nexa_ir::BoolExpression) -> String {
    match value {
        nexa_ir::BoolExpression::Static(value) => value.to_string(),
        nexa_ir::BoolExpression::Dynamic(expression) => expressions::expression(expression),
    }
}

fn glance_text_font_size(style: nexa_ir::TextFontStyle) -> u8 {
    match style {
        nexa_ir::TextFontStyle::LargeTitle => 34,
        nexa_ir::TextFontStyle::Title => 28,
        nexa_ir::TextFontStyle::Title2 => 22,
        nexa_ir::TextFontStyle::Title3 => 20,
        nexa_ir::TextFontStyle::Headline => 17,
        nexa_ir::TextFontStyle::Subheadline => 15,
        nexa_ir::TextFontStyle::Body => 17,
        nexa_ir::TextFontStyle::Callout => 16,
        nexa_ir::TextFontStyle::Footnote => 13,
        nexa_ir::TextFontStyle::Caption => 12,
        nexa_ir::TextFontStyle::Caption2 => 11,
    }
}

fn render_layout(
    kind: LayoutKind,
    children: &[Node],
    spacing: impl Into<nexa_ir::NumberExpression>,
    style: &nexa_ir::ViewStyle,
    depth: usize,
    out: &mut SourceWriter,
    widget: &Widget,
) -> Result<(), crate::WidgetGenerationError> {
    let spacing = spacing.into();
    let mut modifiers = Vec::new();
    if let Some(width) = &style.width {
        match width {
            DimensionExpression::Static(Dimension::Fixed(value)) => {
                modifiers.push(format!("width({}.dp)", number(*value)))
            }
            DimensionExpression::Static(Dimension::ScreenWidthFraction(fraction)) => modifiers
                .push(format!(
                    "width((nexa_screen_width_dp.toFloat() * {}f).dp)",
                    number(*fraction)
                )),
            DimensionExpression::Static(Dimension::Fill) => {
                modifiers.push("fillMaxWidth()".to_owned())
            }
            DimensionExpression::Static(
                Dimension::ParentFraction(_) | Dimension::ScreenHeightFraction(_),
            ) => {}
            DimensionExpression::Dynamic(expr) => modifiers.push(format!(
                "width(({}).toFloat().dp)",
                expressions::expression(expr)
            )),
        }
    }
    if let Some(height) = &style.height {
        match height {
            DimensionExpression::Static(Dimension::Fixed(value)) => {
                modifiers.push(format!("height({}.dp)", number(*value)))
            }
            DimensionExpression::Static(Dimension::ScreenHeightFraction(fraction)) => modifiers
                .push(format!(
                    "height((nexa_screen_height_dp.toFloat() * {}f).dp)",
                    number(*fraction)
                )),
            DimensionExpression::Static(Dimension::Fill) => {
                modifiers.push("fillMaxHeight()".to_owned())
            }
            DimensionExpression::Static(
                Dimension::ParentFraction(_) | Dimension::ScreenWidthFraction(_),
            ) => {}
            DimensionExpression::Dynamic(expr) => modifiers.push(format!(
                "height(({}).toFloat().dp)",
                expressions::expression(expr)
            )),
        }
    }
    if let Some(background) = style.background.as_ref() {
        modifiers.push(format!("background({})", glance_color(background)));
    }
    if let Some(radius) = &style.corner_radius {
        let radius_dp = match radius {
            NumberExpression::Static(v) => format!("{v}.dp"),
            NumberExpression::Dynamic(_) => {
                format!("{}.dp", expressions::property_number_expression(radius))
            }
        };
        modifiers.push(format!("cornerRadius({radius_dp})"));
    }
    if kind == LayoutKind::Row && style.horizontal_arrangement.is_some() && style.width.is_none() {
        modifiers.insert(0, "fillMaxWidth()".to_owned());
    }
    let mut arguments = Vec::new();
    if !modifiers.is_empty() {
        arguments.push(format!("modifier = GlanceModifier.{}", modifiers.join(".")));
    }
    let container = match kind {
        LayoutKind::Column => "GlanceColumn",
        LayoutKind::Row => "GlanceRow",
        LayoutKind::Stack => "GlanceBox",
    };
    if kind == LayoutKind::Row
        && let Some(arrangement) = style.horizontal_arrangement
    {
        let alignment = match arrangement {
            nexa_ir::HorizontalArrangement::Start => "Start",
            nexa_ir::HorizontalArrangement::Center => "CenterHorizontally",
            nexa_ir::HorizontalArrangement::End => "End",
        };
        arguments.push(format!(
            "horizontalAlignment = androidx.glance.layout.Alignment.Horizontal.{alignment}"
        ));
    }
    let alignment = match (kind, style.alignment) {
        (LayoutKind::Column, Some(nexa_ir::Alignment::Start)) => {
            "horizontalAlignment = androidx.glance.layout.Alignment.Horizontal.Start".to_owned()
        }
        (LayoutKind::Column, Some(nexa_ir::Alignment::Center)) => {
            "horizontalAlignment = androidx.glance.layout.Alignment.Horizontal.CenterHorizontally"
                .to_owned()
        }
        (LayoutKind::Column, Some(nexa_ir::Alignment::End)) => {
            "horizontalAlignment = androidx.glance.layout.Alignment.Horizontal.End".to_owned()
        }
        (LayoutKind::Row, Some(nexa_ir::Alignment::Start)) => {
            "verticalAlignment = androidx.glance.layout.Alignment.Vertical.Top".to_owned()
        }
        (LayoutKind::Row, Some(nexa_ir::Alignment::Center)) => {
            "verticalAlignment = androidx.glance.layout.Alignment.Vertical.CenterVertically"
                .to_owned()
        }
        (LayoutKind::Row, Some(nexa_ir::Alignment::End)) => {
            "verticalAlignment = androidx.glance.layout.Alignment.Vertical.Bottom".to_owned()
        }
        (LayoutKind::Stack, Some(nexa_ir::Alignment::Start)) => {
            "contentAlignment = androidx.glance.layout.Alignment.TopStart".to_owned()
        }
        (LayoutKind::Stack, Some(nexa_ir::Alignment::Center)) => {
            "contentAlignment = androidx.glance.layout.Alignment.Center".to_owned()
        }
        (LayoutKind::Stack, Some(nexa_ir::Alignment::End)) => {
            "contentAlignment = androidx.glance.layout.Alignment.BottomEnd".to_owned()
        }
        _ => String::new(),
    };
    if !alignment.is_empty() {
        arguments.push(alignment);
    }
    let arguments = arguments.join(", ");
    out.line_at(depth, format_args!("{container}({arguments}) {{"));
    for (index, child) in children.iter().enumerate() {
        if index > 0
            && match &spacing {
                nexa_ir::NumberExpression::Static(value) => *value > 0.0,
                nexa_ir::NumberExpression::Dynamic(_) => true,
            }
        {
            let dimension = match kind {
                LayoutKind::Row => "width",
                _ => "height",
            };
            out.line_at(
                depth + 1,
                format_args!(
                    "GlanceSpacer(modifier = GlanceModifier.{dimension}({}.dp))",
                    match &spacing {
                        nexa_ir::NumberExpression::Static(value) => format!("{}f", number(*value)),
                        nexa_ir::NumberExpression::Dynamic(expression) => format!(
                            "({}).toFloat().coerceAtLeast(0f)",
                            expressions::expression(expression)
                        ),
                    }
                ),
            );
        }
        render_node(child, depth + 1, out, widget)?;
    }
    out.line_at(depth, format_args!("}}"));
    Ok(())
}

fn glance_spacer_dimension(dimension: &DimensionExpression, width_axis: bool) -> String {
    match dimension {
        DimensionExpression::Static(Dimension::Fixed(value)) => format!(
            ".{}({}.dp)",
            if width_axis { "width" } else { "height" },
            number(*value)
        ),
        DimensionExpression::Static(Dimension::ScreenWidthFraction(fraction)) if width_axis => {
            format!(
                ".width((nexa_screen_width_dp.toFloat() * {}f).dp)",
                number(*fraction)
            )
        }
        DimensionExpression::Static(Dimension::ScreenHeightFraction(fraction)) if !width_axis => {
            format!(
                ".height((nexa_screen_height_dp.toFloat() * {}f).dp)",
                number(*fraction)
            )
        }
        DimensionExpression::Static(Dimension::Fill) => {
            format!(".fillMax{}()", if width_axis { "Width" } else { "Height" })
        }
        DimensionExpression::Static(
            Dimension::ParentFraction(_)
            | Dimension::ScreenWidthFraction(_)
            | Dimension::ScreenHeightFraction(_),
        ) => String::new(),
        DimensionExpression::Dynamic(expr) => format!(
            ".{}(({}).toFloat().dp)",
            if width_axis { "width" } else { "height" },
            expressions::expression(expr)
        ),
    }
}

fn glance_color(expression: &nexa_ir::ColorExpression) -> String {
    fn value(color: nexa_ir::Color) -> String {
        format!(
            "androidx.compose.ui.graphics.Color(0x{:02X}{:02X}{:02X}{:02X}L)",
            color.alpha, color.red, color.green, color.blue
        )
    }
    match expression {
        nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Static(color)) => format!(
            "androidx.glance.color.ColorProvider(day = {}, night = {})",
            value(*color),
            value(*color)
        ),
        nexa_ir::ColorExpression::Static(nexa_ir::ColorValue::Adaptive { light, dark }) => format!(
            "androidx.glance.color.ColorProvider(day = {}, night = {})",
            value(*light),
            value(*dark)
        ),
        nexa_ir::ColorExpression::Dynamic(expression) => format!(
            "androidx.glance.unit.ColorProvider(nexaWidgetColorFromHex({}))",
            crate::generator::engine::expressions::expression(expression)
        ),
    }
}

fn glance_sizes(families: &[WidgetFamily]) -> String {
    let sizes = families
        .iter()
        .map(|family| match family {
            WidgetFamily::Small => "DpSize(110.dp, 110.dp)".to_owned(),
            WidgetFamily::Medium => "DpSize(250.dp, 110.dp)".to_owned(),
            WidgetFamily::Large => "DpSize(250.dp, 180.dp)".to_owned(),
            WidgetFamily::ExtraLarge => "DpSize(375.dp, 245.dp)".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("setOf({sizes})")
}

fn widget_text_resource(text: &str) -> String {
    format!(
        "stringResource(R.string.{})",
        nexa_codegen::names::localization_resource_name(text)
    )
}

#[cfg(test)]
mod tests {
    use super::{generate, render_layout};
    use nexa_codegen::SourceWriter;
    use nexa_ir::{
        Alignment, Expr, HorizontalArrangement, LayoutKind, Module, Node, StructDecl, TextStyle,
        Type, ViewStyle, Widget, WidgetFamily,
    };

    #[test]
    fn glance_rows_map_horizontal_arrangement_and_expand_when_width_is_unspecified() {
        let widget = Widget {
            name: "Tasks".into(),
            display_name: None,
            description: None,
            configuration_title: None,
            configuration_description: None,
            configuration: None,
            entry_provider: Expr::String("entry".into()),
            placeholder_provider: None,
            entry_provider_async: false,
            entry_provider_throws: false,
            entry_type: Type::String,
            families: vec![WidgetFamily::Small],
            refresh_seconds: 1800,
            body: vec![],
        };
        let children = [Node::Text {
            value: Expr::String("Row content".into()),
            style: TextStyle::default(),
        }];

        for (arrangement, native_alignment) in [
            (HorizontalArrangement::Start, "Start"),
            (HorizontalArrangement::Center, "CenterHorizontally"),
            (HorizontalArrangement::End, "End"),
        ] {
            let mut output = SourceWriter::new();
            render_layout(
                LayoutKind::Row,
                &children,
                0.0,
                &ViewStyle {
                    horizontal_arrangement: Some(arrangement),
                    alignment: Some(Alignment::End),
                    ..ViewStyle::default()
                },
                0,
                &mut output,
                &widget,
            )
            .expect("Glance Row arrangement should generate");
            let source = output.finish();
            assert!(source.contains("GlanceModifier.fillMaxWidth()"), "{source}");
            assert!(
                source.contains(&format!(
                    "horizontalAlignment = androidx.glance.layout.Alignment.Horizontal.{native_alignment}"
                )),
                "{source}"
            );
            assert_eq!(
                source
                    .matches("horizontalAlignment = androidx.glance.layout.Alignment.Horizontal.")
                    .count(),
                1,
                "each Glance Row should emit one main-axis arrangement: {source}"
            );
            assert!(
                source.contains(
                    "verticalAlignment = androidx.glance.layout.Alignment.Vertical.Bottom"
                )
            );
        }

        let mut output = SourceWriter::new();
        render_layout(
            LayoutKind::Row,
            &children,
            0.0,
            &ViewStyle {
                width: Some(nexa_ir::Dimension::Fixed(280.0).into()),
                horizontal_arrangement: Some(HorizontalArrangement::Center),
                ..ViewStyle::default()
            },
            0,
            &mut output,
            &widget,
        )
        .expect("fixed-width Glance Row arrangement should generate");
        let source = output.finish();
        assert!(source.contains("GlanceModifier.width(280.dp)"), "{source}");
        assert!(
            !source.contains("GlanceModifier.fillMaxWidth()"),
            "{source}"
        );
        assert!(source.contains(
            "horizontalAlignment = androidx.glance.layout.Alignment.Horizontal.CenterHorizontally"
        ));
    }

    #[test]
    fn emits_glance_receiver_provider_and_widget_composables() {
        let mut module = Module {
            app_name: "Example".into(),
            plugins: vec![],
            plugin_assets: vec![],
            enums: vec![],
            structs: vec![StructDecl {
                name: "WidgetEntry".into(),
                fields: vec![],
            }],
            functions: vec![],
            background_tasks: vec![],
            states: vec![],
            globals: vec![],
            screens: vec![],
            widgets: vec![],
            components: vec![],
            body: vec![],
            status_bar: None,
            direction: None,
            on_appear: None,
            on_appear_async: false,
            on_disappear: None,
            on_active: None,
            on_inactive: None,
            on_background: None,
        };
        module.widgets.push(Widget {
            name: "Tasks".into(),
            display_name: None,
            description: None,
            configuration_title: None,
            configuration_description: None,
            configuration: None,
            entry_provider: Expr::Call {
                name: "WidgetEntry.current".into(),
                arguments: vec![],
                return_type: Type::Struct {
                    name: "WidgetEntry".into(),
                    fields: vec![],
                },
                is_async: false,
                is_throwing: false,
                is_constructor: false,
            },
            placeholder_provider: None,
            entry_provider_async: false,
            entry_provider_throws: false,
            entry_type: Type::Struct {
                name: "WidgetEntry".into(),
                fields: vec![],
            },
            families: vec![WidgetFamily::Small, WidgetFamily::Medium],
            refresh_seconds: 1800,
            body: vec![
                Node::Text {
                    value: Expr::String("Tasks".into()),
                    style: TextStyle {
                        font_style: Some(nexa_ir::TextFontStyle::Subheadline),
                        font_design: Some(nexa_ir::TextFontDesign::Monospaced),
                        strikethrough: nexa_ir::BoolExpression::Static(true),
                        italic: nexa_ir::BoolExpression::Static(true),
                        underline: nexa_ir::BoolExpression::Static(true),
                        ..TextStyle::default()
                    },
                },
                Node::Accessibility {
                    label: Expr::String("Calendar".into()),
                    hint: None,
                    value: None,
                    role: nexa_ir::AccessibilityRole::None,
                    children: vec![Node::SystemIcon {
                        icon: nexa_ir::SystemIcon::Shared("calendar".into()),
                        description: Some(String::new()),
                        size: Some(16.0.into()),
                        tint: Some(nexa_ir::ColorExpression::Static(
                            nexa_ir::ColorValue::Static(nexa_ir::Color {
                                red: 0,
                                green: 0,
                                blue: 0,
                                alpha: 255,
                            }),
                        )),
                    }],
                },
            ],
        });
        let generated = generate(&module).expect("valid widget IR");
        let source = generated
            .sources
            .units
            .iter()
            .find(|unit| unit.name == "widget-Tasks.kt")
            .map(|unit| unit.contents.as_str())
            .unwrap_or_default();
        assert!(source.contains("GlanceAppWidgetReceiver"));
        assert!(source.contains("provideGlance"));
        assert!(source.contains(
            "Text(text = \"Tasks\", style = androidx.glance.text.TextStyle(fontSize = 15.sp, fontFamily = androidx.glance.text.FontFamily.Monospace, fontStyle = androidx.glance.text.FontStyle.Italic"
        ));
        assert!(source.contains("fontSize = 15.sp"));
        assert!(source.contains("fontFamily = androidx.glance.text.FontFamily.Monospace"));
        assert!(source.contains("fontStyle = androidx.glance.text.FontStyle.Italic"));
        assert!(source.contains("textDecoration = androidx.glance.text.TextDecoration.Underline + androidx.glance.text.TextDecoration.LineThrough"));
        assert!(generated.sources.units.iter().any(|unit| {
            unit.name == "NexaWidgetFamily.kt"
                && unit.contents.contains("internal fun nexaWidgetFamily")
                && unit
                    .contents
                    .contains("internal fun nexaWidgetColorFromHex")
        }));
        assert!(source.contains("contentDescription = \"Calendar\""));
        assert!(
            generated
                .resources
                .iter()
                .any(|resource| resource.name == "drawable/nexa_widget_calendar.xml")
        );

        let widget = &mut module.widgets[0];
        widget.entry_provider = Expr::Await(Box::new(Expr::Call {
            name: "WidgetEntry.load".into(),
            arguments: vec![],
            return_type: Type::Struct {
                name: "WidgetEntry".into(),
                fields: vec![],
            },
            is_async: true,
            is_throwing: false,
            is_constructor: false,
        }));
        widget.placeholder_provider = Some(Expr::Call {
            name: "WidgetEntry.loading".into(),
            arguments: vec![],
            return_type: Type::Struct {
                name: "WidgetEntry".into(),
                fields: vec![],
            },
            is_async: false,
            is_throwing: false,
            is_constructor: false,
        });
        widget.entry_provider_async = true;
        let generated = generate(&module).expect("valid async widget IR");
        let source = generated
            .sources
            .units
            .iter()
            .find(|unit| unit.name == "widget-Tasks.kt")
            .map(|unit| unit.contents.as_str())
            .unwrap_or_default();
        assert!(
            source.contains("val nexa_entry: NexaWidgetEntry = NexaWidgetEntry.nexa_fn_load()"),
            "{source}"
        );
        assert!(source.find("val nexa_entry:").unwrap() < source.find("provideContent {").unwrap());
    }
}
