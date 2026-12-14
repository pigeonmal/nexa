use nexa_codegen::SourceWriter;
use nexa_ir::adaptive_layout::{LayoutEdge, ScrollOwnerResolution};
use nexa_ir::{
    Dimension, DimensionExpression, EdgeInsets, Expr, IconSource, LayoutKind, Module, Node,
    NodeKind, NumberExpression, SystemIcon, ToolbarPlacement, ViewStyle,
};

use crate::generator::{
    accessibility, bottom_bar, bottom_sheet, controls, dialogs, features::Features, images, input,
    keyboard, layout, links, lists, navigation, refresh, system_icons, utils::indent,
};

use super::canvas;
use super::conditional;
use super::{RenderScope, adaptive_layout, appearance};
use crate::generator::components::scroll_view;
use crate::generator::components::split_view;
use crate::generator::components::text;

pub(crate) fn render_node(
    node: &Node,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    render_node_with_linear_parent(node, module, features, depth, out, false);
}

pub(crate) fn render_node_with_linear_parent(
    node: &Node,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
    linear_parent: bool,
) {
    let scope = RenderScope { module, features };
    match node {
        Node::ViewInsets {
            padding,
            margin,
            child,
        } => {
            if let Node::Form {
                show_dividers,
                background,
                children,
                ..
            } = child.as_ref()
            {
                let content_padding = padding.as_ref().map(kotlin_padding_values);
                let margin = margin
                    .as_ref()
                    .map(kotlin_padding_values)
                    .map(|values| format!("Modifier.padding({values})"));
                layout::render_form(
                    *show_dividers,
                    background.clone(),
                    children,
                    Some(layout::FormInsets {
                        content_padding,
                        margin,
                    }),
                    &scope,
                    depth,
                    out,
                );
            } else {
                let padding = kotlin_insets("padding", padding.as_ref());
                let margin = kotlin_insets("margin", margin.as_ref());
                let scroll_content = matches!(
                    child.as_ref(),
                    Node::FastList { .. }
                        | Node::ScrollView { .. }
                        | Node::KeyboardAware { .. }
                        | Node::RefreshControl { .. }
                );
                let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::ViewInsets)
                    .kotlin_primitive
                    .expect("ViewInsets primitive must come from its shared component contract");
                out.line_at(
                    depth,
                    format_args!(
                        "{primitive}({padding}, {margin}, scrollContent = {scroll_content}) {{"
                    ),
                );
                render_node(child, module, features, depth + 1, out);
                out.line_at(depth, format_args!("}}"));
            }
        }
        Node::SafeAreaInset {
            plan,
            content,
            children,
        } => {
            let edge = match plan.edge {
                LayoutEdge::Top => "NexaSafeAreaEdge.Top",
                LayoutEdge::Bottom => "NexaSafeAreaEdge.Bottom",
                LayoutEdge::Leading => "NexaSafeAreaEdge.Leading",
                LayoutEdge::Trailing => "NexaSafeAreaEdge.Trailing",
            };
            let accommodates_endpoint = matches!(
                plan.scroll_owner,
                ScrollOwnerResolution::Unique(_) | ScrollOwnerResolution::RouteHost
            );
            let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::SafeAreaInset)
                .kotlin_primitive
                .expect("SafeAreaInset primitive must come from its shared component contract");
            out.line_at(
                depth,
                format_args!(
                    "{primitive}(edge = {edge}, accommodatesEndpoint = {accommodates_endpoint}, content = {{"
                ),
            );
            render_children(children, module, features, depth + 1, out);
            out.line_at(depth, format_args!("}}, attachedContent = {{"));
            render_children(content, module, features, depth + 1, out);
            out.line_at(depth, format_args!("}})"));
        }
        Node::ScrollHeader {
            plan,
            header,
            children,
        } => adaptive_layout::render_scroll_header(
            plan.clone(),
            header,
            children,
            module,
            features,
            depth,
            out,
        ),
        Node::Appearance { mode, children } => {
            appearance::render_theme_start(mode, depth, out);
            render_children(children, module, features, depth + 2, out);
            appearance::render_theme_end(depth, out);
        }
        Node::SharedTransition {
            kind, id, child, ..
        } => {
            let shared_modifier = match kind {
                nexa_ir::SharedTransitionKind::Element => "nexaSharedElementModifier",
                nexa_ir::SharedTransitionKind::Container => "nexaSharedBoundsModifier",
            };
            out.line_at(
                depth,
                format_args!(
                    "Box(modifier = {shared_modifier}({})) {{",
                    crate::generator::engine::expressions::expression(id)
                ),
            );
            render_node(child, module, features, depth + 1, out);
            out.push('\n');
            out.line_at(depth, format_args!("}}"));
        }
        Node::StatusBar { .. }
        | Node::Direction { .. }
        | Node::OnAppear { .. }
        | Node::OnDisappear { .. }
        | Node::OnFocus { .. }
        | Node::OnBlur { .. }
        | Node::OnActive { .. }
        | Node::OnInactive { .. }
        | Node::OnBackground { .. }
        | Node::NavigationTitle(_) => {}
        Node::Layout {
            kind,
            gap,
            style,
            children,
        } => layout::render_layout(*kind, gap, style, children, &scope, depth, out),
        Node::ScrollView {
            axis,
            style,
            component_ref,
            children,
            ..
        } => scroll_view::render_scroll_view(
            *axis,
            style,
            component_ref.as_ref(),
            children,
            &scope,
            depth,
            out,
        ),
        Node::Form {
            show_dividers,
            background,
            children,
            ..
        } => layout::render_form(
            *show_dividers,
            background.clone(),
            children,
            None,
            &scope,
            depth,
            out,
        ),
        Node::FormSection {
            title,
            footer,
            show_dividers,
            background,
            children,
        } => layout::render_form_section(
            layout::FormSectionRenderOptions {
                title: title.as_ref(),
                footer: footer.as_ref(),
                show_dividers: show_dividers.unwrap_or(true),
                background: background.clone(),
            },
            children,
            &scope,
            depth,
            out,
        ),
        Node::Toolbar {
            placement,
            children,
        } => {
            let horizontal = match placement {
                ToolbarPlacement::Leading => "Start",
                ToolbarPlacement::Trailing => "End",
            };
            out.line_at(depth, format_args!("Row(horizontalArrangement = Arrangement.{horizontal}, verticalAlignment = Alignment.CenterVertically) {{"));
            render_children(children, module, features, depth + 1, out);
            out.line_at(depth, format_args!("}}"));
        }
        Node::Text { value, style, .. } => {
            text::render_with_catalog(value, style, &features.font_catalog, depth, out)
        }
        Node::ContentUnavailable {
            title,
            icon,
            description,
            title_color,
            description_color,
            icon_tint,
            background,
        } => {
            let icon_description = match icon {
                Expr::Icon(spec) => match &spec.source {
                    IconSource::System(SystemIcon::Shared(name)) => name
                        .split('_')
                        .filter(|part| !part.is_empty())
                        .map(|part| {
                            let mut chars = part.chars();
                            chars
                                .next()
                                .map(|first| {
                                    first.to_uppercase().collect::<String>() + chars.as_str()
                                })
                                .unwrap_or_default()
                        })
                        .collect::<Vec<_>>()
                        .join(" "),
                    IconSource::FontGlyph { .. } => spec
                        .description
                        .clone()
                        .unwrap_or_else(|| "Icon".to_owned()),
                },
                _ => "Icon".to_owned(),
            };
            let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::ContentUnavailable)
                .kotlin_primitive
                .expect(
                    "ContentUnavailable primitive must come from its shared component contract",
                );
            out.line_at(
                depth,
                format_args!(
                    "{primitive}(title = {}, description = {}, icon = {}, iconDescription = {}, titleColor = {}, descriptionColor = {}, iconTint = {}, background = {})",
                    crate::generator::engine::expressions::text_expression(title),
                    description.as_ref().map(crate::generator::engine::expressions::text_expression).unwrap_or_else(|| "null".to_owned()),
                    crate::generator::engine::expressions::expression(icon),
                    crate::generator::utils::kotlin_string(&icon_description),
                    title_color.as_ref().map(crate::generator::colors::expression_for_color).unwrap_or_else(|| "null".to_owned()),
                    description_color.as_ref().map(crate::generator::colors::expression_for_color).unwrap_or_else(|| "null".to_owned()),
                    icon_tint.as_ref().map(crate::generator::colors::expression_for_color).unwrap_or_else(|| "null".to_owned()),
                    background.as_ref().map(crate::generator::colors::expression_for_color).unwrap_or_else(|| "null".to_owned()),
                ),
            );
        }
        Node::Spacer { width, height } => {
            if width.is_none() && height.is_none() {
                let modifier = if linear_parent {
                    "Modifier.weight(1f)"
                } else {
                    "Modifier"
                };
                out.line_at(depth, format_args!("Spacer(modifier = {modifier})"));
                return;
            }
            let exact_size =
                |axis, dimension: Option<&DimensionExpression>| match dimension {
                    Some(DimensionExpression::Static(Dimension::Fixed(value))) => {
                        Some(format!("{}.dp", crate::generator::utils::number(*value)))
                    }
                    Some(DimensionExpression::Static(Dimension::ScreenWidthFraction(fraction)))
                        if axis == "width" =>
                    {
                        Some(format!(
                            "(LocalNexaWindowMetrics.current.viewportWidthDp * {}f).dp",
                            crate::generator::utils::number(*fraction)
                        ))
                    }
                    Some(DimensionExpression::Static(Dimension::ScreenHeightFraction(
                        fraction,
                    ))) if axis == "height" => Some(format!(
                        "(LocalNexaWindowMetrics.current.viewportHeightDp * {}f).dp",
                        crate::generator::utils::number(*fraction)
                    )),
                    Some(DimensionExpression::Dynamic(expr)) => Some(format!(
                        "({}).toFloat().dp",
                        crate::generator::engine::expressions::expression(expr)
                    )),
                    _ => None,
                };
            let resolved_width = exact_size("width", width.as_ref());
            let resolved_height = exact_size("height", height.as_ref());
            if let (Some(w), Some(h)) = (&resolved_width, &resolved_height) {
                out.line_at(
                    depth,
                    format_args!("Spacer(modifier = Modifier.size(width = {w}, height = {h}))"),
                );
                return;
            }
            let mut modifiers = Vec::new();
            let mut relative = Vec::new();
            for (axis, dimension, exact) in [
                ("width", width.as_ref(), resolved_width),
                ("height", height.as_ref(), resolved_height),
            ] {
                if let Some(value) = exact {
                    modifiers.push(format!(".{axis}({value})"));
                    continue;
                }
                let Some(dimension) = dimension.and_then(DimensionExpression::as_static) else {
                    continue;
                };
                match dimension {
                    Dimension::Fill => modifiers.push(format!(
                        ".fillMax{}()",
                        if axis == "width" { "Width" } else { "Height" }
                    )),
                    Dimension::ParentFraction(fraction) => relative.push(format!(
                        "{axis} = {}f",
                        crate::generator::utils::number(*fraction)
                    )),
                    _ => {}
                }
            }
            if !relative.is_empty() {
                modifiers.push(format!(
                    ".nexaParentRelativeDimension({})",
                    relative.join(", ")
                ));
            }
            out.line_at(
                depth,
                format_args!("Spacer(modifier = Modifier{})", modifiers.join("")),
            );
        }
        Node::Divider { color, thickness } => {
            if matches!(thickness, nexa_ir::NumberExpression::Static(value) if *value <= 0.0) {
                out.line_at(depth, format_args!("Unit"));
            } else {
                let thickness = match thickness {
                    nexa_ir::NumberExpression::Static(value) => format!("{value}.dp"),
                    nexa_ir::NumberExpression::Dynamic(expression) => format!(
                        "({}).toFloat().coerceAtLeast(0f).dp",
                        crate::generator::engine::expressions::expression(expression)
                    ),
                };
                let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::Divider)
                    .kotlin_primitive
                    .expect("Divider primitive must come from its shared component contract");
                out.line_at(
                    depth,
                    format_args!(
                        "{primitive}(color = {}, thickness = {})",
                        crate::generator::engine::colors::expression_for_color(color),
                        thickness
                    ),
                );
            }
        }
        Node::Shape {
            shape,
            width,
            height,
            fill,
            offset_x,
            offset_y,
            measurement,
            animation,
        } => super::shapes::render(
            *shape,
            fill,
            super::shapes::ShapeDimensions {
                width,
                height,
                offset_x,
                offset_y,
                measurement: *measurement,
            },
            *animation,
            depth,
            out,
        ),
        Node::Canvas {
            style,
            coordinate_width,
            coordinate_height,
            draws,
        } => canvas::render(
            style,
            coordinate_width.as_ref(),
            coordinate_height.as_ref(),
            draws,
            &features.known_drawables,
            depth,
            out,
        ),
        Node::Button {
            label,
            accessibility_label,
            icon,
            loading,
            disabled,
            style,
            size,
            shape,
            tint,
            actions,
            ..
        } => {
            controls::render_button_node(
                label,
                accessibility_label.as_deref(),
                icon.as_ref(),
                loading.as_ref(),
                disabled.as_ref(),
                *style,
                *size,
                *shape,
                tint.as_ref(),
                actions,
                false,
                depth,
                out,
            );
        }
        Node::TextInput { .. } => render_text_input_node(node, false, features, depth, out),
        Node::Switch {
            state,
            label,
            on_change,
        } => controls::render_switch(state, label, on_change.as_ref(), depth, out),
        Node::Slider {
            state,
            animated,
            min,
            max,
            step,
            show_step_indicators,
            tint,
            track_color,
            thumb_color,
            track_height,
            thumb_size,
            hit_slop,
            on_change,
            on_editing_changed,
        } => controls::render_slider(
            state,
            *animated,
            min,
            max,
            step,
            show_step_indicators,
            tint.as_ref(),
            track_color.as_ref(),
            thumb_color.as_ref(),
            track_height.as_ref(),
            thumb_size.as_ref(),
            hit_slop.as_ref(),
            on_change.as_ref(),
            on_editing_changed.as_ref(),
            depth,
            out,
        ),
        Node::ProgressBar { progress, style } => {
            controls::render_progress_bar(progress.as_ref(), style.as_deref(), depth, out)
        }
        Node::ProgressRing { progress, style } => {
            controls::render_progress_ring(progress.as_ref(), style.as_deref(), depth, out)
        }
        Node::SegmentedControl {
            items,
            state,
            animation,
            tint,
            background,
            text_color,
            selected_text_color,
            font_size,
            font_weight,
            height,
            corner_radius,
            border_color,
            border_width,
        } => controls::render_segmented_control(
            items,
            state,
            *animation,
            controls::SegmentedControlStyle {
                tint: tint.as_ref(),
                background: background.as_ref(),
                text_color: text_color.as_ref(),
                selected_text_color: selected_text_color.as_ref(),
                font_size: font_size.as_ref(),
                font_weight: *font_weight,
                height: height.as_ref(),
                corner_radius: corner_radius.as_ref(),
                border_color: border_color.as_ref(),
                border_width: border_width.as_ref(),
            },
            depth,
            out,
        ),
        Node::Picker {
            items,
            state,
            icon,
            item_icons,
            label,
            tint,
            ..
        } => controls::render_picker_node(
            items,
            item_icons.as_ref(),
            state,
            icon.as_ref(),
            label.as_ref(),
            tint.as_ref(),
            true,
            depth,
            out,
        ),
        Node::PickerDate { .. } => controls::render_picker_date(node, depth, out),
        Node::Image {
            source,
            description,
            fit,
            placeholder,
            show_loading_indicator,
            auto_replay,
            style,
            shared_element,
        } => images::render_image(
            source,
            description,
            *fit,
            placeholder.as_deref(),
            *show_loading_indicator,
            *auto_replay,
            style,
            shared_element.as_ref(),
            &features.known_drawables,
            depth,
            out,
        ),
        Node::SystemIcon {
            icon,
            description,
            size,
            tint,
        } => system_icons::render(
            icon,
            description.as_deref(),
            size.as_ref(),
            tint.as_ref(),
            depth,
            out,
        ),
        Node::FontIcon {
            font_resource,
            font_family: _,
            glyph,
            layers,
            description,
            size,
            tint,
            layer_colors,
        } => system_icons::render_font(
            system_icons::FontIconRenderArgs {
                font_resource,
                glyph,
                layers,
                description: description.as_deref(),
                size: size.as_ref(),
                tint: tint.as_ref(),
                layer_colors,
            },
            depth,
            out,
        ),
        Node::Icon { icon } => system_icons::render_expr(icon, depth, out),
        Node::LinearGradient {
            start_color,
            end_color,
            direction,
            height,
        } => {
            let gradient_height = match height {
                NumberExpression::Static(v) => crate::generator::engine::utils::number(*v),
                NumberExpression::Dynamic(_) => {
                    crate::generator::engine::expressions::property_number_expression(height)
                }
            };
            let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::LinearGradient)
                .kotlin_primitive
                .expect("LinearGradient primitive must come from its shared component contract");
            out.line_at(
                depth,
                format_args!(
                    "{primitive}(startColor = {}, endColor = {}, horizontal = {}, reversed = {}, height = {}.dp)",
                    crate::generator::engine::colors::expression_for_color(start_color),
                    crate::generator::engine::colors::expression_for_color(end_color),
                    matches!(direction, nexa_ir::GradientDirection::LeadingToTrailing | nexa_ir::GradientDirection::TrailingToLeading),
                    matches!(direction, nexa_ir::GradientDirection::BottomToTop | nexa_ir::GradientDirection::TrailingToLeading),
                    gradient_height,
                ),
            );
        }
        Node::Pressable { .. } => controls::render_pressable(node, module, features, depth, out),
        Node::NavigationStack {
            root,
            arguments,
            show_navigation_bar,
            title_mode,
            title_alignment,
            transition,
            animation,
        } => {
            navigation::render_navigation_stack(
                module,
                *root,
                arguments,
                navigation::NavigationTitleOptions {
                    mode: *title_mode,
                    alignment: *title_alignment,
                    show_native_bar: *show_navigation_bar,
                    transition: *transition,
                    animation: *animation,
                },
                features,
                depth,
                out,
            );
        }
        Node::NavigationSplitView {
            detail_visible,
            sidebar,
            detail,
        } => {
            split_view::render(detail_visible, sidebar, detail, &scope, depth, out);
        }
        Node::NavigationLink {
            destination,
            arguments,
            guard,
            presentation,
            detents,
            transition,
            animation,
            children,
        } => navigation::render_link(
            *destination,
            arguments,
            guard.as_ref(),
            *presentation,
            detents,
            *transition,
            *animation,
            children,
            &scope,
            depth,
            out,
        ),
        Node::Link { url, children } => {
            links::render_link(url, children, module, features, depth, out)
        }
        Node::Accessibility {
            label,
            hint,
            value,
            role,
            children,
        } => accessibility::render_accessibility(
            label,
            hint.as_ref(),
            value.as_ref(),
            *role,
            children,
            &scope,
            depth,
            out,
        ),
        Node::KeyboardAware {
            dismiss,
            behavior,
            focused_input_offset,
            toolbar,
            on_show,
            on_hide,
            children,
            ..
        } => keyboard::render_keyboard_aware(
            keyboard::KeyboardAwareOptions {
                dismiss: *dismiss,
                behavior: *behavior,
                focused_input_offset,
                toolbar: toolbar.as_deref(),
                on_show: on_show.as_ref(),
                on_hide: on_hide.as_ref(),
            },
            children,
            module,
            features,
            depth,
            out,
        ),
        Node::BottomSheet {
            component_ref,
            is_presented,
            content_sized,
            content_padding,
            corner_radius,
            detents,
            initial_detent,
            show_drag_indicator,
            allows_dismissal,
            allows_background_interaction,
            should_dismiss_on_back_press,
            background_color,
            scrim_color,
            on_dismiss,
            children,
        } => bottom_sheet::render_bottom_sheet(
            bottom_sheet::BottomSheetRenderArgs {
                component_ref: component_ref.as_ref(),
                is_presented: is_presented.as_deref(),
                content_sized: *content_sized,
                content_padding,
                corner_radius: corner_radius.as_ref(),
                detents,
                initial_detent: *initial_detent,
                show_drag_indicator,
                allows_dismissal,
                allows_background_interaction,
                should_dismiss_on_back_press,
                background_color: background_color.as_ref(),
                scrim_color: scrim_color.as_ref(),
                on_dismiss,
                children,
                module,
                features,
                depth,
            },
            out,
        ),
        Node::Dialog {
            state,
            title,
            message,
            children,
            ..
        } => dialogs::render_dialog(state, title, message, children, &scope, depth, out),
        Node::ConfirmationDialog {
            state,
            title,
            children,
        } => dialogs::render_confirmation_dialog(state, title, children, &scope, depth, out),
        Node::RefreshControl {
            state,
            children,
            actions,
        } => {
            refresh::render_refresh_control(state, children, actions, module, features, depth, out)
        }
        Node::AppBottomBar {
            state,
            tint,
            hide_when_pushed,
            reselect_to_root,
            minimize_on_scroll,
            tabs,
            custom_bar,
        } => bottom_bar::render_app_bottom_bar(
            state,
            tint.as_ref(),
            *hide_when_pushed,
            *reselect_to_root,
            *minimize_on_scroll,
            tabs,
            custom_bar.as_deref(),
            module,
            features,
            depth,
            out,
        ),
        Node::PagePager {
            state,
            progress,
            show_indicator,
            pages,
        } => {
            bottom_bar::render_page_pager(
                state,
                progress.as_deref(),
                *show_indicator,
                pages,
                module,
                features,
                depth,
                out,
            );
        }
        Node::FastList { plan } => {
            lists::render_virtualized_list(plan, module, features, depth, out);
        }
        Node::ForEach {
            collection,
            item,
            index,
            children,
        } => {
            let id = out.next_id();
            let items_name = format!("nexaForEachItems{id}");
            let item_name = nexa_codegen::names::state_name(item);
            let index_name = nexa_codegen::names::state_name(index);
            out.line_at(
                depth,
                format_args!(
                    "val {items_name} = {}",
                    crate::generator::engine::expressions::expression(collection)
                ),
            );
            out.line_at(
                depth,
                format_args!("for ({index_name} in {items_name}.indices) {{"),
            );
            out.line_at(
                depth + 1,
                format_args!("val {item_name} = {items_name}[{index_name}]"),
            );
            out.line_at(
                depth + 1,
                format_args!("androidx.compose.runtime.key({index_name}) {{"),
            );
            render_children_with_linear_parent(
                children,
                module,
                features,
                depth + 2,
                out,
                linear_parent,
            );
            out.line_at(depth + 1, format_args!("}}"));
            out.line_at(depth, format_args!("}}"));
        }
        Node::If {
            condition,
            then_body,
            else_body,
            transition,
            transition_animation,
        } => {
            conditional::render_if(
                condition,
                then_body,
                else_body.as_deref(),
                *transition,
                *transition_animation,
                conditional::RenderScope {
                    module,
                    features,
                    depth,
                    out,
                    linear_parent,
                },
            );
        }
        Node::When {
            value,
            cases,
            else_body,
            transition,
            transition_animation,
        } => {
            conditional::render_when(
                value,
                cases,
                else_body.as_deref(),
                *transition,
                *transition_animation,
                conditional::RenderScope {
                    module,
                    features,
                    depth,
                    out,
                    linear_parent,
                },
            );
        }
        Node::SelectionScope {
            binding,
            selector,
            children,
            ..
        } => {
            out.line_at(depth, format_args!("run {{"));
            let selector = crate::generator::engine::expressions::expression(selector);
            if let Some(binding) = binding {
                out.line_at(depth + 1, format_args!("val {binding} = {selector}"));
            } else {
                out.line_at(depth + 1, format_args!("{selector}"));
            }
            render_children_with_linear_parent(
                children,
                module,
                features,
                depth + 1,
                out,
                linear_parent,
            );
            out.push('\n');
            indent(out, depth);
            out.push('}');
        }
        Node::Content => {
            indent(out, depth);
            out.push_str("nexaContent()")
        }
        Node::ComponentCall {
            name,
            arguments,
            component_ref,
            children,
        } => {
            indent(out, depth);
            let mut rendered_arguments = arguments
                .iter()
                .map(|(_, argument)| crate::generator::engine::expressions::expression(argument))
                .collect::<Vec<_>>();
            if features.component_requires_system_theme(name) {
                rendered_arguments.push("nexaIsDarkTheme".to_owned());
            }
            if features.component_requires_navigation(name) {
                rendered_arguments.push("navController".to_owned());
            }
            if let Some(component_ref) = component_ref {
                rendered_arguments.push(crate::generator::engine::expressions::expression(
                    component_ref,
                ));
            }
            out.push_str(&format!(
                "{}({})",
                nexa_codegen::names::component_name(name),
                rendered_arguments.join(", ")
            ));
            if let Some(children) = children {
                out.push_str(" {\n");
                render_children(children, module, features, depth + 1, out);
                out.push('\n');
                indent(out, depth);
                out.push('}');
            }
        }
        Node::NativeComponentCall {
            name,
            arguments,
            children,
            event_handlers,
            ..
        } => {
            indent(out, depth);
            let mut rendered_arguments = arguments
                .iter()
                .map(|(argument_name, argument)| {
                    format!(
                        "{argument_name} = {}",
                        crate::generator::engine::expressions::expression(argument)
                    )
                })
                .collect::<Vec<_>>();
            rendered_arguments.extend(event_handlers.iter().map(|handler| {
                format!(
                    "{} = {}",
                    handler.property,
                    controls::render_event_closure(&handler.parameters, &handler.actions, depth)
                )
            }));
            out.push_str(&format!("{}({})", name, rendered_arguments.join(", ")));
            if let Some(children) = children {
                out.push_str(" {\n");
                render_children(children, module, features, depth + 1, out);
                out.push('\n');
                indent(out, depth);
                out.push('}');
            }
        }
    }
}

fn kotlin_insets(prefix: &str, insets: Option<&EdgeInsets>) -> String {
    let insets = insets.cloned().unwrap_or_default();
    let value = |edge: Option<&NumberExpression>| match edge {
        Some(NumberExpression::Static(v)) => {
            format!("{}.dp", crate::generator::utils::number(v.max(0.0)))
        }
        Some(NumberExpression::Dynamic(expression)) => format!(
            "({}).toFloat().coerceAtLeast(0f).dp",
            crate::generator::engine::expressions::expression(expression)
        ),
        None => "0.dp".to_owned(),
    };
    [
        ("Top", insets.top.as_ref()),
        ("Leading", insets.leading.as_ref()),
        ("Bottom", insets.bottom.as_ref()),
        ("Trailing", insets.trailing.as_ref()),
    ]
    .into_iter()
    .map(|(edge, expression)| format!("{prefix}{edge} = {}", value(expression)))
    .collect::<Vec<_>>()
    .join(", ")
}

fn kotlin_padding_values(insets: &EdgeInsets) -> String {
    let value = |edge: Option<&NumberExpression>| match edge {
        Some(NumberExpression::Static(v)) => format!(
            "androidx.compose.ui.unit.Dp({}f)",
            crate::generator::utils::number(v.max(0.0))
        ),
        Some(NumberExpression::Dynamic(expression)) => format!(
            "androidx.compose.ui.unit.Dp(({}).toFloat().coerceAtLeast(0f))",
            crate::generator::engine::expressions::expression(expression)
        ),
        None => "androidx.compose.ui.unit.Dp(0f)".to_owned(),
    };
    format!(
        "androidx.compose.foundation.layout.PaddingValues(start = {}, top = {}, end = {}, bottom = {})",
        value(insets.leading.as_ref()),
        value(insets.top.as_ref()),
        value(insets.trailing.as_ref()),
        value(insets.bottom.as_ref()),
    )
}

pub(crate) fn render_node_in_row(
    node: &Node,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    match node {
        Node::TextInput { .. } => render_text_input_node(node, true, features, depth, out),
        Node::Layout {
            kind,
            gap,
            style,
            children,
        } if matches!(
            style
                .width
                .as_ref()
                .and_then(DimensionExpression::as_static),
            Some(nexa_ir::Dimension::Fill)
        ) =>
        {
            layout::render_row_child_layout(
                *kind,
                gap,
                style,
                children,
                &RenderScope { module, features },
                depth,
                out,
            )
        }
        _ => render_node_with_linear_parent(node, module, features, depth, out, true),
    }
}

pub(crate) fn render_node_in_form_row(
    node: &Node,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    match node {
        Node::Button {
            label,
            accessibility_label,
            icon,
            loading,
            disabled,
            style,
            size,
            shape,
            tint,
            actions,
            ..
        } => controls::render_button_node(
            label,
            accessibility_label.as_deref(),
            icon.as_ref(),
            loading.as_ref(),
            disabled.as_ref(),
            *style,
            *size,
            *shape,
            tint.as_ref(),
            actions,
            false,
            depth,
            out,
        ),
        _ => render_node(node, module, features, depth, out),
    }
}

fn render_text_input_node(
    node: &Node,
    weight_in_row: bool,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    let Node::TextInput {
        state,
        placeholder,
        keyboard,
        secure,
        clearable,
        multiline,
        autofill,
        return_key,
        autocorrect,
        capitalization,
        focused,
        component_ref,
        max_length,
        font,
        font_size,
        font_family,
        text_color,
        placeholder_color,
        min_lines,
        max_lines,
        searchable,
        actions,
        on_focus,
        on_change,
        ..
    } = node
    else {
        return;
    };

    let resolved_font_family = font_family.as_deref().map(|family| {
        features
            .font_catalog
            .resolve(family, nexa_ir::FontWeight::Normal)
            .map(|face| face.android_resource_name.clone())
            .unwrap_or_else(|| {
                nexa_codegen::names::font_face_name(family, nexa_ir::FontWeight::Normal)
            })
    });

    input::render_text_input(
        input::TextInputProps {
            state,
            placeholder,
            keyboard: *keyboard,
            secure: *secure,
            clearable: *clearable,
            multiline: *multiline,
            autofill: *autofill,
            return_key: *return_key,
            autocorrect: *autocorrect,
            capitalization: *capitalization,
            focused: focused.as_ref(),
            component_ref: component_ref.as_ref(),
            max_length: max_length.as_ref(),
            font: *font,
            font_size: font_size.as_ref(),
            font_family: resolved_font_family.as_deref(),
            text_color: text_color.clone(),
            placeholder_color: placeholder_color.clone(),
            min_lines: *min_lines,
            max_lines: *max_lines,
            searchable: *searchable,
            horizontal_padding: None,
            weight_in_row,
            actions,
            on_focus: on_focus.as_deref(),
            on_change: on_change.as_ref(),
        },
        depth,
        out,
    );
}

pub(crate) fn render_children(
    children: &[Node],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    render_children_with_linear_parent(children, module, features, depth, out, false);
}

pub(crate) fn render_children_with_linear_parent(
    children: &[Node],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
    linear_parent: bool,
) {
    match children {
        [] => {}
        [node] => render_node_with_linear_parent(node, module, features, depth, out, linear_parent),
        _ => layout::render_layout(
            LayoutKind::Column,
            0.0,
            &ViewStyle::default(),
            children,
            &RenderScope { module, features },
            depth,
            out,
        ),
    }
}
