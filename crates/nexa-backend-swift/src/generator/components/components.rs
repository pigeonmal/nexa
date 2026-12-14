use nexa_codegen::SourceWriter;
use nexa_ir::adaptive_layout::LayoutEdge;
use nexa_ir::{
    Dimension, DimensionExpression, EdgeInsets, LayoutKind, Module, Node, NodeKind,
    NumberExpression, ToolbarPlacement, ViewStyle,
};

use super::RenderScope;
use super::canvas;
use super::{adaptive_layout, conditional, content_unavailable, dialogs};
use crate::generator::components::scroll_view;
use crate::generator::components::split_view;
use crate::generator::{
    accessibility, bottom_bar, bottom_sheet, colors, controls,
    engine::features::Features,
    images, input, keyboard, layout, links, lists, navigation, refresh, system_icons,
    utils::{indent, number},
};

pub(crate) fn render_node(
    node: &Node,
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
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
                hide_horizontal_scrollbar,
                hide_vertical_scrollbar,
                background,
                children,
            } = child.as_ref()
            {
                render_form(
                    FormRenderOptions {
                        show_dividers: *show_dividers,
                        hide_horizontal_scrollbar: *hide_horizontal_scrollbar,
                        hide_vertical_scrollbar: *hide_vertical_scrollbar,
                        background: background.clone(),
                    },
                    children,
                    Some((padding, margin)),
                    &scope,
                    depth,
                    out,
                );
            } else {
                let scroll_content = matches!(
                    child.as_ref(),
                    Node::FastList { .. }
                        | Node::ScrollView { .. }
                        | Node::KeyboardAware { .. }
                        | Node::RefreshControl { .. }
                );
                let uses_scroll_margin_layout = matches!(child.as_ref(), Node::ScrollView { .. });
                let padding = swift_insets(padding.as_ref());
                let margin = swift_insets(margin.as_ref());
                let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::ViewInsets)
                    .swift_primitive
                    .expect("ViewInsets primitive must come from its shared component contract");
                out.line_at(
                    depth,
                    format_args!(
                        "{primitive}(padding: {padding}, margin: {margin}, scrollContent: {scroll_content}, usesScrollMarginLayout: {uses_scroll_margin_layout}) {{"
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
                LayoutEdge::Top => ".top",
                LayoutEdge::Bottom => ".bottom",
                LayoutEdge::Leading => ".leading",
                LayoutEdge::Trailing => ".trailing",
            };
            let accommodates_endpoint = matches!(
                plan.scroll_owner,
                nexa_ir::adaptive_layout::ScrollOwnerResolution::Unique(_)
                    | nexa_ir::adaptive_layout::ScrollOwnerResolution::RouteHost
            );
            let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::SafeAreaInset)
                .swift_primitive
                .expect("SafeAreaInset primitive must come from its shared component contract");
            out.line_at(
                depth,
                format_args!(
                    "{primitive}(edge: {edge}, accommodatesEndpoint: {accommodates_endpoint}) {{"
                ),
            );
            render_children(children, module, features, depth + 1, out);
            out.line_at(depth, format_args!("}} attachedContent: {{"));
            render_children(content, module, features, depth + 1, out);
            out.line_at(depth, format_args!("}}"));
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
            let mode = crate::generator::engine::expressions::expression(mode);
            let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::Appearance)
                .swift_primitive
                .expect("Appearance primitive must come from its shared component contract");
            out.line_at(depth, format_args!("{primitive}(mode: {mode}) {{"));
            render_children(children, module, features, depth + 1, out);
            out.line_at(depth, format_args!("}}"));
        }
        Node::SharedTransition {
            kind,
            id,
            source,
            child,
        } => {
            if let (true, nexa_ir::Expr::String(id)) = (*source, id) {
                let key = format!("{}{id}", super::shared_elements::key_prefix(*kind));
                out.line_at(depth, format_args!("Group {{"));
                render_node(child, module, features, depth + 1, out);
                out.push('\n');
                out.line_at(
                    depth,
                    format_args!(
                        "}}.nexaSharedZoomAnchor(key: {})",
                        crate::generator::utils::swift_string(&key)
                    ),
                );
            } else {
                render_node(child, module, features, depth, out);
            }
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
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            style,
            component_ref,
            children,
        } => scroll_view::render_scroll_view(
            scroll_view::ScrollViewOptions {
                axis: *axis,
                hide_horizontal_scrollbar: *hide_horizontal_scrollbar,
                hide_vertical_scrollbar: *hide_vertical_scrollbar,
                style,
                component_ref: component_ref.as_ref(),
            },
            children,
            &scope,
            depth,
            out,
        ),
        Node::Form {
            show_dividers,
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            background,
            children,
        } => render_form(
            FormRenderOptions {
                show_dividers: *show_dividers,
                hide_horizontal_scrollbar: *hide_horizontal_scrollbar,
                hide_vertical_scrollbar: *hide_vertical_scrollbar,
                background: background.clone(),
            },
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
                comment: None,
                show_dividers: show_dividers.unwrap_or(true),
                is_first_section: false,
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
            let placement = match placement {
                ToolbarPlacement::Leading => ".topBarLeading",
                ToolbarPlacement::Trailing => ".topBarTrailing",
            };
            out.line_at(depth, format_args!("EmptyView()"));
            out.line_at(depth, format_args!(".toolbar {{"));
            for child in children {
                out.line_at(
                    depth + 1,
                    format_args!("ToolbarItem(placement: {placement}) {{"),
                );
                out.line_at(depth + 2, format_args!("Group {{"));
                render_node(child, module, features, depth + 3, out);
                out.push('\n');
                out.line_at(
                    depth + 2,
                    format_args!("}}.environment(\\.nexaInToolbar, true)"),
                );
                out.line_at(depth + 1, format_args!("}}"));
            }
            out.line_at(depth, format_args!("}}"));
        }
        Node::Text { value, style } => {
            render_text_with_catalog(value, style, &features.font_catalog, depth, out);
            append_text_scale_layout(out, depth, &style.effects);
            layout::append_visual_effects(out, depth, style.opacity.as_ref(), &style.effects);
        }
        Node::ContentUnavailable {
            title,
            icon,
            description,
            title_color,
            description_color,
            icon_tint,
            background,
        } => content_unavailable::render(
            title,
            icon,
            description.as_ref(),
            content_unavailable::ColorOverrides {
                title: title_color.as_ref(),
                description: description_color.as_ref(),
                icon: icon_tint.as_ref(),
                background: background.as_ref(),
            },
            depth,
            out,
        ),
        Node::Spacer { width, height } => {
            let flexible = width.is_none() && height.is_none();
            if flexible {
                out.line_at(
                    depth,
                    format_args!("Spacer(minLength: 0).layoutPriority(-1)"),
                );
            } else {
                // SwiftUI Spacer remains flexible inside a fixed frame and can
                // consume the VStack's leftover height. A clear frame gives
                // dimensioned Nexa spacers a truly fixed footprint.
                out.line_at(depth, format_args!("Color.clear"));
            }
            let mut frame_width = None;
            let mut frame_height = None;
            let mut relative = Vec::new();
            for (axis, dimension) in [("width", width.as_ref()), ("height", height.as_ref())] {
                let Some(dimension) = dimension else { continue };
                match dimension {
                    DimensionExpression::Static(Dimension::Fixed(value)) => {
                        if axis == "width" {
                            frame_width = Some(number(*value));
                        } else {
                            frame_height = Some(number(*value));
                        }
                    }
                    DimensionExpression::Static(Dimension::ScreenWidthFraction(fraction))
                        if axis == "width" =>
                    {
                        frame_width = Some(format!(
                            "nexaWindowMetrics.viewportSize.width * {}",
                            number(*fraction)
                        ));
                    }
                    DimensionExpression::Static(Dimension::ScreenHeightFraction(fraction))
                        if axis == "height" =>
                    {
                        frame_height = Some(format!(
                            "nexaWindowMetrics.viewportSize.height * {}",
                            number(*fraction)
                        ));
                    }
                    DimensionExpression::Static(Dimension::ParentFraction(fraction)) => {
                        relative.push(format!("{axis}: {}", number(*fraction)))
                    }
                    DimensionExpression::Static(_) => {}
                    DimensionExpression::Dynamic(expr) => {
                        let value = format!(
                            "CGFloat({})",
                            crate::generator::engine::expressions::expression(expr)
                        );
                        if axis == "width" {
                            frame_width = Some(value);
                        } else {
                            frame_height = Some(value);
                        }
                    }
                }
            }
            if let (Some(w), Some(h)) = (&frame_width, &frame_height) {
                out.push_str(&format!(".frame(width: {w}, height: {h})"));
            } else {
                if matches!(
                    width.as_ref().and_then(DimensionExpression::as_static),
                    Some(Dimension::Fill)
                ) {
                    out.push_str(".frame(maxWidth: .infinity)");
                } else if let Some(w) = frame_width {
                    out.push_str(&format!(".frame(width: {w})"));
                }
                if matches!(
                    height.as_ref().and_then(DimensionExpression::as_static),
                    Some(Dimension::Fill)
                ) {
                    out.push_str(".frame(maxHeight: .infinity)");
                } else if let Some(h) = frame_height {
                    out.push_str(&format!(".frame(height: {h})"));
                }
            }
            if !relative.is_empty() {
                out.push_str(&format!(
                    ".modifier(NexaParentRelativeDimensionModifier({}))",
                    relative.join(", ")
                ));
            }
        }
        Node::Divider { color, thickness } => {
            if matches!(thickness, nexa_ir::NumberExpression::Static(value) if *value <= 0.0) {
                out.line_at(depth, format_args!("EmptyView()"));
            } else {
                let thickness = match thickness {
                    nexa_ir::NumberExpression::Static(value) => number(*value),
                    nexa_ir::NumberExpression::Dynamic(expression) => format!(
                        "max(CGFloat({}), 0)",
                        crate::generator::engine::expressions::expression(expression)
                    ),
                };
                let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::Divider)
                    .swift_primitive
                    .expect("Divider primitive must come from its shared component contract");
                out.line_at(
                    depth,
                    format_args!(
                        "{primitive}(color: {}, thickness: {})",
                        colors::expression_for_color(color),
                        thickness,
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
            animation,
            ..
        } => {
            let shape = match shape {
                nexa_ir::ButtonShape::Capsule => "Capsule()".to_owned(),
                nexa_ir::ButtonShape::Circle => "Circle()".to_owned(),
                nexa_ir::ButtonShape::Rounded(radius) => {
                    format!("RoundedRectangle(cornerRadius: {})", number(*radius))
                }
            };
            let shape_size = |value: &NumberExpression| match value {
                NumberExpression::Static(value) => number(*value),
                NumberExpression::Dynamic(expression) => format!(
                    "max(0, CGFloat({}))",
                    crate::generator::engine::expressions::expression(expression)
                ),
            };
            let width_value = shape_size(width);
            let height_value = shape_size(height);
            let has_offset = offset_x.is_dynamic()
                || offset_y.is_dynamic()
                || !matches!(offset_x, NumberExpression::Static(v) if *v == 0.0)
                || !matches!(offset_y, NumberExpression::Static(v) if *v == 0.0);
            let offset = if has_offset {
                let offset_value = |value: &NumberExpression| match value {
                    NumberExpression::Static(v) => format!("CGFloat({})", number(*v)),
                    NumberExpression::Dynamic(expression) => format!(
                        "CGFloat({})",
                        crate::generator::engine::expressions::expression(expression)
                    ),
                };
                format!(
                    ".offset(x: {}, y: {})",
                    offset_value(offset_x),
                    offset_value(offset_y),
                )
            } else {
                String::new()
            };
            out.line_at(
                depth,
                format_args!(
                    "{}.fill({}).frame(width: {}, height: {}){}{}",
                    shape,
                    colors::expression_for_color(fill),
                    width_value,
                    height_value,
                    animation.map_or_else(String::new, |animation| {
                        let spec = controls::swift_animation(animation);
                        let width_animation =
                            width.dynamic_expr().map_or_else(String::new, |expression| {
                                format!(
                                    ".animation({spec}, value: {})",
                                    crate::generator::engine::expressions::expression(expression)
                                )
                            });
                        let height_animation =
                            height
                                .dynamic_expr()
                                .map_or_else(String::new, |expression| {
                                    format!(
                                        ".animation({spec}, value: {})",
                                        crate::generator::engine::expressions::expression(
                                            expression
                                        )
                                    )
                                });
                        format!("{width_animation}{height_animation}")
                    }),
                    offset,
                ),
            );
        }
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
            glass,
            actions,
            ..
        } => {
            controls::render_button_node(
                label,
                None,
                accessibility_label.as_deref(),
                icon.as_ref(),
                loading.as_ref(),
                disabled.as_ref(),
                *style,
                *size,
                *shape,
                tint.as_ref(),
                *glass,
                actions,
                depth,
                out,
            );
        }
        Node::TextInput {
            state,
            placeholder,
            keyboard,
            secure,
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
            clearable,
            min_lines,
            max_lines,
            searchable,
            actions,
            on_focus,
            on_change,
            comment,
            ..
        } => input::render_text_input(
            input::TextInputProps {
                state,
                placeholder,
                comment: comment.as_deref(),
                keyboard: *keyboard,
                secure: *secure,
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
                font_family: font_family.as_deref().map(|family| {
                    features
                        .font_catalog
                        .resolve(family, nexa_ir::FontWeight::Normal)
                        .map(|face| face.postscript_name.as_str())
                        .unwrap_or(family)
                }),
                text_color: text_color.clone(),
                placeholder_color: placeholder_color.clone(),
                clearable: *clearable,
                min_lines: *min_lines,
                max_lines: *max_lines,
                searchable: *searchable,
                horizontal_padding: None,
                actions,
                on_focus: on_focus.as_deref(),
                on_change: on_change.as_ref(),
            },
            depth,
            out,
        ),
        Node::Switch {
            state,
            label,
            on_change,
        } => controls::render_switch(state, label, on_change.as_ref(), depth, out),
        Node::Slider {
            state,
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
            ..
        } => controls::render_slider(
            state,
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
        } => controls::render_picker_node(
            items,
            state,
            controls::PickerOptions {
                icon: icon.as_ref(),
                item_icons: item_icons.as_ref(),
                label: label.as_ref(),
                tint: tint.as_ref(),
                comment: None,
            },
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
            font_resource: _,
            font_family,
            glyph,
            layers,
            description,
            size,
            tint,
            layer_colors,
        } => system_icons::render_font(
            system_icons::FontIconRenderArgs {
                font_family,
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
            let (start, end) = match direction {
                nexa_ir::GradientDirection::TopToBottom => (".top", ".bottom"),
                nexa_ir::GradientDirection::BottomToTop => (".bottom", ".top"),
                nexa_ir::GradientDirection::LeadingToTrailing => (".leading", ".trailing"),
                nexa_ir::GradientDirection::TrailingToLeading => (".trailing", ".leading"),
            };
            let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::LinearGradient)
                .swift_primitive
                .expect("LinearGradient primitive must come from its shared component contract");
            out.line_at(
                depth,
                format_args!(
                    "{primitive}(colors: [{}, {}], startPoint: {}, endPoint: {}, height: {})",
                    crate::generator::engine::colors::expression_for_color(start_color),
                    crate::generator::engine::colors::expression_for_color(end_color),
                    start,
                    end,
                    crate::generator::engine::expressions::property_number_expression(height),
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
            hide_horizontal_scrollbar,
            hide_vertical_scrollbar,
            focused_input_offset,
            toolbar,
            on_show,
            on_hide,
            children,
        } => keyboard::render_keyboard_aware(
            keyboard::KeyboardAwareOptions {
                dismiss: *dismiss,
                behavior: *behavior,
                hide_horizontal_scrollbar: *hide_horizontal_scrollbar,
                hide_vertical_scrollbar: *hide_vertical_scrollbar,
                focused_input_offset,
                on_show: on_show.as_ref(),
                on_hide: on_hide.as_ref(),
            },
            children,
            toolbar.as_deref(),
            &scope,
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
        } => dialogs::render_dialog(state, title, message, None, children, &scope, depth, out),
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
                depth,
                out,
            );
        }
        Node::FastList { plan } => {
            if plan
                .on_end_reached()
                .is_some_and(nexa_ir::walk::actions_contain_task_launch)
            {
                out.line_at(depth, format_args!("NexaTaskScopeView {{ nexaTaskScope in"));
                lists::render_virtualized_list(plan, module, features, depth + 1, out);
                out.line_at(depth, format_args!("}}"));
            } else {
                lists::render_virtualized_list(plan, module, features, depth, out);
            }
        }
        Node::ForEach {
            collection,
            item,
            index,
            children,
        } => {
            let id = out.next_id();
            let items_name = format!("nexaForEachItems{id}");
            let position_name = format!("nexaForEachPosition{id}");
            let item_name = nexa_codegen::names::state_name(item);
            let index_name = nexa_codegen::names::state_name(index);
            out.line_at(
                depth,
                format_args!(
                    "let {items_name} = {}",
                    crate::generator::engine::expressions::expression(collection)
                ),
            );
            out.line_at(
                depth,
                format_args!("ForEach({items_name}.indices, id: \\.self) {{ {position_name} in"),
            );
            out.line_at(
                depth + 1,
                format_args!("let {item_name} = {items_name}[{position_name}]"),
            );
            out.line_at(
                depth + 1,
                format_args!("let {index_name}: Int32 = Int32(clamping: {position_name})"),
            );
            render_children(children, module, features, depth + 1, out);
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
                conditional::ConditionalRenderContext {
                    module,
                    features,
                    depth,
                },
                out,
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
                conditional::ConditionalRenderContext {
                    module,
                    features,
                    depth,
                },
                out,
            );
        }
        Node::SelectionScope {
            binding,
            selector,
            children,
            ..
        } => {
            out.line_at(depth, format_args!("Group {{"));
            let selector = crate::generator::engine::expressions::expression(selector);
            let binding = binding.as_deref().unwrap_or("_");
            out.line_at(depth + 1, format_args!("let {binding} = {selector}"));
            render_children(children, module, features, depth + 1, out);
            out.push('\n');
            indent(out, depth);
            out.push_str("}.transition(.identity)");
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
            let mut rendered_arguments = arguments
                .iter()
                .map(|(_, argument)| crate::generator::engine::expressions::expression(argument))
                .collect::<Vec<_>>();
            if let Some(component_ref) = component_ref {
                rendered_arguments.push(format!(
                    "nexaComponentRef: {}",
                    crate::generator::engine::expressions::expression(component_ref)
                ));
            }
            out.text_at(
                depth,
                format_args!(
                    "{}({})",
                    nexa_codegen::names::component_name(name),
                    rendered_arguments.join(", ")
                ),
            );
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
                        "{argument_name}: {}",
                        crate::generator::engine::expressions::expression(argument)
                    )
                })
                .collect::<Vec<_>>();
            rendered_arguments.extend(event_handlers.iter().map(|handler| {
                format!(
                    "{}: {}",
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

fn swift_insets(insets: Option<&EdgeInsets>) -> String {
    let value = |edge: Option<&NumberExpression>| match edge {
        Some(NumberExpression::Static(v)) => number(v.max(0.0)),
        Some(NumberExpression::Dynamic(expression)) => format!(
            "max(0, CGFloat({}))",
            crate::generator::engine::expressions::expression(expression)
        ),
        None => "0".to_owned(),
    };
    let insets = insets.cloned().unwrap_or_default();
    format!(
        "EdgeInsets(top: {}, leading: {}, bottom: {}, trailing: {})",
        value(insets.top.as_ref()),
        value(insets.leading.as_ref()),
        value(insets.bottom.as_ref()),
        value(insets.trailing.as_ref()),
    )
}

struct FormRenderOptions {
    show_dividers: bool,
    hide_horizontal_scrollbar: bool,
    hide_vertical_scrollbar: bool,
    background: Option<nexa_ir::ColorExpression>,
}

fn render_form(
    options: FormRenderOptions,
    children: &[Node],
    insets: Option<(&Option<EdgeInsets>, &Option<EdgeInsets>)>,
    scope: &RenderScope<'_>,
    depth: usize,
    out: &mut SourceWriter,
) {
    let FormRenderOptions {
        show_dividers,
        hide_horizontal_scrollbar,
        hide_vertical_scrollbar,
        background,
    } = options;
    let background = background
        .as_ref()
        .map(crate::generator::engine::colors::expression_for_color)
        .unwrap_or_else(|| "nil".to_owned());
    let form_insets = insets
        .map(|(padding, margin)| {
            format!(
                ", contentPadding: {}, margin: {}",
                swift_insets(padding.as_ref()),
                swift_insets(margin.as_ref()),
            )
        })
        .unwrap_or_default();
    let first_section_padding = if matches!(children.first(), Some(Node::FormSection { .. })) {
        ", firstChildIsSection: true"
    } else {
        ""
    };
    let primitive = nexa_ir::ui_semantics::component_contract(NodeKind::Form)
        .swift_primitive
        .expect("Form primitive must come from its shared component contract");
    out.line_at(
        depth,
        format_args!(
            "{primitive}(background: {background}, hideHorizontalScrollbar: {hide_horizontal_scrollbar}, hideVerticalScrollbar: {hide_vertical_scrollbar}{form_insets}{first_section_padding}) {{"
        ),
    );
    for (index, child) in children.iter().enumerate() {
        match child {
            Node::FormSection {
                title,
                footer,
                show_dividers: section_show_dividers,
                background,
                children,
            } => layout::render_form_section(
                layout::FormSectionRenderOptions {
                    title: title.as_ref(),
                    footer: footer.as_ref(),
                    comment: None,
                    show_dividers: section_show_dividers.unwrap_or(show_dividers),
                    is_first_section: index == 0,
                    background: background.clone(),
                },
                children,
                scope,
                depth + 1,
                out,
            ),
            _ => layout::render_form_row(child, show_dividers, scope, depth + 1, out),
        }
        if index + 1 < children.len() {
            out.push('\n');
        }
    }
    out.line_at(depth, format_args!("}}"));
}

#[cfg(test)]
fn render_text(
    value: &nexa_ir::Expr,
    style: &nexa_ir::TextStyle,
    depth: usize,
    out: &mut SourceWriter,
) {
    render_text_with_catalog(
        value,
        style,
        &nexa_codegen::FontCatalog::default(),
        depth,
        out,
    );
}

fn append_text_scale_layout(out: &mut SourceWriter, depth: usize, effects: &nexa_ir::ViewEffects) {
    if effects.scale.is_some() {
        // A scale transform does not participate in SwiftUI's HStack measurement.
        // Keep the Text at its ideal width before the transform so the stack cannot
        // compress and truncate its glyphs while allocating the unscaled width.
        out.line_at(
            depth,
            format_args!(".fixedSize(horizontal: true, vertical: false)"),
        );
    }
}

fn swift_number_expression(value: &NumberExpression) -> String {
    crate::generator::engine::expressions::property_number_expression(value)
}

fn swift_bool_expression(value: &nexa_ir::BoolExpression) -> String {
    match value {
        nexa_ir::BoolExpression::Static(value) => value.to_string(),
        nexa_ir::BoolExpression::Dynamic(expression) => {
            crate::generator::engine::expressions::expression(expression)
        }
    }
}

fn append_bool_text_modifier(
    modifiers: &mut Vec<String>,
    value: &nexa_ir::BoolExpression,
    method: &str,
) {
    match value {
        nexa_ir::BoolExpression::Static(true) => modifiers.push(format!(".{method}()")),
        nexa_ir::BoolExpression::Static(false) => {}
        nexa_ir::BoolExpression::Dynamic(_) => {
            modifiers.push(format!(".{method}({})", swift_bool_expression(value)));
        }
    }
}

fn render_text_with_catalog(
    value: &nexa_ir::Expr,
    style: &nexa_ir::TextStyle,
    font_catalog: &nexa_codegen::FontCatalog,
    depth: usize,
    out: &mut SourceWriter,
) {
    let font_design = style.font_design.map(swift_text_font_design);
    let custom_font_weight = style
        .font_weight
        .or_else(|| {
            style
                .font_style
                .map(nexa_codegen::design_system::text_metrics)
                .map(|metrics| metrics.weight)
        })
        .unwrap_or(nexa_ir::FontWeight::Normal);
    let explicit_font_size = style.font_size.as_ref().map(swift_number_expression);
    let default_font_size = || {
        style
            .font_style
            .map(nexa_codegen::design_system::text_metrics)
            .map(|metrics| number(metrics.size as f32))
            .unwrap_or_else(|| number(nexa_codegen::design_system::DEFAULT_BODY_FONT_SIZE as f32))
    };
    let font = if let Some(family) = style.font_family.as_deref() {
        let face = font_catalog
            .resolve(family, custom_font_weight)
            .map(|face| face.postscript_name.clone())
            .unwrap_or_else(|| nexa_codegen::names::font_face_name(family, custom_font_weight));
        let size = explicit_font_size.clone().unwrap_or_else(default_font_size);
        let relative_to = style
            .font_style
            .map(swift_text_font_style)
            .unwrap_or(".body");
        format!(
            ".custom({}, size: {}, relativeTo: {relative_to})",
            crate::generator::engine::utils::swift_string(&face),
            size
        )
    } else if let Some(size) = explicit_font_size.as_deref() {
        match font_design {
            Some(design) => format!(".system(size: {size}, design: {design})"),
            None => format!(".system(size: {size})"),
        }
    } else {
        match (style.font_style, font_design) {
            (Some(font_style), Some(design)) => {
                format!(
                    ".system({}, design: {design})",
                    swift_text_font_style(font_style)
                )
            }
            (Some(font_style), None) => swift_text_font_style(font_style).to_owned(),
            (None, Some(design)) => format!(".system(.body, design: {design})"),
            (None, None) => String::new(),
        }
    };
    let base_font_size = explicit_font_size.clone().unwrap_or_else(default_font_size);
    let static_base_font_size = match style.font_size.as_ref() {
        Some(NumberExpression::Static(size)) => Some(*size),
        Some(NumberExpression::Dynamic(_)) => None,
        None => Some(
            style
                .font_style
                .map(|font_style| nexa_codegen::design_system::text_metrics(font_style).size as f32)
                .unwrap_or(nexa_codegen::design_system::DEFAULT_BODY_FONT_SIZE as f32),
        ),
    };
    let text = if style.reveal.is_some() {
        crate::generator::engine::expressions::expression(value)
    } else {
        crate::generator::expressions::localized_text_view(value, None)
    };
    let text_primitive = nexa_ir::ui_semantics::component_contract(NodeKind::Text)
        .swift_primitive
        .expect("Text primitive must come from its shared component contract");
    let primitive = if style.number_flow.is_some() {
        "NexaNumberFlowPrimitive(".to_owned()
    } else if style.reveal.is_some() {
        "NexaTextRevealPrimitive(".to_owned()
    } else {
        // The shared contract stores a type name, while code generation emits
        // a Swift call expression.
        format!("{text_primitive}(")
    };
    out.line_at(depth, format_args!("{primitive}"));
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
            .map_or("nil".to_owned(), |code| {
                crate::generator::engine::utils::swift_string(code).to_string()
            });
        append_text_argument(
            out,
            depth + 1,
            format_args!(
                "value: Double({})",
                crate::generator::engine::expressions::expression(value)
            ),
        );
        append_text_argument(out, depth + 1, format_args!("format: \"{format}\""));
        append_text_argument(out, depth + 1, format_args!("currencyCode: {currency}"));
        append_text_argument(
            out,
            depth + 1,
            format_args!(
                "minimumFractionDigits: {}",
                number_flow
                    .minimum_fraction_digits
                    .map_or("nil".to_owned(), |value| value.to_string())
            ),
        );
        append_text_argument(
            out,
            depth + 1,
            format_args!(
                "maximumFractionDigits: {}",
                number_flow
                    .maximum_fraction_digits
                    .map_or("nil".to_owned(), |value| value.to_string())
            ),
        );
        append_text_argument(
            out,
            depth + 1,
            format_args!(
                "animation: {}",
                controls::swift_animation(number_flow.animation)
            ),
        );
        append_text_argument(out, depth + 1, format_args!("fontSize: {base_font_size}"));
    } else {
        append_text_argument(out, depth + 1, format_args!("text: {text}"));
    }
    if let Some(reveal) = &style.reveal {
        let expression = crate::generator::engine::expressions::expression;
        let segment_field = |name: &str| nexa_codegen::names::struct_field_name(name);
        append_text_argument(
            out,
            depth + 1,
            format_args!("segments: {}", expression(&reveal.segments)),
        );
        append_text_argument(
            out,
            depth + 1,
            format_args!("textOf: {{ $0.{} }}", segment_field("text")),
        );
        append_text_argument(
            out,
            depth + 1,
            format_args!(
                "startTimeOf: {{ Double($0.{}) }}",
                segment_field("startTimeSeconds")
            ),
        );
        append_text_argument(
            out,
            depth + 1,
            format_args!(
                "endTimeOf: {{ Double($0.{}) }}",
                segment_field("endTimeSeconds")
            ),
        );
        match &reveal.segment_type {
            nexa_ir::Type::Struct { fields, .. } => {
                match fields.iter().find(|(name, _)| name == "hasTrailingSpace") {
                    Some((name, nexa_ir::Type::Optional(_))) => append_text_argument(
                        out,
                        depth + 1,
                        format_args!(
                            "hasTrailingSpaceOf: {{ $0.{} ?? true }}",
                            segment_field(name)
                        ),
                    ),
                    Some((name, _)) => append_text_argument(
                        out,
                        depth + 1,
                        format_args!("hasTrailingSpaceOf: {{ $0.{} }}", segment_field(name)),
                    ),
                    None => append_text_argument(
                        out,
                        depth + 1,
                        format_args!("hasTrailingSpaceOf: {{ _ in true }}"),
                    ),
                }
            }
            _ => append_text_argument(
                out,
                depth + 1,
                format_args!("hasTrailingSpaceOf: {{ _ in true }}"),
            ),
        }
        let font_weight = style
            .font_weight
            .or_else(|| {
                style
                    .font_style
                    .map(nexa_codegen::design_system::text_metrics)
                    .map(|metrics| metrics.weight)
            })
            .unwrap_or(nexa_ir::FontWeight::Normal);
        let font_size = explicit_font_size.clone().unwrap_or_else(default_font_size);
        let line_height = style
            .line_height
            .as_ref()
            .map(swift_number_expression)
            .unwrap_or_else(|| "0".to_owned());
        let letter_spacing = style
            .letter_spacing
            .as_ref()
            .map(swift_number_expression)
            .unwrap_or_else(|| "0".to_owned());
        let font_name = style
            .font_family
            .as_deref()
            .map(|family| {
                crate::generator::engine::utils::swift_string(
                    &font_catalog
                        .resolve(family, font_weight)
                        .map(|face| face.postscript_name.clone())
                        .unwrap_or_else(|| {
                            nexa_codegen::names::font_face_name(family, font_weight)
                        }),
                )
            })
            .unwrap_or_else(|| "nil".to_owned());
        let alignment = match style.alignment {
            Some(nexa_ir::TextAlignment::Center) => "Center",
            Some(nexa_ir::TextAlignment::Trailing) => "Trailing",
            Some(nexa_ir::TextAlignment::Leading) => "Leading",
            None => "Natural",
        };
        let design = match style.font_design {
            Some(nexa_ir::TextFontDesign::Serif) => "Serif",
            Some(nexa_ir::TextFontDesign::Rounded) => "Rounded",
            Some(nexa_ir::TextFontDesign::Monospaced) => "Monospaced",
            _ => "Default",
        };
        let color = style
            .color
            .as_ref()
            .map(colors::expression_for_color)
            .unwrap_or_else(|| "Color.primary".to_owned());
        let line_limit = style
            .line_limit
            .as_ref()
            .map(crate::generator::engine::expressions::property_int_expression)
            .unwrap_or_else(|| "0".to_owned());
        append_text_argument(
            out,
            depth + 1,
            format_args!(
                "position: Double({}), isActive: {}, isPlaying: {}, revealEnabled: {}, seekRevision: Int64({}), dimOpacity: {}, leadTime: {}, targetOffset: {}, smoothingDuration: {}, fontName: {font_name}, fontSize: {}, fontWeight: {}, fontDesign: \"{design}\", color: UIColor({color}), alignment: \"{alignment}\", lineHeight: {}, letterSpacing: {}, maxLines: {line_limit}, italic: {}, underline: {}, strikethrough: {}",
                expression(&reveal.position),
                expression(&reveal.is_active),
                expression(&reveal.is_playing),
                expression(&reveal.reveal_enabled),
                expression(&reveal.seek_revision),
                number(reveal.dim_opacity),
                number(reveal.lead_time),
                number(reveal.target_offset),
                number(reveal.smoothing_duration),
                font_size,
                swift_font_weight(font_weight),
                line_height,
                letter_spacing,
                swift_bool_expression(&style.italic),
                swift_bool_expression(&style.underline),
                swift_bool_expression(&style.strikethrough),
            ),
        );
    }
    let mut style_modifiers = Vec::new();
    if let Some(alignment) = style.alignment {
        let alignment = match alignment {
            nexa_ir::TextAlignment::Leading => ".leading",
            nexa_ir::TextAlignment::Center => ".center",
            nexa_ir::TextAlignment::Trailing => ".trailing",
        };
        style_modifiers.push(format!(".withAlignment({alignment})"));
    }
    if let Some(color) = &style.color {
        style_modifiers.push(format!(
            ".withColor({})",
            colors::expression_for_color(color)
        ));
    }
    let has_explicit_font = style.font_size.is_some()
        || style.font_style.is_some()
        || style.font_family.is_some()
        || font_design.is_some_and(|design| design != ".default");
    if has_explicit_font {
        style_modifiers.push(format!(".withFont({font})"));
    }
    let semantic_weight = if style.font_family.is_some() {
        style
            .font_style
            .map(nexa_codegen::design_system::text_metrics)
            .map(|metrics| metrics.weight)
            .filter(|weight| *weight != nexa_ir::FontWeight::Normal)
    } else {
        style
            .font_style
            .filter(|_| style.font_size.is_some())
            .map(nexa_codegen::design_system::text_metrics)
            .map(|metrics| metrics.weight)
            .filter(|weight| *weight != nexa_ir::FontWeight::Normal)
    };
    if let Some(weight) = style
        .font_weight
        .or(semantic_weight)
        .filter(|_| style.font_family.is_none())
    {
        style_modifiers.push(format!(".withWeight({})", swift_font_weight(weight)));
    }
    if let Some(line_limit) = style.line_limit.as_ref() {
        style_modifiers.push(format!(
            ".withLineLimit({})",
            crate::generator::engine::expressions::property_int_expression(line_limit)
        ));
    }
    if let Some(line_height) = style.line_height.as_ref() {
        let line_height = swift_number_expression(line_height);
        let factor = match (style.line_height.as_ref(), static_base_font_size) {
            (Some(NumberExpression::Static(line_height)), Some(base_font_size)) => {
                number(*line_height / base_font_size)
            }
            _ => format!("({line_height} / {base_font_size})"),
        };
        style_modifiers.push(format!(
            ".withLineHeight(factor: {factor}, fontSize: {})",
            base_font_size
        ));
    }
    if let Some(tracking) = style
        .letter_spacing
        .as_ref()
        .filter(|tracking| !matches!(tracking, NumberExpression::Static(value) if *value == 0.0))
    {
        style_modifiers.push(format!(
            ".withTracking({})",
            swift_number_expression(tracking)
        ));
    }
    append_bool_text_modifier(
        &mut style_modifiers,
        &style.strikethrough,
        "withStrikethrough",
    );
    append_bool_text_modifier(&mut style_modifiers, &style.italic, "withItalic");
    append_bool_text_modifier(&mut style_modifiers, &style.underline, "withUnderline");
    if style.selectable {
        style_modifiers.push(".withSelectable()".to_owned());
    }
    // `NexaTextRevealPrimitive` receives its supported text attributes as
    // typed arguments above; it has no `NexaTextStyle` wrapper parameter.
    if !style_modifiers.is_empty() && style.reveal.is_none() {
        append_text_argument(
            out,
            depth + 1,
            format_args!("style: NexaTextStyle(){}", style_modifiers.join("")),
        );
    } else if style.number_flow.is_some() {
        append_text_argument(out, depth + 1, format_args!("style: NexaTextStyle()"));
    }
    out.line_at(depth, format_args!(")"));
}

fn append_text_argument(out: &mut SourceWriter, depth: usize, argument: std::fmt::Arguments<'_>) {
    out.line_at(depth, format_args!("{argument},"));
}

fn swift_font_weight(weight: nexa_ir::FontWeight) -> &'static str {
    match weight {
        nexa_ir::FontWeight::Normal => ".regular",
        nexa_ir::FontWeight::Medium => ".medium",
        nexa_ir::FontWeight::Semibold => ".semibold",
        nexa_ir::FontWeight::Bold => ".bold",
    }
}

fn swift_text_font_style(style: nexa_ir::TextFontStyle) -> &'static str {
    match style {
        nexa_ir::TextFontStyle::LargeTitle => ".largeTitle",
        nexa_ir::TextFontStyle::Title => ".title",
        nexa_ir::TextFontStyle::Title2 => ".title2",
        nexa_ir::TextFontStyle::Title3 => ".title3",
        nexa_ir::TextFontStyle::Headline => ".headline",
        nexa_ir::TextFontStyle::Subheadline => ".subheadline",
        nexa_ir::TextFontStyle::Body => ".body",
        nexa_ir::TextFontStyle::Callout => ".callout",
        nexa_ir::TextFontStyle::Footnote => ".footnote",
        nexa_ir::TextFontStyle::Caption => ".caption",
        nexa_ir::TextFontStyle::Caption2 => ".caption2",
    }
}

fn swift_text_font_design(design: nexa_ir::TextFontDesign) -> &'static str {
    match design {
        nexa_ir::TextFontDesign::Default => ".default",
        nexa_ir::TextFontDesign::Serif => ".serif",
        nexa_ir::TextFontDesign::Rounded => ".rounded",
        nexa_ir::TextFontDesign::Monospaced => ".monospaced",
    }
}

pub(crate) fn render_children(
    children: &[Node],
    module: &Module,
    features: &Features,
    depth: usize,
    out: &mut SourceWriter,
) {
    match children {
        [] => {
            indent(out, depth);
            out.push_str("EmptyView()");
        }
        [node] => render_node(node, module, features, depth, out),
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

#[cfg(test)]
mod text_tests {
    use super::{append_text_scale_layout, render_text};
    use nexa_codegen::SourceWriter;
    use nexa_ir::{Expr, TextFontStyle, TextStyle, ViewEffects};

    #[test]
    fn explicit_text_line_height_is_passed_as_a_font_relative_factor() {
        let mut output = SourceWriter::new();

        render_text(
            &Expr::String("Two lines".to_owned()),
            &TextStyle {
                font_size: Some(nexa_ir::NumberExpression::Static(16.0)),
                line_height: Some(nexa_ir::NumberExpression::Static(22.0)),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        assert!(output.contains(".withLineHeight(factor: 1.375, fontSize: 16)"));
        assert!(!output.contains("lineSpacing:"));
    }

    #[test]
    fn semantic_text_line_height_uses_the_shared_font_metrics() {
        let mut output = SourceWriter::new();

        render_text(
            &Expr::String("Body text".to_owned()),
            &TextStyle {
                font_style: Some(TextFontStyle::Body),
                line_height: Some(nexa_ir::NumberExpression::Static(22.0)),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        assert!(output.contains(".withLineHeight(factor: 1.2941177, fontSize: 17)"));
    }

    #[test]
    fn text_emphasis_is_passed_to_the_shared_native_primitive() {
        let mut output = SourceWriter::new();
        render_text(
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
        assert!(generated.contains(".withStrikethrough()"));
        assert!(generated.contains(".withItalic()"));
        assert!(generated.contains(".withUnderline()"));
    }

    #[test]
    fn horizontally_scaled_text_keeps_its_ideal_width_before_transform() {
        let mut output = SourceWriter::new();
        let effects = ViewEffects {
            scale: Some(1.08.into()),
            scale_y: Some(0.82.into()),
            ..ViewEffects::default()
        };

        append_text_scale_layout(&mut output, 0, &effects);
        super::layout::append_visual_effects(&mut output, 0, None, &effects);

        let generated = output.finish();
        let intrinsic_width = generated
            .find(".fixedSize(horizontal: true, vertical: false)")
            .expect("scaled Text preserves its ideal horizontal size");
        let scale = generated
            .find(".scaleEffect(x: 1.08, y: 0.82)")
            .expect("scale transform is retained");
        assert!(intrinsic_width < scale, "{generated}");
    }

    #[test]
    fn default_text_style_uses_shared_native_primitive_defaults() {
        let mut output = SourceWriter::new();
        render_text(
            &Expr::String("Default".to_owned()),
            &TextStyle::default(),
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(
            generated.contains("NexaTextPrimitive(\n    text: Text(\"Default\"),\n)"),
            "{generated:?}"
        );
        assert!(!generated.contains("alignment:"));
        assert!(!generated.contains("font:"));
        assert!(!generated.contains("style:"));
    }

    #[test]
    fn explicit_text_parameters_override_shared_native_primitive_defaults() {
        let mut output = SourceWriter::new();
        render_text(
            &Expr::String("Title".to_owned()),
            &TextStyle {
                font_size: Some(nexa_ir::NumberExpression::Static(23.0)),
                font_weight: Some(nexa_ir::FontWeight::Bold),
                line_limit: Some(2.into()),
                line_height: Some(nexa_ir::NumberExpression::Static(30.0)),
                letter_spacing: Some(nexa_ir::NumberExpression::Static(0.5)),
                strikethrough: nexa_ir::BoolExpression::Static(true),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(generated.contains(".withFont(.system(size: 23))"));
        assert!(generated.contains(".withWeight(.bold)"));
        assert!(generated.contains(".withLineLimit(2)"));
        assert!(generated.contains(".withLineHeight(factor: 1.3043479, fontSize: 23)"));
        assert!(generated.contains(".withTracking(0.5)"));
        assert!(generated.contains(".withStrikethrough()"));
        assert!(!generated.contains(".withItalic()"));
    }

    #[test]
    fn explicit_font_size_keeps_semantic_font_style_weight() {
        let mut output = SourceWriter::new();
        render_text(
            &Expr::String("Headline".to_owned()),
            &TextStyle {
                font_size: Some(nexa_ir::NumberExpression::Static(24.0)),
                font_style: Some(TextFontStyle::Headline),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        assert!(output.finish().contains(".withWeight(.semibold)"));
    }

    #[test]
    fn explicit_font_weight_overrides_semantic_font_style_weight() {
        let mut output = SourceWriter::new();
        render_text(
            &Expr::String("Regular headline".to_owned()),
            &TextStyle {
                font_size: Some(nexa_ir::NumberExpression::Static(24.0)),
                font_style: Some(TextFontStyle::Headline),
                font_weight: Some(nexa_ir::FontWeight::Normal),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        assert!(output.finish().contains(".withWeight(.regular)"));
    }

    #[test]
    fn text_font_design_is_passed_to_the_shared_native_primitive() {
        let mut output = SourceWriter::new();
        render_text(
            &Expr::String("Monospaced".to_owned()),
            &TextStyle {
                font_design: Some(nexa_ir::TextFontDesign::Monospaced),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        assert!(
            output
                .finish()
                .contains(".withFont(.system(.body, design: .monospaced))")
        );
    }

    #[test]
    fn custom_text_family_resolves_its_postscript_face_from_the_catalog() {
        let mut catalog = nexa_codegen::FontCatalog::default();
        catalog.insert(nexa_codegen::FontFace {
            family: "Inter".to_owned(),
            weight: nexa_ir::FontWeight::Semibold,
            postscript_name: "Inter-SemiBold".to_owned(),
            android_resource_name: "inter_semibold".to_owned(),
        });
        let mut output = SourceWriter::new();

        super::render_text_with_catalog(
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

        assert!(output.contains(".custom(\"Inter-SemiBold\""));
        assert!(!output.contains(".withWeight("));
    }

    #[test]
    fn custom_text_font_family_uses_registered_family_with_dynamic_type_role() {
        let mut output = SourceWriter::new();
        render_text(
            &Expr::String("Mazica".to_owned()),
            &TextStyle {
                font_family: Some("Gilroy-Regular".to_owned()),
                font_style: Some(nexa_ir::TextFontStyle::Headline),
                ..TextStyle::default()
            },
            0,
            &mut output,
        );

        let generated = output.finish();
        assert!(
            generated.contains(".custom(\"Gilroy-Semibold\", size: 17, relativeTo: .headline)")
        );
        assert!(generated.contains(".withFont("));
    }
}
